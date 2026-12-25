use crate::{
    auth::{self, AuthState},
    database::{query, query_scalar},
    identity::IdentityStore,
    product,
};
use axum::{
    Router,
    body::Body,
    http::{Request, StatusCode},
    response::Response,
};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;
use zeroize::Zeroizing;
const ORIGIN: &str = "http://127.0.0.1:3000";
#[test]
fn access_schedule_utc_boundaries_and_week_wrap() {
    let windows = serde_json::from_value::<Vec<product::AccessWindow>>(json!([
        {"day":0,"startMinute":480,"endMinute":1200},
        {"day":6,"startMinute":1380,"endMinute":1440}
    ]))
    .unwrap();
    let monday = 4 * 86400;
    assert!(!product::schedule_allows(&windows, monday + 479 * 60 + 59));
    assert!(product::schedule_allows(&windows, monday + 480 * 60));
    assert!(!product::schedule_allows(&windows, monday + 1200 * 60));
    assert!(product::schedule_allows(
        &windows,
        monday + 6 * 86400 + 86399
    ));
    assert!(!product::schedule_allows(&windows, monday + 7 * 86400));
    assert!(product::schedule_allows(&[], monday));
}
#[tokio::test]
async fn upgrade_keeps_existing_libraries_rights_inventory_and_progress() {
    let temporary = tempfile::tempdir().unwrap();
    let path = temporary.path().join("upgrade.db");
    sqlx::any::install_default_drivers();
    let encoded: String = path
        .to_str()
        .unwrap()
        .as_bytes()
        .iter()
        .map(|byte| format!("%{byte:02X}"))
        .collect();
    let pool = sqlx::any::AnyPoolOptions::new()
        .max_connections(1)
        .connect(&format!("sqlite:{encoded}?mode=rwc"))
        .await
        .unwrap();
    query("PRAGMA foreign_keys=OFF")
        .execute(&pool)
        .await
        .unwrap();
    let mut conn = pool.acquire().await.unwrap();
    crate::database::initialize_fresh_schema(&mut conn)
        .await
        .unwrap();
    drop(conn);
    query("INSERT INTO users(id,role) VALUES('kept-user','administrator')")
        .execute(&pool)
        .await
        .unwrap();
    query("INSERT INTO libraries(id,name,kind,node_id,root,enabled) VALUES('kept-library','Kept library','films','local','/test-media',1)").execute(&pool).await.unwrap();
    query("INSERT INTO library_permissions(library_id,user_id) VALUES('kept-library','kept-user')")
        .execute(&pool)
        .await
        .unwrap();
    query("INSERT INTO inventory_works(id,library_id,identity_key,title,title_sort,external_ids_json,kind) VALUES('kept-work','kept-library','kept','Kept film','kept film','{}','film')").execute(&pool).await.unwrap();
    query("INSERT INTO playback_progress(user_id,work_id,position_seconds,duration_seconds,watched,revision,updated_at) VALUES('kept-user','kept-work',42.0,100.0,0,3,unixepoch())").execute(&pool).await.unwrap();
    pool.close().await;
    let store = IdentityStore::open(&path).await.unwrap();
    assert_eq!(
        query_scalar::<_, i64>(
            "SELECT count(*) FROM libraries WHERE id='kept-library' AND kind='films'"
        )
        .fetch_one(&store.pool)
        .await
        .unwrap(),
        1
    );
    assert_eq!(query_scalar::<_,i64>("SELECT count(*) FROM effective_library_permissions WHERE library_id='kept-library' AND user_id='kept-user'").fetch_one(&store.pool).await.unwrap(),1);
    assert_eq!(
        query_scalar::<_, f64>(
            "SELECT position_seconds FROM playback_progress WHERE work_id='kept-work'"
        )
        .fetch_one(&store.pool)
        .await
        .unwrap(),
        42.0
    );
    assert_eq!(
        query_scalar::<_, i64>("SELECT count(*) FROM pragma_foreign_key_check")
            .fetch_one(&store.pool)
            .await
            .unwrap(),
        0
    );
    query("INSERT INTO libraries(id,name,kind,node_id,root,enabled) VALUES('new-music','Music','music','local','/test-music',1)").execute(&store.pool).await.unwrap();
}
async fn request(
    app: &Router,
    path: &str,
    method: &str,
    cookie: &str,
    csrf: &str,
    body: Value,
) -> Response {
    app.clone()
        .oneshot(
            Request::builder()
                .uri(path)
                .method(method)
                .header("origin", ORIGIN)
                .header("host", "127.0.0.1:3000")
                .header("cookie", cookie)
                .header("x-csrf-token", csrf)
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap()
}
async fn request_bearer(
    app: &Router,
    path: &str,
    method: &str,
    token: &str,
    body: Value,
) -> Response {
    app.clone()
        .oneshot(
            Request::builder()
                .uri(path)
                .method(method)
                .header("host", "127.0.0.1:3000")
                .header("authorization", format!("Bearer {token}"))
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap()
}
async fn value(response: Response) -> Value {
    serde_json::from_slice(&response.into_body().collect().await.unwrap().to_bytes()).unwrap()
}
#[tokio::test]
async fn parental_filters_overrides_lists_and_explicit_grouping() {
    let temporary = tempfile::tempdir().unwrap();
    let root = temporary.path().join("media");
    std::fs::create_dir(&root).unwrap();
    let root = root.canonicalize().unwrap().to_string_lossy().into_owned();
    let store = IdentityStore::open(&temporary.path().join("product.db"))
        .await
        .unwrap();
    let admin = store
        .bootstrap(
            "admin",
            Zeroizing::new("product integration strong secret".into()),
        )
        .await
        .unwrap();
    query("INSERT INTO users(id,role,created_at) VALUES('reader','user',unixepoch()),('other','user',unixepoch())").execute(&store.pool).await.unwrap();
    for (token, user) in [
        ("a".repeat(64), admin.clone()),
        ("b".repeat(64), "reader".into()),
        ("c".repeat(64), "other".into()),
    ] {
        query("INSERT INTO sessions(token_hash,user_id,created_at,last_seen_at,expires_at) VALUES(?,?,unixepoch(),unixepoch(),unixepoch()+3600)").bind(auth::hash(&token)).bind(user).execute(&store.pool).await.unwrap();
    }
    query("INSERT INTO libraries(id,name,kind,node_id,root,enabled) VALUES('films','Films','films','local',?,1)").bind(&root).execute(&store.pool).await.unwrap();
    query("INSERT INTO library_permissions(library_id,user_id) VALUES('films','reader'),('films','other')").execute(&store.pool).await.unwrap();
    for (work, age) in [
        ("young", Some(7i64)),
        ("adult", Some(18i64)),
        ("unknown", None),
    ] {
        query("INSERT INTO inventory_works(id,library_id,identity_key,title,title_sort,kind,year,external_ids_json,editorial_json,minimum_age) VALUES(?,'films',?,?,?,'film',2026,'{}','{}',?)").bind(work).bind(work).bind(work).bind(work).bind(age).execute(&store.pool).await.unwrap();
        query("INSERT INTO inventory_editions(id,work_id) VALUES(?,?)")
            .bind(work)
            .bind(work)
            .execute(&store.pool)
            .await
            .unwrap();
        query("INSERT INTO inventory_versions(id,edition_id) VALUES(?,?)")
            .bind(work)
            .bind(work)
            .execute(&store.pool)
            .await
            .unwrap();
        query("INSERT INTO inventory_sources(id,version_id,library_id,root_snapshot) VALUES(?,?,'films',?)").bind(work).bind(work).bind(&root).execute(&store.pool).await.unwrap();
        query("INSERT INTO inventory_assets(id,source_id,library_id,relative_path,size,modified_ns,mime,probe_json,available) VALUES(?,?,'films',?,1,'0','video/mp4','{\"streams\":[],\"format\":{}}',1)").bind(work).bind(work).bind(work).execute(&store.pool).await.unwrap();
    }
    query("INSERT INTO inventory_edition_metadata(edition_id,edition_key,label) VALUES('unknown','directors-cut','Director’s Cut')").execute(&store.pool).await.unwrap();
    let auth = AuthState::new(store.clone(), ORIGIN.into()).await.unwrap();
    let a = format!("aether_session={}", "a".repeat(64));
    let b = format!("aether_session={}", "b".repeat(64));
    let c = format!("aether_session={}", "c".repeat(64));
    let app = crate::secure_app(
        crate::node::Inventory::local(root.clone().into())
            .await
            .unwrap(),
        3000,
        auth.clone(),
    )
    .await
    .unwrap();
    let ac=value(request(&app,"/api/v1/auth/me","GET",&a,"",Value::Null).await).await["csrfToken"].as_str().unwrap().to_owned();
    let bc=value(request(&app,"/api/v1/auth/me","GET",&b,"",Value::Null).await).await["csrfToken"].as_str().unwrap().to_owned();
    assert_eq!(
        request(
            &app,
            "/api/v1/admin/users/reader/parental",
            "PUT",
            &b,
            &bc,
            json!({"maximumAge":12,"allowUnrated":false})
        )
        .await
        .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        request(
            &app,
            "/api/v1/admin/users/reader/parental",
            "PUT",
            &a,
            &ac,
            json!({"maximumAge":12,"allowUnrated":false})
        )
        .await
        .status(),
        StatusCode::NO_CONTENT
    );
    let catalog = value(
        request(
            &app,
            "/api/v1/catalog?kind=film",
            "GET",
            &b,
            "",
            Value::Null,
        )
        .await,
    )
    .await;
    assert_eq!(catalog["total"], 1);
    assert_eq!(catalog["items"][0]["id"], "young");
    // Person filtering must happen before paging and retain parental restrictions.
    query("UPDATE inventory_works SET editorial_json=? WHERE id IN ('young','adult')")
        .bind(json!({"actors":[{"name":"Jane Doe","role":"Actor"}]}).to_string())
        .execute(&store.pool)
        .await
        .unwrap();
    let people = value(
        request(
            &app,
            "/api/v1/catalog?person=Jane%20Doe&limit=1",
            "GET",
            &b,
            "",
            Value::Null,
        )
        .await,
    )
    .await;
    assert_eq!(people["total"], 1);
    assert_eq!(people["items"][0]["id"], "young");
    let first = value(
        request(
            &app,
            "/api/v1/catalog?person=Jane%20Doe&limit=1",
            "GET",
            &a,
            "",
            Value::Null,
        )
        .await,
    )
    .await;
    let next = value(
        request(
            &app,
            "/api/v1/catalog?person=Jane%20Doe&limit=1&offset=1",
            "GET",
            &a,
            "",
            Value::Null,
        )
        .await,
    )
    .await;
    assert_eq!(first["total"], 2);
    assert_eq!(first["hasMore"], true);
    assert_ne!(first["items"][0]["id"], next["items"][0]["id"]);
    assert_eq!(next["hasMore"], false);
    assert_eq!(
        value(
            request(
                &app,
                "/api/v1/catalog?person=Jane",
                "GET",
                &b,
                "",
                Value::Null
            )
            .await
        )
        .await["total"],
        0
    );
    for path in [
        "/api/v1/catalog/adult",
        "/api/v1/media/adult",
        "/api/v1/assets/adult/content",
        "/api/v1/assets/adult/prepared/video",
        "/api/v1/assets/adult/prepared/video-stream-0-0",
        "/api/v1/assets/adult/prepared/opus-2-chunk-0",
    ] {
        for method in ["GET", "HEAD"] {
            assert_eq!(
                request(&app, path, method, &b, "", Value::Null)
                    .await
                    .status(),
                StatusCode::FORBIDDEN,
                "{method} {path}"
            );
        }
    }
    assert!(
        !product::target_allowed(&store, "reader", "asset", "adult")
            .await
            .unwrap()
    );
    assert_eq!(request(&app,"/api/v1/admin/works/young/metadata","PUT",&a,&ac,json!({"title":"Titre corrigé","year":2025,"plot":"Description manuelle","genres":["Animation"],"externalIds":{"imdb":"tt0000000"},"minimumAge":7})).await.status(),StatusCode::NO_CONTENT);
    let detail =
        value(request(&app, "/api/v1/catalog/young", "GET", &b, "", Value::Null).await).await;
    assert_eq!(detail["title"], "Titre corrigé");
    let catalog = value(
        request(
            &app,
            "/api/v1/catalog?kind=film&genre=Animation&year=2025",
            "GET",
            &b,
            "",
            Value::Null,
        )
        .await,
    )
    .await;
    assert_eq!(catalog["total"], 1);
    let list = value(
        request(
            &app,
            "/api/v1/lists",
            "POST",
            &b,
            &bc,
            json!({"name":"À regarder"}),
        )
        .await,
    )
    .await;
    let id = list["id"].as_str().unwrap();
    assert_eq!(
        request(
            &app,
            &format!("/api/v1/lists/{id}/items/young"),
            "PUT",
            &b,
            &bc,
            Value::Null
        )
        .await
        .status(),
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        request(
            &app,
            &format!("/api/v1/lists/{id}"),
            "GET",
            &c,
            "",
            Value::Null
        )
        .await
        .status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        value(
            request(
                &app,
                &format!("/api/v1/lists/{id}"),
                "GET",
                &b,
                "",
                Value::Null
            )
            .await
        )
        .await["items"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        request(
            &app,
            "/api/v1/admin/media-groups",
            "POST",
            &a,
            &ac,
            json!({"label":"Même film","workIds":["young","unknown"]})
        )
        .await
        .status(),
        StatusCode::OK
    );
    let catalog = value(
        request(
            &app,
            "/api/v1/catalog?kind=film",
            "GET",
            &a,
            "",
            Value::Null,
        )
        .await,
    )
    .await;
    assert_eq!(catalog["total"], 2);
    let detail =
        value(request(&app, "/api/v1/catalog/young", "GET", &a, "", Value::Null).await).await;
    assert_eq!(detail["editions"].as_array().unwrap().len(), 2);
    // A second device reads the first device's track choices, without leaking them to another account.
    query("INSERT INTO sessions(token_hash,user_id,created_at,last_seen_at,expires_at) VALUES(?,'reader',unixepoch(),unixepoch(),unixepoch()+3600)").bind(auth::hash(&"e".repeat(64))).execute(&store.pool).await.unwrap();
    assert_eq!(request(&app,"/api/v1/preferences","PUT",&b,&bc,json!({"audioLanguage":"fr","subtitlePreference":{"enabled":true,"language":"fr","forced":true},"offsets":{"audio":1.25,"subtitle":-0.5}})).await.status(),StatusCode::NO_CONTENT);
    let second = format!("aether_session={}", "e".repeat(64));
    let synced =
        value(request(&app, "/api/v1/preferences", "GET", &second, "", Value::Null).await).await;
    assert_eq!(synced["audioLanguage"], "fr");
    assert_eq!(synced["offsets"]["audio"], 1.25);
    assert_eq!(
        value(request(&app, "/api/v1/preferences", "GET", &c, "", Value::Null).await).await,
        json!({})
    );
    // Progress and feedback refer to a stable shared identity while requests keep their visible copy ID.
    assert_eq!(
        request(
            &app,
            "/api/v1/progress/young",
            "PUT",
            &a,
            &ac,
            json!({"position":3.0,"duration":10.0,"watched":false,"expectedRevision":0})
        )
        .await
        .status(),
        StatusCode::OK
    );
    let shared =
        value(request(&app, "/api/v1/progress/unknown", "GET", &a, "", Value::Null).await).await;
    assert_eq!(shared["position"], 3.0);
    assert_eq!(shared["workId"], "unknown");
    assert_eq!(
        request(
            &app,
            "/api/v1/feedback/young",
            "PUT",
            &a,
            &ac,
            json!({"favorite":true,"rating":4.5})
        )
        .await
        .status(),
        StatusCode::OK
    );
    assert_eq!(
        value(request(&app, "/api/v1/feedback/unknown", "GET", &a, "", Value::Null).await).await["favorite"],
        true
    );
    query("INSERT INTO inventory_tracks(id,asset_id,stream_index,metadata_json) \
            VALUES('track-video','young',0,'{\"codec_type\":\"video\",\"codec_name\":\"av1\",\"height\":1080}'),('track-audio','young',1,'{\"codec_type\":\"audio\",\"codec_name\":\"opus\",\"tags\":{\"language\":\"fra\"}}')").execute(&store.pool).await.unwrap();
    let filtered = value(
        request(
            &app,
            "/api/v1/catalog?kind=film&quality=1080&codec=opus&language=fra",
            "GET",
            &b,
            "",
            Value::Null,
        )
        .await,
    )
    .await;
    assert_eq!(filtered["total"], 1);
    let token = format!("media_{}", "f".repeat(64));
    query("INSERT INTO api_keys(id,name,user_id,token_hash,created_at,expires_at,scope) VALUES('parent-key','Restricted key','reader',?,unixepoch(),unixepoch()+3600,'catalog:read')").bind(auth::hash(&token)).execute(&store.pool).await.unwrap();
    query("INSERT INTO api_key_libraries(key_id,library_id) VALUES('parent-key','films')")
        .execute(&store.pool)
        .await
        .unwrap();
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/integrations/catalog")
                .header("host", "127.0.0.1:3000")
                .header("authorization", format!("Bearer {token}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(value(response).await["items"].as_array().unwrap().len(), 1);
    let mut bytes = std::io::Cursor::new(Vec::new());
    image::DynamicImage::new_rgb8(64, 96)
        .write_to(&mut bytes, image::ImageFormat::Png)
        .unwrap();
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/works/young/poster")
                .method("PUT")
                .header("host", "127.0.0.1:3000")
                .header("origin", ORIGIN)
                .header("cookie", &a)
                .header("x-csrf-token", &ac)
                .header("content-type", "image/png")
                .body(Body::from(bytes.into_inner()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    let response = request(
        &app,
        "/api/v1/works/young/poster",
        "GET",
        &b,
        "",
        Value::Null,
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let image = image::load_from_memory(&bytes).unwrap();
    assert_eq!(image.width() * 3, image.height() * 2);
    query("DELETE FROM library_permissions WHERE user_id='reader'")
        .execute(&store.pool)
        .await
        .unwrap();
    assert!(
        value(
            request(
                &app,
                &format!("/api/v1/lists/{id}"),
                "GET",
                &b,
                "",
                Value::Null
            )
            .await
        )
        .await["items"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    let violations: i64 = query_scalar("SELECT COUNT(*) FROM pragma_foreign_key_check")
        .fetch_one(&store.pool)
        .await
        .unwrap();
    assert_eq!(violations, 0);
}

#[tokio::test]
async fn music_scan_metadata_stable_identity_and_range() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("music");
    std::fs::create_dir(&root).unwrap();
    let root = root.canonicalize().unwrap();
    let generated = std::process::Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:duration=1",
            "-c:a",
            "libopus",
            "-metadata",
            "title=Une piste",
            "-metadata",
            "artist=Un artiste",
            "-metadata",
            "album=Un album",
            "-y",
        ])
        .arg(root.join("track.opus"))
        .status()
        .unwrap();
    assert!(generated.success());
    std::fs::write(
        root.join("track.lrc"),
        "[00:00.00]Paroles de test\n[00:00.50]Deuxième ligne",
    )
    .unwrap();
    let store = IdentityStore::open(&temp.path().join("music.db"))
        .await
        .unwrap();
    let user = store
        .bootstrap(
            "admin",
            Zeroizing::new("music integration strong secret".into()),
        )
        .await
        .unwrap();
    query("INSERT INTO libraries(id,name,kind,node_id,root,enabled) VALUES('music','Musique','music','local',?,1)").bind(root.to_string_lossy().as_ref()).execute(&store.pool).await.unwrap();
    let cancel = std::sync::atomic::AtomicBool::new(false);
    assert_eq!(
        crate::music::scan(&store, "music", &root, &cancel)
            .await
            .unwrap(),
        1
    );
    let id: String = query_scalar("SELECT id FROM music_tracks")
        .fetch_one(&store.pool)
        .await
        .unwrap();
    assert_eq!(
        query_scalar::<_, String>("SELECT lyrics FROM music_tracks")
            .fetch_one(&store.pool)
            .await
            .unwrap(),
        "[00:00.00]Paroles de test\n[00:00.50]Deuxième ligne"
    );
    crate::music::scan(&store, "music", &root, &cancel)
        .await
        .unwrap();
    assert_eq!(
        query_scalar::<_, String>("SELECT id FROM music_tracks")
            .fetch_one(&store.pool)
            .await
            .unwrap(),
        id
    );
    // Nothing changed: nothing is written.
    query("CREATE TRIGGER frozen_tracks BEFORE UPDATE ON music_tracks BEGIN SELECT RAISE(ABORT,'track rewritten'); END")
        .execute(&store.pool)
        .await
        .unwrap();
    crate::music::scan(&store, "music", &root, &cancel)
        .await
        .unwrap();
    query("DROP TRIGGER frozen_tracks")
        .execute(&store.pool)
        .await
        .unwrap();
    // A scan of an unchanged track preserves provider lyrics, but an actual
    // local sidecar replaces them and removing it does not revive stale data.
    query("INSERT INTO extension_publishers(id,public_key) VALUES('scan-publisher','fixture')")
        .execute(&store.pool)
        .await
        .unwrap();
    query("INSERT INTO extensions(id,publisher_id,package_json,generation) VALUES('scan-provider','scan-publisher','{}','fixture')").execute(&store.pool).await.unwrap();
    std::fs::remove_file(root.join("track.lrc")).unwrap();
    query("UPDATE music_tracks SET lyrics='External lyrics' WHERE id=?")
        .bind(&id)
        .execute(&store.pool)
        .await
        .unwrap();
    query("INSERT INTO automatic_metadata_provenance(work_id,field_name,extension_id,provider_id,priority,value_json,source_fingerprint,updated_at) VALUES(?,'lyrics','scan-provider','42',100,?,'scan',1)")
        .bind(&id).bind(json!("External lyrics").to_string()).execute(&store.pool).await.unwrap();
    crate::music::scan(&store, "music", &root, &cancel)
        .await
        .unwrap();
    let lyrics: String = query_scalar("SELECT lyrics FROM music_tracks WHERE id=?")
        .bind(&id)
        .fetch_one(&store.pool)
        .await
        .unwrap();
    assert_eq!(lyrics, "External lyrics");
    std::fs::write(root.join("track.lrc"), "Local lyrics").unwrap();
    crate::music::scan(&store, "music", &root, &cancel)
        .await
        .unwrap();
    let lyrics: String = query_scalar("SELECT lyrics FROM music_tracks WHERE id=?")
        .bind(&id)
        .fetch_one(&store.pool)
        .await
        .unwrap();
    assert_eq!(lyrics, "Local lyrics");
    std::fs::remove_file(root.join("track.lrc")).unwrap();
    crate::music::scan(&store, "music", &root, &cancel)
        .await
        .unwrap();
    let lyrics: String = query_scalar("SELECT lyrics FROM music_tracks WHERE id=?")
        .bind(&id)
        .fetch_one(&store.pool)
        .await
        .unwrap();
    assert!(lyrics.is_empty());
    query("INSERT INTO sessions(token_hash,user_id,created_at,last_seen_at,expires_at) VALUES(?,?,unixepoch(),unixepoch(),unixepoch()+3600)").bind(auth::hash(&"d".repeat(64))).bind(user).execute(&store.pool).await.unwrap();
    let auth = AuthState::new(store.clone(), ORIGIN.into()).await.unwrap();
    let app = crate::music::router(auth);
    let cookie = format!("aether_session={}", "d".repeat(64));
    let listed =
        value(request(&app, "/api/v1/music?q=Une", "GET", &cookie, "", Value::Null).await).await;
    assert_eq!(listed["total"], 1);
    assert_eq!(listed["items"][0]["artist"], "Un artiste");
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/api/v1/music/tracks/{id}/content"))
                .header("cookie", &cookie)
                .header("range", "bytes=0-15")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(
        response
            .into_body()
            .collect()
            .await
            .unwrap()
            .to_bytes()
            .len(),
        16
    );
    let mut jpg = vec![];
    image::DynamicImage::new_rgb8(2, 3)
        .write_to(
            &mut std::io::Cursor::new(&mut jpg),
            image::ImageFormat::Jpeg,
        )
        .unwrap();
    std::fs::write(root.join("folder.jpg"), &jpg).unwrap();
    crate::music::scan(&store, "music", &root, &cancel)
        .await
        .unwrap();
    let listed_cover =
        value(request(&app, "/api/v1/music?q=Une", "GET", &cookie, "", Value::Null).await).await;
    assert_eq!(
        listed_cover["items"][0]["coverUrl"],
        format!("/api/v1/music/tracks/{id}/cover")
    );
    let cover_res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/api/v1/music/tracks/{id}/cover"))
                .header("cookie", &cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(cover_res.status(), StatusCode::OK);
    assert_eq!(
        cover_res.headers().get("content-type").unwrap(),
        "image/jpeg"
    );
    let albums = value(
        request(
            &app,
            "/api/v1/music/albums",
            "GET",
            &cookie,
            "",
            Value::Null,
        )
        .await,
    )
    .await;
    assert_eq!(albums["total"], 1);
    assert_eq!(albums["items"][0]["albumArtist"], "Un artiste");
    assert_eq!(albums["items"][0]["trackCount"], 1);
    assert_eq!(
        albums["items"][0]["coverUrl"],
        format!("/api/v1/music/tracks/{id}/cover")
    );
    let artists = value(
        request(
            &app,
            "/api/v1/music/artists",
            "GET",
            &cookie,
            "",
            Value::Null,
        )
        .await,
    )
    .await;
    assert_eq!(artists["total"], 1);
    assert_eq!(artists["items"][0]["artist"], "Un artiste");
    assert_eq!(artists["items"][0]["albumCount"], 1);
    assert_eq!(artists["items"][0]["trackCount"], 1);
    let filtered_by_album = value(
        request(
            &app,
            "/api/v1/music?artist=Un%20artiste&album=Un%20album",
            "GET",
            &cookie,
            "",
            Value::Null,
        )
        .await,
    )
    .await;
    assert_eq!(filtered_by_album["total"], 1);
    assert!(filtered_by_album["items"][0]["discNumber"].is_null());

    // Embedded cover art submitted as base64 is deduplicated into AssetStore and served via /cover.
    use base64::Engine as _;
    let embedded_track = media_node::music::MusicTrack {
        relative_path: "embedded.opus".into(),
        size: 100,
        modified_ns: "12345".into(),
        title: "Embedded Cover Song".into(),
        artist: "Embedded Artist".into(),
        album: "Embedded Album".into(),
        album_artist: "Embedded Artist".into(),
        track_number: Some(1),
        disc_number: Some(2),
        duration: Some(42.0),
        codec: "opus".into(),
        mime: "audio/ogg".into(),
        lyrics: String::new(),
        cover_path: None,
        cover_size: None,
        cover_modified_ns: None,
        cover_mime: None,
        cover_bytes_b64: Some(base64::engine::general_purpose::STANDARD.encode(&jpg)),
    };
    crate::music::publish_track(
        &store,
        "music",
        &root.to_string_lossy(),
        "manual-scan",
        embedded_track,
    )
    .await
    .unwrap();
    let embedded_list = value(
        request(
            &app,
            "/api/v1/music?album=Embedded%20Album",
            "GET",
            &cookie,
            "",
            Value::Null,
        )
        .await,
    )
    .await;
    assert_eq!(embedded_list["total"], 1);
    assert_eq!(embedded_list["items"][0]["discNumber"], 2);
    let embedded_id = embedded_list["items"][0]["id"].as_str().unwrap();
    let embedded_cover = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/api/v1/music/tracks/{embedded_id}/cover"))
                .header("cookie", &cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(embedded_cover.status(), StatusCode::OK);
    assert_eq!(
        embedded_cover.headers().get("content-type").unwrap(),
        "image/jpeg"
    );

    std::fs::remove_file(root.join("track.opus")).unwrap();
    crate::music::scan(&store, "music", &root, &cancel)
        .await
        .unwrap();
    assert_eq!(
        value(request(&app, "/api/v1/music", "GET", &cookie, "", Value::Null).await).await["total"],
        0
    );
}

#[tokio::test]
async fn granular_parental_tags_schedules_downloads_and_library_images() {
    use sha2::{Digest, Sha256};
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("media");
    std::fs::create_dir(&root).unwrap();
    std::fs::write(root.join("clip.mp4"), b"synthetic range fixture").unwrap();
    let opened = media_node::OpenedFile::open_in_root(&root, std::path::Path::new("clip.mp4"))
        .await
        .unwrap();
    let store = IdentityStore::open(&temp.path().join("options.sqlite"))
        .await
        .unwrap();
    for (id, role, token) in [
        ("admin", "administrator", "a".repeat(64)),
        ("reader", "user", "b".repeat(64)),
    ] {
        query("INSERT INTO users(id,role) VALUES(?,?)")
            .bind(id)
            .bind(role)
            .execute(&store.pool)
            .await
            .unwrap();
        query("INSERT INTO sessions(token_hash,user_id,created_at,last_seen_at,expires_at) VALUES(?,?,unixepoch(),unixepoch(),unixepoch()+3600)")
            .bind(hex::encode(Sha256::digest(token.as_bytes()))).bind(id).execute(&store.pool).await.unwrap();
    }
    let root_string = root.to_string_lossy().to_string();
    query("INSERT INTO libraries(id,name,kind,node_id,root,enabled) VALUES('films','Films','films','local',?,1)").bind(&root_string).execute(&store.pool).await.unwrap();
    query("INSERT INTO library_permissions(library_id,user_id) VALUES('films','reader')")
        .execute(&store.pool)
        .await
        .unwrap();
    query("INSERT INTO inventory_works(id,library_id,identity_key,title,title_sort,kind,external_ids_json,editorial_json) VALUES('film','films','film','Film','film','film','{}','{\"mpaa\":\"-12\",\"tags\":[\"horreur\"]}')").execute(&store.pool).await.unwrap();
    query("INSERT INTO inventory_editions(id,work_id) VALUES('edition','film')")
        .execute(&store.pool)
        .await
        .unwrap();
    query("INSERT INTO inventory_versions(id,edition_id) VALUES('version','edition')")
        .execute(&store.pool)
        .await
        .unwrap();
    query("INSERT INTO inventory_sources(id,version_id,library_id,root_snapshot) VALUES('source','version','films',?)").bind(&root_string).execute(&store.pool).await.unwrap();
    query(
        "INSERT INTO inventory_assets(id,source_id,library_id,relative_path,size,modified_ns,\
            mime,probe_json,available) \
            VALUES('asset','source','films','clip.mp4',?,?,'video/mp4',\
            '{\"streams\":[],\"format\":{}}',1)",
    )
    .bind(opened.size() as i64)
    .bind(opened.modified_ns())
    .execute(&store.pool)
    .await
    .unwrap();
    let auth = AuthState::new(store.clone(), ORIGIN.into()).await.unwrap();
    let a = format!("aether_session={}", "a".repeat(64));
    let b_token = "b".repeat(64);
    let b = format!("aether_session={b_token}");
    let csrf = hex::encode(Sha256::digest(
        format!("csrf:{}", "a".repeat(64)).as_bytes(),
    ));
    let app = crate::secure_app(
        crate::node::Inventory::local(root.clone()).await.unwrap(),
        3000,
        auth.clone(),
    )
    .await
    .unwrap();
    let permission = "/api/v1/admin/users/reader/media-policy";
    for (cookie, token) in [(&b, csrf.as_str()), (&a, "")] {
        assert_eq!(
            request(
                &app,
                permission,
                "PUT",
                cookie,
                token,
                json!({"allowMediaDownload":false})
            )
            .await
            .status(),
            StatusCode::FORBIDDEN
        );
    }
    // Cookie sessions cannot download (media_download_native_only); native bearer sessions can
    assert_eq!(
        request(
            &app,
            "/api/v1/assets/asset/download",
            "GET",
            &b,
            "",
            Value::Null
        )
        .await
        .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        request_bearer(
            &app,
            "/api/v1/assets/asset/download",
            "GET",
            &b_token,
            Value::Null
        )
        .await
        .status(),
        StatusCode::OK
    );
    assert_eq!(
        request(
            &app,
            permission,
            "PUT",
            &a,
            &csrf,
            json!({"allowMediaDownload":false})
        )
        .await
        .status(),
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        value(request(&app, "/api/v1/me/media-policy", "GET", &b, "", Value::Null).await).await["allowMediaDownload"],
        false
    );
    for method in ["GET", "HEAD"] {
        assert_eq!(
            request(
                &app,
                "/api/v1/assets/asset/download",
                method,
                &b,
                "",
                Value::Null
            )
            .await
            .status(),
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            request_bearer(
                &app,
                "/api/v1/assets/asset/download",
                method,
                &b_token,
                Value::Null
            )
            .await
            .status(),
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            request(
                &app,
                "/api/v1/assets/asset/content",
                method,
                &b,
                "",
                Value::Null
            )
            .await
            .status(),
            StatusCode::OK
        );
    }
    let range = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/assets/asset/content")
                .header("host", "127.0.0.1:3000")
                .header("cookie", &b)
                .header("range", "bytes=0-3")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(range.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(
        &range.into_body().collect().await.unwrap().to_bytes()[..],
        b"synt"
    );
    // A "watch together" session points at the work: its descriptor is the first file's.
    let by_work = request(&app, "/api/v1/media/film", "GET", &b, "", Value::Null).await;
    assert_eq!(by_work.status(), StatusCode::OK);
    let by_work = value(by_work).await;
    assert_eq!(by_work["id"], "asset");
    assert_eq!(by_work["requestedId"], "film");
    let parental = "/api/v1/admin/users/reader/parental";
    assert_eq!(
        request(
            &app,
            parental,
            "PUT",
            &a,
            &csrf,
            json!({"maximumAge":12,"allowUnrated":false})
        )
        .await
        .status(),
        StatusCode::NO_CONTENT
    );
    assert!(
        product::parental_allowed(&store, "reader", "film")
            .await
            .unwrap()
    );
    assert_eq!(
        request(
            &app,
            parental,
            "PUT",
            &a,
            &csrf,
            json!({"maximumAge":12,"allowUnrated":false,"blockedTags":["HORREUR"]})
        )
        .await
        .status(),
        StatusCode::NO_CONTENT
    );
    let catalog = value(
        request(
            &app,
            "/api/v1/catalog?kind=film",
            "GET",
            &b,
            "",
            Value::Null,
        )
        .await,
    )
    .await;
    assert_eq!(catalog["total"], 0);
    for path in [
        "/api/v1/catalog/film",
        "/api/v1/media/asset",
        "/api/v1/media/film",
        "/api/v1/assets/asset/content",
        "/api/v1/assets/asset/download",
        "/api/v1/assets/asset/prepared/video",
        "/api/v1/assets/asset/prepared/video-stream-0-0",
        "/api/v1/assets/asset/prepared/opus-2-chunk-0",
    ] {
        for method in ["GET", "HEAD"] {
            assert_eq!(
                request(&app, path, method, &b, "", Value::Null)
                    .await
                    .status(),
                StatusCode::FORBIDDEN,
                "{method} {path}"
            );
        }
    }
    // Exact matching: a substring must not block a tag.
    assert_eq!(
        request(
            &app,
            parental,
            "PUT",
            &a,
            &csrf,
            json!({"maximumAge":12,"allowUnrated":false,"blockedTags":["hor"]})
        )
        .await
        .status(),
        StatusCode::NO_CONTENT
    );
    assert!(
        product::parental_allowed(&store, "reader", "film")
            .await
            .unwrap()
    );
    let epoch: i64 = query_scalar("SELECT unixepoch()")
        .fetch_one(&store.pool)
        .await
        .unwrap();
    let tomorrow = (epoch.div_euclid(86400) + 4).rem_euclid(7);
    assert_eq!(request(&app,parental,"PUT",&a,&csrf,json!({"maximumAge":12,"allowUnrated":false,"accessSchedule":[{"day":tomorrow,"startMinute":0,"endMinute":1440}]})).await.status(),StatusCode::NO_CONTENT);
    assert_eq!(
        request(&app, "/api/v1/auth/me", "GET", &b, "", Value::Null)
            .await
            .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        request(&app, "/api/v1/auth/me", "GET", &a, "", Value::Null)
            .await
            .status(),
        StatusCode::OK
    );
    assert_eq!(request(&app,parental,"PUT",&a,&csrf,json!({"maximumAge":12,"allowUnrated":false,"accessSchedule":[{"day":7,"startMinute":0,"endMinute":1440}]})).await.status(),StatusCode::BAD_REQUEST);
    assert_eq!(
        request(&app, parental, "DELETE", &a, &csrf, Value::Null)
            .await
            .status(),
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        request(&app, "/api/v1/auth/me", "GET", &b, "", Value::Null)
            .await
            .status(),
        StatusCode::OK
    );
    let mut output = std::io::Cursor::new(vec![]);
    image::DynamicImage::new_rgb8(20, 30)
        .write_to(&mut output, image::ImageFormat::Png)
        .unwrap();
    let image_path = "/api/v1/admin/libraries/films/images/poster";
    for (cookie, token, status) in [
        (&b, csrf.as_str(), StatusCode::FORBIDDEN),
        (&a, "", StatusCode::FORBIDDEN),
        (&a, csrf.as_str(), StatusCode::NO_CONTENT),
    ] {
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri(image_path)
                    .header("host", "127.0.0.1:3000")
                    .header("origin", ORIGIN)
                    .header("cookie", cookie)
                    .header("x-csrf-token", token)
                    .header("content-type", "image/png")
                    .body(Body::from(output.get_ref().clone()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), status);
    }
    let response = request(&app, image_path, "GET", &a, "", Value::Null).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()["cache-control"], "private, no-store");
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    assert!(image::load_from_memory(&bytes).is_ok());
    assert_eq!(
        request(&app, image_path, "GET", &b, "", Value::Null)
            .await
            .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        request(&app, image_path, "DELETE", &a, &csrf, Value::Null)
            .await
            .status(),
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        request(&app, image_path, "GET", &a, "", Value::Null)
            .await
            .status(),
        StatusCode::NOT_FOUND
    );
    // Lightweight library list is scoped and does not expose disk paths or grants.
    let libraries =
        value(request(&app, "/api/v1/libraries", "GET", &b, "", Value::Null).await).await;
    assert_eq!(libraries["libraries"][0]["name"], "Films");
    assert!(libraries["libraries"][0].get("root").is_none());
    assert_eq!(
        request(
            &app,
            "/api/v1/catalog?library=not-granted",
            "GET",
            &b,
            "",
            Value::Null
        )
        .await
        .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        value(
            request(
                &app,
                "/api/v1/catalog?library=films",
                "GET",
                &b,
                "",
                Value::Null
            )
            .await
        )
        .await["total"],
        1
    );
    let mut saved = vec![];
    for kind in ["poster", "logo", "backdrop", "backdrop"] {
        let url = format!("/api/v1/works/film/images/{kind}");
        for (cookie, token, status) in [
            (&b, csrf.as_str(), StatusCode::FORBIDDEN),
            (&a, "", StatusCode::FORBIDDEN),
            (&a, csrf.as_str(), StatusCode::CREATED),
        ] {
            let response = app
                .clone()
                .oneshot(
                    Request::builder()
                        .method("POST")
                        .uri(&url)
                        .header("host", "127.0.0.1:3000")
                        .header("origin", ORIGIN)
                        .header("cookie", cookie)
                        .header("x-csrf-token", token)
                        .header("content-type", "image/png")
                        .body(Body::from(output.get_ref().clone()))
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(response.status(), status);
            if status == StatusCode::CREATED {
                saved.push(value(response).await["id"].as_str().unwrap().to_owned());
            }
        }
    }
    let entries = value(
        request(
            &app,
            "/api/v1/works/film/images",
            "GET",
            &b,
            "",
            Value::Null,
        )
        .await,
    )
    .await;
    assert_eq!(entries["images"].as_array().unwrap().len(), 4);
    assert!(
        entries["images"]
            .as_array()
            .unwrap()
            .iter()
            .all(|e| e["width"] == 20 && e["height"] == 30)
    );
    let url = format!("/api/v1/works/film/images/{}?width=320", saved[0]);
    let image = request(&app, &url, "GET", &b, "", Value::Null).await;
    assert_eq!(image.status(), StatusCode::OK);
    let etag = image.headers()["etag"].to_str().unwrap().to_owned();
    let bytes = image.into_body().collect().await.unwrap().to_bytes();
    assert!(image::load_from_memory(&bytes).is_ok());
    let conditional = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(&url)
                .header("host", "127.0.0.1:3000")
                .header("cookie", &b)
                .header("if-none-match", &etag)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(conditional.status(), StatusCode::NOT_MODIFIED);
    let reverse = json!({"ids":[saved[3],saved[2]]});
    assert_eq!(
        request(
            &app,
            "/api/v1/works/film/images/order",
            "PUT",
            &a,
            &csrf,
            reverse
        )
        .await
        .status(),
        StatusCode::NO_CONTENT
    );
    let work = value(request(&app, "/api/v1/catalog/film", "GET", &b, "", Value::Null).await).await;
    assert!(
        work["artwork"]["backdrop"]
            .as_str()
            .unwrap()
            .contains(&saved[3])
    );
    assert!(work["posterUrl"].as_str().unwrap().contains(&saved[0]));
    let original = std::fs::read(root.join("clip.mp4")).unwrap();
    assert_eq!(
        request(
            &app,
            &format!("/api/v1/works/film/images/{}", saved[0]),
            "DELETE",
            &a,
            &csrf,
            Value::Null
        )
        .await
        .status(),
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        request(&app, &url, "HEAD", &b, "", Value::Null)
            .await
            .status(),
        StatusCode::NOT_FOUND
    );
    query("UPDATE libraries SET enabled=0 WHERE id='films'")
        .execute(&store.pool)
        .await
        .unwrap();
    assert_eq!(
        request(
            &app,
            &format!("/api/v1/works/film/images/{}", saved[1]),
            "HEAD",
            &b,
            "",
            Value::Null
        )
        .await
        .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(std::fs::read(root.join("clip.mp4")).unwrap(), original);
}

#[tokio::test]
async fn mixed_playlists_share_only_with_authenticated_accounts_and_keep_library_grants() {
    let temp = tempfile::tempdir().unwrap();
    let store = IdentityStore::open(&temp.path().join("playlists.db"))
        .await
        .unwrap();
    for (id, role, token) in [
        ("owner", "user", "b"),
        ("peer", "user", "c"),
        ("admin", "administrator", "a"),
    ] {
        query("INSERT INTO users(id,role,display_name) VALUES(?,?,?)")
            .bind(id)
            .bind(role)
            .bind(id)
            .execute(&store.pool)
            .await
            .unwrap();
        query("INSERT INTO sessions(token_hash,user_id,created_at,last_seen_at,expires_at) VALUES(?,?,unixepoch(),unixepoch(),unixepoch()+3600)").bind(auth::hash(&token.repeat(64))).bind(id).execute(&store.pool).await.unwrap();
    }
    let root = temp.path().to_string_lossy().into_owned();
    for (id, kind) in [("music", "music"), ("films", "films")] {
        query("INSERT INTO libraries(id,name,kind,node_id,root,enabled) VALUES(?,?,?,'local',?,1)")
            .bind(id)
            .bind(id)
            .bind(kind)
            .bind(&root)
            .execute(&store.pool)
            .await
            .unwrap();
        query("INSERT INTO library_permissions(library_id,user_id) VALUES(?,'owner')")
            .bind(id)
            .execute(&store.pool)
            .await
            .unwrap();
    }
    query("INSERT INTO inventory_works(id,library_id,identity_key,title,title_sort,kind,external_ids_json) VALUES('film','films','film','Synthetic Film','synthetic film','film','{}')").execute(&store.pool).await.unwrap();
    query(
        "INSERT INTO music_tracks(id,library_id,root_snapshot,relative_path,size,modified_ns,\
            title,artist,album,album_artist,codec,mime,scan_id,lyrics) \
            VALUES('song','music',?,'song.opus',1,'0','Song','Artist','Album','Artist','opus',\
            'audio/ogg','test','[00:00]Hello')",
    )
    .bind(&root)
    .execute(&store.pool)
    .await
    .unwrap();
    let auth = AuthState::new(store.clone(), ORIGIN.into()).await.unwrap();
    let owner_cookie = format!("aether_session={}", "b".repeat(64));
    let peer_cookie = format!("aether_session={}", "c".repeat(64));
    let admin_cookie = format!("aether_session={}", "a".repeat(64));
    let csrf = |cookie: &str| {
        let mut headers = axum::http::HeaderMap::new();
        headers.insert("cookie", cookie.parse().unwrap());
        headers
    };
    let owner_csrf = auth
        .authenticate(&csrf(&owner_cookie))
        .await
        .unwrap()
        .csrf_token;
    let admin_csrf = auth
        .authenticate(&csrf(&admin_cookie))
        .await
        .unwrap()
        .csrf_token;
    let peer_csrf = auth
        .authenticate(&csrf(&peer_cookie))
        .await
        .unwrap()
        .csrf_token;
    let app = product::router(auth.clone())
        .merge(crate::playlists::router(auth.clone()))
        .merge(crate::music::router(auth));
    assert_eq!(
        request(&app, "/api/v1/lists", "GET", "", "", Value::Null)
            .await
            .status(),
        StatusCode::UNAUTHORIZED
    );
    let created = value(
        request(
            &app,
            "/api/v1/lists",
            "POST",
            &owner_cookie,
            &owner_csrf,
            json!({"name":"Mixed"}),
        )
        .await,
    )
    .await;
    let id = created["id"].as_str().unwrap();
    let settings = format!("/api/v1/playlists/{id}/settings");
    assert_eq!(
        request(
            &app,
            &settings,
            "PUT",
            &owner_cookie,
            &owner_csrf,
            json!({"name":"Mixed","visibility":"public"})
        )
        .await
        .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        request(
            &app,
            "/api/v1/admin/playlists/policy",
            "PUT",
            &peer_cookie,
            &peer_csrf,
            json!({"allowPublic":true,"allowSharing":true})
        )
        .await
        .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        request(
            &app,
            "/api/v1/admin/playlists/policy",
            "PUT",
            &admin_cookie,
            &admin_csrf,
            json!({"allowPublic":true,"allowSharing":true})
        )
        .await
        .status(),
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        request(
            &app,
            &format!("/api/v1/lists/{id}/items/film"),
            "PUT",
            &owner_cookie,
            &owner_csrf,
            Value::Null
        )
        .await
        .status(),
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        request(
            &app,
            &format!("/api/v1/playlists/{id}/music/song"),
            "PUT",
            &owner_cookie,
            &owner_csrf,
            Value::Null
        )
        .await
        .status(),
        StatusCode::NO_CONTENT
    );
    let list_path = format!("/api/v1/lists/{id}");
    let mine = value(request(&app, &list_path, "GET", &owner_cookie, "", Value::Null).await).await;
    assert_eq!(mine["entries"].as_array().unwrap().len(), 2);
    assert_eq!(mine["items"].as_array().unwrap().len(), 1);
    let compact_path = format!("{list_path}?compact=true");
    let compact =
        value(request(&app, &compact_path, "GET", &owner_cookie, "", Value::Null).await).await;
    assert_eq!(compact["entries"].as_array().unwrap().len(), 2);
    assert_eq!(compact["items"][0]["id"], mine["items"][0]["id"]);
    assert_eq!(compact["items"][0]["title"], mine["items"][0]["title"]);
    assert!(compact["items"][0].get("seasons").is_none());
    assert!(compact["items"][0].get("editions").is_none());
    assert_eq!(
        request(
            &app,
            &settings,
            "PUT",
            &owner_cookie,
            "bad",
            json!({"name":"Mixed","visibility":"shared","userIds":["peer"]})
        )
        .await
        .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        request(
            &app,
            &settings,
            "PUT",
            &owner_cookie,
            &owner_csrf,
            json!({"name":"Mixed","visibility":"shared","userIds":["peer"]})
        )
        .await
        .status(),
        StatusCode::NO_CONTENT
    );
    let shared = value(request(&app, &list_path, "GET", &peer_cookie, "", Value::Null).await).await;
    assert_eq!(shared["entries"].as_array().unwrap().len(), 0);
    let compact_shared =
        value(request(&app, &compact_path, "GET", &peer_cookie, "", Value::Null).await).await;
    assert_eq!(compact_shared["entries"].as_array().unwrap().len(), 0);
    assert_eq!(shared["owned"], false);
    assert_eq!(shared["shares"], json!([]));
    assert_eq!(
        request(
            &app,
            &list_path,
            "DELETE",
            &peer_cookie,
            &peer_csrf,
            Value::Null
        )
        .await
        .status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        request(
            &app,
            "/api/v1/music/tracks/song/content",
            "HEAD",
            &peer_cookie,
            "",
            Value::Null
        )
        .await
        .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        request(
            &app,
            "/api/v1/music/tracks/song/lyrics",
            "GET",
            &peer_cookie,
            "",
            Value::Null
        )
        .await
        .status(),
        StatusCode::FORBIDDEN
    );
    query("INSERT INTO library_permissions(library_id,user_id) VALUES('music','peer')")
        .execute(&store.pool)
        .await
        .unwrap();
    let shared = value(request(&app, &list_path, "GET", &peer_cookie, "", Value::Null).await).await;
    assert_eq!(shared["entries"].as_array().unwrap().len(), 1);
    assert_eq!(
        value(
            request(
                &app,
                "/api/v1/music/tracks/song/lyrics",
                "GET",
                &peer_cookie,
                "",
                Value::Null
            )
            .await
        )
        .await["text"],
        "[00:00]Hello"
    );
    query("INSERT INTO extension_publishers(id,public_key) VALUES('lyrics-provider','fixture')")
        .execute(&store.pool)
        .await
        .unwrap();
    query("INSERT INTO extensions(id,publisher_id,package_json,generation) VALUES('lyrics-fixture','lyrics-provider','{}','fixture')").execute(&store.pool).await.unwrap();
    query("INSERT INTO automatic_metadata_provenance(work_id,field_name,extension_id,provider_id,priority,value_json,source_fingerprint,updated_at) VALUES('song','lyrics','lyrics-fixture','42',100,?,'fixture',1)").bind(json!("provider lyrics").to_string()).execute(&store.pool).await.unwrap();
    let local = value(
        request(
            &app,
            "/api/v1/music/tracks/song/lyrics",
            "GET",
            &peer_cookie,
            "",
            Value::Null,
        )
        .await,
    )
    .await;
    assert_eq!(local["source"], "library");
    assert!(local["provenance"].is_null());
    query("UPDATE music_tracks SET lyrics='provider lyrics' WHERE id='song'")
        .execute(&store.pool)
        .await
        .unwrap();
    let external = value(
        request(
            &app,
            "/api/v1/music/tracks/song/lyrics",
            "GET",
            &peer_cookie,
            "",
            Value::Null,
        )
        .await,
    )
    .await;
    assert_eq!(external["source"], "extension");
    assert_eq!(external["provenance"]["extensionId"], "lyrics-fixture");
    assert_eq!(external["provenance"]["providerId"], "42");
    let reorder = format!("/api/v1/playlists/{id}/order");
    assert_eq!(
        request(
            &app,
            &reorder,
            "PUT",
            &owner_cookie,
            &owner_csrf,
            json!([{"kind":"music","id":"song"},{"kind":"work","id":"film"}])
        )
        .await
        .status(),
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        value(request(&app, &list_path, "GET", &owner_cookie, "", Value::Null).await).await["entries"]
            [0]["kind"],
        "music"
    );
    assert_eq!(
        request(
            &app,
            &reorder,
            "PUT",
            &owner_cookie,
            &owner_csrf,
            json!([{"kind":"music","id":"song"},{"kind":"music","id":"song"}])
        )
        .await
        .status(),
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        request(
            &app,
            "/api/v1/admin/playlists/policy",
            "PUT",
            &admin_cookie,
            &admin_csrf,
            json!({"allowPublic":false,"allowSharing":false})
        )
        .await
        .status(),
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        request(&app, &list_path, "GET", &peer_cookie, "", Value::Null)
            .await
            .status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        request(&app, &list_path, "GET", &owner_cookie, "", Value::Null)
            .await
            .status(),
        StatusCode::OK
    );
    if std::env::var("MEDIA_TEST_PLAYLIST_BROWSER").as_deref() == Ok("1") {
        for (file, title, frequency, number) in [
            ("song.opus", "Song", "440", "1"),
            ("next.opus", "Next Song", "880", "2"),
        ] {
            let status = tokio::process::Command::new("ffmpeg")
                .args([
                    "-v",
                    "error",
                    "-nostdin",
                    "-f",
                    "lavfi",
                    "-i",
                    &format!("sine=frequency={frequency}:duration=30"),
                    "-c:a",
                    "libopus",
                    "-metadata",
                    &format!("title={title}"),
                    "-metadata",
                    "artist=Synthetic Artist",
                    "-metadata",
                    "album=Browser Test",
                    "-metadata",
                    &format!("track={number}"),
                    "-n",
                ])
                .arg(temp.path().join(file))
                .status()
                .await
                .unwrap();
            assert!(status.success());
        }
        std::fs::write(
            temp.path().join("song.lrc"),
            "[00:00.00]Hello from the fixture\n[00:10.00]Second line",
        )
        .unwrap();
        crate::music::scan(
            &store,
            "music",
            temp.path(),
            &std::sync::atomic::AtomicBool::new(false),
        )
        .await
        .unwrap();
        query("UPDATE playlist_policy SET allow_public=1,allow_sharing=1")
            .execute(&store.pool)
            .await
            .unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let origin = format!("http://127.0.0.1:{port}");
        let auth = AuthState::new(store.clone(), origin.clone()).await.unwrap();
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let web_dist = std::env::var("MEDIA_WEB_DIST")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|_| root.join("apps/web/build"));
        let app = crate::secure_app_with_web_dist(
            crate::node::Inventory::local(temp.path().to_owned())
                .await
                .unwrap(),
            port,
            auth,
            web_dist,
        )
        .await
        .unwrap();
        let server = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        let result = tokio::process::Command::new("node")
            .arg("scripts/browser-playlists.cjs")
            .current_dir(root)
            .env("MEDIA_TEST_ORIGIN", origin)
            .status()
            .await
            .unwrap();
        server.abort();
        assert!(result.success(), "playlist browser scenario failed");
    }
}
