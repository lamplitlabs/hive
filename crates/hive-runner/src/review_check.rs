//! The review's check, run by the runner (`hive review check N`), and the
//! merge gate that reads it.
//!
//! The brief always said a red check is never merged, but only the brief
//! said it: `hive review merge N` refused forge-reported failures only, and
//! a project whose forge runs no check had nothing between the reviewer's
//! word and the merge. Pull request 296 was merged with a red check that
//! way (TASK-147). Now the check goes through the runner: `hive review
//! check N` runs the project's own check in the review's clone, on the pull
//! request's head, and records `review.check` with the head it ran on, its
//! exit and its log. A reviewer's `hive review merge N` refuses unless the
//! newest check of this review is green and ran on the head the forge would
//! merge ([`merge_gate`]); the owner's `--by owner` keeps its meaning and
//! skips the gate.
//!
//! A check that fails in one or two tests is not called red at once: on a
//! loaded machine a timing test fails now and then whatever the pull
//! request changed (pull request 304's check, red in
//! `daemon_wakes_on_post_question` alone), and a red review is queued
//! again, which adds a whole check to the same load. So those tests are
//! re-run alone, once each, with `review.rerun_cmd` ([`rerun_plan`],
//! [`rerun_alone`]): the check is red only when one of them fails again.
//! When every one passes alone the check is recorded green, with the tests
//! named as `flaky` so they are fixed one by one. More failures, a failure
//! that is not a named test, a check stopped at its time bound or a test
//! run that did not cover every test are red without a re-run. A red check
//! followed by a green one of the same head (the reviewer ran it again by
//! hand) is still refused by the gate.

use serde_json::{Value, json};
use std::time::Duration;

use crate::review::PrView;
use crate::util::Row;

/// The event a check of a pull request's head records.
pub(crate) const ACTION: &str = "review.check";
/// The setting naming the command that re-runs one failing test alone.
pub(crate) const RERUN_SETTING: &str = "review.rerun_cmd";
/// At most this many failing tests are re-run alone; a check with more
/// failures is plainly red.
pub(crate) const RERUN_CAP: usize = 2;

/// One recorded check of a pull request's head.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Recorded {
    pub head_sha: String,
    /// The check's exit code; `None` when it was stopped at its time bound.
    pub exit: Option<i32>,
    pub green: bool,
    /// The full output, kept under `<HIVE_HOME>/logs/review/`.
    pub log: String,
    pub cmd: String,
    /// The failing tests (or failure lines) of a red check.
    pub failures: Vec<String>,
    /// The failing tests that passed when re-run alone; non-empty only when
    /// every failing test did, and the check is then green.
    pub flaky: Vec<String>,
    /// The failing tests that failed again when re-run alone: the check is
    /// red.
    pub again: Vec<String>,
    /// Why a red check's failures were not re-run alone; empty when they
    /// were, or when the check was green or did not run.
    pub no_rerun: String,
    /// Why the check said nothing about the tree (a full disk, a verify lock
    /// that stayed held); empty when it ran.
    pub did_not_run: String,
}

