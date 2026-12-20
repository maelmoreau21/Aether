//! Durable Core-owned queue. Execution uses the existing confined Media Node scan protocol.
use crate::{
    auth::AuthState,
    database::{begin_write_serialized, query, query_as, query_scalar},
    identity::{IdentityStore, Role},
};
use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Path, Query, State},
    http::{HeaderMap, StatusCode},
    routing::{get as route_get, post},
};
use serde::{Deserialize, Serialize};

/// Serialize control changes with the final authorization/publication of scan effects inside
/// this process only. Exclusion between Cores never depends on it: every scan effect re-verifies
/// its attempt and lease inside its own transaction, under a per-library advisory lock on
/// PostgreSQL (`inventory::fence`).
pub static EFFECT_GATE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
pub static WAKE: tokio::sync::Notify = tokio::sync::Notify::const_new();

// PostgreSQL admission must serialize across Core processes. The local mutex only
// protects one process; this transaction lock covers node, library and provider
// capacity checks together until their leases are committed.
pub(crate) const TASK_ADMISSION_LOCK: i64 = 0x4d45444941544153;

/// Library pipeline after a scan: identify every work, then fetch its images, then build the
/// previews, then detect intros and credits. Each phase owns a band of queue priorities below
/// scans (100 scheduled/monitor, 200 manual), so a scan or real-time monitor poll is never
/// starved by background work and the claim order follows the pipeline. Provider preference
/// keeps its order inside a band.
pub mod pipeline {
    pub const MONITOR_SCAN: i64 = 100;
    pub const IDENTIFY: (i64, i64) = (80, 99);
    pub const IMAGES: (i64, i64) = (60, 79);
    pub const TRICKPLAY: i64 = 55;
    pub const CHAPTER_IMAGES: i64 = 48;
    pub const INTROS: (i64, i64) = (21, 45);

    /// Maps a provider priority (0..=1000, 1000 = preferred) into `band`.
    pub fn band(priority: i64, (low, high): (i64, i64)) -> i64 {
        high - (1000 - priority.clamp(0, 1000)).min(high - low)
    }

    /// Queue priority of an automation task from its operation and provider priority.
    pub fn automation(operation: &str, priority: i64) -> i64 {
        if operation.starts_with("intro.") {
            band(priority, INTROS)
        } else if operation == "metadata.images" {
            band(priority, IMAGES)
        } else {
            band(priority, IDENTIFY)
        }
    }

    /// Identification tasks of the library `{library}` that are running or ready now (a task
    /// paused by an administrator, or waiting for a later retry, does not hold the next phase).
    pub fn identify_pending(library: &str, now: &str) -> String {
        format!(
            "EXISTS(SELECT 1 FROM durable_tasks u JOIN automation_task_links k ON k.task_id=u.id \
             WHERE u.library_id={library} AND u.category='analyze' \
             AND k.operation NOT LIKE 'intro.%' AND k.operation<>'metadata.images' \
             AND (u.status='running' OR (u.status='queued' AND u.available_at<={now})))"
        )
    }

    /// Image work of `{library}` running or ready now: provider image tasks and the image
    /// pass of the library (or of the library its folder belongs to).
    pub fn images_pending(library: &str, now: &str) -> String {
        format!(
            "(EXISTS(SELECT 1 FROM durable_tasks u JOIN automation_task_links k ON k.task_id=u.id \
             WHERE u.library_id={library} AND u.category='analyze' AND k.operation='metadata.images' \
             AND (u.status='running' OR (u.status='queued' AND u.available_at<={now}))) \
             OR EXISTS(SELECT 1 FROM artwork_collection_jobs a WHERE a.status IN ('queued','running') \
             AND (a.library_id={library} OR a.library_id IN (SELECT f.parent_id FROM library_folders f \
             WHERE f.library_id={library} AND f.active=1))))"
        )
    }

    /// Previews of `{library}` running or ready now.
    pub fn trickplay_pending(library: &str, now: &str) -> String {
        format!(
            "EXISTS(SELECT 1 FROM durable_tasks u WHERE u.library_id={library} \
             AND u.category='trickplay' AND (u.status='running' \
             OR (u.status='queued' AND u.available_at<={now})))"
        )
    }

    /// Claim condition for the candidate `j`: intro/marker analysis waits for the earlier phases
    /// of its library, whereas Trickplay and chapter images run independently of online metadata
    /// identification and artwork passes. Two `?` placeholders are bound to `now`.
    pub fn claim_gate() -> String {
        let intro = "(j.category='analyze' AND (j.component IN ('fingerprint','credits') \
            OR j.id IN (SELECT task_id FROM automation_task_links WHERE operation LIKE 'intro.%')))";
        format!(
            "(j.category<>'analyze' OR NOT {intro} OR ({intro} AND NOT {id} \
             AND NOT {img} AND NOT {trick}))",
            id = identify_pending("j.library_id", "?1"),
            img = images_pending("j.library_id", "?1"),
            trick = trickplay_pending("j.library_id", "?1"),
        )
        .replace("?1", "?")
    }
}

/// Moves queued work written before the pipeline bands into them (idempotent).
pub async fn normalize_pipeline_priorities(store: &IdentityStore) -> Result<(), sqlx::Error> {
    let (identify_low, identify_high) = pipeline::IDENTIFY;
    let (images_low, images_high) = pipeline::IMAGES;
    let (intros_low, intros_high) = pipeline::INTROS;
    let linked = "status IN ('queued','paused') AND category='analyze' AND id IN \
        (SELECT task_id FROM automation_task_links WHERE operation";
    for (operation, low, high) in [
        (
            " NOT LIKE 'intro.%' AND operation<>'metadata.images')",
            identify_low,
            identify_high,
        ),
        ("='metadata.images')", images_low, images_high),
        (" LIKE 'intro.%')", intros_low, intros_high),
    ] {
        query(sqlx::AssertSqlSafe(format!(
            "UPDATE durable_tasks SET priority=? WHERE {linked}{operation} \
             AND (priority<? OR priority>?)"
        )))
        .bind(high)
        .bind(low)
        .bind(high)
        .execute(store.pool())
        .await?;
    }
    query(
        "UPDATE durable_tasks SET priority=? WHERE category='trickplay' \
         AND COALESCE(component,'')='' AND status IN ('queued','paused') AND priority<>?",
    )
    .bind(pipeline::TRICKPLAY)
    .bind(pipeline::TRICKPLAY)
    .execute(store.pool())
    .await?;
    query(
        "UPDATE durable_tasks SET priority=? WHERE category='trickplay' \
         AND component='chapters' AND status IN ('queued','paused') AND priority<>?",
    )
    .bind(pipeline::CHAPTER_IMAGES)
    .bind(pipeline::CHAPTER_IMAGES)
    .execute(store.pool())
    .await?;
    query(
        "UPDATE durable_tasks SET priority=? WHERE category='scan' \
         AND owner='library-monitor' AND status IN ('queued','paused') AND priority<?",
    )
    .bind(pipeline::MONITOR_SCAN)
    .bind(pipeline::MONITOR_SCAN)
    .execute(store.pool())
    .await?;
    Ok(())
}

#[derive(Clone, Debug, Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct Job {
    pub id: String,
    pub library_id: String,
    pub owner: String,
    pub node_id: String,
    pub category: String,
    pub target_id: String,
    pub component: String,
    pub width: i64,
    pub result_json: String,
    pub refresh_mode: String,
    pub status: String,
    pub priority: i64,
    pub attempt: i64,
    pub failure_count: i64,
    pub max_attempts: i64,
    pub progress: i64,
    pub processed_items: i64,
    pub created_at: i64,
    pub updated_at: i64,
    pub started_at: Option<i64>,
    pub finished_at: Option<i64>,
    pub lease_until: Option<i64>,
    pub error: String,
}

