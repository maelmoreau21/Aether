//! Linking, then passes against a small Jellyfin that remembers what it is told.
use super::pass::{saw, tick};
use crate::{
    auth::AuthState,
    database::{query, query_scalar},
    identity::IdentityStore,
    node::Inventory,
    secure_app,
};
use axum::{
    Json, Router,
    body::Body,
    extract::{Path, Query, State},
    http::{HeaderMap, Request, StatusCode, header},
    routing::{get, post},
};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashMap},
    sync::{Arc, Mutex},
};
use tower::ServiceExt;
use zeroize::Zeroizing;

const ORIGIN: &str = "http://127.0.0.1:3000";
const PASSWORD: &str = "synthetic jellyfin password";
const HOUR: f64 = 3600.0;

#[derive(Default)]
struct Fake {
    items: BTreeMap<String, Value>,
    approved: bool,
    quick_connect_off: bool,
    revoked: bool,
    down: bool,
    id: String,
    /// Every write received, to prove that nothing is sent for nothing.
    writes: Vec<String>,
}
type Shared = Arc<Mutex<Fake>>;
type Params = Query<HashMap<String, String>>;

fn guard(fake: &Fake, headers: &HeaderMap) -> Result<(), StatusCode> {
    let sent = headers["authorization"].to_str().unwrap();
    assert!(sent.starts_with("MediaBrowser Client=\"Aether\""), "{sent}");
    if fake.down {
        return Err(StatusCode::SERVICE_UNAVAILABLE);
    }
    if fake.revoked || !sent.contains("Token=\"jeton\"") {
        return Err(StatusCode::UNAUTHORIZED);
    }
    Ok(())
}

async fn items(
    State(fake): State<Shared>,
    headers: HeaderMap,
    Query(q): Params,
) -> Result<Json<Value>, StatusCode> {
    let fake = fake.lock().unwrap();
    guard(&fake, &headers)?;
    assert_eq!(q["userId"], "u1");
    let mut found: Vec<Value> = fake.items.values().cloned().collect();
    if let Some(ids) = q.get("ids") {
        found.retain(|item| ids.split(',').any(|id| item["Id"] == id));
    }
    if q.get("sortBy").is_some_and(|by| by == "DatePlayed") {
        let date = |v: &Value| v["UserData"]["LastPlayedDate"].as_str().map(str::to_owned);
        found.sort_by_key(|item| std::cmp::Reverse(date(item)));
    }
    let start: usize = q.get("startIndex").map_or(0, |s| s.parse().unwrap());
    let limit: usize = q["limit"].parse().unwrap();
    let page: Vec<Value> = found.into_iter().skip(start).take(limit).collect();
    Ok(Json(json!({ "Items": page })))
}

async fn played(
    State(fake): State<Shared>,
    method: axum::http::Method,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(q): Params,
) -> Result<Json<Value>, StatusCode> {
    let mut fake = fake.lock().unwrap();
    guard(&fake, &headers)?;
    let on = method == axum::http::Method::POST;
    fake.writes.push(format!("{id} watched={on}"));
    let item = fake.items.get_mut(&id).ok_or(StatusCode::NOT_FOUND)?;
    let data = &mut item["UserData"];
    data["Played"] = json!(on);
    data["PlaybackPositionTicks"] = json!(0);
    if let Some(date) = q.get("datePlayed") {
        data["LastPlayedDate"] = json!(date);
    }
    Ok(Json(data.clone()))
}

