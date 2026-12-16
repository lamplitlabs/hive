//! Scheduled prompts for top-level Work sessions. The harness interprets
//! the schedule; the store arbitrates each occurrence between wake loops.
use crate::store::{Store, Tx, input_err};
use anyhow::Result;
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct WorkAutomation {
    pub id: i64,
    pub conversation_id: String,
    pub title: String,
    pub prompt: String,
    /// Canonical JSON supplied by the harness.
    pub schedule: String,
    /// UTC epoch seconds.
    pub next_at: i64,
}

const COLS: &str = "id, conversation_id, title, prompt, schedule, next_at";
const ELIGIBLE: &str =
    "EXISTS (SELECT 1 FROM conversations WHERE id = work_automations.conversation_id
    AND mode = 'work' AND parent = '' AND status IN ('idle', 'ended'))";

fn scan(r: &rusqlite::Row<'_>) -> rusqlite::Result<WorkAutomation> {
    Ok(WorkAutomation {
        id: r.get(0)?,
        conversation_id: r.get(1)?,
        title: r.get(2)?,
        prompt: r.get(3)?,
        schedule: r.get(4)?,
        next_at: r.get(5)?,
    })
}

impl Store {
    /// A retry returns the existing automation, including its original title
    /// and its current due time. Registering during a running turn is normal.
    pub fn work_automation_create(
        &self,
        conversation_id: &str,
        title: &str,
        prompt: &str,
        schedule: &str,
        next_at: i64,
    ) -> Result<WorkAutomation> {
        let cap = self.setting_int("schedule.max_per_project");
        // BEGIN IMMEDIATE serializes the duplicate and quota checks with insertion.
        let tx = self.begin()?;
        let lookup = format!(
            "SELECT {COLS} FROM work_automations
             WHERE conversation_id = ? AND prompt = ? AND schedule = ?"
        );
        if let Some(existing) = tx
            .query_row(&lookup, params![conversation_id, prompt, schedule], scan)
            .optional()?
        {
            tx.commit()?;
            return Ok(existing);
        }
        if cap > 0 {
            let held: i64 = tx.query_row(
                "SELECT count(*) FROM work_automations WHERE conversation_id = ?",
                [conversation_id],
                |r| r.get(0),
            )?;
            if held >= cap {
                return Err(input_err(format!(
                    "This session already has {held} automations. Cancel one first (schedule.max_per_project)."
                )));
            }
        }
        let insert = format!(
            "INSERT INTO work_automations (conversation_id, title, prompt, schedule, next_at)
             SELECT id, ?2, ?3, ?4, ?5 FROM conversations
             WHERE id = ?1 AND mode = 'work' AND parent = '' AND status != 'archived'
             RETURNING {COLS}"
        );
        let created = tx
            .query_row(
                &insert,
                params![conversation_id, title, prompt, schedule, next_at],
                scan,
            )
            .optional()?
            .ok_or_else(|| {
                input_err("An automation needs a top-level Work session that is not archived")
            })?;
        tx.commit()?;
        Ok(created)
    }

    pub fn work_automations(&self, conversation_id: &str) -> Result<Vec<WorkAutomation>> {
        let conn = self.conn()?;
        let mut stmt = conn.prepare(&format!(
            "SELECT {COLS} FROM work_automations WHERE conversation_id = ? ORDER BY next_at, id"
        ))?;
        Ok(stmt
            .query_map([conversation_id], scan)?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub fn work_automation_cancel(&self, conversation_id: &str, id: i64) -> Result<bool> {
        Ok(self.conn()?.execute(
            "DELETE FROM work_automations WHERE conversation_id = ? AND id = ?",
            params![conversation_id, id],
        )? == 1)
    }

    /// Read a bounded batch, oldest first. Busy sessions keep their due time.
    /// An ended agent (e.g. a transient startup failure) can start fresh
    /// on the next wake; it does not mean the conversation was closed.
    pub fn work_automations_due(&self, now: i64) -> Result<Vec<WorkAutomation>> {
        let conn = self.conn()?;
        let mut stmt = conn.prepare(&format!(
            "SELECT {COLS} FROM work_automations WHERE next_at <= ? AND {ELIGIBLE}
             ORDER BY next_at, id LIMIT 64"
        ))?;
        Ok(stmt
            .query_map([now], scan)?
            .collect::<rusqlite::Result<_>>()?)
    }
}

impl Tx {
    /// Consume one occurrence in the same transaction as its wake event.
    /// Return false if claimed elsewhere, cancelled or no longer eligible.
    pub fn work_automation_claim(
        &self,
        due: &WorkAutomation,
        next_at: Option<i64>,
    ) -> Result<bool> {
        let guard = format!("id = ?1 AND conversation_id = ?2 AND next_at = ?3 AND {ELIGIBLE}");
        let changed = match next_at {
            Some(next) if next <= due.next_at => return Ok(false),
            Some(next) => self.execute(
                &format!("UPDATE work_automations SET next_at = ?4 WHERE {guard}"),
                params![due.id, due.conversation_id, due.next_at, next],
            )?,
            None => self.execute(
                &format!("DELETE FROM work_automations WHERE {guard}"),
                params![due.id, due.conversation_id, due.next_at],
            )?,
        };
        Ok(changed == 1)
    }
}
