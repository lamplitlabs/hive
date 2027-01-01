//! `GET /api/v1/tasks`: the tasks list of the console, newest first, a scope
//! and a page at a time.
//!
//! The console shows the tasks still open and asks for the finished ones
//! only when the owner wants them, so the route takes a scope, a search and
//! a page, and says with every answer how many tasks each status holds.
//!
//! Query, every part optional:
//!
//! - `project=SLUG`: only that project's tasks. A hub started for one
//!   project always answers for that project.
//! - `status=`: one task status (`open`, `planned`, `in_progress`, `review`,
//!   `done`, `cancelled`), or a group: `active` is every status but done and
//!   cancelled, `closed` is done or cancelled. Absent: every task. Anything
//!   else is a 400, "Invalid task status".
//! - `q=WORDS`: only tasks whose id, title or brief contains WORDS. WORDS is
//!   trimmed and compared as one piece of text, not word by word, ignoring
//!   case in any alphabet ("übersicht" finds "Übersicht"). Empty or only
//!   spaces: no filter.
//! - `limit=N`: at most N rows, 1 to 200. Absent: every row. 0, a negative
//!   number, more than 200 or not a number is a 400, "Invalid limit".
//! - `before=CURSOR`: only the rows that come after the row the cursor
//!   names, in the order below. A cursor is `<updated_at>~<id>`, for example
//!   `2026-11-28T09:15:48Z~TASK-192`: the `next_before` of an earlier
//!   answer, sent back unchanged. A value without `~` or with an empty half
//!   is a 400, "Invalid before".
//!
//! Order: `updated_at` descending, then `id` descending, the id compared as
//! plain text. The task changed last comes first, always.
//!
//! Answer, 200:
//!
//! ```json
//! {
//!   "tasks": [{"id": "TASK-192", "project": "one", "title": "...", "...": "..."}],
//!   "counts": {"open": 3, "planned": 0, "in_progress": 2, "review": 1, "done": 181, "cancelled": 15},
//!   "checking": 1,
//!   "total": 196,
//!   "has_more": true,
//!   "next_before": "2026-11-28T09:15:48Z~TASK-192"
//! }
//! ```
//!
//! - `tasks`: the rows, each with the task's columns, its current brief and
//!   what `Handler::addition_task_work` adds (the `jobs_*` counts, `working`,
//!   `checking` and, when the task waits for the owner, `waiting`).
//! - `counts`: how many tasks each status holds in the project scope. Every
//!   status is named, 0 when it holds none. `status`, `q`, `limit` and
//!   `before` do not change it: it is what the scope switch of the page
//!   shows, whichever scope is open.
//! - `checking`: how many of the `review` tasks in `counts` Hive is checking
//!   after their merge. They wait on nobody's answer; each such row carries
//!   `checking: true`.
//! - `total`: how many tasks match `project`, `status` and `q`, whatever
//!   `limit` and `before` say.
//! - `has_more`: rows remain after the last one returned.
//! - `next_before`: the cursor of the last row returned when `has_more`,
//!   else null. Send it as `before`, with the same `project`, `status`, `q`
//!   and `limit`, for the next page.
//!
//! Without `q` the store pages (the cursor and `LIMIT` in SQL) and `total`
//! is the sum of the scope's counts. With `q` the scope's rows are read in
//! order, matched here (SQLite's LIKE folds ASCII letters only), counted for
//! `total`, then cut by the cursor and the limit. The job counts are added
//! to the rows returned and to no others.

use crate::additions::{
    ADDITION_TASK_COLUMNS, ADDITION_TASK_FROM, JsonMap, addition_failure, addition_row_string,
};
use crate::code_deliveries::code_delivery_positive_int;
use crate::httpx::{Request, ResponseWriter};
use crate::server::{Handler, write_error, write_json_etag};
use anyhow::Result;
use hive_tasks::STATUSES;
use rusqlite::types::Value as SqlValue;
use serde_json::{Value, json};
use std::collections::BTreeMap;

