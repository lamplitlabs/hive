//! An open pull request whose merge would leave its base unchanged is
//! closed as landed on the delivery pass, without a review job (TASK-185,
//! decided on TASK-167): merging its head into the default branch gives the
//! default branch's own tree (`git merge-tree`), because what it carries
//! reached the default branch another way - a pull request beside it with
//! the same commits (#305 and #306 on 27 November), a stack whose top
//! merged first, a hand landing. A review job for one cost a whole check on
//! the busiest machine and held every pull request stacked on it; twice in
//! one afternoon the owner's agent merged one by hand.
//!
//! The pull request is closed on the forge with a comment naming the
//! commit of the default branch that holds its change, and recorded as
//! `land.merged` with `landed: "base unchanged"`: its work is on the
//! default branch, so what follows is what follows a merge (`after_merge`
//! in delivery.rs) - its task done, its jobs' branches cleared, its
//! conversation finished, the owner's merge question answered, the stack
//! above moved onto its base and its head deleted on the upstream once
//! nothing is based on it. A review job queued for it is cancelled.
//!
//! Left to the review: a pull request stacked on another (its base is not
//! the default branch, so the change is not landed yet), an experiment's
//! (its own lane, `experiments.rs`, closes it as superseded), one under a
//! review at work or a "changes" verdict, one whose task has jobs still
//! running, a head the forge's listing has not caught up with, and any
//! answer git could not give.

use super::*;

/// Judges one open pull request of the pass and closes it as landed when
/// its merge would leave the default branch's tree as it is. `def_tip`
/// holds the upstream's default branch, fetched once per pass. Returns
/// whether it was settled, with the log lines.
#[allow(clippy::too_many_arguments)]
pub(super) fn tend_open(
    s: &hive_store::Store,
    project: &Row,
    up: &Upstream,
    pr: &Value,
    st: &crate::landing_pr::PrState,
    listed: &BTreeMap<i64, crate::landing_pr::PrState>,
    def_tip: &mut Option<String>,
    now: &str,
) -> (bool, Vec<String>) {
    let slug = project.str("slug");
    let root = project.str("path");
    let number = number_of(pr);
    let base = field(pr, "base");
    if !base.is_empty() && base != up.remote_branch {
        return (false, Vec::new());
    }
    let head = if st.head.is_empty() {
        field_of(pr, "head")
    } else {
        st.head.clone()
    };
    if head.is_empty() || st.is_draft {
        return (false, Vec::new());
    }
    if left_to_review(s, &slug, pr) {
        return (false, Vec::new());
    }
    let kind = kind_of(pr);
    let line = format!("{kind} pr {slug}: #{number}");
    let def_sha = match def_tip {
        Some(sha) => sha.clone(),
        None => match fetch_head(s, &root, up, &up.remote_branch) {
            Ok(sha) => {
                *def_tip = Some(sha.clone());
                sha
            }
            Err(e) => {
                // Said once for the pass; the review lane judges by what
                // the checkout holds.
                *def_tip = Some(String::new());
                return (false, vec![format!("{line}: {e}")]);
            }
        },
    };
    if def_sha.is_empty() {
        return (false, Vec::new());
    }
    // The head the forge names is mostly in the checkout already (the
    // delivery pushed it from there): no fetch per pull request per pass.
    let head_sha = if !st.head_sha.is_empty() && has_commit(&root, &st.head_sha) {
        st.head_sha.clone()
    } else {
        match fetch_head(s, &root, up, &head) {
            Ok(sha) if !sha.is_empty() => sha,
            // The forge closes a pull request whose branch went; it says
            // so on its own next pass.
            Ok(_) => return (false, Vec::new()),
            Err(e) => return (false, vec![format!("{line}: {e}")]),
        }
    };
    // The forge's listing lagging a push: judge the head on the next pass.
    if !st.head_sha.is_empty() && st.head_sha != head_sha {
        return (false, Vec::new());
    }
    if !lands_nothing(&root, &def_sha, &head_sha) {
        return (false, Vec::new());
    }
    (
        true,
        close_as_landed(s, project, up, pr, &head, &head_sha, &def_sha, listed, now),
    )
}