#[derive(Debug, thiserror::Error)]
pub enum EngineError {
    #[error("invalid task input")]
    Invalid,
    #[error("library unavailable")]
    Unavailable,
    #[error("queue capacity reached")]
    Capacity,
    #[error("idempotency key already used for different input")]
    Conflict,
    #[error("task database operation failed")]
    Database(#[from] sqlx::Error),
}

/// Durable admission; a key identifies one request for its entire lifetime.
pub async fn enqueue(
    store: &IdentityStore,
    library_id: &str,
    owner: &str,
    key: &str,
    priority: i64,
    now: i64,
) -> Result<Job, EngineError> {
    enqueue_mode(store, library_id, owner, key, priority, now, "incremental").await
}

pub async fn enqueue_mode(
    store: &IdentityStore,
    library_id: &str,
    owner: &str,
    key: &str,
    priority: i64,
    now: i64,
    mode: &str,
) -> Result<Job, EngineError> {
    enqueue_spec(
        store,
        library_id,
        owner,
        key,
        priority,
        now,
        TaskSpec {
            category: "scan",
            target: "",
            component: "",
            width: 640,
            mode,
        },
    )
    .await
}

#[allow(clippy::too_many_arguments)]
pub async fn enqueue_task(
    store: &IdentityStore,
    library_id: &str,
    owner: &str,
    key: &str,
    priority: i64,
    now: i64,
    category: &str,
    target: &str,
    component: &str,
    width: i64,
) -> Result<Job, EngineError> {
    enqueue_spec(
        store,
        library_id,
        owner,
        key,
        priority,
        now,
        TaskSpec {
            category,
            target,
            component,
            width,
            mode: "incremental",
        },
    )
    .await
}
struct TaskSpec<'a> {
    category: &'a str,
    target: &'a str,
    component: &'a str,
    width: i64,
    mode: &'a str,
}
async fn enqueue_spec(
    store: &IdentityStore,
    library_id: &str,
    owner: &str,
    key: &str,
    priority: i64,
    now: i64,
    spec: TaskSpec<'_>,
) -> Result<Job, EngineError> {
    let TaskSpec {
        category,
        target,
        component,
        width,
        mode,
    } = spec;
    if !(0..=1000).contains(&priority)
        || !matches!(
            category,
            "scan" | "analyze" | "prepare" | "image" | "trickplay"
        )
        || if category == "trickplay" {
            !(160..=1920).contains(&width)
        } else {
            !matches!(width, 160 | 240 | 320 | 640 | 1280)
        }
        || target.len() > 128
        || component.len() > 64
        || (category == "scan" && (!target.is_empty() || !component.is_empty() || width != 640))
        || (category != "scan" && (target.is_empty() || mode != "incremental"))
        || (category == "analyze" && !matches!(component, "" | "fingerprint" | "credits"))
        || (matches!(category, "image" | "trickplay") && !component.is_empty())
        || (!matches!(category, "image" | "trickplay") && width != 640)
        || (category == "prepare" && !valid_component(component))
        || !matches!(
            mode,
            "incremental" | "new_only" | "missing_metadata" | "full"
        )
        || key.is_empty()
        || key.len() > 128
        || !key
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"-_:.".contains(&c))
        || owner.is_empty()
        || owner.len() > 128
    {
        return Err(EngineError::Invalid);
    }
    // Queue behind the sole writer before taking a pooled connection. This leaves
    // connections available to authentication, navigation and playback in WAL mode.
    let _writer = store.task_writes.lock().await;
    let mut conn = store.pool().acquire().await?;
    let mut tx = begin_write_serialized(&mut conn, TASK_ADMISSION_LOCK).await?;
    let existing: Option<Job> =
        query_as("SELECT id,COALESCE(library_id,'') AS library_id,owner,COALESCE(node_id,'') AS \
                node_id,category,target_id,component,width,result_json,refresh_mode,status,priority,attempt,failure_count,max_attempts,progress,processed_items,created_at,updated_at,started_at,finished_at,lease_until,error \
                FROM durable_tasks \
                WHERE owner=? AND idempotency_key=?")
            .bind(owner)
            .bind(key)
            .fetch_optional(&mut *tx)
            .await?;
    if let Some(job) = existing {
        if job.library_id != library_id
            || job.priority != priority
            || job.refresh_mode != mode
            || job.category != category
            || job.target_id != target
            || job.component != component
            || job.width != width
        {
            return Err(EngineError::Conflict);
        }
        crate::database::commit(tx).await?;
        return Ok(job);
    }
    let node_target: Option<(String,i64)>=query_as("SELECT l.node_id,CAST(CASE WHEN (n.id='local' OR n.status='connected') \
            AND NOT EXISTS(SELECT 1 FROM durable_tasks busy WHERE busy.node_id=l.node_id \
            AND busy.lease_until IS NOT NULL AND (busy.category<>'system' \
            OR busy.target_id IN ('optimize-database','backup'))) THEN 1 ELSE 0 END AS BIGINT) \
            FROM libraries l \
            JOIN media_nodes n ON n.id=l.node_id \
            WHERE l.id=? AND ((l.enabled=1 AND NOT EXISTS(SELECT 1 FROM library_folders own \
            WHERE own.library_id=l.id)) OR EXISTS(SELECT 1 FROM library_folders f \
            JOIN libraries parent ON parent.id=f.parent_id WHERE f.library_id=l.id AND f.active=1 \
            AND parent.enabled=1)) AND l.kind IN ('films','series','music') AND n.status!='revoked' \
            AND l.id NOT IN ('fixture-films','fixture-series')").bind(library_id).fetch_optional(&mut *tx).await?;
    let (node, can_wake) = node_target.ok_or(EngineError::Unavailable)?;
    if category != "scan" {
        let sql = if category == "image" {
            "SELECT COUNT(*) FROM inventory_images i JOIN libraries l ON l.id=i.library_id WHERE i.id=? AND i.library_id=? AND i.available=1 AND i.root_snapshot=l.root"
        } else {
            "SELECT COUNT(*) FROM inventory_assets a JOIN inventory_sources s ON s.id=a.source_id JOIN libraries l ON l.id=a.library_id WHERE a.id=? AND a.library_id=? AND a.available=1 AND s.root_snapshot=l.root"
        };
        let exists: i64 = query_scalar(sql)
            .bind(target)
            .bind(library_id)
            .fetch_one(&mut *tx)
            .await?;
        if exists != 1 {
            return Err(EngineError::Unavailable);
        }
        if category == "prepare" && component != "video" {
            let (kind, index) = component.split_once('-').ok_or(EngineError::Invalid)?;
            let index = index.parse::<i64>().map_err(|_| EngineError::Invalid)?;
            let track: Option<String> = query_scalar(
                "SELECT metadata_json FROM inventory_tracks WHERE asset_id=? AND stream_index=?",
            )
            .bind(target)
            .bind(index)
            .fetch_optional(&mut *tx)
            .await?;
            let track = track
                .and_then(|raw| serde_json::from_str::<serde_json::Value>(&raw).ok())
                .ok_or(EngineError::Unavailable)?;
            if track["codec_type"].as_str()
                != Some(if kind == "audio" { "audio" } else { "subtitle" })
            {
                return Err(EngineError::Invalid);
            }
        }
    }
    // Bounds durable pending work as well as worker memory; history is not silently deleted.
    let pending: i64 = query_scalar(
        "SELECT COUNT(*) FROM durable_tasks WHERE status IN ('queued','running','paused')",
    )
    .fetch_one(&mut *tx)
    .await?;
    if pending >= 100_000 {
        return Err(EngineError::Capacity);
    }
    let id = uuid::Uuid::new_v4().to_string();
    query(
        "INSERT INTO durable_tasks(id,library_id,owner,idempotency_key,node_id,priority,\
            created_at,updated_at,available_at,refresh_mode,category,target_id,component,width) \
            VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
    )
    .bind(&id)
    .bind(library_id)
    .bind(owner)
    .bind(key)
    .bind(node)
    .bind(priority)
    .bind(now)
    .bind(now)
    .bind(now)
    .bind(mode)
    .bind(category)
    .bind(target)
    .bind(component)
    .bind(width)
    .execute(&mut *tx)
    .await?;
    let job = query_as("SELECT id,COALESCE(library_id,'') AS library_id,owner,COALESCE(node_id,'') AS \
            node_id,category,target_id,component,width,result_json,refresh_mode,status,priority,attempt,failure_count,max_attempts,progress,processed_items,created_at,updated_at,started_at,finished_at,lease_until,error \
            FROM durable_tasks \
            WHERE id=?")
        .bind(id)
        .fetch_one(&mut *tx)
        .await?;
    crate::database::commit(tx).await?;
    // Busy/offline Nodes cannot accept this job yet; completion/heartbeat ticks
    // will retry without a dispatch pass for every queued submission.
    if can_wake != 0 {
        WAKE.notify_one();
    }
    Ok(job)
}

fn valid_component(raw: &str) -> bool {
    raw == "video"
        || raw.split_once('-').is_some_and(|(kind, index)| {
            matches!(kind, "audio" | "subtitle")
                && !index.is_empty()
                && index.bytes().all(|c| c.is_ascii_digit())
                && index.parse::<u32>().is_ok()
        })
}

/// Persist a bounded result only while the exact worker still owns the live lease.
pub async fn record_result(
    store: &IdentityStore,
    id: &str,
    attempt: i64,
    node: &str,
    now: i64,
    result: &serde_json::Value,
) -> Result<bool, sqlx::Error> {
    let encoded =
        serde_json::to_string(result).map_err(|e| sqlx::Error::Protocol(e.to_string()))?;
    if encoded.len() > 64 * 1024 {
        return Ok(false);
    }
    let _writer = store.task_writes.lock().await;
    Ok(query("UPDATE durable_tasks SET result_json=?,processed_items=1,updated_at=? WHERE id=? AND attempt=? AND node_id=? AND status='running' AND lease_until>?").bind(encoded).bind(now).bind(id).bind(attempt).bind(node).bind(now).execute(store.pool()).await?.rows_affected()==1)
}