impl Recorded {
    fn from_detail(v: &Value) -> Self {
        let list = |k: &str| -> Vec<String> {
            v[k].as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(|x| x.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default()
        };
        Recorded {
            head_sha: v["head_sha"].as_str().unwrap_or_default().to_string(),
            exit: v["exit"].as_i64().map(|e| e as i32),
            green: v["green"].as_bool().unwrap_or(false),
            log: v["log"].as_str().unwrap_or_default().to_string(),
            cmd: v["cmd"].as_str().unwrap_or_default().to_string(),
            failures: list("failures"),
            flaky: list("flaky"),
            again: list("again"),
            no_rerun: v["no_rerun"].as_str().unwrap_or_default().to_string(),
            did_not_run: v["did_not_run"].as_str().unwrap_or_default().to_string(),
        }
    }

    /// A check that ran and failed (a stop at the time bound counts); a
    /// check that did not run is not red, it is nothing.
    pub(crate) fn red(&self) -> bool {
        !self.green && self.did_not_run.is_empty()
    }

    /// `exit 1`, `stopped at its time bound`.
    pub(crate) fn exit_words(&self) -> String {
        match self.exit {
            Some(c) => format!("exit {c}"),
            None => "stopped at its time bound".to_string(),
        }
    }

    /// The one line the CLI prints and the refusals quote.
    pub(crate) fn line(&self, number: i64) -> String {
        let at = short(&self.head_sha);
        let log = if self.log.is_empty() {
            String::new()
        } else {
            format!("; log {}", self.log)
        };
        if self.green && !self.flaky.is_empty() {
            return format!(
                "check of #{number} green at {at} (`{}`) after a re-run: {} failed in the full run ({}) and passed re-run alone (flaky){log}",
                self.cmd,
                list_words(&self.flaky),
                self.exit_words()
            );
        }
        if self.green {
            return format!("check of #{number} green at {at} (`{}`){log}", self.cmd);
        }
        if !self.did_not_run.is_empty() {
            return format!(
                "check of #{number} did not run at {at}: {}{log}",
                self.did_not_run
            );
        }
        let failed = if self.failures.is_empty() {
            String::new()
        } else {
            format!("; failed: {}", list_words(&self.failures))
        };
        let rerun = if !self.again.is_empty() {
            format!("; failed again re-run alone: {}", list_words(&self.again))
        } else if !self.no_rerun.is_empty() {
            format!("; not re-run: {}", self.no_rerun)
        } else {
            String::new()
        };
        format!(
            "check of #{number} red at {at} ({}){failed}{rerun}{log}",
            self.exit_words()
        )
    }
}

fn short(sha: &str) -> &str {
    if sha.len() > 12 { &sha[..12] } else { sha }
}

/// The head of the open pull request a review job (`review:<slug>:<n>`) or a
/// pull request fix job (`pr-fix:<slug>:<n>`: a conflict merge or a
/// reviewer's changes) works on, as the base its clone carries and starts
/// on: `{"base": HEAD, "base_sha": SHA, "number": N}`, the shape
/// `delivery::carry` reads for a pipeline fix job. Such a job's brief opens
/// with `hive review checkout N`, and a worker with no Hive store (or no
/// credentials for the upstream) could not run it: the clone held the
/// default branch alone, so the job failed before it started (commons post
/// 20261201T115355Z-ember-135-3). Seeded, the head is in the clone whatever
/// the worker can reach, also when a review handed the pull request to the
/// owner or sent it back while the job waited in the queue. Null for any
/// other job, and once the pull request is merged or closed.
pub(crate) fn head_base(conn: &rusqlite::Connection, slug: &str, job_id: &str) -> Value {
    let source = crate::util::query_one(conn, "SELECT source FROM jobs WHERE id = ?", &[&job_id])
        .ok()
        .flatten()
        .map(|r| r.str("source"))
        .unwrap_or_default();
    let number = [
        crate::review::SOURCE_PREFIX,
        crate::review::FIX_SOURCE_PREFIX,
    ]
    .iter()
    .find_map(|p| source.strip_prefix(p))
    .and_then(|rest| {
        rest.strip_prefix(slug)?
            .strip_prefix(':')?
            .parse::<i64>()
            .ok()
    })
    .unwrap_or(0);
    if number <= 0 {
        return Value::Null;
    }
    match crate::review::pr_state(conn, slug, number) {
        Some((pr, action)) if crate::review::still_open(&action) && !pr.head.is_empty() => {
            json!({"base": pr.head, "base_sha": pr.sha, "number": number})
        }
        _ => Value::Null,
    }
}

fn list_words(items: &[String]) -> String {
    let shown: Vec<&str> = items.iter().take(5).map(String::as_str).collect();
    let more = if items.len() > 5 {
        format!(" +{} more", items.len() - 5)
    } else {
        String::new()
    };
    format!("{}{more}", shown.join(", "))
}

/// The failing tests a check printed: libtest's `test NAME ... FAILED`
/// lines and the indented names under a `failing tests:` heading
/// (scripts/verify-check.sh). The flag is true when a failure line named a
/// test this cannot re-run (a name with spaces): then no failure is called
/// flaky.
pub(crate) fn failed_tests(text: &str) -> (Vec<String>, bool) {
    let mut out: Vec<String> = Vec::new();
    let mut odd = false;
    let mut in_list = false;
    let valid = |n: &str| {
        !n.is_empty()
            && n.chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == ':')
    };
    let push = |n: &str, out: &mut Vec<String>| {
        if !out.iter().any(|o| o == n) {
            out.push(n.to_string());
        }
    };
    for line in text.lines() {
        let t = line.trim();
        if let Some(name) = t
            .strip_prefix("test ")
            .and_then(|r| r.strip_suffix(" ... FAILED"))
        {
            in_list = false;
            if valid(name) {
                push(name, &mut out);
            } else {
                odd = true;
            }
            continue;
        }
        if t.contains("failing tests") && t.ends_with(':') {
            in_list = true;
            continue;
        }
        if in_list {
            if line.starts_with(' ') && valid(t) {
                push(t, &mut out);
            } else {
                in_list = false;
            }
        }
    }
    (out, odd)
}

/// The leading `env NAME=value ...` of the project's check, so a test re-run
/// alone builds where the check built (its CARGO_TARGET_DIR) instead of
/// compiling the workspace again elsewhere. Empty when the check has none,
/// or when it quotes anything there.
fn env_prefix(vc: &str) -> String {
    let mut words = vc.split_whitespace();
    if words.next() != Some("env") {
        return String::new();
    }
    let assigns: Vec<&str> = words
        .take_while(|w| !w.starts_with('-') && w.contains('='))
        .collect();
    if assigns.is_empty() || assigns.iter().any(|w| w.contains(['\'', '"', '`'])) {
        return String::new();
    }
    format!("env {} ", assigns.join(" "))
}

/// The command that re-runs `test` alone, or empty when the setting is
/// empty or names no `{test}`.
fn rerun_cmd(s: &hive_store::Store, vc: &str, test: &str) -> String {
    let tmpl = s.setting(RERUN_SETTING, "");
    if !tmpl.contains("{test}") {
        return String::new();
    }
    format!(
        "{}{}",
        env_prefix(vc),
        tmpl.replace("{test}", &crate::util::shell_quote(test))
    )
}

