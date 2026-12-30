//! One pass over a link: read the other side, compare, write here, send there.
//!
//! A full pass reads both libraries, every hour. In between, a light one looks every five minutes at the
//! titles played last over there and at those whose state changed here. Nothing is written when nothing
//! changed, so an idle NAS disk can sleep.

use super::{
    Configured,
    client::{Failure, Item, Kind, Server},
    now,
    rules::{Change, Direction, Opinion, settle},
};
use crate::{
    auth::{AuthState, AuthUser},
    consolidation::normalize_match_title,
    database::{query, query_as, query_scalar},
    identity::Role,
    scans::ScanJobs,
    sync::{Standing, Work, set_feedback, set_watched, state, works},
};
use axum::http::StatusCode;
use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, LazyLock, Mutex},
    time::{Duration, Instant},
};
use tokio::sync::Notify;

const LIGHT_EVERY: i64 = 300;
const FULL_EVERY: i64 = 3600;
/// After an unreachable server, or a failure of ours.
const RETRY_AFTER: i64 = 600;
/// A pass stops sending after this long; the rest leaves with the next one.
const SEND_FOR: Duration = Duration::from_secs(300);
const PASS_LASTS: Duration = Duration::from_secs(900);
const MAX_CHANGED: i64 = 200;
/// Writes per transaction: the database stays available to the others.
const BATCH: usize = 200;

static WAKE: Notify = Notify::const_new();
/// Last pass of each link, by device. Kept in memory: one that changed nothing is not worth a write.
static SEEN: LazyLock<Mutex<HashMap<String, i64>>> = LazyLock::new(Mutex::default);

pub(super) fn wake() {
    WAKE.notify_one();
}

pub(super) fn last_seen(device: &str) -> i64 {
    let seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    seen.get(device).copied().unwrap_or_default()
}

pub(super) fn saw(device: &str, at: i64) {
    let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    seen.insert(device.to_owned(), at);
}

pub(crate) async fn watch(auth: AuthState, jobs: Arc<ScanJobs>) {
    loop {
        tokio::select! {
            _ = tokio::time::sleep(Duration::from_secs(15)) => {},
            _ = WAKE.notified() => {},
        }
        if jobs.is_cancelled() {
            break;
        }
        if let Err(error) = tick(&auth).await {
            eprintln!("Jellyfin synchronisation failed ({error}); retrying on next tick");
        }
    }
}

#[derive(sqlx::FromRow)]
struct Link {
    user_id: String,
    role: Role,
    device: String,
    token: String,
    remote_user: String,
    direction: String,
    checked_at: i64,
    full_at: i64,
    problem: Option<String>,
}

/// Every link whose time has come, one after another. One Core at a time does it.
pub(super) async fn tick(auth: &AuthState) -> Result<(), sqlx::Error> {
    let Some(configured) = Configured::load(&auth.store).await? else {
        return Ok(());
    };
    let lock = if auth.store.is_postgres() {
        match crate::database::try_session_lock(&auth.store.pool, "aether:jellyfin-sync").await? {
            Some(lock) => Some(lock),
            None => return Ok(()),
        }
    } else {
        None
    };
    let result = run_due(auth, &configured).await;
    if let Some(lock) = lock {
        lock.release().await;
    }
    result
}

async fn run_due(auth: &AuthState, configured: &Configured) -> Result<(), sqlx::Error> {
    let links: Vec<Link> = query_as(
        "SELECT l.user_id,u.role,l.device,l.token,l.remote_user,l.direction,l.checked_at,l.full_at,l.problem \
         FROM jellyfin_links l JOIN users u ON u.id=l.user_id \
         WHERE u.disabled_at IS NULL \
           AND NOT EXISTS(SELECT 1 FROM account_profiles ap JOIN users o ON o.id=ap.owner_id \
                          WHERE ap.user_id=u.id AND o.disabled_at IS NOT NULL) \
         ORDER BY l.full_at,l.user_id",
    )
    .fetch_all(&auth.store.pool)
    .await?;
    for link in links {
        let at = now();
        let asked = link.full_at == 0;
        let wait = match link.problem.as_deref() {
            // Only the member can link again.
            Some("denied") if !asked => continue,
            Some(_) => RETRY_AFTER,
            None => LIGHT_EVERY,
        };
        if !asked && link.checked_at.max(last_seen(&link.device)) + wait > at {
            continue;
        }
        // Outside the hours allowed to a child, their account does nothing at all.
        if link.role == Role::User
            && !crate::product::access_now(&auth.store, &link.user_id, at)
                .await
                .unwrap_or(false)
        {
            continue;
        }
        let full = asked || link.full_at + FULL_EVERY <= at;
        let server = configured.server(&link.device, Some(link.token.clone()));
        let result = tokio::time::timeout(PASS_LASTS, link.pass(auth, &server, full))
            .await
            .unwrap_or(Err(Stop::Theirs(Failure::Down)));
        link.record(auth, full, result).await?;
    }
    Ok(())
}

