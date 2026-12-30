//! Watched, resume points, ratings and favourites kept in step with a Jellyfin, one way or both ways.
//!
//! The administrator gives the address of the Jellyfin once. Each member then links their own account
//! with a Quick Connect code, and chooses the direction. The same screen holds the direction of the
//! linked journals (`crate::sync`), which come to Aether by themselves.
//!
//! - here: linking, and what the settings screen shows
//! - `pass`: one pass over a link, from reading to sending
//! - `rules`: who follows whom
//! - `client`: Jellyfin's language

mod client;
mod pass;
mod rules;

pub(crate) use self::{pass::watch, rules::Direction};

use self::client::{Failure, Server};
use crate::{
    acquisition::transport::{self, Connection},
    applications::{Error, db, err},
    auth::{AuthState, Authenticated},
    database::{query, query_as},
    identity::{IdentityStore, Role},
};
use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Path, State},
    http::{HeaderMap, StatusCode},
    routing::{get, post, put},
};
use serde::Deserialize;
use serde_json::{Value, json};

/// Quick Connect codes last ten minutes in Jellyfin.
const CODE_LASTS: i64 = 600;

pub fn router(auth: AuthState) -> Router {
    Router::new()
        .route("/api/v1/account/sync", get(show))
        .route("/api/v1/account/sync/jellyfin", put(turn).delete(unlink))
        .route("/api/v1/account/sync/jellyfin/start", post(start))
        .route("/api/v1/account/sync/jellyfin/poll", post(poll))
        .route("/api/v1/account/sync/jellyfin/run", post(run_now))
        .route("/api/v1/account/sync/journals/{id}", put(turn_journal))
        .route(
            "/api/v1/admin/sync/jellyfin",
            put(set_server).delete(remove_server),
        )
        .layer(DefaultBodyLimit::max(4096))
        .layer(tower_http::set_header::SetResponseHeaderLayer::overriding(
            axum::http::header::CACHE_CONTROL,
            axum::http::HeaderValue::from_static("private, no-store"),
        ))
        .with_state(auth)
}

fn now() -> i64 {
    media_contracts::protocol::unix_now() as i64
}

async fn actor(
    auth: &AuthState,
    headers: &HeaderMap,
    mutation: bool,
) -> Result<Authenticated, Error> {
    let actor = auth
        .authenticate(headers)
        .await
        .map_err(|s| err(s, "authentication_required"))?;
    if mutation {
        auth.require_csrf(headers, &actor)
            .map_err(|s| err(s, "csrf_required"))?;
    }
    Ok(actor)
}

async fn administrator(auth: &AuthState, headers: &HeaderMap) -> Result<(), Error> {
    if actor(auth, headers, true).await?.user.role != Role::Administrator {
        return Err(err(StatusCode::FORBIDDEN, "administrator_required"));
    }
    Ok(())
}

fn unreachable(failure: Failure) -> Error {
    let code = match failure {
        Failure::Down => "jellyfin_unreachable",
        Failure::Denied => "jellyfin_refused",
        Failure::Gone => "not_jellyfin",
    };
    err(StatusCode::BAD_GATEWAY, code)
}

/// The Jellyfin chosen by the administrator.
struct Configured {
    name: String,
    connection: Connection,
}

impl Configured {
    async fn load(store: &IdentityStore) -> Result<Option<Self>, sqlx::Error> {
        let row: Option<(String, String, String)> = query_as(
            "SELECT name,base_url,allowed_ips_json FROM jellyfin_server WHERE singleton=1",
        )
        .fetch_optional(&store.pool)
        .await?;
        Ok(row.map(|(name, base_url, ips)| Self {
            name,
            connection: Connection {
                base_url,
                api_key: String::new(),
                allowed_ips: serde_json::from_str(&ips).unwrap_or_default(),
            },
        }))
    }

    async fn require(auth: &AuthState) -> Result<Self, Error> {
        Self::load(&auth.store)
            .await
            .map_err(db)?
            .ok_or_else(|| err(StatusCode::CONFLICT, "jellyfin_not_configured"))
    }

