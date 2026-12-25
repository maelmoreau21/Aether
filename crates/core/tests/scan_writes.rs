//! A scan writes what changed, not the library: on a NAS, monitoring scans several times an hour
//! and rewriting the subtitles, pictures and works of every file wears its SSD out.

use aether_core::{
    database::{query, query_as, query_scalar},
    identity::IdentityStore,
    inventory::{
        InventoryBatch, NfoOutcome, ScannedFile, publish_staged_folders, publish_staged_scan,
        stage_batch,
    },
};
use media_contracts::{
    inventory::ExternalSubtitle,
    media::{FilmMetadata, LocalImage},
};
use media_node::scanner::{Scope, top_level_key};
use std::path::Path;

const ROOT: &str = "/scan-writes";

async fn seed(store: &IdentityStore) {
    query("INSERT INTO libraries(id,name,kind,node_id,root,enabled,options_json) VALUES('tv','TV','series','local',?,1,'{\"fetchThumb\":true}')")
        .bind(ROOT)
        .execute(store.pool())
        .await
        .unwrap();
}

fn picture(path: String) -> LocalImage {
    LocalImage {
        path,
        size_bytes: 10,
        modified_ns: "1".into(),
        mime: "image/jpeg".into(),
        priority: 1,
    }
}

/// `text` changes the subtitles, and only them.
fn episode(show: &str, number: u32, text: &str, reused: bool) -> ScannedFile {
    let folder = format!("{show}/Season 01");
    let nfo = |title: String| NfoOutcome::Valid {
        metadata: FilmMetadata {
            title: Some(title),
            external_ids: [("tvdb".to_owned(), format!("{show}{number}"))].into(),
            ..Default::default()
        },
        path: format!("{folder}/{number}.nfo"),
        priority: 1,
    };
    ScannedFile {
        relative_path: format!("{folder}/{show} S01E{number:02}.mkv"),
        size: 1_000 + u64::from(number),
        modified_ns: "1".into(),
        title: format!("Episode {number}"),
        identity_key: format!("episode:{show}:s01e{number:02}"),
        mime: "video/x-matroska".into(),
        probe: serde_json::from_value(serde_json::json!({
            "format": {"duration": "60.0"},
            "streams": [{"index": 0, "codec_type": "video", "codec_name": "h264", "height": 1080}]
        }))
        .unwrap(),
        content_fingerprint: Some(format!(
            "b3s1:{}:{:032x}",
            1_000 + number,
            top_level_key(format!("{show}{number}").as_ref())
        )),
        subtitles: vec![ExternalSubtitle {
            language: "fr".into(),
            label: "Français".into(),
            forced: false,
            sdh: false,
            source_format: "srt".into(),
            webvtt: format!("WEBVTT\n\n{text}"),
            ass: None,
        }],
        artwork: [
            (
                "series/backdrop".to_owned(),
                picture(format!("{show}/fanart.jpg")),
            ),
            // Banners are off in this library.
            (
                "series/banner".to_owned(),
                picture(format!("{show}/banner.jpg")),
            ),
            (
                "thumb".to_owned(),
                picture(format!("{folder}/{number}-thumb.jpg")),
            ),
        ]
        .into(),
        editorial: nfo(format!("Episode {number}")),
        reused,
        series_identity_key: Some(format!("series:{show}")),
        series_title: Some(show.to_owned()),
        series_year: Some(2020),
        series_external_ids: Some([("tvdb".to_owned(), show.to_owned())].into()),
        series_editorial: Some(nfo(show.to_owned())),
        series_poster: Some(picture(format!("{show}/poster.jpg"))),
        season_number: Some(1),
        episode_number: Some(number),
        ..Default::default()
    }
}

async fn stage(store: &IdentityStore, scan: &str, files: Vec<ScannedFile>) {
    stage_batch(
        store,
        scan,
        "tv",
        &InventoryBatch {
            scan_id: scan.into(),
            sequence: 0,
            files,
            errors: vec![],
            warnings: vec![],
        },
    )
    .await
    .unwrap();
}

