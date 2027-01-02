use crate::board::{object, str_value};
use crate::httpx::{Request, ResponseWriter};
use crate::server::{Handler, write_error, write_json};
use anyhow::{Result, anyhow};
use rusqlite::types::Value as SqlValue;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::borrow::Borrow;
use std::collections::BTreeMap;
use std::io::{BufRead, Write};
use std::sync::Mutex;
use std::time::Duration;

pub(crate) type JsonMap = BTreeMap<String, Value>;
pub(crate) static ADDITION_WRITES: Mutex<()> = Mutex::new(());
/// `origin` says where a task came from (`hive_tasks::Task::origin`): the
/// console tells a session's own task (`session:<id>`) from one somebody
/// filed by it.
pub(crate) const ADDITION_TASK_COLUMNS: &str = "t.id,t.project,t.title,t.status,t.priority,t.lead,t.job_id,t.created_by,t.created_at,t.updated_at,t.current_rev,rv.brief,t.origin";
pub(crate) const ADDITION_TASK_FROM: &str =
    " FROM tasks t JOIN task_revisions rv ON rv.task_id=t.id AND rv.rev=t.current_rev";
/// The message columns the hub returns; `choices` is stored as JSON text and
/// handed out as an array (see `addition_messages_rows`).
pub(crate) const ADDITION_MESSAGE_COLUMNS: &str =
    "id,project,task_id,author,body,at,choices,job_id";

/// How many messages `GET /messages` returns when the caller names no
/// `limit`: the latest part of a conversation (TASK-206).
const MESSAGES_PAGE: i64 = 100;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct AdditionEvent {
    pub(crate) id: i64,
    pub(crate) at: String,
    pub(crate) actor: String,
    pub(crate) action: String,
    pub(crate) subject: String,
    pub(crate) detail: Value,
}

impl Handler {
    pub(crate) fn additions(&self, w: &mut ResponseWriter, r: &Request, route: String) -> bool {
        let parts: Vec<String> = route
            .trim_matches('/')
            .split('/')
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect();
        if parts.is_empty() {
            return false;
        }
        match parts[0].as_str() {
            "resources" => {
                if parts.len() != 1 {
                    addition_not_found(w);
                } else {
                    self.addition_resources(w, r);
                }
            }
            "records" => self.addition_records(w, r, parts),
            "constitution" => {
                if parts.len() != 1 {
                    addition_not_found(w);
                } else {
                    self.addition_constitution(w, r);
                }
            }
            "events" => self.addition_events(w, r, parts),
            "tasks" => self.addition_tasks(w, r, parts),
            "outcomes" if parts.len() == 1 => self.outcomes(w, r),
            "jobs" => self.addition_jobs(w, r, parts),
            "code-deliveries" => self.addition_code_deliveries(w, r, parts),
            "kpis" => self.addition_kpis(w, r, parts),
            "measures" => self.addition_measures(w, r, parts),
            "reports" => self.addition_reports(w, r, parts),
            "artifact-library" | "artifact-reports" => self.artifacts(w, r, &parts),
            "messages" => self.addition_messages(w, r, parts),
            "leads" => self.addition_leads(w, r, parts),
            "toolkit" => self.addition_toolkit(w, r, parts),
            "compute" => self.addition_compute(w, r, parts),
            "clouds" => self.addition_clouds(w, r, parts),
            "git-app" => self.addition_git_app(w, r, parts),
            "projects" => return self.addition_projects(w, r, parts),
            "folders" => self.addition_folders(w, r, parts),
            "new-project" => self.addition_new_project(w, r, parts),
            "heldout" => self.addition_heldout(w, r, parts),
            "cred" => self.addition_cred(w, r, parts),
            "harness" => self.addition_harness(w, r, parts),
            "chat" => self.addition_chat(w, r, parts),
            "ask" => self.addition_ask(w, r, parts),
            "automations" => self.addition_automations(w, r, parts),
            "hygiene" => self.addition_hygiene(w, r, parts),
            "mcp" => self.addition_mcp(w, r, parts),
            "mcp-registry" => self.addition_mcp_registry(w, r, parts),
            "trackers" => self.addition_trackers(w, r, parts),
            "memory" => self.addition_memory(w, r, parts),
            "secrets" => self.addition_secrets(w, r, parts),
            "skills" => self.addition_skills(w, r, parts),
            "service" => self.addition_service(w, r, parts),
            "voice" => self.addition_voice(w, r, parts),
            "work" => self.addition_work(w, r, parts),
            "computer" => self.addition_computer(w, r, parts),
            "machines" => self.addition_machines(w, r, parts),
            "hands" => self.addition_hands(w, r, parts),
            _ => return false,
        }
        true
    }

    fn addition_resources(&self, w: &mut ResponseWriter, r: &Request) {
        if !addition_method(w, r, vec!["GET".to_string()]) || !self.addition_available(w, r, vec![])
        {
            return;
        }
        if let Some(store) = self.store.as_deref() {
            write_json(w, 200, value_from(&hive_runner::doctor::resources(store)));
        }
    }

    pub(crate) fn addition_project(&self, r: &Request) -> String {
        if !self.project.is_empty() {
            self.project.clone()
        } else {
            r.query("project")
        }
    }

    pub(crate) fn addition_available(
        &self,
        w: &mut ResponseWriter,
        r: &Request,
        tables: Vec<String>,
    ) -> bool {
        let Some(store) = self.store.as_deref() else {
            let code = if r.method == "POST" { 409 } else { 503 };
            write_error(
                w,
                code,
                "The store is unavailable".to_string(),
                "The hub has no open Hive store.".to_string(),
                "Run hive init, then restart hive hub.".to_string(),
            );
            return false;
        };
        let conn = match store.conn() {
            Ok(c) => c,
            Err(e) => {
                addition_failure(w, e.to_string());
                return false;
            }
        };
        for table in tables {
            let exists = conn.query_row(
                "SELECT count(*) FROM sqlite_master WHERE type='table' AND name=?",
                [&table],
                |row| row.get::<_, i64>(0),
            );
            match exists {
                Ok(0) => {
                    let what = if table == "task_revisions" {
                        "tasks are not available yet".to_string()
                    } else {
                        format!("{} are not available yet", table.replace('_', " "))
                    };
                    write_error(
                        w,
                        503,
                        what,
                        "This store does not have the required additive tables.".to_string(),
                        "Update Hive and restart hive hub.".to_string(),
                    );
                    return false;
                }
                Ok(_) => {}
                Err(e) => {
                    addition_failure(w, e.to_string());
                    return false;
                }
            }
        }
        true
    }

    pub(crate) fn addition_rows(
        &self,
        r: &Request,
        query: &str,
        args: Vec<SqlValue>,
    ) -> Result<Vec<JsonMap>> {
        self.query_rows(&r.ctx, query, args)
    }

    /// Message rows with `choices` parsed from its JSON text into an array,
    /// so the hub renders the answers as buttons without parsing.
    pub(crate) fn addition_messages_rows(
        &self,
        r: &Request,
        query: &str,
        args: Vec<SqlValue>,
    ) -> Result<Vec<JsonMap>> {
        let mut rows = self.addition_rows(r, query, args)?;
        for row in &mut rows {
            let parsed = match row.get("choices") {
                Some(Value::String(text)) => serde_json::to_value(hive_tasks::parse_choices(text))?,
                Some(Value::Array(a)) => Value::Array(a.clone()),
                _ => Value::Array(Vec::new()),
            };
            row.insert("choices".to_string(), parsed);
        }
        Ok(rows)
    }