/// The most rows one page holds.
pub const TASK_LIST_MAX_LIMIT: i64 = 200;
/// The statuses of a finished task: `status=closed`, and what `active` omits.
const CLOSED: [&str; 2] = ["done", "cancelled"];

/// The row a cursor names: its `updated_at` and its id.
type Cursor = (String, String);

/// One request for the list, its query checked.
struct Ask {
    /// "" for every project.
    project: String,
    /// The statuses in scope; all of them when the request named none.
    statuses: Vec<&'static str>,
    /// The search, trimmed and lowercased; "" for none.
    words: String,
    /// The most rows to return; 0 for all.
    limit: usize,
    before: Option<Cursor>,
}

impl Handler {
    pub(crate) fn addition_task_list(&self, w: &mut ResponseWriter, r: &Request) {
        let statuses = status_scope(&r.query("status"));
        if statuses.is_empty() {
            write_error(
                w,
                400,
                "Invalid task status".to_string(),
                "The requested status is not a task state.".to_string(),
                "Use open, planned, in_progress, review, done, or cancelled, or a group: active or closed."
                    .to_string(),
            );
            return;
        }
        let (limit, ok) = code_delivery_positive_int(
            w,
            r.query("limit"),
            "limit".to_string(),
            0,
            TASK_LIST_MAX_LIMIT,
        );
        if !ok {
            return;
        }
        let before = r.query("before");
        let cursor = cursor_from(&before);
        if !before.is_empty() && cursor.is_none() {
            write_error(
                w,
                400,
                "Invalid before".to_string(),
                "before must be <updated_at>~<id>, the next_before of an earlier answer."
                    .to_string(),
                "Send the next_before of the previous page unchanged, or leave before out to start with the newest task."
                    .to_string(),
            );
            return;
        }
        let ask = Ask {
            project: self.addition_project(r),
            statuses,
            words: r.query("q").trim().to_lowercase(),
            limit: limit as usize,
            before: cursor,
        };
        match self.task_list_page(r, &ask) {
            Ok(page) => write_json_etag(w, r, page),
            Err(e) => addition_failure(w, e.to_string()),
        }
    }

    /// The answer: the page of rows `ask` names, with the counts of its
    /// project scope.
    fn task_list_page(&self, r: &Request, ask: &Ask) -> Result<Value> {
        let counts = self.task_list_counts(r, &ask.project)?;
        // Without a search the store cuts the page; with one every row of
        // the scope is read and cut here, after the match.
        let paged_in_sql = ask.words.is_empty();
        let mut sql = format!("SELECT {ADDITION_TASK_COLUMNS}{ADDITION_TASK_FROM} WHERE 1=1");
        let mut args = Vec::new();
        if !ask.project.is_empty() {
            sql.push_str(" AND t.project=?");
            args.push(text(&ask.project));
        }
        if ask.statuses.len() < STATUSES.len() {
            let marks = vec!["?"; ask.statuses.len()].join(",");
            sql.push_str(&format!(" AND t.status IN ({marks})"));
            args.extend(ask.statuses.iter().map(|s| text(s)));
        }
        if paged_in_sql && let Some((at, id)) = &ask.before {
            sql.push_str(" AND (t.updated_at<? OR (t.updated_at=? AND t.id<?))");
            args.extend([text(at), text(at), text(id)]);
        }
        sql.push_str(" ORDER BY t.updated_at DESC,t.id DESC");
        if paged_in_sql && ask.limit > 0 {
            // One row more than asked for says whether any remain.
            sql.push_str(" LIMIT ?");
            args.push(SqlValue::Integer(ask.limit as i64 + 1));
        }
        let mut tasks = self.addition_rows(r, &sql, args)?;
        let mut total: i64 = ask.statuses.iter().map(|s| counts[s]).sum();
        if !paged_in_sql {
            tasks.retain(|row| mentions(row, &ask.words));
            total = tasks.len() as i64;
            if let Some(cursor) = &ask.before {
                tasks.retain(|row| comes_after(row, cursor));
            }
        }
        let has_more = ask.limit > 0 && tasks.len() > ask.limit;
        if has_more {
            tasks.truncate(ask.limit);
        }
        let next_before = match tasks.last() {
            Some(last) if has_more => json!(format!(
                "{}~{}",
                addition_row_string(last, "updated_at"),
                addition_row_string(last, "id")
            )),
            _ => Value::Null,
        };
        self.addition_task_work(&mut tasks)?;
        let checking = self.task_list_checking(&ask.project, counts["review"])?;
        Ok(json!({
            "tasks": tasks,
            "counts": counts,
            "checking": checking,
            "total": total,
            "has_more": has_more,
            "next_before": next_before,
        }))
    }