/// Whether merging `head_sha` into `def_sha` leaves `def_sha`'s tree as it
/// is: the head is in the default branch's history already, or `git
/// merge-tree` merges it cleanly into the very same tree. False whenever
/// git cannot say (a missing object, histories with nothing in common, a
/// timeout): such a pull request goes to the review as before.
pub(crate) fn lands_nothing(root: &str, def_sha: &str, head_sha: &str) -> bool {
    if root.is_empty() || def_sha.is_empty() || head_sha.is_empty() {
        return false;
    }
    if is_ancestor(root, head_sha, def_sha) {
        return true;
    }
    let git = |args: &[&str]| crate::util::git_timeout(root, Duration::from_secs(120), args);
    let merged = git(&["merge-tree", "--write-tree", def_sha, head_sha]);
    if merged.err.is_some() || merged.code != 0 {
        return false;
    }
    let tree = merged
        .stdout
        .lines()
        .next()
        .unwrap_or("")
        .trim()
        .to_string();
    let def_tree = git(&["rev-parse", "--verify", &format!("{def_sha}^{{tree}}")]);
    def_tree.ok() && tree.len() >= 40 && tree == def_tree.stdout.trim()
}

/// Whether the checkout at `root` has the commit `sha`.
fn has_commit(root: &str, sha: &str) -> bool {
    crate::util::git_timeout(
        root,
        Duration::from_secs(10),
        &["cat-file", "-e", &format!("{sha}^{{commit}}")],
    )
    .ok()
}

/// [`lands_nothing`] for the review lane, read from the checkout alone (no
/// fetch): the upstream's default branch as the last fetch left it against
/// the head the forge names. A pull request opened by this pass's delivery
/// after its open ones were judged gets no review job queued for it; the
/// next delivery pass closes it as landed.
pub(crate) fn lands_nothing_on_upstream(project: &Row, view_head_sha: &str, draft: bool) -> bool {
    let root = project.str("path");
    if draft || root.is_empty() || view_head_sha.is_empty() {
        return false;
    }
    let def = crate::baseline::default_branch(project.clone());
    let Some(up) = crate::forge::upstream_of(&root, &def) else {
        return false;
    };
    let def_sha = rev(&root, &up.upstream_ref);
    lands_nothing(&root, &def_sha, view_head_sha)
}

/// Whether the pull request is left to the review this pass: a review at
/// work on it (its verdict comes soon, and a close under it would only
/// confuse it), a "changes" verdict or a fix job whose follow-up brings new
/// work, or a task with jobs still to run, whose branches the next push
/// adds. A store that cannot be read leaves it too.
fn left_to_review(s: &hive_store::Store, slug: &str, pr: &Value) -> bool {
    let number = number_of(pr);
    let Ok(conn) = s.conn() else {
        return true;
    };
    let source = format!("{}{slug}:{number}", crate::review::SOURCE_PREFIX);
    let started = !crate::util::query_rows(
        &conn,
        "SELECT id FROM jobs WHERE project = ? AND kind = ? AND source = ? AND status IN ('leased', 'waiting') LIMIT 1",
        &[&slug, &crate::review::KIND, &source],
    )
    .unwrap_or_default()
    .is_empty();
    if started {
        return true;
    }
    let newest = crate::util::query_one(
        &conn,
        "SELECT action FROM events WHERE subject = ? AND json_valid(detail)
         AND json_extract(detail, '$.number') = ?
         AND action IN ('land.pr', 'review.changes', 'review.again', 'review.owner', 'review.failed', 'review.merge-wait')
         ORDER BY seq DESC LIMIT 1",
        &[&slug, &number],
    )
    .ok()
    .flatten()
    .map(|r| r.str("action"))
    .unwrap_or_default();
    if newest == "review.changes" {
        return true;
    }
    let fix = format!("{}{slug}:{number}", crate::review::FIX_SOURCE_PREFIX);
    let fixing = !crate::util::query_rows(
        &conn,
        "SELECT id FROM jobs WHERE project = ? AND source = ? AND status IN ('queued', 'leased', 'waiting', 'blocked') LIMIT 1",
        &[&slug, &fix],
    )
    .unwrap_or_default()
    .is_empty();
    if fixing {
        return true;
    }
    let task = field(pr, "task");
    if !task.is_empty() {
        let (exact, labelled) = hive_store::task_source_params(task);
        let busy = !crate::util::query_rows(
            &conn,
            &format!(
                "SELECT id FROM jobs WHERE +project = ? AND status IN ('queued', 'leased', 'waiting', 'blocked') AND kind != ? AND {} LIMIT 1",
                hive_store::task_source_clause("source")
            ),
            &[&slug, &crate::review::KIND, &exact, &labelled],
        )
        .unwrap_or_default()
        .is_empty();
        if busy {
            return true;
        }
    }
    false
}

