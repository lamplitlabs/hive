//! `/api/v1/chat/background`: the sessions the fleet runs on its own.
//!
//! Beside the owner's conversations and the tasks the owner gave, agents
//! work without being asked: self-improvement, pull request reviews,
//! research, lead sittings, votes, clean-up. Each is a job in the store,
//! run by an agent in a harness session. The Sessions page lists them as
//! background sessions, by category, and opens one like any other session.
//!
//! A background session is a fold of jobs: every job that does not belong
//! to an owner's task (its `source` does not start with
//! [`TASK_SOURCE_PREFIX`]; those are listed under their task), grouped by
//! project, kind and title. The fold's row describes the job of it that is
//! most alive - one an agent works on now, else the first in the queue,
//! else another unfinished job, else the newest that ended. That makes
//! 505 reviews of one pull request one row with `runs: 505`, and a job
//! still running behind a newer finished one is the one the row shows.
//!
//! The page polls the list: rank just the queue, group `jobs` in one pass
//! that yields one light row per fold, then read only the rows on the page.
use crate::additions::{addition_failure, addition_integer, addition_method, addition_not_found};
use crate::httpx::{Request, ResponseWriter};
use crate::server::{Handler, write_error, write_json, write_json_etag};
use anyhow::Result;
use hive_store::{QUEUE_AT_SQL, QUEUE_SEQ_SQL, Store, TASK_SOURCE_PREFIX};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};

/// The categories the page's chips name, in their order.
pub(crate) const CATEGORIES: [&str; 6] = ["improve", "review", "research", "lead", "vote", "other"];
/// How many finished folds a page holds when the request names no `limit`.
const PAGE_LIMIT: i64 = 30;
/// The most finished folds one page holds.
const MAX_LIMIT: i64 = 200;
/// How many characters of a job's result a list row carries.
const RESULT_CHARS: usize = 240;
/// How many other jobs of its fold the one-job answer lists.
const EARLIER_LIMIT: i64 = 20;
/// The most harness sessions of one job the one-job answer carries (the
/// store lists no more at once); a job has a handful.
const RUNS_LIMIT: i64 = 500;
/// How many job ids one statement names when the rows of a page are read.
const ID_CHUNK: usize = 400;
const LEASED: &str = "leased";

/// The category of a job kind: the one place that says which kinds the
/// page shows together. Every kind it does not name, a new one included,
/// is `other`.
pub(crate) fn category_of(kind: &str) -> &'static str {
    match kind {
        "improve" | "experiment" | "baseline" => "improve",
        "review" => "review",
        "reflect" | "onboard" | "answer" => "research",
        "lead" => "lead",
        "ballot" => "vote",
        _ => "other",
    }
}

/// Whether a job with this status has ended.
fn finished(status: &str) -> bool {
    matches!(status, "done" | "failed" | "cancelled")
}

/// SQL over the column `col` that is true for a job of an owner's task.
fn task_job_sql(col: &str) -> String {
    format!(
        "substr({col}, 1, {}) = '{TASK_SOURCE_PREFIX}'",
        TASK_SOURCE_PREFIX.len()
    )
}

/// `text` as one line (every run of whitespace is one space), cut to `max`
/// characters with a trailing "…" when it was longer.
pub(crate) fn one_line(text: &str, max: usize) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    match line.char_indices().nth(max) {
        Some((at, _)) => format!("{}…", &line[..at]),
        None => line,
    }
}

/// The first of `values` that is not empty, or "".
fn first<'a>(values: &[&'a str]) -> &'a str {
    values.iter().copied().find(|v| !v.is_empty()).unwrap_or("")
}

/// The time 24 hours before `now`; `None` for a clock that is no time.
fn day_before(now: &str) -> Option<String> {
    chrono::DateTime::parse_from_rfc3339(now).ok().map(|t| {
        (t.with_timezone(&chrono::Utc) - chrono::Duration::hours(24))
            .to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
    })
}

/// A page cursor, `<created_at>~<job id>`, as its two halves.
fn parse_cursor(before: &str) -> Option<(&str, &str)> {
    before
        .split_once('~')
        .filter(|(at, id)| !at.is_empty() && !id.is_empty())
}

/// What one request for the list asks for.
pub(crate) struct ListQuery<'a> {
    /// One of [`CATEGORIES`], or "" for all of them.
    pub(crate) category: &'a str,
    /// A project's slug, or "" for every project.
    pub(crate) project: &'a str,
    /// The most finished folds to return.
    pub(crate) limit: usize,
    /// The cursor of the last fold the page before this one returned.
    pub(crate) before: Option<(&'a str, &'a str)>,
}

/// One fold as the pass over `jobs` reads it: the job that stands for it
/// ([`STANDS_FOR`]), and how many jobs it holds.
struct Fold {
    job: String,
    kind: String,
    status: String,
    created_at: String,
    runs: i64,
}

impl Fold {
    /// Finished folds keep their newest-first cursor.
    fn key(&self) -> (&str, &str) {
        (&self.created_at, &self.job)
    }
}

/// A paused role's sitting stays queued in the store but cannot lease.
/// Match the entire project and role, including the trailing colon.
const LEAD_PAUSED: &str = "EXISTS (SELECT 1 FROM leads l WHERE l.project = j.project \
     AND l.status = 'paused' AND instr(j.source, 'lead-role:' || l.project || ':' || l.role || ':') = 1)";

/// The same rank picks each fold's job and orders the list. Number the
/// queue backwards so the oldest entry wins max(), padding the number for
/// text comparison. Other groups keep their newest (created_at, id) first.
const STANDS_FOR: &str = "CASE WHEN j.status = 'leased' THEN '3' \
     WHEN q.fifo IS NOT NULL THEN '2' || printf('%020d', q.fifo) \
     WHEN j.status IN ('done', 'failed', 'cancelled') THEN '0' ELSE '1' END \
     || j.created_at || char(31) || j.id";

/// Every fold of `project` ("" for all projects), in display order.
///
/// The row of a fold is that of the job [`STANDS_FOR`] ranks highest:
/// SQLite fills the bare columns of an aggregate query from the row its
/// single `max()` came from.
fn folds(conn: &Connection, project: &str) -> Result<Vec<Fold>> {
    let narrowed = if project.is_empty() {
        ""
    } else {
        " AND j.project = ?1"
    };
    let task = task_job_sql("j.source");
    // Only the queued subset needs the event lookups, not the history.
    let mut stmt = conn.prepare(&format!(
        "WITH ready AS ( \
             SELECT j.rowid AS job_row, row_number() OVER ( \
                 ORDER BY {QUEUE_AT_SQL} DESC, {QUEUE_SEQ_SQL} DESC, j.rowid DESC) AS fifo \
             FROM jobs j WHERE j.status = 'queued' AND NOT ({task}){narrowed} \
                 AND NOT {LEAD_PAUSED}) \
         SELECT max({STANDS_FOR}) AS rank, j.id, j.kind, j.status, j.created_at, count(*) \
         FROM jobs j LEFT JOIN ready q ON q.job_row = j.rowid \
         WHERE NOT ({task}){narrowed} GROUP BY j.project, j.kind, j.title ORDER BY rank DESC"
    ))?;
    let scan = |r: &rusqlite::Row<'_>| {
        Ok(Fold {
            job: r.get(1)?,
            kind: r.get(2)?,
            status: r.get(3)?,
            created_at: r.get(4)?,
            runs: r.get(5)?,
        })
    };
    let rows = if project.is_empty() {
        stmt.query_map([], scan)?.collect::<rusqlite::Result<_>>()?
    } else {
        stmt.query_map([project], scan)?
            .collect::<rusqlite::Result<_>>()?
    };
    Ok(rows)
}

