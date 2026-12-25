//! Corrections an administrator makes to the tags of the music library.
//!
//! The audio files are never written: the corrected fields live in `music_track_edits`, are applied
//! to the catalogue at once and again by every scan, next to the values read from the file so that
//! they can be restored.
use super::*;
use media_node::music::MusicTrack;
use serde::Serialize;

/// Titles one correction may touch (an artist's whole discography).
const MAX_TRACKS: i64 = 5000;
const MAX_TEXT: usize = 512;
/// Largest uploaded picture; it is stored re-encoded.
pub(super) const MAX_UPLOAD: usize = 12 * 1024 * 1024;

fn present<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(
    value: D,
) -> Result<Option<Option<T>>, D::Error> {
    Option::deserialize(value).map(Some)
}

/// Corrected fields only; `trackNumber: null` clears a number, an absent field is untouched.
#[derive(Clone, Default, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
pub(super) struct Edits {
    #[serde(skip_serializing_if = "Option::is_none")]
    title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    artist: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    album: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    album_artist: Option<String>,
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    track_number: Option<Option<i64>>,
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    disc_number: Option<Option<i64>>,
    /// Digest of the chosen cover in the asset store.
    #[serde(skip_serializing_if = "Option::is_none")]
    cover: Option<String>,
}

/// What the file says, or what the catalogue shows once corrected.
#[derive(Clone, Default, Deserialize, Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase", default)]
struct Tags {
    title: String,
    artist: String,
    album: String,
    album_artist: String,
    track_number: Option<i64>,
    disc_number: Option<i64>,
    cover_path: Option<String>,
    cover_size: Option<i64>,
    cover_modified_ns: Option<String>,
    cover_mime: Option<String>,
}

impl Edits {
    fn apply(&self, tags: &mut Tags) {
        for (value, target) in [
            (&self.title, &mut tags.title),
            (&self.artist, &mut tags.artist),
            (&self.album, &mut tags.album),
            (&self.album_artist, &mut tags.album_artist),
        ] {
            if let Some(value) = value {
                target.clone_from(value);
            }
        }
        if let Some(number) = self.track_number {
            tags.track_number = number;
        }
        if let Some(number) = self.disc_number {
            tags.disc_number = number;
        }
        if let Some(sha256) = &self.cover {
            tags.cover_path = Some(format!("asset:{sha256}"));
            tags.cover_size = None;
            tags.cover_modified_ns = None;
            tags.cover_mime = Some("image/webp".into());
        }
    }

    /// Adds newer corrections; a field set back to the file's value is no longer a correction.
    fn merge(&mut self, newer: Edits, original: &Tags) {
        fn text(current: &mut Option<String>, newer: Option<String>, original: &str) {
            if newer.is_some() {
                *current = newer;
            }
            current.take_if(|value| value == original);
        }
        fn number(
            current: &mut Option<Option<i64>>,
            newer: Option<Option<i64>>,
            file: Option<i64>,
        ) {
            if newer.is_some() {
                *current = newer;
            }
            current.take_if(|value| *value == file);
        }
        text(&mut self.title, newer.title, &original.title);
        text(&mut self.artist, newer.artist, &original.artist);
        text(&mut self.album, newer.album, &original.album);
        text(
            &mut self.album_artist,
            newer.album_artist,
            &original.album_artist,
        );
        number(
            &mut self.track_number,
            newer.track_number,
            original.track_number,
        );
        number(
            &mut self.disc_number,
            newer.disc_number,
            original.disc_number,
        );
        if newer.cover.is_some() {
            self.cover = newer.cover;
        }
    }

    fn clean(mut self) -> Result<Self, StatusCode> {
        for value in [
            &mut self.title,
            &mut self.artist,
            &mut self.album,
            &mut self.album_artist,
        ]
        .into_iter()
        .flatten()
        {
            *value = value.trim().to_owned();
            if value.len() > MAX_TEXT || value.chars().any(char::is_control) {
                return Err(StatusCode::BAD_REQUEST);
            }
        }
        if self.title.as_deref() == Some("")
            || self.cover.is_some()
            || [self.track_number, self.disc_number]
                .into_iter()
                .flatten()
                .flatten()
                .any(|number| !(0..=9999).contains(&number))
        {
            return Err(StatusCode::BAD_REQUEST);
        }
        Ok(self)
    }
}

