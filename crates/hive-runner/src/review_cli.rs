//! `hive review`: what the review agent runs inside its job clone to read
//! a pull request, put its head in the clone, and give exactly one verdict
//! (merge, changes, owner). Every GitHub call goes through
//! `review::gh`, which runs as the account that can see the repository; the
//! agent never calls `gh` itself. The owner can run the same commands at a
//! terminal with `--project`.

use anyhow::Result;
use hive_cli::{Context, FlagSet};
use serde::Serialize;
use std::io::Write;

use crate::review::{self, OpenPr, PrView};
use crate::review_check;
use crate::review_proof;
use crate::util::Row;

pub(crate) fn review_flags(fs: &mut FlagSet) {
    fs.string_var(
        "note",
        "",
        "changes|owner: the review's findings (the follow-up job's brief, or what the owner reads)",
    );
    fs.string_var(
        "by",
        "",
        "merge|changes: `owner` gives the owner's verdict (a merge past the complexity rule; changes after a hand-over); a command run outside a job is the owner's",
    );
    fs.string_var(
        "met",
        "",
        "merge|changes|owner: a `LIST` of the checks of the brief's proof you saw hold, by the numbers show prints (1,2 or all)",
    );
    fs.string_var(
        "unmet",
        "",
        "changes|owner: a `LIST` of the checks of the proof that do not hold (3); they go under the note",
    );
    fs.string_var(
        "later",
        "",
        "merge|changes|owner: a `LIST` of the checks of the proof that can only be seen after the merge (4)",
    );
}

#[derive(Serialize)]
struct ListEntry {
    #[serde(flatten)]
    pr: OpenPr,
    project: String,
    /// `waiting`, `queued`, `running`, or `failed`.
    state: String,
    job: String,
    reasons: Vec<String>,
    /// `#N` when the pull request stacks on one that must merge first.
    #[serde(skip_serializing_if = "Option::is_none")]
    stacked_on: Option<String>,
}

#[derive(Serialize)]
struct ShowOut<'a> {
    project: &'a str,
    #[serde(flatten)]
    view: &'a PrView,
    kind: &'a str,
    task: &'a str,
    reasons: &'a [String],
    care: &'a [String],
    /// What merging the head into the base changes, when the review clone
    /// holds the head and the merge changes fewer of the forge's `files`.
    #[serde(skip_serializing_if = "Option::is_none")]
    merge_files: Option<Vec<MergeFile<'a>>>,
    /// The forge's files the merge leaves as the base has them.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    already_on_base: Vec<String>,
    /// What was asked: the brief of the pull request's task or job.
    #[serde(skip_serializing_if = "str::is_empty")]
    brief: &'a str,
    /// The checks of the brief's proof, numbered as a verdict names them.
    #[serde(skip_serializing_if = "<[_]>::is_empty")]
    proof: &'a [hive_tasks::proof::ProofItem],
}

#[derive(Serialize)]
struct MergeFile<'a> {
    path: &'a str,
    additions: i64,
    deletions: i64,
}

fn store(c: &Context) -> Result<&hive_store::Store> {
    c.store
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("review: store is needed"))
}

fn usage(sub: &str) -> anyhow::Error {
    let what = if sub.is_empty() {
        "hive review needs a subcommand".to_string()
    } else {
        format!("hive review: unknown subcommand {sub:?}")
    };
    hive_cli::errorf(2, &what, "see the usage", "hive help review").into()
}

fn number_arg(args: &[String]) -> Result<i64> {
    match args
        .first()
        .and_then(|a| a.trim_start_matches('#').parse::<i64>().ok())
    {
        Some(n) if n > 0 => Ok(n),
        _ => Err(hive_cli::errorf(
            2,
            "Missing pull request number",
            "the command needs the pull request's number",
            "hive review show 7",
        )
        .into()),
    }
}

fn need_note(fs: &FlagSet, verdict: &str) -> Result<String> {
    let note = crate::commands::str_flag(fs, "note").trim().to_string();
    if note.is_empty() {
        return Err(hive_cli::errorf(
            2,
            "Missing --note",
            &format!("a {verdict} verdict carries the review's findings"),
            &format!("hive review {verdict} N --note \"...\""),
        )
        .into());
    }
    Ok(note)
}

/// The project: `--project`, else `HIVE_PROJECT` (a job clone has it),
/// else the checkout the command runs in.
fn project_of(c: &Context) -> Result<Row> {
    crate::env::current_project(store(c)?, c.project.clone())
}

/// What the store knows of the pull request, or a shell for a pull request
/// Hive did not open (a human's): then the kind is unknown and nothing
/// folds a follow-up into a task.
fn known_pr(s: &hive_store::Store, slug: &str, number: i64, view: &PrView) -> OpenPr {
    s.conn()
        .ok()
        .and_then(|c| review::pr_state(&c, slug, number))
        .map(|(pr, _)| pr)
        .unwrap_or_else(|| OpenPr {
            number,
            url: view.url.clone(),
            title: view.title.clone(),
            kind: String::new(),
            head: view.head.clone(),
            base: view.base.clone(),
            sha: view.head_sha.clone(),
            ..Default::default()
        })
}

fn fetch_view(s: &hive_store::Store, project: &Row, number: i64) -> Result<PrView> {
    read_view(s, project, number).map_err(|e| view_error(number, &e))
}

/// `gh pr view` of the pull request, its error as gh said it.
fn read_view(
    s: &hive_store::Store,
    project: &Row,
    number: i64,
) -> std::result::Result<PrView, String> {
    let slug = project.str("slug");
    let url = s
        .conn()
        .ok()
        .and_then(|c| review::pr_state(&c, &slug, number))
        .map(|(pr, _)| pr.url)
        .unwrap_or_default();
    let repo = review::repo_of(project, &url);
    review::pr_view(s, &slug, &repo, number)
}

fn view_error(number: i64, e: &str) -> anyhow::Error {
    hive_cli::errorf(
        1,
        &format!("Cannot read pull request #{number}"),
        e,
        "gh auth status lists the accounts this machine is logged in as",
    )
    .into()
}

/// A verdict needs an open pull request: one merged or closed on the forge
/// (the owner may have clicked Merge while the review ran) takes none.
fn need_open(view: &PrView) -> Result<()> {
    if view.state.is_empty() || view.state == "OPEN" {
        return Ok(());
    }
    Err(hive_cli::errorf(
        2,
        &format!(
            "Pull request #{} is {}",
            view.number,
            view.state.to_ascii_lowercase()
        ),
        "a verdict is for an open pull request",
        "finish the job with what you found: hive job finish $HIVE_JOB done --result '...'",
    )
    .into())
}

/// A pull request stacked on another is merged after it, never before:
/// merging it now would merge it into the branch below, not land it. The
/// record can lag the forge - a pull request rebuilt by hand and
/// retargeted onto the default branch after the one below closed unmerged
/// still reads as stacked until the delivery's next pass - so before it
/// refuses it reads the base from the forge: one that targets the default
/// branch there lands when merged, and goes on (TASK-143; `hive review
/// merge 299 --by owner` was refused for the closed #298 so). A forge that
/// cannot be read leaves the record standing.
fn need_bottom(s: &hive_store::Store, project: &Row, number: i64) -> Result<()> {
    let slug = project.str("slug");
    let def = crate::baseline::default_branch(project.clone());
    let Some(below) = s
        .conn()
        .ok()
        .and_then(|c| review::pr_state(&c, &slug, number))
        .and_then(|(pr, _)| review::stacked_on(&pr, &def))
    else {
        return Ok(());
    };
    if read_view(s, project, number).is_ok_and(|view| !def.is_empty() && view.base == def) {
        return Ok(());
    }
    Err(hive_cli::errorf(
        2,
        &format!("Pull request #{number} is stacked on {below}"),
        &format!("{below} must merge first; merging #{number} now would merge it into {below}'s branch, not land it"),
        &format!("hive review merge {}", below.trim_start_matches('#')),
    )
    .into())
}

/// A pull request already decided since its last push takes no second
/// verdict from its reviewer: the agent issues exactly one. That binds the
/// reviewer only - a hand-over (`review.owner`) asks the owner for theirs,
/// and the owner answers it with any of merge, changes or close:
///
/// - the owner's merge (`--by owner`) stands open after `review.owner`,
///   `review.changes`, `review.failed` and a reviewer's merge that waits
///   (`review.merge-wait`);
/// - the owner's changes after `review.owner` and `review.failed` (after a
///   `review.changes` its follow-up job is already at work, and a waiting
///   merge is the reviewer's go-ahead the owner answers with merge or
///   close).
///
/// The owner's close is GitHub's (the delivery's poll records it as
/// `land.pr-closed` whatever the review said). Only a merge or a close is
/// final.
fn need_undecided(s: &hive_store::Store, slug: &str, number: i64, by: Decider) -> Result<()> {
    let Some((_, action)) = s
        .conn()
        .ok()
        .and_then(|c| review::pr_state(&c, slug, number))
    else {
        return Ok(());
    };
    if by == Decider::Reviewer
        && let Some(job) = std::env::var("HIVE_JOB")
            .ok()
            .filter(|j| !j.trim().is_empty())
        && let Some(note) = s
            .conn()
            .ok()
            .and_then(|c| review::requeue_of(&c, slug, number, job.trim()))
    {
        return Err(hive_cli::errorf(
            2,
            &format!("Pull request #{number} already has a verdict ({})", review::AGAIN_ACTION),
            &format!("this review queued the review again ({note}); a fresh review job reads it, and the owner is not asked"),
            "finish the job: hive job finish $HIVE_JOB done --result '...'",
        )
        .into());
    }
    let open_to_owner: &[&str] = match by {
        Decider::Reviewer => &[],
        Decider::OwnerMerge => &[
            "review.owner",
            "review.changes",
            "review.failed",
            review::WAIT_ACTION,
        ],
        Decider::OwnerChanges => &["review.owner", "review.failed"],
    };
    if action == "land.pr" || open_to_owner.contains(&action.as_str()) {
        return Ok(());
    }
    Err(hive_cli::errorf(
        2,
        &format!("Pull request #{number} already has a verdict ({action})"),
        "a review gives exactly one verdict per push of the pull request",
        "finish the job: hive job finish $HIVE_JOB done --result '...'",
    )
    .into())
}

/// Who gives the verdict `need_undecided` checks: the reviewing agent, or
/// the owner answering a hand-over.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Decider {
    Reviewer,
    OwnerMerge,
    OwnerChanges,
}

/// The owner gives this verdict: `--by owner`, or a command run outside
/// any job (a job's run has `HIVE_JOB`; the owner's terminal and the hub
/// have none).
fn by_owner(fs: &FlagSet) -> bool {
    crate::commands::str_flag(fs, "by").trim() == "owner"
        || std::env::var("HIVE_JOB")
            .unwrap_or_default()
            .trim()
            .is_empty()
}

/// Refuses the owner's verdict from a shell Hive started: a console
/// session's shell carries no `HIVE_JOB`, so [`by_owner`] took its verdict
/// for the owner's, and any run could pass `--by owner`. A reviewing job's
/// own verdict, without the flag, is not the owner's and goes on.
fn need_owners_shell(fs: &FlagSet, verdict: &str, number: i64) -> Result<()> {
    if !by_owner(fs) {
        return Ok(());
    }
    let Some(marker) = hive_store::run_marker() else {
        return Ok(());
    };
    let fix = if marker == "HIVE_JOB" {
        format!(
            "give the review's own verdict without --by owner, or hand it over: hive review owner {number} --note \"<your findings>\""
        )
    } else if verdict == "merge" {
        format!(
            "ask the owner to merge #{number}: Merge in the console, on GitHub, or hive review merge {number} --by owner in their own terminal"
        )
    } else {
        format!(
            "ask the owner to run it in their own terminal: hive review {verdict} {number} --note \"...\" --by owner"
        )
    };
    Err(hive_cli::errorf(
        2,
        &format!("The owner's {verdict} verdict on #{number} is the owner's to give"),
        &format!(
            "this shell was started by Hive ({marker} is set), so the verdict would be an agent's recorded as the owner's"
        ),
        &fix,
    )
    .into())
}

pub(crate) fn cmd_review(c: &mut Context, fs: &FlagSet, args: &[String]) -> Result<()> {
    if args.is_empty() {
        return Err(usage(""));
    }
    let (sub, rest) = (args[0].as_str(), &args[1..]);
    match sub {
        "list" => list(c),
        "show" => show(c, number_arg(rest)?),
        "diff" => diff(c, number_arg(rest)?),
        "checkout" => checkout(c, number_arg(rest)?),
        "check" => check(c, number_arg(rest)?),
        "merge" => merge(c, fs, number_arg(rest)?),
        "changes" => changes(c, fs, number_arg(rest)?),
        "owner" => owner(c, fs, number_arg(rest)?),
        other => Err(usage(other)),
    }
}

