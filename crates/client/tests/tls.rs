//! Roadmap 1.2: the applications' TLS configuration negotiates the hybrid
//! post-quantum group. Real handshakes, in memory, with `tls_config()`'s own
//! provider; only the trusted root is replaced by a throwaway one.

use rustls::{
    ClientConfig, ClientConnection, NamedGroup, RootCertStore, ServerConfig, ServerConnection,
    client::WebPkiServerVerifier,
    crypto::{
        SupportedKxGroup,
        aws_lc_rs::{self, kx_group},
    },
    pki_types::{PrivateKeyDer, PrivatePkcs8KeyDer},
};
use std::sync::Arc;

/// Handshakes with a server offering `groups` and returns the one negotiated.
fn negotiate(groups: Vec<&'static dyn SupportedKxGroup>) -> NamedGroup {
    let signed = rcgen::generate_simple_self_signed(vec!["localhost".to_owned()]).unwrap();
    let cert = signed.cert.der().clone();
    let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(signed.signing_key.serialize_der()));

    let mut provider = aws_lc_rs::default_provider();
    provider.kx_groups = groups;
    let server = ServerConfig::builder_with_provider(Arc::new(provider))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![cert.clone()], key)
        .unwrap();

    let mut client: ClientConfig = aether_client::tls_config().unwrap();
    let mut roots = RootCertStore::empty();
    roots.add(cert).unwrap();
    let verifier = WebPkiServerVerifier::builder_with_provider(
        Arc::new(roots),
        client.crypto_provider().clone(),
    )
    .build()
    .unwrap();
    client.dangerous().set_certificate_verifier(verifier);

    let mut client =
        ClientConnection::new(Arc::new(client), "localhost".try_into().unwrap()).unwrap();
    let mut server = ServerConnection::new(Arc::new(server)).unwrap();
    while client.is_handshaking() || server.is_handshaking() {
        let mut bytes = Vec::new();
        while client.wants_write() {
            client.write_tls(&mut bytes).unwrap();
        }
        let mut pending = bytes.as_slice();
        while !pending.is_empty() {
            server.read_tls(&mut pending).unwrap();
            server.process_new_packets().unwrap();
        }
        bytes.clear();
        while server.wants_write() {
            server.write_tls(&mut bytes).unwrap();
        }
        let mut pending = bytes.as_slice();
        while !pending.is_empty() {
            client.read_tls(&mut pending).unwrap();
            client.process_new_packets().unwrap();
        }
    }
    client.negotiated_key_exchange_group().unwrap().name()
}

#[test]
fn hybrid_group_wins_even_when_the_server_lists_classical_groups_first() {
    let group = negotiate(vec![
        kx_group::X25519,
        kx_group::SECP256R1,
        kx_group::SECP384R1,
        kx_group::X25519MLKEM768,
    ]);
    assert_eq!(group, NamedGroup::X25519MLKEM768);
}

#[test]
fn classical_server_is_still_reachable() {
    assert_eq!(negotiate(vec![kx_group::X25519]), NamedGroup::X25519);
}
