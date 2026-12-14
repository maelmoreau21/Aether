//! Roadmap 1.2: the Core's outbound HTTPS (TMDb, *arr, OIDC, repositories,
//! notifications) goes through reqwest's `rustls` feature. Built the same way
//! here, it must negotiate the hybrid post-quantum group with a server that
//! offers it, even one listing classical groups first.

use rustls::{
    NamedGroup, ServerConfig, ServerConnection,
    crypto::aws_lc_rs::{self, kx_group},
    pki_types::{PrivateKeyDer, PrivatePkcs8KeyDer},
};
use std::{io::Write, net::TcpListener, sync::Arc};

#[tokio::test]
async fn outbound_https_negotiates_the_hybrid_post_quantum_group() {
    let signed = rcgen::generate_simple_self_signed(vec!["localhost".to_owned()]).unwrap();
    let cert = signed.cert.der().clone();
    let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(signed.signing_key.serialize_der()));
    let mut provider = aws_lc_rs::default_provider();
    provider.kx_groups = vec![
        kx_group::X25519,
        kx_group::SECP256R1,
        kx_group::SECP384R1,
        kx_group::X25519MLKEM768,
    ];
    let config = ServerConfig::builder_with_provider(Arc::new(provider))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![cert.clone()], key)
        .unwrap();

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = std::thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        let mut tls = ServerConnection::new(Arc::new(config)).unwrap();
        while tls.is_handshaking() {
            tls.complete_io(&mut socket).unwrap();
        }
        let group = tls.negotiated_key_exchange_group().unwrap().name();
        // Answer the request so that the client completes normally.
        let mut stream = rustls::Stream::new(&mut tls, &mut socket);
        let _ = std::io::Read::read(&mut stream, &mut [0u8; 4096]).unwrap();
        stream
            .write_all(b"HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n")
            .unwrap();
        stream.flush().unwrap();
        group
    });

    let response = reqwest::Client::builder()
        .no_proxy()
        .tls_certs_only([reqwest::Certificate::from_der(&cert).unwrap()])
        .build()
        .unwrap()
        .get(format!("https://localhost:{port}/"))
        .send()
        .await
        .expect("request");
    assert_eq!(response.status(), 204);
    assert_eq!(server.join().unwrap(), NamedGroup::X25519MLKEM768);
}
