//! Atomic publication of staged films/series and their automation snapshot.

use super::editorial::refresh_editorial_for_works;
use super::fence::{Effect, Hold, Publication, ScanAttempt};
use super::{decode, id};
use crate::database::{query, query_as, query_scalar};
use crate::identity::IdentityStore;
use crate::node::scanner::{Scope, top_level_key};
use serde_json::{Value, json};
use sqlx::Row;
use std::{
    collections::{HashMap, HashSet},
    path::Path,
};

/// Publish a staged scan without attempt fencing: tests and in-process tooling only. Scan
/// executors publish with [`publish_fenced_scan`].
pub async fn publish_staged_scan(
    store: &IdentityStore,
    scan_id: &str,
    library_id: &str,
    root: &Path,
    complete: bool,
) -> Result<(), sqlx::Error> {
    publish(store, None, scan_id, library_id, root, complete, None)
        .await
        .map(drop)
}

/// [`publish_staged_scan`] of a scan that read everything in the top-level entries of `scope`
/// and nothing else.
pub async fn publish_staged_folders(
    store: &IdentityStore,
    scan_id: &str,
    library_id: &str,
    root: &Path,
    scope: &Scope,
) -> Result<(), sqlx::Error> {
    publish(store, None, scan_id, library_id, root, true, Some(scope))
        .await
        .map(drop)
}

/// Publish the staged scan of `attempt` in ONE transaction that first re-verifies, inside it,
/// that the attempt still owns the scan (see [`super::fence`]) and records the publication.
/// Nothing is written unless the outcome is [`Publication::Published`].
///
/// With `complete`, what the scan did not find is gone; `scope` limits that conclusion to the
/// top-level entries the scan read (`None`: the whole library).
pub async fn publish_fenced_scan(
    store: &IdentityStore,
    attempt: ScanAttempt<'_>,
    root: &Path,
    complete: bool,
    scope: Option<&Scope>,
) -> Result<Publication, sqlx::Error> {
    publish(
        store,
        Some(attempt),
        attempt.scan_id,
        attempt.library_id,
        root,
        complete,
        scope,
    )
    .await
}

/// Whether a scan limited to `scope` (`None`: the whole library) read this path.
pub(super) fn covered(scope: Option<&Scope>, relative_path: &str) -> bool {
    let top = relative_path.split('/').next().unwrap_or(relative_path);
    scope.is_none_or(|scope| scope.contains(&top_level_key(top.as_ref())))
}

/// The pictures of a library as the catalogue holds them. The files of a series all report the
/// same ones, at every scan: only a real difference is written.
struct Pictures {
    known: HashMap<(String, String), Picture>,
    /// `(work, path)` of the pictures this scan found.
    found: HashSet<(String, String)>,
}

#[derive(PartialEq)]
struct Picture {
    size: i64,
    modified_ns: String,
    mime: String,
    /// `None`: artwork, whose stored priority is not compared.
    priority: Option<i64>,
    role: String,
    available: bool,
}

impl Pictures {
    async fn load(
        tx: &mut sqlx::Transaction<'_, sqlx::Any>,
        library_id: &str,
        root_snapshot: &str,
    ) -> Result<Self, sqlx::Error> {
        let rows = query(
            "SELECT work_id,relative_path,size,modified_ns,mime,priority,role,available \
                FROM inventory_images WHERE library_id=? AND root_snapshot=?",
        )
        .bind(library_id)
        .bind(root_snapshot)
        .fetch_all(&mut **tx)
        .await?;
        let known = rows
            .iter()
            .map(|row| {
                (
                    (row.get("work_id"), row.get("relative_path")),
                    Picture {
                        size: row.get("size"),
                        modified_ns: row.get("modified_ns"),
                        mime: row.get("mime"),
                        priority: Some(row.get("priority")),
                        role: row.get("role"),
                        available: row.get::<i64, _>("available") == 1,
                    },
                )
            })
            .collect();
        Ok(Self {
            known,
            found: HashSet::new(),
        })
    }

    /// `picture.priority` is only given for posters, which keep the role they already have.
    async fn found(
        &mut self,
        tx: &mut sqlx::Transaction<'_, sqlx::Any>,
        library_id: &str,
        root_snapshot: &str,
        work_id: &str,
        path: &str,
        mut picture: Picture,
    ) -> Result<(), sqlx::Error> {
        let key = (work_id.to_owned(), path.to_owned());
        self.found.insert(key.clone());
        if let Some(known) = self.known.get(&key) {
            if picture.priority.is_some() {
                picture.role.clone_from(&known.role);
            } else {
                picture.priority = known.priority;
            }
            if *known == picture {
                return Ok(());
            }
        }
        query(
            "INSERT INTO inventory_images(id,work_id,library_id,root_snapshot,relative_path,size,modified_ns,mime,priority,available,role) \
             VALUES(?,?,?,?,?,?,?,?,?,1,?) ON CONFLICT(work_id,root_snapshot,relative_path) DO UPDATE \
             SET size=excluded.size,modified_ns=excluded.modified_ns,mime=excluded.mime,priority=excluded.priority,available=1,role=excluded.role",
        )
        .bind(id())
        .bind(work_id)
        .bind(library_id)
        .bind(root_snapshot)
        .bind(path)
        .bind(picture.size)
        .bind(&picture.modified_ns)
        .bind(&picture.mime)
        .bind(picture.priority.unwrap_or(ARTWORK_PRIORITY))
        .bind(&picture.role)
        .execute(&mut **tx)
        .await?;
        self.known.insert(key, picture);
        Ok(())
    }

    /// After a complete scan: the pictures it did not find are gone.
    async fn sweep(
        self,
        tx: &mut sqlx::Transaction<'_, sqlx::Any>,
        library_id: &str,
        root_snapshot: &str,
        scope: Option<&Scope>,
    ) -> Result<(), sqlx::Error> {
        for (key, picture) in &self.known {
            if picture.available && !self.found.contains(key) && covered(scope, &key.1) {
                query("UPDATE inventory_images SET available=0 WHERE work_id=? AND root_snapshot=? AND relative_path=?")
                    .bind(&key.0)
                    .bind(root_snapshot)
                    .bind(&key.1)
                    .execute(&mut **tx)
                    .await?;
            }
        }
        query("UPDATE inventory_images SET available=0 WHERE library_id=? AND available=1 AND root_snapshot<>?")
            .bind(library_id)
            .bind(root_snapshot)
            .execute(&mut **tx)
            .await?;
        Ok(())
    }
}

const ARTWORK_PRIORITY: i64 = 100;

