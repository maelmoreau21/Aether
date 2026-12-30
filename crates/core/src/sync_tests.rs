//! Another journal linked by a device code: what it may read and change, and nothing else.
use crate::{
    auth::AuthState, database::query, identity::IdentityStore, node::Inventory, secure_app,
};
use axum::{
    Router,
    body::Body,
    http::{Request, StatusCode, header},
};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;
use zeroize::Zeroizing;

const ORIGIN: &str = "http://127.0.0.1:3000";
const PASSWORD: &str = "synthetic sync password";

struct Browser {
    cookie: String,
    csrf: String,
}

/// `by` is a signed-in browser, `key` a bearer token; neither is an anonymous caller.
async fn call(
    app: &Router,
    method: &str,
    path: &str,
    by: Option<&Browser>,
    key: Option<&str>,
    body: Value,
) -> (StatusCode, Value) {
    let mut request = Request::builder()
        .method(method)
        .uri(path)
        .header(header::HOST, "127.0.0.1:3000")
        .header(header::USER_AGENT, "Journal test")
        .header(header::CONTENT_TYPE, "application/json");
    if let Some(browser) = by {
        request = request
            .header(header::ORIGIN, ORIGIN)
            .header(header::COOKIE, &browser.cookie)
            .header("x-csrf-token", &browser.csrf);
    }
    if let Some(key) = key {
        request = request.header(header::AUTHORIZATION, format!("Bearer {key}"));
    }
    let response = app
        .clone()
        .oneshot(request.body(Body::from(body.to_string())).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

async fn sign_in(app: &Router, login: &str) -> Browser {
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/auth/login")
                .header(header::HOST, "127.0.0.1:3000")
                .header(header::ORIGIN, ORIGIN)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({"login": login, "password": PASSWORD}).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let cookie = response.headers()[header::SET_COOKIE].to_str().unwrap();
    let cookie = cookie.split(';').next().unwrap().to_owned();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let body: Value = serde_json::from_slice(&bytes).unwrap();
    Browser {
        cookie,
        csrf: body["csrfToken"].as_str().unwrap().to_owned(),
    }
}

/// Start, approve in the browser, collect the key.
async fn link(app: &Router, browser: &Browser) -> String {
    let (status, start) = call(
        app,
        "POST",
        "/api/v1/auth/device/start",
        None,
        None,
        json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let poll = json!({"secret": start["secret"], "tokenType": "sync"});
    let pending = call(
        app,
        "POST",
        "/api/v1/auth/device/poll",
        None,
        None,
        poll.clone(),
    )
    .await;
    assert_eq!(pending.1["status"], "pending");
    let code = json!({"code": start["code"]});
    let approved = call(
        app,
        "POST",
        "/api/v1/auth/device/approve",
        Some(browser),
        None,
        code,
    )
    .await;
    assert_eq!(approved.0, StatusCode::NO_CONTENT);
    let (status, granted) = call(
        app,
        "POST",
        "/api/v1/auth/device/poll",
        None,
        None,
        poll.clone(),
    )
    .await;
    assert_eq!(
        (status, &granted["tokenType"]),
        (StatusCode::OK, &json!("sync"))
    );
    // The code works once.
    assert_eq!(
        call(app, "POST", "/api/v1/auth/device/poll", None, None, poll)
            .await
            .0,
        StatusCode::GONE
    );
    granted["accessToken"].as_str().unwrap().to_owned()
}

#[tokio::test]
async fn a_linked_journal_syncs_opinions_and_nothing_else() {
    let temp = tempfile::tempdir().unwrap();
    let store = IdentityStore::open(&temp.path().join("core.sqlite3"))
        .await
        .unwrap();
    scenario(store, &temp).await;
}

#[tokio::test]
#[ignore = "requires a disposable, empty PostgreSQL 19 database and MEDIA_TEST_POSTGRES_URL"]
async fn postgres_syncs_the_same_way() {
    let temp = tempfile::tempdir().unwrap();
    let url = std::env::var("MEDIA_TEST_POSTGRES_URL").expect("set MEDIA_TEST_POSTGRES_URL");
    scenario(IdentityStore::open_postgres(&url).await.unwrap(), &temp).await;
}

async fn scenario(store: IdentityStore, temp: &tempfile::TempDir) {
    let admin = store
        .bootstrap("owner", Zeroizing::new(PASSWORD.into()))
        .await
        .unwrap()
        .to_string();
    let root = temp.path().to_string_lossy().into_owned();
    for (library, kind) in [
        ("films", "films"),
        ("shows", "series"),
        ("private", "films"),
    ] {
        query("INSERT INTO libraries(id,name,kind,node_id,root,enabled) VALUES(?,?,?,'local',?,1)")
            .bind(library)
            .bind(library)
            .bind(kind)
            .bind(&root)
            .execute(&store.pool)
            .await
            .unwrap();
    }
    for (id, library, kind, ids) in [
        (
            "heat",
            "films",
            "film",
            r#"{"tmdb":"949","imdb":"tt0113277"}"#,
        ),
        ("secret", "private", "film", "{}"),
        ("wire", "shows", "series", r#"{"tvdb":"79126"}"#),
        ("wire-1", "shows", "episode", "{}"),
    ] {
        query("INSERT INTO inventory_works(id,library_id,identity_key,title,title_sort,year,external_ids_json,kind) VALUES(?,?,?,?,?,1995,?,?)")
            .bind(id).bind(library).bind(id).bind(id).bind(id).bind(ids).bind(kind).execute(&store.pool).await.unwrap();
    }
    query("INSERT INTO inventory_seasons(id,series_id,season_number) VALUES('s1','wire',1)")
        .execute(&store.pool)
        .await
        .unwrap();
    query("INSERT INTO inventory_episodes(id,season_id,episode_number,work_id) VALUES('e1','s1',1,'wire-1')").execute(&store.pool).await.unwrap();
    // A member who shares the owner's password hash but not every library.
    query("INSERT INTO users(id,role) VALUES('member','user')")
        .execute(&store.pool)
        .await
        .unwrap();
    query("INSERT INTO local_credentials(user_id,login,password_hash) SELECT 'member','member',password_hash FROM local_credentials WHERE user_id=?")
        .bind(&admin).execute(&store.pool).await.unwrap();
    for library in ["films", "shows"] {
        query("INSERT INTO library_permissions(library_id,user_id) VALUES(?,'member')")
            .bind(library)
            .execute(&store.pool)
            .await
            .unwrap();
    }
    let auth = AuthState::new(store.clone(), ORIGIN.into()).await.unwrap();
    std::fs::create_dir_all(temp.path().join("media")).unwrap();
    let app = secure_app(
        Inventory::local(temp.path().join("media")).await.unwrap(),
        3000,
        auth,
    )
    .await
    .unwrap();

    let (status, about) = call(&app, "GET", "/api/v1/sync", None, None, Value::Null).await;
    assert_eq!(
        (status, &about["product"], &about["sync"]),
        (StatusCode::OK, &json!("Aether"), &json!(1))
    );
    assert_eq!(
        call(&app, "GET", "/api/v1/sync/library", None, None, Value::Null)
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );

    let browser = sign_in(&app, "member").await;
    let key = link(&app, &browser).await;
    let key = Some(key.as_str());

    // Only the libraries of the member, page after page.
    let mut items = vec![];
    let mut after = String::new();
    loop {
        let (status, page) = call(
            &app,
            "GET",
            &format!("/api/v1/sync/library?limit=1&after={after}"),
            None,
            key,
            Value::Null,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        items.extend(page["items"].as_array().unwrap().clone());
        match page["next"].as_str() {
            Some(next) => next.clone_into(&mut after),
            None => break,
        }
    }
    let ids: Vec<&str> = items.iter().map(|i| i["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["heat", "wire", "wire-1"]);
    assert_eq!(items[0]["ids"], json!({"tmdb": "949", "imdb": "tt0113277"}));
    assert_eq!(
        (
            &items[2]["series"],
            &items[2]["season"],
            &items[2]["episode"]
        ),
        (&json!("wire"), &json!(1), &json!(1))
    );

    // Partial changes: a rating never undoes a favourite, nor the reverse.
    let put = async |work: &str, body: Value| {
        call(
            &app,
            "PUT",
            &format!("/api/v1/sync/works/{work}"),
            None,
            key,
            body,
        )
        .await
    };
    assert_eq!(
        put("heat", json!({"favorite": true})).await.0,
        StatusCode::OK
    );
    let (_, state) = put(
        "heat",
        json!({"rating": 4.5, "watched": true, "watchedAt": 1_700_000_000}),
    )
    .await;
    assert_eq!(
        state,
        json!({"watched": true, "watchedAt": 1_700_000_000, "favorite": true, "rating": 4.5})
    );
    // Watched twice is watched once, at its first date; the web player sees the same state.
    let (_, state) = put("heat", json!({"watched": true})).await;
    assert_eq!(state["watchedAt"], 1_700_000_000);
    assert_eq!(
        call(
            &app,
            "GET",
            "/api/v1/progress/heat",
            Some(&browser),
            None,
            Value::Null
        )
        .await
        .1["watched"],
        true
    );
    assert_eq!(
        call(
            &app,
            "GET",
            "/api/v1/feedback/heat",
            Some(&browser),
            None,
            Value::Null
        )
        .await
        .1,
        json!({"favorite": true, "rating": 4.5})
    );
    // Opened again and left after ten seconds: still watched, but no date until the end is reached.
    query("UPDATE playback_progress SET position_seconds=10,duration_seconds=6000,updated_at=1800000000 WHERE work_id='heat'").execute(&store.pool).await.unwrap();
    let (_, state) = put("heat", json!({"favorite": true})).await;
    assert_eq!(
        (&state["watched"], &state["watchedAt"]),
        (&json!(true), &Value::Null)
    );
    query("UPDATE playback_progress SET position_seconds=5500 WHERE work_id='heat'")
        .execute(&store.pool)
        .await
        .unwrap();
    let (_, state) = put("heat", json!({"favorite": true})).await;
    assert_eq!(state["watchedAt"], 1_800_000_000);
    let (_, state) = put("heat", json!({"watched": false, "rating": 0})).await;
    assert_eq!(
        state,
        json!({"watched": false, "watchedAt": null, "favorite": true, "rating": null})
    );
    assert_eq!(
        put("wire-1", json!({"watched": true})).await.0,
        StatusCode::OK
    );

    for (work, body, expected) in [
        ("secret", json!({"rating": 3}), StatusCode::FORBIDDEN),
        ("nowhere", json!({"rating": 3}), StatusCode::FORBIDDEN),
        (
            "wire",
            json!({"watched": true}),
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
        (
            "heat",
            json!({"rating": 4.2}),
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
        (
            "heat",
            json!({"rating": -1}),
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
        (
            "heat",
            json!({"position": 12}),
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
    ] {
        assert_eq!(put(work, body.clone()).await.0, expected, "{work} {body}");
    }

    // The key opens nothing else, and no other credential opens the sync routes.
    for (method, path) in [
        ("GET", "/api/v1/catalog"),
        ("GET", "/api/v1/progress"),
        ("PUT", "/api/v1/feedback/heat"),
        ("GET", "/api/v1/account/sessions"),
        ("GET", "/api/v1/admin/api-keys"),
        ("GET", "/api/v1/integrations/catalog"),
        ("POST", "/api/v1/mcp"),
        ("POST", "/api/v1/auth/device/approve"),
    ] {
        let (status, _) = call(&app, method, path, None, key, json!({})).await;
        assert!(
            matches!(status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN),
            "{method} {path} {status}"
        );
    }
    assert_eq!(
        call(
            &app,
            "GET",
            "/api/v1/sync/library",
            Some(&browser),
            None,
            Value::Null
        )
        .await
        .0,
        StatusCode::UNAUTHORIZED
    );

    // The member chooses the direction in Aether; the journal learns it, and both sides hold to it.
    let shown = async || {
        call(
            &app,
            "GET",
            "/api/v1/account/sync",
            Some(&browser),
            None,
            Value::Null,
        )
        .await
        .1
    };
    let journal = shown().await["journals"][0].clone();
    assert_eq!(
        (&journal["name"], &journal["direction"]),
        (&json!("Journal test"), &json!("both"))
    );
    let turn = async |direction: &str| {
        let path = format!(
            "/api/v1/account/sync/journals/{}",
            journal["id"].as_str().unwrap()
        );
        let body = json!({"direction": direction});
        let turned = call(&app, "PUT", &path, Some(&browser), None, body).await;
        assert_eq!(turned.0, StatusCode::NO_CONTENT);
        let about = call(&app, "GET", "/api/v1/sync", None, key, Value::Null).await;
        assert_eq!(about.1["direction"], direction);
    };
    let first = async || {
        let path = "/api/v1/sync/library?limit=1";
        call(&app, "GET", path, None, key, Value::Null).await.1["items"][0].clone()
    };
    put("heat", json!({"rating": 4})).await;
    turn("export").await;
    let (status, state) = put("heat", json!({"rating": 1, "watched": true})).await;
    assert_eq!(
        (status, &state["rating"], &state["watched"]),
        (StatusCode::OK, &json!(4.0), &json!(false))
    );
    turn("import").await;
    assert_eq!(put("heat", json!({"rating": 2})).await.1["rating"], 2.0);
    assert_eq!(first().await["rating"], Value::Null, "nothing is given");
    turn("both").await;
    assert_eq!(first().await["rating"], 2.0);

    // Listed with the devices, and ended from there.
    let (_, sessions) = call(
        &app,
        "GET",
        "/api/v1/account/sessions",
        Some(&browser),
        None,
        Value::Null,
    )
    .await;
    let listed = sessions["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["link"] == true)
        .unwrap()
        .clone();
    assert_eq!(listed["device"], "Journal test");
    let end = format!(
        "/api/v1/account/sessions/{}",
        listed["id"].as_str().unwrap()
    );
    let owner = sign_in(&app, "owner").await;
    assert_eq!(
        call(&app, "DELETE", &end, Some(&owner), None, Value::Null)
            .await
            .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        call(&app, "DELETE", &end, Some(&browser), None, Value::Null)
            .await
            .0,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        call(&app, "GET", "/api/v1/sync/library", None, key, Value::Null)
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );

    // A journal can leave by itself, and signing out everywhere ends the links too.
    let gone = link(&app, &browser).await;
    assert_eq!(
        call(
            &app,
            "DELETE",
            "/api/v1/sync",
            None,
            Some(&gone),
            Value::Null
        )
        .await
        .0,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        call(
            &app,
            "GET",
            "/api/v1/sync/library",
            None,
            Some(&gone),
            Value::Null
        )
        .await
        .0,
        StatusCode::UNAUTHORIZED
    );
    // Disabled then enabled again, or a lost device reported: the old key does not come back.
    let member = "/api/v1/admin/users/member";
    let disabled = |on: bool| json!({"role": "user", "disabled": on, "displayName": null});
    // Three codes a minute per address: this test asks for more.
    query("DELETE FROM login_throttle")
        .execute(&store.pool)
        .await
        .unwrap();
    let old = link(&app, &browser).await;
    for on in [true, false] {
        let status = call(&app, "PUT", member, Some(&owner), None, disabled(on))
            .await
            .0;
        assert!(status.is_success(), "{status}");
    }
    assert_eq!(
        call(
            &app,
            "GET",
            "/api/v1/sync/library",
            None,
            Some(&old),
            Value::Null
        )
        .await
        .0,
        StatusCode::UNAUTHORIZED
    );
    let browser = sign_in(&app, "member").await;
    let old = link(&app, &browser).await;
    let status = call(
        &app,
        "DELETE",
        &format!("{member}/security"),
        Some(&owner),
        None,
        Value::Null,
    )
    .await
    .0;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(
        call(
            &app,
            "GET",
            "/api/v1/sync/library",
            None,
            Some(&old),
            Value::Null
        )
        .await
        .0,
        StatusCode::UNAUTHORIZED
    );
    query("DELETE FROM login_throttle")
        .execute(&store.pool)
        .await
        .unwrap();
    let browser = sign_in(&app, "member").await;
    let last = link(&app, &browser).await;
    assert_eq!(
        call(
            &app,
            "DELETE",
            "/api/v1/account/sessions",
            Some(&browser),
            None,
            Value::Null
        )
        .await
        .0,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        call(
            &app,
            "GET",
            "/api/v1/sync/library",
            None,
            Some(&last),
            Value::Null
        )
        .await
        .0,
        StatusCode::UNAUTHORIZED
    );
}

/// `cargo test --release -p aether-core --lib sync::tests -- --ignored --nocapture large`
async fn large(store: IdentityStore, temp: &tempfile::TempDir) {
    store
        .bootstrap("owner", Zeroizing::new(PASSWORD.into()))
        .await
        .unwrap();
    let numbers = |n: i64| {
        format!("WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i<{n})")
    };
    query("INSERT INTO libraries(id,name,kind,node_id,root,enabled) VALUES('films','films','films','local','/films',1),('shows','shows','series','local','/shows',1)").execute(&store.pool).await.unwrap();
    for (count, id, library, kind) in [
        (20_000, "'f'||(i*7919%20011)||'-'||i", "films", "film"),
        (2_000, "'s'||i", "shows", "series"),
        (80_000, "'e'||(i*7919%80021)||'-'||i", "shows", "episode"),
    ] {
        let sql = format!(
            "INSERT INTO inventory_works(id,library_id,identity_key,title,title_sort,external_ids_json,kind) {} SELECT {id},'{library}',{id},'t','t','{{}}','{kind}' FROM n",
            numbers(count)
        );
        sqlx::query(sqlx::AssertSqlSafe(sql))
            .execute(&store.pool)
            .await
            .unwrap();
    }
    query("ANALYZE").execute(&store.pool).await.unwrap();
    let auth = AuthState::new(store, ORIGIN.into()).await.unwrap();
    let media = temp.path().join("media");
    std::fs::create_dir_all(&media).unwrap();
    let app = secure_app(Inventory::local(media).await.unwrap(), 3000, auth)
        .await
        .unwrap();
    let key = link(&app, &sign_in(&app, "owner").await).await;
    let (began, mut after, mut count) = (std::time::Instant::now(), String::new(), 0);
    loop {
        let path = format!("/api/v1/sync/library?after={after}");
        let (status, page) = call(&app, "GET", &path, None, Some(&key), Value::Null).await;
        assert_eq!(status, StatusCode::OK);
        count += page["items"].as_array().unwrap().len();
        match page["next"].as_str() {
            Some(next) => next.clone_into(&mut after),
            None => break,
        }
    }
    println!("{count} works in {:?}", began.elapsed());
    assert_eq!(count, 102_000);
    assert!(began.elapsed() < std::time::Duration::from_secs(20));
}

#[tokio::test]
#[ignore = "large library"]
async fn sqlite_reads_a_large_library() {
    let temp = tempfile::tempdir().unwrap();
    let store = IdentityStore::open(&temp.path().join("core.sqlite3"))
        .await
        .unwrap();
    large(store, &temp).await;
}

#[tokio::test]
#[ignore = "large library; requires a disposable, empty PostgreSQL 19 database and MEDIA_TEST_POSTGRES_URL"]
async fn postgres_reads_a_large_library() {
    let temp = tempfile::tempdir().unwrap();
    let url = std::env::var("MEDIA_TEST_POSTGRES_URL").expect("set MEDIA_TEST_POSTGRES_URL");
    large(IdentityStore::open_postgres(&url).await.unwrap(), &temp).await;
}