async fn scan(store: &IdentityStore, scan: &str, files: Vec<ScannedFile>) {
    stage(store, scan, files).await;
    publish_staged_scan(store, scan, "tv", Path::new(ROOT), true)
        .await
        .unwrap();
}

async fn scan_folders(store: &IdentityStore, scan: &str, tops: &[&str], files: Vec<ScannedFile>) {
    let scope: Scope = tops.iter().map(|top| top_level_key(top.as_ref())).collect();
    stage(store, scan, files).await;
    publish_staged_folders(store, scan, "tv", Path::new(ROOT), &scope)
        .await
        .unwrap();
}

async fn texts(store: &IdentityStore, sql: &'static str) -> Vec<String> {
    query_as::<_, (String,)>(sql)
        .fetch_all(store.pool())
        .await
        .unwrap()
        .into_iter()
        .map(|(text,)| text)
        .collect()
}

async fn available_files(store: &IdentityStore) -> Vec<String> {
    texts(
        store,
        "SELECT relative_path FROM inventory_assets WHERE available=1 ORDER BY relative_path",
    )
    .await
}

async fn available_pictures(store: &IdentityStore) -> Vec<String> {
    texts(
        store,
        "SELECT relative_path FROM inventory_images WHERE available=1 ORDER BY relative_path",
    )
    .await
}

async fn sqlite() -> (tempfile::TempDir, IdentityStore) {
    let temp = tempfile::tempdir().unwrap();
    let store = IdentityStore::open(&temp.path().join("db.sqlite"))
        .await
        .unwrap();
    seed(&store).await;
    (temp, store)
}

#[tokio::test]
async fn an_unchanged_library_is_not_written_again() {
    let (_temp, store) = sqlite().await;
    let files = |text: &str, reused| {
        ["Alpha", "Beta"]
            .iter()
            .flat_map(|show| (1..=3).map(|n| episode(show, n, text, reused)))
            .collect::<Vec<_>>()
    };
    scan(&store, "first", files("hello", false)).await;
    // The first scan queues follow-up work and settles the summaries.
    scan(&store, "second", files("hello", true)).await;
    assert_eq!(available_pictures(&store).await.len(), 10);

    // From here on, any write to the catalogue fails the scan.
    let tables = texts(
        &store,
        "SELECT name FROM sqlite_master WHERE type='table' AND sql LIKE 'CREATE TABLE%' \
            AND name NOT LIKE '%fts%' AND (name LIKE 'inventory_%' \
            OR name IN ('media_work_external_ids','work_search_titles','automation_observations'))",
    )
    .await;
    assert!(tables.iter().any(|table| table == "inventory_subtitles"));
    for table in &tables {
        for event in ["INSERT", "UPDATE", "DELETE"] {
            query(sqlx::AssertSqlSafe(format!(
                "CREATE TRIGGER frozen_{table}_{event} BEFORE {event} ON {table} \
                    BEGIN SELECT RAISE(ABORT,'{event} {table}'); END"
            )))
            .execute(store.pool())
            .await
            .unwrap();
        }
    }
    query(
        "CREATE TRIGGER light_staging BEFORE INSERT ON scan_staging_files \
            WHEN length(NEW.subtitles_json)>4 BEGIN SELECT RAISE(ABORT,'subtitles staged'); END",
    )
    .execute(store.pool())
    .await
    .unwrap();
    scan(&store, "third", files("hello", true)).await;
    scan_folders(
        &store,
        "fourth",
        &["Alpha"],
        (1..=3)
            .map(|n| episode("Alpha", n, "hello", true))
            .collect(),
    )
    .await;

    // A corrected subtitle next to an unchanged video is still published.
    query("DROP TRIGGER light_staging")
        .execute(store.pool())
        .await
        .unwrap();
    query("DROP TRIGGER frozen_inventory_subtitles_UPDATE")
        .execute(store.pool())
        .await
        .unwrap();
    // SQLite fires BEFORE INSERT for an upsert too.
    query("DROP TRIGGER frozen_inventory_subtitles_INSERT")
        .execute(store.pool())
        .await
        .unwrap();
    let mut changed = files("hello", true);
    changed[0] = episode("Alpha", 1, "corrected", true);
    scan(&store, "fifth", changed).await;
    let corrected: i64 = query_scalar(
        "SELECT COUNT(*) FROM inventory_subtitles WHERE subtitles_json LIKE '%corrected%'",
    )
    .fetch_one(store.pool())
    .await
    .unwrap();
    let total: i64 = query_scalar(
        "SELECT COUNT(*) FROM inventory_subtitles WHERE subtitles_json LIKE '%WEBVTT%'",
    )
    .fetch_one(store.pool())
    .await
    .unwrap();
    assert_eq!((corrected, total), (1, 6));
}

