//! What a person corrects, what they leave empty, and what is found afterwards. Same assertions on
//! SQLite and PostgreSQL:
//! MEDIA_TEST_POSTGRES_URL=... cargo test -p aether-core --test manual_metadata -- --ignored
use aether_core::{
    auth::AuthState,
    database::{query, query_scalar},
    identity::IdentityStore,
};
use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tower::ServiceExt;

const FOUND: &str = r#"{"plot":"Trouvé","mpaa":"12","genres":["Drame"],"rating":7.5,"collection":{"id":"mm-9","name":"Saga"}}"#;

fn token() -> String {
    "d".repeat(64)
}

async fn seed(store: &IdentityStore) {
    let hash = hex::encode(Sha256::digest(token().as_bytes()));
    for sql in [
        "INSERT INTO users(id,role) VALUES('mm-admin','administrator')".to_owned(),
        format!("INSERT INTO sessions(token_hash,user_id,created_at,last_seen_at,expires_at) VALUES('{hash}','mm-admin',unixepoch(),unixepoch(),unixepoch()+3600)"),
        "INSERT INTO libraries(id,name,kind,node_id,root,enabled) VALUES('mm-films','Films','films','local','/mm-films',1)".to_owned(),
        // Edited by hand with the previous version, which stored every empty field.
        r#"INSERT INTO inventory_works(id,library_id,identity_key,title,title_sort,display_title_sort,kind,external_ids_json,editorial_json,manual_json,has_available_asset) VALUES
            ('mm-new','mm-films','mm-new','Nouveau','nouveau','nouveau','film','{}','{}',NULL,1),
            ('mm-old','mm-films','mm-old','Ancien','ancien','ancien','film','{}','{}','{"title":"Ancien corrigé","plot":"","mpaa":null,"genres":[],"rating":null,"collection":null,"tags":[],"locked":false,"locked_fields":["tags"]}',1)"#.to_owned(),
        "INSERT INTO inventory_editions(id,work_id) SELECT id,id FROM inventory_works WHERE library_id='mm-films'".to_owned(),
        "INSERT INTO inventory_versions(id,edition_id) SELECT id,id FROM inventory_editions WHERE id LIKE 'mm-%'".to_owned(),
        "INSERT INTO inventory_sources(id,version_id,library_id,root_snapshot) SELECT id,id,'mm-films','/mm-films' FROM inventory_versions WHERE id LIKE 'mm-%'".to_owned(),
        "INSERT INTO inventory_assets(id,source_id,library_id,relative_path,size,modified_ns,mime,probe_json,available) SELECT id,id,'mm-films',id||'.mkv',1,'0','video/x-matroska','{}',1 FROM inventory_sources WHERE id LIKE 'mm-%'".to_owned(),
    ] {
        query(sqlx::AssertSqlSafe(sql.clone())).execute(store.pool()).await.unwrap_or_else(|e| panic!("{sql}: {e}"));
    }
}

async fn app(store: &IdentityStore, files: &std::path::Path) -> Router {
    let inventory = media_node::Inventory::local(files.to_path_buf())
        .await
        .unwrap();
    let auth = AuthState::new(store.clone(), "http://127.0.0.1:3000".into())
        .await
        .unwrap();
    let jobs = std::sync::Arc::new(aether_core::scans::ScanJobs::default());
    aether_core::secure_app_with_jobs(inventory, 3000, auth, jobs)
        .await
        .unwrap()
}

