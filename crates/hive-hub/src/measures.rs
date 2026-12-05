//! The measures of the lifecycle for the console (ADR-073, point 4).
//!
//! `GET /api/v1/measures?days=N[&project=SLUG]` answers five blocks over
//! the N days ending now (1..=90, 14 when absent), for one project or
//! (no `project`) every project: the time from a task to the merge of its
//! pull request and where that time went, the time work waited on the
//! owner, the reviewer's verdicts per pull request, how long a default
//! branch's pipeline was red, and the share of steps done again. Each
//! block carries the rows its number was counted from and the same number
//! over the N days before. The rules live in `hive_tasks::measures`; this
//! is the route.

use crate::httpx::{Request, ResponseWriter};
use crate::server::Handler;
use hive_tasks::measures::{MEASURES_DEFAULT_DAYS, MEASURES_MAX_DAYS, measures};

impl Handler {
    pub(crate) fn addition_measures(
        &self,
        w: &mut ResponseWriter,
        r: &Request,
        parts: Vec<String>,
    ) {
        if parts.len() != 1 {
            crate::addition_not_found(w);
            return;
        }
        if !crate::addition_method(w, r, vec!["GET".to_string()])
            || !self.addition_available(
                w,
                r,
                vec![
                    "tasks".to_string(),
                    "jobs".to_string(),
                    "runs".to_string(),
                    "events".to_string(),
                ],
            )
        {
            return;
        }
        let Some(store) = self.store.as_deref() else {
            crate::addition_failure(w, anyhow::anyhow!("store is not available"));
            return;
        };
        let project = self.addition_project(r);
        if !self.valid_code_delivery_project(w, project.clone()) {
            return;
        }
        let (days, ok) = crate::code_deliveries::code_delivery_positive_int(
            w,
            r.query("days"),
            "days".to_string(),
            MEASURES_DEFAULT_DAYS,
            MEASURES_MAX_DAYS,
        );
        if !ok {
            return;
        }
        match measures(store, &store.now(), days, &project) {
            Ok(answer) => match serde_json::to_value(&answer) {
                Ok(payload) => crate::write_json(w, 200, payload),
                Err(err) => crate::addition_failure(w, anyhow::anyhow!(err)),
            },
            Err(err) => crate::addition_failure(w, err),
        }
    }
}

#[cfg(test)]
mod tests {
    use rusqlite::params;
    use serde_json::{Value, json};

    fn get(s: &hive_store::Store, path: &str) -> (u16, serde_json::Map<String, Value>, String) {
        let (status, result, raw) = crate::test_helpers_http::request(
            crate::test_helpers_http::handler(s),
            "GET",
            path,
            "",
            &[],
        );
        (status, result.into_iter().collect(), raw)
    }

    fn task(s: &hive_store::Store, id: &str, project: &str, created_at: &str) {
        s.conn()
            .unwrap()
            .execute(
                "INSERT INTO tasks (id, project, title, created_by, created_at, updated_at) \
                 VALUES (?, ?, ?, 'human', ?, ?)",
                params![
                    id,
                    project,
                    format!("Title of {id}"),
                    created_at,
                    created_at
                ],
            )
            .expect("insert task");
    }

    fn job(
        s: &hive_store::Store,
        id: &str,
        source: &str,
        status: &str,
        created_at: &str,
        finished_at: &str,
    ) {
        s.conn()
            .unwrap()
            .execute(
                "INSERT INTO jobs (id, project, kind, title, source, status, created_at, finished_at) \
                 VALUES (?, 'demo', 'task', 'T', ?, ?, ?, ?)",
                params![id, source, status, created_at, finished_at],
            )
            .expect("insert job");
    }

    fn run(s: &hive_store::Store, job: &str, started_at: &str, finished_at: &str) {
        s.conn()
            .unwrap()
            .execute(
                "INSERT INTO runs (id, job_id, agent, project, started_at, finished_at) \
                 VALUES (?, ?, 'agent', 'demo', ?, ?)",
                params![format!("run-{job}"), job, started_at, finished_at],
            )
            .expect("insert run");
    }

    fn event(s: &hive_store::Store, at: &str, actor: &str, action: &str, subject: &str, d: Value) {
        s.conn()
            .unwrap()
            .execute(
                "INSERT INTO events (at, actor, action, subject, detail) VALUES (?, ?, ?, ?, ?)",
                params![at, actor, action, subject, d.to_string()],
            )
            .expect("insert event");
    }

    /// A pull request of a task, as the landing names it.
    fn pull(project: &str, task: &str, number: i64) -> Value {
        json!({"project": project, "kind": "task", "task": task, "number": number,
               "url": format!("https://forge/{project}/pull/{number}")})
    }