    pub(crate) fn query_rows(
        &self,
        _ctx: &hive_bus::CancellationToken,
        query: &str,
        args: Vec<SqlValue>,
    ) -> Result<Vec<JsonMap>> {
        let store = self
            .store
            .as_deref()
            .ok_or_else(|| anyhow!("the store is unavailable"))?;
        let conn = store.conn()?;
        let mut stmt = conn.prepare(query)?;
        let columns: Vec<String> = stmt.column_names().map(|s| s.to_string()).collect();
        let refs: Vec<&dyn rusqlite::ToSql> =
            args.iter().map(|v| v as &dyn rusqlite::ToSql).collect();
        let rows = stmt.query_map(refs.as_slice(), |row| {
            let mut out = JsonMap::new();
            for (i, key) in columns.iter().enumerate() {
                let v: SqlValue = row.get(i)?;
                out.insert(key.clone(), sql_json(v));
            }
            Ok(out)
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub(crate) fn addition_task(&self, r: &Request, id: &str) -> Result<JsonMap> {
        let rows = self.addition_rows(
            r,
            &format!("SELECT {ADDITION_TASK_COLUMNS}{ADDITION_TASK_FROM} WHERE t.id=?"),
            vec![SqlValue::Text(id.to_string())],
        )?;
        let project = self.addition_project(r);
        if rows.is_empty()
            || (!project.is_empty()
                && rows[0].get("project").and_then(Value::as_str).unwrap_or("") != project)
        {
            return Err(hive_cli::errorf(
                2,
                &format!("No task {id:?}"),
                "No task matches this ID in the selected project.",
                "Select an existing task from the task list.",
            )
            .into());
        }
        let mut rows = rows;
        self.addition_task_work(&mut rows)?;
        Ok(rows.remove(0))
    }

    pub(crate) fn addition_task_work(&self, rows: &mut [JsonMap]) -> Result<()> {
        let Some(store) = self.store.as_deref() else {
            return Ok(());
        };
        let tasks = rows
            .iter()
            .map(|row| hive_tasks::Task {
                id: addition_row_string(row, "id"),
                project: addition_row_string(row, "project"),
                job_id: addition_row_string(row, "job_id"),
                ..hive_tasks::Task::default()
            })
            .collect::<Vec<_>>();
        let work = hive_tasks::work_for(store, &tasks)?;
        let in_review = rows
            .iter()
            .any(|row| addition_row_string(row, "status") == "review");
        let checking = if in_review {
            // One project's rows read that project alone.
            let one = tasks.iter().all(|t| t.project == tasks[0].project);
            let project = if one { tasks[0].project.as_str() } else { "" };
            hive_tasks::outcomes::checking(&*store.conn()?, project)?
        } else {
            Default::default()
        };
        for row in rows.iter_mut() {
            let w = work
                .get(&addition_row_string(&*row, "id"))
                .cloned()
                .unwrap_or_default();
            row.insert("jobs_total".to_string(), json!(w.total));
            row.insert("jobs_queued".to_string(), json!(w.queued));
            row.insert("jobs_blocked".to_string(), json!(w.blocked));
            row.insert("jobs_running".to_string(), json!(w.running));
            row.insert("jobs_done".to_string(), json!(w.done));
            row.insert("jobs_failed".to_string(), json!(w.failed));
            row.insert("working".to_string(), value_from(&w.working));
            // In `review` only while Hive checks the merged change: not the
            // owner's turn, and the console says so.
            let id = addition_row_string(&*row, "id");
            row.insert("checking".to_string(), json!(checking.contains(&id)));
            // The owner's wait the daemon named (job.owner-wait): the task's
            // wait line says since when and what held it.
            if let Some(wait) = &w.waiting {
                row.insert("waiting".to_string(), value_from(wait));
            }
        }
        // The issue a task was imported from, for those an issue tracker filed.
        self.addition_task_externals(rows)?;
        // The session a task is the work of, for a session's own task.
        self.addition_task_sessions(rows)?;
        Ok(())
    }

    pub(crate) fn addition_tasks(&self, w: &mut ResponseWriter, r: &Request, parts: Vec<String>) {
        if parts.len() >= 2 && parts[1] == "suggested" {
            self.addition_suggested(w, r, parts);
            return;
        }
        if parts.len() == 3 && parts[2] == "activity" {
            self.addition_task_activity(w, r, &parts[1]);
            return;
        }
        if self.addition_task_lifecycle_route(w, r, &parts) {
            return;
        }
        let merge = parts.len() == 4 && parts[2] == "pr" && parts[3] == "merge";
        if (parts.len() > 3 && !merge)
            || (parts.len() == 3
                && parts[2] != "amend"
                && parts[2] != "cancel"
                && parts[2] != "status"
                && parts[2] != "pull-request")
        {
            addition_not_found(w);
            return;
        }
        let methods = if parts.len() == 1 {
            vec!["GET".to_string(), "POST".to_string()]
        } else if parts.len() >= 3 {
            vec!["POST".to_string()]
        } else {
            vec!["GET".to_string()]
        };
        if !addition_method(w, r, methods)
            || !self.addition_available(
                w,
                r,
                vec![
                    "tasks".to_string(),
                    "task_revisions".to_string(),
                    "messages".to_string(),
                ],
            )
        {
            return;
        }
        if r.method == "POST" {
            self.addition_task_write(w, r, parts);
            return;
        }
        if parts.len() == 1 {
            // The list, a scope and a page at a time: task_list.rs.
            self.addition_task_list(w, r);
            return;
        }
        let task = match self.addition_task(r, &parts[1]) {
            Ok(v) => v,
            Err(e) => {
                addition_failure(w, e.to_string());
                return;
            }
        };
        let revisions = match self.addition_rows(
            r,
            "SELECT rev,title,brief,note,author,at FROM task_revisions WHERE task_id=? ORDER BY rev",
            vec![SqlValue::Text(parts[1].clone())],
        ) {
            Ok(v) => v,
            Err(e) => {
                addition_failure(w, e.to_string());
                return;
            }
        };
        let messages = match self.addition_messages_rows(
            r,
            &format!(
                "SELECT {ADDITION_MESSAGE_COLUMNS} FROM messages WHERE task_id=? ORDER BY rowid"
            ),
            vec![SqlValue::Text(parts[1].clone())],
        ) {
            Ok(v) => v,
            Err(e) => {
                addition_failure(w, e.to_string());
                return;
            }
        };
        let project = addition_row_string(&task, "project");
        let job_id = addition_row_string(&task, "job_id");
        // A task's jobs carry `task:ID` or `task:ID:label` (one task, several jobs).
        let (exact, labelled) = hive_store::task_source_params(&parts[1]);
        let mut jobs = match self.addition_rows(
            r,
            &format!(
                "SELECT id,project,kind,tier,title,brief,source,priority,status,created_at,created_by,\
             lease_agent AS agent,lease_until,generation,attempts,finished_at,result,branch,needs,\
             (SELECT hs.id FROM harness_sessions hs WHERE hs.job_id = jobs.id ORDER BY hs.started_at DESC LIMIT 1) AS harness_session,\
             (SELECT r.commits FROM runs r WHERE r.job_id = jobs.id ORDER BY r.started_at DESC LIMIT 1) AS commits \
             FROM jobs WHERE +project=? AND ({} OR (? != '' AND id=?)) ORDER BY created_at,id",
                hive_store::task_source_clause("source")
            ),
            vec![
                SqlValue::Text(project.clone()),
                SqlValue::Text(exact),
                SqlValue::Text(labelled),
                SqlValue::Text(job_id.clone()),
                SqlValue::Text(job_id),
            ],
        ) {
            Ok(v) => v,
            Err(e) => {
                addition_failure(w, e.to_string());
                return;
            }
        };
        // How many files each job's worker left for the owner (one read_dir
        // per job), so the task view can offer the evidence without a
        // second request.
        if let Some(store) = self.store.as_deref() {
            for job in &mut jobs {
                let count =
                    job.get("id")
                        .and_then(Value::as_str)
                        .map(|id| {
                            hive_harness::artifacts::list(
                                &hive_harness::artifacts::job_artifacts_dir(&store.home, id),
                            )
                            .len()
                        })
                        .unwrap_or(0);
                job.insert("artifacts".to_string(), json!(count));
            }
            // The step whose branch a landing is checking now reads
            // "Reviewing" (hive-land.lock names the branch).
            let landing = store
                .project(&project)
                .ok()
                .flatten()
                .and_then(|p| hive_harness::conversation::landing_branch(&p.path));
            for job in &mut jobs {
                let branch = job.get("branch").and_then(Value::as_str).unwrap_or("");
                let reviewing = !branch.is_empty() && landing.as_deref() == Some(branch);
                job.insert("reviewing".to_string(), json!(reviewing));
            }
        }
        let lead_work = match self.addition_lead_work(&project) {
            Ok(v) => v,
            Err(e) => {
                addition_failure(w, e.to_string());
                return;
            }
        };
        let delivery = self
            .store
            .as_deref()
            .and_then(|store| hive_tasks::delivery_for(store, &parts[1]).ok())
            .map(|d| serde_json::to_value(d).unwrap_or(serde_json::Value::Null))
            .unwrap_or(serde_json::Value::Null);
        // The task screen polls this every few seconds; an unchanged task
        // answers 304 to the tag it already holds (TASK-210).
        crate::server::write_json_etag(
            w,
            r,
            json!({"task": task, "revisions": revisions, "messages": messages, "jobs": jobs, "lead_work": lead_work, "delivery": delivery}),
        );
    }

    /// `GET /api/v1/tasks/{id}/activity?limit=N`: the task's story in order
    /// (`hive_tasks::activity_window`) - what the owner wrote, what the lead
    /// and its workers did step by step, what landed. `limit` keeps the
    /// newest lines (default 400; 0 for all); `before=<line id>` and
    /// `since=<line id>` pick the page before a line or what came after it.
    pub(crate) fn addition_task_activity(&self, w: &mut ResponseWriter, r: &Request, id: &str) {
        if !addition_method(w, r, vec!["GET".to_string()])
            || !self.addition_available(
                w,
                r,
                vec![
                    "tasks".to_string(),
                    "task_revisions".to_string(),
                    "messages".to_string(),
                ],
            )
        {
            return;
        }
        let Some(store) = self.store.as_deref() else {
            addition_failure(w, "store is not available".to_string());
            return;
        };
        if let Err(e) = self.addition_task(r, id) {
            addition_failure(w, e.to_string());
            return;
        }
        let limit = if r.query_all("limit").is_empty() {
            hive_tasks::ACTIVITY_DEFAULT_LIMIT
        } else {
            match r.query("limit").parse::<usize>() {
                Ok(n) if n <= 100_000 => n,
                _ => {
                    write_error(
                        w,
                        400,
                        "Invalid limit".to_string(),
                        "limit must be a whole number of lines, 0 for all.".to_string(),
                        "Use ?limit=400 or leave it out.".to_string(),
                    );
                    return;
                }
            }
        };
        // TASK-206: `before=<line id>` is the page before that line for
        // "Show earlier", `since=<line id>` what a poll appends.
        let (since, before) = (r.query("since"), r.query("before"));
        let window = if !since.is_empty() {
            hive_tasks::ActivityWindow::Since(since)
        } else if !before.is_empty() {
            hive_tasks::ActivityWindow::Before(before, limit)
        } else {
            hive_tasks::ActivityWindow::Latest(limit)
        };
        // The task screen polls this feed; an unchanged window answers 304
        // to the tag the browser already holds (TASK-210), so a quiet task
        // costs no download.
        match hive_tasks::activity_window(store, id, &window) {
            Ok(a) => match serde_json::to_value(a) {
                Ok(v) => crate::server::write_json_etag(w, r, v),
                Err(e) => addition_failure(w, e.to_string()),
            },
            Err(e) => addition_failure(w, e.to_string()),
        }
    }

    /// Where the project's lead is (`hive_tasks::lead_work_for`): the task
    /// chat reads it under the owner's latest message - in line, reading,
    /// or seen. Null without a project or a store.
    pub(crate) fn addition_lead_work(&self, project: &str) -> Result<Value> {
        let Some(store) = self.store.as_deref() else {
            return Ok(Value::Null);
        };
        if project.is_empty() {
            return Ok(Value::Null);
        }
        Ok(serde_json::to_value(hive_tasks::lead_work_for(
            store, project,
        )?)?)
    }

    pub(crate) fn addition_messages(
        &self,
        w: &mut ResponseWriter,
        r: &Request,
        parts: Vec<String>,
    ) {
        if parts.len() != 1 {
            addition_not_found(w);
            return;
        }
        if !addition_method(w, r, vec!["GET".to_string(), "POST".to_string()])
            || !self.addition_available(w, r, vec!["messages".to_string(), "tasks".to_string()])
        {
            return;
        }
        if r.method == "POST" {
            self.addition_message_write(w, r);
            return;
        }
        // TASK-206: a conversation reads oldest to newest, but the console
        // loads its latest part: `limit` newest messages (default 100, 0
        // for all) in reading order, `before=<id>` the page before that
        // message for "Show earlier messages", and `since=<id>` everything
        // after that message for a poll that appends.
        let (limit, ok) = addition_integer(w, &r.query("limit"), "limit", MESSAGES_PAGE, 1000);
        if !ok {
            return;
        }
        let since = r.query("since");
        let before = r.query("before");
        // The project and task filter, kept apart: the tasks named beside
        // the messages are those of every message it matches, not only of
        // this page or of what came since, because the console's feed keeps
        // the newest answer's `tasks` as they come.
        let mut filter = String::from(" WHERE 1=1");
        let mut filter_args = Vec::new();
        let project = self.addition_project(r);
        if !project.is_empty() {
            filter.push_str(" AND project=?");
            filter_args.push(SqlValue::Text(project.clone()));
        }
        let task = r.query("task");
        if !task.is_empty() {
            filter.push_str(" AND task_id=?");
            filter_args.push(SqlValue::Text(task.clone()));
        }
        let mut query = format!("SELECT {ADDITION_MESSAGE_COLUMNS} FROM messages{filter}");
        let mut args = filter_args.clone();
        if !since.is_empty() {
            query.push_str(" AND rowid>(SELECT rowid FROM messages WHERE id=?)");
            args.push(SqlValue::Text(since.clone()));
        }
        if !before.is_empty() {
            query.push_str(" AND rowid<(SELECT rowid FROM messages WHERE id=?)");
            args.push(SqlValue::Text(before));
        }
        // A poll's `since` answer is what is new, whole and in order; a page
        // is the newest `limit` rows, read newest first and turned around.
        let paged = since.is_empty() && limit > 0;
        if paged {
            query.push_str(" ORDER BY rowid DESC LIMIT ?");
            args.push(SqlValue::Integer(limit + 1));
        } else {
            query.push_str(" ORDER BY rowid");
        }
        let mut messages = match self.addition_messages_rows(r, &query, args) {
            Ok(v) => v,
            Err(e) => {
                addition_failure(w, e.to_string());
                return;
            }
        };
        let mut has_more = false;
        if paged {
            has_more = messages.len() as i64 > limit;
            messages.truncate(limit as usize);
            messages.reverse();
        }
        let next_before = if has_more {
            messages
                .first()
                .and_then(|m| m.get("id"))
                .cloned()
                .unwrap_or(Value::Null)
        } else {
            Value::Null
        };
        // The tasks those messages are about, and the one asked for even
        // before anybody wrote in it: the chat titles each part and knows
        // whether it still takes an answer without loading the task list,
        // which holds every task ever finished.
        let mut about = format!(
            "SELECT id,title,status FROM tasks WHERE (id IN (SELECT task_id FROM messages{filter})"
        );
        let mut about_args = filter_args;
        if !task.is_empty() {
            about.push_str(" OR id=?");
            about_args.push(SqlValue::Text(task));
        }
        about.push(')');
        if !project.is_empty() {
            about.push_str(" AND project=?");
            about_args.push(SqlValue::Text(project.clone()));
        }
        let tasks = match self.addition_rows(r, &(about + " ORDER BY id"), about_args) {
            Ok(v) => v,
            Err(e) => {
                addition_failure(w, e.to_string());
                return;
            }
        };
        let lead_work = match self.addition_lead_work(&project) {
            Ok(v) => v,
            Err(e) => {
                addition_failure(w, e.to_string());
                return;
            }
        };
        write_json(
            w,
            200,
            json!({"messages": messages, "tasks": tasks, "lead_work": lead_work, "has_more": has_more, "next_before": next_before}),
        );
    }

    pub(crate) fn addition_compute(&self, w: &mut ResponseWriter, r: &Request, parts: Vec<String>) {
        if parts.len() == 4 && parts[1] == "executors" && parts[3] == "remove" {
            self.addition_executor_remove(w, r, parts[2].clone());
            return;
        }
        if parts.len() == 2 && parts[1] == "executors" {
            self.addition_machine_add(w, r);
            return;
        }
        if parts.len() == 4 && parts[1] == "pairings" && parts[3] == "dismiss" {
            self.addition_pairing_dismiss(w, r, parts[2].clone());
            return;
        }
        // TASK-165: the owner's rental dialog and the answers on a request a limit refused.
        if parts.len() == 2 && parts[1] == "preview" {
            self.addition_compute_preview(w, r);
            return;
        }
        if parts.len() == 2 && (parts[1] == "linux" || parts[1] == "refile-today") {
            self.addition_compute_owner(w, r, &parts[1]);
            return;
        }
        if parts.len() == 3 && (parts[2] == "rent" || parts[2] == "keep-off") {
            self.addition_compute_answer(w, r, &parts[1], &parts[2]);
            return;
        }
        if parts.len() != 1 && (parts.len() != 3 || (parts[2] != "approve" && parts[2] != "deny")) {
            addition_not_found(w);
            return;
        }
        let method = if parts.len() == 3 { "POST" } else { "GET" };
        if !addition_method(w, r, vec![method.to_string()])
            || !self.addition_available(w, r, vec!["compute_requests".to_string()])
        {
            return;
        }
        if r.method == "POST" {
            self.addition_compute_write(w, r, &parts[1], &parts[2]);
            return;
        }
        // TASK-204: the default answer carries the requests that still matter and counts the
        // past ones; `past=1` pages through those, newest first (crate::compute_list).
        let project = self.addition_project(r);
        let page = match crate::compute_list::past_query(
            &r.query("past"),
            &r.query("limit"),
            &r.query("before"),
        ) {
            Ok(page) => page,
            Err(why) => {
                crate::compute_list::bad_page(w, why);
                return;
            }
        };
        if let Some(page) = page {
            match self.compute_past(r, &project, &page) {
                Ok(v) => write_json(w, 200, v),
                Err(e) => addition_failure(w, e.to_string()),
            }
            return;
        }
        let (mut requests, past_total, past_failed) = match self.compute_current(r, &project) {
            Ok(v) => v,
            Err(e) => {
                addition_failure(w, e.to_string());
                return;
            }
        };
        // A removed machine is kept in the store as history; no page shows it (TASK-204).
        let executors = match self.addition_rows(
            r,
            "SELECT * FROM executors WHERE status != 'removed' ORDER BY name",
            vec![],
        ) {
            Ok(v) => v,
            Err(e) => {
                addition_failure(w, e.to_string());
                return;
            }
        };
        let Some(store) = self.store.as_deref() else {
            return;
        };
        let caps = match hive_tasks::get_caps(store) {
            Ok(v) => value_from(&v),
            Err(e) => {
                addition_failure(w, e.to_string());
                return;
            }
        };
        // Machines that dial in (ADR-070 step 2): enrolled devices with
        // their last-seen time, for the revoke button and the "dials in"
        // line; a store from before the tables exist lists none.
        let devices = hive_runner::dial::devices(store).unwrap_or_default();
        // A request a limit refused, not yet answered, carries the limit it hit: its row reads
        // "Not rented: ..." with Rent it anyway / Rent it and raise the limit to N / Do not rent
        // (TASK-165 item 4). `refused_today` is what a limit change offers to file again.
        // The open limit hits of every failed request come in one query (TASK-184 item i), not
        // two per failed request on every poll.
        let mut hits = hive_tasks::open_limit_hits(store).unwrap_or_default();
        let today = store.now().get(..10).unwrap_or_default().to_string();
        let mut refused_today = Vec::new();
        for req in requests.iter_mut() {
            if addition_row_string(&*req, "status") != "failed" {
                continue;
            }
            let id = addition_row_string(&*req, "id");
            if let Some(hit) = hits.remove(&id) {
                if addition_row_string(&*req, "updated_at").get(..10) == Some(today.as_str()) {
                    refused_today.push(Value::String(id));
                }
                req.insert("limit_hit".into(), value_from(&hit));
            }
        }
        write_json(
            w,
            200,
            json!({"requests": requests, "past_total": past_total, "past_failed": past_failed, "executors": executors, "caps": caps, "pairings": self.pairings_json(), "devices": devices, "refused_today": refused_today}),
        );
    }

    /// GET compute/preview?project=P&hours=N: what the owner reads before renting (TASK-165
    /// items 1 and 3) - how many waiting jobs could run on the machine or what keeps them off,
    /// the limit an agent's request would pass, and the risk of letting the project's jobs run
    /// on Linux.
    pub(crate) fn addition_compute_preview(&self, w: &mut ResponseWriter, r: &Request) {
        if !addition_method(w, r, vec!["GET".to_string()])
            || !self.addition_available(w, r, vec!["compute_requests".to_string()])
        {
            return;
        }
        let Some(store) = self.store.as_deref() else {
            return;
        };
        let mut project = r.query("project");
        if project.is_empty() {
            project = self.project.clone();
        }
        let hours = r.query("hours").trim().parse::<i32>().unwrap_or(4).max(1);
        let preview = hive_runner::compute::rental_preview(store, &project, hours);
        write_json(w, 200, value_from(&preview));
    }

    /// POST compute/linux {"project": P}: Let project jobs run on Linux - the OS words a rented
    /// Linux machine lacks leave the project's needs. POST compute/refile-today: Rent it anyway
    /// for every request a limit refused today, offered after a limit change.
    pub(crate) fn addition_compute_owner(&self, w: &mut ResponseWriter, r: &Request, what: &str) {
        if !addition_method(w, r, vec!["POST".to_string()])
            || !self.addition_available(w, r, vec!["compute_requests".to_string()])
        {
            return;
        }
        let (payload, ok) = crate::server::read_payload(w, r);
        if !ok {
            return;
        }
        let _lock = ADDITION_WRITES.lock().unwrap_or_else(|e| e.into_inner());
        let Some(store) = self.store.as_deref() else {
            return;
        };
        if what == "linux" {
            let (mut project, ok) =
                addition_string(w, &payload, "project", self.project.is_empty());
            if !ok {
                return;
            }
            if project.is_empty() {
                project = self.project.clone();
            }
            match hive_runner::compute::let_project_run_on_linux(
                store,
                &project,
                hive_store::HUMAN_AGENT,
            ) {
                Ok(needs) => write_json(w, 200, json!({"project": project, "needs": needs})),
                Err(e) => addition_failure(w, e.to_string()),
            }
            return;
        }
        let refused = match hive_tasks::refused_today(store) {
            Ok(v) => v,
            Err(e) => {
                addition_failure(w, e.to_string());
                return;
            }
        };
        // Rent them now files what the owner was shown (TASK-184 item e): with `ids`, only those
        // of today's refused requests - one refused after the offer was read waits for its own
        // answer. Each is filed on its own; one that fails is named in `failed` beside the ones
        // filed, never an error after some were filed.
        let only: Option<Vec<String>> = match payload.get("ids") {
            None | Some(Value::Null) => None,
            Some(Value::Array(ids)) if ids.iter().all(Value::is_string) => Some(
                ids.iter()
                    .filter_map(|v| v.as_str().map(str::to_string))
                    .collect(),
            ),
            Some(_) => {
                write_error(
                    w,
                    400,
                    "Invalid ids".to_string(),
                    "ids must be a list of request ids, such as [\"CR-012\"].".to_string(),
                    "Send the ids the offer listed, or no ids for every request refused today."
                        .to_string(),
                );
                return;
            }
        };
        let longest = refused
            .iter()
            .filter(|(req, _)| only.as_ref().is_none_or(|ids| ids.contains(&req.id)))
            .map(|(req, _)| req.hours)
            .max();
        if let Some((what, why, fix)) =
            longest.and_then(|h| crate::machines::old_daemon_refuses_owners(store, h))
        {
            write_error(w, 409, what, why, fix);
            return;
        }
        let mut filed = Vec::new();
        let mut requests = Vec::new();
        let mut failed = Vec::new();
        for (req, _) in refused {
            if !self.project.is_empty() && req.project != self.project {
                continue;
            }
            if only.as_ref().is_some_and(|ids| !ids.contains(&req.id)) {
                continue;
            }
            match hive_tasks::refile(store, &req.id, false, hive_store::HUMAN_AGENT) {
                Ok(new) => {
                    filed.push(new.id.clone());
                    requests.push(json!({"from": req.id, "request": value_from(&new)}));
                }
                Err(e) => failed.push(json!({"id": req.id, "error": e.to_string()})),
            }
        }
        write_json(
            w,
            200,
            json!({"filed": filed, "requests": requests, "failed": failed}),
        );
    }

    /// POST compute/<id>/rent {"raise": bool} or compute/<id>/keep-off: the owner's answer on a
    /// request a limit refused - Rent it anyway (a new request of the owner's, which no limit
    /// refuses), Rent it and raise the limit to N, or Do not rent.
    pub(crate) fn addition_compute_answer(
        &self,
        w: &mut ResponseWriter,
        r: &Request,
        id: &str,
        action: &str,
    ) {
        if !addition_method(w, r, vec!["POST".to_string()])
            || !self.addition_available(w, r, vec!["compute_requests".to_string()])
        {
            return;
        }
        let (payload, ok) = crate::server::read_payload(w, r);
        if !ok {
            return;
        }
        let _lock = ADDITION_WRITES.lock().unwrap_or_else(|e| e.into_inner());
        let Some(store) = self.store.as_deref() else {
            return;
        };
        let cur = match hive_tasks::get_compute(store, id) {
            Ok(c) if self.project.is_empty() || c.project == self.project => c,
            _ => {
                addition_failure(w, "not found".to_string());
                return;
            }
        };
        if !matches!(hive_tasks::open_limit_hit(store, &cur.id), Ok(Some(_))) {
            write_error(
                w,
                409,
                "Compute request was not refused by a limit".to_string(),
                "Only a request a rental limit refused, not answered yet, may be rented again or kept off.".to_string(),
                "Refresh the compute requests.".to_string(),
            );
            return;
        }
        if action == "keep-off" {
            match hive_tasks::keep_off(store, &cur.id, hive_store::HUMAN_AGENT) {
                Ok(()) => write_json(w, 200, json!({"request": value_from(&cur)})),
                Err(e) => addition_failure(w, e.to_string()),
            }
            return;
        }
        // A refused request passes a limit by definition: a daemon of another build would fail
        // the owner's new one with "cap: ..." (TASK-184 item h).
        if let Some((what, why, fix)) = crate::machines::old_daemon_refuses_owners(store, cur.hours)
        {
            write_error(w, 409, what, why, fix);
            return;
        }
        let raise = matches!(payload.get("raise"), Some(Value::Bool(true)));
        match hive_tasks::refile(store, &cur.id, raise, hive_store::HUMAN_AGENT) {
            Ok(new) => write_json(w, 201, json!({"request": value_from(&new)})),
            Err(e) => addition_failure(w, e.to_string()),
        }
    }

    fn outcomes(&self, w: &mut ResponseWriter, r: &Request) {
        if !addition_method(w, r, vec!["GET".into(), "POST".into()])
            || !self.addition_available(w, r, vec!["tasks".into(), "task_outcomes".into()])
        {
            return;
        }
        let Some(s) = self.store.as_deref() else {
            return;
        };
        if r.method == "GET" {
            match hive_tasks::outcomes::list(s, &self.project) {
                Ok(items) => crate::server::write_json_etag(w, r, json!({"items":items})),
                Err(e) => write_error(
                    w,
                    500,
                    "Cannot read outcomes".into(),
                    e.to_string(),
                    "Refresh the list.".into(),
                ),
            }
            return;
        }
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Change {
            #[serde(default)]
            id: String,
            #[serde(default)]
            revision: i64,
            action: String,
            #[serde(default)]
            checks: Vec<String>,
            /// `finish`: every result the owner ends, as they saw it.
            #[serde(default)]
            items: Vec<Shown>,
        }
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Shown {
            id: String,
            revision: i64,
        }
        let (payload, ok) = crate::server::read_payload(w, r);
        if !ok {
            return;
        }
        let Ok(req) = serde_json::from_value::<Change>(json!(payload)) else {
            write_error(
                w,
                400,
                "Invalid request".into(),
                "Expected task, revision and action.".into(),
                "Refresh and try again.".into(),
            );
            return;
        };
        let _lock = ADDITION_WRITES.lock().unwrap_or_else(|e| e.into_inner());
        if req.action == "finish" {
            let items: Vec<(String, i64)> =
                req.items.into_iter().map(|i| (i.id, i.revision)).collect();
            match hive_tasks::outcomes::finish(s, &self.project, &items) {
                Ok(n) => write_json(w, 200, json!({"ok":true,"finished":n})),
                Err(e) => write_error(
                    w,
                    409,
                    "Cannot finish".into(),
                    e.to_string(),
                    "Refresh and check the request.".into(),
                ),
            }
            return;
        }
        match hive_tasks::outcomes::change(
            s,
            &self.project,
            &req.id,
            req.revision,
            &req.action,
            &req.checks,
        ) {
            Ok(()) => write_json(w, 200, json!({"ok":true})),
            Err(e) => write_error(
                w,
                409,
                "Cannot update checks".into(),
                e.to_string(),
                "Refresh and check the request.".into(),
            ),
        }
    }

    pub(crate) fn addition_task_write(
        &self,
        w: &mut ResponseWriter,
        r: &Request,
        parts: Vec<String>,
    ) {
        let (payload, ok) = crate::server::read_payload(w, r);
        if !ok {
            return;
        }
        let _lock = ADDITION_WRITES.lock().unwrap_or_else(|e| e.into_inner());
        let Some(store) = self.store.as_deref() else {
            return;
        };
        if parts.len() == 1 {
            let (mut project, ok) =
                addition_string(w, &payload, "project", self.project.is_empty());
            if !ok {
                return;
            }
            if project.is_empty() {
                project = self.project.clone();
            }
            if !self.project.is_empty() && project != self.project {
                write_error(
                    w,
                    400,
                    "Project mismatch".to_string(),
                    "This hub serves a different project.".to_string(),
                    "Send the task to the selected project.".to_string(),
                );
                return;
            }
            let (title, ok) = addition_string(w, &payload, "title", true);
            if !ok {
                return;
            }
            let (brief, ok) = addition_string(w, &payload, "brief", true);
            if !ok {
                return;
            }
            let (priority, ok) = addition_priority(w, &payload);
            if !ok {
                return;
            }
            let Some(refs) = crate::references::parse(w, &payload) else {
                return;
            };
            let Some(brief) = crate::references::with_context(w, Some(store), &refs, &brief) else {
                return;
            };
            let created = match hive_tasks::new(
                store,
                &project,
                &title,
                &brief,
                priority as i32,
                hive_store::HUMAN_AGENT,
            ) {
                Ok(v) => v,
                Err(e) => {
                    addition_failure(w, e.to_string());
                    return;
                }
            };
            let task = match self.addition_task(r, &created.id) {
                Ok(v) => v,
                Err(e) => {
                    addition_failure(w, e.to_string());
                    return;
                }
            };
            write_json(w, 201, json!({"task": task}));
            return;
        }
        // A session's own task follows its session: nothing here moves it.
        if matches!(parts[2].as_str(), "amend" | "cancel" | "status")
            && crate::session_tasks::refuse_session_task(
                w,
                store,
                &parts[1],
                crate::session_tasks::write_word(&parts[2], &payload),
            )
        {
            return;
        }
        if parts[2] == "status" {
            self.addition_task_status(w, r, store, &parts[1], &payload);
            return;
        }
        if parts[2] == "pull-request" {
            self.addition_task_pull_request(w, r, store, &parts[1]);
            return;
        }
        if parts[2] == "pr" {
            self.addition_task_merge(w, r, store, &parts[1]);
            return;
        }
        let (title, brief, note, reason, ok) = if parts[2] == "amend" {
            let has_title = payload.contains_key("title");
            let (title, ok1) = addition_string(w, &payload, "title", has_title);
            let (brief, ok2) = addition_string(w, &payload, "brief", true);
            let (note, ok3) = addition_string(w, &payload, "note", false);
            (title, brief, note, String::new(), ok1 && ok2 && ok3)
        } else {
            let (reason, ok1) = addition_string(w, &payload, "reason", false);
            (String::new(), String::new(), String::new(), reason, ok1)
        };
        if !ok {
            return;
        }
        let task = match self.addition_task(r, &parts[1]) {
            Ok(v) => v,
            Err(e) => {
                addition_failure(w, e.to_string());
                return;
            }
        };
        let status = addition_row_string(&task, "status");
        if status == "done" || status == "cancelled" {
            write_error(
                w,
                409,
                "Task is closed".to_string(),
                "Completed or cancelled work cannot be amended.".to_string(),
                "Create a new task instead.".to_string(),
            );
            return;
        }
        let result = if parts[2] == "amend" {
            hive_tasks::amend(
                store,
                &parts[1],
                &title,
                &brief,
                &note,
                hive_store::HUMAN_AGENT,
            )
        } else {
            hive_tasks::cancel(store, &parts[1], &reason, hive_store::HUMAN_AGENT)
        };
        if let Err(e) = result {
            addition_failure(w, e.to_string());
            return;
        }
        let task = match self.addition_task(r, &parts[1]) {
            Ok(v) => v,
            Err(e) => {
                addition_failure(w, e.to_string());
                return;
            }
        };
        write_json(w, 200, json!({"task": task}));
    }

    /// `POST /api/v1/tasks/{id}/status` `{status, words?}`: the owner moves
    /// a task on - `done` after picking "good enough", `in_progress` to hand
    /// a review back to the lead. `words` go to the task's chat first as the
    /// owner's message, so the lead reads why.
    fn addition_task_status(
        &self,
        w: &mut ResponseWriter,
        r: &Request,
        store: &hive_store::Store,
        id: &str,
        payload: &JsonMap,
    ) {
        let (status, ok) = addition_string(w, payload, "status", true);
        if !ok {
            return;
        }
        if !hive_tasks::STATUSES.contains(&status.as_str()) {
            write_error(
                w,
                400,
                "Invalid task status".to_string(),
                "The requested status is not a task state.".to_string(),
                "Use open, planned, in_progress, review, done, or cancelled.".to_string(),
            );
            return;
        }
        let (words, ok) = addition_string(w, payload, "words", false);
        if !ok {
            return;
        }
        let task = match self.addition_task(r, id) {
            Ok(v) => v,
            Err(e) => {
                addition_failure(w, e.to_string());
                return;
            }
        };
        let current = addition_row_string(&task, "status");
        if current == "done" || current == "cancelled" {
            write_error(
                w,
                409,
                "Task is closed".to_string(),
                "Completed or cancelled work does not change status.".to_string(),
                "Create a new task instead.".to_string(),
            );
            return;
        }
        if !words.trim().is_empty()
            && let Err(e) = hive_tasks::send_message(store, "", id, hive_store::HUMAN_AGENT, &words)
        {
            addition_failure(w, e.to_string());
            return;
        }
        // The owner's words may already have moved a review on; only the
        // remaining step is taken.
        let now = match hive_tasks::get(store, id) {
            Ok((t, _)) => t.status,
            Err(e) => {
                addition_failure(w, e.to_string());
                return;
            }
        };
        if now != status
            && let Err(e) = hive_tasks::set_status(store, id, &status, hive_store::HUMAN_AGENT)
        {
            addition_failure(w, e.to_string());
            return;
        }
        let task = match self.addition_task(r, id) {
            Ok(v) => v,
            Err(e) => {
                addition_failure(w, e.to_string());
                return;
            }
        };
        write_json(w, 200, json!({"task": task}));
    }

    /// `POST /api/v1/tasks/{id}/pull-request`: the owner's old ask for a
    /// pull request of the landed work. Every finished task gets its own
    /// pull request now and nothing answers the ask any more, so it is
    /// refused rather than left pending for ever; the page stopped
    /// offering it, and a stale page or script learns why here.
    fn addition_task_pull_request(
        &self,
        w: &mut ResponseWriter,
        r: &Request,
        _store: &hive_store::Store,
        id: &str,
    ) {
        if let Err(e) = self.addition_task(r, id) {
            addition_failure(w, e.to_string());
            return;
        }
        write_error(
            w,
            409,
            "No pull request to ask for".to_string(),
            "Every task now gets its pull request automatically once its steps are done."
                .to_string(),
            "Watch the task's sheet: it says where the pull request stands and offers Merge when the review hands it to you."
                .to_string(),
        );
    }

    pub(crate) fn addition_message_write(&self, w: &mut ResponseWriter, r: &Request) {
        let (payload, ok) = crate::server::read_payload(w, r);
        if !ok {
            return;
        }
        let _lock = ADDITION_WRITES.lock().unwrap_or_else(|e| e.into_inner());
        let Some(store) = self.store.as_deref() else {
            return;
        };
        let (mut project, ok) = addition_string(w, &payload, "project", self.project.is_empty());
        if !ok {
            return;
        }
        if project.is_empty() {
            project = self.project.clone();
        }
        if !self.project.is_empty() && project != self.project {
            write_error(
                w,
                400,
                "Project mismatch".to_string(),
                "This hub serves a different project.".to_string(),
                "Send the message to the selected project.".to_string(),
            );
            return;
        }
        let (task_id, ok) = addition_string(w, &payload, "task_id", false);
        if !ok {
            return;
        }
        let (body, ok) = addition_string(w, &payload, "body", true);
        if !ok {
            return;
        }
        let message = match hive_tasks::send_message(
            store,
            &project,
            &task_id,
            hive_store::HUMAN_AGENT,
            &body,
        ) {
            Ok(v) => v,
            Err(e) => {
                addition_failure(w, e.to_string());
                return;
            }
        };
        let mut messages = match self.addition_messages_rows(
            r,
            &format!("SELECT {ADDITION_MESSAGE_COLUMNS} FROM messages WHERE id=?"),
            vec![SqlValue::Text(message.id)],
        ) {
            Ok(v) => v,
            Err(e) => {
                addition_failure(w, e.to_string());
                return;
            }
        };
        if messages.is_empty() {
            addition_failure(w, "not found".to_string());
            return;
        }
        write_json(w, 201, json!({"message": messages.remove(0)}));
    }

    pub(crate) fn addition_compute_write(
        &self,
        w: &mut ResponseWriter,
        r: &Request,
        id: &str,
        action: &str,
    ) {
        let (payload, ok) = crate::server::read_payload(w, r);
        if !ok {
            return;
        }
        let _lock = ADDITION_WRITES.lock().unwrap_or_else(|e| e.into_inner());
        let Some(store) = self.store.as_deref() else {
            return;
        };
        let (words, ok) = addition_string(w, &payload, "words", false);
        if !ok {
            return;
        }
        let query = "SELECT id,project,requested_by,size,hours,reason,status,decided_by,executor,note,at,updated_at FROM compute_requests WHERE id=?";
        let mut requests = match self.addition_rows(r, query, vec![SqlValue::Text(id.to_string())])
        {
            Ok(v) => v,
            Err(e) => {
                addition_failure(w, e.to_string());
                return;
            }
        };
        if requests.is_empty()
            || (!self.project.is_empty()
                && addition_row_string(&requests[0], "project") != self.project)
        {
            addition_failure(w, "not found".to_string());
            return;
        }
        if addition_row_string(&requests[0], "status") != "pending" {
            write_error(
                w,
                409,
                "Compute request is already decided".to_string(),
                "Only pending requests may be approved or denied.".to_string(),
                "Refresh the compute requests.".to_string(),
            );
            return;
        }
        if action == "approve"
            && let Some((what, why, fix)) = crate::machines::old_daemon_refuses_owners(
                store,
                requests[0]
                    .get("hours")
                    .and_then(Value::as_i64)
                    .unwrap_or(1) as i32,
            )
        {
            write_error(w, 409, what, why, fix);
            return;
        }
        let result = if action == "approve" {
            hive_tasks::approve(store, id, &words, hive_store::HUMAN_AGENT)
        } else {
            hive_tasks::deny(store, id, &words, hive_store::HUMAN_AGENT)
        };
        if let Err(e) = result {
            addition_failure(w, e.to_string());
            return;
        }
        requests = match self.addition_rows(r, query, vec![SqlValue::Text(id.to_string())]) {
            Ok(v) => v,
            Err(e) => {
                addition_failure(w, e.to_string());
                return;
            }
        };
        if requests.is_empty() {
            addition_failure(w, "not found".to_string());
            return;
        }
        write_json(w, 200, json!({"request": requests.remove(0)}));
    }

    pub(crate) fn addition_records(&self, w: &mut ResponseWriter, r: &Request, parts: Vec<String>) {
        if parts.len() == 3 {
            self.addition_record_decision(w, r, &parts[1], &parts[2]);
            return;
        }
        if parts.len() > 2 {
            addition_not_found(w);
            return;
        }
        if !addition_method(w, r, vec!["GET".to_string()])
            || !self.addition_available(
                w,
                r,
                vec!["records".to_string(), "record_revisions".to_string()],
            )
        {
            return;
        }
        let Some(store) = self.store.as_deref() else {
            return;
        };
        if parts.len() == 1 {
            let records = match store.list_records(hive_store::RecordFilter {
                project: self.addition_project(r),
                kind: r.query("kind"),
                status: r.query("status"),
                area: r.query("area"),
                ..Default::default()
            }) {
                Ok(v) => v,
                Err(e) => {
                    addition_failure(w, e.to_string());
                    return;
                }
            };
            let out = records.into_iter().map(addition_record).collect::<Vec<_>>();
            write_json(w, 200, json!({"records": out}));
            return;
        }
        let (rev, ok) = addition_integer(w, &r.query("rev"), "rev", 0, 0);
        if !ok {
            return;
        }
        let (rec, revision) = match store.get_record(&parts[1], rev) {
            Ok((rec, Some(rev))) => (rec, rev),
            Ok((rec, None)) => {
                write_error(
                    w,
                    404,
                    "Revision not found".to_string(),
                    "record revision not found".to_string(),
                    "Select an existing revision.".to_string(),
                );
                let _ = rec;
                return;
            }
            Err(e) => {
                if e.to_string().contains(" has no revision ") {
                    write_error(
                        w,
                        404,
                        "Revision not found".to_string(),
                        "record revision not found".to_string(),
                        "Select an existing revision.".to_string(),
                    );
                    return;
                }
                addition_failure(w, e.to_string());
                return;
            }
        };
        let project = self.addition_project(r);
        if !project.is_empty() && project != rec.project {
            addition_failure(w, "no such record".to_string());
            return;
        }
        let revisions = match store.revisions(&rec.id) {
            Ok(v) => v,
            Err(e) => {
                addition_failure(w, e.to_string());
                return;
            }
        };
        let history = revisions
            .into_iter()
            .map(|r| json!({"rev": r.rev, "author": r.author, "at": r.at, "note": r.note}))
            .collect::<Vec<_>>();
        write_json(
            w,
            200,
            json!({
                "record": addition_record(rec.clone()),
                "frontmatter": revision.frontmatter,
                "body": revision.body,
                "revisions": history,
                "draft": crate::evolution::draft_summary(store, &rec.id, true),
                // The merged pull requests of the tasks building this record:
                // declining it queues one job that takes them out, and the
                // console says so before the owner picks (TASK-147).
                "merged_work": hive_runner::record_gate::merged_work_json(store, &rec),
            }),
        );
    }

    pub(crate) fn addition_constitution(&self, w: &mut ResponseWriter, r: &Request) {
        if !addition_method(w, r, vec!["GET".to_string()])
            || !self.addition_available(
                w,
                r,
                vec!["records".to_string(), "record_revisions".to_string()],
            )
        {
            return;
        }
        let Some(store) = self.store.as_deref() else {
            return;
        };
        let mut project = self.addition_project(r);
        if project.is_empty() {
            match store.brain() {
                Ok(Some(brain)) => project = brain.slug,
                Ok(None) => {}
                Err(e) => {
                    addition_failure(w, e.to_string());
                    return;
                }
            }
        }
        if project.is_empty() {
            write_error(
                w,
                400,
                "A project is required".to_string(),
                "There is no default framework project.".to_string(),
                "Select a project with ?project=<slug>.".to_string(),
            );
            return;
        }
        if project != hive_store::COMMONS_SLUG {
            match store.project(&project) {
                Ok(Some(_)) => {}
                Ok(None) => {
                    write_error(
                        w,
                        404,
                        "no such project".to_string(),
                        "The requested project is not registered.".to_string(),
                        "Select a registered project.".to_string(),
                    );
                    return;
                }
                Err(e) => {
                    addition_failure(w, e.to_string());
                    return;
                }
            }
        }
        let records = match store.list_records(hive_store::RecordFilter {
            project: project.clone(),
            kind: "evolution".to_string(),
            slug: "constitution".to_string(),
            ..Default::default()
        }) {
            Ok(v) => v,
            Err(e) => {
                addition_failure(w, e.to_string());
                return;
            }
        };
        if records.is_empty() {
            write_json(
                w,
                200,
                json!({"record": Value::Null, "body": "", "amendments": Vec::<Value>::new()}),
            );
            return;
        }
        let (rec, revision) = match store.get_record(&records[0].id, 0) {
            Ok((rec, Some(rev))) => (rec, rev),
            Ok((rec, None)) => (rec, hive_store::Revision::default()),
            Err(e) => {
                addition_failure(w, e.to_string());
                return;
            }
        };
        let mut amendments = Vec::new();
        if self.source.is_some() {
            match self.snapshot(&project, "") {
                Ok(snapshot) => {
                    for amendment in snapshot.amendments {
                        let status = addition_row_string(&amendment, "status");
                        amendments.push(json!({
                            "id": amendment.get("id").cloned().unwrap_or(Value::Null),
                            "status": status,
                            "votes_up": amendment.get("up").cloned().unwrap_or(Value::Null),
                            "votes_down": amendment.get("down").cloned().unwrap_or(Value::Null),
                            "quorum": amendment.get("quorum").cloned().unwrap_or(Value::Null),
                            "passed": status.starts_with("passed"),
                            "protected": addition_protected(&amendment, &revision.body),
                        }));
                    }
                }
                Err(e) => {
                    addition_failure(w, e.to_string());
                    return;
                }
            }
        }
        write_json(
            w,
            200,
            json!({"record": addition_record(rec), "body": revision.body, "amendments": amendments}),
        );
    }

    pub(crate) fn addition_read_events(
        &self,
        r: &Request,
        since: i64,
        limit: i64,
    ) -> Result<Vec<AdditionEvent>> {
        let store = self
            .store
            .as_deref()
            .ok_or_else(|| anyhow!("the store is unavailable"))?;
        let events = hive_bus::latest(store, since, self.addition_event_filter(r), limit as usize)?;
        let redact = hive_bus::redactor(Some(store));
        Ok(events
            .into_iter()
            .map(|event| for_listener(addition_bus_event(redact(event)), r.via_front))
            .collect())
    }

    pub(crate) fn addition_event_filter(&self, r: &Request) -> hive_bus::Filter {
        let mut actions = Vec::new();
        for key in ["kind", "action", "kinds", "actions"] {
            for value in r.query_all(key) {
                for action in value.split(',') {
                    let action = action.trim();
                    if !action.is_empty() {
                        actions.push(action.to_string());
                    }
                }
            }
        }
        hive_bus::Filter {
            actions,
            project: self.addition_project(r),
            subject: r.query("subject"),
            ..Default::default()
        }
    }

    pub(crate) fn addition_events(&self, w: &mut ResponseWriter, r: &Request, parts: Vec<String>) {
        let stream = parts.len() == 2 && parts[1] == "stream";
        if parts.len() != 1 && !stream {
            addition_not_found(w);
            return;
        }
        if !addition_method(w, r, vec!["GET".to_string()])
            || !self.addition_available(w, r, vec!["events".to_string()])
        {
            return;
        }
        let mut cursor = r.query("since");
        if cursor.is_empty() && stream {
            cursor = r.header("Last-Event-ID");
        }
        let (since, ok) = addition_integer(w, &cursor, "since", 0, 0);
        if !ok {
            return;
        }
        let (limit, ok) = addition_integer(w, &r.query("limit"), "limit", 100, 1000);
        if !ok {
            return;
        }
        if limit == 0 {
            write_error(
                w,
                400,
                "Invalid limit".to_string(),
                "limit must be greater than zero.".to_string(),
                "Use a limit between 1 and 1000.".to_string(),
            );
            return;
        }
        let Some(store) = self.store.as_deref() else {
            return;
        };
        let mut head = 0;
        let mut events = Vec::new();
        if stream {
            match hive_bus::last_id(store) {
                Ok(v) => head = v,
                Err(e) => {
                    addition_failure(w, e.to_string());
                    return;
                }
            }
        }
        if !stream || since > 0 {
            match self.addition_read_events(r, since, limit) {
                Ok(v) => events = v,
                Err(e) => {
                    addition_failure(w, e.to_string());
                    return;
                }
            }
        }
        if !stream {
            write_json(w, 200, json!({"events": events}));
            return;
        }
        w.header_mut().insert(
            hyper::header::CONTENT_TYPE,
            hyper::header::HeaderValue::from_static("text/event-stream"),
        );
        w.header_mut().insert(
            hyper::header::CACHE_CONTROL,
            hyper::header::HeaderValue::from_static("no-cache"),
        );
        w.header_mut().insert(
            hyper::header::HeaderName::from_static("x-accel-buffering"),
            hyper::header::HeaderValue::from_static("no"),
        );
        // The build this hub serves: a page opened on an older one reloads
        // itself when it reconnects and sees a different value.
        if let Ok(v) = hyper::header::HeaderValue::from_str(&hive_cli::version()) {
            w.header_mut()
                .insert(hyper::header::HeaderName::from_static("x-hive-version"), v);
        }
        if w.write(b": connected\n\n").is_err() || w.flush().is_err() {
            return;
        }
        for event in events {
            if !send_sse(w, &event) {
                return;
            }
            if event.id > head {
                head = event.id;
            }
        }
        let tail = hive_bus::tail(
            r.ctx.clone(),
            store.clone(),
            head,
            self.addition_event_filter(r),
            Duration::from_secs(1),
        );
        loop {
            if r.ctx.is_cancelled() {
                return;
            }
            match tail.recv_timeout(Duration::from_secs(15)) {
                Ok(event) => {
                    let event = for_listener(
                        addition_bus_event(hive_bus::redactor(Some(store))(event)),
                        r.via_front,
                    );
                    if !send_sse(w, &event) {
                        return;
                    }
                }
                Err(err) => {
                    if err.is_timeout() {
                        if w.write(b": heartbeat\n\n").is_err() || w.flush().is_err() {
                            return;
                        }
                    } else {
                        return;
                    }
                }
            }
        }
    }
}

pub(crate) fn addition_available(
    h: &Handler,
    w: &mut ResponseWriter,
    r: &Request,
    tables: Vec<String>,
) -> bool {
    h.addition_available(w, r, tables)
}

pub(crate) fn addition_not_found(w: &mut ResponseWriter) {
    write_error(
        w,
        404,
        "Unknown API route".to_string(),
        "That owner-console route does not exist.".to_string(),
        "Use an /api/v1 route.".to_string(),
    );
}

pub(crate) fn addition_method(w: &mut ResponseWriter, r: &Request, methods: Vec<String>) -> bool {
    if methods.iter().any(|m| m == &r.method) {
        return true;
    }
    if let Ok(v) = hyper::header::HeaderValue::from_str(&methods.join(", ")) {
        w.header_mut().insert(hyper::header::ALLOW, v);
    }
    write_error(
        w,
        405,
        "Method not allowed".to_string(),
        format!("This route does not support {}.", r.method),
        format!("Use {}.", methods.join(" or ")),
    );
    false
}

pub(crate) trait AdditionFailureArg {
    fn failure_text(self) -> String;
}

impl AdditionFailureArg for String {
    fn failure_text(self) -> String {
        self
    }
}

impl AdditionFailureArg for &str {
    fn failure_text(self) -> String {
        self.to_string()
    }
}

impl AdditionFailureArg for anyhow::Error {
    fn failure_text(self) -> String {
        self.to_string()
    }
}

impl AdditionFailureArg for rusqlite::Error {
    fn failure_text(self) -> String {
        self.to_string()
    }
}

impl AdditionFailureArg for hive_cli::Error {
    fn failure_text(self) -> String {
        self.what
    }
}

pub(crate) fn addition_failure<E: AdditionFailureArg>(w: &mut ResponseWriter, err: E) {
    let err = err.failure_text();
    let mut code = 409;
    let mut what = err;
    let mut why = "The store could not complete this request.".to_string();
    let mut fix = "Refresh the page and check the request.".to_string();
    // An error that says why itself keeps its own words below.
    let mut said_why = false;
    if let Some((head, rest)) = what.split_once("\n  why: ") {
        said_why = true;
        let parsed_why;
        if let Some((w, f)) = rest.split_once("\n  fix: ") {
            parsed_why = w.to_string();
            fix = f.to_string();
        } else {
            parsed_why = rest.to_string();
        }
        what = head.to_string();
        why = parsed_why;
        code = 400;
    }
    if what == "no such record" {
        code = 404;
        what = "no such record".to_string();
        why = "No record matches the requested ID and project.".to_string();
        fix = "Select an existing record from the records list.".to_string();
    } else if what == "not found" || what == "query returned no rows" {
        code = 404;
        what = "not found".to_string();
        why = "The requested item does not exist in this project.".to_string();
        fix = "Select an existing item from its list.".to_string();
    } else if what.starts_with("Invalid ") {
        code = 400;
        if !said_why {
            why = "The request contains an invalid value.".to_string();
            fix = "Correct the value and submit again.".to_string();
        }
    } else if what.contains("Not a directory") || what.contains("Not a git checkout") {
        code = 400;
    } else if what.starts_with("No task ")
        || what.starts_with("No suggestion ")
        || what.starts_with("No message ")
        || what.starts_with("No compute request ")
        || what.starts_with("No project ")
        || what.starts_with("No executor ")
        || what.starts_with("No MCP server ")
        || what.starts_with("No tracker ")
        || what.starts_with("No skill ")
    {
        code = 404;
    }
    write_error(w, code, what, why, fix);
}

pub(crate) fn addition_string<P, K>(
    w: &mut ResponseWriter,
    payload: P,
    key: K,
    required: bool,
) -> (String, bool)
where
    P: Borrow<JsonMap>,
    K: AsRef<str>,
{
    let payload = payload.borrow();
    let key = key.as_ref();
    let Some(value) = payload.get(key) else {
        return if required {
            invalid_string(w, key, required)
        } else {
            (String::new(), true)
        };
    };
    let Some(text) = value.as_str() else {
        return invalid_string(w, key, required);
    };
    if (required && text.trim().is_empty()) || text.contains('\0') {
        return invalid_string(w, key, required);
    }
    (text.to_string(), true)
}

fn invalid_string(w: &mut ResponseWriter, key: &str, required: bool) -> (String, bool) {
    let kind = if required {
        "non-empty string"
    } else {
        "string"
    };
    write_error(
        w,
        400,
        format!("Invalid {key}"),
        format!("{key} must be a {kind}."),
        format!("Send a JSON object with a valid {key}."),
    );
    (String::new(), false)
}

pub(crate) fn addition_priority<P: Borrow<JsonMap>>(
    w: &mut ResponseWriter,
    payload: P,
) -> (i64, bool) {
    let payload = payload.borrow();
    let Some(value) = payload.get("priority") else {
        return (0, true);
    };
    let n = if let Some(n) = value.as_i64() {
        n
    } else if let Some(n) = value.as_f64() {
        if n.trunc() != n || n > i32::MAX as f64 || n < i32::MIN as f64 {
            i64::MAX
        } else {
            n as i64
        }
    } else {
        i64::MAX
    };
    if n > i32::MAX as i64 || n < i32::MIN as i64 {
        write_error(
            w,
            400,
            "Invalid priority".to_string(),
            "priority must be a signed 32-bit JSON integer.".to_string(),
            "Send a whole number for priority.".to_string(),
        );
        return (0, false);
    }
    (n, true)
}

pub(crate) fn addition_row_string<R, K>(row: R, key: K) -> String
where
    R: Borrow<JsonMap>,
    K: AsRef<str>,
{
    row.borrow()
        .get(key.as_ref())
        .map(str_value)
        .unwrap_or_default()
}

pub(crate) fn addition_integer(
    w: &mut ResponseWriter,
    value: &str,
    name: &str,
    fallback: i64,
    maximum: i64,
) -> (i64, bool) {
    if value.is_empty() {
        return (fallback, true);
    }
    let Ok(n) = value.parse::<i64>() else {
        return invalid_integer(w, name);
    };
    if n < 0 || (maximum > 0 && n > maximum) {
        return invalid_integer(w, name);
    }
    (n, true)
}

fn invalid_integer(w: &mut ResponseWriter, name: &str) -> (i64, bool) {
    write_error(
        w,
        400,
        format!("Invalid {name}"),
        format!("{name} must be a non-negative integer within the supported range."),
        format!("Use a valid {name} query parameter."),
    );
    (0, false)
}

pub(crate) fn addition_record(rec: hive_store::Record) -> JsonMap {
    let mut out = JsonMap::new();
    out.insert("id".into(), json!(rec.id));
    out.insert("project".into(), json!(rec.project));
    out.insert("kind".into(), json!(rec.kind));
    out.insert("number".into(), json!(rec.number));
    out.insert("slug".into(), json!(rec.slug));
    out.insert("title".into(), json!(rec.title));
    out.insert("status".into(), json!(rec.status));
    out.insert("tier".into(), json!(rec.tier));
    out.insert("areas".into(), json!(rec.areas));
    out.insert("tags".into(), json!(rec.tags));
    out.insert("delivery".into(), json!(rec.delivery));
    out.insert("delivered".into(), json!(rec.delivered));
    out.insert("date".into(), json!(rec.date));
    out.insert("path".into(), json!(rec.path));
    out.insert("updated_at".into(), json!(rec.updated_at));
    out.insert("current_rev".into(), json!(rec.current_rev));
    out
}

pub(crate) fn addition_protected(amendment: &JsonMap, constitution: &str) -> bool {
    if let Some(protected) = amendment.get("protected").and_then(Value::as_bool) {
        return protected;
    }
    let status = addition_row_string(amendment, "status");
    if status.to_lowercase().contains("protected") {
        return true;
    }
    let mut protected = "Hard stops, Kill switch, Amendments, frontmatter".to_string();
    for line in constitution.split('\n') {
        let cells = line
            .trim_matches([' ', '\t', '|'])
            .split('|')
            .collect::<Vec<_>>();
        if cells.len() > 1
            && cells[0]
                .trim()
                .trim_matches(['*', '`', ' '])
                .eq_ignore_ascii_case("Not amendable by vote")
        {
            protected = cells[1].to_string();
            break;
        }
    }
    let sections = addition_row_string(amendment, "section");
    for section in sections.split('|') {
        for name in protected.split(',') {
            let name = name.trim_matches([' ', '`', '\t']);
            if !name.is_empty()
                && section
                    .trim_matches([' ', '`', '\t'])
                    .eq_ignore_ascii_case(name)
            {
                return true;
            }
        }
    }
    false
}

pub(crate) fn addition_bus_event(event: hive_bus::Event) -> AdditionEvent {
    let detail = serde_json::from_str(&event.detail)
        .map(go_any_numbers)
        .unwrap_or_else(|_| Value::String(event.detail));
    private_setting_event(AdditionEvent {
        id: event.id,
        at: event.at,
        actor: event.actor,
        action: event.action,
        subject: event.subject,
        detail,
    })
}

/// The event as its listener may read it. Through the team front a
/// `computer.action` keeps what was done and where, and not the text that
/// was typed on the owner's Mac.
fn for_listener(mut event: AdditionEvent, via_front: bool) -> AdditionEvent {
    if via_front
        && event.action == "computer.action"
        && let Value::Object(detail) = &mut event.detail
    {
        detail.remove("text");
    }
    event
}

fn go_any_numbers(value: Value) -> Value {
    match value {
        Value::Number(n) => n
            .as_f64()
            .and_then(serde_json::Number::from_f64)
            .map(Value::Number)
            .unwrap_or(Value::Number(n)),
        Value::Array(items) => Value::Array(items.into_iter().map(go_any_numbers).collect()),
        Value::Object(map) => Value::Object(
            map.into_iter()
                .map(|(key, value)| (key, go_any_numbers(value)))
                .collect(),
        ),
        other => other,
    }
}

fn private_setting_event(event: AdditionEvent) -> AdditionEvent {
    let value = hive_store::gojson::to_vec(&event)
        .ok()
        .and_then(|data| serde_json::from_slice(&data).ok())
        .expect("addition event to value");
    let value = crate::privacy::private_setting_event(value);
    let mut event: AdditionEvent =
        serde_json::from_value(value).expect("addition event from value");
    event.detail = go_any_numbers(event.detail);
    event
}

fn send_sse(w: &mut ResponseWriter, event: &AdditionEvent) -> bool {
    let data = match hive_store::gojson::to_string(event) {
        Ok(v) => v,
        Err(_) => return false,
    };
    let action = event.action.replace(['\r', '\n'], "");
    let text = format!("id: {}\nevent: {}\ndata: {}\n\n", event.id, action, data);
    w.write(text.as_bytes()).is_ok() && w.flush().is_ok()
}

fn sql_json(v: SqlValue) -> Value {
    match v {
        SqlValue::Null => Value::Null,
        SqlValue::Integer(n) => json!(n),
        SqlValue::Real(n) => json!(n),
        SqlValue::Text(s) => Value::String(s),
        SqlValue::Blob(b) => Value::String(String::from_utf8_lossy(&b).to_string()),
    }
}

pub(crate) fn value_from<T: Serialize>(v: &T) -> Value {
    let text = hive_store::gojson::to_string(v).expect("serialize value");
    serde_json::from_str(&text).expect("serialized JSON")
}

#[cfg(test)]
mod tests {
    /// Through the team front a `computer.action` says what was done and
    /// where, and not the text that was typed on the owner's Mac. Every
    /// other event, and the owner's own console, read as before.
    #[test]
    fn the_front_does_not_read_what_was_typed_on_the_owners_mac() {
        let typed = || AdditionEvent {
            id: 1,
            at: "2026-11-30T20:00:00Z".into(),
            actor: "chat-1".into(),
            action: "computer.action".into(),
            subject: "com.apple.Notes".into(),
            detail: serde_json::json!({
                "action": "type", "app": "com.apple.Notes", "outcome": "ok",
                "text": "my secret", "text_len": 9
            }),
        };
        let remote = for_listener(typed(), true);
        assert_eq!(remote.detail.get("text"), None);
        assert_eq!(remote.detail["text_len"], 9);
        assert_eq!(remote.detail["app"], "com.apple.Notes");
        assert_eq!(for_listener(typed(), false).detail["text"], "my secret");
        let other = AdditionEvent {
            action: "message.sent".into(),
            ..typed()
        };
        assert_eq!(for_listener(other, true).detail["text"], "my secret");
    }

    use super::*;
    use crate::test_helpers_http as http;
    use serde_json::{Value, json};
    use std::io::{BufRead, BufReader};
    use std::sync::{Arc, Barrier};
    use std::thread;

    fn arr<'a>(m: &'a serde_json::Map<String, Value>, key: &str) -> &'a Vec<Value> {
        m[key].as_array().expect("array")
    }

    #[test]
    fn additions_store_with_runner_environment() {
        let _serial = crate::test_helpers::serial();
        let _job = hive_testutil::setenv("HIVE_JOB", "parent");
        let _agent = hive_testutil::setenv("HIVE_AGENT", "parent");
        let _session = hive_testutil::setenv("HIVE_SESSION", "parent");
        let _project = hive_testutil::setenv("HIVE_PROJECT", "parent");
        {
            let fixture = http::additions_store(false);
            assert_eq!(std::env::var("HIVE_JOB").unwrap_or_default(), "");
            assert_eq!(std::env::var("HIVE_AGENT").unwrap_or_default(), "");
            assert_eq!(std::env::var("HIVE_SESSION").unwrap_or_default(), "");
            assert_eq!(std::env::var("HIVE_PROJECT").unwrap_or_default(), "");
            drop(fixture);
        }
    }

    #[test]
    fn resources_get_returns_only_free_space_and_warnings() {
        let _serial = crate::test_helpers::serial();
        let s = http::additions_store(false);
        let path = "/api/v1/resources";
        let (status, result) = http::additions_request(http::handler(&s), "GET", path, "");
        assert_eq!(status, 200);
        assert_eq!(result.len(), 4);
        for key in ["storage_free_mb", "memory_free_mb"] {
            assert!(result[key].is_null() || result[key].is_u64());
        }
        for key in ["storage_low", "memory_low"] {
            assert!(result[key].is_boolean());
        }
        let (status, _) = http::additions_request(http::handler(&s), "POST", path, "{}");
        assert_eq!(status, 405);
    }

    #[test]
    fn additions_records() {
        let _serial = crate::test_helpers::serial();
        let s = http::additions_store(false);
        let (status, result) =
            http::additions_request(http::handler(&s), "GET", "/api/v1/records", "");
        assert_eq!(status, 200);
        assert_eq!(arr(&result, "records").len(), 0);
        let mut rec = http::additions_record(&s, "ADR-001", "one", "adr", "first", "First body");
        http::additions_record(&s, "MEM-other", "two", "memory", "other", "Other body");
        rec.status = "Accepted".to_string();
        s.put_record(
            rec.clone(),
            std::collections::BTreeMap::from([("status".to_string(), json!("Accepted"))]),
            "Second body",
            "human",
            "revised",
        )
        .unwrap();
        let (status, result) = http::additions_request(
            http::handler(&s),
            "GET",
            "/api/v1/records?project=one&kind=adr&status=accepted&area=hub",
            "",
        );
        let rows = arr(&result, "records");
        assert_eq!(status, 200);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["id"], rec.id);
        assert_eq!(rows[0].as_object().unwrap().len(), 16);
        assert!(rows[0].get("body").is_none());
        let (status, result) = http::additions_request(
            http::handler(&s),
            "GET",
            "/api/v1/records/ADR-001?rev=1",
            "",
        );
        assert_eq!(status, 200);
        assert_eq!(result["body"], "First body");
        assert_eq!(arr(&result, "revisions").len(), 2);
        let (status, result) =
            http::additions_request(http::handler(&s), "GET", "/api/v1/records/ADR-001", "");
        assert_eq!(status, 200);
        assert_eq!(result["body"], "Second body");
        for path in [
            "/api/v1/records/unknown",
            "/api/v1/records/ADR-001?rev=9",
            "/api/v1/records/ADR-001?project=two",
        ] {
            let (status, _) = http::additions_request(http::handler(&s), "GET", path, "");
            assert_eq!(status, 404, "{path}");
        }
        for rev in ["-1", "x", "1.5"] {
            let (status, result) = http::additions_request(
                http::handler(&s),
                "GET",
                &format!("/api/v1/records/ADR-001?rev={rev}"),
                "",
            );
            assert_eq!(status, 400);
            assert!(result.get("why").is_some());
            assert!(result.get("fix").is_some());
        }
    }