async fn publish(
    store: &IdentityStore,
    fence: Option<ScanAttempt<'_>>,
    scan_id: &str,
    library_id: &str,
    root: &Path,
    complete: bool,
    scope: Option<&Scope>,
) -> Result<Publication, sqlx::Error> {
    let mut conn = store.pool.acquire().await?;
    let mut tx = match fence {
        None => crate::database::begin_write(&mut conn).await?,
        Some(attempt) => {
            let (mut tx, hold) = super::fence::begin(
                &mut conn,
                attempt,
                Effect::Publish,
                store.instance_id(),
                media_contracts::protocol::unix_now(),
            )
            .await?;
            match hold {
                Hold::Held => {
                    super::fence::mark_published(&mut tx, attempt).await?;
                    tx
                }
                Hold::Published => {
                    tx.rollback().await?;
                    return Ok(Publication::AlreadyPublished);
                }
                Hold::Lost => {
                    tx.rollback().await?;
                    return Ok(Publication::Fenced);
                }
            }
        }
    };

    let configured: Option<(String, String)> = query_as(
        "SELECT l.root, l.kind FROM libraries l          JOIN media_nodes n ON n.id=l.node_id          WHERE l.id=? AND l.enabled=1 AND l.kind IN ('films', 'series')          AND n.status != 'revoked'",
    )
    .bind(library_id)
    .fetch_optional(&mut *tx)
    .await?;

    let configured_matches = configured.as_ref().is_some_and(|(c, _)| {
        let root_str = root.to_str().unwrap_or("");
        let c_clean = c.strip_prefix(r"\\?\").unwrap_or(c);
        let root_clean = root_str.strip_prefix(r"\\?\").unwrap_or(root_str);
        c == root_str
            || Path::new(c) == root
            || c_clean == root_clean
            || Path::new(c_clean) == Path::new(root_clean)
    });

    let (Some((root_snapshot, lib_kind)), true) = (configured, configured_matches) else {
        return Err(sqlx::Error::Protocol(
            "library configuration changed during scan".into(),
        ));
    };

    // The mode is fixed by the Core when the unique library job is queued; the Node cannot choose it.
    // Durable tasks carry their own refresh_mode so a background monitor poll never inherits
    // a stale manual scan_jobs.refresh_mode (such as 'new_only' or 'full').
    let task_refresh_mode: Option<String> = if let Some((task_id, _)) = scan_id.split_once(':') {
        query_scalar("SELECT refresh_mode FROM durable_tasks WHERE id=?")
            .bind(task_id)
            .fetch_optional(&mut *tx)
            .await?
    } else {
        None
    };
    let refresh_mode: String = match task_refresh_mode {
        Some(mode) if !mode.is_empty() => mode,
        _ => query_scalar("SELECT refresh_mode FROM scan_jobs WHERE library_id=?")
            .bind(library_id)
            .fetch_optional(&mut *tx)
            .await?
            .unwrap_or_else(|| "incremental".into()),
    };
    let encoded: String = query_scalar("SELECT options_json FROM libraries WHERE id=?")
        .bind(library_id)
        .fetch_one(&mut *tx)
        .await?;
    let options: crate::library_options::LibraryOptions = serde_json::from_str(&encoded)
        .map_err(|_| sqlx::Error::Protocol("invalid library options".into()))?;
    let mut affected_work_ids = std::collections::BTreeSet::new();

    // A film or episode renamed or moved inside this library keeps its asset (and so its work, corrections and
    // prepared caches). Needs a complete scan: an unreadable folder is not a vanished one.
    if complete && matches!(lib_kind.as_str(), "films" | "series") {
        let (_relocated, works) = super::relocation::apply(
            &mut tx,
            scan_id,
            library_id,
            &root_snapshot,
            lib_kind == "series",
            scope,
        )
        .await?;
        affected_work_ids.extend(works);
    }

    if complete {
        // Files the catalogue holds and this scan did not find where it looked
        let removed: Vec<(String, String, String)> = query_as(
            "SELECT a.id, a.relative_path, e.work_id 
             FROM inventory_assets a 
             JOIN inventory_sources s ON s.id=a.source_id 
             JOIN inventory_versions v ON v.id=s.version_id 
             JOIN inventory_editions e ON e.id=v.edition_id 
             WHERE a.library_id=? AND a.available=1 AND a.relative_path NOT IN (
                 SELECT relative_path FROM scan_staging_files WHERE scan_id=?
             )",
        )
        .bind(library_id)
        .bind(scan_id)
        .fetch_all(&mut *tx)
        .await?;

        for (asset, path, work) in removed {
            if !covered(scope, &path) {
                continue;
            }
            affected_work_ids.insert(work);
            query("UPDATE inventory_assets SET available=0 WHERE id=?")
                .bind(asset)
                .execute(&mut *tx)
                .await?;
        }
    }
    let mut pictures = Pictures::load(&mut tx, library_id, &root_snapshot).await?;

    // Collect works whose assets had errors in this scan
    let error_works: Vec<String> = query_scalar(
        "SELECT DISTINCT e.work_id 
         FROM inventory_assets a 
         JOIN inventory_sources s ON s.id=a.source_id 
         JOIN inventory_versions v ON v.id=s.version_id 
         JOIN inventory_editions e ON e.id=v.edition_id 
         WHERE a.library_id=? AND a.available=1 AND a.relative_path IN (
             SELECT relative_path FROM scan_staging_issues WHERE scan_id=? AND kind='error' AND relative_path != ''
         )",
    )
    .bind(library_id)
    .bind(scan_id)
    .fetch_all(&mut *tx)
    .await?;

    for w in error_works {
        affected_work_ids.insert(w);
    }

    query(
        "UPDATE inventory_assets 
         SET available=0 
         WHERE library_id=? AND available=1 AND relative_path IN (
             SELECT relative_path FROM scan_staging_issues WHERE scan_id=? AND kind='error' AND relative_path != ''
         )",
    )
    .bind(library_id)
    .bind(scan_id)
    .execute(&mut *tx)
    .await?;

    query(
        "UPDATE inventory_assets 
         SET available=1 
         WHERE library_id=? AND available=0 AND relative_path IN (
             SELECT relative_path FROM scan_staging_files WHERE scan_id=? AND reused=1
         )",
    )
    .bind(library_id)
    .bind(scan_id)
    .execute(&mut *tx)
    .await?;

    if lib_kind == "series" {
        // Deterministic series metadata and poster selection per series_identity_key:
        // 1. Metadata tuple (series_title, series_year, series_external_ids_json, series_editorial_json)
        //    is selected atomically from a single representative row (ranked_meta.rn = 1), ordered by:
        //    - Valid NFO presence (is_valid_nfo = 1 first)
        //    - Non-empty external IDs
        //    - Year presence
        //    - Non-empty title
        //    - Lexical relative_path ASC (unique per scan_id, independent of SQLite insertion order)
        // 2. Poster tuple (series_poster_path, series_poster_size, series_poster_modified_ns,
        //    series_poster_mime, series_poster_priority) is selected atomically from a single
        //    representative row (ranked_poster.rn = 1), ordered by:
        //    - series_poster_priority ASC (lower number = higher priority)
        //    - series_poster_path ASC
        //    - relative_path ASC
        let staged_series = query(
            "WITH ranked_meta AS (
                SELECT
                    series_identity_key,
                    series_title,
                    series_year,
                    series_external_ids_json,
                    series_editorial_json,
                    CASE
                        WHEN series_editorial_json IS NOT NULL
                             AND json_valid(series_editorial_json) = 1
                             AND json_extract(series_editorial_json, '$._outcome') IS NULL
                             AND series_editorial_json != '{}'
                        THEN 1
                        ELSE 0
                    END AS is_valid_nfo,
                    MAX(
                        CASE
                            WHEN (series_editorial_json IS NOT NULL
                                  AND (json_valid(series_editorial_json) = 0
                                       OR json_extract(series_editorial_json, '$._outcome') = 'invalid'))
                                 OR (series_editorial_json IS NULL AND editorial_outcome = 'invalid')
                            THEN 1
                            ELSE 0
                        END
                    ) OVER (PARTITION BY series_identity_key) AS has_invalid_nfo,
                    ROW_NUMBER() OVER (
                        PARTITION BY series_identity_key
                        ORDER BY
                            CASE
                                WHEN series_editorial_json IS NOT NULL
                                     AND json_valid(series_editorial_json) = 1
                                     AND json_extract(series_editorial_json, '$._outcome') IS NULL
                                     AND series_editorial_json != '{}'
                                THEN 0
                                ELSE 1
                            END ASC,
                            CASE
                                WHEN series_external_ids_json IS NOT NULL
                                     AND series_external_ids_json != ''
                                     AND series_external_ids_json != '{}'
                                THEN 0
                                ELSE 1
                            END ASC,
                            CASE WHEN series_year IS NOT NULL THEN 0 ELSE 1 END ASC,
                            CASE WHEN series_title IS NOT NULL AND series_title != '' THEN 0 ELSE 1 END ASC,
                            relative_path ASC
                    ) AS rn
                FROM scan_staging_files
                WHERE scan_id = ? AND series_identity_key IS NOT NULL
            ),
            ranked_poster AS (
                SELECT
                    series_identity_key,
                    series_poster_path,
                    series_poster_size,
                    series_poster_modified_ns,
                    series_poster_mime,
                    series_poster_priority,
                    ROW_NUMBER() OVER (
                        PARTITION BY series_identity_key
                        ORDER BY
                            series_poster_priority ASC,
                            series_poster_path ASC,
                            relative_path ASC
                    ) AS rn
                FROM scan_staging_files
                WHERE scan_id = ?
                  AND series_identity_key IS NOT NULL
                  AND series_poster_path IS NOT NULL
                  AND series_poster_size IS NOT NULL
                  AND series_poster_modified_ns IS NOT NULL
                  AND series_poster_mime IS NOT NULL
                  AND series_poster_priority IS NOT NULL
            )
            SELECT
                m.series_identity_key,
                m.series_title,
                m.series_year,
                m.series_external_ids_json,
                m.series_editorial_json,
                m.is_valid_nfo,
                m.has_invalid_nfo,
                p.series_poster_path,
                p.series_poster_size,
                p.series_poster_modified_ns,
                p.series_poster_mime,
                p.series_poster_priority
            FROM ranked_meta m
            LEFT JOIN ranked_poster p
                ON p.series_identity_key = m.series_identity_key AND p.rn = 1
            WHERE m.rn = 1
            ORDER BY m.series_identity_key ASC",
        )
        .bind(scan_id)
        .bind(scan_id)
        .fetch_all(&mut *tx)
        .await?;

        let mut series_work_map: HashMap<String, String> = HashMap::new();

        for s_row in staged_series {
            let series_key: String = s_row.get("series_identity_key");
            let series_scoped_key = format!("{}\n{}", root_snapshot, series_key);
            let is_valid_nfo: i64 = s_row.get("is_valid_nfo");
            let has_invalid_nfo: i64 = s_row.get("has_invalid_nfo");
            let row_title: Option<String> = s_row.get("series_title");
            let row_year: Option<i64> = s_row.get("series_year");
            let row_ext_ids: String = s_row
                .get::<Option<String>, _>("series_external_ids_json")
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| "{}".into());
            let row_editorial: Option<String> = s_row.get("series_editorial_json");

            let (s_title, s_year, s_ext_ids, s_editorial) = if is_valid_nfo == 1 {
                let mut nfo_val: Value = row_editorial
                    .as_deref()
                    .and_then(|s| serde_json::from_str(s).ok())
                    .unwrap_or_else(|| json!({}));
                let title = nfo_val
                    .get("title")
                    .and_then(Value::as_str)
                    .filter(|s| !s.trim().is_empty())
                    .map(str::to_owned)
                    .or_else(|| row_title.filter(|s| !s.trim().is_empty()))
                    .unwrap_or_else(|| series_key.clone());
                let year = nfo_val.get("year").and_then(Value::as_i64).or(row_year);
                let ext_ids = if let Some(ext_obj) = nfo_val
                    .get("external_ids")
                    .and_then(Value::as_object)
                    .filter(|o| !o.is_empty())
                {
                    json!(ext_obj).to_string()
                } else {
                    row_ext_ids
                };
                if let Some(obj) = nfo_val.as_object_mut() {
                    obj.entry("provenance").or_insert_with(|| json!("nfo"));
                    if (!obj.contains_key("external_ids")
                        || obj
                            .get("external_ids")
                            .and_then(Value::as_object)
                            .is_some_and(|o| o.is_empty()))
                        && let Ok(parsed_ids) = serde_json::from_str::<Value>(&ext_ids)
                    {
                        obj.insert("external_ids".to_string(), parsed_ids);
                    }
                }
                (title, year, ext_ids, nfo_val.to_string())
            } else {
                let title = row_title
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or_else(|| series_key.clone());
                (title, row_year, row_ext_ids, "{}".to_string())
            };
            let s_title_sort = s_title.to_lowercase();

            let existing_series = query(
                "SELECT id, title, title_sort, kind, year, external_ids_json, editorial_json FROM inventory_works WHERE library_id=? AND identity_key=?",
            )
            .bind(library_id)
            .bind(&series_scoped_key)
            .fetch_optional(&mut *tx)
            .await?;

            let series_work_id = if let Some(row) = existing_series {
                let swid: String = row.get("id");
                let prev_title: String = row.get("title");
                let prev_year: Option<i64> = row.get("year");
                let prev_ext_ids: String = row.get("external_ids_json");
                let prev_editorial: String = row.get("editorial_json");
                let prev_is_nfo = serde_json::from_str::<Value>(&prev_editorial)
                    .ok()
                    .is_some_and(|v| v.get("provenance").and_then(Value::as_str) == Some("nfo"));
                // Preserve already-validated NFO metadata if the replacement NFO in this scan is invalid,
                // and preserve provider-enriched metadata/external IDs when there is no local tvshow.nfo.
                let preserve_provider = is_valid_nfo == 0
                    && has_invalid_nfo == 0
                    && !prev_is_nfo
                    && (prev_editorial != "{}" || prev_ext_ids != "{}");
                let previous = (
                    prev_title.clone(),
                    prev_year,
                    prev_ext_ids.clone(),
                    row.get::<String, _>("title_sort"),
                    prev_editorial.clone(),
                );
                let next = if refresh_mode == "new_only"
                    || (refresh_mode == "missing_metadata" && prev_is_nfo)
                    || (is_valid_nfo == 0 && has_invalid_nfo == 1 && prev_editorial != "{}")
                {
                    previous.clone()
                } else if preserve_provider {
                    let merged_ext_ids = {
                        let mut merged =
                            serde_json::from_str::<serde_json::Map<String, Value>>(&prev_ext_ids)
                                .unwrap_or_default();
                        if let Ok(scanned) =
                            serde_json::from_str::<serde_json::Map<String, Value>>(&s_ext_ids)
                        {
                            for (k, v) in scanned {
                                merged.entry(k).or_insert(v);
                            }
                        }
                        Value::Object(merged).to_string()
                    };
                    let keep_title = if prev_editorial != "{}" && !prev_title.trim().is_empty() {
                        prev_title
                    } else {
                        s_title.clone()
                    };
                    let keep_title_sort = keep_title.to_lowercase();
                    (
                        keep_title,
                        prev_year.or(s_year),
                        merged_ext_ids,
                        keep_title_sort,
                        prev_editorial,
                    )
                } else {
                    (s_title, s_year, s_ext_ids, s_title_sort, s_editorial)
                };
                if next != previous || row.get::<String, _>("kind") != "series" {
                    let (title, year, external_ids, title_sort, editorial) = next;
                    query(
                        "UPDATE inventory_works SET title=?, year=?, external_ids_json=?, title_sort=?, editorial_json=?, kind='series' WHERE id=?",
                    )
                    .bind(title)
                    .bind(year)
                    .bind(external_ids)
                    .bind(title_sort)
                    .bind(editorial)
                    .bind(&swid)
                    .execute(&mut *tx)
                    .await?;
                }
                swid
            } else {
                let swid = id();
                query(
                    "INSERT INTO inventory_works (id, library_id, identity_key, title, year, external_ids_json, title_sort, editorial_json, kind) VALUES (?, ?, ?, ?, ?, ?, ?, ?, 'series')",
                )
                .bind(&swid)
                .bind(library_id)
                .bind(&series_scoped_key)
                .bind(&s_title)
                .bind(s_year)
                .bind(&s_ext_ids)
                .bind(&s_title_sort)
                .bind(&s_editorial)
                .execute(&mut *tx)
                .await?;
                swid
            };

            affected_work_ids.insert(series_work_id.clone());
            series_work_map.insert(series_key.clone(), series_work_id.clone());

            let poster_path: Option<String> = s_row.get("series_poster_path");
            if let Some(poster_path) = poster_path {
                let poster_size: i64 = s_row.get("series_poster_size");
                let poster_modified_ns: String = s_row.get("series_poster_modified_ns");
                let poster_mime: String = s_row.get("series_poster_mime");
                let poster_priority: i64 = s_row.get("series_poster_priority");

                if options.image_enabled("poster") {
                    pictures
                        .found(
                            &mut tx,
                            library_id,
                            &root_snapshot,
                            &series_work_id,
                            &poster_path,
                            Picture {
                                size: poster_size,
                                modified_ns: poster_modified_ns,
                                mime: poster_mime,
                                priority: Some(poster_priority),
                                role: "poster".into(),
                                available: true,
                            },
                        )
                        .await?;
                }
            }
        }

        // Seasons
        let staged_seasons = query(
            "SELECT series_identity_key, season_number
             FROM scan_staging_files
             WHERE scan_id=? AND series_identity_key IS NOT NULL AND season_number IS NOT NULL
             GROUP BY series_identity_key, season_number
             ORDER BY series_identity_key, season_number",
        )
        .bind(scan_id)
        .fetch_all(&mut *tx)
        .await?;

        let mut season_map: HashMap<(String, i64), String> = HashMap::new();

        for s_row in staged_seasons {
            let series_key: String = s_row.get("series_identity_key");
            let season_num: i64 = s_row.get("season_number");
            let Some(series_work_id) = series_work_map.get(&series_key) else {
                continue;
            };

            let existing_season =
                query("SELECT id FROM inventory_seasons WHERE series_id=? AND season_number=?")
                    .bind(series_work_id)
                    .bind(season_num)
                    .fetch_optional(&mut *tx)
                    .await?;

            let season_id = if let Some(row) = existing_season {
                row.get::<String, _>("id")
            } else {
                let sid = id();
                let season_title = if season_num == 0 {
                    "Hors-série".to_string()
                } else {
                    format!("Saison {}", season_num)
                };
                query(
                    "INSERT INTO inventory_seasons(id, series_id, season_number, title) VALUES(?, ?, ?, ?)",
                )
                .bind(&sid)
                .bind(series_work_id)
                .bind(season_num)
                .bind(season_title)
                .execute(&mut *tx)
                .await?;
                sid
            };

            season_map.insert((series_key, season_num), season_id);
        }

        // Episodes: Keyset pagination for new / modified files (reused=0)
        let mut last_new_path = String::new();
        loop {
            let chunk = query(
                "SELECT relative_path, identity_key, title, year, external_ids_json, probe_json, size, modified_ns, mime,
                        series_identity_key, season_number, episode_number
                 FROM scan_staging_files 
                 WHERE scan_id=? AND reused=0 AND relative_path > ? 
                 ORDER BY relative_path ASC 
                 LIMIT 250",
            )
            .bind(scan_id)
            .bind(&last_new_path)
            .fetch_all(&mut *tx)
            .await?;

            if chunk.is_empty() {
                break;
            }

            for row in &chunk {
                let relative_path: String = row.get("relative_path");
                let file_identity_key: String = row.get("identity_key");
                let series_identity_key: Option<String> = row.get("series_identity_key");
                let season_number: Option<i64> = row.get("season_number");
                let episode_number: Option<i64> = row.get("episode_number");

                let identity_key = if let (Some(s_key), Some(s_num), Some(e_num)) =
                    (&series_identity_key, season_number, episode_number)
                {
                    format!("{}\n{}/s{:02}e{:02}", root_snapshot, s_key, s_num, e_num)
                } else {
                    format!("{}\n{}", root_snapshot, file_identity_key)
                };

                let title: String = row.get("title");
                let year: Option<i64> = row.get("year");
                let external_ids_json: String = row.get("external_ids_json");
                let probe_json: Option<String> = row.get("probe_json");
                let probe_json = probe_json.unwrap_or_else(|| "{}".into());
                let size: i64 = row.get("size");
                let modified_ns: String = row.get("modified_ns");
                let mime: String = row.get("mime");

                let existing = query(
                    "SELECT a.id,w.id as work_id,w.identity_key,s.root_snapshot 
                     FROM inventory_assets a 
                     JOIN inventory_sources s ON s.id=a.source_id 
                     JOIN inventory_versions v ON v.id=s.version_id 
                     JOIN inventory_editions e ON e.id=v.edition_id 
                     JOIN inventory_works w ON w.id=e.work_id 
                     WHERE a.library_id=? AND a.relative_path=?",
                )
                .bind(library_id)
                .bind(&relative_path)
                .fetch_optional(&mut *tx)
                .await?;

                let previous_asset_id = existing.as_ref().map(|r| r.get::<String, _>("id"));
                let is_existing_matching = existing.as_ref().is_some_and(|r| {
                    r.get::<String, _>("identity_key") == identity_key
                        && r.get::<String, _>("root_snapshot") == root_snapshot
                });

                let (asset_id, ep_work_id) = if let Some(r) =
                    existing.as_ref().filter(|_| is_existing_matching)
                {
                    let asset_id: String = r.get("id");
                    let ep_work_id: String = r.get("work_id");
                    query(
                        "UPDATE inventory_assets SET size=?,modified_ns=?,mime=?,probe_json=?,available=1 WHERE id=?",
                    )
                    .bind(size)
                    .bind(&modified_ns)
                    .bind(&mime)
                    .bind(&probe_json)
                    .bind(&asset_id)
                    .execute(&mut *tx)
                    .await?;

                    (asset_id, ep_work_id)
                } else {
                    let work = query(
                        "SELECT id FROM inventory_works WHERE library_id=? AND identity_key=?",
                    )
                    .bind(library_id)
                    .bind(&identity_key)
                    .fetch_optional(&mut *tx)
                    .await?;

                    let ep_work_id = if let Some(row) = work {
                        row.get::<String, _>("id")
                    } else {
                        let wid = id();
                        let title_sort = title.to_lowercase();
                        query(
                            "INSERT INTO inventory_works(id,library_id,identity_key,title,year,external_ids_json,title_sort,kind) VALUES(?,?,?,?,?,?,?,'episode')",
                        )
                        .bind(&wid)
                        .bind(library_id)
                        .bind(&identity_key)
                        .bind(&title)
                        .bind(year)
                        .bind(&external_ids_json)
                        .bind(title_sort)
                        .execute(&mut *tx)
                        .await?;
                        wid
                    };

                    if let (Some(s_key), Some(s_num), Some(e_num)) =
                        (&series_identity_key, season_number, episode_number)
                        && let Some(season_id) = season_map.get(&(s_key.clone(), s_num))
                    {
                        query(
                            "INSERT INTO inventory_episodes(id, season_id, episode_number, work_id)
                             VALUES(?, ?, ?, ?)
                             ON CONFLICT(season_id, episode_number) DO UPDATE SET work_id=excluded.work_id",
                        )
                        .bind(id())
                        .bind(season_id)
                        .bind(e_num)
                        .bind(&ep_work_id)
                        .execute(&mut *tx)
                        .await?;
                    }

                    let edition_spec = crate::consolidation::derive_edition_spec(&relative_path);
                    let parsed_probe = decode(&probe_json).unwrap_or_default();
                    let version_spec =
                        crate::consolidation::derive_version_spec(&parsed_probe, &mime);
                    let version_id = ensure_edition_and_version(
                        &mut tx,
                        &ep_work_id,
                        &edition_spec,
                        &version_spec,
                        true,
                    )
                    .await?;
                    let is_new_asset = previous_asset_id.is_none();
                    let asset_id = upsert_source_and_asset(
                        &mut tx,
                        &version_id,
                        library_id,
                        &root_snapshot,
                        &relative_path,
                        size,
                        &modified_ns,
                        &mime,
                        &probe_json,
                        previous_asset_id,
                        !is_new_asset,
                    )
                    .await?;

                    (asset_id, ep_work_id)
                };

                affected_work_ids.insert(ep_work_id.clone());

                if let Ok(probe) = decode(&probe_json) {
                    sync_asset_tracks(&mut tx, &asset_id, &probe).await?;
                }
            }

            if let Some(last) = chunk.last() {
                last_new_path = last.get("relative_path");
            }
        }

        // Reconcile unchanged (`reused=1`) series files whose parsed episode identity changed
        // (e.g. after a filename parser improvement) or whose `inventory_episodes` link is missing,
        // without requiring a full re-probe.
        let mut last_reused_path = String::new();
        loop {
            let chunk = query(
                "SELECT s.relative_path, s.title, s.year, s.external_ids_json, s.mime,
                        s.series_identity_key, s.season_number, s.episode_number,
                        a.id AS existing_asset_id, w.id AS existing_work_id,
                        w.identity_key AS existing_identity_key,
                        CAST(EXISTS(
                            SELECT 1 FROM inventory_episodes ep
                            JOIN inventory_seasons sea ON sea.id = ep.season_id
                            WHERE ep.work_id = w.id
                              AND sea.season_number = s.season_number
                              AND ep.episode_number = s.episode_number
                        ) AS INTEGER) AS has_episode_link
                 FROM scan_staging_files s
                 JOIN inventory_assets a ON a.library_id = s.library_id AND a.relative_path = s.relative_path
                 JOIN inventory_sources src ON src.id = a.source_id
                 JOIN inventory_versions v ON v.id = src.version_id
                 JOIN inventory_editions e ON e.id = v.edition_id
                 JOIN inventory_works w ON w.id = e.work_id
                 WHERE s.scan_id = ? AND s.reused = 1 AND s.relative_path > ?
                   AND s.series_identity_key IS NOT NULL
                   AND s.season_number IS NOT NULL
                   AND s.episode_number IS NOT NULL
                 ORDER BY s.relative_path ASC
                 LIMIT 250",
            )
            .bind(scan_id)
            .bind(&last_reused_path)
            .fetch_all(&mut *tx)
            .await?;

            if chunk.is_empty() {
                break;
            }

            for row in &chunk {
                let relative_path: String = row.get("relative_path");
                let series_identity_key: String = row.get("series_identity_key");
                let season_number: i64 = row.get("season_number");
                let episode_number: i64 = row.get("episode_number");
                let existing_asset_id: String = row.get("existing_asset_id");
                let existing_work_id: String = row.get("existing_work_id");
                let existing_identity_key: String = row.get("existing_identity_key");
                let has_episode_link: i64 = row.get("has_episode_link");

                let expected_identity_key = format!(
                    "{}\n{}/s{:02}e{:02}",
                    root_snapshot, series_identity_key, season_number, episode_number
                );
                if existing_identity_key == expected_identity_key && has_episode_link != 0 {
                    continue;
                }

                let title: String = row.get("title");
                let year: Option<i64> = row.get("year");
                let external_ids_json: String = row.get("external_ids_json");
                let mime: String = row.get("mime");

                let target_work_id = if existing_identity_key == expected_identity_key {
                    existing_work_id.clone()
                } else {
                    let work = query(
                        "SELECT id FROM inventory_works WHERE library_id=? AND identity_key=?",
                    )
                    .bind(library_id)
                    .bind(&expected_identity_key)
                    .fetch_optional(&mut *tx)
                    .await?;
                    if let Some(work_row) = work {
                        work_row.get::<String, _>("id")
                    } else {
                        let wid = id();
                        let title_sort = title.to_lowercase();
                        query(
                            "INSERT INTO inventory_works(id,library_id,identity_key,title,year,external_ids_json,title_sort,kind) VALUES(?,?,?,?,?,?,?,'episode')",
                        )
                        .bind(&wid)
                        .bind(library_id)
                        .bind(&expected_identity_key)
                        .bind(&title)
                        .bind(year)
                        .bind(&external_ids_json)
                        .bind(title_sort)
                        .execute(&mut *tx)
                        .await?;
                        wid
                    }
                };

                if let Some(season_id) = season_map.get(&(series_identity_key, season_number)) {
                    query(
                        "INSERT INTO inventory_episodes(id, season_id, episode_number, work_id)
                         VALUES(?, ?, ?, ?)
                         ON CONFLICT(season_id, episode_number) DO UPDATE SET work_id=excluded.work_id",
                    )
                    .bind(id())
                    .bind(season_id)
                    .bind(episode_number)
                    .bind(&target_work_id)
                    .execute(&mut *tx)
                    .await?;
                }

                if existing_work_id != target_work_id {
                    let existing_probe_json: String =
                        query_scalar("SELECT probe_json FROM inventory_assets WHERE id=?")
                            .bind(&existing_asset_id)
                            .fetch_optional(&mut *tx)
                            .await?
                            .unwrap_or_else(|| "{}".into());
                    let edition_spec = crate::consolidation::derive_edition_spec(&relative_path);
                    let parsed_probe = decode(&existing_probe_json).unwrap_or_default();
                    let version_spec =
                        crate::consolidation::derive_version_spec(&parsed_probe, &mime);
                    let version_id = ensure_edition_and_version(
                        &mut tx,
                        &target_work_id,
                        &edition_spec,
                        &version_spec,
                        false,
                    )
                    .await?;
                    reattach_existing_asset(
                        &mut tx,
                        &version_id,
                        library_id,
                        &root_snapshot,
                        &existing_asset_id,
                    )
                    .await?;

                    affected_work_ids.insert(existing_work_id);
                }
                affected_work_ids.insert(target_work_id);
            }

            if let Some(last) = chunk.last() {
                last_reused_path = last.get("relative_path");
            }
        }
    } else {
        // Keyset pagination in bounded chunks (250 items at a time) for new / modified files.
        // Avoids loading all probe_json blobs into RAM simultaneously, strictly bounding RSS.
        let mut last_new_path = String::new();
        loop {
            let chunk = query(
                "SELECT relative_path, identity_key, title, year, external_ids_json, probe_json, size, modified_ns, mime 
                 FROM scan_staging_files 
                 WHERE scan_id=? AND reused=0 AND relative_path > ? 
                 ORDER BY relative_path ASC 
                 LIMIT 250",
            )
            .bind(scan_id)
            .bind(&last_new_path)
            .fetch_all(&mut *tx)
            .await?;

            if chunk.is_empty() {
                break;
            }

            for row in &chunk {
                let relative_path: String = row.get("relative_path");
                let file_identity_key: String = row.get("identity_key");
                let identity_key = format!("{}\n{}", root_snapshot, file_identity_key);
                let title: String = row.get("title");
                let year: Option<i64> = row.get("year");
                let external_ids_json: String = row.get("external_ids_json");
                let probe_json: Option<String> = row.get("probe_json");
                let probe_json = probe_json.unwrap_or_else(|| "{}".into());
                let size: i64 = row.get("size");
                let modified_ns: String = row.get("modified_ns");
                let mime: String = row.get("mime");

                let existing = query(
                    "SELECT a.id,w.id as work_id,w.identity_key,s.root_snapshot 
                     FROM inventory_assets a 
                     JOIN inventory_sources s ON s.id=a.source_id 
                     JOIN inventory_versions v ON v.id=s.version_id 
                     JOIN inventory_editions e ON e.id=v.edition_id 
                     JOIN inventory_works w ON w.id=e.work_id 
                     WHERE a.library_id=? AND a.relative_path=?",
                )
                .bind(library_id)
                .bind(&relative_path)
                .fetch_optional(&mut *tx)
                .await?;

                let previous_asset_id = existing.as_ref().map(|r| r.get::<String, _>("id"));
                let is_existing_matching = existing.as_ref().is_some_and(|r| {
                    r.get::<String, _>("identity_key") == identity_key
                        && r.get::<String, _>("root_snapshot") == root_snapshot
                });

                let (asset_id, work_id) = if let Some(r) =
                    existing.as_ref().filter(|_| is_existing_matching)
                {
                    let asset_id: String = r.get("id");
                    let work_id: String = r.get("work_id");
                    query(
                        "UPDATE inventory_assets SET size=?,modified_ns=?,mime=?,probe_json=?,available=1 WHERE id=?",
                    )
                    .bind(size)
                    .bind(&modified_ns)
                    .bind(&mime)
                    .bind(&probe_json)
                    .bind(&asset_id)
                    .execute(&mut *tx)
                    .await?;

                    (asset_id, work_id)
                } else {
                    let work = query(
                        "SELECT id FROM inventory_works WHERE library_id=? AND identity_key=?",
                    )
                    .bind(library_id)
                    .bind(&identity_key)
                    .fetch_optional(&mut *tx)
                    .await?;
                    let work_id = if let Some(row) = work {
                        row.get::<String, _>("id")
                    } else {
                        let work_id = id();
                        let title_sort = title.to_lowercase();
                        query(
                            "INSERT INTO inventory_works(id,library_id,identity_key,title,year,external_ids_json,title_sort,kind) VALUES(?,?,?,?,?,?,?,'film')",
                        )
                        .bind(&work_id)
                        .bind(library_id)
                        .bind(&identity_key)
                        .bind(&title)
                        .bind(year)
                        .bind(&external_ids_json)
                        .bind(title_sort)
                        .execute(&mut *tx)
                        .await?;
                        work_id
                    };

                    let edition_spec = crate::consolidation::derive_edition_spec(&relative_path);
                    let parsed_probe = decode(&probe_json).unwrap_or_default();
                    let version_spec =
                        crate::consolidation::derive_version_spec(&parsed_probe, &mime);
                    let version_id = ensure_edition_and_version(
                        &mut tx,
                        &work_id,
                        &edition_spec,
                        &version_spec,
                        true,
                    )
                    .await?;
                    let is_new_asset = previous_asset_id.is_none();
                    let asset_id = upsert_source_and_asset(
                        &mut tx,
                        &version_id,
                        library_id,
                        &root_snapshot,
                        &relative_path,
                        size,
                        &modified_ns,
                        &mime,
                        &probe_json,
                        previous_asset_id,
                        !is_new_asset,
                    )
                    .await?;

                    (asset_id, work_id)
                };

                affected_work_ids.insert(work_id.clone());

                if let Ok(probe) = decode(&probe_json) {
                    sync_asset_tracks(&mut tx, &asset_id, &probe).await?;
                }
            }

            if let Some(last) = chunk.last() {
                last_new_path = last.get("relative_path");
            }
        }
    }

    // Unified single-pass keyset pagination for artwork and editorial across all staged files.
    // LEFT JOIN with inventory_editorial eliminates thousands of redundant individual queries
    // on unchanged media, reducing rescan publication time by over 90%.
    let mut last_staged_path = String::new();
    loop {
        let chunk = query(
            "SELECT s.artwork_json, s.relative_path, s.poster_path, s.poster_size, s.poster_modified_ns, s.poster_mime, s.poster_priority,
                    s.title, s.year, s.external_ids_json, s.editorial_outcome, s.editorial_json, s.editorial_path, s.editorial_priority,
                    a.id as asset_id, e.work_id,
                    ed.fallback_json as curr_fallback, ed.nfo_json as curr_nfo, ed.nfo_path as curr_nfo_path, ed.nfo_priority as curr_nfo_priority
             FROM scan_staging_files s
             JOIN inventory_assets a ON a.library_id=s.library_id AND a.relative_path=s.relative_path
             JOIN inventory_sources src ON src.id=a.source_id
             JOIN inventory_versions v ON v.id=src.version_id
             JOIN inventory_editions e ON e.id=v.edition_id
             LEFT JOIN inventory_editorial ed ON ed.asset_id=a.id
             WHERE s.scan_id=? AND s.relative_path > ?
             ORDER BY s.relative_path ASC
             LIMIT 250",
        )
        .bind(scan_id)
        .bind(&last_staged_path)
        .fetch_all(&mut *tx)
        .await?;

        if chunk.is_empty() {
            break;
        }

        let parsed_artwork: Vec<(
            String,
            std::collections::BTreeMap<String, media_contracts::media::LocalImage>,
        )> = chunk
            .iter()
            .map(|row| {
                let work_id: String = row.get("work_id");
                let artwork: std::collections::BTreeMap<
                    String,
                    media_contracts::media::LocalImage,
                > = serde_json::from_str(row.get("artwork_json")).unwrap_or_default();
                (work_id, artwork)
            })
            .collect();
        let series_work_ids: Vec<&str> = parsed_artwork
            .iter()
            .filter(|(_, art)| art.keys().any(|k| k.starts_with("series/")))
            .map(|(wid, _)| wid.as_str())
            .collect();
        let series_by_work = batch_series_by_work(&mut tx, &series_work_ids).await?;

        for (idx, row) in chunk.iter().enumerate() {
            let (work_id, artwork) = &parsed_artwork[idx];
            for (role, image) in artwork {
                let (owner, role) = if let Some(role) = role.strip_prefix("series/") {
                    let Some(owner) = series_by_work.get(work_id.as_str()) else {
                        continue;
                    };
                    (owner.clone(), role.to_owned())
                } else {
                    (work_id.clone(), role.clone())
                };
                if !options.image_enabled(&role) {
                    continue;
                }
                pictures
                    .found(
                        &mut tx,
                        library_id,
                        &root_snapshot,
                        &owner,
                        &image.path,
                        Picture {
                            size: image.size_bytes as i64,
                            modified_ns: image.modified_ns.clone(),
                            mime: image.mime.clone(),
                            priority: None,
                            role,
                            available: true,
                        },
                    )
                    .await?;
            }
            let poster_path: Option<String> = row.get("poster_path");
            if let Some(poster_path) = poster_path
                && options.image_enabled("poster")
            {
                pictures
                    .found(
                        &mut tx,
                        library_id,
                        &root_snapshot,
                        work_id,
                        &poster_path,
                        Picture {
                            size: row.get("poster_size"),
                            modified_ns: row.get("poster_modified_ns"),
                            mime: row.get("poster_mime"),
                            priority: Some(row.get("poster_priority")),
                            role: "poster".into(),
                            available: true,
                        },
                    )
                    .await?;
            }

            let asset_id: String = row.get("asset_id");
            let title: String = row.get("title");
            let year: Option<i64> = row.get("year");
            let ext_ids: String = row.get("external_ids_json");
            let outcome: String = row.get("editorial_outcome");
            let nfo_json: Option<String> = row.get("editorial_json");
            let nfo_path: Option<String> = row.get("editorial_path");
            let nfo_priority: Option<i64> = row.get("editorial_priority");

            let fallback = json!({
                "title": title,
                "year": year,
                "external_ids": serde_json::from_str::<Value>(&ext_ids).unwrap_or_else(|_| json!({}))
            });
            let fallback_str = fallback.to_string();

            let curr_fallback: Option<String> = row.get("curr_fallback");
            let curr_nfo: Option<String> = row.get("curr_nfo");
            let curr_path: Option<String> = row.get("curr_nfo_path");
            let curr_priority: Option<i64> = row.get("curr_nfo_priority");

            // Technical inventory and sidecar validation always refresh. Existing editorial data
            // survives only while its asset/source identity still matches (replacement clears it above).
            if (refresh_mode == "new_only" && curr_fallback.is_some())
                || (refresh_mode == "missing_metadata" && curr_nfo.is_some())
            {
                continue;
            }
            let changed = curr_fallback.as_deref() != Some(&fallback_str)
                || curr_nfo != nfo_json
                || curr_path != nfo_path
                || curr_priority != nfo_priority;

            if changed {
                affected_work_ids.insert(work_id.clone());

                query(
                    "INSERT INTO inventory_editorial(asset_id,fallback_json) VALUES(?,?) 
                     ON CONFLICT(asset_id) DO UPDATE SET fallback_json=excluded.fallback_json",
                )
                .bind(&asset_id)
                .bind(&fallback_str)
                .execute(&mut *tx)
                .await?;

                match outcome.as_str() {
                    "missing" => {
                        query(
                            "UPDATE inventory_editorial SET nfo_json=NULL,nfo_path=NULL,nfo_priority=NULL WHERE asset_id=?",
                        )
                        .bind(&asset_id)
                        .execute(&mut *tx)
                        .await?;
                    }
                    "valid" => {
                        query(
                            "UPDATE inventory_editorial SET nfo_json=?,nfo_path=?,nfo_priority=? WHERE asset_id=?",
                        )
                        .bind(&nfo_json)
                        .bind(&nfo_path)
                        .bind(nfo_priority)
                        .bind(&asset_id)
                        .execute(&mut *tx)
                        .await?;
                    }
                    _ => {}
                }
            }
        }

        if let Some(last) = chunk.last() {
            last_staged_path = last.get("relative_path");
        }
    }

    if complete {
        pictures
            .sweep(&mut tx, library_id, &root_snapshot, scope)
            .await?;
    }

    // Every asset, edition and work of the scan is written but not committed.
    #[cfg(test)]
    super::fence::failpoint::hit(&mut tx, scan_id).await?;
    refresh_editorial_for_works(&mut tx, &affected_work_ids).await?;
    for role in ["poster", "backdrop", "logo", "thumb", "banner", "disc"] {
        if !options.image_enabled(role) {
            query("UPDATE inventory_images SET available=0 WHERE library_id=? AND role=? AND available=1")
                .bind(library_id)
                .bind(role)
                .execute(&mut *tx)
                .await?;
        }
    }

    // Publish text snapshots atomically with assets, including unchanged video files. The outer
    // joins leave out what is already published: PostgreSQL writes even a row it does not change.
    query(
        "INSERT INTO inventory_subtitles(asset_id,subtitles_json) SELECT a.id,f.subtitles_json \
            FROM scan_staging_files f \
            JOIN inventory_assets a ON a.library_id=f.library_id \
            AND a.relative_path=f.relative_path \
            LEFT JOIN inventory_subtitles t ON t.asset_id=a.id \
            WHERE f.scan_id=? AND a.available=1 AND f.subtitles_json<>? \
            AND (t.asset_id IS NULL OR t.subtitles_json<>f.subtitles_json) \
            ON CONFLICT(asset_id) DO UPDATE \
            SET subtitles_json=excluded.subtitles_json",
    )
    .bind(scan_id)
    .bind(super::scan::SUBTITLES_UNCHANGED)
    .execute(&mut *tx)
    .await?;
    query(
        "INSERT INTO inventory_audio(asset_id,audios_json) SELECT a.id,f.audios_json \
            FROM scan_staging_files f \
            JOIN inventory_assets a ON a.library_id=f.library_id \
            AND a.relative_path=f.relative_path \
            LEFT JOIN inventory_audio t ON t.asset_id=a.id \
            WHERE f.scan_id=? AND a.available=1 \
            AND (t.asset_id IS NULL OR t.audios_json<>f.audios_json) \
            ON CONFLICT(asset_id) DO UPDATE \
            SET audios_json=excluded.audios_json",
    )
    .bind(scan_id)
    .execute(&mut *tx)
    .await?;

    // Remember the partial fingerprints of the files now published, for the next scan's rename
    // detection and so a restarted Node never rereads unchanged files. Hints only.
    query("INSERT INTO inventory_asset_fingerprints(asset_id,library_id,size,modified_ns,fingerprint) SELECT a.id,a.library_id,a.size,a.modified_ns,f.fingerprint \
            FROM scan_staging_fingerprints f \
            JOIN inventory_assets a ON a.library_id=f.library_id \
            AND a.relative_path=f.relative_path \
            LEFT JOIN inventory_asset_fingerprints t ON t.asset_id=a.id AND t.library_id=a.library_id \
            AND t.size=a.size AND t.modified_ns=a.modified_ns AND t.fingerprint=f.fingerprint \
            WHERE f.scan_id=? AND a.available=1 AND t.asset_id IS NULL ON CONFLICT(asset_id) DO UPDATE \
            SET library_id=excluded.library_id,size=excluded.size,modified_ns=excluded.modified_ns,fingerprint=excluded.fingerprint")
        .bind(scan_id).execute(&mut *tx).await?;

    crate::automation::emit_snapshot(
        &mut tx,
        library_id,
        scan_id,
        media_contracts::protocol::unix_now(),
    )
    .await?;

    if matches!(refresh_mode.as_str(), "missing_metadata" | "full") {
        crate::automation::schedule_library(
            &mut tx,
            library_id,
            "metadata.missing",
            &uuid::Uuid::new_v4().to_string(),
            None,
            media_contracts::protocol::unix_now(),
        )
        .await?;
    }

    // The scheduler shows these warm-ups as a run of the library's preview sub-task. Whether a
    // run is already in flight is read before this scan queues or re-arms its own warm-ups.
    let preview_library: String =
        query_scalar::<_, String>("SELECT parent_id FROM library_folders WHERE library_id=?")
            .bind(library_id)
            .fetch_optional(&mut *tx)
            .await?
            .unwrap_or_else(|| library_id.to_owned());
    let trickplay_in_flight = crate::library_media_tasks::in_flight(
        &mut tx,
        &preview_library,
        crate::library_media_tasks::MediaTask::Trickplay,
    )
    .await?;
    let chapters_in_flight = crate::library_media_tasks::in_flight(
        &mut tx,
        &preview_library,
        crate::library_media_tasks::MediaTask::ChapterImages,
    )
    .await?;
    let previews_at = media_contracts::protocol::unix_now();
    let (previews, chapters) = crate::trickplay::queue_scanned_assets(
        &mut tx,
        library_id,
        scan_id,
        &options,
        &refresh_mode,
        previews_at,
    )
    .await?;
    if previews > 0 {
        crate::library_media_tasks::record_run(
            &mut tx,
            &preview_library,
            crate::library_media_tasks::MediaTask::Trickplay,
            previews_at,
            "scan",
            trickplay_in_flight,
        )
        .await?;
    }
    if chapters > 0 {
        crate::library_media_tasks::record_run(
            &mut tx,
            &preview_library,
            crate::library_media_tasks::MediaTask::ChapterImages,
            previews_at,
            "scan",
            chapters_in_flight,
        )
        .await?;
    }

    query("DELETE FROM scan_staging_files WHERE scan_id=?")
        .bind(scan_id)
        .execute(&mut *tx)
        .await?;

    query("DELETE FROM scan_staging_fingerprints WHERE scan_id=?")
        .bind(scan_id)
        .execute(&mut *tx)
        .await?;

    query("DELETE FROM scan_staging_issues WHERE scan_id=?")
        .bind(scan_id)
        .execute(&mut *tx)
        .await?;

    if let Some(attempt) = fence
        && !super::fence::confirm(
            &mut tx,
            attempt,
            store.instance_id(),
            media_contracts::protocol::unix_now(),
        )
        .await?
    {
        // The lease was lost while writing: nothing of this publication survives.
        tx.rollback().await?;
        return Ok(Publication::Fenced);
    }
    // Catalogue caches of every Core (this one included) are keyed by this generation. Last
    // statement: on PostgreSQL its row stays locked only until the commit below.
    super::bump_shared_generation(&mut tx).await?;
    tx.commit().await?;
    crate::task_engine::WAKE.notify_one();
    crate::system_memory::trim_memory();
    Ok(Publication::Published)
}

