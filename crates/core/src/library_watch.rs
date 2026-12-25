//! Real-time monitoring of the libraries on this machine. Every minute or so the folders are
//! listed (names, sizes and times, no file opened) and compared with what the last successful
//! scan covered. A library is scanned only when something changed (files added, modified or
//! removed), and only in the top-level folders concerned. Libraries of remote Nodes keep the
//! periodic scan of `scheduler`.
use crate::{auth::AuthState, scans::ScanJobs};
use media_node::scanner::{Scope, Snapshot};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

const PAUSE: Duration = Duration::from_secs(60);
/// A whole scan still runs this often: a limited scan does not refresh the library totals.
const WHOLE_SCAN_SECONDS: i64 = 86_400;

#[derive(Default)]
pub(crate) struct LibraryWatch {
    active: AtomicBool,
    /// `None`: the folder could not be listed, so nothing is known about it.
    libraries: Mutex<HashMap<String, Option<Watched>>>,
}

struct Watched {
    root: PathBuf,
    /// Latest listing.
    seen: Snapshot,
    /// Files unchanged between two listings; a file still being copied keeps its former entry.
    settled: Arc<Snapshot>,
    /// What the last successful scan covered.
    scanned: Option<Arc<Snapshot>>,
    whole_scan_at: i64,
    change: Change,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Change {
    None,
    /// Files added, modified or removed in these top-level entries. A move between two folders
    /// changes both, so the scan that covers them can tell it from a removal.
    Within(Scope),
    /// Never scanned.
    Whole,
}

/// What one scan covers.
pub(crate) struct Seen {
    snapshot: Arc<Snapshot>,
    /// Top-level entries to read; `None` for the whole library.
    pub scope: Option<Scope>,
}

fn compare(scanned: Option<&Snapshot>, settled: &Snapshot) -> Change {
    let Some(scanned) = scanned else {
        return Change::Whole;
    };
    let written = settled
        .iter()
        .filter(|(file, entry)| scanned.get(file) != Some(entry));
    let removed = scanned
        .iter()
        .filter(|(file, _)| !settled.contains_key(file));
    let scope: Scope = written.chain(removed).map(|(_, entry)| entry.top).collect();
    if scope.is_empty() {
        Change::None
    } else {
        Change::Within(scope)
    }
}

impl LibraryWatch {
    fn libraries(&self) -> MutexGuard<'_, HashMap<String, Option<Watched>>> {
        self.libraries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn observe(&self, library: &str, root: &Path, seen: Snapshot) {
        let mut libraries = self.libraries();
        let previous = libraries
            .remove(library)
            .flatten()
            .filter(|watched| watched.root == root);
        let watched = match previous {
            None => Watched {
                root: root.to_owned(),
                settled: Arc::new(seen.clone()),
                seen,
                scanned: None,
                whole_scan_at: 0,
                change: Change::Whole,
            },
            Some(mut watched) if watched.seen == seen => {
                // Nothing moved since the previous listing: everything is settled.
                if *watched.settled != seen {
                    watched.settled = Arc::new(seen);
                    watched.change = compare(watched.scanned.as_deref(), &watched.settled);
                }
                watched
            }
            Some(mut watched) => {
                let mut settled = Snapshot::with_capacity(seen.len());
                for (file, entry) in &seen {
                    if watched.seen.get(file) == Some(entry) {
                        settled.insert(*file, *entry);
                    } else if let Some(former) = watched.settled.get(file) {
                        settled.insert(*file, *former);
                    }
                }
                // A file missing from one listing only may be in the middle of a replacement.
                for (file, entry) in watched.settled.iter() {
                    if !seen.contains_key(file) && watched.seen.contains_key(file) {
                        settled.insert(*file, *entry);
                    }
                }
                watched.change = compare(watched.scanned.as_deref(), &settled);
                watched.settled = Arc::new(settled);
                watched.seen = seen;
                watched
            }
        };
        libraries.insert(library.to_owned(), Some(watched));
    }

    /// Whether a monitoring scan of this library of the local Node is worth queueing. Without a
    /// running watcher (or when the folder cannot be listed) the answer is always yes.
    pub(crate) fn needs_scan(&self, library: &str, now: i64) -> bool {
        match self.libraries().get(library) {
            None => !self.active.load(Ordering::Relaxed),
            Some(None) => true,
            Some(Some(watched)) => {
                watched.change != Change::None
                    || now.saturating_sub(watched.whole_scan_at) >= WHOLE_SCAN_SECONDS
            }
        }
    }