async fn user_data(
    State(fake): State<Shared>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, StatusCode> {
    let mut fake = fake.lock().unwrap();
    guard(&fake, &headers)?;
    fake.writes.push(format!("{id} {body}"));
    let item = fake.items.get_mut(&id).ok_or(StatusCode::NOT_FOUND)?;
    for (field, value) in body.as_object().unwrap() {
        item["UserData"][field] = value.clone();
    }
    Ok(Json(item["UserData"].clone()))
}

fn item(kind: &str, id: &str, title: &str, ids: Value) -> (String, Value) {
    let value = json!({
        "Id": id, "Type": kind, "Name": title, "ProductionYear": 1995, "ProviderIds": ids,
        "RunTimeTicks": (HOUR * 1e7) as i64,
        "UserData": {"Played": false, "IsFavorite": false, "PlaybackPositionTicks": 0}
    });
    (id.to_owned(), value)
}

async fn jellyfin() -> (Shared, String) {
    let mut episode = item("Episode", "j-e1", "Pilote", json!({})).1;
    episode["SeriesId"] = json!("j-wire");
    episode["ParentIndexNumber"] = json!(1);
    episode["IndexNumber"] = json!(1);
    let fake = Shared::new(Mutex::new(Fake {
        items: BTreeMap::from([
            item("Movie", "j-heat", "Heat", json!({"Tmdb": "949"})),
            // No identifier: its title and year tell.
            item("Movie", "j-casino", "CASINO !", json!({})),
            item("Movie", "j-other", "Unknown here", json!({"Tmdb": "1"})),
            item("Series", "j-wire", "The Wire", json!({"Tvdb": "79126"})),
            ("j-e1".into(), episode),
        ]),
        id: "server1".into(),
        ..Fake::default()
    }));
    let app = Router::new()
        .route("/jf/System/Info/Public", get(|State(fake): State<Shared>| async move {
            Json(json!({"Id": fake.lock().unwrap().id, "ProductName": "Jellyfin Server", "Version": "12.4.0", "ServerName": "Salon"}))
        }))
        .route("/jf/QuickConnect/Enabled", get(|State(fake): State<Shared>| async move { Json(!fake.lock().unwrap().quick_connect_off) }))
        .route("/jf/QuickConnect/Initiate", post(|| async { Json(json!({"Code": "463237", "Secret": "ABCDEF"})) }))
        .route("/jf/QuickConnect/Connect", get(|State(fake): State<Shared>, Query(q): Params| async move {
            assert_eq!(q["secret"], "ABCDEF");
            Json(json!({"Authenticated": fake.lock().unwrap().approved}))
        }))
        .route("/jf/Users/AuthenticateWithQuickConnect", post(|| async { Json(json!({"AccessToken": "jeton", "User": {"Id": "u1", "Name": "Lou"}})) }))
        .route("/jf/Sessions/Logout", post(|State(fake): State<Shared>| async move {
            fake.lock().unwrap().writes.push("logout".into());
            StatusCode::NO_CONTENT
        }))
        .route("/jf/Items", get(items))
        .route("/jf/UserPlayedItems/{id}", post(played).delete(played))
        .route("/jf/UserItems/{id}/UserData", post(user_data))
        .with_state(fake.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/jf", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (fake, url)
}

struct Browser {
    cookie: String,
    csrf: String,
}

struct World {
    app: Router,
    auth: AuthState,
    fake: Shared,
    url: String,
    owner: Browser,
    member: Browser,
    _temp: tempfile::TempDir,
}

impl World {
    async fn call(
        &self,
        by: &Browser,
        method: &str,
        path: &str,
        body: Value,
    ) -> (StatusCode, Value) {
        let request = Request::builder()
            .method(method)
            .uri(path)
            .header(header::HOST, "127.0.0.1:3000")
            .header(header::ORIGIN, ORIGIN)
            .header(header::COOKIE, &by.cookie)
            .header("x-csrf-token", &by.csrf)
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_string()))
            .unwrap();
        let response = self.app.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }

    async fn shown(&self) -> Value {
        self.call(&self.member, "GET", "/api/v1/account/sync", Value::Null)
            .await
            .1
    }

    async fn link(&self, direction: &str) {
        let base = "/api/v1/account/sync/jellyfin";
        let choice = json!({"direction": direction});
        let (status, start) = self
            .call(&self.member, "POST", &format!("{base}/start"), choice)
            .await;
        assert_eq!((status, &start["code"]), (StatusCode::OK, &json!("463237")));
        assert!(!start.to_string().contains("ABCDEF"), "the secret stays");
        self.fake.lock().unwrap().approved = true;
        let (_, polled) = self
            .call(&self.member, "POST", &format!("{base}/poll"), Value::Null)
            .await;
        assert_eq!(polled["status"], "linked");
    }

    /// A full pass, asked for by the member.
    async fn full(&self) {
        let path = "/api/v1/account/sync/jellyfin/run";
        let asked = self.call(&self.member, "POST", path, Value::Null).await.0;
        assert_eq!(asked, StatusCode::ACCEPTED);
        tick(&self.auth).await.unwrap();
    }

    /// The pass made in between, once its time has come.
    async fn light(&self) {
        let device: String = query_scalar("SELECT device FROM jellyfin_links")
            .fetch_one(&self.auth.store.pool)
            .await
            .unwrap();
        query("UPDATE jellyfin_links SET checked_at=1,full_at=unixepoch()")
            .execute(&self.auth.store.pool)
            .await
            .unwrap();
        saw(&device, 0);
        tick(&self.auth).await.unwrap();
    }

    fn there(&self, id: &str) -> Value {
        self.fake.lock().unwrap().items[id]["UserData"].clone()
    }

    fn set_there(&self, id: &str, data: Value) {
        let mut fake = self.fake.lock().unwrap();
        let item = fake.items.get_mut(id).unwrap();
        for (field, value) in data.as_object().unwrap() {
            item["UserData"][field] = value.clone();
        }
    }

    fn sent(&self) -> Vec<String> {
        std::mem::take(&mut self.fake.lock().unwrap().writes)
    }

    async fn here(&self, work: &str) -> Value {
        let path = format!("/api/v1/progress/{work}");
        let mut state = self.call(&self.member, "GET", &path, Value::Null).await.1;
        let path = format!("/api/v1/feedback/{work}");
        let opinion = self.call(&self.member, "GET", &path, Value::Null).await.1;
        state["favorite"] = opinion["favorite"].clone();
        state["rating"] = opinion["rating"].clone();
        state
    }

    async fn save(&self, work: &str, position: f64, watched: bool) {
        let path = format!("/api/v1/progress/{work}");
        let revision = self.here(work).await["revision"].clone();
        let body = json!({"position": position, "duration": HOUR, "watched": watched, "expectedRevision": revision});
        let saved = self.call(&self.member, "PUT", &path, body).await;
        assert_eq!(saved.0, StatusCode::OK, "{saved:?}");
    }

    async fn rate(&self, work: &str, favorite: bool, rating: Value) {
        let path = format!("/api/v1/feedback/{work}");
        let body = json!({"favorite": favorite, "rating": rating});
        let saved = self.call(&self.member, "PUT", &path, body).await;
        assert_eq!(saved.0, StatusCode::OK);
    }
}

