use axum::{
    Router,
    body::Body,
    http::{HeaderMap, Method, Response, StatusCode},
    routing::post,
};
use bytes::Bytes;
use media_contracts::{ids::NodeId, protocol::*};
use media_node::server::send_signed_http_request;

async fn reply(
    headers: HeaderMap,
    axum::extract::Path(mode): axum::extract::Path<String>,
) -> Response<Body> {
    let now = unix_now();
    let nonce = random_nonce_hex();
    let original = b"{\"authorized\":false}";
    let body = if mode == "tampered" {
        b"{\"authorized\":true}".as_slice()
    } else {
        original.as_slice()
    };
    let mut response = Response::new(Body::from(body));
    if mode == "redirect" {
        *response.status_mut() = StatusCode::TEMPORARY_REDIRECT;
        response
            .headers_mut()
            .insert("location", "http://169.254.169.254/".parse().unwrap());
    }
    if mode != "unsigned" {
        let signature = sign_internal_response(
            "test-secret",
            headers[HDR_NONCE].to_str().unwrap(),
            response.status().as_u16(),
            "test-node",
            "test-key",
            now,
            &nonce,
            &sha256_hex(original),
        );
        for (key, value) in [
            (HDR_RES_TIMESTAMP, now.to_string()),
            (HDR_RES_NONCE, nonce),
            (HDR_RES_SIGNATURE, signature),
        ] {
            response.headers_mut().insert(key, value.parse().unwrap());
        }
    }
    response
}

#[tokio::test]
async fn mandatory_response_proof_binds_bytes_and_rejects_redirects() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        axum::serve(listener, Router::new().route("/{mode}", post(reply)))
            .await
            .unwrap()
    });
    for mode in ["good", "unsigned", "tampered", "redirect"] {
        let result = send_signed_http_request(
            &url,
            "core-to-node",
            Method::POST,
            &format!("/{mode}"),
            &NodeId::new("test-node"),
            "test-key",
            "test-secret",
            None,
            Bytes::new(),
        )
        .await;
        assert_eq!(result.is_ok(), mode == "good", "{mode}");
    }
    server.abort();
}

#[tokio::test]
async fn https_never_sends_plaintext_http() {
    use tokio::io::AsyncReadExt;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("https://{}", listener.local_addr().unwrap());
    let capture = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut bytes = [0; 5];
        socket.read_exact(&mut bytes).await.unwrap();
        bytes
    });
    assert!(media_node::transport::connect(&url).await.is_err());
    let bytes = capture.await.unwrap();
    assert_eq!(bytes[0], 0x16, "TLS handshake record required");
    assert_eq!(bytes[1], 3);
}

#[tokio::test]
async fn missing_control_response_body_has_a_deadline() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut request = [0; 4096];
        assert!(socket.read(&mut request).await.unwrap() > 0);
        socket
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\n")
            .await
            .unwrap();
        tokio::time::sleep(std::time::Duration::from_secs(60)).await;
    });
    let result = send_signed_http_request(
        &url,
        "core-to-node",
        Method::POST,
        "/missing",
        &NodeId::new("test-node"),
        "test-key",
        "test-secret",
        None,
        Bytes::new(),
    )
    .await;
    assert_eq!(result.err().unwrap().kind(), std::io::ErrorKind::TimedOut);
    server.abort();
}