#[derive(Debug)]
enum Stop {
    Theirs(Failure),
    Ours(String),
}
impl From<Failure> for Stop {
    fn from(failure: Failure) -> Self {
        Self::Theirs(failure)
    }
}
impl From<sqlx::Error> for Stop {
    fn from(error: sqlx::Error) -> Self {
        Self::Ours(error.to_string())
    }
}
impl From<StatusCode> for Stop {
    fn from(status: StatusCode) -> Self {
        Self::Ours(status.to_string())
    }
}

#[derive(Debug, Default)]
struct Report {
    changed: bool,
    /// Some changes are still to be sent.
    more: bool,
    /// Titles found on both sides, and those of Jellyfin that Aether does not have.
    counts: Option<(i64, i64)>,
}

/// A title of ours, with the member's opinion in the terms of `rules`.
struct Mine {
    work: String,
    standing: Standing,
    opinion: Opinion,
}

impl Mine {
    fn new(work: String, standing: Standing) -> Self {
        let opinion = Opinion {
            watched: standing.watched,
            favorite: standing.favorite,
            rating: standing.rating.map(|r| (r * 2.0).round() as i64),
            position: if standing.watched {
                0.0
            } else {
                standing.position
            },
        };
        Self {
            work,
            standing,
            opinion,
        }
    }
}

/// To send over there, and what both sides agree on once it is done.
struct Parcel {
    item: String,
    work: String,
    change: Change,
    at: Option<i64>,
    agreed: Opinion,
}

type Known = HashMap<String, (String, Opinion)>;

impl Link {
    async fn record(
        &self,
        auth: &AuthState,
        full: bool,
        result: Result<Report, Stop>,
    ) -> Result<(), sqlx::Error> {
        let at = now();
        saw(&self.device, at);
        // The device changes with each link: a pass of the former one does not touch the new. Nor does a
        // pass made in the former direction.
        match result {
            Ok(report) => {
                // Other Cores read the date in the database; alone on SQLite, only news is worth a write.
                if full || report.changed || self.problem.is_some() || auth.store.is_postgres() {
                    let full_at = match (full, report.more) {
                        (true, true) => 0,
                        (true, false) => at,
                        _ => self.full_at,
                    };
                    query(
                        "UPDATE jellyfin_links SET checked_at=?,problem=NULL,full_at=? \
                         WHERE user_id=? AND device=? AND direction=?",
                    )
                    .bind(at)
                    .bind(full_at)
                    .bind(&self.user_id)
                    .bind(&self.device)
                    .bind(&self.direction)
                    .execute(&auth.store.pool)
                    .await?;
                }
                if let Some((matched, unmatched)) = report.counts {
                    query(
                        "UPDATE jellyfin_links SET matched=?,unmatched=? WHERE user_id=? AND device=? \
                         AND (matched<>? OR unmatched<>?)",
                    )
                    .bind(matched)
                    .bind(unmatched)
                    .bind(&self.user_id)
                    .bind(&self.device)
                    .bind(matched)
                    .bind(unmatched)
                    .execute(&auth.store.pool)
                    .await?;
                }
            }
            Err(stop) => {
                let problem = match &stop {
                    Stop::Theirs(Failure::Denied) => Some("denied"),
                    Stop::Theirs(_) => Some("down"),
                    Stop::Ours(error) => {
                        // Ours to fix: nothing the member could do.
                        eprintln!("Jellyfin synchronisation pass failed ({error}); retrying later");
                        None
                    }
                };
                // No longer "asked for now" (0), still due at the next try.
                if self.full_at == 0 || self.problem.as_deref() != problem {
                    query(
                        "UPDATE jellyfin_links SET problem=?,full_at=CASE WHEN full_at=0 THEN 1 ELSE full_at END \
                         WHERE user_id=? AND device=?",
                    )
                    .bind(problem)
                    .bind(&self.user_id)
                    .bind(&self.device)
                    .execute(&auth.store.pool)
                    .await?;
                }
            }
        }
        Ok(())
    }

