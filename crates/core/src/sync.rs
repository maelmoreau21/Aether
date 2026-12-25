//! What an account shares with another personal journal (Tavunote): watched, rating, favourite.
//!
//! The journal holds a key of the `sync:self` scope, granted by the device code the member approves
//! themselves. It opens these routes and nothing else: no playback, no account, no administration.
use crate::{
    api_keys::{SCOPE_SYNC, has_scope, resolve_bearer},
    auth::{AuthState, AuthUser, bearer_token, hash},
    database::{query, query_scalar},
};
use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Path, Query, State},
    http::{HeaderMap, StatusCode},
    routing::{get, put},
};
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::Row;

/// Links one account may hold at once; a journal that links again leaves its old one behind.
pub(crate) const MAX_LINKS: i64 = 20;
const MAX_PAGE: i64 = 500;
/// Where the end credits usually start, as the web player counts it.
const FINISHED: f64 = 0.85;
/// A film never probed has no known length, and a progress row needs one.
const UNKNOWN_DURATION: f64 = 1.0;

/// When it was last watched to the end, if known. The players keep a film "watched" while it is opened
/// again and save its position as they go: the date then says nothing until the end is reached again.
fn watched_at(row: &sqlx::any::AnyRow) -> Option<i64> {
    let watched = row.get::<Option<i64>, _>("watched") == Some(1);
    let position = row.get::<Option<f64>, _>("position_seconds")?;
    let duration = row.get::<Option<f64>, _>("duration_seconds")?;
    (watched && position >= duration * FINISHED)
        .then(|| row.get("updated_at"))
        .flatten()
}

pub fn router(auth: AuthState) -> Router {
    Router::new()
        .route("/api/v1/sync", get(describe).delete(unlink))
        .route("/api/v1/sync/library", get(library))
        .route("/api/v1/sync/works/{work}", put(write))
        .layer(DefaultBodyLimit::max(2048))
        .layer(tower_http::set_header::SetResponseHeaderLayer::overriding(
            axum::http::header::CACHE_CONTROL,
            axum::http::HeaderValue::from_static("private, no-store"),
        ))
        .with_state(auth)
}

fn internal(_: sqlx::Error) -> StatusCode {
    StatusCode::INTERNAL_SERVER_ERROR
}

/// The member behind a live link, checked again on every request.
async fn member(auth: &AuthState, headers: &HeaderMap) -> Result<(AuthUser, String), StatusCode> {
    let token = bearer_token(headers).ok_or(StatusCode::UNAUTHORIZED)?;
    let key = resolve_bearer(&auth.store.pool, token).await?;
    if !has_scope(&key.scopes, SCOPE_SYNC) {
        return Err(StatusCode::UNAUTHORIZED);
    }
    Ok((key.user, hash(token)))
}

/// Tells a journal what it is talking to, before any code is asked for.
async fn describe(State(auth): State<AuthState>) -> Result<Json<Value>, StatusCode> {
    let settings = crate::server_settings::load(&auth.store).await?;
    Ok(Json(
        json!({"product": "Aether", "sync": 1, "name": settings.server_name}),
    ))
}

