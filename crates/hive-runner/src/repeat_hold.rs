//! One rule for a failure that repeats itself (TASK-256).
//!
//! Three loops retried the same thing with the same failure on a timer and
//! nothing counted the repeats: the experiment lane deferred a kept
//! experiment ("was delivered at e515d18bc900 already; retry in 30m0s") 35
//! times, the security watcher planned a blocked Dependabot update two jobs
//! a day for three days (six owner questions on one blocker), and the
//! delivery pass said "is not tried again" each time another pull request
//! carried the same commits. None of them could succeed until something
//! outside changed.
//!
//! The rule: a try is keyed by what is tried (`Key`: the kind of loop, the
//! project and the item - a branch, a manifest) and by its reason with the
//! volatile parts folded away ([`fold`]: shas, times, countdowns). The same
//! folded reason on the same input counts up; another reason or another
//! input starts the count again. Once the count reaches the loop's limit
//! the item is held: the loop does not try it, the hold is said once (one
//! `repeat.held` event and one log line), and `hive status` names it with
//! the count and the reason. The hold lifts by itself when what the item
//! depends on changes (the input: a branch tip, the default branch, the
//! alerts and the versions on offer), when it succeeds, or when someone asks
//! by hand (`hive land`).

use std::sync::LazyLock;

use serde::{Deserialize, Serialize};
use serde_json::json;

/// Identical failures in a row after which an item is held: a retry on a
/// timer that failed four times the same way, on the same input, is not
/// going to pass on the fifth.
pub const REPEAT_LIMIT: u32 = 4;

const META_PREFIX: &str = "repeat:";

/// What is tried: the loop (`landing`, `security`), the project, the item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Key {
    pub kind: String,
    pub project: String,
    pub item: String,
}

impl Key {
    pub fn new(kind: &str, project: &str, item: &str) -> Self {
        Key {
            kind: kind.to_string(),
            project: project.to_string(),
            item: item.to_string(),
        }
    }

    fn meta(&self) -> String {
        format!("{META_PREFIX}{}:{}:{}", self.kind, self.project, self.item)
    }
}

/// The run of identical failures on record for one item.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Tally {
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub project: String,
    #[serde(default)]
    pub item: String,
    /// The reason folded: what two tries must share to count as the same.
    #[serde(default)]
    pub folded: String,
    /// The last reason as it was said, cut to a readable length.
    #[serde(default)]
    pub reason: String,
    /// What the item depended on when it failed; another input lifts it.
    #[serde(default)]
    pub input: String,
    #[serde(default)]
    pub count: u32,
    /// The run's first failure and its last.
    #[serde(default)]
    pub since: String,
    #[serde(default)]
    pub at: String,
    /// The try that was counted last, when the loop names its tries (a job
    /// id): the same try read again on a later pass is not counted twice.
    #[serde(default)]
    pub attempt: String,
    /// The limit this run is held at.
    #[serde(default)]
    pub limit: u32,
    /// When the hold was said; empty while the item is not held.
    #[serde(default)]
    pub held_at: String,
    /// The new input a held item is being tried on again; empty while the
    /// hold stands. Not listed as held meanwhile.
    #[serde(default)]
    pub retrying: String,
}

impl Tally {
    pub fn held(&self) -> bool {
        self.limit > 0 && self.count >= self.limit
    }

    /// "failed 5 times the same way: <reason>".
    pub fn text(&self) -> String {
        if self.count == 1 {
            return format!("failed once: {}", self.reason);
        }
        format!("failed {} times the same way: {}", self.count, self.reason)
    }

    /// Whether `hive status` lists the hold. A job whose commits a newer
    /// pull request carries (`pr`) is not a failure: its record only keeps
    /// the log from saying it on every pass, and the delivery pass shows it.
    fn listed(&self) -> bool {
        self.held() && self.retrying.is_empty() && self.kind != "pr"
    }
}

/// What [`record`] found: the run after this failure, and whether this very
/// failure is the one that held the item (to say once).
#[derive(Debug, Clone, Default)]
pub struct Recorded {
    pub tally: Tally,
    pub held_now: bool,
}

