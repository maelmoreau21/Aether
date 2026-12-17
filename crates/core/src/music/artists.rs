//! Artist pictures: one chosen by an administrator, else `artist.jpg` (or `folder.jpg`) in the
//! artist's folder, else one found by an extension.
//!
//! Listing artists never waits for a picture: the missing ones are looked for in the background,
//! one batch at a time, and the list says that some are on their way.
use super::*;
use std::collections::HashSet;

/// Names sent to an extension in one call.
const BATCH: usize = 8;
const RETRY_MISSING: i64 = 14 * 86_400;
const RETRY_FAILED: i64 = 6 * 3600;
const MAX_LOCAL: u64 = 12 * 1024 * 1024;
const SIDE: u32 = 640;

static SEARCH: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

pub(super) async fn record(
    store: &IdentityStore,
    artist: &str,
    sha256: Option<&str>,
    source: &str,
    retry_at: i64,
) -> Result<(), sqlx::Error> {
    // An automatic result never replaces what an administrator decided meanwhile.
    query(
        "INSERT INTO music_artist_images(artist,sha256,source,retry_at,updated_at) VALUES(?,?,?,?,?) \
         ON CONFLICT(artist) DO UPDATE SET sha256=excluded.sha256,source=excluded.source,\
         retry_at=excluded.retry_at,updated_at=excluded.updated_at \
         WHERE excluded.source='manual' OR music_artist_images.source NOT IN ('manual','hidden')",
    )
    .bind(artist)
    .bind(sha256)
    .bind(source)
    .bind(retry_at)
    .bind(media_contracts::protocol::unix_now())
    .execute(&store.pool)
    .await?;
    Ok(())
}

/// Address of the picture of each artist that has one, and whether others are being looked for.
pub(super) async fn pictures(
    auth: &AuthState,
    user: &str,
    artists: &[String],
) -> Result<(HashMap<String, String>, bool), StatusCode> {
    let failed = |_: sqlx::Error| StatusCode::INTERNAL_SERVER_ERROR;
    if artists.is_empty() {
        return Ok((HashMap::new(), false));
    }
    let marks = vec!["?"; artists.len()].join(",");
    let mut known = query_as::<_, (String, Option<String>, String, i64)>(sqlx::AssertSqlSafe(
        format!(
            "SELECT artist,sha256,source,retry_at FROM music_artist_images WHERE artist IN ({marks})"
        ),
    ));
    for artist in artists {
        known = known.bind(artist);
    }
    let known = known.fetch_all(&auth.store.pool).await.map_err(failed)?;
    let now = media_contracts::protocol::unix_now();
    let provider = crate::extensions::artist_images::available(&auth.store)
        .await
        .map_err(failed)?;
    let mut urls = HashMap::new();
    let mut settled = HashSet::new();
    for (artist, sha256, source, retry_at) in known {
        if let Some(sha256) = sha256 {
            let query = url::form_urlencoded::Serializer::new(String::new())
                .append_pair("name", &artist)
                .append_pair("v", &sha256[..12.min(sha256.len())])
                .finish();
            urls.insert(
                artist.clone(),
                format!("/api/v1/music/artists/image?{query}"),
            );
            settled.insert(artist);
        } else if source == "hidden" || (retry_at > now && !(source == "unasked" && provider)) {
            settled.insert(artist);
        }
    }
    let missing: Vec<String> = artists
        .iter()
        .filter(|artist| !settled.contains(*artist))
        .cloned()
        .collect();
    let pending = !missing.is_empty();
    if pending {
        let (auth, user) = (auth.clone(), user.to_owned());
        tokio::spawn(async move {
            // Whoever asks next finds what this search has not reached.
            if let Ok(_searching) = SEARCH.try_lock() {
                for batch in missing.chunks(BATCH) {
                    if let Err(error) = search(&auth, &user, batch).await {
                        eprintln!("Artist pictures unavailable: {error}");
                        break;
                    }
                }
            }
        });
    }
    Ok((urls, pending))
}

async fn search(auth: &AuthState, user: &str, artists: &[String]) -> Result<(), sqlx::Error> {
    let now = media_contracts::protocol::unix_now();
    let mut wanted: HashMap<String, Vec<String>> = HashMap::new();
    for artist in artists {
        let folders = query(sqlx::AssertSqlSafe(format!(
            "SELECT t.library_id,t.relative_path,l.root,l.node_id FROM music_tracks t \
             JOIN libraries l ON l.id=t.library_id \
             WHERE {GROUP_ARTIST}=? AND t.available=1 AND t.root_snapshot=l.root AND l.enabled=1 \
             ORDER BY t.id LIMIT 8"
        )))
        .bind(artist)
        .fetch_all(&auth.store.pool)
        .await?;
        let Some(first) = folders.first() else {
            record(&auth.store, artist, None, "missing", now + RETRY_FAILED).await?;
            continue;
        };
        let library: String = first.get("library_id");
        let mut seen = HashSet::new();
        let mut local = None;
        for row in &folders {
            if row.get::<String, _>("node_id") != "local" {
                continue;
            }
            let root: String = row.get("root");
            for candidate in candidates(artist, &row.get::<String, _>("relative_path")) {
                if local.is_none() && seen.insert(candidate.clone()) {
                    local = folder_picture(auth, &root, &candidate).await;
                }
            }
        }
        if let Some(sha256) = local {
            record(&auth.store, artist, Some(&sha256), "folder", 0).await?;
        } else {
            wanted.entry(library).or_default().push(artist.clone());
        }
    }
    for (library, artists) in wanted {
        use crate::extensions::artist_images::Outcome;
        for (artist, outcome) in
            crate::extensions::artist_images::fetch(auth, user, &library, artists).await
        {
            let (sha256, source, retry) = match outcome {
                Outcome::Found(bytes, content) => {
                    match edits::store_picture(auth, bytes, content, SIDE).await {
                        Ok(sha256) => (Some(sha256), "provider", 0),
                        Err(_) => (None, "missing", RETRY_FAILED),
                    }
                }
                Outcome::Unknown => (None, "missing", RETRY_MISSING),
                Outcome::Failed => (None, "missing", RETRY_FAILED),
                Outcome::NoProvider => (None, "unasked", RETRY_FAILED),
            };
            record(&auth.store, &artist, sha256.as_deref(), source, now + retry).await?;
        }
    }
    Ok(())
}