async fn unlink(
    State(auth): State<AuthState>,
    headers: HeaderMap,
) -> Result<StatusCode, StatusCode> {
    let (_, key) = member(&auth, &headers).await?;
    query("DELETE FROM api_keys WHERE token_hash=?")
        .bind(key)
        .execute(&auth.store.pool)
        .await
        .map_err(internal)?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Page {
    #[serde(default)]
    after: String,
    limit: Option<i64>,
}

/// Every film, series and episode the member may see, with their own opinion. Copies grouped by the
/// catalogue share one identity: it can come back under several rows, always with the same state.
async fn library(
    State(auth): State<AuthState>,
    headers: HeaderMap,
    Query(page): Query<Page>,
) -> Result<Json<Value>, StatusCode> {
    let (user, _) = member(&auth, &headers).await?;
    let limit = page.limit.unwrap_or(MAX_PAGE);
    if !(1..=MAX_PAGE).contains(&limit) || page.after.len() > 200 {
        return Err(StatusCode::BAD_REQUEST);
    }
    // Works lead, in the order of their key: a page then costs a page. Joined the usual way, SQLite starts
    // from the libraries and sorts everything that is left, for each page; `CROSS JOIN` and `||''` stop it.
    let sql = format!(
        "SELECT w.id AS row_id,w.kind,COALESCE(json_extract(w.manual_json,'$.title'),w.title) AS title, \
                COALESCE(w.effective_year,w.year) AS year,w.external_ids_json,w.manual_json, \
                COALESCE(gm.group_id,w.id) AS work,COALESCE(sg.group_id,season.series_id) AS series, \
                season.season_number,ep.episode_number, \
                p.watched,p.updated_at,p.position_seconds,p.duration_seconds,f.favorite,f.rating \
         FROM inventory_works w \
         CROSS JOIN libraries l \
         JOIN media_nodes n ON n.id=l.node_id \
         LEFT JOIN media_group_members gm ON gm.work_id=w.id \
         LEFT JOIN inventory_episodes ep ON ep.work_id=w.id \
         LEFT JOIN inventory_seasons season ON season.id=ep.season_id \
         LEFT JOIN media_group_members sg ON sg.work_id=season.series_id \
         LEFT JOIN playback_progress p ON p.user_id=? AND p.work_id=COALESCE(gm.group_id,w.id) \
         LEFT JOIN work_feedback f ON f.user_id=? AND f.work_id=COALESCE(gm.group_id,w.id) \
         WHERE l.id=w.library_id AND w.kind||'' IN ('film','series','episode') AND w.id>? AND l.enabled=1 AND n.status!='revoked' \
           AND ((?='administrator' AND NOT EXISTS(SELECT 1 FROM libraries hx \
                LEFT JOIN library_folders hxf ON hxf.library_id=hx.id AND hxf.active=1 \
                LEFT JOIN libraries hxp ON hxp.id=hxf.parent_id WHERE hx.id=l.id \
                AND COALESCE(hxp.options_json,hx.options_json) LIKE '%adminAccess__false%')) \
             OR EXISTS(SELECT 1 FROM effective_library_permissions lp WHERE lp.library_id=l.id AND lp.user_id=?)) \
           AND {} \
         ORDER BY w.id LIMIT ?",
        crate::product::policy_sql()
    );
    let sql = crate::database::normalize_sql(&sql);
    let rows = sqlx::query(sqlx::AssertSqlSafe(sql))
        .bind(&user.id)
        .bind(&user.id)
        .bind(&page.after)
        .bind(user.role.as_str())
        .bind(&user.id)
        .bind(&user.id)
        .bind(limit)
        .fetch_all(&auth.store.pool)
        .await
        .map_err(internal)?;
    let next = (rows.len() as i64 == limit)
        .then(|| rows.last().map(|r| r.get::<String, _>("row_id")))
        .flatten();
    let items: Vec<Value> = rows
        .iter()
        .map(|r| {
            let watched = r.get::<Option<i64>, _>("watched") == Some(1);
            json!({
                "id": r.get::<String, _>("work"),
                "kind": r.get::<String, _>("kind"),
                "title": r.get::<String, _>("title"),
                "year": r.get::<Option<i64>, _>("year"),
                "ids": crate::consolidation::extract_external_ids_from_json(
                    &r.get::<String, _>("external_ids_json"),
                    r.get::<Option<String>, _>("manual_json").as_deref(),
                ),
                "series": r.get::<Option<String>, _>("series"),
                "season": r.get::<Option<i64>, _>("season_number"),
                "episode": r.get::<Option<i64>, _>("episode_number"),
                "watched": watched,
                "watchedAt": watched_at(r),
                "favorite": r.get::<Option<i64>, _>("favorite") == Some(1),
                "rating": r.get::<Option<f64>, _>("rating"),
            })
        })
        .collect();
    Ok(Json(json!({"items": items, "next": next})))
}

/// Only what changes: an absent field is left alone, so two devices never undo each other.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Change {
    watched: Option<bool>,
    /// When it was watched, in seconds; now if absent.
    watched_at: Option<i64>,
    favorite: Option<bool>,
    /// Half stars from 0.5 to 5; 0 removes the rating.
    rating: Option<f64>,
}