/// Applies the corrections of a track about to be published by a scan, and remembers what its
/// file says now.
pub(super) async fn apply_to_scan(
    conn: &mut sqlx::AnyConnection,
    library: &str,
    root: &str,
    track: &mut MusicTrack,
) -> std::io::Result<()> {
    let found: Option<(String, String)> = query_as(
        "SELECT e.track_id,e.edits_json FROM music_track_edits e JOIN music_tracks t ON t.id=e.track_id \
         WHERE t.library_id=? AND t.root_snapshot=? AND t.relative_path=?",
    )
    .bind(library)
    .bind(root)
    .bind(&track.relative_path)
    .fetch_optional(&mut *conn)
    .await
    .map_err(std::io::Error::other)?;
    let Some((id, edits)) = found else {
        return Ok(());
    };
    let edits: Edits = serde_json::from_str(&edits).map_err(std::io::Error::other)?;
    let mut tags = Tags {
        title: std::mem::take(&mut track.title),
        artist: std::mem::take(&mut track.artist),
        album: std::mem::take(&mut track.album),
        album_artist: std::mem::take(&mut track.album_artist),
        track_number: track.track_number,
        disc_number: track.disc_number,
        cover_path: track.cover_path.take(),
        cover_size: track.cover_size.map(|size| size as i64),
        cover_modified_ns: track.cover_modified_ns.take(),
        cover_mime: track.cover_mime.take(),
    };
    let original = serde_json::to_string(&tags).map_err(std::io::Error::other)?;
    query("UPDATE music_track_edits SET original_json=?,original_cover_path=? WHERE track_id=? AND original_json<>?")
        .bind(&original)
        .bind(&tags.cover_path)
        .bind(id)
        .bind(&original)
        .execute(&mut *conn)
        .await
        .map_err(std::io::Error::other)?;
    edits.apply(&mut tags);
    track.title = tags.title;
    track.artist = tags.artist;
    track.album = tags.album;
    track.album_artist = tags.album_artist;
    track.track_number = tags.track_number;
    track.disc_number = tags.disc_number;
    track.cover_path = tags.cover_path;
    track.cover_size = tags.cover_size.map(|size| size.max(0) as u64);
    track.cover_modified_ns = tags.cover_modified_ns;
    track.cover_mime = tags.cover_mime;
    Ok(())
}

