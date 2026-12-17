//! Pictures of music artists, found by an extension declaring the `artists.images` permission.
//!
//! The extension only names an image on one of its declared hosts: the Core downloads it through
//! the same guarded path as every other provider image.
use super::*;

/// Longest wait for an extension already busy with another call.
const BUSY_RETRIES: usize = 40;

pub(crate) enum Outcome {
    Found(Vec<u8>, String),
    /// The extension does not know this artist.
    Unknown,
    Failed,
    /// No extension may answer for this library.
    NoProvider,
}

/// Whether any installed extension can find pictures of artists.
pub(crate) async fn available(store: &crate::identity::IdentityStore) -> Result<bool, sqlx::Error> {
    let found: i64 = query_scalar(
        "SELECT COUNT(*) FROM extensions e JOIN extension_publishers p ON p.id=e.publisher_id \
         WHERE e.enabled=1 AND p.active=1 AND e.package_json LIKE '%\"artists.images\"%'",
    )
    .fetch_one(store.pool())
    .await?;
    Ok(found > 0)
}

pub(crate) async fn fetch(
    auth: &AuthState,
    user: &str,
    library: &str,
    artists: Vec<String>,
) -> Vec<(String, Outcome)> {
    match ask(auth, user, library, &artists).await {
        Ok(Some((package, urls))) => {
            let mut found = Vec::with_capacity(artists.len());
            for artist in artists {
                let outcome = match urls.get(&artist) {
                    None => Outcome::Unknown,
                    Some(url) => match adapters::download_provider_image(&package, url).await {
                        Ok((bytes, content)) => Outcome::Found(bytes, content),
                        Err(_) => Outcome::Failed,
                    },
                };
                found.push((artist, outcome));
            }
            found
        }
        Ok(None) => artists
            .into_iter()
            .map(|artist| (artist, Outcome::NoProvider))
            .collect(),
        Err((status, _)) => {
            eprintln!("Artist picture search failed: {status}");
            artists
                .into_iter()
                .map(|artist| (artist, Outcome::Failed))
                .collect()
        }
    }
}

type Answer = (Package, std::collections::HashMap<String, String>);

async fn ask(
    auth: &AuthState,
    user: &str,
    library: &str,
    artists: &[String],
) -> Result<Option<Answer>, Error> {
    let rows: Vec<(String, String, String)> = query_as(
        "SELECT e.id,e.package_json,e.generation FROM extensions e \
         JOIN extension_publishers p ON p.id=e.publisher_id \
         WHERE e.enabled=1 AND p.active=1 AND e.package_json LIKE '%\"artists.images\"%' \
         ORDER BY e.id LIMIT 16",
    )
    .fetch_all(auth.store.pool())
    .await
    .map_err(db)?;
    let headers = HeaderMap::new();
    let background = run::Background::ArtistImages { user };
    for (id, stored, generation) in rows {
        let Ok(package) = serde_json::from_str::<Package>(&stored) else {
            continue;
        };
        if adapters::authorize_operation(&package.manifest, "artists.images").is_err()
            || !run::worker_permitted(auth, &headers, &id, library, &generation, Some(background))
                .await?
        {
            continue;
        }
        let settings: Option<String> =
            query_scalar("SELECT settings_json FROM extension_settings WHERE extension_id=?")
                .bind(&id)
                .fetch_optional(auth.store.pool())
                .await
                .map_err(db)?;
        let settings = settings
            .and_then(|text| serde_json::from_str::<Value>(&text).ok())
            .filter(Value::is_object)
            .unwrap_or_else(|| json!({}));
        let invocation = crate::extensions::runtime::Invocation {
            wasm: crate::extensions::storage::wasm(&auth.store, &package)
                .await
                .map_err(storage_error)?,
            input: ExtensionRequest {
                api_version: 1,
                operation: "artists.images".into(),
                input: metadata_input_with_settings(
                    json!({"apiVersion":1,"libraryId":library,"artists":artists}),
                    resolve_effective_extension_settings(&id, settings),
                ),
            },
            allowed_hosts: package.manifest.http_hosts.clone(),
            auth_headers: std::collections::BTreeMap::new(),
        };
        let mut waited = 0;
        let _slot = loop {
            if let Some(slot) = crate::extensions::runtime::try_acquire_execution(
                &id,
                crate::extensions::runtime::ExecutionClass::Background,
            ) {
                break slot;
            }
            waited += 1;
            if waited > BUSY_RETRIES {
                return Err(err(StatusCode::CONFLICT, "extension_busy"));
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        };
        let answer = run::invoke_worker_context(
            auth,
            &headers,
            &id,
            library,
            &generation,
            invocation,
            Some(background),
            None,
        )
        .await?;
        let urls = answer
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|item| {
                Some((
                    item["artist"].as_str()?.to_owned(),
                    item["imageUrl"].as_str()?.to_owned(),
                ))
            })
            .collect();
        return Ok(Some((package, urls)));
    }
    Ok(None)
}