static ISO_TIME: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(r"\b\d{4}-\d{2}-\d{2}([T ]\d{2}:\d{2}(:\d{2}(\.\d+)?)?Z?)?\b")
        .expect("iso time regex")
});
static CLOCK: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r"\b\d{1,2}:\d{2}(:\d{2})?( UTC)?\b").expect("clock regex"));
static SHA: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r"\b[0-9a-f]{7,40}\b").expect("sha regex"));
static RUN_ID: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(r"\b(job|run|chat)-\d{8}T\d{6}Z-[0-9a-z]+\b").expect("run id regex")
});
static NUMBER: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r"#\d+").expect("number regex"));
static SPACES: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r"\s+").expect("spaces regex"));

/// The reason with what changes from one try of the same failure to the
/// next folded away: shas, job and run ids, `#N` numbers, dates and clock
/// times, countdowns and gauges (`retry in 30m0s`, `4594 MB free`). Two reasons that fold the same are
/// the same failure.
pub fn fold(reason: &str) -> String {
    let r = RUN_ID.replace_all(reason, "$1-<id>");
    let r = NUMBER.replace_all(&r, "#<n>");
    let r = ISO_TIME.replace_all(&r, "<time>");
    let r = CLOCK.replace_all(&r, "<time>");
    let r = SHA.replace_all(&r, |caps: &regex::Captures| {
        // A run of hex letters with no digit is a word ("deadbeef" aside).
        if caps[0].chars().any(|c| c.is_ascii_digit()) {
            "<sha>".to_string()
        } else {
            caps[0].to_string()
        }
    });
    let r = crate::idle_log::normalize_countdowns(&r);
    SPACES.replace_all(r.trim(), " ").into_owned()
}

/// The run on record for `key`, if any.
pub fn tally(s: &hive_store::Store, key: &Key) -> Option<Tally> {
    let (raw, found) = s.meta(&key.meta()).ok()?;
    if !found || raw.is_empty() {
        return None;
    }
    serde_json::from_str(&raw).ok()
}

fn save(s: &hive_store::Store, key: &Key, t: &Tally) {
    let _ = s.set_meta(&key.meta(), &crate::util::py_json(t));
}

/// Counts one failure of `key` for `reason` on `input`, and holds the item
/// once the same folded reason on the same input reached `limit` in a row.
/// `attempt` names the try when the loop has a name for it (a job id): a
/// try already counted is not counted again. The failure that holds the
/// item writes one `repeat.held` event; the ones after it change nothing
/// but the time.
#[allow(clippy::too_many_arguments)]
pub fn record(
    s: &hive_store::Store,
    key: &Key,
    reason: &str,
    input: &str,
    attempt: &str,
    limit: u32,
    actor: &str,
    now: &str,
) -> Recorded {
    let folded = fold(reason);
    let prior = tally(s, key).unwrap_or_default();
    if !attempt.is_empty() && prior.attempt == attempt && prior.folded == folded {
        return Recorded {
            tally: prior,
            held_now: false,
        };
    }
    // The same failure on a new input (the branch or main moved, the
    // alerts changed) was tried again, as the hold promised, and failed the
    // same way: the run goes on, and a hold that stood stands again for the
    // new input without being said a second time.
    let same = prior.count > 0 && prior.folded == folded;
    let mut t = if same {
        prior
    } else {
        Tally {
            kind: key.kind.clone(),
            project: key.project.clone(),
            item: key.item.clone(),
            folded,
            input: input.to_string(),
            since: now.to_string(),
            ..Default::default()
        }
    };
    t.count += 1;
    t.input = input.to_string();
    t.retrying.clear();
    t.reason = crate::util::trunc(reason.trim(), 300);
    t.at = now.to_string();
    t.attempt = attempt.to_string();
    t.limit = limit;
    let held_now = t.held() && t.held_at.is_empty();
    if held_now {
        t.held_at = now.to_string();
        if let Ok(conn) = s.conn() {
            crate::util::event_at(
                &conn,
                now,
                actor,
                "repeat.held",
                &key.item,
                json!({
                    "project": key.project,
                    "kind": key.kind,
                    "item": key.item,
                    "count": t.count,
                    "since": t.since,
                    "reason": t.reason,
                    "note": t.text(),
                }),
            );
        }
    }
    save(s, key, &t);
    Recorded { tally: t, held_now }
}