/// Closes the pull request on the forge with a comment naming the commit
/// that holds its change, records it as `land.merged` (`landed: "base
/// unchanged"`) and does what follows a merge. A forge that refuses the
/// close changes nothing: the next pass judges it again.
#[allow(clippy::too_many_arguments)]
fn close_as_landed(
    s: &hive_store::Store,
    project: &Row,
    up: &Upstream,
    pr: &Value,
    head: &str,
    head_sha: &str,
    def_sha: &str,
    listed: &BTreeMap<i64, crate::landing_pr::PrState>,
    now: &str,
) -> Vec<String> {
    let slug = project.str("slug");
    let root = project.str("path");
    let number = number_of(pr);
    let kind = kind_of(pr);
    let def = &up.remote_branch;
    let commit = experiments::describe_commit(&root, def_sha);
    let comment = format!(
        "Closed by Hive as landed: merging `{head}` into `{def}` would leave `{def}` as it is at {commit}, \
         so what it carries is on `{def}` already and no review is needed. Its work counts as merged; \
         the branch `{head}` is deleted once no pull request is based on it."
    );
    let line = format!("{kind} pr {slug}: #{number}");
    if let Err(e) = crate::landing_pr::close_pull_request(s, &root, &up.repo, number, &comment) {
        return vec![format!(
            "{line} lands nothing on {def} at {} but was not closed: {e}",
            crate::recipe::short(def_sha, 12)
        )];
    }
    let st = listed.get(&number).cloned().unwrap_or_default();
    let mut detail = settle_detail(
        pr,
        &slug,
        &crate::landing_pr::PrState {
            state: "CLOSED".into(),
            url: st.url.clone(),
            ..Default::default()
        },
    );
    detail["merged_at"] = json!(now);
    detail["landed"] = json!("base unchanged");
    detail["head_sha"] = json!(head_sha);
    detail["sha"] = json!(def_sha);
    // Nothing changed on the default branch: the changed files are none,
    // said now, so the evidence backfill does not count the head's files
    // as delivered a second time.
    if let Ok(evidence) = hive_codedelivery::summarize_name_status(
        &[],
        def_sha,
        def_sha,
        hive_codedelivery::DEFAULT_CODE_PATH_LIMIT,
        hive_codedelivery::DEFAULT_FILE_LIMIT,
        None,
    ) {
        detail["code_delivery"] = serde_json::to_value(evidence).unwrap_or(Value::Null);
    }
    event(s, now, "land.merged", &slug, detail);
    let mut first = format!(
        "{line} closed as landed: its merge leaves {def} unchanged at {}",
        crate::recipe::short(def_sha, 12)
    );
    if let Some(job) = cancel_review(s, &slug, number, now) {
        first.push_str(&format!("; review job {job} cancelled"));
    }
    let url = if st.url.is_empty() {
        field_of(pr, "url")
    } else {
        st.url.clone()
    };
    first.push_str(&after_merge(
        s,
        project,
        pr,
        &url,
        &format!(
            "Pull request #{number} was closed as landed: its change is on {def} already; nothing is left to merge."
        ),
        now,
    ));
    let mut lines = vec![first];
    // Its change is on the default branch: the ones built on it move onto
    // its base as after a merge, before its branch goes from the remote.
    lines.extend(retarget_stacked(s, project, up, pr, listed, false, now));
    if stacked_on_head(s, &slug, pr) {
        lines.push(format!(
            "pr {slug}: {head} kept on {}: a pull request is still based on it",
            up.remote
        ));
    } else {
        lines.push(
            match experiments::delete_remote_branch(s, &root, up, head, head_sha) {
                Ok(()) => format!("pr {slug}: {head} deleted on {}", up.remote),
                Err(e) => format!("pr {slug}: {head} not deleted on {}: {e}", up.remote),
            },
        );
    }
    lines
}

/// Cancels the review job queued for pull request `number`, if one waits:
/// the pull request is settled and the review has nothing left to decide.
/// Returns the job's id.
fn cancel_review(s: &hive_store::Store, slug: &str, number: i64, now: &str) -> Option<String> {
    let conn = s.conn().ok()?;
    let source = format!("{}{slug}:{number}", crate::review::SOURCE_PREFIX);
    let job = crate::util::query_one(
        &conn,
        "SELECT id FROM jobs WHERE project = ? AND kind = ? AND source = ? AND status = 'queued' LIMIT 1",
        &[&slug, &crate::review::KIND, &source],
    )
    .ok()
    .flatten()?
    .str("id");
    let why = format!(
        "pull request #{number} was closed as landed: its merge leaves the default branch unchanged"
    );
    let changed = conn
        .execute(
            "UPDATE jobs SET status = 'cancelled', result = ?, finished_at = ?, lease_agent = '', lease_until = '' WHERE id = ? AND status = 'queued'",
            rusqlite::params![why, now, job],
        )
        .unwrap_or(0);
    if changed == 0 {
        return None;
    }
    crate::util::event_at(&conn, now, ACTOR, "job.cancelled", &job, Value::String(why));
    Some(job)
}