    fn user(&self) -> AuthUser {
        AuthUser {
            id: self.user_id.clone(),
            login: String::new(),
            role: self.role,
            display_name: None,
            sso: None,
        }
    }

    async fn pass(&self, auth: &AuthState, server: &Server, full: bool) -> Result<Report, Stop> {
        let direction = Direction::parse(&self.direction);
        let mut report = Report::default();
        let (items, known) = if full {
            let items = server.library(&self.remote_user).await?;
            let known = self.known(auth, None).await?;
            // A library that suddenly looks empty is a server starting up or a missing disk.
            if items.is_empty() && !known.is_empty() {
                return Err(Failure::Down.into());
            }
            (items, known)
        } else {
            let mut items = server.recent(&self.remote_user).await?;
            if direction.writes() {
                let read: HashSet<&str> = items.iter().map(|item| item.id.as_str()).collect();
                let mut changed = self.changed_here(auth).await?;
                changed.retain(|id| !read.contains(id.as_str()));
                items.extend(server.some(&self.remote_user, &changed).await?);
            }
            let known = self.known(auth, Some(&items)).await?;
            (items, known)
        };
        let (mut mine, pairs) = if full {
            let mut library = vec![];
            let user = self.user();
            let mut after = String::new();
            loop {
                let (page, next) = works(auth, &user, &after, 500).await?;
                library.extend(page);
                match next {
                    Some(next) => after = next,
                    None => break,
                }
            }
            let total = items.len();
            self.forget(auth, &known, &items).await?;
            let (mine, pairs) = pair(library, items);
            report.counts = Some((pairs.len() as i64, (total - pairs.len()) as i64));
            (mine, pairs)
        } else {
            // Titles never paired wait for the next full pass.
            let mut conn = auth.store.pool.acquire().await?;
            let (mut mine, mut places, mut pairs) = (vec![], HashMap::new(), vec![]);
            for item in items {
                let Some((work, _)) = known.get(&item.id) else {
                    continue;
                };
                let place = match places.get(work) {
                    Some(place) => *place,
                    None => {
                        let standing = state(&mut conn, &self.user_id, work).await?;
                        mine.push(Mine::new(work.clone(), standing));
                        places.insert(work.clone(), mine.len() - 1);
                        mine.len() - 1
                    }
                };
                pairs.push((item, place));
            }
            (mine, pairs)
        };
        let playing: HashSet<String> = query_scalar(
            "SELECT COALESCE(gm.group_id,a.work_id) FROM active_playbacks a \
             JOIN sessions s ON s.token_hash=a.session_hash \
             LEFT JOIN media_group_members gm ON gm.work_id=a.work_id \
             WHERE s.user_id=? AND a.updated_at>?",
        )
        .bind(&self.user_id)
        .bind(now() - 120)
        .fetch_all(&auth.store.pool)
        .await?
        .into_iter()
        .collect();
        let settings = crate::server_settings::load(&auth.store).await?;

        let mut local: Vec<(usize, Item, Change, Option<Opinion>)> = vec![];
        let mut agreed: Vec<(String, String, Opinion)> = vec![];
        let mut outgoing: Vec<Parcel> = vec![];
        for (mut item, place) in pairs {
            let ours = &mut mine[place];
            // Being watched here right now: the player holds the pen.
            if playing.contains(&ours.work) {
                continue;
            }
            if item.duration <= 0.0 {
                item.duration = ours.standing.duration;
            }
            // Aether does not resume a film barely started or almost over.
            let percent = item.opinion.position / item.duration.max(1.0) * 100.0;
            if item.opinion.watched
                || percent < f64::from(settings.min_resume_pct)
                || percent >= f64::from(settings.max_resume_pct)
                || item.duration < f64::from(settings.min_resume_duration_seconds)
            {
                item.opinion.position = 0.0;
            }
            // A title paired with another film since then: the former agreement is worth nothing.
            let base = known
                .get(&item.id)
                .filter(|(work, _)| *work == ours.work)
                .map(|(_, opinion)| opinion);
            let plan = settle(
                direction,
                base,
                &ours.opinion,
                &item.opinion,
                ours.standing.updated_at,
                item.played_at.unwrap_or_default(),
            );
            let settled = plan.there.is_empty();
            if !settled {
                outgoing.push(Parcel {
                    item: item.id.clone(),
                    work: ours.work.clone(),
                    at: if plan.there.watched == Some(true) {
                        ours.standing.watched_at()
                    } else {
                        Some(ours.standing.updated_at).filter(|at| *at > 0)
                    },
                    change: plan.there,
                    agreed: plan.agreed.clone(),
                });
            }
            let news = base != Some(&plan.agreed);
            if !plan.here.is_empty() {
                // The next copy of the same title must see it.
                ours.opinion.watched |= plan.here.watched == Some(true);
                ours.opinion.favorite |= plan.here.favorite == Some(true);
                ours.opinion.rating = plan.here.rating.or(ours.opinion.rating);
                ours.opinion.position = match plan.here.position {
                    _ if ours.opinion.watched => 0.0,
                    Some(position) => position,
                    None => ours.opinion.position,
                };
                local.push((place, item, plan.here, settled.then_some(plan.agreed)));
            } else if settled && news {
                agreed.push((item.id, ours.work.clone(), plan.agreed));
            }
        }
        report.changed = !local.is_empty() || !outgoing.is_empty();
        self.write(auth, &mut mine, local, &mut outgoing, &mut agreed)
            .await?;
        self.remember(auth, &agreed).await?;
        report.more = self.send(auth, server, outgoing).await?;
        Ok(report)
    }

