//! Administrator-uploaded avatar collections. Only normalized images are stored.
use super::*;

static IMPORTS: Semaphore = Semaphore::const_new(1);
const IMAGE_MAX: usize = 2 * 1024 * 1024;

// A route parameter can only denote an extension; native calls use the enum
// variant directly, so no externally supplied id can impersonate native scope.
#[derive(Debug)]
enum CollectionScope {
    Native,
    Extension(String),
}
impl<'de> Deserialize<'de> for CollectionScope {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        String::deserialize(deserializer).map(Self::Extension)
    }
}
impl CollectionScope {
    fn is_native(&self) -> bool {
        matches!(self, Self::Native)
    }
    fn extension_id(&self) -> &str {
        match self {
            Self::Extension(id) => id,
            Self::Native => "",
        }
    }
    fn audit_id(&self) -> &str {
        match self {
            Self::Extension(id) => id,
            Self::Native => "native-avatar",
        }
    }
}

pub(super) fn router() -> Router<AuthState> {
    Router::new()
        // Native admin avatar-packs routes
        .route(
            "/api/v1/admin/avatar-packs/upload",
            axum::routing::post(native_upload).layer(DefaultBodyLimit::max(65 * 1024 * 1024)),
        )
        .route("/api/v1/admin/avatar-packs", get(native_list))
        .route(
            "/api/v1/admin/avatar-packs/{pack}",
            axum::routing::delete(native_remove).put(native_rename),
        )
        .route(
            "/api/v1/admin/avatar-packs/{pack}/images",
            get(native_admin_images),
        )
        .route(
            "/api/v1/admin/avatar-packs/{pack}/images/{image}",
            get(native_admin_image).delete(native_remove_image),
        )
        .route(
            "/api/v1/admin/avatars/assign-missing",
            axum::routing::post(native_assign_missing),
        )
        .route(
            "/api/v1/admin/avatars/migrate-legacy",
            get(legacy_migration_status).post(migrate_legacy),
        )
        // Extension-scoped routes (preserved for compatibility)
        .route(
            "/api/v1/admin/extensions/{id}/avatar-packs/upload",
            axum::routing::post(upload).layer(DefaultBodyLimit::max(65 * 1024 * 1024)),
        )
        .route("/api/v1/admin/extensions/{id}/avatar-packs", get(list))
        .route(
            "/api/v1/admin/extensions/{id}/avatar-packs/{pack}",
            axum::routing::delete(remove).put(rename),
        )
        .route(
            "/api/v1/admin/extensions/{id}/avatar-packs/{pack}/images",
            get(admin_images),
        )
        .route(
            "/api/v1/admin/extensions/{id}/avatar-packs/{pack}/images/{image}",
            get(admin_image).delete(remove_image),
        )
        .route(
            "/api/v1/admin/extensions/{id}/avatars/assign-missing",
            axum::routing::post(assign_missing),
        )
        .route(
            "/api/v1/account/avatar/gravatar",
            get(gravatar_removed).post(gravatar_removed),
        )
        .route("/api/v1/account/avatar/collections", get(account_packs))
        .route("/api/v1/account/avatar/collections/{pack}", get(images))
        .route(
            "/api/v1/account/avatar/collections/{pack}/{image}",
            get(image).post(apply),
        )
}

// Only the first-party retired extension is migrated. Third-party extension
// collections retain their existing lifecycle and permissions.
async fn legacy_migration_status(
    State(auth): State<AuthState>,
    headers: HeaderMap,
) -> Result<Json<Value>, Error> {
    admin(&auth, &headers, false).await?;
    let (packs, images): (i64, i64) = query_as("SELECT (SELECT COUNT(*) FROM extension_avatar_packs WHERE extension_id='avatars'), (SELECT COUNT(*) FROM extension_avatar_images i JOIN extension_avatar_packs p ON p.id=i.pack_id WHERE p.extension_id='avatars')")
        .fetch_one(auth.store.pool()).await.map_err(db)?;
    Ok(Json(json!({"packs":packs,"images":images})))
}

async fn migrate_legacy(
    State(auth): State<AuthState>,
    headers: HeaderMap,
) -> Result<Json<Value>, Error> {
    let actor = admin(&auth, &headers, true).await?;
    let _lock = MUTATIONS.lock().await;
    let mut tx = auth.store.pool().begin().await.map_err(db)?;
    let conflicts: i64 = query_scalar(
        "SELECT (SELECT COUNT(*) FROM avatar_packs n JOIN extension_avatar_packs p ON p.id=n.id \
            WHERE p.extension_id='avatars') + (SELECT COUNT(*) FROM avatar_images n \
            JOIN extension_avatar_images i ON i.id=n.id JOIN extension_avatar_packs p \
            ON p.id=i.pack_id WHERE p.extension_id='avatars')",
    )
    .fetch_one(&mut *tx)
    .await
    .map_err(db)?;
    if conflicts != 0 {
        return Err(err(StatusCode::CONFLICT, "avatar_migration_id_conflict"));
    }
    // Unique constraint violations abort the whole transaction, so neither a
    // conflicting pack nor an image can silently overwrite native content.
    let packs = query("INSERT INTO avatar_packs(id,name,source) SELECT id,name,source FROM extension_avatar_packs WHERE extension_id='avatars'")
        .execute(&mut *tx).await.map_err(db)?.rows_affected();
    let images = query("INSERT INTO avatar_images(id,pack_id,name,sha256) SELECT i.id,i.pack_id,i.name,i.sha256 FROM extension_avatar_images i JOIN extension_avatar_packs p ON p.id=i.pack_id WHERE p.extension_id='avatars'")
        .execute(&mut *tx).await.map_err(db)?.rows_affected();
    query("DELETE FROM extension_avatar_packs WHERE extension_id='avatars'")
        .execute(&mut *tx)
        .await
        .map_err(db)?;
    if packs != 0 {
        audit(&mut tx, &actor.user.id, "avatars", "avatars.packs.migrated").await?;
    }
    tx.commit().await.map_err(db)?;
    Ok(Json(json!({"packs":packs,"images":images})))
}

async fn gravatar_removed() -> StatusCode {
    StatusCode::GONE
}

async fn native_upload(
    state: State<AuthState>,
    headers: HeaderMap,
    body: axum::extract::Multipart,
) -> Result<Json<Value>, Error> {
    upload(state, headers, Path(CollectionScope::Native), body).await
}

async fn native_list(state: State<AuthState>, headers: HeaderMap) -> Result<Json<Value>, Error> {
    list(state, headers, Path(CollectionScope::Native)).await
}

async fn native_remove(
    state: State<AuthState>,
    headers: HeaderMap,
    Path(pack): Path<String>,
) -> Result<StatusCode, Error> {
    remove(state, headers, Path((CollectionScope::Native, pack))).await
}