    /// How many of the `review` tasks the counts hold wait on Hive's own
    /// check of the merged change, not on the owner.
    fn task_list_checking(&self, project: &str, in_review: i64) -> Result<usize> {
        match self.store.as_deref() {
            Some(store) if in_review > 0 => {
                Ok(hive_tasks::outcomes::checking(&*store.conn()?, project)?.len())
            }
            _ => Ok(0),
        }
    }

    /// How many tasks each status holds in `project` ("" for every
    /// project): every status named, 0 when it holds none. It counts the
    /// rows the list reads, so a scope's total is the sum of its counts.
    fn task_list_counts(&self, r: &Request, project: &str) -> Result<BTreeMap<&'static str, i64>> {
        let mut sql = format!("SELECT t.status AS status,count(*) AS n{ADDITION_TASK_FROM}");
        let mut args = Vec::new();
        if !project.is_empty() {
            sql.push_str(" WHERE t.project=?");
            args.push(text(project));
        }
        sql.push_str(" GROUP BY t.status");
        let rows = self.addition_rows(r, &sql, args)?;
        Ok(STATUSES
            .iter()
            .map(|status| {
                let n = rows
                    .iter()
                    .find(|row| addition_row_string(*row, "status") == *status)
                    .and_then(|row| row.get("n"))
                    .and_then(Value::as_i64);
                (*status, n.unwrap_or(0))
            })
            .collect())
    }
}

/// The statuses a `status` value stands for: every one when it is absent,
/// a group for `active` and `closed`, else the one it names. Empty when it
/// names nothing.
fn status_scope(status: &str) -> Vec<&'static str> {
    let all = STATUSES.iter().copied();
    match status {
        "" => all.collect(),
        "active" => all.filter(|s| !CLOSED.contains(s)).collect(),
        "closed" => CLOSED.to_vec(),
        one => all.filter(|s| *s == one).collect(),
    }
}

/// The row `<updated_at>~<id>` names; None when a half is missing.
fn cursor_from(before: &str) -> Option<Cursor> {
    let (at, id) = before.split_once('~')?;
    (!at.is_empty() && !id.is_empty()).then(|| (at.to_string(), id.to_string()))
}

/// The row's id, title or brief contains `words` (lowercased already).
fn mentions(row: &JsonMap, words: &str) -> bool {
    ["id", "title", "brief"]
        .iter()
        .any(|key| addition_row_string(row, key).to_lowercase().contains(words))
}

/// The row comes after the one the cursor names: changed earlier, or at the
/// same time with a smaller id. The same cut the SQL of a page makes.
fn comes_after(row: &JsonMap, (at, id): &Cursor) -> bool {
    let row_at = addition_row_string(row, "updated_at");
    row_at < *at || (row_at == *at && addition_row_string(row, "id") < *id)
}

fn text(s: &str) -> SqlValue {
    SqlValue::Text(s.to_string())
}

#[cfg(test)]
mod tests {
    use crate::test_helpers_http as http;
    use serde_json::{Map, Value, json};

    fn get(s: &http::TestStore, path: &str) -> (u16, Map<String, Value>) {
        http::additions_request(http::handler(s), "GET", path, "")
    }

    /// A 200 answer, with the path in the failure when it is not.
    fn list(s: &http::TestStore, path: &str) -> Map<String, Value> {
        let (code, v) = get(s, path);
        assert_eq!(code, 200, "{path}: {v:?}");
        v
    }

