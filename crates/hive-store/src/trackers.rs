//! Issue trackers whose open issues become tasks, and the link between each
//! imported issue and its task.
//!
//! A tracker is one filter in one outside system (a Jira project, a GitHub
//! repository, ...) feeding one Hive project. Hive only reads it. The secret
//! that signs in is kept as a `hive_cred` reference, never as itself.

use crate::store::{Store, input_err};
use crate::tracker_kinds::{in_sentence, tracker_kind, tracker_kind_title};
use anyhow::Result;
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;

pub const TRACKER_EVERY_DEFAULT: i64 = 15;
pub const TRACKER_EVERY_RANGE: (i64, i64) = (5, 1440);
pub const TRACKER_MAX_OPEN_DEFAULT: i64 = 10;
pub const TRACKER_MAX_OPEN_RANGE: (i64, i64) = (1, 100);
pub const TRACKER_PRIORITY_DEFAULT: i64 = 10;
pub const TRACKER_PRIORITY_RANGE: (i64, i64) = (0, 100);
/// The meta row that keeps the last id given out, so a removed tracker's id
/// is never given to another (a task's origin names the id for good).
const LAST_ID_META: &str = "trackers.last_id";
/// The longest wait a run of failed reads backs off to, in minutes.
const BACKOFF_CAP_MINUTES: i64 = 1440;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Tracker {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub kind_title: String,
    pub project: String,
    pub url: String,
    pub scope: String,
    pub filter: String,
    pub auth: String,
    pub auth_user: String,
    pub secret_ref: String,
    pub status: String,
    pub every_minutes: i64,
    pub max_open: i64,
    pub priority: i64,
    pub last_sync_at: String,
    pub last_sync_ok: Option<bool>,
    pub last_sync_note: String,
    pub next_sync_at: String,
    pub created_by: String,
    pub created_at: String,
    pub updated_at: String,
    /// Issues it ever imported.
    pub linked: i64,
    /// Of them, tasks that are not done or cancelled.
    pub open_tasks: i64,
    /// Reads that failed in a row.
    #[serde(skip)]
    pub failures: i64,
}

impl Tracker {
    pub fn enabled(&self) -> bool {
        self.status == "enabled"
    }

    /// The agent name its tasks are filed under.
    pub fn author(&self) -> String {
        format!("tracker-{}", self.name)
    }
}

/// What `add`, `update` and a try take: only the fields that are given.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub struct TrackerPatch {
    pub name: Option<String>,
    pub kind: Option<String>,
    pub project: Option<String>,
    pub url: Option<String>,
    pub scope: Option<String>,
    pub filter: Option<String>,
    pub auth: Option<String>,
    pub auth_user: Option<String>,
    pub secret_ref: Option<String>,
    pub every_minutes: Option<i64>,
    pub max_open: Option<i64>,
    pub priority: Option<i64>,
}

/// One imported issue and the task it became.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct TrackerLink {
    pub tracker_id: String,
    pub external_id: String,
    #[serde(skip)]
    pub project: String,
    pub key: String,
    pub url: String,
    pub task_id: String,
    /// The task's status now; empty when the task is gone.
    pub task_status: String,
    pub title: String,
    /// The tracker's own status word as last read.
    pub status: String,
    /// `open`, `closed` (done in the tracker) or `gone` (no longer matches).
    pub state: String,
    #[serde(skip)]
    pub digest: String,
    pub first_seen_at: String,
    pub last_seen_at: String,
}

/// The issue a task was imported from, as the console shows it on the task.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct TaskExternal {
    pub tracker_id: String,
    pub tracker_name: String,
    pub kind: String,
    pub kind_title: String,
    pub key: String,
    pub url: String,
    pub status: String,
    pub state: String,
}

const COLS: &str = "t.id, t.name, t.kind, t.project, t.url, t.scope, t.filter, t.auth, t.auth_user, t.secret_ref, t.status, t.every_minutes, t.max_open, t.priority, t.last_sync_at, t.last_sync_ok, t.last_sync_note, t.next_sync_at, t.failures, t.created_by, t.created_at, t.updated_at, \
 (SELECT COUNT(*) FROM tracker_links l WHERE l.tracker_id = t.id), \
 (SELECT COUNT(*) FROM tracker_links l JOIN tasks k ON k.id = l.task_id WHERE l.tracker_id = t.id AND k.status NOT IN ('done','cancelled'))";

fn scan(r: &rusqlite::Row<'_>) -> rusqlite::Result<Tracker> {
    let kind: String = r.get(2)?;
    let ok: Option<i64> = r.get(15)?;
    Ok(Tracker {
        id: r.get(0)?,
        name: r.get(1)?,
        kind_title: tracker_kind_title(&kind).to_string(),
        kind,
        project: r.get(3)?,
        url: r.get(4)?,
        scope: r.get(5)?,
        filter: r.get(6)?,
        auth: r.get(7)?,
        auth_user: r.get(8)?,
        secret_ref: r.get(9)?,
        status: r.get(10)?,
        every_minutes: r.get(11)?,
        max_open: r.get(12)?,
        priority: r.get(13)?,
        last_sync_at: r.get(14)?,
        last_sync_ok: ok.map(|v| v != 0),
        last_sync_note: r.get(16)?,
        next_sync_at: r.get(17)?,
        failures: r.get(18)?,
        created_by: r.get(19)?,
        created_at: r.get(20)?,
        updated_at: r.get(21)?,
        linked: r.get(22)?,
        open_tasks: r.get(23)?,
    })
}

const LINK_COLS: &str = "l.tracker_id, l.external_id, l.project, l.key, l.url, l.task_id, COALESCE(k.status, ''), l.title, l.status, l.state, l.digest, l.first_seen_at, l.last_seen_at";
const LINK_FROM: &str = "FROM tracker_links l LEFT JOIN tasks k ON k.id = l.task_id";

fn scan_link(r: &rusqlite::Row<'_>) -> rusqlite::Result<TrackerLink> {
    Ok(TrackerLink {
        tracker_id: r.get(0)?,
        external_id: r.get(1)?,
        project: r.get(2)?,
        key: r.get(3)?,
        url: r.get(4)?,
        task_id: r.get(5)?,
        task_status: r.get(6)?,
        title: r.get(7)?,
        status: r.get(8)?,
        state: r.get(9)?,
        digest: r.get(10)?,
        first_seen_at: r.get(11)?,
        last_seen_at: r.get(12)?,
    })
}

/// A refusal in the three parts the command and the console both show.
fn refuse(what: impl AsRef<str>, why: impl AsRef<str>, fix: impl AsRef<str>) -> anyhow::Error {
    input_err(format!(
        "{}\n  why: {}\n  fix: {}",
        what.as_ref(),
        why.as_ref(),
        fix.as_ref()
    ))
}

/// `at` plus `minutes`, in the store's time format; `at` itself when it is
/// no time.
fn plus_minutes(at: &str, minutes: i64) -> String {
    chrono::DateTime::parse_from_rfc3339(at)
        .map(|t| {
            (t.with_timezone(&chrono::Utc) + chrono::Duration::minutes(minutes))
                .format("%Y-%m-%dT%H:%M:%SZ")
                .to_string()
        })
        .unwrap_or_else(|_| at.to_string())
}