fn budget(s: &hive_store::Store) -> Duration {
    let minutes = crate::util::setting_int(s, "minutes_per_job").max(1);
    Duration::from_secs((minutes as u64) * 60).max(Duration::from_secs(60))
}

/// The longest one test re-run alone may take, waiting for the project's
/// verify lock and the build included: a test that timed out in the check
/// and hangs for real must not hold the review for the job's whole budget.
const RERUN_BOUND: Duration = Duration::from_secs(60 * 60);

fn rerun_budget(s: &hive_store::Store) -> Duration {
    budget(s).min(RERUN_BOUND)
}

/// Why a red check's output shows that some tests never gave a verdict:
/// `scripts/verify-check.sh` heads each bad chunk `=== VERDICT: NAME chunk
/// C (exit R, P passed, F failed, I ignored of E)`, and a chunk stopped at
/// its time bound, run by a binary another build rewrote, or ended before
/// all its tests ran did not test the tree. Re-running the named failures
/// says nothing about those, so such a check stays red. `None` when every
/// chunk the output names ran all its tests.
fn untested(text: &str) -> Option<String> {
    let lines: Vec<&str> = text.lines().collect();
    for (i, line) in lines.iter().enumerate() {
        if line.contains("chunks reported a result") && line.contains(" of ") {
            return Some("not every chunk of the check reported a result".into());
        }
        let Some(rest) = line.trim().strip_prefix("=== ") else {
            continue;
        };
        let Some((verdict, rest)) = rest.split_once(": ") else {
            continue;
        };
        let Some((name, counts)) = rest.split_once(" (exit ") else {
            continue;
        };
        // A chunk killed at its time bound names, right under its heading,
        // every test of it that gave no verdict (scripts/verify-check.sh);
        // the rest ran to a verdict, and a failure among them is named
        // too. Re-running the named tests alone then covers what the chunk
        // did not: a test that hangs for real hangs alone as well and stays
        // red. Pull request 584's check was red only because its one-test
        // chunk (real_helper) ran past 600s on a loaded machine.
        if verdict == "timeout" && timed_out_accounted(counts, &unfinished(&lines[i + 1..])) {
            continue;
        }
        if verdict != "FAILED" {
            return Some(format!(
                "{name} ended {verdict}, so some of its tests never ran"
            ));
        }
        // "1, 18 passed, 1 failed, 0 ignored of 20)"
        let num = |label: &str| -> Option<u64> {
            counts
                .split(", ")
                .find_map(|p| p.strip_suffix(label))
                .and_then(|n| n.trim().parse().ok())
        };
        let (Some(passed), Some(failed)) = (num(" passed"), num(" failed")) else {
            continue;
        };
        let Some((ignored, expected)) = counts
            .split(", ")
            .find_map(|p| p.split_once(" ignored of "))
            .and_then(|(i, e)| {
                let e = e.trim_end_matches(')');
                Some((i.trim().parse::<u64>().ok()?, e.trim().parse::<u64>().ok()?))
            })
        else {
            continue;
        };
        if expected > 0 && passed + failed + ignored < expected {
            return Some(format!(
                "{name} gave {} of its {expected} tests a verdict before it ended",
                passed + failed + ignored
            ));
        }
    }
    None
}

/// The tests a timed-out chunk's heading is followed by: the indented
/// names under `killed after Ns; tests that never finished:`. Empty when
/// the next line is not that one.
fn unfinished<'a>(after: &[&'a str]) -> Vec<&'a str> {
    let mut rest = after.iter();
    match rest.next() {
        Some(l) if l.contains("tests that never finished:") => {}
        _ => return Vec::new(),
    }
    rest.take_while(|l| l.starts_with("  ") && !l.trim().is_empty())
        .map(|l| l.trim())
        .collect()
}

/// Whether a timed-out chunk's every test is either given a verdict in its
/// counts (`(exit 142, P passed, F failed, I ignored of E)`) or named as
/// unfinished, so re-running the named ones alone covers the whole chunk.
fn timed_out_accounted(counts: &str, unfinished: &[&str]) -> bool {
    if unfinished.is_empty() {
        return false;
    }
    let num = |label: &str| -> Option<u64> {
        counts
            .split(", ")
            .find_map(|p| p.strip_suffix(label))
            .and_then(|n| n.trim().parse().ok())
    };
    let Some((ignored, expected)) = counts
        .split(", ")
        .find_map(|p| p.split_once(" ignored of "))
        .and_then(|(i, e)| {
            let e = e.trim_end_matches(')');
            Some((i.trim().parse::<u64>().ok()?, e.trim().parse::<u64>().ok()?))
        })
    else {
        return false;
    };
    let (Some(passed), Some(failed)) = (num(" passed"), num(" failed")) else {
        return false;
    };
    expected > 0 && passed + failed + ignored + unfinished.len() as u64 >= expected
}