pub async fn get(store: &IdentityStore, id: &str) -> Result<Option<Job>, sqlx::Error> {
    query_as("SELECT id,COALESCE(library_id,'') AS library_id,owner,COALESCE(node_id,'') AS \
            node_id,category,target_id,component,width,result_json,refresh_mode,status,priority,attempt,failure_count,max_attempts,progress,processed_items,created_at,updated_at,started_at,finished_at,lease_until,error \
            FROM durable_tasks \
            WHERE id=?")
        .bind(id)
        .fetch_optional(store.pool())
        .await
}
pub async fn leased(store: &IdentityStore, limit: i64) -> Result<Vec<Job>, sqlx::Error> {
    query_as("SELECT id,COALESCE(library_id,'') AS library_id,owner,COALESCE(node_id,'') AS \
            node_id,category,target_id,component,width,'{}' AS \
            result_json,refresh_mode,status,priority,attempt,failure_count,max_attempts,progress,processed_items,created_at,updated_at,started_at,finished_at,lease_until,error \
            FROM durable_tasks \
            WHERE lease_until IS NOT NULL \
            ORDER BY id \
            LIMIT ?")
        .bind(limit.clamp(1, 1000))
        .fetch_all(store.pool())
        .await
}

/// Local leases (`node_id='local'`) currently held by another Core sharing the database, as
/// `(id, attempt)`. Their executors run in that process: this Core must neither renew, finish
/// nor cancel them. Leases without an owner (taken before schema v6) are not listed.
pub(crate) async fn foreign_local_leases(
    store: &IdentityStore,
) -> Result<std::collections::HashSet<(String, i64)>, sqlx::Error> {
    Ok(query_as::<sqlx::Any, (String, i64)>(
        "SELECT id,attempt FROM durable_tasks WHERE node_id='local' AND lease_until IS NOT NULL \
            AND lease_owner IS NOT NULL AND lease_owner<>?",
    )
    .bind(store.instance_id())
    .fetch_all(store.pool())
    .await?
    .into_iter()
    .collect())
}

/// Serialized admission prevents overbooking even under concurrent claimers.
pub async fn claim(
    store: &IdentityStore,
    node_id: &str,
    now: i64,
    lease_seconds: i64,
    node_limit: i64,
) -> Result<Option<Job>, sqlx::Error> {
    if !(1..=100).contains(&node_limit) || !(1..=3600).contains(&lease_seconds) {
        return Ok(None);
    }
    // Queue behind the sole writer before taking a pooled connection. This leaves
    // connections available to authentication, navigation and playback in WAL mode.
    let _writer = store.task_writes.lock().await;
    let mut conn = store.pool().acquire().await?;
    let mut tx = begin_write_serialized(&mut conn, TASK_ADMISSION_LOCK).await?;
    let job = claim_in_transaction(
        &mut tx,
        node_id,
        store.instance_id(),
        now,
        lease_seconds,
        node_limit,
    )
    .await?;
    crate::database::commit(tx).await?;
    Ok(job)
}

const LIBRARY_CONCURRENCY_FILTER: &str = "(NOT EXISTS(SELECT 1 FROM durable_tasks active WHERE active.library_id=j.library_id AND active.lease_until IS NOT NULL) \
    OR (j.category='trickplay' \
    AND NOT EXISTS(SELECT 1 FROM durable_tasks active WHERE active.library_id=j.library_id AND active.lease_until IS NOT NULL AND active.category<>'trickplay') \
    AND (SELECT COUNT(*) FROM durable_tasks active WHERE active.library_id=j.library_id AND active.lease_until IS NOT NULL)<2) \
    OR (j.category='analyze' \
    AND EXISTS(SELECT 1 FROM automation_task_links jl WHERE jl.task_id=j.id AND jl.operation NOT LIKE 'intro.%' AND jl.operation<>'metadata.images') \
    AND NOT EXISTS(SELECT 1 FROM durable_tasks active WHERE active.library_id=j.library_id AND active.lease_until IS NOT NULL AND NOT (active.category='analyze' AND EXISTS(SELECT 1 FROM automation_task_links al WHERE al.task_id=active.id AND al.operation NOT LIKE 'intro.%' AND al.operation<>'metadata.images'))) \
    AND (SELECT COUNT(*) FROM durable_tasks active WHERE active.library_id=j.library_id AND active.lease_until IS NOT NULL)<3))";

const NODE_CONCURRENCY_FILTER: &str = "(NOT EXISTS(SELECT 1 FROM durable_tasks busy WHERE busy.node_id=j.node_id AND busy.lease_until IS NOT NULL AND (busy.category<>'system' OR busy.target_id IN ('optimize-database','backup'))) \
    OR (j.category='trickplay' \
    AND NOT EXISTS(SELECT 1 FROM durable_tasks busy WHERE busy.node_id=j.node_id AND busy.lease_until IS NOT NULL AND busy.category<>'trickplay' AND (busy.category<>'system' OR busy.target_id IN ('optimize-database','backup'))) \
    AND (SELECT COUNT(*) FROM durable_tasks busy WHERE busy.node_id=j.node_id AND busy.lease_until IS NOT NULL AND (busy.category<>'system' OR busy.target_id IN ('optimize-database','backup')))<2 \
    AND NOT EXISTS(SELECT 1 FROM durable_tasks higher \
        JOIN libraries hl ON hl.id=higher.library_id \
        WHERE higher.node_id=j.node_id AND higher.status='queued' AND higher.lease_until IS NULL \
        AND higher.available_at<=? AND higher.failure_count<higher.max_attempts \
        AND higher.category<>'trickplay' AND higher.priority>j.priority \
        AND hl.node_id=higher.node_id AND ((hl.enabled=1 AND NOT EXISTS(SELECT 1 FROM library_folders hown WHERE hown.library_id=hl.id)) \
            OR EXISTS(SELECT 1 FROM library_folders hf JOIN libraries hparent ON hparent.id=hf.parent_id WHERE hf.library_id=hl.id AND hf.active=1 AND hparent.enabled=1)) \
        AND NOT EXISTS(SELECT 1 FROM automation_dependencies hd JOIN durable_tasks hp ON hp.id=hd.prerequisite_id WHERE hd.task_id=higher.id AND hp.status!='completed') \
        AND NOT EXISTS(SELECT 1 FROM scan_jobs hs WHERE hs.library_id=higher.library_id AND hs.status IN ('queued','running')) \
        AND NOT EXISTS(SELECT 1 FROM automation_task_links hal JOIN automation_provider_limits hpl ON hpl.provider=hal.provider WHERE hal.task_id=higher.id AND hpl.next_allowed_at>?))) \
    OR (j.category='analyze' \
    AND EXISTS(SELECT 1 FROM automation_task_links jl WHERE jl.task_id=j.id AND jl.operation NOT LIKE 'intro.%' AND jl.operation<>'metadata.images' \
        AND NOT EXISTS(SELECT 1 FROM durable_tasks same_ext JOIN automation_task_links sel ON sel.task_id=same_ext.id WHERE same_ext.lease_until IS NOT NULL AND sel.extension_id=jl.extension_id)) \
    AND NOT EXISTS(SELECT 1 FROM durable_tasks busy WHERE busy.node_id=j.node_id AND busy.lease_until IS NOT NULL \
        AND NOT (busy.category='analyze' AND EXISTS(SELECT 1 FROM automation_task_links bl WHERE bl.task_id=busy.id AND bl.operation NOT LIKE 'intro.%' AND bl.operation<>'metadata.images')) \
        AND (busy.category<>'system' OR busy.target_id IN ('optimize-database','backup'))) \
    AND (SELECT COUNT(*) FROM durable_tasks busy WHERE busy.node_id=j.node_id AND busy.lease_until IS NOT NULL AND (busy.category<>'system' OR busy.target_id IN ('optimize-database','backup')))<3 \
    AND NOT EXISTS(SELECT 1 FROM durable_tasks higher \
        JOIN libraries hl ON hl.id=higher.library_id \
        WHERE higher.node_id=j.node_id AND higher.status='queued' AND higher.lease_until IS NULL \
        AND higher.available_at<=? AND higher.failure_count<higher.max_attempts \
        AND NOT (higher.category='analyze' AND EXISTS(SELECT 1 FROM automation_task_links hal2 WHERE hal2.task_id=higher.id AND hal2.operation NOT LIKE 'intro.%' AND hal2.operation<>'metadata.images')) \
        AND higher.priority>j.priority \
        AND hl.node_id=higher.node_id AND ((hl.enabled=1 AND NOT EXISTS(SELECT 1 FROM library_folders hown WHERE hown.library_id=hl.id)) \
            OR EXISTS(SELECT 1 FROM library_folders hf JOIN libraries hparent ON hparent.id=hf.parent_id WHERE hf.library_id=hl.id AND hf.active=1 AND hparent.enabled=1)) \
        AND NOT EXISTS(SELECT 1 FROM automation_dependencies hd JOIN durable_tasks hp ON hp.id=hd.prerequisite_id WHERE hd.task_id=higher.id AND hp.status!='completed') \
        AND NOT EXISTS(SELECT 1 FROM scan_jobs hs WHERE hs.library_id=higher.library_id AND hs.status IN ('queued','running')) \
        AND NOT EXISTS(SELECT 1 FROM automation_task_links hal JOIN automation_provider_limits hpl ON hpl.provider=hal.provider WHERE hal.task_id=higher.id AND hpl.next_allowed_at>?))))";