    /// Writes here what changed over there. Read a moment ago: a title the member touched since then is
    /// left alone, and compared again next time.
    async fn write(
        &self,
        auth: &AuthState,
        mine: &mut [Mine],
        mut local: Vec<(usize, Item, Change, Option<Opinion>)>,
        outgoing: &mut Vec<Parcel>,
        agreed: &mut Vec<(String, String, Opinion)>,
    ) -> Result<(), Stop> {
        while !local.is_empty() {
            let rest = local.split_off(local.len().min(BATCH));
            let mut conn = auth.store.pool.acquire().await?;
            let mut tx = crate::database::begin_write(&mut conn).await?;
            // Unlinked, or turned the other way, while we were reading: nothing of this holds any more.
            let current: Option<i64> = query_scalar(
                "SELECT 1 FROM jellyfin_links WHERE user_id=? AND device=? AND direction=?",
            )
            .bind(&self.user_id)
            .bind(&self.device)
            .bind(&self.direction)
            .fetch_optional(&mut *tx)
            .await?;
            if current.is_none() {
                outgoing.clear();
                agreed.clear();
                return Ok(());
            }
            for (place, item, change, settled) in std::mem::replace(&mut local, rest) {
                let ours = &mut mine[place];
                let current = state(&mut tx, &self.user_id, &ours.work).await?;
                if current.revision != ours.standing.revision {
                    outgoing.retain(|parcel| parcel.item != item.id);
                    continue;
                }
                if change.watched == Some(true) {
                    set_watched(
                        &mut tx,
                        &self.user_id,
                        &ours.work,
                        true,
                        item.duration,
                        item.played_at,
                    )
                    .await?;
                }
                if change.favorite.is_some() || change.rating.is_some() {
                    let rating = change.rating.map(|r| r as f64 / 2.0);
                    set_feedback(&mut tx, &self.user_id, &ours.work, change.favorite, rating)
                        .await?;
                }
                if let Some(position) = change.position {
                    query(
                        "INSERT INTO playback_progress(user_id,work_id,position_seconds,duration_seconds,watched,revision,updated_at) \
                         VALUES(?,?,?,?,0,1,?) ON CONFLICT(user_id,work_id) DO UPDATE \
                         SET position_seconds=excluded.position_seconds,duration_seconds=excluded.duration_seconds, \
                             revision=playback_progress.revision+1,updated_at=excluded.updated_at \
                         WHERE playback_progress.watched=0",
                    )
                    .bind(&self.user_id)
                    .bind(&ours.work)
                    .bind(position.min(item.duration))
                    .bind(item.duration)
                    .bind(item.played_at.unwrap_or_else(now).clamp(0, now()))
                    .execute(&mut *tx)
                    .await?;
                }
                ours.standing.revision = state(&mut tx, &self.user_id, &ours.work).await?.revision;
                if let Some(opinion) = settled {
                    agreed.push((item.id, ours.work.clone(), opinion));
                }
            }
            crate::database::commit(tx).await?;
        }
        Ok(())
    }