    #[test]
    fn additions_constitution() {
        let _serial = crate::test_helpers::serial();
        let s = http::additions_store(false);
        http::additions_project(&s, "one");
        let (status, result) = http::additions_request(
            http::handler(&s),
            "GET",
            "/api/v1/constitution?project=one",
            "",
        );
        assert_eq!(status, 200);
        assert!(result["record"].is_null());
        assert_eq!(result["body"], "");
        assert_eq!(arr(&result, "amendments").len(), 0);
        http::additions_record(
            &s,
            "EVO-constitution",
            "one",
            "evolution",
            "constitution",
            "## Purpose\nImprove carefully.",
        );
        let (status, result) = http::additions_request(
            http::handler(&s),
            "GET",
            "/api/v1/constitution?project=one",
            "",
        );
        assert_eq!(status, 200);
        assert_eq!(result["body"], "## Purpose\nImprove carefully.");
        let (status, _) = http::additions_request(
            http::handler(&s),
            "GET",
            "/api/v1/constitution?project=two",
            "",
        );
        assert_eq!(status, 404);
    }

    #[test]
    fn additions_specific_missing_resource_errors() {
        let _serial = crate::test_helpers::serial();
        let s = http::additions_store(false);
        for (path, message) in [
            ("/api/v1/records/missing", "no such record"),
            ("/api/v1/tasks/TASK-999", "No task \"TASK-999\""),
            ("/api/v1/constitution?project=missing", "no such project"),
        ] {
            let (status, result) = http::additions_request(http::handler(&s), "GET", path, "");
            assert_eq!(status, 404, "{path}");
            assert_eq!(result["error"], message);
            assert_ne!(result["why"], "");
            assert_ne!(result["fix"], "");
        }
    }