#[tokio::test]
async fn a_scan_of_one_folder_only_judges_that_folder() {
    let (_temp, store) = sqlite().await;
    let both = ["Alpha", "Beta"]
        .iter()
        .flat_map(|show| (1..=2).map(|n| episode(show, n, "x", false)))
        .collect();
    scan(&store, "whole", both).await;
    assert_eq!(available_files(&store).await.len(), 4);

    // Alpha's second episode was deleted; Beta was not read.
    scan_folders(
        &store,
        "alpha",
        &["Alpha"],
        vec![episode("Alpha", 1, "x", true)],
    )
    .await;
    assert_eq!(
        available_files(&store).await,
        [
            "Alpha/Season 01/Alpha S01E01.mkv",
            "Beta/Season 01/Beta S01E01.mkv",
            "Beta/Season 01/Beta S01E02.mkv",
        ]
    );
    assert_eq!(
        available_pictures(&store).await,
        [
            "Alpha/Season 01/1-thumb.jpg",
            "Alpha/fanart.jpg",
            "Alpha/poster.jpg",
            "Beta/Season 01/1-thumb.jpg",
            "Beta/Season 01/2-thumb.jpg",
            "Beta/fanart.jpg",
            "Beta/poster.jpg",
        ]
    );

    // The whole folder of Beta disappears.
    scan_folders(&store, "beta", &["Beta"], vec![]).await;
    assert_eq!(
        available_files(&store).await,
        ["Alpha/Season 01/Alpha S01E01.mkv"]
    );
    assert_eq!(available_pictures(&store).await.len(), 3);
}

#[tokio::test]
async fn a_move_seen_by_a_limited_scan_keeps_the_asset_unless_the_original_is_elsewhere() {
    let id = async |store: &IdentityStore, path: &str| -> Option<String> {
        query_scalar("SELECT id FROM inventory_assets WHERE relative_path=? AND available=1")
            .bind(path)
            .fetch_optional(store.pool())
            .await
            .unwrap()
    };
    let moved = |folder: &str| {
        let mut file = episode("Alpha", 1, "x", false);
        file.relative_path = format!("{folder}/Season 01/Alpha S01E01.mkv");
        file
    };
    let before = "Alpha/Season 01/Alpha S01E01.mkv";
    let after = "Alpha (2020)/Season 01/Alpha S01E01.mkv";

    let (_temp, store) = sqlite().await;
    scan(&store, "whole", vec![episode("Alpha", 1, "x", false)]).await;
    let original = id(&store, before).await.unwrap();
    scan_folders(
        &store,
        "move",
        &["Alpha", "Alpha (2020)"],
        vec![moved("Alpha (2020)")],
    )
    .await;
    assert_eq!(id(&store, after).await.as_ref(), Some(&original));
    assert_eq!(id(&store, before).await, None);

    // A copy: the scan did not read the folder of the original, which is still there.
    let (_temp, store) = sqlite().await;
    scan(&store, "whole", vec![episode("Alpha", 1, "x", false)]).await;
    let original = id(&store, before).await.unwrap();
    scan_folders(
        &store,
        "copy",
        &["Alpha (2020)"],
        vec![moved("Alpha (2020)")],
    )
    .await;
    assert_eq!(id(&store, before).await, Some(original));
    assert!(id(&store, after).await.is_some());
}

