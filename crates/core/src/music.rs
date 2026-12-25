//! Music catalogue, independent of film identities. Node owns scanning and file resolution.
use crate::{
    auth::AuthState,
    database::{query, query_as, query_scalar},
    identity::IdentityStore,
};
use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Path, Query, Request, State},
    http::{HeaderMap, StatusCode},
    response::Response,
    routing::{get, put},
};
use base64::Engine as _;
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::Row;
use std::{collections::HashMap, path::Path as DiskPath, sync::atomic::AtomicBool};

mod artists;
mod edits;
mod online;
#[cfg(test)]
mod tests;

/// Artist whose page lists a track: the album artist, else the performer.
const GROUP_ARTIST: &str = "(CASE WHEN t.album_artist!='' THEN t.album_artist ELSE t.artist END)";

pub fn router(auth: AuthState) -> Router {
    Router::new()
        .route("/api/v1/music", get(list))
        .route("/api/v1/music/albums", get(list_albums))
        .route("/api/v1/music/artists", get(list_artists))
        .route("/api/v1/music/artists/image", get(artists::read))
        .route("/api/v1/music/online", get(online::search))
        .route(
            "/api/v1/music/online/{service}/{id}/content",
            get(online::content),
        )
        .route(
            "/api/v1/music/online/{service}/{id}/cover",
            get(online::cover),
        )
        .route("/api/v1/music/tracks/{id}", get(read_detail))
        .route(
            "/api/v1/music/tracks/{id}/favorite",
            put(add_favorite).delete(remove_favorite),
        )
        .route("/api/v1/admin/music/metadata", put(edits::write))
        .route(
            "/api/v1/admin/music/cover",
            put(edits::write_cover).layer(DefaultBodyLimit::max(edits::MAX_UPLOAD)),
        )
        .route(
            "/api/v1/admin/music/artists/image",
            put(edits::write_artist_image)
                .delete(edits::remove_artist_image)
                .layer(DefaultBodyLimit::max(edits::MAX_UPLOAD)),
        )
        .route("/api/v1/music/tracks/{id}/lyrics", get(lyrics))
        .route("/api/v1/music/tracks/{id}/cover", get(cover).head(cover))
        .route(
            "/api/v1/music/tracks/{id}/content",
            get(content).head(content),
        )
        .route(
            "/api/v1/music/tracks/{id}/download",
            get(content).head(content),
        )
        .with_state(auth)
}
/// Columns every track is presented with; binds the account reading it.
const TRACK_COLUMNS: &str = "t.*,\
    CAST(CASE WHEN EXISTS(SELECT 1 FROM music_favorites f WHERE f.track_id=t.id AND f.user_id=?) \
    THEN 1 ELSE 0 END AS BIGINT) AS favorite,\
    CAST(CASE WHEN EXISTS(SELECT 1 FROM music_track_edits e WHERE e.track_id=t.id) \
    THEN 1 ELSE 0 END AS BIGINT) AS edited";

/// Address of a cover. One kept in the asset store is cached for good by browsers, so its address
/// names the picture.
fn cover_url(id: &str, path: &str) -> String {
    match path.strip_prefix("asset:") {
        Some(sha256) => format!(
            "/api/v1/music/tracks/{id}/cover?v={}",
            &sha256[..12.min(sha256.len())]
        ),
        None => format!("/api/v1/music/tracks/{id}/cover"),
    }
}

fn track_json(r: &sqlx::any::AnyRow) -> Value {
    let id = r.get::<String, _>("id");
    let cover = r
        .get::<Option<String>, _>("cover_path")
        .map(|path| cover_url(&id, &path));
    json!({
        "id": id,
        "libraryId": r.get::<String, _>("library_id"),
        "title": r.get::<String, _>("title"),
        "artist": r.get::<String, _>("artist"),
        "albumArtist": r.get::<String, _>("album_artist"),
        "album": r.get::<String, _>("album"),
        "trackNumber": r.get::<Option<i64>, _>("track_number"),
        "discNumber": r.get::<Option<i64>, _>("disc_number"),
        "duration": r.get::<Option<f64>, _>("duration"),
        "codec": r.get::<String, _>("codec"),
        "mime": r.get::<String, _>("mime"),
        "coverUrl": cover,
        "favorite": r.get::<i64, _>("favorite") != 0,
        "edited": r.get::<i64, _>("edited") != 0,
    })
}

pub async fn detail(auth: &AuthState, headers: &HeaderMap, id: &str) -> Result<Value, StatusCode> {
    let actor = auth.authenticate(headers).await?;
    let row = query(sqlx::AssertSqlSafe(format!(
        "SELECT {TRACK_COLUMNS} FROM music_tracks t JOIN libraries l ON l.id=t.library_id \
         WHERE t.id=? AND t.available=1 AND t.root_snapshot=l.root"
    )))
    .bind(&actor.user.id)
    .bind(id)
    .fetch_optional(&auth.store.pool)
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
    .ok_or(StatusCode::NOT_FOUND)?;
    allowed_actor(auth, &actor, &row.get::<String, _>("library_id")).await?;
    Ok(track_json(&row))
}

/// Tracks the account marked with a heart, the latest first, for its automatic playlist.
pub(crate) async fn favorites(
    auth: &AuthState,
    actor: &crate::auth::Authenticated,
) -> Result<Vec<Value>, StatusCode> {
    let rows = query(sqlx::AssertSqlSafe(format!(
        "SELECT {TRACK_COLUMNS} FROM music_favorites mine \
         JOIN music_tracks t ON t.id=mine.track_id \
         JOIN libraries l ON l.id=t.library_id \
         JOIN media_nodes n ON n.id=l.node_id \
         WHERE mine.user_id=? AND {MUSIC_ACCESS_WHERE} \
         ORDER BY mine.created_at DESC,t.id LIMIT 1000"
    )))
    .bind(&actor.user.id)
    .bind(&actor.user.id)
    .bind(&actor.user.id)
    .bind(actor.user.role.as_str())
    .bind(&actor.user.id)
    .bind("")
    .bind("")
    .fetch_all(&auth.store.pool)
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(rows.iter().map(track_json).collect())
}