/// `artist.*` in any folder above the track, and `folder.*` in the one named after the artist.
fn candidates(artist: &str, track: &str) -> Vec<String> {
    let mut found = Vec::new();
    for folder in DiskPath::new(track).ancestors().skip(1) {
        let Some(folder_name) = folder.file_name() else {
            break;
        };
        let own = folder_name.to_string_lossy().to_lowercase() == artist.to_lowercase();
        for stem in ["artist", "folder"] {
            if stem == "folder" && !own {
                continue;
            }
            for extension in ["jpg", "jpeg", "png", "webp"] {
                found.push(
                    folder
                        .join(format!("{stem}.{extension}"))
                        .to_string_lossy()
                        .into_owned(),
                );
            }
        }
    }
    found
}

async fn folder_picture(auth: &AuthState, root: &str, path: &str) -> Option<String> {
    use tokio::io::AsyncReadExt;
    let opened = media_node::OpenedFile::open_in_root(DiskPath::new(root), DiskPath::new(path))
        .await
        .ok()
        .filter(|file| file.size() <= MAX_LOCAL)?;
    let mut bytes = Vec::new();
    opened
        .into_tokio_file()
        .take(MAX_LOCAL)
        .read_to_end(&mut bytes)
        .await
        .ok()?;
    let content = image::guess_format(&bytes).ok()?.to_mime_type().to_owned();
    edits::store_picture(auth, bytes, content, SIDE).await.ok()
}

#[derive(Deserialize)]
pub(super) struct Picture {
    name: String,
    v: Option<String>,
}

/// `GET /api/v1/music/artists/image?name=…`: picture of an artist of a readable library.
pub(super) async fn read(
    State(auth): State<AuthState>,
    headers: HeaderMap,
    Query(picture): Query<Picture>,
) -> Result<Response, StatusCode> {
    let actor = auth.authenticate(&headers).await?;
    let failed = |_: sqlx::Error| StatusCode::INTERNAL_SERVER_ERROR;
    let sha256: String =
        query_scalar::<_, Option<String>>("SELECT sha256 FROM music_artist_images WHERE artist=?")
            .bind(&picture.name)
            .fetch_optional(&auth.store.pool)
            .await
            .map_err(failed)?
            .flatten()
            .ok_or(StatusCode::NOT_FOUND)?;
    let readable: Option<String> = query_scalar(sqlx::AssertSqlSafe(format!(
        "SELECT t.id FROM music_tracks t JOIN libraries l ON l.id=t.library_id \
         JOIN media_nodes n ON n.id=l.node_id \
         WHERE {GROUP_ARTIST}=? AND {MUSIC_ACCESS_WHERE} LIMIT 1"
    )))
    .bind(&picture.name)
    .bind(&actor.user.id)
    .bind(actor.user.role.as_str())
    .bind(&actor.user.id)
    .bind("")
    .bind("")
    .fetch_optional(&auth.store.pool)
    .await
    .map_err(failed)?;
    if readable.is_none() {
        return Err(StatusCode::NOT_FOUND);
    }
    let mut response = auth
        .store
        .assets
        .response_after_authorization(&sha256, &headers)
        .await
        .map_err(|_| StatusCode::NOT_FOUND)?;
    // Immutable only under the address that names this very picture.
    if picture
        .v
        .is_none_or(|version| !sha256.starts_with(&version))
    {
        response.headers_mut().insert(
            axum::http::header::CACHE_CONTROL,
            axum::http::HeaderValue::from_static("private, no-cache"),
        );
    }
    Ok(response)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn artist_pictures_are_looked_for_in_the_artists_own_folders() {
        let found = candidates("Daft Punk", "Daft Punk/Discovery/01.flac");
        let found: Vec<String> = found.iter().map(|path| path.replace('\\', "/")).collect();
        assert!(found.contains(&"Daft Punk/artist.jpg".into()));
        assert!(found.contains(&"Daft Punk/folder.png".into()));
        assert!(found.contains(&"Daft Punk/Discovery/artist.jpg".into()));
        // An album's folder.jpg is its cover, not the artist.
        assert!(!found.contains(&"Daft Punk/Discovery/folder.jpg".into()));
        assert!(candidates("Daft Punk", "loose.flac").is_empty());
    }
}