/// Queue fields for list and detail rows. CASE keeps event and lead
/// lookups off finished jobs and the jobs already running.
struct QueueInfo {
    at: Option<String>,
    lead_paused: bool,
}

impl QueueInfo {
    fn columns() -> String {
        format!(
            "CASE WHEN j.status = 'queued' THEN {QUEUE_AT_SQL} END AS queued_at, \
             CASE WHEN j.status = 'queued' THEN {LEAD_PAUSED} ELSE 0 END AS lead_paused"
        )
    }

    fn read(r: &rusqlite::Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            at: r.get("queued_at")?,
            lead_paused: r.get("lead_paused")?,
        })
    }

    fn add_to(&self, row: &mut Value) {
        if let Some(at) = &self.at {
            row["queued_at"] = json!(at);
        }
        if self.lead_paused {
            row["lead_paused"] = json!(true);
        }
    }
}

/// One job with its newest harness session, as a row is built from.
struct JobRow {
    job: String,
    project: String,
    kind: String,
    title: String,
    source: String,
    created_by: String,
    job_status: String,
    queue: QueueInfo,
    wait_until: String,
    lease_agent: String,
    job_agent: String,
    created_at: String,
    finished_at: String,
    result: String,
    brief: String,
    branch: String,
    session: String,
    status: String,
    session_agent: String,
    started_at: String,
    updated_at: String,
    ended_at: String,
    steps: i64,
    cost: f64,
}

/// The statement that reads [`JobRow`]s of the jobs `where_` picks. The
/// list leaves the briefs on disk (`brief` is false): they run to tens of
/// kilobytes each and no row shows one.
fn row_sql(brief: bool, where_: &str) -> String {
    let brief = if brief { "j.brief" } else { "''" };
    let queue = QueueInfo::columns();
    format!(
        "SELECT j.id, j.project, j.kind, j.title, j.source, j.created_by, j.status, \
                j.lease_agent, j.agent, j.created_at, j.finished_at, j.result, {brief}, j.branch, \
                coalesce(hs.id, ''), coalesce(hs.status, ''), coalesce(hs.agent, ''), \
                coalesce(hs.started_at, ''), coalesce(hs.updated_at, ''), coalesce(hs.ended_at, ''), \
                coalesce(hs.steps, 0), coalesce(hs.cost, 0.0), j.wait_until, {queue} \
         FROM jobs j LEFT JOIN harness_sessions hs ON hs.id = ( \
              SELECT h.id FROM harness_sessions h WHERE h.job_id = j.id \
              ORDER BY h.started_at DESC, h.id DESC LIMIT 1) \
         WHERE {where_}"
    )
}

fn scan_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<JobRow> {
    Ok(JobRow {
        job: r.get(0)?,
        project: r.get(1)?,
        kind: r.get(2)?,
        title: r.get(3)?,
        source: r.get(4)?,
        created_by: r.get(5)?,
        job_status: r.get(6)?,
        lease_agent: r.get(7)?,
        job_agent: r.get(8)?,
        created_at: r.get(9)?,
        finished_at: r.get(10)?,
        result: r.get(11)?,
        brief: r.get(12)?,
        branch: r.get(13)?,
        session: r.get(14)?,
        status: r.get(15)?,
        session_agent: r.get(16)?,
        started_at: r.get(17)?,
        updated_at: r.get(18)?,
        ended_at: r.get(19)?,
        steps: r.get(20)?,
        cost: r.get(21)?,
        wait_until: r.get(22)?,
        queue: QueueInfo::read(r)?,
    })
}

impl JobRow {
    /// The row as the page reads it, for a fold of `runs` jobs.
    fn json(&self, runs: i64) -> Value {
        let mut row = json!({
            "job": self.job,
            "project": self.project,
            "kind": self.kind,
            "category": category_of(&self.kind),
            "title": self.title,
            "source": self.source,
            "created_by": self.created_by,
            "created_at": self.created_at,
            "job_status": self.job_status,
            "agent": first(&[&self.lease_agent, &self.job_agent, &self.session_agent]),
            "session": self.session,
            "status": self.status,
            "started_at": first(&[&self.started_at, &self.created_at]),
            "updated_at": first(&[&self.updated_at, &self.finished_at, &self.created_at]),
            "ended_at": first(&[&self.ended_at, &self.finished_at]),
            "steps": self.steps,
            "cost": self.cost,
            "runs": runs,
            "result": one_line(&self.result, RESULT_CHARS),
        });
        self.queue.add_to(&mut row);
        if self.job_status == "waiting" {
            row["wait_until"] = json!(self.wait_until);
        }
        row
    }
}

/// The rows of the jobs `ids` names, by job id.
fn rows_of(conn: &Connection, ids: &[&str]) -> Result<HashMap<String, JobRow>> {
    let mut out = HashMap::with_capacity(ids.len());
    for chunk in ids.chunks(ID_CHUNK) {
        let marks = vec!["?"; chunk.len()].join(",");
        let mut stmt = conn.prepare(&row_sql(false, &format!("j.id IN ({marks})")))?;
        let rows = stmt.query_map(rusqlite::params_from_iter(chunk.iter()), scan_row)?;
        for row in rows {
            let row = row?;
            out.insert(row.job.clone(), row);
        }
    }
    Ok(out)
}

/// The list the Sessions page polls: the folds `q` asks for, the chips'
/// counts and how many folds an agent works on now.
///
/// Without a cursor every fold with a job that has not ended comes first
/// (leased, then FIFO queue, then the rest) and none of them counts
/// against the limit; the finished folds follow, newest first, at most
/// `q.limit` of them. With a cursor the answer is the finished folds older
/// than it and nothing else. The counts and `working` are those of
/// `q.project` and ignore `q.category`, so the chips keep their numbers
/// when one of them is picked.
pub(crate) fn background_sessions(store: &Store, q: &ListQuery<'_>) -> Result<Value> {
    let mut conn = store.conn()?;
    // One snapshot for the pass and the rows it picks: a job that ends in
    // between would otherwise be listed as running and say it is done.
    let tx = conn.transaction()?;
    let all = folds(&tx, q.project)?;

    let since = day_before(&store.now());
    let mut counts: BTreeMap<&str, i64> = CATEGORIES.iter().map(|c| (*c, 0)).collect();
    counts.insert("all", 0);
    let mut working = 0;
    for fold in &all {
        let recent = since
            .as_deref()
            .is_some_and(|s| fold.created_at.as_str() >= s);
        if recent || !finished(&fold.status) {
            *counts.entry("all").or_default() += 1;
            *counts.entry(category_of(&fold.kind)).or_default() += 1;
        }
        if fold.status == LEASED {
            working += 1;
        }
    }

    let (mut open, mut done): (Vec<&Fold>, Vec<&Fold>) = all
        .iter()
        .filter(|f| q.category.is_empty() || category_of(&f.kind) == q.category)
        .partition(|f| !finished(&f.status));
    if let Some(cursor) = q.before {
        open.clear();
        done.retain(|f| f.key() < cursor);
    }
    let has_more = done.len() > q.limit;
    done.truncate(q.limit);
    let next_before = match done.last() {
        Some(last) if has_more => json!(format!("{}~{}", last.created_at, last.job)),
        _ => Value::Null,
    };

    let page: Vec<&Fold> = open.into_iter().chain(done).collect();
    let ids: Vec<&str> = page.iter().map(|f| f.job.as_str()).collect();
    let rows = rows_of(&tx, &ids)?;
    let sessions: Vec<Value> = page
        .iter()
        .filter_map(|f| rows.get(&f.job).map(|row| row.json(f.runs)))
        .collect();
    Ok(json!({
        "sessions": sessions,
        "counts": counts,
        "working": working,
        "has_more": has_more,
        "next_before": next_before,
    }))
}

