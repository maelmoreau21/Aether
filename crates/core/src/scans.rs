//! Small local job runner; discovery and probing remain in the Media Node.
use crate::{auth::AuthState, identity::Role, inventory, node};
use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Path, State},
    http::{HeaderMap, StatusCode},
    routing::get,
};
use serde::{Deserialize, Serialize};
use std::{
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};
use tokio::{sync::Semaphore, task::JoinHandle};
pub(crate) static LOCAL_STREAMS: std::sync::LazyLock<Arc<std::sync::atomic::AtomicU32>> =
    std::sync::LazyLock::new(|| Arc::new(std::sync::atomic::AtomicU32::new(0)));

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RefreshMode {
    #[default]
    Incremental,
    NewOnly,
    MissingMetadata,
    Full,
}
impl RefreshMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Incremental => "incremental",
            Self::NewOnly => "new_only",
            Self::MissingMetadata => "missing_metadata",
            Self::Full => "full",
        }
    }
}
#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RefreshOptions {
    #[serde(default)]
    mode: RefreshMode,
}

pub struct ScanJobs {
    dispatch: tokio::sync::Mutex<()>,
    pub(crate) engine_busy: AtomicBool,
    pub(crate) local_resources: std::sync::OnceLock<media_node::resources::Sampler>,
    pub(crate) engine_tick: tokio::sync::Mutex<()>,
    pub(crate) scheduler_tick: tokio::sync::Mutex<()>,
    pub(crate) watch: crate::library_watch::LibraryWatch,
    pub(crate) cancel: Arc<AtomicBool>,
    /// Set when shutdown begins: the readiness probe answers 503 so load balancers stop routing.
    draining: AtomicBool,
    pub(crate) slots: Arc<Semaphore>,
    pub(crate) preparations: Arc<media_node::packaging::Preparations>,
    tasks: Mutex<Vec<JoinHandle<()>>>,
    pub(crate) cancellations: Mutex<std::collections::HashMap<String, Arc<AtomicBool>>>,
}
impl Default for ScanJobs {
    fn default() -> Self {
        Self {
            dispatch: tokio::sync::Mutex::new(()),
            engine_busy: AtomicBool::new(false),
            local_resources: std::sync::OnceLock::new(),
            engine_tick: tokio::sync::Mutex::new(()),
            scheduler_tick: tokio::sync::Mutex::new(()),
            watch: Default::default(),
            cancel: Arc::new(AtomicBool::new(false)),
            draining: AtomicBool::new(false),
            slots: Arc::new(Semaphore::new(2)),
            preparations: Arc::new(media_node::packaging::Preparations::default()),
            tasks: Mutex::new(Vec::new()),
            cancellations: Mutex::new(Default::default()),
        }
    }
}
impl Drop for ScanJobs {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
        if let Ok(tasks) = self.tasks.get_mut() {
            for task in tasks {
                task.abort();
            }
        }
    }
}
impl ScanJobs {
    pub fn cancel_all(&self) {
        self.cancel.store(true, Ordering::Release);
        if let Ok(tokens) = self.cancellations.lock() {
            for token in tokens.values() {
                token.store(true, Ordering::Release);
            }
        }
    }

    pub(crate) fn cancel_scan(&self, scan_id: &str) {
        if let Ok(tokens) = self.cancellations.lock()
            && let Some(token) = tokens.get(scan_id)
        {
            token.store(true, Ordering::Release);
        }
    }

    pub(crate) fn scan_active(&self, scan_id: &str) -> bool {
        self.cancellations
            .lock()
            .map(|tokens| tokens.contains_key(scan_id))
            .unwrap_or(true)
    }

    pub(crate) fn track_control(&self, task: JoinHandle<()>) {
        if let Ok(mut tasks) = self.tasks.lock() {
            tasks.retain(|task| !task.is_finished());
            tasks.push(task);
        } else {
            task.abort();
        }
    }

    pub fn reset(&self) {
        self.cancel.store(false, Ordering::Release);
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancel.load(Ordering::Acquire)
    }

    /// Stop accepting new work from load balancers (`/internal/v1/ready` answers 503) while
    /// in-flight requests finish. Irreversible: the process is shutting down.
    pub fn begin_draining(&self) {
        self.draining.store(true, Ordering::Release);
    }

    pub fn is_draining(&self) -> bool {
        self.draining.load(Ordering::Acquire)
    }

    pub async fn shutdown(&self) {
        self.cancel_all();
        self.slots.close();
        let tasks = self
            .tasks
            .lock()
            .map(|mut tasks| std::mem::take(&mut *tasks))
            .unwrap_or_default();
        for task in tasks {
            let _ = task.await;
        }
    }
}
#[derive(Clone)]
struct ScanState {
    auth: AuthState,
    root: PathBuf,
    jobs: Arc<ScanJobs>,
}
#[derive(Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
struct Status {
    status: String,
    discovered: i64,
    probed: i64,
    reused: i64,
    #[sqlx(skip)]
    errors: Vec<String>,
    #[serde(skip)]
    errors_json: String,
    errors_count: i64,
    warnings_count: i64,
    /// Why a queued scan has not started yet (`node_busy`, `node_offline`, `retry`,
    /// `prerequisite`, `dispatching`). The counters then describe the previous scan.
    #[sqlx(skip)]
    #[serde(skip_serializing_if = "Option::is_none")]
    waiting_reason: Option<String>,
    /// The category of the task occupying the node (`node_busy`) or the last error (`retry`).
    #[sqlx(skip)]
    #[serde(skip_serializing_if = "Option::is_none")]
    waiting_detail: Option<String>,
}

