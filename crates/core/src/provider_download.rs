//! Bounded downloads and streams from hosts approved by a signed extension manifest.
use axum::{Json, http::StatusCode};
use serde_json::{Value, json};
use std::{net::SocketAddr, time::Duration};

type Error = (StatusCode, Json<Value>);
const MAX_DOWNLOAD_BYTES: usize = 10 * 1024 * 1024;
const MAX_REDIRECTS: usize = 4;

#[cfg(test)]
pub(crate) fn test_documents()
-> &'static std::sync::Mutex<std::collections::HashMap<String, Vec<u8>>> {
    static DOCUMENTS: std::sync::OnceLock<
        std::sync::Mutex<std::collections::HashMap<String, Vec<u8>>>,
    > = std::sync::OnceLock::new();
    DOCUMENTS.get_or_init(Default::default)
}

fn error(status: StatusCode, code: &str) -> Error {
    (status, Json(json!({"error": code})))
}

/// HTTPS on port 443 without credentials. `allowed_hosts` is `None` past a redirect: the approved
/// host chose where to send us.
fn checked_url(allowed_hosts: Option<&[String]>, raw_url: &str) -> Result<reqwest::Url, Error> {
    if raw_url.len() > 4096 {
        return Err(error(
            StatusCode::BAD_REQUEST,
            "provider_download_invalid_url",
        ));
    }
    let url = reqwest::Url::parse(raw_url)
        .map_err(|_| error(StatusCode::BAD_REQUEST, "provider_download_invalid_url"))?;
    let host = url
        .host_str()
        .ok_or_else(|| error(StatusCode::BAD_REQUEST, "provider_download_invalid_url"))?;
    if url.scheme() != "https"
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
        || url.port_or_known_default() != Some(443)
        || allowed_hosts.is_some_and(|hosts| !hosts.iter().any(|allowed| allowed == host))
    {
        return Err(error(
            StatusCode::FORBIDDEN,
            "provider_download_host_denied",
        ));
    }
    Ok(url)
}

fn check_addresses(addresses: &[SocketAddr]) -> Result<(), Error> {
    if addresses.is_empty()
        || addresses.len() > 32
        || addresses
            .iter()
            .any(|address| !crate::extensions::repositories::public_ip(address.ip()))
    {
        return Err(error(
            StatusCode::FORBIDDEN,
            "provider_download_host_denied",
        ));
    }
    Ok(())
}

pub(crate) async fn download(
    allowed_hosts: &[String],
    raw_url: &str,
    max_bytes: usize,
) -> Result<(Vec<u8>, String), Error> {
    if !(1..=MAX_DOWNLOAD_BYTES).contains(&max_bytes) {
        return Err(error(
            StatusCode::BAD_REQUEST,
            "provider_download_invalid_limit",
        ));
    }
    let url = checked_url(Some(allowed_hosts), raw_url)?;
    #[cfg(test)]
    if let Some(bytes) = test_documents().lock().unwrap().get(raw_url).cloned() {
        return if bytes.len() <= max_bytes {
            Ok((bytes, "text/plain".into()))
        } else {
            Err(error(
                StatusCode::PAYLOAD_TOO_LARGE,
                "provider_download_too_large",
            ))
        };
    }
    let host = url
        .host_str()
        .ok_or_else(|| error(StatusCode::BAD_REQUEST, "provider_download_invalid_url"))?
        .to_owned();
    tokio::time::timeout(Duration::from_secs(12), async {
        let addresses: Vec<_> = tokio::net::lookup_host((host.as_str(), 443))
            .await
            .map_err(|_| error(StatusCode::BAD_GATEWAY, "provider_download_dns_failed"))?
            .collect();
        check_addresses(&addresses)?;
        let client = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .resolve_to_addrs(&host, &addresses)
            .timeout(Duration::from_secs(10))
            .build()
            .map_err(|_| error(StatusCode::BAD_GATEWAY, "provider_download_failed"))?;
        let mut response = client
            .get(url)
            .header(reqwest::header::USER_AGENT, "Media-Subtitle-Client/1.0")
            .send()
            .await
            .map_err(|_| error(StatusCode::BAD_GATEWAY, "provider_download_failed"))?;
        if !response.status().is_success() {
            return Err(error(StatusCode::BAD_GATEWAY, "provider_download_failed"));
        }
        if response
            .content_length()
            .is_some_and(|length| length > max_bytes as u64)
        {
            return Err(error(
                StatusCode::PAYLOAD_TOO_LARGE,
                "provider_download_too_large",
            ));
        }
        let content = response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .unwrap_or("")
            .split(';')
            .next()
            .unwrap_or("")
            .to_owned();
        let mut bytes = Vec::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|_| error(StatusCode::BAD_GATEWAY, "provider_download_failed"))?
        {
            if chunk.len() > max_bytes.saturating_sub(bytes.len()) {
                return Err(error(
                    StatusCode::PAYLOAD_TOO_LARGE,
                    "provider_download_too_large",
                ));
            }
            bytes.extend_from_slice(&chunk);
        }
        Ok((bytes, content))
    })
    .await
    .map_err(|_| error(StatusCode::REQUEST_TIMEOUT, "provider_download_timeout"))?
}