/// One job as the page opens it: its row with the brief, the whole result
/// and the branch, every harness session it ran in (oldest first) and the
/// other jobs of its fold (newest first, the first [`EARLIER_LIMIT`] of
/// `earlier_total`; `earlier` is the wire's word, and one of them can be
/// newer than the job opened). `None` when there is no such job, or when `only`
/// names a project and the job is another's.
///
/// Any job has an answer, a task's too. A fold never mixes the two sides:
/// the fold of a task's job is the task jobs of its project, kind and
/// title, so `runs` here is the number the list shows for the same job.
pub(crate) fn background_session(store: &Store, id: &str, only: &str) -> Result<Option<Value>> {
    if id.is_empty() {
        return Ok(None);
    }
    let (row, earlier, earlier_total) = {
        let mut conn = store.conn()?;
        let tx = conn.transaction()?;
        let Some(row) = tx
            .query_row(&row_sql(true, "j.id = ?1"), [id], scan_row)
            .optional()?
        else {
            return Ok(None);
        };
        if !only.is_empty() && row.project != only {
            return Ok(None);
        }
        let fold = format!(
            "FROM jobs j WHERE j.project = ?1 AND j.kind = ?2 AND j.title = ?3 \
             AND ({}) = ?4 AND j.id <> ?5",
            task_job_sql("j.source")
        );
        let of_task = row.source.starts_with(TASK_SOURCE_PREFIX);
        let earlier_total: i64 = tx.query_row(
            &format!("SELECT count(*) {fold}"),
            params![row.project, row.kind, row.title, of_task, row.job],
            |r| r.get(0),
        )?;
        let queue = QueueInfo::columns();
        let mut stmt = tx.prepare(&format!(
            "SELECT j.id, j.status, j.lease_agent, j.agent, \
                    coalesce((SELECT h.agent FROM harness_sessions h WHERE h.job_id = j.id \
                              ORDER BY h.started_at DESC, h.id DESC LIMIT 1), ''), \
                    j.finished_at, j.created_at, j.result, {queue} \
             {fold} ORDER BY j.created_at DESC, j.id DESC LIMIT ?6"
        ))?;
        let earlier = stmt
            .query_map(
                params![
                    row.project,
                    row.kind,
                    row.title,
                    of_task,
                    row.job,
                    EARLIER_LIMIT
                ],
                |r| {
                    let (lease, agent, ran): (String, String, String) =
                        (r.get(2)?, r.get(3)?, r.get(4)?);
                    let (finished_at, created_at): (String, String) = (r.get(5)?, r.get(6)?);
                    let mut earlier = json!({
                        "job": r.get::<_, String>(0)?,
                        "job_status": r.get::<_, String>(1)?,
                        "agent": first(&[&lease, &agent, &ran]),
                        "at": first(&[&finished_at, &created_at]),
                        "result": one_line(&r.get::<_, String>(7)?, RESULT_CHARS),
                    });
                    QueueInfo::read(r)?.add_to(&mut earlier);
                    Ok(earlier)
                },
            )?
            .collect::<rusqlite::Result<Vec<Value>>>()?;
        drop(stmt);
        (row, earlier, earlier_total)
    };
    // The store lists newest first; the page reads a job's runs in the
    // order they happened. The connection above is back in the pool by now.
    let mut runs = store.harness_sessions(hive_store::HarnessSessionFilter {
        job_id: id.to_string(),
        limit: RUNS_LIMIT,
        ..Default::default()
    })?;
    runs.reverse();

    let mut session = row.json(earlier_total + 1);
    if let Value::Object(fields) = &mut session {
        fields.insert("brief".to_string(), json!(row.brief));
        fields.insert("result".to_string(), json!(row.result));
        fields.insert("branch".to_string(), json!(row.branch));
    }
    Ok(Some(json!({
        "session": session,
        "runs": runs,
        "earlier": earlier,
        "earlier_total": earlier_total,
    })))
}

impl Handler {
    /// `GET /api/v1/chat/background` (the list) and
    /// `GET /api/v1/chat/background/<job id>` (one job). Both read `jobs`
    /// and `harness_sessions` alone, so they answer on a store without the
    /// conversations table and build no chat manager.
    pub(crate) fn addition_chat_background(
        &self,
        w: &mut ResponseWriter,
        r: &Request,
        parts: &[String],
    ) {
        let job = match parts {
            [_, _] => None,
            [_, _, id] => Some(id.as_str()),
            _ => {
                addition_not_found(w);
                return;
            }
        };
        if !addition_method(w, r, vec!["GET".to_string()])
            || !self.addition_available(
                w,
                r,
                vec!["jobs".to_string(), "harness_sessions".to_string()],
            )
        {
            return;
        }
        let Some(store) = self.store.as_deref() else {
            return;
        };
        match job {
            Some(id) => self.background_show(w, store, id),
            None => self.background_list(w, r, store),
        }
    }

    fn background_list(&self, w: &mut ResponseWriter, r: &Request, store: &Store) {
        let (limit, ok) = addition_integer(w, &r.query("limit"), "limit", PAGE_LIMIT, 0);
        if !ok {
            return;
        }
        let category = r.query("category");
        if !category.is_empty() && !CATEGORIES.contains(&category.as_str()) {
            write_error(
                w,
                400,
                "Invalid category".to_string(),
                format!("category must be one of {}.", CATEGORIES.join(", ")),
                "Name one of them, or leave category out for every background session.".to_string(),
            );
            return;
        }
        let before = r.query("before");
        let cursor = parse_cursor(&before);
        if !before.is_empty() && cursor.is_none() {
            write_error(
                w,
                400,
                "Invalid before".to_string(),
                "before must be <created_at>~<job id>, as next_before gave it.".to_string(),
                "Send the next_before of the page before this one.".to_string(),
            );
            return;
        }
        let project = self.addition_project(r);
        let query = ListQuery {
            category: &category,
            project: &project,
            limit: limit.clamp(1, MAX_LIMIT) as usize,
            before: cursor,
        };
        match background_sessions(store, &query) {
            Ok(payload) => write_json_etag(w, r, payload),
            Err(err) => addition_failure(w, err),
        }
    }

