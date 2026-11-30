//! Real client address for throttles, resolved once per request from the TCP peer.
//!
//! `X-Forwarded-For` and `X-Real-IP` are only believed when the TCP peer is a trusted
//! proxy (`MEDIA_TRUSTED_PROXIES`; by default loopback and the Docker bridge range
//! `172.16.0.0/12`, never the LAN ranges where browsers live). The
//! forwarded chain is then read from the right, skipping trusted hops, so a value the
//! client prepended itself is never used. The resolved address replaces both headers,
//! which keeps `extract_client_key` the single place handlers read it from.
use axum::{
    extract::{ConnectInfo, Request},
    http::{HeaderMap, HeaderValue},
    middleware::Next,
    response::Response,
};
use std::{
    net::{IpAddr, SocketAddr},
    sync::LazyLock,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Cidr {
    network: IpAddr,
    prefix: u8,
}

impl Cidr {
    fn parse(raw: &str) -> Option<Self> {
        let (address, prefix) = match raw.split_once('/') {
            Some((address, prefix)) => (address, Some(prefix.parse::<u8>().ok()?)),
            None => (raw, None),
        };
        let network = address.trim().parse::<IpAddr>().ok()?.to_canonical();
        let max = if network.is_ipv4() { 32 } else { 128 };
        let prefix = prefix.unwrap_or(max);
        (prefix <= max).then_some(Self { network, prefix })
    }

    pub(crate) fn contains(&self, ip: IpAddr) -> bool {
        match (self.network, ip.to_canonical()) {
            (IpAddr::V4(network), IpAddr::V4(ip)) => {
                let mask = u32::MAX
                    .checked_shl(32 - u32::from(self.prefix))
                    .unwrap_or(0);
                u32::from(network) & mask == u32::from(ip) & mask
            }
            (IpAddr::V6(network), IpAddr::V6(ip)) => {
                let mask = u128::MAX
                    .checked_shl(128 - u32::from(self.prefix))
                    .unwrap_or(0);
                u128::from(network) & mask == u128::from(ip) & mask
            }
            _ => false,
        }
    }
}

/// Where a reverse proxy sits in the supported deployments: on the host (loopback, or the
/// Docker gateway when it reaches a published port) or in a container on a Docker network.
/// The LAN ranges (`10/8`, `192.168/16`, IPv6 ULA and link-local) are left out: a browser
/// there could otherwise write any `X-Forwarded-For` and pick the address its login attempts
/// are counted under. A proxy on such an address is named in `MEDIA_TRUSTED_PROXIES`.
const DEFAULT_TRUSTED: [&str; 3] = ["127.0.0.0/8", "::1/128", "172.16.0.0/12"];

/// `MEDIA_TRUSTED_PROXIES`: comma-separated addresses or CIDR ranges; `none` trusts no proxy.
pub(crate) fn trusted_from(raw: Option<&str>) -> Vec<Cidr> {
    let Some(raw) = raw.map(str::trim) else {
        return DEFAULT_TRUSTED
            .iter()
            .filter_map(|c| Cidr::parse(c))
            .collect();
    };
    if raw.is_empty() || raw.eq_ignore_ascii_case("none") {
        return Vec::new();
    }
    raw.split(',')
        .map(str::trim)
        .filter(|entry| !entry.is_empty())
        .filter_map(|entry| {
            let parsed = Cidr::parse(entry);
            if parsed.is_none() {
                eprintln!("MEDIA_TRUSTED_PROXIES: entrée ignorée « {entry} »");
            }
            parsed
        })
        .collect()
}

static TRUSTED: LazyLock<Vec<Cidr>> =
    LazyLock::new(|| trusted_from(std::env::var("MEDIA_TRUSTED_PROXIES").ok().as_deref()));

/// The proxies of this Core, shared with the forwarded-proto check.
pub(crate) fn trusted() -> &'static [Cidr] {
    &TRUSTED
}

fn is_trusted(ip: IpAddr, trusted: &[Cidr]) -> bool {
    trusted.iter().any(|cidr| cidr.contains(ip))
}

/// A forwarding header from a peer outside the list is ignored. When that peer is on a
/// private network it is most likely a reverse proxy left out of the list: say so once.
fn warn_ignored_proxy(peer: IpAddr, headers: &HeaderMap) {
    static WARNED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    let private = match peer {
        IpAddr::V4(v4) => v4.is_private() || v4.is_link_local(),
        IpAddr::V6(v6) => v6.is_unique_local() || v6.is_unicast_link_local(),
    };
    if private
        && (headers.contains_key("x-forwarded-for") || headers.contains_key("x-real-ip"))
        && !WARNED.swap(true, std::sync::atomic::Ordering::Relaxed)
    {
        crate::server_log::remember(
            crate::server_log::Level::Warning,
            &format!(
                "X-Forwarded-For ignoré depuis {peer} : ajoutez l'adresse de votre reverse proxy \
                 à MEDIA_TRUSTED_PROXIES pour que les limites de connexion voient l'adresse réelle \
                 des clients"
            ),
        );
    }
}