/// One track, an album (`album` + `artist`) or an artist.
#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
pub(super) struct Selection {
    track: String,
    album: String,
    artist: String,
    library: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Correction {
    selection: Selection,
    #[serde(default)]
    changes: Edits,
    /// Forget every correction of the selection and show the files' own tags again.
    #[serde(default)]
    reset: bool,
}

async fn administrator(
    auth: &AuthState,
    headers: &HeaderMap,
) -> Result<crate::auth::Authenticated, StatusCode> {
    let actor = auth.authenticate(headers).await?;
    if actor.user.role != crate::identity::Role::Administrator {
        return Err(StatusCode::FORBIDDEN);
    }
    auth.require_csrf(headers, &actor)?;
    Ok(actor)
}

/// `"Old"` and `"Old feat. Guest"` both follow the new name of `Old`.
fn renamed(artist: &str, old: &str, new: &str) -> Option<String> {
    artist
        .strip_prefix(old)
        .filter(|rest| !old.is_empty() && !rest.starts_with(char::is_alphanumeric))
        .map(|rest| format!("{new}{rest}"))
}

async fn correct(
    auth: &AuthState,
    actor: &crate::auth::Authenticated,
    selection: Selection,
    changes: Edits,
    reset: bool,
) -> Result<Json<Value>, StatusCode> {
    let failed = |_: sqlx::Error| StatusCode::INTERNAL_SERVER_ERROR;
    let whole_artist = selection.track.is_empty() && selection.album.is_empty();
    if (whole_artist && selection.artist.is_empty())
        || [&selection.track, &selection.library]
            .iter()
            .any(|id| id.len() > 128)
        || selection.album.len() > MAX_TEXT
        || selection.artist.len() > MAX_TEXT
        // A title or a number only makes sense for one track.
        || (selection.track.is_empty()
            && (changes.title.is_some()
                || changes.track_number.is_some()
                || changes.disc_number.is_some()))
        || (whole_artist && !reset && changes.album_artist.as_deref().is_none_or(str::is_empty))
        || (!reset && changes == Edits::default())
    {
        return Err(StatusCode::BAD_REQUEST);
    }
    // No scan of this Core publishes a track between the read and the write below.
    let _effects = crate::task_engine::EFFECT_GATE.lock().await;
    let mut conn = auth.store.pool.acquire().await.map_err(failed)?;
    let mut tx = crate::database::begin_write(&mut conn)
        .await
        .map_err(failed)?;
    let rows = query(sqlx::AssertSqlSafe(format!(
        "SELECT t.id,t.title,t.artist,t.album,t.album_artist,t.track_number,t.disc_number,\
            t.cover_path,t.cover_size,t.cover_modified_ns,t.cover_mime,e.edits_json,e.original_json \
            FROM music_tracks t \
            JOIN libraries l ON l.id=t.library_id \
            JOIN media_nodes n ON n.id=l.node_id \
            LEFT JOIN music_track_edits e ON e.track_id=t.id \
            WHERE {MUSIC_ACCESS_WHERE} AND (?='' OR t.id=?) AND (?='' OR t.album=?) \
            AND (?!='' OR {GROUP_ARTIST}=?) \
            ORDER BY t.id LIMIT ?"
    )))
    .bind(&actor.user.id)
    .bind(actor.user.role.as_str())
    .bind(&actor.user.id)
    .bind(&selection.library)
    .bind(&selection.library)
    .bind(&selection.track)
    .bind(&selection.track)
    .bind(&selection.album)
    .bind(&selection.album)
    .bind(&selection.track)
    .bind(&selection.artist)
    .bind(MAX_TRACKS + 1)
    .fetch_all(&mut *tx)
    .await
    .map_err(failed)?;
    if rows.is_empty() {
        return Err(StatusCode::NOT_FOUND);
    }
    if rows.len() as i64 > MAX_TRACKS {
        return Err(StatusCode::PAYLOAD_TOO_LARGE);
    }
    let now = media_contracts::protocol::unix_now();
    for row in &rows {
        use sqlx::FromRow;
        let id: String = row.get("id");
        let mut tags = Tags::from_row(row).map_err(failed)?;
        let stored = row
            .get::<Option<String>, _>("edits_json")
            .zip(row.get::<Option<String>, _>("original_json"));
        let (mut edits, original) = match stored {
            Some((edits, original)) => (
                serde_json::from_str::<Edits>(&edits)
                    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?,
                serde_json::from_str::<Tags>(&original)
                    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?,
            ),
            None if reset => continue,
            None => (Edits::default(), tags.clone()),
        };
        if reset {
            edits = Edits::default();
        } else {
            let mut wanted = changes.clone();
            if whole_artist && let Some(name) = &changes.album_artist {
                wanted.artist = renamed(&tags.artist, &selection.artist, name);
            }
            edits.merge(wanted, &original);
        }
        tags = original.clone();
        edits.apply(&mut tags);
        if edits == Edits::default() {
            query("DELETE FROM music_track_edits WHERE track_id=?")
                .bind(&id)
                .execute(&mut *tx)
                .await
                .map_err(failed)?;
        } else {
            let json = |value: Result<String, serde_json::Error>| {
                value.map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)
            };
            query(
                "INSERT INTO music_track_edits(track_id,edits_json,original_json,original_cover_path,updated_at) \
                 VALUES(?,?,?,?,?) ON CONFLICT(track_id) DO UPDATE SET edits_json=excluded.edits_json,\
                 updated_at=excluded.updated_at",
            )
            .bind(&id)
            .bind(json(serde_json::to_string(&edits))?)
            .bind(json(serde_json::to_string(&original))?)
            .bind(&original.cover_path)
            .bind(now)
            .execute(&mut *tx)
            .await
            .map_err(failed)?;
        }
        query(
            "UPDATE music_tracks SET title=?,artist=?,album=?,album_artist=?,track_number=?,\
                disc_number=?,cover_path=?,cover_size=?,cover_modified_ns=?,cover_mime=? WHERE id=?",
        )
        .bind(tags.title)
        .bind(tags.artist)
        .bind(tags.album)
        .bind(tags.album_artist)
        .bind(tags.track_number)
        .bind(tags.disc_number)
        .bind(tags.cover_path)
        .bind(tags.cover_size)
        .bind(tags.cover_modified_ns)
        .bind(tags.cover_mime)
        .bind(&id)
        .execute(&mut *tx)
        .await
        .map_err(failed)?;
    }
    // A chosen picture follows the artist's new name.
    if whole_artist && let Some(name) = &changes.album_artist {
        query(
            "UPDATE music_artist_images SET artist=? WHERE artist=? AND source='manual' \
             AND NOT EXISTS(SELECT 1 FROM music_artist_images taken WHERE taken.artist=?)",
        )
        .bind(name)
        .bind(&selection.artist)
        .bind(name)
        .execute(&mut *tx)
        .await
        .map_err(failed)?;
    }
    crate::database::commit(tx).await.map_err(failed)?;
    Ok(Json(json!({"updated": rows.len()})))
}

/// `PUT /api/v1/admin/music/metadata`.
pub(super) async fn write(
    State(auth): State<AuthState>,
    headers: HeaderMap,
    Json(input): Json<Correction>,
) -> Result<Json<Value>, StatusCode> {
    let actor = administrator(&auth, &headers).await?;
    correct(
        &auth,
        &actor,
        input.selection,
        input.changes.clean()?,
        input.reset,
    )
    .await
}

