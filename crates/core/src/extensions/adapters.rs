//! Generic host adapters: no provider names, credentials or host inference.
use super::*;
use crate::identity::IdentityStore;
use media_extension_sdk::{Lyrics, MediaImage, SearchResultItem, StructuredMetadata};

#[derive(sqlx::FromRow)]
pub(super) struct WorkContext {
    pub library_id: String,
    title: String,
    year: Option<i64>,
    pub(super) kind: String,
    external_ids_json: String,
    editorial_json: String,
    pub(super) manual_json: Option<String>,
}
pub(super) fn authorize_operation(manifest: &Manifest, operation: &str) -> Result<(), Error> {
    let permission = super::permissions::permission_for_operation(operation)
        .ok_or_else(|| err(StatusCode::BAD_REQUEST, "unsupported_operation"))?;
    if !manifest.permissions.iter().any(|p| p == permission) {
        return Err(err(StatusCode::FORBIDDEN, "extension_permission_denied"));
    }
    Ok(())
}
pub(super) fn metadata_input(
    context: &WorkContext,
    work: &str,
    operation: &str,
    input: &Value,
) -> Result<Value, Error> {
    if !operation.starts_with("metadata.") {
        return Err(err(StatusCode::BAD_REQUEST, "unsupported_operation"));
    }
    let mut editorial: Value =
        serde_json::from_str(&context.editorial_json).unwrap_or_else(|_| json!({}));
    if let Some(manual) = context
        .manual_json
        .as_deref()
        .and_then(|v| serde_json::from_str::<Value>(v).ok())
        && let (Some(target), Some(fields)) = (editorial.as_object_mut(), manual.as_object())
    {
        target.extend(fields.clone());
    }
    let mut ids: std::collections::BTreeMap<String, String> =
        serde_json::from_str(&context.external_ids_json).unwrap_or_default();
    if let Some(extra) = editorial.get("external_ids").and_then(Value::as_object) {
        for (key, value) in extra {
            if let Some(value) = value.as_str() {
                ids.insert(key.clone(), value.into());
            }
        }
    }
    let media_type = match context.kind.as_str() {
        "series" => "tv_show",
        "episode" => "episode",
        _ => "movie",
    };
    if operation == "metadata.propose" {
        return Ok(
            json!({"apiVersion":1,"workId":work,"libraryId":context.library_id,
            "title":editorial["title"].as_str().unwrap_or(&context.title)}),
        );
    }
    let title = input
        .get("title")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| editorial["title"].as_str().unwrap_or(&context.title));
    let year = input
        .get("year")
        .and_then(Value::as_i64)
        .or_else(|| editorial["year"].as_i64().or(context.year));
    if operation == "metadata.search"
        && let Some(requested) = input.get("externalIds")
    {
        let requested: std::collections::BTreeMap<String, String> =
            serde_json::from_value(requested.clone())
                .map_err(|_| err(StatusCode::BAD_REQUEST, "invalid_external_ids"))?;
        if requested.len() > 16
            || requested.iter().any(|(key, value)| {
                key.is_empty()
                    || key.len() > 64
                    || value.len() > 256
                    || key.chars().any(char::is_control)
                    || value.chars().any(char::is_control)
                    || match key.as_str() {
                        "tmdb" | "tvdb" => {
                            value.is_empty() || !value.bytes().all(|b| b.is_ascii_digit())
                        }
                        "imdb" => !value.strip_prefix("tt").is_some_and(|v| {
                            !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit())
                        }),
                        _ => value.trim().is_empty(),
                    }
            })
        {
            return Err(err(StatusCode::BAD_REQUEST, "invalid_external_ids"));
        }
        ids = requested;
    }
    let mut value = json!({"apiVersion":1,"workId":work,"libraryId":context.library_id,
        "title":title,"year":year,"mediaType":media_type,"externalIds":ids});
    if let Some(language) = input.get("language").and_then(Value::as_str) {
        if !super::image_collection::valid_language(language) {
            return Err(err(StatusCode::BAD_REQUEST, "invalid_language"));
        }
        value["language"] = json!(language);
    }
    if let Some(country) = input.get("country").and_then(Value::as_str) {
        value["country"] = json!(country);
    }
    if operation == "metadata.details" || operation == "metadata.images" {
        let id = input
            .get("id")
            .and_then(Value::as_str)
            .filter(|s| {
                s.len() <= 256
                    && (!s.is_empty() || (operation == "metadata.images" && !ids.is_empty()))
            })
            .ok_or_else(|| err(StatusCode::BAD_REQUEST, "candidate_required"))?;
        value["id"] = json!(id);
    }
    // Context belongs to the selected work; callers cannot substitute another library or settings.
    Ok(value)
}
pub(super) fn validate_result(operation: &str, result: Value) -> Result<Value, Error> {
    if let Some(code) = result.get("error").and_then(Value::as_str) {
        // Only a bounded machine code is public. Provider messages may contain credential-bearing URLs.
        let code: String = code
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
            .take(80)
            .collect();
        return Err((
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(json!({"error":"extension_error","pluginError":code})),
        ));
    }
    let invalid = || err(StatusCode::UNPROCESSABLE_ENTITY, "invalid_output");
    if operation.starts_with("subtitles.") {
        return super::subtitles::validate_result(operation, result);
    }
    match operation {
        "metadata.propose" => {
            let proposal: MetadataProposal =
                serde_json::from_value(result.clone()).map_err(|_| invalid())?;
            if proposal.title.is_empty()
                || proposal.title.len() > 512
                || proposal.summary.len() > 16384
                || proposal.title.chars().any(char::is_control)
            {
                return Err(invalid());
            }
        }
        "metadata.search" => {
            let items: Vec<SearchResultItem> =
                serde_json::from_value(result.clone()).map_err(|_| invalid())?;
            if items.len() > 100
                || items.iter().any(|v| {
                    v.id.is_empty()
                        || v.id.len() > 256
                        || v.title.len() > 512
                        || v.artist.as_ref().is_some_and(|artist| {
                            artist.len() > 512 || artist.chars().any(char::is_control)
                        })
                })
            {
                return Err(invalid());
            }
        }
        "metadata.details" => {
            let _: StructuredMetadata =
                serde_json::from_value(result.clone()).map_err(|_| invalid())?;
        }
        "artists.images" => {
            let items = result.as_array().ok_or_else(invalid)?;
            if items.len() > 64
                || items.iter().any(|item| {
                    item["artist"].as_str().is_none_or(|v| v.len() > 512)
                        || item["imageUrl"].as_str().is_none_or(|v| {
                            !v.starts_with("https://")
                                || v.len() > 2048
                                || v.chars().any(char::is_control)
                        })
                })
            {
                return Err(invalid());
            }
        }
        "lyrics.get" => {
            let lyrics: Lyrics = serde_json::from_value(result.clone()).map_err(|_| invalid())?;
            if lyrics.track_name.trim().is_empty()
                || lyrics.track_name.len() > 512
                || lyrics.artist_name.trim().is_empty()
                || lyrics.artist_name.len() > 512
                || lyrics
                    .album_name
                    .as_ref()
                    .is_some_and(|value| value.len() > 512)
                || lyrics
                    .plain
                    .as_ref()
                    .is_some_and(|value| value.len() > 32768)
                || lyrics
                    .synced
                    .as_ref()
                    .is_some_and(|value| value.len() > 32768)
                || lyrics.synced_lines.len() > 4096
                || lyrics
                    .synced_lines
                    .iter()
                    .any(|line| line.text.len() > 32768)
                || lyrics
                    .duration_secs
                    .is_some_and(|d| !d.is_finite() || d <= 0.0)
            {
                return Err(invalid());
            }
        }
        "metadata.images" => {
            let images: Vec<MediaImage> =
                serde_json::from_value(result.clone()).map_err(|_| invalid())?;
            if images.len() > 200 || images.iter().any(|image| !public_image_url(&image.url)) {
                return Err(invalid());
            }
        }
        "avatars.list" => {
            if !result.is_array() || result.as_array().is_some_and(|v| v.len() > 50) {
                return Err(invalid());
            }
        }
        "avatars.generate" => {
            let svg = result["svg"].as_str().ok_or_else(invalid)?;
            crate::avatars::validate_svg(svg).map_err(|_| invalid())?;
        }
        "intro.detect" | "markers.detect" => {
            let episodes = result.as_array().ok_or_else(invalid)?;
            if episodes.len() > 32
                || episodes.iter().any(|episode| {
                    episode["episodeId"]
                        .as_str()
                        .is_none_or(|id| id.is_empty() || id.len() > 128)
                        || episode["markers"].as_array().is_none_or(|markers| {
                            markers.len() > 8 || markers.iter().any(|m| !valid_timeline_marker(m))
                        })
                })
            {
                return Err(invalid());
            }
        }
        "intro.parse_chapters" | "markers.get" => {
            let markers = result.as_array().ok_or_else(invalid)?;
            if markers.len() > 8 || markers.iter().any(|m| !valid_timeline_marker(m)) {
                return Err(invalid());
            }
        }
        "intro.match_fingerprints" => {
            if !result.is_null()
                && (result["offsetA"]
                    .as_f64()
                    .is_none_or(|n| !n.is_finite() || n < 0.0)
                    || result["offsetB"]
                        .as_f64()
                        .is_none_or(|n| !n.is_finite() || n < 0.0)
                    || result["duration"]
                        .as_f64()
                        .is_none_or(|n| !n.is_finite() || n <= 0.0)
                    || result["score"]
                        .as_f64()
                        .is_none_or(|n| !n.is_finite() || !(0.0..=1.0).contains(&n)))
            {
                return Err(invalid());
            }
        }
        _ => return Err(invalid()),
    }
    Ok(result)
}
// The guest may only report on the exact copies it received. Bind boundaries
// to the input duration too, including responses from the provider cache.
pub(super) fn marker_result_matches_input(input: &Value, result: &Value) -> bool {
    let Some(inputs) = input["episodes"].as_array() else {
        return false;
    };
    let Some(outputs) = result.as_array() else {
        return false;
    };
    if inputs.len() < 2 || inputs.len() > 32 || outputs.len() > inputs.len() {
        return false;
    }
    let mut seen = std::collections::HashSet::new();
    outputs.iter().all(|output| {
        let Some(id) = output["episodeId"].as_str() else {
            return false;
        };
        let Some(source) = inputs.iter().find(|entry| entry["id"].as_str() == Some(id)) else {
            return false;
        };
        let Some(duration) = source["duration"]
            .as_f64()
            .filter(|d| d.is_finite() && *d > 0.0)
        else {
            return false;
        };
        seen.insert(id)
            && output["markers"].as_array().is_some_and(|markers| {
                markers.len() <= 8
                    && markers.iter().all(|marker| {
                        valid_timeline_marker(marker)
                            && marker["end"].as_f64().is_some_and(|end| end <= duration)
                    })
            })
    })
}