/// Bounded production admission: one commit covers up to 100 ready Nodes.
/// No worker starts before this transaction has committed every returned lease.
pub async fn claim_batch(
    store: &IdentityStore,
    nodes: &[String],
    now: i64,
    lease_seconds: i64,
) -> Result<Vec<Job>, sqlx::Error> {
    if nodes.len() > 100 || !(1..=3600).contains(&lease_seconds) {
        return Err(sqlx::Error::Protocol("Invalid task dispatch batch".into()));
    }
    if nodes.is_empty() {
        return Ok(Vec::new());
    }
    let _writer = store.task_writes.lock().await;
    let mut conn = store.pool().acquire().await?;
    let mut tx = begin_write_serialized(&mut conn, TASK_ADMISSION_LOCK).await?;
    // Select one indexed candidate per ready Node inside SQLite/PostgreSQL. Materialize
    // before UPDATE so changing status cannot cause a second candidate on the same Node.
    // Only placeholder syntax is generated; Node identifiers remain bound values.
    let mut sql = String::with_capacity(3200 + nodes.len() * 4);
    sql.push_str("WITH ready(node_id) AS (VALUES ");
    for index in 0..nodes.len() {
        if index > 0 {
            sql.push(',');
        }
        sql.push_str("(?)");
    }
    sql.push_str(
        ") , candidates AS MATERIALIZED (SELECT (SELECT j.id FROM durable_tasks j \
            JOIN libraries l ON l.id=j.library_id JOIN media_nodes n ON n.id=j.node_id \
            WHERE j.node_id=ready.node_id AND j.status='queued' AND j.lease_until IS NULL \
            AND j.available_at<=? AND j.failure_count<j.max_attempts AND NOT EXISTS(SELECT 1 \
            FROM automation_dependencies d JOIN durable_tasks prerequisite \
            ON prerequisite.id=d.prerequisite_id WHERE d.task_id=j.id \
            AND prerequisite.status!='completed') AND l.node_id=j.node_id AND ((l.enabled=1 \
            AND NOT EXISTS(SELECT 1 FROM library_folders own WHERE own.library_id=l.id)) \
            OR EXISTS(SELECT 1 FROM library_folders f JOIN libraries parent \
            ON parent.id=f.parent_id WHERE f.library_id=l.id AND f.active=1 AND parent.enabled=1)) \
            AND (n.status='connected' OR (n.id='local' AND n.status!='revoked')) \
            AND ",
    );
    sql.push_str(LIBRARY_CONCURRENCY_FILTER);
    sql.push_str(" AND ");
    sql.push_str(NODE_CONCURRENCY_FILTER);
    sql.push_str(
        " AND (COALESCE(j.component,'') NOT IN ('fingerprint','credits') OR NOT EXISTS(SELECT 1 \
            FROM active_playbacks p WHERE p.paused=0 AND p.updated_at>?)) AND NOT EXISTS(SELECT 1 \
            FROM scan_jobs s WHERE s.library_id=j.library_id AND s.status IN ('queued','running')) \
            AND ",
    );
    let gate = pipeline::claim_gate();
    sql.push_str(&gate);
    sql.push_str(
        " ORDER BY j.priority DESC,j.created_at,j.id LIMIT 1) AS id \
            FROM ready) UPDATE durable_tasks \
            SET status='running',attempt=attempt+1,lease_until=?,lease_owner=?,updated_at=?,\
            started_at=COALESCE(started_at,?),finished_at=NULL,error='',result_json='{}',\
            processed_items=0,progress=0 WHERE id IN (SELECT id \
            FROM candidates \
            WHERE id IS NOT NULL) \
            RETURNING id,COALESCE(library_id,'') AS library_id,owner,COALESCE(node_id,'') AS \
            node_id,category,target_id,component,width,result_json,refresh_mode,status,priority,\
            attempt,failure_count,max_attempts,progress,processed_items,created_at,updated_at,\
            started_at,finished_at,lease_until,error",
    );
    let mut mutation = query_as::<sqlx::Any, Job>(sqlx::AssertSqlSafe(sql));
    for node in nodes {
        mutation = mutation.bind(node);
    }
    mutation = mutation.bind(now);
    for _ in 0..NODE_CONCURRENCY_FILTER.matches('?').count() {
        mutation = mutation.bind(now);
    }
    mutation = mutation.bind(now.saturating_sub(45));
    for _ in 0..gate.matches('?').count() {
        mutation = mutation.bind(now);
    }
    let claimed = mutation
        .bind(now.saturating_add(lease_seconds))
        .bind(store.instance_id())
        .bind(now)
        .bind(now)
        .fetch_all(&mut *tx)
        .await?;
    let claimed = filter_automation_claims(&mut tx, claimed, now).await?;
    crate::database::commit(tx).await?;
    Ok(claimed)
}

async fn claim_in_transaction(
    tx: &mut sqlx::Transaction<'_, sqlx::Any>,
    node_id: &str,
    owner: &str,
    now: i64,
    lease_seconds: i64,
    node_limit: i64,
) -> Result<Option<Job>, sqlx::Error> {
    let active: i64 = query_scalar(
        "SELECT COUNT(*) FROM durable_tasks WHERE node_id=? AND lease_until IS NOT NULL AND (category<>'system' OR target_id IN ('optimize-database','backup'))",
    )
    .bind(node_id)
    .fetch_one(&mut **tx)
    .await?;
    if active >= node_limit {
        return Ok(None);
    }
    let gate = pipeline::claim_gate();
    let mut candidate = query_scalar::<sqlx::Any, String>(sqlx::AssertSqlSafe(format!("SELECT j.id \
            FROM durable_tasks j \
            JOIN libraries l ON l.id=j.library_id \
            JOIN media_nodes n ON n.id=j.node_id \
            WHERE j.node_id=? AND j.status='queued' AND j.lease_until IS NULL AND j.available_at<=? \
            AND j.failure_count<j.max_attempts AND NOT EXISTS(SELECT 1 \
            FROM automation_dependencies d JOIN durable_tasks prerequisite \
            ON prerequisite.id=d.prerequisite_id WHERE d.task_id=j.id \
            AND prerequisite.status!='completed') AND l.node_id=j.node_id AND ((l.enabled=1 \
            AND NOT EXISTS(SELECT 1 FROM library_folders own WHERE own.library_id=l.id)) \
            OR EXISTS(SELECT 1 FROM library_folders f JOIN libraries parent \
            ON parent.id=f.parent_id WHERE f.library_id=l.id AND f.active=1 AND parent.enabled=1)) \
            AND (n.status='connected' OR (n.id='local' AND n.status!='revoked')) \
            AND {LIBRARY_CONCURRENCY_FILTER} AND {NODE_CONCURRENCY_FILTER} \
            AND (COALESCE(j.component,'') NOT IN ('fingerprint','credits') OR NOT EXISTS(SELECT 1 \
            FROM active_playbacks p WHERE p.paused=0 AND p.updated_at>?)) AND NOT EXISTS(SELECT 1 \
            FROM scan_jobs s WHERE s.library_id=j.library_id AND s.status IN ('queued','running')) \
            AND {gate} ORDER BY j.priority DESC,j.created_at,j.id \
            LIMIT 1"))).bind(node_id).bind(now);
    for _ in 0..NODE_CONCURRENCY_FILTER.matches('?').count() {
        candidate = candidate.bind(now);
    }
    candidate = candidate.bind(now.saturating_sub(45));
    for _ in 0..gate.matches('?').count() {
        candidate = candidate.bind(now);
    }
    let id: Option<String> = candidate.fetch_optional(&mut **tx).await?;
    let Some(id) = id else { return Ok(None) };
    query("UPDATE durable_tasks \
            SET status='running',attempt=attempt+1,lease_until=?,lease_owner=?,updated_at=?,started_at=COALESCE(started_at,?),finished_at=NULL,error='',result_json='{}',processed_items=0,progress=0 \
            WHERE id=? AND status='queued'").bind(now.saturating_add(lease_seconds)).bind(owner).bind(now).bind(now).bind(&id).execute(&mut **tx).await?;
    let job = query_as("SELECT id,COALESCE(library_id,'') AS library_id,owner,COALESCE(node_id,'') AS \
            node_id,category,target_id,component,width,result_json,refresh_mode,status,priority,attempt,failure_count,max_attempts,progress,processed_items,created_at,updated_at,started_at,finished_at,lease_until,error \
            FROM durable_tasks \
            WHERE id=?")
        .bind(id)
        .fetch_one(&mut **tx)
        .await?;
    Ok(filter_automation_claims(tx, vec![job], now).await?.pop())
}