pub(crate) fn resolve(peer: IpAddr, headers: &HeaderMap, trusted: &[Cidr]) -> IpAddr {
    let peer = peer.to_canonical();
    if !is_trusted(peer, trusted) {
        warn_ignored_proxy(peer, headers);
        return peer;
    }
    let mut hops: Vec<IpAddr> = headers
        .get_all("x-forwarded-for")
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .filter_map(|hop| super::util::parse_ip_or_socket(hop.trim()))
        .collect();
    let mut closest_trusted = None;
    while let Some(hop) = hops.pop() {
        if !is_trusted(hop, trusted) {
            return hop;
        }
        closest_trusted = Some(hop);
    }
    closest_trusted
        .or_else(|| {
            headers
                .get("x-real-ip")
                .and_then(|value| value.to_str().ok())
                .and_then(|value| super::util::parse_ip_or_socket(value.trim()))
        })
        .unwrap_or(peer)
}

/// Outermost layer of the served Core. Requests without a TCP peer (in-process tests)
/// are left untouched.
pub async fn resolve_client_ip(mut request: Request, next: Next) -> Response {
    if let Some(ConnectInfo(peer)) = request
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .copied()
    {
        let client = resolve(peer.ip(), request.headers(), &TRUSTED);
        let headers = request.headers_mut();
        headers.remove("x-real-ip");
        headers.remove("x-forwarded-for");
        if let Ok(value) = HeaderValue::from_str(&client.to_string()) {
            headers.insert("x-forwarded-for", value);
        }
    }
    next.run(request).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(raw: &str) -> IpAddr {
        raw.parse().unwrap()
    }

    fn forwarded(value: &str) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert("x-forwarded-for", value.parse().unwrap());
        headers
    }

    #[test]
    fn untrusted_peer_cannot_choose_its_address() {
        let trusted = trusted_from(None);
        let mut headers = forwarded("198.51.100.7");
        headers.insert("x-real-ip", "198.51.100.8".parse().unwrap());
        assert_eq!(
            resolve(ip("203.0.113.9"), &headers, &trusted),
            ip("203.0.113.9")
        );
    }

    #[test]
    fn trusted_proxy_chain_is_read_from_the_right() {
        let trusted = trusted_from(None);
        // The client prepended a forged hop; the proxy appended the real one.
        let headers = forwarded("198.51.100.7, 203.0.113.9, 172.18.0.2");
        assert_eq!(
            resolve(ip("127.0.0.1"), &headers, &trusted),
            ip("203.0.113.9")
        );
        assert_eq!(
            resolve(ip("::ffff:172.18.0.3"), &headers, &trusted),
            ip("203.0.113.9")
        );
    }

    #[test]
    fn lan_browsers_cannot_choose_their_address_by_default() {
        let trusted = trusted_from(None);
        // A browser on a home or office LAN forging the header keeps its own address,
        // so it cannot spread its login attempts over invented addresses.
        for peer in ["192.168.1.20", "10.0.0.7", "fd00::20", "fe80::1"] {
            let mut headers = forwarded("203.0.113.9");
            headers.insert("x-real-ip", "198.51.100.8".parse().unwrap());
            assert_eq!(resolve(ip(peer), &headers, &trusted), ip(peer), "{peer}");
        }
        // A proxy on the LAN is honoured once it is named.
        let named = trusted_from(Some("192.168.1.2"));
        assert_eq!(
            resolve(ip("192.168.1.2"), &forwarded("203.0.113.9"), &named),
            ip("203.0.113.9")
        );
    }

    #[test]
    fn local_clients_behind_proxy_and_real_ip_fallback() {
        let trusted = trusted_from(None);
        assert_eq!(
            resolve(ip("172.18.0.2"), &forwarded("192.168.1.5"), &trusted),
            ip("192.168.1.5")
        );
        let mut headers = HeaderMap::new();
        headers.insert("x-real-ip", "203.0.113.9".parse().unwrap());
        assert_eq!(
            resolve(ip("127.0.0.1"), &headers, &trusted),
            ip("203.0.113.9")
        );
        assert_eq!(
            resolve(ip("127.0.0.1"), &HeaderMap::new(), &trusted),
            ip("127.0.0.1")
        );
    }

    #[test]
    fn configured_proxies_replace_defaults() {
        let none = trusted_from(Some("none"));
        assert_eq!(
            resolve(ip("127.0.0.1"), &forwarded("203.0.113.9"), &none),
            ip("127.0.0.1")
        );
        let custom = trusted_from(Some("203.0.113.0/24, nope, 2001:db8::1"));
        assert_eq!(custom.len(), 2);
        assert_eq!(
            resolve(ip("203.0.113.4"), &forwarded("198.51.100.7"), &custom),
            ip("198.51.100.7")
        );
        assert_eq!(
            resolve(ip("10.0.0.2"), &forwarded("198.51.100.7"), &custom),
            ip("10.0.0.2")
        );
        assert_eq!(
            resolve(ip("2001:db8::1"), &forwarded("198.51.100.7"), &custom),
            ip("198.51.100.7")
        );
    }
}