    /// True when time ran out before the end.
    async fn send(
        &self,
        auth: &AuthState,
        server: &Server,
        outgoing: Vec<Parcel>,
    ) -> Result<bool, Stop> {
        let started = Instant::now();
        let mut done = vec![];
        let mut result = Ok(false);
        for parcel in outgoing {
            if started.elapsed() > SEND_FOR {
                result = Ok(true);
                break;
            }
            match server
                .send(&self.remote_user, &parcel.item, &parcel.change, parcel.at)
                .await
            {
                Ok(()) => done.push((parcel.item, parcel.work, parcel.agreed)),
                // Removed over there meanwhile: the others still leave.
                Err(Failure::Gone) => {}
                Err(failure) => {
                    result = Err(failure.into());
                    break;
                }
            }
            if done.len() >= BATCH {
                self.remember(auth, &std::mem::take(&mut done)).await?;
            }
        }
        self.remember(auth, &done).await?;
        result
    }

    /// The last agreement, for every title or for these.
    async fn known(&self, auth: &AuthState, only: Option<&[Item]>) -> Result<Known, sqlx::Error> {
        type Row = (String, String, i64, i64, Option<i64>, f64);
        const COLUMNS: &str = "item_id,work_id,watched,favorite,rating,position_seconds";
        let mut rows: Vec<Row> = vec![];
        match only {
            None => {
                rows = query_as(
                    "SELECT item_id,work_id,watched,favorite,rating,position_seconds FROM jellyfin_items WHERE user_id=?",
                )
                .bind(&self.user_id)
                .fetch_all(&auth.store.pool)
                .await?;
            }
            Some(items) => {
                for items in items.chunks(BATCH) {
                    let marks = vec!["?"; items.len()].join(",");
                    let sql = crate::database::normalize_sql(&format!(
                        "SELECT {COLUMNS} FROM jellyfin_items WHERE user_id=? AND item_id IN ({marks})"
                    ));
                    let mut query = sqlx::query_as::<_, Row>(sqlx::AssertSqlSafe(sql));
                    query = query.bind(&self.user_id);
                    for item in items {
                        query = query.bind(&item.id);
                    }
                    rows.extend(query.fetch_all(&auth.store.pool).await?);
                }
            }
        }
        Ok(rows
            .into_iter()
            .map(|(item, work, watched, favorite, rating, position)| {
                let opinion = Opinion {
                    watched: watched == 1,
                    favorite: favorite == 1,
                    rating,
                    position,
                };
                (item, (work, opinion))
            })
            .collect())
    }

    /// Paired titles whose state here is no longer the one agreed on.
    async fn changed_here(&self, auth: &AuthState) -> Result<Vec<String>, sqlx::Error> {
        query_scalar(
            "SELECT i.item_id FROM jellyfin_items i \
             LEFT JOIN playback_progress p ON p.user_id=i.user_id AND p.work_id=i.work_id \
             LEFT JOIN work_feedback f ON f.user_id=i.user_id AND f.work_id=i.work_id \
             WHERE i.user_id=? AND (COALESCE(p.watched,0)<>i.watched OR COALESCE(f.favorite,0)<>i.favorite \
                 OR COALESCE(f.rating,0)*2<>COALESCE(i.rating,0) \
                 OR (COALESCE(p.watched,0)=0 AND ABS(COALESCE(p.position_seconds,0)-i.position_seconds)>5)) \
             ORDER BY COALESCE(p.updated_at,0) DESC,i.item_id LIMIT ?",
        )
        .bind(&self.user_id)
        .bind(MAX_CHANGED)
        .fetch_all(&auth.store.pool)
        .await
    }

