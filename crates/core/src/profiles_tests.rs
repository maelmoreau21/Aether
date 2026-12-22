//! Account profiles through the real router: ownership, PIN, switching and inherited access.
use super::*;
use axum::{
    body::Body,
    http::{Request, header},
};
use http_body_util::BodyExt;
use tower::ServiceExt;

const ORIGIN: &str = "http://127.0.0.1:3000";

async fn call(
    app: &Router,
    method: &str,
    path: &str,
    (cookie, csrf): &(String, String),
    body: Value,
) -> (StatusCode, Value, Option<String>) {
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method(method)
                .uri(path)
                .header(header::COOKIE, cookie)
                .header(header::ORIGIN, ORIGIN)
                .header("x-csrf-token", csrf)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let set_cookie = response
        .headers()
        .get(header::SET_COOKIE)
        .map(|v| v.to_str().unwrap().to_owned());
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        set_cookie,
    )
}

async fn session(auth: &AuthState, user: &str, token: &str) -> (String, String) {
    let now = media_contracts::protocol::unix_now();
    query("INSERT INTO sessions(token_hash,user_id,created_at,last_seen_at,expires_at) VALUES(?,?,?,?,?)")
        .bind(crate::auth::hash(token)).bind(user).bind(now).bind(now).bind(now + 3600)
        .execute(auth.store.pool()).await.unwrap();
    let cookie = format!("aether_session={token}");
    let mut headers = HeaderMap::new();
    headers.insert(header::COOKIE, cookie.parse().unwrap());
    let csrf = auth.authenticate(&headers).await.unwrap().csrf_token;
    (cookie, csrf)
}

async fn count(auth: &AuthState, sql: &'static str, bind: &str) -> i64 {
    query_scalar(sql)
        .bind(bind)
        .fetch_one(auth.store.pool())
        .await
        .unwrap()
}

