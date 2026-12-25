//! Revocable, optionally expiring, scoped API credentials for integrations, API access, and MCP.
use crate::{
    auth::{AuthState, AuthUser, hash, random_token},
    database::{query, query_as, query_scalar},
    groups::{administrator, recheck_administrator},
    identity::Role,
};
use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Path, Query, State},
    http::{HeaderMap, StatusCode, header},
    routing::get,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeSet;

pub const SCOPE_CATALOG_READ: &str = "catalog:read";
pub const SCOPE_MCP: &str = "mcp";
pub const SCOPE_API_READ: &str = "api:read";
pub const SCOPE_API_WRITE: &str = "api:write";
/// Granted by the member through a device code (see `sync`), never from the administration.
pub const SCOPE_SYNC: &str = "sync:self";
const VALID_SCOPES: &[&str] = &[
    SCOPE_CATALOG_READ,
    SCOPE_MCP,
    SCOPE_API_READ,
    SCOPE_API_WRITE,
];

pub(crate) fn is_api_key_token(token: &str) -> bool {
    token.len() == 70
        && token.starts_with("media_")
        && token[6..].bytes().all(|b| b.is_ascii_hexdigit())
}

pub(crate) fn parse_scopes(raw: &str) -> Vec<&str> {
    raw.split_whitespace().filter(|s| !s.is_empty()).collect()
}

pub(crate) fn has_scope(raw: &str, needed: &str) -> bool {
    let scopes = parse_scopes(raw);
    match needed {
        SCOPE_API_READ => scopes
            .iter()
            .any(|&s| s == SCOPE_API_READ || s == SCOPE_API_WRITE),
        SCOPE_CATALOG_READ => scopes
            .iter()
            .any(|&s| s == SCOPE_CATALOG_READ || s == SCOPE_API_READ || s == SCOPE_API_WRITE),
        other => scopes.contains(&other),
    }
}

fn normalize_scopes(input: Option<Vec<String>>) -> Result<(String, Vec<String>), StatusCode> {
    let raw = input.unwrap_or_else(|| vec![SCOPE_CATALOG_READ.to_owned()]);
    if raw.is_empty() {
        return Err(StatusCode::BAD_REQUEST);
    }
    let mut set = BTreeSet::new();
    for s in raw {
        let trimmed = s.trim();
        if !VALID_SCOPES.contains(&trimmed) {
            return Err(StatusCode::BAD_REQUEST);
        }
        set.insert(trimmed.to_owned());
    }
    let list: Vec<String> = set.into_iter().collect();
    let joined = list.join(" ");
    Ok((joined, list))
}

