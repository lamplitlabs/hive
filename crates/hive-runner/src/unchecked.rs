//! Finished work the runner stopped in its check (TASK-134 follow-up).
//!
//! A run whose worker had finished and committed was in its end check when a
//! forced restart (the hold cap, `daemon.restart_max_minutes`) stopped it; the
//! run was `lost`, the job went back to the queue and the clone - the only
//! copy of the commits - was removed, so the next run did the task again from
//! nothing (job-20261126T082845Z-4ef6b5, 2026-11-26). Now the stop keeps the
//! clone's commits on [`unchecked_branch`] in the project's checkout and
//! writes [`UNCHECKED_EVENT`] down; the job's next run on this machine takes
//! that branch instead of starting a worker, and checks and lands it as the
//! stopped run would have.
//!
//! A check the full disk refused (exit 71, `daemon.min_free_mb`) judged
//! nothing either, so its commits are kept the same way; that run costs the
//! job an attempt, and the last attempt fails.

use crate::util::Row;

/// The event a stopped check leaves on its job: what the next run needs to
/// check the kept commits as the run that made them.
pub(crate) const UNCHECKED_EVENT: &str = "run.unchecked";

/// The branch in the project's checkout that holds the commits of a run the
/// runner stopped in its check. Not the job's own `hive/<agent>/<job>`: the
/// run that checks them lands there, and refuses a branch that exists.
pub(crate) fn unchecked_branch(agent: &str, job_id: &str) -> String {
    format!("hive/{agent}/{job_id}{UNCHECKED_SUFFIX}")
}
pub(crate) const UNCHECKED_SUFFIX: &str = "-unchecked";

/// Finished, unchecked work of a job: the commits on `branch` past `base`,
/// signed by `pubkey` for `agent` (the run that made them), and the report
/// lines its worker wrote.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Unchecked {
    /// The run that recorded it (the one the runner stopped).
    pub run: String,
    /// The worker whose commits these are; the identity check holds them to it.
    pub agent: String,
    pub pubkey: String,
    pub branch: String,
    pub base: String,
    /// The worker's report lines (`SUMMARY:`, `FINDING:`, `VOTE:` ...).
    pub report: String,
    pub commits: i64,
    /// The stopped run's clone when its commits could not be fetched onto
    /// `branch` (TASK-152 item 1): the next run fetches them from there
    /// before it makes its own clone, which would remove this one. Empty
    /// once they are on the branch.
    pub clone: String,
}

impl Unchecked {
    fn detail(&self) -> serde_json::Value {
        serde_json::json!({
            "run": self.run,
            "agent": self.agent,
            "pubkey": self.pubkey,
            "branch": self.branch,
            "base": self.base,
            "report": self.report,
            "commits": self.commits,
            "clone": self.clone,
        })
    }
}

/// The report lines of a worker's output, the rest left out: enough for the
/// run that checks the work to read the worker's summary, findings and votes
/// again. `summary` stands in when no `SUMMARY:` line is among them (the
/// worker reported through `hive job finish`).
pub(crate) fn report_lines(text: &str, summary: &str) -> String {
    let mut lines: Vec<&str> = text
        .lines()
        .filter(|l| {
            crate::brief::REPORT_LINE_RE.is_match(l)
                || crate::brief::VOTE_LINE_RE.is_match(l)
                || crate::brief::DECIDE_LINE_RE.is_match(l)
                || crate::brief::VERDICT_LINE_RE.is_match(l)
        })
        .collect();
    let has_summary = lines.iter().any(|l| {
        crate::brief::REPORT_LINE_RE
            .captures(l)
            .is_some_and(|c| &c[1] == "SUMMARY")
    });
    let fallback = format!("SUMMARY: {}", summary.trim());
    if !has_summary && !summary.trim().is_empty() {
        lines.insert(0, &fallback);
    }
    lines.join("\n")
}

/// Writes the job's unchecked work down (`run.unchecked` on the job).
pub(crate) fn record(
    q: &(impl crate::util::Querier + ?Sized),
    now: &str,
    job_id: &str,
    u: &Unchecked,
) {
    crate::util::event_at(q, now, "runner", UNCHECKED_EVENT, job_id, u.detail());
}

