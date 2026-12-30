//! What an account shares with another personal journal (Tavunote): watched, rating, favourite.
//!
//! The journal holds a key of the `sync:self` scope, granted by the device code the member approves
//! themselves. It opens these routes and nothing else: no playback, no account, no administration.
use crate::{
    api_keys::{SCOPE_SYNC, has_scope, resolve_bearer},
    auth::{AuthState, AuthUser, bearer_token, hash},
    database::{query, query_scalar},
    jellyfin::Direction,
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
use std::collections::BTreeMap;

/// Links one account may hold at once; a journal that links again leaves its old one behind.
pub(crate) const MAX_LINKS: i64 = 20;
const MAX_PAGE: i64 = 500;
/// Where the end credits usually start, as the web player counts it.
const FINISHED: f64 = 0.85;
/// A film never probed has no known length, and a progress row needs one.
const UNKNOWN_DURATION: f64 = 1.0;

/// Where a member stands with one title.
#[derive(Clone, Debug, Default)]
pub(crate) struct Standing {
    pub(crate) watched: bool,
    pub(crate) position: f64,
    pub(crate) duration: f64,
    pub(crate) updated_at: i64,
    /// 0 when nothing was ever saved.
    pub(crate) revision: i64,
    pub(crate) favorite: bool,
    pub(crate) rating: Option<f64>,
}

const STATE_COLUMNS: &str =
    "p.watched,p.updated_at,p.position_seconds,p.duration_seconds,p.revision,f.favorite,f.rating";

impl Standing {
    fn read(row: &sqlx::any::AnyRow) -> Self {
        Self {
            watched: row.get::<Option<i64>, _>("watched") == Some(1),
            position: row
                .get::<Option<f64>, _>("position_seconds")
                .unwrap_or_default(),
            duration: row
                .get::<Option<f64>, _>("duration_seconds")
                .unwrap_or_default(),
            updated_at: row.get::<Option<i64>, _>("updated_at").unwrap_or_default(),
            revision: row.get::<Option<i64>, _>("revision").unwrap_or_default(),
            favorite: row.get::<Option<i64>, _>("favorite") == Some(1),
            rating: row.get("rating"),
        }
    }

    /// When it was last watched to the end, if known. The players keep a film "watched" while it is opened
    /// again and save its position as they go: the date then says nothing until the end is reached again.
    pub(crate) fn watched_at(&self) -> Option<i64> {
        (self.revision > 0 && self.watched && self.position >= self.duration * FINISHED)
            .then_some(self.updated_at)
    }
}

/// A film, series or episode the member may see, with their own opinion.
pub(crate) struct Work {
    pub(crate) id: String,
    pub(crate) kind: String,
    pub(crate) title: String,
    pub(crate) year: Option<i64>,
    pub(crate) ids: BTreeMap<String, String>,
    pub(crate) series: Option<String>,
    pub(crate) season: Option<i64>,
    pub(crate) episode: Option<i64>,
    pub(crate) state: Standing,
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

struct Member {
    user: AuthUser,
    key: String,
    /// Chosen by the member in Aether: `Import` takes the journal's changes, `Export` only gives ours.
    direction: Direction,
}

/// The member behind a live link, checked again on every request.
async fn member(auth: &AuthState, headers: &HeaderMap) -> Result<Member, StatusCode> {
    let token = bearer_token(headers).ok_or(StatusCode::UNAUTHORIZED)?;
    let resolved = resolve_bearer(&auth.store.pool, token).await?;
    if !has_scope(&resolved.scopes, SCOPE_SYNC) {
        return Err(StatusCode::UNAUTHORIZED);
    }
    let key = hash(token);
    let direction: String = query_scalar("SELECT direction FROM api_keys WHERE token_hash=?")
        .bind(&key)
        .fetch_optional(&auth.store.pool)
        .await
        .map_err(internal)?
        .ok_or(StatusCode::UNAUTHORIZED)?;
    Ok(Member {
        user: resolved.user,
        key,
        direction: Direction::parse(&direction),
    })
}

/// Tells a journal what it is talking to, before any code is asked for; and, to a linked one, the
/// direction chosen by the member.
async fn describe(
    State(auth): State<AuthState>,
    headers: HeaderMap,
) -> Result<Json<Value>, StatusCode> {
    let settings = crate::server_settings::load(&auth.store).await?;
    let mut about = json!({"product": "Aether", "sync": 1, "name": settings.server_name});
    if bearer_token(&headers).is_some() {
        about["direction"] = json!(member(&auth, &headers).await?.direction);
    }
    Ok(Json(about))
}

async fn unlink(
    State(auth): State<AuthState>,
    headers: HeaderMap,
) -> Result<StatusCode, StatusCode> {
    let linked = member(&auth, &headers).await?;
    query("DELETE FROM api_keys WHERE token_hash=?")
        .bind(linked.key)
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

async fn library(
    State(auth): State<AuthState>,
    headers: HeaderMap,
    Query(page): Query<Page>,
) -> Result<Json<Value>, StatusCode> {
    let linked = member(&auth, &headers).await?;
    let limit = page.limit.unwrap_or(MAX_PAGE);
    if !(1..=MAX_PAGE).contains(&limit) || page.after.len() > 200 {
        return Err(StatusCode::BAD_REQUEST);
    }
    let (works, next) = works(&auth, &linked.user, &page.after, limit).await?;
    // A journal that does not know about directions must not copy opinions it was not meant to get.
    let hidden = linked.direction == Direction::Import && !headers.contains_key("x-sync-direction");
    let items: Vec<Value> = works
        .into_iter()
        .map(|mut work| {
            if hidden {
                work.state = Standing::default();
            }
            json!({
                "watchedAt": work.state.watched_at(),
                "id": work.id,
                "kind": work.kind,
                "title": work.title,
                "year": work.year,
                "ids": work.ids,
                "series": work.series,
                "season": work.season,
                "episode": work.episode,
                "watched": work.state.watched,
                "favorite": work.state.favorite,
                "rating": work.state.rating,
            })
        })
        .collect();
    Ok(Json(json!({"items": items, "next": next})))
}

/// Every film, series and episode the member may see, with their own opinion, one page after another.
/// Copies grouped by the catalogue share one identity: it can come back under several rows, always with
/// the same state.
pub(crate) async fn works(
    auth: &AuthState,
    user: &AuthUser,
    after: &str,
    limit: i64,
) -> Result<(Vec<Work>, Option<String>), StatusCode> {
    // Works lead, in the order of their key: a page then costs a page. Joined the usual way, SQLite starts
    // from the libraries and sorts everything that is left, for each page; `CROSS JOIN` and `||''` stop it.
    let sql = format!(
        "SELECT w.id AS row_id,w.kind,COALESCE(json_extract(w.manual_json,'$.title'),w.title) AS title, \
                COALESCE(w.effective_year,w.year) AS year,w.external_ids_json,w.manual_json, \
                COALESCE(gm.group_id,w.id) AS work,COALESCE(sg.group_id,season.series_id) AS series, \
                season.season_number,ep.episode_number, \
                {STATE_COLUMNS} \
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
        .bind(after)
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
    let works = rows
        .iter()
        .map(|r| Work {
            id: r.get("work"),
            kind: r.get("kind"),
            title: r.get("title"),
            year: r.get("year"),
            ids: crate::consolidation::extract_external_ids_from_json(
                &r.get::<String, _>("external_ids_json"),
                r.get::<Option<String>, _>("manual_json").as_deref(),
            ),
            series: r.get("series"),
            season: r.get("season_number"),
            episode: r.get("episode_number"),
            state: Standing::read(r),
        })
        .collect();
    Ok((works, next))
}

/// Where the member stands with one title, by its shared identity.
pub(crate) async fn state(
    conn: &mut sqlx::AnyConnection,
    user: &str,
    work: &str,
) -> Result<Standing, sqlx::Error> {
    let sql = format!(
        "SELECT {STATE_COLUMNS} FROM users u \
         LEFT JOIN playback_progress p ON p.user_id=u.id AND p.work_id=? \
         LEFT JOIN work_feedback f ON f.user_id=u.id AND f.work_id=? WHERE u.id=?"
    );
    let sql = crate::database::normalize_sql(&sql);
    let row = sqlx::query(sqlx::AssertSqlSafe(sql))
        .bind(work)
        .bind(work)
        .bind(user)
        .fetch_one(conn)
        .await?;
    Ok(Standing::read(&row))
}

/// Ticks or unticks a film or an episode. Already watched, its date stays, whatever the other side
/// remembers. `at`: when it was watched; unticking is always now.
pub(crate) async fn set_watched(
    conn: &mut sqlx::AnyConnection,
    user: &str,
    work: &str,
    watched: bool,
    duration: f64,
    at: Option<i64>,
) -> Result<(), sqlx::Error> {
    let now = media_contracts::protocol::unix_now() as i64;
    let duration = if duration > 0.0 {
        duration
    } else {
        UNKNOWN_DURATION
    };
    if watched {
        query(
            "INSERT INTO playback_progress(user_id,work_id,position_seconds,duration_seconds,watched,revision,updated_at) \
             VALUES(?,?,?,?,1,1,?) ON CONFLICT(user_id,work_id) DO UPDATE \
             SET watched=1,position_seconds=playback_progress.duration_seconds, \
                 revision=playback_progress.revision+1,updated_at=excluded.updated_at \
             WHERE playback_progress.watched=0",
        )
        .bind(user)
        .bind(work)
        .bind(duration)
        .bind(duration)
        .bind(at.unwrap_or(now).clamp(0, now))
        .execute(conn)
        .await?;
    } else {
        query(
            "UPDATE playback_progress SET watched=0,position_seconds=0,revision=revision+1,updated_at=? \
             WHERE user_id=? AND work_id=? AND watched=1",
        )
        .bind(now)
        .bind(user)
        .bind(work)
        .execute(conn)
        .await?;
    }
    Ok(())
}

/// Changes a favourite, a rating (0 removes it) or both, and leaves the other alone.
pub(crate) async fn set_feedback(
    conn: &mut sqlx::AnyConnection,
    user: &str,
    work: &str,
    favorite: Option<bool>,
    rating: Option<f64>,
) -> Result<(), sqlx::Error> {
    let stored: Option<(i64, Option<f64>)> = crate::database::query_as(
        "SELECT favorite,rating FROM work_feedback WHERE user_id=? AND work_id=?",
    )
    .bind(user)
    .bind(work)
    .fetch_optional(&mut *conn)
    .await?;
    let (old_favorite, old_rating) = stored.unwrap_or((0, None));
    query("INSERT INTO work_feedback(user_id,work_id,favorite,rating) VALUES(?,?,?,?) ON CONFLICT(user_id,work_id) DO UPDATE SET favorite=excluded.favorite,rating=excluded.rating")
        .bind(user)
        .bind(work)
        .bind(favorite.map_or(old_favorite, i64::from))
        .bind(rating.map_or(old_rating, |r| (r > 0.0).then_some(r)))
        .execute(conn)
        .await?;
    Ok(())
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
    let Member {
        user, direction, ..
    } = member(&auth, &headers).await?;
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
    let mut conn = auth.store.pool.acquire().await.map_err(internal)?;
    let mut tx = crate::database::begin_write(&mut conn)
        .await
        .map_err(internal)?;
    // Aether only gives: nothing changes here, and the answer says so.
    if direction.reads() {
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
            set_watched(
                &mut tx,
                &user.id,
                &work,
                watched,
                duration,
                input.watched_at,
            )
            .await
            .map_err(internal)?;
        }
        if input.favorite.is_some() || input.rating.is_some() {
            set_feedback(&mut tx, &user.id, &work, input.favorite, input.rating)
                .await
                .map_err(internal)?;
        }
    }
    let state = state(&mut tx, &user.id, &work).await.map_err(internal)?;
    tx.commit().await.map_err(internal)?;
    Ok(Json(json!({
        "watched": state.watched,
        "watchedAt": state.watched_at(),
        "favorite": state.favorite,
        "rating": state.rating,
    })))
}

#[cfg(test)]
#[path = "sync_tests.rs"]
mod tests;