fn valid_timeline_marker(marker: &Value) -> bool {
    let (Some(start), Some(end), Some(confidence)) = (
        marker["start"].as_f64(),
        marker["end"].as_f64(),
        marker["confidence"].as_f64(),
    ) else {
        return false;
    };
    start.is_finite()
        && end.is_finite()
        && confidence.is_finite()
        && start >= 0.0
        && end > start
        && end - start
            <= crate::automation::max_marker_length(marker["markerType"].as_str().unwrap_or(""))
        && (0.0..=1.0).contains(&confidence)
        && marker["id"]
            .as_str()
            .is_some_and(|id| !id.is_empty() && id.len() <= 128)
        && matches!(
            marker["markerType"].as_str(),
            Some("intro" | "credits" | "recap" | "preview")
        )
        && matches!(
            marker["method"].as_str(),
            Some("fingerprint" | "chapter" | "silence" | "manual" | "black_frame")
        )
}
#[cfg(test)]
mod marker_tests {
    use super::*;

    #[test]
    fn detection_results_are_bound_to_submitted_copies_and_durations() {
        let input = json!({"episodes":[{"id":"a","duration":120.0},{"id":"b","duration":90.0}]});
        let marker = json!({"id":"m","start":10.0,"end":40.0,"confidence":0.95,"markerType":"intro","method":"fingerprint"});
        let valid = json!([{"episodeId":"a","markers":[marker.clone()]},{"episodeId":"b","markers":[marker.clone()]}]);
        assert!(marker_result_matches_input(&input, &valid));
        let mut unknown = valid.clone();
        unknown[1]["episodeId"] = json!("other");
        assert!(!marker_result_matches_input(&input, &unknown));
        let mut duplicate = valid.clone();
        duplicate[1]["episodeId"] = json!("a");
        assert!(!marker_result_matches_input(&input, &duplicate));
        let mut past_end = valid.clone();
        past_end[1]["markers"][0]["end"] = json!(91.0);
        assert!(!marker_result_matches_input(&input, &past_end));
        let mut bad_confidence = valid;
        bad_confidence[0]["markers"][0]["confidence"] = json!(1.1);
        assert!(!marker_result_matches_input(&input, &bad_confidence));
    }