/// Journal written by a scan that finds nothing new, on a library with real-size subtitles.
#[tokio::test]
#[ignore = "requires a temporary PostgreSQL 19 server and MEDIA_TEST_POSTGRES_URL"]
async fn postgres_journal_of_an_unchanged_scan() {
    let connection = std::env::var("MEDIA_TEST_POSTGRES_URL")
        .expect("set MEDIA_TEST_POSTGRES_URL to a disposable PostgreSQL 19 server");
    let admin = sqlx::PgPool::connect(&connection).await.unwrap();
    let schema = format!("scan_writes_{}", uuid::Uuid::new_v4().simple());
    sqlx::query(sqlx::AssertSqlSafe(format!("CREATE SCHEMA {schema}")))
        .execute(&admin)
        .await
        .unwrap();
    let mut url = url::Url::parse(&connection).unwrap();
    url.query_pairs_mut()
        .append_pair("options", &format!("-csearch_path={schema}"));
    let store = IdentityStore::open_postgres(url.as_str()).await.unwrap();
    seed(&store).await;
    // 1 000 episodes with about 60 KiB of subtitles that do not compress to nothing.
    let files = |reused: bool| {
        (0..20)
            .flat_map(|show| (1..=50).map(move |n| (show, n)))
            .map(|(show, n)| {
                let text: String = (0..3_000)
                    .map(|line: u32| {
                        let word = top_level_key(format!("{show}/{n}/{line}").as_ref());
                        format!("{word:016x}\n")
                    })
                    .collect();
                episode(&format!("Show {show:02}"), n, &text, reused)
            })
            .collect::<Vec<_>>()
    };
    let mut written = Vec::new();
    for (name, reused) in [
        ("first", false),
        ("second", true),
        ("third", true),
        ("fourth", true),
    ] {
        let start: String = sqlx::query_scalar("SELECT pg_current_wal_lsn()::text")
            .fetch_one(&admin)
            .await
            .unwrap();
        for (sequence, chunk) in files(reused).chunks(100).enumerate() {
            stage_batch(
                &store,
                name,
                "tv",
                &InventoryBatch {
                    scan_id: name.into(),
                    sequence: sequence as u64,
                    files: chunk.to_vec(),
                    errors: vec![],
                    warnings: vec![],
                },
            )
            .await
            .unwrap();
        }
        publish_staged_scan(&store, name, "tv", Path::new(ROOT), true)
            .await
            .unwrap();
        let bytes: i64 = sqlx::query_scalar(
            "SELECT pg_wal_lsn_diff(pg_current_wal_lsn(),$1::text::pg_lsn)::bigint",
        )
        .bind(start)
        .fetch_one(&admin)
        .await
        .unwrap();
        println!("{name} scan: {:.1} MB of journal", bytes as f64 / 1e6);
        written.push(bytes);
    }
    assert_eq!(available_files(&store).await.len(), 1_000);
    store.close().await;
    sqlx::query(sqlx::AssertSqlSafe(format!("DROP SCHEMA {schema} CASCADE")))
        .execute(&admin)
        .await
        .unwrap();
    // The journal belongs to the whole server: a checkpoint during a scan makes PostgreSQL log
    // whole pages. The quietest scan is the one that shows what a scan writes.
    let quietest = written[1..].iter().min().unwrap();
    assert!(
        *quietest < 8_000_000,
        "an unchanged scan of 1 000 files wrote {quietest} bytes"
    );
}