    /// One task of project `demo` from its creation to its merge, with
    /// everything the five blocks read, and one task of project `other`.
    /// The test store's clock stands at 2026-09-06T12:00:00Z.
    fn lifecycle(s: &hive_store::Store) {
        crate::test_helpers_http::additions_project(s, "demo");
        crate::test_helpers_http::additions_project(s, "other");
        // 00:00 created, 00:10 planned, the first step fails at 01:00, the
        // second runs 01:30 to 02:00, the pull request opens at 02:30.
        task(s, "TASK-1", "demo", "2026-09-05T00:00:00Z");
        job(
            s,
            "job-a",
            "task:TASK-1",
            "failed",
            "2026-09-05T00:10:00Z",
            "2026-09-05T01:00:00Z",
        );
        run(s, "job-a", "2026-09-05T00:20:00Z", "2026-09-05T01:00:00Z");
        job(
            s,
            "job-b",
            "task:TASK-1",
            "done",
            "2026-09-05T01:10:00Z",
            "2026-09-05T02:00:00Z",
        );
        run(s, "job-b", "2026-09-05T01:30:00Z", "2026-09-05T02:00:00Z");
        let opened = pull("demo", "TASK-1", 7);
        event(
            s,
            "2026-09-05T02:30:00Z",
            "daemon",
            "land.pr",
            "demo",
            opened,
        );
        // The reviewer asks for a change once, then hands the pull request
        // to the owner at 04:00, who clicks Merge at 05:00; merged at 05:30.
        let mut asked = pull("demo", "TASK-1", 7);
        asked["follow_up"] = json!("job-c");
        event(
            s,
            "2026-09-05T03:00:00Z",
            "yarrow-1",
            "review.changes",
            "demo",
            asked,
        );
        job(
            s,
            "job-c",
            "pr-fix:demo:7",
            "done",
            "2026-09-05T03:00:00Z",
            "2026-09-05T03:30:00Z",
        );
        let handed = pull("demo", "TASK-1", 7);
        event(
            s,
            "2026-09-05T04:00:00Z",
            "yarrow-1",
            "review.owner",
            "demo",
            handed,
        );
        let mut click = pull("demo", "TASK-1", 7);
        click["action"] = json!("merge");
        event(
            s,
            "2026-09-05T05:00:00Z",
            "human",
            "review.ask",
            "demo",
            click,
        );
        let mut merged = pull("demo", "TASK-1", 7);
        merged["by"] = json!("owner");
        event(
            s,
            "2026-09-05T05:29:00Z",
            "daemon",
            "review.merged",
            "demo",
            merged,
        );
        let mut landed = pull("demo", "TASK-1", 7);
        landed["merged_at"] = json!("2026-09-05T05:30:00Z");
        event(
            s,
            "2026-09-05T05:31:00Z",
            "daemon",
            "land.merged",
            "demo",
            landed,
        );
        // The default branch was red for 45 minutes.
        event(
            s,
            "2026-09-05T06:00:00Z",
            "daemon",
            "pipeline.failed",
            "demo",
            json!({"project": "demo", "branch": "main", "sha": "aaa", "failed": ["ci"],
                   "job": "job-fix", "head": true}),
        );
        event(
            s,
            "2026-09-05T06:45:00Z",
            "daemon",
            "pipeline.passed",
            "demo",
            json!({"project": "demo", "branch": "main", "sha": "bbb", "by": "someone",
                   "head": true}),
        );
        // The lead of `other` asked the owner at 10:00 and still waits; its
        // one task merged within the hour, by the reviewer.
        event(
            s,
            "2026-09-06T10:00:00Z",
            "other-lead",
            "task.status",
            "TASK-2",
            json!({"project": "other", "from": "in_progress", "to": "review"}),
        );
        task(s, "TASK-3", "other", "2026-09-06T08:00:00Z");
        let mut by_reviewer = pull("other", "TASK-3", 3);
        by_reviewer["by"] = json!("yarrow-1");
        event(
            s,
            "2026-09-06T08:39:00Z",
            "yarrow-1",
            "review.merged",
            "other",
            by_reviewer,
        );
        let landed = pull("other", "TASK-3", 3);
        event(
            s,
            "2026-09-06T08:40:00Z",
            "daemon",
            "land.merged",
            "other",
            landed,
        );
    }

