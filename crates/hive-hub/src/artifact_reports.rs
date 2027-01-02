//! Work report links for the local artifact library. Opening one uses the
//! existing job or chat artifact route; listing never builds a report.
use crate::httpx::{Request, ResponseWriter};
use crate::server::{Handler, write_error, write_json_etag};
use hive_harness::{artifacts, conversation, report};
use hive_runner::work_report;
use serde_json::{Value, json};
use std::collections::HashSet;

impl Handler {
    pub(crate) fn artifact_reports(&self, w: &mut ResponseWriter, r: &Request) {
        if !self.addition_available(w, r, vec!["jobs".into(), "conversations".into()]) {
            return;
        }
        let Some(store) = self.store.as_deref() else {
            return;
        };
        let (limit, ok) = crate::code_deliveries::code_delivery_positive_int(
            w,
            r.query("limit"),
            "limit".into(),
            40,
            100,
        );
        if !ok {
            return;
        }
        let offset = r.query("offset");
        let offset = if offset.is_empty() {
            0
        } else if let Ok(n) = offset.parse::<usize>() {
            n
        } else {
            write_error(
                w,
                400,
                "Invalid offset".into(),
                "The number of reports to skip must be a non-negative integer.".into(),
                "Use offset=0 for the first page.".into(),
            );
            return;
        };
        let schedule = r.query("schedule");
        let project = self.addition_project(r);
        if !schedule.is_empty() && project.is_empty() {
            write_error(
                w,
                400,
                "Missing project".into(),
                "The report history belongs to a project's schedule.".into(),
                "Include the project and the full schedule source.".into(),
            );
            return;
        }
        match page(
            store,
            &project,
            &schedule,
            &r.query("q"),
            offset,
            limit as usize,
        ) {
            Ok(payload) => write_json_etag(w, r, payload),
            Err(e) => crate::addition_failure(w, e),
        }
    }
}