    /// A title removed over there is no longer compared. If it comes back, it starts from nothing.
    async fn forget(
        &self,
        auth: &AuthState,
        known: &Known,
        items: &[Item],
    ) -> Result<(), sqlx::Error> {
        let present: HashSet<&str> = items.iter().map(|item| item.id.as_str()).collect();
        for id in known.keys().filter(|id| !present.contains(id.as_str())) {
            query("DELETE FROM jellyfin_items WHERE user_id=? AND item_id=?")
                .bind(&self.user_id)
                .bind(id)
                .execute(&auth.store.pool)
                .await?;
        }
        Ok(())
    }

    async fn remember(
        &self,
        auth: &AuthState,
        agreed: &[(String, String, Opinion)],
    ) -> Result<(), sqlx::Error> {
        for agreed in agreed.chunks(BATCH) {
            let mut conn = auth.store.pool.acquire().await?;
            let mut tx = crate::database::begin_write(&mut conn).await?;
            for (item, work, opinion) in agreed {
                // Nothing to remember once the member has unlinked, or linked another account.
                query(
                    "INSERT INTO jellyfin_items(user_id,item_id,work_id,watched,favorite,rating,position_seconds) \
                     SELECT l.user_id,?,?,?,?,?,? FROM jellyfin_links l WHERE l.user_id=? AND l.device=? AND l.direction=? \
                     ON CONFLICT(user_id,item_id) DO UPDATE SET work_id=excluded.work_id,watched=excluded.watched, \
                         favorite=excluded.favorite,rating=excluded.rating,position_seconds=excluded.position_seconds",
                )
                .bind(item)
                .bind(work)
                .bind(i64::from(opinion.watched))
                .bind(i64::from(opinion.favorite))
                .bind(opinion.rating)
                .bind(opinion.position)
                .bind(&self.user_id)
                .bind(&self.device)
                .bind(&self.direction)
                .execute(&mut *tx)
                .await?;
            }
            crate::database::commit(tx).await?;
        }
        Ok(())
    }
}

/// Pairs both libraries: by identifier first, then by title and year. An episode follows its series,
/// by season and number.
fn pair(library: Vec<Work>, items: Vec<Item>) -> (Vec<Mine>, Vec<(Item, usize)>) {
    let mut mine: Vec<Mine> = vec![];
    let mut places: HashMap<String, usize> = HashMap::new();
    let mut by_id: HashMap<(bool, String, String), usize> = HashMap::new();
    // `None`: two different films share this title and year.
    let mut by_title: HashMap<(bool, String, i64), Option<usize>> = HashMap::new();
    let mut episodes: HashMap<(String, i64, i64), usize> = HashMap::new();
    for work in library {
        // Copies grouped by the catalogue come back under the same identity.
        let place = *places.entry(work.id.clone()).or_insert_with(|| {
            mine.push(Mine::new(work.id.clone(), work.state.clone()));
            mine.len() - 1
        });
        if work.kind == "episode" {
            if let (Some(series), Some(season), Some(episode)) =
                (work.series, work.season, work.episode)
            {
                episodes.entry((series, season, episode)).or_insert(place);
            }
            continue;
        }
        let film = work.kind == "film";
        for (source, id) in work.ids {
            by_id.entry((film, source, id)).or_insert(place);
        }
        if let Some(year) = work.year {
            by_title
                .entry((film, normalize_match_title(&work.title), year))
                .and_modify(|known| *known = known.filter(|known| *known == place))
                .or_insert(Some(place));
        }
    }
    let find = |item: &Item| {
        let film = item.kind == Kind::Film;
        ["tmdb", "imdb", "tvdb"]
            .into_iter()
            .filter_map(|source| Some((film, source.to_owned(), item.ids.get(source)?.clone())))
            .find_map(|key| by_id.get(&key).copied())
            .or_else(|| {
                let key = (film, normalize_match_title(&item.title), item.year?);
                by_title.get(&key).copied().flatten()
            })
    };
    let series: HashMap<String, String> = items
        .iter()
        .filter(|item| item.kind == Kind::Series)
        .filter_map(|item| Some((item.id.clone(), mine[find(item)?].work.clone())))
        .collect();
    let pairs = items
        .into_iter()
        .filter_map(|item| {
            let place = match (item.kind, &item.series, item.number) {
                (Kind::Episode, Some(id), Some((season, episode))) => episodes
                    .get(&(series.get(id)?.clone(), season, episode))
                    .copied(),
                _ => find(&item),
            }?;
            Some((item, place))
        })
        .collect();
    (mine, pairs)
}