/// Decodes an uploaded or downloaded picture and stores it re-encoded, at most `side` pixels wide.
pub(super) async fn store_picture(
    auth: &AuthState,
    bytes: Vec<u8>,
    content: String,
    side: u32,
) -> Result<String, StatusCode> {
    let permit = crate::image_import::DECODERS
        .acquire()
        .await
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    let encoded = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        let image = crate::image_import::decode(&bytes, &content)?;
        let image = if image.width() > side || image.height() > side {
            image.thumbnail(side, side)
        } else {
            image
        };
        crate::image_import::encode(&image, false)
    })
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)??;
    auth.store
        .assets
        .put_bytes(&encoded, "image/webp")
        .await
        .map(|meta| meta.sha256)
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)
}

pub(super) fn content_type(headers: &HeaderMap) -> String {
    headers
        .get(axum::http::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .to_owned()
}

/// `PUT /api/v1/admin/music/cover?track=…` or `?album=…&artist=…`: the body is the picture.
pub(super) async fn write_cover(
    State(auth): State<AuthState>,
    headers: HeaderMap,
    Query(selection): Query<Selection>,
    body: axum::body::Bytes,
) -> Result<Json<Value>, StatusCode> {
    let actor = administrator(&auth, &headers).await?;
    if selection.track.is_empty() && selection.album.is_empty() {
        return Err(StatusCode::BAD_REQUEST);
    }
    let sha256 = store_picture(&auth, body.to_vec(), content_type(&headers), 1200).await?;
    let changes = Edits {
        cover: Some(sha256),
        ..Default::default()
    };
    correct(&auth, &actor, selection, changes, false).await
}

#[derive(Deserialize)]
pub(super) struct ArtistName {
    name: String,
}

/// `PUT /api/v1/admin/music/artists/image?name=…`: the body is the picture.
pub(super) async fn write_artist_image(
    State(auth): State<AuthState>,
    headers: HeaderMap,
    Query(artist): Query<ArtistName>,
    body: axum::body::Bytes,
) -> Result<StatusCode, StatusCode> {
    administrator(&auth, &headers).await?;
    if artist.name.is_empty() || artist.name.len() > MAX_TEXT {
        return Err(StatusCode::BAD_REQUEST);
    }
    let sha256 = store_picture(&auth, body.to_vec(), content_type(&headers), 640).await?;
    artists::record(&auth.store, &artist.name, Some(&sha256), "manual", 0)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(StatusCode::NO_CONTENT)
}

/// `DELETE` of the same: a chosen picture gives way to the automatic one, an automatic picture
/// is hidden for good.
pub(super) async fn remove_artist_image(
    State(auth): State<AuthState>,
    headers: HeaderMap,
    Query(artist): Query<ArtistName>,
) -> Result<StatusCode, StatusCode> {
    administrator(&auth, &headers).await?;
    let failed = |_: sqlx::Error| StatusCode::INTERNAL_SERVER_ERROR;
    let deleted = query("DELETE FROM music_artist_images WHERE artist=? AND source='manual'")
        .bind(&artist.name)
        .execute(&auth.store.pool)
        .await
        .map_err(failed)?;
    if deleted.rows_affected() == 0 {
        query("UPDATE music_artist_images SET sha256=NULL,source='hidden' WHERE artist=?")
            .bind(&artist.name)
            .execute(&auth.store.pool)
            .await
            .map_err(failed)?;
    }
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_artist_name_reaches_featured_credits_only() {
        assert_eq!(renamed("Bjork", "Bjork", "Björk").as_deref(), Some("Björk"));
        assert_eq!(
            renamed("Bjork feat. Guest", "Bjork", "Björk").as_deref(),
            Some("Björk feat. Guest")
        );
        assert_eq!(renamed("Bjorken", "Bjork", "Björk"), None);
        assert_eq!(renamed("Guest", "Bjork", "Björk"), None);
    }

    #[test]
    fn a_field_set_back_to_the_file_is_no_longer_a_correction() {
        let original = Tags {
            title: "Song".into(),
            track_number: Some(3),
            ..Default::default()
        };
        let mut edits = Edits::default();
        edits.merge(
            serde_json::from_value(json!({"title":"Fixed","trackNumber":null})).unwrap(),
            &original,
        );
        assert_eq!(
            serde_json::to_value(&edits).unwrap(),
            json!({"title":"Fixed","trackNumber":null})
        );
        edits.merge(
            serde_json::from_value(json!({"title":"Song","trackNumber":3})).unwrap(),
            &original,
        );
        assert!(edits == Edits::default());
    }
}
