//! Tolerant search and saga filter, with the same assertions on SQLite and PostgreSQL.
//! PostgreSQL: MEDIA_TEST_POSTGRES_URL=... cargo test -p aether-core --test search_and_collections -- --ignored
use aether_core::{
    database::query,
    identity::IdentityStore,
    inventory::{CatalogueFilter, approximate_page, catalogue_page, invalidate_catalogue_cache},
};
use serde_json::{Value, json};
use std::time::Instant;

const FILMS: &str = "sc-films";
const PRIVATE: &str = "sc-private";
const SERIES: &str = "sc-series";

async fn add(store: &IdentityStore, library: &str, id: &str, title: &str, year: i64, more: Value) {
    let kind = if library == SERIES { "series" } else { "film" };
    let editorial = more["editorial"].clone();
    query(
        "INSERT INTO inventory_works(id,library_id,identity_key,title,title_sort,display_title_sort,kind,external_ids_json,editorial_json,manual_json,year,effective_year,minimum_age,has_available_asset) \
         VALUES(?,?,?,?,?,?,?,'{}',?,?,?,?,?,1)",
    )
    .bind(id)
    .bind(library)
    .bind(id)
    .bind(title)
    .bind(title.to_lowercase())
    .bind(title.to_lowercase())
    .bind(kind)
    .bind(if editorial.is_null() { "{}".into() } else { editorial.to_string() })
    .bind(more.get("manual").map(Value::to_string))
    .bind(year)
    .bind(year)
    .bind(more["age"].as_i64().unwrap_or(0))
    .execute(store.pool())
    .await
    .unwrap();
}

fn saga(id: &str) -> Value {
    json!({"collection":{"id":id,"name":"Saga"}})
}

async fn seed(store: &IdentityStore) {
    for sql in [
        "INSERT INTO users(id,role) VALUES('sc-reader','user')",
        "INSERT INTO libraries(id,name,kind,node_id,root,enabled) VALUES('sc-films','Films','films','local','/sc-films',1),('sc-private','Private','films','local','/sc-private',1),('sc-series','Series','series','local','/sc-series',1)",
        "INSERT INTO library_permissions(library_id,user_id) VALUES('sc-films','sc-reader'),('sc-series','sc-reader')",
    ] {
        query(sql).execute(store.pool()).await.unwrap();
    }
    let none = || json!({});
    add(store, FILMS, "sc-inter", "Interstellar", 2014, none()).await;
    add(store, FILMS, "sc-incep", "Inception", 2010, none()).await;
    add(
        store,
        FILMS,
        "sc-amelie",
        "Le Fabuleux Destin d'Amélie Poulain",
        2001,
        none(),
    )
    .await;
    add(
        store,
        PRIVATE,
        "sc-hidden",
        "Interstellar Secret",
        2020,
        none(),
    )
    .await;
    add(store, SERIES, "sc-dark", "Dark Matter", 2024, none()).await;
    // A saga: provider metadata, a manual addition, a manual removal, and an identity that only
    // starts the same way.
    add(
        store,
        FILMS,
        "sc-lotr2",
        "Les Deux Tours",
        2002,
        json!({"editorial":saga("119")}),
    )
    .await;
    add(
        store,
        FILMS,
        "sc-lotr1",
        "La Communauté de l'Anneau",
        2001,
        json!({"editorial":saga("119")}),
    )
    .await;
    add(
        store,
        FILMS,
        "sc-lotr3",
        "Le Retour du Roi",
        2003,
        json!({"editorial":{},"manual":saga("119")}),
    )
    .await;
    add(
        store,
        FILMS,
        "sc-removed",
        "Les Anneaux de Pouvoir",
        2022,
        json!({"editorial":saga("119"),"manual":{"collection":{},"cleared_fields":["collection"]}}),
    )
    .await;
    add(
        store,
        FILMS,
        "sc-other",
        "Autre Saga",
        2005,
        json!({"editorial":saga("1190")}),
    )
    .await;
    query(
        "INSERT INTO work_search_titles(work_id,title_search) VALUES('sc-lotr2','the two towers')",
    )
    .execute(store.pool())
    .await
    .unwrap();
}

fn visible() -> Vec<String> {
    vec![FILMS.into(), SERIES.into()]
}

fn reader() -> CatalogueFilter {
    CatalogueFilter {
        user_id: Some("sc-reader".into()),
        ..Default::default()
    }
}

async fn close(store: &IdentityStore, kind: Option<&str>, search: &str) -> Option<Vec<String>> {
    approximate_page(store, &visible(), kind, search, 24, &reader())
        .await
        .unwrap()
        .map(|page| {
            assert_eq!(page["approximate"], true);
            assert_eq!(page["hasMore"], false);
            ids(&page)
        })
}