/// How long to wait after a read: the tracker's own cadence, doubled for
/// every failed read in a row, a day at most.
fn wait_minutes(every: i64, failures: i64) -> i64 {
    let doubled = every.saturating_mul(1i64 << failures.clamp(0, 12));
    doubled.clamp(every, BACKOFF_CAP_MINUTES.max(every))
}

fn in_range(what: &str, v: i64, (lo, hi): (i64, i64), fix: &str) -> Result<()> {
    if v < lo || v > hi {
        return Err(refuse(
            format!("Invalid {what} {v}"),
            format!("it is a whole number from {lo} to {hi}"),
            fix,
        ));
    }
    Ok(())
}

fn check_url(url: &str, label: &str, placeholder: &str) -> Result<()> {
    let rest = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"));
    let bad = |why: &str| {
        refuse(
            format!("Invalid address {url:?}"),
            why,
            format!("give the {} as {placeholder}", in_sentence(label)),
        )
    };
    let Some(rest) = rest else {
        return Err(bad("an address starts with https:// (or http://)"));
    };
    if rest.is_empty() || rest.starts_with('/') {
        return Err(bad("it names no server"));
    }
    if url.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(bad("an address has no spaces in it"));
    }
    if url.contains(['?', '#']) {
        return Err(bad(
            "it carries a question mark or a hash: that is a page's address, not the site's",
        ));
    }
    let server = rest.split('/').next().unwrap_or_default();
    if server.contains('@') {
        return Err(bad(
            "it carries a user name: the sign-in goes in its own fields, never in the address",
        ));
    }
    Ok(())
}

