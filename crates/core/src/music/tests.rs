use super::*;
use axum::{
    body::Body,
    http::{Method, header},
};
use http_body_util::BodyExt;
use std::io::Cursor;
use tower::ServiceExt;

const ORIGIN: &str = "http://127.0.0.1:3000";

struct Api {
    store: IdentityStore,
    router: Router,
    auth: AuthState,
}

struct Account {
    cookie: String,
    csrf: String,
}

impl Api {
    async fn new(store: IdentityStore) -> Self {
        let auth = AuthState::new(store.clone(), ORIGIN.into()).await.unwrap();
        for sql in [
            "INSERT INTO libraries(id,name,kind,node_id,root,enabled) VALUES('music','Musique Flac','music','local','/synthetic-music',1)",
            "INSERT INTO libraries(id,name,kind,node_id,root,enabled) VALUES('private','Privée','music','local','/synthetic-private',1)",
            "INSERT INTO users(id,role) VALUES('admin','administrator')",
            "INSERT INTO users(id,role) VALUES('reader','user')",
            "INSERT INTO library_permissions(library_id,user_id) VALUES('music','reader')",
        ] {
            query(sql).execute(store.pool()).await.unwrap();
        }
        Self {
            router: router(auth.clone()),
            store,
            auth,
        }
    }

    async fn account(&self, user: &str) -> Account {
        let token = (if user == "admin" { "a" } else { "b" }).repeat(64);
        let now = media_contracts::protocol::unix_now();
        query("INSERT INTO sessions(token_hash,user_id,created_at,last_seen_at,expires_at) VALUES(?,?,?,?,?)")
            .bind(crate::auth::hash(&token))
            .bind(user)
            .bind(now)
            .bind(now)
            .bind(now + 3600)
            .execute(self.store.pool())
            .await
            .unwrap();
        let cookie = format!("aether_session={token}");
        let mut headers = HeaderMap::new();
        headers.insert(header::COOKIE, cookie.parse().unwrap());
        let csrf = self.auth.authenticate(&headers).await.unwrap().csrf_token;
        Account { cookie, csrf }
    }

    async fn send(
        &self,
        account: &Account,
        method: Method,
        path: &str,
        content: &str,
        body: Vec<u8>,
    ) -> (StatusCode, HeaderMap, Vec<u8>) {
        let request = Request::builder()
            .method(method)
            .uri(path)
            .header(header::COOKIE, &account.cookie)
            .header(header::ORIGIN, ORIGIN)
            .header("x-csrf-token", &account.csrf)
            .header(header::CONTENT_TYPE, content)
            .body(Body::from(body))
            .unwrap();
        let response = self.router.clone().oneshot(request).await.unwrap();
        let (parts, body) = response.into_parts();
        let body = body.collect().await.unwrap().to_bytes().to_vec();
        (parts.status, parts.headers, body)
    }

    async fn get(&self, account: &Account, path: &str) -> Value {
        let (status, _, body) = self.send(account, Method::GET, path, "", vec![]).await;
        assert_eq!(status, StatusCode::OK, "{path}");
        serde_json::from_slice(&body).unwrap()
    }

    async fn put(&self, account: &Account, path: &str, body: Value) -> StatusCode {
        self.send(
            account,
            Method::PUT,
            path,
            "application/json",
            body.to_string().into_bytes(),
        )
        .await
        .0
    }

    async fn publish(&self, library: &str, path: &str, title: &str, artist: &str, album: &str) {
        let root = format!("/synthetic-{library}");
        let track = media_node::music::MusicTrack {
            relative_path: path.into(),
            size: 1,
            modified_ns: "1".into(),
            title: title.into(),
            artist: artist.into(),
            album: album.into(),
            album_artist: String::new(),
            track_number: Some(1),
            disc_number: None,
            duration: Some(60.0),
            codec: "flac".into(),
            mime: "audio/flac".into(),
            lyrics: String::new(),
            cover_path: None,
            cover_size: None,
            cover_modified_ns: None,
            cover_mime: None,
            cover_bytes_b64: None,
        };
        publish_track(&self.store, library, &root, "scan", track)
            .await
            .unwrap();
    }
}