    #[test]
    fn additions_task_activity_route() {
        let _serial = crate::test_helpers::serial();
        let s = http::additions_store(false);
        http::additions_project(&s, "proj");
        let task = hive_tasks::new(&s, "proj", "Ship it", "the brief", 0, "human").unwrap();
        hive_tasks::send_message(&s, "proj", &task.id, "human", "go ahead").unwrap();
        let call =
            |method: &str, path: &str| http::additions_request(http::handler(&s), method, path, "");
        let (status, v) = call("GET", &format!("/api/v1/tasks/{}/activity", task.id));
        assert_eq!(status, 200, "{v:?}");
        assert_eq!(v["task_id"], task.id);
        assert_eq!(v["total"], 2);
        assert_eq!(v["has_more"], false);
        assert_eq!(v["running"], false);
        assert_eq!(v["items"][0]["what"], "created");
        assert_eq!(v["items"][0]["title"], "Ship it");
        assert_eq!(v["items"][1]["kind"], "message");
        assert_eq!(v["items"][1]["text"], "go ahead");
        assert!(v["runs"].as_array().unwrap().is_empty());
        let (status, v) = call(
            "GET",
            &format!("/api/v1/tasks/{}/activity?limit=1", task.id),
        );
        assert_eq!(status, 200, "{v:?}");
        assert_eq!(v["has_more"], true);
        assert_eq!(v["items"].as_array().unwrap().len(), 1);
        assert_eq!(v["items"][0]["kind"], "message");
        let (status, v) = call(
            "GET",
            &format!("/api/v1/tasks/{}/activity?limit=x", task.id),
        );
        assert_eq!(status, 400, "{v:?}");
        let (status, _) = call("GET", "/api/v1/tasks/TASK-999/activity");
        assert_eq!(status, 404);
        let (status, _) = call("POST", &format!("/api/v1/tasks/{}/activity", task.id));
        assert_eq!(status, 405);
        let (status, _) = call(
            "GET",
            &format!("/api/v1/tasks/{}/activity?project=other", task.id),
        );
        assert_eq!(status, 404);
    }