    #[test]
    fn measures_answer_the_five_blocks_of_one_project() {
        let ts = crate::test_helpers_http::additions_store(false);
        let s = &ts.store;
        lifecycle(s);

        let (status, body, raw) = get(s, "/api/v1/measures?days=7&project=demo");
        assert_eq!(status, 200, "{raw}");
        let want = json!({
            "project": "demo", "days": 7,
            "since": "2026-08-30T12:00:00Z", "until": "2026-09-06T12:00:00Z",
            "lead_time": {
                "tasks": 1, "median_minutes": 330, "p90_minutes": 330,
                "before": {"tasks": 0, "median_minutes": 0, "p90_minutes": 0},
                "phases": [
                    {"phase": "plan", "minutes": 10},
                    {"phase": "queue", "minutes": 30},
                    {"phase": "work", "minutes": 70},
                    {"phase": "deliver", "minutes": 40},
                    {"phase": "review", "minutes": 180}
                ],
                "items": [{
                    "task": "TASK-1", "project": "demo", "title": "Title of TASK-1",
                    "number": 7, "url": "https://forge/demo/pull/7",
                    "created_at": "2026-09-05T00:00:00Z",
                    "merged_at": "2026-09-05T05:30:00Z", "minutes": 330
                }],
                "items_more": 0
            },
            "owner_wait": {
                "waits": 1, "open": 0, "median_minutes": 60, "minutes": 60,
                "before": {"waits": 0, "open": 0, "median_minutes": 0, "minutes": 0},
                "items": [{
                    "kind": "pull_request", "project": "demo", "number": 7,
                    "url": "https://forge/demo/pull/7", "task": "",
                    "from": "2026-09-05T04:00:00Z", "to": "2026-09-05T05:00:00Z",
                    "minutes": 60
                }],
                "items_more": 0
            },
            "review": {
                "pull_requests": 1, "merged": 0, "changes": 1, "handed_over": 1,
                // The hub writes a whole decimal without its fraction.
                "changes_per_pr": 1,
                "before": {"pull_requests": 0, "merged": 0, "changes": 0,
                           "handed_over": 0, "changes_per_pr": 0},
                "items": [{
                    "project": "demo", "number": 7, "url": "https://forge/demo/pull/7",
                    "changes": 1, "handed_over": 1, "merged": true
                }],
                "items_more": 0
            },
            "red": {
                "windows": 1, "open": 0, "minutes": 45,
                "before": {"windows": 0, "open": 0, "minutes": 0},
                "items": [{
                    "project": "demo", "branch": "main",
                    "from": "2026-09-05T06:00:00Z", "to": "2026-09-05T06:45:00Z",
                    "minutes": 45, "sha": "aaa", "failed": ["ci"],
                    "green_sha": "bbb", "green_by": "someone", "fix_job": "job-fix"
                }],
                "items_more": 0
            },
            "rework": {
                "steps": 3, "again": 2, "share": 67,
                "before": {"steps": 0, "again": 0, "share": 0},
                "items": [
                    {"task": "TASK-1", "project": "demo", "job": "job-b",
                     "why": "after_failed_step"},
                    {"task": "TASK-1", "project": "demo", "job": "job-c",
                     "why": "review_changes"}
                ],
                "items_more": 0
            }
        });
        // Block by block, so a difference names its block.
        for (key, value) in want.as_object().unwrap() {
            assert_eq!(&body[key], value, "{key}: {raw}");
        }
        assert_eq!(body.len(), want.as_object().unwrap().len(), "{raw}");
    }

    #[test]
    fn measures_cover_every_project_and_move_into_before_with_the_window() {
        let ts = crate::test_helpers_http::additions_store(false);
        let s = &ts.store;
        lifecycle(s);

        // No project: both, and the default of fourteen days.
        let (status, body, raw) = get(s, "/api/v1/measures");
        assert_eq!(status, 200, "{raw}");
        assert_eq!((&body["project"], &body["days"]), (&json!(""), &json!(14)));
        assert_eq!(body["since"], "2026-08-23T12:00:00Z");
        assert_eq!(body["lead_time"]["tasks"], 2);
        // 330 and 40 minutes: the median is their mean.
        assert_eq!(body["lead_time"]["median_minutes"], 185);
        assert_eq!(body["lead_time"]["p90_minutes"], 330);
        let tasks: Vec<&Value> = (body["lead_time"]["items"].as_array().unwrap().iter())
            .map(|i| &i["task"])
            .collect();
        assert_eq!(tasks, vec!["TASK-1", "TASK-3"]);
        // The pull request's hour and the task still waiting since 10:00.
        assert_eq!(body["owner_wait"]["waits"], 2);
        assert_eq!(body["owner_wait"]["open"], 1);
        assert_eq!(body["owner_wait"]["minutes"], 180);
        let open = &body["owner_wait"]["items"][0];
        assert_eq!(
            (&open["kind"], &open["task"]),
            (&json!("task"), &json!("TASK-2"))
        );
        assert_eq!((&open["to"], &open["minutes"]), (&json!(""), &json!(120)));
        assert_eq!(body["review"]["pull_requests"], 2);
        assert_eq!(body["review"]["merged"], 1);
        assert_eq!(body["review"]["changes_per_pr"], 0.5);

        // One project sees its own rows only.
        let (status, body, raw) = get(s, "/api/v1/measures?project=other");
        assert_eq!(status, 200, "{raw}");
        assert_eq!(body["lead_time"]["tasks"], 1);
        assert_eq!(body["owner_wait"]["waits"], 1);
        assert_eq!(body["red"]["windows"], 0);
        assert_eq!(body["rework"]["steps"], 0);

        // The last day holds none of `demo`; the day before it does.
        let (status, body, raw) = get(s, "/api/v1/measures?days=1&project=demo");
        assert_eq!(status, 200, "{raw}");
        assert_eq!(body["since"], "2026-09-05T12:00:00Z");
        assert_eq!(body["lead_time"]["tasks"], 0);
        assert_eq!(body["lead_time"]["before"]["tasks"], 1);
        assert_eq!(body["lead_time"]["before"]["median_minutes"], 330);
        assert_eq!(body["lead_time"]["items"], json!([]));
        assert_eq!(body["owner_wait"]["before"]["minutes"], 60);
        assert_eq!(body["review"]["before"]["changes"], 1);
        assert_eq!(body["red"]["before"]["minutes"], 45);
        assert_eq!(body["rework"]["before"]["again"], 2);
        assert_eq!(body["rework"]["steps"], 0);

        let (status, _, raw) = get(s, "/api/v1/measures?project=missing");
        assert_eq!(status, 404, "{raw}");
    }