fn values(page: &Value, field: &str) -> Vec<String> {
    page["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item[field].as_str().unwrap().to_owned())
        .collect()
}

fn png() -> Vec<u8> {
    let mut bytes = Vec::new();
    image::DynamicImage::new_rgb8(900, 600)
        .write_to(&mut Cursor::new(&mut bytes), image::ImageFormat::Png)
        .unwrap();
    bytes
}

async fn scenario(store: IdentityStore) {
    let api = Api::new(store).await;
    let (admin, reader) = (api.account("admin").await, api.account("reader").await);
    for index in 0..24 {
        api.publish(
            "music",
            &format!("a{index:02}/01.flac"),
            &format!("Song {index:02}"),
            &format!("Artist {index:02}"),
            &format!("Album {index:02}"),
        )
        .await;
    }
    api.publish("private", "secret/01.flac", "Secret", "Hidden", "Vault")
        .await;

    // A seed draws one order, the same on every page; another seed draws another one.
    for (path, field) in [
        ("/api/v1/music", "title"),
        ("/api/v1/music/albums", "album"),
        ("/api/v1/music/artists", "artist"),
    ] {
        let sorted = values(&api.get(&reader, path).await, field);
        assert_eq!(sorted.len(), 24);
        let drawn = values(&api.get(&reader, &format!("{path}?seed=one")).await, field);
        assert_ne!(drawn, sorted);
        let mut paged = Vec::new();
        for offset in [0, 10, 20] {
            let page = format!("{path}?seed=one&limit=10&offset={offset}");
            paged.extend(values(&api.get(&reader, &page).await, field));
        }
        assert_eq!(paged, drawn);
        let other = values(&api.get(&reader, &format!("{path}?seed=two")).await, field);
        assert_ne!(other, drawn);
        let mut same = drawn;
        same.sort();
        assert_eq!(same, sorted);
    }

    // Hearts belong to one account and stop at the libraries it can read.
    let first = api.get(&reader, "/api/v1/music?q=Song%2000").await["items"][0].clone();
    assert_eq!(first["favorite"], false);
    let id = first["id"].as_str().unwrap();
    let heart = format!("/api/v1/music/tracks/{id}/favorite");
    for _ in 0..2 {
        assert_eq!(
            api.put(&reader, &heart, Value::Null).await,
            StatusCode::NO_CONTENT
        );
    }
    let loved = api.get(&reader, "/api/v1/music?favorite=true&seed=x").await;
    assert_eq!(
        (values(&loved, "title"), &loved["total"]),
        (vec!["Song 00".to_owned()], &json!(1))
    );
    assert_eq!(loved["items"][0]["favorite"], true);
    assert_eq!(
        api.get(&admin, "/api/v1/music?favorite=true").await["total"],
        0
    );
    let secret = api.get(&admin, "/api/v1/music?library=private").await["items"][0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(
        api.put(
            &reader,
            &format!("/api/v1/music/tracks/{secret}/favorite"),
            Value::Null
        )
        .await,
        StatusCode::FORBIDDEN
    );
    query("UPDATE music_favorites SET created_at=1")
        .execute(api.store.pool())
        .await
        .unwrap();
    let second = api.get(&reader, "/api/v1/music?q=Song%2001").await["items"][0]["id"].clone();
    let later = format!("/api/v1/music/tracks/{}/favorite", second.as_str().unwrap());
    api.put(&reader, &later, Value::Null).await;
    assert_eq!(
        values(
            &api.get(&reader, "/api/v1/music?favorite=true").await,
            "title"
        ),
        ["Song 01", "Song 00"]
    );
    api.send(&reader, Method::DELETE, &later, "", vec![]).await;
    let actor = {
        let mut headers = HeaderMap::new();
        headers.insert(header::COOKIE, reader.cookie.parse().unwrap());
        api.auth.authenticate(&headers).await.unwrap()
    };
    let lists = crate::product::automatic_favorites(&api.auth, &actor)
        .await
        .unwrap();
    assert_eq!(lists["auto-favorites-music"].1[0]["title"], "Song 00");
    assert_eq!(
        api.send(&reader, Method::DELETE, &heart, "", vec![])
            .await
            .0,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        api.get(&reader, "/api/v1/music?favorite=true").await["total"],
        0
    );

    // Corrections: administrators only, kept by the next scan, undone on request.
    let metadata = "/api/v1/admin/music/metadata";
    let fix = json!({"selection":{"track":id},"changes":{"title":"Fixed","trackNumber":7}});
    assert_eq!(
        api.put(&reader, metadata, fix.clone()).await,
        StatusCode::FORBIDDEN
    );
    assert_eq!(api.put(&admin, metadata, fix).await, StatusCode::OK);
    api.publish(
        "music",
        "a00/01.flac",
        "Song 00 (remastered)",
        "Artist 00",
        "Album 00",
    )
    .await;
    let track = format!("/api/v1/music/tracks/{id}");
    let fixed = api.get(&reader, &track).await;
    assert_eq!(
        (&fixed["title"], &fixed["trackNumber"], &fixed["edited"]),
        (&json!("Fixed"), &json!(7), &json!(true))
    );
    let rename = json!({"selection":{"artist":"Artist 00"},"changes":{"albumArtist":"Renamed"}});
    assert_eq!(api.put(&admin, metadata, rename).await, StatusCode::OK);
    let page = api
        .get(&reader, "/api/v1/music/artists?artist=Renamed")
        .await;
    assert_eq!(page["total"], 1);
    assert_eq!(api.get(&reader, &track).await["artist"], "Renamed");
    for refused in [
        json!({"selection":{},"changes":{"album":"x"}}),
        json!({"selection":{"album":"Album 01"},"changes":{"title":"x"}}),
        json!({"selection":{"track":id},"changes":{"title":" "}}),
        json!({"selection":{"track":id},"changes":{"cover":"x"}}),
        json!({"selection":{"artist":"Renamed"},"changes":{"albumArtist":""}}),
    ] {
        assert_eq!(
            api.put(&admin, metadata, refused).await,
            StatusCode::BAD_REQUEST
        );
    }

    // A chosen cover lives in the asset store: the collector must never take it for waste.
    let cover = "/api/v1/admin/music/cover?album=Album%2000&artist=Renamed";
    assert_eq!(
        api.send(&admin, Method::PUT, cover, "image/png", png())
            .await
            .0,
        StatusCode::OK
    );
    let portrait = "/api/v1/admin/music/artists/image?name=Renamed";
    assert_eq!(
        api.send(&reader, Method::PUT, portrait, "image/png", png())
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        api.send(&admin, Method::PUT, portrait, "image/png", png())
            .await
            .0,
        StatusCode::NO_CONTENT
    );
    let later = media_contracts::protocol::unix_now() + 30 * 86_400;
    for at in [later, later + 30 * 86_400] {
        assert_eq!(
            api.store
                .assets
                .collect_at(at)
                .await
                .unwrap()
                .deleted_assets,
            0
        );
    }
    let album = api
        .get(&reader, "/api/v1/music/albums?artist=Renamed")
        .await["items"][0]
        .clone();
    let cover_url = album["coverUrl"].as_str().unwrap();
    assert!(cover_url.contains("/cover?v="));
    let (status, headers, body) = api.send(&reader, Method::GET, cover_url, "", vec![]).await;
    assert_eq!(
        (status, &headers[header::CONTENT_TYPE]),
        (StatusCode::OK, &"image/webp".parse().unwrap())
    );
    assert!(!body.is_empty());

    // The artist's picture, for those who can read one of the artist's tracks.
    let artist = api
        .get(&reader, "/api/v1/music/artists?artist=Renamed")
        .await;
    let url = artist["items"][0]["imageUrl"].as_str().unwrap().to_owned();
    let (status, headers, _) = api.send(&reader, Method::GET, &url, "", vec![]).await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        headers[header::CACHE_CONTROL]
            .to_str()
            .unwrap()
            .contains("immutable")
    );
    let hidden = "/api/v1/admin/music/artists/image?name=Hidden";
    api.send(&admin, Method::PUT, hidden, "image/png", png())
        .await;
    assert_eq!(
        api.send(
            &reader,
            Method::GET,
            "/api/v1/music/artists/image?name=Hidden",
            "",
            vec![]
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        api.send(&admin, Method::DELETE, portrait, "", vec![])
            .await
            .0,
        StatusCode::NO_CONTENT
    );
    let artist = api
        .get(&reader, "/api/v1/music/artists?artist=Renamed")
        .await;
    assert_eq!(artist["items"][0]["imageUrl"], Value::Null);

    // Without a provider nor a picture in the folders, the search settles instead of looping.
    let mut pending = true;
    for _ in 0..100 {
        pending = api.get(&reader, "/api/v1/music/artists").await["picturesPending"] == true;
        if !pending {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert!(!pending);

    let reset = json!({"selection":{"artist":"Renamed"},"reset":true});
    assert_eq!(api.put(&admin, metadata, reset).await, StatusCode::OK);
    let restored = api.get(&reader, &track).await;
    assert_eq!(
        (
            &restored["title"],
            &restored["artist"],
            &restored["trackNumber"],
            &restored["coverUrl"],
            &restored["edited"]
        ),
        (
            &json!("Song 00 (remastered)"),
            &json!("Artist 00"),
            &json!(1),
            &Value::Null,
            &json!(false)
        )
    );
}

#[tokio::test]
async fn music_library_of_an_account() {
    let temp = tempfile::tempdir().unwrap();
    scenario(
        IdentityStore::open(&temp.path().join("music.sqlite"))
            .await
            .unwrap(),
    )
    .await;
}

/// An extension answering every call with the same two titles.
fn online_package() -> (media_extension_sdk::Package, String) {
    use base64::engine::general_purpose::STANDARD;
    use ring::signature::KeyPair;
    use sha2::Digest;
    let titles = json!([
        {"id":"abc1","title":"Loin d’ici","artist":"Someone","duration":200,
            "streamUrl":"https://music.invalid/v1/abc1/stream","coverUrl":"https://music.invalid/abc1.jpg",
            "pageUrl":"https://music.invalid/someone/abc1"},
        {"id":"abc2","title":"Bare","artist":"Someone","streamUrl":"https://elsewhere.invalid/abc2"},
    ]);
    let answer = json!({"apiVersion":1,"result":titles}).to_string();
    let data: String = answer.bytes().map(|b| format!("\\{b:02x}")).collect();
    let wasm = wat::parse_str(format!(
        r#"(module (memory (export "memory") 2) (data (i32.const 0) "{data}") (func (export "media_alloc") (param i32) (result i32) i32.const 65536) (func (export "media_run") (param i32 i32) (result i64) i64.const {}))"#,
        answer.len()
    ))
    .unwrap();
    // The same key every time: an installed package stays on disk and must not change under its version.
    let key = ring::signature::Ed25519KeyPair::from_seed_unchecked(&[7; 32]).unwrap();
    let mut package = media_extension_sdk::Package {
        manifest: media_extension_sdk::Manifest {
            api_version: 1,
            id: "fixture-online".into(),
            name: "Online fixture".into(),
            version: "1.0.0".into(),
            description: "Synthetic fixture".into(),
            author: "Test".into(),
            license: "MIT".into(),
            repository: "https://example.invalid/fixture".into(),
            permissions: vec!["music.online".into()],
            http_hosts: vec!["music.invalid".into()],
            ..Default::default()
        },
        publisher_id: "fixture-signing".into(),
        wasm: STANDARD.encode(&wasm),
        sha256: hex::encode(sha2::Sha256::digest(&wasm)),
        signature: String::new(),
        ml_dsa_signature: None,
    };
    package.signature = STANDARD.encode(key.sign(&package.signing_bytes().unwrap()).as_ref());
    (package, STANDARD.encode(key.public_key().as_ref()))
}

async fn online_scenario(store: IdentityStore) {
    let api = Api::new(store).await;
    let reader = api.account("reader").await;
    let status = async |path: &str| api.send(&reader, Method::GET, path, "", vec![]).await.0;
    const SEARCH: &str = "/api/v1/music/online?q=loin";
    const SOUND: &str = "/api/v1/music/online/fixture-online/abc1/content";

    // No extension: nothing to show, and no error.
    assert_eq!(api.get(&reader, SEARCH).await, json!({"providers":[]}));
    assert_eq!(status(SOUND).await, StatusCode::NOT_FOUND);
    assert_eq!(
        status("/api/v1/music/online?q=a").await,
        StatusCode::BAD_REQUEST
    );

    let (package, key) = online_package();
    crate::extensions::install_internal_with_key(&api.store, package, &key)
        .await
        .unwrap();
    let found = api.get(&reader, SEARCH).await;
    let service = &found["providers"][0];
    assert_eq!(service["name"], "Online fixture");
    assert_eq!(service["failed"], false, "{found}");
    assert_eq!(
        service["items"][0],
        json!({"id":"abc1","title":"Loin d’ici","artist":"Someone","album":"","duration":200.0,
            "contentUrl":SOUND,"coverUrl":"/api/v1/music/online/fixture-online/abc1/cover",
            "pageUrl":"https://music.invalid/someone/abc1"})
    );
    assert_eq!(service["items"][1]["coverUrl"], Value::Null);
    // Where the sound comes from stays between the Core and the service.
    assert!(!found.to_string().contains("stream"));

    // Known title, unreachable service; then a host the extension never declared.
    assert_eq!(status(SOUND).await, StatusCode::BAD_GATEWAY);
    assert_eq!(
        status("/api/v1/music/online/fixture-online/abc2/content").await,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        status("/api/v1/music/online/fixture-online/..%2Fadmin/content").await,
        StatusCode::NOT_FOUND
    );

    query("UPDATE extensions SET enabled=0")
        .execute(api.store.pool())
        .await
        .unwrap();
    assert_eq!(api.get(&reader, SEARCH).await, json!({"providers":[]}));
    assert_eq!(status(SOUND).await, StatusCode::NOT_FOUND);
    query("UPDATE extensions SET enabled=1")
        .execute(api.store.pool())
        .await
        .unwrap();

    // Without a music library, neither search nor sound.
    query("DELETE FROM library_permissions")
        .execute(api.store.pool())
        .await
        .unwrap();
    assert_eq!(status(SEARCH).await, StatusCode::FORBIDDEN);
    assert_eq!(status(SOUND).await, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn online_titles_follow_music_access_and_the_extension() {
    let temp = tempfile::tempdir().unwrap();
    online_scenario(
        IdentityStore::open(&temp.path().join("music.sqlite"))
            .await
            .unwrap(),
    )
    .await;
}

#[tokio::test]
#[ignore = "requires a temporary PostgreSQL server and MEDIA_TEST_POSTGRES_URL"]
async fn postgres_music_library_of_an_account() {
    let url = std::env::var("MEDIA_TEST_POSTGRES_URL").expect("set MEDIA_TEST_POSTGRES_URL");
    let pool = sqlx::PgPool::connect(&url).await.unwrap();
    for online in [false, true] {
        let schema = format!("music_{}", uuid::Uuid::new_v4().simple());
        sqlx::query(sqlx::AssertSqlSafe(format!("CREATE SCHEMA {schema}")))
            .execute(&pool)
            .await
            .unwrap();
        let mut address = url::Url::parse(&url).unwrap();
        address
            .query_pairs_mut()
            .append_pair("options", &format!("-csearch_path={schema}"));
        let store = IdentityStore::open_postgres(address.as_str())
            .await
            .unwrap();
        if online {
            online_scenario(store.clone()).await;
        } else {
            scenario(store.clone()).await;
        }
        store.close().await;
        sqlx::query(sqlx::AssertSqlSafe(format!("DROP SCHEMA {schema} CASCADE")))
            .execute(&pool)
            .await
            .unwrap();
    }
}