    fn ids(v: &Map<String, Value>) -> Vec<String> {
        v["tasks"]
            .as_array()
            .expect("tasks")
            .iter()
            .map(|t| t["id"].as_str().expect("id").to_string())
            .collect()
    }

    /// A task in `project`, moved forward to `status` and stamped as changed
    /// on `day` of November 2026 (the test store's clock stands still, so
    /// every task would otherwise share one updated_at).
    fn task(
        s: &http::TestStore,
        project: &str,
        title: &str,
        brief: &str,
        priority: i32,
        status: &str,
        day: u32,
    ) -> String {
        let id = hive_tasks::new(&s.store, project, title, brief, priority, "human")
            .unwrap()
            .id;
        if status == "cancelled" {
            hive_tasks::cancel(&s.store, &id, "Not needed", "human").unwrap();
        } else {
            let step = hive_tasks::STATUSES
                .iter()
                .position(|st| *st == status)
                .unwrap();
            for st in &hive_tasks::STATUSES[1..=step] {
                hive_tasks::set_status(&s.store, &id, st, "one-lead").unwrap();
            }
        }
        s.store
            .conn()
            .unwrap()
            .execute(
                "UPDATE tasks SET updated_at=? WHERE id=?",
                rusqlite::params![format!("2026-11-{day:02}T09:00:00Z"), id],
            )
            .unwrap();
        id
    }

    fn store() -> http::TestStore {
        let s = http::additions_store(false);
        http::additions_project(&s, "one");
        http::additions_project(&s, "two");
        s
    }

    #[test]
    fn the_task_changed_last_comes_first() {
        let _serial = crate::test_helpers::serial();
        let s = store();
        // The order this list had before (priority first, then the oldest)
        // was TASK-002, TASK-001, TASK-003; the id alone would give
        // TASK-003, TASK-002, TASK-001.
        task(&s, "one", "Middle", "b", 5, "open", 2);
        task(&s, "one", "Oldest", "b", 9, "open", 1);
        task(&s, "one", "Newest", "b", 1, "open", 3);
        let v = list(&s, "/api/v1/tasks");
        assert_eq!(ids(&v), ["TASK-003", "TASK-001", "TASK-002"]);
        assert_eq!(v["tasks"][0]["updated_at"], "2026-11-03T09:00:00Z");

        // Two changed at the same moment: the greater id first.
        task(&s, "one", "Twin", "b", 9, "open", 4);
        task(&s, "one", "Twin too", "b", 0, "open", 4);
        let v = list(&s, "/api/v1/tasks");
        assert_eq!(
            ids(&v),
            ["TASK-005", "TASK-004", "TASK-003", "TASK-001", "TASK-002"]
        );
        // The order holds inside a status and with a search as well.
        assert_eq!(ids(&list(&s, "/api/v1/tasks?status=open")), ids(&v));
        assert_eq!(ids(&list(&s, "/api/v1/tasks?q=task-")), ids(&v));
    }

