//! Integration tests for static asset serving under /app.
use aether_core::{
    auth::AuthState, identity::IdentityStore, node::Inventory, secure_app_with_web_dist,
};
use axum::{
    body::Body,
    http::{Request, StatusCode, header},
};
use http_body_util::BodyExt;
use tower::ServiceExt;
use zeroize::Zeroizing;

static ENV_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

#[tokio::test]
async fn static_web_serves_assets_and_applies_security_headers() {
    let _lock = ENV_LOCK.lock().await;
    let temp = tempfile::tempdir().unwrap();
    let web_dist = temp.path().join("custom_dist");
    std::fs::create_dir_all(web_dist.join("login")).unwrap();
    std::fs::write(
        web_dist.join("index.html"),
        "<!doctype html><html><body>Aether Test Index</body></html>",
    )
    .unwrap();
    std::fs::write(
        web_dist.join("login").join("index.html"),
        "<!doctype html><html><body>Aether Test Login</body></html>",
    )
    .unwrap();

    let db_path = temp.path().join("test_static.sqlite3");
    let store = IdentityStore::open(&db_path).await.unwrap();
    store
        .bootstrap("test-admin", Zeroizing::new("disposable test pass".into()))
        .await
        .unwrap();

    let origin = "http://127.0.0.1:3000".to_string();
    let auth = AuthState::new(store.clone(), origin.clone()).await.unwrap();
    let media_dir = temp.path().join("media");
    std::fs::create_dir_all(&media_dir).unwrap();
    let inventory = Inventory::local(media_dir).await.unwrap();

    let router = secure_app_with_web_dist(inventory, 3000, auth, web_dist)
        .await
        .unwrap();

    // 0. Request to / -> redirects to /app/
    let req = Request::builder()
        .uri("/")
        .header(header::HOST, "127.0.0.1:3000")
        .body(Body::empty())
        .unwrap();
    let res = router.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::TEMPORARY_REDIRECT);
    assert_eq!(res.headers().get(header::LOCATION).unwrap(), "/app/");

    // 0b. Request to /app
    let req = Request::builder()
        .uri("/app")
        .header(header::HOST, "127.0.0.1:3000")
        .body(Body::empty())
        .unwrap();
    let res = router.clone().oneshot(req).await.unwrap();
    assert!(res.status().is_redirection() || res.status() == StatusCode::OK);

    // 1. Request to /app/ -> returns 200 OK with custom index.html content
    let req = Request::builder()
        .uri("/app/")
        .header(header::HOST, "127.0.0.1:3000")
        .body(Body::empty())
        .unwrap();
    let res = router.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(
        res.headers().get(header::X_CONTENT_TYPE_OPTIONS).unwrap(),
        "nosniff"
    );
    assert_eq!(
        res.headers().get(header::CACHE_CONTROL).unwrap(),
        "no-store"
    );
    let csp = res
        .headers()
        .get(header::CONTENT_SECURITY_POLICY)
        .unwrap()
        .to_str()
        .unwrap();
    assert!(csp.contains("default-src 'none'"));
    assert!(csp.contains("script-src 'self'"));
    assert!(
        csp.contains("font-src 'self';"),
        "self-hosted fonts must load without data: URIs"
    );
    let body = res.into_body().collect().await.unwrap().to_bytes();
    let body_str = String::from_utf8(body.to_vec()).unwrap();
    assert!(body_str.contains("Aether Test Index"));

    // 2. Request to /app/login/ -> returns 200 OK with custom login content
    let req = Request::builder()
        .uri("/app/login/")
        .header(header::HOST, "127.0.0.1:3000")
        .body(Body::empty())
        .unwrap();
    let res = router.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let body = res.into_body().collect().await.unwrap().to_bytes();
    let body_str = String::from_utf8(body.to_vec()).unwrap();
    assert!(body_str.contains("Aether Test Login"));

    // 3. Request to missing file -> returns 404 Not Found
    let req = Request::builder()
        .uri("/app/nonexistent.js")
        .header(header::HOST, "127.0.0.1:3000")
        .body(Body::empty())
        .unwrap();
    let res = router.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::NOT_FOUND);

    // 3 bis. With the page for unknown addresses in the build, same status and that page
    std::fs::write(
        temp.path().join("custom_dist").join("404.html"),
        "<!doctype html><html><body>Aether Not Found</body></html>",
    )
    .unwrap();
    let req = Request::builder()
        .uri("/app/no/such/page/")
        .header(header::HOST, "127.0.0.1:3000")
        .body(Body::empty())
        .unwrap();
    let res = router.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::NOT_FOUND);
    let body = res.into_body().collect().await.unwrap().to_bytes();
    assert!(String::from_utf8_lossy(&body).contains("Aether Not Found"));

    // 4. Request to /app/ with mismatched host -> returns 403 Forbidden (guarantees local_security encloses /app)
    let req = Request::builder()
        .uri("/app/")
        .header(header::HOST, "malicious.attacker.com")
        .body(Body::empty())
        .unwrap();
    let res = router.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::FORBIDDEN);

    // 5. Authentik portal / mobile navigation:
    // Cross-site top-level navigation with Origin: https://authentik.dfmag.fr, sec-fetch-site: cross-site, sec-fetch-mode: navigate
    // Must succeed (200 OK) without 403 Forbidden!
    let req = Request::builder()
        .uri("/app/")
        .header(header::HOST, "127.0.0.1:3000")
        .header(header::ORIGIN, "https://authentik.dfmag.fr")
        .header("sec-fetch-site", "cross-site")
        .header("sec-fetch-mode", "navigate")
        .header("sec-fetch-dest", "document")
        .body(Body::empty())
        .unwrap();
    let res = router.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);

    // 6. Navigation to / with Origin from Authentik redirects to /app/ without 403 Forbidden
    let req = Request::builder()
        .uri("/")
        .header(header::HOST, "127.0.0.1:3000")
        .header(header::ORIGIN, "https://authentik.dfmag.fr")
        .header("sec-fetch-site", "cross-site")
        .header("sec-fetch-mode", "navigate")
        .header("sec-fetch-dest", "document")
        .body(Body::empty())
        .unwrap();
    let res = router.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::TEMPORARY_REDIRECT);

    store.close().await;
}

