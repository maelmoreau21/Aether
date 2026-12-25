//! Titles missing from the library, found on an online service by an extension declaring the
//! `music.online` permission.
//!
//! The extension only describes titles. Their sound and cover start on one of its declared hosts
//! and are relayed by the Core, so browsers never contact the service.
use super::*;
use std::{collections::HashMap, sync::LazyLock, time::Instant};

/// Longest wait for an extension already answering another search.
const BUSY_RETRIES: usize = 32;
const FRESH: Duration = Duration::from_secs(600);
const MAX_SEARCHES: usize = 256;
const MAX_TRACKS: usize = 4096;
const MAX_ITEMS: usize = 50;

/// What an extension says of a title. Fields it adds are dropped.
#[derive(Clone, Debug, Deserialize, serde::Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Track {
    pub(crate) id: String,
    pub(crate) title: String,
    pub(crate) artist: String,
    #[serde(default)]
    pub(crate) album: String,
    #[serde(default)]
    pub(crate) duration: Option<f64>,
    #[serde(default)]
    pub(crate) cover_url: Option<String>,
    pub(crate) stream_url: String,
    /// Page of the title on the service, to credit it.
    #[serde(default)]
    pub(crate) page_url: Option<String>,
}

/// Ids travel in addresses: a closed alphabet keeps them there.
pub(crate) fn valid_id(id: &str) -> bool {
    (1..=128).contains(&id.len())
        && !id.starts_with('.')
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

fn valid(track: &Track) -> bool {
    let text = |value: &str| value.len() <= 512 && !value.chars().any(char::is_control);
    let url = |value: &str| {
        value.starts_with("https://") && value.len() <= 2048 && !value.chars().any(char::is_control)
    };
    valid_id(&track.id)
        && !track.title.trim().is_empty()
        && text(&track.title)
        && text(&track.artist)
        && text(&track.album)
        && track.duration.is_none_or(|d| d.is_finite() && d > 0.0)
        && url(&track.stream_url)
        && track.cover_url.as_deref().is_none_or(url)
        && track.page_url.as_deref().is_none_or(url)
}

/// The answer rebuilt from known fields, or nothing when any title is malformed.
pub(super) fn validate_result(operation: &str, result: Value) -> Option<Value> {
    if operation == "music.online.track" {
        let track: Track = serde_json::from_value(result).ok()?;
        return valid(&track).then(|| serde_json::to_value(track).ok())?;
    }
    let tracks: Vec<Track> = serde_json::from_value(result).ok()?;
    (tracks.len() <= MAX_ITEMS && tracks.iter().all(valid))
        .then(|| serde_json::to_value(tracks).ok())?
}

/// An enabled extension the account may use, through one of its music libraries.
pub(crate) struct Provider {
    package: Package,
    generation: String,
    library: String,
}

type Key = (String, String);
struct Kept<T>(Mutex<HashMap<Key, (Instant, T)>>);
impl<T: Clone> Kept<T> {
    fn new() -> Self {
        Self(Mutex::const_new(HashMap::new()))
    }
    async fn get(&self, key: &Key) -> Option<T> {
        let kept = self.0.lock().await;
        kept.get(key)
            .filter(|(at, _)| at.elapsed() < FRESH)
            .map(|(_, value)| value.clone())
    }
    async fn put(&self, limit: usize, items: impl IntoIterator<Item = (Key, T)>) {
        let mut kept = self.0.lock().await;
        for (key, value) in items {
            if kept.len() >= limit && !kept.contains_key(&key) {
                kept.retain(|_, (at, _)| at.elapsed() < FRESH);
                if kept.len() >= limit {
                    kept.clear();
                }
            }
            kept.insert(key, (Instant::now(), value));
        }
    }
}
/// Keyed by installation: its generation changes with every update.
static SEARCHES: LazyLock<Kept<Vec<Track>>> = LazyLock::new(Kept::new);
static TRACKS: LazyLock<Kept<Track>> = LazyLock::new(Kept::new);
/// One title is looked up at a time: its sound and its cover, asked for together, share the answer.
static LOOKUP: Mutex<()> = Mutex::const_new(());

/// Extensions the account may use, or the one named `only`. `libraries` are the music libraries
/// it can read: an extension limited to others does not answer.
pub(crate) async fn providers(
    auth: &AuthState,
    user: &str,
    libraries: &[String],
    only: Option<&str>,
) -> Result<Vec<Provider>, Error> {
    let rows: Vec<(String, String, String)> = query_as(
        "SELECT e.id,e.package_json,e.generation FROM extensions e \
         JOIN extension_publishers p ON p.id=e.publisher_id \
         WHERE e.enabled=1 AND p.active=1 AND e.package_json LIKE '%\"music.online\"%' \
         AND (?='' OR e.id=?) ORDER BY e.id LIMIT 8",
    )
    .bind(only.unwrap_or_default())
    .bind(only.unwrap_or_default())
    .fetch_all(auth.store.pool())
    .await
    .map_err(db)?;
    let mut found = Vec::new();
    for (id, stored, generation) in rows {
        let Ok(package) = serde_json::from_str::<Package>(&stored) else {
            continue;
        };
        if adapters::authorize_operation(&package.manifest, "music.online.search").is_err() {
            continue;
        }
        for library in libraries {
            if run::worker_permitted(
                auth,
                &HeaderMap::new(),
                &id,
                library,
                &generation,
                Some(run::Background::Reader { user }),
            )
            .await?
            {
                found.push(Provider {
                    package,
                    generation,
                    library: library.clone(),
                });
                break;
            }
        }
    }
    Ok(found)
}

impl Provider {
    pub(crate) fn id(&self) -> &str {
        &self.package.manifest.id
    }

    pub(crate) fn name(&self) -> &str {
        &self.package.manifest.name
    }

    fn key(&self, value: &str) -> Key {
        (
            format!("{}\0{}", self.id(), self.generation),
            value.to_owned(),
        )
    }

    pub(crate) async fn search(
        &self,
        auth: &AuthState,
        user: &str,
        words: &str,
    ) -> Result<Vec<Track>, Error> {
        let key = self.key(&words.to_lowercase());
        if let Some(tracks) = SEARCHES.get(&key).await {
            return Ok(tracks);
        }
        let answer = self
            .ask(auth, user, "music.online.search", json!({"query":words}))
            .await?;
        let tracks: Vec<Track> = serde_json::from_value(answer)
            .map_err(|_| err(StatusCode::UNPROCESSABLE_ENTITY, "invalid_output"))?;
        TRACKS
            .put(
                MAX_TRACKS,
                tracks.iter().map(|t| (self.key(&t.id), t.clone())),
            )
            .await;
        SEARCHES.put(MAX_SEARCHES, [(key, tracks.clone())]).await;
        Ok(tracks)
    }

    /// A title of an earlier search, asked for again when it is no longer at hand: a queue
    /// outlives the memory of the Core, and may be played through another one.
    async fn track(&self, auth: &AuthState, user: &str, id: &str) -> Result<Track, Error> {
        let key = self.key(id);
        if let Some(track) = TRACKS.get(&key).await {
            return Ok(track);
        }
        let _looking = LOOKUP.lock().await;
        if let Some(track) = TRACKS.get(&key).await {
            return Ok(track);
        }
        let answer = self
            .ask(auth, user, "music.online.track", json!({"id":id}))
            .await?;
        let track: Track = serde_json::from_value(answer)
            .ok()
            .filter(|track: &Track| track.id == id)
            .ok_or_else(|| err(StatusCode::UNPROCESSABLE_ENTITY, "invalid_output"))?;
        TRACKS.put(MAX_TRACKS, [(key, track.clone())]).await;
        Ok(track)
    }

    pub(crate) async fn stream(
        &self,
        auth: &AuthState,
        user: &str,
        id: &str,
        range: Option<&header::HeaderValue>,
    ) -> Result<reqwest::Response, Error> {
        let track = self.track(auth, user, id).await?;
        crate::provider_download::open(&self.package.manifest.http_hosts, &track.stream_url, range)
            .await
    }

    pub(crate) async fn cover(
        &self,
        auth: &AuthState,
        user: &str,
        id: &str,
    ) -> Result<reqwest::Response, Error> {
        let url = self
            .track(auth, user, id)
            .await?
            .cover_url
            .ok_or_else(|| err(StatusCode::NOT_FOUND, "no_cover"))?;
        crate::provider_download::open(&self.package.manifest.http_hosts, &url, None).await
    }

    async fn ask(
        &self,
        auth: &AuthState,
        user: &str,
        operation: &str,
        mut input: Value,
    ) -> Result<Value, Error> {
        let id = self.id();
        adapters::authorize_operation(&self.package.manifest, operation)?;
        let settings: Option<String> =
            query_scalar("SELECT settings_json FROM extension_settings WHERE extension_id=?")
                .bind(id)
                .fetch_optional(auth.store.pool())
                .await
                .map_err(db)?;
        let settings = settings
            .and_then(|text| serde_json::from_str::<Value>(&text).ok())
            .filter(Value::is_object)
            .unwrap_or_else(|| json!({}));
        input["apiVersion"] = json!(1);
        let invocation = runtime::Invocation {
            wasm: storage::wasm(&auth.store, &self.package)
                .await
                .map_err(storage_error)?,
            input: ExtensionRequest {
                api_version: 1,
                operation: operation.into(),
                input: metadata_input_with_settings(
                    input,
                    resolve_effective_extension_settings(id, settings),
                ),
            },
            allowed_hosts: self.package.manifest.http_hosts.clone(),
            auth_headers: std::collections::BTreeMap::new(),
        };
        let mut waited = 0;
        let _slot = loop {
            if let Some(slot) =
                runtime::try_acquire_execution(id, runtime::ExecutionClass::Interactive)
            {
                break slot;
            }
            waited += 1;
            if waited > BUSY_RETRIES {
                return Err(err(StatusCode::CONFLICT, "extension_busy"));
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        };
        run::invoke_worker_context(
            auth,
            &HeaderMap::new(),
            id,
            &self.library,
            &self.generation,
            invocation,
            Some(run::Background::Reader { user }),
            None,
        )
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn title() -> Value {
        json!({"id":"bVrd2zW","title":"Song","artist":"Someone","duration":181,
            "streamUrl":"https://api.example.org/v1/tracks/bVrd2zW/stream",
            "coverUrl":"https://api.example.org/content/a/480x480.jpg",
            "pageUrl":"https://example.org/someone/song","token":"secret"})
    }

    #[test]
    fn answers_keep_known_fields_only() {
        let answer = validate_result("music.online.search", json!([title()])).unwrap();
        assert_eq!(answer[0]["id"], "bVrd2zW");
        assert_eq!(answer[0]["album"], "");
        assert!(answer[0].get("token").is_none());
        assert!(validate_result("music.online.track", title()).is_some());
        assert!(validate_result("music.online.track", json!([title()])).is_none());
        assert!(validate_result("music.online.search", title()).is_none());
    }

    #[test]
    fn malformed_titles_are_refused() {
        for (field, value) in [
            ("id", json!("../admin")),
            ("id", json!("..")),
            ("id", json!("a/b")),
            ("id", json!("")),
            ("title", json!(" ")),
            ("title", json!("a\nb")),
            ("artist", json!("x".repeat(513))),
            ("duration", json!(0)),
            ("streamUrl", json!("http://api.example.org/a.mp3")),
            ("streamUrl", Value::Null),
            ("coverUrl", json!("data:image/png;base64,AA==")),
            ("pageUrl", json!("javascript:alert(1)")),
        ] {
            let mut bad = title();
            bad[field] = value.clone();
            assert!(
                validate_result("music.online.search", json!([title(), bad])).is_none(),
                "{field}: {value}"
            );
        }
        let many = vec![title(); MAX_ITEMS + 1];
        assert!(validate_result("music.online.search", json!(many)).is_none());
    }

    #[tokio::test]
    async fn kept_answers_stay_bounded() {
        let kept = Kept::<u32>::new();
        let key = |n: u32| ("extension".to_owned(), n.to_string());
        kept.put(3, (0..3).map(|n| (key(n), n))).await;
        assert_eq!(kept.get(&key(0)).await, Some(0));
        kept.put(3, [(key(3), 3)]).await;
        assert_eq!(kept.get(&key(3)).await, Some(3));
        assert!(kept.0.lock().await.len() <= 3);
    }
}