pub(super) async fn ensure_edition_and_version(
    tx: &mut sqlx::Transaction<'_, sqlx::Any>,
    work_id: &str,
    edition_spec: &crate::consolidation::EditionSpec,
    version_spec: &crate::consolidation::VersionSpec,
    update_existing_metadata: bool,
) -> Result<String, sqlx::Error> {
    let existing_edition_id = query_scalar::<_, String>(
        "SELECT e.id FROM inventory_editions e \
         LEFT JOIN inventory_edition_metadata em ON em.edition_id=e.id \
         WHERE e.work_id=? AND COALESCE(em.edition_key,'standard')=? LIMIT 1",
    )
    .bind(work_id)
    .bind(&edition_spec.key)
    .fetch_optional(&mut **tx)
    .await?;
    let edition_id = if let Some(edition_id) = existing_edition_id {
        if update_existing_metadata {
            query(
                "INSERT INTO inventory_edition_metadata(edition_id,edition_key,label) VALUES(?,?,?) \
                 ON CONFLICT(edition_id) DO UPDATE SET edition_key=excluded.edition_key,label=excluded.label",
            )
            .bind(&edition_id)
            .bind(&edition_spec.key)
            .bind(&edition_spec.label)
            .execute(&mut **tx)
            .await?;
        }
        edition_id
    } else {
        let edition_id = id();
        query("INSERT INTO inventory_editions VALUES(?,?)")
            .bind(&edition_id)
            .bind(work_id)
            .execute(&mut **tx)
            .await?;
        query(
            "INSERT INTO inventory_edition_metadata(edition_id,edition_key,label) VALUES(?,?,?) \
             ON CONFLICT(edition_id) DO UPDATE SET edition_key=excluded.edition_key,label=excluded.label",
        )
        .bind(&edition_id)
        .bind(&edition_spec.key)
        .bind(&edition_spec.label)
        .execute(&mut **tx)
        .await?;
        edition_id
    };

    let existing_version_id = query_scalar::<_, String>(
        "SELECT v.id FROM inventory_versions v \
         LEFT JOIN inventory_version_metadata vm ON vm.version_id=v.id \
         WHERE v.edition_id=? AND COALESCE(vm.version_key,'default')=? LIMIT 1",
    )
    .bind(&edition_id)
    .bind(&version_spec.key)
    .fetch_optional(&mut **tx)
    .await?;
    if let Some(version_id) = existing_version_id {
        if update_existing_metadata {
            query(
                "INSERT INTO inventory_version_metadata(version_id,version_key,label) VALUES(?,?,?) \
                 ON CONFLICT(version_id) DO UPDATE SET version_key=excluded.version_key,label=excluded.label",
            )
            .bind(&version_id)
            .bind(&version_spec.key)
            .bind(&version_spec.label)
            .execute(&mut **tx)
            .await?;
        }
        Ok(version_id)
    } else {
        let version_id = id();
        query("INSERT INTO inventory_versions VALUES(?,?)")
            .bind(&version_id)
            .bind(&edition_id)
            .execute(&mut **tx)
            .await?;
        query(
            "INSERT INTO inventory_version_metadata(version_id,version_key,label) VALUES(?,?,?) \
             ON CONFLICT(version_id) DO UPDATE SET version_key=excluded.version_key,label=excluded.label",
        )
        .bind(&version_id)
        .bind(&version_spec.key)
        .bind(&version_spec.label)
        .execute(&mut **tx)
        .await?;
        Ok(version_id)
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn upsert_source_and_asset(
    tx: &mut sqlx::Transaction<'_, sqlx::Any>,
    version_id: &str,
    library_id: &str,
    root_snapshot: &str,
    relative_path: &str,
    size: i64,
    modified_ns: &str,
    mime: &str,
    probe_json: &str,
    previous_asset_id: Option<String>,
    delete_editorial: bool,
) -> Result<String, sqlx::Error> {
    let source_id = id();
    let asset_id = previous_asset_id.unwrap_or_else(id);
    if delete_editorial {
        query("DELETE FROM inventory_editorial WHERE asset_id=?")
            .bind(&asset_id)
            .execute(&mut **tx)
            .await?;
    }
    query("INSERT INTO inventory_sources(id,version_id,library_id,root_snapshot) VALUES(?,?,?,?)")
        .bind(&source_id)
        .bind(version_id)
        .bind(library_id)
        .bind(root_snapshot)
        .execute(&mut **tx)
        .await?;
    query(
        "INSERT INTO inventory_assets VALUES(?,?,?,?,?,?,?,?,1) \
         ON CONFLICT(id) DO UPDATE SET source_id=excluded.source_id,size=excluded.size,\
         modified_ns=excluded.modified_ns,mime=excluded.mime,probe_json=excluded.probe_json,available=1",
    )
    .bind(&asset_id)
    .bind(source_id)
    .bind(library_id)
    .bind(relative_path)
    .bind(size)
    .bind(modified_ns)
    .bind(mime)
    .bind(probe_json)
    .execute(&mut **tx)
    .await?;
    Ok(asset_id)
}

async fn reattach_existing_asset(
    tx: &mut sqlx::Transaction<'_, sqlx::Any>,
    version_id: &str,
    library_id: &str,
    root_snapshot: &str,
    existing_asset_id: &str,
) -> Result<(), sqlx::Error> {
    let source_id = id();
    query("DELETE FROM inventory_editorial WHERE asset_id=?")
        .bind(existing_asset_id)
        .execute(&mut **tx)
        .await?;
    query("INSERT INTO inventory_sources(id,version_id,library_id,root_snapshot) VALUES(?,?,?,?)")
        .bind(&source_id)
        .bind(version_id)
        .bind(library_id)
        .bind(root_snapshot)
        .execute(&mut **tx)
        .await?;
    query("UPDATE inventory_assets SET source_id=?, available=1 WHERE id=?")
        .bind(&source_id)
        .bind(existing_asset_id)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

pub(super) async fn sync_asset_tracks(
    tx: &mut sqlx::Transaction<'_, sqlx::Any>,
    asset_id: &str,
    probe: &crate::media::Probe,
) -> Result<(), sqlx::Error> {
    let indexes: Vec<i64> = probe.streams.iter().map(|t| i64::from(t.index)).collect();
    let previous = query("SELECT id,stream_index FROM inventory_tracks WHERE asset_id=?")
        .bind(asset_id)
        .fetch_all(&mut **tx)
        .await?;
    for r in previous {
        if !indexes.contains(&r.get("stream_index")) {
            query("DELETE FROM inventory_tracks WHERE id=?")
                .bind(r.get::<String, _>("id"))
                .execute(&mut **tx)
                .await?;
        }
    }
    for track in &probe.streams {
        query(
            "INSERT INTO inventory_tracks VALUES(?,?,?,?) \
             ON CONFLICT(asset_id,stream_index) DO UPDATE SET metadata_json=excluded.metadata_json",
        )
        .bind(id())
        .bind(asset_id)
        .bind(i64::from(track.index))
        .bind(json!(track).to_string())
        .execute(&mut **tx)
        .await?;
    }
    Ok(())
}

pub(super) async fn batch_series_by_work(
    tx: &mut sqlx::Transaction<'_, sqlx::Any>,
    work_ids: &[&str],
) -> Result<HashMap<String, String>, sqlx::Error> {
    let mut out = HashMap::new();
    for chunk in work_ids.chunks(400) {
        if chunk.is_empty() {
            continue;
        }
        let mut builder = sqlx::QueryBuilder::<sqlx::Any>::new(
            "SELECT ep.work_id, s.series_id FROM inventory_episodes ep \
             JOIN inventory_seasons s ON s.id = ep.season_id \
             WHERE ep.work_id IN (",
        );
        let mut sep = builder.separated(",");
        for wid in chunk {
            sep.push_bind((*wid).to_owned());
        }
        sep.push_unseparated(")");
        let sql = crate::database::normalize_sql(builder.sql().as_str());
        let args = sqlx::Execute::take_arguments(&mut builder.build())
            .map_err(|e| sqlx::Error::Protocol(e.to_string()))?
            .unwrap_or_default();
        let rows = sqlx::query_with(sqlx::AssertSqlSafe(sql), args)
            .fetch_all(&mut **tx)
            .await?;
        for row in rows {
            out.insert(row.get("work_id"), row.get("series_id"));
        }
    }
    Ok(out)
}