    #[test]
    fn a_scope_names_its_statuses_and_the_counts_stay() {
        let _serial = crate::test_helpers::serial();
        let s = store();
        for (n, status) in [
            "open",
            "open",
            "planned",
            "in_progress",
            "review",
            "done",
            "cancelled",
        ]
        .iter()
        .enumerate()
        {
            task(
                &s,
                "one",
                &format!("Task {n}"),
                "b",
                0,
                status,
                n as u32 + 1,
            );
        }
        let counts = json!({
            "open": 2, "planned": 1, "in_progress": 1, "review": 1, "done": 1, "cancelled": 1
        });
        for (path, want) in [
            (
                "/api/v1/tasks",
                vec![
                    "TASK-007", "TASK-006", "TASK-005", "TASK-004", "TASK-003", "TASK-002",
                    "TASK-001",
                ],
            ),
            (
                "/api/v1/tasks?status=active",
                vec!["TASK-005", "TASK-004", "TASK-003", "TASK-002", "TASK-001"],
            ),
            ("/api/v1/tasks?status=closed", vec!["TASK-007", "TASK-006"]),
            ("/api/v1/tasks?status=done", vec!["TASK-006"]),
            ("/api/v1/tasks?status=cancelled", vec!["TASK-007"]),
            ("/api/v1/tasks?status=open", vec!["TASK-002", "TASK-001"]),
            // The counts are the project's, whatever else the request says.
            ("/api/v1/tasks?status=done&q=nothing-has-this", vec![]),
            ("/api/v1/tasks?status=active&limit=1", vec!["TASK-005"]),
        ] {
            let v = list(&s, path);
            assert_eq!(ids(&v), want, "{path}");
            assert_eq!(v["counts"], counts, "{path}");
        }
        let v = list(&s, "/api/v1/tasks?status=closed");
        assert!(
            v["tasks"]
                .as_array()
                .unwrap()
                .iter()
                .all(|t| t["status"] == "done" || t["status"] == "cancelled")
        );
        assert_eq!(v["total"], 2);
        assert_eq!(list(&s, "/api/v1/tasks?status=active")["total"], 5);
        assert_eq!(list(&s, "/api/v1/tasks")["total"], 7);

        let (code, v) = get(&s, "/api/v1/tasks?status=nope");
        assert_eq!(code, 400, "{v:?}");
        assert_eq!(v["error"], "Invalid task status");
        assert_eq!(v["why"], "The requested status is not a task state.");
        let fix = v["fix"].as_str().unwrap();
        for word in hive_tasks::STATUSES.iter().chain(&["active", "closed"]) {
            assert!(fix.contains(word), "the fix names {word}: {fix}");
        }
    }

    #[test]
    fn a_project_is_listed_and_counted_alone() {
        let _serial = crate::test_helpers::serial();
        let s = store();
        task(&s, "one", "First of one", "b", 0, "open", 1);
        task(&s, "two", "Only of two", "What two needs", 4, "done", 2);
        task(&s, "one", "Second of one", "b", 0, "done", 3);

        let v = list(&s, "/api/v1/tasks?project=one");
        assert_eq!(ids(&v), ["TASK-003", "TASK-001"]);
        assert_eq!(v["total"], 2);
        assert_eq!(
            v["counts"],
            json!({"open": 1, "planned": 0, "in_progress": 0, "review": 0, "done": 1, "cancelled": 0})
        );
        assert_eq!(
            list(&s, "/api/v1/tasks?project=one&status=closed")["total"],
            1
        );

        // The whole answer for the other project: the keys the console
        // reads, and no others.
        let v = list(&s, "/api/v1/tasks?project=two");
        assert_eq!(
            Value::Object(v),
            json!({
                "tasks": [{
                    "id": "TASK-002",
                    "project": "two",
                    "title": "Only of two",
                    "status": "done",
                    "priority": 4,
                    "lead": "",
                    "job_id": "",
                    "created_by": "human",
                    "created_at": "2026-09-06T12:00:00Z",
                    "updated_at": "2026-11-02T09:00:00Z",
                    "current_rev": 1,
                    "brief": "What two needs",
                    "origin": "",
                    "jobs_total": 0,
                    "jobs_queued": 0,
                    "jobs_blocked": 0,
                    "jobs_running": 0,
                    "jobs_done": 0,
                    "jobs_failed": 0,
                    "working": [],
                    "checking": false
                }],
                "checking": 0,
                "counts": {"open": 0, "planned": 0, "in_progress": 0, "review": 0, "done": 1, "cancelled": 0},
                "total": 1,
                "has_more": false,
                "next_before": null
            })
        );

        let v = list(&s, "/api/v1/tasks");
        assert_eq!(ids(&v), ["TASK-003", "TASK-002", "TASK-001"]);
        assert_eq!(v["counts"]["open"], 1);
        assert_eq!(v["counts"]["done"], 2);
        let v = list(&s, "/api/v1/tasks?project=nobody");
        assert_eq!(v["tasks"], json!([]));
        assert_eq!(v["total"], 0);
        assert_eq!(v["counts"]["done"], 0);
    }