fn list(c: &mut Context) -> Result<()> {
    let s = store(c)?;
    let conn = s.conn()?;
    let projects: Vec<Row> =
        if c.project.is_empty() && std::env::var("HIVE_PROJECT").unwrap_or_default().is_empty() {
            crate::board::project_rows(&conn, false)
        } else {
            vec![project_of(c)?]
        };
    let mut entries = Vec::new();
    for p in &projects {
        let slug = p.str("slug");
        let def = crate::baseline::default_branch(p.clone());
        for pr in review::open_prs(&conn, &slug) {
            let job = review::newest_review_job(&conn, &slug, pr.number).map(|(j, _)| j);
            let queued = crate::util::query_rows(
                &conn,
                "SELECT detail FROM events WHERE subject = ? AND action = 'review.queued' AND json_extract(detail, '$.number') = ? ORDER BY seq DESC LIMIT 1",
                &[&slug, &pr.number],
            )
            .unwrap_or_default()
            .into_iter()
            .next()
            .map(|r| serde_json::from_str::<serde_json::Value>(&r.str("detail")).unwrap_or_default());
            let reasons: Vec<String> = queued
                .as_ref()
                .and_then(|q| q["reasons"].as_array())
                .map(|a| {
                    a.iter()
                        .filter_map(|v| v.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default();
            let (state, job_id) = match &job {
                Some(j) if j.str("status") == "queued" => ("queued", j.str("id")),
                Some(j) if j.str("status") == "leased" => ("running", j.str("id")),
                Some(j) if j.str("status") == "waiting" => ("waiting", j.str("id")),
                Some(j) => ("failed", j.str("id")),
                None => ("waiting", String::new()),
            };
            entries.push(ListEntry {
                stacked_on: review::stacked_on(&pr, &def),
                pr,
                project: slug.clone(),
                state: state.to_string(),
                job: job_id,
                reasons,
            });
        }
    }
    if c.json {
        return hive_cli::write_json(&mut c.out, &entries);
    }
    if entries.is_empty() {
        writeln!(c.out, "No open Hive pull requests.")?;
        return Ok(());
    }
    for e in &entries {
        let who = match e.pr.kind.as_str() {
            "task" => format!("task {}", e.pr.task),
            "job" => format!("job {}", e.pr.job),
            other => other.to_string(),
        };
        let mut line = format!(
            "{} #{}  {}  [{}]  {}",
            e.project, e.pr.number, e.pr.title, who, e.state
        );
        if !e.job.is_empty() {
            line.push_str(&format!(" ({})", e.job));
        }
        if !e.reasons.is_empty() {
            line.push_str(&format!("  for the owner: {}", e.reasons.join("; ")));
        }
        if let Some(below) = &e.stacked_on {
            line.push_str(&format!("  stacked on {below}"));
        }
        writeln!(c.out, "{line}")?;
        writeln!(c.out, "    {}", e.pr.url)?;
    }
    Ok(())
}

fn show(c: &mut Context, number: i64) -> Result<()> {
    let project = project_of(c)?;
    let s = store(c)?;
    let slug = project.str("slug");
    let view = fetch_view(s, &project, number)?;
    let pr = known_pr(s, &slug, number, &view);
    let reasons = review::reasons_for(s, &view);
    let merged = merge_result_here(&project, &view);
    let care = match &merged {
        Some(mr) => review::care_for(s, &mr.applied_to(&view)),
        None => review::care_for(s, &view),
    };
    let asked = review_proof::asked_of(s, &slug, number)?;
    if c.json {
        let merge_files = merged.as_ref().map(|mr| {
            mr.files
                .iter()
                .map(|(p, a, d)| MergeFile {
                    path: p,
                    additions: *a,
                    deletions: *d,
                })
                .collect()
        });
        return hive_cli::write_json(
            &mut c.out,
            &ShowOut {
                project: &slug,
                view: &view,
                kind: &pr.kind,
                task: &pr.task,
                reasons: &reasons,
                care: &care,
                merge_files,
                already_on_base: merged
                    .as_ref()
                    .map(|mr| mr.already_on_base(&view))
                    .unwrap_or_default(),
                brief: &asked.brief,
                proof: &asked.items,
            },
        );
    }
    writeln!(c.out, "#{} {}", view.number, view.title)?;
    writeln!(c.out, "{}", view.url)?;
    writeln!(
        c.out,
        "{} -> {}  by {}  {}  +{} -{}",
        view.head,
        view.base,
        if view.author.is_empty() {
            "?"
        } else {
            &view.author
        },
        view.state.to_ascii_lowercase(),
        view.additions,
        view.deletions
    )?;
    let kind = match pr.kind.as_str() {
        "" => "not a Hive pull request".to_string(),
        "task" => format!("Hive task {}", pr.task),
        "job" => format!("Hive job {}", pr.job),
        other => format!("Hive {other}"),
    };
    writeln!(c.out, "Kind: {kind}")?;
    if reasons.is_empty() {
        writeln!(
            c.out,
            "May be merged by the reviewer when correct, safe, in scope and green."
        )?;
        for care in &care {
            writeln!(c.out, "Read with extra care: {care}")?;
        }
    } else {
        writeln!(c.out, "For the owner (do not merge):")?;
        for r in &reasons {
            writeln!(c.out, "  - {r}")?;
        }
    }
    writeln!(c.out)?;
    match &merged {
        Some(mr) => {
            for line in review::merge_result_note(&view, mr) {
                writeln!(c.out, "{line}")?;
            }
            writeln!(c.out)?;
            writeln!(c.out, "Files of the merge result ({}):", mr.files.len())?;
            for (p, a, d) in &mr.files {
                writeln!(c.out, "  {p}  +{a} -{d}")?;
            }
        }
        None => {
            writeln!(c.out, "Files ({}):", view.files.len())?;
            for (p, a, d) in &view.files {
                writeln!(c.out, "  {p}  +{a} -{d}")?;
            }
        }
    }
    if !view.body.trim().is_empty() {
        writeln!(c.out)?;
        writeln!(c.out, "{}", view.body.trim())?;
    }
    // What was asked comes last, so the proof is the last thing read
    // before the diff and survives an output cut in the middle.
    let asked_lines = review_proof::show_lines(&asked);
    if !asked_lines.is_empty() {
        writeln!(c.out)?;
        for line in asked_lines {
            writeln!(c.out, "{line}")?;
        }
    }
    Ok(())
}

/// What a verdict's `--met`, `--unmet` and `--later` say of the proof of
/// pull request `number`: what was asked, and its checks as named.
fn proof_named(
    s: &hive_store::Store,
    slug: &str,
    number: i64,
    fs: &FlagSet,
) -> Result<(review_proof::Asked, Vec<hive_tasks::proof::CheckedItem>)> {
    let asked = review_proof::asked_of(s, slug, number)?;
    let checked = review_proof::named(fs, &asked.items).map_err(|why| {
        hive_cli::errorf(
            2,
            &format!("The proof of pull request #{number} cannot be checked off that way"),
            &why,
            &format!("hive review show {number} lists the checks by number"),
        )
    })?;
    Ok((asked, checked))
}

/// The line a verdict prints on what it said of the proof; nothing when
/// the brief names none.
fn proof_said(c: &mut Context, checked: &[hive_tasks::proof::CheckedItem]) -> Result<()> {
    let said = review_proof::said(checked);
    if !said.is_empty() {
        writeln!(c.out, "Proof: {said}")?;
    }
    Ok(())
}

/// The merge result of the pull request in this clone when `hive review
/// checkout` put its head here and the forge's file list is not what the
/// merge changes (a head with two merge bases); None otherwise.
fn merge_result_here(project: &Row, view: &PrView) -> Option<review::MergeResult> {
    let dir = clone_dir().ok()?;
    review::merge_result(project, view, &dir).filter(|mr| mr.narrows(view))
}

fn diff(c: &mut Context, number: i64) -> Result<()> {
    let project = project_of(c)?;
    let s = store(c)?;
    let slug = project.str("slug");
    // After the checkout, the head's merge into its base is the change the
    // review reads; the forge's diff runs from another merge base when the
    // head has two, and lists what the base already gained (TASK-193).
    if let Ok(view) = read_view(s, &project, number)
        && let Some(mr) = merge_result_here(&project, &view)
    {
        for line in review::merge_result_note(&view, &mr) {
            writeln!(c.err, "{line}")?;
        }
        write!(c.out, "{}", mr.diff)?;
        if !mr.diff.is_empty() && !mr.diff.ends_with('\n') {
            writeln!(c.out)?;
        }
        return Ok(());
    }
    let url = s
        .conn()
        .ok()
        .and_then(|conn| review::pr_state(&conn, &slug, number))
        .map(|(pr, _)| pr.url)
        .unwrap_or_default();
    let text =
        review::pr_diff(s, &slug, &review::repo_of(&project, &url), number).map_err(|e| {
            hive_cli::errorf(
                1,
                &format!("Cannot read the diff of #{number}"),
                &e,
                "hive review show N",
            )
        })?;
    write!(c.out, "{text}")?;
    if !text.ends_with('\n') {
        writeln!(c.out)?;
    }
    Ok(())
}

fn checkout(c: &mut Context, number: i64) -> Result<()> {
    if c.store.is_none() {
        return checkout_seeded(c, number);
    }
    let project = project_of(c)?;
    let s = store(c)?;
    let view = fetch_view(s, &project, number)?;
    let dir = clone_dir()?;
    let sha = match review::checkout_into(s, &project, &view, &dir) {
        Ok(sha) => sha,
        Err(e) => return Err(checkout_failed(c, &project, &view, number, &e)),
    };
    writeln!(
        c.out,
        "{} at {} ({})",
        review::review_branch(number),
        &sha[..sha.len().min(12)],
        view.head
    )?;
    Ok(())
}

/// Where a clone made without a Hive store may already hold the head of
/// pull request `number`: the review branch itself, or the forge's
/// `refs/pull/N/head` fetched into it. First that names a commit wins.
fn seeded_refs(number: i64) -> [String; 3] {
    [
        format!("refs/heads/{}", review::review_branch(number)),
        format!("refs/pull/{number}/head"),
        format!("refs/remotes/origin/pr/{number}"),
    ]
}

/// `hive review checkout N` in a worker with no store (a hand, or a home
/// that has none): no pull request can be read and no upstream fetched, so
/// the head must already be in the clone. The seeded head goes onto
/// `review/pr-N` and is checked out; without one the command says what is
/// missing instead of "store is needed".
fn checkout_seeded(c: &mut Context, number: i64) -> Result<()> {
    let dir = clone_dir()?;
    let branch = review::review_branch(number);
    let wait = std::time::Duration::from_secs(10);
    let found = seeded_refs(number).into_iter().find_map(|r| {
        let at = crate::util::git_timeout(
            &dir,
            wait,
            &[
                "rev-parse",
                "--verify",
                "--quiet",
                &format!("{r}^{{commit}}"),
            ],
        );
        let sha = at.stdout.trim().to_string();
        (at.ok() && !sha.is_empty()).then_some((r, sha))
    });
    let Some((source, sha)) = found else {
        return Err(hive_cli::errorf(
            1,
            &format!("Cannot check out pull request #{number}"),
            &format!(
                "no Hive store is open here, so the pull request cannot be read, and the clone holds no seeded head ({})",
                seeded_refs(number).join(", ")
            ),
            "run it where the store is reachable (HIVE_HOME), or seed the head into the clone first",
        )
        .into());
    };
    if source != format!("refs/heads/{branch}") {
        let made = crate::util::git_timeout(&dir, wait, &["branch", "--force", &branch, &sha]);
        if !made.ok() {
            return Err(hive_cli::errorf(
                1,
                &format!("Cannot check out pull request #{number}"),
                &format!(
                    "git could not make {branch} at {source}: {}",
                    crate::run::squeeze(&made.stderr, 200)
                ),
                "run it inside the job's clone",
            )
            .into());
        }
    }
    let co = crate::util::git_timeout(
        &dir,
        std::time::Duration::from_secs(60),
        &["checkout", "--quiet", &branch],
    );
    if !co.ok() {
        return Err(hive_cli::errorf(
            1,
            &format!("Cannot check out pull request #{number}"),
            &format!(
                "checkout of {branch} failed: {}",
                crate::run::squeeze(&co.stderr, 200)
            ),
            "run it inside the job's clone",
        )
        .into());
    }
    writeln!(
        c.out,
        "{branch} at {} ({source}, seeded in the clone; no store to read the pull request from)",
        &sha[..sha.len().min(12)]
    )?;
    Ok(())
}

/// A checkout that failed. Inside the pull request's own review job, whose
/// pull request is still open for review, the failure is that job's
/// verdict: `review.again` queues a fresh review of the same head (the
/// attempt does not count towards the owner's hand-over), and the agent
/// finishes its job. Anywhere else it is a plain error.
fn checkout_failed(
    c: &Context,
    project: &Row,
    view: &PrView,
    number: i64,
    e: &str,
) -> anyhow::Error {
    let slug = project.str("slug");
    let what = format!("Cannot check out pull request #{number}");
    let requeued = store(c).is_ok_and(|s| {
        review::requeue_after_checkout(
            s,
            &slug,
            view,
            e,
            &crate::commands::actor_of(c),
            &crate::commands::now_of(c),
        )
    });
    if requeued {
        return hive_cli::errorf(
            1,
            &what,
            e,
            &format!(
                "this review's verdict is recorded ({}): the pull request is queued for a fresh review, not handed to the owner - finish the job: hive job finish $HIVE_JOB done --result 'SUMMARY: reviewed #{number}: could not check out, queued again'",
                review::AGAIN_ACTION
            ),
        )
        .into();
    }
    hive_cli::errorf(1, &what, e, "run it inside the job's clone").into()
}

fn merge(c: &mut Context, fs: &FlagSet, number: i64) -> Result<()> {
    let project = project_of(c)?;
    let s = store(c)?;
    let slug = project.str("slug");
    let by = crate::commands::str_flag(fs, "by").trim().to_string();
    if !by.is_empty() && by != "owner" {
        return Err(hive_cli::errorf(
            2,
            &format!("Unknown --by {by:?}"),
            "only the owner merges past the complexity rule",
            "hive review merge N --by owner",
        )
        .into());
    }
    need_owners_shell(fs, "merge", number)?;
    need_undecided(
        s,
        &slug,
        number,
        if by == "owner" {
            Decider::OwnerMerge
        } else {
            Decider::Reviewer
        },
    )?;
    need_bottom(s, &project, number)?;
    let actor = crate::commands::actor_of(c);
    let now = crate::commands::now_of(c);
    // A reviewer's verdict whose read of the pull request failed for a
    // passing reason (a 5xx, a rate limit, a dropped connection) stands
    // like one whose merge did: it waits, and the daemon reads the pull
    // request again - the owner's rule and the forge's gate included -
    // before it merges. A failure that does not pass (401, 403, 404) is
    // an error as before.
    // The proof the brief asks for: the reviewer's merge says of every
    // check that it is met or can only be seen after the merge
    // (`review.proof`); the owner's merge is the owner's call. Read from
    // the store alone, so a verdict that waits on an unread pull request
    // is held to it as well.
    let (asked, checked) = proof_named(s, &slug, number, fs)?;
    let proof_refusal = || -> Option<anyhow::Error> {
        if by == "owner" {
            return None;
        }
        review_proof::merge_refusal(s, number, &checked)
            .map(|(what, why, fix)| hive_cli::errorf(2, &what, &why, &fix).into())
    };
    let view = match read_view(s, &project, number) {
        Ok(v) => v,
        Err(e) if by != "owner" && review::passing_forge_error(&e) => {
            if let Some(refused) = proof_refusal() {
                return Err(refused);
            }
            let words = review::wait_unread(s, &project, number, &e, &actor, &actor, &now);
            review_proof::record(
                s,
                &now,
                &actor,
                &slug,
                &asked,
                hive_tasks::proof::VERDICT_MERGE,
                &checked,
            );
            writeln!(
                c.out,
                "Merge of #{number} waits: {words}. The verdict stands; the daemon reads the pull request again and merges it without another review - finish the job."
            )?;
            return proof_said(c, &checked);
        }
        Err(e) => return Err(view_error(number, &e)),
    };
    need_open(&view)?;
    if by != "owner" {
        let reasons = review::reasons_for(s, &view);
        if !reasons.is_empty() {
            return Err(hive_cli::errorf(
                2,
                &format!("Pull request #{number} is for the owner to merge"),
                &reasons.join("; "),
                &format!(
                    "hive review owner {number} --note \"<your findings>\" hands it over; the owner merges with --by owner"
                ),
            )
            .into());
        }
    }
    if let Some(refused) = proof_refusal() {
        return Err(refused);
    }
    // The reviewer's merge needs a green check of the head the forge would
    // merge, run through the runner (`hive review check N`) for this
    // review; the owner's `--by owner` is the owner's call and skips it.
    if by != "owner"
        && let Some(said) = refuse_without_green(s, &project, &view, &actor, &now)?
    {
        // The flaky check handed it to the owner: that is the verdict.
        review_proof::record(
            s,
            &now,
            &actor,
            &slug,
            &asked,
            hive_tasks::proof::VERDICT_OWNER,
            &checked,
        );
        writeln!(c.out, "{said}")?;
        return Ok(());
    }
    // What the owner's merge says of the proof is recorded only when the
    // owner named a check; a reviewer's is always.
    let record_proof = |s: &hive_store::Store, who: &str| {
        if by != "owner" || review_proof::any_named(&checked) {
            review_proof::record(
                s,
                &now,
                who,
                &slug,
                &asked,
                hive_tasks::proof::VERDICT_MERGE,
                &checked,
            );
        }
    };
    let by = if by == "owner" {
        "owner".to_string()
    } else {
        actor.clone()
    };
    let failed = |e: String| {
        hive_cli::errorf(
            1,
            &format!("Merge of #{number} failed"),
            &e,
            "the failure is recorded (review.failed); the owner can merge on GitHub",
        )
    };
    // The owner's merge is refused or failed outright, as the hub's button
    // shows it; a reviewer's verdict waits for running checks or a forge
    // that answered 5xx, and the daemon merges it later.
    // A head that moved since it was reviewed is reviewed again first and
    // merged for the owner afterwards (TASK-212).
    let url = if by == "owner" {
        match review::merge_for_owner(s, &project, number, &view, &actor, &now).map_err(failed)? {
            review::OwnerMerge::Merged(url) => url,
            review::OwnerMerge::Reviewing(words) => {
                writeln!(
                    c.out,
                    "#{number} is reviewed again before it merges: {words}."
                )?;
                return Ok(());
            }
        }
    } else {
        match review::merge_or_wait(s, &project, number, Some(&view), &by, &actor, &now)
            .map_err(failed)?
        {
            review::Verdict::Merged(url) => url,
            review::Verdict::Waits(words) => {
                record_proof(s, &actor);
                writeln!(
                    c.out,
                    "Merge of #{number} waits: {words}. The verdict stands; the daemon merges it without another review - finish the job."
                )?;
                return proof_said(c, &checked);
            }
        }
    };
    record_proof(s, &actor);
    writeln!(
        c.out,
        "Merged #{number}{} as {by}",
        if url.is_empty() {
            String::new()
        } else {
            format!(" ({url})")
        }
    )?;
    proof_said(c, &checked)
}

/// Refuses a reviewer's merge without a green check of `view`'s head
/// recorded for this review; `None` when the merge may go on. A check that
/// was red on that head and green again is flaky: the pull request is
/// handed to the owner with the tests' names instead, and the words to
/// print come back (the verdict is given), so a flaky test never teaches
/// the reviewer that red is fine.
fn refuse_without_green(
    s: &hive_store::Store,
    project: &Row,
    view: &PrView,
    actor: &str,
    now: &str,
) -> Result<Option<String>> {
    let number = view.number;
    let slug = project.str("slug");
    let conn = s.conn()?;
    let why = match review_check::merge_gate(&conn, &slug, number, &view.head_sha) {
        Ok(_) => return Ok(None),
        Err(why) => why,
    };
    drop(conn);
    let checks = s
        .conn()
        .map(|conn| review_check::recorded(&conn, &slug, number))
        .unwrap_or_default();
    let newest_green_here = checks
        .last()
        .is_some_and(|n| n.green && n.head_sha == view.head_sha);
    let red_here = checks
        .iter()
        .rev()
        .find(|r| r.head_sha == view.head_sha && r.red());
    if let (true, Some(red)) = (newest_green_here, red_here) {
        let pr = known_pr(s, &slug, number, view);
        let tests = if red.failures.is_empty() {
            "the check".to_string()
        } else {
            red.failures.join(", ")
        };
        let reasons = vec![format!(
            "the check of {} was red and then green on the same head: {tests} failed once and passed again (flaky); the reviewer does not merge a red check, even a flaky one",
            &view.head_sha[..view.head_sha.len().min(12)]
        )];
        let note = format!("{}\n\nRed run: {}", why, red.line(number));
        let post = review::escalate(s, project, &pr, &reasons, &note, actor, now).map_err(|e| {
            hive_cli::errorf(
                1,
                &format!("Could not hand #{number} to the owner"),
                &e,
                "the failure is recorded (review.failed)",
            )
        })?;
        return Ok(Some(format!(
            "Not merged: {why}. #{number} handed to the owner with the flaky tests ({tests}){} - finish the job.",
            if post.is_empty() {
                String::new()
            } else {
                format!(", question {post}")
            }
        )));
    }
    Err(hive_cli::errorf(
        2,
        &format!("Pull request #{number} has no green check of its head"),
        &why,
        &format!(
            "hive review check {number} runs the project's check here and records it; a red one is a `hive review changes {number}` or `hive review owner {number}` verdict, never a merge"
        ),
    )
    .into())
}

#[cfg(test)]
thread_local! {
    /// The clone `hive review check` runs in, for a test: the process's
    /// working directory is shared by every test thread.
    static TEST_CLONE: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) };
}

/// The job's clone: the working directory the command was run in.
fn clone_dir() -> Result<String> {
    #[cfg(test)]
    {
        let dir = TEST_CLONE.with(|d| d.borrow().clone());
        if !dir.is_empty() {
            return Ok(dir);
        }
    }
    Ok(std::env::current_dir()?.display().to_string())
}

/// `hive review check N`: runs the project's check in this clone, on the
/// pull request's head, and records it (`review.check`). A check that
/// failed in at most two tests re-runs them alone once first: it is red
/// only when one fails again, and green - with the tests named as flaky -
/// when every one passes.
fn check(c: &mut Context, number: i64) -> Result<()> {
    let project = project_of(c)?;
    let s = &store(c)?.clone();
    let view = fetch_view(s, &project, number)?;
    need_open(&view)?;
    let dir = clone_dir()?;
    let actor = crate::commands::actor_of(c);
    let now = crate::commands::now_of(c);
    let rec = review_check::run(s, &project, &view, &dir, &actor, &now).map_err(|e| {
        hive_cli::errorf(
            2,
            &format!("Cannot check #{number}"),
            &e,
            &format!(
                "hive review checkout {number} in the job's clone, then hive review check {number}"
            ),
        )
    })?;
    writeln!(c.out, "{}", rec.line(number).replacen("check", "Check", 1))?;
    if rec.green {
        writeln!(
            c.out,
            "Recorded for this review: `hive review merge {number}` may merge this head."
        )?;
        if !rec.flaky.is_empty() {
            writeln!(
                c.out,
                "Flaky: {} failed in the full run and passed re-run alone, so this check counts as green; the tests are named in its record (review.check `flaky`) to be made deterministic.",
                rec.flaky.join(", ")
            )?;
        }
        return Ok(());
    }
    if !rec.did_not_run.is_empty() {
        return Err(check_did_not_run(c, &project, &view, number, &rec));
    }
    writeln!(
        c.out,
        "Red: never merged. Give `hive review changes {number} --note \"<the failures and the fix>\"` or `hive review owner {number} --note \"...\"`."
    )?;
    Ok(())
}

/// A check that did not run (a disk under `daemon.min_free_mb`, a verify
/// lock that stayed held) says nothing about the pull request. Inside the
/// pull request's own review job, whose pull request is still open for
/// review, it is that job's verdict, as a failed checkout is: `review.again`
/// (`did_not_run`) queues a fresh review of the same head - leased once the
/// disk is back above the floor - the attempt does not count towards the
/// owner's hand-over, and the agent finishes its job. Anywhere else the
/// check is to be run again once it can run.
fn check_did_not_run(
    c: &Context,
    project: &Row,
    view: &PrView,
    number: i64,
    rec: &review_check::Recorded,
) -> anyhow::Error {
    let slug = project.str("slug");
    let what = format!("The check of #{number} did not run");
    let requeued = store(c).is_ok_and(|s| {
        review::requeue_after_unrun_check(
            s,
            &slug,
            view,
            &rec.head_sha,
            &rec.did_not_run,
            &crate::commands::actor_of(c),
            &crate::commands::now_of(c),
        )
    });
    if requeued {
        return hive_cli::errorf(
            1,
            &what,
            &rec.did_not_run,
            &format!(
                "this review's verdict is recorded ({}): the pull request is queued for a fresh review once the check can run, not handed to the owner - finish the job: hive job finish $HIVE_JOB done --result 'SUMMARY: reviewed #{number}: the check did not run, queued again'",
                review::AGAIN_ACTION
            ),
        )
        .into();
    }
    hive_cli::errorf(
        1,
        &what,
        &rec.did_not_run,
        &format!("it says nothing about the pull request: free disk space or wait for the verify lock, then run hive review check {number} again"),
    )
    .into()
}

/// `hive review owner N` with no reason of the pull request's own (none of
/// [`review::reasons_for`]) while the newest check recorded for this review
/// of its head did not run: a check that could not run is no decision for
/// the owner. Inside the pull request's review job the review is queued
/// again (`review.again`, `did_not_run`) and the hand-over refused; outside
/// it the refusal says to run the check again. None when the hand-over may go.
fn owner_refusal_for_unrun_check(
    c: &Context,
    s: &hive_store::Store,
    project: &Row,
    view: &PrView,
    reasons: &[String],
) -> Option<anyhow::Error> {
    if !reasons.is_empty() {
        return None;
    }
    let slug = project.str("slug");
    let number = view.number;
    let newest = review_check::recorded(&*s.conn().ok()?, &slug, number).pop()?;
    if newest.did_not_run.is_empty()
        || (!view.head_sha.is_empty() && newest.head_sha != view.head_sha)
    {
        return None;
    }
    let what = format!("Not handing #{number} to the owner");
    let requeued = review::requeue_after_unrun_check(
        s,
        &slug,
        view,
        &newest.head_sha,
        &newest.did_not_run,
        &crate::commands::actor_of(c),
        &crate::commands::now_of(c),
    );
    let why = format!(
        "the newest check of its head did not run ({}): that says nothing about the pull request and is no decision for the owner",
        newest.did_not_run
    );
    if requeued {
        return Some(
            hive_cli::errorf(
                2,
                &what,
                &why,
                &format!(
                    "the pull request is queued again for a fresh review ({}) once the check can run - finish the job: hive job finish $HIVE_JOB done --result 'SUMMARY: reviewed #{number}: the check did not run, queued again'",
                    review::AGAIN_ACTION
                ),
            )
            .into(),
        );
    }
    Some(
        hive_cli::errorf(
            2,
            &what,
            &why,
            &format!("free disk space or wait for the verify lock, run hive review check {number} again, then give the verdict"),
        )
        .into(),
    )
}

fn changes(c: &mut Context, fs: &FlagSet, number: i64) -> Result<()> {
    let note = need_note(fs, "changes")?;
    let project = project_of(c)?;
    let s = store(c)?;
    let slug = project.str("slug");
    let by = crate::commands::str_flag(fs, "by").trim().to_string();
    if !by.is_empty() && by != "owner" {
        return Err(hive_cli::errorf(
            2,
            &format!("Unknown --by {by:?}"),
            "only the owner answers a hand-over with changes",
            "hive review changes N --note \"...\" --by owner",
        )
        .into());
    }
    need_owners_shell(fs, "changes", number)?;
    let owner = by_owner(fs);
    // The owner may arrive before review maintenance sees recovery's hold.
    // Keep the normal verdict gate: only a real handoff opens it.
    if owner
        && let Some((pr, action)) = s
            .conn()
            .ok()
            .and_then(|q| review::pr_state(&q, &slug, number))
        && action == "review.changes"
    {
        review::reconcile_failed_fix(s, &project, &pr, &crate::commands::now_of(c));
    }
    need_undecided(
        s,
        &slug,
        number,
        if owner {
            Decider::OwnerChanges
        } else {
            Decider::Reviewer
        },
    )?;
    let view = fetch_view(s, &project, number)?;
    need_open(&view)?;
    let pr = known_pr(s, &slug, number, &view);
    let actor = crate::commands::actor_of(c);
    let now = crate::commands::now_of(c);
    if owner && !review::repair_handoff_current(s, &slug, &pr, &view)? {
        return Err(hive_cli::errorf(
            2,
            &format!("Pull request #{number} has moved on since the repair failed"),
            "the head changed or a replacement now carries the repair",
            &format!("hive review show {number} --project {slug}"),
        )
        .into());
    }
    // The checks that are not met go into the note: it is the follow-up
    // job's brief.
    let (asked, checked) = proof_named(s, &slug, number, fs)?;
    let note = review_proof::note_with_unmet(&note, &checked);
    let job =
        review::request_changes(s, &project, &pr, &view, &note, &actor, &now).map_err(|e| {
            hive_cli::errorf(
                1,
                &format!("Could not ask for changes on #{number}"),
                &e,
                "the failure is recorded (review.failed)",
            )
        })?;
    if !owner || review_proof::any_named(&checked) {
        review_proof::record(
            s,
            &now,
            &actor,
            &slug,
            &asked,
            hive_tasks::proof::VERDICT_CHANGES,
            &checked,
        );
    }
    writeln!(
        c.out,
        "Changes requested on #{number}; {} ({}, {}) makes them",
        job.str("id"),
        job.str("kind"),
        job.str("source")
    )?;
    proof_said(c, &checked)
}

fn owner(c: &mut Context, fs: &FlagSet, number: i64) -> Result<()> {
    let note = need_note(fs, "owner")?;
    let project = project_of(c)?;
    let s = store(c)?;
    let slug = project.str("slug");
    need_undecided(s, &slug, number, Decider::Reviewer)?;
    let view = fetch_view(s, &project, number)?;
    need_open(&view)?;
    let pr = known_pr(s, &slug, number, &view);
    let reasons = review::reasons_for(s, &view);
    if let Some(e) = owner_refusal_for_unrun_check(c, s, &project, &view, &reasons) {
        return Err(e);
    }
    let actor = crate::commands::actor_of(c);
    let now = crate::commands::now_of(c);
    // The owner reads which checks of the proof the reviewer found not met.
    let (asked, checked) = proof_named(s, &slug, number, fs)?;
    let note = review_proof::note_with_unmet(&note, &checked);
    let post = review::escalate(s, &project, &pr, &reasons, &note, &actor, &now).map_err(|e| {
        hive_cli::errorf(
            1,
            &format!("Could not hand #{number} to the owner"),
            &e,
            "the failure is recorded (review.failed)",
        )
    })?;
    review_proof::record(
        s,
        &now,
        &actor,
        &slug,
        &asked,
        hive_tasks::proof::VERDICT_OWNER,
        &checked,
    );
    writeln!(
        c.out,
        "#{number} handed to the owner{}",
        if post.is_empty() {
            String::new()
        } else {
            format!(" (question {post})")
        }
    )?;
    proof_said(c, &checked)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_helpers::*;
    use crate::test_helpers_daemon::*;
    use crate::test_helpers_provider::invoke;
    use serde_json::{Value, json};

    /// The crate's test store with every run marker cleared, so these tests
    /// are the owner's terminal from an agent's shell too: the shared one
    /// clears `HIVE_JOB` alone.
    fn new_store() -> TestStore {
        hive_testutil::neutralize_runner_environment();
        crate::test_helpers::new_store()
    }

    fn fake_gh() -> (
        tempfile::TempDir,
        hive_testutil::SetenvGuard,
        String,
        std::path::PathBuf,
    ) {
        let bin = tempfile::tempdir().unwrap();
        let log = bin.path().join("gh.log").display().to_string();
        let view = bin.path().join("view");
        std::fs::write(
            &view,
            view_json(7, "hive/task/TASK-001", &[("src/a.rs", 5, 2)], "OPEN"),
        )
        .unwrap();
        let fail = bin.path().join("fail");
        std::fs::write(&fail, "").unwrap();
        std::fs::write(
            bin.path().join("failmsg"),
            "HTTP 422: Can not request changes on your own pull request",
        )
        .unwrap();
        let body = format!(
            "#!/bin/sh\necho \"$@\" >> '{log}'\nif grep -q \"^$2$\" '{fail}'; then echo \"$(cat '{failmsg}')\" >&2; exit 1; fi\ncase \"$1 $2\" in\n\"pr view\") cat '{view}' ;;\n\"pr diff\") echo 'diff --git a/src/a.rs b/src/a.rs' ;;\n\"pr merge\") echo merged ;;\n\"pr review\") echo reviewed ;;\n\"pr comment\") echo commented ;;\n\"auth status\") exit 1 ;;\n*) echo \"unexpected gh $*\" >&2; exit 2 ;;\nesac\n",
            view = view.display(),
            fail = fail.display(),
            failmsg = bin.path().join("failmsg").display(),
        );
        let path = bin.path().join("gh");
        std::fs::write(&path, body).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let guard = hive_testutil::setenv(
            "PATH",
            format!(
                "{}:{}",
                bin.path().display(),
                std::env::var("PATH").unwrap_or_default()
            ),
        );
        (bin, guard, log, view)
    }

    fn view_json(number: i64, head: &str, files: &[(&str, i64, i64)], state: &str) -> String {
        json!({
            "number": number, "title": format!("PR {number} title"), "body": "what it does",
            "url": format!("https://github.com/o/r/pull/{number}"), "state": state,
            "headRefName": head, "headRefOid": "abc123", "baseRefName": "main",
            "author": {"login": "hive-bot"},
            "additions": files.iter().map(|f| f.1).sum::<i64>(), "deletions": files.iter().map(|f| f.2).sum::<i64>(),
            "files": files.iter().map(|(p, a, d)| json!({"path": p, "additions": a, "deletions": d})).collect::<Vec<_>>(),
        })
        .to_string()
    }

    fn calls(log: &str) -> Vec<String> {
        std::fs::read_to_string(log)
            .unwrap_or_default()
            .lines()
            .filter(|l| l.starts_with("pr "))
            .map(|l| l.split_whitespace().take(3).collect::<Vec<_>>().join(" "))
            .collect()
    }

    fn land_pr(s: &hive_store::Store, number: i64, kind: &str, task: &str, job: &str) {
        let head = if kind == "task" {
            format!("hive/task/{task}")
        } else {
            format!("hive/worker/{job}")
        };
        let mut d = json!({
            "project": "proj", "kind": kind, "number": number, "url": format!("https://github.com/o/r/pull/{number}"),
            "head": head, "base": "main", "to": "abc123", "opened": true, "title": format!("PR {number} title"),
        });
        if !task.is_empty() {
            d["task"] = json!(task);
        }
        if !job.is_empty() {
            d["job"] = json!(job);
        }
        crate::util::event_at(&s.conn().unwrap(), TEST_NOW, "daemon", "land.pr", "proj", d);
    }

    /// Records a `review.check` of pull request `number` at `head`, as
    /// `hive review check` would after its run.
    fn record_check(
        s: &hive_store::Store,
        number: i64,
        head: &str,
        green: bool,
        failures: &[&str],
    ) {
        crate::util::event_at(
            &s.conn().unwrap(),
            TEST_NOW,
            "worker",
            review_check::ACTION,
            "proj",
            json!({"project": "proj", "number": number, "head_sha": head, "exit": if green { 0 } else { 1 },
                "green": green, "log": format!("/logs/review/proj-pr{number}-{head}.log"), "cmd": "make check",
                "failures": failures, "flaky": []}),
        );
    }

    /// A clone of the project's checkout for `hive review check` to run in,
    /// and the commit it is at.
    fn review_clone(repo: &str) -> (tempfile::TempDir, String, ClonePin) {
        let dir = tempfile::tempdir().unwrap();
        let clone = dir.path().join("clone").display().to_string();
        run(".", &["git", "clone", "-q", repo, &clone]);
        let sha = run(&clone, &["git", "rev-parse", "HEAD"])
            .trim()
            .to_string();
        TEST_CLONE.with(|d| *d.borrow_mut() = clone);
        (dir, sha, ClonePin)
    }

    struct ClonePin;
    impl Drop for ClonePin {
        fn drop(&mut self) {
            TEST_CLONE.with(|d| d.borrow_mut().clear());
        }
    }

    fn set_check(s: &hive_store::Store, cmd: &str) {
        exec1(
            s,
            "UPDATE projects SET verify_cmd = ? WHERE slug = 'proj'",
            &[&cmd],
        );
        set_setting(s, "daemon.min_free_mb", "0");
    }

    fn events(s: &hive_store::Store, action: &str) -> Vec<Value> {
        crate::util::must_rows(
            &*s.conn().unwrap(),
            "SELECT detail FROM events WHERE action = ? ORDER BY seq",
            &[&action],
        )
        .iter()
        .map(|r| serde_json::from_str(&r.str("detail")).unwrap())
        .collect()
    }

    fn job_by_source(s: &hive_store::Store, source: &str) -> Vec<Row> {
        crate::util::must_rows(
            &*s.conn().unwrap(),
            "SELECT * FROM jobs WHERE source = ? ORDER BY created_at, id",
            &[&source],
        )
    }

    #[test]
    fn merge_refuses_a_pull_request_with_reasons_unless_the_owner_asks() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        let (_bin, _path, log, view) = fake_gh();
        let s = new_store();
        let (_proj, _repo, _bare) = push_fixture(&s);
        land_pr(&s, 7, "job", "", "JOB-a");
        std::fs::write(
            &view,
            view_json(7, "feature/by-hand", &[("src/a.rs", 5, 2)], "OPEN"),
        )
        .unwrap();

        let (out, err, code) = invoke(&s, "review", "proj", &["merge", "7"]);
        assert_eq!(code, 2, "{out} {err}");
        assert!(err.contains("opened by a human/other tool"), "{err}");
        assert!(err.contains("hive review owner 7"), "{err}");
        assert_eq!(calls(&log), ["pr view 7"], "no merge was attempted");
        assert!(events(&s, "review.merged").is_empty());

        let (out, err, code) = invoke(&s, "review", "proj", &["merge", "7", "--by", "owner"]);
        assert_eq!(code, 0, "{out} {err}");
        assert!(out.contains("Merged #7"), "{out}");
        assert_eq!(calls(&log), ["pr view 7", "pr view 7", "pr merge 7"]);
        let merged = events(&s, "review.merged");
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0]["by"], "owner");
        assert_eq!(merged[0]["url"], "https://github.com/o/r/pull/7");

        // Decided: a second verdict is refused before GitHub is asked to merge.
        let (_, err, code) = invoke(&s, "review", "proj", &["merge", "7", "--by", "owner"]);
        assert_eq!(code, 2, "{err}");
        assert!(
            err.contains("already has a verdict (review.merged)"),
            "{err}"
        );
        assert_eq!(
            calls(&log)
                .iter()
                .filter(|c| c.starts_with("pr merge"))
                .count(),
            1
        );
    }

    #[test]
    fn the_owner_merges_a_pull_request_handed_to_them() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        let (_bin, _path, log, view) = fake_gh();
        let s = new_store();
        let (_proj, _repo, _bare) = push_fixture(&s);
        land_pr(&s, 7, "job", "", "JOB-a");
        std::fs::write(
            &view,
            view_json(7, "feature/by-hand", &[("src/a.rs", 5, 2)], "OPEN"),
        )
        .unwrap();
        let (out, err, code) = invoke(
            &s,
            "review",
            "proj",
            &["owner", "7", "--note", "fine from my side"],
        );
        assert_eq!(code, 0, "{out} {err}");
        assert_eq!(events(&s, "review.owner").len(), 1);

        // The hand-off is the verdict the agent owed; the owner's merge is
        // the answer to it, not a second verdict.
        let (out, err, code) = invoke(&s, "review", "proj", &["merge", "7", "--by", "owner"]);
        assert_eq!(code, 0, "{out} {err}");
        assert!(out.contains("Merged #7"), "{out}");
        assert!(
            calls(&log).iter().any(|c| c == "pr merge 7"),
            "{:?}",
            calls(&log)
        );
        let merged = events(&s, "review.merged");
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0]["by"], "owner");

        // The agent itself still issues exactly one verdict.
        let (_, err, code) = invoke(&s, "review", "proj", &["merge", "7"]);
        assert_eq!(code, 2, "{err}");
        assert!(err.contains("already has a verdict"), "{err}");
    }

    /// TASK-212: `hive review merge 359 --by owner` failed with "the pull
    /// request moved since it was reviewed", so the owner's yes could not
    /// get through. The owner's merge of a moved pull request now opens the
    /// new head for review and keeps the yes: the daemon does not merge
    /// before that review, and merges for the owner once it hands the pull
    /// request over.
    #[test]
    fn the_owners_merge_of_a_moved_pull_request_is_reviewed_again_then_merged() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        let (_bin, _path, log, view) = fake_gh();
        let s = new_store();
        let (proj, _repo, _bare) = push_fixture(&s);
        land_pr(&s, 7, "task", "TASK-001", "JOB-a");
        // Reviewed at abc123, then a new commit reached it.
        crate::util::event_at(
            &s.conn().unwrap(),
            TEST_NOW,
            "daemon",
            "review.queued",
            "proj",
            json!({"project": "proj", "number": 7, "job": "JOB-r1", "kind": "task", "reasons": [], "sha": "abc123"}),
        );
        let mut moved: Value = serde_json::from_str(&view_json(
            7,
            "hive/task/TASK-001",
            &[("src/a.rs", 5, 2)],
            "OPEN",
        ))
        .unwrap();
        moved["headRefOid"] = json!("def456def456def456");
        std::fs::write(&view, moved.to_string()).unwrap();

        let (out, err, code) = invoke(&s, "review", "proj", &["merge", "7", "--by", "owner"]);
        assert_eq!(code, 0, "the owner's merge goes through: {out} {err}");
        assert!(out.contains("reviewed again before it merges"), "{out}");
        assert!(
            !calls(&log).iter().any(|c| c.starts_with("pr merge")),
            "nothing merged before the review of the new head: {:?}",
            calls(&log)
        );
        assert!(events(&s, "review.failed").is_empty());
        let again = events(&s, "review.again");
        assert_eq!(again.len(), 1);
        assert_eq!(again[0]["head_sha"], "def456def456def456");
        let asks = events(&s, "review.ask");
        assert_eq!(asks.len(), 1);
        assert_eq!(asks[0]["sha"], "def456def456def456");
        assert_eq!(asks[0]["after_review"], true);
        assert_eq!(asks[0]["task"], "TASK-001");

        // The daemon's pass queues the review of the new head and keeps the
        // owner's yes until that review is done.
        let lines = review::tend_reviews(&s, std::slice::from_ref(&proj), TEST_NOW);
        assert!(
            lines.iter().any(|l| l.contains("#7 queued for review")),
            "{lines:?}"
        );
        assert_eq!(
            events(&s, "review.queued").last().unwrap()["sha"],
            "def456def456def456"
        );
        assert!(events(&s, "review.merged").is_empty(), "{lines:?}");

        // The review hands it over (the owner's rule, or a reviewer that
        // failed twice): the owner's yes merges it, at the reviewed head.
        let (out, err, code) = invoke(
            &s,
            "review",
            "proj",
            &["owner", "7", "--note", "for the owner"],
        );
        assert_eq!(code, 0, "{out} {err}");
        let lines = review::tend_reviews(&s, std::slice::from_ref(&proj), TEST_NOW);
        assert!(
            lines.iter().any(|l| l.contains("#7 merged for the owner")),
            "{lines:?}"
        );
        let merged = events(&s, "review.merged");
        assert_eq!(merged.len(), 1, "{lines:?}");
        assert_eq!(merged[0]["by"], "owner");
        assert_eq!(
            calls(&log)
                .iter()
                .filter(|c| c.starts_with("pr merge"))
                .count(),
            1
        );
    }

    /// The owner's yes kept for the review of a moved head ends at that
    /// review's changes verdict: the fix is a new head, and a hand-over
    /// after it does not merge on the old yes.
    #[test]
    fn the_owners_merge_kept_for_a_review_ends_at_its_changes_verdict() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        let (_bin, _path, log, view) = fake_gh();
        let s = new_store();
        let (proj, _repo, _bare) = push_fixture(&s);
        land_pr(&s, 7, "task", "TASK-001", "JOB-a");
        crate::util::event_at(
            &s.conn().unwrap(),
            TEST_NOW,
            "daemon",
            "review.queued",
            "proj",
            json!({"project": "proj", "number": 7, "job": "JOB-r1", "kind": "task", "reasons": [], "sha": "abc123"}),
        );
        let mut moved: Value = serde_json::from_str(&view_json(
            7,
            "hive/task/TASK-001",
            &[("src/a.rs", 5, 2)],
            "OPEN",
        ))
        .unwrap();
        moved["headRefOid"] = json!("def456def456def456");
        std::fs::write(&view, moved.to_string()).unwrap();
        let (out, err, code) = invoke(&s, "review", "proj", &["merge", "7", "--by", "owner"]);
        assert_eq!(code, 0, "{out} {err}");
        assert_eq!(events(&s, "review.ask").len(), 1);

        for action in ["review.changes", "review.owner"] {
            crate::util::event_at(
                &s.conn().unwrap(),
                TEST_NOW,
                "reviewer",
                action,
                "proj",
                json!({"project": "proj", "number": 7, "note": "fix the test"}),
            );
        }
        let lines = review::tend_reviews(&s, std::slice::from_ref(&proj), TEST_NOW);
        assert!(
            !lines.iter().any(|l| l.contains("merged for the owner")),
            "{lines:?}"
        );
        assert!(events(&s, "review.merged").is_empty());
        assert!(!calls(&log).iter().any(|c| c.starts_with("pr merge")));
    }

    #[test]
    fn held_review_fix_hands_back_once_for_corrected_changes() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        let (_bin, _path, _log, view) = fake_gh();
        let s = new_store();
        let (project, _repo, _bare) = push_fixture(&s);
        land_pr(&s, 7, "job", "", "JOB-a");
        let head = view_json(7, "hive/worker/JOB-a", &[("src/a.rs", 5, 2)], "OPEN");
        std::fs::write(&view, &head).unwrap();
        let changes = |note| invoke(&s, "review", "proj", &["changes", "7", "--note", note]);
        assert_eq!(changes("incomplete request").2, 0);
        let id = job_by_source(&s, "pr-fix:proj:7")[0].str("id");
        let why = "blocked: the only fix rewrites package-lock.json, which rule 3 forbids as Tier 2; no files changed, no commit";
        exec1(
            &s,
            "UPDATE jobs SET status = 'failed', result = ?, finished_at = ? WHERE id = ?",
            &[&why, &TEST_NOW, &id],
        );
        crate::util::event_at(
            &s.conn().unwrap(),
            TEST_NOW,
            "worker",
            "job.failed",
            &id,
            json!({"result": why}),
        );
        assert_eq!(changes("before recovery").2, 2);
        let lines = crate::recover::recover_failed_jobs(
            &s,
            project.clone(),
            TEST_NOW.into(),
            "daemon".into(),
        );
        assert!(lines.iter().any(|l| l.contains("held")), "{lines:?}");
        let maintain = || review::tend_reviews(&s, std::slice::from_ref(&project), TEST_NOW);
        std::fs::write(&view, head.replace("abc123", "def456")).unwrap();
        maintain();
        assert_eq!(changes("another head").2, 2);
        assert!(events(&s, "review.owner").is_empty());
        std::fs::write(&view, &head).unwrap();
        maintain();
        maintain();
        let handoff = events(&s, "review.owner");
        assert_eq!(handoff.len(), 1, "{handoff:?}");
        assert_eq!(handoff[0]["failed_fix"], id);
        let posts = crate::util::must_rows(
            &s.conn().unwrap(),
            "SELECT body FROM posts WHERE kind = 'question'",
            &[],
        );
        assert_eq!(posts.len(), 1);
        assert!(posts[0].str("body").contains("hive review changes 7"));
        {
            let _job = hive_testutil::setenv("HIVE_JOB", "job-review-7");
            assert_eq!(changes("not the owner").2, 2);
        }
        std::fs::write(&view, head.replace("abc123", "def456")).unwrap();
        assert_eq!(changes("an outdated retry").2, 2);
        std::fs::write(&view, &head).unwrap();
        assert_eq!(changes("keep the existing dependency").2, 0);
        assert_eq!(changes("again").2, 2);
        maintain();
        assert_eq!(events(&s, "review.owner").len(), 1);
        let jobs = job_by_source(&s, "pr-fix:proj:7");
        assert_eq!(jobs.len(), 2);
        assert!(jobs.iter().any(|j| j.str("status") == "queued"
            && j.str("brief").contains("keep the existing dependency")));
    }

    #[test]
    fn held_review_fix_with_a_replacement_never_hands_back() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        let (_bin, _path, _log, view) = fake_gh();
        let s = new_store();
        let (project, _repo, _bare) = push_fixture(&s);
        land_pr(&s, 7, "job", "", "JOB-a");
        std::fs::write(&view, view_json(7, "hive/worker/JOB-a", &[], "OPEN")).unwrap();
        let changes = || {
            invoke(
                &s,
                "review",
                "proj",
                &["changes", "7", "--note", "fix", "--by", "owner"],
            )
        };
        let (pr, _) = review::pr_state(&s.conn().unwrap(), "proj", 7).unwrap();
        let head = fetch_view(&s, &project, 7).unwrap();
        let queue = |note| {
            review::queue_follow_up(&s, &project, &pr, &head, note, "human")
                .unwrap()
                .str("id")
        };
        let id = queue("original");
        // A legacy changes verdict has no head; the preceding land.pr identifies it.
        crate::util::event_at(
            &s.conn().unwrap(),
            TEST_NOW,
            "human",
            "review.changes",
            "proj",
            json!({"number": 7, "project": "proj", "url": pr.url, "follow_up": id, "note": "original"}),
        );
        exec1(
            &s,
            "UPDATE jobs SET status = 'failed', finished_at = ? WHERE id = ?",
            &[&TEST_NOW, &id],
        );
        crate::util::event_at(
            &s.conn().unwrap(),
            TEST_NOW,
            "daemon",
            hive_board::JOB_RECOVER_ACTION,
            &id,
            json!({"root": id, "outcome": "held", "class": "structural", "why": "no permission"}),
        );
        let other = queue("replacement");
        assert_ne!(other, id);
        for status in ["queued", "leased", "waiting", "blocked", "done"] {
            exec1(
                &s,
                "UPDATE jobs SET status = ?, created_at = ? WHERE id = ?",
                &[&status, &TEST_NOW, &other],
            );
            review::tend_reviews(&s, std::slice::from_ref(&project), TEST_NOW);
            assert_eq!(changes().2, 2, "{status}");
            assert!(events(&s, "review.owner").is_empty());
        }
        assert_eq!(job_by_source(&s, "pr-fix:proj:7").len(), 2);
    }

    /// A shell Hive started never gives the owner's verdict: not a console
    /// session's or a schedule's (no `HIVE_JOB`, so without a flag it was
    /// taken for the owner's), and not a job's with `--by owner`. Nothing is
    /// read, recorded or merged; the same command without a marker merges.
    #[test]
    fn a_shell_hive_started_never_gives_the_owners_verdict() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        let (_bin, _path, log, view) = fake_gh();
        let s = new_store();
        let (_proj, _repo, _bare) = push_fixture(&s);
        land_pr(&s, 7, "job", "", "JOB-a");
        std::fs::write(
            &view,
            view_json(7, "hive/worker/JOB-a", &[("src/a.rs", 5, 2)], "OPEN"),
        )
        .unwrap();
        let flagged: [&[&str]; 2] = [
            &["merge", "7", "--by", "owner"],
            &["changes", "7", "--note", "x", "--by", "owner"],
        ];
        let bare: [&[&str]; 2] = [&["merge", "7"], &["changes", "7", "--note", "x"]];
        for marker in hive_store::RUN_MARKERS {
            let _marker = hive_testutil::setenv(marker, "run-1");
            // A job's verdict without the flag is the reviewer's own.
            let unflagged = bare.iter().filter(|_| marker != "HIVE_JOB");
            for args in flagged.iter().chain(unflagged) {
                let (out, err, code) = invoke(&s, "review", "proj", args);
                assert_eq!(code, 2, "{marker} {args:?}: {out}{err}");
                assert!(err.contains("is the owner's to give"), "{err}");
                assert!(err.contains(&format!("{marker} is set")), "{err}");
            }
        }
        assert!(calls(&log).is_empty(), "{:?}", calls(&log));
        for action in ["review.merged", "review.changes", "review.failed"] {
            assert!(events(&s, action).is_empty(), "{action}");
        }
        assert!(job_by_source(&s, "pr-fix:proj:7").is_empty());

        // The reviewing job's own changes verdict goes on.
        {
            let _job = hive_testutil::setenv("HIVE_JOB", "job-review-7");
            let (out, err, code) = invoke(&s, "review", "proj", bare[1]);
            assert_eq!(code, 0, "{out}{err}");
        }
        // And the owner's own terminal merges.
        let (out, err, code) = invoke(&s, "review", "proj", flagged[0]);
        assert_eq!(code, 0, "{out}{err}");
        assert_eq!(events(&s, "review.merged").len(), 1);
    }

    /// TASK-147: one verdict per push binds the reviewer only. After the
    /// hand-over (`review.owner`) the owner's own verdict stays open:
    /// `hive review changes` from the owner's terminal queues the
    /// follow-up job (`pr-fix:<project>:<n>`), while the reviewing job is
    /// still refused a second verdict.
    #[test]
    fn the_owner_asks_for_changes_after_the_hand_over() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        let (_bin, _path, log, view) = fake_gh();
        let s = new_store();
        let (_proj, _repo, _bare) = push_fixture(&s);
        land_pr(&s, 7, "job", "", "JOB-a");
        std::fs::write(
            &view,
            view_json(7, "hive/worker/JOB-a", &[("src/a.rs", 5, 2)], "OPEN"),
        )
        .unwrap();
        let (out, err, code) = invoke(
            &s,
            "review",
            "proj",
            &["owner", "7", "--note", "touches the auth flow"],
        );
        assert_eq!(code, 0, "{out} {err}");
        assert_eq!(events(&s, "review.owner").len(), 1);

        // The reviewing job gave its one verdict.
        {
            let _job = hive_testutil::setenv("HIVE_JOB", "job-review-7");
            let (_, err, code) = invoke(&s, "review", "proj", &["changes", "7", "--note", "x"]);
            assert_eq!(code, 2, "{err}");
            assert!(
                err.contains("already has a verdict (review.owner)"),
                "{err}"
            );
        }
        assert!(job_by_source(&s, "pr-fix:proj:7").is_empty());

        // The owner's changes are the answer to the hand-over.
        let note = "keep the old token check beside the new one";
        let (out, err, code) = invoke(&s, "review", "proj", &["changes", "7", "--note", note]);
        assert_eq!(code, 0, "{out} {err}");
        let jobs = job_by_source(&s, "pr-fix:proj:7");
        assert_eq!(jobs.len(), 1, "{out}");
        assert_eq!(jobs[0].str("kind"), "improve");
        assert!(
            jobs[0].str("brief").contains(note),
            "{}",
            jobs[0].str("brief")
        );
        assert!(out.contains(&jobs[0].str("id")), "{out}");
        let ev = events(&s, "review.changes");
        assert_eq!(ev.len(), 1);
        assert_eq!(ev[0]["follow_up"], jobs[0].str("id"));
        assert!(calls(&log).iter().any(|c| c == "pr review 7"));

        // Its follow-up is at work: a second changes is refused, the
        // owner's merge still stands open.
        let (_, err, code) = invoke(
            &s,
            "review",
            "proj",
            &["changes", "7", "--note", "again", "--by", "owner"],
        );
        assert_eq!(code, 2, "{err}");
        assert!(
            err.contains("already has a verdict (review.changes)"),
            "{err}"
        );
        let (_, err, code) = invoke(
            &s,
            "review",
            "proj",
            &["changes", "7", "--note", "x", "--by", "me"],
        );
        assert_eq!(code, 2, "{err}");
        assert!(err.contains("Unknown --by"), "{err}");
        let (out, err, code) = invoke(&s, "review", "proj", &["merge", "7", "--by", "owner"]);
        assert_eq!(code, 0, "{out} {err}");
        assert_eq!(events(&s, "review.merged").len(), 1);
    }

    #[test]
    fn a_reviewers_merge_needs_a_green_check_of_the_head_recorded_for_this_review() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        let (_bin, _path, log, _view) = fake_gh();
        let s = new_store();
        let (_proj, _repo, _bare) = push_fixture(&s);
        land_pr(&s, 7, "task", "TASK-001", "JOB-a");
        let merges = |log: &str| {
            calls(log)
                .iter()
                .filter(|c| c.starts_with("pr merge"))
                .count()
        };

        // No check recorded: refused, and the command says how to get one.
        let (out, err, code) = invoke(&s, "review", "proj", &["merge", "7"]);
        assert_eq!(code, 2, "{out} {err}");
        assert!(err.contains("no green check of its head"), "{err}");
        assert!(err.contains("no check of #7 is recorded"), "{err}");
        assert!(err.contains("hive review check 7"), "{err}");
        assert_eq!(merges(&log), 0);

        // A red check of the head: refused, naming the check and its log.
        record_check(&s, 7, "abc123", false, &["a::b"]);
        let (_, err, code) = invoke(&s, "review", "proj", &["merge", "7"]);
        assert_eq!(code, 2, "{err}");
        assert!(err.contains("check of #7 red at abc123 (exit 1)"), "{err}");
        assert!(err.contains("failed: a::b"), "{err}");
        assert!(
            err.contains("log /logs/review/proj-pr7-abc123.log"),
            "{err}"
        );
        assert!(err.contains("a red check is never merged"), "{err}");
        assert_eq!(merges(&log), 0);

        // A green check of an older head: refused, the head moved since.
        record_check(&s, 7, "0ld0ld", true, &[]);
        let (_, err, code) = invoke(&s, "review", "proj", &["merge", "7"]);
        assert_eq!(code, 2, "{err}");
        assert!(
            err.contains("the newest check ran on 0ld0ld, but the head of #7 is abc123"),
            "{err}"
        );
        assert!(
            err.contains("log /logs/review/proj-pr7-0ld0ld.log"),
            "{err}"
        );
        assert_eq!(merges(&log), 0);

        // A check recorded before this review was queued is not this review's.
        record_check(&s, 7, "abc123", true, &[]);
        crate::util::event_at(
            &s.conn().unwrap(),
            TEST_NOW,
            "daemon",
            "review.queued",
            "proj",
            json!({"project": "proj", "number": 7, "sha": "abc123", "job": "JOB-r"}),
        );
        let (_, err, code) = invoke(&s, "review", "proj", &["merge", "7"]);
        assert_eq!(code, 2, "{err}");
        assert!(err.contains("no check of #7 is recorded"), "{err}");
        assert_eq!(merges(&log), 0);
        assert!(events(&s, "review.merged").is_empty());

        // A green check of the head, for this review: merged.
        record_check(&s, 7, "abc123", true, &[]);
        let (out, err, code) = invoke(&s, "review", "proj", &["merge", "7"]);
        assert_eq!(code, 0, "{out} {err}");
        assert!(out.contains("Merged #7"), "{out}");
        assert_eq!(merges(&log), 1);
    }

    #[test]
    fn the_owners_merge_needs_no_recorded_check() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        let (_bin, _path, log, _view) = fake_gh();
        let s = new_store();
        let (_proj, _repo, _bare) = push_fixture(&s);
        land_pr(&s, 7, "task", "TASK-001", "JOB-a");
        record_check(&s, 7, "abc123", false, &["a::b"]);
        let (out, err, code) = invoke(&s, "review", "proj", &["merge", "7", "--by", "owner"]);
        assert_eq!(code, 0, "{out} {err}");
        assert!(out.contains("Merged #7"), "{out}");
        assert_eq!(calls(&log), ["pr view 7", "pr merge 7"]);
        assert_eq!(events(&s, "review.merged")[0]["by"], "owner");
    }

    #[test]
    fn a_check_red_then_green_on_one_head_is_handed_to_the_owner_not_merged() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        let (_bin, _path, log, _view) = fake_gh();
        let s = new_store();
        let (_proj, _repo, _bare) = push_fixture(&s);
        land_pr(&s, 7, "task", "TASK-001", "JOB-a");
        record_check(&s, 7, "abc123", false, &["store::tests::races"]);
        record_check(&s, 7, "abc123", true, &[]);
        let (out, err, code) = invoke(&s, "review", "proj", &["merge", "7"]);
        assert_eq!(code, 0, "{out} {err}");
        assert!(out.contains("Not merged"), "{out}");
        assert!(
            out.contains("handed to the owner with the flaky tests (store::tests::races)"),
            "{out}"
        );
        assert!(
            !calls(&log).iter().any(|c| c.starts_with("pr merge")),
            "{:?}",
            calls(&log)
        );
        assert!(events(&s, "review.merged").is_empty());
        let owner = events(&s, "review.owner");
        assert_eq!(owner.len(), 1);
        assert!(
            owner[0].to_string().contains("store::tests::races"),
            "{}",
            owner[0]
        );
        // The verdict is given: the reviewer cannot merge it afterwards.
        let (_, err, code) = invoke(&s, "review", "proj", &["merge", "7"]);
        assert_eq!(code, 2, "{err}");
        assert!(
            err.contains("already has a verdict (review.owner)"),
            "{err}"
        );
    }

    /// A review job of pull request `number` queued at `sha`, as the
    /// maintenance pass queues it (`review.queued`); returns its id.
    fn queue_review_job(s: &hive_store::Store, number: i64, sha: &str) -> String {
        let (job, _) = crate::jobs::add_job(
            s,
            "proj".into(),
            review::KIND.into(),
            format!("Review PR #{number}: PR {number} title"),
            "review it".into(),
            0,
            0,
            format!("{}proj:{number}", review::SOURCE_PREFIX),
            "daemon".into(),
            false,
        )
        .unwrap();
        crate::util::event_at(
            &s.conn().unwrap(),
            TEST_NOW,
            "daemon",
            "review.queued",
            "proj",
            json!({"project": "proj", "number": number, "job": job.str("id"), "kind": "job", "reasons": [], "sha": sha}),
        );
        job.str("id")
    }

    /// B-148: a check that could not run (the verify prelude's disk floor,
    /// exit 71) says nothing about the pull request. Inside the pull
    /// request's own review job it is that job's verdict: `review.again`
    /// with `did_not_run` queues a fresh review of the same head, nothing
    /// is handed to the owner, and the job's later `owner` is refused.
    #[test]
    fn a_check_that_did_not_run_queues_the_review_again_not_the_owner() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        let (_bin, _path, _log, view) = fake_gh();
        let s = new_store();
        let (_proj, repo, _bare) = push_fixture(&s);
        let (_dir, sha, _pin) = review_clone(&repo);
        crate::util::event_at(
            &s.conn().unwrap(),
            TEST_NOW,
            "daemon",
            "land.pr",
            "proj",
            json!({"project": "proj", "kind": "job", "job": "JOB-a", "number": 7, "url": "https://github.com/o/r/pull/7",
                "head": "hive/worker/JOB-a", "base": "main", "to": sha, "opened": true, "title": "PR 7 title"}),
        );
        std::fs::write(
            &view,
            view_json(7, "hive/worker/JOB-a", &[("src/a.rs", 5, 2)], "OPEN")
                .replace("abc123", &sha),
        )
        .unwrap();
        let job = queue_review_job(&s, 7, &sha);
        set_check(
            &s,
            "echo 'hive: disk full: 10 MB free on ., under daemon.min_free_mb (5000); this verification did not run' >&2; exit 71",
        );
        let _job = hive_testutil::setenv("HIVE_JOB", &job);

        let (out, err, code) = invoke(&s, "review", "proj", &["check", "7"]);
        assert_eq!(code, 1, "{out} {err}");
        assert!(out.contains("did not run"), "{out}");
        assert!(
            err.contains("queued for a fresh review") && err.contains("not handed to the owner"),
            "{err}"
        );
        assert!(err.contains("hive job finish $HIVE_JOB done"), "{err}");
        let checks = events(&s, review_check::ACTION);
        assert_eq!(checks.len(), 1);
        assert_eq!(
            checks[0]["did_not_run"],
            "disk full: under daemon.min_free_mb"
        );
        let again = events(&s, review::AGAIN_ACTION);
        assert_eq!(again.len(), 1, "{again:?}");
        assert_eq!(again[0]["did_not_run"], true);
        assert_eq!(again[0]["reason"], "disk full: under daemon.min_free_mb");
        assert_eq!(again[0]["head_sha"], sha.as_str());
        assert_eq!(again[0]["job"], job.as_str());
        assert!(events(&s, "review.owner").is_empty());
        assert!(events(&s, "review.failed").is_empty());
        // Still open for review at the same head.
        let (pr, state) = review::pr_state(&*s.conn().unwrap(), "proj", 7).unwrap();
        assert_eq!(state, "land.pr");
        assert_eq!(pr.sha, sha);

        // The job gave its verdict: a hand-over afterwards is refused, and
        // running the check again records no second requeue.
        let (out, err, code) = invoke(
            &s,
            "review",
            "proj",
            &[
                "owner",
                "7",
                "--note",
                "the check could not run; free disk space, then re-review",
            ],
        );
        assert_eq!(code, 2, "{out} {err}");
        assert!(
            err.contains("already has a verdict (review.again)"),
            "{err}"
        );
        assert!(err.contains("the owner is not asked"), "{err}");
        let (_, err, code) = invoke(&s, "review", "proj", &["check", "7"]);
        assert_eq!(code, 1, "{err}");
        assert_eq!(events(&s, review::AGAIN_ACTION).len(), 1);
        assert!(events(&s, "review.owner").is_empty());
    }

    /// B-148: `hive review owner N` with nothing to ask the owner but a
    /// check of the head that did not run is refused: outside a review job
    /// with the step to run the check again, inside the pull request's own
    /// review job by queueing the review again. A check that ran red keeps
    /// its path to the owner.
    #[test]
    fn owner_is_refused_when_the_newest_check_of_the_head_did_not_run() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        let (_bin, _path, log, _view) = fake_gh();
        let s = new_store();
        let (_proj, _repo, _bare) = push_fixture(&s);
        land_pr(&s, 7, "job", "", "JOB-a");
        let job = queue_review_job(&s, 7, "abc123");
        crate::util::event_at(
            &s.conn().unwrap(),
            TEST_NOW,
            "worker",
            review_check::ACTION,
            "proj",
            json!({"project": "proj", "number": 7, "head_sha": "abc123", "exit": 75, "green": false,
                "log": "/logs/review/proj-pr7-abc123.log", "cmd": "make check", "failures": [], "flaky": [],
                "did_not_run": "the verify lock was still held after minutes_per_job"}),
        );
        let note = ["owner", "7", "--note", "the check could not run"];

        let (out, err, code) = invoke(&s, "review", "proj", &note);
        assert_eq!(code, 2, "{out} {err}");
        assert!(err.contains("Not handing #7 to the owner"), "{err}");
        assert!(err.contains("verify lock was still held"), "{err}");
        assert!(err.contains("run hive review check 7 again"), "{err}");
        assert!(events(&s, "review.owner").is_empty());
        assert!(events(&s, review::AGAIN_ACTION).is_empty());

        {
            let _job = hive_testutil::setenv("HIVE_JOB", &job);
            let (out, err, code) = invoke(&s, "review", "proj", &note);
            assert_eq!(code, 2, "{out} {err}");
            assert!(err.contains("queued again for a fresh review"), "{err}");
            let again = events(&s, review::AGAIN_ACTION);
            assert_eq!(again.len(), 1, "{again:?}");
            assert_eq!(again[0]["did_not_run"], true);
            assert_eq!(again[0]["head_sha"], "abc123");
            assert!(events(&s, "review.owner").is_empty());
        }
        assert!(
            !calls(&log).iter().any(|c| c.starts_with("pr comment")),
            "{:?}",
            calls(&log)
        );

        // A check of the head that ran and failed is red: the hand-over goes
        // through as before.
        record_check(&s, 7, "abc123", false, &["a::b"]);
        let (out, err, code) = invoke(&s, "review", "proj", &["owner", "7", "--note", "red"]);
        assert_eq!(code, 0, "{out} {err}");
        assert_eq!(events(&s, "review.owner").len(), 1);
    }

    #[test]
    fn review_check_runs_the_check_on_the_head_and_records_it() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        let (_bin, _path, log, view) = fake_gh();
        let s = new_store();
        let (_proj, repo, _bare) = push_fixture(&s);
        land_pr(&s, 7, "job", "", "JOB-a");
        let (_dir, sha, _pin) = review_clone(&repo);

        // The clone is not at the pull request's head: nothing is run or recorded.
        set_check(&s, "echo all good");
        let (_, err, code) = invoke(&s, "review", "proj", &["check", "7"]);
        assert_eq!(code, 2, "{err}");
        assert!(err.contains("run `hive review checkout 7` first"), "{err}");
        assert!(events(&s, review_check::ACTION).is_empty());

        // The pull request as Hive pushed it: its head is the clone's commit.
        crate::util::event_at(
            &s.conn().unwrap(),
            TEST_NOW,
            "daemon",
            "land.pr",
            "proj",
            json!({"project": "proj", "kind": "job", "job": "JOB-a", "number": 7, "url": "https://github.com/o/r/pull/7",
                "head": "hive/worker/JOB-a", "base": "main", "to": sha, "opened": false, "title": "PR 7 title"}),
        );
        let at_head = view_json(7, "hive/worker/JOB-a", &[("src/a.rs", 5, 2)], "OPEN")
            .replace("abc123", &sha);
        std::fs::write(&view, &at_head).unwrap();
        let (out, err, code) = invoke(&s, "review", "proj", &["check", "7"]);
        assert_eq!(code, 0, "{out} {err}");
        assert!(
            out.contains(&format!("Check of #7 green at {}", &sha[..12])),
            "{out}"
        );
        let checks = events(&s, review_check::ACTION);
        assert_eq!(checks.len(), 1);
        assert_eq!(checks[0]["head_sha"], sha.as_str());
        assert_eq!(checks[0]["exit"], 0);
        assert_eq!(checks[0]["green"], true);
        let log_path = checks[0]["log"].as_str().unwrap().to_string();
        assert!(log_path.contains("/logs/review/proj-pr7-"), "{log_path}");
        let kept = std::fs::read_to_string(&log_path).unwrap();
        assert!(
            kept.contains("$ echo all good") && kept.contains("all good\n"),
            "{kept}"
        );

        let (out, err, code) = invoke(&s, "review", "proj", &["merge", "7"]);
        assert_eq!(code, 0, "{out} {err}");
        assert!(out.contains("Merged #7"), "{out}");
        assert!(calls(&log).iter().any(|c| c == "pr merge 7"));
    }

    /// TASK-147: a check that fails in one or two tests re-runs them alone,
    /// once each, before it is called red. Passing alone, the check is
    /// recorded green with the tests named as flaky, and the reviewer may
    /// merge it.
    #[test]
    fn a_check_whose_one_failure_passes_alone_is_green_for_the_merge_gate() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        let (_bin, _path, log, view) = fake_gh();
        let s = new_store();
        let (_proj, repo, _bare) = push_fixture(&s);
        land_pr(&s, 7, "job", "", "JOB-a");
        let (_dir, sha, _pin) = review_clone(&repo);
        std::fs::write(
            &view,
            view_json(7, "hive/worker/JOB-a", &[("src/a.rs", 5, 2)], "OPEN")
                .replace("abc123", &sha),
        )
        .unwrap();
        set_check(&s, "printf 'test a::flaky ... FAILED\\n'; exit 1");
        let reruns = tempfile::NamedTempFile::new().unwrap();
        set_setting(
            &s,
            review_check::RERUN_SETTING,
            &format!(
                "echo {{test}} >> {}; printf 'test %s ... ok\\n' {{test}}",
                reruns.path().display()
            ),
        );
        let (out, err, code) = invoke(&s, "review", "proj", &["check", "7"]);
        assert_eq!(code, 0, "{out} {err}");
        assert!(out.contains("green at"), "{out}");
        assert!(out.contains("after a re-run: a::flaky failed"), "{out}");
        assert!(out.contains("may merge this head"), "{out}");
        // Re-run once, alone.
        assert_eq!(
            std::fs::read_to_string(reruns.path()).unwrap(),
            "a::flaky\n"
        );
        let checks = events(&s, review_check::ACTION);
        assert_eq!(checks.len(), 1);
        assert_eq!(checks[0]["green"], true);
        assert_eq!(checks[0]["exit"], 1);
        assert_eq!(checks[0]["failures"], json!(["a::flaky"]));
        assert_eq!(checks[0]["flaky"], json!(["a::flaky"]));
        assert_eq!(checks[0]["again"], json!([]));
        assert!(events(&s, "review.changes").is_empty());

        // The merge gate lets this head through.
        let gate = review_check::merge_gate(&*s.conn().unwrap(), "proj", 7, &sha);
        assert!(gate.as_ref().is_ok_and(|r| r.green), "{gate:?}");
        assert!(calls(&log).iter().all(|c| !c.starts_with("pr merge")));
    }

    /// A failing test that fails again alone keeps the check red; more
    /// than two failures are not re-run at all. Neither is merged.
    #[test]
    fn a_check_whose_failure_fails_again_alone_or_fails_widely_stays_red() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        let (_bin, _path, log, view) = fake_gh();
        let s = new_store();
        let (_proj, repo, _bare) = push_fixture(&s);
        land_pr(&s, 7, "job", "", "JOB-a");
        let (_dir, sha, _pin) = review_clone(&repo);
        std::fs::write(
            &view,
            view_json(7, "hive/worker/JOB-a", &[("src/a.rs", 5, 2)], "OPEN")
                .replace("abc123", &sha),
        )
        .unwrap();
        let reruns = tempfile::NamedTempFile::new().unwrap();

        // Two failures, one of which fails again alone: red.
        set_check(
            &s,
            "printf 'test a::one ... FAILED\\ntest a::two ... FAILED\\n'; exit 1",
        );
        set_setting(
            &s,
            review_check::RERUN_SETTING,
            &format!(
                "echo {{test}} >> {p}; if [ {{test}} = a::two ]; then printf 'test %s ... FAILED\\n' {{test}}; exit 101; fi; printf 'test %s ... ok\\n' {{test}}",
                p = reruns.path().display()
            ),
        );
        let (out, err, code) = invoke(&s, "review", "proj", &["check", "7"]);
        assert_eq!(code, 0, "{out} {err}");
        assert!(out.contains("red at"), "{out}");
        assert!(out.contains("failed again re-run alone: a::two"), "{out}");
        assert!(out.contains("Red: never merged"), "{out}");
        assert_eq!(
            std::fs::read_to_string(reruns.path()).unwrap(),
            "a::one\na::two\n"
        );
        let checks = events(&s, review_check::ACTION);
        assert_eq!(checks[0]["green"], false);
        assert_eq!(checks[0]["again"], json!(["a::two"]));
        assert_eq!(checks[0]["flaky"], json!([]));

        // Three failures: red without a re-run.
        set_check(
            &s,
            "printf 'test a::one ... FAILED\\ntest a::two ... FAILED\\ntest a::three ... FAILED\\n'; exit 1",
        );
        let (out, err, code) = invoke(&s, "review", "proj", &["check", "7"]);
        assert_eq!(code, 0, "{out} {err}");
        assert!(
            out.contains("not re-run: 3 tests failed; only up to 2 are re-run alone"),
            "{out}"
        );
        assert_eq!(
            std::fs::read_to_string(reruns.path()).unwrap(),
            "a::one\na::two\n",
            "nothing more was re-run"
        );
        let checks = events(&s, review_check::ACTION);
        assert_eq!(checks.len(), 2);
        assert_eq!(checks[1]["green"], false);
        assert!(
            checks[1]["no_rerun"]
                .as_str()
                .unwrap_or_default()
                .contains("3 tests failed"),
            "{}",
            checks[1]
        );

        let (_, err, code) = invoke(&s, "review", "proj", &["merge", "7"]);
        assert_eq!(code, 2, "{err}");
        assert!(
            !calls(&log).iter().any(|c| c.starts_with("pr merge")),
            "{:?}",
            calls(&log)
        );
        assert!(events(&s, "review.merged").is_empty());
        assert!(events(&s, "review.changes").is_empty());
    }

    #[test]
    fn a_large_pull_request_is_the_reviewers_to_merge() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        let (_bin, _path, log, view) = fake_gh();
        let s = new_store();
        let (_proj, _repo, _bare) = push_fixture(&s);
        land_pr(&s, 7, "job", "", "JOB-a");
        std::fs::write(
            &view,
            view_json(
                7,
                "hive/worker/JOB-a",
                &[("data/words.json", 900, 100), ("src/a.rs", 5, 2)],
                "OPEN",
            ),
        )
        .unwrap();
        let (out, _, code) = invoke(&s, "review", "proj", &["show", "7"]);
        assert_eq!(code, 0, "{out}");
        assert!(out.contains("May be merged by the reviewer"), "{out}");
        assert!(
            out.contains("Read with extra care: 2 files / 1007 lines changed"),
            "{out}"
        );
        record_check(&s, 7, "abc123", true, &[]);
        let (out, err, code) = invoke(&s, "review", "proj", &["merge", "7"]);
        assert_eq!(code, 0, "{out} {err}");
        assert!(
            calls(&log).iter().any(|c| c == "pr merge 7"),
            "{:?}",
            calls(&log)
        );
        assert_eq!(events(&s, "review.merged").len(), 1);
    }

    #[test]
    fn merge_of_a_simple_pull_request_records_the_agent() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        let (_bin, _path, log, _view) = fake_gh();
        let s = new_store();
        let (_proj, _repo, _bare) = push_fixture(&s);
        land_pr(&s, 7, "task", "TASK-001", "JOB-a");
        record_check(&s, 7, "abc123", true, &[]);
        let (out, err, code) = invoke(&s, "review", "proj", &["merge", "7"]);
        assert_eq!(code, 0, "{out} {err}");
        assert!(out.contains("Merged #7"), "{out}");
        assert_eq!(calls(&log), ["pr view 7", "pr merge 7"]);
        let merged = events(&s, "review.merged");
        assert_eq!(merged.len(), 1);
        assert_eq!(
            merged[0]["by"],
            hive_store::HUMAN_AGENT,
            "the CLI's actor, an agent in a job"
        );
        assert_eq!(merged[0]["number"], 7);
    }

    #[test]
    fn a_reviewers_merge_the_forge_refuses_with_5xx_keeps_the_verdict() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        let (bin, _path, log, _view) = fake_gh();
        let s = new_store();
        let (_proj, _repo, _bare) = push_fixture(&s);
        land_pr(&s, 7, "task", "TASK-001", "JOB-a");
        std::fs::write(bin.path().join("fail"), "merge\n").unwrap();
        std::fs::write(
            bin.path().join("failmsg"),
            "GraphQL: Something went wrong while executing your query (mergePullRequest)",
        )
        .unwrap();
        record_check(&s, 7, "abc123", true, &[]);
        let (out, err, code) = invoke(&s, "review", "proj", &["merge", "7"]);
        assert_eq!(code, 0, "{out} {err}");
        assert!(
            out.contains("Merge of #7 waits: approved; GitHub refused the merge"),
            "{out}"
        );
        assert!(out.contains("finish the job"), "{out}");
        assert!(events(&s, "review.failed").is_empty());
        assert_eq!(events(&s, "review.merge-wait").len(), 1);
        // The verdict stands: a second reviewer verdict is refused...
        let (_, err, code) = invoke(&s, "review", "proj", &["changes", "7", "--note", "x"]);
        assert_eq!(code, 2, "{err}");
        assert!(
            err.contains("already has a verdict (review.merge-wait)"),
            "{err}"
        );
        // ...and the owner may still merge it by hand.
        std::fs::write(bin.path().join("fail"), "").unwrap();
        let (out, err, code) = invoke(&s, "review", "proj", &["merge", "7", "--by", "owner"]);
        assert_eq!(code, 0, "{out} {err}");
        assert_eq!(
            calls(&log)
                .iter()
                .filter(|c| c.starts_with("pr merge"))
                .count(),
            2
        );
    }

    /// A task whose brief ends in a proof of three checks, its pull request
    /// #7 open and a green check of its head recorded.
    fn task_with_proof(s: &hive_store::Store) -> hive_tasks::Task {
        let brief = "Make the lane fair.\n\nProof:\n- a unit test for two projects\n- the project's check\n- the daemon log names both projects after the merge\n";
        let task =
            hive_tasks::new(s, "proj", "Fair lane", brief, 0, hive_store::HUMAN_AGENT).unwrap();
        land_pr(s, 7, "task", &task.id, "JOB-a");
        record_check(s, 7, "abc123", true, &[]);
        task
    }

    fn proof_states(detail: &Value) -> Vec<String> {
        detail["proof"]
            .as_array()
            .unwrap()
            .iter()
            .map(|i| i["state"].as_str().unwrap().to_string())
            .collect()
    }

    #[test]
    fn show_prints_what_was_asked_and_the_proof_by_number() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        let (_bin, _path, _log, _view) = fake_gh();
        let s = new_store();
        let (_proj, _repo, _bare) = push_fixture(&s);
        let task = task_with_proof(&s);
        let (out, err, code) = invoke(&s, "review", "proj", &["show", "7"]);
        assert_eq!(code, 0, "{out} {err}");
        assert!(
            out.contains(&format!("Asked (task {}: Fair lane):", task.id)),
            "{out}"
        );
        assert!(out.contains("  Make the lane fair."), "{out}");
        assert!(
            out.contains("Proof - 3 checks; say of each in your verdict what you found:"),
            "{out}"
        );
        assert!(
            out.contains("  1. a unit test for two projects\n  2. the project's check\n  3. the daemon log names both projects after the merge"),
            "{out}"
        );
        // What was asked stands after the pull request's own body.
        assert!(
            out.find("what it does").unwrap() < out.find("Asked (task").unwrap(),
            "{out}"
        );
    }

    #[test]
    fn a_reviewers_merge_names_every_check_of_the_proof() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        let (_bin, _path, log, _view) = fake_gh();
        let s = new_store();
        let (_proj, _repo, _bare) = push_fixture(&s);
        let task = task_with_proof(&s);

        // No check named: refused, with the checks and the way to name them.
        let (out, err, code) = invoke(&s, "review", "proj", &["merge", "7"]);
        assert_eq!(code, 2, "{out} {err}");
        assert!(
            err.contains("Pull request #7's proof has 3 checks this verdict does not name"),
            "{err}"
        );
        assert!(err.contains("1. a unit test for two projects"), "{err}");
        assert!(
            err.contains("hive review merge 7 --met 1,2 [--later 3]"),
            "{err}"
        );
        // Some named: the rest are still asked for.
        let (_, err, code) = invoke(&s, "review", "proj", &["merge", "7", "--met", "1,2"]);
        assert_eq!(code, 2, "{err}");
        assert!(
            err.contains("proof has 1 check this verdict does not name"),
            "{err}"
        );
        assert!(
            err.contains("3. the daemon log names both projects"),
            "{err}"
        );
        // A number that names no check, and a check named two ways.
        let (_, err, code) = invoke(&s, "review", "proj", &["merge", "7", "--met", "1,2,4"]);
        assert_eq!(code, 2, "{err}");
        assert!(err.contains("the proof has 3 items; 4 names none"), "{err}");
        assert!(
            err.contains("hive review show 7 lists the checks by number"),
            "{err}"
        );
        let (_, err, code) = invoke(
            &s,
            "review",
            "proj",
            &["merge", "7", "--met", "all", "--later", "3"],
        );
        assert_eq!(code, 2, "{err}");
        assert!(err.contains("item 3 is named in two ways"), "{err}");
        // Nothing reached the forge's merge, and no verdict or proof stands.
        assert!(
            !calls(&log).iter().any(|c| c.starts_with("pr merge")),
            "{:?}",
            calls(&log)
        );
        assert!(events(&s, "review.merged").is_empty());
        assert!(events(&s, "review.proof").is_empty());

        // Every check named: merged, and the proof recorded as checked.
        let (out, err, code) = invoke(
            &s,
            "review",
            "proj",
            &["merge", "7", "--met", "1,2", "--later", "3"],
        );
        assert_eq!(code, 0, "{out} {err}");
        assert!(out.contains("Merged #7"), "{out}");
        assert!(
            out.contains("Proof: 2 of 3 checks met, 1 to see after the merge"),
            "{out}"
        );
        assert_eq!(events(&s, "review.merged").len(), 1);
        let proof = events(&s, "review.proof");
        assert_eq!(proof.len(), 1, "{proof:?}");
        assert_eq!(proof[0]["verdict"], "merge");
        assert_eq!(proof[0]["number"], 7);
        assert_eq!(proof[0]["task"], task.id);
        assert_eq!(proof_states(&proof[0]), ["met", "met", "later"]);
        // The task's lifecycle shows it.
        let l = hive_tasks::lifecycle_for(&s, &task.id).unwrap();
        let shown = l.proof.expect("the lifecycle carries the proof");
        assert_eq!(shown.number, 7);
        assert_eq!(shown.items.len(), 3);
        assert_eq!(shown.items[2].state, hive_tasks::proof::ProofState::Later);
    }

    #[test]
    fn a_check_that_is_not_met_is_a_changes_verdict_not_a_merge() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        let (_bin, _path, log, _view) = fake_gh();
        let s = new_store();
        let (_proj, _repo, _bare) = push_fixture(&s);
        let task = task_with_proof(&s);
        let (_, err, code) = invoke(
            &s,
            "review",
            "proj",
            &["merge", "7", "--met", "1", "--unmet", "2", "--later", "3"],
        );
        assert_eq!(code, 2, "{err}");
        assert!(
            err.contains("Pull request #7 has a check of its proof that is not met"),
            "{err}"
        );
        assert!(err.contains("2. the project's check"), "{err}");
        assert!(
            err.contains("hive review changes 7 --unmet 2 --note"),
            "{err}"
        );
        assert!(!calls(&log).iter().any(|c| c.starts_with("pr merge")));

        let (out, err, code) = invoke(
            &s,
            "review",
            "proj",
            &[
                "changes",
                "7",
                "--met",
                "1",
                "--unmet",
                "2",
                "--note",
                "the check is red on Linux",
            ],
        );
        assert_eq!(code, 0, "{out} {err}");
        assert!(
            out.contains("Proof: 1 of 3 checks met, 1 not met, 1 not named"),
            "{out}"
        );
        // The follow-up job's brief names the check that failed.
        let jobs = job_by_source(&s, &format!("task:{}", task.id));
        assert_eq!(jobs.len(), 1);
        let brief = jobs[0].str("brief");
        assert!(brief.contains("the check is red on Linux"), "{brief}");
        assert!(
            brief.contains("Not met, of the proof the brief asks for:\n- 2. the project's check"),
            "{brief}"
        );
        let proof = events(&s, "review.proof");
        assert_eq!(proof.len(), 1);
        assert_eq!(proof[0]["verdict"], "changes");
        assert_eq!(proof_states(&proof[0]), ["met", "not_met", "open"]);
        let shown = hive_tasks::lifecycle_for(&s, &task.id)
            .unwrap()
            .proof
            .unwrap();
        assert_eq!(shown.verdict, "changes");
    }

    #[test]
    fn the_owner_and_a_shown_proof_are_never_refused() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        let (_bin, _path, _log, _view) = fake_gh();
        let s = new_store();
        let (_proj, _repo, _bare) = push_fixture(&s);
        task_with_proof(&s);
        // review.proof = show: the reviewer's merge goes through with
        // nothing named, and what it did not name is recorded as open.
        set_setting(&s, "review.proof", "show");
        let (out, err, code) = invoke(&s, "review", "proj", &["merge", "7"]);
        assert_eq!(code, 0, "{out} {err}");
        assert!(
            out.contains("Proof: 0 of 3 checks met, 3 not named"),
            "{out}"
        );
        let proof = events(&s, "review.proof");
        assert_eq!(proof.len(), 1);
        assert_eq!(proof_states(&proof[0]), ["open", "open", "open"]);
    }

    #[test]
    fn the_owners_merge_is_not_held_by_the_proof() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        let (_bin, _path, _log, _view) = fake_gh();
        let s = new_store();
        let (_proj, _repo, _bare) = push_fixture(&s);
        task_with_proof(&s);
        let (out, err, code) = invoke(&s, "review", "proj", &["merge", "7", "--by", "owner"]);
        assert_eq!(code, 0, "{out} {err}");
        assert!(out.contains("Merged #7"), "{out}");
        // The owner named no check: nothing is recorded in their name.
        assert!(events(&s, "review.proof").is_empty());
    }

    #[test]
    fn a_pull_request_without_a_proof_merges_as_before() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        let (_bin, _path, _log, _view) = fake_gh();
        let s = new_store();
        let (_proj, _repo, _bare) = push_fixture(&s);
        let task = hive_tasks::new(
            &s,
            "proj",
            "Plain",
            "Just do it.",
            0,
            hive_store::HUMAN_AGENT,
        )
        .unwrap();
        land_pr(&s, 7, "task", &task.id, "JOB-a");
        record_check(&s, 7, "abc123", true, &[]);
        let (out, err, code) = invoke(&s, "review", "proj", &["merge", "7"]);
        assert_eq!(code, 0, "{out} {err}");
        assert!(!out.contains("Proof:"), "{out}");
        assert!(events(&s, "review.proof").is_empty());
        // A check named where the brief names none is said plainly.
        land_pr(&s, 8, "task", &task.id, "JOB-b");
        record_check(&s, 8, "abc123", true, &[]);
        let (_, err, code) = invoke(&s, "review", "proj", &["merge", "8", "--met", "1"]);
        assert_eq!(code, 2, "{err}");
        assert!(
            err.contains("the brief names no proof, so there is no item 1 to check off"),
            "{err}"
        );
        let l = hive_tasks::lifecycle_for(&s, &task.id).unwrap();
        assert!(l.proof.is_none());
    }

    #[test]
    fn a_reviewers_merge_whose_read_fails_for_a_passing_reason_waits() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        let (bin, _path, log, _view) = fake_gh();
        let s = new_store();
        let (_proj, _repo, _bare) = push_fixture(&s);
        land_pr(&s, 7, "task", "TASK-001", "JOB-a");
        std::fs::write(bin.path().join("fail"), "view\n").unwrap();

        // A credential refused is no passing failure: an error as before,
        // nothing recorded.
        std::fs::write(
            bin.path().join("failmsg"),
            "HTTP 403: Resource not accessible by integration",
        )
        .unwrap();
        let (_, err, code) = invoke(&s, "review", "proj", &["merge", "7"]);
        assert_eq!(code, 1, "{err}");
        assert!(err.contains("Cannot read pull request #7"), "{err}");
        assert!(events(&s, "review.merge-wait").is_empty());

        // A 502 on the read: the verdict stands as a forge wait, nothing
        // merged, nothing failed.
        std::fs::write(
            bin.path().join("failmsg"),
            "HTTP 502: Bad Gateway (https://api.github.com/graphql)",
        )
        .unwrap();
        let (out, err, code) = invoke(&s, "review", "proj", &["merge", "7"]);
        assert_eq!(code, 0, "{out} {err}");
        assert!(
            out.contains("Merge of #7 waits: approved; GitHub refused the merge (HTTP 502"),
            "{out}"
        );
        assert!(out.contains("finish the job"), "{out}");
        assert!(events(&s, "review.failed").is_empty());
        let wait = events(&s, "review.merge-wait");
        assert_eq!(wait.len(), 1);
        assert_eq!(wait[0]["waiting"], "forge");
        assert_eq!(wait[0]["attempt"], 1);
        assert!(
            !calls(&log).iter().any(|c| c.starts_with("pr merge")),
            "{:?}",
            calls(&log)
        );

        // The owner's own Merge never waits: its failed read is an error.
        let (_, err, code) = invoke(&s, "review", "proj", &["merge", "7", "--by", "owner"]);
        assert_eq!(code, 1, "{err}");
        assert!(err.contains("Cannot read pull request #7"), "{err}");
    }

    #[test]
    fn a_merged_or_closed_pull_request_takes_no_verdict() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        let (_bin, _path, log, view) = fake_gh();
        let s = new_store();
        let (_proj, _repo, _bare) = push_fixture(&s);
        land_pr(&s, 7, "job", "", "JOB-a");
        std::fs::write(
            &view,
            view_json(7, "hive/worker/JOB-a", &[("src/a.rs", 5, 2)], "MERGED"),
        )
        .unwrap();
        let (_, err, code) = invoke(&s, "review", "proj", &["merge", "7"]);
        assert_eq!(code, 2, "{err}");
        assert!(err.contains("#7 is merged"), "{err}");
        let (_, err, code) = invoke(&s, "review", "proj", &["changes", "7", "--note", "x"]);
        assert_eq!(code, 2, "{err}");
        assert_eq!(calls(&log), ["pr view 7", "pr view 7"]);
        assert!(events(&s, "review.merged").is_empty());
        assert!(events(&s, "review.changes").is_empty());
    }

    #[test]
    fn changes_queues_a_task_job_for_a_task_pull_request_and_an_improve_job_otherwise() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        let (bin, _path, log, view) = fake_gh();
        let s = new_store();
        let (_proj, _repo, _bare) = push_fixture(&s);
        let task =
            hive_tasks::new(&s, "proj", "Add the thing", "b", 0, hive_store::HUMAN_AGENT).unwrap();
        land_pr(&s, 7, "task", &task.id, "JOB-a");
        land_pr(&s, 8, "job", "", "JOB-b");

        let (_, err, code) = invoke(&s, "review", "proj", &["changes", "7"]);
        assert_eq!(code, 2, "{err}");
        assert!(err.contains("Missing --note"), "{err}");

        let note = "src/a.rs: the new loop never breaks; add the bound and a test";
        let (out, err, code) = invoke(&s, "review", "proj", &["changes", "7", "--note", note]);
        assert_eq!(code, 0, "{out} {err}");
        let jobs = job_by_source(&s, &format!("task:{}", task.id));
        assert_eq!(jobs.len(), 1, "{out}");
        let job = &jobs[0];
        assert_eq!(job.str("kind"), "task");
        assert_eq!(job.str("status"), "queued");
        assert!(
            job.str("brief").starts_with(
                "Run `hive review checkout 7` first so your work sits on the pull request's head"
            ),
            "{}",
            job.str("brief")
        );
        assert!(job.str("brief").contains(note), "{}", job.str("brief"));
        assert!(out.contains(&job.str("id")), "{out}");
        let ev = events(&s, "review.changes");
        assert_eq!(ev.len(), 1);
        assert_eq!(ev[0]["number"], 7);
        assert_eq!(ev[0]["note"], note);
        assert_eq!(ev[0]["follow_up"], job.str("id"));
        assert_eq!(calls(&log), ["pr view 7", "pr review 7"]);
        let msgs = hive_tasks::messages(&s, "proj", &task.id, "", "").unwrap();
        assert!(msgs.iter().any(|m| m.body.contains(note)), "{msgs:?}");

        // A second verdict on the same push is refused.
        let (_, err, code) = invoke(&s, "review", "proj", &["changes", "7", "--note", "again"]);
        assert_eq!(code, 2, "{err}");
        assert!(
            err.contains("already has a verdict (review.changes)"),
            "{err}"
        );
        assert_eq!(job_by_source(&s, &format!("task:{}", task.id)).len(), 1);

        // A job pull request: GitHub refuses the review verdict from the
        // author account, so the note becomes a comment; the follow-up is
        // an improve job on pr-fix:<slug>:<number>.
        std::fs::write(bin.path().join("fail"), "review\n").unwrap();
        std::fs::write(
            &view,
            view_json(8, "hive/worker/JOB-b", &[("src/b.rs", 5, 2)], "OPEN"),
        )
        .unwrap();
        let (out, err, code) = invoke(
            &s,
            "review",
            "proj",
            &["changes", "8", "--note", "rename it"],
        );
        assert_eq!(code, 0, "{out} {err}");
        let jobs = job_by_source(&s, "pr-fix:proj:8");
        assert_eq!(jobs.len(), 1);
        assert_eq!(jobs[0].str("kind"), "improve");
        assert!(
            jobs[0]
                .str("brief")
                .starts_with("Run `hive review checkout 8` first"),
            "{}",
            jobs[0].str("brief")
        );
        assert!(jobs[0].str("brief").contains("rename it"));
        let tail = &calls(&log)[2..];
        assert_eq!(tail, ["pr view 8", "pr review 8", "pr comment 8"]);
        assert_eq!(events(&s, "review.changes").len(), 2);
        assert!(events(&s, "review.failed").is_empty());
    }

    #[test]
    fn owner_comments_records_and_asks_on_the_board() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        let (_bin, _path, log, view) = fake_gh();
        let s = new_store();
        let (_proj, _repo, _bare) = push_fixture(&s);
        let task =
            hive_tasks::new(&s, "proj", "Add the thing", "b", 0, hive_store::HUMAN_AGENT).unwrap();
        land_pr(&s, 7, "task", &task.id, "JOB-a");
        std::fs::write(
            &view,
            view_json(
                7,
                "hive/task/x",
                &[("src/a.rs", 5, 2), (".env", 1, 0)],
                "OPEN",
            ),
        )
        .unwrap();
        let (out, err, code) = invoke(
            &s,
            "review",
            "proj",
            &[
                "owner",
                "7",
                "--note",
                "Looks right; the .env change needs your eyes",
            ],
        );
        assert_eq!(code, 0, "{out} {err}");
        assert_eq!(calls(&log), ["pr view 7", "pr comment 7"]);
        let ev = events(&s, "review.owner");
        assert_eq!(ev.len(), 1);
        assert_eq!(ev[0]["reasons"], json!(["touches .env"]));
        assert_eq!(
            ev[0]["note"],
            "Looks right; the .env change needs your eyes"
        );
        assert_eq!(
            count(
                &s,
                "SELECT COUNT(*) AS n FROM posts WHERE kind = 'question' AND json_extract(extra, '$.for_owner') = 1 AND summary LIKE 'Merge pull request #7%'",
                &[]
            ),
            1
        );
        let msgs = hive_tasks::messages(&s, "proj", &task.id, "", "").unwrap();
        assert!(
            msgs.iter().any(|m| m.body.contains("touches .env")),
            "{msgs:?}"
        );
        // Handed over: the maintenance pass queues no review for it.
        let proj = crate::util::project_row(&s, "proj");
        assert!(review::tend_reviews(&s, std::slice::from_ref(&proj), TEST_NOW).is_empty());
    }

    /// #8 is stacked on #7's older head and was cut from a newer main, then
    /// #7 was refreshed with main: the two heads have two merge bases, and
    /// the forge lists the file main gained as #8's change (#318, TASK-193).
    /// After the checkout, `show`, `diff` and the queued brief read the merge
    /// result: #8's own file alone, and the other named as already on the base.
    #[test]
    fn review_of_a_stacked_head_with_two_merge_bases_reads_the_merge_result() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        let (_bin, _path, log, view) = fake_gh();
        let s = new_store();
        let (proj, repo, _bare) = push_fixture(&s);
        let commit = |file: &str| {
            std::fs::write(std::path::Path::new(&repo).join(file), format!("{file}\n")).unwrap();
            run(&repo, &["git", "add", file]);
            run(
                &repo,
                &["git", "commit", "-q", "-m", &format!("add {file}")],
            );
        };
        run(
            &repo,
            &["git", "checkout", "-q", "-b", "hive/worker/JOB-a", "main"],
        );
        commit("a.txt");
        run(&repo, &["git", "checkout", "-q", "main"]);
        commit("landed.txt");
        // Cut from the newer main, stacked on #7's older head.
        run(
            &repo,
            &["git", "checkout", "-q", "-b", "hive/worker/JOB-b", "main"],
        );
        run(
            &repo,
            &["git", "merge", "-q", "--no-edit", "hive/worker/JOB-a"],
        );
        commit("b.txt");
        // #7 refreshed with main: now it holds landed.txt too.
        run(&repo, &["git", "checkout", "-q", "hive/worker/JOB-a"]);
        run(&repo, &["git", "merge", "-q", "--no-edit", "main"]);
        run(&repo, &["git", "checkout", "-q", "main"]);
        let head = run(&repo, &["git", "rev-parse", "hive/worker/JOB-b"])
            .trim()
            .to_string();
        let bases = run(
            &repo,
            &["git", "merge-base", "--all", "hive/worker/JOB-a", &head],
        );
        assert_eq!(bases.lines().count(), 2, "{bases}");
        land_pr(&s, 8, "job", "", "JOB-b");
        // What the forge lists: the diff from one of the two merge bases.
        let forge = json!({
            "number": 8, "title": "Add b", "body": "adds b.txt",
            "url": "https://github.com/o/r/pull/8", "state": "OPEN",
            "headRefName": "hive/worker/JOB-b", "headRefOid": head, "baseRefName": "hive/worker/JOB-a",
            "author": {"login": "hive-bot"}, "additions": 2, "deletions": 0,
            "files": [{"path": "b.txt", "additions": 1, "deletions": 0}, {"path": "landed.txt", "additions": 1, "deletions": 0}],
        });
        std::fs::write(&view, forge.to_string()).unwrap();
        let (_dir, _sha, _pin) = review_clone(&repo);

        // Before the checkout the clone does not hold the head: the forge's list.
        let (out, err, code) = invoke(&s, "review", "proj", &["show", "8"]);
        assert_eq!(code, 0, "{err}");
        assert!(out.contains("Files (2):"), "{out}");

        let (out, err, code) = invoke(&s, "review", "proj", &["checkout", "8"]);
        assert_eq!(code, 0, "{err}");
        assert!(out.contains("review/pr-8"), "{out}");

        let (out, err, code) = invoke(&s, "review", "proj", &["show", "8"]);
        assert_eq!(code, 0, "{err}");
        assert!(out.contains("The forge lists 2 files for #8"), "{out}");
        assert!(
            out.contains("Files of the merge result (1):\n  b.txt  +1 -0\n"),
            "{out}"
        );
        assert!(out.contains("Already on hive/worker/JOB-a"), "{out}");
        assert!(out.contains("\n  landed.txt\n"), "{out}");

        let (out, err, code) = invoke(&s, "review", "proj", &["diff", "8"]);
        assert_eq!(code, 0, "{err}");
        assert!(out.contains("diff --git a/b.txt b/b.txt"), "{out}");
        assert!(!out.contains("landed.txt"), "{out}");
        assert!(err.contains("landed.txt"), "{err}");
        assert!(
            !calls(&log).iter().any(|c| c.starts_with("pr diff")),
            "the forge's diff was not read: {:?}",
            calls(&log)
        );

        // The brief queued for it says the same before any clone holds it.
        let pr = known_pr(&s, "proj", 8, &review::PrView::from_json(&forge));
        let job = review::queue_review(
            &s,
            &proj,
            &pr,
            &review::PrView::from_json(&forge),
            &[],
            TEST_NOW,
        )
        .unwrap();
        let brief = job.str("brief");
        assert!(brief.contains("The forge lists 2 files for #8"), "{brief}");
        assert!(brief.contains("  landed.txt"), "{brief}");
        assert!(
            brief.contains("never hand it to the owner as larger than its title"),
            "{brief}"
        );
    }

    #[test]
    fn list_and_show_read_the_open_pull_requests() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        let (_bin, _path, _log, _view) = fake_gh();
        let s = new_store();
        let (proj, _repo, _bare) = push_fixture(&s);
        let (out, _, code) = invoke(&s, "review", "", &["list"]);
        assert_eq!(code, 0);
        assert!(out.contains("No open Hive pull requests"), "{out}");
        land_pr(&s, 7, "task", "TASK-001", "JOB-a");
        land_pr(&s, 8, "job", "", "JOB-b");
        review::tend_reviews(&s, std::slice::from_ref(&proj), TEST_NOW);
        let (out, _, code) = invoke(&s, "review", "", &["list"]);
        assert_eq!(code, 0);
        assert!(
            out.contains("proj #7  PR 7 title  [task TASK-001]  queued (job-"),
            "{out}"
        );
        assert!(
            out.contains("proj #8  PR 8 title  [job JOB-b]  waiting"),
            "{out}"
        );
        let (out, _, code) = invoke(&s, "review", "proj", &["list"]);
        assert_eq!(code, 0);
        assert_eq!(out.matches("proj #").count(), 2, "{out}");

        let (out, err, code) = invoke(&s, "review", "proj", &["show", "7"]);
        assert_eq!(code, 0, "{err}");
        assert!(out.contains("#7 PR 7 title"), "{out}");
        assert!(out.contains("Kind: Hive task TASK-001"), "{out}");
        assert!(out.contains("src/a.rs  +5 -2"), "{out}");
        assert!(out.contains("May be merged by the reviewer"), "{out}");
        let (out, _, code) = invoke(&s, "review", "proj", &["diff", "7"]);
        assert_eq!(code, 0);
        assert!(out.starts_with("diff --git"), "{out}");
        let (_, err, code) = invoke(&s, "review", "proj", &["show"]);
        assert_eq!(code, 2);
        assert!(err.contains("Missing pull request number"), "{err}");
    }

    /// The record says #8 is stacked on #7, but on the forge #8 targets
    /// main (rebuilt by hand after #7 closed unmerged): the owner's merge
    /// reads that base and merges instead of refusing for #7 (TASK-143).
    #[test]
    fn owner_merge_of_a_pull_request_the_forge_has_on_main_is_not_refused_for_the_record() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        let (_bin, _path, log, view) = fake_gh();
        let s = new_store();
        let (_proj, _repo, _bare) = push_fixture(&s);
        land_pr(&s, 7, "task", "TASK-001", "JOB-a");
        crate::util::event_at(
            &s.conn().unwrap(),
            TEST_NOW,
            "daemon",
            "land.pr",
            "proj",
            json!({"project": "proj", "kind": "job", "job": "JOB-b", "number": 8,
                "url": "https://github.com/o/r/pull/8", "head": "hive/worker/JOB-b",
                "base": "hive/task/TASK-001", "stack_on": 7, "to": "abc123", "opened": true,
                "title": "PR 8 title"}),
        );
        std::fs::write(
            &view,
            view_json(8, "hive/worker/JOB-b", &[("src/a.rs", 5, 2)], "OPEN"),
        )
        .unwrap();

        let (out, err, code) = invoke(&s, "review", "proj", &["merge", "8", "--by", "owner"]);
        assert_eq!(code, 0, "{out}{err}");
        assert!(!err.contains("is stacked on"), "{err}");
        assert!(
            calls(&log).iter().any(|c| c == "pr merge 8"),
            "{:?}",
            calls(&log)
        );
    }

    #[test]
    fn merge_refuses_a_stacked_pull_request_and_list_says_what_it_stacks_on() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        let (_bin, _path, log, view) = fake_gh();
        let s = new_store();
        let (_proj, _repo, _bare) = push_fixture(&s);
        land_pr(&s, 7, "task", "TASK-001", "JOB-a");
        crate::util::event_at(
            &s.conn().unwrap(),
            TEST_NOW,
            "daemon",
            "land.pr",
            "proj",
            json!({"project": "proj", "kind": "job", "job": "JOB-b", "number": 8,
                "url": "https://github.com/o/r/pull/8", "head": "hive/worker/JOB-b",
                "base": "hive/task/TASK-001", "stack_on": 7, "to": "abc123", "opened": true,
                "title": "PR 8 title"}),
        );

        // The forge has it on #7's branch too: refused, after one read.
        let mut on_seven: Value = serde_json::from_str(&view_json(
            8,
            "hive/worker/JOB-b",
            &[("src/a.rs", 5, 2)],
            "OPEN",
        ))
        .unwrap();
        on_seven["baseRefName"] = json!("hive/task/TASK-001");
        std::fs::write(&view, on_seven.to_string()).unwrap();
        let (_, err, code) = invoke(&s, "review", "proj", &["merge", "8", "--by", "owner"]);
        assert_eq!(code, 2, "{err}");
        assert!(err.contains("Pull request #8 is stacked on #7"), "{err}");
        assert!(err.contains("#7 must merge first"), "{err}");
        assert!(err.contains("hive review merge 7"), "{err}");
        assert_eq!(calls(&log), vec!["pr view 8"]);
        assert!(events(&s, "review.merged").is_empty());
        assert!(events(&s, "review.failed").is_empty());

        let (out, _, code) = invoke(&s, "review", "proj", &["list"]);
        assert_eq!(code, 0);
        assert!(
            out.contains("proj #8  PR 8 title  [job JOB-b]  waiting  stacked on #7"),
            "{out}"
        );
        assert!(
            out.contains("proj #7  PR 7 title  [task TASK-001]  waiting\n"),
            "{out}"
        );
    }

    /// `hive review checkout N` in a worker with no store: the clone was
    /// seeded with the pull request's head (`refs/pull/N/head`), so the
    /// checkout puts it on `review/pr-N` instead of stopping on "store is
    /// needed"; a clone without a seeded head says what is missing.
    #[test]
    fn checkout_without_store_uses_seeded_head() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        let dir = tempfile::tempdir().unwrap();
        let clone = dir.path().join("clone").display().to_string();
        std::fs::create_dir_all(&clone).unwrap();
        run(&clone, &["git", "init", "-q", "-b", "main"]);
        std::fs::write(format!("{clone}/a.txt"), "a\n").unwrap();
        run(&clone, &["git", "add", "a.txt"]);
        run(&clone, &["git", "commit", "-q", "-m", "base"]);
        run(
            &clone,
            &["git", "checkout", "-q", "-b", "hive/worker/JOB-a"],
        );
        std::fs::write(format!("{clone}/b.txt"), "b\n").unwrap();
        run(&clone, &["git", "add", "b.txt"]);
        run(&clone, &["git", "commit", "-q", "-m", "head"]);
        let head = run(&clone, &["git", "rev-parse", "HEAD"])
            .trim()
            .to_string();
        run(&clone, &["git", "update-ref", "refs/pull/7/head", &head]);
        run(&clone, &["git", "checkout", "-q", "main"]);
        run(&clone, &["git", "branch", "-q", "-D", "hive/worker/JOB-a"]);
        TEST_CLONE.with(|d| *d.borrow_mut() = clone.clone());
        let _pin = ClonePin;

        let no_store = |args: &[&str]| {
            crate::commands::register();
            let out = hive_cli::Buffer::default();
            let err = hive_cli::Buffer::default();
            let mut c = hive_cli::Context {
                store: None,
                home: dir.path().join("home").display().to_string(),
                out: Box::new(out.clone()),
                err: Box::new(err.clone()),
                json: false,
                quiet: false,
                color: false,
                agent: String::new(),
                project: "proj".into(),
                session: String::new(),
                now: TEST_NOW.to_string(),
                args: Vec::new(),
            };
            let mut fs = FlagSet::new("review");
            review_flags(&mut fs);
            let args: Vec<String> = args.iter().map(|a| a.to_string()).collect();
            let result = cmd_review(&mut c, &fs, &args).map_err(|e| e.to_string());
            (out.string(), result)
        };

        let (out, result) = no_store(&["checkout", "7"]);
        assert!(result.is_ok(), "{result:?}");
        assert!(out.contains("review/pr-7 at"), "{out}");
        assert!(out.contains("refs/pull/7/head"), "{out}");
        assert_eq!(crate::util::git_branch(&clone), "review/pr-7");
        let at = run(&clone, &["git", "rev-parse", "HEAD"]);
        assert_eq!(at.trim(), head);

        // Run again: the review branch itself is the seeded head now.
        let (out, result) = no_store(&["checkout", "7"]);
        assert!(result.is_ok(), "{result:?}");
        assert!(out.contains("refs/heads/review/pr-7"), "{out}");

        // No seeded head for #8: the error names what is missing.
        let (_, result) = no_store(&["checkout", "8"]);
        let why = result.unwrap_err();
        assert!(why.contains("Cannot check out pull request #8"), "{why}");
        assert!(!why.contains("store is needed"), "{why}");
        assert_eq!(crate::util::git_branch(&clone), "review/pr-7");
    }
}