pub fn router(auth: AuthState) -> Router {
    Router::new()
        .route("/api/v1/admin/api-keys", get(list).post(create))
        .route("/api/v1/admin/api-keys/{id}", axum::routing::delete(revoke))
        .route("/api/v1/integrations/catalog", get(catalog))
        .layer(DefaultBodyLimit::max(16384))
        .layer(tower_http::set_header::SetResponseHeaderLayer::overriding(
            header::CACHE_CONTROL,
            axum::http::HeaderValue::from_static("private, no-store"),
        ))
        .with_state(auth)
}
fn database(_: sqlx::Error) -> StatusCode {
    StatusCode::INTERNAL_SERVER_ERROR
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Input {
    name: String,
    user_id: String,
    #[serde(default)]
    library_ids: Vec<String>,
    expires_in_days: Option<i64>,
    #[serde(default)]
    never_expires: bool,
    #[serde(default)]
    scopes: Option<Vec<String>>,
}
type ApiKeyListRow = (String, String, String, i64, i64, Option<i64>, String);

async fn list(
    State(auth): State<AuthState>,
    headers: HeaderMap,
) -> Result<Json<Value>, StatusCode> {
    administrator(&auth, &headers, false).await?;
    let mut tx = auth.store.pool.begin().await.map_err(database)?;
    let rows: Vec<ApiKeyListRow> = query_as(
        "SELECT id,name,user_id,created_at,expires_at,revoked_at,scope FROM api_keys ORDER BY created_at DESC,id",
    )
    .fetch_all(&mut *tx)
    .await
    .map_err(database)?;
    let libs: Vec<(String, String)> =
        query_as("SELECT key_id,library_id FROM api_key_libraries ORDER BY library_id")
            .fetch_all(&mut *tx)
            .await
            .map_err(database)?;
    let keys: Vec<_> = rows
        .into_iter()
        .map(|(id, name, user, created, expires, revoked, scope)| {
            let scopes = parse_scopes(&scope);
            json!({
                "id": id,
                "name": name,
                "userId": user,
                "createdAt": created,
                "expiresAt": if expires == 0 { None } else { Some(expires) },
                "revokedAt": revoked,
                "scope": scope,
                "scopes": scopes,
                "libraryIds": libs.iter().filter(|v| v.0 == id).map(|v| &v.1).collect::<Vec<_>>()
            })
        })
        .collect();
    tx.commit().await.map_err(database)?;
    Ok(Json(json!({"keys": keys})))
}
async fn create(
    State(auth): State<AuthState>,
    headers: HeaderMap,
    Json(input): Json<Input>,
) -> Result<(StatusCode, Json<Value>), StatusCode> {
    let actor = administrator(&auth, &headers, true).await?;
    let name = input.name.trim();
    let (scope_str, scope_list) = normalize_scopes(input.scopes)?;
    let requires_libraries = scope_list.iter().all(|s| s == SCOPE_CATALOG_READ);
    if name.is_empty()
        || name.chars().count() > 80
        || name.chars().any(char::is_control)
        || !matches!(
            (input.never_expires, input.expires_in_days),
            (true, None) | (false, Some(1..=365))
        )
        || (requires_libraries && input.library_ids.is_empty())
        || input.library_ids.len() > 100
    {
        return Err(StatusCode::BAD_REQUEST);
    }
    let mut conn = auth.store.pool.acquire().await.map_err(database)?;
    let mut tx = crate::database::begin_write(&mut conn)
        .await
        .map_err(database)?;
    recheck_administrator(&mut tx, &actor).await?;
    let role: Option<String> =
        query_scalar("SELECT role FROM users WHERE id=? AND disabled_at IS NULL")
            .bind(&input.user_id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(database)?;
    let role = role.ok_or(StatusCode::BAD_REQUEST)?;
    for lib in &input.library_ids {
        let allowed: i64 = query_scalar(
            "SELECT count(*) \
                FROM libraries l \
                JOIN media_nodes n ON n.id=l.node_id \
                WHERE l.id=? AND l.enabled=1 AND n.status!='revoked' AND (?='administrator' \
                OR EXISTS(SELECT 1 FROM effective_library_permissions p WHERE p.library_id=l.id \
                AND p.user_id=?))",
        )
        .bind(lib)
        .bind(&role)
        .bind(&input.user_id)
        .fetch_one(&mut *tx)
        .await
        .map_err(database)?;
        if allowed != 1 {
            return Err(StatusCode::BAD_REQUEST);
        }
    }
    let count: i64 = query_scalar("SELECT count(*) FROM api_keys")
        .fetch_one(&mut *tx)
        .await
        .map_err(database)?;
    if count >= 1000 {
        return Err(StatusCode::CONFLICT);
    }
    let id = uuid::Uuid::new_v4().to_string();
    let token = zeroize::Zeroizing::new(format!("media_{}", random_token()));
    let now: i64 = query_scalar("SELECT unixepoch()")
        .fetch_one(&mut *tx)
        .await
        .map_err(database)?;
    // Zero is the persisted no-expiration sentinel; never infer it from an omitted duration.
    let expires = input.expires_in_days.map_or(0, |days| now + days * 86400);
    query("INSERT INTO api_keys(id,name,user_id,token_hash,created_at,expires_at,scope) VALUES(?,?,?,?,?,?,?)").bind(&id).bind(name).bind(&input.user_id).bind(hash(&token)).bind(now).bind(expires).bind(&scope_str).execute(&mut *tx).await.map_err(database)?;
    for lib in input.library_ids {
        query(
            "INSERT INTO api_key_libraries(key_id,library_id) VALUES(?,?) ON CONFLICT DO NOTHING",
        )
        .bind(&id)
        .bind(lib)
        .execute(&mut *tx)
        .await
        .map_err(database)?;
    }
    tx.commit().await.map_err(database)?;
    Ok((
        StatusCode::CREATED,
        Json(
            json!({"id":id,"token":token.as_str(),"expiresAt":if expires == 0 { None } else { Some(expires) },"scope":scope_str,"scopes":scope_list}),
        ),
    ))
}
async fn revoke(
    State(auth): State<AuthState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<StatusCode, StatusCode> {
    let actor = administrator(&auth, &headers, true).await?;
    let mut conn = auth.store.pool.acquire().await.map_err(database)?;
    let mut tx = crate::database::begin_write(&mut conn)
        .await
        .map_err(database)?;
    recheck_administrator(&mut tx, &actor).await?;
    let affected =
        query("UPDATE api_keys SET revoked_at=COALESCE(revoked_at,unixepoch()) WHERE id=?")
            .bind(id)
            .execute(&mut *tx)
            .await
            .map_err(database)?
            .rows_affected();
    if affected == 0 {
        return Err(StatusCode::NOT_FOUND);
    }
    tx.commit().await.map_err(database)?;
    Ok(StatusCode::NO_CONTENT)
}
#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct Page {
    offset: Option<i64>,
    limit: Option<i64>,
}
async fn catalog(
    State(auth): State<AuthState>,
    headers: HeaderMap,
    Query(page): Query<Page>,
) -> Result<Json<Value>, StatusCode> {
    let token = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .filter(|v| is_api_key_token(v))
        .ok_or(StatusCode::UNAUTHORIZED)?;
    let limit = page.limit.unwrap_or(24);
    let offset = page.offset.unwrap_or(0);
    if !(1..=100).contains(&limit) || !(0..=1_000_000).contains(&offset) {
        return Err(StatusCode::BAD_REQUEST);
    }
    // Credential, owner and permissions are read from one live snapshot, every request.
    let mut tx = auth.store.pool.begin().await.map_err(database)?;
    let (key, user, role) = resolve(&mut tx, token).await?;
    let sql = format!(
        "SELECT w.id,w.library_id,w.title,w.kind,w.year \
                FROM inventory_works w \
                JOIN libraries l ON l.id=w.library_id \
                JOIN media_nodes n ON n.id=l.node_id \
                JOIN api_key_libraries kl ON kl.library_id=l.id AND kl.key_id=? \
                WHERE l.enabled=1 AND n.status!='revoked' AND (?='administrator' OR EXISTS(SELECT 1 \
                FROM effective_library_permissions p WHERE p.library_id=l.id AND p.user_id=?)) \
                AND {} \
                ORDER BY w.title_sort,w.id \
                LIMIT ? OFFSET ?",
        crate::product::policy_sql()
    );
    let sql = crate::database::normalize_sql(&sql);
    let rows: Vec<(String, String, String, String, Option<i64>)> =
        sqlx::query_as(sqlx::AssertSqlSafe(sql))
            .bind(key)
            .bind(role)
            .bind(&user)
            .bind(&user)
            .bind(limit)
            .bind(offset)
            .fetch_all(&mut *tx)
            .await
            .map_err(database)?;
    tx.commit().await.map_err(database)?;
    let items:Vec<_>=rows.into_iter().map(|(id,library,title,kind,year)|json!({"id":id,"libraryId":library,"title":title,"kind":kind,"year":year})).collect();
    Ok(Json(json!({"items":items,"offset":offset,"limit":limit})))
}

/// A live `catalog:read` key: (key id, owner, owner role). The owner's access
/// schedule applies to every use, as for the owner's own sessions.
pub(crate) async fn resolve(
    tx: &mut sqlx::Transaction<'_, sqlx::Any>,
    token: &str,
) -> Result<(String, String, String), StatusCode> {
    let credential: Option<(String, String, String, String)> = query_as(
        "SELECT k.id,k.user_id,u.role,k.scope \
            FROM api_keys k \
            JOIN users u ON u.id=k.user_id \
            WHERE k.token_hash=? AND k.revoked_at IS NULL \
            AND (k.expires_at=0 OR k.expires_at>unixepoch()) AND u.disabled_at IS NULL \
            AND NOT EXISTS(SELECT 1 FROM account_profiles ap JOIN users o ON o.id=ap.owner_id \
            WHERE ap.user_id=u.id AND o.disabled_at IS NOT NULL)",
    )
    .bind(hash(token))
    .fetch_optional(&mut **tx)
    .await
    .map_err(database)?;
    let (key, user, role, scope) = credential.ok_or(StatusCode::UNAUTHORIZED)?;
    if !has_scope(&scope, SCOPE_CATALOG_READ) {
        return Err(StatusCode::UNAUTHORIZED);
    }
    if role != "administrator" {
        let schedules: Vec<String> = query_scalar(crate::product::ACCESS_SCHEDULES_SQL)
            .bind(&user)
            .fetch_all(&mut **tx)
            .await
            .map_err(database)?;
        let epoch: i64 = query_scalar("SELECT unixepoch()")
            .fetch_one(&mut **tx)
            .await
            .map_err(database)?;
        if !crate::product::schedules_allow(schedules.iter().map(String::as_str), epoch)? {
            return Err(StatusCode::FORBIDDEN);
        }
    }
    Ok((key, user, role))
}

#[derive(Clone)]
pub(crate) struct ResolvedApiKey {
    #[allow(dead_code)]
    pub key_id: String,
    pub user: AuthUser,
    pub scopes: String,
}

#[derive(sqlx::FromRow)]
struct ApiKeyUserRow {
    key_id: String,
    scope: String,
    id: String,
    login: String,
    role: Role,
    display_name: Option<String>,
    sso: i64,
    now: i64,
}

/// Resolve a live API key (`media_...`) to its owner `AuthUser` and scopes.
/// Enforces revocation, expiration, disabled account, and parental access schedule.
pub(crate) async fn resolve_bearer(
    pool: &sqlx::AnyPool,
    token: &str,
) -> Result<ResolvedApiKey, StatusCode> {
    if !is_api_key_token(token) {
        return Err(StatusCode::UNAUTHORIZED);
    }
    let row: Option<ApiKeyUserRow> = query_as(
        "SELECT k.id AS key_id, k.scope, u.id, \
                COALESCE(u.sso_username, c.login, u.display_name, 'sso-' || u.id) AS login, \
                u.role, u.display_name, CAST((c.login IS NULL) AS INTEGER) AS sso, \
                unixepoch() AS now \
         FROM api_keys k \
         JOIN users u ON u.id = k.user_id \
         LEFT JOIN local_credentials c ON c.user_id = u.id \
         WHERE k.token_hash = ? \
           AND k.revoked_at IS NULL \
           AND (k.expires_at = 0 OR k.expires_at > unixepoch()) \
           AND u.disabled_at IS NULL \
           AND NOT EXISTS(SELECT 1 FROM account_profiles ap JOIN users o ON o.id = ap.owner_id \
                          WHERE ap.user_id = u.id AND o.disabled_at IS NOT NULL)",
    )
    .bind(hash(token))
    .fetch_optional(pool)
    .await
    .map_err(database)?;
    let row = row.ok_or(StatusCode::UNAUTHORIZED)?;
    if row.role == Role::User {
        let schedules: Vec<String> = query_scalar(crate::product::ACCESS_SCHEDULES_SQL)
            .bind(&row.id)
            .fetch_all(pool)
            .await
            .map_err(database)?;
        if !crate::product::schedules_allow(schedules.iter().map(String::as_str), row.now)? {
            return Err(StatusCode::FORBIDDEN);
        }
    }
    Ok(ResolvedApiKey {
        key_id: row.key_id,
        user: AuthUser {
            id: row.id,
            login: row.login,
            role: row.role,
            display_name: row.display_name,
            sso: Some(row.sso != 0),
        },
        scopes: row.scope,
    })
}