    #[test]
    fn pages_follow_next_before_through_every_row() {
        let _serial = crate::test_helpers::serial();
        let s = store();
        task(&s, "one", "A", "b", 0, "done", 1);
        // Changed at the same moment: the first page ends between them.
        task(&s, "one", "B", "b", 0, "cancelled", 3);
        task(&s, "one", "C", "b", 0, "done", 3);
        task(&s, "one", "D", "b", 0, "done", 5);
        task(&s, "one", "E", "b", 0, "cancelled", 2);
        // The newest of all, and never in a closed page.
        task(&s, "one", "Still open", "b", 0, "open", 6);

        let whole = list(&s, "/api/v1/tasks?status=closed");
        let order = ["TASK-004", "TASK-003", "TASK-002", "TASK-005", "TASK-001"];
        assert_eq!(ids(&whole), order);
        assert_eq!(whole["total"], 5);
        assert_eq!(whole["has_more"], false);
        assert_eq!(whole["next_before"], Value::Null);

        let mut seen = Vec::new();
        let mut before = String::new();
        for (rows, has_more) in [(2, true), (2, true), (1, false)] {
            let v = list(&s, &format!("/api/v1/tasks?status=closed&limit=2{before}"));
            assert_eq!(ids(&v).len(), rows, "{before}");
            assert_eq!(v["has_more"], has_more, "{before}");
            assert_eq!(v["total"], 5, "{before}");
            assert_eq!(v["counts"], whole["counts"], "{before}");
            seen.extend(ids(&v));
            if has_more {
                let last = v["tasks"].as_array().unwrap().last().unwrap();
                let cursor = v["next_before"].as_str().expect("next_before");
                assert_eq!(
                    cursor,
                    format!(
                        "{}~{}",
                        last["updated_at"].as_str().unwrap(),
                        last["id"].as_str().unwrap()
                    )
                );
                before = format!("&before={cursor}");
            } else {
                assert_eq!(v["next_before"], Value::Null);
            }
        }
        assert_eq!(seen, order, "no row twice, none missing, the same order");
        // The cursor of the first page names one of the twins, and the
        // second page starts with the other.
        let v = list(&s, "/api/v1/tasks?status=closed&limit=2");
        assert_eq!(v["next_before"], "2026-11-03T09:00:00Z~TASK-003");
        let v = list(
            &s,
            "/api/v1/tasks?status=closed&limit=2&before=2026-11-03T09:00:00Z~TASK-003",
        );
        assert_eq!(ids(&v), ["TASK-002", "TASK-005"]);

        // A page that takes exactly the rows left says nothing remains.
        let v = list(&s, "/api/v1/tasks?status=closed&limit=5");
        assert_eq!(ids(&v), order);
        assert_eq!(v["has_more"], false);
        assert_eq!(v["next_before"], Value::Null);
        // A cursor works without a limit, and past the last row is empty.
        let v = list(
            &s,
            "/api/v1/tasks?status=closed&before=2026-11-02T09:00:00Z~TASK-005",
        );
        assert_eq!(ids(&v), ["TASK-001"]);
        let v = list(
            &s,
            "/api/v1/tasks?status=closed&limit=2&before=2026-11-01T09:00:00Z~TASK-001",
        );
        assert_eq!(v["tasks"], json!([]));
        assert_eq!(v["total"], 5);
        assert_eq!(v["has_more"], false);
    }