async fn write(
    State(auth): State<AuthState>,
    Path(work): Path<String>,
    headers: HeaderMap,
    Json(input): Json<Change>,
) -> Result<Json<Value>, StatusCode> {
    let (user, _) = member(&auth, &headers).await?;
    crate::feedback::accessible(&auth, &user, &work).await?;
    let half = |r: f64| r.is_finite() && (0.0..=5.0).contains(&r) && (r * 2.0).fract() == 0.0;
    if input.rating.is_some_and(|r| !half(r)) {
        return Err(StatusCode::UNPROCESSABLE_ENTITY);
    }
    let requested = work;
    let work = crate::product::canonical_work(&auth.store, &requested).await?;
    // Read before the write begins: it uses its own connection.
    let duration = match input.watched {
        Some(true) => crate::progress::known_duration(&auth, &requested, &work).await?,
        _ => 0.0,
    };
    let duration = if duration > 0.0 {
        duration
    } else {
        UNKNOWN_DURATION
    };
    let mut conn = auth.store.pool.acquire().await.map_err(internal)?;
    let mut tx = crate::database::begin_write(&mut conn)
        .await
        .map_err(internal)?;
    if let Some(watched) = input.watched {
        let kind: Option<String> = query_scalar("SELECT kind FROM inventory_works WHERE id=?")
            .bind(&requested)
            .fetch_optional(&mut *tx)
            .await
            .map_err(internal)?;
        // A series is watched through its episodes.
        if !matches!(kind.as_deref(), Some("film" | "episode")) {
            return Err(StatusCode::UNPROCESSABLE_ENTITY);
        }
        let now = media_contracts::protocol::unix_now() as i64;
        let at = input.watched_at.unwrap_or(now).clamp(0, now);
        if watched {
            // Already watched: its date stays, whatever the other side remembers.
            query(
                "INSERT INTO playback_progress(user_id,work_id,position_seconds,duration_seconds,watched,revision,updated_at) \
                 VALUES(?,?,?,?,1,1,?) ON CONFLICT(user_id,work_id) DO UPDATE \
                 SET watched=1,position_seconds=playback_progress.duration_seconds, \
                     revision=playback_progress.revision+1,updated_at=excluded.updated_at \
                 WHERE playback_progress.watched=0",
            )
            .bind(&user.id)
            .bind(&work)
            .bind(duration)
            .bind(duration)
            .bind(at)
            .execute(&mut *tx)
            .await
            .map_err(internal)?;
        } else {
            query(
                "UPDATE playback_progress SET watched=0,position_seconds=0,revision=revision+1,updated_at=? \
                 WHERE user_id=? AND work_id=? AND watched=1",
            )
            .bind(now)
            .bind(&user.id)
            .bind(&work)
            .execute(&mut *tx)
            .await
            .map_err(internal)?;
        }
    }
    if input.favorite.is_some() || input.rating.is_some() {
        let stored: Option<(i64, Option<f64>)> = crate::database::query_as(
            "SELECT favorite,rating FROM work_feedback WHERE user_id=? AND work_id=?",
        )
        .bind(&user.id)
        .bind(&work)
        .fetch_optional(&mut *tx)
        .await
        .map_err(internal)?;
        let (favorite, rating) = stored.unwrap_or((0, None));
        query("INSERT INTO work_feedback(user_id,work_id,favorite,rating) VALUES(?,?,?,?) ON CONFLICT(user_id,work_id) DO UPDATE SET favorite=excluded.favorite,rating=excluded.rating")
            .bind(&user.id)
            .bind(&work)
            .bind(input.favorite.map_or(favorite, i64::from))
            .bind(input.rating.map_or(rating, |r| (r > 0.0).then_some(r)))
            .execute(&mut *tx)
            .await
            .map_err(internal)?;
    }
    let row = query(
        "SELECT p.watched,p.updated_at,p.position_seconds,p.duration_seconds,f.favorite,f.rating FROM users u \
         LEFT JOIN playback_progress p ON p.user_id=u.id AND p.work_id=? \
         LEFT JOIN work_feedback f ON f.user_id=u.id AND f.work_id=? WHERE u.id=?",
    )
    .bind(&work)
    .bind(&work)
    .bind(&user.id)
    .fetch_one(&mut *tx)
    .await
    .map_err(internal)?;
    tx.commit().await.map_err(internal)?;
    let watched = row.get::<Option<i64>, _>("watched") == Some(1);
    Ok(Json(json!({
        "watched": watched,
        "watchedAt": watched_at(&row),
        "favorite": row.get::<Option<i64>, _>("favorite") == Some(1),
        "rating": row.get::<Option<f64>, _>("rating"),
    })))
}

#[cfg(test)]
#[path = "sync_tests.rs"]
mod tests;