/// The unchecked work the job's next run should check: the latest
/// `run.unchecked` of the job, while no later run judged the job (a run that
/// errored or was stopped before judging leaves it waiting) and its branch is
/// still in the checkout at `root`.
pub(crate) fn pending(s: &hive_store::Store, job_id: &str, root: &str) -> Option<Unchecked> {
    let conn = s.conn().ok()?;
    let ev = crate::util::query_one(
        &conn,
        "SELECT detail FROM events WHERE action = ? AND subject = ? ORDER BY seq DESC LIMIT 1",
        &[&UNCHECKED_EVENT, &job_id],
    )
    .ok()??;
    let d = crate::util::json_map(&ev.str("detail"));
    let text = |k: &str| {
        d.get(k)
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string()
    };
    let u = Unchecked {
        run: text("run"),
        agent: text("agent"),
        pubkey: text("pubkey"),
        branch: text("branch"),
        base: text("base"),
        report: text("report"),
        commits: d.get("commits").and_then(|v| v.as_i64()).unwrap_or(0),
        clone: text("clone"),
    };
    if u.run.is_empty() || u.agent.is_empty() || u.branch.is_empty() || u.base.is_empty() {
        return None;
    }
    let later: Row = crate::util::must_one(
        &conn,
        &format!(
            "SELECT COUNT(*) AS n FROM runs WHERE job_id = ? AND id != ? AND started_at >= (SELECT started_at FROM runs WHERE id = ?) AND status NOT IN ({UNJUDGED_RUN_STATUSES})"
        ),
        &[&job_id, &u.run, &u.run],
    );
    if later.int("n") > 0 {
        return None;
    }
    if root.is_empty() || !branch_exists(root, &u.branch) {
        return None;
    }
    Some(u)
}

/// The kept work of the job whose commits are still only in the stopped
/// run's clone (`clone` in the event): the fetch onto its branch failed when
/// the run stopped. The job's next run fetches them from there with
/// [`fetch_kept_clone`] before it prepares its own clone - which removes
/// that directory - instead of starting over (TASK-152 item 1).
pub(crate) fn stranded(s: &hive_store::Store, job_id: &str, root: &str) -> Option<Unchecked> {
    let conn = s.conn().ok()?;
    let ev = crate::util::query_one(
        &conn,
        "SELECT detail FROM events WHERE action = ? AND subject = ? ORDER BY seq DESC LIMIT 1",
        &[&UNCHECKED_EVENT, &job_id],
    )
    .ok()??;
    let d = crate::util::json_map(&ev.str("detail"));
    let clone = d.get("clone").and_then(|v| v.as_str()).unwrap_or_default();
    let run = d.get("run").and_then(|v| v.as_str()).unwrap_or_default();
    let branch = d.get("branch").and_then(|v| v.as_str()).unwrap_or_default();
    if clone.is_empty() || run.is_empty() || branch.is_empty() || root.is_empty() {
        return None;
    }
    if branch_exists(root, branch) || !std::path::Path::new(clone).join(".git").exists() {
        return None;
    }
    let later: Row = crate::util::must_one(
        &conn,
        &format!(
            "SELECT COUNT(*) AS n FROM runs WHERE job_id = ? AND id != ? AND started_at >= (SELECT started_at FROM runs WHERE id = ?) AND status NOT IN ({UNJUDGED_RUN_STATUSES})"
        ),
        &[&job_id, &run, &run],
    );
    if later.int("n") > 0 {
        return None;
    }
    Some(Unchecked {
        run: run.to_string(),
        agent: d
            .get("agent")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string(),
        pubkey: d
            .get("pubkey")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string(),
        branch: branch.to_string(),
        base: d
            .get("base")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string(),
        report: d
            .get("report")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string(),
        commits: d.get("commits").and_then(|v| v.as_i64()).unwrap_or(0),
        clone: clone.to_string(),
    })
}

/// Fetches the stopped run's commits from its kept clone onto the kept
/// branch in the checkout at `root`; returns git's words when it could not.
pub(crate) fn fetch_kept_clone(root: &str, u: &Unchecked) -> Result<(), String> {
    let fetched = crate::util::git(
        root,
        &[
            "fetch",
            "-q",
            "--no-tags",
            &u.clone,
            &format!("+HEAD:refs/heads/{}", u.branch),
        ],
    );
    if fetched.ok() {
        Ok(())
    } else {
        Err(fetched.stderr.trim().to_string())
    }
}

/// The SQL condition (over the jobs alias `j`) of a job with kept work
/// waiting for its check on this machine: a `run.unchecked` with no later
/// run that judged the job. Its commits are on a branch of this machine's
/// checkout (or in a clone here), which no other machine can reach, so the
/// lease keeps such a job off remote slots as it keeps a session held here
/// (TASK-152 item 2).
pub(crate) fn pending_sql() -> String {
    format!(
        "EXISTS (SELECT 1 FROM events e JOIN runs r1 ON r1.id = json_extract(e.detail, '$.run') WHERE e.action = '{UNCHECKED_EVENT}' AND e.subject = j.id AND json_valid(e.detail) AND NOT EXISTS (SELECT 1 FROM runs r2 WHERE r2.job_id = j.id AND r2.id != r1.id AND r2.started_at >= r1.started_at AND r2.status NOT IN ({UNJUDGED_RUN_STATUSES})))"
    )
}