    #[test]
    fn q_finds_words_in_the_id_the_title_and_the_brief() {
        let _serial = crate::test_helpers::serial();
        let s = store();
        task(
            &s,
            "one",
            "Übersicht der Aufgaben",
            "Zeig alles",
            0,
            "open",
            1,
        );
        task(
            &s,
            "one",
            "Fix the Login page",
            "Nothing here",
            0,
            "done",
            2,
        );
        task(
            &s,
            "one",
            "Other",
            "The LOGIN button is broken",
            0,
            "open",
            2,
        );
        task(&s, "one", "Unrelated", "None", 0, "open", 4);
        task(
            &s,
            "one",
            "Sign in",
            "Renames the login form",
            0,
            "review",
            5,
        );

        // The title, in German, whichever case the owner typed.
        for q in ["%C3%BCbersicht", "%C3%9CBERSICHT", "+%C3%9Cbersicht+der++"] {
            let v = list(&s, &format!("/api/v1/tasks?q={q}"));
            assert_eq!(ids(&v), ["TASK-001"], "{q}");
            assert_eq!(v["total"], 1, "{q}");
        }
        // The title and the brief, ignoring case.
        let v = list(&s, "/api/v1/tasks?q=login");
        assert_eq!(ids(&v), ["TASK-005", "TASK-003", "TASK-002"]);
        assert_eq!(v["total"], 3);
        assert_eq!(v["has_more"], false);
        assert_eq!(v["tasks"][0]["jobs_total"], 0);
        // The id.
        assert_eq!(ids(&list(&s, "/api/v1/tasks?q=task-004")), ["TASK-004"]);
        // One piece of text, not word by word.
        assert_eq!(ids(&list(&s, "/api/v1/tasks?q=login%20page")), ["TASK-002"]);
        assert_eq!(list(&s, "/api/v1/tasks?q=page%20login")["total"], 0);
        // Inside a scope, and the counts are still the project's.
        let v = list(&s, "/api/v1/tasks?q=login&status=active");
        assert_eq!(ids(&v), ["TASK-005", "TASK-003"]);
        assert_eq!(v["total"], 2);
        assert_eq!(v["counts"]["open"], 3);
        assert_eq!(v["counts"]["done"], 1);

        // A page at a time, through every match; TASK-003 and TASK-002
        // share one updated_at.
        let mut seen = Vec::new();
        let mut before = String::new();
        for has_more in [true, true, false] {
            let v = list(&s, &format!("/api/v1/tasks?q=LOGIN&limit=1{before}"));
            assert_eq!(v["total"], 3, "{before}");
            assert_eq!(v["has_more"], has_more, "{before}");
            seen.extend(ids(&v));
            match v["next_before"].as_str() {
                Some(cursor) => before = format!("&before={cursor}"),
                None => assert!(!has_more),
            }
        }
        assert_eq!(seen, ["TASK-005", "TASK-003", "TASK-002"]);

        // Only spaces: no filter.
        for q in ["", "%20%20", "+"] {
            let v = list(&s, &format!("/api/v1/tasks?q={q}"));
            assert_eq!(ids(&v).len(), 5, "{q:?}");
            assert_eq!(v["total"], 5, "{q:?}");
        }
    }

    #[test]
    fn a_bad_limit_or_cursor_is_refused_with_its_fix() {
        let _serial = crate::test_helpers::serial();
        let s = store();
        task(&s, "one", "A", "b", 0, "open", 1);
        for (query, error) in [
            ("limit=0", "Invalid limit"),
            ("limit=-1", "Invalid limit"),
            ("limit=201", "Invalid limit"),
            ("limit=x", "Invalid limit"),
            ("before=nonsense", "Invalid before"),
            ("before=~TASK-001", "Invalid before"),
            ("before=2026-11-28T09:15:48Z~", "Invalid before"),
            ("q=a&before=~", "Invalid before"),
        ] {
            let (code, v) = get(&s, &format!("/api/v1/tasks?{query}"));
            assert_eq!(code, 400, "{query}: {v:?}");
            assert_eq!(v["error"], error, "{query}");
            for key in ["why", "fix"] {
                assert!(
                    v[key].as_str().is_some_and(|line| !line.is_empty()),
                    "{query} has no {key}: {v:?}"
                );
            }
            assert!(v.get("tasks").is_none(), "{query}");
        }
        // The edges that are allowed.
        assert_eq!(ids(&list(&s, "/api/v1/tasks?limit=1")), ["TASK-001"]);
        assert_eq!(ids(&list(&s, "/api/v1/tasks?limit=200")), ["TASK-001"]);
        assert_eq!(ids(&list(&s, "/api/v1/tasks?limit=&before=")), ["TASK-001"]);
    }
}
