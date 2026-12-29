use chrono::{DateTime, Duration, Utc};
use rusqlite::{OptionalExtension, params};
use serde_json::Value;

use crate::util::Row;

#[derive(Debug, Clone)]
struct Landing {
    seq: i64,
    at: String,
    detail: Value,
    sha: String,
    job: String,
    project: String,
}

/// Landings measured in one maintenance pass. The first pass after this
/// feature lands finds every improver landing of the last two weeks due at
/// once; draining them a few per pass keeps the board readable.
const OUTCOMES_PER_PASS: usize = 5;

struct ThreadTarget<'a> {
    area: &'a str,
    thread: &'a str,
}

pub(crate) fn tend_landing_outcomes(
    s: &hive_store::Store,
    projects: &[Row],
    now: String,
    actor: String,
) -> Vec<String> {
    let hours = s
        .setting("evolve.outcome_hours", "24")
        .parse::<i64>()
        .unwrap_or(24)
        .max(1);
    let due_before = match offset_hours(&now, -hours) {
        Ok(v) => v,
        Err(err) => {
            return vec![format!(
                "landing outcome: evolve.outcome_hours {hours} before {now}: {err}"
            )];
        }
    };
    let since = match offset_hours(&now, -(24 * 14)) {
        Ok(v) => v,
        Err(err) => return vec![format!("landing outcome: invalid horizon {now}: {err}")],
    };
    let mut lines = Vec::new();
    for project in projects.iter().filter(|p| p.int("brain") == 1) {
        match due_landings(s, &project.str("slug"), &since, &due_before) {
            Ok(landings) => {
                for landing in landings.into_iter().take(OUTCOMES_PER_PASS) {
                    match measure_landing(s, &landing, hours, &now, &actor) {
                        Ok(line) => lines.push(line),
                        Err(err) => lines.push(format!(
                            "landing outcome: {} failed: {err}",
                            landing_label(&landing)
                        )),
                    }
                }
            }
            Err(err) => lines.push(format!(
                "landing outcome: {} scan failed: {err}",
                project.str("slug")
            )),
        }
    }
    lines
}

/// The improver landings at least `evolve.outcome_hours` old and not yet
/// measured: a branch landed on this machine (`land.landed`, which names its
/// `sha`, `job` and `code_delivery`) or a pull request merged on the forge
/// (`land.merged`). The daemon has written only the second since delivery
/// moved to pull requests (4 November); a merge names its jobs under `jobs`
/// and carries no changed files, which the runner gathers afterwards into a
/// `land.evidence` naming the merge. A merge whose evidence is not written
/// yet is left for a later pass, never measured as touching nothing.
fn due_landings(
    s: &hive_store::Store,
    project: &str,
    since: &str,
    due_before: &str,
) -> anyhow::Result<Vec<Landing>> {
    let conn = s.conn()?;
    let mut stmt = conn.prepare(
        r#"SELECT e.seq, e.at, e.action, e.detail
		FROM events e
		WHERE e.action IN ('land.landed', 'land.merged')
		AND e.at >= ?1 AND e.at <= ?2
		AND json_valid(e.detail) AND json_extract(e.detail, '$.project') = ?3
		AND NOT EXISTS (
			SELECT 1 FROM events m
			WHERE m.action = 'land.measured'
			AND (
				json_extract(m.detail, '$.landing_event') = e.seq
				OR (json_extract(e.detail, '$.sha') IS NOT NULL
					AND json_extract(m.detail, '$.sha') = json_extract(e.detail, '$.sha'))
			)
		)
		ORDER BY e.at, e.seq"#,
    )?;
    let mut rows = stmt.query(params![since, due_before, project])?;
    let mut out = Vec::new();
    while let Some(row) = rows.next()? {
        let seq: i64 = row.get(0)?;
        let at: String = row.get(1)?;
        let action: String = row.get(2)?;
        let detail_text: String = row.get(3)?;
        let mut detail: Value = serde_json::from_str(&detail_text).unwrap_or_default();
        if action == "land.merged" && detail.get("code_delivery").is_none() {
            let Some(evidence) = merge_evidence(&conn, project, seq, &detail)? else {
                continue;
            };
            if let Some(obj) = detail.as_object_mut() {
                for key in ["code_delivery", "sha"] {
                    if let Some(v) = evidence.get(key).filter(|v| !v.is_null()) {
                        obj.insert(key.to_string(), v.clone());
                    }
                }
            }
        }
        if !touches_improver(&detail) {
            continue;
        }
        let sha = str_field(&detail, "sha");
        let mut job = str_field(&detail, "job");
        if job.is_empty() {
            job = detail
                .pointer("/jobs/0")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
        }
        out.push(Landing {
            seq,
            at,
            sha,
            job,
            project: project.to_string(),
            detail,
        });
    }
    Ok(out)
}