#[tokio::test]
async fn profiles_are_owned_pin_protected_and_inherit_library_access() {
    let temp = tempfile::tempdir().unwrap();
    let store = crate::identity::IdentityStore::open(&temp.path().join("profiles.sqlite"))
        .await
        .unwrap();
    for id in ["owner", "stranger"] {
        query("INSERT INTO users(id,role,display_name) VALUES(?,'user',?)")
            .bind(id)
            .bind(id)
            .execute(store.pool())
            .await
            .unwrap();
    }
    query("INSERT INTO libraries(id,name,kind,node_id,root,enabled) VALUES('lib','lib','films','local','/read-only/lib',1)")
        .execute(store.pool()).await.unwrap();
    query("INSERT INTO library_permissions(library_id,user_id) VALUES('lib','owner')")
        .execute(store.pool())
        .await
        .unwrap();
    let auth = AuthState::new(store.clone(), ORIGIN.into()).await.unwrap();
    let app = router(auth.clone());
    let owner = session(&auth, "owner", &"a".repeat(64)).await;
    let stranger = session(&auth, "stranger", &"b".repeat(64)).await;
    let base = "/api/v1/account/profiles";

    let (status, _, _) = call(&app, "POST", base, &owner, json!({"name":" padded"})).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, created, _) = call(
        &app,
        "POST",
        base,
        &owner,
        json!({"name":"Kid","maximumAge":10}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let kid = created["id"].as_str().unwrap().to_owned();
    assert_eq!(
        count(
            &auth,
            "SELECT maximum_age FROM parental_policies WHERE user_id=?",
            &kid
        )
        .await,
        10
    );
    // Library access follows the owner, without any grant of its own.
    assert_eq!(
        count(&auth, "SELECT COUNT(*) FROM effective_library_permissions WHERE library_id='lib' AND user_id=?", &kid).await,
        1
    );

    let (_, listed, _) = call(&app, "GET", base, &owner, Value::Null).await;
    assert_eq!(listed["canManage"], true);
    assert_eq!(listed["profiles"].as_array().unwrap().len(), 2);
    assert_eq!(listed["profiles"][0]["isOwner"], true);
    assert_eq!(listed["profiles"][1]["restricted"], true);
    // Another account sees only itself and cannot touch this account's profiles.
    let (_, other, _) = call(&app, "GET", base, &stranger, Value::Null).await;
    assert_eq!(other["profiles"].as_array().unwrap().len(), 1);
    let profile = format!("{base}/{kid}");
    assert_eq!(
        call(&app, "DELETE", &profile, &stranger, Value::Null)
            .await
            .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        call(
            &app,
            "POST",
            &format!("{profile}/switch"),
            &stranger,
            json!({})
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );

    let pin = format!("{profile}/pin");
    assert_eq!(
        call(&app, "PUT", &pin, &owner, json!({"pin":"12a4"}))
            .await
            .0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        call(&app, "PUT", &pin, &owner, json!({"pin":"1234"}))
            .await
            .0,
        StatusCode::NO_CONTENT
    );
    let switch = format!("{profile}/switch");
    let (status, denied, _) = call(&app, "POST", &switch, &owner, json!({"pin":"0000"})).await;
    assert_eq!(
        (status, denied["error"].as_str()),
        (StatusCode::FORBIDDEN, Some("invalid_pin"))
    );
    let (status, switched, cookie) =
        call(&app, "POST", &switch, &owner, json!({"pin":"1234"})).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(switched["user"]["id"], kid);
    assert!(cookie.unwrap().starts_with("aether_session="));
    // The owner's session on this device is closed by the switch.
    assert_eq!(
        count(
            &auth,
            "SELECT COUNT(*) FROM sessions WHERE token_hash=?",
            &crate::auth::hash(&"a".repeat(64))
        )
        .await,
        0
    );

    // A profile cannot manage the account, nor read another profile's PIN-protected session.
    let as_kid = session(&auth, &kid, &"c".repeat(64)).await;
    let (_, kid_view, _) = call(&app, "GET", base, &as_kid, Value::Null).await;
    assert_eq!(kid_view["canManage"], false);
    assert_eq!(kid_view["currentId"], kid);
    assert_eq!(
        call(&app, "POST", base, &as_kid, json!({"name":"Sneaky"}))
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        call(
            &app,
            "PUT",
            &format!("{base}/owner/pin"),
            &as_kid,
            json!({"pin":"9999"})
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    // Changing its own PIN requires the current one.
    assert_eq!(
        call(&app, "PUT", &pin, &as_kid, json!({"pin":"5678"}))
            .await
            .0,
        StatusCode::FORBIDDEN
    );

    // The owner protects itself, then wrong guesses are throttled per profile.
    let owner = session(&auth, "owner", &"d".repeat(64)).await;
    assert_eq!(
        call(
            &app,
            "PUT",
            &format!("{base}/owner/pin"),
            &owner,
            json!({"pin":"4321"})
        )
        .await
        .0,
        StatusCode::NO_CONTENT
    );
    let to_owner = format!("{base}/owner/switch");
    for _ in 0..PIN_ATTEMPTS {
        assert_eq!(
            call(&app, "POST", &to_owner, &as_kid, json!({"pin":"0000"}))
                .await
                .0,
            StatusCode::FORBIDDEN
        );
    }
    assert_eq!(
        call(&app, "POST", &to_owner, &as_kid, json!({"pin":"4321"}))
            .await
            .0,
        StatusCode::TOO_MANY_REQUESTS
    );

    assert_eq!(
        call(&app, "DELETE", &profile, &owner, Value::Null).await.0,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        count(&auth, "SELECT COUNT(*) FROM users WHERE id=?", &kid).await,
        0
    );
    assert_eq!(
        call(
            &app,
            "DELETE",
            &format!("{base}/owner"),
            &owner,
            Value::Null
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
}

/// An administrator's rules bind the account's profiles, and ending the account's sessions
/// ends theirs: a profile is never a way around either.
#[tokio::test]
async fn profiles_obey_the_rules_and_the_sessions_of_their_owner() {
    let temp = tempfile::tempdir().unwrap();
    let store = crate::identity::IdentityStore::open(&temp.path().join("rules.sqlite"))
        .await
        .unwrap();
    for sql in [
        "INSERT INTO users(id,role) VALUES('teen','user')",
        "INSERT INTO libraries(id,name,kind,node_id,root,enabled) VALUES('films','films','films','local','/read-only/films',1)",
        "INSERT INTO libraries(id,name,kind,node_id,root,enabled) VALUES('music','music','music','local','/read-only/music',1)",
        "INSERT INTO library_permissions(library_id,user_id) VALUES('films','teen')",
        "INSERT INTO library_permissions(library_id,user_id) VALUES('music','teen')",
        "INSERT INTO inventory_works(id,library_id,identity_key,title,kind,external_ids_json,minimum_age) VALUES('adult','films','adult','Adult','film','{}',18)",
        "INSERT INTO inventory_works(id,library_id,identity_key,title,kind,external_ids_json,minimum_age,manual_json) VALUES('tagged','films','tagged','Tagged','film','{}',10,'{\"tags\":[\"gore\"]}')",
        "INSERT INTO inventory_works(id,library_id,identity_key,title,kind,external_ids_json,minimum_age) VALUES('family','films','family','Family','film','{}',10)",
    ] {
        query(sql).execute(store.pool()).await.unwrap();
    }
    let auth = AuthState::new(store.clone(), ORIGIN.into()).await.unwrap();
    let app = router(auth.clone()).merge(crate::account::router(auth.clone()));
    let teen = session(&auth, "teen", &"a".repeat(64)).await;
    let base = "/api/v1/account/profiles";
    let (status, created, _) = call(&app, "POST", base, &teen, json!({"name":"Free"})).await;
    assert_eq!(status, StatusCode::CREATED);
    let free = created["id"].as_str().unwrap().to_owned();
    let watches = |work: &'static str| {
        let (store, free) = (store.clone(), free.clone());
        async move {
            crate::product::parental_allowed(&store, &free, work)
                .await
                .unwrap()
        }
    };
    assert!(watches("adult").await, "the owner itself is not restricted");
    assert!(
        crate::user_media_policy::can_download(&store, &free)
            .await
            .unwrap()
    );

    // The administrator restricts the account after the profile was created.
    for sql in [
        "INSERT INTO parental_policies(user_id,maximum_age,allow_unrated,blocked_tags_json,access_schedule_json) VALUES('teen',12,0,'[\"gore\"]','[]')",
        "INSERT INTO parental_blocked_tags(user_id,tag_json) VALUES('teen','\"gore\"')",
        "INSERT INTO user_media_kind_denials(user_id,kind) VALUES('teen','music')",
        "INSERT INTO user_media_policies(user_id,allow_media_download) VALUES('teen',0)",
    ] {
        query(sql).execute(store.pool()).await.unwrap();
    }
    assert!(!watches("adult").await);
    assert!(!watches("tagged").await);
    assert!(watches("family").await);
    assert!(
        !crate::product::target_allowed(&store, &free, "work", "adult")
            .await
            .unwrap()
    );
    let libraries = "SELECT COUNT(*) FROM effective_library_permissions WHERE user_id=?";
    assert_eq!(count(&auth, libraries, &free).await, 1);
    assert_eq!(
        crate::user_media_policy::effective_kinds(&store, &free)
            .await
            .unwrap(),
        ["films", "series"]
    );
    assert!(
        !crate::user_media_policy::can_download(&store, &free)
            .await
            .unwrap()
    );
    let (_, listed, _) = call(&app, "GET", base, &teen, Value::Null).await;
    assert_eq!(listed["profiles"][1]["restricted"], true);
    // The profile's own, stricter rule still applies on top.
    query("INSERT INTO parental_policies(user_id,maximum_age,allow_unrated,blocked_tags_json,access_schedule_json) VALUES(?,6,1,'[]','[]')")
        .bind(&free)
        .execute(store.pool())
        .await
        .unwrap();
    assert!(!watches("family").await);

    // Outside the hours allowed to the account, its profiles are closed too.
    let token = "b".repeat(64);
    session(&auth, &free, &token).await;
    let opened = || {
        let (auth, hash) = (auth.clone(), crate::auth::hash(&token));
        async move { auth.session_from_hash(&hash).await.map(|user| user.id) }
    };
    assert_eq!(opened().await.unwrap(), free);
    let now = media_contracts::protocol::unix_now();
    let yesterday = (now.div_euclid(86400) + 2).rem_euclid(7);
    query("UPDATE parental_policies SET access_schedule_json=? WHERE user_id='teen'")
        .bind(json!([{"day":yesterday,"startMinute":0,"endMinute":1440}]).to_string())
        .execute(store.pool())
        .await
        .unwrap();
    assert_eq!(opened().await, Err(StatusCode::FORBIDDEN));
    assert!(
        !crate::product::access_now(&store, &free, now)
            .await
            .unwrap()
    );
    query("UPDATE parental_policies SET access_schedule_json='[]' WHERE user_id='teen'")
        .execute(store.pool())
        .await
        .unwrap();

    // A disabled account leaves no profile open.
    query("UPDATE users SET disabled_at=unixepoch() WHERE id='teen'")
        .execute(store.pool())
        .await
        .unwrap();
    assert_eq!(opened().await, Err(StatusCode::UNAUTHORIZED));
    query("UPDATE users SET disabled_at=NULL WHERE id='teen'")
        .execute(store.pool())
        .await
        .unwrap();
    assert_eq!(opened().await.unwrap(), free);

    // Signing out everywhere ends the profiles' sessions: none is left to switch back with.
    assert_eq!(
        call(
            &app,
            "DELETE",
            "/api/v1/account/sessions",
            &teen,
            Value::Null
        )
        .await
        .0,
        StatusCode::NO_CONTENT
    );
    assert_eq!(opened().await, Err(StatusCode::UNAUTHORIZED));
}