    #[test]
    fn additions_protected_sections() {
        let _serial = crate::test_helpers::serial();
        for (section, status, body, want) in [
            ("Hard stops", "needs votes", "", true),
            ("Purpose|Kill switch", "closed: accepted", "", true),
            ("Purpose", "passed: ready", "", false),
            (
                "Purpose",
                "needs votes",
                "| Not amendable by vote | `Purpose`, Limits |",
                true,
            ),
            ("", "protected section \"Limits\"", "", true),
        ] {
            let got = addition_protected(
                &JsonMap::from([
                    ("section".to_string(), json!(section)),
                    ("status".to_string(), json!(status)),
                ]),
                body,
            );
            assert_eq!(got, want, "{section} {status}");
        }
    }

    #[test]
    fn additions_unavailable_and_methods() {
        let _serial = crate::test_helpers::serial();
        for path in [
            "tasks",
            "messages",
            "compute",
            "records",
            "constitution",
            "events",
            "events/stream",
        ] {
            let (status, result) = http::additions_request(
                crate::new_handler(None, None),
                "GET",
                &format!("/api/v1/{path}"),
                "",
            );
            assert_eq!(status, 503, "{path}");
            assert!(result.get("error").is_some());
            assert!(result.get("why").is_some());
            assert!(result.get("fix").is_some());
        }
        let s = http::additions_store(true);
        let (status, result) =
            http::additions_request(http::handler(&s), "GET", "/api/v1/tasks", "");
        assert_eq!(status, 503);
        assert_eq!(result["error"], "tasks are not available yet");
        let (status, _) =
            http::additions_request(http::handler(&s), "POST", "/api/v1/events", "{}");
        assert_eq!(status, 405);
    }

