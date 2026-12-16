//! Delivery cohorts: the week closes in the report window, not necessarily
//! in the window in which the scorer kept the experiment.
use super::*;
use crate::archive::Archived;
use rusqlite::Connection;

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct SevenDayOutcomes {
    pub merged: i64,
    pub maturing: i64,
    pub mature: i64,
    /// Counts below are mature runs with positive evidence, not event totals.
    pub repair_recorded: i64,
    pub revert_recorded: i64,
    pub recurrence_recorded: i64,
    pub owner_intervention_recorded: i64,
    pub owner_unknown: i64,
    pub no_follow_up: i64,
}

impl SevenDayOutcomes {
    pub(super) fn line(&self) -> String {
        format!(
            "{} merged: {} maturing, {} mature ({} without follow-up); mature records: {} repair, {} revert, {} recurrence, {} owner intervention ({} unknown)",
            self.merged,
            self.maturing,
            self.mature,
            self.no_follow_up,
            self.repair_recorded,
            self.revert_recorded,
            self.recurrence_recorded,
            self.owner_intervention_recorded,
            self.owner_unknown,
        )
    }
}

pub(super) fn measure(
    conn: &Connection,
    project: &str,
    since: &str,
    now: &str,
    archive: &[Archived],
) -> Result<SevenDayOutcomes> {
    let mut counts = SevenDayOutcomes::default();
    let mut kept: BTreeMap<_, _> = archive
        .iter()
        .filter(|a| {
            a.kept && a.hypothesis != crate::api::BASELINE_HYPOTHESIS && !a.run_id.is_empty()
        })
        .map(|a| (a.run_id.as_str(), a))
        .collect();
    if kept.is_empty() {
        return Ok(counts);
    }
    let start = DateTime::parse_from_rfc3339(since)? - Duration::days(7);
    let start = start
        .with_timezone(&Utc)
        .to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    // One bounded pass over receipts. Match the actual experiment job, not
    // a similarly named branch, a new run of that job or a PR opening.
    let mut receipts = conn.prepare(
        "SELECT e.at, e.subject, e.detail, r.id FROM events e
         JOIN runs r ON r.id = json_extract(CASE WHEN json_valid(e.detail) THEN e.detail END, '$.run_id')
         JOIN jobs j ON j.id = r.job_id AND j.kind = 'experiment' AND j.project = r.project
         WHERE e.action IN ('land.landed', 'land.merged') AND e.at BETWEEN ?1 AND ?2
           AND r.project = ?3 AND json_valid(e.detail)
           AND json_extract(e.detail, '$.project') = r.project AND json_extract(e.detail, '$.job') = j.id
         ORDER BY e.at, e.seq",
    )?;
    let mut findings = conn.prepare(
        "SELECT summary FROM posts WHERE project = ? AND area = 'evolution' AND thread = 'seven-day'
         AND kind = 'finding' AND created_at >= ? AND created_at < ?",
    )?;
    let mut reverted = conn.prepare(
        "SELECT EXISTS(SELECT 1 FROM events WHERE action = ? AND subject = ? AND at >= ? AND at < ?
         AND json_valid(detail) AND json_extract(detail, '$.project') = ?)",
    )?;
    let mut rows = receipts.query(params![start, now, project])?;
    while let Some(row) = rows.next()? {
        let run: String = row.get(3)?;
        let Some(a) = kept.get(run.as_str()) else {
            continue;
        };
        let at: String = row.get(0)?;
        let subject: String = row.get(1)?;
        let d: serde_json::Value = serde_json::from_str(&row.get::<_, String>(2)?)?;
        if (subject != project && subject != a.branch)
            || d["archive"] != a.id
            || settlement(&d)
            || at < a.at
        {
            continue;
        }
        let Ok(delivered) = DateTime::parse_from_rfc3339(&at) else {
            continue;
        };
        let end = (delivered + Duration::days(7))
            .with_timezone(&Utc)
            .to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
        kept.remove(run.as_str()); // Only the first matching delivery starts the clock.
        counts.merged += 1;
        if end.as_str() > now {
            counts.maturing += 1;
            continue;
        }
        counts.mature += 1;
        let mut revert = match d["sha"].as_str().filter(|sha| !sha.is_empty()) {
            Some(sha) => reverted.query_row(
                params![hive_store::LAND_REVERTED, sha, at, end, project],
                |r| r.get::<_, bool>(0),
            )?,
            None => false,
        };
        let (mut repair, mut recurrence, mut owner) = (false, false, false);
        let mut posts = findings.query(params![project, at, end])?;
        while let Some(post) = posts.next()? {
            let summary: String = post.get(0)?;
            let mut words = summary.split_whitespace();
            if words.next() != Some(&run) {
                continue;
            }
            let (Some(kind), Some(_evidence)) = (words.next(), words.next()) else {
                continue;
            };
            match kind {
                "repair:" => repair = true,
                "revert:" => revert = true,
                "recurrence:" => recurrence = true,
                "owner-intervention:" => owner = true,
                _ => (),
            }
        }
        counts.repair_recorded += i64::from(repair);
        counts.revert_recorded += i64::from(revert);
        counts.recurrence_recorded += i64::from(recurrence);
        counts.owner_intervention_recorded += i64::from(owner);
        counts.owner_unknown += i64::from(!owner);
        counts.no_follow_up += i64::from(!(repair || revert || recurrence || owner));
    }
    Ok(counts)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_helpers_cycle::*;

    #[test]
    fn only_actual_delivery_starts_the_week_and_silence_is_unknown() {
        let _serial = crate::test_helpers::serial();
        let _guard = cycle_guard();
        let s = cycle_ready();
        crate::test_helpers::join_test_agent(&s, "card-writer");
        let job = report_job(&s, "experiment", "trial", "", "done", 1);
        let run = format!("run-{}", job.id);
        let archive = [Archived {
            id: "a".into(),
            run_id: run.clone(),
            kept: true,
            at: "2026-01-01T00:00:00Z".into(),
            ..Default::default()
        }];
        let conn = s.conn().unwrap();
        let report = |now| measure(&conn, "demo", "2026-01-05T00:00:00Z", now, &archive).unwrap();
        let insert = |at, id: &str, proof: &str, landed: &str| {
            let d = serde_json::json!({"project":"demo", "job":job.id, "run_id":id, "archive":proof, "landed":landed, "sha":"abcdef0"});
            conn.execute("INSERT INTO events(at, actor, action, subject, detail) VALUES (?, 'daemon', 'land.merged', 'demo', ?)", params![at, d.to_string()]).unwrap();
        };
        let early = "2026-01-01T00:00:00Z";
        let at = "2026-01-02T00:00:00Z";
        let end = "2026-01-09T00:00:00Z";
        insert(early, &run, "a", "base unchanged");
        insert(early, "another-run", "a", "");
        insert(early, &run, "other", "");
        assert_eq!(report(end).merged, 0);
        insert(at, &run, "a", "");
        insert(at, &run, "a", "");
        let pending = report("2026-01-08T23:59:59Z");
        assert_eq!((pending.maturing, pending.mature), (1, 0));
        let silent = report(end);
        assert_eq!(
            (
                silent.merged,
                silent.mature,
                silent.owner_unknown,
                silent.no_follow_up
            ),
            (1, 1, 1, 1)
        );

        for (id, time, who, evidence) in [
            ("p1", early, &run[..], "recurrence: #1"),
            ("p2", end, &run, "recurrence: #2"),
            ("p3", at, "another-run", "recurrence: #3"),
            ("p4", at, &run, "repair: #4"),
            ("p5", at, &run, "repair: #5"),
            ("p6", at, &run, "owner-intervention: approved #5"),
        ] {
            conn.execute("INSERT INTO posts(id, project, area, thread, kind, agent, date, summary, created_at)
                VALUES (?1, 'demo', 'evolution', 'seven-day', 'finding', 'human', ?2, ?3, ?2)", params![id, time, format!("{who} {evidence}")]).unwrap();
        }
        conn.execute("INSERT INTO events(at, actor, action, subject, detail) VALUES (?, 'daemon', 'land.reverted', 'abcdef0', '{\"project\":\"demo\"}')", [at]).unwrap();
        assert_eq!(
            report(end),
            SevenDayOutcomes {
                merged: 1,
                mature: 1,
                repair_recorded: 1,
                revert_recorded: 1,
                owner_intervention_recorded: 1,
                ..Default::default()
            }
        );
    }

    #[test]
    fn older_experiment_counts_do_not_invent_observations() {
        let old: Experiments =
            serde_json::from_str(r#"{"planned":1,"kept":1,"discarded":0,"cycles_total":1}"#)
                .unwrap();
        assert!(old.seven_day.is_none());
    }
}