    #[test]
    fn lyrics_result_is_typed_and_bounded() {
        let result = json!({"id":42,"trackName":"Song","artistName":"Artist","instrumental":false,"plain":"Words"});
        assert!(validate_result("lyrics.get", result.clone()).is_ok());
        assert!(validate_result("lyrics.get", json!({"lyrics":"untyped"})).is_err());
        let mut bad = result.clone();
        bad["synced"] = json!("x".repeat(32769));
        assert!(validate_result("lyrics.get", bad).is_err());
        let mut bad = result;
        bad["trackName"] = json!("");
        assert!(validate_result("lyrics.get", bad).is_err());
    }

    #[test]
    fn lyrics_operation_requires_metadata_permission() {
        let mut manifest = Manifest::default();
        assert_eq!(
            authorize_operation(&manifest, "lyrics.get").unwrap_err().0,
            StatusCode::FORBIDDEN
        );
        manifest.permissions.push("metadata.read".into());
        assert!(authorize_operation(&manifest, "lyrics.get").is_ok());
    }

    #[test]
    fn marker_operations_require_the_dedicated_permission() {
        let mut manifest = Manifest {
            permissions: vec!["metadata.read".into()],
            ..Default::default()
        };
        for operation in [
            "intro.detect",
            "markers.detect",
            "intro.match_fingerprints",
            "intro.parse_chapters",
            "markers.get",
        ] {
            assert_eq!(
                authorize_operation(&manifest, operation).unwrap_err().0,
                StatusCode::FORBIDDEN
            );
        }
        manifest.permissions.push("playback.markers".into());
        for operation in [
            "intro.detect",
            "markers.detect",
            "intro.match_fingerprints",
            "intro.parse_chapters",
            "markers.get",
        ] {
            assert!(authorize_operation(&manifest, operation).is_ok());
        }
        manifest.permissions.clear();
        assert!(authorize_operation(&manifest, "intro.detect").is_err());
    }

    #[test]
    fn rejects_unbounded_or_invalid_wasm_markers() {
        let valid = json!({"id":"m1","start":10.0,"end":40.0,"confidence":0.98,"markerType":"intro","method":"chapter"});
        assert!(validate_result("intro.parse_chapters", json!([valid.clone()])).is_ok());
        let mut invalid = valid;
        invalid["end"] = json!(1000.0);
        assert!(validate_result("intro.parse_chapters", json!([invalid])).is_err());
        assert!(
            validate_result("intro.detect", json!([{"episodeId":"ep","markers":"bad"}])).is_err()
        );
        assert!(
            validate_result(
                "intro.match_fingerprints",
                json!({"offsetA":0,"offsetB":0,"duration":-1,"score":1})
            )
            .is_err()
        );
    }
}
fn public_image_url(value: &str) -> bool {
    reqwest::Url::parse(value).is_ok_and(|url| {
        url.scheme() == "https"
            && url.host_str().is_some()
            && url.username().is_empty()
            && url.password().is_none()
    })
}
pub(super) fn catalogue_metadata(metadata: Value) -> Result<serde_json::Map<String, Value>, Error> {
    let mut fields = metadata
        .as_object()
        .cloned()
        .ok_or_else(|| err(StatusCode::BAD_REQUEST, "invalid_metadata"))?;
    for (source, target) in [
        ("summary", "plot"),
        ("synopsis", "plot"),
        ("originalTitle", "original_title"),
        ("originalLanguage", "original_language"),
        ("externalIds", "external_ids"),
        ("releaseDate", "premiered"),
    ] {
        if let Some(value) = fields.remove(source) {
            fields.insert(target.into(), value);
        }
    }
    // Artwork is explicitly imported and normalized, never installed by remote URL in metadata.
    for key in [
        "posterUrl",
        "poster_url",
        "backdropUrl",
        "backdrop_url",
        "logoUrl",
        "logo_url",
        "posters",
        "backdrops",
        "images",
    ] {
        fields.remove(key);
    }
    fields.retain(|_, v| !v.is_null() && !v.as_array().is_some_and(Vec::is_empty));
    Ok(fields)
}
pub(super) fn merge_metadata(
    previous: Option<String>,
    mut fields: serde_json::Map<String, Value>,
) -> Value {
    let mut merged = previous
        .and_then(|v| serde_json::from_str::<Value>(&v).ok())
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({}));
    if let Some(ids) = fields
        .get_mut("external_ids")
        .and_then(Value::as_object_mut)
        && let Some(existing) = merged["external_ids"].as_object()
    {
        for (key, value) in existing {
            ids.entry(key.clone()).or_insert_with(|| value.clone());
        }
    }
    if let Some(target) = merged.as_object_mut() {
        target.extend(fields);
    }
    merged
}

