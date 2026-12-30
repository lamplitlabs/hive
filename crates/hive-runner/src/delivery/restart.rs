//! A head that is red only for checks GitHub never runs again, on a base
//! that does not move, gets one empty commit.
//!
//! A run of CodeQL's default setup that no hosted runner took is cancelled,
//! and GitHub refuses to rerun it for good; only a new head starts the
//! check again. `refresh_shortage` makes that head by merging the base in,
//! which needs a base with something new. On 30 December 2026 it had
//! nothing: pull request #637 was red for `Analyze (swift)` alone, #638 was
//! stacked on it and new work stacks on top, so nothing could move main and
//! the pipeline stood until a hand pushed an empty commit. [`restart`]
//! pushes that commit once the refusal is [`WAIT_MINUTES`] old, at most
//! [`LIMIT`] times per pull request (`land.pr-restarted`), and says once
//! when they are used up (`land.pr-restart-limit`).

use std::time::Duration;

use serde_json::{Value, json};

use super::{
    base_branch_of, event, fetch_head, follow_pushed_head, followed, kind_of, never_retried,
    number_of, push_rev, record_tip, runner_shortage,
};
use crate::forge::Upstream;
use crate::util::Row;

/// An empty commit was pushed onto a pull request's head.
pub(super) const RESTARTED: &str = "land.pr-restarted";
/// The empty commits of a pull request are used up.
pub(super) const LIMIT_REACHED: &str = "land.pr-restart-limit";
/// Empty commits one pull request gets: a shortage that outlasts two new
/// heads is not chased by a third, and each head costs a review.
pub(super) const LIMIT: usize = 2;
/// How long after GitHub's refusal the base has to bring something new.
pub(super) const WAIT_MINUTES: i32 = 30;

/// What [`restart`] did with a head whose base has nothing new.
pub(super) enum Restart {
    /// Not a head an empty commit is for, or its limit was told before.
    No,
    /// It is one, and its time has not come.
    Later,
    /// The empty commit is on the pull request: its tip, and which of
    /// [`LIMIT`] it was.
    Pushed(String, usize),
    /// The limit is used up, recorded by this call.
    Spent,
    /// The commit could not be made or pushed; the next pass tries again.
    Failed(String),
}

/// Pushes one empty commit onto `head` when every failing check of it is a
/// cancelled one of a run GitHub refused for good to rerun, nothing on it
/// still runs, and the refusal is [`WAIT_MINUTES`] old. The caller has seen
/// that the base has nothing the head lacks, and does on every pass, so a
/// base that moved since the refusal was merged in instead.
pub(super) fn restart(
    s: &hive_store::Store,
    project: &Row,
    up: &Upstream,
    pr: &Value,
    st: &crate::landing_pr::PrState,
    head: &str,
    now: &str,
) -> Restart {
    let slug = project.str("slug");
    let number = number_of(pr);
    let Ok(conn) = s.conn() else {
        return Restart::No;
    };
    let Some(refused_at) = refused_for_good(&conn, &slug, number, st) else {
        return Restart::No;
    };
    let Ok(pushed) = recorded(&conn, &slug, number, RESTARTED) else {
        return Restart::No;
    };
    let told = recorded(&conn, &slug, number, LIMIT_REACHED);
    let here = followed(&conn, &slug, number, &[RESTARTED], &st.head_sha);
    drop(conn);
    let base = base_branch_of(pr, up);
    let mut detail = json!({"project": slug, "kind": kind_of(pr), "number": number, "head": head,
        "head_sha": st.head_sha, "base": base, "checks": st.failing_checks, "limit": LIMIT});
    if pushed >= LIMIT {
        if told != Ok(0) {
            return Restart::No;
        }
        detail["pushed"] = json!(pushed);
        event(s, now, LIMIT_REACHED, &slug, detail);
        return Restart::Spent;
    }
    if here {
        return Restart::No;
    }
    if !st.pending_checks.is_empty()
        || crate::util::plus_minutes(&refused_at, WAIT_MINUTES).as_str() > now
    {
        return Restart::Later;
    }
    let tip = match push_empty(s, &project.str("path"), up, head, &st.head_sha) {
        Ok(tip) => tip,
        Err(note) => return Restart::Failed(note),
    };
    let nth = pushed + 1;
    detail["new_sha"] = json!(tip);
    detail["nth"] = json!(nth);
    event(s, now, RESTARTED, &slug, detail);
    // The tip itself, not a flag: a later `land.pr` copies this one's
    // fields, and must not pass for the restart with another `to`.
    let marks = [("refreshed", json!(false)), ("restarted", json!(tip))];
    record_tip(s, project, pr, &st.head_sha, &tip, &marks, now);
    Restart::Pushed(tip, nth)
}