/// The hold standing on `key` for `input`, if any. A hold whose input
/// changed does not stand: the item is tried once more, and [`record`]
/// holds it again at once should it fail the same way.
pub fn held(s: &hive_store::Store, key: &Key, input: &str) -> Option<Tally> {
    let mut t = tally(s, key)?;
    if !t.held() {
        return None;
    }
    if t.input == input {
        return Some(t);
    }
    if t.retrying != input {
        t.retrying = input.to_string();
        save(s, key, &t);
    }
    None
}

/// Forgets the run of `key`: it succeeded, or someone asked by hand.
pub fn clear(s: &hive_store::Store, key: &Key) {
    if let Ok(conn) = s.conn() {
        let _ = conn.execute("DELETE FROM meta WHERE key = ?", [key.meta()]);
    }
}

/// Forgets every run of `project` (`hive land --project` by hand).
pub fn clear_project(s: &hive_store::Store, project: &str) {
    if let Ok(conn) = s.conn() {
        let _ = conn.execute(
            "DELETE FROM meta WHERE key LIKE ? AND json_valid(value) AND json_extract(value, '$.project') = ?",
            rusqlite::params![format!("{META_PREFIX}%"), project],
        );
    }
}

/// Every standing hold, oldest first.
pub fn holds(s: &hive_store::Store) -> Vec<Tally> {
    let Ok(conn) = s.conn() else {
        return Vec::new();
    };
    let mut out: Vec<Tally> = crate::util::query_rows(
        &conn,
        "SELECT value FROM meta WHERE key LIKE ?",
        &[&format!("{META_PREFIX}%")],
    )
    .unwrap_or_default()
    .iter()
    .filter_map(|r| serde_json::from_str::<Tally>(&r.str("value")).ok())
    .filter(Tally::listed)
    .collect();
    out.sort_by(|a, b| a.held_at.cmp(&b.held_at).then_with(|| a.item.cmp(&b.item)));
    out
}