    /// Call before a scan reads anything, and pass the result to [`Self::finish`] if it succeeds.
    pub(crate) fn begin(&self, library: &str, limited: bool) -> Option<Seen> {
        let libraries = self.libraries();
        let watched = libraries.get(library)?.as_ref()?;
        let scope = match &watched.change {
            Change::Within(scope) if limited => Some(scope.clone()),
            _ => None,
        };
        Some(Seen {
            snapshot: watched.settled.clone(),
            scope,
        })
    }

    pub(crate) fn finish(&self, library: &str, seen: Option<Seen>, now: i64) {
        let mut libraries = self.libraries();
        let (Some(seen), Some(Some(watched))) = (seen, libraries.get_mut(library)) else {
            return;
        };
        if seen.scope.is_none() {
            watched.whole_scan_at = now;
        }
        watched.change = compare(Some(&seen.snapshot), &watched.settled);
        watched.scanned = Some(seen.snapshot);
    }
}

/// Lists the local libraries in a loop until shutdown.
pub(crate) async fn run(auth: AuthState, allowed_root: PathBuf, jobs: Arc<ScanJobs>) {
    jobs.watch.active.store(true, Ordering::Relaxed);
    loop {
        let started = tokio::time::Instant::now();
        if let Err(error) = pass(&auth, &allowed_root, &jobs).await {
            eprintln!("Library monitoring pass failed ({error}); retrying");
        }
        // A slow disk is never listed more than a tenth of the time.
        tokio::time::sleep(PAUSE.max(started.elapsed() * 9)).await;
        if jobs.is_cancelled() {
            break;
        }
    }
}

async fn pass(
    auth: &AuthState,
    allowed_root: &Path,
    jobs: &Arc<ScanJobs>,
) -> Result<(), sqlx::Error> {
    // Physical folders of a library with several folders are libraries of their own.
    let libraries: Vec<(String, String, String)> = crate::database::query_as(
        "SELECT l.id,l.root,l.excluded_patterns \
            FROM libraries l \
            JOIN libraries p ON p.id=COALESCE((SELECT f.parent_id FROM library_folders f \
            WHERE f.library_id=l.id AND f.active=1),l.id) \
            WHERE l.node_id='local' AND p.enabled=1 \
            AND l.id NOT IN ('fixture-films','fixture-series') \
            AND (p.id<>l.id OR NOT EXISTS(SELECT 1 FROM library_folders f WHERE f.library_id=l.id)) \
            AND CAST(COALESCE(json_extract(p.options_json,'$.realtimeMonitoring'),'1') AS TEXT) \
            IN ('1','true') \
            ORDER BY l.id",
    )
    .fetch_all(&auth.store.pool)
    .await?;
    jobs.watch
        .libraries()
        .retain(|id, _| libraries.iter().any(|(library, _, _)| library == id));
    for (library, root, excluded) in libraries {
        let Ok(root) = crate::local_mounts::validate(Path::new(&root), allowed_root).await else {
            jobs.watch.libraries().insert(library, None);
            continue;
        };
        let excluded = crate::scans::excluded_patterns(&excluded);
        let (folder, stop) = (root.clone(), jobs.clone());
        let listing = tokio::task::spawn_blocking(move || {
            media_node::scanner::snapshot(&folder, &excluded, &stop.cancel)
        })
        .await;
        if jobs.is_cancelled() {
            return Ok(());
        }
        match listing {
            Ok(Ok(seen)) => jobs.watch.observe(&library, &root, seen),
            _ => {
                jobs.watch.libraries().insert(library, None);
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use media_node::scanner::{snapshot, top_level_key};

    fn list(root: &Path) -> Snapshot {
        snapshot(root, &[], &AtomicBool::new(false)).unwrap()
    }

    #[test]
    fn only_settled_changes_are_scanned_and_only_where_they_happened() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        for show in ["A", "B"] {
            std::fs::create_dir(root.join(show)).unwrap();
            std::fs::write(root.join(show).join("S01E01.mkv"), b"one").unwrap();
        }
        let watch = LibraryWatch::default();
        assert!(watch.needs_scan("tv", 1), "no watcher: periodic scans");
        watch.active.store(true, Ordering::Relaxed);
        assert!(!watch.needs_scan("tv", 1), "waits for the first listing");

        watch.observe("tv", root, list(root));
        assert!(watch.needs_scan("tv", 1));
        let seen = watch.begin("tv", true);
        assert!(seen.as_ref().unwrap().scope.is_none(), "first scan: whole");
        watch.finish("tv", seen, 1);
        watch.observe("tv", root, list(root));
        assert!(!watch.needs_scan("tv", 2), "nothing changed, nothing to do");
        assert!(watch.needs_scan("tv", 1 + WHOLE_SCAN_SECONDS));

        // An episode being copied waits until two listings agree.
        let added = root.join("B").join("S01E02.mkv");
        std::fs::write(&added, b"par").unwrap();
        watch.observe("tv", root, list(root));
        assert!(!watch.needs_scan("tv", 2));
        std::fs::write(&added, b"partial and then complete").unwrap();
        watch.observe("tv", root, list(root));
        assert!(!watch.needs_scan("tv", 2));
        watch.observe("tv", root, list(root));
        assert!(watch.needs_scan("tv", 2));
        // A manual scan reads everything; a monitoring one only the folder concerned.
        assert!(watch.begin("tv", false).unwrap().scope.is_none());
        let seen = watch.begin("tv", true);
        assert_eq!(
            seen.as_ref().unwrap().scope,
            Some(Scope::from([top_level_key("B".as_ref())]))
        );
        // A failed scan never calls `finish`: the change stays pending.
        assert!(watch.needs_scan("tv", 2));
        watch.finish("tv", seen, 2);
        assert!(!watch.needs_scan("tv", 2));

        // So does a removal, once confirmed by a second listing.
        std::fs::remove_file(&added).unwrap();
        watch.observe("tv", root, list(root));
        assert!(!watch.needs_scan("tv", 3));
        watch.observe("tv", root, list(root));
        assert!(watch.needs_scan("tv", 3));
        let seen = watch.begin("tv", true);
        let only_b = Some(Scope::from([top_level_key("B".as_ref())]));
        assert_eq!(seen.as_ref().unwrap().scope, only_b);
        watch.finish("tv", seen, 3);
        assert!(!watch.needs_scan("tv", 3));

        // A converted episode (the old file gone, a new one in its place) stays in its folder.
        std::fs::remove_file(root.join("B").join("S01E01.mkv")).unwrap();
        std::fs::write(root.join("B").join("S01E01.mp4"), b"converted").unwrap();
        watch.observe("tv", root, list(root));
        watch.observe("tv", root, list(root));
        let seen = watch.begin("tv", true);
        assert_eq!(seen.as_ref().unwrap().scope, only_b);
        watch.finish("tv", seen, 3);

        // A move between two folders is read in both.
        std::fs::rename(
            root.join("B").join("S01E01.mp4"),
            root.join("A").join("S01E03.mp4"),
        )
        .unwrap();
        watch.observe("tv", root, list(root));
        watch.observe("tv", root, list(root));
        let seen = watch.begin("tv", true);
        assert_eq!(seen.as_ref().unwrap().scope.as_ref().unwrap().len(), 2);
        watch.finish("tv", seen, 3);

        // Files the scan ignores never trigger anything.
        std::fs::write(root.join("A").join("S01E02.mkv.part"), b"x").unwrap();
        std::fs::create_dir(root.join("A").join("S01E01.trickplay")).unwrap();
        std::fs::write(root.join("A/S01E01.trickplay/0.jpg"), b"x").unwrap();
        watch.observe("tv", root, list(root));
        watch.observe("tv", root, list(root));
        assert!(!watch.needs_scan("tv", 4));
    }

    /// An episode dropped in a library is catalogued without any manual scan, by a scan that only
    /// reads its series and leaves the others as they were.
    async fn added_episode_is_catalogued(store: crate::identity::IdentityStore) {
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/generated/av1-opus.mkv");
        let temp = tempfile::tempdir().unwrap();
        let state = tokio::fs::canonicalize(temp.path()).await.unwrap();
        let root = state.join("tv");
        for show in ["Alpha", "Beta"] {
            std::fs::create_dir_all(root.join(show)).unwrap();
            std::fs::copy(&fixture, root.join(show).join(format!("{show} S01E01.mkv"))).unwrap();
        }
        let pool = &store.pool;
        crate::database::query(
            "INSERT INTO libraries(id,name,kind,node_id,root,enabled) VALUES('tv','TV','series','local',?,1)",
        )
        .bind(root.to_str().unwrap())
        .execute(pool)
        .await
        .unwrap();
        let auth = AuthState::new(store.clone(), "http://127.0.0.1:3000".into())
            .await
            .unwrap();
        let jobs = Arc::new(ScanJobs::default());
        jobs.watch.active.store(true, Ordering::Relaxed);
        let now = media_contracts::protocol::unix_now();
        let polls = |status: &'static str| async move {
            crate::database::query_scalar::<_, i64>(
                "SELECT COUNT(*) FROM durable_tasks WHERE owner='library-monitor' AND status=?",
            )
            .bind(status)
            .fetch_one(pool)
            .await
            .unwrap()
        };
        // One scheduler tick, then the end of the scan it queued (if any).
        let tick = |at: i64| {
            let (auth, root, jobs) = (&auth, &root, &jobs);
            async move {
                crate::scheduler::run_due(auth, root, jobs, at)
                    .await
                    .unwrap();
                crate::scheduler::dispatch_once(auth, root, jobs, at)
                    .await
                    .unwrap();
                for _ in 0..400 {
                    if polls("running").await + polls("queued").await == 0 {
                        return;
                    }
                    tokio::time::sleep(Duration::from_millis(25)).await;
                }
                panic!("monitoring scan did not finish");
            }
        };
        let available = || async {
            crate::database::query_as::<_, (String,)>(
                "SELECT relative_path FROM inventory_assets WHERE available=1 ORDER BY relative_path",
            )
            .fetch_all(pool)
            .await
            .unwrap()
            .into_iter()
            .map(|(path,)| path)
            .collect::<Vec<_>>()
        };

        pass(&auth, &root, &jobs).await.unwrap();
        tick(now).await;
        assert_eq!(
            available().await,
            ["Alpha/Alpha S01E01.mkv", "Beta/Beta S01E01.mkv"]
        );
        pass(&auth, &root, &jobs).await.unwrap();
        tick(now + 100).await;
        assert_eq!(polls("completed").await, 1, "nothing changed: no new scan");

        std::fs::copy(&fixture, root.join("Beta/Beta S01E02.mkv")).unwrap();
        pass(&auth, &root, &jobs).await.unwrap();
        pass(&auth, &root, &jobs).await.unwrap();
        assert!(jobs.watch.begin("tv", true).unwrap().scope.is_some());
        tick(now + 200).await;
        assert_eq!(polls("completed").await, 2);
        assert_eq!(
            available().await,
            [
                "Alpha/Alpha S01E01.mkv",
                "Beta/Beta S01E01.mkv",
                "Beta/Beta S01E02.mkv"
            ]
        );
        // The totals still describe the whole library.
        let (discovered,): (i64,) =
            crate::database::query_as("SELECT discovered FROM scan_jobs WHERE library_id='tv'")
                .fetch_one(pool)
                .await
                .unwrap();
        assert_eq!(discovered, 2);

        std::fs::remove_file(root.join("Alpha/Alpha S01E01.mkv")).unwrap();
        pass(&auth, &root, &jobs).await.unwrap();
        pass(&auth, &root, &jobs).await.unwrap();
        assert!(jobs.watch.begin("tv", true).unwrap().scope.is_some());
        tick(now + 300).await;
        assert_eq!(
            available().await,
            ["Beta/Beta S01E01.mkv", "Beta/Beta S01E02.mkv"]
        );
        jobs.shutdown().await;
        store.close().await;
    }

    #[tokio::test]
    async fn an_added_episode_is_catalogued_by_a_limited_scan() {
        let temp = tempfile::tempdir().unwrap();
        let store = crate::identity::IdentityStore::open(&temp.path().join("db.sqlite"))
            .await
            .unwrap();
        added_episode_is_catalogued(store).await;
    }

    #[tokio::test]
    #[ignore = "requires a temporary PostgreSQL 19 server and MEDIA_TEST_POSTGRES_URL"]
    async fn postgres_an_added_episode_is_catalogued_by_a_limited_scan() {
        let connection = std::env::var("MEDIA_TEST_POSTGRES_URL")
            .expect("set MEDIA_TEST_POSTGRES_URL to a disposable PostgreSQL 19 server");
        let pool = sqlx::PgPool::connect(&connection).await.unwrap();
        let schema = format!("library_watch_{}", uuid::Uuid::new_v4().simple());
        sqlx::query(sqlx::AssertSqlSafe(format!("CREATE SCHEMA {schema}")))
            .execute(&pool)
            .await
            .unwrap();
        let mut url = url::Url::parse(&connection).unwrap();
        url.query_pairs_mut()
            .append_pair("options", &format!("-csearch_path={schema}"));
        let store = crate::identity::IdentityStore::open_postgres(url.as_str())
            .await
            .unwrap();
        added_episode_is_catalogued(store).await;
        sqlx::query(sqlx::AssertSqlSafe(format!("DROP SCHEMA {schema} CASCADE")))
            .execute(&pool)
            .await
            .unwrap();
    }
}