/// Opens a document of any length, following the redirects of the approved host.
///
/// Media services hand out their files through ever-changing storage hosts. Every hop gets the
/// checks of the first one: HTTPS, and public addresses resolved once then pinned.
pub(crate) async fn open(
    allowed_hosts: &[String],
    raw_url: &str,
    range: Option<&reqwest::header::HeaderValue>,
) -> Result<reqwest::Response, Error> {
    let mut url = checked_url(Some(allowed_hosts), raw_url)?;
    let failed = || error(StatusCode::BAD_GATEWAY, "provider_download_failed");
    tokio::time::timeout(Duration::from_secs(20), async {
        for _ in 0..=MAX_REDIRECTS {
            let host = url.host_str().ok_or_else(failed)?.to_owned();
            let addresses: Vec<_> = tokio::net::lookup_host((host.as_str(), 443))
                .await
                .map_err(|_| error(StatusCode::BAD_GATEWAY, "provider_download_dns_failed"))?
                .collect();
            check_addresses(&addresses)?;
            // Only the opening is timed. The caller watches over the rest: reqwest's own read
            // timeout also runs while nobody reads, and would cut a paused title.
            let client = reqwest::Client::builder()
                .no_proxy()
                .redirect(reqwest::redirect::Policy::none())
                .resolve_to_addrs(&host, &addresses)
                .connect_timeout(Duration::from_secs(8))
                .build()
                .map_err(|_| failed())?;
            let mut request = client.get(url.clone());
            if let Some(range) = range {
                request = request.header(reqwest::header::RANGE, range);
            }
            let response = request.send().await.map_err(|_| failed())?;
            if !response.status().is_redirection() {
                return Ok(response);
            }
            url = redirect_target(&url, response.headers()).ok_or_else(failed)?;
        }
        Err(failed())
    })
    .await
    .map_err(|_| error(StatusCode::REQUEST_TIMEOUT, "provider_download_timeout"))?
}

fn redirect_target(
    from: &reqwest::Url,
    headers: &reqwest::header::HeaderMap,
) -> Option<reqwest::Url> {
    let location = headers.get(reqwest::header::LOCATION)?.to_str().ok()?;
    checked_url(None, from.join(location).ok()?.as_str()).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redirects_may_change_host_but_never_leave_https() {
        let from = reqwest::Url::parse("https://api.example.org/v1/tracks/1/stream").unwrap();
        let target = |location: &str| {
            let mut headers = reqwest::header::HeaderMap::new();
            headers.insert(reqwest::header::LOCATION, location.parse().unwrap());
            redirect_target(&from, &headers).map(String::from)
        };
        assert_eq!(
            target("https://storage.example.net/a.mp3?signature=x").as_deref(),
            Some("https://storage.example.net/a.mp3?signature=x")
        );
        assert_eq!(
            target("/v2/a.mp3").as_deref(),
            Some("https://api.example.org/v2/a.mp3")
        );
        for refused in [
            "http://storage.example.net/a.mp3",
            "https://storage.example.net:8443/a.mp3",
            "https://user:secret@storage.example.net/a.mp3",
            "file:///etc/passwd",
        ] {
            assert_eq!(target(refused), None, "{refused}");
        }
        assert!(redirect_target(&from, &Default::default()).is_none());
    }

    #[tokio::test]
    async fn streams_start_on_an_approved_host_with_a_public_address() {
        let allowed = vec!["127.0.0.1".to_owned()];
        for url in ["https://elsewhere.example/a.mp3", "https://127.0.0.1/a.mp3"] {
            let (status, _) = open(&allowed, url, None).await.unwrap_err();
            assert_eq!(status, StatusCode::FORBIDDEN, "{url}");
        }
    }

    #[test]
    fn urls_require_exact_approved_https_hosts_without_credentials_or_fragments() {
        let allowed = vec!["downloads.example.org".to_owned()];
        assert!(
            checked_url(
                Some(&allowed),
                "https://downloads.example.org/a.srt?token=opaque"
            )
            .is_ok()
        );
        for url in [
            "http://downloads.example.org/a.srt",
            "https://downloads.example.org:444/a.srt",
            "https://user@downloads.example.org/a.srt",
            "https://user:secret@downloads.example.org/a.srt",
            "https://downloads.example.org/a.srt#fragment",
            "https://sub.downloads.example.org/a.srt",
            "https://downloads.example.org.evil.example/a.srt",
            "https://127.0.0.1/a.srt",
        ] {
            assert!(checked_url(Some(&allowed), url).is_err(), "{url}");
        }
        assert!(checked_url(Some(&[]), "https://downloads.example.org/a.srt").is_err());
        assert!(checked_url(Some(&allowed), &"a".repeat(4097)).is_err());
    }

    #[test]
    fn dns_answers_must_all_be_public_and_bounded() {
        let public: SocketAddr = "93.184.216.34:443".parse().unwrap();
        assert!(check_addresses(&[public]).is_ok());
        assert!(check_addresses(&[]).is_err());
        assert!(check_addresses(&[public; 33]).is_err());
        for address in [
            "127.0.0.1:443",
            "10.0.0.1:443",
            "169.254.169.254:443",
            "100.64.0.1:443",
            "198.18.0.1:443",
            "[2002:7f00:1::]:443",
            "[::1]:443",
            "[fc00::1]:443",
            "[::ffff:127.0.0.1]:443",
        ] {
            let private = address.parse().unwrap();
            assert!(check_addresses(&[private]).is_err(), "{address}");
            assert!(check_addresses(&[public, private]).is_err(), "{address}");
        }
    }

    #[tokio::test]
    async fn invalid_limits_and_local_dns_are_rejected_without_http() {
        let allowed = vec!["localhost".to_owned()];
        for limit in [0, MAX_DOWNLOAD_BYTES + 1] {
            assert_eq!(
                download(&allowed, "https://localhost/a.srt", limit)
                    .await
                    .unwrap_err()
                    .0,
                StatusCode::BAD_REQUEST
            );
        }
        assert_eq!(
            download(&allowed, "https://localhost/a.srt", 1024)
                .await
                .unwrap_err()
                .0,
            StatusCode::FORBIDDEN
        );
    }
}