/// The holds as `hive status` lists them: "proj landing evolve/x held since
/// 04:40 UTC: failed 4 times the same way: <reason>".
pub fn status_lines(s: &hive_store::Store) -> Vec<String> {
    let now = s.now();
    holds(s)
        .iter()
        .map(|t| {
            format!(
                "{} {} {} held since {}: {}",
                t.project,
                t.kind,
                t.item,
                hive_tasks::owner_wait::since_clock(&t.held_at, &now),
                t.text()
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_helpers::{TEST_NOW, count, new_store};

    #[test]
    fn fold_drops_shas_times_and_countdowns_but_keeps_the_words() {
        let a = "experiment kept earlier (archive B-033) but evolve/20261124T111741Z-x-2 was delivered at e515d18bc900 already; retry in 30m0s";
        let b = "experiment kept earlier (archive B-033) but evolve/20261124T111741Z-x-2 was delivered at 386b5f0aa1 already; retry in 1h05m";
        assert_eq!(fold(a), fold(b));
        assert!(fold(a).contains("archive B-033"), "{}", fold(a));
        assert_eq!(
            fold("held until 2026-12-11T09:30:00Z, at 09:30 UTC"),
            fold("held until 2026-12-12T10:00:00Z, at 10:00 UTC")
        );
        assert_ne!(fold("conflicts in src/a.rs"), fold("conflicts in src/b.rs"));
        assert_eq!(fold("a deadbeef word"), "a deadbeef word");
        assert_eq!(
            fold("job job-20261209T101749Z-be8579 has its commits on pull request #220 (open)"),
            fold("job job-20261211T101751Z-cc0f88 has its commits on pull request #227 (open)"),
        );
    }

    #[test]
    fn the_same_failure_holds_once_at_the_limit_and_a_new_input_lifts_it() {
        let s = new_store();
        let key = Key::new("landing", "proj", "evolve/x");
        let why = |sha: &str| format!("was delivered at {sha} already; retry in 30m0s");
        for n in 1..REPEAT_LIMIT {
            let r = record(
                &s,
                &key,
                &why("abc1234"),
                "tip1 main1",
                "",
                REPEAT_LIMIT,
                "daemon",
                TEST_NOW,
            );
            assert_eq!(r.tally.count, n);
            assert!(!r.held_now);
            assert!(held(&s, &key, "tip1 main1").is_none());
        }
        // Another reason starts the count again.
        let r = record(
            &s,
            &key,
            "conflicts in src/a.rs",
            "tip1 main1",
            "",
            REPEAT_LIMIT,
            "daemon",
            TEST_NOW,
        );
        assert_eq!(r.tally.count, 1);
        for _ in 0..REPEAT_LIMIT - 1 {
            record(
                &s,
                &key,
                &why("abc1234"),
                "tip1 main1",
                "",
                REPEAT_LIMIT,
                "daemon",
                TEST_NOW,
            );
        }
        let r = record(
            &s,
            &key,
            &why("def5678"),
            "tip1 main1",
            "",
            REPEAT_LIMIT,
            "daemon",
            TEST_NOW,
        );
        assert!(r.held_now, "{r:?}");
        assert_eq!(r.tally.count, REPEAT_LIMIT);
        let later = record(
            &s,
            &key,
            &why("abc1234"),
            "tip1 main1",
            "",
            REPEAT_LIMIT,
            "daemon",
            TEST_NOW,
        );
        assert!(!later.held_now, "said once");
        assert_eq!(
            count(
                &s,
                "SELECT COUNT(*) AS n FROM events WHERE action = 'repeat.held'",
                &[]
            ),
            1
        );
        let t = held(&s, &key, "tip1 main1").expect("held");
        assert_eq!(
            t.text(),
            format!(
                "failed {} times the same way: {}",
                REPEAT_LIMIT + 1,
                why("abc1234")
            )
        );
        let lines = status_lines(&s);
        assert_eq!(lines.len(), 1);
        assert!(
            lines[0].starts_with("proj landing evolve/x held since ")
                && lines[0].contains("failed 5 times the same way: was delivered at"),
            "{lines:?}"
        );
        // The branch moved: the hold lifts, the item is tried once more,
        // and the same failure holds it again at once, without a second word.
        assert!(held(&s, &key, "tip2 main1").is_none());
        assert!(status_lines(&s).is_empty(), "not listed while tried again");
        let again = record(
            &s,
            &key,
            &why("abc1234"),
            "tip2 main1",
            "",
            REPEAT_LIMIT,
            "daemon",
            TEST_NOW,
        );
        assert!(!again.held_now);
        assert!(held(&s, &key, "tip2 main1").is_some());
        assert_eq!(
            count(
                &s,
                "SELECT COUNT(*) AS n FROM events WHERE action = 'repeat.held'",
                &[]
            ),
            1
        );
        // Forgotten once it passes.
        clear(&s, &key);
        assert!(tally(&s, &key).is_none());
        assert!(status_lines(&s).is_empty());
    }

    #[test]
    fn a_named_try_counts_once_and_clear_project_forgets_the_runs() {
        let s = new_store();
        let key = Key::new("security", "proj", "uv.lock");
        let r = record(
            &s,
            &key,
            "blocked: no solution",
            "in",
            "job-1",
            1,
            "daemon",
            TEST_NOW,
        );
        assert!(r.held_now);
        let r = record(
            &s,
            &key,
            "blocked: no solution",
            "in",
            "job-1",
            1,
            "daemon",
            TEST_NOW,
        );
        assert_eq!(r.tally.count, 1);
        assert!(!r.held_now);
        clear_project(&s, "other");
        assert!(held(&s, &key, "in").is_some());
        clear_project(&s, "proj");
        assert!(held(&s, &key, "in").is_none());
    }
}