/// When GitHub's refusal of this head's reruns was recorded, if every check
/// failing on it now is still cancelled and of a run it refused for good.
fn refused_for_good(
    q: &(impl crate::util::Querier + ?Sized),
    slug: &str,
    number: i64,
    st: &crate::landing_pr::PrState,
) -> Option<String> {
    let row = crate::util::query_rows(
        q,
        "SELECT detail, at FROM events WHERE subject = ?1 AND action = 'land.pr-rerun' AND json_valid(detail)
         AND json_extract(detail, '$.number') = ?2 AND json_extract(detail, '$.head_sha') = ?3
         ORDER BY seq DESC LIMIT 1",
        &[&slug, &number, &st.head_sha],
    )
    .ok()?
    .into_iter()
    .next()?;
    let asked: Value = serde_json::from_str(&row.str("detail")).ok()?;
    let refused: Vec<u64> = asked["refused"]
        .as_array()?
        .iter()
        .filter(|r| never_retried(r["why"].as_str().unwrap_or_default()))
        .filter_map(|r| r["run"].as_u64())
        .collect();
    let all = !st.failed.is_empty()
        && st.failed.len() == st.failing_checks.len()
        && st.failed.iter().all(|c| {
            c.conclusion == "CANCELLED"
                && runner_shortage::run_of(&c.url).is_some_and(|run| refused.contains(&run))
        });
    all.then(|| row.str("at"))
}

/// How many events `action` pull request `number` has.
fn recorded(
    q: &(impl crate::util::Querier + ?Sized),
    slug: &str,
    number: i64,
    action: &str,
) -> Result<usize, ()> {
    crate::util::query_rows(
        q,
        "SELECT seq FROM events WHERE subject = ?1 AND action = ?2 AND json_valid(detail)
         AND json_extract(detail, '$.number') = ?3",
        &[&slug, &action, &number],
    )
    .map(|rows| rows.len())
    .map_err(|_| ())
}

/// Makes a commit with the tree of `head`'s tip and pushes it onto `head`,
/// leasing on the tip the forge named. It carries the identity of Hive's
/// merge commits and is signed when they are: `git merge` reads
/// `commit.gpgsign`, `git commit-tree` does not and is told. No worktree
/// and no commit hook: it changes no file.
fn push_empty(
    s: &hive_store::Store,
    root: &str,
    up: &Upstream,
    head: &str,
    head_sha: &str,
) -> Result<String, String> {
    let there = fetch_head(s, root, up, head)?;
    if there.is_empty() {
        return Err(format!("{head} is gone from {}", up.name()));
    }
    if there != head_sha {
        return Err(format!(
            "{head} moved to {} since the forge was read",
            crate::recipe::short(&there, 12)
        ));
    }
    let git = |args: &[&str]| crate::util::git_timeout(root, Duration::from_secs(120), args);
    let signed = git(&["config", "--type=bool", "--get", "commit.gpgsign"])
        .stdout
        .trim()
        == "true";
    let tree = format!("{there}^{{tree}}");
    let mut args = vec![
        "-c",
        "user.name=Hive",
        "-c",
        "user.email=hive@localhost",
        "commit-tree",
        &tree,
        "-p",
        &there,
        "-m",
        "Start the checks again",
        "-m",
        "No GitHub-hosted runner took a check of the commit before this one, and GitHub does not rerun it. This commit changes no file.",
    ];
    if signed {
        args.push("-S");
    }
    let made = git(&args);
    let tip = made.stdout.trim().to_string();
    if !made.ok() || tip.is_empty() {
        let said = made.err.clone().unwrap_or_else(|| made.stderr.clone());
        return Err(format!(
            "the empty commit could not be made: {}",
            crate::run::squeeze(&said, 200)
        ));
    }
    push_rev(s, root, up, &tip, head, Some(&there))?;
    follow_pushed_head(root, up, head, &there, &tip);
    Ok(tip)
}