    #[test]
    fn additions_events_polling() {
        let _serial = crate::test_helpers::serial();
        let s = http::additions_store(false);
        s.event(
            "human",
            "message.sent",
            "one-msg",
            json!({"project":"one","body":"hello"}),
        )
        .unwrap();
        s.event("human", "message.sent", "two-msg", json!({"project":"two"}))
            .unwrap();
        let (status, result) = http::additions_request(
            http::handler(&s),
            "GET",
            "/api/v1/events?project=one&limit=1",
            "",
        );
        assert_eq!(status, 200);
        let events = arr(&result, "events");
        assert_eq!(events.len(), 1);
        assert_eq!(events[0]["subject"], "one-msg");
        assert_eq!(events[0]["detail"]["body"], "hello");
        for subject in ["one-3", "one-4", "one-5"] {
            s.event("human", "message.sent", subject, json!({"project":"one"}))
                .unwrap();
        }
        let (status, result) = http::additions_request(
            http::handler(&s),
            "GET",
            "/api/v1/events?project=one&limit=2",
            "",
        );
        assert_eq!(status, 200);
        assert_eq!(
            http::event_subjects(arr(&result, "events")).join(","),
            "one-4,one-5"
        );
        for query in ["since=-1", "since=no", "limit=0", "limit=1001", "limit=2.5"] {
            let (status, _) = http::additions_request(
                http::handler(&s),
                "GET",
                &format!("/api/v1/events?{query}"),
                "",
            );
            assert_eq!(status, 400, "{query}");
        }
    }

    #[test]
    fn additions_events_stream_starts_at_the_head_without_a_cursor() {
        let _serial = crate::test_helpers::serial();
        let s = http::additions_store(false);
        let h = Arc::new(http::handler(&s));
        let server =
            crate::test_helpers::TestServer::start(Arc::new(move |w, r| h.serve_http(w, r)));
        for i in 0..5 {
            s.event(
                "human",
                "message.sent",
                &format!("history-{i}"),
                json!({"project":"one"}),
            )
            .unwrap();
        }
        let response = crate::test_helpers::client()
            .get(format!("{}/api/v1/events/stream?project=one", server.url))
            .send()
            .unwrap();
        assert_eq!(response.status(), 200);
        s.event(
            "human",
            "message.sent",
            "after-connection",
            json!({"project":"one"}),
        )
        .unwrap();
        let mut reader = BufReader::new(response);
        let mut line = String::new();
        loop {
            line.clear();
            reader.read_line(&mut line).unwrap();
            if line.starts_with("data: ") {
                assert!(line.contains("\"subject\":\"after-connection\""), "{line}");
                break;
            }
        }
    }

    #[test]
    fn additions_events_stream_resume_replays_the_newest_window() {
        let _serial = crate::test_helpers::serial();
        let s = http::additions_store(false);
        let cursor: i64 = s
            .conn()
            .unwrap()
            .query_row("SELECT COALESCE(MAX(seq),0) FROM events", [], |r| r.get(0))
            .unwrap();
        for subject in ["missed-1", "missed-2", "missed-3", "missed-4"] {
            s.event("human", "message.sent", subject, json!({"project":"one"}))
                .unwrap();
        }
        let (status, result) = http::additions_request(
            http::handler(&s),
            "GET",
            &format!("/api/v1/events?project=one&since={cursor}&limit=2"),
            "",
        );
        assert_eq!(status, 200);
        assert_eq!(
            http::event_subjects(arr(&result, "events")).join(","),
            "missed-3,missed-4"
        );
    }

    #[test]
    fn additions_events_stream_after_connection() {
        let _serial = crate::test_helpers::serial();
        let s = http::additions_store(false);
        let h = std::sync::Arc::new(http::handler(&s));
        let server = crate::test_helpers::TestServer::start(std::sync::Arc::new(move |w, r| {
            h.serve_http(w, r)
        }));
        s.event(
            "human",
            "message.sent",
            "before-connection",
            json!({"project":"one"}),
        )
        .unwrap();
        let last: i64 = s
            .conn()
            .unwrap()
            .query_row("SELECT COALESCE(MAX(seq),0) FROM events", [], |r| r.get(0))
            .unwrap();
        let response = crate::test_helpers::client()
            .get(format!(
                "{}/api/v1/events/stream?project=one&kind=message.sent&subject=included",
                server.url
            ))
            .header("Last-Event-ID", last.to_string())
            .send()
            .unwrap();
        assert_eq!(response.status().as_u16(), 200);
        assert_eq!(
            response.headers().get("Content-Type").unwrap(),
            "text/event-stream"
        );
        s.event(
            "human",
            "message.sent",
            "excluded",
            json!({"project":"two"}),
        )
        .unwrap();
        s.event(
            "human",
            "task.amended",
            "included",
            json!({"project":"one"}),
        )
        .unwrap();
        s.event(
            "human",
            "message.sent",
            "other-subject",
            json!({"project":"one"}),
        )
        .unwrap();
        s.event(
            "human",
            "message.sent",
            "included",
            json!({"project":"one"}),
        )
        .unwrap();
        let mut reader = std::io::BufReader::new(response);
        let mut frame = String::new();
        loop {
            let mut line = String::new();
            std::io::BufRead::read_line(&mut reader, &mut line).unwrap();
            frame.push_str(&line);
            if line == "\n" {
                let text = frame.clone();
                if text.contains("data: ") {
                    assert!(text.contains("event: message.sent\n"));
                    assert!(text.contains("\"subject\":\"included\""));
                    assert!(!text.contains("excluded"));
                    assert!(text.contains("id: "));
                    break;
                }
                frame.clear();
            }
        }
    }

    #[test]
    fn additions_stream_heartbeat() {
        let _serial = crate::test_helpers::serial();
        let s = http::additions_store(false);
        let h = std::sync::Arc::new(http::handler(&s));
        let server = crate::test_helpers::TestServer::start(std::sync::Arc::new(move |w, r| {
            h.serve_http(w, r)
        }));
        let cursor: i64 = s
            .conn()
            .unwrap()
            .query_row("SELECT COALESCE(MAX(seq),0) FROM events", [], |r| r.get(0))
            .unwrap();
        let response = crate::test_helpers::client()
            .get(format!(
                "{}/api/v1/events/stream?since={}",
                server.url, cursor
            ))
            .header("Last-Event-ID", "0")
            .timeout(std::time::Duration::from_secs(18))
            .send()
            .unwrap();
        let mut reader = std::io::BufReader::new(response);
        loop {
            let mut line = String::new();
            std::io::BufRead::read_line(&mut reader, &mut line).unwrap();
            if line == ": heartbeat\n" {
                break;
            }
            assert!(
                !line.starts_with("data:"),
                "stream replayed an event preceding its query cursor: {line}"
            );
        }
    }