    fn server(&self, device: &str, token: Option<String>) -> Server {
        Server {
            connection: self.connection.clone(),
            device: device.to_owned(),
            token,
        }
    }
}

#[derive(sqlx::FromRow)]
struct Shown {
    device: String,
    account: String,
    direction: String,
    linked_at: i64,
    checked_at: i64,
    full_at: i64,
    problem: Option<String>,
    matched: i64,
    unmatched: i64,
}

async fn show(State(auth): State<AuthState>, headers: HeaderMap) -> Result<Json<Value>, Error> {
    let actor = actor(&auth, &headers, false).await?;
    let configured = Configured::load(&auth.store).await.map_err(db)?;
    let link: Option<Shown> = query_as(
        "SELECT device,account,direction,linked_at,checked_at,full_at,problem,matched,unmatched \
         FROM jellyfin_links WHERE user_id=?",
    )
    .bind(&actor.user.id)
    .fetch_optional(&auth.store.pool)
    .await
    .map_err(db)?;
    let journals: Vec<(String, String, String, i64)> = query_as(
        "SELECT id,name,direction,created_at FROM api_keys \
         WHERE user_id=? AND scope='sync:self' AND revoked_at IS NULL ORDER BY created_at",
    )
    .bind(&actor.user.id)
    .fetch_all(&auth.store.pool)
    .await
    .map_err(db)?;
    let administrator = actor.user.role == Role::Administrator;
    Ok(Json(json!({
        "canConfigure": administrator,
        "server": configured.map(|c| json!({
            "name": c.name,
            "url": administrator.then_some(c.connection.base_url),
        })),
        "link": link.map(|link| json!({
            "account": link.account,
            "direction": link.direction,
            "linkedAt": link.linked_at,
            "checkedAt": (link.checked_at > 0)
                .then(|| link.checked_at.max(pass::last_seen(&link.device))),
            // Asked for, not finished yet.
            "running": link.full_at == 0,
            "problem": link.problem,
            "matched": link.matched,
            "unmatched": link.unmatched,
        })),
        "journals": journals.into_iter().map(|(id, name, direction, created)| json!({
            "id": id, "name": name, "direction": direction, "createdAt": created,
        })).collect::<Vec<_>>(),
    })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Address {
    url: String,
}

/// Saves the address after a real answer from it. The same Jellyfin at a new address keeps its links;
/// another one starts from nothing.
async fn set_server(
    State(auth): State<AuthState>,
    headers: HeaderMap,
    Json(input): Json<Address>,
) -> Result<Json<Value>, Error> {
    administrator(&auth, &headers).await?;
    let connection = transport::configure(input.url.trim(), "").await?;
    let server = Server {
        connection,
        device: "setup".into(),
        token: None,
    };
    let about = server
        .about()
        .await
        .map_err(unreachable)?
        .map_err(|code| err(StatusCode::UNPROCESSABLE_ENTITY, code))?;
    let ips = serde_json::to_string(&server.connection.allowed_ips)
        .map_err(|_| err(StatusCode::INTERNAL_SERVER_ERROR, "internal_error"))?;
    let mut conn = auth.store.pool.acquire().await.map_err(db)?;
    let mut tx = crate::database::begin_write(&mut conn).await.map_err(db)?;
    for sql in [
        "DELETE FROM jellyfin_links WHERE NOT EXISTS(SELECT 1 FROM jellyfin_server WHERE server_id=?)",
        "DELETE FROM jellyfin_codes WHERE NOT EXISTS(SELECT 1 FROM jellyfin_server WHERE server_id=?)",
    ] {
        query(sql)
            .bind(&about.id)
            .execute(&mut *tx)
            .await
            .map_err(db)?;
    }
    query(
        "INSERT INTO jellyfin_server(singleton,server_id,name,base_url,allowed_ips_json) VALUES(1,?,?,?,?) \
         ON CONFLICT(singleton) DO UPDATE SET server_id=excluded.server_id,name=excluded.name, \
             base_url=excluded.base_url,allowed_ips_json=excluded.allowed_ips_json",
    )
    .bind(&about.id)
    .bind(&about.name)
    .bind(&server.connection.base_url)
    .bind(ips)
    .execute(&mut *tx)
    .await
    .map_err(db)?;
    tx.commit().await.map_err(db)?;
    Ok(Json(
        json!({"name": about.name, "url": server.connection.base_url}),
    ))
}

/// Forgets the server and every link to it. What was copied stays on both sides.
async fn remove_server(
    State(auth): State<AuthState>,
    headers: HeaderMap,
) -> Result<StatusCode, Error> {
    administrator(&auth, &headers).await?;
    let mut conn = auth.store.pool.acquire().await.map_err(db)?;
    let mut tx = crate::database::begin_write(&mut conn).await.map_err(db)?;
    for sql in [
        "DELETE FROM jellyfin_links",
        "DELETE FROM jellyfin_codes",
        "DELETE FROM jellyfin_server",
    ] {
        query(sql).execute(&mut *tx).await.map_err(db)?;
    }
    tx.commit().await.map_err(db)?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Choice {
    direction: Direction,
}

/// Asks Jellyfin for a code. The member types it there: Aether never sees their password.
async fn start(
    State(auth): State<AuthState>,
    headers: HeaderMap,
    Json(input): Json<Choice>,
) -> Result<Json<Value>, Error> {
    let actor = actor(&auth, &headers, true).await?;
    let configured = Configured::require(&auth).await?;
    let device = format!("aether-{}", uuid::Uuid::new_v4().simple());
    let (code, secret) = configured
        .server(&device, None)
        .ask()
        .await
        .map_err(unreachable)?
        .ok_or_else(|| err(StatusCode::CONFLICT, "quick_connect_off"))?;
    query(
        "INSERT INTO jellyfin_codes(user_id,device,secret,direction,expires_at) VALUES(?,?,?,?,?) \
         ON CONFLICT(user_id) DO UPDATE SET device=excluded.device,secret=excluded.secret, \
             direction=excluded.direction,expires_at=excluded.expires_at",
    )
    .bind(&actor.user.id)
    .bind(&device)
    .bind(secret)
    .bind(input.direction.as_str())
    .bind(now() + CODE_LASTS)
    .execute(&auth.store.pool)
    .await
    .map_err(db)?;
    Ok(Json(
        json!({"code": code, "server": configured.name, "expiresIn": CODE_LASTS}),
    ))
}

/// Was the code typed? The link exists from the answer that says so.
async fn poll(State(auth): State<AuthState>, headers: HeaderMap) -> Result<Json<Value>, Error> {
    let actor = actor(&auth, &headers, true).await?;
    let user = &actor.user.id;
    let expired = || err(StatusCode::GONE, "code_expired");
    let configured = Configured::require(&auth).await?;
    let pending: Option<(String, String, String)> = query_as(
        "SELECT device,secret,direction FROM jellyfin_codes WHERE user_id=? AND expires_at>?",
    )
    .bind(user)
    .bind(now())
    .fetch_optional(&auth.store.pool)
    .await
    .map_err(db)?;
    let (device, secret, direction) = pending.ok_or_else(expired)?;
    let grant = match configured.server(&device, None).collect(&secret).await {
        Ok(Some(grant)) => grant,
        Ok(None) => return Ok(Json(json!({"status": "pending"}))),
        Err(Failure::Gone | Failure::Denied) => return Err(expired()),
        Err(failure) => return Err(unreachable(failure)),
    };
    let before = taken(&auth, user).await?;
    let mut conn = auth.store.pool.acquire().await.map_err(db)?;
    let mut tx = crate::database::begin_write(&mut conn).await.map_err(db)?;
    for sql in [
        "DELETE FROM jellyfin_links WHERE user_id=?",
        "DELETE FROM jellyfin_codes WHERE user_id=?",
    ] {
        query(sql).bind(user).execute(&mut *tx).await.map_err(db)?;
    }
    query(
        "INSERT INTO jellyfin_links(user_id,device,token,remote_user,account,direction,linked_at) VALUES(?,?,?,?,?,?,?)",
    )
    .bind(user)
    .bind(&device)
    .bind(grant.token)
    .bind(grant.user)
    .bind(grant.account)
    .bind(direction)
    .bind(now())
    .execute(&mut *tx)
    .await
    .map_err(db)?;
    tx.commit().await.map_err(db)?;
    leave(&configured, before);
    pass::wake();
    Ok(Json(json!({"status": "linked"})))
}

/// Device and token of the current link.
async fn taken(auth: &AuthState, user: &str) -> Result<Option<(String, String)>, Error> {
    query_as("SELECT device,token FROM jellyfin_links WHERE user_id=?")
        .bind(user)
        .fetch_optional(&auth.store.pool)
        .await
        .map_err(db)
}

/// Gives an access back to Jellyfin, without making the member wait for it.
fn leave(configured: &Configured, link: Option<(String, String)>) {
    if let Some((device, token)) = link {
        let server = configured.server(&device, Some(token));
        tokio::spawn(async move {
            let _ = server.leave().await;
        });
    }
}

/// Ends the link. What was already copied stays on both sides.
async fn unlink(State(auth): State<AuthState>, headers: HeaderMap) -> Result<StatusCode, Error> {
    let actor = actor(&auth, &headers, true).await?;
    let before = taken(&auth, &actor.user.id).await?;
    query("DELETE FROM jellyfin_links WHERE user_id=?")
        .bind(&actor.user.id)
        .execute(&auth.store.pool)
        .await
        .map_err(db)?;
    if let Some(configured) = Configured::load(&auth.store).await.map_err(db)? {
        leave(&configured, before);
    }
    Ok(StatusCode::NO_CONTENT)
}

/// Changes the direction. The agreement starts again from nothing: removals made while the link went
/// the other way must not suddenly travel.
async fn turn(
    State(auth): State<AuthState>,
    headers: HeaderMap,
    Json(input): Json<Choice>,
) -> Result<StatusCode, Error> {
    let actor = actor(&auth, &headers, true).await?;
    let mut conn = auth.store.pool.acquire().await.map_err(db)?;
    let mut tx = crate::database::begin_write(&mut conn).await.map_err(db)?;
    let changed =
        query("UPDATE jellyfin_links SET direction=?,full_at=0 WHERE user_id=? AND direction<>?")
            .bind(input.direction.as_str())
            .bind(&actor.user.id)
            .bind(input.direction.as_str())
            .execute(&mut *tx)
            .await
            .map_err(db)?;
    if changed.rows_affected() > 0 {
        query("DELETE FROM jellyfin_items WHERE user_id=?")
            .bind(&actor.user.id)
            .execute(&mut *tx)
            .await
            .map_err(db)?;
    }
    tx.commit().await.map_err(db)?;
    pass::wake();
    Ok(StatusCode::NO_CONTENT)
}

async fn run_now(State(auth): State<AuthState>, headers: HeaderMap) -> Result<StatusCode, Error> {
    let actor = actor(&auth, &headers, true).await?;
    let asked = query("UPDATE jellyfin_links SET full_at=0 WHERE user_id=?")
        .bind(&actor.user.id)
        .execute(&auth.store.pool)
        .await
        .map_err(db)?;
    if asked.rows_affected() == 0 {
        return Err(err(StatusCode::NOT_FOUND, "not_linked"));
    }
    pass::wake();
    Ok(StatusCode::ACCEPTED)
}

async fn turn_journal(
    State(auth): State<AuthState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(input): Json<Choice>,
) -> Result<StatusCode, Error> {
    let actor = actor(&auth, &headers, true).await?;
    let changed =
        query("UPDATE api_keys SET direction=? WHERE id=? AND user_id=? AND scope='sync:self'")
            .bind(input.direction.as_str())
            .bind(id)
            .bind(&actor.user.id)
            .execute(&auth.store.pool)
            .await
            .map_err(db)?;
    if changed.rows_affected() == 0 {
        return Err(err(StatusCode::NOT_FOUND, "not_linked"));
    }
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests;