fn page(
    store: &hive_store::Store,
    project: &str,
    history: &str,
    query: &str,
    mut offset: usize,
    limit: usize,
) -> anyhow::Result<Value> {
    // Sort on the work, not report.html's mtime: opening a page rewrites it.
    // Includes Work sessions: artifacts() has already enforced local-only access.
    let conn = store.conn()?;
    let mut stmt = conn.prepare(
        "SELECT 'jobs' AS source, j.id AS id, j.title, j.project, j.status,
                coalesce(nullif(j.finished_at, ''), j.created_at) AS updated_at,
                j.source, coalesce(s.title, '')
         FROM jobs j LEFT JOIN schedules s
           ON j.source GLOB 'schedule:SCHED-?*' AND s.project = j.project
          AND s.id = substr(j.source, length('schedule:') + 1)
         WHERE (?1 = '' OR j.project = ?1) AND (?2 = '' OR j.source = ?2)
         UNION ALL
         SELECT 'chat', id, title, project, status, updated_at, '', ''
         FROM conversations WHERE ?2 = '' AND (?1 = '' OR project = ?1)
         ORDER BY updated_at DESC, id DESC, source",
    )?;
    let mut rows = stmt.query([project, history])?;
    let mut seen = HashSet::new();
    let query = query.trim().to_lowercase();
    let mut reports = Vec::with_capacity(limit);
    let mut more = false;
    while let Some(row) = rows.next()? {
        let source = row.get_ref(0)?.as_str()?;
        let id = row.get_ref(1)?.as_str()?;
        // Match job_repair::plain_job_id for jobs; chat IDs just need to be
        // safe path segments (the chat router reserves /chat/background).
        let valid = if source == "jobs" {
            !id.is_empty()
                && id.len() <= 64
                && id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
        } else {
            id != "background" && artifacts::plain_file_name(id)
        };
        if !valid {
            continue;
        }
        let job_title = row.get_ref(2)?.as_str()?.trim();
        let project = row.get_ref(3)?.as_str()?;
        let schedule = row.get_ref(6)?.as_str()?;
        let scheduled = schedule
            .strip_prefix("schedule:SCHED-")
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit()));
        if !history.is_empty() && !scheduled {
            continue;
        }
        let title = match row.get_ref(7)?.as_str()?.trim() {
            "" if job_title.is_empty() => "Untitled",
            "" => job_title,
            name => name,
        };
        if !query.is_empty()
            && ![title, job_title, project, id]
                .iter()
                .any(|s| s.to_lowercase().contains(&query))
        {
            continue;
        }
        // Work that is over is listed when it left something to show, work
        // that still runs once its report is there. Probe only what matched,
        // and stop at the first report beyond this page.
        let status = row.get_ref(4)?.as_str()?;
        let dir = if source == "jobs" {
            artifacts::job_artifacts_dir(&store.home, id)
        } else {
            conversation::artifacts_dir(&store.home, id)
        };
        let listed = if source == "jobs" && work_report::job_finished(status) {
            work_report::job_has_report(&conn, id, &dir)?
        } else if source != "jobs" && work_report::session_finished(status) {
            work_report::session_has_report(store, id, &dir)?
        } else {
            dir.join(report::PAGE).is_file() || dir.join(report::MANIFEST).is_file()
        };
        if !listed {
            continue;
        }
        // Deduplicate only after matching a report: a pending run must not
        // hide the last result, and searching an old job ID must still work.
        if scheduled
            && history.is_empty()
            && !seen.insert((project.to_owned(), schedule.to_owned()))
        {
            continue;
        }
        if offset != 0 {
            offset -= 1;
            continue;
        }
        if reports.len() == limit {
            more = true;
            break;
        }
        let updated_at = row.get_ref(5)?.as_str()?;
        let mut entry = json!({
            "id": id, "kind": "report", "title": title, "updated_at": updated_at,
            "project": project, "source": source
        });
        if scheduled {
            entry["schedule"] = json!(schedule);
        }
        reports.push(entry);
    }
    Ok(json!({"reports": reports, "more": more}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_helpers_http::{additions_store, handler, request};
    use std::fs;

    #[test]
    fn discovers_reports_without_building_them_including_work_locally() {
        let _serial = crate::test_helpers::serial();
        let store = additions_store(false);
        store.conn().unwrap().execute_batch(
            "INSERT INTO jobs (id, title, project, kind, status, created_at, finished_at) VALUES
             ('job-ready', 'Ready', 'one', 'test', 'done', '2026-09-01T00:00:00Z', '2026-09-05T00:00:00Z'),
             ('job-nothing', 'Nothing left', 'one', 'test', 'done', '2026-09-01T00:00:00Z', '2026-09-08T00:00:00Z'),
             ('job-early', 'Early', 'one', 'test', 'running', '2026-09-03T00:00:00Z', ''),
             ('job-empty', 'Empty', 'one', 'test', 'running', '2026-09-07T00:00:00Z', '');
             INSERT INTO runs (id, job_id, agent, project, started_at, commits) VALUES
             ('run-ready', 'job-ready', 'ada', 'one', '2026-09-01T00:00:00Z', 1),
             ('run-nothing', 'job-nothing', 'ada', 'one', '2026-09-01T00:00:00Z', 0);
             INSERT INTO conversations (id, title, project, mode, status, created_at, updated_at) VALUES
             ('chat-old', 'Old', 'one', 'code', 'archived', '2026-09-01T00:00:00Z', '2026-09-04T00:00:00Z'),
             ('chat-talk', 'Only talked', 'one', 'code', 'closed', '2026-09-01T00:00:00Z', '2026-09-09T00:00:00Z'),
             ('chat-early', 'Early chat', 'two', 'code', 'idle', '2026-09-01T00:00:00Z', '2026-09-02T00:00:00Z'),
             ('chat.private', 'Private', '', 'work', 'archived', '2026-09-01T00:00:00Z', '2026-09-06T00:00:00Z');",
        ).unwrap();
        let job = artifacts::job_artifacts_dir(&store.home, "job-early");
        let chat = conversation::artifacts_dir(&store.home, "chat-early");
        fs::create_dir_all(&job).unwrap();
        fs::write(job.join(report::MANIFEST), r#"{"title":"Early"}"#).unwrap();
        fs::create_dir_all(&chat).unwrap();
        fs::write(chat.join(report::PAGE), "Early page").unwrap();
        hive_bus::emit(
            &store,
            "daemon",
            "land.pr",
            "one",
            json!({"conversation": "chat-old", "number": 4}),
        )
        .unwrap();
        let private = conversation::artifacts_dir(&store.home, "chat.private");
        fs::create_dir_all(&private).unwrap();
        fs::write(private.join("budget.csv"), "a,b").unwrap();
        // A page Hive built before this rule keeps no empty report alive.
        let nothing = artifacts::job_artifacts_dir(&store.home, "job-nothing");
        work_report::job(&store, "job-nothing", &nothing).unwrap();
        assert!(nothing.join(report::PAGE).is_file());
        let h = handler(&store);
        let root = "/api/v1/artifact-reports";
        let (status, _, raw) = request(h.clone(), "GET", root, "", &[("Host", "remote.example")]);
        assert_eq!(status, 403, "{raw}");
        assert!(!raw.contains("chat.private"));
        for name in [report::PAGE, report::MANIFEST] {
            let path = format!("/api/v1/chat/chat.private/artifacts/{name}");
            let (status, _, raw) =
                request(h.clone(), "GET", &path, "", &[("Host", "remote.example")]);
            assert_eq!(status, 403, "{path}: {raw}");
        }
        assert!(!private.join(report::PAGE).exists());
        let (status, body, raw) = request(h.clone(), "GET", root, "", &[]);
        assert_eq!(status, 200, "{raw}");
        assert_eq!(body["more"], false);
        let reports = body["reports"].as_array().unwrap();
        assert_eq!(
            reports
                .iter()
                .map(|r| r["id"].as_str().unwrap())
                .collect::<Vec<_>>(),
            [
                "chat.private",
                "job-ready",
                "chat-old",
                "job-early",
                "chat-early"
            ]
        );
        assert_eq!(
            reports[1],
            json!({"id":"job-ready", "kind":"report", "title":"Ready", "project":"one", "updated_at":"2026-09-05T00:00:00Z", "source":"jobs"})
        );
        assert!(!artifacts::job_artifacts_dir(&store.home, "job-ready").exists());
        assert!(!conversation::artifacts_dir(&store.home, "chat-old").exists());
        assert!(!job.join(report::PAGE).exists());
        assert_eq!(
            fs::read_to_string(chat.join(report::PAGE)).unwrap(),
            "Early page"
        );
        for report in reports {
            let path = format!(
                "/api/v1/{}/{}/artifacts/report.html",
                report["source"].as_str().unwrap(),
                report["id"].as_str().unwrap()
            );
            let (status, _, raw) = request(h.clone(), "GET", &path, "", &[]);
            assert_eq!(status, 200, "{path}: {raw}");
            assert!(raw.contains("Built by Hive"), "{path}");
        }
        let (status, body, raw) = request(
            h.clone(),
            "GET",
            "/api/v1/jobs/job-nothing/artifacts",
            "",
            &[],
        );
        assert_eq!(status, 200, "{raw}");
        assert_eq!(body["artifacts"], json!([]), "the empty page is not shown");
        let path = "/api/v1/chat/chat-talk/artifacts/report.html";
        let (status, _, raw) = request(h, "GET", path, "", &[]);
        assert_eq!(status, 404, "a session that only talked has none: {raw}");
        assert!(!conversation::artifacts_dir(&store.home, "chat-talk").exists());
    }

    #[test]
    fn one_report_per_schedule_with_paginated_history_and_lookup_by_old_id() {
        let _serial = crate::test_helpers::serial();
        let store = additions_store(false);
        store.conn().unwrap().execute_batch(
            "INSERT INTO schedules (id, project, title, every_minutes, next_at, created_by, created_at, updated_at)
             VALUES ('SCHED-007', 'one', 'Azure costs', 360, '', 'human', '', '');
             INSERT INTO jobs (id, title, project, kind, source, status, created_at) VALUES
             ('job-pending', 'Run', 'one', 'task', 'schedule:SCHED-007', 'running', '2026-09-06T18:00:00Z'),
             ('job-quiet', 'Run', 'one', 'task', 'schedule:SCHED-007', 'done', '2026-09-06T15:00:00Z'),
             ('job-new', 'Run', 'one', 'task', 'schedule:SCHED-007', 'done', '2026-09-06T12:00:00Z'),
             ('job-old', 'Run', 'one', 'task', 'schedule:SCHED-007', 'done', '2026-09-06T06:00:00Z'),
             ('job-other', 'Different schedule', 'two', 'task', 'schedule:SCHED-007', 'done', '2026-09-06T00:00:00Z');
             INSERT INTO runs (id, job_id, agent, project, started_at, commits)
             SELECT 'run-' || id, id, 'ada', project, created_at, 1 FROM jobs
             WHERE id IN ('job-new', 'job-old', 'job-other');",
        ).unwrap();
        let h = handler(&store);
        let get = |query: &str| {
            let (status, body, raw) = request(
                h.clone(),
                "GET",
                &format!("/api/v1/artifact-reports?{query}"),
                "",
                &[],
            );
            assert_eq!(status, 200, "{raw}");
            body
        };
        let listing = get("");
        assert_eq!(listing["reports"].as_array().unwrap().len(), 2);
        assert_eq!(
            listing["reports"][0],
            json!({
                "id":"job-new", "kind":"report", "source":"jobs", "project":"one",
                "title":"Azure costs", "schedule":"schedule:SCHED-007", "updated_at":"2026-09-06T12:00:00Z"
            })
        );
        assert_eq!(listing["reports"][1]["title"], "Different schedule");
        assert_eq!(get("q=Azure&limit=1")["more"], false);
        assert_eq!(get("q=job-old")["reports"][0]["id"], "job-old");
        let history = "project=one&schedule=schedule%3ASCHED-007&limit=1";
        let first = get(history);
        assert_eq!(first["reports"][0], listing["reports"][0]);
        assert_eq!(first["more"], true);
        let second = get(&format!("{history}&offset=1"));
        assert_eq!(second["reports"][0]["id"], "job-old");
        assert_eq!(second["more"], false);
        assert!(!artifacts::job_artifacts_dir(&store.home, "job-new").exists());
    }

    #[test]
    fn pages_after_search_and_project_scope_with_stable_ties() {
        let _serial = crate::test_helpers::serial();
        let store = additions_store(false);
        store
            .conn()
            .unwrap()
            .execute_batch(
                "INSERT INTO jobs (id, title, project, kind, status, created_at) VALUES
             ('job-a', 'Résumé', 'one', 'test', 'failed', '2026-09-05T00:00:00Z'),
             ('job-b', 'Other', 'one', 'test', 'queued', '2026-09-05T00:00:00Z'),
             ('job-c', 'Résumé', 'one', 'test', 'cancelled', '2026-09-05T00:00:00Z'),
             ('job-d', 'Other', 'two', 'test', 'done', '2026-09-06T00:00:00Z');
             INSERT INTO runs (id, job_id, agent, project, started_at, commits)
             SELECT 'run-' || id, id, 'ada', project, created_at, 1 FROM jobs;",
            )
            .unwrap();
        let mut h = handler(&store);
        h.project = "one".into();
        let get = |query: &str| {
            request(
                h.clone(),
                "GET",
                &format!("/api/v1/artifact-reports?{query}"),
                "",
                &[],
            )
        };
        let (status, first, raw) = get("limit=1&q=RÉSUMÉ");
        assert_eq!(status, 200, "{raw}");
        assert_eq!(first["reports"].as_array().unwrap().len(), 1);
        assert_eq!(first["reports"][0]["id"], "job-c");
        assert_eq!(first["more"], true);
        let (_, second, _) = get("limit=1&offset=1&q=ONE");
        assert_eq!(second["reports"][0]["id"], "job-a");
        assert_eq!(second["more"], false);
        assert_eq!(get("q=JOB-A").1["reports"], second["reports"]);
        assert_eq!(get("project=two&q=job-d").1["reports"], json!([]));
        assert_eq!(get("offset=2").1["reports"], json!([]));
        assert_eq!(get("offset=-1").0, 400);
        assert_eq!(get("limit=101").0, 400);
    }
}