fn ids(page: &Value) -> Vec<String> {
    page["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["id"].as_str().unwrap().to_owned())
        .collect()
}

async fn contract(store: &IdentityStore) {
    seed(store).await;
    invalidate_catalogue_cache();
    let film = Some("film");
    // A typo, a missing accent, a translated title, forgotten words. The hidden library stays hidden.
    assert_eq!(
        close(store, film, "intersteler").await.unwrap(),
        ["sc-inter"]
    );
    assert_eq!(close(store, film, "amelie").await.unwrap(), ["sc-amelie"]);
    assert_eq!(
        close(store, film, "tow towers").await.unwrap(),
        ["sc-lotr2"]
    );
    assert_eq!(
        close(store, film, "destin poulain").await.unwrap(),
        ["sc-amelie"]
    );
    assert_eq!(close(store, None, "drak mater").await.unwrap(), ["sc-dark"]);
    // Nothing close, nothing to compare, and characters that mean something to SQL.
    for search in ["zzzzzz", "%", "' OR 1=1 --", "a"] {
        assert_eq!(close(store, film, search).await, None, "{search}");
    }
    // The word exists as typed among the series: the films page does not guess.
    assert_eq!(close(store, film, "matter").await, None);
    // The usual filters still apply to what is proposed.
    let mut filter = reader();
    filter.year = Some(1999);
    assert!(
        approximate_page(store, &visible(), film, "intersteler", 24, &filter)
            .await
            .unwrap()
            .is_none()
    );

    let mut filter = reader();
    filter.collection = Some("119".into());
    let page = catalogue_page(
        store,
        &visible(),
        film,
        "",
        "year-asc",
        0,
        24,
        &filter,
        true,
    )
    .await
    .unwrap();
    assert_eq!(ids(&page), ["sc-lotr1", "sc-lotr2", "sc-lotr3"]);
    assert_eq!(page["total"], 3);
    assert_eq!(page["items"][2]["collection"]["id"], "119");
}

/// Cost of a search that matches nothing on a large library. Printed, not asserted: the figure
/// depends on the machine.
async fn timing(store: &IdentityStore, numbers: &str) {
    query(sqlx::AssertSqlSafe(format!(
        "INSERT INTO inventory_works(id,library_id,identity_key,title,title_sort,display_title_sort,kind,external_ids_json,editorial_json,has_available_asset) \
         {numbers} SELECT 'sc-b'||n,'sc-films','sc-b'||n,'Le film '||n||' de la nuit','le film '||n||' de la nuit','le film '||n||' de la nuit','film','{{}}','{{\"plot\":\"Synopsis\"}}',1 FROM nums"
    )))
    .execute(store.pool())
    .await
    .unwrap();
    for search in [
        "intersteler",
        "le seigneur des anneaux retour roi",
        "film de la nuti",
    ] {
        invalidate_catalogue_cache();
        let start = Instant::now();
        let found = close(store, Some("film"), search)
            .await
            .map(|ids| ids.len());
        println!(
            "{search}: {found:?} in {:.0} ms",
            start.elapsed().as_secs_f64() * 1000.0
        );
    }
    let mut filter = reader();
    filter.collection = Some("119".into());
    invalidate_catalogue_cache();
    let start = Instant::now();
    catalogue_page(
        store,
        &visible(),
        Some("film"),
        "",
        "year-asc",
        0,
        24,
        &filter,
        false,
    )
    .await
    .unwrap();
    println!("saga: {:.0} ms", start.elapsed().as_secs_f64() * 1000.0);
}

#[tokio::test]
async fn sqlite_finds_close_titles_and_whole_sagas() {
    let dir = tempfile::tempdir().unwrap();
    let store = IdentityStore::open(&dir.path().join("catalogue.sqlite"))
        .await
        .unwrap();
    contract(&store).await;
    if std::env::var("BENCH_SEARCH").is_ok() {
        timing(
            &store,
            "WITH RECURSIVE nums(n) AS (SELECT 1 UNION ALL SELECT n+1 FROM nums WHERE n<50000)",
        )
        .await;
    }
}

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL database in MEDIA_TEST_POSTGRES_URL"]
async fn postgres_finds_close_titles_and_whole_sagas() {
    let url = std::env::var("MEDIA_TEST_POSTGRES_URL").expect("disposable PostgreSQL URL");
    let store = IdentityStore::open_postgres(&url).await.unwrap();
    contract(&store).await;
    if std::env::var("BENCH_SEARCH").is_ok() {
        timing(
            &store,
            "WITH nums AS (SELECT generate_series(1,50000) AS n)",
        )
        .await;
    }
}