async fn add_favorite(
    State(auth): State<AuthState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<StatusCode, StatusCode> {
    let actor = auth.authenticate(&headers).await?;
    auth.require_csrf(&headers, &actor)?;
    detail(&auth, &headers, &id).await?;
    query(
        "INSERT INTO music_favorites(user_id,track_id,created_at) VALUES(?,?,?) \
         ON CONFLICT(user_id,track_id) DO NOTHING",
    )
    .bind(&actor.user.id)
    .bind(&id)
    .bind(media_contracts::protocol::unix_now())
    .execute(&auth.store.pool)
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn remove_favorite(
    State(auth): State<AuthState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<StatusCode, StatusCode> {
    let actor = auth.authenticate(&headers).await?;
    auth.require_csrf(&headers, &actor)?;
    query("DELETE FROM music_favorites WHERE user_id=? AND track_id=?")
        .bind(&actor.user.id)
        .bind(&id)
        .execute(&auth.store.pool)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn read_detail(
    State(auth): State<AuthState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<Value>, StatusCode> {
    Ok(Json(detail(&auth, &headers, &id).await?))
}
async fn lyrics(
    State(auth): State<AuthState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<Value>, StatusCode> {
    detail(&auth, &headers, &id).await?;
    let text: String = query_scalar("SELECT lyrics FROM music_tracks WHERE id=?")
        .bind(&id)
        .fetch_one(&auth.store.pool)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let provenance: Option<(String, String, String)> = query_as(
        "SELECT extension_id, provider_id, value_json FROM automatic_metadata_provenance WHERE work_id=? AND field_name='lyrics'"
    ).bind(&id).fetch_optional(&auth.store.pool).await.map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let provider = provenance.filter(|(_, _, value)| {
        !text.is_empty()
            && serde_json::from_str::<String>(value).ok().as_deref() == Some(text.as_str())
    });
    let source = if text.is_empty() {
        "unavailable"
    } else if provider.is_some() {
        "extension"
    } else {
        "library"
    };
    Ok(Json(
        json!({"text": text, "source": source, "provenance": provider.map(|(extension, id, _)| json!({"extensionId": extension, "providerId": id}))}),
    ))
}
/// Music libraries `l` an account can read; binds its id, its role, then its id again.
const MUSIC_LIBRARY_ACCESS: &str = "FROM libraries l \
    JOIN media_nodes n ON n.id=l.node_id \
    WHERE l.kind='music' AND l.enabled=1 AND n.status!='revoked' \
    AND NOT EXISTS(SELECT 1 FROM effective_parental_policies policy WHERE policy.user_id=? \
    AND policy.allow_unrated=0) AND ((?='administrator' AND NOT EXISTS(SELECT 1 \
    FROM libraries hx LEFT JOIN library_folders hxf ON hxf.library_id=hx.id \
    AND hxf.active=1 LEFT JOIN libraries hxp ON hxp.id=hxf.parent_id WHERE hx.id=l.id \
    AND COALESCE(hxp.options_json,hx.options_json) LIKE '%adminAccess__false%')) \
    OR EXISTS(SELECT 1 FROM effective_library_permissions p WHERE p.library_id=l.id \
    AND p.user_id=?))";

async fn allowed(auth: &AuthState, headers: &HeaderMap, library: &str) -> Result<(), StatusCode> {
    let actor = auth.authenticate(headers).await?;
    allowed_actor(auth, &actor, library).await
}
async fn allowed_actor(
    auth: &AuthState,
    actor: &crate::auth::Authenticated,
    library: &str,
) -> Result<(), StatusCode> {
    let exists: i64 = query_scalar(sqlx::AssertSqlSafe(format!(
        "SELECT COUNT(*) {MUSIC_LIBRARY_ACCESS} AND l.id=?"
    )))
    .bind(&actor.user.id)
    .bind(actor.user.role.as_str())
    .bind(&actor.user.id)
    .bind(library)
    .fetch_one(&auth.store.pool)
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    if exists == 0 {
        Err(StatusCode::FORBIDDEN)
    } else {
        Ok(())
    }
}
static MUSIC_FTS_SCOPES: std::sync::OnceLock<
    std::sync::Mutex<std::collections::HashMap<u64, bool>>,
> = std::sync::OnceLock::new();

async fn has_music_tracks_fts(store: &IdentityStore) -> bool {
    let map = MUSIC_FTS_SCOPES.get_or_init(Default::default);
    if let Ok(guard) = map.lock()
        && let Some(&cached) = guard.get(&store.cache_scope)
    {
        return cached;
    }
    let is_sqlite = store
        .pool
        .acquire()
        .await
        .is_ok_and(|conn| conn.backend_name() == "SQLite");
    let has_fts = if is_sqlite {
        query_scalar::<_, i64>(
            "SELECT CAST(CASE WHEN EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='music_tracks_fts') THEN 1 ELSE 0 END AS BIGINT)",
        )
        .fetch_one(&store.pool)
        .await
        .unwrap_or(0)
            != 0
    } else {
        false
    };
    if let Ok(mut guard) = map.lock() {
        if guard.len() >= 256 {
            guard.clear();
        }
        guard.insert(store.cache_scope, has_fts);
    }
    has_fts
}

#[derive(Default, Deserialize)]
struct Filter {
    library: Option<String>,
    q: Option<String>,
    album: Option<String>,
    artist: Option<String>,
    /// Only the titles the account marked with a heart.
    #[serde(default)]
    favorite: bool,
    /// Draws an order at random; the same seed always gives the same one, page after page.
    seed: Option<String>,
    offset: Option<i64>,
    limit: Option<i64>,
}

/// Sort key drawn from the random digits of a track id (a UUID v4) picked according to `seed`.
/// Plain SQL understood by both engines, unlike a seeded `random()`.
fn shuffled(id: &str, seed: &str) -> String {
    use sha2::{Digest, Sha256};
    // 1-based positions of random digits, past the first group: the smallest id of an album or an
    // artist would otherwise favour the large ones.
    let mut positions: Vec<usize> = [10..=13, 16..=18, 21..=23, 25..=36]
        .into_iter()
        .flatten()
        .collect();
    let digest = Sha256::digest(seed.as_bytes());
    (0..8)
        .map(|index| {
            let drawn = positions.swap_remove(usize::from(digest[index]) % positions.len());
            format!("substr({id},{drawn},1)")
        })
        .collect::<Vec<_>>()
        .join("||")
}

fn valid_seed(seed: &Option<String>) -> bool {
    seed.as_ref().is_none_or(|seed| seed.len() <= 64)
}

const MUSIC_ACCESS_WHERE: &str = "t.available=1 AND t.root_snapshot=l.root AND l.kind='music' AND l.enabled=1 \
    AND n.status!='revoked' AND NOT EXISTS(SELECT 1 FROM effective_parental_policies policy \
    WHERE policy.user_id=? AND policy.allow_unrated=0) AND ((?='administrator' \
    AND NOT EXISTS(SELECT 1 FROM libraries hx LEFT JOIN library_folders hxf \
    ON hxf.library_id=hx.id AND hxf.active=1 LEFT JOIN libraries hxp \
    ON hxp.id=hxf.parent_id WHERE hx.id=l.id \
    AND COALESCE(hxp.options_json,hx.options_json) LIKE '%adminAccess__false%')) \
    OR EXISTS(SELECT 1 FROM effective_library_permissions p WHERE p.library_id=l.id \
    AND p.user_id=?)) AND (?='' OR COALESCE((SELECT f.parent_id FROM library_folders f \
    WHERE f.library_id=l.id AND f.active=1),l.id)=?)";

fn like_pattern(q: &str) -> String {
    format!(
        "%{}%",
        q.replace('\\', "\\\\")
            .replace('%', "\\%")
            .replace('_', "\\_")
    )
}
async fn list(
    State(auth): State<AuthState>,
    headers: HeaderMap,
    Query(filter): Query<Filter>,
) -> Result<Json<Value>, StatusCode> {
    let actor = auth.authenticate(&headers).await?;
    let limit = filter.limit.unwrap_or(100);
    let offset = filter.offset.unwrap_or(0);
    if !(1..=200).contains(&limit)
        || offset < 0
        || !valid_seed(&filter.seed)
        || filter.q.as_ref().is_some_and(|q| q.len() > 256)
        || filter.album.as_ref().is_some_and(|a| a.len() > 512)
        || filter.artist.as_ref().is_some_and(|a| a.len() > 512)
    {
        return Err(StatusCode::BAD_REQUEST);
    }

    let library = filter.library.unwrap_or_default();
    if library.len() > 128 {
        return Err(StatusCode::BAD_REQUEST);
    }
    let album_filter = filter.album.unwrap_or_default();
    let artist_filter = filter.artist.unwrap_or_default();
    let q_clean = filter.q.unwrap_or_default().trim().to_lowercase();
    let use_fts = !q_clean.is_empty()
        && q_clean.chars().count() >= 3
        && has_music_tracks_fts(&auth.store).await;
    let search_bind = if q_clean.is_empty() {
        None
    } else if use_fts {
        Some(format!("\"{}\"", q_clean.replace('"', "\"\"")))
    } else {
        Some(like_pattern(&q_clean))
    };
    let search_clause = if q_clean.is_empty() {
        ""
    } else if use_fts {
        " AND t.id IN (SELECT track_id FROM music_tracks_fts WHERE music_tracks_fts.search_text MATCH ?)"
    } else {
        " AND lower(t.title || ' ' || t.artist || ' ' || t.album || ' ' || t.album_artist) LIKE ? ESCAPE '\\'"
    };
    let favorite_clause = if filter.favorite {
        " AND EXISTS(SELECT 1 FROM music_favorites f WHERE f.track_id=t.id AND f.user_id=?)"
    } else {
        ""
    };
    let count_sql = format!(
        "SELECT COUNT(*) \
            FROM music_tracks t \
            JOIN libraries l ON l.id=t.library_id \
            JOIN media_nodes n ON n.id=l.node_id \
            WHERE {MUSIC_ACCESS_WHERE} \
            AND (?='' OR t.album=?) \
            AND (?='' OR (CASE WHEN t.album_artist!='' THEN t.album_artist ELSE t.artist END)=?){search_clause}{favorite_clause}"
    );
    let mut count_q = query_scalar(sqlx::AssertSqlSafe(count_sql))
        .bind(&actor.user.id)
        .bind(actor.user.role.as_str())
        .bind(&actor.user.id)
        .bind(&library)
        .bind(&library)
        .bind(&album_filter)
        .bind(&album_filter)
        .bind(&artist_filter)
        .bind(&artist_filter);
    if let Some(ref bind_val) = search_bind {
        count_q = count_q.bind(bind_val);
    }
    if filter.favorite {
        count_q = count_q.bind(&actor.user.id);
    }
    let total: i64 = count_q
        .fetch_one(&auth.store.pool)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    if total == 0 || offset >= total {
        return Ok(Json(
            json!({"items":[],"total":total,"offset":offset,"limit":limit}),
        ));
    }
    let order = match &filter.seed {
        Some(seed) => format!("{},t.id", shuffled("t.id", seed)),
        // Latest heart first.
        None if filter.favorite => "(SELECT f.created_at FROM music_favorites f \
            WHERE f.track_id=t.id AND f.user_id=?) DESC,t.id"
            .into(),
        None => "t.album_artist,t.album,t.disc_number,t.track_number,t.title,t.id".into(),
    };
    let rows_sql = format!(
        "SELECT {TRACK_COLUMNS} \
            FROM music_tracks t \
            JOIN libraries l ON l.id=t.library_id \
            JOIN media_nodes n ON n.id=l.node_id \
            WHERE {MUSIC_ACCESS_WHERE} \
            AND (?='' OR t.album=?) \
            AND (?='' OR (CASE WHEN t.album_artist!='' THEN t.album_artist ELSE t.artist END)=?){search_clause}{favorite_clause} \
            ORDER BY {order} \
            LIMIT ? OFFSET ?"
    );
    let mut rows_q = query(sqlx::AssertSqlSafe(rows_sql))
        .bind(&actor.user.id)
        .bind(&actor.user.id)
        .bind(actor.user.role.as_str())
        .bind(&actor.user.id)
        .bind(&library)
        .bind(&library)
        .bind(&album_filter)
        .bind(&album_filter)
        .bind(&artist_filter)
        .bind(&artist_filter);
    if let Some(bind_val) = search_bind {
        rows_q = rows_q.bind(bind_val);
    }
    if filter.favorite {
        rows_q = rows_q.bind(&actor.user.id);
    }
    if filter.favorite && filter.seed.is_none() {
        rows_q = rows_q.bind(&actor.user.id);
    }
    let rows = rows_q
        .bind(limit)
        .bind(offset)
        .fetch_all(&auth.store.pool)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let items: Vec<Value> = rows.iter().map(track_json).collect();
    Ok(Json(
        json!({"items":items,"total":total,"offset":offset,"limit":limit}),
    ))
}

async fn list_albums(
    State(auth): State<AuthState>,
    headers: HeaderMap,
    Query(filter): Query<Filter>,
) -> Result<Json<Value>, StatusCode> {
    let actor = auth.authenticate(&headers).await?;
    let limit = filter.limit.unwrap_or(100);
    let offset = filter.offset.unwrap_or(0);
    if !(1..=200).contains(&limit)
        || offset < 0
        || !valid_seed(&filter.seed)
        || filter.q.as_ref().is_some_and(|q| q.len() > 256)
        || filter.artist.as_ref().is_some_and(|a| a.len() > 512)
    {
        return Err(StatusCode::BAD_REQUEST);
    }
    let library = filter.library.unwrap_or_default();
    if library.len() > 128 {
        return Err(StatusCode::BAD_REQUEST);
    }
    let artist_filter = filter.artist.unwrap_or_default();
    let q_clean = filter.q.unwrap_or_default().trim().to_lowercase();
    let use_fts = !q_clean.is_empty()
        && q_clean.chars().count() >= 3
        && has_music_tracks_fts(&auth.store).await;
    let search_bind = if q_clean.is_empty() {
        None
    } else if use_fts {
        Some(format!("\"{}\"", q_clean.replace('"', "\"\"")))
    } else {
        Some(like_pattern(&q_clean))
    };
    let search_clause = if q_clean.is_empty() {
        ""
    } else if use_fts {
        " AND t.id IN (SELECT track_id FROM music_tracks_fts WHERE music_tracks_fts.search_text MATCH ?)"
    } else {
        " AND lower(t.album || ' ' || t.album_artist || ' ' || t.artist) LIKE ? ESCAPE '\\'"
    };
    let order = match &filter.seed {
        Some(seed) => format!("{},MIN(t.id)", shuffled("MIN(t.id)", seed)),
        None => "group_artist,t.album".into(),
    };
    let rows_sql = format!(
        "SELECT CASE WHEN t.album_artist!='' THEN t.album_artist ELSE t.artist END AS group_artist, \
        t.album, COUNT(*) AS track_count, COALESCE(SUM(t.duration), 0.0) AS total_duration, \
        MAX(CASE WHEN t.cover_path IS NOT NULL THEN t.id || ' ' || t.cover_path ELSE NULL END) AS group_cover, \
        CAST(COUNT(*) OVER() AS BIGINT) AS total_count \
        FROM music_tracks t JOIN libraries l ON l.id=t.library_id JOIN media_nodes n ON n.id=l.node_id \
        WHERE {MUSIC_ACCESS_WHERE} AND t.album!='' \
        AND (?='' OR (CASE WHEN t.album_artist!='' THEN t.album_artist ELSE t.artist END)=?){search_clause} \
        GROUP BY CASE WHEN t.album_artist!='' THEN t.album_artist ELSE t.artist END, t.album \
        ORDER BY {order} LIMIT ? OFFSET ?"
    );
    let mut rows_q = query(sqlx::AssertSqlSafe(rows_sql))
        .bind(&actor.user.id)
        .bind(actor.user.role.as_str())
        .bind(&actor.user.id)
        .bind(&library)
        .bind(&library)
        .bind(&artist_filter)
        .bind(&artist_filter);
    if let Some(ref bind_val) = search_bind {
        rows_q = rows_q.bind(bind_val);
    }
    let rows = rows_q
        .bind(limit)
        .bind(offset)
        .fetch_all(&auth.store.pool)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let total: i64 = if let Some(first) = rows.first() {
        first.get("total_count")
    } else if offset > 0 {
        let count_sql = format!(
            "SELECT COUNT(*) FROM (SELECT 1 FROM music_tracks t JOIN libraries l ON l.id=t.library_id \
            JOIN media_nodes n ON n.id=l.node_id WHERE {MUSIC_ACCESS_WHERE} AND t.album!='' \
            AND (?='' OR (CASE WHEN t.album_artist!='' THEN t.album_artist ELSE t.artist END)=?){search_clause} \
            GROUP BY CASE WHEN t.album_artist!='' THEN t.album_artist ELSE t.artist END, t.album) sub"
        );
        let mut count_q = query_scalar(sqlx::AssertSqlSafe(count_sql))
            .bind(&actor.user.id)
            .bind(actor.user.role.as_str())
            .bind(&actor.user.id)
            .bind(&library)
            .bind(&library)
            .bind(&artist_filter)
            .bind(&artist_filter);
        if let Some(ref bind_val) = search_bind {
            count_q = count_q.bind(bind_val);
        }
        count_q
            .fetch_one(&auth.store.pool)
            .await
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
    } else {
        0
    };
    let items: Vec<Value> = rows
        .into_iter()
        .map(|r| {
            let cover_url = r
                .get::<Option<String>, _>("group_cover")
                .and_then(|cover| cover.split_once(' ').map(|(id, path)| cover_url(id, path)));
            json!({
                "album": r.get::<String, _>("album"),
                "albumArtist": r.get::<String, _>("group_artist"),
                "trackCount": r.get::<i64, _>("track_count"),
                "totalDuration": r.get::<f64, _>("total_duration"),
                "coverUrl": cover_url,
            })
        })
        .collect();
    Ok(Json(
        json!({"items":items,"total":total,"offset":offset,"limit":limit}),
    ))
}

async fn list_artists(
    State(auth): State<AuthState>,
    headers: HeaderMap,
    Query(filter): Query<Filter>,
) -> Result<Json<Value>, StatusCode> {
    let actor = auth.authenticate(&headers).await?;
    let limit = filter.limit.unwrap_or(100);
    let offset = filter.offset.unwrap_or(0);
    if !(1..=200).contains(&limit)
        || offset < 0
        || !valid_seed(&filter.seed)
        || filter.q.as_ref().is_some_and(|q| q.len() > 256)
        || filter.artist.as_ref().is_some_and(|a| a.len() > 512)
    {
        return Err(StatusCode::BAD_REQUEST);
    }
    let library = filter.library.unwrap_or_default();
    if library.len() > 128 {
        return Err(StatusCode::BAD_REQUEST);
    }
    let artist_filter = filter.artist.unwrap_or_default();
    let q_clean = filter.q.unwrap_or_default().trim().to_lowercase();
    let use_fts = !q_clean.is_empty()
        && q_clean.chars().count() >= 3
        && has_music_tracks_fts(&auth.store).await;
    let search_bind = if q_clean.is_empty() {
        None
    } else if use_fts {
        Some(format!("\"{}\"", q_clean.replace('"', "\"\"")))
    } else {
        Some(like_pattern(&q_clean))
    };
    let search_clause = if q_clean.is_empty() {
        ""
    } else if use_fts {
        " AND t.id IN (SELECT track_id FROM music_tracks_fts WHERE music_tracks_fts.search_text MATCH ?)"
    } else {
        " AND lower(CASE WHEN t.album_artist!='' THEN t.album_artist ELSE t.artist END) LIKE ? ESCAPE '\\'"
    };
    let order = match &filter.seed {
        Some(seed) => format!("{},MIN(t.id)", shuffled("MIN(t.id)", seed)),
        None => "group_artist".into(),
    };
    let rows_sql = format!(
        "SELECT CASE WHEN t.album_artist!='' THEN t.album_artist ELSE t.artist END AS group_artist, \
        COUNT(DISTINCT CASE WHEN t.album!='' THEN t.album END) AS album_count, \
        COUNT(*) AS track_count, \
        MAX(CASE WHEN t.cover_path IS NOT NULL THEN t.id || ' ' || t.cover_path ELSE NULL END) AS group_cover, \
        CAST(COUNT(*) OVER() AS BIGINT) AS total_count \
        FROM music_tracks t JOIN libraries l ON l.id=t.library_id JOIN media_nodes n ON n.id=l.node_id \
        WHERE {MUSIC_ACCESS_WHERE} \
        AND {GROUP_ARTIST}!='' AND (?='' OR {GROUP_ARTIST}=?){search_clause} \
        GROUP BY CASE WHEN t.album_artist!='' THEN t.album_artist ELSE t.artist END \
        ORDER BY {order} LIMIT ? OFFSET ?"
    );
    let mut rows_q = query(sqlx::AssertSqlSafe(rows_sql))
        .bind(&actor.user.id)
        .bind(actor.user.role.as_str())
        .bind(&actor.user.id)
        .bind(&library)
        .bind(&library)
        .bind(&artist_filter)
        .bind(&artist_filter);
    if let Some(ref bind_val) = search_bind {
        rows_q = rows_q.bind(bind_val);
    }
    let rows = rows_q
        .bind(limit)
        .bind(offset)
        .fetch_all(&auth.store.pool)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let total: i64 = if let Some(first) = rows.first() {
        first.get("total_count")
    } else if offset > 0 {
        let count_sql = format!(
            "SELECT COUNT(*) FROM (SELECT 1 FROM music_tracks t JOIN libraries l ON l.id=t.library_id \
            JOIN media_nodes n ON n.id=l.node_id WHERE {MUSIC_ACCESS_WHERE} \
            AND {GROUP_ARTIST}!='' AND (?='' OR {GROUP_ARTIST}=?){search_clause} \
            GROUP BY CASE WHEN t.album_artist!='' THEN t.album_artist ELSE t.artist END) sub"
        );
        let mut count_q = query_scalar(sqlx::AssertSqlSafe(count_sql))
            .bind(&actor.user.id)
            .bind(actor.user.role.as_str())
            .bind(&actor.user.id)
            .bind(&library)
            .bind(&library)
            .bind(&artist_filter)
            .bind(&artist_filter);
        if let Some(ref bind_val) = search_bind {
            count_q = count_q.bind(bind_val);
        }
        count_q
            .fetch_one(&auth.store.pool)
            .await
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
    } else {
        0
    };
    let names: Vec<String> = rows.iter().map(|row| row.get("group_artist")).collect();
    let (pictures, pictures_pending) = artists::pictures(&auth, &actor.user.id, &names).await?;
    let items: Vec<Value> = rows
        .into_iter()
        .map(|r| {
            let cover_url = r
                .get::<Option<String>, _>("group_cover")
                .and_then(|cover| cover.split_once(' ').map(|(id, path)| cover_url(id, path)));
            let artist: String = r.get("group_artist");
            json!({
                "imageUrl": pictures.get(&artist),
                "artist": artist,
                "albumCount": r.get::<i64, _>("album_count"),
                "trackCount": r.get::<i64, _>("track_count"),
                "coverUrl": cover_url,
            })
        })
        .collect();
    Ok(Json(
        json!({"items":items,"total":total,"offset":offset,"limit":limit,"picturesPending":pictures_pending}),
    ))
}
async fn cover(
    State(auth): State<AuthState>,
    Path(id): Path<String>,
    request: Request,
) -> Result<Response, StatusCode> {
    let actor = auth.authenticate(request.headers()).await?;
    let preview_width = media_node::image_preview_width(request.uri().query())
        .map_err(|_| StatusCode::BAD_REQUEST)?;
    let row = query("SELECT t.*,l.root,l.node_id FROM music_tracks t JOIN libraries l ON l.id=t.library_id WHERE t.id=? AND t.available=1 AND t.root_snapshot=l.root")
        .bind(id)
        .fetch_optional(&auth.store.pool)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
        .ok_or(StatusCode::NOT_FOUND)?;
    allowed_actor(&auth, &actor, &row.get::<String, _>("library_id")).await?;
    let cover_path: String = row
        .get::<Option<String>, _>("cover_path")
        .ok_or(StatusCode::NOT_FOUND)?;
    let cover_mime: String = row
        .get::<Option<String>, _>("cover_mime")
        .unwrap_or_else(|| "image/jpeg".into());
    if let Some(sha256) = cover_path.strip_prefix("asset:") {
        return auth
            .store
            .assets
            .response_after_authorization(sha256, request.headers())
            .await
            .map_err(|error| match error {
                crate::assets::AssetError::NotFound => StatusCode::NOT_FOUND,
                _ => StatusCode::INTERNAL_SERVER_ERROR,
            });
    }
    let node_id = row.get::<String, _>("node_id");
    if node_id != "local" {
        let node = crate::nodes::load_node(&auth.store, &node_id)
            .await
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
            .ok_or(StatusCode::SERVICE_UNAVAILABLE)?;
        let id = row.get::<String, _>("id");
        return Ok(crate::nodes::relay_from_remote_node(
            &auth.store,
            &node,
            &format!("/internal/v1/node/assets/{id}/content"),
            request,
        )
        .await);
    }
    let opened = media_node::OpenedFile::open_in_root(
        DiskPath::new(&row.get::<String, _>("root")),
        DiskPath::new(&cover_path),
    )
    .await
    .map_err(|_| StatusCode::NOT_FOUND)?;
    if let Some(expected_size) = row.get::<Option<i64>, _>("cover_size")
        && opened.size() != expected_size as u64
    {
        return Err(StatusCode::CONFLICT);
    }
    if let Some(width) = preview_width {
        let etag = format!(
            "\"cover-v1-{}-{:x}-{width}\"",
            opened.modified_ns(),
            opened.size()
        );
        if let Ok(response) = media_node::serve_image_preview(
            &opened,
            request.method(),
            request.headers(),
            width,
            &etag,
        )
        .await
        {
            return Ok(response.map(axum::body::Body::new));
        }
    }
    let response = media_node::serve_opened(opened, &request, &cover_mime)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(response.map(axum::body::Body::new))
}

async fn content(
    State(auth): State<AuthState>,
    Path(id): Path<String>,
    request: Request,
) -> Result<Response, StatusCode> {
    auth.authenticate(request.headers()).await?;
    let row=query("SELECT t.*,l.root,l.node_id FROM music_tracks t JOIN libraries l ON l.id=t.library_id WHERE t.id=? AND t.available=1 AND t.root_snapshot=l.root").bind(id).fetch_optional(&auth.store.pool).await.map_err(|_|StatusCode::INTERNAL_SERVER_ERROR)?.ok_or(StatusCode::NOT_FOUND)?;
    allowed(
        &auth,
        request.headers(),
        &row.get::<String, _>("library_id"),
    )
    .await?;
    let node_id = row.get::<String, _>("node_id");
    if request.uri().path().ends_with("/download") {
        let actor = auth.authenticate(request.headers()).await?;
        // Native applications only (see `permissions::require_media`).
        if !actor.bearer
            || !crate::user_media_policy::can_download(&auth.store, &actor.user.id).await?
        {
            return Err(StatusCode::FORBIDDEN);
        }
    }
    if node_id != "local" {
        let node = crate::nodes::load_node(&auth.store, &node_id)
            .await
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
            .ok_or(StatusCode::SERVICE_UNAVAILABLE)?;
        let id = row.get::<String, _>("id");
        return Ok(crate::nodes::relay_from_remote_node(
            &auth.store,
            &node,
            &format!("/internal/v1/node/assets/{id}/content"),
            request,
        )
        .await);
    }
    let opened = media_node::OpenedFile::open_in_root(
        DiskPath::new(&row.get::<String, _>("root")),
        DiskPath::new(&row.get::<String, _>("relative_path")),
    )
    .await
    .map_err(|_| StatusCode::NOT_FOUND)?;
    if opened.size() != row.get::<i64, _>("size") as u64
        || opened.modified_ns() != row.get::<String, _>("modified_ns")
    {
        return Err(StatusCode::CONFLICT);
    }
    let response = media_node::serve_opened(opened, &request, &row.get::<String, _>("mime"))
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(response.map(axum::body::Body::new))
}
pub async fn scan(
    store: &IdentityStore,
    library: &str,
    root: &DiskPath,
    cancel: &AtomicBool,
) -> Result<usize, Box<dyn std::error::Error + Send + Sync>> {
    scan_fenced(store, library, root, cancel, None).await
}
pub(crate) async fn scan_fenced(
    store: &IdentityStore,
    library: &str,
    root: &DiskPath,
    cancel: &AtomicBool,
    run: Option<&str>,
) -> Result<usize, Box<dyn std::error::Error + Send + Sync>> {
    let (configured_root, patterns): (String, String) =
        query_as("SELECT root,excluded_patterns FROM libraries WHERE id=?")
            .bind(library)
            .fetch_one(&store.pool)
            .await?;
    let root_str = root.to_str().unwrap_or("");
    let configured_clean = configured_root
        .strip_prefix(r"\\?\")
        .unwrap_or(&configured_root);
    let root_clean = root_str.strip_prefix(r"\\?\").unwrap_or(root_str);
    let root_snapshot = if configured_root == root_str
        || DiskPath::new(&configured_root) == root
        || configured_clean == root_clean
        || DiskPath::new(configured_clean) == DiskPath::new(root_clean)
    {
        configured_root
    } else {
        root.to_string_lossy().into_owned()
    };
    let patterns: Vec<String> = patterns
        .split([',', ';', '\n', '\r'])
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(str::to_owned)
        .collect();
    let scan = run
        .map(str::to_owned)
        .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
    let fenced = run.is_some();
    // Not reused: a corrected title (the row no longer holds the file's own tags), and a cover
    // missing from the asset store (only the file still has it).
    let cached_rows = query(
        "SELECT relative_path,size,modified_ns,title,artist,album,album_artist,track_number,disc_number,duration,codec,mime,cover_path,cover_size,cover_mime \
        FROM music_tracks WHERE library_id=? AND root_snapshot=? AND available=1 AND lyrics='' \
        AND NOT EXISTS(SELECT 1 FROM music_track_edits e WHERE e.track_id=music_tracks.id) \
        AND (cover_path IS NULL OR cover_path NOT LIKE 'asset:%' \
        OR EXISTS(SELECT 1 FROM assets a WHERE a.sha256=substr(cover_path,7)))",
    )
    .bind(library)
    .bind(&root_snapshot)
    .fetch_all(&store.pool)
    .await?;
    let mut scan_cache = HashMap::with_capacity(cached_rows.len());
    for row in cached_rows {
        let rel: String = row.get("relative_path");
        scan_cache.insert(
            rel,
            media_node::music::CachedMusicTrack {
                size: row.get::<i64, _>("size").max(0) as u64,
                modified_ns: row.get("modified_ns"),
                title: row.get("title"),
                artist: row.get("artist"),
                album: row.get("album"),
                album_artist: row.get("album_artist"),
                track_number: row.get("track_number"),
                disc_number: row.get("disc_number"),
                duration: row.get("duration"),
                codec: row.get("codec"),
                mime: row.get("mime"),
                cover_path: row.get("cover_path"),
                cover_size: row
                    .get::<Option<i64>, _>("cover_size")
                    .map(|s| s.max(0) as u64),
                cover_mime: row.get("cover_mime"),
            },
        );
    }
    const SCAN_BATCH_SIZE: usize = 250;
    let pending = std::sync::Arc::new(tokio::sync::Mutex::new(Vec::with_capacity(SCAN_BATCH_SIZE)));
    let mut seen = std::collections::HashSet::new();
    let count = media_node::music::scan_with_exclusions_and_cache(
        root,
        cancel,
        &patterns,
        &scan_cache,
        |track| {
            seen.insert(track.relative_path.clone());
            let store = store.clone();
            let library = library.to_owned();
            let root = root_snapshot.clone();
            let scan = scan.clone();
            let pending = pending.clone();
            async move {
                let batch = {
                    let mut guard = pending.lock().await;
                    guard.push(track);
                    if guard.len() >= SCAN_BATCH_SIZE {
                        Some(std::mem::take(&mut *guard))
                    } else {
                        None
                    }
                };
                if let Some(batch) = batch {
                    flush_tracks(&store, &library, &root, &scan, fenced, batch).await?;
                }
                Ok(())
            }
        },
    )
    .await?;
    let remaining = {
        let mut guard = pending.lock().await;
        std::mem::take(&mut *guard)
    };
    if !remaining.is_empty() {
        flush_tracks(store, library, &root_snapshot, &scan, fenced, remaining).await?;
    }
    let _effects = crate::task_engine::EFFECT_GATE.lock().await;
    if cancel.load(std::sync::atomic::Ordering::Acquire) {
        return Err("Music scan interrupted".into());
    }
    // Tracks are published one by one; the sweep of tracks this scan did not see and the
    // snapshot are one transaction, fenced inside it: a stale attempt never hides the tracks
    // published by a newer one.
    let mut conn = store.pool.acquire().await?;
    let mut tx = if fenced {
        let attempt = crate::inventory::ScanAttempt {
            library_id: library,
            node_id: "local",
            scan_id: &scan,
        };
        let (tx, hold) = crate::inventory::fence::begin(
            &mut conn,
            attempt,
            crate::inventory::fence::Effect::Publish,
            store.instance_id(),
            media_contracts::protocol::unix_now(),
        )
        .await?;
        if hold == crate::inventory::fence::Hold::Lost {
            tx.rollback().await?;
            return Err("Music scan interrupted".into());
        }
        tx
    } else {
        crate::database::begin_write(&mut conn).await?
    };
    // Unchanged tracks keep the `scan_id` of the scan that wrote them: what is gone is what this
    // one did not see.
    let available: Vec<(String, String, String)> = query_as(
        "SELECT id,root_snapshot,relative_path FROM music_tracks WHERE library_id=? AND available=1",
    )
    .bind(library)
    .fetch_all(&mut *tx)
    .await?;
    for (id, track_root, path) in available {
        if track_root != root_snapshot || !seen.contains(&path) {
            query("UPDATE music_tracks SET available=0 WHERE id=?")
                .bind(id)
                .execute(&mut *tx)
                .await?;
        }
    }
    crate::automation::emit_music_snapshot(&mut tx, library, media_contracts::protocol::unix_now())
        .await?;
    crate::database::commit(tx).await?;
    Ok(count)
}

async fn prepare_track(
    store: &IdentityStore,
    mut track: media_node::music::MusicTrack,
) -> std::io::Result<media_node::music::MusicTrack> {
    if track.lyrics.len() > 32768 {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "lyrics exceed snapshot limit",
        ));
    }
    if track.cover_path.is_none()
        && let Some(b64) = track.cover_bytes_b64.take()
        && b64.len() <= 3 * 1024 * 1024
        && let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(&b64)
        && !bytes.is_empty()
        && bytes.len() <= 2 * 1024 * 1024
        && let Ok(format) = image::guess_format(&bytes)
    {
        let mime = match format {
            image::ImageFormat::Png => "image/png",
            image::ImageFormat::WebP => "image/webp",
            _ => "image/jpeg",
        };
        if let Ok(meta) = store.assets.put_bytes(&bytes, mime).await {
            track.cover_path = Some(format!("asset:{}", meta.sha256));
            track.cover_size = Some(bytes.len() as u64);
            track.cover_mime = Some(mime.to_owned());
        }
    }
    Ok(track)
}

/// Whether the catalogue already holds exactly this track. `kept_lyrics`: the lyrics an extension
/// supplied, which a file without lyrics does not erase.
async fn is_published(
    conn: &mut sqlx::AnyConnection,
    library: &str,
    root: &str,
    track: &media_node::music::MusicTrack,
    kept_lyrics: &str,
) -> std::io::Result<bool> {
    let row = query(
        "SELECT size,modified_ns,title,artist,album,album_artist,track_number,disc_number,duration,\
            codec,mime,lyrics,cover_path,cover_size,cover_modified_ns,cover_mime \
            FROM music_tracks \
            WHERE library_id=? AND root_snapshot=? AND relative_path=? AND available=1",
    )
    .bind(library)
    .bind(root)
    .bind(&track.relative_path)
    .fetch_optional(&mut *conn)
    .await
    .map_err(std::io::Error::other)?;
    let Some(row) = row else {
        return Ok(false);
    };
    let text = |column: &str| row.get::<String, _>(column);
    let optional = |column: &str| row.get::<Option<String>, _>(column);
    let number = |column: &str| row.get::<Option<i64>, _>(column);
    let lyrics = text("lyrics");
    Ok(row.get::<i64, _>("size") == track.size as i64
        && text("modified_ns") == track.modified_ns
        && text("title") == track.title
        && text("artist") == track.artist
        && text("album") == track.album
        && text("album_artist") == track.album_artist
        && number("track_number") == track.track_number
        && number("disc_number") == track.disc_number
        && row.get::<Option<f64>, _>("duration") == track.duration
        && text("codec") == track.codec
        && text("mime") == track.mime
        && (lyrics == track.lyrics || (track.lyrics.is_empty() && lyrics == kept_lyrics))
        && optional("cover_path") == track.cover_path
        && number("cover_size") == track.cover_size.map(|size| size as i64)
        && optional("cover_modified_ns") == track.cover_modified_ns
        && optional("cover_mime") == track.cover_mime)
}

/// `stamp` writes the scan on an unchanged track too: the scan of a remote Node, whose tracks
/// arrive one by one, finds the missing ones by it.
async fn upsert_track(
    conn: &mut sqlx::AnyConnection,
    library: &str,
    root: &str,
    scan: &str,
    mut track: media_node::music::MusicTrack,
    stamp: bool,
) -> std::io::Result<()> {
    edits::apply_to_scan(conn, library, root, &mut track).await?;
    // Preserve an externally supplied value only when its stored provenance still
    // describes the current text. The upsert rechecks this snapshot atomically.
    let cached: Option<(String, String)> = query_as("SELECT t.lyrics,p.value_json FROM music_tracks t JOIN automatic_metadata_provenance p ON p.work_id=t.id AND p.field_name='lyrics' WHERE t.library_id=? AND t.root_snapshot=? AND t.relative_path=?")
        .bind(library).bind(root).bind(&track.relative_path).fetch_optional(&mut *conn).await.map_err(std::io::Error::other)?;
    let (cached_text, cached_json) = cached
        .filter(|(text, value)| {
            !text.is_empty()
                && serde_json::from_str::<String>(value).ok().as_deref() == Some(text.as_str())
        })
        .unwrap_or_default();
    if !stamp && is_published(conn, library, root, &track, &cached_text).await? {
        return Ok(());
    }
    query(
        "INSERT INTO music_tracks(id,library_id,root_snapshot,relative_path,size,modified_ns,\
            title,artist,album,album_artist,track_number,disc_number,duration,codec,mime,scan_id,\
            available,lyrics,cover_path,cover_size,cover_modified_ns,cover_mime) \
            SELECT ?,id,?,?,?,?,?,?,?,?,?,?,?,?,?,?,1,?,?,?,?,? \
            FROM libraries \
            WHERE id=? AND root=? AND enabled=1 AND kind='music' \
            ON CONFLICT(library_id,root_snapshot,relative_path) DO UPDATE \
            SET size=excluded.size,modified_ns=excluded.modified_ns,title=excluded.title,\
            artist=excluded.artist,album=excluded.album,album_artist=excluded.album_artist,\
            track_number=excluded.track_number,disc_number=excluded.disc_number,\
            duration=excluded.duration,codec=excluded.codec,mime=excluded.mime,\
            scan_id=excluded.scan_id,available=1,lyrics=CASE WHEN excluded.lyrics='' \
            AND music_tracks.size=excluded.size AND music_tracks.modified_ns=excluded.modified_ns \
            AND music_tracks.title=excluded.title AND music_tracks.artist=excluded.artist \
            AND music_tracks.album=excluded.album AND music_tracks.lyrics=? AND EXISTS(SELECT 1 \
            FROM automatic_metadata_provenance p WHERE p.work_id=music_tracks.id \
            AND p.field_name='lyrics' AND p.value_json=?) THEN music_tracks.lyrics \
            ELSE excluded.lyrics \
            END,cover_path=excluded.cover_path,cover_size=excluded.cover_size,\
            cover_modified_ns=excluded.cover_modified_ns,cover_mime=excluded.cover_mime",
    )
    .bind(uuid::Uuid::new_v4().to_string())
    .bind(root)
    .bind(track.relative_path)
    .bind(track.size as i64)
    .bind(track.modified_ns)
    .bind(track.title)
    .bind(track.artist)
    .bind(track.album)
    .bind(track.album_artist)
    .bind(track.track_number)
    .bind(track.disc_number)
    .bind(track.duration)
    .bind(track.codec)
    .bind(track.mime)
    .bind(scan)
    .bind(track.lyrics)
    .bind(track.cover_path)
    .bind(track.cover_size.map(|s| s as i64))
    .bind(track.cover_modified_ns)
    .bind(track.cover_mime)
    .bind(library)
    .bind(root)
    .bind(cached_text)
    .bind(cached_json)
    .execute(&mut *conn)
    .await
    .map_err(std::io::Error::other)?;

    Ok(())
}

async fn flush_tracks(
    store: &IdentityStore,
    library: &str,
    root: &str,
    scan: &str,
    fenced: bool,
    tracks: Vec<media_node::music::MusicTrack>,
) -> std::io::Result<()> {
    let mut prepared = Vec::with_capacity(tracks.len());
    for track in tracks {
        prepared.push(prepare_track(store, track).await?);
    }
    let _effects = crate::task_engine::EFFECT_GATE.lock().await;
    if fenced && !crate::nodes::scan_run_authorized(store, library, "local", scan).await {
        return Err(std::io::Error::other("Scan attempt fenced"));
    }
    let mut conn = store.pool.acquire().await.map_err(std::io::Error::other)?;
    let mut tx = crate::database::begin_write(&mut conn)
        .await
        .map_err(std::io::Error::other)?;
    for track in prepared {
        upsert_track(&mut tx, library, root, scan, track, false).await?;
    }
    crate::database::commit(tx)
        .await
        .map_err(std::io::Error::other)?;
    Ok(())
}

pub async fn publish_track(
    store: &IdentityStore,
    library: &str,
    root: &str,
    scan: &str,
    track: media_node::music::MusicTrack,
) -> std::io::Result<()> {
    let track = prepare_track(store, track).await?;
    let mut conn = store.pool.acquire().await.map_err(std::io::Error::other)?;
    upsert_track(&mut conn, library, root, scan, track, true).await
}