    #[test]
    fn measures_of_an_empty_store_answer_the_whole_shape_with_zeros() {
        let ts = crate::test_helpers_http::additions_store(false);
        let s = &ts.store;
        let (status, body, raw) = get(s, "/api/v1/measures?days=90");
        assert_eq!(status, 200, "{raw}");
        assert_eq!(body["days"], 90);
        assert_eq!(body["since"], "2026-06-08T12:00:00Z");
        assert_eq!(body["until"], "2026-09-06T12:00:00Z");
        assert_eq!(
            body["lead_time"],
            json!({
                "tasks": 0, "median_minutes": 0, "p90_minutes": 0,
                "before": {"tasks": 0, "median_minutes": 0, "p90_minutes": 0},
                "phases": [
                    {"phase": "plan", "minutes": 0}, {"phase": "queue", "minutes": 0},
                    {"phase": "work", "minutes": 0}, {"phase": "deliver", "minutes": 0},
                    {"phase": "review", "minutes": 0}
                ],
                "items": [], "items_more": 0
            })
        );
        for block in ["owner_wait", "review", "red", "rework"] {
            assert_eq!(body[block]["items"], json!([]), "{block}: {raw}");
            assert_eq!(body[block]["items_more"], 0, "{block}: {raw}");
            assert!(body[block]["before"].is_object(), "{block}: {raw}");
        }
        assert_eq!(body["owner_wait"]["waits"], 0);
        assert_eq!(body["review"]["changes_per_pr"], 0.0);
        assert_eq!(body["red"]["windows"], 0);
        assert_eq!(body["rework"]["share"], 0);
    }

    #[test]
    fn measures_reject_bad_days_and_non_get_methods() {
        let ts = crate::test_helpers_http::additions_store(false);
        let s = &ts.store;
        for path in [
            "/api/v1/measures?days=0",
            "/api/v1/measures?days=91",
            "/api/v1/measures?days=-3",
            "/api/v1/measures?days=abc",
        ] {
            let (status, body, raw) = get(s, path);
            assert_eq!(status, 400, "{path}: {raw}");
            assert_eq!(body["error"], "Invalid days", "{path}: {raw}");
        }
        let (status, _, raw) = crate::test_helpers_http::request(
            crate::test_helpers_http::handler(s),
            "POST",
            "/api/v1/measures",
            "{}",
            &[],
        );
        assert_eq!(status, 405, "{raw}");
        let (status, _, raw) = get(s, "/api/v1/measures/extra");
        assert_eq!(status, 404, "{raw}");
    }

    #[test]
    fn measures_need_the_store_and_its_tables() {
        let (status, result, _) = crate::test_helpers_http::request(
            crate::server::new_handler(None, None),
            "GET",
            "/api/v1/measures",
            "",
            &[],
        );
        assert_eq!(status, 503, "no store: {result:#?}");

        let ts = crate::test_helpers_http::additions_store(false);
        let s = &ts.store;
        s.conn()
            .unwrap()
            .execute_batch("PRAGMA foreign_keys = OFF; DROP TABLE runs;")
            .unwrap();
        let (status, body, raw) = get(s, "/api/v1/measures");
        assert_eq!(status, 503, "{raw}");
        assert_eq!(body["error"], "runs are not available yet", "{raw}");
    }
}
