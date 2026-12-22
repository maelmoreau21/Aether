use aether_core::{
    admin_users, api_keys,
    auth::{self, AuthState},
    groups,
    identity::IdentityStore,
    libraries, local_security_with_store, mcp, playlists, product, remote,
};
use axum::{
    Router,
    body::Body,
    http::{Request, StatusCode},
};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use std::sync::{Arc, OnceLock};
use tower::ServiceExt;
use zeroize::Zeroizing;

const ORIGIN: &str = "http://127.0.0.1:3000";
const PASSWORD: &str = "integration account strong secret";

async fn setup() -> (
    tempfile::TempDir,
    IdentityStore,
    Router,
    String,
    String,
    String,
) {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("db.sqlite");
    let root = dir.path().join("media");
    std::fs::create_dir_all(&root).unwrap();
    let store = IdentityStore::open(&db).await.unwrap();
    store
        .bootstrap("admin", Zeroizing::new(PASSWORD.to_owned()))
        .await
        .unwrap();
    let auth = AuthState::new(store.clone(), ORIGIN.to_owned())
        .await
        .unwrap();

    let login = auth::router(auth.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/auth/login")
                .header("content-type", "application/json")
                .header("origin", ORIGIN)
                .body(Body::from(
                    json!({"login":"admin","password":PASSWORD}).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(login.status(), StatusCode::OK);
    let cookie = login
        .headers()
        .get("set-cookie")
        .unwrap()
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_owned();
    let csrf =
        serde_json::from_slice::<Value>(&login.into_body().collect().await.unwrap().to_bytes())
            .unwrap()["csrfToken"]
            .as_str()
            .unwrap()
            .to_owned();

    let mcp_dispatch: Arc<OnceLock<Router>> = Arc::new(OnceLock::new());
    let app = local_security_with_store(
        auth::router(auth.clone())
            .merge(admin_users::router(auth.clone()))
            .merge(api_keys::router(auth.clone()))
            .merge(groups::router(auth.clone()))
            .merge(libraries::router(auth.clone(), root))
            .merge(playlists::router(auth.clone()))
            .merge(product::router(auth.clone()))
            .merge(remote::router(auth.clone()))
            .merge(mcp::router(auth.clone(), mcp_dispatch.clone())),
        ORIGIN.to_owned(),
        Some(store.clone()),
        Vec::new(),
    );
    let _ = mcp_dispatch.set(app.clone());
    let created_user = req(
        &app,
        "/api/v1/admin/users",
        "POST",
        &cookie,
        &csrf,
        "",
        json!({"login":"reader","password":PASSWORD,"role":"user"}),
    )
    .await;
    assert_eq!(created_user.status(), StatusCode::CREATED);
    let user = body_json(created_user).await["id"]
        .as_str()
        .unwrap()
        .to_owned();
    (dir, store, app, cookie, csrf, user)
}

async fn req(
    app: &Router,
    path: &str,
    method: &str,
    cookie: &str,
    csrf: &str,
    bearer: &str,
    payload: Value,
) -> axum::response::Response {
    let mut builder = Request::builder()
        .method(method)
        .uri(path)
        .header("host", "127.0.0.1:3000");
    if !cookie.is_empty() {
        builder = builder.header("cookie", cookie).header("origin", ORIGIN);
    }
    if !csrf.is_empty() {
        builder = builder.header("x-csrf-token", csrf);
    }
    if !bearer.is_empty() {
        builder = builder.header("authorization", format!("Bearer {bearer}"));
    }
    let body = if payload.is_null() {
        Body::empty()
    } else {
        builder = builder.header("content-type", "application/json");
        Body::from(payload.to_string())
    };
    app.clone()
        .oneshot(builder.body(body).unwrap())
        .await
        .unwrap()
}

async fn body_json(resp: axum::response::Response) -> Value {
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    serde_json::from_slice(&bytes).unwrap()
}

#[tokio::test]
async fn mcp_code_mode_search_execute_and_scope_enforcement() {
    let (_dir, _store, app, cookie, csrf, user) = setup().await;

    // 1. Create a scoped API key with `mcp` + `api:read` (no libraryIds needed).
    let created = req(
        &app,
        "/api/v1/admin/api-keys",
        "POST",
        &cookie,
        &csrf,
        "",
        json!({
            "name": "MCP Reader",
            "userId": user,
            "libraryIds": [],
            "scopes": ["mcp", "api:read"],
            "neverExpires": true
        }),
    )
    .await;
    assert_eq!(created.status(), StatusCode::CREATED);
    let created_json = body_json(created).await;
    let token = created_json["token"].as_str().unwrap().to_owned();
    assert_eq!(created_json["scopes"], json!(["api:read", "mcp"]));

    // 2. MCP initialize + tools/list exposes only `search` and `execute`.
    let init = req(
        &app,
        "/mcp",
        "POST",
        "",
        "",
        &token,
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": { "protocolVersion": "2025-03-26" }
        }),
    )
    .await;
    assert_eq!(init.status(), StatusCode::OK);
    let init_json = body_json(init).await;
    assert_eq!(init_json["result"]["serverInfo"]["name"], "aether-mcp");

    let list = req(
        &app,
        "/mcp",
        "POST",
        "",
        "",
        &token,
        json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }),
    )
    .await;
    assert_eq!(list.status(), StatusCode::OK);
    let list_json = body_json(list).await;
    let tools = list_json["result"]["tools"].as_array().unwrap();
    let tool_names: Vec<&str> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert_eq!(tool_names, vec!["search", "execute"]);

    // 3. `search` with Code Mode JS against `spec`.
    let search_js = req(
        &app,
        "/mcp",
        "POST",
        "",
        "",
        &token,
        json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": {
                "name": "search",
                "arguments": {
                    "code": "return spec.endpoints.filter(e => e.tag === 'libraries').map(e => e.path);"
                }
            }
        }),
    )
    .await;
    assert_eq!(search_js.status(), StatusCode::OK);
    let search_json = body_json(search_js).await;
    assert_eq!(search_json["result"]["isError"], false);
    let search_text = search_json["result"]["content"][0]["text"]
        .as_str()
        .unwrap();
    assert!(search_text.contains("/api/v1/libraries"));

    // 4. `execute` calling `aether.get('/api/v1/auth/me')` + `console.log`.
    let exec_ok = req(
        &app,
        "/mcp",
        "POST",
        "",
        "",
        &token,
        json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "tools/call",
            "params": {
                "name": "execute",
                "arguments": {
                    "code": "const me = aether.get('/api/v1/auth/me'); console.log('user=' + me.data.user.login); return { status: me.status, login: me.data.user.login };"
                }
            }
        }),
    )
    .await;
    assert_eq!(exec_ok.status(), StatusCode::OK);
    let exec_json = body_json(exec_ok).await;
    assert_eq!(
        exec_json["result"]["isError"], false,
        "exec_json={exec_json}"
    );
    let exec_text = exec_json["result"]["content"][0]["text"].as_str().unwrap();
    assert!(
        exec_text.contains("\"login\": \"reader\""),
        "exec_text={exec_text}"
    );
    assert!(exec_text.contains("user=reader"), "exec_text={exec_text}");

    // 5. `api:read` key cannot perform mutating `POST` inside `execute` (gets 403).
    let exec_write_denied = req(
        &app,
        "/mcp",
        "POST",
        "",
        "",
        &token,
        json!({
            "jsonrpc": "2.0",
            "id": 5,
            "method": "tools/call",
            "params": {
                "name": "execute",
                "arguments": {
                    "code": "return aether.post('/api/v1/playlists', { name: 'Should fail' });"
                }
            }
        }),
    )
    .await;
    assert_eq!(exec_write_denied.status(), StatusCode::OK);
    let denied_json = body_json(exec_write_denied).await;
    let denied_text = denied_json["result"]["content"][0]["text"]
        .as_str()
        .unwrap();
    assert!(denied_text.contains("\"status\": 403"));

    // 6. Infinite loop in sandbox is stopped by runtime limits.
    let exec_loop = req(
        &app,
        "/mcp",
        "POST",
        "",
        "",
        &token,
        json!({
            "jsonrpc": "2.0",
            "id": 6,
            "method": "tools/call",
            "params": {
                "name": "execute",
                "arguments": {
                    "code": "while (true) {}"
                }
            }
        }),
    )
    .await;
    assert_eq!(exec_loop.status(), StatusCode::OK);
    let loop_json = body_json(exec_loop).await;
    assert_eq!(loop_json["result"]["isError"], true);

    // 7. `catalog:read`-only key is forbidden on `/mcp`.
    let cat_key = req(
        &app,
        "/api/v1/admin/api-keys",
        "POST",
        &cookie,
        &csrf,
        "",
        json!({
            "name": "Catalog Only",
            "userId": user,
            "libraryIds": [],
            "scopes": ["catalog:read"],
            "expiresInDays": 7
        }),
    )
    .await;
    // `catalog:read` alone requires non-empty libraryIds.
    assert_eq!(cat_key.status(), StatusCode::BAD_REQUEST);

    // 8. Non-`/api/v1/*` path inside `execute` is rejected by sandbox.
    let exec_ssrf = req(
        &app,
        "/mcp",
        "POST",
        "",
        "",
        &token,
        json!({
            "jsonrpc": "2.0",
            "id": 7,
            "method": "tools/call",
            "params": {
                "name": "execute",
                "arguments": {
                    "code": "return aether.get('/internal/v1/secret');"
                }
            }
        }),
    )
    .await;
    assert_eq!(exec_ssrf.status(), StatusCode::OK);
    let ssrf_json = body_json(exec_ssrf).await;
    assert_eq!(ssrf_json["result"]["isError"], true);

    // 9. `mcp` + `api:write` key can use `async`/`await` to create & read a playlist,
    //    and still cannot mint new API keys.
    let write_created = req(
        &app,
        "/api/v1/admin/api-keys",
        "POST",
        &cookie,
        &csrf,
        "",
        json!({
            "name": "MCP Writer",
            "userId": user,
            "libraryIds": [],
            "scopes": ["mcp", "api:write"],
            "neverExpires": true
        }),
    )
    .await;
    assert_eq!(write_created.status(), StatusCode::CREATED);
    let write_token = body_json(write_created).await["token"]
        .as_str()
        .unwrap()
        .to_owned();

    let exec_write = req(
        &app,
        "/mcp",
        "POST",
        "",
        "",
        &write_token,
        json!({
            "jsonrpc": "2.0",
            "id": 8,
            "method": "tools/call",
            "params": {
                "name": "execute",
                "arguments": {
                    "code": "const created = await aether.post('/api/v1/lists', { name: 'CodeMode Mix' }); const listed = await aether.get('/api/v1/lists'); const mint = await aether.post('/api/v1/admin/api-keys', { name: 'x', userId: 'u', libraryIds: [] }); return { createdStatus: created.status, listOk: listed.ok, hasCreated: listed.data.lists.some(l => l.name === 'CodeMode Mix'), mintStatus: mint.status };"
                }
            }
        }),
    )
    .await;
    assert_eq!(exec_write.status(), StatusCode::OK);
    let write_json = body_json(exec_write).await;
    assert_eq!(
        write_json["result"]["isError"], false,
        "write_json={write_json}"
    );
    let write_text = write_json["result"]["content"][0]["text"].as_str().unwrap();
    let parsed: Value = serde_json::from_str(write_text).unwrap();
    assert_eq!(parsed["createdStatus"], 200);
    assert_eq!(parsed["listOk"], true);
    assert_eq!(parsed["hasCreated"], true);
    assert_eq!(parsed["mintStatus"], 403);

    // 10. Search exposes remote & real music endpoints, and execute can call remote REST API.
    let search_remote = req(
        &app,
        "/mcp",
        "POST",
        "",
        "",
        &write_token,
        json!({
            "jsonrpc": "2.0",
            "id": 9,
            "method": "tools/call",
            "params": {
                "name": "search",
                "arguments": {
                    "code": "return { remote: spec.endpoints.filter(e => e.tag === 'remote').map(e => e.path), music: spec.endpoints.filter(e => e.tag === 'music').map(e => e.path) };"
                }
            }
        }),
    )
    .await;
    assert_eq!(search_remote.status(), StatusCode::OK);
    let sr_text = body_json(search_remote).await["result"]["content"][0]["text"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(
        sr_text.contains("/api/v1/remote/devices"),
        "sr_text={sr_text}"
    );
    assert!(
        sr_text.contains("/api/v1/remote/command"),
        "sr_text={sr_text}"
    );
    assert!(sr_text.contains("\"/api/v1/music\""), "sr_text={sr_text}");

    let exec_remote = req(
        &app,
        "/mcp",
        "POST",
        "",
        "",
        &write_token,
        json!({
            "jsonrpc": "2.0",
            "id": 10,
            "method": "tools/call",
            "params": {
                "name": "execute",
                "arguments": {
                    "code": "const devs = aether.get('/api/v1/remote/devices'); const bad = aether.post('/api/v1/remote/command', { to: 'tv-1', action: 'open' }); const missing = aether.post('/api/v1/remote/command', { to: 'tv-1', action: 'open', workId: 'w-1' }); return { devicesStatus: devs.status, devices: devs.data.devices, badStatus: bad.status, missingStatus: missing.status };"
                }
            }
        }),
    )
    .await;
    assert_eq!(exec_remote.status(), StatusCode::OK);
    let er_json = body_json(exec_remote).await;
    assert_eq!(er_json["result"]["isError"], false, "er_json={er_json}");
    let er_parsed: Value =
        serde_json::from_str(er_json["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(er_parsed["devicesStatus"], 200);
    assert_eq!(er_parsed["devices"], json!([]));
    assert_eq!(er_parsed["badStatus"], 400);
    assert_eq!(er_parsed["missingStatus"], 404);
}

/// A script can only end its own process: the Core answers, and keeps answering.
#[tokio::test]
async fn hostile_scripts_never_reach_the_core_process() {
    let (_dir, _store, app, cookie, csrf, user) = setup().await;
    let created = req(
        &app,
        "/api/v1/admin/api-keys",
        "POST",
        &cookie,
        &csrf,
        "",
        json!({"name":"MCP","userId":user,"libraryIds":[],"scopes":["mcp","api:read"],"neverExpires":true}),
    )
    .await;
    let token = body_json(created).await["token"]
        .as_str()
        .unwrap()
        .to_owned();
    let nested = "[".repeat(100_000);
    let scripts = [
        // Overflows the parser, then the JSON conversion of the result.
        nested.as_str(),
        "let o = {}; for (let i = 0; i < 90000; i++) { o = { o }; } return o;",
        // Memory exhaustion by doubling.
        "let s = 'xxxxxxxxxxxxxxxx'; for (let i = 0; i < 40; i++) { s += s; } return s.length;",
        // Larger than any script.
        &" ".repeat(300 * 1024),
    ];
    for tool in ["execute", "search"] {
        for code in &scripts {
            let answer = req(
                &app,
                "/mcp",
                "POST",
                "",
                "",
                &token,
                json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":tool,"arguments":{"code":code}}}),
            )
            .await;
            assert_eq!(answer.status(), StatusCode::OK);
            let blank = tool == "search" && code.trim().is_empty();
            assert_eq!(body_json(answer).await["result"]["isError"], !blank);
        }
    }
    let answer = req(
        &app,
        "/mcp",
        "POST",
        "",
        "",
        &token,
        json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"execute","arguments":{"code":"let n = 0; for (let i = 0; i < 60; i++) { try { aether.get('/api/v1/auth/me'); n++; } catch (e) { break; } } return n;"}}}),
    )
    .await;
    let answer = body_json(answer).await;
    assert_eq!(answer["result"]["content"][0]["text"], "50", "{answer}");
}