/// The SQL condition (over the jobs alias `j`) that pins a job to this
/// machine for its kept work, with the values to bind: the work is pending
/// ([`pending_sql`]) and this machine (`local`, `executor::local_executor_row`)
/// could take the job - it offers what the job needs and, while it is kept
/// for the work that needs something, the job needs something (as
/// `jobs::owner_work_queued_here`). A job this machine cannot run is not
/// pinned: its kept work would wait for a lease that never comes here, so a
/// hand takes it and does the task again rather than never (TASK-152 review).
/// Nor is it pinned where no code runs here (TASK-182 item a): a machine
/// with no slots (`workers` 0, `capacity 0`), a brain that takes no code
/// (`brain.code none`, which leases only `jobs::NO_CODE_KINDS` here), or a
/// project this machine was found unfit for (`recipe::unfit_projects`,
/// which the lease's own fit check and the owner's queue pass) - each would
/// keep the job off a hand while no lease here ever comes.
pub(crate) fn pinned_here_sql(
    q: &(impl crate::util::Querier + ?Sized),
    local: &Row,
    now: &str,
) -> (String, Vec<String>) {
    if local.int("workers") <= 0 {
        return ("0".to_string(), Vec::new());
    }
    let (fit, mut words) = hive_store::needs::sql_fit("j.needs", &crate::executor::caps(local));
    let reserved = if crate::executor::reserved(local) {
        " AND j.needs != ''"
    } else {
        ""
    };
    let brain_code = crate::util::must_one(
        q,
        "SELECT value FROM settings WHERE name = ?",
        &[&crate::jobs::BRAIN_CODE_SETTING],
    )
    .str("value");
    let no_code = if brain_code
        .trim()
        .eq_ignore_ascii_case(crate::jobs::BRAIN_CODE_NONE)
    {
        format!(" AND j.kind IN ({})", crate::jobs::no_code_kinds_sql())
    } else {
        String::new()
    };
    let unfit: Vec<String> = crate::recipe::unfit_projects(q, crate::executor::LOCAL_EXECUTOR, now)
        .into_keys()
        .collect();
    let fit_project = if unfit.is_empty() {
        String::new()
    } else {
        format!(
            " AND j.project NOT IN ({})",
            vec!["?"; unfit.len()].join(", ")
        )
    };
    words.extend(unfit);
    (
        format!(
            "({} AND {fit}{reserved}{no_code}{fit_project})",
            pending_sql()
        ),
        words,
    )
}

/// The amendments of the job's task written after its work was kept: the
/// kept commits predate them, so the run that checks and lands them says
/// so (TASK-152 item 7). Each entry is `rev N: note`. The work counts as
/// kept from the first `run.unchecked` of the unbroken chain - no run that
/// judged the job started after its kept run - not the newest: a fetch from
/// a kept clone and a check stopped again write fresh ones for the same
/// commits, and the amendments before those still postdate the work.
pub(crate) fn amended_since_kept(s: &hive_store::Store, job_id: &str, source: &str) -> Vec<String> {
    let task = crate::compute::task_of_source(source);
    if task.is_empty() {
        return Vec::new();
    }
    let Ok(conn) = s.conn() else {
        return Vec::new();
    };
    crate::util::must_rows(
        &conn,
        &format!(
            "SELECT detail FROM events WHERE action = 'task.amended' AND subject = ?1 AND seq > COALESCE((SELECT MIN(e.seq) FROM events e LEFT JOIN runs r1 ON r1.id = json_extract(e.detail, '$.run') WHERE e.action = ?2 AND e.subject = ?3 AND json_valid(e.detail) AND NOT EXISTS (SELECT 1 FROM runs r2 WHERE r2.job_id = ?3 AND r2.id != r1.id AND r2.started_at >= r1.started_at AND r2.status NOT IN ({UNJUDGED_RUN_STATUSES}))), 0) ORDER BY seq"
        ),
        &[&task, &UNCHECKED_EVENT, &job_id],
    )
    .iter()
    .map(|r| {
        let d = crate::util::json_map(&r.str("detail"));
        let rev = d.get("rev").and_then(|v| v.as_i64()).unwrap_or(0);
        let note = d.get("note").and_then(|v| v.as_str()).unwrap_or_default().trim();
        if note.is_empty() {
            format!("rev {rev}")
        } else {
            format!("rev {rev}: {}", crate::util::trunc(note, 200))
        }
    })
    .collect()
}

/// Run statuses that leave a job's work unjudged: the run is on, or it
/// stopped before any verdict.
const UNJUDGED_RUN_STATUSES: &str = "'running', 'error', 'lost', 'held', 'dry-run'";