pub(super) async fn avatar_extensions(
    State(auth): State<AuthState>,
    headers: HeaderMap,
) -> Result<Json<Value>, Error> {
    auth.authenticate(&headers)
        .await
        .map_err(|s| err(s, "authentication_required"))?;
    let rows: Vec<String> = query_scalar("SELECT e.package_json FROM extensions e JOIN extension_publishers p ON p.id=e.publisher_id WHERE e.enabled=1 AND p.active=1 ORDER BY e.id")
        .fetch_all(auth.store.pool()).await.map_err(db)?;
    let extensions: Vec<Value> = rows
        .into_iter()
        .filter_map(|s| serde_json::from_str::<Package>(&s).ok())
        .filter(|p| p.manifest.permissions.iter().any(|v| v == "avatars"))
        .map(|p| json!({"id":p.manifest.id,"name":p.manifest.name}))
        .collect();
    Ok(Json(json!({"extensions":extensions})))
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct AvatarOperation {
    operation: String,
    #[serde(default)]
    pack: Option<String>,
    #[serde(default)]
    seed: Option<String>,
    #[serde(default)]
    apply: bool,
}
pub(super) async fn avatar_operation(
    State(auth): State<AuthState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(input): Json<AvatarOperation>,
) -> Result<Json<Value>, Error> {
    let actor = auth
        .authenticate(&headers)
        .await
        .map_err(|s| err(s, "authentication_required"))?;
    auth.require_csrf(&headers, &actor)
        .map_err(|s| err(s, "csrf_required"))?;
    if input.apply {
        return Err(err(StatusCode::FORBIDDEN, "avatar_gallery_required"));
    }
    if !matches!(
        input.operation.as_str(),
        "avatars.list" | "avatars.generate"
    ) || (input.apply && input.operation != "avatars.generate")
        || input.pack.as_ref().is_some_and(|v| v.len() > 80)
        || input.seed.as_ref().is_some_and(|v| v.len() > 128)
    {
        return Err(err(StatusCode::BAD_REQUEST, "invalid_input"));
    }
    let _slot = crate::extensions::runtime::try_acquire_execution(
        &id,
        crate::extensions::runtime::ExecutionClass::Interactive,
    )
    .ok_or_else(|| err(StatusCode::CONFLICT, "extension_busy"))?;
    let row: Option<(String, String)> =
        query_as("SELECT package_json,generation FROM extensions WHERE id=?")
            .bind(&id)
            .fetch_optional(auth.store.pool())
            .await
            .map_err(db)?;
    let (stored, generation) =
        row.ok_or_else(|| err(StatusCode::NOT_FOUND, "unknown_extension"))?;
    if !permitted(&auth, &headers, &id, "", &generation).await? {
        return Err(err(StatusCode::FORBIDDEN, "extension_permission_denied"));
    }
    let package: Package = serde_json::from_str(&stored)
        .map_err(|_| err(StatusCode::INTERNAL_SERVER_ERROR, "invalid_package"))?;
    authorize_operation(&package.manifest, &input.operation)?;
    // Avatar operations receive no library data and no network capability.
    let invocation = crate::extensions::runtime::Invocation::new(
        crate::extensions::storage::wasm(&auth.store, &package)
            .await
            .map_err(super::storage_error)?,
        ExtensionRequest {
            api_version: 1,
            operation: input.operation,
            input: json!({"pack":input.pack,"seed":input.seed}),
        },
    );
    let result = invoke_worker(&auth, &headers, &id, "", &generation, invocation).await?;
    Ok(Json(json!({"result":result,"applied":false})))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct ImportImage {
    pub(crate) work_id: String,
    pub(crate) url: String,
    pub(crate) kind: String,
    #[serde(default)]
    pub(crate) language: Option<String>,
    #[serde(default)]
    pub(crate) append: bool,
    #[serde(skip)]
    pub(crate) apply_collection_policy: bool,
}

static IMAGE_PREVIEWS: Semaphore = Semaphore::const_new(4);

pub(super) async fn download_provider_image(
    package: &Package,
    raw_url: &str,
) -> Result<(Vec<u8>, String), Error> {
    if raw_url.len() > 4096 {
        return Err(err(StatusCode::BAD_REQUEST, "invalid_image_url"));
    }
    let url = reqwest::Url::parse(raw_url)
        .map_err(|_| err(StatusCode::BAD_REQUEST, "invalid_image_url"))?;
    let host = url
        .host_str()
        .ok_or_else(|| err(StatusCode::BAD_REQUEST, "invalid_image_url"))?;
    if url.scheme() != "https"
        || !url.username().is_empty()
        || url.password().is_some()
        || url.port_or_known_default() != Some(443)
        || !package.manifest.http_hosts.iter().any(|v| v == host)
    {
        return Err(err(StatusCode::FORBIDDEN, "image_host_denied"));
    }
    let host = host.to_owned();
    let bytes = tokio::time::timeout(Duration::from_secs(12), async {
        let addresses: Vec<_> = tokio::net::lookup_host((host.as_str(), 443))
            .await
            .map_err(|_| err(StatusCode::BAD_GATEWAY, "image_dns_failed"))?
            .collect();
        if addresses.is_empty()
            || addresses
                .iter()
                .any(|a| crate::extensions::runtime::is_forbidden_ip(a.ip()))
        {
            return Err(err(StatusCode::FORBIDDEN, "image_host_denied"));
        }
        let client = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .resolve_to_addrs(&host, &addresses)
            .timeout(Duration::from_secs(10))
            .build()
            .map_err(|_| err(StatusCode::BAD_GATEWAY, "image_download_failed"))?;
        let mut response = client
            .get(url)
            .send()
            .await
            .map_err(|_| err(StatusCode::BAD_GATEWAY, "image_download_failed"))?;
        if !response.status().is_success() {
            return Err(err(StatusCode::BAD_GATEWAY, "image_download_failed"));
        }
        let raw_content = response
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .split(';')
            .next()
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        let content = if raw_content == "image/jpg" {
            "image/jpeg".to_owned()
        } else {
            raw_content
        };
        let mut bytes = Vec::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|_| err(StatusCode::BAD_GATEWAY, "image_download_failed"))?
        {
            if bytes.len() + chunk.len() > 10 * 1024 * 1024 {
                return Err(err(StatusCode::PAYLOAD_TOO_LARGE, "image_too_large"));
            }
            bytes.extend_from_slice(&chunk);
        }
        Ok((bytes, content))
    })
    .await
    .map_err(|_| err(StatusCode::REQUEST_TIMEOUT, "image_timeout"))??;

    Ok(bytes)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct PreviewImage {
    work_id: String,
    url: String,
}

pub(super) async fn preview_image(
    State(auth): State<AuthState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(input): Query<PreviewImage>,
) -> Result<axum::response::Response, Error> {
    use axum::response::IntoResponse;
    admin(&auth, &headers, false).await?;
    crate::feedback::authorized(&auth, &headers, &input.work_id, false)
        .await
        .map_err(|s| err(s, "work_denied"))?;
    let library: Option<String> = query_scalar("SELECT library_id FROM inventory_works WHERE id=?")
        .bind(&input.work_id)
        .fetch_optional(auth.store.pool())
        .await
        .map_err(db)?;
    let library = library.ok_or_else(|| err(StatusCode::NOT_FOUND, "unknown_work"))?;
    let row: Option<(String, String)> =
        query_as("SELECT package_json,generation FROM extensions WHERE id=? AND enabled=1")
            .bind(&id)
            .fetch_optional(auth.store.pool())
            .await
            .map_err(db)?;
    let (stored, generation) =
        row.ok_or_else(|| err(StatusCode::NOT_FOUND, "unknown_extension"))?;
    if !permitted(&auth, &headers, &id, &library, &generation).await? {
        return Err(err(StatusCode::FORBIDDEN, "extension_permission_denied"));
    }
    let package: Package = serde_json::from_str(&stored)
        .map_err(|_| err(StatusCode::INTERNAL_SERVER_ERROR, "invalid_package"))?;
    if !package.manifest.permissions.iter().any(|p| p == "images") {
        return Err(err(StatusCode::FORBIDDEN, "extension_permission_denied"));
    }
    let _slot = tokio::time::timeout(Duration::from_secs(12), IMAGE_PREVIEWS.acquire())
        .await
        .map_err(|_| err(StatusCode::SERVICE_UNAVAILABLE, "image_preview_busy"))?
        .map_err(|_| err(StatusCode::SERVICE_UNAVAILABLE, "image_preview_busy"))?;
    let (bytes, content) = download_provider_image(&package, &input.url).await?;
    let valid = matches!(
        (image::guess_format(&bytes).ok(), content.as_str()),
        (Some(image::ImageFormat::Jpeg), "image/jpeg")
            | (Some(image::ImageFormat::Png), "image/png")
            | (Some(image::ImageFormat::WebP), "image/webp")
    );
    if !valid {
        return Err(err(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "invalid_preview_image",
        ));
    }
    // Revalidate live grants after the network operation, before sending pixels.
    if !permitted(&auth, &headers, &id, &library, &generation).await? {
        return Err(err(StatusCode::FORBIDDEN, "extension_permission_denied"));
    }
    Ok((
        [
            (header::CONTENT_TYPE, content),
            (header::CACHE_CONTROL, "private, no-store".into()),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff".into()),
        ],
        bytes,
    )
        .into_response())
}

pub(crate) async fn import_image_direct(
    store: &IdentityStore,
    id: &str,
    input: ImportImage,
) -> Result<Json<Value>, Error> {
    import_image_checked(store, id, input, None).await
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EpisodeStillOutcome {
    Imported,
    SkippedExisting,
    SkippedLocked,
}

enum EpisodeStillPlan {
    Proceed {
        replace_id: Option<String>,
        source_url_hash: String,
    },
    Skip(EpisodeStillOutcome),
}

async fn plan_episode_still(
    store: &IdentityStore,
    work_id: &str,
    url: &str,
    replace_existing: bool,
) -> Result<EpisodeStillPlan, Error> {
    let row: Option<(String, Option<String>)> =
        query_as("SELECT kind, manual_json FROM inventory_works WHERE id=?")
            .bind(work_id)
            .fetch_optional(store.pool())
            .await
            .map_err(db)?;
    let Some((kind, manual_json)) = row else {
        return Err(err(StatusCode::NOT_FOUND, "unknown_work"));
    };
    if kind != "episode" {
        return Err(err(StatusCode::BAD_REQUEST, "episode_required"));
    }
    let locked = manual_json
        .as_deref()
        .and_then(|v| serde_json::from_str::<Value>(v).ok())
        .and_then(|v| v.get("artwork_locked").and_then(Value::as_bool))
        .unwrap_or(false);
    if locked {
        return Ok(EpisodeStillPlan::Skip(EpisodeStillOutcome::SkippedLocked));
    }

    let existing_entries: Vec<(String, Option<String>, Option<String>, i64)> = query_as(
        "SELECT e.id, e.provider, e.source_url_hash, CAST(COALESCE(a.pinned, 0) AS INTEGER) \
         FROM work_image_entries e \
         LEFT JOIN artwork_annotations a ON a.work_id=e.work_id AND a.image_id=e.id \
         WHERE e.work_id=? AND e.kind='thumb' \
         ORDER BY COALESCE(a.pinned, 0) DESC, e.position ASC, e.id ASC",
    )
    .bind(work_id)
    .fetch_all(store.pool())
    .await
    .map_err(db)?;

    let local_thumbs: i64 = query_scalar(
        "SELECT COUNT(*) FROM inventory_images i \
         LEFT JOIN work_image_hidden h ON h.work_id=i.work_id AND h.image_id=i.id \
         WHERE i.work_id=? AND i.role='thumb' AND i.available=1 AND h.image_id IS NULL",
    )
    .bind(work_id)
    .fetch_one(store.pool())
    .await
    .map_err(db)?;

    let source_url_hash = hex::encode(Sha256::digest(url.as_bytes()));
    if !replace_existing {
        if !existing_entries.is_empty() || local_thumbs > 0 {
            return Ok(EpisodeStillPlan::Skip(EpisodeStillOutcome::SkippedExisting));
        }
        return Ok(EpisodeStillPlan::Proceed {
            replace_id: None,
            source_url_hash,
        });
    }

    if existing_entries
        .iter()
        .any(|(_, provider, _, pinned)| provider.is_none() || *pinned != 0)
    {
        return Ok(EpisodeStillPlan::Skip(EpisodeStillOutcome::SkippedLocked));
    }
    if existing_entries
        .iter()
        .any(|(_, _, hash, _)| hash.as_deref() == Some(source_url_hash.as_str()))
    {
        return Ok(EpisodeStillPlan::Skip(EpisodeStillOutcome::SkippedExisting));
    }
    let replace_id = existing_entries
        .iter()
        .find(|(_, provider, _, _)| provider.is_some())
        .map(|(id, _, _, _)| id.clone());
    Ok(EpisodeStillPlan::Proceed {
        replace_id,
        source_url_hash,
    })
}

async fn upload_episode_still(
    store: &IdentityStore,
    extension_id: &str,
    work_id: &str,
    replace_id: Option<String>,
    source_url_hash: String,
    content_type: String,
    bytes: Vec<u8>,
) -> Result<(), Error> {
    let _ = crate::artwork::upload_internal(
        store,
        work_id.to_owned(),
        "thumb".into(),
        crate::artwork::ImageQuery {
            append: false,
            replace: replace_id,
            language: None,
            provider: Some(extension_id.to_owned()),
            source_url_hash: Some(source_url_hash),
            apply_collection_policy: false,
            ..Default::default()
        },
        content_type,
        bytes.into(),
    )
    .await
    .map_err(|s| err(s, "image_import_failed"))?;
    Ok(())
}

/// Persist strictly one `thumb` image for an episode work (never building a multi-image pool).
#[cfg(test)]
pub(crate) async fn store_episode_still_bytes(
    store: &IdentityStore,
    extension_id: &str,
    work_id: &str,
    url: &str,
    content_type: String,
    bytes: Vec<u8>,
    replace_existing: bool,
) -> Result<EpisodeStillOutcome, Error> {
    let (replace_id, source_url_hash) =
        match plan_episode_still(store, work_id, url, replace_existing).await? {
            EpisodeStillPlan::Skip(outcome) => return Ok(outcome),
            EpisodeStillPlan::Proceed {
                replace_id,
                source_url_hash,
            } => (replace_id, source_url_hash),
        };
    upload_episode_still(
        store,
        extension_id,
        work_id,
        replace_id,
        source_url_hash,
        content_type,
        bytes,
    )
    .await?;
    Ok(EpisodeStillOutcome::Imported)
}

/// Download and store strictly one `thumb` image per episode through the provider's allowlisted hosts.
pub(crate) async fn import_episode_still(
    store: &IdentityStore,
    extension_id: &str,
    work_id: &str,
    url: &str,
    replace_existing: bool,
) -> Result<EpisodeStillOutcome, Error> {
    let (replace_id, source_url_hash) =
        match plan_episode_still(store, work_id, url, replace_existing).await? {
            EpisodeStillPlan::Skip(outcome) => return Ok(outcome),
            EpisodeStillPlan::Proceed {
                replace_id,
                source_url_hash,
            } => (replace_id, source_url_hash),
        };
    let stored: Option<String> =
        query_scalar("SELECT package_json FROM extensions WHERE id=? AND enabled=1")
            .bind(extension_id)
            .fetch_optional(store.pool())
            .await
            .map_err(db)?;
    let stored = stored.ok_or_else(|| err(StatusCode::NOT_FOUND, "unknown_extension"))?;
    let package: Package = serde_json::from_str(&stored)
        .map_err(|_| err(StatusCode::INTERNAL_SERVER_ERROR, "invalid_package"))?;
    for permission in ["images", "metadata.write"] {
        if !package.manifest.permissions.iter().any(|p| p == permission) {
            return Err(err(StatusCode::FORBIDDEN, "extension_permission_denied"));
        }
    }
    let (bytes, content_type) = download_provider_image(&package, url).await?;
    upload_episode_still(
        store,
        extension_id,
        work_id,
        replace_id,
        source_url_hash,
        content_type,
        bytes,
    )
    .await?;
    Ok(EpisodeStillOutcome::Imported)
}
async fn import_image_checked(
    store: &IdentityStore,
    id: &str,
    input: ImportImage,
    authorization: Option<(&AuthState, &HeaderMap, Option<super::run::Background<'_>>)>,
) -> Result<Json<Value>, Error> {
    if !matches!(
        input.kind.as_str(),
        "poster" | "backdrop" | "logo" | "banner" | "thumb" | "illustration" | "disc" | "landscape"
    ) {
        return Err(err(StatusCode::BAD_REQUEST, "invalid_image_kind"));
    }
    if input
        .language
        .as_deref()
        .is_some_and(|v| !super::image_collection::valid_language(v))
    {
        return Err(err(StatusCode::BAD_REQUEST, "invalid_language"));
    }
    let library: Option<String> = query_scalar("SELECT library_id FROM inventory_works WHERE id=?")
        .bind(&input.work_id)
        .fetch_optional(store.pool())
        .await
        .map_err(db)?;
    let _library = library.ok_or_else(|| err(StatusCode::NOT_FOUND, "unknown_work"))?;
    let row: Option<(String, String)> =
        query_as("SELECT package_json,generation FROM extensions WHERE id=? AND enabled=1")
            .bind(id)
            .fetch_optional(store.pool())
            .await
            .map_err(db)?;
    let (stored, generation) =
        row.ok_or_else(|| err(StatusCode::NOT_FOUND, "unknown_extension"))?;
    let package: Package = serde_json::from_str(&stored)
        .map_err(|_| err(StatusCode::INTERNAL_SERVER_ERROR, "invalid_package"))?;
    for permission in ["images", "metadata.write"] {
        if !package.manifest.permissions.iter().any(|p| p == permission) {
            return Err(err(StatusCode::FORBIDDEN, "extension_permission_denied"));
        }
    }
    // A full pool downloads nothing: automatic collection stops at 12 images of a
    // kind, a manual choice only at the 64 images of a work.
    if input.append {
        let (same_kind, total): (i64, i64) = query_as(
            "SELECT COALESCE(SUM(CASE WHEN kind=? THEN 1 ELSE 0 END),0),COUNT(*) FROM work_image_entries WHERE work_id=?",
        )
        .bind(&input.kind)
        .bind(&input.work_id)
        .fetch_one(store.pool())
        .await
        .map_err(db)?;
        if (input.apply_collection_policy && same_kind >= 12) || total >= 64 {
            return Err(err(StatusCode::CONFLICT, "image_pool_full"));
        }
    }
    let bytes = download_provider_image(&package, &input.url).await?;

    if let Some((auth, headers, background)) = authorization
        && !super::run::worker_permitted(auth, headers, id, &_library, &generation, background)
            .await?
    {
        return Err(err(StatusCode::FORBIDDEN, "extension_permission_denied"));
    }
    let (_, result) = crate::artwork::upload_internal(
        store,
        input.work_id,
        input.kind,
        crate::artwork::ImageQuery {
            append: input.append,
            language: input.language,
            provider: Some(id.to_string()),
            source_url_hash: Some(hex::encode(Sha256::digest(input.url.as_bytes()))),
            apply_collection_policy: input.apply_collection_policy,
            ..Default::default()
        },
        bytes.1,
        bytes.0.into(),
    )
    .await
    .map_err(|s| err(s, "image_import_failed"))?;
    Ok(result)
}

pub(super) async fn import_image(
    State(auth): State<AuthState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(input): Json<ImportImage>,
) -> Result<Json<Value>, Error> {
    admin(&auth, &headers, true).await?;
    import_image_with_context(&auth, &headers, &id, input, None).await
}
pub(super) async fn import_image_with_context(
    auth: &AuthState,
    headers: &HeaderMap,
    id: &str,
    input: ImportImage,
    background: Option<super::run::Background<'_>>,
) -> Result<Json<Value>, Error> {
    let library: Option<String> = query_scalar("SELECT library_id FROM inventory_works WHERE id=?")
        .bind(&input.work_id)
        .fetch_optional(auth.store.pool())
        .await
        .map_err(db)?;
    let library = library.ok_or_else(|| err(StatusCode::NOT_FOUND, "unknown_work"))?;
    let generation: Option<String> = query_scalar("SELECT generation FROM extensions WHERE id=?")
        .bind(id)
        .fetch_optional(auth.store.pool())
        .await
        .map_err(db)?;
    let generation = generation.ok_or_else(|| err(StatusCode::NOT_FOUND, "unknown_extension"))?;
    if !super::run::worker_permitted(auth, headers, id, &library, &generation, background).await? {
        return Err(err(StatusCode::FORBIDDEN, "extension_permission_denied"));
    }
    let _slot = crate::extensions::runtime::try_acquire_execution(
        id,
        if background.is_some() {
            crate::extensions::runtime::ExecutionClass::Background
        } else {
            crate::extensions::runtime::ExecutionClass::Interactive
        },
    )
    .ok_or_else(|| err(StatusCode::CONFLICT, "extension_busy"))?;
    import_image_checked(&auth.store, id, input, Some((auth, headers, background))).await
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn image_previews_reject_untrusted_urls_and_non_admin_accounts() {
        let mut package = Package {
            manifest: Manifest {
                http_hosts: vec!["image.example.org".into(), "127.0.0.1".into()],
                ..Default::default()
            },
            publisher_id: String::new(),
            wasm: String::new(),
            sha256: String::new(),
            signature: String::new(),
            ml_dsa_signature: None,
        };
        for url in [
            "http://image.example.org/a.png",
            "https://image.example.org.evil/a.png",
            "https://user:pass@image.example.org/a.png",
            "https://image.example.org:8443/a.png",
            "https://127.0.0.1/a.png",
        ] {
            assert_eq!(
                download_provider_image(&package, url).await.unwrap_err().0,
                StatusCode::FORBIDDEN
            );
        }
        package.manifest.http_hosts.clear();
        assert_eq!(
            download_provider_image(&package, "https://image.example.org/a.png")
                .await
                .unwrap_err()
                .0,
            StatusCode::FORBIDDEN
        );
        let temp = tempfile::tempdir().unwrap();
        let store = IdentityStore::open(&temp.path().join("previews.sqlite"))
            .await
            .unwrap();
        query("INSERT INTO users(id,role) VALUES('reader','user')")
            .execute(store.pool())
            .await
            .unwrap();
        let token = "a".repeat(64);
        query("INSERT INTO sessions(token_hash,user_id,created_at,last_seen_at,expires_at) VALUES(?,'reader',unixepoch(),unixepoch(),unixepoch()+3600)").bind(crate::auth::hash(&token)).execute(store.pool()).await.unwrap();
        let auth = AuthState::new(store, "http://localhost".into())
            .await
            .unwrap();
        let request = || {
            Query(PreviewImage {
                work_id: "work".into(),
                url: "https://image.example.org/a.png".into(),
            })
        };
        assert_eq!(
            preview_image(
                State(auth.clone()),
                HeaderMap::new(),
                Path("provider".into()),
                request()
            )
            .await
            .unwrap_err()
            .0,
            StatusCode::UNAUTHORIZED
        );
        let mut headers = HeaderMap::new();
        headers.insert(
            header::COOKIE,
            HeaderValue::from_str(&format!("aether_session={token}")).unwrap(),
        );
        assert_eq!(
            preview_image(State(auth), headers, Path("provider".into()), request())
                .await
                .unwrap_err()
                .0,
            StatusCode::FORBIDDEN
        );
    }
    #[test]
    fn work_context_drives_series_search_and_candidate_details() {
        let context = WorkContext {
            library_id: "shows".into(),
            title: "Old".into(),
            year: Some(1999),
            kind: "series".into(),
            external_ids_json: r#"{"external":"old"}"#.into(),
            editorial_json: "{}".into(),
            manual_json: Some(
                r#"{"title":"Correct title","year":2020,"external_ids":{"external":"correct"}}"#
                    .into(),
            ),
        };
        let search = metadata_input(
            &context,
            "work",
            "metadata.search",
            &json!({"mediaType":"movie","libraryId":"other","config":{"secret":"foreign"}}),
        )
        .unwrap();
        assert_eq!(search["title"], "Correct title");
        assert_eq!(search["year"], 2020);
        assert_eq!(search["mediaType"], "tv_show");
        assert_eq!(search["externalIds"]["external"], "correct");
        let override_ids = metadata_input(
            &context,
            "work",
            "metadata.search",
            &json!({"externalIds":{"tmdb":"27205"}}),
        )
        .unwrap();
        assert_eq!(override_ids["externalIds"], json!({"tmdb":"27205"}));
        let title_only = metadata_input(
            &context,
            "work",
            "metadata.search",
            &json!({"externalIds":{}}),
        )
        .unwrap();
        assert_eq!(title_only["externalIds"], json!({}));
        for invalid in [
            json!({"imdb":"123"}),
            json!({"tmdb":"not-a-number"}),
            json!({"tmdb":42}),
        ] {
            assert!(
                metadata_input(
                    &context,
                    "work",
                    "metadata.search",
                    &json!({"externalIds":invalid})
                )
                .is_err()
            );
        }
        assert_eq!(search["libraryId"], "shows");
        assert!(search.get("config").is_none());
        assert!(metadata_input(&context, "work", "metadata.details", &json!({})).is_err());
        assert_eq!(
            metadata_input(
                &context,
                "work",
                "metadata.details",
                &json!({"id":"chosen"})
            )
            .unwrap()["id"],
            "chosen"
        );
    }
    #[test]
    fn operation_permissions_errors_and_catalogue_mapping_are_explicit() {
        let manifest = Manifest {
            permissions: vec!["metadata.read".into()],
            ..Default::default()
        };
        assert!(authorize_operation(&manifest, "metadata.search").is_ok());
        assert!(authorize_operation(&manifest, "metadata.images").is_err());
        assert!(authorize_operation(&manifest, "avatars.generate").is_err());
        let failure=validate_result("metadata.search",json!({"error":"missing_api_key","message":"secret https://example.invalid?api_key=secret"})).unwrap_err();
        assert_eq!(
            failure.1.0,
            json!({"error":"extension_error","pluginError":"missing_api_key"})
        );
        assert!(validate_result("metadata.search", json!({"title":"wrong shape"})).is_err());
        let value=catalogue_metadata(json!({"title":"Film","synopsis":"Plot","originalTitle":"Original","originalLanguage":"ja","externalIds":{"external":"id"},"posters":[{"url":"https://example.invalid"}],"posterUrl":"https://example.invalid","genres":[]})).unwrap();
        assert_eq!(value["plot"], "Plot");
        assert_eq!(value["original_title"], "Original");
        assert_eq!(value["original_language"], "ja");
        assert_eq!(value["external_ids"]["external"], "id");
        assert!(!value.contains_key("posters"));
        assert!(!value.contains_key("genres"));
        let merged = merge_metadata(
            Some(json!({"plot":"Keep plot","external_ids":{"first":"preserved"}}).to_string()),
            value,
        );
        assert_eq!(merged["external_ids"]["first"], "preserved");
        assert_eq!(merged["external_ids"]["external"], "id");
    }
}