/// Reservations commit with leases; two Nodes cannot oversubscribe a provider.
async fn filter_automation_claims(
    tx: &mut sqlx::Transaction<'_, sqlx::Any>,
    claimed: Vec<Job>,
    now: i64,
) -> Result<Vec<Job>, sqlx::Error> {
    if claimed.is_empty() {
        return Ok(claimed);
    }
    let mut sql = String::from(
        "SELECT task_id,extension_id,provider,operation FROM automation_task_links WHERE task_id IN (",
    );
    for index in 0..claimed.len() {
        if index != 0 {
            sql.push(',');
        }
        sql.push('?');
    }
    sql.push(')');
    let mut lookup =
        query_as::<sqlx::Any, (String, String, String, String)>(sqlx::AssertSqlSafe(sql));
    for job in &claimed {
        lookup = lookup.bind(&job.id);
    }
    let links: std::collections::HashMap<String, (String, String, String)> = lookup
        .fetch_all(&mut **tx)
        .await?
        .into_iter()
        .map(|(task_id, extension, provider, operation)| {
            (task_id, (extension, provider, operation))
        })
        .collect();
    let mut pending_providers: std::collections::HashMap<String, i64> =
        std::collections::HashMap::new();
    let mut pending_extensions: std::collections::HashMap<String, i64> =
        std::collections::HashMap::new();
    let mut pending_libraries: std::collections::HashMap<String, i64> =
        std::collections::HashMap::new();
    let mut root_library: std::collections::HashMap<String, String> =
        std::collections::HashMap::new();
    for job in &claimed {
        let root = if let Some(cached) = root_library.get(&job.library_id) {
            cached.clone()
        } else {
            let resolved: String = query_scalar(
                "SELECT COALESCE((SELECT parent_id FROM library_folders WHERE library_id=? AND active=1),?)",
            )
            .bind(&job.library_id)
            .bind(&job.library_id)
            .fetch_one(&mut **tx)
            .await?;
            root_library.insert(job.library_id.clone(), resolved.clone());
            resolved
        };
        *pending_libraries.entry(root).or_default() += 1;
        if let Some((extension, provider, _)) = links.get(&job.id) {
            *pending_providers.entry(provider.clone()).or_default() += 1;
            *pending_extensions.entry(extension.clone()).or_default() += 1;
        }
    }
    let mut accepted = Vec::with_capacity(claimed.len());
    for job in claimed {
        let root = root_library
            .get(&job.library_id)
            .cloned()
            .unwrap_or_else(|| job.library_id.clone());
        if let Some(count) = pending_libraries.get_mut(&root) {
            *count = (*count - 1).max(0);
        }
        let Some((extension, provider, operation)) = links.get(&job.id) else {
            accepted.push(job);
            continue;
        };
        if let Some(count) = pending_providers.get_mut(provider) {
            *count = (*count - 1).max(0);
        }
        if let Some(count) = pending_extensions.get_mut(extension) {
            *count = (*count - 1).max(0);
        }
        query("INSERT INTO automation_provider_limits(provider) VALUES(?) ON CONFLICT(provider) DO NOTHING")
            .bind(provider).execute(&mut **tx).await?;
        let (next, interval, provider_limit): (i64,i64,i64) = query_as("SELECT next_allowed_at,min_interval_seconds,max_concurrent FROM automation_provider_limits WHERE provider=?")
            .bind(provider).fetch_one(&mut **tx).await?;
        let extension_limit: i64 = query_scalar("SELECT COALESCE((SELECT max_concurrent FROM automation_policies WHERE extension_id=? AND library_id=COALESCE((SELECT parent_id FROM library_folders WHERE library_id=? AND active=1),?)),1)")
            .bind(extension).bind(&job.library_id).bind(&job.library_id).fetch_one(&mut **tx).await?;
        let provider_active: i64 = query_scalar::<_, i64>("SELECT COUNT(*) FROM automation_task_links a JOIN durable_tasks t ON t.id=a.task_id WHERE a.provider=? AND t.lease_until IS NOT NULL")
            .bind(provider).fetch_one(&mut **tx).await?
            - pending_providers.get(provider).copied().unwrap_or(0);
        let extension_active: i64 = query_scalar::<_, i64>("SELECT COUNT(*) FROM automation_task_links a JOIN durable_tasks t ON t.id=a.task_id WHERE a.extension_id=? AND t.lease_until IS NOT NULL")
            .bind(extension).fetch_one(&mut **tx).await?
            - pending_extensions.get(extension).copied().unwrap_or(0);
        let library_active: i64 = query_scalar::<_, i64>("SELECT COUNT(*) \
                FROM durable_tasks t \
                WHERE t.lease_until IS NOT NULL AND COALESCE((SELECT parent_id FROM library_folders \
                WHERE library_id=t.library_id \
                AND active=1),t.library_id)=COALESCE((SELECT parent_id FROM library_folders \
                WHERE library_id=? AND active=1),?)")
            .bind(&job.library_id).bind(&job.library_id).fetch_one(&mut **tx).await?
            - pending_libraries.get(&root).copied().unwrap_or(0);
        let max_library_active =
            if !operation.starts_with("intro.") && operation != "metadata.images" {
                3
            } else {
                1
            };
        if next > now
            || provider_active > provider_limit
            || extension_active > extension_limit
            || library_active > max_library_active
        {
            query("UPDATE durable_tasks SET status='queued',attempt=attempt-1,lease_until=NULL,lease_owner=NULL,available_at=?,started_at=NULL WHERE id=?")
                .bind(next.max(now.saturating_add(1))).bind(&job.id).execute(&mut **tx).await?;
            continue;
        }
        query("UPDATE automation_provider_limits SET next_allowed_at=? WHERE provider=?")
            .bind(now.saturating_add(interval))
            .bind(provider)
            .execute(&mut **tx)
            .await?;
        accepted.push(job);
    }
    Ok(accepted)
}

pub async fn renew(
    store: &IdentityStore,
    id: &str,
    attempt: i64,
    node_id: &str,
    now: i64,
    lease_seconds: i64,
    progress: i64,
) -> Result<bool, sqlx::Error> {
    if !(1..=3600).contains(&lease_seconds) || !(0..=100).contains(&progress) {
        return Ok(false);
    }
    let _writer = store.task_writes.lock().await;
    Ok(query(
        "UPDATE durable_tasks \
            SET lease_until=?,updated_at=?,progress=CASE WHEN progress>? THEN progress ELSE ? END \
            WHERE id=? AND attempt=? AND node_id=? AND status='running' AND lease_until>? \
            AND (node_id<>'local' OR lease_owner IS NULL OR lease_owner=?)",
    )
    .bind(now.saturating_add(lease_seconds))
    .bind(now)
    .bind(progress)
    .bind(progress)
    .bind(id)
    .bind(attempt)
    .bind(node_id)
    .bind(now)
    .bind(store.instance_id())
    .execute(store.pool())
    .await?
    .rows_affected()
        == 1)
}

