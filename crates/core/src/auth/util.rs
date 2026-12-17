//! Session token, cookie, hashing and client-key helpers.
use axum::http::{HeaderMap, header};
use sha2::{Digest, Sha256};

pub(crate) const ABSOLUTE_SECONDS: i64 = 30 * 24 * 60 * 60;
pub(crate) const IDLE_SECONDS: i64 = 7 * 24 * 60 * 60;
pub(super) const COOKIE: &str = "aether_session";

pub(super) fn parse_ip_or_socket(raw: &str) -> Option<std::net::IpAddr> {
    if let Ok(ip) = raw.parse::<std::net::IpAddr>() {
        return Some(ip.to_canonical());
    }
    if let Ok(socket) = raw.parse::<std::net::SocketAddr>() {
        return Some(socket.ip().to_canonical());
    }
    None
}

/// Throttle identity of an address. One IPv6 subscriber or server holds a
/// whole /64 (2^64 addresses): keyed per address, every budget would be void.
fn throttle_key(ip: std::net::IpAddr) -> String {
    match ip {
        std::net::IpAddr::V4(v4) => format!("ip:{v4}"),
        std::net::IpAddr::V6(v6) => {
            let prefix = u128::from(v6) & !u128::from(u64::MAX);
            format!("ip:{}/64", std::net::Ipv6Addr::from(prefix))
        }
    }
}
pub fn extract_client_key(headers: &HeaderMap) -> String {
    if let Some(ip) = headers
        .get("x-forwarded-for")
        .and_then(|v| v.to_str().ok())
        .and_then(|f| f.split(',').next())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if let Some(parsed) = parse_ip_or_socket(ip) {
            return throttle_key(parsed);
        }
        let sanitized = ip
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | ':' | '-' | '_'))
            .take(64)
            .collect::<String>();
        if !sanitized.is_empty() {
            return format!("ip:{sanitized}");
        }
    }
    if let Some(real_ip) = headers
        .get("x-real-ip")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if let Some(parsed) = parse_ip_or_socket(real_ip) {
            return throttle_key(parsed);
        }
        let sanitized = real_ip
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | ':' | '-' | '_'))
            .take(64)
            .collect::<String>();
        if !sanitized.is_empty() {
            return format!("ip:{sanitized}");
        }
    }
    "ip:127.0.0.1".to_string()
}
pub(crate) fn device_label(headers: &HeaderMap) -> String {
    headers
        .get(header::USER_AGENT)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("Navigateur")
        .chars()
        .filter(|c| !c.is_control())
        .take(256)
        .collect()
}
/// Session, API-key, OIDC and pairing secrets: 256 random bits, 64 hex characters.
pub(crate) fn random_token() -> String {
    media_contracts::protocol::random_secret_hex()
}
pub(crate) fn hash(raw: &str) -> String {
    hex::encode(Sha256::digest(raw.as_bytes()))
}
pub(super) fn csrf(raw: &str) -> String {
    hash(&format!("csrf:{raw}"))
}
pub(super) fn constant_equal(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |d, (a, b)| d | (a ^ b)) == 0
}
/// How a sign-in hands its session back: a browser cookie (default) or, for
/// native applications, a token in the JSON body sent later as `Authorization: Bearer`.
#[derive(Clone, Copy, Default, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum TokenType {
    #[default]
    Cookie,
    Bearer,
}
/// A single `Authorization: Bearer <session token>` header. Anything else (another
/// scheme, a reverse proxy's JWT, repeated headers) is ignored rather than rejected,
/// so it can never break cookie authentication behind such a proxy.
pub(super) fn bearer_token(headers: &HeaderMap) -> Option<&str> {
    let mut values = headers.get_all(header::AUTHORIZATION).iter();
    let value = values.next()?;
    if values.next().is_some() {
        return None;
    }
    let (scheme, token) = value.to_str().ok()?.split_once(' ')?;
    let token = token.trim();
    let is_session = token.len() == 64 && token.bytes().all(|b| b.is_ascii_hexdigit());
    let is_api_key = crate::api_keys::is_api_key_token(token);
    (scheme.eq_ignore_ascii_case("bearer") && (is_session || is_api_key)).then_some(token)
}
pub(super) fn session_token(headers: &HeaderMap) -> Option<&str> {
    let mut found = None;
    for value in headers.get_all(header::COOKIE) {
        for pair in value.to_str().ok()?.split(';') {
            let Some((name, value)) = pair.trim().split_once('=') else {
                continue;
            };
            if name == COOKIE {
                if found.is_some()
                    || value.len() != 64
                    || !value.bytes().all(|b| b.is_ascii_hexdigit())
                {
                    return None;
                }
                found = Some(value);
            }
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extract_client_key_normalizes_ips_and_handles_proxies() {
        let mut headers = HeaderMap::new();
        assert_eq!(extract_client_key(&headers), "ip:127.0.0.1");

        headers.insert(
            "x-forwarded-for",
            "192.168.1.100, 10.0.0.1".parse().unwrap(),
        );
        assert_eq!(extract_client_key(&headers), "ip:192.168.1.100");

        headers.insert("x-forwarded-for", "::ffff:192.168.1.100".parse().unwrap());
        assert_eq!(extract_client_key(&headers), "ip:192.168.1.100");

        headers.remove("x-forwarded-for");
        headers.insert("x-real-ip", "2001:db8::1".parse().unwrap());
        assert_eq!(extract_client_key(&headers), "ip:2001:db8::/64");
        // Another address of the same /64 spends the same budget.
        headers.insert("x-real-ip", "2001:db8::abcd:1234:5678:9".parse().unwrap());
        assert_eq!(extract_client_key(&headers), "ip:2001:db8::/64");
        headers.insert("x-real-ip", "2001:db8:0:1::1".parse().unwrap());
        assert_eq!(extract_client_key(&headers), "ip:2001:db8:0:1::/64");

        headers.insert("x-forwarded-for", "192.168.1.100:54321".parse().unwrap());
        assert_eq!(extract_client_key(&headers), "ip:192.168.1.100");

        headers.remove("x-forwarded-for");
        headers.insert("x-real-ip", "[2001:db8::1]:8080".parse().unwrap());
        assert_eq!(extract_client_key(&headers), "ip:2001:db8::/64");
    }
}