async fn call(app: &Router, method: &str, path: &str, body: Value) -> (StatusCode, Value) {
    let request = Request::builder()
        .method(method)
        .uri(path)
        .header("host", "127.0.0.1:3000")
        .header("authorization", format!("Bearer {}", token()))
        .header("content-type", "application/json")
        .body(if body.is_null() {
            Body::empty()
        } else {
            Body::from(body.to_string())
        })
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

async fn save(app: &Router, work: &str, more: Value) {
    let mut form = json!({"title":"Corrigé","year":2001,"plot":"","genres":[],"externalIds":{},"collection":null,"mpaa":null,"rating":null});
    form.as_object_mut()
        .unwrap()
        .extend(more.as_object().unwrap().clone());
    let (status, body) = call(
        app,
        "PUT",
        &format!("/api/v1/admin/works/{work}/metadata"),
        form,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
}

/// A provider or a scan writes what it found, as the automatic tasks do.
async fn find(store: &IdentityStore, work: &str) {
    query("UPDATE inventory_works SET editorial_json=? WHERE id=?")
        .bind(FOUND)
        .bind(work)
        .execute(store.pool())
        .await
        .unwrap();
    aether_core::inventory::catalogue_changed(store).await;
}

async fn saga(app: &Router) -> Vec<String> {
    let (status, page) = call(
        app,
        "GET",
        "/api/v1/catalog?kind=film&collection=mm-9",
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    page["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|w| w["id"].as_str().unwrap().to_owned())
        .collect()
}

async fn corrections_and_later_discoveries(store: &IdentityStore, app: &Router) {
    // Nothing known yet: only the title and the year are corrected.
    query("UPDATE inventory_works SET manual_json='{\"artwork_locked\":true}' WHERE id='mm-new'")
        .execute(store.pool())
        .await
        .unwrap();
    save(app, "mm-new", json!({})).await;
    find(store, "mm-new").await;
    let (_, film) = call(app, "GET", "/api/v1/catalog/mm-new", Value::Null).await;
    assert_eq!(film["title"], "Corrigé");
    assert_eq!(film["plot"], "Trouvé");
    assert_eq!(film["mpaa"], "12");
    assert_eq!(film["genres"], json!(["Drame"]));
    assert_eq!(film["rating"], 7.5);
    assert_eq!(film["collection"]["id"], "mm-9");
    assert!(saga(app).await.contains(&"mm-new".to_owned()));

    // Now that they are known, emptying them is a decision, and it survives another edit.
    for _ in 0..2 {
        save(app, "mm-new", json!({"genres":["Action"]})).await;
        let (_, film) = call(app, "GET", "/api/v1/catalog/mm-new", Value::Null).await;
        assert!(
            film["mpaa"].is_null() && film["collection"].is_null() && film["rating"].is_null(),
            "{film}"
        );
        assert_eq!(film["genres"], json!(["Action"]));
        assert!(!saga(app).await.contains(&"mm-new".to_owned()));
        let (_, form) = call(
            app,
            "GET",
            "/api/v1/admin/works/mm-new/metadata",
            Value::Null,
        )
        .await;
        assert!(
            form["collection"].is_null() && form["mpaa"].is_null(),
            "the editor shows what is stored: {form}"
        );
    }
    let manual: String = query_scalar("SELECT manual_json FROM inventory_works WHERE id='mm-new'")
        .fetch_one(store.pool())
        .await
        .unwrap();
    let manual: Value = serde_json::from_str(&manual).unwrap();
    assert_eq!(
        manual["artwork_locked"], true,
        "saving a title does not unlock its images"
    );

    // Back to what the providers found.
    let (status, _) = call(
        app,
        "DELETE",
        "/api/v1/admin/works/mm-new/metadata",
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert!(saga(app).await.contains(&"mm-new".to_owned()));
}

async fn previous_corrections(store: &IdentityStore, app: &Router) {
    find(store, "mm-old").await;
    let (_, film) = call(app, "GET", "/api/v1/catalog/mm-old", Value::Null).await;
    assert_eq!(film["title"], "Ancien corrigé");
    assert_eq!(film["plot"], "Trouvé");
    assert_eq!(film["genres"], json!(["Drame"]));
    assert_eq!(film["collection"]["id"], "mm-9");
    let manual: String = query_scalar("SELECT manual_json FROM inventory_works WHERE id='mm-old'")
        .fetch_one(store.pool())
        .await
        .unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&manual).unwrap(),
        json!({"title":"Ancien corrigé","tags":[],"locked":false,"locked_fields":["tags"],"cleared_fields":["tags"]}),
        "a locked empty field was a decision"
    );
}

#[tokio::test]
async fn sqlite_corrections_never_hide_what_is_found_later() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("manual.sqlite");
    let store = IdentityStore::open(&path).await.unwrap();
    seed(&store).await;
    store.close().await;
    let store = IdentityStore::open(&path).await.unwrap();
    let app = app(&store, dir.path()).await;
    previous_corrections(&store, &app).await;
    corrections_and_later_discoveries(&store, &app).await;
    store.close().await;
    // Another start changes nothing.
    let store = IdentityStore::open(&path).await.unwrap();
    previous_corrections(&store, &self::app(&store, dir.path()).await).await;
}

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL database in MEDIA_TEST_POSTGRES_URL"]
async fn postgres_corrections_never_hide_what_is_found_later() {
    let url = std::env::var("MEDIA_TEST_POSTGRES_URL").expect("disposable PostgreSQL URL");
    let dir = tempfile::tempdir().unwrap();
    seed(&IdentityStore::open_postgres(&url).await.unwrap()).await;
    let store = IdentityStore::open_postgres(&url).await.unwrap();
    let app = app(&store, dir.path()).await;
    previous_corrections(&store, &app).await;
    corrections_and_later_discoveries(&store, &app).await;
}