async fn sign_in(app: &Router, login: &str) -> Browser {
    let request = Request::builder()
        .method("POST")
        .uri("/api/v1/auth/login")
        .header(header::HOST, "127.0.0.1:3000")
        .header(header::ORIGIN, ORIGIN)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(
            json!({"login": login, "password": PASSWORD}).to_string(),
        ))
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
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

async fn sqlite() -> (IdentityStore, tempfile::TempDir) {
    let temp = tempfile::tempdir().unwrap();
    let store = IdentityStore::open(&temp.path().join("core.sqlite3")).await;
    (store.unwrap(), temp)
}

async fn world((store, temp): (IdentityStore, tempfile::TempDir)) -> World {
    let owner = store
        .bootstrap("owner", Zeroizing::new(PASSWORD.into()))
        .await
        .unwrap()
        .to_string();
    let pool = &store.pool;
    let root = temp.path().to_string_lossy().into_owned();
    for (id, kind) in [("films", "films"), ("shows", "series")] {
        query("INSERT INTO libraries(id,name,kind,node_id,root,enabled) VALUES(?,?,?,'local',?,1)")
            .bind(id)
            .bind(id)
            .bind(kind)
            .bind(&root)
            .execute(pool)
            .await
            .unwrap();
    }
    for (id, library, kind, title, ids) in [
        ("heat", "films", "film", "Heat", r#"{"tmdb":"949"}"#),
        ("casino", "films", "film", "Casino", "{}"),
        (
            "wire",
            "shows",
            "series",
            "Sur écoute",
            r#"{"tvdb":"79126"}"#,
        ),
        ("wire-1", "shows", "episode", "Pilote", "{}"),
    ] {
        query("INSERT INTO inventory_works(id,library_id,identity_key,title,title_sort,year,external_ids_json,kind) VALUES(?,?,?,?,?,1995,?,?)")
            .bind(id).bind(library).bind(id).bind(title).bind(title).bind(ids).bind(kind).execute(pool).await.unwrap();
    }
    for sql in [
        "INSERT INTO inventory_seasons(id,series_id,season_number) VALUES('s1','wire',1)",
        "INSERT INTO inventory_episodes(id,season_id,episode_number,work_id) VALUES('e1','s1',1,'wire-1')",
        "INSERT INTO users(id,role) VALUES('member','user')",
        "INSERT INTO library_permissions(library_id,user_id) VALUES('films','member'),('shows','member')",
    ] {
        query(sql).execute(pool).await.unwrap();
    }
    query("INSERT INTO local_credentials(user_id,login,password_hash) SELECT 'member','member',password_hash FROM local_credentials WHERE user_id=?")
        .bind(&owner).execute(pool).await.unwrap();
    let auth = AuthState::new(store.clone(), ORIGIN.into()).await.unwrap();
    std::fs::create_dir_all(temp.path().join("media")).unwrap();
    let inventory = Inventory::local(temp.path().join("media")).await.unwrap();
    let app = secure_app(inventory, 3000, auth.clone()).await.unwrap();
    let (fake, url) = jellyfin().await;
    let world = World {
        owner: sign_in(&app, "owner").await,
        member: sign_in(&app, "member").await,
        app,
        auth,
        fake,
        url,
        _temp: temp,
    };
    let path = "/api/v1/admin/sync/jellyfin";
    let address = json!({"url": world.url});
    // Only the administrator chooses which address Aether calls.
    assert_eq!(
        world
            .call(&world.member, "PUT", path, address.clone())
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    let (status, saved) = world.call(&world.owner, "PUT", path, address).await;
    assert_eq!((status, &saved["name"]), (StatusCode::OK, &json!("Salon")));
    world
}

#[tokio::test]
async fn both_ways() {
    both_ways_on(sqlite().await).await;
}

#[tokio::test]
#[ignore = "requires a disposable, empty PostgreSQL 19 database and MEDIA_TEST_POSTGRES_URL"]
async fn postgres_both_ways() {
    let temp = tempfile::tempdir().unwrap();
    let url = std::env::var("MEDIA_TEST_POSTGRES_URL").expect("set MEDIA_TEST_POSTGRES_URL");
    both_ways_on((IdentityStore::open_postgres(&url).await.unwrap(), temp)).await;
}

async fn both_ways_on(base: (IdentityStore, tempfile::TempDir)) {
    let w = world(base).await;
    w.save("heat", HOUR, true).await;
    w.rate("heat", true, json!(4.5)).await;
    w.set_there(
        "j-casino",
        json!({"Played": true, "LastPlayedDate": "2026-11-05T12:00:00.0000000Z", "Rating": 7}),
    );
    w.set_there("j-e1", json!({"PlaybackPositionTicks": 6_000_000_000i64, "LastPlayedDate": "2026-12-01T10:00:00Z"}));
    w.set_there("j-wire", json!({"IsFavorite": true}));
    w.link("both").await;
    assert_eq!(w.shown().await["link"]["running"], true);
    tick(&w.auth).await.unwrap();

    // Each side has what only the other had.
    let link = w.shown().await["link"].clone();
    assert_eq!(
        (
            &link["matched"],
            &link["unmatched"],
            &link["running"],
            &link["problem"]
        ),
        (&json!(4), &json!(1), &json!(false), &Value::Null),
        "{link}"
    );
    let heat = w.there("j-heat");
    assert_eq!(
        (&heat["Played"], &heat["Rating"], &heat["IsFavorite"]),
        (&json!(true), &json!(9), &json!(true))
    );
    let casino = w.here("casino").await;
    assert_eq!(
        (&casino["watched"], &casino["rating"], &casino["updatedAt"]),
        (&json!(true), &json!(3.5), &json!(1_793_880_000))
    );
    let episode = w.here("wire-1").await;
    assert_eq!(
        (
            &episode["position"],
            &episode["duration"],
            &episode["watched"]
        ),
        (&json!(600.0), &json!(HOUR), &json!(false))
    );
    assert_eq!(w.here("wire").await["favorite"], true);
    assert_eq!(w.sent().len(), 2);

    // Nothing moved: nothing is sent, and nothing is written.
    let before = [w.here("casino").await, w.here("wire-1").await];
    w.full().await;
    w.light().await;
    assert!(w.sent().is_empty());
    assert_eq!(before, [w.here("casino").await, w.here("wire-1").await]);

    // In between, a light pass is enough: resumed here, finished there, taken out of the favourites here.
    w.save("wire-1", 1500.0, false).await;
    w.rate("heat", false, Value::Null).await;
    w.light().await;
    assert_eq!(w.there("j-e1")["PlaybackPositionTicks"], 15_000_000_000i64);
    let heat = w.there("j-heat");
    assert_eq!(
        (&heat["IsFavorite"], &heat["Rating"]),
        (&json!(false), &json!(0))
    );
    w.set_there("j-e1", json!({"Played": true, "PlaybackPositionTicks": 0, "LastPlayedDate": "2026-12-02T10:00:00Z"}));
    w.light().await;
    assert_eq!(w.here("wire-1").await["watched"], true);

    // Unticked there, it stays here; unticked here, it is there too.
    w.set_there("j-casino", json!({"Played": false}));
    w.save("heat", 0.0, false).await;
    w.sent();
    w.full().await;
    assert_eq!(w.here("casino").await["watched"], true);
    assert_eq!(w.there("j-heat")["Played"], false);
    assert_eq!(w.sent(), ["j-heat watched=false"]);
}

#[tokio::test]
async fn one_way_only() {
    let w = world(sqlite().await).await;
    w.save("heat", HOUR, true).await;
    w.set_there("j-casino", json!({"Played": true}));
    // Aether only reads.
    w.link("import").await;
    tick(&w.auth).await.unwrap();
    assert_eq!(w.here("casino").await["watched"], true);
    w.save("casino", 0.0, false).await;
    w.light().await;
    w.full().await;
    assert_eq!(w.there("j-heat")["Played"], false);
    assert_eq!(
        w.here("casino").await["watched"],
        false,
        "does not come back"
    );
    assert!(w.sent().is_empty());

    // Turned round: what was removed in the other direction does not travel, what is watched does.
    let path = "/api/v1/account/sync/jellyfin";
    let choice = json!({"direction": "export"});
    assert_eq!(
        w.call(&w.member, "PUT", path, choice).await.0,
        StatusCode::NO_CONTENT
    );
    w.set_there("j-e1", json!({"Played": true}));
    tick(&w.auth).await.unwrap();
    assert_eq!(w.sent().len(), 1);
    assert_eq!(w.there("j-heat")["Played"], true);
    assert_eq!(w.there("j-casino")["Played"], true);
    assert_eq!(w.here("wire-1").await["watched"], false);
}

#[tokio::test]
async fn a_troubled_server_costs_nothing() {
    let w = world(sqlite().await).await;
    w.save("heat", HOUR, true).await;
    w.link("both").await;
    tick(&w.auth).await.unwrap();
    // Down, or back without its disk: said to the member, and nothing is forgotten.
    w.fake.lock().unwrap().down = true;
    w.full().await;
    assert_eq!(w.shown().await["link"]["problem"], "down");
    let items = std::mem::take(&mut w.fake.lock().unwrap().items);
    w.fake.lock().unwrap().down = false;
    w.full().await;
    assert_eq!(w.shown().await["link"]["problem"], "down");
    let known: i64 = query_scalar("SELECT COUNT(*) FROM jellyfin_items")
        .fetch_one(&w.auth.store.pool)
        .await
        .unwrap();
    assert_eq!(known, 4);
    w.fake.lock().unwrap().items = items;
    w.full().await;
    assert_eq!(w.shown().await["link"]["problem"], Value::Null);
    // A title being played here is not touched.
    query("INSERT INTO active_playbacks(id,session_hash,work_id,position_seconds,duration_seconds,paused,updated_at) \
           SELECT 'p1',token_hash,'casino',10,3600,0,unixepoch() FROM sessions WHERE user_id='member' LIMIT 1")
        .execute(&w.auth.store.pool).await.unwrap();
    w.set_there("j-casino", json!({"Played": true}));
    w.full().await;
    assert_eq!(w.here("casino").await["watched"], false);
    query("DELETE FROM active_playbacks")
        .execute(&w.auth.store.pool)
        .await
        .unwrap();
    w.full().await;
    assert_eq!(w.here("casino").await["watched"], true);
    // Access removed in Jellyfin: the member must link again, and Aether stops asking.
    w.fake.lock().unwrap().revoked = true;
    w.full().await;
    let link = w.shown().await["link"].clone();
    assert_eq!(
        (&link["problem"], &link["running"]),
        (&json!("denied"), &json!(false))
    );
    // Unlinked: the access is given back, what was copied stays.
    w.sent();
    let path = "/api/v1/account/sync/jellyfin";
    let gone = w.call(&w.member, "DELETE", path, Value::Null).await.0;
    assert_eq!(gone, StatusCode::NO_CONTENT);
    assert_eq!(w.shown().await["link"], Value::Null);
    assert_eq!(w.here("casino").await["watched"], true);
    for _ in 0..50 {
        if !w.fake.lock().unwrap().writes.is_empty() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert_eq!(w.sent(), ["logout"]);
}

#[tokio::test]
async fn the_server_and_its_links() {
    let w = world(sqlite().await).await;
    let admin = "/api/v1/admin/sync/jellyfin";
    let start = "/api/v1/account/sync/jellyfin/start";
    let choice = json!({"direction": "both"});
    // The address is not shown to members.
    let shown = w.shown().await;
    assert_eq!(shown["server"], json!({"name": "Salon", "url": null}));
    assert_eq!(shown["canConfigure"], false);
    // Not approved yet, then switched off by its administrator.
    let (status, _) = w.call(&w.member, "POST", start, choice.clone()).await;
    assert_eq!(status, StatusCode::OK);
    let poll = "/api/v1/account/sync/jellyfin/poll";
    let polled = w.call(&w.member, "POST", poll, Value::Null).await.1;
    assert_eq!(polled["status"], "pending");
    w.fake.lock().unwrap().quick_connect_off = true;
    let (status, body) = w.call(&w.member, "POST", start, choice).await;
    assert_eq!(
        (status, &body["error"]),
        (StatusCode::CONFLICT, &json!("quick_connect_off"))
    );
    w.fake.lock().unwrap().quick_connect_off = false;
    w.link("both").await;
    // Moved to another address, the same Jellyfin keeps its links; another one does not.
    let address = json!({"url": w.url});
    w.call(&w.owner, "PUT", admin, address.clone()).await;
    assert_ne!(w.shown().await["link"], Value::Null);
    w.fake.lock().unwrap().id = "server2".into();
    w.call(&w.owner, "PUT", admin, address).await;
    assert_eq!(w.shown().await["link"], Value::Null);
    // Something else answers there.
    let wrong = json!({"url": format!("{}/nothing", w.url)});
    let (status, body) = w.call(&w.owner, "PUT", admin, wrong).await;
    assert_eq!(
        (status, &body["error"]),
        (StatusCode::BAD_GATEWAY, &json!("not_jellyfin"))
    );
}