/// The newest `land.evidence` written for the `land.merged` at `merged_seq`
/// - named by its `merged_seq`, or by the project and pull request number
///   (`crates/hive-hub/src/reports.rs` reads it the same way) - or `None`
///   while the runner has not gathered the merge's changed files yet.
fn merge_evidence(
    conn: &rusqlite::Connection,
    project: &str,
    merged_seq: i64,
    merged: &Value,
) -> anyhow::Result<Option<Value>> {
    let number = merged.get("number").and_then(Value::as_i64).unwrap_or(0);
    let raw: Option<String> = conn
        .query_row(
            "SELECT detail FROM events WHERE action = ?1 AND subject = ?2 AND json_valid(detail)
             AND (json_extract(detail, '$.merged_seq') = ?3
                  OR (?4 > 0 AND json_extract(detail, '$.number') = ?4 AND seq > ?3))
             ORDER BY seq DESC LIMIT 1",
            params![
                hive_codedelivery::MERGE_EVIDENCE_ACTION,
                project,
                merged_seq,
                number
            ],
            |r| r.get(0),
        )
        .optional()?;
    Ok(raw.and_then(|raw| serde_json::from_str(&raw).ok()))
}

fn str_field(detail: &Value, key: &str) -> String {
    detail
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

fn measure_landing(
    s: &hive_store::Store,
    landing: &Landing,
    hours: i64,
    now: &str,
    actor: &str,
) -> anyhow::Result<String> {
    let outcome = hive_evolve::outcome::outcome_for(s, &landing.at, hours)?;
    let regressed = hive_evolve::outcome::regressed(&outcome);
    let (area, thread, on_post) = landing_thread(s, &landing.project, &landing.job)?;
    let short = short_sha(&landing.sha);
    let summary = crate::util::trunc(
        &format!(
            "Outcome of {short} after {hours}h: landings/worker-h {:.2} -> {:.2}{}, first pass {:.0}% -> {:.0}%, lead {:.0} -> {:.0} min",
            outcome.before.landings_per_hour,
            outcome.after.landings_per_hour,
            hive_evolve::outcome::format_delta_pct(outcome.landings_per_hour_delta_pct),
            outcome.before.first_pass_pct,
            outcome.after.first_pass_pct,
            outcome.before.lead_minutes_median,
            outcome.after.lead_minutes_median
        ),
        240,
    );
    let mut body = hive_evolve::outcome::outcome_lines(&outcome).join("\n");
    body.push_str(&format!(
        "\n\nMeasured across all projects; windows of {hours} h either side of the landing."
    ));
    crate::board::create_post(
        s,
        now.to_string(),
        crate::board::PostOpts {
            kind: "result".into(),
            project: landing.project.clone(),
            area: area.clone(),
            thread: thread.clone(),
            summary,
            body,
            agent: crate::board::actor_agent(s, actor.to_string()),
            on: on_post.clone(),
            resolution: "proceeded".into(),
            date: now.to_string(),
            ..Default::default()
        },
    )?;
    if regressed {
        post_revert_suggestion(
            s,
            landing,
            &outcome,
            hours,
            now,
            actor,
            ThreadTarget {
                area: &area,
                thread: &thread,
            },
        )?;
    }
    s.event(
        actor,
        "land.measured",
        landing_subject(landing).as_str(),
        serde_json::json!({
            "landing_event": landing.seq,
            "sha": landing.sha,
            "job": landing.job,
            "project": landing.project,
            "hours": hours,
            "before": outcome.before,
            "after": outcome.after,
            "regressed": regressed,
        }),
    )?;
    Ok(format!(
        "landing outcome: {short} landings/h {:.2}->{:.2}{}",
        outcome.before.landings_per_hour,
        outcome.after.landings_per_hour,
        hive_evolve::outcome::format_delta_pct(outcome.landings_per_hour_delta_pct)
    ))
}

fn post_revert_suggestion(
    s: &hive_store::Store,
    landing: &Landing,
    outcome: &hive_evolve::outcome::Outcome,
    hours: i64,
    now: &str,
    actor: &str,
    target: ThreadTarget<'_>,
) -> anyhow::Result<()> {
    let file_class = first_improver_path(&landing.detail).unwrap_or("crates/hive-runner/");
    let short = short_sha(&landing.sha);
    let body = format!(
        "Class: operating-layer; File: {file_class}; Variable: revert landing {}; Hypothesis: restoring the previous improver state recovers landings per worker-hour from {:.2} toward {:.2}; Tier: 1; Signal: land.measured event {}\n\nEvidence: after {hours} h, landings per worker-hour fell {:.2} -> {:.2}{}, with {} attempt(s) before and {} attempt(s) after. The daemon should not revert automatically; this card asks the normal loop to evaluate a revert.",
        landing.sha,
        outcome.after.landings_per_hour,
        outcome.before.landings_per_hour,
        landing.seq,
        outcome.before.landings_per_hour,
        outcome.after.landings_per_hour,
        hive_evolve::outcome::format_delta_pct(outcome.landings_per_hour_delta_pct),
        outcome.before.attempts,
        outcome.after.attempts,
    );
    crate::board::create_post(
        s,
        now.to_string(),
        crate::board::PostOpts {
            kind: "suggestion".into(),
            project: landing.project.clone(),
            area: target.area.to_string(),
            thread: target.thread.to_string(),
            summary: crate::util::trunc(
                &format!("Consider reverting {short}: landing throughput regressed"),
                240,
            ),
            body,
            agent: crate::board::actor_agent(s, actor.to_string()),
            date: now.to_string(),
            ..Default::default()
        },
    )?;
    Ok(())
}

fn landing_thread(
    s: &hive_store::Store,
    _project: &str,
    job: &str,
) -> anyhow::Result<(String, String, String)> {
    if !job.is_empty() {
        let conn = s.conn()?;
        let source: String = conn
            .query_row("SELECT source FROM jobs WHERE id = ?", params![job], |r| {
                r.get(0)
            })
            .unwrap_or_default();
        if let Some(post_id) = source.strip_prefix("suggestion:") {
            let post = crate::board::post_row(&conn, post_id.to_string());
            if !post.0.is_empty() {
                return Ok((post.str("area"), post.str("thread"), post_id.to_string()));
            }
        }
    }
    Ok((
        "evolution".to_string(),
        "landing-outcomes".to_string(),
        String::new(),
    ))
}

fn touches_improver(detail: &Value) -> bool {
    first_improver_path(detail).is_some()
}

fn first_improver_path(detail: &Value) -> Option<&str> {
    detail
        .pointer("/code_delivery/code_paths")
        .and_then(Value::as_array)?
        .iter()
        .filter_map(Value::as_str)
        .find(|p| hive_evolve::report::is_improver_path(p))
}

fn offset_hours(at: &str, hours: i64) -> anyhow::Result<String> {
    let at = DateTime::parse_from_rfc3339(at)?.with_timezone(&Utc);
    let moved = Duration::try_hours(hours)
        .and_then(|d| at.checked_add_signed(d))
        .ok_or_else(|| anyhow::anyhow!("{hours} hours is out of range"))?;
    Ok(moved.format("%Y-%m-%dT%H:%M:%SZ").to_string())
}

fn short_sha(sha: &str) -> String {
    if sha.len() >= 12 {
        sha[..12].to_string()
    } else if sha.is_empty() {
        "unknown".to_string()
    } else {
        sha.to_string()
    }
}

fn landing_subject(landing: &Landing) -> String {
    if !landing.sha.is_empty() {
        landing.sha.clone()
    } else {
        landing.job.clone()
    }
}

fn landing_label(landing: &Landing) -> String {
    let label = landing_subject(landing);
    if label.is_empty() {
        format!("event {}", landing.seq)
    } else {
        label
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_helpers::{count, new_bare_repo, serial};
    use crate::util::{event_at, exec1, must_rows};

    const LANDING_AT: &str = "2026-09-04T10:00:00Z";
    const NOW: &str = "2026-09-05T11:00:00Z";

    fn brain_store() -> (crate::test_helpers::TestStore, Row) {
        let s = crate::test_helpers::new_store();
        let _ = new_bare_repo(&s);
        let conn = s.conn().unwrap();
        exec1(
            &conn,
            "UPDATE projects SET brain = 1 WHERE slug = 'proj'",
            &[],
        );
        let project = crate::board::project_by_slug(&conn, "proj".into());
        drop(conn);
        (s, project)
    }

    fn suggestion_job(s: &hive_store::Store) -> String {
        let post = crate::board::create_post(
            s,
            LANDING_AT.to_string(),
            crate::board::PostOpts {
                kind: "suggestion".into(),
                project: "proj".into(),
                area: "evolution".into(),
                thread: "loop".into(),
                summary: "Improve runner".into(),
                body: "Class: operating-layer; File: crates/hive-runner/src/lib.rs; Variable: tune; Hypothesis: better; Tier: 1; Signal: test".into(),
                agent: crate::board::actor_agent(s, "tester".into()),
                date: LANDING_AT.into(),
                ..Default::default()
            },
        )
        .unwrap();
        let job = "job-outcome";
        let conn = s.conn().unwrap();
        exec1(
            &conn,
            "INSERT INTO jobs (id, project, kind, title, brief, source, status, created_at, finished_at) VALUES (?, 'proj', 'improve', 'Improve runner', '', ?, 'done', ?, ?)",
            &[
                &job,
                &format!("suggestion:{}", post.str("id")),
                &LANDING_AT,
                &LANDING_AT,
            ],
        );
        job.to_string()
    }

    fn run_row(s: &hive_store::Store, id: &str, job: &str, at: &str, seconds: f64) {
        let conn = s.conn().unwrap();
        exec1(
            &conn,
            "INSERT INTO runs (id, job_id, agent, project, started_at, finished_at, status, seconds, commits) VALUES (?, ?, 'agent', 'proj', ?, ?, 'done', ?, 1)",
            &[&id, &job, &at, &at, &seconds],
        );
    }

    fn landing(s: &hive_store::Store, at: &str, job: &str, paths: Vec<&str>) {
        let conn = s.conn().unwrap();
        event_at(
            &conn,
            at,
            "daemon",
            "land.landed",
            job,
            serde_json::json!({
                "project": "proj",
                "job": job,
                "sha": "1234567890abcdef1234567890abcdef12345678",
                "code_delivery": {"code_paths": paths},
            }),
        );
    }

    #[test]
    fn due_improver_landing_posts_result_once() {
        let _serial = serial();
        let (s, project) = brain_store();
        let job = suggestion_job(&s);
        run_row(&s, "run-before", &job, "2026-09-04T09:00:00Z", 3600.0);
        run_row(&s, "run-after", &job, "2026-09-04T11:00:00Z", 3600.0);
        landing(&s, LANDING_AT, &job, vec!["crates/hive-runner/src/lib.rs"]);

        let lines = tend_landing_outcomes(
            &s,
            std::slice::from_ref(&project),
            NOW.into(),
            "daemon".into(),
        );
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert_eq!(
            count(
                &s,
                "SELECT COUNT(*) AS n FROM events WHERE action = 'land.measured'",
                &[]
            ),
            1
        );
        let posts = must_rows(
            &s.conn().unwrap(),
            "SELECT * FROM posts WHERE kind = 'result'",
            &[],
        );
        assert_eq!(posts.len(), 1, "{posts:?}");
        assert_eq!(posts[0].str("area"), "evolution");
        assert_eq!(posts[0].str("thread"), "loop");
        assert_eq!(posts[0].str("resolution"), "proceeded");

        let again = tend_landing_outcomes(&s, &[project], NOW.into(), "daemon".into());
        assert!(again.is_empty(), "{again:?}");
        assert_eq!(
            count(
                &s,
                "SELECT COUNT(*) AS n FROM events WHERE action = 'land.measured'",
                &[]
            ),
            1
        );
    }

    /// A pull request merged on the forge: `land.merged` names its jobs
    /// under `jobs` and no files; returns the event's seq.
    fn merged(s: &hive_store::Store, at: &str, job: &str, number: i64) -> i64 {
        let conn = s.conn().unwrap();
        event_at(
            &conn,
            at,
            "daemon",
            "land.merged",
            "proj",
            serde_json::json!({
                "project": "proj",
                "kind": "job",
                "number": number,
                "jobs": [job],
                "base": "main",
            }),
        );
        conn.query_row(
            "SELECT MAX(seq) FROM events WHERE action = 'land.merged'",
            [],
            |r| r.get(0),
        )
        .unwrap()
    }

    /// The changed files the runner gathers after a merge (`land.evidence`).
    fn merge_evidence_event(
        s: &hive_store::Store,
        at: &str,
        merged_seq: i64,
        number: i64,
        paths: Vec<&str>,
    ) {
        let conn = s.conn().unwrap();
        event_at(
            &conn,
            at,
            "daemon",
            hive_codedelivery::MERGE_EVIDENCE_ACTION,
            "proj",
            serde_json::json!({
                "project": "proj",
                "number": number,
                "merged_seq": merged_seq,
                "sha": "abcdef1234567890abcdef1234567890abcdef12",
                "code_delivery": {"evidence": "recorded", "code_paths": paths},
            }),
        );
    }

    #[test]
    fn merged_pull_request_of_an_improver_path_is_due_once_its_evidence_is_written() {
        let _serial = serial();
        let (s, project) = brain_store();
        let job = suggestion_job(&s);
        let seq = merged(&s, LANDING_AT, &job, 42);

        // The runner has not gathered the merge's changed files yet: the
        // merge waits, it is not measured as touching nothing.
        let due = due_landings(&s, "proj", "2026-08-01T00:00:00Z", NOW).unwrap();
        assert!(due.is_empty(), "{due:?}");
        let lines = tend_landing_outcomes(
            &s,
            std::slice::from_ref(&project),
            NOW.into(),
            "daemon".into(),
        );
        assert!(lines.is_empty(), "{lines:?}");

        merge_evidence_event(
            &s,
            "2026-09-04T10:05:00Z",
            seq,
            42,
            vec!["crates/hive-runner/src/lib.rs"],
        );
        let due = due_landings(&s, "proj", "2026-08-01T00:00:00Z", NOW).unwrap();
        assert_eq!(due.len(), 1, "{due:?}");
        assert_eq!(due[0].seq, seq);
        assert_eq!(due[0].job, job);
        assert_eq!(due[0].sha, "abcdef1234567890abcdef1234567890abcdef12");

        let lines = tend_landing_outcomes(
            &s,
            std::slice::from_ref(&project),
            NOW.into(),
            "daemon".into(),
        );
        assert_eq!(lines.len(), 1, "{lines:?}");
        let measured = must_rows(
            &s.conn().unwrap(),
            "SELECT detail FROM events WHERE action = 'land.measured'",
            &[],
        );
        assert_eq!(measured.len(), 1, "{measured:?}");
        let detail: Value = serde_json::from_str(&measured[0].str("detail")).unwrap();
        assert_eq!(detail["landing_event"], seq);
        assert_eq!(detail["job"], job.as_str());
        // The result goes on the suggestion thread of the job under `jobs`.
        let posts = must_rows(
            &s.conn().unwrap(),
            "SELECT * FROM posts WHERE kind = 'result'",
            &[],
        );
        assert_eq!(posts.len(), 1, "{posts:?}");
        assert_eq!(posts[0].str("thread"), "loop");

        let again = tend_landing_outcomes(&s, &[project], NOW.into(), "daemon".into());
        assert!(again.is_empty(), "{again:?}");
    }

    #[test]
    fn merged_pull_request_outside_the_improver_is_ignored() {
        let _serial = serial();
        let (s, project) = brain_store();
        let job = suggestion_job(&s);
        let seq = merged(&s, LANDING_AT, &job, 43);
        merge_evidence_event(&s, "2026-09-04T10:05:00Z", seq, 43, vec!["web/app.tsx"]);
        let lines = tend_landing_outcomes(&s, &[project], NOW.into(), "daemon".into());
        assert!(lines.is_empty(), "{lines:?}");
        assert_eq!(
            count(
                &s,
                "SELECT COUNT(*) AS n FROM events WHERE action = 'land.measured'",
                &[]
            ),
            0
        );
    }

    #[test]
    fn non_improver_landing_is_ignored() {
        let _serial = serial();
        let (s, project) = brain_store();
        let job = suggestion_job(&s);
        landing(&s, LANDING_AT, &job, vec!["web/app.tsx"]);
        let lines = tend_landing_outcomes(&s, &[project], NOW.into(), "daemon".into());
        assert!(lines.is_empty(), "{lines:?}");
        assert_eq!(
            count(
                &s,
                "SELECT COUNT(*) AS n FROM events WHERE action = 'land.measured'",
                &[]
            ),
            0
        );
    }

    #[test]
    fn young_landing_waits_for_threshold() {
        let _serial = serial();
        let (s, project) = brain_store();
        let job = suggestion_job(&s);
        landing(
            &s,
            "2026-09-05T10:30:00Z",
            &job,
            vec!["crates/hive-runner/src/lib.rs"],
        );
        let lines = tend_landing_outcomes(&s, &[project], NOW.into(), "daemon".into());
        assert!(lines.is_empty(), "{lines:?}");
    }

    /// Hours past what a duration holds, and hours a duration holds but the
    /// calendar does not: both once stopped the pass with a panic.
    #[test]
    fn a_huge_outcome_hours_is_one_plain_line() {
        let _serial = serial();
        let (s, project) = brain_store();
        let job = suggestion_job(&s);
        landing(&s, LANDING_AT, &job, vec!["crates/hive-runner/src/lib.rs"]);
        for hours in ["9223372036854775807", "9000000000"] {
            s.set_setting("human", "evolve.outcome_hours", hours)
                .unwrap();
            let lines = tend_landing_outcomes(
                &s,
                std::slice::from_ref(&project),
                NOW.into(),
                "daemon".into(),
            );
            assert_eq!(lines.len(), 1, "{lines:?}");
            assert!(
                lines[0].contains("evolve.outcome_hours")
                    && lines[0].contains(hours)
                    && lines[0].contains("out of range"),
                "{lines:?}"
            );
        }
        assert_eq!(
            count(
                &s,
                "SELECT COUNT(*) AS n FROM events WHERE action = 'land.measured'",
                &[]
            ),
            0
        );
    }

    #[test]
    fn offset_hours_counts_both_ways() {
        assert_eq!(offset_hours(NOW, -24).unwrap(), "2026-09-04T11:00:00Z");
        assert_eq!(offset_hours(NOW, 2).unwrap(), "2026-09-05T13:00:00Z");
        assert!(offset_hours("yesterday", 1).is_err());
        assert!(offset_hours(NOW, i64::MIN).is_err());
        assert!(offset_hours(NOW, i64::MAX).is_err());
    }

    #[test]
    fn regression_posts_revert_suggestion() {
        let _serial = serial();
        let (s, project) = brain_store();
        let job = suggestion_job(&s);
        for i in 0..10 {
            let id = format!("before-{i}");
            let conn = s.conn().unwrap();
            exec1(
                &conn,
                "INSERT INTO jobs (id, project, kind, title, status, created_at, finished_at) VALUES (?, 'proj', 'improve', 'Before', 'done', '2026-09-04T08:00:00Z', '2026-09-04T09:00:00Z')",
                &[&id],
            );
            drop(conn);
            run_row(
                &s,
                &format!("run-{id}"),
                &id,
                "2026-09-04T09:00:00Z",
                3600.0,
            );
            let conn = s.conn().unwrap();
            event_at(
                &conn,
                "2026-09-04T09:30:00Z",
                "daemon",
                "land.landed",
                &id,
                serde_json::json!({"project": "proj", "job": id, "sha": format!("before{i}"), "code_delivery": {"code_paths": ["README.md"]}}),
            );
        }
        for i in 0..9 {
            let conn = s.conn().unwrap();
            event_at(
                &conn,
                "2026-09-04T11:00:00Z",
                "daemon",
                "land.failed-verify",
                &format!("after-failed-{i}"),
                serde_json::json!({"project": "proj", "job": format!("after-failed-{i}")}),
            );
        }
        for i in 0..10 {
            run_row(
                &s,
                &format!("run-after-{i}"),
                &job,
                "2026-09-04T11:00:00Z",
                3600.0,
            );
        }
        landing(&s, LANDING_AT, &job, vec!["crates/hive-runner/src/lib.rs"]);

        let lines = tend_landing_outcomes(&s, &[project], NOW.into(), "daemon".into());
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert_eq!(
            count(
                &s,
                "SELECT COUNT(*) AS n FROM posts WHERE kind = 'suggestion' AND summary LIKE 'Consider reverting%'",
                &[]
            ),
            1
        );
    }
}