/// Explains a queued scan task using the same conditions the task engine checks before leasing
/// it. A queued scan whose library moved to another Media Node can never be leased (the engine
/// requires both to match) and blocks every new scan with 409: it is moved to the library's
/// current node first.
pub(crate) async fn waiting_reason(
    store: &crate::identity::IdentityStore,
    library: &str,
    now: i64,
) -> Result<Option<(String, Option<String>)>, sqlx::Error> {
    crate::database::query("UPDATE durable_tasks \
            SET node_id=(SELECT l.node_id FROM libraries l \
            WHERE l.id=durable_tasks.library_id),updated_at=? \
            WHERE category='scan' AND status='queued' AND lease_until IS NULL AND (library_id=? \
            OR library_id IN (SELECT library_id FROM library_folders WHERE parent_id=? \
            AND active=1)) AND EXISTS(SELECT 1 FROM libraries l WHERE l.id=durable_tasks.library_id \
            AND l.node_id!=durable_tasks.node_id)")
        .bind(now).bind(library).bind(library).execute(&store.pool).await?;
    let row: Option<(String, String, i64, String, i64, Option<String>)> =
        crate::database::query_as(
            "SELECT j.node_id,COALESCE(n.status,'revoked'),j.available_at,j.error,CAST(CASE \
                WHEN EXISTS(SELECT 1 FROM automation_dependencies d JOIN durable_tasks p \
                ON p.id=d.prerequisite_id WHERE d.task_id=j.id AND p.status!='completed') THEN 1 \
                ELSE 0 END AS BIGINT),COALESCE((SELECT b.category FROM durable_tasks b \
                WHERE b.node_id=j.node_id AND b.lease_until IS NOT NULL AND b.id!=j.id \
                ORDER BY b.started_at LIMIT 1),(SELECT b.category FROM durable_tasks b \
                WHERE b.node_id=j.node_id AND b.status='queued' AND b.lease_until IS NULL \
                AND b.available_at<=? AND b.id!=j.id AND (b.priority>j.priority \
                OR (b.priority=j.priority AND b.created_at<j.created_at)) \
                ORDER BY b.priority DESC,b.created_at,b.id LIMIT 1)) \
                FROM durable_tasks j \
                LEFT \
                JOIN media_nodes n ON n.id=j.node_id \
                WHERE (j.library_id=? OR j.library_id IN (SELECT library_id FROM library_folders \
                WHERE parent_id=? AND active=1)) AND j.category='scan' AND j.owner<>'library-monitor' \
                AND j.status='queued' AND j.lease_until IS NULL \
                ORDER BY j.created_at,j.id \
                LIMIT 1",
        )
        .bind(now)
        .bind(library)
        .bind(library)
        .fetch_optional(&store.pool)
        .await?;
    let Some((node, node_status, available_at, error, prerequisite, busy)) = row else {
        return Ok(None);
    };
    Ok(Some(if node != "local" && node_status != "connected" {
        ("node_offline".into(), None)
    } else if prerequisite != 0 {
        ("prerequisite".into(), None)
    } else if available_at > now {
        ("retry".into(), (!error.is_empty()).then_some(error))
    } else if let Some(category) = busy {
        ("node_busy".into(), Some(category))
    } else {
        ("dispatching".into(), None)
    }))
}
pub async fn router(
    auth: AuthState,
    root: PathBuf,
    jobs: Arc<ScanJobs>,
) -> Result<Router, sqlx::Error> {
    // Register this Core, then release only the work no live Core can finish: another Core
    // sharing the database (PostgreSQL) keeps its scans, run fences and staging.
    let now = media_contracts::protocol::unix_now();
    crate::core_instances::heartbeat(&auth.store, now).await?;
    crate::core_instances::reclaim_orphans(&auth.store, now, true).await?;
    Ok(Router::new()
        .route("/api/v1/admin/libraries/{id}/scan", get(status).post(start))
        .layer(DefaultBodyLimit::max(4096))
        .with_state(ScanState { auth, root, jobs }))
}
async fn authorize(
    state: &ScanState,
    headers: &HeaderMap,
    mutation: bool,
) -> Result<String, StatusCode> {
    let identity = state.auth.authenticate(headers).await?;
    if identity.user.role != Role::Administrator {
        return Err(StatusCode::FORBIDDEN);
    }
    if mutation {
        state.auth.require_csrf(headers, &identity)?;
    }
    Ok(identity.user.id)
}
async fn status(
    State(state): State<ScanState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Result<Json<Status>, StatusCode> {
    authorize(&state, &headers, false).await?;
    let exists: i64 = crate::database::query_scalar(
        "SELECT CAST(EXISTS(SELECT 1 FROM libraries WHERE id=?) AS INTEGER)",
    )
    .bind(&id)
    .fetch_one(&state.auth.store.pool)
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    if exists == 0 {
        return Err(StatusCode::NOT_FOUND);
    }
    // Clean up any orphaned durable scan_jobs row whose lease has already ended so the UI
    // never stays frozen on "En cours" when no task is active in the scheduler.
    let _ = crate::database::query(
        "UPDATE scan_jobs \
            SET status='error',errors_json='[\"Worker lease expired\"]',errors_count=1 \
            WHERE (library_id=? OR library_id IN (SELECT library_id FROM library_folders WHERE parent_id=? AND active=1)) \
            AND status IN ('queued','running') \
            AND (EXISTS(SELECT 1 FROM active_scan_runs r WHERE r.library_id=scan_jobs.library_id AND r.scan_id LIKE '%:%') \
            OR EXISTS(SELECT 1 FROM durable_tasks h WHERE h.category='scan' AND h.library_id=scan_jobs.library_id)) \
            AND NOT EXISTS(SELECT 1 FROM durable_tasks j WHERE j.category='scan' AND j.library_id=scan_jobs.library_id AND j.lease_until IS NOT NULL)",
    )
    .bind(&id)
    .bind(&id)
    .execute(&state.auth.store.pool)
    .await;

    let statuses: Vec<Status> = crate::database::query_as(
        "SELECT status,discovered,probed,reused,errors_json,errors_count,warnings_count FROM scan_jobs WHERE library_id=? OR library_id IN (SELECT library_id FROM library_folders WHERE parent_id=? AND active=1)",
    )
    .bind(&id)
    .bind(&id)
    .fetch_all(&state.auth.store.pool)
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

    let pending: Option<String> = crate::database::query_scalar(
        "SELECT status FROM durable_tasks WHERE (library_id=? OR library_id IN (SELECT library_id FROM library_folders WHERE parent_id=? AND active=1)) AND category='scan' AND owner<>'library-monitor' AND status IN ('running','queued','paused') ORDER BY CASE status WHEN 'running' THEN 1 WHEN 'queued' THEN 2 ELSE 3 END LIMIT 1"
    )
    .bind(&id)
    .bind(&id)
    .fetch_optional(&state.auth.store.pool)
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

    let mut status = Status {
        status: "idle".into(),
        discovered: 0,
        probed: 0,
        reused: 0,
        errors: vec![],
        errors_json: "[]".into(),
        errors_count: 0,
        warnings_count: 0,
        waiting_reason: None,
        waiting_detail: None,
    };
    for item in statuses {
        let rank = |s: &str| match s {
            "running" => 5,
            "queued" => 4,
            "error" => 3,
            "completed" => 2,
            _ => 1,
        };
        if rank(&item.status) > rank(&status.status) {
            status.status = item.status;
        }
        status.discovered += item.discovered;
        status.probed += item.probed;
        status.reused += item.reused;
        status.errors_count += item.errors_count;
        status.warnings_count += item.warnings_count;
        status.errors.extend(
            serde_json::from_str::<Vec<String>>(&item.errors_json)
                .unwrap_or_else(|_| vec!["État de scan illisible".into()]),
        );
    }
    // Only elevate or dispatch if scan_jobs isn't already reflecting an active state ("running" or "queued").
    // If durable_tasks has queued/running work but scan_jobs is idle or completed, ensure it doesn't report completed prematurely.
    if matches!(status.status.as_str(), "idle" | "completed")
        && let Some(pending_status) = pending
    {
        status.status = pending_status;
        let now = media_contracts::protocol::unix_now();
        if let Ok(Some((reason, detail))) = waiting_reason(&state.auth.store, &id, now).await {
            status.waiting_reason = Some(reason);
            status.waiting_detail = detail;
        }
        let _ = crate::scheduler::dispatch_once(&state.auth, &state.root, &state.jobs, now).await;
    }
    Ok(Json(status))
}
async fn start(
    State(state): State<ScanState>,
    Path(id): Path<String>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Result<(StatusCode, Json<serde_json::Value>), StatusCode> {
    let owner = authorize(&state, &headers, true).await?;
    let options: RefreshOptions = if body.is_empty() {
        RefreshOptions::default()
    } else {
        serde_json::from_slice(&body).map_err(|_| StatusCode::BAD_REQUEST)?
    };
    enqueue_for_owner(
        &state.auth,
        state.root,
        state.jobs,
        id,
        options.mode,
        &owner,
    )
    .await?;
    Ok((
        StatusCode::ACCEPTED,
        Json(
            serde_json::json!({"status":"queued","discovered":0,"probed":0,"reused":0,"errors":[],"errorsCount":0,"warningsCount":0}),
        ),
    ))
}

/// Cancel any background `library-monitor` poll on `library_id` (or its folders) so an explicit
/// manual or scheduled scan can start immediately without a 409 conflict.
pub(crate) async fn preempt_monitoring_polls(
    store: &crate::identity::IdentityStore,
    jobs: Option<&ScanJobs>,
    library_id: &str,
    now: i64,
) -> Result<(), sqlx::Error> {
    let active_monitors: Vec<(String, i64)> = crate::database::query_as(
        "SELECT id,attempt FROM durable_tasks \
         WHERE (library_id=? OR library_id IN (SELECT library_id FROM library_folders WHERE parent_id=? AND active=1)) \
         AND category='scan' AND owner='library-monitor' AND status IN ('queued','running','paused')",
    )
    .bind(library_id)
    .bind(library_id)
    .fetch_all(&store.pool)
    .await?;
    if active_monitors.is_empty() {
        return Ok(());
    }
    if let Some(jobs) = jobs {
        for (task_id, attempt) in &active_monitors {
            jobs.cancel_scan(&format!("{task_id}:{attempt}"));
        }
    }
    let _writer = store.task_writes.lock().await;
    crate::database::query(
        "UPDATE durable_tasks \
         SET status='cancelled',lease_until=NULL,lease_owner=NULL,finished_at=?,updated_at=?,error='Preempted by library scan' \
         WHERE (library_id=? OR library_id IN (SELECT library_id FROM library_folders WHERE parent_id=? AND active=1)) \
         AND category='scan' AND owner='library-monitor' AND status IN ('queued','running','paused')",
    )
    .bind(now)
    .bind(now)
    .bind(library_id)
    .bind(library_id)
    .execute(&store.pool)
    .await?;
    for (task_id, attempt) in &active_monitors {
        let fence = format!("{task_id}:{attempt}");
        crate::database::query("DELETE FROM active_scan_runs WHERE scan_id=?")
            .bind(&fence)
            .execute(&store.pool)
            .await?;
    }
    crate::database::query(
        "UPDATE scan_jobs SET status='idle' \
         WHERE (library_id=? OR library_id IN (SELECT library_id FROM library_folders WHERE parent_id=? AND active=1)) \
         AND status IN ('queued','running') \
         AND NOT EXISTS(SELECT 1 FROM durable_tasks j WHERE j.category='scan' AND j.owner<>'library-monitor' AND j.library_id=scan_jobs.library_id AND j.status IN ('queued','running','paused'))",
    )
    .bind(library_id)
    .bind(library_id)
    .execute(&store.pool)
    .await?;
    Ok(())
}

async fn enqueue_for_owner(
    auth: &AuthState,
    root: PathBuf,
    jobs: Arc<ScanJobs>,
    id: String,
    mode: RefreshMode,
    owner: &str,
) -> Result<(), StatusCode> {
    if jobs.is_cancelled() {
        return Err(StatusCode::SERVICE_UNAVAILABLE);
    }
    let dispatch = jobs.dispatch.lock().await;
    let mut scopes: Vec<String> = crate::database::query_scalar(
        "SELECT library_id FROM library_folders WHERE parent_id=? AND active=1 ORDER BY library_id",
    )
    .bind(&id)
    .fetch_all(&auth.store.pool)
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    scopes.push(id.clone());
    // Only another real scan conflicts: queued previews, chapter images, analyses
    // or background monitoring polls must never block a rescan of the library.
    let active: i64 = crate::database::query_scalar("SELECT COUNT(*) FROM durable_tasks WHERE (library_id=? OR library_id IN (SELECT library_id FROM library_folders WHERE parent_id=? AND active=1)) AND category='scan' AND owner<>'library-monitor' AND status IN ('queued','running','paused')")
        .bind(&id).bind(&id).fetch_one(&auth.store.pool).await.map_err(|_|StatusCode::INTERNAL_SERVER_ERROR)?;
    if active != 0 {
        return Err(StatusCode::CONFLICT);
    }
    let timestamp = media_contracts::protocol::unix_now();
    preempt_monitoring_polls(&auth.store, Some(&jobs), &id, timestamp)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    for scope in scopes {
        let key = uuid::Uuid::new_v4().to_string();
        crate::task_engine::enqueue_mode(
            &auth.store,
            &scope,
            owner,
            &key,
            200,
            timestamp,
            mode.as_str(),
        )
        .await
        .map_err(|err| match err {
            crate::task_engine::EngineError::Unavailable
            | crate::task_engine::EngineError::Invalid => StatusCode::BAD_REQUEST,
            crate::task_engine::EngineError::Capacity => StatusCode::TOO_MANY_REQUESTS,
            _ => StatusCode::INTERNAL_SERVER_ERROR,
        })?;
    }
    drop(dispatch);
    crate::scheduler::dispatch_once(auth, &root, &jobs, timestamp)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(())
}
/// Execute one already leased physical scope; never expands the parent a second time.
pub(crate) async fn execute_leased(
    auth: &AuthState,
    root: PathBuf,
    jobs: Arc<ScanJobs>,
    id: String,
    scan_id: String,
    mode: RefreshMode,
    is_monitor: bool,
) -> Result<(), StatusCode> {
    let _dispatch = jobs.dispatch.lock().await;
    enqueue_one(
        auth,
        root,
        jobs.clone(),
        id,
        mode,
        Some(scan_id),
        is_monitor,
    )
    .await
}
pub(crate) fn excluded_patterns(raw: &str) -> Vec<String> {
    raw.split(&[',', ';', '\n', '\r'][..])
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}
async fn enqueue_one(
    auth: &AuthState,
    root: PathBuf,
    jobs: Arc<ScanJobs>,
    id: String,
    mode: RefreshMode,
    supplied_scan_id: Option<String>,
    is_monitor: bool,
) -> Result<(), StatusCode> {
    let state = ScanState {
        auth: auth.clone(),
        root,
        jobs,
    };
    if state.jobs.cancel.load(Ordering::Acquire) {
        return Err(StatusCode::SERVICE_UNAVAILABLE);
    }
    let library: Option<(String, String, String, String)> = crate::database::query_as(
        "SELECT l.root, l.kind, l.node_id, l.excluded_patterns \
                FROM libraries l \
                JOIN media_nodes n ON n.id = l.node_id \
                WHERE l.id=? AND ((l.enabled=1 AND NOT EXISTS(SELECT 1 FROM library_folders own \
                WHERE own.library_id=l.id)) OR EXISTS(SELECT 1 FROM library_folders f \
                JOIN libraries parent ON parent.id=f.parent_id WHERE f.library_id=l.id \
                AND f.active=1 AND parent.enabled=1)) AND l.kind IN ('films', 'series', 'music') \
                AND n.status != 'revoked' AND l.id NOT IN ('fixture-films','fixture-series')",
    )
    .bind(&id)
    .fetch_optional(&state.auth.store.pool)
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let (root, kind, node_id, excluded_patterns_raw) = library.ok_or(StatusCode::BAD_REQUEST)?;
    let excluded_patterns = excluded_patterns(&excluded_patterns_raw);
    if node_id == "local" {
        crate::local_mounts::validate(std::path::Path::new(&root), &state.root)
            .await
            .map_err(|_| StatusCode::BAD_REQUEST)?;
    }
    if is_monitor && node_id == "local" {
        let active_job: i64 = crate::database::query_scalar(
            "SELECT COUNT(*) FROM scan_jobs WHERE library_id=? AND status IN ('queued','running')",
        )
        .bind(&id)
        .fetch_one(&state.auth.store.pool)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        if active_job != 0 {
            return Err(StatusCode::CONFLICT);
        }
        crate::database::query(
            "INSERT INTO scan_jobs(library_id,status,errors_count,warnings_count,refresh_mode) \
             VALUES(?,'idle',0,0,?) ON CONFLICT(library_id) DO NOTHING",
        )
        .bind(&id)
        .bind(mode.as_str())
        .execute(&state.auth.store.pool)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    } else {
        let result = crate::database::query("INSERT INTO scan_jobs(library_id,status,errors_count,warnings_count,refresh_mode) \
                VALUES(?,'queued',0,0,?) ON CONFLICT(library_id) DO UPDATE \
                SET refresh_mode=excluded.refresh_mode,status='queued',discovered=0,probed=0,reused=0,errors_json='[]',errors_count=0,warnings_count=0 \
                WHERE scan_jobs.status NOT IN ('queued','running')").bind(&id).bind(mode.as_str()).execute(&state.auth.store.pool).await.map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        if result.rows_affected() == 0 {
            return Err(StatusCode::CONFLICT);
        }
    }
    let scan_id = supplied_scan_id.unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
    crate::database::query("INSERT INTO active_scan_runs(library_id,scan_id,node_id) VALUES(?,?,?) ON CONFLICT(library_id) DO UPDATE SET scan_id=excluded.scan_id,node_id=excluded.node_id")
        .bind(&id).bind(&scan_id).bind(&node_id).execute(&state.auth.store.pool).await.map_err(|_|StatusCode::INTERNAL_SERVER_ERROR)?;
    let store = state.auth.store.clone();
    let slots = state.jobs.slots.clone();
    let cancel = Arc::new(AtomicBool::new(false));
    state
        .jobs
        .cancellations
        .lock()
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
        .insert(scan_id.clone(), cancel.clone());
    let runner_jobs = state.jobs.clone();
    let job_id = id.clone();
    let allowed_root = state.root.clone();
    let core_origin = state.auth.origin().to_owned();
    let task = tokio::spawn(async move {
        let scan_id_err = scan_id.clone();
        let store_err = store.clone();
        let node_id_err = node_id.clone();
        if node_id != "local" {
            let _ =
                crate::database::query("UPDATE scan_jobs SET status='running' WHERE library_id=? AND EXISTS(SELECT 1 FROM active_scan_runs r WHERE r.library_id=scan_jobs.library_id AND r.scan_id=?)")
                    .bind(&job_id).bind(&scan_id)
                    .execute(&store.pool)
                    .await;
            let excluded_for_remote = excluded_patterns.clone();
            if let Err(err_msg) = crate::nodes::dispatch_remote_scan(
                &store,
                &core_origin,
                &scan_id,
                &job_id,
                &node_id,
                &kind,
                &root,
                mode == RefreshMode::Full,
                excluded_for_remote,
            )
            .await
            {
                let detailed = if err_msg.contains("os error 13")
                    || err_msg.to_lowercase().contains("permission denied")
                {
                    format!(
                        "{err_msg} (le conteneur UID 10001 n'a pas accès à ce dossier ou ses fichiers ; vérifiez que les dossiers possèdent les droits d'exécution +x et lecture hôte, ex: chmod -R o+rX)"
                    )
                } else {
                    err_msg
                };
                let errors_json = serde_json::to_string(&vec![format!("Scan échoué: {detailed}")])
                    .unwrap_or_else(|_| "[\"Scan échoué\"]".into());
                let _ = inventory::fence::report(
                    &store_err,
                    inventory::ScanAttempt {
                        library_id: &job_id,
                        node_id: &node_id,
                        scan_id: &scan_id,
                    },
                    inventory::fence::JobReport::Failed {
                        errors_json: &errors_json,
                        reset_warnings: true,
                    },
                )
                .await;
            }
            if let Ok(mut tokens) = runner_jobs.cancellations.lock() {
                tokens.remove(&scan_id);
            }
            return;
        }
        let result: Result<(), Box<dyn std::error::Error + Send + Sync>> = async {
            let _permit = slots.acquire().await?;
            if cancel.load(Ordering::Acquire) || runner_jobs.is_cancelled() { return Err("Scan arrêté".into()); }
            if !is_monitor {
                crate::database::query("UPDATE scan_jobs SET status='running' WHERE library_id=? AND EXISTS(SELECT 1 FROM active_scan_runs r WHERE r.library_id=scan_jobs.library_id AND r.scan_id=?)").bind(&job_id).bind(&scan_id).execute(&store.pool).await?;
            }
            let root = crate::local_mounts::validate(std::path::Path::new(&root), &allowed_root).await?;
            // What this scan covers, taken before reading anything: a file that changes meanwhile
            // stays pending. Only a monitoring poll of films or series is limited to the folders
            // that changed; every other scan reads the whole library.
            let seen = runner_jobs.watch.begin(&job_id, is_monitor && kind != "music");
            let scope = seen.as_ref().and_then(|seen| seen.scope.as_ref());
            if kind == "music" {
                let count = crate::music::scan_fenced(&store, &job_id, &root, &cancel, Some(&scan_id)).await?;
                runner_jobs.watch.finish(&job_id, seen, media_contracts::protocol::unix_now());
                inventory::fence::report(
                    &store,
                    inventory::ScanAttempt { library_id: &job_id, node_id: "local", scan_id: &scan_id },
                    inventory::fence::JobReport::Counted { discovered: count as i64, probed: count as i64 },
                )
                .await?;
                if let Some((task_id, attempt_str)) = scan_id.split_once(':')
                    && let Ok(attempt) = attempt_str.parse::<i64>()
                {
                    let now = media_contracts::protocol::unix_now();
                    let _ = crate::task_engine::finish(
                        &store,
                        task_id,
                        attempt,
                        &node_id,
                        now,
                        None,
                    )
                    .await;
                    crate::task_engine::WAKE.notify_one();
                }
                return Ok(());
            }
            let cache = if mode == RefreshMode::Full { Default::default() } else { inventory::load_scan_cache(&store, &job_id).await? };
            let images = if mode == RefreshMode::Full { Default::default() } else { inventory::load_image_cache(&store, &job_id).await? };

            let store_stage = store.clone();
            let scan_id_stage = scan_id.clone();
            let job_id_stage = job_id.clone();
            let report = node::LocalNode.scan_library_streaming(
                &root,
                &kind,
                scope,
                &cache,
                &images,
                &cancel,
                100,
                &excluded_patterns,
                move |batch| {
                    let store = store_stage.clone();
                    let scan_id = scan_id_stage.clone();
                    let job_id = job_id_stage.clone();
                    async move {
                        let _effects = crate::task_engine::EFFECT_GATE.lock().await;
                        // Attempt, lease and owner are re-verified inside the staging transaction.
                        let attempt = inventory::ScanAttempt { library_id: &job_id, node_id: "local", scan_id: &scan_id };
                        match inventory::stage_fenced_batch(&store, attempt, &batch).await {
                            Ok(true) => Ok(()),
                            Ok(false) => Err(std::io::Error::other("Scan attempt fenced")),
                            Err(e) => Err(std::io::Error::other(e.to_string())),
                        }
                    }
                }
            ).await?;

            if cancel.load(Ordering::Acquire) {
                let _ = inventory::clean_staging(&store, &scan_id).await;
                return Err("Scan stopped or preempted for playback".into());
            }

            // In-process ordering with control actions only: the publication transaction itself
            // re-verifies attempt, lease and owner, and serializes the library across Cores.
            let _effects = crate::task_engine::EFFECT_GATE.lock().await;
            let attempt = inventory::ScanAttempt { library_id: &job_id, node_id: "local", scan_id: &scan_id };
            if inventory::publish_fenced_scan(&store, attempt, &root, report.complete && scope.is_none()).await?
                == inventory::Publication::Fenced
            {
                return Err("Tentative de scan expirée".into());
            }
            let conflicts = inventory::editorial_warnings(&store, &job_id).await?;
            // Editorial conflicts concern identifiers, not unreadable files.
            let total_errors = report.errors_count as i64;
            let total_warnings = (report.warnings_count as i64) + (conflicts.len() as i64);
            let errors: Vec<String> = report.errors.iter().chain(report.warnings.iter()).map(|issue| format!("{}: {}", issue.relative_path, issue.message)).chain(conflicts).take(100).collect();

            // Purge staging tables to strictly bound SQLite storage growth
            let _ = inventory::clean_staging(&store, &scan_id).await;

            // A limited scan only counted a few folders: the totals of the last whole scan stand.
            let should_report = if scope.is_some() {
                false
            } else if is_monitor {
                let prev: Option<(String, i64)> = crate::database::query_as(
                    "SELECT status, discovered FROM scan_jobs WHERE library_id=?",
                )
                .bind(&job_id)
                .fetch_optional(&store.pool)
                .await?;
                report.probed > 0
                    || prev.as_ref().is_none_or(|(status, discovered)| {
                        status == "idle" || *discovered != report.discovered as i64
                    })
            } else {
                true
            };
            if !report.interrupted {
                runner_jobs.watch.finish(&job_id, seen, media_contracts::protocol::unix_now());
            }
            if should_report {
                let errors_json = serde_json::to_string(&errors)?;
                inventory::fence::report(
                    &store,
                    attempt,
                    inventory::fence::JobReport::Finished {
                        // Unreadable subfolders are warnings (publication stays partial via
                        // `report.complete`); only an interrupted traversal fails the scan.
                        status: if report.interrupted { "error" } else { "completed" },
                        discovered: report.discovered as i64,
                        probed: report.probed as i64,
                        reused: report.reused as i64,
                        errors_json: &errors_json,
                        errors_count: total_errors,
                        warnings_count: total_warnings,
                    },
                )
                .await?;
            }
            if let Some((task_id, attempt_str)) = scan_id.split_once(':')
                && let Ok(attempt) = attempt_str.parse::<i64>()
            {
                let now = media_contracts::protocol::unix_now();
                let _ = crate::task_engine::finish(
                    &store,
                    task_id,
                    attempt,
                    &node_id,
                    now,
                    if report.interrupted { Some("Scan interrupted") } else { None },
                )
                .await;
                crate::task_engine::WAKE.notify_one();
            }
            Ok(())
        }.await;
        if let Err(e) = &result {
            eprintln!("[SCAN ERROR in job {}]: {:?}", job_id, e);
            let _ = inventory::clean_staging(&store_err, &scan_id_err).await;
            let err_str = e.to_string();
            let sanitized = if let Some(root_str) = allowed_root.to_str() {
                err_str.replace(root_str, "/media")
            } else {
                err_str
            };
            let detailed_msg = if sanitized.contains("os error 13")
                || sanitized.to_lowercase().contains("permission denied")
            {
                format!(
                    "{sanitized} (le conteneur UID 10001 n'a pas accès à ce dossier ou ses fichiers ; vérifiez que les dossiers possèdent les droits d'exécution +x et lecture hôte, ex: chmod -R o+rX)"
                )
            } else {
                sanitized
            };
            if !is_monitor {
                let err_msg = format!("Scan échoué: {detailed_msg}");
                let errors_json = serde_json::to_string(&vec![err_msg])
                    .unwrap_or_else(|_| "[\"Scan échoué ou interrompu\"]".into());
                let _ = inventory::fence::report(
                    &store,
                    inventory::ScanAttempt {
                        library_id: &job_id,
                        node_id: &node_id_err,
                        scan_id: &scan_id,
                    },
                    inventory::fence::JobReport::Failed {
                        errors_json: &errors_json,
                        reset_warnings: true,
                    },
                )
                .await;
            }
            if let Some((task_id, attempt_str)) = scan_id_err.split_once(':')
                && let Ok(attempt) = attempt_str.parse::<i64>()
            {
                let now = media_contracts::protocol::unix_now();
                let task_error = if LOCAL_STREAMS.load(Ordering::Relaxed) > 0
                    || detailed_msg.contains("preempted for playback")
                    || detailed_msg.contains("node_busy_playback_priority")
                    || detailed_msg.contains("preparation_busy")
                    || detailed_msg.contains("Scan arrêté")
                    || detailed_msg.contains("Music scan interrupted")
                {
                    "playback_preempted"
                } else {
                    detailed_msg.as_str()
                };
                let _ = crate::task_engine::finish(
                    &store_err,
                    task_id,
                    attempt,
                    &node_id_err,
                    now,
                    Some(task_error),
                )
                .await;
                crate::task_engine::WAKE.notify_one();
            }
        }
        if let Ok(mut tokens) = runner_jobs.cancellations.lock() {
            tokens.remove(&scan_id);
        }
    });
    let mut tasks = state
        .jobs
        .tasks
        .lock()
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    tasks.retain(|task| !task.is_finished());
    tasks.push(task);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        body::Body,
        http::{Request, header},
    };
    use http_body_util::BodyExt;
    use tower::ServiceExt;
    use zeroize::Zeroizing;

    #[tokio::test]
    async fn waiting_scan_explains_itself_and_follows_a_moved_library() {
        let temp = tempfile::tempdir().unwrap();
        let store = crate::identity::IdentityStore::open(&temp.path().join("db.sqlite"))
            .await
            .unwrap();
        let pool = &store.pool;
        crate::database::query(
            "INSERT INTO media_nodes(id,name,kind,status) VALUES('nas','NAS','remote','connected')",
        )
        .execute(pool)
        .await
        .unwrap();
        crate::database::query("INSERT INTO libraries(id,name,kind,node_id,root,enabled) VALUES('films','Films','films','nas','/media',1)").execute(pool).await.unwrap();
        // Queued while the library still lived on the local node: the engine can never lease it.
        crate::database::query("INSERT INTO durable_tasks(id,library_id,owner,idempotency_key,node_id,category,created_at,updated_at,available_at) VALUES('scan','films','admin','scan','local','scan',1,1,1)").execute(pool).await.unwrap();
        crate::database::query(
            "INSERT INTO durable_tasks(id,library_id,owner,idempotency_key,node_id,category,\
                status,attempt,lease_until,started_at,created_at,updated_at,available_at) \
                VALUES('prep','films','admin','prep','nas','prepare','running',1,9999999999,1,1,1,\
                1)",
        )
        .execute(pool)
        .await
        .unwrap();
        let reason = waiting_reason(&store, "films", 100).await.unwrap();
        assert_eq!(reason, Some(("node_busy".into(), Some("prepare".into()))));
        let node: String =
            crate::database::query_scalar("SELECT node_id FROM durable_tasks WHERE id='scan'")
                .fetch_one(pool)
                .await
                .unwrap();
        assert_eq!(
            node, "nas",
            "the queued scan follows its library to its current node"
        );

        crate::database::query("DELETE FROM durable_tasks WHERE id='prep'")
            .execute(pool)
            .await
            .unwrap();
        // Between two leases the node is briefly idle: the queued work that outranks the
        // scan still explains the wait, instead of flickering to "dispatching".
        crate::database::query(
            "INSERT INTO durable_tasks(id,library_id,owner,idempotency_key,node_id,category,\
                priority,created_at,updated_at,available_at) \
                VALUES('next','films','admin','next','nas','analyze',999,0,0,0)",
        )
        .execute(pool)
        .await
        .unwrap();
        assert_eq!(
            waiting_reason(&store, "films", 100).await.unwrap(),
            Some(("node_busy".into(), Some("analyze".into())))
        );
        crate::database::query("DELETE FROM durable_tasks WHERE id='next'")
            .execute(pool)
            .await
            .unwrap();
        assert_eq!(
            waiting_reason(&store, "films", 100).await.unwrap(),
            Some(("dispatching".into(), None))
        );
        crate::database::query(
            "UPDATE durable_tasks SET available_at=500,error='node timeout' WHERE id='scan'",
        )
        .execute(pool)
        .await
        .unwrap();
        assert_eq!(
            waiting_reason(&store, "films", 100).await.unwrap(),
            Some(("retry".into(), Some("node timeout".into())))
        );
        crate::database::query("UPDATE media_nodes SET status='disconnected' WHERE id='nas'")
            .execute(pool)
            .await
            .unwrap();
        assert_eq!(
            waiting_reason(&store, "films", 100).await.unwrap(),
            Some(("node_offline".into(), None))
        );
        crate::database::query("UPDATE durable_tasks SET status='completed' WHERE id='scan'")
            .execute(pool)
            .await
            .unwrap();
        assert_eq!(waiting_reason(&store, "films", 100).await.unwrap(), None);
    }

    #[tokio::test]
    async fn queued_scan_is_exclusive_and_shutdown_retains_inventory() {
        let temp = tempfile::tempdir().unwrap();
        let root = tokio::fs::canonicalize(temp.path()).await.unwrap();
        let store = crate::identity::IdentityStore::open(&root.join("db.sqlite"))
            .await
            .unwrap();
        store
            .bootstrap(
                "scan-admin",
                Zeroizing::new("synthetic job test password".into()),
            )
            .await
            .unwrap();
        crate::database::query("INSERT INTO libraries(id,name,kind,node_id,root,enabled) VALUES('films','Films','films','local',?,1)")
            .bind(root.to_str().unwrap())
            .execute(&store.pool)
            .await
            .unwrap();
        let auth = AuthState::new(store.clone(), "http://127.0.0.1:3000".into())
            .await
            .unwrap();
        let response = crate::auth::router(auth.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/auth/login")
                    .header(header::ORIGIN, "http://127.0.0.1:3000")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        r#"{"login":"scan-admin","password":"synthetic job test password"}"#,
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let cookie = response.headers()[header::SET_COOKIE]
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_owned();
        let login: serde_json::Value =
            serde_json::from_slice(&response.into_body().collect().await.unwrap().to_bytes())
                .unwrap();
        let mut headers = HeaderMap::new();
        headers.insert(header::COOKIE, cookie.parse().unwrap());
        headers.insert(header::ORIGIN, "http://127.0.0.1:3000".parse().unwrap());
        headers.insert(
            "x-csrf-token",
            login["csrfToken"].as_str().unwrap().parse().unwrap(),
        );
        let jobs = Arc::new(ScanJobs::default());
        // Hold all probe slots to prove queued jobs cannot race a second launch.
        let permits = jobs
            .slots
            .clone()
            .acquire_many_owned(u32::try_from(jobs.slots.available_permits()).unwrap())
            .await
            .unwrap();
        let state = ScanState {
            auth: auth.clone(),
            root: root.clone(),
            jobs: jobs.clone(),
        };
        assert_eq!(
            start(
                State(state.clone()),
                Path("films".into()),
                headers.clone(),
                axum::body::Bytes::new()
            )
            .await
            .unwrap()
            .0,
            StatusCode::ACCEPTED
        );
        assert_eq!(
            start(
                State(state.clone()),
                Path("films".into()),
                headers.clone(),
                axum::body::Bytes::new()
            )
            .await
            .err(),
            Some(StatusCode::CONFLICT)
        );
        assert_eq!(
            status(State(state.clone()), Path("films".into()), headers.clone())
                .await
                .unwrap()
                .0
                .status,
            "queued"
        );
        jobs.shutdown().await;
        drop(permits);
        assert_eq!(
            status(State(state.clone()), Path("films".into()), headers.clone())
                .await
                .unwrap()
                .0
                .status,
            "error"
        );
        assert_eq!(
            start(
                State(state),
                Path("films".into()),
                headers,
                axum::body::Bytes::new()
            )
            .await
            .err(),
            Some(StatusCode::SERVICE_UNAVAILABLE)
        );
        crate::database::query("UPDATE scan_jobs SET status='running'")
            .execute(&store.pool)
            .await
            .unwrap();
        let _ = router(auth, root, Arc::new(ScanJobs::default()))
            .await
            .unwrap();
        let status: String =
            crate::database::query_scalar("SELECT status FROM scan_jobs WHERE library_id='films'")
                .fetch_one(&store.pool)
                .await
                .unwrap();
        assert_eq!(status, "error");
        store.close().await;
    }

    #[tokio::test]
    async fn local_monitor_poll_is_not_prematurely_finished_by_previous_completed_scan_job() {
        let temp = tempfile::tempdir().unwrap();
        let root = tokio::fs::canonicalize(temp.path()).await.unwrap();
        let store = crate::identity::IdentityStore::open(&root.join("monitor.sqlite"))
            .await
            .unwrap();
        let pool = &store.pool;
        crate::database::query(
            "INSERT INTO libraries(id,name,kind,node_id,root,enabled,options_json) \
             VALUES('films','Films','films','local',?,1,'{\"realtimeMonitoring\":true}')",
        )
        .bind(root.to_str().unwrap())
        .execute(pool)
        .await
        .unwrap();
        // Simulate a library that already completed an earlier scan: scan_jobs stays 'completed'.
        crate::database::query(
            "INSERT INTO scan_jobs(library_id,status,discovered,probed,reused,errors_count,warnings_count,refresh_mode) \
             VALUES('films','completed',1,1,0,0,0,'incremental')",
        )
        .execute(pool)
        .await
        .unwrap();

        let auth = AuthState::new(store.clone(), "http://127.0.0.1:3000".into())
            .await
            .unwrap();
        let jobs = Arc::new(ScanJobs::default());
        let now = media_contracts::protocol::unix_now();
        // Hold all scan permits so the monitor scan stays active while dispatch_once ticks again.
        let permits = jobs
            .slots
            .clone()
            .acquire_many_owned(u32::try_from(jobs.slots.available_permits()).unwrap())
            .await
            .unwrap();

        // Queue and dispatch a local library-monitor poll.
        crate::scheduler::run_due(&auth, &root, &jobs, now + 120)
            .await
            .unwrap();
        crate::scheduler::dispatch_once(&auth, &root, &jobs, now + 120)
            .await
            .unwrap();

        // A second dispatch pass while the monitor scan is still running must NOT mark it completed
        // or clear its active_scan_runs fence because of the stale 'completed' scan_jobs row.
        crate::scheduler::dispatch_once(&auth, &root, &jobs, now + 121)
            .await
            .unwrap();

        let (status, lease_until): (String, Option<i64>) = crate::database::query_as(
            "SELECT status, lease_until FROM durable_tasks WHERE owner='library-monitor' ORDER BY created_at DESC LIMIT 1",
        )
        .fetch_one(pool)
        .await
        .unwrap();
        assert_eq!(
            status, "running",
            "local library-monitor must stay running while its scan task is active"
        );
        assert!(
            lease_until.is_some(),
            "local library-monitor lease must not be cleared prematurely"
        );
        let active_fences: i64 = crate::database::query_scalar(
            "SELECT COUNT(*) FROM active_scan_runs WHERE library_id='films'",
        )
        .fetch_one(pool)
        .await
        .unwrap();
        assert_eq!(
            active_fences, 1,
            "active_scan_runs fence must remain intact for the running local monitor"
        );

        // Release permits and let the monitor finish cleanly.
        drop(permits);
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            let current: String = crate::database::query_scalar(
                "SELECT status FROM durable_tasks WHERE owner='library-monitor' ORDER BY created_at DESC LIMIT 1",
            )
            .fetch_one(pool)
            .await
            .unwrap();
            if current == "completed" {
                break;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "local library-monitor did not complete cleanly (status={current})"
            );
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        }
        jobs.shutdown().await;
        store.close().await;
    }

    #[tokio::test]
    async fn default_options_enable_monitoring_and_orphaned_durable_scan_recovers() {
        let temp = tempfile::tempdir().unwrap();
        let root = tokio::fs::canonicalize(temp.path()).await.unwrap();
        let store = crate::identity::IdentityStore::open(&root.join("monitor-default.sqlite"))
            .await
            .unwrap();
        let pool = &store.pool;
        // Default options_json ('{}') omits realtimeMonitoring; LibraryOptions defaults it to true.
        crate::database::query(
            "INSERT INTO libraries(id,name,kind,node_id,root,enabled,options_json) \
             VALUES('films','Films','films','local',?,1,'{}')",
        )
        .bind(root.to_str().unwrap())
        .execute(pool)
        .await
        .unwrap();
        // Simulate an orphaned durable scan: durable task finished, active_scan_runs gone,
        // yet scan_jobs remained stuck in 'running' with stale refresh_mode='new_only'.
        crate::database::query(
            "INSERT INTO durable_tasks(id,library_id,node_id,owner,category,refresh_mode,status,priority,idempotency_key,available_at,created_at,updated_at,finished_at) \
             VALUES('old-scan','films','local','admin','scan','new_only','error',200,'old-scan',10,10,10,10)",
        )
        .execute(pool)
        .await
        .unwrap();
        crate::database::query(
            "INSERT INTO scan_jobs(library_id,status,discovered,probed,reused,errors_count,warnings_count,refresh_mode) \
             VALUES('films','running',0,0,0,0,0,'new_only')",
        )
        .execute(pool)
        .await
        .unwrap();

        let auth = AuthState::new(store.clone(), "http://127.0.0.1:3000".into())
            .await
            .unwrap();
        let jobs = Arc::new(ScanJobs::default());
        let now = media_contracts::protocol::unix_now();

        // run_due must queue a library-monitor poll even with default '{}' options_json.
        crate::scheduler::run_due(&auth, &root, &jobs, now + 120)
            .await
            .unwrap();
        let queued: i64 = crate::database::query_scalar(
            "SELECT COUNT(*) FROM durable_tasks WHERE library_id='films' AND owner='library-monitor' AND status='queued'",
        )
        .fetch_one(pool)
        .await
        .unwrap();
        assert_eq!(
            queued, 1,
            "default options_json must enable realtime monitoring"
        );

        // dispatch_once must recover the orphaned scan_jobs row and execute the monitor scan.
        crate::scheduler::dispatch_once(&auth, &root, &jobs, now + 120)
            .await
            .unwrap();
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            let current: String = crate::database::query_scalar(
                "SELECT status FROM durable_tasks WHERE owner='library-monitor' ORDER BY created_at DESC LIMIT 1",
            )
            .fetch_one(pool)
            .await
            .unwrap();
            if current == "completed" {
                break;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "recovered monitor scan did not complete (status={current})"
            );
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        }
        jobs.shutdown().await;
        store.close().await;
    }

    #[tokio::test]
    async fn local_monitor_playback_preemption_avoids_error_backoff() {
        let temp = tempfile::tempdir().unwrap();
        let root = tokio::fs::canonicalize(temp.path()).await.unwrap();
        let store = crate::identity::IdentityStore::open(&root.join("monitor-preempt.sqlite"))
            .await
            .unwrap();
        let pool = &store.pool;
        crate::database::query(
            "INSERT INTO libraries(id,name,kind,node_id,root,enabled,options_json) \
             VALUES('films','Films','films','local',?,1,'{\"realtimeMonitoring\":true}')",
        )
        .bind(root.to_str().unwrap())
        .execute(pool)
        .await
        .unwrap();

        let auth = AuthState::new(store.clone(), "http://127.0.0.1:3000".into())
            .await
            .unwrap();
        let jobs = Arc::new(ScanJobs::default());
        let now = media_contracts::protocol::unix_now();
        let permits = jobs
            .slots
            .clone()
            .acquire_many_owned(u32::try_from(jobs.slots.available_permits()).unwrap())
            .await
            .unwrap();

        crate::scheduler::run_due(&auth, &root, &jobs, now + 120)
            .await
            .unwrap();
        crate::scheduler::dispatch_once(&auth, &root, &jobs, now + 120)
            .await
            .unwrap();

        let (task_id, attempt): (String, i64) = crate::database::query_as(
            "SELECT id, attempt FROM durable_tasks WHERE owner='library-monitor' ORDER BY created_at DESC LIMIT 1",
        )
        .fetch_one(pool)
        .await
        .unwrap();
        // Cancel the running local monitor as playback preemption does, then release permits.
        jobs.cancel_scan(&format!("{task_id}:{attempt}"));
        drop(permits);

        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            let (status, failures, err_msg): (String, i64, String) = crate::database::query_as(
                "SELECT status, failure_count, error FROM durable_tasks WHERE id=?",
            )
            .bind(&task_id)
            .fetch_one(pool)
            .await
            .unwrap();
            if status != "running" {
                assert_ne!(
                    status, "error",
                    "playback preemption must not mark library-monitor as error (err={err_msg})"
                );
                assert_eq!(failures, 0);
                assert_eq!(err_msg, "playback_preempted");
                break;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "preempted monitor did not release lease"
            );
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        }
        jobs.shutdown().await;
        store.close().await;
    }

    #[tokio::test]
    async fn incremental_series_rescan_preserves_provider_metadata_and_external_ids() {
        let temp = tempfile::tempdir().unwrap();
        let root = tokio::fs::canonicalize(temp.path()).await.unwrap();
        let store = crate::identity::IdentityStore::open(&root.join("series-preserve.sqlite"))
            .await
            .unwrap();
        let pool = &store.pool;
        crate::database::query(
            "INSERT INTO libraries(id,name,kind,node_id,root,enabled) VALUES('shows','Shows','series','local',?,1)",
        )
        .bind(root.to_str().unwrap())
        .execute(pool)
        .await
        .unwrap();

        let make_ep = |rel: &str, ep_num: u32| media_contracts::inventory::ScannedFile {
            relative_path: rel.into(),
            identity_key: format!("show/s01e{ep_num:02}"),
            title: format!("S01E{ep_num:02}"),
            size: 1000,
            modified_ns: "1".into(),
            mime: "video/x-matroska".into(),
            series_identity_key: Some("show".into()),
            series_title: Some("Show".into()),
            series_year: Some(2024),
            season_number: Some(1),
            episode_number: Some(ep_num),
            ..Default::default()
        };

        // First scan publishes Show S01E01.
        inventory::stage_batch(
            &store,
            "scan-1",
            "shows",
            &inventory::InventoryBatch {
                scan_id: media_contracts::ids::ScanId::new("scan-1"),
                sequence: 1,
                files: vec![make_ep("Show/Season 1/Show.S01E01.mkv", 1)],
                errors: Vec::new(),
                warnings: Vec::new(),
            },
        )
        .await
        .unwrap();
        inventory::publish_staged_scan(&store, "scan-1", "shows", &root, true)
            .await
            .unwrap();

        // Provider enrichment writes TMDb ID and editorial metadata on the series work.
        crate::database::query(
            "UPDATE inventory_works SET title='Show Officiel', external_ids_json='{\"tmdb\":\"12345\"}', editorial_json='{\"plot\":\"Provider plot\",\"provenance\":\"extension:tmdb\"}' \
             WHERE library_id='shows' AND kind='series'",
        )
        .execute(pool)
        .await
        .unwrap();

        // Second incremental scan adds S01E02 (no tvshow.nfo on disk).
        let mut ep1_reused = make_ep("Show/Season 1/Show.S01E01.mkv", 1);
        ep1_reused.reused = true;
        inventory::stage_batch(
            &store,
            "scan-2",
            "shows",
            &inventory::InventoryBatch {
                scan_id: media_contracts::ids::ScanId::new("scan-2"),
                sequence: 1,
                files: vec![ep1_reused, make_ep("Show/Season 1/Show.S01E02.mkv", 2)],
                errors: Vec::new(),
                warnings: Vec::new(),
            },
        )
        .await
        .unwrap();
        inventory::publish_staged_scan(&store, "scan-2", "shows", &root, true)
            .await
            .unwrap();

        let (title, ext_ids, editorial): (String, String, String) = crate::database::query_as(
            "SELECT title, external_ids_json, editorial_json FROM inventory_works WHERE library_id='shows' AND kind='series'",
        )
        .fetch_one(pool)
        .await
        .unwrap();
        assert_eq!(title, "Show Officiel");
        assert!(ext_ids.contains("\"tmdb\":\"12345\""), "ext_ids={ext_ids}");
        assert!(editorial.contains("Provider plot"), "editorial={editorial}");
        let ep_count: i64 = crate::database::query_scalar(
            "SELECT COUNT(*) FROM inventory_works WHERE library_id='shows' AND kind='episode'",
        )
        .fetch_one(pool)
        .await
        .unwrap();
        assert_eq!(ep_count, 2);

        // Adding a later episode to an existing ongoing season advances the parent series's
        // `added_at` so it surfaces in "Recently Added", while respecting manual overrides.
        crate::database::query("UPDATE inventory_works SET added_at=1000 WHERE library_id='shows'")
            .execute(pool)
            .await
            .unwrap();
        let mut ep1_reused_again = make_ep("Show/Season 1/Show.S01E01.mkv", 1);
        ep1_reused_again.reused = true;
        let mut ep2_reused = make_ep("Show/Season 1/Show.S01E02.mkv", 2);
        ep2_reused.reused = true;
        inventory::stage_batch(
            &store,
            "scan-3",
            "shows",
            &inventory::InventoryBatch {
                scan_id: media_contracts::ids::ScanId::new("scan-3"),
                sequence: 1,
                files: vec![
                    ep1_reused_again,
                    ep2_reused,
                    make_ep("Show/Season 1/Show.S01E03.mkv", 3),
                ],
                errors: Vec::new(),
                warnings: Vec::new(),
            },
        )
        .await
        .unwrap();
        inventory::publish_staged_scan(&store, "scan-3", "shows", &root, true)
            .await
            .unwrap();
        let (series_added, ep_cached): (i64, i64) = crate::database::query_as(
            "SELECT added_at, episode_count_cached FROM inventory_works WHERE library_id='shows' AND kind='series'",
        )
        .fetch_one(pool)
        .await
        .unwrap();
        assert!(
            series_added > 1000,
            "adding an episode to an ongoing season must advance the parent series added_at (got {series_added})"
        );
        assert_eq!(ep_cached, 3);
        store.close().await;
    }
}