mod tls {
    use std::sync::Arc;
    use tokio_rustls::{
        TlsAcceptor,
        rustls::{
            NamedGroup, ServerConfig,
            crypto::aws_lc_rs::{self, kx_group},
            pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer},
        },
    };

    pub struct Ca {
        pub pem: String,
        issuer: rcgen::Issuer<'static, rcgen::KeyPair>,
    }

    pub fn ca(name: &str) -> Ca {
        let mut params = rcgen::CertificateParams::new(Vec::<String>::new()).unwrap();
        params
            .distinguished_name
            .push(rcgen::DnType::CommonName, name);
        params.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
        let key = rcgen::KeyPair::generate().unwrap();
        let pem = params.self_signed(&key).unwrap().pem();
        Ca {
            pem,
            issuer: rcgen::Issuer::new(params, key),
        }
    }

    /// A leaf for `localhost` signed by `ca`, expired when `expired` is set.
    pub fn leaf(ca: &Ca, expired: bool) -> (CertificateDer<'static>, PrivateKeyDer<'static>) {
        let mut params = rcgen::CertificateParams::new(vec!["localhost".to_owned()]).unwrap();
        if expired {
            params.not_before = rcgen::date_time_ymd(2020, 1, 1);
            params.not_after = rcgen::date_time_ymd(2021, 1, 1);
        }
        let key = rcgen::KeyPair::generate().unwrap();
        let cert = params.signed_by(&key, &ca.issuer).unwrap();
        (
            cert.der().clone(),
            PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key.serialize_der())),
        )
    }

    /// A one-shot TLS server; resolves to the group it negotiated, if any.
    pub async fn serve(
        leaf: (CertificateDer<'static>, PrivateKeyDer<'static>),
        groups: Vec<&'static dyn tokio_rustls::rustls::crypto::SupportedKxGroup>,
    ) -> (u16, tokio::task::JoinHandle<Option<NamedGroup>>) {
        let mut provider = aws_lc_rs::default_provider();
        provider.kx_groups = groups;
        let config = ServerConfig::builder_with_provider(Arc::new(provider))
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(vec![leaf.0], leaf.1)
            .unwrap();
        let acceptor = TlsAcceptor::from(Arc::new(config));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = tokio::spawn(async move {
            let (socket, _) = listener.accept().await.unwrap();
            let stream = acceptor.accept(socket).await.ok()?;
            stream
                .get_ref()
                .1
                .negotiated_key_exchange_group()
                .map(|g| g.name())
        });
        (port, server)
    }

    pub fn all_groups() -> Vec<&'static dyn tokio_rustls::rustls::crypto::SupportedKxGroup> {
        vec![
            kx_group::X25519,
            kx_group::SECP256R1,
            kx_group::SECP384R1,
            kx_group::X25519MLKEM768,
        ]
    }
}

/// Roadmap 1.3: facing a server that offers the hybrid group, the Node must
/// negotiate X25519MLKEM768, even when the server lists classical groups first.
#[tokio::test]
async fn node_to_core_tls_negotiates_the_hybrid_post_quantum_group() {
    use tokio_rustls::rustls::NamedGroup;
    let ca = tls::ca("Aether test CA");
    let (port, server) = tls::serve(tls::leaf(&ca, false), tls::all_groups()).await;
    let config = media_node::transport::client_config(Some(ca.pem.as_bytes())).unwrap();
    media_node::transport::connect_with(&format!("https://localhost:{port}"), config)
        .await
        .expect("handshake");
    assert_eq!(server.await.unwrap(), Some(NamedGroup::X25519MLKEM768));
}

/// A reverse proxy without ML-KEM support must still be reachable over X25519.
#[tokio::test]
async fn node_to_core_tls_falls_back_to_x25519_for_classical_servers() {
    use tokio_rustls::rustls::{NamedGroup, crypto::aws_lc_rs::kx_group};
    let ca = tls::ca("Aether test CA");
    let (port, server) = tls::serve(tls::leaf(&ca, false), vec![kx_group::X25519]).await;
    let config = media_node::transport::client_config(Some(ca.pem.as_bytes())).unwrap();
    media_node::transport::connect_with(&format!("https://localhost:{port}"), config)
        .await
        .expect("handshake");
    assert_eq!(server.await.unwrap(), Some(NamedGroup::X25519));
}

#[tokio::test]
async fn real_https_certificate_chain_hostname_and_expiry() {
    let trusted = tls::ca("Aether test CA");
    let other = tls::ca("Unrelated CA");
    for (case_name, signer, expired, hostname, expected) in [
        ("valid", &trusted, false, "localhost", true),
        ("valid", &trusted, false, "127.0.0.1", false),
        ("untrusted", &other, false, "localhost", false),
        ("expired", &trusted, true, "localhost", false),
    ] {
        let (port, server) = tls::serve(tls::leaf(signer, expired), tls::all_groups()).await;
        let config = media_node::transport::client_config(Some(trusted.pem.as_bytes())).unwrap();
        let result =
            media_node::transport::connect_with(&format!("https://{hostname}:{port}"), config)
                .await;
        assert_eq!(result.is_ok(), expected, "{case_name} {hostname}");
        server.await.unwrap();
    }
}

#[test]
fn internal_ca_file_without_certificate_is_refused() {
    assert!(media_node::transport::client_config(Some(b"not a certificate")).is_err());
}
