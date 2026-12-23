#![allow(unused_variables, dead_code, unused_imports)]

use anyhow::{Result, anyhow};
use chrono::{DateTime, NaiveDate, Utc};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::LazyLock;
use std::time::Duration;

pub(crate) const ISO_LAYOUT: &str = "%Y-%m-%dT%H:%M:%SZ";
pub(crate) const HUMAN_AGENT: &str = hive_store::HUMAN_AGENT;
pub(crate) const COMMONS_SLUG: &str = hive_store::COMMONS_SLUG;

// The git, shell and text helpers live with the executor path
// (hive-hand-core, ADR-070) so the hand runs the very same git.
pub(crate) use hive_hand_core::util::{
    GIT_FORCED_CONFIG, GitResult, file_exists, git, git_argv, git_branch, git_check, git_env,
    git_timeout, git_timeout_env, plural, shell_join, shell_quote, split_shell, strip_hook_git_env,
    trunc,
};

pub(crate) fn contains(list: &[String], s: &str) -> bool {
    list.iter().any(|x| x == s)
}

pub(crate) fn fail(code: i32, message: impl Into<String>) -> hive_cli::Error {
    hive_cli::errorf(code, &message.into(), "", "")
}

pub(crate) fn stamp_of(iso: &str) -> String {
    iso.replace(['-', ':'], "")
}

pub(crate) fn parse_iso(value: &str) -> Result<DateTime<Utc>> {
    chrono::NaiveDateTime::parse_from_str(value, ISO_LAYOUT)
        .map(|n| n.and_utc())
        .map_err(|_| {
            anyhow!(fail(
                2,
                format!("Not a UTC time like 2026-09-05T08:00:00Z: {value:?}")
            ))
        })
}

pub(crate) fn must_iso(value: &str) -> DateTime<Utc> {
    parse_iso(value).unwrap_or(DateTime::<Utc>::UNIX_EPOCH)
}

pub(crate) fn format_iso(t: DateTime<Utc>) -> String {
    t.format(ISO_LAYOUT).to_string()
}

pub(crate) fn plus_hours(iso: &str, hours: f64) -> String {
    plus_millis(iso, hours * 3_600_000.0)
}

pub(crate) fn plus_minutes(iso: &str, minutes: impl Into<f64>) -> String {
    plus_millis(iso, minutes.into() * 60_000.0)
}

/// `iso` moved by `millis`, held to the times [`ISO_LAYOUT`] can name
/// (years 1 to 9999). Many time settings declare no maximum (for example
/// `compute.retire_grace_hours`), so an owner's "never" typed as a huge
/// number reached chrono's `+`, which panics past its range; held at the
/// edge, it still sorts after (or before) every real time. NaN moves
/// nothing.
fn plus_millis(iso: &str, millis: f64) -> String {
    let at = must_iso(iso);
    let last = NaiveDate::from_ymd_opt(9999, 12, 31)
        .and_then(|d| d.and_hms_opt(23, 59, 59))
        .map_or(at, |n| n.and_utc());
    let first = NaiveDate::from_ymd_opt(1, 1, 1)
        .and_then(|d| d.and_hms_opt(0, 0, 0))
        .map_or(at, |n| n.and_utc());
    if millis.is_nan() {
        return format_iso(at);
    }
    // `as` saturates a float at i64's ends; TimeDelta caps far below them.
    let moved =
        chrono::TimeDelta::try_milliseconds(millis as i64).and_then(|d| at.checked_add_signed(d));
    let t = match moved {
        Some(t) => t.clamp(first, last),
        None if millis > 0.0 => last,
        None => first,
    };
    format_iso(t)
}

/// Whole minutes as `2h`, `1h05m` or `20m`, the shape the idle lines use.
pub(crate) fn format_minutes(minutes: i64) -> String {
    let minutes = minutes.max(0);
    match (minutes / 60, minutes % 60) {
        (0, m) => format!("{m}m"),
        (h, 0) => format!("{h}h"),
        (h, m) => format!("{h}h{m:02}m"),
    }
}

pub(crate) fn day_number(mut value: &str) -> i32 {
    // Cut at a char boundary: a byte slice would panic on a non-ASCII date string.
    if let Some((idx, _)) = value.char_indices().nth(10) {
        value = &value[..idx];
    }
    let Ok(d) = NaiveDate::parse_from_str(value, "%Y-%m-%d") else {
        return 0;
    };
    chrono::Datelike::num_days_from_ce(&d)
}

static NON_SLUG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[^a-z0-9]+").unwrap());