#[tokio::test]
async fn static_web_trusted_external_origin_from_env_or_oidc() {
    let _lock = ENV_LOCK.lock().await;
    let temp = tempfile::tempdir().unwrap();
    let web_dist = temp.path().join("trusted_dist");
    std::fs::create_dir_all(&web_dist).unwrap();
    std::fs::write(web_dist.join("index.html"), "Hello from Aether").unwrap();

    unsafe { std::env::set_var("MEDIA_ALLOWED_ORIGINS", "https://authentik.dfmag.fr") };

    let db_path = temp.path().join("trusted_origin_test.sqlite3");
    let store = IdentityStore::open(&db_path).await.unwrap();
    store
        .bootstrap("test-admin", Zeroizing::new("disposable test pass".into()))
        .await
        .unwrap();

    let origin = "http://127.0.0.1:3000".to_string();
    let auth = AuthState::new(store.clone(), origin.clone()).await.unwrap();
    assert!(auth.is_origin_allowed("https://authentik.dfmag.fr"));

    let media_dir = temp.path().join("media");
    std::fs::create_dir_all(&media_dir).unwrap();
    let inventory = Inventory::local(media_dir).await.unwrap();

    let router = secure_app_with_web_dist(inventory, 3000, auth, web_dist)
        .await
        .unwrap();

    // Authentik origin is accepted even without sec-fetch-mode: navigate (e.g. mobile browser sending Origin header)
    let req = Request::builder()
        .uri("/app/")
        .header(header::HOST, "127.0.0.1:3000")
        .header(header::ORIGIN, "https://authentik.dfmag.fr")
        .body(Body::empty())
        .unwrap();
    let res = router.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);

    // Untrusted attacker origin without navigate mode is still rejected with 403 Forbidden
    let req = Request::builder()
        .uri("/app/")
        .header(header::HOST, "127.0.0.1:3000")
        .header(header::ORIGIN, "https://evil.attacker.com")
        .body(Body::empty())
        .unwrap();
    let res = router.oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::FORBIDDEN);

    unsafe {
        std::env::remove_var("MEDIA_ALLOWED_ORIGINS");
    }
    store.close().await;
}