pub(crate) fn branch_exists(root: &str, branch: &str) -> bool {
    crate::util::git(
        root,
        &[
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("refs/heads/{branch}"),
        ],
    )
    .ok()
}

/// Puts the kept commits into the run's fresh `clone`: its HEAD becomes the
/// branch's tip. Returns why it could not.
pub(crate) fn check_out(clone: &str, root: &str, u: &Unchecked) -> Result<(), String> {
    let fetched = crate::util::git(
        clone,
        &[
            "fetch",
            "-q",
            "--no-tags",
            root,
            &format!("refs/heads/{}", u.branch),
        ],
    );
    if !fetched.ok() {
        return Err(format!(
            "could not fetch {} into the clone: {}",
            u.branch,
            fetched.stderr.trim()
        ));
    }
    let reset = crate::util::git(clone, &["reset", "-q", "--hard", "FETCH_HEAD"]);
    if !reset.ok() {
        return Err(format!(
            "could not check out {}: {}",
            u.branch,
            reset.stderr.trim()
        ));
    }
    if !crate::util::git(clone, &["merge-base", "--is-ancestor", &u.base, "HEAD"]).ok() {
        return Err(format!(
            "{} does not stand on its base {}",
            u.branch, u.base
        ));
    }
    Ok(())
}

/// Removes the branch once its commits are judged and landed on the job's own.
pub(crate) fn drop_branch(root: &str, branch: &str) {
    let _ = crate::util::git(root, &["branch", "-q", "-D", branch]);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// TASK-152 item 7: the run that checks kept work names the task's
    /// amendments written after the work was kept, and only those.
    #[test]
    fn amendments_after_the_kept_work_are_named() {
        let _serial = crate::test_helpers::serial();
        let s = crate::test_helpers::new_store();
        crate::test_helpers::new_bare_repo(&s);
        let task = hive_tasks::tasks::new(&s, "proj", "a note", "add a note", 0, "human").unwrap();
        hive_tasks::tasks::amend(&s, &task.id, "", "add a note, longer", "before", "human")
            .unwrap();
        let source = format!("task:{}", task.id);
        assert!(
            amended_since_kept(&s, "job-1", "test").is_empty(),
            "no task"
        );
        record(
            &s.conn().unwrap(),
            &s.now(),
            "job-1",
            &Unchecked {
                run: "run-1".into(),
                ..Default::default()
            },
        );
        assert!(amended_since_kept(&s, "job-1", &source).is_empty());
        hive_tasks::tasks::amend(
            &s,
            &task.id,
            "",
            "add a short note",
            "shorter please",
            "human",
        )
        .unwrap();
        let after = amended_since_kept(&s, "job-1", &source);
        assert_eq!(after.len(), 1, "{after:?}");
        assert!(after[0].contains("shorter please"), "{after:?}");
        // A fetch from the kept clone (or a check stopped again) writes a
        // fresh record for the same work: the amendment before it still
        // postdates the work.
        record(
            &s.conn().unwrap(),
            &s.now(),
            "job-1",
            &Unchecked {
                run: "run-1".into(),
                ..Default::default()
            },
        );
        let again = amended_since_kept(&s, "job-1", &source);
        assert_eq!(again, after, "counted from the first kept record");
        // Once a later run judged the job, a new chain starts at the work
        // kept after it.
        let conn = s.conn().unwrap();
        for (run, started, status) in [
            ("run-1", "2026-01-01T00:00:00Z", "lost"),
            ("run-2", "2026-01-01T01:00:00Z", "failed"),
            ("run-3", "2026-01-01T02:00:00Z", "lost"),
        ] {
            crate::util::exec1(
                &conn,
                "INSERT INTO runs (id, job_id, agent, project, started_at, status, executor) VALUES (?, 'job-1', 'borealis', 'proj', ?, ?, 'local')",
                &[&run, &started, &status],
            );
        }
        record(
            &conn,
            &s.now(),
            "job-1",
            &Unchecked {
                run: "run-3".into(),
                ..Default::default()
            },
        );
        assert!(amended_since_kept(&s, "job-1", &source).is_empty());
    }

    #[test]
    fn report_lines_keep_the_report_and_fall_back_to_the_summary() {
        let out =
            "compiling...\nSUMMARY: done - added a note\nnoise\nFINDING: x\nVOTE: SUG-1 up good\n";
        assert_eq!(
            report_lines(out, "ignored"),
            "SUMMARY: done - added a note\nFINDING: x\nVOTE: SUG-1 up good"
        );
        assert_eq!(
            report_lines("FINDING: y", "done - via hive job finish"),
            "SUMMARY: done - via hive job finish\nFINDING: y"
        );
        assert_eq!(report_lines("", ""), "");
        assert_eq!(
            unchecked_branch("aurora", "job-1"),
            "hive/aurora/job-1-unchecked"
        );
    }
}