async fn native_rename(
    state: State<AuthState>,
    headers: HeaderMap,
    Path(pack): Path<String>,
    body: Json<Rename>,
) -> Result<StatusCode, Error> {
    rename(state, headers, Path((CollectionScope::Native, pack)), body).await
}

async fn native_admin_images(
    state: State<AuthState>,
    headers: HeaderMap,
    Path(pack): Path<String>,
) -> Result<Json<Value>, Error> {
    admin_images(state, headers, Path((CollectionScope::Native, pack))).await
}

async fn native_admin_image(
    state: State<AuthState>,
    headers: HeaderMap,
    Path((pack, image)): Path<(String, String)>,
) -> Result<axum::response::Response, Error> {
    admin_image(state, headers, Path((CollectionScope::Native, pack, image))).await
}

async fn native_remove_image(
    state: State<AuthState>,
    headers: HeaderMap,
    Path((pack, image)): Path<(String, String)>,
) -> Result<StatusCode, Error> {
    remove_image(state, headers, Path((CollectionScope::Native, pack, image))).await
}

async fn native_assign_missing(
    state: State<AuthState>,
    headers: HeaderMap,
) -> Result<Json<Value>, Error> {
    assign_missing(state, headers, Path(CollectionScope::Native)).await
}

async fn check(auth: &AuthState, id: &CollectionScope) -> Result<(), Error> {
    if id.is_native() {
        return Ok(());
    }
    let stored: Option<String> = query_scalar("SELECT e.package_json FROM extensions e JOIN extension_publishers p ON p.id=e.publisher_id WHERE e.id=? AND p.active=1")
        .bind(id.extension_id()).fetch_optional(auth.store.pool()).await.map_err(db)?;
    let package: Package = serde_json::from_str(
        &stored.ok_or_else(|| err(StatusCode::NOT_FOUND, "extension_unavailable"))?,
    )
    .map_err(|_| err(StatusCode::INTERNAL_SERVER_ERROR, "invalid_package"))?;
    adapters::authorize_operation(&package.manifest, "avatars.list")
}
async fn list(
    State(auth): State<AuthState>,
    headers: HeaderMap,
    Path(id): Path<CollectionScope>,
) -> Result<Json<Value>, Error> {
    admin(&auth, &headers, false).await?;
    check(&auth, &id).await?;
    let rows: Vec<(String, String, String, i64)> = if id.is_native() {
        query_as("SELECT p.id,p.name,p.source,COUNT(i.id) FROM avatar_packs p LEFT JOIN avatar_images i ON i.pack_id=p.id GROUP BY p.id,p.name,p.source ORDER BY p.name")
            .fetch_all(auth.store.pool())
            .await
            .map_err(db)?
    } else {
        query_as("SELECT p.id,p.name,p.source,COUNT(i.id) FROM extension_avatar_packs p LEFT JOIN extension_avatar_images i ON i.pack_id=p.id WHERE p.extension_id=? GROUP BY p.id,p.name,p.source ORDER BY p.name")
            .bind(id.extension_id())
            .fetch_all(auth.store.pool())
            .await
            .map_err(db)?
    };
    Ok(Json(
        json!({"packs":rows.into_iter().map(|(id,name,source,count)|json!({"id":id,"name":name,"source":source,"count":count})).collect::<Vec<_>>()}),
    ))
}
async fn upload(
    State(auth): State<AuthState>,
    headers: HeaderMap,
    Path(id): Path<CollectionScope>,
    mut form: axum::extract::Multipart,
) -> Result<Json<Value>, Error> {
    let actor = admin(&auth, &headers, true).await?;
    check(&auth, &id).await?;
    let _slot = IMPORTS
        .try_acquire()
        .map_err(|_| err(StatusCode::CONFLICT, "avatar_import_busy"))?;
    tokio::time::timeout(Duration::from_secs(300),async {
    let invalid = || err(StatusCode::BAD_REQUEST, "invalid_avatar_upload");
    let mut name = None;
    let mut pack_id = None;
    let mut staged = Vec::new();
    let mut original = 0usize;
    let mut normalized = 0usize;
    while let Some(mut field) = form.next_field().await.map_err(|_| invalid())? {
        if field.name() == Some("name") && name.is_none() {
            let mut bytes = Vec::new();
            while let Some(chunk) = field.chunk().await.map_err(|_| invalid())? {
                if bytes.len() + chunk.len() > 100 {
                    return Err(invalid());
                }
                bytes.extend_from_slice(&chunk);
            }
            name = Some(String::from_utf8(bytes).map_err(|_| invalid())?);
            continue;
        }
        if field.name() == Some("packId") && pack_id.is_none() {
            let mut bytes = Vec::new();
            while let Some(chunk) = field.chunk().await.map_err(|_| invalid())? {
                if bytes.len() + chunk.len() > 128 { return Err(invalid()); }
                bytes.extend_from_slice(&chunk);
            }
            let value = String::from_utf8(bytes).map_err(|_| invalid())?;
            if value.is_empty() || value.chars().any(char::is_control) { return Err(invalid()); }
            pack_id = Some(value);
            continue;
        }
        if field.name() != Some("images") || staged.len() >= 500 {
            return Err(invalid());
        }
        let filename = field
            .file_name()
            .unwrap_or("Avatar")
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or("Avatar")
            .chars()
            .filter(|c| !c.is_control())
            .take(200)
            .collect::<String>();
        let mut bytes = Vec::new();
        while let Some(chunk) = field.chunk().await.map_err(|_| invalid())? {
            original += chunk.len();
            if bytes.len() + chunk.len() > IMAGE_MAX || original > 64 * 1024 * 1024 {
                return Err(err(StatusCode::PAYLOAD_TOO_LARGE, "avatar_pack_size_limit"));
            }
            bytes.extend_from_slice(&chunk);
        }
        let permit = crate::image_import::DECODERS.acquire().await.map_err(|_| err(StatusCode::SERVICE_UNAVAILABLE,"image_import_busy"))?;
        let bytes = tokio::task::spawn_blocking(move || {
            let _permit=permit;
            let format = image::guess_format(&bytes)
                .map_err(|_| err(StatusCode::UNPROCESSABLE_ENTITY, "invalid_avatar_image"))?;
            let mime = match format {
                image::ImageFormat::Png => "image/png",
                image::ImageFormat::Jpeg => "image/jpeg",
                image::ImageFormat::WebP => "image/webp",
                _ => {
                    return Err(err(
                        StatusCode::UNSUPPORTED_MEDIA_TYPE,
                        "invalid_avatar_image",
                    ));
                }
            };
            crate::avatars::normalize(bytes.into(), mime)
                .map_err(|status| err(status, "invalid_avatar_image"))
        })
        .await
        .map_err(|_| err(StatusCode::INTERNAL_SERVER_ERROR, "avatar_decode_failed"))??;
        normalized += bytes.len();
        if normalized > 32 * 1024 * 1024 {
            return Err(err(StatusCode::PAYLOAD_TOO_LARGE, "avatar_pack_size_limit"));
        }
        staged.push((filename, bytes));
    }
    if pack_id.is_some() && name.is_some() { return Err(invalid()); }
    let name = if pack_id.is_none() {
        Some(name.filter(|name| !name.trim().is_empty() && !name.chars().any(char::is_control)).ok_or_else(invalid)?)
    } else { None };
    if staged.is_empty() {
        return Err(invalid());
    }
    let mut stored_images = Vec::with_capacity(staged.len());
    for (name, bytes) in staged {
        let mime = crate::avatars::content_type(&bytes);
        let meta = auth
            .store
            .assets
            .put_bytes(&bytes, mime)
            .await
            .map_err(|_| err(StatusCode::INTERNAL_SERVER_ERROR, "asset_store_error"))?;
        stored_images.push((name, meta.sha256));
    }
    let _lock = MUTATIONS.lock().await;
    admin(&auth, &headers, true).await?;
    check(&auth, &id).await?;
    let mut conn = auth.store.pool().acquire().await.map_err(db)?;
    let mut tx = crate::database::begin_write(&mut conn).await.map_err(db)?;
    let pack = if let Some(pack) = pack_id {
        let exists: i64 = if id.is_native() {
            query_scalar("SELECT COUNT(*) FROM avatar_packs WHERE id=?").bind(&pack).fetch_one(&mut *tx).await.map_err(db)?
        } else {
            query_scalar("SELECT COUNT(*) FROM extension_avatar_packs WHERE id=? AND extension_id=?").bind(&pack).bind(id.extension_id()).fetch_one(&mut *tx).await.map_err(db)?
        };
        if exists == 0 { return Err(err(StatusCode::NOT_FOUND, "avatar_pack_not_found")); }
        let count: i64 = query_scalar(if id.is_native() { "SELECT COUNT(*) FROM avatar_images WHERE pack_id=?" } else { "SELECT COUNT(*) FROM extension_avatar_images WHERE pack_id=?" }).bind(&pack).fetch_one(&mut *tx).await.map_err(db)?;
        if count + stored_images.len() as i64 > 500 { return Err(err(StatusCode::CONFLICT, "avatar_collection_full")); }
        pack
    } else {
        let count: i64 = query_scalar("SELECT (SELECT COUNT(*) FROM extension_avatar_packs) + (SELECT COUNT(*) FROM avatar_packs)").fetch_one(&mut *tx).await.map_err(db)?;
        if count >= 32 { return Err(err(StatusCode::CONFLICT, "avatar_pack_limit")); }
        let pack = uuid::Uuid::new_v4().to_string();
        let mut insert = query(if id.is_native() { "INSERT INTO avatar_packs(id,name,source) VALUES(?,?,'upload')" } else { "INSERT INTO extension_avatar_packs(id,extension_id,name,source) VALUES(?,?,?,'upload')" }).bind(&pack);
        if !id.is_native() { insert = insert.bind(id.extension_id()); }
        insert.bind(name.as_deref().unwrap_or_default().trim()).execute(&mut *tx).await.map_err(db)?;
        pack
    };
    let count = stored_images.len();
    for (name, sha256) in stored_images {
        query(if id.is_native() { "INSERT INTO avatar_images(id,pack_id,name,sha256) VALUES(?,?,?,?)" } else { "INSERT INTO extension_avatar_images(id,pack_id,name,sha256) VALUES(?,?,?,?)" })
            .bind(uuid::Uuid::new_v4().to_string())
            .bind(&pack)
            .bind(name)
            .bind(&sha256)
            .execute(&mut *tx)
            .await
            .map_err(db)?;
    }
    audit(&mut tx, &actor.user.id, id.audit_id(), "avatars.pack.uploaded").await?;
    tx.commit().await.map_err(db)?;
    Ok(Json(json!({"id":pack,"count":count})))
    }).await.map_err(|_|err(StatusCode::GATEWAY_TIMEOUT,"avatar_import_timeout"))?
}
async fn remove(
    State(auth): State<AuthState>,
    headers: HeaderMap,
    Path((id, pack)): Path<(CollectionScope, String)>,
) -> Result<StatusCode, Error> {
    admin(&auth, &headers, true).await?;
    let _lock = MUTATIONS.lock().await;
    check(&auth, &id).await?;
    if id.is_native() {
        query("DELETE FROM avatar_packs WHERE id=?")
            .bind(pack)
            .execute(auth.store.pool())
            .await
            .map_err(db)?;
    } else {
        query("DELETE FROM extension_avatar_packs WHERE id=? AND extension_id=?")
            .bind(pack)
            .bind(id.extension_id())
            .execute(auth.store.pool())
            .await
            .map_err(db)?;
    }
    Ok(StatusCode::NO_CONTENT)
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Rename {
    name: String,
}
async fn rename(
    State(auth): State<AuthState>,
    headers: HeaderMap,
    Path((id, pack)): Path<(CollectionScope, String)>,
    Json(input): Json<Rename>,
) -> Result<StatusCode, Error> {
    admin(&auth, &headers, true).await?;
    if input.name.trim().is_empty()
        || input.name.len() > 100
        || input.name.chars().any(char::is_control)
    {
        return Err(err(StatusCode::BAD_REQUEST, "invalid_avatar_pack"));
    }
    let _lock = MUTATIONS.lock().await;
    check(&auth, &id).await?;
    if id.is_native() {
        query("UPDATE avatar_packs SET name=? WHERE id=?")
            .bind(input.name.trim())
            .bind(pack)
            .execute(auth.store.pool())
            .await
            .map_err(db)?;
    } else {
        query("UPDATE extension_avatar_packs SET name=? WHERE id=? AND extension_id=?")
            .bind(input.name.trim())
            .bind(pack)
            .bind(id.extension_id())
            .execute(auth.store.pool())
            .await
            .map_err(db)?;
    }
    Ok(StatusCode::NO_CONTENT)
}
async fn admin_images(
    State(auth): State<AuthState>,
    headers: HeaderMap,
    Path((id, pack)): Path<(CollectionScope, String)>,
) -> Result<Json<Value>, Error> {
    admin(&auth, &headers, false).await?;
    check(&auth, &id).await?;
    let rows: Vec<(String, String)> = if id.is_native() {
        query_as("SELECT i.id,i.name FROM avatar_images i JOIN avatar_packs p ON p.id=i.pack_id WHERE p.id=? ORDER BY i.name LIMIT 500")
            .bind(&pack)
            .fetch_all(auth.store.pool())
            .await
            .map_err(db)?
    } else {
        query_as("SELECT i.id,i.name FROM extension_avatar_images i JOIN extension_avatar_packs p ON p.id=i.pack_id WHERE p.id=? AND p.extension_id=? ORDER BY i.name LIMIT 500")
            .bind(&pack)
            .bind(id.extension_id())
            .fetch_all(auth.store.pool())
            .await
            .map_err(db)?
    };
    let base = if id.is_native() {
        format!("/api/v1/admin/avatar-packs/{pack}/images")
    } else {
        format!(
            "/api/v1/admin/extensions/{}/avatar-packs/{pack}/images",
            id.extension_id()
        )
    };
    Ok(Json(
        json!({"images":rows.into_iter().map(|(image,name)|json!({"id":image,"name":name,"url":format!("{base}/{image}")})).collect::<Vec<_>>()}),
    ))
}
async fn admin_image(
    State(auth): State<AuthState>,
    headers: HeaderMap,
    Path((id, pack, image)): Path<(CollectionScope, String, String)>,
) -> Result<axum::response::Response, Error> {
    admin(&auth, &headers, false).await?;
    check(&auth, &id).await?;
    let query_str = if id.is_native() {
        "SELECT i.sha256 FROM avatar_images i JOIN avatar_packs p ON p.id=i.pack_id WHERE p.id=? AND i.id=?"
    } else {
        "SELECT i.sha256 FROM extension_avatar_images i JOIN extension_avatar_packs p ON p.id=i.pack_id WHERE p.extension_id=? AND p.id=? AND i.id=?"
    };
    let sha256: String = if id.is_native() {
        query_scalar(query_str)
            .bind(pack)
            .bind(image)
            .fetch_optional(auth.store.pool())
            .await
            .map_err(db)?
    } else {
        query_scalar(query_str)
            .bind(id.extension_id())
            .bind(pack)
            .bind(image)
            .fetch_optional(auth.store.pool())
            .await
            .map_err(db)?
    }
    .ok_or_else(|| err(StatusCode::NOT_FOUND, "avatar_not_found"))?;
    auth.store
        .assets
        .response_after_authorization(&sha256, &headers)
        .await
        .map_err(|_| err(StatusCode::INTERNAL_SERVER_ERROR, "asset_store_error"))
}
async fn remove_image(
    State(auth): State<AuthState>,
    headers: HeaderMap,
    Path((id, pack, image)): Path<(CollectionScope, String, String)>,
) -> Result<StatusCode, Error> {
    admin(&auth, &headers, true).await?;
    let _lock = MUTATIONS.lock().await;
    check(&auth, &id).await?;
    if id.is_native() {
        query("DELETE FROM avatar_images WHERE id=? AND pack_id=? AND EXISTS(SELECT 1 FROM avatar_packs p WHERE p.id=?)").bind(image).bind(&pack).bind(pack).execute(auth.store.pool()).await.map_err(db)?;
    } else {
        query("DELETE FROM extension_avatar_images WHERE id=? AND pack_id=? AND EXISTS(SELECT 1 FROM extension_avatar_packs p WHERE p.id=? AND p.extension_id=?)").bind(image).bind(&pack).bind(pack).bind(id.extension_id()).execute(auth.store.pool()).await.map_err(db)?;
    }
    Ok(StatusCode::NO_CONTENT)
}
async fn assign_missing(
    State(auth): State<AuthState>,
    headers: HeaderMap,
    Path(id): Path<CollectionScope>,
) -> Result<Json<Value>, Error> {
    admin(&auth, &headers, true).await?;
    let _lock = MUTATIONS.lock().await;
    check(&auth, &id).await?;
    if id.is_native() {
        let count = crate::avatars::defaults::assign_missing(&auth.store)
            .await
            .map_err(|_| err(StatusCode::INTERNAL_SERVER_ERROR, "asset_store_error"))?;
        return Ok(Json(json!({"count":count})));
    }
    let images: Vec<String> = query_scalar("SELECT i.sha256 FROM extension_avatar_images i JOIN extension_avatar_packs p ON p.id=i.pack_id WHERE p.extension_id=? LIMIT 500")
            .bind(id.extension_id())
            .fetch_all(auth.store.pool())
            .await
            .map_err(db)?;
    if images.is_empty() {
        return Err(err(StatusCode::BAD_REQUEST, "avatar_gallery_empty"));
    }
    let mut conn = auth.store.pool().acquire().await.map_err(db)?;
    let mut tx = crate::database::begin_write(&mut conn).await.map_err(db)?;
    let users: Vec<String> = query_scalar("SELECT id FROM users WHERE disabled_at IS NULL AND NOT EXISTS(SELECT 1 FROM user_avatars a WHERE a.user_id=users.id) LIMIT 10000").fetch_all(&mut *tx).await.map_err(db)?;
    let mut count = 0;
    for user in users {
        let index = (uuid::Uuid::new_v4().as_u128() % images.len() as u128) as usize;
        count += query(
            "INSERT INTO user_avatars(user_id,sha256) VALUES(?,?) ON CONFLICT(user_id) DO NOTHING",
        )
        .bind(user)
        .bind(&images[index])
        .execute(&mut *tx)
        .await
        .map_err(db)?
        .rows_affected();
    }
    tx.commit().await.map_err(db)?;
    Ok(Json(json!({"count":count})))
}
// Used by local and OIDC account creation; existing user photos are never overwritten.
pub(crate) async fn assign_new_user(auth: &AuthState, user: &str) -> Result<(), Error> {
    crate::avatars::defaults::assign_user(&auth.store, user)
        .await
        .map_err(|_| err(StatusCode::INTERNAL_SERVER_ERROR, "asset_store_error"))?;
    Ok(())
}
async fn fallback_available(auth: &AuthState) -> Result<bool, Error> {
    let count: i64 = query_scalar(
        "SELECT (SELECT COUNT(*) FROM avatar_images)+(SELECT COUNT(*) \
            FROM extension_avatar_images i JOIN extension_avatar_packs p ON p.id=i.pack_id \
            JOIN extensions e ON e.id=p.extension_id JOIN extension_publishers pub \
            ON pub.id=e.publisher_id WHERE e.enabled=1 AND pub.active=1)",
    )
    .fetch_one(auth.store.pool())
    .await
    .map_err(db)?;
    Ok(count == 0)
}
async fn account_packs(
    State(auth): State<AuthState>,
    headers: HeaderMap,
) -> Result<Json<Value>, Error> {
    auth.authenticate(&headers)
        .await
        .map_err(|s| err(s, "authentication_required"))?;
    let rows: Vec<(String, String, i64)> = query_as(
        "SELECT a.id,a.name,COUNT(i.id) \
            FROM avatar_packs a \
            JOIN avatar_images i ON i.pack_id=a.id \
            GROUP BY a.id,a.name \
            UNION ALL SELECT a.id,a.name,COUNT(i.id) \
            FROM extension_avatar_packs a \
            JOIN extensions e ON e.id=a.extension_id \
            JOIN extension_publishers p ON p.id=e.publisher_id \
            JOIN extension_avatar_images i ON i.pack_id=a.id \
            WHERE e.enabled=1 AND p.active=1 \
            GROUP BY a.id,a.name \
            ORDER BY 2",
    )
    .fetch_all(auth.store.pool())
    .await
    .map_err(db)?;
    if rows.is_empty() {
        return Ok(Json(
            json!({"packs":[{"id":crate::avatars::defaults::FALLBACK_PACK,"name":"Orbites · galerie de secours","count":12}]}),
        ));
    }
    Ok(Json(
        json!({"packs":rows.into_iter().map(|(id,name,count)|json!({"id":id,"name":name,"count":count})).collect::<Vec<_>>()}),
    ))
}
async fn images(
    State(auth): State<AuthState>,
    headers: HeaderMap,
    Path(pack): Path<String>,
) -> Result<Json<Value>, Error> {
    auth.authenticate(&headers)
        .await
        .map_err(|s| err(s, "authentication_required"))?;
    if pack == crate::avatars::defaults::FALLBACK_PACK && fallback_available(&auth).await? {
        return Ok(Json(
            json!({"images":crate::avatars::defaults::fallback_images()}),
        ));
    }
    let rows: Vec<(String, String)> = query_as(
        "SELECT i.id,i.name \
            FROM avatar_images i \
            JOIN avatar_packs a ON a.id=i.pack_id \
            WHERE a.id=? \
            UNION ALL SELECT i.id,i.name \
            FROM extension_avatar_images i \
            JOIN extension_avatar_packs a ON a.id=i.pack_id \
            JOIN extensions e ON e.id=a.extension_id \
            JOIN extension_publishers p ON p.id=e.publisher_id \
            WHERE a.id=? AND e.enabled=1 AND p.active=1 \
            ORDER BY 2 \
            LIMIT 500",
    )
    .bind(&pack)
    .bind(&pack)
    .fetch_all(auth.store.pool())
    .await
    .map_err(db)?;
    Ok(Json(
        json!({"images":rows.into_iter().map(|(id,name)|json!({"id":id,"name":name,"url":format!("/api/v1/account/avatar/collections/{pack}/{id}")})).collect::<Vec<_>>()}),
    ))
}
async fn sha256(auth: &AuthState, pack: &str, image: &str) -> Result<String, Error> {
    if pack == crate::avatars::defaults::FALLBACK_PACK && fallback_available(auth).await? {
        let bytes = crate::avatars::defaults::fallback_image(image)
            .ok_or_else(|| err(StatusCode::NOT_FOUND, "avatar_not_found"))?;
        return Ok(auth
            .store
            .assets
            .put_bytes(&bytes, "image/svg+xml")
            .await
            .map_err(|_| err(StatusCode::INTERNAL_SERVER_ERROR, "asset_store_error"))?
            .sha256);
    }
    query_scalar(
        "SELECT i.sha256 \
            FROM avatar_images i \
            JOIN avatar_packs a ON a.id=i.pack_id \
            WHERE a.id=? AND i.id=? \
            UNION ALL SELECT i.sha256 \
            FROM extension_avatar_images i \
            JOIN extension_avatar_packs a ON a.id=i.pack_id \
            JOIN extensions e ON e.id=a.extension_id \
            JOIN extension_publishers p ON p.id=e.publisher_id \
            WHERE a.id=? AND i.id=? AND e.enabled=1 AND p.active=1",
    )
    .bind(pack)
    .bind(image)
    .bind(pack)
    .bind(image)
    .fetch_optional(auth.store.pool())
    .await
    .map_err(db)?
    .ok_or_else(|| err(StatusCode::NOT_FOUND, "avatar_not_found"))
}
async fn image(
    State(auth): State<AuthState>,
    headers: HeaderMap,
    Path((pack, id)): Path<(String, String)>,
) -> Result<axum::response::Response, Error> {
    auth.authenticate(&headers)
        .await
        .map_err(|s| err(s, "authentication_required"))?;
    if pack == crate::avatars::defaults::FALLBACK_PACK && fallback_available(&auth).await? {
        let bytes = crate::avatars::defaults::fallback_image(&id)
            .ok_or_else(|| err(StatusCode::NOT_FOUND, "avatar_not_found"))?;
        return Ok(crate::avatars::fallback_response(bytes));
    }
    let sha = sha256(&auth, &pack, &id).await?;
    auth.store
        .assets
        .response_after_authorization(&sha, &headers)
        .await
        .map_err(|_| err(StatusCode::INTERNAL_SERVER_ERROR, "asset_store_error"))
}
async fn apply(
    State(auth): State<AuthState>,
    headers: HeaderMap,
    Path((pack, id)): Path<(String, String)>,
) -> Result<StatusCode, Error> {
    let actor = auth
        .authenticate(&headers)
        .await
        .map_err(|s| err(s, "authentication_required"))?;
    auth.require_csrf(&headers, &actor)
        .map_err(|s| err(s, "csrf_required"))?;
    let _lock = MUTATIONS.lock().await;
    let sha = sha256(&auth, &pack, &id).await?;
    query("INSERT INTO user_avatars(user_id,sha256) VALUES(?,?) ON CONFLICT(user_id) DO UPDATE SET sha256=excluded.sha256").bind(actor.user.id).bind(sha).execute(auth.store.pool()).await.map_err(db)?;
    Ok(StatusCode::NO_CONTENT)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn native_gallery_works_without_extensions() {
        use axum::{body::Body, http::Request};
        use http_body_util::BodyExt;
        use tower::ServiceExt;
        let root = tempfile::tempdir().unwrap();
        let store = crate::identity::IdentityStore::open(&root.path().join("native.sqlite"))
            .await
            .unwrap();
        store
            .bootstrap(
                "admin",
                zeroize::Zeroizing::new("disposable avatar password".into()),
            )
            .await
            .unwrap();
        let auth = AuthState::new(store.clone(), "http://localhost".into())
            .await
            .unwrap();
        let app = crate::auth::router(auth.clone())
            .merge(super::super::router(auth.clone()))
            .merge(crate::avatars::router(auth.clone()));
        let login = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/auth/login")
                    .header("origin", "http://localhost")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        r#"{"login":"admin","password":"disposable avatar password"}"#,
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(login.status(), StatusCode::OK);
        let cookie = login.headers()[header::SET_COOKIE]
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_owned();
        let body = login.into_body().collect().await.unwrap().to_bytes();
        let csrf = serde_json::from_slice::<Value>(&body).unwrap()["csrfToken"]
            .as_str()
            .unwrap()
            .to_owned();
        // Remote imports are retired in both native and extension scopes.
        for endpoint in [
            "/api/v1/admin/avatar-packs",
            "/api/v1/admin/avatar-packs/source",
            "/api/v1/admin/extensions/avatars/avatar-packs",
            "/api/v1/admin/extensions/avatars/avatar-packs/source",
        ] {
            let response = app
                .clone()
                .oneshot(
                    Request::builder()
                        .method("POST")
                        .uri(endpoint)
                        .header(header::COOKIE, &cookie)
                        .header("x-csrf-token", &csrf)
                        .header("content-type", "application/json")
                        .body(Body::from(
                            r#"{"url":"https://github.com/example/avatars"}"#,
                        ))
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(
                response.status(),
                StatusCode::METHOD_NOT_ALLOWED,
                "{endpoint}"
            );
        }
        let spoofed = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/admin/extensions/%01/avatar-packs")
                    .header(header::COOKIE, &cookie)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert!(!spoofed.status().is_success());
        let count: i64 = query_scalar("SELECT COUNT(*) FROM extensions")
            .fetch_one(store.pool())
            .await
            .unwrap();
        assert_eq!(count, 0);
        let policy = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/admin/avatar-policy")
                    .header(header::COOKIE, &cookie)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let body = policy.into_body().collect().await.unwrap().to_bytes();
        let policy: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(
            policy,
            json!({"allowCustom":true,"allowGravatar":false,"assignOnCreate":true,"requireAvatar":true})
        );
        // A clean installation offers usable local images without a plugin or upload.
        let gallery = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/account/avatar/collections/native-orbits")
                    .header(header::COOKIE, &cookie)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(gallery.status(), StatusCode::OK);
        let gallery: Value =
            serde_json::from_slice(&gallery.into_body().collect().await.unwrap().to_bytes())
                .unwrap();
        assert_eq!(gallery["images"].as_array().unwrap().len(), 12);
        let first_image = gallery["images"][0]["url"].as_str().unwrap();
        let image_response = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(first_image)
                    .header(header::COOKIE, &cookie)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(image_response.status(), StatusCode::OK);
        assert_eq!(
            image_response.headers()[header::CONTENT_TYPE],
            "image/svg+xml"
        );
        let assign = |with_csrf| {
            let request = Request::builder()
                .method("POST")
                .uri("/api/v1/admin/avatars/assign-missing")
                .header(header::COOKIE, &cookie)
                .header(header::ORIGIN, "http://localhost");
            if with_csrf {
                request.header("x-csrf-token", &csrf)
            } else {
                request
            }
            .body(Body::empty())
            .unwrap()
        };
        assert_eq!(
            app.clone().oneshot(assign(false)).await.unwrap().status(),
            StatusCode::FORBIDDEN
        );
        query("DELETE FROM user_avatars")
            .execute(store.pool())
            .await
            .unwrap();
        for expected in [1, 0] {
            let response = app.clone().oneshot(assign(true)).await.unwrap();
            assert_eq!(response.status(), StatusCode::OK);
            let body: Value =
                serde_json::from_slice(&response.into_body().collect().await.unwrap().to_bytes())
                    .unwrap();
            assert_eq!(body["count"], expected);
        }
        // Continue the import and manual-choice contract with an empty account photo.
        query("DELETE FROM user_avatars")
            .execute(store.pool())
            .await
            .unwrap();
        let mut png = std::io::Cursor::new(Vec::new());
        image::DynamicImage::new_rgb8(8, 8)
            .write_to(&mut png, image::ImageFormat::Jpeg)
            .unwrap();
        let boundary = "fixture-boundary";
        let mut multipart=format!("--{boundary}\r\nContent-Disposition: form-data; name=\"name\"\r\n\r\nPack\r\n--{boundary}\r\nContent-Disposition: form-data; name=\"images\"; filename=\"one.jpg\"\r\nContent-Type: image/jpeg\r\n\r\n").into_bytes();
        let jpeg = png.into_inner();
        multipart.extend(&jpeg);
        multipart.extend(format!("\r\n--{boundary}--\r\n").as_bytes());
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/admin/avatar-packs/upload")
                    .header(header::COOKIE, &cookie)
                    .header(header::ORIGIN, "http://localhost")
                    .header("x-csrf-token", &csrf)
                    .header(
                        header::CONTENT_TYPE,
                        format!("multipart/form-data; boundary={boundary}"),
                    )
                    .body(Body::from(multipart))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body = response.into_body().collect().await.unwrap().to_bytes();
        let pack = serde_json::from_slice::<Value>(&body).unwrap()["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let append = |pack: &str| {
            let mut data = format!("--{boundary}\r\nContent-Disposition: form-data; name=\"packId\"\r\n\r\n{pack}\r\n--{boundary}\r\nContent-Disposition: form-data; name=\"images\"; filename=\"two.jpg\"\r\nContent-Type: image/jpeg\r\n\r\n").into_bytes();
            data.extend(&jpeg);
            data.extend(format!("\r\n--{boundary}--\r\n").as_bytes());
            data
        };
        for (id, token, expected) in [
            (&pack[..], &csrf[..], StatusCode::OK),
            ("missing", &csrf[..], StatusCode::NOT_FOUND),
            (&pack[..], "", StatusCode::FORBIDDEN),
        ] {
            let response = app
                .clone()
                .oneshot(
                    Request::builder()
                        .method("POST")
                        .uri("/api/v1/admin/avatar-packs/upload")
                        .header(header::COOKIE, &cookie)
                        .header(header::ORIGIN, "http://localhost")
                        .header("x-csrf-token", token)
                        .header(
                            header::CONTENT_TYPE,
                            format!("multipart/form-data; boundary={boundary}"),
                        )
                        .body(Body::from(append(id)))
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(response.status(), expected);
        }
        let count: i64 = query_scalar("SELECT COUNT(*) FROM avatar_images WHERE pack_id=?")
            .bind(&pack)
            .fetch_one(store.pool())
            .await
            .unwrap();
        assert_eq!(count, 2);
        let sha: String = query_scalar("SELECT sha256 FROM avatar_images WHERE pack_id=? LIMIT 1")
            .bind(&pack)
            .fetch_one(store.pool())
            .await
            .unwrap();
        query("WITH RECURSIVE seq(n) AS (SELECT 1 UNION ALL SELECT n+1 FROM seq WHERE n<498) INSERT INTO avatar_images(id,pack_id,name,sha256) SELECT 'filler-' || n,?,'avatar',? FROM seq")
            .bind(&pack).bind(sha).execute(store.pool()).await.unwrap();
        let full = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/admin/avatar-packs/upload")
                    .header(header::COOKIE, &cookie)
                    .header(header::ORIGIN, "http://localhost")
                    .header("x-csrf-token", &csrf)
                    .header(
                        header::CONTENT_TYPE,
                        format!("multipart/form-data; boundary={boundary}"),
                    )
                    .body(Body::from(append(&pack)))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(full.status(), StatusCode::CONFLICT);
        let count: i64 = query_scalar("SELECT COUNT(*) FROM avatar_images WHERE pack_id=?")
            .bind(&pack)
            .fetch_one(store.pool())
            .await
            .unwrap();
        assert_eq!(count, 500);
        query("DELETE FROM avatar_images WHERE id LIKE 'filler-%'")
            .execute(store.pool())
            .await
            .unwrap();
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/account/avatar/collections/{pack}"))
                    .header(header::COOKIE, &cookie)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body = response.into_body().collect().await.unwrap().to_bytes();
        let image = serde_json::from_slice::<Value>(&body).unwrap()["images"][0]["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let image_response = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/account/avatar/collections/{pack}/{image}"))
                    .header(header::COOKIE, &cookie)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(image_response.status(), StatusCode::OK);
        assert_eq!(image_response.headers()[header::CONTENT_TYPE], "image/webp");
        let image_bytes = image_response
            .into_body()
            .collect()
            .await
            .unwrap()
            .to_bytes();
        assert!(image_bytes.starts_with(b"RIFF") && image_bytes.get(8..12) == Some(b"WEBP"));
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/v1/account/avatar/collections/{pack}/{image}"))
                    .header(header::COOKIE, &cookie)
                    .header(header::ORIGIN, "http://localhost")
                    .header("x-csrf-token", &csrf)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::NO_CONTENT);
        assert_eq!(
            query_scalar::<_, i64>("SELECT COUNT(*) FROM user_avatars")
                .fetch_one(store.pool())
                .await
                .unwrap(),
            1
        );
        let settings = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri("/api/v1/admin/avatar-policy")
                    .header(header::COOKIE, &cookie)
                    .header(header::ORIGIN, "http://localhost")
                    .header("x-csrf-token", &csrf)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        r#"{"allowCustom":false,"allowGravatar":false,"assignOnCreate":true}"#,
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(settings.status(), StatusCode::NO_CONTENT);
        query("INSERT INTO users(id,role) VALUES('new-user','user')")
            .execute(store.pool())
            .await
            .unwrap();
        assign_new_user(&auth, "new-user").await.unwrap();
        assert_eq!(
            query_scalar::<_, i64>("SELECT COUNT(*) FROM user_avatars WHERE user_id='new-user'")
                .fetch_one(store.pool())
                .await
                .unwrap(),
            1
        );
        for valid_policy in [
            json!({"allowCustom":true,"allowGravatar":false,"assignOnCreate":true}),
            json!({"allowCustom":false,"allowGravatar":false,"assignOnCreate":false}),
        ] {
            let response = app
                .clone()
                .oneshot(
                    Request::builder()
                        .method("PUT")
                        .uri("/api/v1/admin/avatar-policy")
                        .header(header::COOKIE, &cookie)
                        .header(header::ORIGIN, "http://localhost")
                        .header("x-csrf-token", &csrf)
                        .header(header::CONTENT_TYPE, "application/json")
                        .body(Body::from(valid_policy.to_string()))
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::NO_CONTENT);
        }
        // Mandatory avatars and personal uploads are independent persisted settings.
        let mut png = std::io::Cursor::new(Vec::new());
        ::image::DynamicImage::new_rgb8(8, 8)
            .write_to(&mut png, ::image::ImageFormat::Png)
            .unwrap();
        for (required, custom) in [(true, true), (true, false), (false, true), (false, false)] {
            let expected = json!({"allowCustom":custom,"allowGravatar":false,"assignOnCreate":false,"requireAvatar":required});
            let response = app
                .clone()
                .oneshot(
                    Request::builder()
                        .method("PUT")
                        .uri("/api/v1/admin/avatar-policy")
                        .header(header::COOKIE, &cookie)
                        .header(header::ORIGIN, "http://localhost")
                        .header("x-csrf-token", &csrf)
                        .header(header::CONTENT_TYPE, "application/json")
                        .body(Body::from(expected.to_string()))
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::NO_CONTENT);
            let response = app
                .clone()
                .oneshot(
                    Request::builder()
                        .uri("/api/v1/admin/avatar-policy")
                        .header(header::COOKIE, &cookie)
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(
                serde_json::from_slice::<Value>(
                    &response.into_body().collect().await.unwrap().to_bytes()
                )
                .unwrap(),
                expected
            );
            let response = app
                .clone()
                .oneshot(
                    Request::builder()
                        .method("PUT")
                        .uri("/api/v1/account/avatar")
                        .header(header::COOKIE, &cookie)
                        .header(header::ORIGIN, "http://localhost")
                        .header("x-csrf-token", &csrf)
                        .header(header::CONTENT_TYPE, "image/png")
                        .body(Body::from(png.get_ref().clone()))
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(
                response.status(),
                if custom {
                    StatusCode::NO_CONTENT
                } else {
                    StatusCode::FORBIDDEN
                }
            );
            let response = app
                .clone()
                .oneshot(
                    Request::builder()
                        .method("DELETE")
                        .uri("/api/v1/account/avatar")
                        .header(header::COOKIE, &cookie)
                        .header(header::ORIGIN, "http://localhost")
                        .header("x-csrf-token", &csrf)
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(
                response.status(),
                if required {
                    StatusCode::FORBIDDEN
                } else {
                    StatusCode::NO_CONTENT
                }
            );
            let response = app
                .clone()
                .oneshot(
                    Request::builder()
                        .uri("/api/v1/account/avatar")
                        .header(header::COOKIE, &cookie)
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(
                response.status(),
                if required {
                    StatusCode::OK
                } else {
                    StatusCode::NOT_FOUND
                }
            );
        }
        // Optional avatars with automatic assignment disabled stay absent on account creation.
        query("INSERT INTO users(id,role) VALUES('optional-user','user')")
            .execute(store.pool())
            .await
            .unwrap();
        assign_new_user(&auth, "optional-user").await.unwrap();
        assert_eq!(
            query_scalar::<_, i64>(
                "SELECT COUNT(*) FROM user_avatars WHERE user_id='optional-user'"
            )
            .fetch_one(store.pool())
            .await
            .unwrap(),
            0
        );
        let reopened = crate::identity::IdentityStore::open(&root.path().join("native.sqlite"))
            .await
            .unwrap();
        let reopened_auth = AuthState::new(reopened.clone(), "http://localhost".into())
            .await
            .unwrap();
        assert!(
            !crate::avatars::load_policy(&reopened_auth)
                .await
                .unwrap()
                .require_avatar
        );
        assert_eq!(
            query_scalar::<_, i64>(
                "SELECT COUNT(*) FROM user_avatars WHERE user_id='optional-user'"
            )
            .fetch_one(reopened.pool())
            .await
            .unwrap(),
            0
        );
        drop(reopened_auth);
        reopened.close().await;
        query("DELETE FROM users WHERE id='optional-user'")
            .execute(store.pool())
            .await
            .unwrap();
        // Restore mandatory policy for the remaining empty-gallery checks.
        query("UPDATE avatar_requirements SET required=1")
            .execute(store.pool())
            .await
            .unwrap();
        crate::avatars::defaults::assign_user(
            &store,
            &auth
                .authenticate(&HeaderMap::from_iter([(
                    header::COOKIE,
                    cookie.parse().unwrap(),
                )]))
                .await
                .unwrap()
                .user
                .id,
        )
        .await
        .unwrap();
        // Removing every administrative collection leaves assigned photos intact
        // and exposes a usable local gallery for new selections.
        query("DELETE FROM avatar_packs")
            .execute(store.pool())
            .await
            .unwrap();
        query("DELETE FROM user_avatars WHERE user_id='new-user'")
            .execute(store.pool())
            .await
            .unwrap();
        let response = app.clone().oneshot(assign(true)).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            serde_json::from_slice::<Value>(
                &response.into_body().collect().await.unwrap().to_bytes()
            )
            .unwrap()["count"],
            1
        );
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/account/avatar/collections")
                    .header(header::COOKIE, &cookie)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let gallery: Value =
            serde_json::from_slice(&response.into_body().collect().await.unwrap().to_bytes())
                .unwrap();
        assert_eq!(
            gallery["packs"][0]["id"],
            crate::avatars::defaults::FALLBACK_PACK
        );
        let fallback = format!(
            "/api/v1/account/avatar/collections/{}/0",
            crate::avatars::defaults::FALLBACK_PACK
        );
        for method in ["GET", "POST"] {
            let response = app
                .clone()
                .oneshot(
                    Request::builder()
                        .method(method)
                        .uri(&fallback)
                        .header(header::COOKIE, &cookie)
                        .header(header::ORIGIN, "http://localhost")
                        .header("x-csrf-token", &csrf)
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(
                response.status(),
                if method == "GET" {
                    StatusCode::OK
                } else {
                    StatusCode::NO_CONTENT
                }
            );
        }
        assert_eq!(
            query_scalar::<_, i64>("SELECT COUNT(*) FROM user_avatars")
                .fetch_one(store.pool())
                .await
                .unwrap(),
            2
        );
    }
    #[tokio::test]
    async fn legacy_avatar_migration_is_atomic_and_idempotent() {
        use axum::{body::Body, http::Request};
        use http_body_util::BodyExt;
        use tower::ServiceExt;
        let root = tempfile::tempdir().unwrap();
        let store = crate::identity::IdentityStore::open(&root.path().join("migration.sqlite"))
            .await
            .unwrap();
        store
            .bootstrap(
                "admin",
                zeroize::Zeroizing::new("disposable avatar password".into()),
            )
            .await
            .unwrap();
        let auth = AuthState::new(store.clone(), "http://localhost".into())
            .await
            .unwrap();
        let app = crate::auth::router(auth.clone()).merge(super::super::router(auth.clone()));
        let login = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/auth/login")
                    .header("origin", "http://localhost")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        r#"{"login":"admin","password":"disposable avatar password"}"#,
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        let cookie = login.headers()[header::SET_COOKIE]
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_owned();
        let body = login.into_body().collect().await.unwrap().to_bytes();
        let csrf = serde_json::from_slice::<Value>(&body).unwrap()["csrfToken"]
            .as_str()
            .unwrap()
            .to_owned();
        let asset = store
            .assets
            .put_bytes(b"fixture", "image/png")
            .await
            .unwrap();
        query("INSERT INTO extension_publishers(id,public_key,active) VALUES('old','key',0)")
            .execute(store.pool())
            .await
            .unwrap();
        query("INSERT INTO extensions(id,publisher_id,package_json,enabled,generation) VALUES('avatars','old','{}',0,'old')").execute(store.pool()).await.unwrap();
        query("INSERT INTO extension_avatar_packs(id,extension_id,name,source) VALUES('legacy','avatars','Galerie','upload')").execute(store.pool()).await.unwrap();
        query("INSERT INTO extension_avatar_images(id,pack_id,name,sha256) VALUES('legacy-image','legacy','Image',?)").bind(&asset.sha256).execute(store.pool()).await.unwrap();
        let uninstall = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("DELETE")
                    .uri("/api/v1/admin/extensions/avatars")
                    .header(header::COOKIE, &cookie)
                    .header(header::ORIGIN, "http://localhost")
                    .header("x-csrf-token", &csrf)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(r#"{"deleteData":true}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(uninstall.status(), StatusCode::CONFLICT);
        let uri = "/api/v1/admin/avatars/migrate-legacy";
        let anonymous = app
            .clone()
            .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(anonymous.status(), StatusCode::UNAUTHORIZED);
        let status = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(uri)
                    .header(header::COOKIE, &cookie)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(status.status(), StatusCode::OK);
        assert_eq!(
            serde_json::from_slice::<Value>(
                &status.into_body().collect().await.unwrap().to_bytes()
            )
            .unwrap(),
            json!({"packs":1,"images":1})
        );
        let denied = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(uri)
                    .header(header::COOKIE, &cookie)
                    .header(header::ORIGIN, "http://localhost")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(denied.status(), StatusCode::FORBIDDEN);
        query("INSERT INTO avatar_packs(id,name,source) VALUES('legacy','Conflit','upload')")
            .execute(store.pool())
            .await
            .unwrap();
        let call = || {
            Request::builder()
                .method("POST")
                .uri(uri)
                .header(header::COOKIE, &cookie)
                .header(header::ORIGIN, "http://localhost")
                .header("x-csrf-token", &csrf)
                .body(Body::empty())
                .unwrap()
        };
        assert_eq!(
            app.clone().oneshot(call()).await.unwrap().status(),
            StatusCode::CONFLICT
        );
        assert_eq!(
            query_scalar::<_, i64>(
                "SELECT COUNT(*) FROM extension_avatar_images WHERE id='legacy-image'"
            )
            .fetch_one(store.pool())
            .await
            .unwrap(),
            1
        );
        query("DELETE FROM avatar_packs WHERE id='legacy'")
            .execute(store.pool())
            .await
            .unwrap();
        let migrated = app.clone().oneshot(call()).await.unwrap();
        assert_eq!(migrated.status(), StatusCode::OK);
        assert_eq!(
            serde_json::from_slice::<Value>(
                &migrated.into_body().collect().await.unwrap().to_bytes()
            )
            .unwrap(),
            json!({"packs":1,"images":1})
        );
        assert_eq!(
            query_scalar::<_, i64>("SELECT COUNT(*) FROM avatar_images WHERE id='legacy-image'")
                .fetch_one(store.pool())
                .await
                .unwrap(),
            1
        );
        let repeated = app.clone().oneshot(call()).await.unwrap();
        assert_eq!(
            serde_json::from_slice::<Value>(
                &repeated.into_body().collect().await.unwrap().to_bytes()
            )
            .unwrap(),
            json!({"packs":0,"images":0})
        );
    }
}