impl Store {
    /// The tracker `patch` describes on top of `base` (none: a new one, with
    /// its kind's defaults), checked but not saved. A try reads through it.
    pub fn tracker_draft(&self, base: Option<&Tracker>, patch: &TrackerPatch) -> Result<Tracker> {
        let text = |v: &Option<String>| v.as_ref().map(|s| s.trim().to_string());
        let kind_word = text(&patch.kind)
            .or_else(|| base.map(|b| b.kind.clone()))
            .unwrap_or_default();
        let Some(kind) = tracker_kind(&kind_word) else {
            return Err(refuse(
                if kind_word.is_empty() {
                    "A tracker needs a kind".to_string()
                } else {
                    format!("Invalid kind {kind_word:?}")
                },
                format!(
                    "Hive reads {}",
                    crate::tracker_kinds::TRACKER_KINDS
                        .iter()
                        .map(|k| k.kind)
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
                "hive tracker kinds",
            ));
        };
        let mut t = base.cloned().unwrap_or_else(|| Tracker {
            url: kind.url.default.to_string(),
            filter: kind.filter.default.to_string(),
            auth: kind.auths[0].name.to_string(),
            status: "enabled".to_string(),
            every_minutes: TRACKER_EVERY_DEFAULT,
            max_open: TRACKER_MAX_OPEN_DEFAULT,
            priority: TRACKER_PRIORITY_DEFAULT,
            ..Tracker::default()
        });
        t.kind = kind.kind.to_string();
        t.kind_title = kind.title.to_string();
        if let Some(v) = text(&patch.name) {
            t.name = v;
        }
        if let Some(v) = text(&patch.project) {
            t.project = v;
        }
        if let Some(v) = text(&patch.url) {
            t.url = if v.is_empty() {
                kind.url.default.to_string()
            } else {
                v
            };
        }
        if let Some(v) = text(&patch.scope) {
            t.scope = v;
        }
        if let Some(v) = text(&patch.filter) {
            t.filter = v;
        }
        if let Some(v) = text(&patch.auth)
            && !v.is_empty()
        {
            t.auth = v;
        }
        if let Some(v) = text(&patch.auth_user) {
            t.auth_user = v;
        }
        if let Some(v) = text(&patch.secret_ref) {
            t.secret_ref = v;
        }
        if let Some(v) = patch.every_minutes {
            t.every_minutes = v;
        }
        if let Some(v) = patch.max_open {
            t.max_open = v;
        }
        if let Some(v) = patch.priority {
            t.priority = v;
        }

        if !crate::is_slug(&t.name) {
            return Err(refuse(
                if t.name.is_empty() {
                    "A tracker needs a name".to_string()
                } else {
                    format!("Invalid name {:?}", t.name)
                },
                "the name is how you and the board refer to it: lowercase letters, digits and dashes",
                "pick a short one, such as shop-jira",
            ));
        }
        if t.project.is_empty() {
            return Err(refuse(
                "A tracker needs a project",
                "its issues are filed as tasks of one Hive project",
                "name the project (see hive projects)",
            ));
        }
        if t.project != crate::store::COMMONS_SLUG && self.project(&t.project)?.is_none() {
            return Err(refuse(
                format!("No project {}", t.project),
                "it is not registered in this store",
                "hive projects",
            ));
        }
        check_url(&t.url, kind.url.label, kind.url.placeholder)?;
        t.url = t.url.trim_end_matches('/').to_string();
        for (what, value, limit) in [("scope", &t.scope, 200), ("filter", &t.filter, 2000)] {
            if value.chars().count() > limit || value.contains(['\n', '\r', '\0']) {
                return Err(refuse(
                    format!("Invalid {what}"),
                    format!("it is one line of at most {limit} characters"),
                    "shorten it",
                ));
            }
        }
        if kind.scope.required && t.scope.is_empty() {
            return Err(refuse(
                format!(
                    "A {} tracker needs its {}",
                    kind.title,
                    in_sentence(kind.scope.label)
                ),
                kind.scope.help,
                format!("give it as {}", kind.scope.placeholder),
            ));
        }
        if kind.is_jira() && t.filter.to_ascii_lowercase().contains("order by") {
            return Err(refuse(
                "Invalid filter: leave ORDER BY out",
                "Hive reads the oldest issue first and adds the order itself",
                "write the condition only, such as labels = hive",
            ));
        }
        let Some(auth) = kind.auth(&t.auth) else {
            return Err(refuse(
                format!("Invalid sign-in {:?} for {}", t.auth, kind.title),
                format!(
                    "{} takes {}",
                    kind.title,
                    kind.auths
                        .iter()
                        .map(|a| format!("{} ({})", a.name, in_sentence(a.label)))
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
                "pick one of them",
            ));
        };
        if auth.user_label.is_empty() {
            // This sign-in has no user: a value left from another choice goes.
            t.auth_user.clear();
        } else if t.auth_user.is_empty() {
            return Err(refuse(
                format!("The {} is missing", in_sentence(auth.user_label)),
                format!(
                    "{} signs in with it and the {}",
                    kind.title,
                    in_sentence(auth.secret_label)
                ),
                format!("give it, such as {}", auth.user_placeholder),
            ));
        } else if t.auth_user.contains([':', '\n', '\r']) || crate::secret_shaped(&t.auth_user) {
            return Err(refuse(
                format!("Invalid {}", in_sentence(auth.user_label)),
                "it is a plain user name or email, never a token or a password",
                format!("give it, such as {}", auth.user_placeholder),
            ));
        }
        if auth.secret_label.is_empty() {
            // The open sign-in keeps no secret.
            t.secret_ref.clear();
        } else {
            let why = "Hive keeps where the secret is, never the secret itself";
            let fix = format!("give a reference: {}", hive_cred::SHAPES);
            if t.secret_ref.is_empty() {
                return Err(refuse(
                    format!("Where is the {} kept?", in_sentence(auth.secret_label)),
                    why,
                    fix,
                ));
            }
            if hive_cred::is_private_key(t.secret_ref.as_bytes())
                || crate::secret_shaped(&t.secret_ref)
                || hive_cred::parse(&t.secret_ref).is_err()
            {
                // Never echo what was typed: it may be the secret.
                return Err(refuse("That is not a secret reference", why, fix));
            }
        }
        in_range(
            "minutes between reads",
            t.every_minutes,
            TRACKER_EVERY_RANGE,
            "15 is the usual",
        )?;
        in_range(
            "limit of open tasks",
            t.max_open,
            TRACKER_MAX_OPEN_RANGE,
            "10 is the usual",
        )?;
        in_range(
            "priority",
            t.priority,
            TRACKER_PRIORITY_RANGE,
            "0 low, 10 normal, 30 high, 50 urgent",
        )?;
        Ok(t)
    }

    pub fn add_tracker(&self, actor: &str, patch: &TrackerPatch) -> Result<Tracker> {
        let mut t = self.tracker_draft(None, patch)?;
        let now = self.now();
        t.created_by = actor.to_string();
        t.created_at = now.clone();
        t.updated_at = now.clone();
        // Due at once: the first read happens on the daemon's next pass.
        t.next_sync_at = now;
        let tx = self.begin()?;
        name_free(&tx, &t.name, "")?;
        let last: i64 = tx
            .query_row(
                "SELECT value FROM meta WHERE key = ?",
                [LAST_ID_META],
                |r| r.get::<_, String>(0),
            )
            .optional()?
            .and_then(|v| v.parse().ok())
            .unwrap_or(0);
        let held: Option<i64> = tx.query_row(
            "SELECT MAX(CAST(substr(id, 5) AS INTEGER)) FROM trackers",
            [],
            |r| r.get(0),
        )?;
        let n = last.max(held.unwrap_or(0)) + 1;
        t.id = format!("TRK-{n:03}");
        tx.execute(
            "INSERT INTO meta (key, value) VALUES (?, ?) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![LAST_ID_META, n.to_string()],
        )?;
        tx.execute(
            "INSERT INTO trackers (id, name, kind, project, url, scope, filter, auth, auth_user, secret_ref, status, every_minutes, max_open, priority, next_sync_at, created_by, created_at, updated_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            params![
                t.id, t.name, t.kind, t.project, t.url, t.scope, t.filter, t.auth, t.auth_user,
                t.secret_ref, t.status, t.every_minutes, t.max_open, t.priority, t.next_sync_at,
                t.created_by, t.created_at, t.updated_at
            ],
        )?;
        tx.event(actor, "tracker.added", &t.id, about(&t, json!({}))?)?;
        tx.commit()?;
        Ok(t)
    }

    pub fn update_tracker(&self, actor: &str, id: &str, patch: &TrackerPatch) -> Result<Tracker> {
        let old = self.tracker_by_id(id)?;
        let mut t = self.tracker_draft(Some(&old), patch)?;
        if old.linked > 0 {
            // An issue is remembered by the id its tracker gave it; another
            // product or repository numbers its issues anew.
            let frozen = if t.kind != old.kind {
                Some("kind")
            } else if !tracker_kind(&t.kind).is_some_and(|k| k.is_jira()) && t.scope != old.scope {
                Some("scope")
            } else {
                None
            };
            if let Some(what) = frozen {
                return Err(refuse(
                    format!("{} has imported issues; its {what} stays", old.name),
                    "the issues it imported are remembered by the numbers this one gave them",
                    "add a second tracker for the other one",
                ));
            }
        }
        let mut changed = Vec::new();
        for (name, a, b) in [
            ("name", &old.name, &t.name),
            ("kind", &old.kind, &t.kind),
            ("project", &old.project, &t.project),
            ("url", &old.url, &t.url),
            ("scope", &old.scope, &t.scope),
            ("filter", &old.filter, &t.filter),
            ("auth", &old.auth, &t.auth),
            ("auth_user", &old.auth_user, &t.auth_user),
            ("secret_ref", &old.secret_ref, &t.secret_ref),
        ] {
            if a != b {
                changed.push(name);
            }
        }
        for (name, a, b) in [
            ("every_minutes", old.every_minutes, t.every_minutes),
            ("max_open", old.max_open, t.max_open),
            ("priority", old.priority, t.priority),
        ] {
            if a != b {
                changed.push(name);
            }
        }
        if changed.is_empty() {
            return Ok(old);
        }
        t.updated_at = self.now();
        // What it reads changed: read again at once, and forget the backoff.
        let reads = changed.iter().any(|c| {
            [
                "url",
                "scope",
                "filter",
                "auth",
                "auth_user",
                "secret_ref",
                "kind",
            ]
            .contains(c)
        });
        if reads {
            t.next_sync_at = t.updated_at.clone();
            t.failures = 0;
        }
        let tx = self.begin()?;
        name_free(&tx, &t.name, &t.id)?;
        tx.execute(
            "UPDATE trackers SET name = ?, kind = ?, project = ?, url = ?, scope = ?, filter = ?, auth = ?, auth_user = ?, secret_ref = ?, every_minutes = ?, max_open = ?, priority = ?, next_sync_at = ?, failures = ?, updated_at = ? WHERE id = ?",
            params![
                t.name, t.kind, t.project, t.url, t.scope, t.filter, t.auth, t.auth_user,
                t.secret_ref, t.every_minutes, t.max_open, t.priority, t.next_sync_at, t.failures,
                t.updated_at, t.id
            ],
        )?;
        tx.event(
            actor,
            "tracker.updated",
            &t.id,
            about(&t, json!({"changed": changed}))?,
        )?;
        tx.commit()?;
        Ok(t)
    }

    pub fn set_tracker_status(&self, actor: &str, id: &str, status: &str) -> Result<Tracker> {
        if status != "enabled" && status != "disabled" {
            return Err(refuse(
                format!("Invalid status {status:?}"),
                "a tracker is enabled or disabled (paused)",
                "pass enabled or disabled",
            ));
        }
        let mut t = self.tracker_by_id(id)?;
        if t.status == status {
            return Ok(t);
        }
        t.status = status.to_string();
        t.updated_at = self.now();
        if t.enabled() {
            t.next_sync_at = t.updated_at.clone();
            t.failures = 0;
        }
        let tx = self.begin()?;
        tx.execute(
            "UPDATE trackers SET status = ?, next_sync_at = ?, failures = ?, updated_at = ? WHERE id = ?",
            params![t.status, t.next_sync_at, t.failures, t.updated_at, t.id],
        )?;
        tx.event(
            actor,
            if t.enabled() {
                "tracker.enabled"
            } else {
                "tracker.disabled"
            },
            &t.id,
            about(&t, json!({}))?,
        )?;
        tx.commit()?;
        Ok(t)
    }

    /// Removes the tracker and its memory of issues. The tasks it filed stay
    /// as they are; the count of them comes back.
    pub fn remove_tracker(&self, actor: &str, id: &str) -> Result<(Tracker, i64)> {
        let t = self.tracker_by_id(id)?;
        let tx = self.begin()?;
        let kept: i64 = tx.query_row(
            "SELECT COUNT(DISTINCT l.task_id) FROM tracker_links l JOIN tasks k ON k.id = l.task_id WHERE l.tracker_id = ?",
            [&t.id],
            |r| r.get(0),
        )?;
        tx.execute("DELETE FROM tracker_links WHERE tracker_id = ?", [&t.id])?;
        tx.execute("DELETE FROM trackers WHERE id = ?", [&t.id])?;
        tx.event(
            actor,
            "tracker.removed",
            &t.id,
            about(&t, json!({"tasks_kept": kept}))?,
        )?;
        tx.commit()?;
        Ok((t, kept))
    }

    /// The trackers of `project`, or every one when it is empty.
    pub fn trackers(&self, project: &str) -> Result<Vec<Tracker>> {
        let conn = self.conn()?;
        let mut stmt = conn.prepare(&format!(
            "SELECT {COLS} FROM trackers t WHERE (?1 = '' OR t.project = ?1) ORDER BY t.id"
        ))?;
        let rows = stmt.query_map([project.trim()], scan)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn tracker_by_id(&self, id: &str) -> Result<Tracker> {
        let conn = self.conn()?;
        conn.query_row(
            &format!("SELECT {COLS} FROM trackers t WHERE t.id = ?"),
            [id.trim()],
            scan,
        )
        .optional()?
        .ok_or_else(|| {
            refuse(
                format!("No tracker {}", id.trim()),
                "no issue tracker has this id",
                "hive tracker list",
            )
        })
    }

    /// Finds a tracker by its id (`TRK-001`) or its name.
    pub fn tracker(&self, key: &str) -> Result<Tracker> {
        let key = key.trim();
        if key.starts_with("TRK-") {
            return self.tracker_by_id(key);
        }
        let conn = self.conn()?;
        conn.query_row(
            &format!("SELECT {COLS} FROM trackers t WHERE t.name = ?"),
            [key],
            scan,
        )
        .optional()?
        .ok_or_else(|| {
            refuse(
                format!("No tracker {key}"),
                "no issue tracker has this name",
                "hive tracker list",
            )
        })
    }

    /// The enabled trackers of `project` whose next read is due and that no
    /// read is running on.
    pub fn due_trackers(&self, project: &str, now: &str) -> Result<Vec<Tracker>> {
        let conn = self.conn()?;
        let mut stmt = conn.prepare(&format!(
            "SELECT {COLS} FROM trackers t WHERE t.project = ?1 AND t.status = 'enabled' AND t.next_sync_at <= ?2 AND t.sync_until <= ?2 ORDER BY t.next_sync_at, t.id"
        ))?;
        let rows = stmt.query_map(params![project, now], scan)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Takes the tracker for one read that may last `minutes`: false when
    /// another read of it is running. `record_tracker_sync` gives it back.
    pub fn claim_tracker_sync(&self, id: &str, minutes: i64) -> Result<bool> {
        let now = self.now();
        let conn = self.conn()?;
        let n = conn.execute(
            "UPDATE trackers SET sync_until = ?1 WHERE id = ?2 AND sync_until <= ?3",
            params![plus_minutes(&now, minutes.max(1)), id, now],
        )?;
        Ok(n > 0)
    }

    /// Writes down what a read found and when the next one is due. `counts`
    /// (matches, filed, ...) goes into the event, which is written only when
    /// `tell` is set: a read that found nothing new is not news.
    pub fn record_tracker_sync(
        &self,
        actor: &str,
        id: &str,
        ok: bool,
        note: &str,
        counts: Value,
        tell: bool,
    ) -> Result<Tracker> {
        let mut t = self.tracker_by_id(id)?;
        let note = clip(note, 2000);
        let flipped = t.last_sync_ok != Some(ok);
        t.last_sync_at = self.now();
        t.last_sync_ok = Some(ok);
        t.last_sync_note = note;
        t.failures = if ok { 0 } else { t.failures + 1 };
        t.next_sync_at = plus_minutes(&t.last_sync_at, wait_minutes(t.every_minutes, t.failures));
        let tx = self.begin()?;
        tx.execute(
            "UPDATE trackers SET last_sync_at = ?, last_sync_ok = ?, last_sync_note = ?, next_sync_at = ?, failures = ?, sync_until = '' WHERE id = ?",
            params![t.last_sync_at, i64::from(ok), t.last_sync_note, t.next_sync_at, t.failures, t.id],
        )?;
        if tell || flipped {
            let mut extra = json!({"ok": ok, "note": t.last_sync_note});
            if let (Some(into), Some(from)) = (extra.as_object_mut(), counts.as_object()) {
                for (k, v) in from {
                    into.insert(k.clone(), v.clone());
                }
            }
            tx.event(actor, "tracker.synced", &t.id, about(&t, extra)?)?;
        }
        tx.commit()?;
        Ok(t)
    }

    /// Records that someone tested the tracker's sign-in and filter.
    pub fn record_tracker_check(&self, actor: &str, id: &str, ok: bool, note: &str) -> Result<()> {
        let t = self.tracker_by_id(id)?;
        self.event(
            actor,
            "tracker.checked",
            &t.id,
            about(&t, json!({"ok": ok, "note": clip(note, 2000)}))?,
        )
    }

    /// The tracker's issues, the one seen last first; `limit` 0 for all.
    pub fn tracker_links(&self, id: &str, limit: usize) -> Result<Vec<TrackerLink>> {
        let conn = self.conn()?;
        let mut stmt = conn.prepare(&format!(
            "SELECT {LINK_COLS} {LINK_FROM} WHERE l.tracker_id = ?1 ORDER BY l.last_seen_at DESC, l.first_seen_at DESC, l.external_id DESC LIMIT ?2"
        ))?;
        let limit = if limit == 0 { -1 } else { limit as i64 };
        let rows = stmt.query_map(params![id, limit], scan_link)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Writes one issue's link, new or changed.
    pub fn put_tracker_link(&self, l: &TrackerLink) -> Result<()> {
        let conn = self.conn()?;
        conn.execute(
            "INSERT INTO tracker_links (tracker_id, external_id, project, key, url, task_id, title, status, state, digest, first_seen_at, last_seen_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12) \
             ON CONFLICT(tracker_id, external_id) DO UPDATE SET project = excluded.project, key = excluded.key, url = excluded.url, task_id = excluded.task_id, title = excluded.title, status = excluded.status, state = excluded.state, digest = excluded.digest, last_seen_at = excluded.last_seen_at",
            params![
                l.tracker_id, l.external_id, l.project, l.key, l.url, l.task_id, l.title,
                l.status, l.state, l.digest, l.first_seen_at, l.last_seen_at
            ],
        )?;
        Ok(())
    }

    /// An open task of `project` that a tracker since removed filed for the
    /// issue `key` at `url`, and that no tracker remembers: a tracker added
    /// again takes it up instead of filing the issue twice.
    pub fn tracker_orphan_task(
        &self,
        project: &str,
        key: &str,
        url: &str,
    ) -> Result<Option<String>> {
        if key.is_empty() || url.is_empty() {
            return Ok(None);
        }
        let conn = self.conn()?;
        Ok(conn
            .query_row(
                "SELECT t.id FROM tasks t JOIN task_revisions r ON r.task_id = t.id AND r.rev = t.current_rev \
                 WHERE t.project = ?1 AND t.status NOT IN ('done','cancelled') AND t.origin LIKE 'tracker:%' \
                 AND substr(t.origin, instr(substr(t.origin, 9), ':') + 9) = ?2 AND instr(r.brief, ?3) > 0 \
                 AND t.id NOT IN (SELECT task_id FROM tracker_links) ORDER BY t.id LIMIT 1",
                params![project, key, url],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// The issue each of `task_ids` was imported from, for those that were.
    pub fn task_externals(&self, task_ids: &[String]) -> Result<BTreeMap<String, TaskExternal>> {
        let mut out = BTreeMap::new();
        let conn = self.conn()?;
        for chunk in task_ids.chunks(400) {
            let marks = vec!["?"; chunk.len()].join(",");
            let mut stmt = conn.prepare(&format!(
                "SELECT l.task_id, l.tracker_id, t.name, t.kind, l.key, l.url, l.status, l.state \
                 FROM tracker_links l JOIN trackers t ON t.id = l.tracker_id \
                 WHERE l.task_id IN ({marks}) ORDER BY l.last_seen_at"
            ))?;
            let rows = stmt.query_map(rusqlite::params_from_iter(chunk.iter()), |r| {
                let kind: String = r.get(3)?;
                Ok((
                    r.get::<_, String>(0)?,
                    TaskExternal {
                        tracker_id: r.get(1)?,
                        tracker_name: r.get(2)?,
                        kind_title: tracker_kind_title(&kind).to_string(),
                        kind,
                        key: r.get(4)?,
                        url: r.get(5)?,
                        status: r.get(6)?,
                        state: r.get(7)?,
                    },
                ))
            })?;
            for row in rows {
                let (task, ext) = row?;
                out.insert(task, ext);
            }
        }
        Ok(out)
    }
}

fn name_free(tx: &rusqlite::Connection, name: &str, own_id: &str) -> Result<()> {
    let taken: Option<String> = tx
        .query_row(
            "SELECT id FROM trackers WHERE name = ? AND id <> ?",
            params![name, own_id],
            |r| r.get(0),
        )
        .optional()?;
    match taken {
        Some(other) => Err(refuse(
            format!("Already a tracker named {name}: {other}"),
            "a name belongs to one tracker",
            "pick another name",
        )),
        None => Ok(()),
    }
}

/// The event detail every tracker event starts with, plus `extra`.
fn about(t: &Tracker, extra: Value) -> Result<crate::store::Detail> {
    let mut v = json!({"name": t.name, "project": t.project, "kind": t.kind});
    if let (Some(into), Some(from)) = (v.as_object_mut(), extra.as_object()) {
        for (k, x) in from {
            into.insert(k.clone(), x.clone());
        }
    }
    crate::store::Detail::json(v)
}

fn clip(text: &str, max: usize) -> String {
    let text = text.trim();
    if text.chars().count() > max {
        let cut: String = text.chars().take(max).collect();
        format!("{cut}...")
    } else {
        text.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Options;

    const NOW: &str = "2026-09-06T21:00:00Z";

    fn new_store() -> (tempfile::TempDir, Store) {
        let _guard = crate::test_helpers::serial();
        unsafe { std::env::set_var("HIVE_JOB", "") };
        let home = tempfile::tempdir().unwrap();
        let s = Store::open(Options {
            home: home.path().display().to_string(),
            create: true,
            now: NOW.into(),
            ..Options::default()
        })
        .unwrap();
        for slug in ["demo", "other"] {
            s.conn()
                .unwrap()
                .execute(
                    "INSERT INTO projects (slug, name, path, added_at) VALUES (?1, ?1, ?2, ?3)",
                    params![slug, home.path().join(slug).display().to_string(), NOW],
                )
                .unwrap();
        }
        (home, s)
    }

    fn some(v: &str) -> Option<String> {
        Some(v.to_string())
    }

    fn jira(name: &str) -> TrackerPatch {
        TrackerPatch {
            name: some(name),
            kind: some("jira-cloud"),
            project: some("demo"),
            url: some("https://acme.atlassian.net/"),
            scope: some("SHOP"),
            auth_user: some("dana@acme.example"),
            secret_ref: some("keychain://hive/shop-jira"),
            ..TrackerPatch::default()
        }
    }

    fn github(name: &str) -> TrackerPatch {
        TrackerPatch {
            name: some(name),
            kind: some("github"),
            project: some("demo"),
            scope: some("acme/shop"),
            auth: some("none"),
            ..TrackerPatch::default()
        }
    }

    fn actions(s: &Store, action: &str) -> Vec<(String, Value)> {
        let conn = s.conn().unwrap();
        let mut stmt = conn
            .prepare("SELECT subject, detail FROM events WHERE action = ? ORDER BY seq")
            .unwrap();
        stmt.query_map([action], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })
        .unwrap()
        .map(|r| {
            let (subject, detail) = r.unwrap();
            (subject, serde_json::from_str(&detail).unwrap())
        })
        .collect()
    }

    fn task(s: &Store, id: &str, project: &str, status: &str, origin: &str, brief: &str) {
        let conn = s.conn().unwrap();
        conn.execute(
            "INSERT INTO tasks (id, project, title, status, created_by, created_at, updated_at, origin) VALUES (?, ?, 'An issue', ?, 'tracker-x', ?, ?, ?)",
            params![id, project, status, NOW, NOW, origin],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO task_revisions (task_id, rev, title, brief, author, at) VALUES (?, 1, 'An issue', ?, 'tracker-x', ?)",
            params![id, brief, NOW],
        )
        .unwrap();
    }

    fn link(
        tracker: &str,
        ext: &str,
        key: &str,
        task_id: &str,
        state: &str,
        seen: &str,
    ) -> TrackerLink {
        TrackerLink {
            tracker_id: tracker.into(),
            external_id: ext.into(),
            project: "demo".into(),
            key: key.into(),
            url: format!("https://acme.atlassian.net/browse/{key}"),
            task_id: task_id.into(),
            title: format!("Title of {key}"),
            status: "To Do".into(),
            state: state.into(),
            digest: "d1".into(),
            first_seen_at: NOW.into(),
            last_seen_at: seen.into(),
            ..TrackerLink::default()
        }
    }

    fn refusal(r: Result<Tracker>) -> String {
        r.unwrap_err().to_string()
    }

    #[test]
    fn add_fills_the_kinds_defaults_and_is_due_at_once() {
        let (_h, s) = new_store();
        let t = s.add_tracker("human", &jira("shop-jira")).unwrap();
        assert_eq!(t.id, "TRK-001");
        assert_eq!(t.kind_title, "Jira Cloud");
        assert_eq!(
            t.url, "https://acme.atlassian.net",
            "the trailing slash goes"
        );
        assert_eq!(t.filter, "labels = hive", "the kind's default filter");
        assert_eq!(t.auth, "basic", "the kind's first sign-in");
        assert_eq!((t.every_minutes, t.max_open, t.priority), (15, 10, 10));
        assert_eq!(t.status, "enabled");
        assert_eq!(t.next_sync_at, NOW);
        assert_eq!(t.author(), "tracker-shop-jira");
        assert_eq!((t.linked, t.open_tasks), (0, 0));
        let got = s.tracker("shop-jira").unwrap();
        assert_eq!(got, s.tracker("TRK-001").unwrap());
        assert_eq!(got.last_sync_ok, None);
        let added = actions(&s, "tracker.added");
        assert_eq!(added.len(), 1);
        assert_eq!(added[0].0, "TRK-001");
        assert_eq!(
            added[0].1,
            json!({"name": "shop-jira", "project": "demo", "kind": "jira-cloud"})
        );

        let g = s.add_tracker("human", &github("shop-issues")).unwrap();
        assert_eq!(g.id, "TRK-002");
        assert_eq!(
            g.url, "https://api.github.com",
            "the kind's default address"
        );
        assert_eq!(g.filter, "hive");
        assert_eq!(s.trackers("").unwrap().len(), 2);
        assert_eq!(s.trackers("demo").unwrap().len(), 2);
        assert!(s.trackers("other").unwrap().is_empty());
        assert!(refusal(s.tracker("nope")).starts_with("No tracker nope"));
    }

    #[test]
    fn a_sign_in_keeps_only_the_fields_it_has() {
        let (_h, s) = new_store();
        // The open sign-in keeps no secret and no user.
        let mut p = jira("a");
        p.auth = some("none");
        let t = s.add_tracker("human", &p).unwrap();
        assert_eq!((t.auth_user.as_str(), t.secret_ref.as_str()), ("", ""));
        // A token alone has no user.
        let mut p = github("b");
        p.auth = some("bearer");
        p.auth_user = some("dana");
        p.secret_ref = some("op://Hive/github/token");
        let t = s.add_tracker("human", &p).unwrap();
        assert_eq!(t.auth_user, "");
        assert_eq!(t.secret_ref, "op://Hive/github/token");
    }

    #[test]
    fn a_draft_is_refused_in_words_and_never_echoes_a_secret() {
        let (_h, s) = new_store();
        let draft = |f: &dyn Fn(&mut TrackerPatch)| {
            let mut p = jira("shop-jira");
            f(&mut p);
            refusal(s.tracker_draft(None, &p))
        };
        assert!(draft(&|p| p.kind = some("trello")).starts_with("Invalid kind \"trello\""));
        assert!(draft(&|p| p.kind = None).starts_with("A tracker needs a kind"));
        assert!(draft(&|p| p.name = some("Shop Jira")).starts_with("Invalid name"));
        assert!(draft(&|p| p.name = None).starts_with("A tracker needs a name"));
        assert!(draft(&|p| p.project = None).starts_with("A tracker needs a project"));
        assert!(draft(&|p| p.project = some("nope")).starts_with("No project nope"));
        assert!(draft(&|p| p.url = some("acme.atlassian.net")).contains("starts with https://"));
        assert!(draft(&|p| p.url = some("https://")).contains("names no server"));
        assert!(
            draft(&|p| p.url = some("https://acme.atlassian.net/browse/SHOP-1?x=1"))
                .contains("a page's address")
        );
        assert!(
            draft(&|p| p.url = some("https://dana:pw@acme.atlassian.net"))
                .contains("never in the address")
        );
        assert!(
            draft(&|p| p.filter = some("labels = hive ORDER BY created"))
                .contains("leave ORDER BY out")
        );
        assert!(
            draft(&|p| p.auth = some("bearer"))
                .starts_with("Invalid sign-in \"bearer\" for Jira Cloud")
        );
        assert!(
            draft(&|p| p.auth_user = some(""))
                .starts_with("The Atlassian account email is missing")
        );
        assert!(draft(&|p| p.secret_ref = some("")).starts_with("Where is the API token kept?"));
        assert!(
            draft(&|p| p.every_minutes = Some(1)).starts_with("Invalid minutes between reads 1")
        );
        assert!(draft(&|p| p.max_open = Some(0)).starts_with("Invalid limit of open tasks 0"));
        assert!(draft(&|p| p.priority = Some(500)).starts_with("Invalid priority 500"));
        // A kind that numbers issues per repository needs the repository.
        let mut g = github("g");
        g.scope = None;
        assert!(
            refusal(s.tracker_draft(None, &g))
                .starts_with("A GitHub Issues tracker needs its repository")
        );
        // A token typed where the reference goes is refused without being repeated.
        for typed in [
            "ghp_abcdefghijklmnopqrstuvwxyz0123456789",
            "ATATT3xFfGF0abcdefghijklmnopqrstuvwxyz0123456789ABCDEFG",
            "hunter2",
        ] {
            let said = draft(&|p| p.secret_ref = some(typed));
            assert!(said.starts_with("That is not a secret reference"), "{said}");
            assert!(!said.contains(typed), "the refusal repeats what was typed");
        }
        // Every refusal has the three parts the console shows.
        let said = draft(&|p| p.name = some("Shop Jira"));
        assert!(
            said.contains("\n  why: ") && said.contains("\n  fix: "),
            "{said}"
        );
        assert!(s.trackers("").unwrap().is_empty(), "a draft saves nothing");
    }

    #[test]
    fn a_name_belongs_to_one_tracker_and_an_id_is_never_given_twice() {
        let (_h, s) = new_store();
        let a = s.add_tracker("human", &jira("shop")).unwrap();
        assert!(
            refusal(s.add_tracker("human", &github("shop")))
                .starts_with("Already a tracker named shop: TRK-001")
        );
        let b = s.add_tracker("human", &github("issues")).unwrap();
        assert_eq!(b.id, "TRK-002");
        let rename = TrackerPatch {
            name: some("shop"),
            ..TrackerPatch::default()
        };
        assert!(
            refusal(s.update_tracker("human", &b.id, &rename))
                .starts_with("Already a tracker named shop")
        );
        // The newest one goes; the next one does not take its id: a task's
        // origin names the id for good.
        s.remove_tracker("human", &b.id).unwrap();
        s.remove_tracker("human", &a.id).unwrap();
        let c = s.add_tracker("human", &github("issues")).unwrap();
        assert_eq!(c.id, "TRK-003");
    }

    #[test]
    fn update_names_what_changed_and_reads_again_when_the_source_did() {
        let (_h, s) = new_store();
        let t = s.add_tracker("human", &jira("shop")).unwrap();
        s.record_tracker_sync(
            "daemon",
            &t.id,
            false,
            "Jira answered 401",
            json!({}),
            false,
        )
        .unwrap();
        let waiting = s.tracker_by_id(&t.id).unwrap();
        assert_eq!(waiting.failures, 1);
        assert_eq!(waiting.next_sync_at, "2026-09-06T21:30:00Z");

        // Nothing given, nothing written.
        let same = s
            .update_tracker("human", &t.id, &TrackerPatch::default())
            .unwrap();
        assert_eq!(same, waiting);
        assert!(actions(&s, "tracker.updated").is_empty());

        // A setting that does not change what is read keeps the wait.
        let p = TrackerPatch {
            max_open: Some(3),
            ..TrackerPatch::default()
        };
        let u = s.update_tracker("human", &t.id, &p).unwrap();
        assert_eq!(u.max_open, 3);
        assert_eq!(u.next_sync_at, "2026-09-06T21:30:00Z");

        // A new secret is read with at once, and the failures are forgotten.
        let p = TrackerPatch {
            secret_ref: some("op://Hive/jira/token"),
            filter: some("labels = fleet"),
            ..TrackerPatch::default()
        };
        let u = s.update_tracker("human", &t.id, &p).unwrap();
        assert_eq!(u.next_sync_at, NOW);
        assert_eq!(u.failures, 0);
        let events = actions(&s, "tracker.updated");
        assert_eq!(events.len(), 2);
        assert_eq!(events[0].1["changed"], json!(["max_open"]));
        assert_eq!(events[1].1["changed"], json!(["filter", "secret_ref"]));
        assert!(
            !events[1].1.to_string().contains("op://"),
            "an event names the field, not where the secret is kept"
        );
    }

    #[test]
    fn a_tracker_with_issues_keeps_its_kind_and_repository() {
        let (_h, s) = new_store();
        let j = s.add_tracker("human", &jira("shop")).unwrap();
        let g = s.add_tracker("human", &github("issues")).unwrap();
        task(&s, "TASK-001", "demo", "open", "tracker:TRK-001:SHOP-1", "");
        task(&s, "TASK-002", "demo", "open", "tracker:TRK-002:shop#7", "");
        s.put_tracker_link(&link(&j.id, "101", "SHOP-1", "TASK-001", "open", NOW))
            .unwrap();
        s.put_tracker_link(&link(&g.id, "7", "shop#7", "TASK-002", "open", NOW))
            .unwrap();

        let kind = TrackerPatch {
            kind: some("jira-dc"),
            auth: some("none"),
            ..TrackerPatch::default()
        };
        assert!(
            refusal(s.update_tracker("human", &j.id, &kind))
                .starts_with("shop has imported issues; its kind stays")
        );
        let repo = TrackerPatch {
            scope: some("acme/other"),
            ..TrackerPatch::default()
        };
        assert!(
            refusal(s.update_tracker("human", &g.id, &repo))
                .starts_with("issues has imported issues; its scope stays")
        );
        // Jira numbers issues across the site, so its project key may change.
        let key = TrackerPatch {
            scope: some("WEB"),
            ..TrackerPatch::default()
        };
        assert_eq!(s.update_tracker("human", &j.id, &key).unwrap().scope, "WEB");
    }

    #[test]
    fn pausing_stops_the_reads_and_resuming_reads_at_once() {
        let (_h, s) = new_store();
        let t = s.add_tracker("human", &github("issues")).unwrap();
        assert_eq!(s.due_trackers("demo", NOW).unwrap().len(), 1);
        assert!(s.due_trackers("other", NOW).unwrap().is_empty());
        let paused = s.set_tracker_status("human", &t.id, "disabled").unwrap();
        assert!(!paused.enabled());
        assert!(
            s.due_trackers("demo", "2027-01-01T00:00:00Z")
                .unwrap()
                .is_empty()
        );
        // Saying it twice is not news.
        s.set_tracker_status("human", &t.id, "disabled").unwrap();
        assert_eq!(actions(&s, "tracker.disabled").len(), 1);
        s.set_tracker_status("human", &t.id, "enabled").unwrap();
        assert_eq!(actions(&s, "tracker.enabled").len(), 1);
        assert_eq!(s.due_trackers("demo", NOW).unwrap().len(), 1);
        assert!(
            refusal(s.set_tracker_status("human", &t.id, "paused"))
                .starts_with("Invalid status \"paused\"")
        );
    }

    #[test]
    fn one_read_at_a_time_and_a_failed_read_waits_longer_each_time() {
        let (_h, s) = new_store();
        let t = s.add_tracker("human", &github("issues")).unwrap();
        assert!(s.claim_tracker_sync(&t.id, 10).unwrap());
        assert!(
            !s.claim_tracker_sync(&t.id, 10).unwrap(),
            "a read is running"
        );
        assert!(
            s.due_trackers("demo", NOW).unwrap().is_empty(),
            "the daemon leaves a tracker that is being read"
        );
        // A read that died gives the tracker back when its time is up.
        assert_eq!(
            s.due_trackers("demo", "2026-09-06T21:10:00Z")
                .unwrap()
                .len(),
            1
        );

        let ok = s
            .record_tracker_sync(
                "daemon",
                &t.id,
                true,
                "3 open issues match; 1 filed (TASK-001)",
                json!({"matches": 3, "filed": 1}),
                true,
            )
            .unwrap();
        assert_eq!(ok.last_sync_ok, Some(true));
        assert_eq!(ok.last_sync_at, NOW);
        assert_eq!(ok.next_sync_at, "2026-09-06T21:15:00Z");
        assert!(
            s.claim_tracker_sync(&t.id, 10).unwrap(),
            "the read gave it back"
        );

        // 15 minutes doubles with every failure in a row, a day at most.
        let mut waits = Vec::new();
        for _ in 0..9 {
            let f = s
                .record_tracker_sync(
                    "daemon",
                    &t.id,
                    false,
                    "GitHub answered 401: the token is wrong or has expired",
                    json!({}),
                    false,
                )
                .unwrap();
            waits.push(f.next_sync_at);
        }
        assert_eq!(waits[0], "2026-09-06T21:30:00Z");
        assert_eq!(waits[1], "2026-09-06T22:00:00Z");
        assert_eq!(waits[2], "2026-09-06T23:00:00Z");
        assert_eq!(waits[5], "2026-09-07T13:00:00Z");
        assert_eq!(
            waits[6], "2026-09-07T21:00:00Z",
            "a day is the longest wait"
        );
        assert_eq!(waits[8], "2026-09-07T21:00:00Z");
        let back = s
            .record_tracker_sync(
                "daemon",
                &t.id,
                true,
                "3 open issues match; nothing new",
                json!({"matches": 3}),
                false,
            )
            .unwrap();
        assert_eq!(back.next_sync_at, "2026-09-06T21:15:00Z");
        assert_eq!(back.failures, 0);

        // The ledger hears of a read that did something or changed its luck,
        // not of every quiet one: told, went wrong, came back.
        let synced = actions(&s, "tracker.synced");
        assert_eq!(synced.len(), 3);
        assert_eq!(synced[0].1["filed"], json!(1));
        assert_eq!(synced[0].1["ok"], json!(true));
        assert_eq!(synced[1].1["ok"], json!(false));
        assert_eq!(
            synced[1].1["note"],
            json!("GitHub answered 401: the token is wrong or has expired")
        );
        assert_eq!(synced[2].1["ok"], json!(true));

        s.record_tracker_check("human", &t.id, true, "GitHub repository acme/shop.")
            .unwrap();
        let checked = actions(&s, "tracker.checked");
        assert_eq!(checked.len(), 1);
        assert_eq!(checked[0].1["name"], json!("issues"));
    }

    #[test]
    fn links_tie_issues_to_tasks_and_a_removed_tracker_leaves_the_tasks() {
        let (_h, s) = new_store();
        let t = s.add_tracker("human", &jira("shop")).unwrap();
        task(
            &s,
            "TASK-001",
            "demo",
            "in_progress",
            "tracker:TRK-001:SHOP-1",
            "",
        );
        task(&s, "TASK-002", "demo", "done", "tracker:TRK-001:SHOP-2", "");
        task(&s, "TASK-003", "demo", "open", "", "");
        s.put_tracker_link(&link(
            &t.id,
            "101",
            "SHOP-1",
            "TASK-001",
            "open",
            "2026-09-06T21:05:00Z",
        ))
        .unwrap();
        s.put_tracker_link(&link(
            &t.id,
            "102",
            "SHOP-2",
            "TASK-002",
            "open",
            "2026-09-06T21:00:00Z",
        ))
        .unwrap();

        let links = s.tracker_links(&t.id, 0).unwrap();
        assert_eq!(
            links
                .iter()
                .map(|l| (l.key.as_str(), l.task_status.as_str()))
                .collect::<Vec<_>>(),
            [("SHOP-1", "in_progress"), ("SHOP-2", "done")],
            "the one seen last comes first, with its task's status"
        );
        assert_eq!(s.tracker_links(&t.id, 1).unwrap().len(), 1);
        let got = s.tracker_by_id(&t.id).unwrap();
        assert_eq!((got.linked, got.open_tasks), (2, 1));

        // The same issue again changes its row, and keeps when it was first seen.
        let mut closed = link(
            &t.id,
            "102",
            "SHOP-2",
            "TASK-002",
            "closed",
            "2026-09-06T22:00:00Z",
        );
        closed.status = "Done".into();
        closed.first_seen_at = "2030-01-01T00:00:00Z".into();
        s.put_tracker_link(&closed).unwrap();
        let links = s.tracker_links(&t.id, 0).unwrap();
        assert_eq!(links.len(), 2);
        assert_eq!(
            (
                links[0].key.as_str(),
                links[0].state.as_str(),
                links[0].status.as_str()
            ),
            ("SHOP-2", "closed", "Done")
        );
        assert_eq!(links[0].first_seen_at, NOW);

        let ext = s
            .task_externals(&["TASK-001".into(), "TASK-002".into(), "TASK-003".into()])
            .unwrap();
        assert_eq!(ext.len(), 2, "a task nobody imported has no issue");
        assert_eq!(
            ext["TASK-002"],
            TaskExternal {
                tracker_id: "TRK-001".into(),
                tracker_name: "shop".into(),
                kind: "jira-cloud".into(),
                kind_title: "Jira Cloud".into(),
                key: "SHOP-2".into(),
                url: "https://acme.atlassian.net/browse/SHOP-2".into(),
                status: "Done".into(),
                state: "closed".into(),
            }
        );
        assert!(s.task_externals(&[]).unwrap().is_empty());

        let (gone, kept) = s.remove_tracker("human", &t.id).unwrap();
        assert_eq!((gone.name.as_str(), kept), ("shop", 2));
        assert!(s.tracker_links(&t.id, 0).unwrap().is_empty());
        assert!(s.task_externals(&["TASK-001".into()]).unwrap().is_empty());
        let n: i64 = s
            .conn()
            .unwrap()
            .query_row("SELECT COUNT(*) FROM tasks", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 3, "the tasks stay");
        assert_eq!(actions(&s, "tracker.removed")[0].1["tasks_kept"], json!(2));
    }

    #[test]
    fn a_tracker_added_again_finds_the_open_task_it_filed_before() {
        let (_h, s) = new_store();
        let url = "https://acme.atlassian.net/browse/SHOP-1";
        task(
            &s,
            "TASK-001",
            "demo",
            "in_progress",
            "tracker:TRK-001:SHOP-1",
            &format!("From {url}\n\nText"),
        );
        task(
            &s,
            "TASK-002",
            "demo",
            "done",
            "tracker:TRK-001:SHOP-2",
            "From https://acme.atlassian.net/browse/SHOP-2",
        );
        task(
            &s,
            "TASK-003",
            "other",
            "open",
            "tracker:TRK-001:SHOP-1",
            &format!("From {url}"),
        );
        task(
            &s,
            "TASK-004",
            "demo",
            "open",
            "chat:x",
            &format!("See {url}"),
        );
        assert_eq!(
            s.tracker_orphan_task("demo", "SHOP-1", url).unwrap(),
            some("TASK-001")
        );
        // Another site's SHOP-1 is another issue.
        assert_eq!(
            s.tracker_orphan_task(
                "demo",
                "SHOP-1",
                "https://other.atlassian.net/browse/SHOP-1"
            )
            .unwrap(),
            None
        );
        // A finished task is history; the issue is filed anew.
        assert_eq!(
            s.tracker_orphan_task("demo", "SHOP-2", "https://acme.atlassian.net/browse/SHOP-2")
                .unwrap(),
            None
        );
        assert_eq!(s.tracker_orphan_task("demo", "SHOP-10", url).unwrap(), None);
        assert_eq!(s.tracker_orphan_task("demo", "", url).unwrap(), None);
        // A task a tracker still remembers is not an orphan.
        let t = s.add_tracker("human", &jira("shop")).unwrap();
        s.put_tracker_link(&link(&t.id, "101", "SHOP-1", "TASK-001", "open", NOW))
            .unwrap();
        assert_eq!(s.tracker_orphan_task("demo", "SHOP-1", url).unwrap(), None);
    }

    #[test]
    fn waits_double_from_the_trackers_own_cadence() {
        assert_eq!(wait_minutes(15, 0), 15);
        assert_eq!(wait_minutes(15, 3), 120);
        assert_eq!(wait_minutes(15, 40), 1440);
        assert_eq!(wait_minutes(1440, 5), 1440);
        assert_eq!(wait_minutes(5, -1), 5);
        assert_eq!(
            plus_minutes("2026-09-06T23:50:00Z", 15),
            "2026-09-07T00:05:00Z"
        );
        assert_eq!(plus_minutes("soon", 15), "soon");
    }
}