pub(crate) fn slugify(name: &str, limit: usize) -> String {
    let mut slug = NON_SLUG
        .replace_all(&name.to_lowercase(), "-")
        .trim_matches('-')
        .to_string();
    if slug.len() > limit {
        slug.truncate(limit);
    }
    slug = slug.trim_end_matches('-').to_string();
    if slug.is_empty() {
        "x".to_string()
    } else {
        slug
    }
}

pub(crate) fn sha256_text(text: &str) -> String {
    hex::encode(Sha256::digest(text.as_bytes()))
}

pub(crate) fn is_inside(path: &str, root: &str) -> bool {
    let p = std::fs::canonicalize(path).or_else(|_| std::env::current_dir().map(|d| d.join(path)));
    let r = std::fs::canonicalize(root).or_else(|_| std::env::current_dir().map(|d| d.join(root)));
    match (p, r) {
        (Ok(p), Ok(r)) => p == r || p.starts_with(r),
        _ => false,
    }
}

pub(crate) fn new_id(prefix: &str, now: &str) -> String {
    let b: [u8; 3] = rand::random();
    format!("{prefix}-{}-{}", stamp_of(now), hex::encode(b))
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(crate) struct Row(pub(crate) BTreeMap<String, Value>);
impl Row {
    pub(crate) fn new() -> Self {
        Self(BTreeMap::new())
    }
    pub(crate) fn insert(&mut self, k: impl Into<String>, v: Value) {
        self.0.insert(k.into(), v);
    }
    pub(crate) fn str(&self, key: &str) -> String {
        match self.0.get(key) {
            None | Some(Value::Null) => String::new(),
            Some(Value::String(s)) => s.clone(),
            Some(Value::Number(n)) => n.to_string(),
            Some(Value::Bool(b)) => b.to_string(),
            Some(v) => v.to_string(),
        }
    }
    pub(crate) fn int(&self, key: &str) -> i32 {
        match self.0.get(key) {
            Some(Value::Number(n)) => n.as_i64().unwrap_or(0) as i32,
            Some(Value::String(s)) => s.parse().unwrap_or(0),
            Some(Value::Bool(b)) => *b as i32,
            _ => 0,
        }
    }
    pub(crate) fn float(&self, key: &str) -> f64 {
        match self.0.get(key) {
            Some(Value::Number(n)) => n.as_f64().unwrap_or(0.0),
            Some(Value::String(s)) => s.parse().unwrap_or(0.0),
            _ => 0.0,
        }
    }
}
impl std::ops::Deref for Row {
    type Target = BTreeMap<String, Value>;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}
impl std::ops::DerefMut for Row {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

pub(crate) trait Querier {
    fn conn(&self) -> &rusqlite::Connection;
}
impl Querier for rusqlite::Connection {
    fn conn(&self) -> &rusqlite::Connection {
        self
    }
}
impl Querier for hive_store::PooledConn {
    fn conn(&self) -> &rusqlite::Connection {
        self
    }
}
impl Querier for hive_store::Tx {
    fn conn(&self) -> &rusqlite::Connection {
        self
    }
}

fn sql_value(v: rusqlite::types::ValueRef<'_>) -> Value {
    use rusqlite::types::ValueRef::*;
    match v {
        Null => Value::Null,
        Integer(i) => json!(i),
        Real(f) => json!(f),
        Text(t) => Value::String(String::from_utf8_lossy(t).to_string()),
        Blob(b) => Value::String(String::from_utf8_lossy(b).to_string()),
    }
}

pub(crate) fn query_rows(
    q: &(impl Querier + ?Sized),
    query: &str,
    args: &[&dyn rusqlite::ToSql],
) -> Result<Vec<Row>> {
    let mut stmt = q.conn().prepare(query)?;
    let names = stmt
        .column_names()
        .map(ToOwned::to_owned)
        .collect::<Vec<_>>();
    let mut rows = stmt.query(args)?;
    let mut out = Vec::new();
    while let Some(rr) = rows.next()? {
        let mut r = Row::new();
        for (i, c) in names.iter().enumerate() {
            r.insert(c.clone(), sql_value(rr.get_ref(i)?));
        }
        out.push(r);
    }
    Ok(out)
}
pub(crate) fn query_one(
    q: &(impl Querier + ?Sized),
    query: &str,
    args: &[&dyn rusqlite::ToSql],
) -> Result<Option<Row>> {
    Ok(query_rows(q, query, args)?.into_iter().next())
}
pub(crate) fn must_rows(
    q: &(impl Querier + ?Sized),
    query: &str,
    args: &[&dyn rusqlite::ToSql],
) -> Vec<Row> {
    query_rows(q, query, args).unwrap()
}
pub(crate) fn must_one(
    q: &(impl Querier + ?Sized),
    query: &str,
    args: &[&dyn rusqlite::ToSql],
) -> Row {
    query_one(q, query, args).unwrap().unwrap_or_default()
}

pub(crate) fn is_nil(r: &Row) -> bool {
    r.0.is_empty()
}

pub(crate) fn project_row(s: &hive_store::Store, slug: &str) -> Row {
    let conn = s.conn().unwrap();
    must_one(&conn, "SELECT * FROM projects WHERE slug = ?", &[&slug])
}

pub(crate) fn exec1(q: &(impl Querier + ?Sized), query: &str, args: &[&dyn rusqlite::ToSql]) {
    q.conn().execute(query, args).unwrap();
}
pub(crate) fn event_at(
    q: &(impl Querier + ?Sized),
    at: &str,
    actor: &str,
    action: &str,
    subject: &str,
    detail: Value,
) {
    let text = if detail.is_null() {
        String::new()
    } else if let Some(s) = detail.as_str() {
        s.to_string()
    } else {
        py_json(&detail)
    };
    exec1(
        q,
        "INSERT INTO events (at, actor, action, subject, detail) VALUES (?, ?, ?, ?, ?)",
        &[&at, &actor, &action, &subject, &text],
    );
}
pub(crate) fn recover1() {}
pub(crate) fn json_list(text: &str) -> Vec<String> {
    if text.is_empty() {
        vec![]
    } else {
        serde_json::from_str(text).unwrap_or_default()
    }
}
pub(crate) fn json_map(text: &str) -> BTreeMap<String, Value> {
    if text.is_empty() {
        BTreeMap::new()
    } else {
        serde_json::from_str(text).unwrap_or_default()
    }
}
pub(crate) fn py_json<T: serde::Serialize>(v: T) -> String {
    hive_store::py_json(v).unwrap_or_default()
}
pub(crate) fn read_file(path: &str) -> String {
    std::fs::read_to_string(path).unwrap_or_default()
}
pub(crate) fn home_dir() -> String {
    std::env::var("HOME").unwrap_or_default()
}
pub(crate) fn setting_int(s: &hive_store::Store, key: &str) -> i32 {
    s.setting_int(key) as i32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn day_number_does_not_panic_on_malformed_non_ascii_date() {
        assert_eq!(day_number("2026-10-0\u{e9}T10:00:00Z"), 0);
        assert_eq!(day_number(&"\u{e9}".repeat(11)), 0);
        assert_eq!(day_number("\u{1f600}2026-10-04"), 0);
        assert_eq!(day_number("2026-10-04T10:00:00Z"), day_number("2026-10-04"));
        assert!(day_number("2026-10-04") > 0);
    }

    /// A time setting without a declared maximum (compute.retire_grace_hours,
    /// daemon.recover_days, ...) reaches these sums as the owner typed it:
    /// past chrono's range the sum panicked the daemon's tick. It now
    /// stops at the last (or first) second an ISO time of four digits
    /// can name, which still compares after (or before) every real time.
    #[test]
    fn a_huge_offset_stops_at_the_clocks_edge_instead_of_panicking() {
        let now = "2026-12-23T01:00:00Z";
        assert_eq!(plus_hours(now, 1e12), "9999-12-31T23:59:59Z");
        assert_eq!(plus_hours(now, -1e12), "0001-01-01T00:00:00Z");
        assert_eq!(plus_minutes(now, 1e15), "9999-12-31T23:59:59Z");
        assert_eq!(plus_minutes(now, f64::NAN), now);
        assert_eq!(plus_minutes(now, f64::INFINITY), "9999-12-31T23:59:59Z");
        assert_eq!(plus_minutes(now, 90), "2026-12-23T02:30:00Z");
        assert_eq!(plus_hours(now, -24.0), "2026-12-22T01:00:00Z");
        assert!(plus_hours(now, 1e12).as_str() > now);
    }

    #[test]
    fn git_env_drops_hook_variables() {
        let _serial = crate::test_helpers::serial();
        let _guard = hive_testutil::env_lock();
        let _env_1 = hive_testutil::setenv("GIT_INDEX_FILE", "/elsewhere/index");
        let _env_2 = hive_testutil::setenv("GIT_PREFIX", "sub/");
        let _env_3 = hive_testutil::setenv("GIT_AUTHOR_NAME", "someone else");
        let _env_4 = hive_testutil::setenv("GIT_DIR", "/elsewhere/.git");
        let _env_5 = hive_testutil::setenv("KEEP_ME", "yes");
        let env = git_env(&["EXTRA=1".into()]);
        for kv in &env {
            assert!(!hive_gitenv::hook_var(kv), "gitEnv leaked {kv:?}");
        }
        for want in ["KEEP_ME=yes", "EXTRA=1", "GIT_TERMINAL_PROMPT=0"] {
            assert!(
                env.iter().any(|kv| kv == want),
                "gitEnv missing {want:?}: {env:?}"
            );
        }
    }

    #[test]
    fn git_env_takes_no_optional_locks_and_never_prompts() {
        let _serial = crate::test_helpers::serial();
        let env = format!(
            "\n{}\n",
            git_env(&["GIT_SSH_COMMAND=ssh -i key".into()]).join("\n")
        );
        for want in [
            "\nGIT_TERMINAL_PROMPT=0\n",
            "\nGIT_OPTIONAL_LOCKS=0\n",
            "\nGIT_SSH_COMMAND=ssh -i key\n",
        ] {
            assert!(env.contains(want), "git env lacks {want:?}:\n{env}");
        }
    }

    #[test]
    fn git_command_ignores_inherited_hook_git_dir() {
        // A concurrent hive job's pre-commit hook exports GIT_DIR/GIT_INDEX_FILE/
        // GIT_QUARANTINE_PATH. Before the fix these leaked through `.envs` (which does
        // not clear the inherited environment) and redirected `git` at the hook's
        // repository; the recipe read in hive-inspect::recipes flaked on exactly this.
        // The command must drop the inherited hook vars before it runs.
        let _serial = crate::test_helpers::serial();
        let _guard = hive_testutil::env_lock();

        let repo = tempfile::tempdir().unwrap();
        let hook = tempfile::tempdir().unwrap();
        for dir in [repo.path(), hook.path()] {
            let st = std::process::Command::new("git")
                .args(["init", "--quiet"])
                .current_dir(dir)
                .env_clear()
                .envs(hive_testutil::git_env().into_iter().filter_map(|kv| {
                    kv.split_once('=')
                        .map(|(k, v)| (k.to_string(), v.to_string()))
                }))
                .status()
                .unwrap();
            assert!(st.success());
        }
        // Commit a file only in the target repo.
        let file = repo.path().join("marker.txt");
        std::fs::write(&file, b"target-repo").unwrap();
        for args in [
            vec!["add", "marker.txt"],
            vec!["commit", "--quiet", "-m", "init"],
        ] {
            let st = std::process::Command::new("git")
                .args(&args)
                .current_dir(repo.path())
                .env_clear()
                .envs(hive_testutil::git_env().into_iter().filter_map(|kv| {
                    kv.split_once('=')
                        .map(|(k, v)| (k.to_string(), v.to_string()))
                }))
                .status()
                .unwrap();
            assert!(st.success());
        }

        // Ambient hook git state pointing at the *other* repo.
        let _d = hive_testutil::setenv("GIT_DIR", hook.path().join(".git").to_str().unwrap());
        let _i = hive_testutil::setenv(
            "GIT_INDEX_FILE",
            hook.path().join(".git/index").to_str().unwrap(),
        );

        // The fixed invocation must ignore the ambient GIT_DIR and read the target repo.
        let r = git(
            repo.path().to_str().unwrap(),
            &["rev-parse", "--verify", "HEAD"],
        );
        assert!(
            r.ok(),
            "git rev-parse was redirected by inherited hook GIT_DIR: {:?}",
            r.err
        );
    }

    /// A repository with one commit and an fsmonitor hook script that never
    /// answers: it notes its pid and its background child's, then waits.
    #[cfg(unix)]
    fn repo_with_hanging_fsmonitor() -> (tempfile::TempDir, String, std::path::PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path().join("repo");
        let root = repo.display().to_string();
        hive_testutil::git(&["init", "-q", "-b", "main", &root]).unwrap();
        std::fs::write(repo.join("a.txt"), "a\n").unwrap();
        hive_testutil::git(&["-C", &root, "add", "a.txt"]).unwrap();
        hive_testutil::git(&["-C", &root, "commit", "-q", "-m", "a"]).unwrap();
        let pids = dir.path().join("pids");
        let script = dir.path().join("fsmonitor.sh");
        std::fs::write(
            &script,
            format!(
                "#!/bin/sh\necho $$ >> '{pids}'\nsleep 60 &\necho $! >> '{pids}'\nwait $!\n",
                pids = pids.display()
            ),
        )
        .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        // Repo-local, like the owner's checkout that hung the landing.
        hive_testutil::git(&[
            "-C",
            &root,
            "config",
            "core.fsmonitor",
            &script.display().to_string(),
        ])
        .unwrap();
        (dir, root, pids)
    }

    #[cfg(unix)]
    fn pid_alive(pid: i32) -> bool {
        // SAFETY: signal 0 only checks that the pid exists.
        unsafe { libc::kill(pid, 0) == 0 }
    }

    #[cfg(unix)]
    #[test]
    fn git_timeout_kills_a_git_that_hangs_and_everything_it_started() {
        let _serial = crate::test_helpers::serial();
        let (_dir, root, pids) = repo_with_hanging_fsmonitor();
        let script = format!("{}/fsmonitor.sh", _dir.path().display());
        let fsmonitor = format!("core.fsmonitor={script}");
        let started = std::time::Instant::now();
        // The caller's own `-c` comes after the forced one and wins, so the
        // hanging fsmonitor runs: git blocks on it until the timeout.
        let r = git_timeout(
            &root,
            Duration::from_secs(1),
            &["-c", &fsmonitor, "status", "--porcelain"],
        );
        let took = started.elapsed();
        assert!(
            took < crate::test_helpers_daemon::test_wait(Duration::from_secs(6)),
            "git_timeout of 1s returned after {took:?}: {r:?}"
        );
        assert!(!r.ok(), "a hung git reported success: {r:?}");
        let err = r.err.clone().unwrap_or_default();
        assert!(
            err.contains("timed out after 1s") && err.contains("status --porcelain"),
            "err = {err:?}"
        );
        // Neither the hook nor its background child outlives the timeout.
        let left: Vec<i32> = std::fs::read_to_string(&pids)
            .unwrap_or_default()
            .lines()
            .filter_map(|l| l.trim().parse().ok())
            .collect();
        assert!(
            !left.is_empty(),
            "the hanging fsmonitor never ran, so nothing hung: {r:?}"
        );
        let settle = std::time::Instant::now() + Duration::from_secs(3);
        while left.iter().any(|p| pid_alive(*p)) && std::time::Instant::now() < settle {
            std::thread::sleep(Duration::from_millis(20));
        }
        for pid in &left {
            assert!(!pid_alive(*pid), "pid {pid} outlived the git timeout");
        }
    }

    #[cfg(unix)]
    #[test]
    fn git_runs_with_fsmonitor_off_beside_the_lockdown_config() {
        let _serial = crate::test_helpers::serial();
        assert_eq!(
            git_argv("/r", &["status"]),
            ["-c", "core.fsmonitor=false", "-C", "/r", "status"],
        );
        assert_eq!(
            git_argv("", &["--version"]),
            ["-c", "core.fsmonitor=false", "--version"],
        );
        let (_dir, root, pids) = repo_with_hanging_fsmonitor();
        // The repo says fsmonitor = <a script that never answers>; the
        // runner's git does not consult it, so status answers at once.
        let started = std::time::Instant::now();
        let r = git_timeout(&root, Duration::from_secs(30), &["status", "--porcelain"]);
        assert!(r.ok(), "status with a hanging repo fsmonitor: {r:?}");
        assert!(
            started.elapsed() < crate::test_helpers_daemon::test_wait(Duration::from_secs(10)),
            "status took {:?}",
            started.elapsed()
        );
        assert!(!pids.exists(), "the repo's fsmonitor hook ran");
        // The harness lockdown's GIT_CONFIG_COUNT list still applies next
        // to the forced `-c`.
        let lockdown = [
            "GIT_CONFIG_COUNT=2".to_string(),
            "GIT_CONFIG_KEY_0=commit.gpgsign".to_string(),
            "GIT_CONFIG_VALUE_0=false".to_string(),
            "GIT_CONFIG_KEY_1=tag.gpgsign".to_string(),
            "GIT_CONFIG_VALUE_1=false".to_string(),
        ];
        for (key, want) in [
            ("commit.gpgsign", "false"),
            ("tag.gpgsign", "false"),
            ("core.fsmonitor", "false"),
        ] {
            let got = git_timeout_env(
                &root,
                Duration::from_secs(10),
                &lockdown,
                &["config", "--get", key],
            );
            assert_eq!(got.stdout.trim(), want, "{key}: {got:?}");
        }
    }
}