/// A stopped worker acknowledges paused/cancelled work without reviving it.
pub async fn finish(
    store: &IdentityStore,
    id: &str,
    attempt: i64,
    node_id: &str,
    now: i64,
    error: Option<&str>,
) -> Result<bool, sqlx::Error> {
    let error = error.unwrap_or("");
    let error: String = error.chars().take(1024).collect();
    let failed =
        i64::from(!error.is_empty() && error != "playback_preempted" && error != DEFERRED_BUSY);
    // A missing or rejected credential fails the same way until an administrator
    // edits the extension settings: retrying only repeats the request and the wait.
    let exhausted = i64::from(failed == 1 && permanent_error(&error));
    let delay = if error == DEFERRED_BUSY {
        DEFERRED_BUSY_SECONDS
    } else if failed == 0 {
        1
    } else if error == crate::extensions::UNIDENTIFIED_ERROR {
        // Unidentified media is left as-is and retried much later (1 h, then
        // 6 h) so NFO files written by Radarr/Sonarr or ids found by other
        // providers can land first; the final failure asks for manual identify.
        if attempt <= 1 { 3_600 } else { 21_600 }
    } else {
        // Stable bounded jitter avoids synchronized retries after provider outages.
        let jitter = id.bytes().fold(attempt as u64, |n, b| {
            n.wrapping_mul(31).wrapping_add(u64::from(b))
        }) % 6;
        5_i64
            .saturating_mul(1_i64.checked_shl(attempt.clamp(0, 6) as u32).unwrap_or(64))
            .min(300)
            .saturating_add(jitter as i64)
    };
    let _writer = store.task_writes.lock().await;
    let changed = query(
        "UPDATE durable_tasks \
            SET status=CASE WHEN status IN ('paused','cancelled') THEN status WHEN ?='' \
            THEN 'completed' WHEN failure_count+? >= max_attempts OR ?=1 THEN 'error' \
            ELSE 'queued' END,failure_count=failure_count+CASE WHEN status='running' THEN ? \
            ELSE 0 END,progress=CASE WHEN status='running' AND ?='' THEN 100 \
            ELSE progress END,lease_until=NULL,lease_owner=NULL,updated_at=?,finished_at=CASE \
            WHEN status='cancelled' OR (status='running' AND (?='' \
            OR failure_count+? >= max_attempts OR ?=1)) THEN ? ELSE NULL END,available_at=CASE \
            WHEN status IN ('paused','cancelled') THEN ? ELSE ? END,error=? \
            WHERE id=? AND attempt=? AND node_id=? AND lease_until>? \
            AND status IN ('running','paused','cancelled') \
            AND (node_id<>'local' OR lease_owner IS NULL OR lease_owner=?)",
    )
    .bind(&error)
    .bind(failed)
    .bind(exhausted)
    .bind(failed)
    .bind(&error)
    .bind(now)
    .bind(&error)
    .bind(failed)
    .bind(exhausted)
    .bind(now)
    .bind(now)
    .bind(now.saturating_add(delay))
    .bind(error)
    .bind(id)
    .bind(attempt)
    .bind(node_id)
    .bind(now)
    .bind(store.instance_id())
    .execute(store.pool())
    .await?
    .rows_affected()
        == 1;
    if changed {
        WAKE.notify_one();
    }
    Ok(changed)
}

/// Extension failures no retry can fix: the configuration must change first.
/// Finish error of a run that could not start because an exclusive resource is busy (another
/// backup holds the shared backup exclusion, possibly on another Core). The task is requeued
/// after [`DEFERRED_BUSY_SECONDS`] without spending one of its attempts.
pub const DEFERRED_BUSY: &str = "deferred_busy";
const DEFERRED_BUSY_SECONDS: i64 = 30;

fn permanent_error(error: &str) -> bool {
    matches!(
        error,
        "extension_error:missing_api_key" | "extension_error:unauthorized"
    )
}

/// Expiry fences prior attempts. Restart only requeues work after the lease expires.
pub async fn recover_expired(store: &IdentityStore, now: i64) -> Result<u64, sqlx::Error> {
    let expired: i64 = query_scalar("SELECT COUNT(*) FROM durable_tasks WHERE lease_until<=?")
        .bind(now)
        .fetch_one(store.pool())
        .await?;
    if expired == 0 {
        return Ok(0);
    }
    let _effects = EFFECT_GATE.lock().await;
    let _writer = store.task_writes.lock().await;
    Ok(query(
        "UPDATE durable_tasks \
            SET status=CASE WHEN status IN ('paused','cancelled') THEN status \
            WHEN failure_count+1>=max_attempts THEN 'error' \
            ELSE 'queued' END,failure_count=failure_count+CASE WHEN status='running' THEN 1 \
            ELSE 0 END,lease_until=NULL,lease_owner=NULL,updated_at=?,available_at=?,finished_at=CASE \
            WHEN (status='running' AND failure_count+1>=max_attempts) OR status='cancelled' THEN ? \
            ELSE NULL END,error='Worker lease expired; retry fenced' \
            WHERE lease_until<=?",
    )
    .bind(now)
    .bind(now.saturating_add(5))
    .bind(now)
    .bind(now)
    .execute(store.pool())
    .await?
    .rows_affected())
}

/// Running controls retain capacity until stop acknowledgment or lease expiry.
pub async fn control(
    store: &IdentityStore,
    id: &str,
    action: &str,
    now: i64,
) -> Result<bool, sqlx::Error> {
    let _effects = EFFECT_GATE.lock().await;
    let _writer = store.task_writes.lock().await;
    let sql = match action {
        "pause" => {
            "UPDATE durable_tasks SET status='paused',updated_at=? WHERE id=? AND status IN ('queued','running')"
        }
        "cancel" => {
            "UPDATE durable_tasks SET status='cancelled',finished_at=CASE WHEN lease_until IS NULL THEN ? ELSE NULL END,updated_at=? WHERE id=? AND status IN ('queued','running','paused')"
        }
        "resume" => {
            "UPDATE durable_tasks SET status='queued',updated_at=? WHERE id=? AND status='paused' AND lease_until IS NULL AND failure_count<max_attempts"
        }
        _ => return Ok(false),
    };
    let mutation = query(sql).bind(now);
    let mutation = if action == "cancel" {
        mutation.bind(now)
    } else {
        mutation
    };
    let changed = mutation
        .bind(id)
        .execute(store.pool())
        .await?
        .rows_affected()
        == 1;
    if changed {
        WAKE.notify_one();
    }
    Ok(changed)
}

/// Statuses an administrator action applies to (SQL list).
pub fn control_statuses(action: &str) -> &'static str {
    match action {
        "pause" => "('queued','running')",
        "resume" => "('paused')",
        _ => "('queued','running','paused')",
    }
}

