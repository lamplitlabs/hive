//! Read-only CLI projections. A closed task is not evidence of a merge.
use crate::{
    Job, Task, WaitsOn, delivery::field, lifecycle::lifecycle_with_events, measures, proof,
};
use anyhow::{Context, Result, ensure};
use hive_store::Store;
use rusqlite::OptionalExtension;
use serde::Serialize;

#[derive(Serialize)]
pub(crate) struct Receipt {
    outcome: &'static str,
    note: String,
    waits_on: WaitsOn,
    #[serde(skip_serializing_if = "String::is_empty")]
    url: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    sha: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    reviewer: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    proof: Option<proof::TaskProof>,
}

impl Receipt {
    pub(crate) fn line(&self) -> String {
        let mut parts = vec![format!("Delivery: {}", self.outcome.replace('_', " "))];
        if !self.note.is_empty() {
            parts.push(self.note.clone());
        }
        if !self.url.is_empty() {
            parts.push(self.url.clone());
        }
        if !self.sha.is_empty() {
            parts.push(format!("sha {}", self.sha));
        }
        if !self.reviewer.is_empty() {
            parts.push(format!("reviewer {}", self.reviewer));
        }
        if let Some(p) = &self.proof {
            let met = p
                .items
                .iter()
                .filter(|i| i.state == proof::ProofState::Met)
                .count();
            parts.push(format!("proof {met}/{} met", p.items.len()));
        }
        parts.join(" · ")
    }
}

pub(crate) fn receipt(s: &Store, task: &Task, jobs: &[Job]) -> Result<Receipt> {
    let (life, events) = lifecycle_with_events(s, task)?;
    // Only the newest task PR counts. In particular a step, an older PR,
    // and another task's contemporaneous merge cannot close this task.
    let last = events.iter().rev().find(|e| {
        matches!(
            e.action.as_str(),
            "land.pr" | "land.merged" | "land.pr-closed" | "land.pr-held"
        ) && field(&e.detail, "task") == task.id
    });
    let action = last.map_or("", |e| e.action.as_str());
    let detail = last.map_or("", |e| e.detail.as_str());
    let number = field(detail, "number").parse::<i64>().unwrap_or_default();
    let mut out = Receipt {
        outcome: "pending",
        note: life.note,
        waits_on: life.waits_on,
        url: field(detail, "url"),
        sha: String::new(),
        reviewer: life
            .proof
            .as_ref()
            .map(|p| p.by.clone())
            .unwrap_or_default(),
        proof: life.proof,
    };
    if number > 0 {
        let id = number.to_string();
        for e in events
            .iter()
            .rev()
            .filter(|e| field(&e.detail, "number") == id)
        {
            if out.url.is_empty() && e.action == "land.pr" {
                out.url = field(&e.detail, "url");
            }
            // A merge can be performed by the runner on the owner's behalf.
            // Never label that actor as the reviewer.
            if out.reviewer.is_empty()
                && matches!(e.action.as_str(), "review.changes" | "review.owner")
            {
                out.reviewer = e.actor.clone();
            }
        }
    }
    let has = |status: &str| jobs.iter().any(|j| j.status == status);
    out.outcome = match task.status.as_str() {
        "cancelled" => "cancelled",
        _ if life.waits_on == WaitsOn::Owner => "blocked",
        _ if action == "land.merged" && number > 0 => {
            out.sha = field(detail, "sha");
            if out.sha.is_empty() {
                // A later forge lookup can supply the merge SHA. A head SHA is not it.
                out.sha = s.conn()?.query_row(
                    "SELECT detail FROM events WHERE subject=? AND action='land.evidence' \
                     AND json_valid(detail) AND json_extract(detail, '$.merged_seq')=? ORDER BY seq DESC LIMIT 1",
                    rusqlite::params![task.project, last.unwrap().seq], |r| r.get::<_, String>(0),
                ).optional()?.map(|d| field(&d, "sha")).unwrap_or_default();
            }
            if field(detail, "landed") == "base unchanged" {
                out.note = format!("#{number} closed without changing the base");
                "already_present"
            } else {
                "delivered"
            }
        }
        "done" => {
            out.note = "closed without a recorded task merge".into();
            "unknown"
        }
        _ if has("leased") || life.waits_on == WaitsOn::Agent => "running",
        _ if has("blocked") => "blocked",
        _ if has("queued") => "queued",
        _ if has("waiting") => "waiting",
        _ if matches!(action, "land.pr-held" | "land.pr-closed") => "blocked",
        _ if action == "land.pr" => "in_review",
        _ if has("failed") => "blocked",
        _ => "pending",
    };
    Ok(out)
}

#[derive(Serialize)]
pub(crate) struct Latency {
    pub group: &'static str,
    pub jobs: usize,
    pub p90_seconds: Option<i64>,
}

/// First start per job, not one queue wait per retry. Apply the time window
/// after taking the first start so old jobs retried today do not reappear.
pub(crate) fn latency(s: &Store, project: &str, days: i64) -> Result<Vec<Latency>> {
    ensure!(days > 0, "--days must be positive");
    let until = measures::seconds_of(&s.now()).context("invalid store clock")?;
    let since = until - days * 86_400;
    let conn = s.conn()?;
    let mut stmt = conn.prepare(
        "SELECT j.kind, j.source, j.created_at, MIN(r.started_at) \
         FROM jobs j JOIN runs r ON r.job_id=j.id AND r.project=j.project \
         WHERE (?1='' OR j.project=?1) AND r.started_at<>'' GROUP BY j.id",
    )?;
    let mut rows = stmt.query([project])?;
    let mut groups = [("task", vec![]), ("review", vec![]), ("background", vec![])];
    while let Some(row) = rows.next()? {
        let (Some(created), Some(started)) = (
            measures::seconds_of(&row.get::<_, String>(2)?),
            measures::seconds_of(&row.get::<_, String>(3)?),
        ) else {
            continue;
        };
        if started < created || !(since..=until).contains(&started) {
            continue;
        }
        let index = match row.get::<_, String>(0)?.as_str() {
            "review" => 1,
            "task" => 0,
            _ if hive_store::task_source_id(&row.get::<_, String>(1)?).is_some() => 0,
            _ => 2,
        };
        groups[index].1.push(started - created);
    }
    Ok(groups
        .into_iter()
        .map(|(group, mut waits)| {
            waits.sort_unstable();
            Latency {
                group,
                jobs: waits.len(),
                p90_seconds: (!waits.is_empty()).then(|| measures::p90(&waits)),
            }
        })
        .collect())
}