    #[test]
    fn additions_tasks_and_messages() {
        let _serial = crate::test_helpers::serial();
        let s = http::additions_store(false);
        http::additions_project(&s, "one");
        http::additions_project(&s, "two");
        let (status, result) =
            http::additions_request(http::handler(&s), "GET", "/api/v1/tasks", "");
        assert_eq!(status, 200);
        assert_eq!(arr(&result, "tasks").len(), 0);
        let (status, result) = http::additions_request(
            http::handler(&s),
            "POST",
            "/api/v1/tasks",
            r#"{"project":"one","title":"Owner task","brief":"Build the thing","priority":3}"#,
        );
        assert!(status == 200 || status == 201);
        let task = &result["task"];
        let id = task["id"].as_str().unwrap().to_string();
        assert_eq!(task["created_by"], "human");
        assert_eq!(task["brief"], "Build the thing");
        assert_eq!(task["current_rev"], 1);
        assert_eq!(task["priority"], 3);
        assert_eq!(task["jobs_total"], 0);
        assert_eq!(task["working"].as_array().unwrap().len(), 0);
        let (status, result) = http::additions_request(
            http::handler(&s),
            "POST",
            &format!("/api/v1/tasks/{id}/amend"),
            r#"{"brief":"Build the amended thing","note":"Owner clarification"}"#,
        );
        assert_eq!(status, 200);
        assert_eq!(result["task"]["title"], "Owner task");
        assert_eq!(result["task"]["current_rev"], 2);
        let (status, result) = http::additions_request(
            http::handler(&s),
            "POST",
            "/api/v1/messages",
            &format!(r#"{{"project":"one","task_id":"{id}","body":"How is it going?"}}"#),
        );
        assert!(status == 200 || status == 201);
        assert_eq!(result["message"]["author"], "human");
        assert_eq!(result["message"]["body"], "How is it going?");
        // The task's jobs: its plain source, its labelled sources, not a
        // longer task id that shares the prefix.
        for (job, source) in [
            ("job-plain", format!("task:{id}")),
            ("job-ui", format!("task:{id}:hub-ui")),
            ("job-near", format!("task:{id}0")),
        ] {
            s.store
                .conn()
                .unwrap()
                .execute(
                    "INSERT INTO jobs (id, project, kind, title, source, status, created_at) VALUES (?, 'one', 'task', 'T', ?, 'queued', '2026-01-01T00:00:00Z')",
                    rusqlite::params![job, source],
                )
                .unwrap();
        }
        // The evidence a job's worker left: counted per job for the task view.
        let evidence = hive_harness::artifacts::job_artifacts_dir(&s.store.home, "job-plain");
        std::fs::create_dir_all(&evidence).unwrap();
        std::fs::write(evidence.join("shot.png"), b"png").unwrap();
        std::fs::write(evidence.join("report.html"), "<h1>hi</h1>").unwrap();
        std::fs::write(evidence.join(".hidden"), "x").unwrap();
        let (status, result) =
            http::additions_request(http::handler(&s), "GET", &format!("/api/v1/tasks/{id}"), "");
        assert_eq!(status, 200);
        assert_eq!(arr(&result, "revisions").len(), 2);
        assert_eq!(arr(&result, "messages").len(), 1);
        let jobs = arr(&result, "jobs")
            .iter()
            .map(|j| j["id"].as_str().unwrap_or_default().to_string())
            .collect::<Vec<_>>();
        assert_eq!(jobs, vec!["job-plain", "job-ui"], "{result:?}");
        assert_eq!(arr(&result, "jobs")[0]["artifacts"], 2, "{result:?}");
        assert_eq!(arr(&result, "jobs")[1]["artifacts"], 0, "{result:?}");
        // A queued job the daemon named as waiting (job.owner-wait): the
        // task carries the wait and its reasons for the wait line.
        assert!(result["task"].get("waiting").is_none(), "{result:?}");
        s.store
            .conn()
            .unwrap()
            .execute(
                "INSERT INTO events (at, actor, action, subject, detail) VALUES ('2026-01-01T00:11:00Z', 'daemon', 'job.owner-wait', 'job-plain', '{\"since\":\"2026-01-01T00:00:00Z\",\"waited_s\":660,\"reasons\":[\"lanes full\",\"load 27 > 24\"]}')",
                [],
            )
            .unwrap();
        let (_, waited) =
            http::additions_request(http::handler(&s), "GET", &format!("/api/v1/tasks/{id}"), "");
        assert_eq!(waited["task"]["waiting"]["job"], "job-plain", "{waited:?}");
        assert_eq!(waited["task"]["waiting"]["since"], "2026-01-01T00:00:00Z");
        assert_eq!(
            waited["task"]["waiting"]["reasons"],
            json!(["lanes full", "load 27 > 24"])
        );
        // Where the lead is, for the status line under the owner's message:
        // idle until its answer job is queued, then in line.
        assert_eq!(result["lead_work"]["state"], "idle", "{result:?}");
        s.store
            .conn()
            .unwrap()
            .execute(
                "INSERT INTO jobs (id, project, kind, title, source, status, created_at) VALUES ('job-lead', 'one', 'lead', 'Lead: answer 1 message(s)', 'lead:one:20260101T000100Z', 'queued', '2026-01-01T00:01:00Z')",
                [],
            )
            .unwrap();
        let (status, result) =
            http::additions_request(http::handler(&s), "GET", &format!("/api/v1/tasks/{id}"), "");
        assert_eq!(status, 200);
        assert_eq!(result["lead_work"]["state"], "queued", "{result:?}");
        assert_eq!(result["lead_work"]["job"], "job-lead");
        let (status, result) =
            http::additions_request(http::handler(&s), "GET", "/api/v1/messages?project=one", "");
        assert_eq!(status, 200);
        assert_eq!(result["lead_work"]["state"], "queued", "{result:?}");
        let (status, result) =
            http::additions_request(http::handler(&s), "GET", "/api/v1/messages", "");
        assert_eq!(status, 200);
        assert!(
            result["lead_work"].is_null(),
            "no project, no lead: {result:?}"
        );
        let (status, result) = http::additions_request(
            http::handler(&s),
            "POST",
            &format!("/api/v1/tasks/{id}/cancel"),
            r#"{"reason":"Priorities changed"}"#,
        );
        assert_eq!(status, 200);
        assert_eq!(result["task"]["status"], "cancelled");
    }

    // The owner pastes a long brief (a spec, a log) into the task dialog:
    // it goes through whole. Only a body past the hub's cap is refused,
    // and the refusal says how big the body was and how much fits.
    #[test]
    fn a_long_pasted_brief_makes_a_task_and_the_cap_names_its_size() {
        let _serial = crate::test_helpers::serial();
        let s = http::additions_store(false);
        http::additions_project(&s, "one");
        let brief = "- a line of the pasted spec\n".repeat(2400);
        assert!(brief.len() > 60_000);
        let body = serde_json::json!({"project": "one", "title": "Ship the spec", "brief": brief});
        let (status, result) = http::additions_request(
            http::handler(&s),
            "POST",
            "/api/v1/tasks",
            &body.to_string(),
        );
        assert_eq!(status, 201, "{result:?}");
        assert_eq!(result["task"]["brief"], brief);

        let huge = serde_json::json!({"project": "one", "title": "Too much", "brief": "x".repeat(crate::server::JSON_BODY_LIMIT)});
        let (status, result) = http::additions_request(
            http::handler(&s),
            "POST",
            "/api/v1/tasks",
            &huge.to_string(),
        );
        assert_eq!(status, 400, "{result:?}");
        assert_eq!(
            result["error"],
            format!(
                "JSON body must be 1..{} bytes",
                crate::server::JSON_BODY_LIMIT
            )
        );
        assert!(
            result["why"]
                .as_str()
                .unwrap_or_default()
                .ends_with("this write takes up to 1 MB."),
            "{result:?}"
        );
        let (_, result) = http::additions_request(http::handler(&s), "GET", "/api/v1/tasks", "");
        assert_eq!(arr(&result, "tasks").len(), 1);
    }

    #[test]
    fn additions_task_status_and_message_choices() {
        let _serial = crate::test_helpers::serial();
        let s = http::additions_store(false);
        http::additions_project(&s, "one");
        let (status, result) = http::additions_request(
            http::handler(&s),
            "POST",
            "/api/v1/tasks",
            r#"{"project":"one","title":"Owner task","brief":"Build the thing","priority":3}"#,
        );
        assert!(status == 200 || status == 201);
        let id = result["task"]["id"].as_str().unwrap().to_string();
        for st in ["planned", "in_progress", "review"] {
            hive_tasks::set_status(&s.store, &id, st, "one-lead").unwrap();
        }
        // The lead's ask carries choices; the API hands them out as an array.
        hive_tasks::reply_with_choices(
            &s.store,
            &id,
            "one-lead",
            "Two tries failed. How do we go on?",
            &[
                hive_tasks::Choice::reply("Try again another way").recommended(),
                hive_tasks::Choice::with_action("Good enough, close it", "done"),
            ],
        )
        .unwrap();
        let (status, result) =
            http::additions_request(http::handler(&s), "GET", &format!("/api/v1/tasks/{id}"), "");
        assert_eq!(status, 200);
        let messages = arr(&result, "messages");
        assert_eq!(messages.len(), 1);
        assert_eq!(messages[0]["choices"][0]["label"], "Try again another way");
        assert_eq!(messages[0]["choices"][0]["recommended"], true);
        assert_eq!(messages[0]["choices"][1]["action"], "done");
        assert_eq!(messages[0]["job_id"], "", "a plain message names no job");
        // A worker's report on a job carries the job, so the chat nests it.
        hive_tasks::send_report(&s.store, &id, "cinder", "**Done** with the step.", "JOB-ui")
            .unwrap();
        let (status, result) =
            http::additions_request(http::handler(&s), "GET", &format!("/api/v1/tasks/{id}"), "");
        assert_eq!(status, 200);
        let messages = arr(&result, "messages");
        assert_eq!(messages.len(), 2);
        assert_eq!(messages[1]["job_id"], "JOB-ui");
        assert_eq!(messages[1]["author"], "cinder");
        assert_eq!(messages[1]["choices"].as_array().unwrap().len(), 0);
        let (status, result) = http::additions_request(
            http::handler(&s),
            "GET",
            &format!("/api/v1/messages?project=one&task={id}"),
            "",
        );
        assert_eq!(status, 200);
        assert_eq!(
            arr(&result, "messages")[0]["choices"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
        // A plain owner message carries no choices and ends the review.
        let (status, result) = http::additions_request(
            http::handler(&s),
            "POST",
            "/api/v1/messages",
            &format!(r#"{{"project":"one","task_id":"{id}","body":"Try again another way"}}"#),
        );
        assert!(status == 200 || status == 201);
        assert_eq!(result["message"]["choices"].as_array().unwrap().len(), 0);
        assert_eq!(
            hive_tasks::get(&s.store, &id).unwrap().0.status,
            "in_progress"
        );
        // The owner closes it with words: the words reach the chat first.
        for (body, want) in [
            (r#"{"status":"sideways"}"#, 400),
            (r#"{"status":5}"#, 400),
            (r#"{"status":"open"}"#, 400),
        ] {
            let (status, _) = http::additions_request(
                http::handler(&s),
                "POST",
                &format!("/api/v1/tasks/{id}/status"),
                body,
            );
            assert_eq!(status, want, "{body}");
        }
        let (status, result) = http::additions_request(
            http::handler(&s),
            "POST",
            &format!("/api/v1/tasks/{id}/status"),
            r#"{"status":"done","words":"Good enough, close it"}"#,
        );
        assert_eq!(status, 200, "{result:?}");
        assert_eq!(result["task"]["status"], "done");
        let msgs = hive_tasks::messages(&s.store, "one", &id, "", "").unwrap();
        assert_eq!(msgs.last().unwrap().body, "Good enough, close it");
        assert_eq!(msgs.last().unwrap().author, "human");
        let (status, _) = http::additions_request(
            http::handler(&s),
            "POST",
            &format!("/api/v1/tasks/{id}/status"),
            r#"{"status":"in_progress"}"#,
        );
        assert_eq!(status, 409);
    }

    #[test]
    fn outcomes_track_owner_edits_and_stale_writes() {
        let _serial = crate::test_helpers::serial();
        let s = http::additions_store(false);
        http::additions_project(&s, "one");
        let t = hive_tasks::new(
            &s.store,
            "one",
            "Cards",
            "Proof:\n- Send without names",
            0,
            "human",
        )
        .unwrap();
        let call = |method: &str, body: &str| {
            http::additions_request(http::handler(&s), method, "/api/v1/outcomes", body)
        };
        let (status, o) = call("GET", "");
        assert_eq!(status, 200, "{o:?}");
        assert_eq!(o["items"][0]["checks"], json!(["Send without names"]));
        let edit =
            json!({"id":t.id,"action":"edit","revision":1,"checks":["Open the card"]}).to_string();
        assert_eq!(call("POST", &edit).0, 200);
        assert_eq!(call("POST", &edit).0, 409);
        assert_eq!(
            call("GET", "").1["items"][0]["checks"],
            json!(["Open the card"])
        );
        // Finishing takes the list the owner saw; work that still runs is refused.
        let finish =
            |r: i64| json!({"action":"finish","items":[{"id":t.id,"revision":r}]}).to_string();
        assert_eq!(call("POST", &finish(2)).0, 409);
        s.conn()
            .unwrap()
            .execute_batch(
                "UPDATE tasks SET status='review';
                 UPDATE tasks SET origin='session:chat-gone';",
            )
            .unwrap();
        assert_eq!(call("GET", "").1["items"][0]["can_finish"], true);
        assert_eq!(call("POST", &finish(1)).0, 409, "an old revision");
        let (status, body) = call("POST", &finish(2));
        assert_eq!((status, &body["finished"]), (200, &json!(1)), "{body:?}");
        let (_, body) = call("GET", "");
        let item = &body["items"][0];
        assert_eq!(item["state"], "finished");
        assert_eq!(item["can_finish"], false);
    }

    #[test]
    fn task_detail_carries_delivery() {
        let _serial = crate::test_helpers::serial();
        let s = http::additions_store(false);
        http::additions_project(&s, "one");
        let task =
            hive_tasks::new(&s.store, "one", "Impressum page", "add it", 0, "human").unwrap();
        let id = task.id.clone();
        let (status, result) =
            http::additions_request(http::handler(&s), "GET", &format!("/api/v1/tasks/{id}"), "");
        assert_eq!(status, 200, "{result:?}");
        assert_eq!(result["delivery"]["state"], "none");

        s.store
            .conn()
            .unwrap()
            .execute(
                "INSERT INTO jobs (id, project, kind, title, source, status, created_at, created_by, branch) VALUES \
                 ('JOB-imp', 'one', 'task', 'Add the page', ?, 'done', '2026-10-30T14:00:00Z', 'one-lead', '')",
                [format!("task:{id}")],
            )
            .unwrap();
        hive_bus::emit(
            &s.store,
            "daemon",
            "land.landed",
            "hive/worker/JOB-imp",
            r#"{"project": "one", "job": "JOB-imp", "code_delivery": {"after": "59f641d2c3b4"}}"#,
        )
        .unwrap();
        let (status, result) =
            http::additions_request(http::handler(&s), "GET", &format!("/api/v1/tasks/{id}"), "");
        assert_eq!(status, 200);
        assert_eq!(result["delivery"]["state"], "landed");
        assert_eq!(result["delivery"]["sha"], "59f641d2c3b4");
        let (status, _) = http::additions_request(
            http::handler(&s),
            "GET",
            &format!("/api/v1/tasks/{id}/pull-request"),
            "",
        );
        assert_eq!(status, 405);
    }

    #[test]
    fn task_detail_answers_an_unchanged_poll_with_304() {
        let _serial = crate::test_helpers::serial();
        let s = http::additions_store(false);
        http::additions_project(&s, "one");
        let task =
            hive_tasks::new(&s.store, "one", "Impressum page", "add it", 0, "human").unwrap();
        let id = task.id.clone();
        let srv = http::server(http::handler(&s));
        let client = crate::test_helpers::client();
        let url = format!("{}/api/v1/tasks/{id}", srv.url);
        let get = |tag: &str| {
            let mut req = client.get(&url);
            if !tag.is_empty() {
                req = req.header("If-None-Match", tag);
            }
            let resp = req.send().expect("send");
            let status = resp.status().as_u16();
            let etag = resp
                .headers()
                .get("etag")
                .and_then(|v| v.to_str().ok())
                .unwrap_or("")
                .to_string();
            (status, etag, resp.text().expect("body"))
        };

        let (status, tag, body) = get("");
        assert_eq!(status, 200, "{body}");
        assert!(
            tag.starts_with('"') && tag.ends_with('"') && tag.len() > 10,
            "{tag:?}"
        );
        assert!(body.contains("Impressum page"));
        // The same task asked for again with its tag: nothing to download.
        let (status, again, body) = get(&tag);
        assert_eq!(status, 304);
        assert_eq!(again, tag, "a 304 names the tag it confirms");
        assert!(body.is_empty(), "{body:?}");
        // A weak or listed tag is the same tag; an unknown one is not.
        assert_eq!(get(&format!("\"x\", W/{tag}")).0, 304);
        assert_eq!(get("\"something-else\"").0, 200);

        // A line on the task's thread changes the reply and its tag.
        hive_tasks::reply(&s.store, &id, "human", "Use the footer link").unwrap();
        let (status, thread_tag, body) = get(&tag);
        assert_eq!(status, 200);
        assert_ne!(thread_tag, tag);
        assert!(body.contains("Use the footer link"));
        assert_eq!(get(&thread_tag).0, 304);

        // So does a revision, and so does a job taking up the task.
        hive_tasks::amend(&s.store, &id, "Impressum and privacy", "", "", "human").unwrap();
        let (status, rev_tag, body) = get(&thread_tag);
        assert_eq!(status, 200);
        assert!(body.contains("Impressum and privacy"));
        s.store
            .conn()
            .unwrap()
            .execute(
                "INSERT INTO jobs (id, project, kind, title, source, status, created_at, created_by, branch) VALUES \
                 ('JOB-etag', 'one', 'task', 'Add the page', ?, 'queued', '2026-10-30T14:00:00Z', 'one-lead', '')",
                [format!("task:{id}")],
            )
            .unwrap();
        let (status, job_tag, body) = get(&rev_tag);
        assert_eq!(status, 200);
        assert_ne!(job_tag, rev_tag);
        assert!(body.contains("JOB-etag"));
        assert_eq!(get(&job_tag).0, 304);
    }

    #[test]
    fn task_activity_answers_an_unchanged_poll_with_304() {
        let _serial = crate::test_helpers::serial();
        let s = http::additions_store(false);
        http::additions_project(&s, "one");
        let task =
            hive_tasks::new(&s.store, "one", "Impressum page", "add it", 0, "human").unwrap();
        let id = task.id.clone();
        let srv = http::server(http::handler(&s));
        let client = crate::test_helpers::client();
        let url = format!("{}/api/v1/tasks/{id}/activity", srv.url);
        let get = |tag: &str| {
            let mut req = client.get(&url);
            if !tag.is_empty() {
                req = req.header("If-None-Match", tag);
            }
            let resp = req.send().expect("send");
            let status = resp.status().as_u16();
            let etag = resp
                .headers()
                .get("etag")
                .and_then(|v| v.to_str().ok())
                .unwrap_or("")
                .to_string();
            (status, etag, resp.text().expect("body"))
        };

        let (status, tag, body) = get("");
        assert_eq!(status, 200, "{body}");
        assert!(tag.starts_with('"') && tag.len() > 10, "{tag:?}");
        // Nothing happened to the task: the poll downloads nothing.
        let (status, again, body) = get(&tag);
        assert_eq!(status, 304);
        assert_eq!(again, tag);
        assert!(body.is_empty(), "{body:?}");

        // A line on the task's thread is new activity and a new tag.
        hive_tasks::reply(&s.store, &id, "human", "Use the footer link").unwrap();
        let (status, next, body) = get(&tag);
        assert_eq!(status, 200);
        assert_ne!(next, tag);
        assert!(body.contains("Use the footer link"), "{body}");
        assert_eq!(get(&next).0, 304);
    }

    #[test]
    fn if_none_match_reads_lists_weak_tags_and_star() {
        use crate::server::if_none_match;
        assert!(if_none_match("\"a1\"", "\"a1\""));
        assert!(if_none_match("W/\"a1\"", "\"a1\""));
        assert!(if_none_match("\"b2\" , \"a1\"", "\"a1\""));
        assert!(if_none_match("*", "\"a1\""));
        assert!(!if_none_match("", "\"a1\""));
        assert!(!if_none_match("\"a10\"", "\"a1\""));
        assert!(!if_none_match("a1", "\"a1\""));
    }

    #[test]
    fn additions_write_validation() {
        let _serial = crate::test_helpers::serial();
        let s = http::additions_store(false);
        http::additions_project(&s, "one");
        http::additions_project(&s, "two");
        for (path, body) in [
            ("tasks", r#"{"project":"one","title":1,"brief":"text"}"#),
            ("tasks", r#"{"project":"one","title":"text","brief":false}"#),
            (
                "tasks",
                r#"{"project":"one","title":"text","brief":"text","priority":1.5}"#,
            ),
            (
                "tasks",
                r#"{"project":"one","title":"text","brief":"text","priority":"3"}"#,
            ),
            ("tasks", r#"{"project":"one","title":"","brief":"text"}"#),
            ("messages", r#"{"project":"one","body":null}"#),
            (
                "messages",
                r#"{"project":"one","task_id":123,"body":"text"}"#,
            ),
            ("tasks", "[]"),
            ("tasks", r#"{"project":"one""#),
        ] {
            let (status, result) = http::additions_request(
                http::handler(&s),
                "POST",
                &format!("/api/v1/{path}"),
                body,
            );
            assert_eq!(status, 400, "{path} {body}");
            assert!(result.get("error").is_some());
            assert!(result.get("why").is_some());
            assert!(result.get("fix").is_some());
        }
    }

    #[test]
    fn additions_message_cursor_same_second() {
        let _serial = crate::test_helpers::serial();
        let s = http::additions_store(false);
        http::additions_project(&s, "one");
        let mut ninth_id = String::new();
        for i in 1..=12 {
            let (status, result) = http::additions_request(
                http::handler(&s),
                "POST",
                "/api/v1/messages",
                &format!(r#"{{"project":"one","body":"Message {i}"}}"#),
            );
            assert!(status == 200 || status == 201);
            if i == 9 {
                ninth_id = result["message"]["id"].as_str().unwrap().to_string();
            }
        }
        let (status, result) = http::additions_request(
            http::handler(&s),
            "GET",
            &format!("/api/v1/messages?project=one&since={ninth_id}"),
            "",
        );
        assert_eq!(status, 200);
        let messages = arr(&result, "messages");
        assert_eq!(messages.len(), 3);
        for (i, message) in messages.iter().enumerate() {
            assert_eq!(message["body"], format!("Message {}", i + 10));
        }
    }

    /// TASK-206: the messages route returns the latest page in reading
    /// order, `before` walks back through every message once, `since`
    /// returns only what is new, and a task's view pages the same way.
    #[test]
    fn additions_messages_page_latest_walk_back_and_since() {
        let _serial = crate::test_helpers::serial();
        let s = http::additions_store(false);
        http::additions_project(&s, "one");
        {
            let conn = s.conn().unwrap();
            for i in 1..=250 {
                let task = if i % 2 == 0 { Some("TASK-001") } else { None };
                conn.execute(
                    "INSERT INTO messages (id, project, task_id, author, body, at) VALUES (?1, 'one', ?2, 'human', ?3, '2026-11-30T09:00:00Z')",
                    rusqlite::params![format!("MSG-x-{i:04}"), task, format!("Message {i}")],
                )
                .unwrap();
            }
        }
        let get = |path: &str| {
            let (status, result) = http::additions_request(http::handler(&s), "GET", path, "");
            assert_eq!(status, 200, "{path} {result:?}");
            result
        };
        let ids = |v: &serde_json::Map<String, Value>| {
            arr(v, "messages")
                .iter()
                .map(|m| m["id"].as_str().unwrap().to_string())
                .collect::<Vec<_>>()
        };
        let latest = get("/api/v1/messages?project=one");
        let first = ids(&latest);
        assert_eq!(first.len(), 100);
        assert_eq!(
            first[0], "MSG-x-0151",
            "the latest 100, oldest of them first"
        );
        assert_eq!(first[99], "MSG-x-0250");
        assert_eq!(latest["has_more"], true);
        assert_eq!(latest["next_before"], "MSG-x-0151");

        // Walk back to the first message: every one once, in order.
        let mut all = first.clone();
        let mut cursor = latest["next_before"].as_str().unwrap().to_string();
        let mut pages = 1;
        loop {
            let page = get(&format!("/api/v1/messages?project=one&before={cursor}"));
            let mut got = ids(&page);
            pages += 1;
            got.extend(all);
            all = got;
            match page["next_before"].as_str() {
                Some(next) => {
                    assert_eq!(page["has_more"], true);
                    cursor = next.to_string();
                }
                None => {
                    assert_eq!(page["has_more"], false);
                    break;
                }
            }
        }
        assert_eq!(pages, 3);
        let want = (1..=250)
            .map(|i| format!("MSG-x-{i:04}"))
            .collect::<Vec<_>>();
        assert_eq!(all, want, "every message once, oldest first");

        // A poll after the newest message gets only what is new.
        assert!(ids(&get("/api/v1/messages?project=one&since=MSG-x-0250")).is_empty());
        s.conn()
            .unwrap()
            .execute(
                "INSERT INTO messages (id, project, task_id, author, body, at) VALUES ('MSG-x-0251', 'one', 'TASK-001', 'one-lead', 'New', '2026-11-30T09:01:00Z')",
                [],
            )
            .unwrap();
        let new = get("/api/v1/messages?project=one&since=MSG-x-0250");
        assert_eq!(ids(&new), vec!["MSG-x-0251"]);
        assert_eq!(new["has_more"], false);

        // The task's view: its own latest page, then the page before.
        let task = get("/api/v1/messages?project=one&task=TASK-001&limit=50");
        let got = ids(&task);
        assert_eq!(got.len(), 50);
        assert_eq!(
            (got[0].as_str(), got[49].as_str()),
            ("MSG-x-0154", "MSG-x-0251")
        );
        assert_eq!(task["next_before"], "MSG-x-0154");
        let earlier = get("/api/v1/messages?project=one&task=TASK-001&limit=50&before=MSG-x-0154");
        let got = ids(&earlier);
        assert_eq!(
            (got[0].as_str(), got[49].as_str()),
            ("MSG-x-0054", "MSG-x-0152")
        );
        // limit=0 is everything; a limit past the cap is refused.
        assert_eq!(ids(&get("/api/v1/messages?project=one&limit=0")).len(), 251);
        let (status, _) =
            http::additions_request(http::handler(&s), "GET", "/api/v1/messages?limit=1001", "");
        assert_eq!(status, 400);
    }

    #[test]
    fn additions_messages_name_their_tasks() {
        let _serial = crate::test_helpers::serial();
        let s = http::additions_store(false);
        http::additions_project(&s, "one");
        http::additions_project(&s, "two");
        let new = |project: &str, title: &str| {
            hive_tasks::new(&s.store, project, title, "What it needs", 0, "human")
                .unwrap()
                .id
        };
        let say = |project: &str, task: Option<&str>, body: &str| {
            let task = task.map_or(String::new(), |id| format!(r#""task_id":"{id}","#));
            let (status, result) = http::additions_request(
                http::handler(&s),
                "POST",
                "/api/v1/messages",
                &format!(r#"{{"project":"{project}",{task}"body":"{body}"}}"#),
            );
            assert!(status == 200 || status == 201, "{result:?}");
            result["message"]["id"].as_str().unwrap().to_string()
        };
        let named = |path: &str| -> Vec<(String, String, String)> {
            let (status, result) = http::additions_request(http::handler(&s), "GET", path, "");
            assert_eq!(status, 200, "{path}: {result:?}");
            arr(&result, "tasks")
                .iter()
                .map(|t| {
                    assert_eq!(t.as_object().unwrap().len(), 3, "{path}: {t}");
                    let field = |k: &str| t[k].as_str().unwrap().to_string();
                    (field("id"), field("title"), field("status"))
                })
                .collect()
        };
        let row = |id: &str, title: &str, status: &str| {
            (id.to_string(), title.to_string(), status.to_string())
        };
        let shipped = new("one", "Shipped long ago");
        let open = new("one", "Still open");
        let quiet = new("one", "Nobody wrote here");
        let other = new("two", "Another project");
        say("one", Some(&shipped), "First");
        say("one", None, "About the whole project");
        let mark = say("one", Some(&shipped), "Second");
        say("one", Some(&open), "Third");
        say("two", Some(&other), "Elsewhere");
        for st in &hive_tasks::STATUSES[1..=4] {
            hive_tasks::set_status(&s.store, &shipped, st, "one-lead").unwrap();
        }
        // Each task the messages are about, once, with its title and where
        // it stands: a finished one too, and no task nobody wrote in.
        assert_eq!(
            named("/api/v1/messages?project=one"),
            [
                row(&shipped, "Shipped long ago", "done"),
                row(&open, "Still open", "open"),
            ]
        );
        // A poll's `since` answer still names every task the conversation is
        // about, not only those of what came since: the console keeps the
        // newest answer's `tasks` and would lose the older parts' titles.
        assert_eq!(
            named(&format!("/api/v1/messages?project=one&since={mark}")),
            [
                row(&shipped, "Shipped long ago", "done"),
                row(&open, "Still open", "open"),
            ]
        );
        // A page back names the same.
        assert_eq!(
            named(&format!(
                "/api/v1/messages?project=one&limit=1&before={mark}"
            ))
            .len(),
            2
        );
        assert_eq!(
            named(&format!("/api/v1/messages?project=one&task={open}")),
            [row(&open, "Still open", "open")]
        );
        // The task asked for is named before anybody wrote in it...
        assert_eq!(
            named(&format!("/api/v1/messages?project=one&task={quiet}")),
            [row(&quiet, "Nobody wrote here", "open")]
        );
        // ...but not through another project, and an id no task has names nothing.
        assert!(named(&format!("/api/v1/messages?project=two&task={quiet}")).is_empty());
        assert!(named("/api/v1/messages?project=one&task=TASK-999").is_empty());
        // Every project at once names every project's tasks.
        assert_eq!(named("/api/v1/messages").len(), 3);
    }

    #[test]
    fn additions_concurrent_tasks() {
        let _serial = crate::test_helpers::serial();
        let s = Arc::new(http::additions_store(false));
        http::additions_project(&s, "one");
        let barrier = Arc::new(Barrier::new(6));
        let mut joins = Vec::new();
        for i in 0..6 {
            let s = s.clone();
            let barrier = barrier.clone();
            joins.push(thread::spawn(move || {
                barrier.wait();
                let body = format!(r#"{{"project":"one","title":"Task {i}","brief":"Build it"}}"#);
                let (status, result) =
                    http::additions_request(http::handler(&s), "POST", "/api/v1/tasks", &body);
                assert!(status == 200 || status == 201, "{status} {result:?}");
            }));
        }
        for join in joins {
            join.join().unwrap();
        }
        let count: i64 = s
            .conn()
            .unwrap()
            .query_row("SELECT count(*) FROM tasks", [], |r| r.get(0))
            .unwrap();
        assert_eq!(count, 6);
    }

    #[test]
    fn additions_compute() {
        let _serial = crate::test_helpers::serial();
        crate::test_helpers::test_main_setup();
        let s = http::additions_store(false);
        http::additions_project(&s, "one");
        let (status, result) =
            http::additions_request(http::handler(&s), "GET", "/api/v1/compute", "");
        assert_eq!(status, 200);
        assert_eq!(arr(&result, "requests").len(), 0);
        let conn = s.conn().unwrap();
        for id in ["CMP-001", "CMP-002"] {
            conn.execute("INSERT INTO compute_requests(id,project,requested_by,size,hours,reason,status,decided_by,executor,at,updated_at) VALUES(?,'one','one-lead','Standard_B2ms',1,'More capacity','pending','','',?,?)",
                rusqlite::params![id, s.now(), s.now()]).unwrap();
        }
        drop(conn);
        for (key, value) in [
            ("compute.max_vms", "3"),
            ("compute.max_hours_per_day", "10"),
            ("compute.budget_credits", "100"),
        ] {
            s.set_setting("human", key, value).unwrap();
        }
        for (i, action) in ["approve", "deny"].iter().enumerate() {
            let (status, result) = http::additions_request(
                http::handler(&s),
                "POST",
                &format!("/api/v1/compute/CMP-00{}/{}", i + 1, action),
                r#"{"words":"Owner decision"}"#,
            );
            assert_eq!(status, 200);
            let want = if *action == "deny" {
                "denied"
            } else {
                "approved"
            };
            assert_eq!(result["request"]["status"], want);
            assert_eq!(result["request"]["decided_by"], "human");
        }
        let (status, _) = http::additions_request(
            http::handler(&s),
            "POST",
            "/api/v1/compute/CMP-001/deny",
            r#"{"words":"Already decided"}"#,
        );
        assert_eq!(status, 409);
    }

    #[test]
    fn additions_concurrent_events() {
        let _serial = crate::test_helpers::serial();
        let s = Arc::new(http::additions_store(false));
        let mut joins = Vec::new();
        for i in 0..6 {
            let s1 = s.clone();
            joins.push(thread::spawn(move || {
                s1.event(
                    "human",
                    "message.sent",
                    &i.to_string(),
                    json!({"project":"one"}),
                )
                .unwrap();
            }));
            let s2 = s.clone();
            joins.push(thread::spawn(move || {
                let (status, _) = http::additions_request(
                    http::handler(&s2),
                    "GET",
                    "/api/v1/events?project=one",
                    "",
                );
                assert_eq!(status, 200);
            }));
        }
        for join in joins {
            join.join().unwrap();
        }
    }
}