/// `control` over many tasks at once (a whole library phase): one statement per 500 tasks
/// instead of one per task. Returns how many tasks changed.
pub async fn control_many(
    store: &IdentityStore,
    ids: &[String],
    action: &str,
    now: i64,
) -> Result<u64, sqlx::Error> {
    let set = match action {
        "pause" => "status='paused',updated_at=?",
        "cancel" => {
            "status='cancelled',finished_at=CASE WHEN lease_until IS NULL THEN ? ELSE NULL END,updated_at=?"
        }
        "resume" => "status='queued',updated_at=?",
        _ => return Ok(0),
    };
    let guard = if action == "resume" {
        " AND lease_until IS NULL AND failure_count<max_attempts"
    } else {
        ""
    };
    let statuses = control_statuses(action);
    let _effects = EFFECT_GATE.lock().await;
    let _writer = store.task_writes.lock().await;
    let mut changed = 0;
    for chunk in ids.chunks(500) {
        let placeholders = vec!["?"; chunk.len()].join(",");
        let mut mutation = query(sqlx::AssertSqlSafe(format!(
            "UPDATE durable_tasks SET {set} WHERE status IN {statuses}{guard} \
             AND id IN ({placeholders})"
        )))
        .bind(now);
        if action == "cancel" {
            mutation = mutation.bind(now);
        }
        for id in chunk {
            mutation = mutation.bind(id);
        }
        changed += mutation.execute(store.pool()).await?.rows_affected();
    }
    if changed > 0 {
        WAKE.notify_one();
    }
    Ok(changed)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Input {
    library_id: String,
    idempotency_key: String,
    #[serde(default = "default_priority")]
    priority: i64,
    #[serde(default = "default_mode")]
    mode: String,
    #[serde(default = "default_category")]
    category: String,
    #[serde(default)]
    target_id: String,
    #[serde(default)]
    component: String,
    #[serde(default = "default_width")]
    width: i64,
}
fn default_category() -> String {
    "scan".to_owned()
}
fn default_width() -> i64 {
    640
}
fn default_mode() -> String {
    "incremental".to_owned()
}
fn default_priority() -> i64 {
    100
}
#[derive(Deserialize)]
struct Page {
    limit: Option<i64>,
    offset: Option<i64>,
}
fn now() -> i64 {
    media_contracts::protocol::unix_now()
}
async fn authorize(
    auth: &AuthState,
    headers: &HeaderMap,
    mutation: bool,
) -> Result<String, StatusCode> {
    let user = auth.authenticate(headers).await?;
    if user.user.role != Role::Administrator {
        return Err(StatusCode::FORBIDDEN);
    }
    if mutation {
        auth.require_csrf(headers, &user)?;
    }
    Ok(user.user.id)
}
pub fn router(auth: AuthState) -> Router {
    Router::new()
        .route("/api/v1/admin/tasks/jobs", route_get(list).post(create))
        .route("/api/v1/admin/tasks/jobs/{id}", route_get(detail))
        .route("/api/v1/admin/tasks/jobs/{id}/{action}", post(action))
        .layer(DefaultBodyLimit::max(4096))
        .with_state(auth)
}
async fn detail(
    State(auth): State<AuthState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Result<Json<Job>, StatusCode> {
    authorize(&auth, &headers, false).await?;
    get(&auth.store, &id)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
        .map(Json)
        .ok_or(StatusCode::NOT_FOUND)
}
async fn list(
    State(auth): State<AuthState>,
    headers: HeaderMap,
    Query(page): Query<Page>,
) -> Result<Json<serde_json::Value>, StatusCode> {
    authorize(&auth, &headers, false).await?;
    let limit = page.limit.unwrap_or(100).clamp(1, 200);
    let offset = page.offset.unwrap_or(0).clamp(0, 100_000);
    // The history spans every task ever recorded, including rows written by older
    // versions: every column is normalised in SQL so one odd row (a REAL progress, a
    // NULL text) cannot make the whole page fail to decode.
    let jobs: Vec<Job> = query_as(
        "SELECT id,COALESCE(library_id,'') AS library_id,COALESCE(owner,'') AS \
                owner,COALESCE(node_id,'') AS node_id,COALESCE(category,'') AS \
                category,COALESCE(target_id,'') AS target_id,COALESCE(component,'') AS \
                component,CAST(COALESCE(width,0) AS BIGINT) AS width,'{}' AS \
                result_json,COALESCE(refresh_mode,'') AS refresh_mode,COALESCE(status,'') AS \
                status,CAST(COALESCE(priority,0) AS BIGINT) AS priority,CAST(COALESCE(attempt,0) \
                AS BIGINT) AS attempt,CAST(COALESCE(failure_count,0) AS BIGINT) AS \
                failure_count,CAST(COALESCE(max_attempts,1) AS BIGINT) AS \
                max_attempts,CAST(COALESCE(progress,0) AS BIGINT) AS \
                progress,CAST(COALESCE(processed_items,0) AS BIGINT) AS \
                processed_items,CAST(COALESCE(created_at,0) AS BIGINT) AS \
                created_at,CAST(COALESCE(updated_at,0) AS BIGINT) AS updated_at,CAST(started_at AS \
                BIGINT) AS started_at,CAST(finished_at AS BIGINT) AS finished_at,CAST(lease_until \
                AS BIGINT) AS lease_until,COALESCE(error,'') AS error \
                FROM durable_tasks \
                ORDER BY created_at DESC,id \
                LIMIT ? OFFSET ?",
    )
    .bind(limit)
    .bind(offset)
    .fetch_all(auth.store.pool())
    .await
    .map_err(|error| {
        eprintln!("Task history could not be listed: {error}");
        StatusCode::INTERNAL_SERVER_ERROR
    })?;
    Ok(Json(
        serde_json::json!({"jobs":jobs,"limit":limit,"offset":offset}),
    ))
}
async fn create(
    State(auth): State<AuthState>,
    headers: HeaderMap,
    Json(input): Json<Input>,
) -> Result<(StatusCode, Json<Job>), StatusCode> {
    let owner = authorize(&auth, &headers, true).await?;
    let timestamp = now();
    let parent = enqueue_spec(
        &auth.store,
        &input.library_id,
        &owner,
        &input.idempotency_key,
        input.priority,
        timestamp,
        TaskSpec {
            category: &input.category,
            target: &input.target_id,
            component: &input.component,
            width: input.width,
            mode: &input.mode,
        },
    )
    .await
    .map_err(engine_status)?;
    if input.category == "scan" {
        let folders: Vec<String> = query_scalar(
        "SELECT library_id FROM library_folders WHERE parent_id=? AND active=1 ORDER BY library_id",
    )
    .bind(&input.library_id)
    .fetch_all(auth.store.pool())
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        for folder in folders {
            let key = media_contracts::protocol::sha256_hex(
                format!("{}:{folder}", input.idempotency_key).as_bytes(),
            );
            enqueue_mode(
                &auth.store,
                &folder,
                &owner,
                &key,
                input.priority,
                timestamp,
                &input.mode,
            )
            .await
            .map_err(engine_status)?;
        }
    }
    Ok((StatusCode::ACCEPTED, Json(parent)))
}
fn engine_status(e: EngineError) -> StatusCode {
    match e {
        EngineError::Invalid => StatusCode::UNPROCESSABLE_ENTITY,
        EngineError::Unavailable => StatusCode::NOT_FOUND,
        EngineError::Capacity => StatusCode::TOO_MANY_REQUESTS,
        EngineError::Conflict => StatusCode::CONFLICT,
        EngineError::Database(_) => StatusCode::INTERNAL_SERVER_ERROR,
    }
}
async fn action(
    State(auth): State<AuthState>,
    Path((id, action)): Path<(String, String)>,
    headers: HeaderMap,
) -> Result<StatusCode, StatusCode> {
    authorize(&auth, &headers, true).await?;
    if !matches!(action.as_str(), "pause" | "resume" | "cancel") {
        return Err(StatusCode::BAD_REQUEST);
    }
    if control(&auth.store, &id, &action, now())
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
    {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(StatusCode::CONFLICT)
    }
}

#[cfg(test)]
mod pipeline_tests {
    use super::*;

    #[test]
    fn pipeline_bands_stay_below_scans_and_in_phase_order() {
        use pipeline::automation;
        assert_eq!(automation("metadata.search", 1000), 99);
        assert_eq!(automation("metadata.search", 999), 98);
        assert_eq!(automation("metadata.search", 100), 80);
        assert_eq!(automation("metadata.images", 1000), 79);
        assert_eq!(automation("metadata.images", 0), 60);
        assert_eq!(automation("intro.detect", 1000), 45);
        assert!(automation("intro.parse_chapters", 0) > 20);
        assert!(pipeline::TRICKPLAY < pipeline::IMAGES.0 && pipeline::TRICKPLAY > 45);
        const {
            assert!(
                pipeline::CHAPTER_IMAGES < pipeline::TRICKPLAY && pipeline::CHAPTER_IMAGES > 45
            );
        }
        assert!(
            pipeline::IDENTIFY.1 < 100,
            "scheduled scans (100) run first"
        );
    }

    async fn task(store: &IdentityStore, id: &str, category: &str, component: &str, priority: i64) {
        query("INSERT INTO durable_tasks(id,library_id,owner,idempotency_key,node_id,category,component,priority,created_at,updated_at,available_at) VALUES(?,'films','test',?,'local',?,?,?,1,1,1)")
            .bind(id).bind(id).bind(category).bind(component).bind(priority)
            .execute(store.pool()).await.unwrap();
    }

    async fn release(store: &IdentityStore, id: &str, status: &str) {
        query("UPDATE durable_tasks SET status=?,lease_until=NULL WHERE id=?")
            .bind(status)
            .bind(id)
            .execute(store.pool())
            .await
            .unwrap();
    }

    async fn next(store: &IdentityStore) -> Option<String> {
        claim(store, "local", 100, 60, 1)
            .await
            .unwrap()
            .map(|job| job.id)
    }

    #[tokio::test]
    async fn each_phase_waits_for_the_earlier_phases_of_its_library() {
        let temp = tempfile::tempdir().unwrap();
        let store = IdentityStore::open(&temp.path().join("db.sqlite"))
            .await
            .unwrap();
        query("INSERT INTO libraries(id,name,kind,node_id,root,enabled) VALUES('films','Films','films','local','/media',1)")
            .execute(store.pool()).await.unwrap();
        query("INSERT INTO users(id,role) VALUES('admin','administrator')")
            .execute(store.pool())
            .await
            .unwrap();
        query("INSERT INTO automation_events(id,event_key,kind,library_id,asset_id,fingerprint,payload_json,created_at) VALUES('e','e','media.added','films','a','f','{}',1)")
            .execute(store.pool()).await.unwrap();
        // Written in reverse order: priority, not age, decides.
        task(&store, "intro", "analyze", "fingerprint", 20).await;
        task(
            &store,
            "chapters",
            "trickplay",
            "chapters",
            pipeline::CHAPTER_IMAGES,
        )
        .await;
        task(&store, "preview", "trickplay", "", pipeline::TRICKPLAY).await;
        task(&store, "identify", "analyze", "", pipeline::IDENTIFY.1).await;
        query("INSERT INTO automation_task_links(task_id,event_id,extension_id,operation,fingerprint,generation,provider) VALUES('identify','e','tmdb','metadata.search','f','1','tmdb')")
            .execute(store.pool()).await.unwrap();

        assert_eq!(next(&store).await.as_deref(), Some("identify"));
        // Delayed identification or an active artwork pass no longer blocks Trickplay or chapters;
        // intros still wait until earlier phases are complete.
        release(&store, "identify", "queued").await;
        query("UPDATE durable_tasks SET available_at=1000 WHERE id='identify'")
            .execute(store.pool())
            .await
            .unwrap();
        query("INSERT INTO artwork_collection_jobs(id,library_id,owner,parameters,created_at,updated_at) VALUES('art','films','admin','{}',1,1)")
            .execute(store.pool()).await.unwrap();
        assert_eq!(next(&store).await.as_deref(), Some("preview"));
        release(&store, "preview", "completed").await;
        assert_eq!(next(&store).await.as_deref(), Some("chapters"));
        release(&store, "chapters", "completed").await;
        // Artwork is still active, so intro waits.
        assert_eq!(next(&store).await, None, "intro waits for artwork pass");
        query("UPDATE artwork_collection_jobs SET status='paused'")
            .execute(store.pool())
            .await
            .unwrap();
        query("UPDATE durable_tasks SET available_at=1 WHERE id='identify'")
            .execute(store.pool())
            .await
            .unwrap();
        release(&store, "identify", "paused").await;
        // A paused phase never blocks the next ones.
        assert_eq!(next(&store).await.as_deref(), Some("intro"));
    }

    #[tokio::test]
    async fn a_busy_exclusion_defers_without_spending_an_attempt() {
        let temp = tempfile::tempdir().unwrap();
        let store = IdentityStore::open(&temp.path().join("db.sqlite"))
            .await
            .unwrap();
        query("INSERT INTO libraries(id,name,kind,node_id,root,enabled) VALUES('films','Films','films','local','/media',1)")
            .execute(store.pool()).await.unwrap();
        task(&store, "busy", "analyze", "", 10).await;
        let mut failures = Vec::new();
        for round in 0..5_i64 {
            let now = 1_000 + round * 100;
            let job = claim(&store, "local", now, 60, 1).await.unwrap().unwrap();
            assert!(
                finish(
                    &store,
                    &job.id,
                    job.attempt,
                    "local",
                    now,
                    Some(DEFERRED_BUSY)
                )
                .await
                .unwrap()
            );
            let (status, failure_count, available_at): (String, i64, i64) = query_as(
                "SELECT status,failure_count,available_at FROM durable_tasks WHERE id='busy'",
            )
            .fetch_one(store.pool())
            .await
            .unwrap();
            failures.push(failure_count);
            // More deferrals than max_attempts, yet always requeued, never failed.
            assert_eq!(status, "queued");
            assert_eq!(available_at, now + DEFERRED_BUSY_SECONDS);
        }
        assert_eq!(failures, [0; 5]);
    }

    #[tokio::test]
    async fn trickplay_claims_up_to_two_concurrently_without_blocking_other_exclusivity() {
        let temp = tempfile::tempdir().unwrap();
        let store = IdentityStore::open(&temp.path().join("db.sqlite"))
            .await
            .unwrap();
        query("INSERT INTO libraries(id,name,kind,node_id,root,enabled) VALUES('films','Films','films','local','/media',1)")
            .execute(store.pool())
            .await
            .unwrap();
        task(&store, "tp-1", "trickplay", "", pipeline::TRICKPLAY).await;
        task(&store, "tp-2", "trickplay", "", pipeline::TRICKPLAY).await;
        task(&store, "tp-3", "trickplay", "", pipeline::TRICKPLAY).await;
        task(&store, "other", "analyze", "fingerprint", 10).await;

        let local = vec!["local".to_owned()];
        let first = claim_batch(&store, &local, 100, 60).await.unwrap();
        assert_eq!(first.len(), 1);
        assert_eq!(first[0].id, "tp-1");

        let second = claim_batch(&store, &local, 100, 60).await.unwrap();
        assert_eq!(second.len(), 1);
        assert_eq!(second[0].id, "tp-2");

        // Bounded concurrency = 2: a 3rd trickplay task waits until one slot completes.
        assert!(
            claim_batch(&store, &local, 100, 60)
                .await
                .unwrap()
                .is_empty()
        );

        release(&store, "tp-1", "completed").await;
        let third = claim_batch(&store, &local, 100, 60).await.unwrap();
        assert_eq!(third.len(), 1);
        assert_eq!(third[0].id, "tp-3");

        // Non-trickplay task cannot claim while a trickplay lease is still active.
        release(&store, "tp-2", "completed").await;
        assert!(
            claim_batch(&store, &local, 100, 60)
                .await
                .unwrap()
                .is_empty()
        );

        release(&store, "tp-3", "completed").await;
        let last = claim_batch(&store, &local, 100, 60).await.unwrap();
        assert_eq!(last.len(), 1);
        assert_eq!(last[0].id, "other");
    }

    #[tokio::test]
    async fn trickplay_drains_instead_of_starving_higher_priority_scan_or_monitor() {
        let temp = tempfile::tempdir().unwrap();
        let store = IdentityStore::open(&temp.path().join("db.sqlite"))
            .await
            .unwrap();
        query("INSERT INTO libraries(id,name,kind,node_id,root,enabled) VALUES('films','Films','films','local','/media',1)")
            .execute(store.pool())
            .await
            .unwrap();
        task(&store, "tp-1", "trickplay", "", pipeline::TRICKPLAY).await;
        task(&store, "tp-2", "trickplay", "", pipeline::TRICKPLAY).await;
        task(&store, "tp-3", "trickplay", "", pipeline::TRICKPLAY).await;

        let local = vec!["local".to_owned()];
        assert_eq!(
            claim_batch(&store, &local, 100, 60).await.unwrap()[0].id,
            "tp-1"
        );
        assert_eq!(
            claim_batch(&store, &local, 100, 60).await.unwrap()[0].id,
            "tp-2"
        );

        // A higher-priority library-monitor scan arrives while both trickplay slots are busy.
        task(&store, "monitor", "scan", "", pipeline::MONITOR_SCAN).await;

        // When tp-1 finishes, tp-3 must NOT refill the freed slot and ping-pong forever.
        release(&store, "tp-1", "completed").await;
        assert!(
            claim_batch(&store, &local, 100, 60)
                .await
                .unwrap()
                .is_empty(),
            "trickplay must drain to 0 active slots when a higher-priority scan is queued"
        );

        // Once tp-2 finishes, the monitor scan claims immediately before tp-3.
        release(&store, "tp-2", "completed").await;
        let claimed = claim_batch(&store, &local, 100, 60).await.unwrap();
        assert_eq!(claimed.len(), 1);
        assert_eq!(claimed[0].id, "monitor");

        // After the monitor scan finishes, trickplay resumes cleanly.
        release(&store, "monitor", "completed").await;
        let resumed = claim_batch(&store, &local, 105, 60).await.unwrap();
        assert_eq!(resumed.len(), 1);
        assert_eq!(resumed[0].id, "tp-3");
    }

    #[tokio::test]
    async fn identify_claims_concurrently_across_distinct_extensions_and_drains_for_scans() {
        let temp = tempfile::tempdir().unwrap();
        let store = IdentityStore::open(&temp.path().join("db.sqlite"))
            .await
            .unwrap();
        query("INSERT INTO libraries(id,name,kind,node_id,root,enabled) VALUES('films','Films','films','local','/media',1)")
            .execute(store.pool())
            .await
            .unwrap();
        query("INSERT INTO automation_events(id,event_key,kind,library_id,asset_id,fingerprint,payload_json,created_at) VALUES('e1','e1','media.added','films','a1','f1','{}',1),('e2','e2','media.added','films','a2','f2','{}',1),('e3','e3','media.added','films','a3','f3','{}',1)")
            .execute(store.pool())
            .await
            .unwrap();
        task(
            &store,
            "id-tmdb-1",
            "analyze",
            "",
            pipeline::automation("metadata.search", 1000),
        )
        .await;
        task(
            &store,
            "id-tvdb-1",
            "analyze",
            "",
            pipeline::automation("metadata.search", 900),
        )
        .await;
        task(
            &store,
            "id-tmdb-2",
            "analyze",
            "",
            pipeline::automation("metadata.search", 800),
        )
        .await;
        query("INSERT INTO automation_task_links(task_id,event_id,extension_id,operation,fingerprint,generation,provider) VALUES('id-tmdb-1','e1','tmdb','metadata.search','f1','1','tmdb'),('id-tvdb-1','e2','tvdb','metadata.search','f2','1','tvdb'),('id-tmdb-2','e3','tmdb','metadata.search','f3','1','tmdb')")
            .execute(store.pool())
            .await
            .unwrap();

        let local = vec!["local".to_owned()];
        let first = claim_batch(&store, &local, 100, 60).await.unwrap();
        assert_eq!(first.len(), 1);
        assert_eq!(first[0].id, "id-tmdb-1");

        // Distinct extension (tvdb) can run concurrently with tmdb, while the 2nd tmdb task waits.
        let second = claim_batch(&store, &local, 100, 60).await.unwrap();
        assert_eq!(second.len(), 1);
        assert_eq!(second[0].id, "id-tvdb-1");
        assert!(
            claim_batch(&store, &local, 100, 60)
                .await
                .unwrap()
                .is_empty()
        );

        // Higher-priority scan drains active identify tasks instead of refilling slots.
        task(&store, "monitor", "scan", "", pipeline::MONITOR_SCAN).await;
        release(&store, "id-tmdb-1", "completed").await;
        assert!(
            claim_batch(&store, &local, 100, 60)
                .await
                .unwrap()
                .is_empty()
        );
        release(&store, "id-tvdb-1", "completed").await;
        let scan = claim_batch(&store, &local, 100, 60).await.unwrap();
        assert_eq!(scan.len(), 1);
        assert_eq!(scan[0].id, "monitor");

        release(&store, "monitor", "completed").await;
        let resumed = claim_batch(&store, &local, 105, 60).await.unwrap();
        assert_eq!(resumed.len(), 1);
        assert_eq!(resumed[0].id, "id-tmdb-2");
    }
}
