use anyhow::Result;
use chrono::{DateTime, Duration, Utc};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

mod outcomes;
pub use outcomes::SevenDayOutcomes;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Report {
    pub project: String,
    pub days: i64,
    pub since: String,
    pub now: String,
    #[serde(default, deserialize_with = "deserialize_status")]
    pub status: Option<crate::status::LoopStatus>,
    pub posts: Vec<KindCount>,
    pub suggestions: Funnel,
    pub card_jobs: CardJobCount,
    pub jobs: Vec<JobCount>,
    pub research: Research,
    pub landings: Landings,
    pub experiments: Experiments,
    pub owner: OwnerInbox,
    #[serde(default)]
    pub lineage: crate::lineage::LineageSummary,
    /// The improver's own numbers for the window and the window before it:
    /// the only place the report says whether the system got better at
    /// improving, not only how much it did.
    #[serde(default)]
    pub improver: Improver,
}

fn deserialize_status<'de, D>(
    deserializer: D,
) -> std::result::Result<Option<crate::status::LoopStatus>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let mut value = Option::<serde_json::Value>::deserialize(deserializer)?;
    let Some(serde_json::Value::Object(ref mut status)) = value else {
        return Ok(None);
    };
    if let Some(serde_json::Value::Object(planning)) = status.get_mut("planning") {
        for key in ["job", "query", "suggestion", "question"] {
            planning
                .entry(key)
                .or_insert_with(|| serde_json::Value::String(String::new()));
        }
    }
    serde_json::from_value(serde_json::Value::Object(status.clone()))
        .map(Some)
        .map_err(serde::de::Error::custom)
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Research {
    pub jobs: i64,
    pub suggestions: i64,
    pub cards: i64,
    pub votes: i64,
    pub findings: i64,
    pub answers: i64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct KindCount {
    pub kind: String,
    pub count: i64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Funnel {
    pub posted: i64,
    pub voted: i64,
    pub needs_votes: i64,
    pub eligible: i64,
    pub rejected: i64,
    pub carded: i64,
    pub built: i64,
    pub tried: i64,
    pub expired: i64,
    pub closed: i64,
    pub with_card: i64,
    pub in_scope: i64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct CardJobCount {
    pub queued: i64,
    pub carded: i64,
    pub no_card: i64,
    pub failed: i64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct JobCount {
    pub kind: String,
    pub done_changed: i64,
    pub done_unchanged: i64,
    pub failed: i64,
    pub cancelled: i64,
    pub open: i64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Landings {
    /// New deliveries only, including actual forge merges.
    pub landed: i64,
    /// Branches retired because their work was already on the base.
    #[serde(default)]
    pub settlements: i64,
    pub code_files: i64,
    pub docs_only: i64,
    pub pushed: i64,
    pub held: i64,
    pub conflict: i64,
    pub failed_verify: i64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Experiments {
    pub planned: i64,
    pub kept: i64,
    /// Disjoint subsets of kept; old rows without evidence need not be either.
    #[serde(default)]
    pub aggregate_wins: i64,
    #[serde(default)]
    pub card_only_wins: i64,
    /// Absent in older snapshots, not evidence of zero follow-up.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seven_day: Option<SevenDayOutcomes>,
    /// Historical name: all rows not kept, including ties.
    pub discarded: i64,
    #[serde(rename = "cycles_total")]
    pub cycles: i64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct OwnerInbox {
    /// Open stops now, not the number posted in the report window.
    pub stop_questions: i64,
    /// Other open owner-addressed questions, including those the lead can settle.
    pub questions: i64,
    /// Open measurements of unmet machine demand, not requests for a decision.
    #[serde(default)]
    pub capacity_notices: i64,
    /// Across all ask kinds, how many still need the owner's own decision.
    #[serde(default)]
    pub actionable: i64,
}

/// One window of the improver's productivity: what the loop delivered per
/// worker-hour, how much of it landed first time, how long it took, what it
/// cost the owner, and how often the improver itself changed meanwhile.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct ImproverWindow {
    pub since: String,
    /// Empty for the current window, which runs to the report's `now`.
    pub until: String,
    /// Hours of finished runs that started in the window.
    pub worker_hours: f64,
    pub landed: i64,
    /// Already delivered; not a landing or an attempt in this window.
    #[serde(default)]
    pub settlements: i64,
    /// Landings plus failed verifies plus conflicts: every time the daemon
    /// tried to land a branch.
    pub attempts: i64,
    pub landings_per_hour: f64,
    /// Landed share of attempts, in percent; 0 when nothing was attempted.
    pub first_pass_pct: f64,
    /// Median minutes from a job's creation to its landing.
    pub lead_minutes_median: f64,
    /// Owner questions raised in the window, even if answered since. Excludes
    /// capacity measurements and missing-card stops, not owner decisions.
    pub owner_asks: i64,
    #[serde(default)]
    pub capacity_notices: i64,
    /// All stops posted, including superseded and missing-card stops.
    #[serde(default)]
    pub stops_posted: i64,
    /// Landings whose code paths touch the improver (`IMPROVER_PREFIXES`).
    pub improver_landings: i64,
    /// Daemon rebuilds from the brain's commits; 0 for other projects.
    pub self_updates: i64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Improver {
    pub now: ImproverWindow,
    pub before: ImproverWindow,
}

/// Paths that decide what the agents do and how their work lands: the
/// planner, daemon, landing and harness, the loop, the model providers, the
/// board's rules and the ballot. A landing under one of these changed the
/// improver, so the window after it is the measurement of that change.
pub const IMPROVER_PREFIXES: &[&str] = &[
    "crates/hive-runner/",
    "crates/hive-evolve/",
    "crates/hive-harness/",
    "crates/hive-provider",
    "crates/hive-board/",
    "crates/hive-tally/",
    "crates/hive-tasks/",
    "crates/hive-goals",
];

pub fn is_improver_path(path: &str) -> bool {
    IMPROVER_PREFIXES.iter().any(|p| path.starts_with(p))
}

pub fn build_report(s: &hive_store::Store, project: &str, days: i64) -> Result<Report> {
    let days = if days <= 0 { 7 } else { days };
    let now = s.now();
    let at = DateTime::parse_from_rfc3339(&now)?;
    let since = (at.with_timezone(&Utc) - Duration::days(days))
        .format("%Y-%m-%dT%H:%M:%SZ")
        .to_string();
    let status = crate::status::status(s, project)?;
    let before_since = (at.with_timezone(&Utc) - Duration::days(2 * days))
        .format("%Y-%m-%dT%H:%M:%SZ")
        .to_string();
    let archive = crate::archive::list_archive(s, project)?;
    Ok(Report {
        project: project.to_string(),
        days,
        since: since.clone(),
        now: now.clone(),
        posts: post_counts(s, project, &since)?,
        suggestions: suggestion_funnel(s, project, &since, &status)?,
        card_jobs: card_job_counts(s, project, &since)?,
        jobs: job_counts(s, project, &since)?,
        research: research_counts(s, project, &since)?,
        landings: landing_counts(s, project, &since)?,
        experiments: experiment_counts(s, project, &since, &now, &status, &archive)?,
        owner: owner_inbox(s, project)?,
        lineage: crate::lineage::summary(&archive),
        improver: Improver {
            now: improver_window(s, project, &since, None)?,
            before: improver_window(s, project, &before_since, Some(&since))?,
        },
        status: Some(status),
    })
}

pub(crate) fn post_counts(
    s: &hive_store::Store,
    project: &str,
    since: &str,
) -> Result<Vec<KindCount>> {
    let conn = s.conn()?;
    let mut stmt = conn.prepare("SELECT kind, COUNT(*) FROM posts WHERE project = ? AND date >= ? GROUP BY kind ORDER BY COUNT(*) DESC, kind")?;
    let rows = stmt.query_map(params![project, since], |r| {
        Ok(KindCount {
            kind: r.get(0)?,
            count: r.get(1)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub(crate) fn suggestion_funnel(
    s: &hive_store::Store,
    project: &str,
    since: &str,
    status: &crate::status::LoopStatus,
) -> Result<Funnel> {
    let mut f = Funnel::default();
    let result = match hive_tally::compute(s, project, "", hive_tally::Thresholds::default()) {
        Ok(r) => r,
        Err(e) if e.downcast_ref::<hive_tally::ApplyError>().is_some() => return Ok(f),
        Err(e) => return Err(e),
    };
    let posts: BTreeMap<String, hive_tally::Post> = result
        .posts
        .iter()
        .map(|p| (p.id.clone(), p.clone()))
        .collect();
    for sg in result.suggestions {
        if sg.date.as_str() < since {
            continue;
        }
        f.posted += 1;
        if sg.voters > 0 {
            f.voted += 1;
        }
        match sg.status.as_str() {
            "needs votes" => f.needs_votes += 1,
            "eligible" => f.eligible += 1,
            "rejected" => f.rejected += 1,
            "carded" => f.carded += 1,
            "built" => f.built += 1,
            "tried" => f.tried += 1,
            "expired" => f.expired += 1,
            "closed" => f.closed += 1,
            _ => {}
        }
        if let Some(p) = posts.get(&sg.id) {
            let fields = crate::card::card_fields(&p.body);
            if !fields.get("file").cloned().unwrap_or_default().is_empty()
                && !fields
                    .get("variable")
                    .cloned()
                    .unwrap_or_default()
                    .is_empty()
            {
                f.with_card += 1;
            }
            if crate::card::make_card(s, p, status).is_ok() {
                f.in_scope += 1;
            }
        }
    }
    Ok(f)
}

pub(crate) fn card_job_counts(
    s: &hive_store::Store,
    project: &str,
    since: &str,
) -> Result<CardJobCount> {
    let mut c = CardJobCount::default();
    let conn = s.conn()?;
    let mut stmt = conn.prepare(
        r#"SELECT status, result FROM jobs WHERE project = ? AND kind = 'reflect' AND source LIKE 'suggestion:%'
		AND title LIKE ? AND created_at >= ?"#,
    )?;
    let mut rows = stmt.query(params![
        project,
        format!("{}%", crate::card_job::CARD_JOB_TITLE),
        since
    ])?;
    while let Some(row) = rows.next()? {
        let status: String = row.get(0)?;
        let result: String = row.get(1)?;
        if matches!(status.as_str(), "queued" | "waiting" | "leased" | "blocked") {
            c.queued += 1;
        } else if status == "done" && result.trim().to_ascii_lowercase().starts_with("no card") {
            c.no_card += 1;
        } else if status == "done" {
            c.carded += 1;
        } else {
            c.failed += 1;
        }
    }
    Ok(c)
}

pub(crate) const RESEARCH_JOB_SQL: &str = "(j.kind = 'reflect' AND j.source LIKE 'research:%')";

pub(crate) fn job_counts(
    s: &hive_store::Store,
    project: &str,
    since: &str,
) -> Result<Vec<JobCount>> {
    let conn = s.conn()?;
    let q = format!(
        r#"SELECT CASE WHEN {RESEARCH_JOB_SQL} THEN 'research' ELSE j.kind END AS kind, j.status,
		(j.branch != '' OR EXISTS (SELECT 1 FROM runs r WHERE r.job_id = j.id AND r.commits > 0)) AS changed
		FROM jobs j WHERE j.project = ? AND j.created_at >= ?"#
    );
    let mut stmt = conn.prepare(&q)?;
    let mut rows = stmt.query(params![project, since])?;
    let mut by_kind: BTreeMap<String, JobCount> = BTreeMap::new();
    while let Some(row) = rows.next()? {
        let kind: String = row.get(0)?;
        let status: String = row.get(1)?;
        let changed: bool = row.get(2)?;
        let c = by_kind.entry(kind.clone()).or_insert_with(|| JobCount {
            kind,
            ..Default::default()
        });
        match status.as_str() {
            "done" if changed => c.done_changed += 1,
            "done" => c.done_unchanged += 1,
            "failed" => c.failed += 1,
            "cancelled" => c.cancelled += 1,
            _ => c.open += 1,
        }
    }
    Ok(by_kind.into_values().collect())
}

pub(crate) fn research_counts(
    s: &hive_store::Store,
    project: &str,
    since: &str,
) -> Result<Research> {
    let mut out = Research::default();
    let conn = s.conn()?;
    let q = format!(
        "SELECT COUNT(*) FROM jobs j WHERE j.project = ? AND {RESEARCH_JOB_SQL} AND j.created_at >= ?"
    );
    out.jobs = conn.query_row(&q, params![project, since], |r| r.get(0))?;
    let q = format!(
        r#"SELECT p.kind, p.body FROM posts p JOIN runs r ON r.id = p.session JOIN jobs j ON j.id = r.job_id
		WHERE j.project = ? AND {RESEARCH_JOB_SQL} AND p.created_at >= ?"#
    );
    let mut stmt = conn.prepare(&q)?;
    let mut rows = stmt.query(params![project, since])?;
    while let Some(row) = rows.next()? {
        let kind: String = row.get(0)?;
        let body: String = row.get(1)?;
        match kind.as_str() {
            "suggestion" => {
                out.suggestions += 1;
                let fields = crate::card::card_fields(&body);
                if !fields.get("file").cloned().unwrap_or_default().is_empty()
                    && !fields
                        .get("variable")
                        .cloned()
                        .unwrap_or_default()
                        .is_empty()
                {
                    out.cards += 1;
                }
            }
            "vote" => out.votes += 1,
            "finding" => out.findings += 1,
            "answer" => out.answers += 1,
            _ => {}
        }
    }
    Ok(out)
}

/// The action the runner writes once it has read the changed files of a
/// pull request merged on the forge (`hive_codedelivery::MERGE_EVIDENCE_ACTION`;
/// this crate does not depend on that one). Its `merged_seq` names the
/// `land.merged` it completes.
const MERGE_EVIDENCE_ACTION: &str = "land.evidence";

/// What a landing changed (`code_files`, `docs_files`, `files_changed`,
/// `code_paths`): carried on a `land.landed`, and for a pull request merged
/// on the forge written later as the `land.evidence` that names its
/// `land.merged` by `merged_seq`. Without the second, every merged pull
/// request read as neither code nor docs and as not touching the improver.
fn code_delivery(
    conn: &rusqlite::Connection,
    seq: i64,
    detail: &serde_json::Value,
) -> Result<Option<serde_json::Value>> {
    if let Some(cd) = detail.get("code_delivery") {
        return Ok(Some(cd.clone()));
    }
    // The runner files the evidence under the project's slug, which keeps
    // this lookup on the (action, subject) index.
    let Some(project) = detail.get("project").and_then(|v| v.as_str()) else {
        return Ok(None);
    };
    let raw: Option<String> = conn
        .query_row(
            "SELECT detail FROM events WHERE action = ?1 AND subject = ?2 AND json_valid(detail)
             AND json_extract(detail, '$.merged_seq') = ?3 ORDER BY seq DESC LIMIT 1",
            params![MERGE_EVIDENCE_ACTION, project, seq],
            |r| r.get(0),
        )
        .optional()?;
    Ok(raw
        .and_then(|raw| serde_json::from_str::<serde_json::Value>(&raw).ok())
        .and_then(|d| d.get("code_delivery").cloned()))
}

/// The runner also uses `land.merged` to retire stale branches and no-op
/// PRs (delivery/stale.rs and delivery/landed.rs). A real merge may have
/// no file evidence yet, so identify only explicit settlement markers.
fn settlement(detail: &serde_json::Value) -> bool {
    detail["landed"].as_str().is_some_and(|why| {
        why == "base unchanged"
            || why.starts_with("already in ")
            || why.starts_with("the forge finds no commits beyond ")
    })
}

pub(crate) fn landing_counts(
    s: &hive_store::Store,
    project: &str,
    since: &str,
) -> Result<Landings> {
    let mut l = Landings::default();
    let conn = s.conn()?;
    // A branch lands on this machine (`land.landed`) or as a pull request
    // merged on the forge (`land.merged`); a branch takes one road or the
    // other, never both. Since delivery moved to pull requests the daemon
    // writes only the second, so counting the first alone read 0 landed.
    let mut stmt = conn.prepare(
        r#"SELECT seq, action, detail FROM events WHERE action IN ('land.landed', 'land.merged', 'land.pushed', 'land.held', 'land.conflict', 'land.failed-verify')
		AND at >= ? AND detail LIKE '%"project"%'"#,
    )?;
    let mut rows = stmt.query([since])?;
    while let Some(row) = rows.next()? {
        let seq: i64 = row.get(0)?;
        let action: String = row.get(1)?;
        let detail: String = row.get(2)?;
        let Ok(d) = serde_json::from_str::<serde_json::Value>(&detail) else {
            continue;
        };
        if d.get("project").and_then(|v| v.as_str()) != Some(project) {
            continue;
        }
        match action.as_str() {
            "land.merged" if settlement(&d) => l.settlements += 1,
            "land.landed" | "land.merged" => {
                l.landed += 1;
                if let Some(cd) = code_delivery(&conn, seq, &d)? {
                    let cd = &cd;
                    let code = cd.get("code_files").and_then(|v| v.as_i64()).unwrap_or(0);
                    let docs = cd.get("docs_files").and_then(|v| v.as_i64()).unwrap_or(0);
                    let changed = cd
                        .get("files_changed")
                        .and_then(|v| v.as_i64())
                        .unwrap_or(0);
                    if code > 0 {
                        l.code_files += 1;
                    } else if docs > 0 && docs == changed {
                        l.docs_only += 1;
                    }
                }
            }
            "land.pushed" => l.pushed += 1,
            "land.held" => l.held += 1,
            "land.conflict" => l.conflict += 1,
            "land.failed-verify" => l.failed_verify += 1,
            _ => {}
        }
    }
    Ok(l)
}

pub(crate) fn experiment_counts(
    s: &hive_store::Store,
    project: &str,
    since: &str,
    now: &str,
    status: &crate::status::LoopStatus,
    archive: &[crate::archive::Archived],
) -> Result<Experiments> {
    let mut e = Experiments {
        cycles: status.cycles,
        ..Default::default()
    };
    let conn = s.conn()?;
    e.planned = conn.query_row(
        "SELECT COUNT(*) FROM jobs WHERE project = ? AND kind = 'experiment' AND created_at >= ?",
        params![project, since],
        |r| r.get(0),
    )?;
    for a in archive {
        if a.at.as_str() < since || a.hypothesis == crate::api::BASELINE_HYPOTHESIS {
            continue;
        }
        if a.kept {
            e.kept += 1;
            if a.delta() >= a.tolerance {
                e.aggregate_wins += 1;
            } else if a.card_check_rose() {
                e.card_only_wins += 1;
            }
        } else {
            e.discarded += 1;
        }
    }
    e.seven_day = Some(outcomes::measure(&conn, project, since, now, archive)?);
    Ok(e)
}

/// The improver's numbers for `[since, until)`, or from `since` on when
/// `until` is `None` (the current window, like every other count in the
/// report). Landing attempts and lead times come from the landing events,
/// worker hours from the runs that started in the window, owner asks from
/// the board, self-updates from the daemon's own events (brain only).
pub(crate) fn improver_window(
    s: &hive_store::Store,
    project: &str,
    since: &str,
    until: Option<&str>,
) -> Result<ImproverWindow> {
    improver_window_for(s, Some(project), since, until)
}

pub fn loop_window(
    s: &hive_store::Store,
    project: Option<&str>,
    since: &str,
    until: Option<&str>,
) -> Result<ImproverWindow> {
    improver_window_for(s, project, since, until)
}

fn improver_window_for(
    s: &hive_store::Store,
    project: Option<&str>,
    since: &str,
    until: Option<&str>,
) -> Result<ImproverWindow> {
    let mut w = ImproverWindow {
        since: since.to_string(),
        until: until.unwrap_or_default().to_string(),
        ..Default::default()
    };
    // An open window compares against a bound no timestamp reaches.
    let until = until.unwrap_or("9999");
    let conn = s.conn()?;
    let mut stmt = conn.prepare(
        r#"SELECT e.action, e.at, e.detail, j.created_at, e.seq FROM events e
		LEFT JOIN jobs j ON j.id = COALESCE(json_extract(e.detail, '$.job'), json_extract(e.detail, '$.jobs[0]'))
		WHERE e.action IN ('land.landed', 'land.merged', 'land.conflict', 'land.failed-verify')
		AND (?1 IS NULL OR json_extract(e.detail, '$.project') = ?1)
		AND e.at >= ?2 AND e.at < ?3"#,
    )?;
    let mut leads: Vec<f64> = Vec::new();
    let mut rows = stmt.query(params![project, since, until])?;
    while let Some(row) = rows.next()? {
        let action: String = row.get(0)?;
        let at: String = row.get(1)?;
        let detail: String = row.get(2)?;
        let created: Option<String> = row.get(3)?;
        let seq: i64 = row.get(4)?;
        let d: serde_json::Value = serde_json::from_str(&detail).unwrap_or_default();
        if action == "land.merged" && settlement(&d) {
            w.settlements += 1;
            continue;
        }
        w.attempts += 1;
        if action != "land.landed" && action != "land.merged" {
            continue;
        }
        w.landed += 1;
        if let (Ok(a), Some(Ok(c))) = (
            DateTime::parse_from_rfc3339(&at),
            created.as_deref().map(DateTime::parse_from_rfc3339),
        ) {
            let minutes = (a - c).num_seconds() as f64 / 60.0;
            if minutes >= 0.0 {
                leads.push(minutes);
            }
        }
        let touches_improver = code_delivery(&conn, seq, &d)?
            .as_ref()
            .and_then(|cd| cd.get("code_paths"))
            .and_then(|v| v.as_array())
            .map(|paths| {
                paths
                    .iter()
                    .filter_map(|p| p.as_str())
                    .any(is_improver_path)
            })
            .unwrap_or(false);
        if touches_improver {
            w.improver_landings += 1;
        }
    }
    // Under pull-request delivery a branch that conflicts with its base is
    // recorded as `land.pr-conflict`, and a pull request the delivery pass
    // holds (a rebuild that conflicts, a forge fault) as `land.pr-held`, again
    // on every pass while it stands, so each pull request counts once as a
    // failed attempt, whichever of the two named it; without them first pass
    // read 100% of the merges. A hold before any pull request exists carries
    // no number and is not counted here.
    let pr_failed: i64 = conn.query_row(
        r#"SELECT COUNT(DISTINCT json_extract(detail, '$.project') || '#' || json_extract(detail, '$.number'))
		FROM events WHERE action IN ('land.pr-conflict', 'land.pr-held') AND json_valid(detail)
		AND json_extract(detail, '$.number') IS NOT NULL
		AND (?1 IS NULL OR json_extract(detail, '$.project') = ?1)
		AND at >= ?2 AND at < ?3"#,
        params![project, since, until],
        |r| r.get(0),
    )?;
    w.attempts += pr_failed;
    leads.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    w.lead_minutes_median = median(&leads);
    let seconds: f64 = conn.query_row(
        "SELECT COALESCE(SUM(seconds), 0) FROM runs WHERE (?1 IS NULL OR project = ?1) AND status != 'running' AND started_at >= ?2 AND started_at < ?3",
        params![project, since, until],
        |r| r.get(0),
    )?;
    w.worker_hours = seconds / 3600.0;
    if w.worker_hours > 0.0 {
        w.landings_per_hour = w.landed as f64 / w.worker_hours;
    }
    if w.attempts > 0 {
        w.first_pass_pct = 100.0 * w.landed as f64 / w.attempts as f64;
    }
    let mut asks = conn.prepare(
        "SELECT extra, summary, body, area, thread FROM posts WHERE (?1 IS NULL OR project = ?1)
         AND kind = 'question' AND area != 'jobs' AND date >= ?2 AND date < ?3",
    )?;
    let mut rows = asks.query(params![project, since, until])?;
    while let Some(row) = rows.next()? {
        let extra: String = row.get(0)?;
        let summary: String = row.get(1)?;
        if summary == crate::cycle::STOP_SUMMARY {
            w.stops_posted += 1;
            if !row.get::<_, String>(2)?.contains(crate::CARD_NEEDED) {
                w.owner_asks += 1;
            }
        } else if capacity_notice(
            &extra,
            &summary,
            &row.get::<_, String>(3)?,
            &row.get::<_, String>(4)?,
        ) {
            w.capacity_notices += 1;
        } else if hive_store::post_for_owner(&extra).unwrap_or(false) {
            w.owner_asks += 1;
        }
    }
    if project
        .map(|p| s.project(p).map(|p| p.map(|p| p.brain).unwrap_or(false)))
        .transpose()?
        .unwrap_or(true)
    {
        w.self_updates = conn.query_row(
            "SELECT COUNT(*) FROM events WHERE action = 'daemon.self_update' AND at >= ? AND at < ?",
            params![since, until],
            |r| r.get(0),
        )?;
    }
    Ok(w)
}

fn median(sorted: &[f64]) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let mid = sorted.len() / 2;
    if sorted.len().is_multiple_of(2) {
        (sorted[mid - 1] + sorted[mid]) / 2.0
    } else {
        sorted[mid]
    }
}

fn improver_line(w: &ImproverWindow) -> String {
    let per_hour = if w.worker_hours > 0.0 {
        format!("{:.2} per worker-hour", w.landings_per_hour)
    } else {
        "no finished runs".to_string()
    };
    let first_pass = if w.attempts > 0 {
        format!(
            "first pass {:.0}% of {} attempt(s)",
            w.first_pass_pct, w.attempts
        )
    } else {
        "no landing attempts".to_string()
    };
    let lead = if w.landed > 0 {
        format!("lead time median {:.0} min", w.lead_minutes_median)
    } else {
        "no lead time".to_string()
    };
    let asks_per_landing = if w.landed > 0 {
        format!("{:.2} per landing", w.owner_asks as f64 / w.landed as f64)
    } else {
        "no landing".to_string()
    };
    format!(
        "{} landed in {:.1} worker-hour(s) = {}; {}; {}; {} owner ask(s) = {}; {} landing(s) changed the improver; {} self-update(s); {} already delivered; {} capacity notice(s); {} stop(s) posted (including missing cards)",
        w.landed,
        w.worker_hours,
        per_hour,
        first_pass,
        lead,
        w.owner_asks,
        asks_per_landing,
        w.improver_landings,
        w.self_updates,
        w.settlements,
        w.capacity_notices,
        w.stops_posted
    )
}

/// `before -> now` for every number a reader compares, with the direction
/// that counts as better named so the line reads without the table.
fn improver_trend(before: &ImproverWindow, now: &ImproverWindow) -> String {
    if before.landed == 0 && before.attempts == 0 && before.worker_hours <= 0.0 {
        return "no finished runs in the window before; nothing to compare yet".to_string();
    }
    let pct = |b: f64, n: f64| -> String {
        if b <= 0.0 {
            return String::new();
        }
        format!(" ({:+.0}%)", 100.0 * (n - b) / b)
    };
    let mut line = format!(
        "landings per worker-hour {:.2} -> {:.2}{} (higher is better); first pass {:.0}% -> {:.0}%; lead time median {:.0} -> {:.0} min (lower is better); owner asks per landing {:.2} -> {:.2} (lower is better)",
        before.landings_per_hour,
        now.landings_per_hour,
        pct(before.landings_per_hour, now.landings_per_hour),
        before.first_pass_pct,
        now.first_pass_pct,
        before.lead_minutes_median,
        now.lead_minutes_median,
        asks_per_landing(before),
        asks_per_landing(now),
    );
    // A trend against a handful of landings says little; say so on the line.
    if before.landed < THIN_WINDOW_LANDINGS {
        line.push_str(&format!(
            "; only {} landing(s) in the window before - a thin comparison",
            before.landed
        ));
    }
    line
}

/// Below this many landings the window before is too thin to trend against.
pub const THIN_WINDOW_LANDINGS: i64 = 5;

fn asks_per_landing(w: &ImproverWindow) -> f64 {
    if w.landed == 0 {
        return 0.0;
    }
    w.owner_asks as f64 / w.landed as f64
}

/// The runner labels these measurements `hands` and `needs`; older posts
/// have only the daemon's thread and summary. Do not match real capacity
/// decisions (e.g. buying a machine) by keyword.
fn capacity_notice(extra: &str, summary: &str, area: &str, thread: &str) -> bool {
    if area != "runner" {
        return false;
    }
    (thread.starts_with("idle-") && summary.contains(" holds the owner's work:"))
        || (thread == "hands-wanted" && summary.starts_with("hands wanted:"))
        || (thread == "machines" && summary.starts_with("machine wanted:"))
        || serde_json::from_str::<serde_json::Value>(extra)
            .is_ok_and(|v| matches!(v["coalesce_kind"].as_str(), Some("hands" | "needs")))
}

/// Mirror the Hub's collect_owner_questions: a direct reply can have the
/// same timestamp, only questions take later thread answers, a post that
/// names a sibling settles only that sibling (the loop's own gate questions
/// aside), and old gate resolutions must not hide a new pause. Ordinary
/// agent answers cannot lift the flat-fixture pause. The inbox is
/// independent of the date range.
pub(crate) fn owner_inbox(s: &hive_store::Store, project: &str) -> Result<OwnerInbox> {
    let mut o = OwnerInbox::default();
    let major_auto = s.setting("dependencies.major_updates", "ask") == "auto";
    let conn = s.conn()?;
    let majors = hive_board::security_major_findings(&conn, Some(project))?;
    let mut stmt = conn.prepare(
        r#"SELECT q.id, q.kind, q.summary, q.body, q.extra, q.agent, q.area, q.thread
        FROM posts q WHERE q.project = ?1 AND q.area != 'jobs'
        AND q.kind IN ('question', 'finding', 'handoff', 'suggestion')
        AND (q.extra LIKE '%for_owner%' OR (q.kind = 'question' AND q.summary = ?2))
        AND NOT EXISTS (SELECT 1 FROM decisions d WHERE d.project = q.project AND d.post_id = q.id)
        AND NOT EXISTS (SELECT 1 FROM posts a WHERE a.project = q.project AND a.kind = 'answer'
            AND a.on_post = q.id AND NOT (q.kind = 'question' AND q.summary = ?3))
        AND NOT EXISTS (SELECT 1 FROM posts a WHERE a.project = q.project
            AND a.area = q.area AND a.thread = q.thread AND a.kind = 'answer'
            AND q.kind = 'question' AND (a.date, a.id) > (q.date, q.id)
            AND (a.date > q.date OR a.on_post = q.id)
            AND (q.summary IN (?2, ?3) OR a.on_post IN ('', q.id))
            AND (q.summary != ?3 OR a.agent = 'human' OR a.agent LIKE 'human:%'
                OR a.summary LIKE 'Evolution healed:%' OR a.summary LIKE 'Evolution resumed:%'
                OR a.summary LIKE 'Reviewed by the loop:%'))
        AND NOT EXISTS (SELECT 1 FROM posts r WHERE r.project = q.project
            AND r.area = q.area AND r.thread = q.thread AND r.resolution != ''
            AND CASE WHEN q.kind = 'question' AND q.summary IN (?2, ?3)
                     THEN (r.date, r.id) > (q.date, q.id)
                     ELSE r.on_post IN ('', q.id) END)"#,
    )?;
    let mut rows = stmt.query(params![
        project,
        crate::cycle::STOP_SUMMARY,
        hive_store::EVOLUTION_FLAT_SUMMARY
    ])?;
    while let Some(row) = rows.next()? {
        let kind: String = row.get(1)?;
        let summary: String = row.get(2)?;
        let body: String = row.get(3)?;
        if kind == "question" && summary == crate::cycle::STOP_SUMMARY {
            if !body.contains(crate::CARD_NEEDED) {
                o.stop_questions += 1;
                o.actionable += 1;
            }
            continue;
        }
        let extra: String = row.get(4)?;
        if !hive_store::post_for_owner(&extra).unwrap_or(false) {
            continue;
        }
        if kind == "question" {
            if capacity_notice(
                &extra,
                &summary,
                &row.get::<_, String>(6)?,
                &row.get::<_, String>(7)?,
            ) {
                o.capacity_notices += 1;
                continue;
            }
            o.questions += 1;
        }
        let agent: String = row.get(5)?;
        let major = majors.contains(&row.get::<_, String>(0)?);
        let needs_owner = if major {
            !major_auto
        } else {
            hive_board::daemon_owner_question(&kind, &agent, &summary)
                || !hive_board::hard_stop_ask(&kind, &summary, &body).is_empty()
        };
        if needs_owner
            && hive_board::ask_options(&hive_board::with_default_owner_answers(
                &kind,
                &agent,
                &summary,
                body.trim_matches('\n'),
                major,
            ))
            .ready()
        {
            o.actionable += 1;
        }
    }
    Ok(o)
}

pub(crate) fn report_rows(r: &Report) -> Vec<Vec<String>> {
    let mut posts: Vec<String> = r
        .posts
        .iter()
        .map(|k| format!("{} {}", k.kind, k.count))
        .collect();
    if posts.is_empty() {
        posts.push("none".to_string());
    }
    let f = &r.suggestions;
    let mut rows = vec![
        vec![
            "Window".to_string(),
            format!("last {} day(s), since {}", r.days, r.since),
        ],
        vec!["Posts".to_string(), posts.join(", ")],
        vec![
            "Suggestions posted".to_string(),
            format!(
                "{}; {} voted; {} name one File: and one Variable:, {} of those inside the editable scope",
                f.posted, f.voted, f.with_card, f.in_scope
            ),
        ],
        vec![
            "Suggestions now".to_string(),
            format!(
                "{} need votes, {} eligible, {} rejected, {} carded, {} built, {} tried, {} expired, {} closed",
                f.needs_votes,
                f.eligible,
                f.rejected,
                f.carded,
                f.built,
                f.tried,
                f.expired,
                f.closed
            ),
        ],
        vec![
            "Card jobs".to_string(),
            format!(
                "{} open, {} carded, {} no card, {} failed",
                r.card_jobs.queued, r.card_jobs.carded, r.card_jobs.no_card, r.card_jobs.failed
            ),
        ],
    ];
    if r.jobs.is_empty() {
        rows.push(vec!["Jobs".to_string(), "none".to_string()]);
    }
    for j in &r.jobs {
        rows.push(vec![
            format!("Jobs {}", j.kind),
            format!(
                "{} done with commits, {} done without, {} failed, {} cancelled, {} open",
                j.done_changed, j.done_unchanged, j.failed, j.cancelled, j.open
            ),
        ]);
    }
    rows.push(vec![
        "Research".to_string(),
        format!(
            "{} job(s); left {} suggestion(s) ({} cards), {} vote(s), {} finding(s), {} answer(s)",
            r.research.jobs,
            r.research.suggestions,
            r.research.cards,
            r.research.votes,
            r.research.findings,
            r.research.answers
        ),
    ]);
    let lineage = &r.lineage;
    let best = if lineage.best_clade.is_empty() {
        "none".to_string()
    } else {
        format!(
            "best clade {} cmp {:.2}",
            lineage.best_clade, lineage.best_cmp
        )
    };
    rows.push(vec![
        "Lineage".to_string(),
        format!(
            "archive {} rows: {} kept, {} improved, {} neutral (ties, not landed), {} built on a parent, {}",
            lineage.rows,
            lineage.kept,
            lineage.improved,
            lineage.neutral,
            lineage.built_on_parent,
            best
        ),
    ]);
    let l = &r.landings;
    rows.extend([
        vec![
            "Landings".to_string(),
            format!(
                "{} landed ({} with code files, {} docs only); {} already delivered; {} pushed; {} held, {} conflicts, {} failed verify",
                l.landed, l.code_files, l.docs_only, l.settlements, l.pushed, l.held, l.conflict, l.failed_verify
            ),
        ],
        vec![
            "Experiments".to_string(),
            format!(
                "{} planned; {} kept ({} aggregate wins, {} card-check only), {} not kept; {} cycles since the loop was enabled",
                r.experiments.planned, r.experiments.kept, r.experiments.aggregate_wins, r.experiments.card_only_wins, r.experiments.discarded, r.experiments.cycles
            ),
        ],
    ]);
    if let Some(outcomes) = &r.experiments.seven_day {
        rows.push(vec!["Kept after 7d".to_string(), outcomes.line()]);
    }
    rows.extend([
        vec![
            "Owner inbox".to_string(),
            format!(
                "{} need your decision now (including {} open stop(s)); {} other open question(s) including those the lead can settle; {} capacity notice(s)",
                r.owner.actionable, r.owner.stop_questions, r.owner.questions, r.owner.capacity_notices
            ),
        ],
        vec![
            format!("Improver last {}d", r.days),
            improver_line(&r.improver.now),
        ],
        vec![
            format!("Improver {}d before", r.days),
            improver_line(&r.improver.before),
        ],
        vec![
            "Improver trend".to_string(),
            improver_trend(&r.improver.before, &r.improver.now),
        ],
    ]);
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_helpers::join_test_agent;
    use crate::test_helpers_cycle::*;

    #[test]
    fn build_report_counts_what_the_loop_and_the_operating_layer_did() {
        let _serial = crate::test_helpers::serial();
        let _guard = cycle_guard();
        let s = cycle_ready();
        join_test_agent(&s, "card-writer");
        let cardless = cardless_suggestion(&s, "shape", "Shorten the daily brief", &["up", "up"]);
        let carded = voted_suggestion(&s, "card", "product", "value.txt", 1);
        hive_board::create_post(
            &s,
            hive_board::PostInput {
                project: "demo".into(),
                area: "evolution".into(),
                thread: "orphan".into(),
                kind: "finding".into(),
                agent: "proposer".into(),
                summary: "A finding is not a suggestion".into(),
                ..Default::default()
            },
        )
        .unwrap();
        report_job(
            &s,
            "reflect",
            &(crate::card_job::CARD_JOB_TITLE.to_string() + &cardless.id),
            &format!("suggestion:{}", cardless.id),
            "done",
            0,
        );
        report_job(
            &s,
            "improve",
            "Improve: changed",
            &format!("suggestion:{}", carded.id),
            "done",
            2,
        );
        report_job(&s, "improve", "Improve: unchanged", "board", "done", 0);
        report_job(&s, "lead", "Lead: failed", "board", "failed", 0);
        report_job(
            &s,
            "experiment",
            "Experiment: open",
            &format!("suggestion:{}", carded.id),
            "",
            0,
        );
        for detail in [
            serde_json::json!({"project": "demo", "code_delivery": {"code_files": 2, "docs_files": 1, "files_changed": 3}}),
            serde_json::json!({"project": "demo", "code_delivery": {"code_files": 0, "docs_files": 1, "files_changed": 1}}),
            serde_json::json!({"project": "other", "code_delivery": {"code_files": 5}}),
        ] {
            s.event("daemon", "land.landed", "job", detail).unwrap();
        }
        s.event(
            "daemon",
            "land.held",
            "job",
            serde_json::json!({"project": "demo", "reason": "main moved"}),
        )
        .unwrap();
        hive_board::create_post(
            &s,
            hive_board::PostInput {
                project: "demo".into(),
                area: "evolution".into(),
                thread: "loop-gate".into(),
                kind: "question".into(),
                agent: "proposer".into(),
                for_owner: true,
                summary: crate::cycle::STOP_SUMMARY.into(),
                body: "a stop rule fired".into(),
                ..Default::default()
            },
        )
        .unwrap();
        let decided = hive_board::create_post(
            &s,
            hive_board::PostInput {
                project: "demo".into(),
                area: "evolution".into(),
                thread: "decided".into(),
                kind: "question".into(),
                agent: "proposer".into(),
                for_owner: true,
                summary: "Which scorer?".into(),
                body: "answered by hive decide".into(),
                ..Default::default()
            },
        )
        .unwrap();
        hive_board::decide(&s, &decided.id, "yes", "keep the scorer", "human").unwrap();
        hive_board::create_post(
            &s,
            hive_board::PostInput {
                project: "demo".into(),
                area: "evolution".into(),
                thread: "open".into(),
                kind: "question".into(),
                agent: "proposer".into(),
                for_owner: true,
                summary: "Allow product scope?".into(),
                body: "still waiting".into(),
                ..Default::default()
            },
        )
        .unwrap();
        hive_board::create_post(
            &s,
            hive_board::PostInput {
                project: "demo".into(),
                area: "evolution".into(),
                thread: "agents".into(),
                kind: "question".into(),
                agent: "proposer".into(),
                summary: "An agent question is not owner inbox".into(),
                body: "peer question".into(),
                ..Default::default()
            },
        )
        .unwrap();

        let r = build_report(&s, "demo", 0).unwrap();
        assert!(r.days == 7 && r.since < r.now && r.status.as_ref().unwrap().project == "demo");
        assert_eq!(r.suggestions.posted, 2);
        assert_eq!(r.suggestions.voted, 2);
        assert_eq!(r.suggestions.with_card, 1);
        assert_eq!(r.suggestions.in_scope, 1);
        assert_eq!(r.suggestions.carded, 1);
        assert_eq!(r.card_jobs.no_card, 1);
        assert_eq!(r.card_jobs.carded, 0);
        assert_eq!(r.card_jobs.queued, 0);
        let got: std::collections::BTreeMap<_, _> =
            r.jobs.iter().map(|j| (j.kind.as_str(), j)).collect();
        assert_eq!(got["improve"].done_changed, 1);
        assert_eq!(got["improve"].done_unchanged, 1);
        assert_eq!(got["lead"].failed, 1);
        assert_eq!(got["experiment"].open, 1);
        assert_eq!(got["reflect"].done_unchanged, 1);
        assert_eq!(r.landings.landed, 2);
        assert_eq!(r.landings.code_files, 1);
        assert_eq!(r.landings.docs_only, 1);
        assert_eq!(r.landings.held, 1);
        assert_eq!(r.experiments.planned, 1);
        assert_eq!(r.owner.stop_questions, 1);
        assert_eq!(r.owner.questions, 1);
        let kinds: std::collections::BTreeMap<_, _> =
            r.posts.iter().map(|k| (k.kind.as_str(), k.count)).collect();
        assert_eq!(kinds["suggestion"], 2);
        assert_eq!(kinds["finding"], 1);
        assert_eq!(kinds["question"], 4);
        let text = report_rows(&r)
            .into_iter()
            .map(|row| row.join(" | "))
            .collect::<Vec<_>>()
            .join("\n");
        for want in [
            "Suggestions posted",
            "Card jobs",
            "improve",
            "Landings",
            "Owner inbox",
        ] {
            assert!(text.contains(want), "{text}");
        }
        let raw = serde_json::to_string(&r).unwrap();
        let back: Report = serde_json::from_str(&raw).unwrap();
        assert_eq!(back.suggestions, r.suggestions);
        assert_eq!(back.landings, r.landings);
        assert_eq!(back.owner, r.owner);
    }
    #[test]
    fn improver_lines_read_plainly_when_a_window_is_empty() {
        let empty = ImproverWindow::default();
        assert_eq!(
            improver_line(&empty),
            "0 landed in 0.0 worker-hour(s) = no finished runs; no landing attempts; no lead time; 0 owner ask(s) = no landing; 0 landing(s) changed the improver; 0 self-update(s); 0 already delivered; 0 capacity notice(s); 0 stop(s) posted (including missing cards)"
        );
        let now = ImproverWindow {
            landed: 2,
            attempts: 2,
            worker_hours: 1.0,
            landings_per_hour: 2.0,
            first_pass_pct: 100.0,
            ..Default::default()
        };
        assert_eq!(
            improver_trend(&empty, &now),
            "no finished runs in the window before; nothing to compare yet"
        );
        // Runs without a landing still make a window worth comparing.
        let thin = ImproverWindow {
            worker_hours: 0.5,
            attempts: 1,
            ..Default::default()
        };
        let line = improver_trend(&thin, &now);
        assert!(
            line.starts_with("landings per worker-hour 0.00 -> 2.00 (higher is better)"),
            "{line}"
        );
        assert!(
            line.ends_with("only 0 landing(s) in the window before - a thin comparison"),
            "{line}"
        );
    }
    #[test]
    fn improver_window_measures_the_loop_against_the_window_before() {
        let _serial = crate::test_helpers::serial();
        let _guard = cycle_guard();
        let s = cycle_ready();
        join_test_agent(&s, "card-writer");
        let now = DateTime::parse_from_rfc3339(&s.now())
            .unwrap()
            .with_timezone(&Utc);
        let iso = |d: DateTime<Utc>| d.format("%Y-%m-%dT%H:%M:%SZ").to_string();
        let conn = s.conn().unwrap();
        // Three jobs: two land this week (one touching the improver, one not),
        // one landed last week; one branch fails verify this week.
        let mut job_ids = Vec::new();
        for (i, created) in [
            now - Duration::hours(3),
            now - Duration::hours(1),
            now - Duration::days(8),
        ]
        .iter()
        .enumerate()
        {
            let job = report_job(&s, "improve", &format!("Improve {i}"), "board", "done", 1);
            conn.execute(
                "UPDATE jobs SET created_at = ? WHERE id = ?",
                params![iso(*created), job.id],
            )
            .unwrap();
            job_ids.push(job.id);
        }
        let event = |action: &str, at: DateTime<Utc>, detail: serde_json::Value| {
            conn.execute(
                "INSERT INTO events (at, actor, action, subject, detail) VALUES (?, 'daemon', ?, 'job', ?)",
                params![iso(at), action, detail.to_string()],
            )
            .unwrap();
        };
        event(
            "land.landed",
            now - Duration::hours(2),
            serde_json::json!({"project": "demo", "job": job_ids[0], "code_delivery": {"code_files": 1, "code_paths": ["crates/hive-runner/src/plan.rs"]}}),
        );
        event(
            "land.landed",
            now - Duration::minutes(30),
            serde_json::json!({"project": "demo", "job": job_ids[1], "code_delivery": {"code_files": 1, "code_paths": ["web/hub/src/app.tsx"]}}),
        );
        event(
            "land.failed-verify",
            now - Duration::minutes(20),
            serde_json::json!({"project": "demo", "job": job_ids[1]}),
        );
        event(
            "land.landed",
            now - Duration::days(7) - Duration::hours(2),
            serde_json::json!({"project": "demo", "job": job_ids[2], "code_delivery": {"code_files": 1, "code_paths": ["README.md"]}}),
        );
        event(
            "land.landed",
            now - Duration::hours(2),
            serde_json::json!({"project": "other", "job": job_ids[0], "code_delivery": {"code_files": 1, "code_paths": ["crates/hive-runner/src/plan.rs"]}}),
        );
        for (job, started, seconds) in [
            (&job_ids[0], now - Duration::hours(3), 5400.0),
            (&job_ids[1], now - Duration::hours(1), 1800.0),
            (&job_ids[2], now - Duration::days(8), 3600.0),
        ] {
            // report_job already wrote a run per job at "now" without
            // seconds; move it into place so each window has known hours.
            conn.execute(
                "UPDATE runs SET started_at = ?, finished_at = ?, seconds = ? WHERE id = ?",
                params![
                    iso(started),
                    iso(started + Duration::seconds(seconds as i64)),
                    seconds,
                    format!("run-{job}")
                ],
            )
            .unwrap();
        }
        conn.execute(
            "INSERT INTO runs (id, job_id, agent, project, started_at, finished_at, status, seconds, commits) VALUES ('run-live', ?, 'card-writer', 'demo', ?, '', 'running', 999999, 0)",
            params![job_ids[1], iso(now - Duration::minutes(5))],
        )
        .unwrap();
        drop(conn);
        hive_board::create_post(
            &s,
            hive_board::PostInput {
                project: "demo".into(),
                area: "runner".into(),
                thread: "recipe".into(),
                kind: "question".into(),
                agent: "proposer".into(),
                for_owner: true,
                summary: "The recipe does not parse".into(),
                body: "hive env import".into(),
                ..Default::default()
            },
        )
        .unwrap();

        let r = build_report(&s, "demo", 7).unwrap();
        let now_w = &r.improver.now;
        assert_eq!((now_w.landed, now_w.attempts), (2, 3));
        assert!((now_w.worker_hours - 2.0).abs() < 1e-9, "{now_w:?}");
        assert!((now_w.landings_per_hour - 1.0).abs() < 1e-9, "{now_w:?}");
        assert!(
            (now_w.first_pass_pct - 200.0 / 3.0).abs() < 1e-6,
            "{now_w:?}"
        );
        // Lead times 60 and 30 minutes: the median of two is their mean.
        assert!((now_w.lead_minutes_median - 45.0).abs() < 1e-6, "{now_w:?}");
        assert_eq!(now_w.owner_asks, 1);
        assert_eq!(now_w.improver_landings, 1);
        assert_eq!(now_w.self_updates, 0, "demo is not the brain");
        let before = &r.improver.before;
        assert_eq!((before.landed, before.attempts), (1, 1));
        assert!((before.worker_hours - 1.0).abs() < 1e-9, "{before:?}");
        assert!(
            (before.lead_minutes_median - 1320.0).abs() < 1e-6,
            "{before:?}"
        );
        assert_eq!(before.improver_landings, 0);
        let text = report_rows(&r)
            .into_iter()
            .map(|row| row.join(" | "))
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            text.contains("Improver last 7d | 2 landed in 2.0 worker-hour(s) = 1.00 per worker-hour; first pass 67% of 3 attempt(s); lead time median 45 min; 1 owner ask(s) = 0.50 per landing; 1 landing(s) changed the improver; 0 self-update(s)"),
            "{text}"
        );
        assert!(
            text.contains("Improver trend | landings per worker-hour 1.00 -> 1.00 (+0%) (higher is better); first pass 100% -> 67%; lead time median 1320 -> 45 min (lower is better); owner asks per landing 0.00 -> 0.50 (lower is better); only 1 landing(s) in the window before - a thin comparison"),
            "{text}"
        );
        let raw = serde_json::to_string(&r).unwrap();
        let back: Report = serde_json::from_str(&raw).unwrap();
        assert_eq!(back.improver, r.improver);
        // A report written before this section existed still loads.
        let old: Report = serde_json::from_str(&raw.replace(
            &format!(
                ",\"improver\":{}",
                serde_json::to_string(&r.improver).unwrap()
            ),
            "",
        ))
        .unwrap();
        assert_eq!(old.improver, Improver::default());
        assert!(is_improver_path("crates/hive-provider-copilot/src/lib.rs"));
        assert!(!is_improver_path("crates/hive-hub/src/board.rs"));
    }
    #[test]
    fn settlements_do_not_improve_delivery_or_first_pass() {
        let _serial = crate::test_helpers::serial();
        let _guard = cycle_guard();
        let s = cycle_ready();
        let now = s.now();
        let conn = s.conn().unwrap();
        for why in [
            "already in origin/main",
            "base unchanged",
            "the forge finds no commits beyond origin/trunk",
        ] {
            let detail = serde_json::json!({"project":"demo", "landed":why, "code_delivery":{
                "code_files":1, "code_paths":["crates/hive-evolve/src/report.rs"]
            }});
            conn.execute("INSERT INTO events (at, actor, action, subject, detail) VALUES (?, 'daemon', 'land.merged', 'demo', ?)", params![now, detail.to_string()]).unwrap();
        }
        drop(conn);
        let l = landing_counts(&s, "demo", &now).unwrap();
        assert_eq!((l.landed, l.code_files, l.settlements), (0, 0, 3));
        let w = improver_window(&s, "demo", &now, None).unwrap();
        assert_eq!(
            (w.landed, w.attempts, w.improver_landings, w.settlements),
            (0, 0, 0, 3)
        );
    }

    /// TASK-389: the inbox keeps the hub's rule - a result or an answer that
    /// names a sibling post leaves a question open; one on the question or
    /// on no post settles it.
    #[test]
    fn active_inbox_keeps_a_question_whose_siblings_were_settled() {
        let _serial = crate::test_helpers::serial();
        let _guard = cycle_guard();
        let s = cycle_ready();
        let conn = s.conn().unwrap();
        let post = |id: &str, kind: &str, minute: u32, on: &str, resolution: &str| {
            let extra = if kind == "question" {
                r#"{"for_owner":true}"#
            } else {
                "{}"
            };
            let date = format!("2026-09-06T08:{minute:02}:00Z");
            conn.execute(
                "INSERT INTO posts (id, project, area, thread, kind, agent, date, summary, on_post, resolution, extra, created_at)
                VALUES (?1, 'demo', 'runner', 'pipeline', ?2, 'lead', ?3, ?1, ?4, ?5, ?6, ?3)",
                params![id, kind, date, on, resolution, extra],
            )
            .unwrap();
        };
        let open = || owner_inbox(&s, "demo").unwrap().questions;
        post("q1", "question", 1, "", "");
        post("q2", "question", 2, "", "");
        post("f1", "finding", 3, "", "");
        assert_eq!(open(), 2);
        post("r1", "result", 4, "f1", "tested");
        assert_eq!(open(), 2, "a result on a sibling finding");
        post("a1", "answer", 5, "q1", "");
        assert_eq!(open(), 1, "an answer to a sibling question");
        post("r2", "result", 6, "q2", "answered");
        assert_eq!(open(), 0, "a result on the question itself");
        post("q3", "question", 7, "", "");
        assert_eq!(open(), 1);
        post("a2", "answer", 8, "", "");
        assert_eq!(open(), 0, "an answer that names no post");
    }

    #[test]
    fn active_inbox_is_not_the_history_of_stops_and_machine_notices() {
        let _serial = crate::test_helpers::serial();
        let _guard = cycle_guard();
        let s = cycle_ready();
        let now = s.now();
        let conn = s.conn().unwrap();
        let stop = crate::cycle::STOP_SUMMARY;
        for (id, thread, summary, body) in [
            ("q1", "old", stop, ""),
            ("q2", "missing", stop, crate::CARD_NEEDED),
            ("q3", "loop", stop, ""),
            ("q4", "hands-wanted", "hands wanted: slots busy", ""),
            ("q5", "machines", "machine wanted: Linux", ""),
            ("q6", "login", "Sign in?", ""),
            ("q7", "closed", stop, ""),
            (
                "q8",
                "idle-load",
                "machine load holds the owner's work: 1 job",
                "",
            ),
            (
                "q9",
                "idle-disk-floor",
                "the disk floor holds the owner's work: 2 jobs",
                "",
            ),
        ] {
            conn.execute(r#"INSERT INTO posts (id, project, area, thread, kind, agent, date, summary, body, extra, created_at)
                VALUES (?, 'demo', 'runner', ?, 'question', 'daemon', ?, ?, ?, '{"for_owner":true}', ?)"#,
                params![id, thread, now, summary, body, now]).unwrap();
        }
        // Same date, different thread; only the explicit reply settles q1.
        conn.execute(
            "INSERT INTO posts (id, project, area, thread, kind, agent, date, on_post, created_at)
            VALUES ('a', 'demo', 'runner', 'another', 'answer', 'human', ?1, 'q1', ?1)",
            [&now],
        )
        .unwrap();
        // Old resolution before q3 and a later one after q7 (order by date, id).
        conn.execute("INSERT INTO posts (id, project, area, thread, kind, agent, date, resolution, created_at) VALUES
            ('b', 'demo', 'runner', 'loop', 'result', 'human', ?1, 'done', ?1),
            ('z', 'demo', 'runner', 'closed', 'result', 'human', ?1, 'done', ?1)", [&now]).unwrap();
        drop(conn);
        let o = owner_inbox(&s, "demo").unwrap();
        assert_eq!(
            (
                o.stop_questions,
                o.questions,
                o.capacity_notices,
                o.actionable
            ),
            (1, 1, 4, 2)
        );
        let w = improver_window(&s, "demo", &now, None).unwrap();
        assert_eq!(
            (w.stops_posted, w.owner_asks, w.capacity_notices),
            (4, 4, 4)
        );
    }

    #[test]
    fn aggregate_and_card_only_wins_are_disjoint_even_when_both_checks_rise() {
        let _serial = crate::test_helpers::serial();
        let _guard = cycle_guard();
        let s = cycle_ready();
        let now = s.now();
        let mut tie = crate::archive::Archived {
            at: now.clone(),
            baseline_score: 0.5,
            variant_score: 0.51,
            tolerance: 0.02,
            kept: true,
            ..Default::default()
        };
        let unknown = tie.clone();
        let score = |check| crate::api::Scores {
            card_check: Some(check),
            ..Default::default()
        };
        tie.fixtures.baseline = Some(score(0.0));
        tie.fixtures.variant = Some(score(1.0));
        let aggregate = crate::archive::Archived {
            variant_score: 0.6,
            ..tie.clone()
        };
        let e = experiment_counts(
            &s,
            "demo",
            &now,
            &now,
            &Default::default(),
            &[unknown, tie, aggregate],
        )
        .unwrap();
        assert_eq!((e.kept, e.aggregate_wins, e.card_only_wins), (3, 1, 1));
    }

    #[test]
    fn a_merged_pull_request_is_a_landing() {
        // Work delivered as a pull request lands when the forge merges it
        // (`land.merged`, its jobs listed under `jobs`); the daemon writes
        // no `land.landed` for it. Both counters must see it, or the report
        // reads "0 landed" over a week that merged dozens.
        let _serial = crate::test_helpers::serial();
        let _guard = cycle_guard();
        let s = cycle_ready();
        join_test_agent(&s, "card-writer");
        let now = DateTime::parse_from_rfc3339(&s.now())
            .unwrap()
            .with_timezone(&Utc);
        let iso = |d: DateTime<Utc>| d.format("%Y-%m-%dT%H:%M:%SZ").to_string();
        let job = report_job(&s, "task", "Task: merged", "board", "done", 1);
        let conn = s.conn().unwrap();
        conn.execute(
            "UPDATE jobs SET created_at = ? WHERE id = ?",
            params![iso(now - Duration::hours(2)), job.id],
        )
        .unwrap();
        for (action, detail) in [
            (
                "land.merged",
                serde_json::json!({"project": "demo", "jobs": [job.id], "kind": "task", "number": 7}),
            ),
            (
                "land.merged",
                serde_json::json!({"project": "other", "jobs": [job.id], "number": 8}),
            ),
            (
                "land.pr",
                serde_json::json!({"project": "demo", "jobs": [job.id], "number": 7}),
            ),
        ] {
            conn.execute(
                "INSERT INTO events (at, actor, action, subject, detail) VALUES (?, 'daemon', ?, 'demo', ?)",
                params![iso(now - Duration::hours(1)), action, detail.to_string()],
            )
            .unwrap();
        }
        drop(conn);
        let r = build_report(&s, "demo", 7).unwrap();
        assert_eq!(r.landings.landed, 1, "{:?}", r.landings);
        let w = &r.improver.now;
        assert_eq!((w.landed, w.attempts), (1, 1), "{w:?}");
        // Lead time from the job's creation to the merge: 60 minutes.
        assert!((w.lead_minutes_median - 60.0).abs() < 1e-6, "{w:?}");
    }
    #[test]
    fn a_merged_pull_request_reads_its_changed_files_from_the_evidence() {
        // A `land.merged` carries no `code_delivery`; the runner writes it
        // later as `land.evidence` naming the merge by `merged_seq`. The
        // report must read it there, or every merged pull request counts as
        // neither code nor docs and never as a change to the improver.
        let _serial = crate::test_helpers::serial();
        let _guard = cycle_guard();
        let s = cycle_ready();
        join_test_agent(&s, "card-writer");
        let now = DateTime::parse_from_rfc3339(&s.now())
            .unwrap()
            .with_timezone(&Utc);
        let at = (now - Duration::hours(1))
            .format("%Y-%m-%dT%H:%M:%SZ")
            .to_string();
        let conn = s.conn().unwrap();
        let mut merged = Vec::new();
        for number in [7, 8, 9] {
            conn.execute(
                "INSERT INTO events (at, actor, action, subject, detail) VALUES (?, 'daemon', 'land.merged', 'demo', ?)",
                params![
                    at,
                    serde_json::json!({"project": "demo", "number": number}).to_string()
                ],
            )
            .unwrap();
            merged.push(conn.last_insert_rowid());
        }
        for (seq, subject, cd) in [
            (
                merged[0],
                "demo",
                serde_json::json!({"code_files": 1, "docs_files": 0, "files_changed": 1,
                    "code_paths": ["crates/hive-runner/src/daemon.rs"]}),
            ),
            (
                merged[1],
                "demo",
                serde_json::json!({"code_files": 0, "docs_files": 1, "files_changed": 1,
                    "code_paths": []}),
            ),
            // Evidence filed under another project never counts for this one.
            (
                merged[2],
                "other",
                serde_json::json!({"code_files": 3, "docs_files": 0, "files_changed": 3,
                    "code_paths": ["crates/hive-evolve/src/report.rs"]}),
            ),
        ] {
            conn.execute(
                "INSERT INTO events (at, actor, action, subject, detail) VALUES (?, 'daemon', ?, ?, ?)",
                params![
                    at,
                    MERGE_EVIDENCE_ACTION,
                    subject,
                    serde_json::json!({"project": subject, "merged_seq": seq, "code_delivery": cd})
                        .to_string()
                ],
            )
            .unwrap();
        }
        drop(conn);
        let r = build_report(&s, "demo", 7).unwrap();
        let l = &r.landings;
        assert_eq!((l.landed, l.code_files, l.docs_only), (3, 1, 1), "{l:?}");
        assert_eq!(r.improver.now.improver_landings, 1, "{:?}", r.improver.now);
    }
    #[test]
    fn build_report_window_excludes_older_work() {
        let _serial = crate::test_helpers::serial();
        let _guard = cycle_guard();
        let s = cycle_ready();
        join_test_agent(&s, "card-writer");
        report_job(&s, "improve", "Improve: old", "board", "done", 1);
        hive_board::create_post(
            &s,
            hive_board::PostInput {
                project: "demo".into(),
                area: "evolution".into(),
                thread: "open".into(),
                kind: "question".into(),
                agent: "proposer".into(),
                for_owner: true,
                summary: "Allow product scope?".into(),
                body: "still waiting".into(),
                ..Default::default()
            },
        )
        .unwrap();
        s.conn()
            .unwrap()
            .execute("UPDATE jobs SET created_at = '2020-01-01T00:00:00Z'", [])
            .unwrap();
        let r = build_report(&s, "demo", 3).unwrap();
        assert_eq!(r.days, 3);
        assert!(r.jobs.is_empty(), "{:?}", r.jobs);
        assert_eq!(r.suggestions.posted, 0);
        assert_eq!(r.landings.landed, 0);
        assert_eq!(r.experiments.cycles, r.status.as_ref().unwrap().cycles);
        assert_eq!(r.owner.questions, 1);
    }
    #[test]
    fn build_report_counts_what_research_left_behind() {
        let _serial = crate::test_helpers::serial();
        let _guard = cycle_guard();
        let s = cycle_ready();
        join_test_agent(&s, "card-writer");
        let research = report_job(
            &s,
            "reflect",
            "Research (checks): the project's own checks of demo",
            "research:demo:20260906T100000Z",
            "done",
            1,
        );
        let daily = report_job(
            &s,
            "reflect",
            "Daily reflect: find and fix one provable Tier 0 issue",
            "reflect:demo:2026-09-06",
            "done",
            0,
        );
        s.conn().unwrap().execute(
            "INSERT INTO runs (id, job_id, agent, project, started_at, finished_at, status, commits) VALUES (?, ?, 'card-writer', 'demo', ?, ?, 'done', 0)",
            rusqlite::params![format!("run-{}", daily.id), daily.id, s.now(), s.now()],
        ).unwrap();
        let post = |kind: &str,
                    session: &str,
                    summary: &str,
                    body: &str,
                    extra: Option<(&str, &str, &str)>| {
            let mut input = hive_board::PostInput {
                project: "demo".into(),
                area: "evolution".into(),
                thread: "research".into(),
                kind: kind.into(),
                agent: "card-writer".into(),
                session: session.into(),
                summary: summary.into(),
                body: body.into(),
                ..Default::default()
            };
            if let Some((on, vote, thread)) = extra {
                input.on = on.into();
                input.vote = vote.into();
                input.thread = thread.into();
            }
            hive_board::create_post(&s, input).unwrap()
        };
        post(
            "suggestion",
            &format!("run-{}", research.id),
            "Make the flaky test deterministic",
            "Class: operating-layer\nFile: internal/x/y_test.go\nVariable: fix the clock\nHypothesis: go test passes 10 times\nTier: 0\nSignal: internal/x/y_test.go",
            None,
        );
        post(
            "suggestion",
            &format!("run-{}", research.id),
            "A one-liner without a card",
            "",
            None,
        );
        post(
            "finding",
            &format!("run-{}", research.id),
            "The lint step is not in CI",
            "",
            None,
        );
        post(
            "answer",
            &format!("run-{}", research.id),
            "The scorer lives in score.go",
            "",
            None,
        );
        let target = cardless_suggestion(&s, "shape", "Shorten the daily brief", &["up"]);
        post(
            "vote",
            &format!("run-{}", research.id),
            "up",
            "",
            Some((&target.id, "up", &target.thread)),
        );
        post(
            "finding",
            &format!("run-{}", daily.id),
            "Daily reflect finding",
            "",
            None,
        );
        post("suggestion", "", "Interactive suggestion", "", None);
        let r = build_report(&s, "demo", 0).unwrap();
        assert_eq!(
            r.research,
            Research {
                jobs: 1,
                suggestions: 2,
                cards: 1,
                votes: 1,
                findings: 1,
                answers: 1
            }
        );
        let got: std::collections::BTreeMap<_, _> =
            r.jobs.iter().map(|j| (j.kind.as_str(), j)).collect();
        assert_eq!(got["research"].done_changed, 1);
        assert_eq!(got["reflect"].done_unchanged, 1);
        assert_eq!(got["reflect"].done_changed, 0);
        let text = report_rows(&r)
            .into_iter()
            .map(|row| row.join(" | "))
            .collect::<Vec<_>>()
            .join("\n");
        assert!(text.contains("Research | 1 job(s); left 2 suggestion(s) (1 cards), 1 vote(s), 1 finding(s), 1 answer(s)"), "{text}");
        assert!(
            text.contains("Jobs research | 1 done with commits"),
            "{text}"
        );
    }

    #[test]
    fn a_conflicting_pull_request_is_one_failed_attempt() {
        // Under pull-request delivery the failed attempts are the pull
        // requests that conflict with their base (`land.pr-conflict`), each
        // recorded again on every pass while it stands: one per number.
        let _serial = crate::test_helpers::serial();
        let _guard = cycle_guard();
        let s = cycle_ready();
        join_test_agent(&s, "card-writer");
        let now = DateTime::parse_from_rfc3339(&s.now())
            .unwrap()
            .with_timezone(&Utc);
        let iso = |d: DateTime<Utc>| d.format("%Y-%m-%dT%H:%M:%SZ").to_string();
        let job = report_job(&s, "task", "Task: landed", "board", "done", 1);
        let conn = s.conn().unwrap();
        for (action, minutes, detail) in [
            (
                "land.landed",
                50,
                serde_json::json!({"project": "demo", "job": job.id}),
            ),
            (
                "land.pr-conflict",
                40,
                serde_json::json!({"project": "demo", "kind": "job", "number": 7, "files": ["a.rs"]}),
            ),
            (
                "land.pr-conflict",
                30,
                serde_json::json!({"project": "demo", "kind": "job", "number": 7, "files": ["a.rs"]}),
            ),
            (
                "land.pr-conflict",
                20,
                serde_json::json!({"project": "demo", "kind": "task", "number": 9, "files": ["b.rs"]}),
            ),
            (
                "land.pr-conflict",
                20,
                serde_json::json!({"project": "other", "kind": "job", "number": 7, "files": ["a.rs"]}),
            ),
            (
                "land.pr-conflict",
                60 * 24 * 8,
                serde_json::json!({"project": "demo", "kind": "job", "number": 3, "files": ["c.rs"]}),
            ),
        ] {
            conn.execute(
                "INSERT INTO events (at, actor, action, subject, detail) VALUES (?, 'daemon', ?, 'demo', ?)",
                params![
                    iso(now - Duration::minutes(minutes)),
                    action,
                    detail.to_string()
                ],
            )
            .unwrap();
        }
        drop(conn);
        let since = iso(now - Duration::days(7));
        let w = improver_window_for(&s, Some("demo"), &since, None).unwrap();
        assert_eq!((w.landed, w.attempts), (1, 3), "{w:?}");
        assert!((w.first_pass_pct - 100.0 / 3.0).abs() < 1e-6, "{w:?}");
        // Across projects the same number elsewhere is another pull request.
        let all = improver_window_for(&s, None, &since, None).unwrap();
        assert_eq!((all.landed, all.attempts), (1, 4), "{all:?}");
    }

    #[test]
    fn a_held_pull_request_is_one_failed_attempt() {
        // A pull request the delivery pass holds (`land.pr-held` with its
        // number) is a failed attempt, once per number however many passes
        // record it, and once only when it also conflicted; a hold with no
        // pull request yet (no number) is not one.
        let _serial = crate::test_helpers::serial();
        let _guard = cycle_guard();
        let s = cycle_ready();
        join_test_agent(&s, "card-writer");
        let now = DateTime::parse_from_rfc3339(&s.now())
            .unwrap()
            .with_timezone(&Utc);
        let iso = |d: DateTime<Utc>| d.format("%Y-%m-%dT%H:%M:%SZ").to_string();
        let job = report_job(&s, "task", "Task: landed", "board", "done", 1);
        let conn = s.conn().unwrap();
        for (action, minutes, detail) in [
            (
                "land.merged",
                50,
                serde_json::json!({"project": "demo", "job": job.id, "number": 4}),
            ),
            (
                "land.pr-held",
                40,
                serde_json::json!({"project": "demo", "kind": "job", "number": 7, "note": "rebuild conflicts"}),
            ),
            (
                "land.pr-held",
                30,
                serde_json::json!({"project": "demo", "kind": "job", "number": 7, "note": "rebuild conflicts"}),
            ),
            (
                "land.pr-conflict",
                25,
                serde_json::json!({"project": "demo", "kind": "job", "number": 7, "files": ["a.rs"]}),
            ),
            (
                "land.pr-held",
                20,
                serde_json::json!({"project": "demo", "job": "j-2", "work": "b", "note": "gh pr create failed"}),
            ),
            (
                "land.pr-held",
                20,
                serde_json::json!({"project": "other", "kind": "job", "number": 7, "note": "held"}),
            ),
        ] {
            conn.execute(
                "INSERT INTO events (at, actor, action, subject, detail) VALUES (?, 'daemon', ?, 'demo', ?)",
                params![
                    iso(now - Duration::minutes(minutes)),
                    action,
                    detail.to_string()
                ],
            )
            .unwrap();
        }
        drop(conn);
        let since = iso(now - Duration::days(7));
        let w = improver_window_for(&s, Some("demo"), &since, None).unwrap();
        assert_eq!((w.landed, w.attempts), (1, 2), "{w:?}");
        assert!((w.first_pass_pct - 50.0).abs() < 1e-6, "{w:?}");
        let all = improver_window_for(&s, None, &since, None).unwrap();
        assert_eq!((all.landed, all.attempts), (1, 3), "{all:?}");
    }
}