/// The tests a red check's failures may be re-run alone as, or why the
/// check is red without a re-run. Only a check that ran to its end, whose
/// every chunk ran all its tests, and that failed in at most
/// [`RERUN_CAP`] named tests is re-run - and only when `review.rerun_cmd`
/// (`template`) names `{test}`. Pure: the decision's whole input is here.
pub(crate) fn rerun_plan(
    exit: Option<i32>,
    output: &str,
    template: &str,
) -> Result<Vec<String>, String> {
    if exit.is_none() {
        return Err("the check was stopped at its time bound".into());
    }
    let (tests, odd) = failed_tests(output);
    if odd {
        return Err("a failing test has a name that cannot be re-run alone".into());
    }
    if tests.is_empty() {
        return Err("no failing test is named (a build, lint or other step failed)".into());
    }
    if tests.len() > RERUN_CAP {
        return Err(format!(
            "{} tests failed; only up to {RERUN_CAP} are re-run alone",
            tests.len()
        ));
    }
    if let Some(why) = untested(output) {
        return Err(why);
    }
    if !template.contains("{test}") {
        return Err(format!("{RERUN_SETTING} names no {{test}}"));
    }
    Ok(tests)
}

/// Re-runs each of `tests` alone, once, with `run` (true when that run
/// passed); returns the tests that passed and those that failed again. The
/// check is green only when the second list is empty.
pub(crate) fn rerun_alone(
    tests: &[String],
    mut run: impl FnMut(&str) -> bool,
) -> (Vec<String>, Vec<String>) {
    let mut passed = Vec::new();
    let mut again = Vec::new();
    for t in tests {
        if run(t) {
            passed.push(t.clone());
        } else {
            again.push(t.clone());
        }
    }
    (passed, again)
}

/// One test re-run alone in `dir`: it passed when its run exits 0 and says
/// `test NAME ... ok`.
fn passes_alone(s: &hive_store::Store, slug: &str, dir: &str, vc: &str, test: &str) -> bool {
    let cmd = rerun_cmd(s, vc, test);
    if cmd.is_empty() {
        return false;
    }
    let (rc, so, se) = crate::land::sh_with_timeout(
        dir.to_string(),
        crate::verify_lock::wrap(s, slug, &cmd),
        rerun_budget(s),
    );
    let ok_line = format!("test {test} ... ok");
    matches!(rc.as_deref(), Some(0)) && format!("{so}\n{se}").lines().any(|l| l.trim() == ok_line)
}

fn git_line(dir: &str, args: &[&str]) -> Result<String, String> {
    let out = crate::util::git_timeout(dir, Duration::from_secs(30), args);
    if out.ok() {
        Ok(out.stdout.trim().to_string())
    } else {
        Err(format!(
            "git {} failed in {dir}: {}",
            args.join(" "),
            out.stderr.trim()
        ))
    }
}

/// Runs the project's check in `dir` (the review's clone, on the pull
/// request's head after `hive review checkout`), keeps its log and records
/// `review.check`. Refused, with nothing recorded, when the project has no
/// check, when `dir` is not at the pull request's head, or when its tracked
/// files differ from that head: a check of anything else says nothing about
/// what would be merged.
pub(crate) fn run(
    s: &hive_store::Store,
    project: &Row,
    view: &PrView,
    dir: &str,
    actor: &str,
    now: &str,
) -> Result<Recorded, String> {
    let slug = project.str("slug");
    let number = view.number;
    let vc = project.str("verify_cmd").trim().to_string();
    if vc.is_empty() {
        return Err(format!(
            "{slug} has no check recorded (hive env show --project {slug}); without one no reviewer merge can be proved green, so hand #{number} to the owner"
        ));
    }
    let head = git_line(dir, &["rev-parse", "HEAD"])?;
    if !view.head_sha.is_empty() && head != view.head_sha {
        return Err(format!(
            "this clone is at {}, the head of #{number} is {}: run `hive review checkout {number}` first",
            short(&head),
            short(&view.head_sha)
        ));
    }
    let dirty = git_line(dir, &["status", "--porcelain", "--untracked-files=no"])?;
    if !dirty.is_empty() {
        return Err(format!(
            "tracked files in this clone differ from {} ({}): the check must run on the pull request's head as it is",
            short(&head),
            crate::util::trunc(&dirty.lines().collect::<Vec<_>>().join(", "), 160)
        ));
    }
    let (rc, so, se) = crate::land::sh_with_timeout(
        dir.to_string(),
        crate::verify_lock::wrap(s, &slug, &vc),
        budget(s),
    );
    let exit = rc.map(|c| *c);
    let folder = std::path::Path::new(&s.home).join("logs").join("review");
    let _ = std::fs::create_dir_all(&folder);
    let log = folder
        .join(format!(
            "{slug}-pr{number}-{}-{}.log",
            short(&head),
            crate::util::stamp_of(now)
        ))
        .display()
        .to_string();
    let text = format!(
        "$ {vc}\n# pull request #{number} at {head} in {dir}\n# exit: {}\n\n--- stdout ---\n{so}\n--- stderr ---\n{se}",
        exit.map(|c| c.to_string())
            .unwrap_or_else(|| "none (stopped at its time bound)".into())
    );
    let log = match std::fs::write(&log, text) {
        Ok(()) => log,
        Err(_) => String::new(),
    };
    let mut rec = Recorded {
        head_sha: head,
        exit,
        green: exit == Some(0),
        log,
        cmd: vc.clone(),
        ..Default::default()
    };
    if let Some(c) = exit
        && crate::verify_lock::did_not_run(c)
    {
        rec.did_not_run = crate::verify_lock::did_not_run_reason(c).to_string();
    } else if !rec.green {
        let full = format!("{so}\n{se}");
        let (tests, _) = failed_tests(&full);
        rec.failures = if tests.is_empty() {
            crate::land::verify_failures(&crate::land::verify_tail(&so, &se))
        } else {
            tests
        };
        match rerun_plan(exit, &full, &s.setting(RERUN_SETTING, "")) {
            Ok(tests) => {
                let (passed, again) = rerun_alone(&tests, |t| passes_alone(s, &slug, dir, &vc, t));
                if again.is_empty() {
                    rec.green = true;
                    rec.flaky = passed;
                } else {
                    rec.again = again;
                }
            }
            Err(why) => rec.no_rerun = why,
        }
    }
    let mut detail = json!({
        "project": slug, "number": number, "url": view.url, "head_sha": rec.head_sha,
        "exit": rec.exit, "green": rec.green, "log": rec.log, "cmd": rec.cmd,
        "failures": rec.failures, "flaky": rec.flaky, "again": rec.again,
        "note": rec.line(number),
    });
    if !rec.no_rerun.is_empty() {
        detail["no_rerun"] = json!(rec.no_rerun);
    }
    if !rec.did_not_run.is_empty() {
        detail["did_not_run"] = json!(rec.did_not_run);
    }
    let job = std::env::var("HIVE_JOB").unwrap_or_default();
    if !job.is_empty() {
        detail["job"] = json!(job);
    }
    let conn = s.conn().map_err(|e| e.to_string())?;
    crate::util::event_at(&conn, now, actor, ACTION, &slug, detail);
    Ok(rec)
}