    fn background_show(&self, w: &mut ResponseWriter, store: &Store, id: &str) {
        match background_session(store, id, &self.project) {
            Ok(Some(payload)) => write_json(w, 200, payload),
            Ok(None) => write_error(
                w,
                404,
                "No such session".to_string(),
                format!("There is no background session for job {id}."),
                "Pick one from the list.".to_string(),
            ),
            Err(err) => addition_failure(w, err),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_helpers_http::{TestStore, additions_store, handler, request};

    const LIST: &str = "/api/v1/chat/background";

    /// A job row; `job` fills what a test does not care about.
    #[derive(Clone, Copy)]
    struct Job<'a> {
        id: &'a str,
        project: &'a str,
        kind: &'a str,
        title: &'a str,
        source: &'a str,
        status: &'a str,
        created_at: &'a str,
        finished_at: &'a str,
        lease_agent: &'a str,
        agent: &'a str,
        result: &'a str,
        brief: &'a str,
        branch: &'a str,
    }

    fn job<'a>(id: &'a str, kind: &'a str, status: &'a str, created_at: &'a str) -> Job<'a> {
        Job {
            id,
            project: "demo",
            kind,
            title: id,
            source: "daemon:sweep",
            status,
            created_at,
            finished_at: "",
            lease_agent: "",
            agent: "",
            result: "",
            brief: "",
            branch: "",
        }
    }

    fn add(s: &Store, j: Job<'_>) {
        s.conn()
            .unwrap()
            .execute(
                "INSERT INTO jobs(id, project, kind, title, source, status, created_at, created_by, \
                 finished_at, lease_agent, agent, result, brief, branch) \
                 VALUES(?,?,?,?,?,?,?,'daemon',?,?,?,?,?,?)",
                params![
                    j.id,
                    j.project,
                    j.kind,
                    j.title,
                    j.source,
                    j.status,
                    j.created_at,
                    j.finished_at,
                    j.lease_agent,
                    j.agent,
                    j.result,
                    j.brief,
                    j.branch
                ],
            )
            .unwrap();
    }

    /// A harness session of `job`: (id, status, started, updated, ended).
    fn session(s: &Store, job: &str, at: [&str; 5], agent: &str, steps: i64, cost: f64) {
        let [id, status, started, updated, ended] = at;
        s.conn()
            .unwrap()
            .execute(
                "INSERT INTO harness_sessions(id, run_id, job_id, agent, project, status, steps, \
                 cost, started_at, updated_at, ended_at) VALUES(?,?,?,?,'demo',?,?,?,?,?,?)",
                params![
                    id,
                    format!("RUN-{id}"),
                    job,
                    agent,
                    status,
                    steps,
                    cost,
                    started,
                    updated,
                    ended
                ],
            )
            .unwrap();
    }

    fn get(h: &Handler, path: &str) -> (u16, Value, String) {
        let (status, body, raw) = request(h.clone(), "GET", path, "", &[]);
        (status, Value::Object(body.into_iter().collect()), raw)
    }

    /// The list for `query` ("" or "?..."), which must answer 200.
    fn list(s: &Store, query: &str) -> Value {
        let (status, body, raw) = get(&handler(s), &format!("{LIST}{query}"));
        assert_eq!(status, 200, "{query}: {raw}");
        body
    }

    fn jobs_of(body: &Value) -> Vec<&str> {
        body["sessions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row["job"].as_str().unwrap())
            .collect()
    }

    const PR7: &str = "Review PR #7: tidy the store";
    const PR7_RESULT: &str = "Approved.\n\n  The store  reads\tcleanly; merged as #7.";
    const PR7_BRIEF: &str = "Review pull request #7 of demo.\nRead the diff, then decide.";

    /// Three reviews of one pull request. The newest, job-7c, is neither
    /// the first nor the last row written and shares its second with
    /// job-7b; its newer harness session is written before its older one.
    fn review_fold(s: &Store) {
        let review = |id, source, status, created_at| Job {
            title: PR7,
            source,
            ..job(id, "review", status, created_at)
        };
        add(
            s,
            Job {
                finished_at: "2026-09-06T09:05:00Z",
                lease_agent: "ember-1",
                result: "Merged.",
                ..review("job-7a", "review:demo:7:a", "done", "2026-09-06T09:00:00Z")
            },
        );
        add(
            s,
            Job {
                finished_at: "2026-09-06T11:20:00Z",
                lease_agent: "cinder-7",
                result: PR7_RESULT,
                brief: PR7_BRIEF,
                branch: "hive/cinder-7/job-7c",
                ..review("job-7c", "review:demo:7:c", "done", "2026-09-06T11:00:00Z")
            },
        );
        add(
            s,
            Job {
                lease_agent: "ember-2",
                ..review(
                    "job-7b",
                    "review:demo:7:b",
                    "cancelled",
                    "2026-09-06T11:00:00Z",
                )
            },
        );
        let newer = [
            "HS-2",
            "submitted",
            "2026-09-06T11:05:00Z",
            "2026-09-06T11:19:00Z",
            "2026-09-06T11:19:30Z",
        ];
        let older = [
            "HS-1",
            "lost",
            "2026-09-06T11:01:00Z",
            "2026-09-06T11:02:00Z",
            "2026-09-06T11:02:00Z",
        ];
        session(s, "job-7c", newer, "cinder-7", 42, 0.25);
        session(s, "job-7c", older, "cinder-7", 3, 0.05);
    }

    /// The row of the review fold, as the list gives it.
    fn pr7_row() -> Value {
        json!({
            "job": "job-7c",
            "project": "demo",
            "kind": "review",
            "category": "review",
            "title": PR7,
            "source": "review:demo:7:c",
            "created_by": "daemon",
            "created_at": "2026-09-06T11:00:00Z",
            "job_status": "done",
            "agent": "cinder-7",
            "session": "HS-2",
            "status": "submitted",
            "started_at": "2026-09-06T11:05:00Z",
            "updated_at": "2026-09-06T11:19:00Z",
            "ended_at": "2026-09-06T11:19:30Z",
            "steps": 42,
            "cost": 0.25,
            "runs": 3,
            "result": "Approved. The store reads cleanly; merged as #7.",
        })
    }

    fn harness_run(id: &str, status: &str, at: [&str; 3], steps: i64, cost: f64) -> Value {
        json!({
            "id": id,
            "run_id": format!("RUN-{id}"),
            "job_id": "job-7c",
            "agent": "cinder-7",
            "project": "demo",
            "executor": "",
            "provider": "",
            "model": "",
            "cwd": "",
            "status": status,
            "exit_status": "",
            "submission": "",
            "error": "",
            "steps": steps,
            "calls": 0,
            "prompt_tokens": 0,
            "completion_tokens": 0,
            "cost": cost,
            "started_at": at[0],
            "updated_at": at[1],
            "ended_at": at[2],
            "trajectory": "",
        })
    }

    #[test]
    fn a_waiting_job_shows_its_deadline_but_is_not_working() {
        let _serial = crate::test_helpers::serial();
        let s = additions_store(false);
        add(
            &s,
            job("later", "review", "waiting", "2026-11-01T09:00:00Z"),
        );
        let until = "2026-11-01T10:00:00Z";
        s.conn()
            .unwrap()
            .execute("UPDATE jobs SET wait_until=? WHERE id='later'", [until])
            .unwrap();
        let body = list(&s, "");
        assert_eq!(body["working"], 0);
        assert_eq!(body["sessions"][0]["job_status"], "waiting");
        assert_eq!(body["sessions"][0]["wait_until"], until);
        let (code, detail, _) = get(&handler(&s), &format!("{LIST}/later"));
        assert_eq!(code, 200);
        assert_eq!(detail["session"]["wait_until"], until);
    }

    #[test]
    fn three_jobs_of_one_title_are_one_row_that_describes_the_newest() {
        let _serial = crate::test_helpers::serial();
        let s = additions_store(false);
        review_fold(&s);

        let body = list(&s, "");
        assert_eq!(
            body,
            json!({
                "sessions": [pr7_row()],
                "counts": {
                    "all": 1, "improve": 0, "review": 1, "research": 0,
                    "lead": 0, "vote": 0, "other": 0
                },
                "working": 0,
                "has_more": false,
                "next_before": null,
            })
        );
    }

    #[test]
    fn a_row_without_a_session_reads_its_times_and_its_agent_from_the_job() {
        let _serial = crate::test_helpers::serial();
        let s = additions_store(false);
        add(
            &s,
            Job {
                finished_at: "2026-09-06T10:30:00Z",
                agent: "pinned-9",
                ..job("job-ended", "clean", "failed", "2026-09-06T10:00:00Z")
            },
        );
        add(
            &s,
            job("job-waits", "lead", "queued", "2026-09-06T09:00:00Z"),
        );
        // A job nobody is named on takes the agent of the session it ran in.
        add(
            &s,
            job("job-ran", "reflect", "done", "2026-09-06T08:00:00Z"),
        );
        let ran = ["HS-ran", "submitted", "2026-09-06T08:01:00Z", "", ""];
        session(&s, "job-ran", ran, "willow-3", 5, 0.0);

        let body = list(&s, "");
        assert_eq!(jobs_of(&body), ["job-waits", "job-ended", "job-ran"]);
        let rows = body["sessions"].as_array().unwrap();
        let pick = |row: &Value, keys: &[&str]| -> Vec<Value> {
            keys.iter().map(|k| row[*k].clone()).collect()
        };
        let times = ["started_at", "updated_at", "ended_at"];
        assert_eq!(
            pick(&rows[0], &times),
            ["2026-09-06T09:00:00Z", "2026-09-06T09:00:00Z", ""]
        );
        assert_eq!(
            pick(&rows[0], &["agent", "session", "status", "result"]),
            ["", "", "", ""]
        );
        // No session: no steps and no cost (0.0 goes out as 0).
        assert_eq!(pick(&rows[0], &["steps", "cost", "runs"]), [0, 0, 1]);
        assert_eq!(
            pick(&rows[1], &times),
            [
                "2026-09-06T10:00:00Z",
                "2026-09-06T10:30:00Z",
                "2026-09-06T10:30:00Z"
            ]
        );
        assert_eq!(rows[1]["agent"], "pinned-9");
        assert_eq!(rows[2]["agent"], "willow-3");
        // A session that says nothing of when it moved leaves the job's times.
        assert_eq!(
            pick(&rows[2], &times),
            ["2026-09-06T08:01:00Z", "2026-09-06T08:00:00Z", ""]
        );
    }

    #[test]
    fn a_result_is_one_line_of_at_most_240_characters() {
        assert_eq!(one_line("", 240), "");
        assert_eq!(one_line("  a \n\n b\t c  ", 240), "a b c");
        let exact = "x".repeat(240);
        assert_eq!(one_line(&exact, 240), exact);
        assert_eq!(one_line(&"x".repeat(241), 240), format!("{exact}…"));
        // Cut between characters, never inside one.
        let cut = one_line(&"ä".repeat(300), 240);
        assert_eq!(cut, format!("{}…", "ä".repeat(240)));
    }

    #[test]
    fn a_job_of_an_owners_task_is_not_a_background_session() {
        let _serial = crate::test_helpers::serial();
        let s = additions_store(false);
        let task = |id, source| Job {
            source,
            ..job(id, "task", "leased", "2026-09-06T11:00:00Z")
        };
        add(&s, task("job-task", "task:TASK-001"));
        add(&s, task("job-task-step", "task:TASK-001:hub-ui"));
        // Not the prefix: a source that only begins with the same letters.
        add(&s, task("job-own", "tasks-sweep:demo"));

        let body = list(&s, "");
        assert_eq!(jobs_of(&body), ["job-own"]);
        assert_eq!(body["counts"]["all"], 1);
        assert_eq!(body["working"], 1);
    }

    #[test]
    fn every_job_kind_has_its_category() {
        for kind in hive_store::JOB_KINDS {
            let want = match *kind {
                "improve" | "experiment" | "baseline" => "improve",
                "review" => "review",
                "reflect" | "onboard" | "answer" => "research",
                "lead" => "lead",
                "ballot" => "vote",
                "clean" | "task" => "other",
                new => panic!(
                    "job kind {new:?} is new: say here and in category_of which category \
                     the Sessions page lists it under"
                ),
            };
            assert_eq!(category_of(kind), want, "{kind}");
            assert!(CATEGORIES.contains(&want));
        }
        assert_eq!(category_of("a kind of tomorrow"), "other");
        assert_eq!(category_of(""), "other");
    }

    #[test]
    fn the_category_filter_narrows_the_rows_and_refuses_an_unknown_word() {
        let _serial = crate::test_helpers::serial();
        let s = additions_store(false);
        let mut kinds: Vec<&str> = hive_store::JOB_KINDS.to_vec();
        kinds.push("mystery");
        for kind in &kinds {
            add(&s, job(kind, kind, "done", "2026-09-06T10:00:00Z"));
        }
        let listed = |category: &str| {
            let body = list(&s, &format!("?category={category}&limit=200"));
            for row in body["sessions"].as_array().unwrap() {
                assert_eq!(row["category"], category, "{row}");
                assert_eq!(row["kind"], row["job"]);
            }
            let mut jobs: Vec<String> = jobs_of(&body).iter().map(|j| j.to_string()).collect();
            jobs.sort();
            // The chips keep their numbers whichever one is picked.
            assert_eq!(
                body["counts"],
                json!({
                    "all": 12, "improve": 3, "review": 1, "research": 3,
                    "lead": 1, "vote": 1, "other": 3
                })
            );
            jobs
        };
        assert_eq!(listed("improve"), ["baseline", "experiment", "improve"]);
        assert_eq!(listed("review"), ["review"]);
        assert_eq!(listed("research"), ["answer", "onboard", "reflect"]);
        assert_eq!(listed("lead"), ["lead"]);
        assert_eq!(listed("vote"), ["ballot"]);
        assert_eq!(listed("other"), ["clean", "mystery", "task"]);
        assert_eq!(
            list(&s, "?category=&limit=200")["sessions"]
                .as_array()
                .unwrap()
                .len(),
            12
        );

        for word in ["upkeep", "all", "Review"] {
            let (status, body, raw) = get(&handler(&s), &format!("{LIST}?category={word}"));
            assert_eq!(status, 400, "{word}: {raw}");
            assert_eq!(body["error"], "Invalid category");
        }
    }

    #[test]
    fn the_queue_is_fifo_across_projects_by_entry_not_creation() {
        let _serial = crate::test_helpers::serial();
        let s = additions_store(false);
        let old = "2026-08-01T09:00:00Z";
        let now = "2026-09-06T11:00:00Z";
        add(&s, job("running", "review", "leased", old));
        add(&s, job("waiting", "review", "waiting", now));
        add(&s, job("retry", "improve", "queued", old));
        add(&s, job("second", "improve", "queued", old));
        add(
            &s,
            Job {
                project: "side",
                ..job("first", "improve", "queued", now)
            },
        );
        // The same second: event sequence, not job ID or jobs.rowid.
        // A later, unrelated event does not move a job to the back.
        s.conn()
            .unwrap()
            .execute(
                "INSERT INTO events(subject, action, at) VALUES \
                 ('retry', 'job.add', ?1), ('first', 'job.add', ?2), \
                 ('second', 'job.queued', ?2), ('retry', 'job.requeue', ?3), \
                 ('first', 'job.note', ?3)",
                params![old, now, "2026-09-06T11:30:00Z"],
            )
            .unwrap();
        let body = list(&s, "");
        assert_eq!(
            jobs_of(&body),
            ["running", "first", "second", "retry", "waiting"]
        );
        let rows = &body["sessions"];
        assert!(rows[0].get("queued_at").is_none());
        assert_eq!(rows[1]["queued_at"], now);
        assert_eq!(rows[2]["queued_at"], now);
        assert_eq!(rows[3]["queued_at"], "2026-09-06T11:30:00Z");
        assert_eq!(rows[3]["created_at"], old);
        assert_eq!(
            jobs_of(&list(&s, "?project=demo&category=improve")),
            ["second", "retry"]
        );
        let (status, detail, raw) = get(&handler(&s), &format!("{LIST}/retry"));
        assert_eq!(status, 200, "{raw}");
        assert_eq!(detail["session"]["queued_at"], rows[3]["queued_at"]);
    }

    #[test]
    fn a_fold_shows_the_first_queued_job_until_a_lease_takes_precedence() {
        let _serial = crate::test_helpers::serial();
        let s = additions_store(false);
        let old = "2026-08-01T09:00:00Z";
        let now = "2026-09-06T11:00:00Z";
        let same = |id, status, at| Job {
            title: "Review this change",
            ..job(id, "review", status, at)
        };
        // No events: use creation time, then insertion order, not the id.
        add(&s, same("late", "queued", now));
        add(&s, same("middle", "queued", old));
        add(&s, same("aaa", "queued", old));
        add(&s, same("zzz", "queued", old));
        add(&s, same("blocked", "blocked", now));
        add(&s, job("other", "review", "queued", old));
        let body = list(&s, "");
        assert_eq!(jobs_of(&body), ["middle", "other"]);
        assert_eq!(body["sessions"][0]["runs"], 5);
        assert_eq!(body["sessions"][0]["queued_at"], old);
        add(&s, same("running", "leased", old));
        let body = list(&s, "");
        assert_eq!(jobs_of(&body), ["running", "other"]);
        assert_eq!(body["working"], 1);
    }

    #[test]
    fn a_paused_role_stays_queued_but_follows_the_active_queue_until_resumed() {
        let _serial = crate::test_helpers::serial();
        let s = additions_store(false);
        let old = "2026-08-01T09:00:00Z";
        let now = "2026-09-06T11:00:00Z";
        s.conn()
            .unwrap()
            .execute(
                "INSERT INTO leads(id, project, role, agent, title, every_minutes, status, \
                 next_at, created_by, created_at, updated_at) VALUES \
                 ('L1', 'demo', 'docs', 'demo-lead-docs', 'Docs', 30, 'paused', ?1, 'test', ?1, ?1)",
                [old],
            )
            .unwrap();
        let sitting = Job {
            source: "lead-role:demo:docs:stamp",
            ..job("sitting", "lead", "queued", old)
        };
        add(&s, sitting);
        add(
            &s,
            Job {
                source: "lead-role:demo:docs-extra:stamp",
                ..job("active", "lead", "queued", now)
            },
        );
        add(
            &s,
            Job {
                source: sitting.source,
                ..job("ended", "lead", "done", now)
            },
        );
        let body = list(&s, "");
        assert_eq!(jobs_of(&body), ["active", "sitting", "ended"]);
        let rows = &body["sessions"];
        assert!(rows[0].get("lead_paused").is_none());
        assert!(rows[2].get("lead_paused").is_none());
        let (status, detail, raw) = get(&handler(&s), &format!("{LIST}/sitting"));
        assert_eq!(status, 200, "{raw}");
        for row in [&rows[1], &detail["session"]] {
            assert_eq!(row["job_status"], "queued");
            assert_eq!(row["lead_paused"], true);
            assert_eq!(row["queued_at"], old);
        }
        s.conn()
            .unwrap()
            .execute("UPDATE leads SET status = 'active' WHERE id = 'L1'", [])
            .unwrap();
        let body = list(&s, "");
        assert_eq!(jobs_of(&body), ["sitting", "active", "ended"]);
        assert!(body["sessions"][0].get("lead_paused").is_none());
    }

    /// Five finished folds (two of one second), one leased and two waiting.
    fn paged_store() -> TestStore {
        let s = additions_store(false);
        for (id, at) in [
            ("job-f1", "2026-09-06T08:00:00Z"),
            ("job-f3", "2026-09-06T08:30:00Z"),
            ("job-f2", "2026-09-06T08:30:00Z"),
            ("job-f5", "2026-09-06T09:30:00Z"),
            ("job-f4", "2026-09-06T09:00:00Z"),
        ] {
            add(&s, job(id, "improve", "done", at));
        }
        add(
            &s,
            job("job-blocked", "lead", "blocked", "2026-09-06T07:00:00Z"),
        );
        add(
            &s,
            job("job-leased", "review", "leased", "2026-09-06T06:00:00Z"),
        );
        add(
            &s,
            job("job-queued", "ballot", "queued", "2026-09-06T11:00:00Z"),
        );
        s
    }

    #[test]
    fn unfinished_folds_come_first_and_do_not_count_against_the_limit() {
        let _serial = crate::test_helpers::serial();
        let s = paged_store();
        // The leased one leads though it is the oldest; then the queue,
        // then other unfinished jobs; then the finished ones, newest first.
        let body = list(&s, "?limit=2");
        assert_eq!(
            jobs_of(&body),
            [
                "job-leased",
                "job-queued",
                "job-blocked",
                "job-f5",
                "job-f4"
            ]
        );
        assert_eq!(body["has_more"], true);
        assert_eq!(body["next_before"], "2026-09-06T09:00:00Z~job-f4");

        // Without a limit the page holds thirty finished folds: all five.
        let body = list(&s, "");
        assert_eq!(body["sessions"].as_array().unwrap().len(), 8);
        assert_eq!(body["has_more"], false);
        assert_eq!(body["next_before"], Value::Null);
        // A limit outside 1..=200 is brought inside it.
        assert_eq!(jobs_of(&list(&s, "?limit=0")).len(), 4);
        assert_eq!(jobs_of(&list(&s, "?limit=100000")).len(), 8);

        // A category with nothing finished still shows what is under way.
        let body = list(&s, "?category=vote&limit=1");
        assert_eq!(jobs_of(&body), ["job-queued"]);
        assert_eq!(body["has_more"], false);
        assert_eq!(body["next_before"], Value::Null);
    }

    #[test]
    fn paging_with_before_walks_every_finished_fold_once() {
        let _serial = crate::test_helpers::serial();
        let s = paged_store();
        let first = list(&s, "?limit=1");
        assert_eq!(
            jobs_of(&first),
            ["job-leased", "job-queued", "job-blocked", "job-f5"]
        );
        assert_eq!(first["has_more"], true);
        let mut cursor = first["next_before"].as_str().unwrap().to_string();
        assert_eq!(cursor, "2026-09-06T09:30:00Z~job-f5");

        let mut walked = vec!["job-f5".to_string()];
        for _ in 0..10 {
            let page = list(&s, &format!("?limit=1&before={cursor}"));
            // A later page holds finished folds alone.
            let jobs = jobs_of(&page);
            assert_eq!(jobs.len(), 1, "{page}");
            walked.push(jobs[0].to_string());
            match page["next_before"].as_str() {
                Some(next) => {
                    assert_eq!(page["has_more"], true);
                    cursor = next.to_string();
                }
                None => {
                    assert_eq!(page["has_more"], false);
                    assert_eq!(page["next_before"], Value::Null);
                    break;
                }
            }
        }
        // Newest first; of the two of one second, the greater id first.
        assert_eq!(walked, ["job-f5", "job-f4", "job-f3", "job-f2", "job-f1"]);

        // Past the oldest there is nothing, and two at once end the same way.
        let past = list(&s, "?limit=1&before=2026-09-06T08:00:00Z~job-f1");
        assert_eq!(jobs_of(&past), Vec::<&str>::new());
        assert_eq!(past["has_more"], false);
        let two = list(&s, "?limit=2&before=2026-09-06T08:30:00Z~job-f3");
        assert_eq!(jobs_of(&two), ["job-f2", "job-f1"]);
        assert_eq!(two["has_more"], false);
        assert_eq!(two["next_before"], Value::Null);
        // The category narrows a later page too.
        let none = list(&s, "?category=review&before=2026-09-06T09:30:00Z~job-f5");
        assert_eq!(jobs_of(&none), Vec::<&str>::new());

        for (query, error) in [
            ("?before=yesterday", "Invalid before"),
            ("?before=~job-f1", "Invalid before"),
            ("?before=2026-09-06T08:00:00Z~", "Invalid before"),
            ("?limit=many", "Invalid limit"),
            ("?limit=-1", "Invalid limit"),
        ] {
            let (status, body, raw) = get(&handler(&s), &format!("{LIST}{query}"));
            assert_eq!(status, 400, "{query}: {raw}");
            assert_eq!(body["error"], error, "{query}");
        }
    }

    #[test]
    fn counts_are_the_last_day_and_the_unfinished_and_working_the_leased() {
        let _serial = crate::test_helpers::serial();
        // The store's clock stands at 2026-09-06T12:00:00Z.
        let s = additions_store(false);
        add(
            &s,
            job("old-done", "improve", "done", "2026-09-04T10:00:00Z"),
        );
        add(
            &s,
            job("old-queued", "lead", "queued", "2026-09-01T10:00:00Z"),
        );
        add(
            &s,
            job("old-blocked", "reflect", "blocked", "2026-08-01T10:00:00Z"),
        );
        add(
            &s,
            job("day-edge", "ballot", "done", "2026-09-05T12:00:00Z"),
        );
        add(
            &s,
            job("past-edge", "ballot", "failed", "2026-09-05T11:59:59Z"),
        );
        add(
            &s,
            job("new-done", "review", "cancelled", "2026-09-06T08:00:00Z"),
        );
        add(
            &s,
            job("working", "improve", "leased", "2026-09-06T11:00:00Z"),
        );
        add(
            &s,
            Job {
                project: "side",
                ..job("side-working", "clean", "leased", "2026-09-06T11:30:00Z")
            },
        );
        add(
            &s,
            Job {
                source: "task:TASK-009",
                ..job("of-a-task", "task", "leased", "2026-09-06T11:00:00Z")
            },
        );
        // A fold stands for its most alive job: the newest of this one
        // ended long ago, but an older job of it still waits, so the fold
        // is still going and its row is that job.
        let again = |id, status, at| Job {
            title: "Lead: sit again",
            ..job(id, "lead", status, at)
        };
        add(&s, again("again-1", "queued", "2026-08-01T09:00:00Z"));
        add(&s, again("again-2", "done", "2026-08-02T09:00:00Z"));
        // And one an agent works on now stands before a newer one that
        // waits and a newer one that ended.
        let votes = |id, status, at| Job {
            title: "Vote: three cards",
            ..job(id, "ballot", status, at)
        };
        add(&s, votes("votes-1", "leased", "2026-08-01T09:00:00Z"));
        add(&s, votes("votes-2", "queued", "2026-08-02T09:00:00Z"));
        add(&s, votes("votes-3", "done", "2026-08-03T09:00:00Z"));

        let all = json!({
            "all": 8, "improve": 1, "review": 1, "research": 1,
            "lead": 2, "vote": 2, "other": 1
        });
        let body = list(&s, "");
        assert_eq!(body["counts"], all);
        assert_eq!(body["working"], 3);
        // Ten folds: the task's job is not one, "sit again" is one and
        // "three cards" is one.
        let rows = body["sessions"].as_array().unwrap();
        assert_eq!(rows.len(), 10);
        let row = |job: &str| rows.iter().find(|r| r["job"] == job).cloned();
        let sits = row("again-1").expect("the waiting job stands for its fold");
        assert_eq!(
            (&sits["job_status"], &sits["runs"]),
            (&json!("queued"), &json!(2))
        );
        assert!(row("again-2").is_none());
        let vote = row("votes-1").expect("the job being worked on stands for its fold");
        assert_eq!(
            (&vote["job_status"], &vote["runs"]),
            (&json!("leased"), &json!(3))
        );
        assert!(row("votes-2").is_none() && row("votes-3").is_none());
        // Both come with the folds still going, the leased one among the first.
        let order = jobs_of(&body);
        let at = |job: &str| order.iter().position(|j| *j == job).unwrap();
        assert!(at("votes-1") < at("again-1"));
        assert!(at("again-1") < at("new-done"));

        // A picked category narrows the rows, not the counts.
        let body = list(&s, "?category=improve");
        assert_eq!(jobs_of(&body), ["working", "old-done"]);
        assert_eq!(body["counts"], all);
        assert_eq!(body["working"], 3);

        // A project narrows all three.
        let body = list(&s, "?project=demo");
        assert_eq!(
            body["counts"],
            json!({
                "all": 7, "improve": 1, "review": 1, "research": 1,
                "lead": 2, "vote": 2, "other": 0
            })
        );
        assert_eq!(body["working"], 2);
        assert!(!jobs_of(&body).contains(&"side-working"));
        assert_eq!(jobs_of(&list(&s, "?project=side")), ["side-working"]);

        let body = list(&s, "?project=nowhere");
        assert_eq!(
            body,
            json!({
                "sessions": [],
                "counts": {
                    "all": 0, "improve": 0, "review": 0, "research": 0,
                    "lead": 0, "vote": 0, "other": 0
                },
                "working": 0,
                "has_more": false,
                "next_before": null,
            })
        );

        // A hub that serves one project lists that project, whatever is asked.
        let mut pinned = handler(&s);
        pinned.project = "side".to_string();
        let (status, body, raw) = get(&pinned, &format!("{LIST}?project=demo"));
        assert_eq!(status, 200, "{raw}");
        assert_eq!(jobs_of(&body), ["side-working"]);
        assert_eq!(body["working"], 1);
        let (status, _, raw) = get(&pinned, &format!("{LIST}/working"));
        assert_eq!(status, 404, "{raw}");
        let (status, _, raw) = get(&pinned, &format!("{LIST}/side-working"));
        assert_eq!(status, 200, "{raw}");
    }

    #[test]
    fn one_job_opens_with_its_brief_its_runs_and_the_earlier_jobs_of_its_fold() {
        let _serial = crate::test_helpers::serial();
        let s = additions_store(false);
        review_fold(&s);

        let (status, body, raw) = get(&handler(&s), &format!("{LIST}/job-7c"));
        assert_eq!(status, 200, "{raw}");
        let mut session = pr7_row();
        session["result"] = json!(PR7_RESULT);
        session["brief"] = json!(PR7_BRIEF);
        session["branch"] = json!("hive/cinder-7/job-7c");
        let first = [
            "2026-09-06T11:01:00Z",
            "2026-09-06T11:02:00Z",
            "2026-09-06T11:02:00Z",
        ];
        let second = [
            "2026-09-06T11:05:00Z",
            "2026-09-06T11:19:00Z",
            "2026-09-06T11:19:30Z",
        ];
        assert_eq!(
            body,
            json!({
                "session": session,
                "runs": [
                    harness_run("HS-1", "lost", first, 3, 0.05),
                    harness_run("HS-2", "submitted", second, 42, 0.25),
                ],
                "earlier": [
                    {
                        "job": "job-7b", "job_status": "cancelled", "agent": "ember-2",
                        "at": "2026-09-06T11:00:00Z", "result": "",
                    },
                    {
                        "job": "job-7a", "job_status": "done", "agent": "ember-1",
                        "at": "2026-09-06T09:05:00Z", "result": "Merged.",
                    },
                ],
                "earlier_total": 2,
            })
        );

        // An older job of the fold opens too, and counts the same fold.
        let (status, body, raw) = get(&handler(&s), &format!("{LIST}/job-7a"));
        assert_eq!(status, 200, "{raw}");
        assert_eq!(body["session"]["runs"], 3);
        assert_eq!(body["session"]["session"], "");
        assert_eq!(body["runs"], json!([]));
        assert_eq!(body["earlier"][0]["job"], "job-7c");
        assert_eq!(
            body["earlier"][0]["result"],
            "Approved. The store reads cleanly; merged as #7."
        );

        for unknown in ["job-none", "job-7"] {
            let (status, body, raw) = get(&handler(&s), &format!("{LIST}/{unknown}"));
            assert_eq!(status, 404, "{raw}");
            assert_eq!(body["error"], "No such session");
        }
        let (status, body, _) = get(&handler(&s), &format!("{LIST}/job-7c/steps"));
        assert_eq!(status, 404);
        assert_eq!(body["error"], "Unknown API route");
    }

    #[test]
    fn one_job_lists_twenty_earlier_jobs_and_a_long_result_whole() {
        let _serial = crate::test_helpers::serial();
        let s = additions_store(false);
        let long = "The vote stands. ".repeat(40);
        let ids: Vec<String> = (0..23).map(|n| format!("job-v{n:02}")).collect();
        for (n, id) in ids.iter().enumerate() {
            let at = format!("2026-09-06T10:{n:02}:00Z");
            add(
                &s,
                Job {
                    title: "Vote the ballot",
                    result: &long,
                    ..job(id, "ballot", "done", &at)
                },
            );
        }
        // A task's job opens the same way; its fold is the task's jobs.
        let merge = |id, at| Job {
            title: "Vote the ballot",
            source: "task:TASK-002",
            ..job(id, "ballot", "done", at)
        };
        add(&s, merge("job-t1", "2026-09-06T09:00:00Z"));
        add(&s, merge("job-t2", "2026-09-06T09:30:00Z"));

        let (status, body, raw) = get(&handler(&s), &format!("{LIST}/job-v22"));
        assert_eq!(status, 200, "{raw}");
        assert_eq!(body["session"]["result"], long.as_str());
        assert_eq!(body["session"]["runs"], 23);
        assert_eq!(body["earlier_total"], 22);
        let earlier = body["earlier"].as_array().unwrap();
        assert_eq!(earlier.len(), 20);
        assert_eq!(earlier[0]["job"], "job-v21");
        assert_eq!(earlier[19]["job"], "job-v02");
        let clipped = earlier[0]["result"].as_str().unwrap();
        assert_eq!(clipped.chars().count(), 241);
        assert!(clipped.ends_with('…'), "{clipped}");
        // The list's row of the same fold says the same number of runs.
        let row = &list(&s, "")["sessions"][0];
        assert_eq!(row["job"], "job-v22");
        assert_eq!(row["runs"], 23);
        assert_eq!(row["result"], clipped);

        let (status, body, raw) = get(&handler(&s), &format!("{LIST}/job-t2"));
        assert_eq!(status, 200, "{raw}");
        assert_eq!(body["session"]["source"], "task:TASK-002");
        assert_eq!(body["session"]["runs"], 2);
        assert_eq!(body["earlier_total"], 1);
        assert_eq!(body["earlier"][0]["job"], "job-t1");
    }

    #[test]
    fn both_routes_answer_without_a_chat_manager_or_a_conversations_table() {
        let _serial = crate::test_helpers::serial();
        let s = additions_store(false);
        review_fold(&s);
        let h = handler(&s);
        let no_manager = |h: &Handler| h.chats.lock().unwrap_or_else(|e| e.into_inner()).is_none();

        let (status, _, raw) = get(&h, LIST);
        assert_eq!(status, 200, "{raw}");
        let (status, _, raw) = get(&h, &format!("{LIST}/job-7c"));
        assert_eq!(status, 200, "{raw}");
        assert!(no_manager(&h), "the background routes built a chat manager");

        // Read only: a write is refused by its method.
        for path in [LIST.to_string(), format!("{LIST}/job-7c")] {
            let (status, _, raw) = request(h.clone(), "POST", &path, "{}", &[]);
            assert_eq!(status, 405, "{path}: {raw}");
        }

        // A store that has no conversations yet still lists the fleet's work.
        s.conn()
            .unwrap()
            .execute_batch("PRAGMA foreign_keys = OFF; DROP TABLE conversations;")
            .unwrap();
        let (status, _, raw) = get(&h, "/api/v1/chat");
        assert_eq!(status, 503, "{raw}");
        let (status, body, raw) = get(&h, LIST);
        assert_eq!(status, 200, "{raw}");
        assert_eq!(jobs_of(&body), ["job-7c"]);
        let (status, _, raw) = get(&h, &format!("{LIST}/job-7c"));
        assert_eq!(status, 200, "{raw}");
        assert!(no_manager(&h));

        // Without the jobs table there is nothing to read: say so.
        s.conn().unwrap().execute_batch("DROP TABLE jobs;").unwrap();
        let (status, _, raw) = get(&h, LIST);
        assert_eq!(status, 503, "{raw}");
    }

    #[test]
    fn an_unchanged_list_answers_a_poll_with_304() {
        let _serial = crate::test_helpers::serial();
        let s = additions_store(false);
        review_fold(&s);
        let srv = crate::test_helpers_http::server(handler(&s));
        let client = crate::test_helpers::client();
        let poll = |tag: &str| {
            let mut req = client.get(format!("{}{LIST}", srv.url));
            if !tag.is_empty() {
                req = req.header("If-None-Match", tag);
            }
            let resp = req.send().expect("send");
            let etag = resp
                .headers()
                .get("etag")
                .and_then(|v| v.to_str().ok())
                .unwrap_or("")
                .to_string();
            (resp.status().as_u16(), etag, resp.text().expect("body"))
        };
        let (status, tag, body) = poll("");
        assert_eq!(status, 200, "{body}");
        assert!(tag.len() > 10, "{tag:?}");
        let (status, again, body) = poll(&tag);
        assert_eq!(
            (status, again.as_str(), body.as_str()),
            (304, tag.as_str(), "")
        );

        // A job that starts is a new answer.
        add(
            &s,
            job("job-new", "improve", "leased", "2026-09-06T11:30:00Z"),
        );
        let (status, moved, body) = poll(&tag);
        assert_eq!(status, 200, "{body}");
        assert_ne!(moved, tag);
        assert!(body.contains("job-new"));
    }
}