/// The checks recorded for the current review of a pull request, oldest
/// first: those after its newest `review.queued` (every one when no review
/// was queued, as for the owner at a terminal).
pub(crate) fn recorded(
    q: &(impl crate::util::Querier + ?Sized),
    slug: &str,
    number: i64,
) -> Vec<Recorded> {
    let since = crate::util::query_rows(
        q,
        "SELECT seq FROM events WHERE subject = ? AND action = 'review.queued' AND json_extract(detail, '$.number') = ? ORDER BY seq DESC LIMIT 1",
        &[&slug, &number],
    )
    .unwrap_or_default()
    .first()
    .map(|r| r.int("seq") as i64)
    .unwrap_or(0);
    crate::util::query_rows(
        q,
        "SELECT detail FROM events WHERE subject = ? AND action = ? AND seq > ? AND json_extract(detail, '$.number') = ? ORDER BY seq",
        &[&slug, &ACTION, &since, &number],
    )
    .unwrap_or_default()
    .iter()
    .map(|r| Recorded::from_detail(&serde_json::from_str(&r.str("detail")).unwrap_or_default()))
    .collect()
}

/// Whether a reviewer may merge the pull request at `head_sha`: the newest
/// check of this review is green and ran on that head, and no red check of
/// that head came before it. The error says which check stands in the way
/// and where its log is.
pub(crate) fn merge_gate(
    q: &(impl crate::util::Querier + ?Sized),
    slug: &str,
    number: i64,
    head_sha: &str,
) -> Result<Recorded, String> {
    let checks = recorded(q, slug, number);
    let Some(newest) = checks.last() else {
        return Err(format!(
            "no check of #{number} is recorded for this review: run `hive review check {number}` in the clone after `hive review checkout {number}`"
        ));
    };
    if !head_sha.is_empty() && newest.head_sha != head_sha {
        return Err(format!(
            "the newest check ran on {}, but the head of #{number} is {} now ({}): run `hive review checkout {number}` and `hive review check {number}` again",
            short(&newest.head_sha),
            short(head_sha),
            newest.line(number)
        ));
    }
    if !newest.green {
        return Err(format!(
            "{}; a red check is never merged",
            newest.line(number)
        ));
    }
    if let Some(red) = checks
        .iter()
        .rev()
        .skip(1)
        .find(|c| c.head_sha == newest.head_sha && c.red())
    {
        return Err(format!(
            "{} before the green one: a check that is red once and green again is flaky, and the reviewer does not merge it",
            red.line(number)
        ));
    }
    Ok(newest.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_tests_reads_libtest_lines_and_the_check_summary() {
        let text = "running 3 tests\ntest a::b ... ok\ntest a::c ... FAILED\n\nfailures:\n    a::c\n\nverify-check: failing tests:\n  a::c\n  d::e\nverify-check: 1 chunk(s) failed\n";
        assert_eq!(
            failed_tests(text),
            (vec!["a::c".to_string(), "d::e".to_string()], false)
        );
        let (names, odd) = failed_tests("test x - should panic ... FAILED\n");
        assert!(names.is_empty());
        assert!(odd);
        assert_eq!(failed_tests("error: could not compile\n"), (vec![], false));
    }

    #[test]
    fn env_prefix_keeps_the_checks_variables_only() {
        assert_eq!(
            env_prefix(
                "env CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-$HOME/t} CARGO_INCREMENTAL=0 sh scripts/verify-check.sh"
            ),
            "env CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-$HOME/t} CARGO_INCREMENTAL=0 "
        );
        assert_eq!(env_prefix("cargo test"), "");
        assert_eq!(env_prefix("env A='x y' sh c.sh"), "");
    }
}

#[cfg(test)]
mod rerun_tests {
    use super::*;

    const TMPL: &str = "cargo test --workspace -- --exact {test}";

    /// What scripts/verify-check.sh prints for a red run with `failed`
    /// failing tests, every chunk having run all its tests.
    fn verify_output(failed: &[&str]) -> String {
        let mut t = String::new();
        for name in failed {
            t.push_str(&format!(
                "\n=== FAILED: hive_runner chunk 3 (exit 101, 19 passed, 1 failed, 0 ignored of 20)\ntest {name} ... FAILED\nfailures:\n    {name}\n"
            ));
        }
        t.push_str("verify-check: failing tests (each binary runs from its package directory):\n");
        for name in failed {
            t.push_str(&format!("  {name}\n"));
        }
        t.push_str(&format!("verify-check: {} chunk(s) failed\n", failed.len()));
        t
    }

    #[test]
    fn one_or_two_failing_tests_are_rerun_alone() {
        let one = verify_output(&["daemon::tests::daemon_wakes_on_post_question"]);
        assert_eq!(
            rerun_plan(Some(1), &one, TMPL),
            Ok(vec![
                "daemon::tests::daemon_wakes_on_post_question".to_string()
            ])
        );
        let two = verify_output(&["a::b", "c::d"]);
        assert_eq!(
            rerun_plan(Some(1), &two, TMPL),
            Ok(vec!["a::b".to_string(), "c::d".to_string()])
        );
        // Plain cargo test output works the same.
        assert_eq!(
            rerun_plan(Some(101), "test a::b ... FAILED\n", TMPL),
            Ok(vec!["a::b".to_string()])
        );
    }

    #[test]
    fn a_check_red_for_any_other_reason_is_not_rerun() {
        let three = verify_output(&["a::b", "c::d", "e::f"]);
        assert_eq!(
            rerun_plan(Some(1), &three, TMPL),
            Err("3 tests failed; only up to 2 are re-run alone".into())
        );
        assert_eq!(
            rerun_plan(None, &verify_output(&["a::b"]), TMPL),
            Err("the check was stopped at its time bound".into())
        );
        let lint =
            "error: this could be written more simply\nerror: could not compile `hive-runner`\n";
        assert!(
            rerun_plan(Some(101), lint, TMPL)
                .unwrap_err()
                .contains("no failing test is named")
        );
        assert!(
            rerun_plan(Some(101), "test x - should panic ... FAILED\n", TMPL)
                .unwrap_err()
                .contains("cannot be re-run alone")
        );
        assert!(
            rerun_plan(Some(1), &verify_output(&["a::b"]), "")
                .unwrap_err()
                .contains("review.rerun_cmd names no {test}")
        );
        assert!(
            rerun_plan(Some(1), &verify_output(&["a::b"]), "cargo test")
                .unwrap_err()
                .contains("names no {test}")
        );
    }

    /// A chunk killed at its time bound whose every test either gave a
    /// verdict or is named as unfinished is covered by re-running the named
    /// ones alone: pull request 584's check was red only because its
    /// one-test real_helper chunk ran past 600s on a loaded machine.
    #[test]
    fn a_timed_out_chunk_that_names_every_unfinished_test_is_rerun() {
        let name = "the_helper_this_crate_builds_answers_and_refuses_without_a_consent";
        let pr584 = format!(
            "=== timeout: real_helper chunk 0 (exit 142, 0 passed, 0 failed, 0 ignored of 1)\nkilled after 600s; tests that never finished:\n  {name}\n\nrunning 1 test\ntest {name} ... \nverify-check: failing tests (each binary runs from its package directory):\n  {name}\nverify-check: 1 chunk(s) failed\n"
        );
        assert_eq!(
            rerun_plan(Some(1), &pr584, TMPL),
            Ok(vec![name.to_string()])
        );
        // Beside an ordinary failure in another chunk, both are re-run.
        let both = format!(
            "=== timeout: real_helper chunk 0 (exit 142, 0 passed, 0 failed, 0 ignored of 1)\nkilled after 600s; tests that never finished:\n  {name}\n{}",
            verify_output(&["a::b"]).replace(
                "failing tests (each binary runs from its package directory):\n",
                &format!("failing tests:\n  {name}\n")
            )
        );
        assert_eq!(
            rerun_plan(Some(1), &both, TMPL),
            Ok(vec!["a::b".to_string(), name.to_string()])
        );
        // A timed-out chunk of many tests names them all and goes over the cap.
        let many = "=== timeout: hive_runner chunk 4 (exit 142, 17 passed, 0 failed, 0 ignored of 20)\nkilled after 600s; tests that never finished:\n  a::slow\n  a::next\n  a::last\nverify-check: failing tests:\n  a::slow\n  a::next\n  a::last\n";
        assert_eq!(
            rerun_plan(Some(1), many, TMPL),
            Err("3 tests failed; only up to 2 are re-run alone".into())
        );
    }

    /// A chunk that timed out, ran a rewritten binary or ended before all
    /// its tests ran did not test the tree: its named failure passing alone
    /// would prove nothing about the rest.
    #[test]
    fn a_check_whose_chunks_did_not_all_run_is_not_rerun() {
        let timeout = "=== timeout: hive_runner chunk 4 (exit 142, 3 passed, 0 failed, 0 ignored of 20)\nkilled after 600s; tests that never finished:\n  a::slow\nverify-check: failing tests:\n  a::slow\n";
        assert_eq!(
            rerun_plan(Some(1), timeout, TMPL),
            Err("hive_runner chunk 4 ended timeout, so some of its tests never ran".into())
        );
        let changed = "=== changed: hive_store chunk 0 (exit 0, 5 passed, 0 failed, 0 ignored of 20)\n=== FAILED: hive_runner chunk 1 (exit 101, 19 passed, 1 failed, 0 ignored of 20)\ntest a::b ... FAILED\n";
        assert!(
            rerun_plan(Some(1), changed, TMPL)
                .unwrap_err()
                .contains("hive_store chunk 0 ended changed")
        );
        // A panic that took the harness down: one failure, 7 of 20 ran.
        let crashed = "=== FAILED: hive_runner chunk 2 (exit 101, 6 passed, 1 failed, 0 ignored of 20)\ntest a::b ... FAILED\n";
        assert_eq!(
            rerun_plan(Some(1), crashed, TMPL),
            Err("hive_runner chunk 2 gave 7 of its 20 tests a verdict before it ended".into())
        );
        let missing =
            "verify-check: only 40 of 41 chunks reported a result\ntest a::b ... FAILED\n";
        assert!(
            rerun_plan(Some(1), missing, TMPL)
                .unwrap_err()
                .contains("not every chunk")
        );
    }

    #[test]
    fn the_check_is_red_only_when_a_rerun_fails_again() {
        let tests = vec!["a::b".to_string(), "c::d".to_string()];
        let mut ran = Vec::new();
        let (passed, again) = rerun_alone(&tests, |t| {
            ran.push(t.to_string());
            true
        });
        assert_eq!(ran, tests, "each test once, in order");
        assert_eq!(passed, tests);
        assert!(again.is_empty());

        let (passed, again) = rerun_alone(&tests, |t| t == "a::b");
        assert_eq!(passed, vec!["a::b".to_string()]);
        assert_eq!(again, vec!["c::d".to_string()]);
    }

    #[test]
    fn the_line_says_green_after_a_rerun_and_why_a_red_check_was_not_rerun() {
        let green = Recorded {
            head_sha: "0123456789abcdef".into(),
            exit: Some(1),
            green: true,
            cmd: "sh check.sh".into(),
            failures: vec!["a::b".into()],
            flaky: vec!["a::b".into()],
            ..Default::default()
        };
        assert_eq!(
            green.line(7),
            "check of #7 green at 0123456789ab (`sh check.sh`) after a re-run: a::b failed in the full run (exit 1) and passed re-run alone (flaky)"
        );
        let again = Recorded {
            green: false,
            flaky: vec![],
            again: vec!["a::b".into()],
            ..green.clone()
        };
        assert_eq!(
            again.line(7),
            "check of #7 red at 0123456789ab (exit 1); failed: a::b; failed again re-run alone: a::b"
        );
        let wide = Recorded {
            again: vec![],
            no_rerun: "3 tests failed; only up to 2 are re-run alone".into(),
            ..again
        };
        assert!(
            wide.line(7)
                .ends_with("; not re-run: 3 tests failed; only up to 2 are re-run alone")
        );
        // A recorded event reads back the same.
        let back = Recorded::from_detail(&json!({
            "head_sha": "x", "exit": 1, "green": true, "flaky": ["a::b"], "again": [], "no_rerun": ""
        }));
        assert!(back.green && back.flaky == vec!["a::b".to_string()] && back.again.is_empty());
    }
}

#[cfg(test)]
mod seed_tests {
    use crate::test_helpers::{new_repo, new_store, run};

    fn git(dir: &str, args: &[&str]) -> String {
        let mut argv = vec![
            "git",
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@x",
            "-c",
            "commit.gpgsign=false",
        ];
        argv.extend_from_slice(args);
        run(dir, &argv).trim().to_string()
    }

    fn land_pr(s: &hive_store::Store, number: i64, head: &str, sha: &str) {
        let c = s.conn().unwrap();
        crate::util::event_at(
            &c,
            &s.now(),
            "daemon",
            "land.pr",
            "proj",
            serde_json::json!({"project": "proj", "kind": "job", "job": "job-a", "number": number,
                "url": format!("https://github.com/o/r/pull/{number}"), "head": head, "base": "main",
                "to": sha, "opened": true, "title": "t"}),
        );
    }

    fn job(s: &hive_store::Store, kind: &str, source: &str) -> String {
        crate::jobs::add_job(
            s,
            "proj".into(),
            kind.into(),
            format!("{kind} {source}"),
            "b".into(),
            1,
            0,
            source.into(),
            "daemon".into(),
            false,
        )
        .unwrap()
        .0
        .str("id")
    }

    /// A review job and a pull request fix job (a conflict merge, a
    /// reviewer's changes) start with `hive review checkout N`; a worker
    /// with no store could not run it and failed before it began (commons
    /// post 20261201T115355Z-ember-135-3). Their clone now carries the pull
    /// request's head and starts on it, so the head is there without the
    /// store or the upstream; any other job's clone carries nothing more.
    #[test]
    fn review_checkout_seeds_head_into_review_and_fix_clones() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        let s = new_store();
        let (_proj, root) = new_repo(&s);
        let head = "hive/worker/job-a";
        git(&root, &["checkout", "-q", "-b", head, "main"]);
        std::fs::write(std::path::Path::new(&root).join("pr.txt"), "pr\n").unwrap();
        git(&root, &["add", "pr.txt"]);
        git(&root, &["commit", "-q", "-m", "pr work"]);
        let sha = git(&root, &["rev-parse", "HEAD"]);
        git(&root, &["checkout", "-q", "main"]);
        land_pr(&s, 7, head, &sha);

        let review = job(&s, "review", "review:proj:7");
        let fix = job(&s, "improve", "pr-fix:proj:7");
        let other = job(&s, "improve", "pr-fix:other:7");
        for id in [&review, &fix] {
            let plan = crate::delivery::carry::plan_for_job(&s, "proj", id, &root, "main");
            assert_eq!(plan.branches, vec![(head.to_string(), sha.clone())], "{id}");
            assert_eq!(plan.start, head, "{id}");
        }
        let none = crate::delivery::carry::plan_for_job(&s, "proj", &other, &root, "main");
        assert!(none.is_empty(), "{none:?}");

        // The clone made of the default branch alone, its origin removed,
        // gets the head as a branch: `review/pr-7` is one local fetch away.
        let clone = std::path::Path::new(&s.home).join("clone-7");
        let clone = clone.display().to_string();
        git(".", &["clone", "-q", "-b", "main", &root, &clone]);
        git(&clone, &["remote", "remove", "origin"]);
        let plan = crate::delivery::carry::plan_for_job(&s, "proj", &review, &root, "main");
        let (made, failed) = hive_hand_core::local::fetch_branches(&clone, &root, &plan.branches);
        assert_eq!(made, vec![head.to_string()], "{failed:?}");
        assert_eq!(
            git(&clone, &["rev-parse", &format!("refs/heads/{head}")]),
            sha
        );

        // Once the pull request is merged its head is not seeded any more.
        let c = s.conn().unwrap();
        crate::util::event_at(
            &c,
            &s.now(),
            "daemon",
            "land.merged",
            "proj",
            serde_json::json!({"project": "proj", "number": 7}),
        );
        drop(c);
        let gone = crate::delivery::carry::plan_for_job(&s, "proj", &review, &root, "main");
        assert!(gone.is_empty(), "{gone:?}");
    }

    /// A conflict fix waits in the queue while the review of the same pull
    /// request ends: handed to the owner, sent back with changes or waiting
    /// to merge, the pull request is still open and the fix still works on
    /// its head. Two such jobs leased by rented machines after a
    /// `review.owner` (distillery #169, fachsprachtrainer #176) got a clone
    /// of the default branch alone and failed with nothing to merge into.
    #[test]
    fn a_fix_clone_holds_the_head_while_the_pull_request_is_open() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        let s = new_store();
        let (_proj, root) = new_repo(&s);
        let head = "hive/worker/job-a";
        git(&root, &["branch", head, "main"]);
        let sha = git(&root, &["rev-parse", head]);
        let fix = job(&s, "improve", "pr-fix:proj:7");
        let state = |action: &str| {
            crate::util::event_at(
                &s.conn().unwrap(),
                &s.now(),
                "daemon",
                action,
                "proj",
                serde_json::json!({"project": "proj", "number": 7, "head_sha": sha}),
            );
            crate::delivery::carry::plan_for_job(&s, "proj", &fix, &root, "main")
        };
        for open in [
            "review.owner",
            "review.changes",
            "review.merge-wait",
            "review.again",
        ] {
            land_pr(&s, 7, head, &sha);
            let plan = state(open);
            assert_eq!(
                plan.branches,
                vec![(head.to_string(), sha.clone())],
                "{open}"
            );
            assert_eq!(plan.start, head, "{open}");
        }
        for gone in ["land.merged", "land.pr-closed", "review.merged"] {
            land_pr(&s, 7, head, &sha);
            let plan = state(gone);
            assert!(plan.is_empty(), "{gone}: {plan:?}");
        }
    }
}
