//! The proof of a brief in a review (ADR-073, point 5: "the proof of a
//! brief as a list the reviewer checks off").
//!
//! Until now a review read a pull request against its own title and body,
//! which for a task's pull request is the task's title and a list of jobs.
//! What the owner asked, and how the brief said the work would be proved,
//! never reached the reviewer. Here is what closes that:
//!
//! - [`asked_of`] reads what a pull request was asked to do: the brief of
//!   its task (or of its job) and the items of the brief's proof
//!   (`hive_tasks::proof`). `hive review show N` prints both
//!   ([`show_lines`]), and the review job's brief says how to answer
//!   ([`brief_note`]).
//! - A verdict names each item: `--met 1,2`, `--unmet 3`, `--later 4`
//!   ([`named`]). With `review.proof = require` (the default) the
//!   reviewer's `hive review merge` is refused while an item is unnamed or
//!   not met ([`merge_refusal`]); `show` records and refuses nothing. The
//!   owner's own merge is never held.
//! - Once the verdict stands, the items as checked are written as one
//!   `review.proof` event ([`record`]), which the task's lifecycle reads.
//!
//! The daemon's own merges: an approved merge that waited was gated when
//! the reviewer gave its verdict. A pull request that would merge on its
//! green checks after two reviews without a verdict
//! (`review::merge_on_checks`) has no review to check its proof off, so
//! under `require` it goes to the owner instead ([`unchecked_on_checks`]).

use hive_cli::FlagSet;
use hive_tasks::proof::{self, CheckedItem, ProofItem, ProofState};
use rusqlite::OptionalExtension;
use serde_json::json;

use crate::review::OpenPr;

/// `require`: the reviewer's merge names every item of the proof met or to
/// be seen after the merge. `show`: the items are shown and what the review
/// says is recorded, nothing is refused.
pub(crate) const SETTING: &str = "review.proof";

/// Characters of a brief `hive review show` prints; a longer one is cut and
/// the command that prints it whole is named.
const BRIEF_CHARS: usize = 6000;

/// What a pull request was asked to do.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Asked {
    pub number: i64,
    pub url: String,
    /// The task whose work the pull request is; empty for any other.
    pub task: String,
    /// `task TASK-001` or `job job-...`; empty when the pull request names
    /// neither (a branch a session proposed, a pull request Hive did not
    /// open).
    pub of: String,
    pub title: String,
    pub brief: String,
    /// The items of the proof, numbered from 1; empty when no brief names
    /// one.
    pub items: Vec<ProofItem>,
    /// The task's own brief names no proof and the items are its steps'.
    pub from_steps: bool,
}

/// What pull request `number` was asked to do, as the store knows it. A
/// pull request the store does not know, or one that names no task and no
/// job, answers with no brief and no items.
pub(crate) fn asked_of(s: &hive_store::Store, slug: &str, number: i64) -> anyhow::Result<Asked> {
    let conn = s.conn()?;
    let Some((pr, _)) = crate::review::pr_state(&conn, slug, number) else {
        return Ok(Asked {
            number,
            ..Asked::default()
        });
    };
    asked_of_pr(&conn, slug, &pr)
}

fn asked_of_pr(conn: &rusqlite::Connection, slug: &str, pr: &OpenPr) -> anyhow::Result<Asked> {
    let mut asked = Asked {
        number: pr.number,
        url: pr.url.clone(),
        ..Asked::default()
    };
    if !pr.task.is_empty() {
        let row: Option<(String, String)> = conn
            .query_row(
                "SELECT t.title, COALESCE(r.brief, '') FROM tasks t \
                 LEFT JOIN task_revisions r ON r.task_id = t.id AND r.rev = t.current_rev \
                 WHERE t.id = ?1 AND t.project = ?2",
                rusqlite::params![pr.task, slug],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let Some((title, brief)) = row else {
            return Ok(asked);
        };
        let items = proof::task_items(conn, slug, &pr.task, &brief, pr.number)?;
        asked.task = pr.task.clone();
        asked.of = format!("task {}", pr.task);
        asked.title = title;
        asked.brief = brief;
        asked.items = items.items;
        asked.from_steps = items.from_steps;
    } else if !pr.job.is_empty() {
        let row: Option<(String, String)> = conn
            .query_row(
                "SELECT title, brief FROM jobs WHERE id = ?1 AND project = ?2",
                rusqlite::params![pr.job, slug],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let Some((title, brief)) = row else {
            return Ok(asked);
        };
        asked.of = format!("job {}", pr.job);
        asked.title = title;
        asked.items = proof::proof_items(&brief);
        asked.brief = brief;
    }
    Ok(asked)
}

/// The items of the proof of `task` for the pull request that delivers
/// `jobs`: the task's own, else those of the briefs of `jobs`. What the
/// pull request's description lists, read before the pull request has a
/// number. Empty when the store cannot be read: a description without the
/// list is still a description.
pub(crate) fn task_items_for(
    s: &hive_store::Store,
    slug: &str,
    task: &str,
    jobs: &[String],
) -> Vec<ProofItem> {
    let read = || -> anyhow::Result<Vec<ProofItem>> {
        let conn = s.conn()?;
        let brief: Option<String> = conn
            .query_row(
                "SELECT COALESCE(r.brief, '') FROM tasks t \
                 LEFT JOIN task_revisions r ON r.task_id = t.id AND r.rev = t.current_rev \
                 WHERE t.id = ?1 AND t.project = ?2",
                rusqlite::params![task, slug],
                |r| r.get(0),
            )
            .optional()?;
        let own = proof::proof_items(&brief.unwrap_or_default());
        if !own.is_empty() {
            return Ok(own);
        }
        Ok(proof::steps_items(&conn, slug, task, jobs)?.items)
    };
    read().unwrap_or_default()
}

/// What `hive review show` prints of what was asked: the brief, and the
/// proof as a numbered list. Empty when the pull request names no task and
/// no job.
pub(crate) fn show_lines(a: &Asked) -> Vec<String> {
    if a.of.is_empty() {
        return Vec::new();
    }
    let mut out = vec![format!("Asked ({}: {}):", a.of, a.title)];
    let brief = a.brief.trim();
    if brief.is_empty() {
        out.push("  (no brief: the title is all that was asked)".into());
    } else if brief.chars().count() > BRIEF_CHARS {
        let cut: String = brief.chars().take(BRIEF_CHARS).collect();
        out.extend(cut.lines().map(|l| format!("  {l}")));
        out.push(format!(
            "  [cut after {BRIEF_CHARS} characters; {} prints it whole]",
            if a.task.is_empty() {
                "`hive jobs` names the job, and its brief is in the job's own run".to_string()
            } else {
                format!("`hive task show {}`", a.task)
            }
        ));
    } else {
        out.extend(brief.lines().map(|l| format!("  {l}")));
    }
    out.push(String::new());
    if a.items.is_empty() {
        out.push(
            "Proof: the brief names none. Judge the change against what was asked above.".into(),
        );
        return out;
    }
    out.push(format!(
        "Proof{} - {}; say of each in your verdict what you found:",
        if a.from_steps {
            ", from the briefs of the task's steps"
        } else {
            ""
        },
        checks(a.items.len())
    ));
    for item in &a.items {
        out.push(format!("  {}. {}", item.n, item.text));
    }
    out
}

/// The paragraph a review job's brief gets when the pull request's brief
/// names a proof: what to do with the items, and what the merge needs.
pub(crate) fn brief_note(s: &hive_store::Store, a: &Asked) -> Option<String> {
    if a.items.is_empty() {
        return None;
    }
    let n = a.number;
    let rule = if required(s) {
        format!(
            "`hive review merge {n}` is refused while a check is unnamed or not met ({SETTING})"
        )
    } else {
        format!("what you say of each is recorded and shown to the owner ({SETTING} = show)")
    };
    Some(format!(
        "The brief of {} names its proof: {}, which `hive review show {n}` lists by number. Find each one for yourself, in the diff or in the output of `hive review check {n}` (the test it names exists and ran; the command prints what it says), and say what you found in your verdict: `--met 1,2` for checks you saw hold, `--later 3` for one that can only be seen after the merge (a line in the daemon's log, a page on the live site), `--unmet 2` with `hive review changes {n} --note` for one that does not hold. `all` names every one. A check you could not see hold is not met: the worker's word for it is not a proof. {rule}.",
        a.of,
        checks(a.items.len()),
    ))
}

/// Why pull request `number` may not merge on its green checks alone, after
/// two reviews ended without a verdict: its brief names a proof and no
/// review checked it off. `None` when it may: no proof, or `review.proof`
/// is `show`. A store that cannot say what was asked holds the merge too,
/// so the proof is never skipped for a read that failed.
pub(crate) fn unchecked_on_checks(
    s: &hive_store::Store,
    slug: &str,
    number: i64,
) -> Option<String> {
    if !required(s) {
        return None;
    }
    match asked_of(s, slug, number) {
        Ok(a) if a.items.is_empty() => None,
        Ok(a) => Some(format!(
            "the brief of {} names a proof of {} that no review checked off, and green checks do not check it off",
            a.of,
            checks(a.items.len())
        )),
        Err(e) => Some(format!(
            "what its brief asks for could not be read, so its proof could not be checked: {e}"
        )),
    }
}

fn required(s: &hive_store::Store) -> bool {
    s.setting(SETTING, "require").trim() != "show"
}

fn checks(n: usize) -> String {
    if n == 1 {
        "1 check".into()
    } else {
        format!("{n} checks")
    }
}

/// The items as the verdict's flags name them (`--met`, `--unmet`,
/// `--later`). The error is a sentence for the reviewer.
pub(crate) fn named(fs: &FlagSet, items: &[ProofItem]) -> Result<Vec<CheckedItem>, String> {
    let list = |flag: &str| proof::numbers(&crate::commands::str_flag(fs, flag), items.len());
    proof::check_off(items, &list("met")?, &list("unmet")?, &list("later")?)
}

/// Whether the verdict named any item.
pub(crate) fn any_named(checked: &[CheckedItem]) -> bool {
    checked.iter().any(|c| c.state != ProofState::Open)
}

/// Why the reviewer's merge of pull request `number` may not go on, as
/// (what, why, fix); `None` when it may: the proof has no items, every one
/// is met or to be seen after the merge, or `review.proof` is `show`.
pub(crate) fn merge_refusal(
    s: &hive_store::Store,
    number: i64,
    checked: &[CheckedItem],
) -> Option<(String, String, String)> {
    if checked.is_empty() || !required(s) {
        return None;
    }
    let listed = |state: ProofState| -> Vec<String> {
        checked
            .iter()
            .filter(|c| c.state == state)
            .map(|c| format!("{}. {}", c.n, c.text))
            .collect()
    };
    let not_met = listed(ProofState::NotMet);
    if !not_met.is_empty() {
        let numbers = numbers_of(checked, ProofState::NotMet);
        return Some((
            format!("Pull request #{number} has a check of its proof that is not met"),
            not_met.join("; "),
            format!(
                "hive review changes {number} --unmet {numbers} --note \"<the exact fixes>\" sends it back for them; a merge names every check met or to be seen after the merge"
            ),
        ));
    }
    let open = listed(ProofState::Open);
    if open.is_empty() {
        return None;
    }
    Some((
        format!(
            "Pull request #{number}'s proof has {} this verdict does not name",
            checks(open.len())
        ),
        open.join("; "),
        format!(
            "say of each what you found: hive review merge {number} --met 1,2 [--later 3] (met: you saw it hold in the diff or the check's output; later: it can only be seen after the merge; all: every one); one that does not hold is hive review changes {number} --unmet N --note \"<the exact fixes>\""
        ),
    ))
}

fn numbers_of(checked: &[CheckedItem], state: ProofState) -> String {
    proof::in_state(checked, state)
        .iter()
        .map(usize::to_string)
        .collect::<Vec<_>>()
        .join(",")
}

/// The verdict's note with the checks that are not met under it, so the
/// follow-up job (whose brief the note is) and the owner read which part
/// of the proof failed. The note alone when none is.
pub(crate) fn note_with_unmet(note: &str, checked: &[CheckedItem]) -> String {
    let unmet: Vec<String> = checked
        .iter()
        .filter(|c| c.state == ProofState::NotMet)
        .map(|c| format!("- {}. {}", c.n, c.text))
        .collect();
    if unmet.is_empty() {
        return note.to_string();
    }
    format!(
        "{}\n\nNot met, of the proof the brief asks for:\n{}",
        note.trim_end(),
        unmet.join("\n")
    )
}

/// One line on what the verdict said of the proof: `2 of 3 checks met, 1
/// to see after the merge`. Empty when the proof has no items.
pub(crate) fn said(checked: &[CheckedItem]) -> String {
    if checked.is_empty() {
        return String::new();
    }
    let count = |state| proof::in_state(checked, state).len();
    let mut parts = vec![format!(
        "{} of {} met",
        count(ProofState::Met),
        checks(checked.len())
    )];
    for (state, words) in [
        (ProofState::NotMet, "not met"),
        (ProofState::Later, "to see after the merge"),
        (ProofState::Open, "not named"),
    ] {
        if count(state) > 0 {
            parts.push(format!("{} {words}", count(state)));
        }
    }
    parts.join(", ")
}

/// Records what a verdict that stands said of the proof: one
/// `review.proof` event, the newest of which the task's lifecycle shows.
/// Nothing is written for a pull request whose brief names no proof.
pub(crate) fn record(
    s: &hive_store::Store,
    now: &str,
    actor: &str,
    slug: &str,
    asked: &Asked,
    verdict: &str,
    checked: &[CheckedItem],
) {
    if checked.is_empty() {
        return;
    }
    let mut detail = json!({
        "project": slug, "number": asked.number, "url": asked.url,
        "verdict": verdict, proof::PROOF_FIELD: checked,
    });
    if !asked.task.is_empty() {
        detail["task"] = json!(asked.task);
    }
    let job = std::env::var("HIVE_JOB").unwrap_or_default();
    if !job.trim().is_empty() {
        detail["job"] = json!(job.trim());
    }
    if let Ok(conn) = s.conn() {
        crate::util::event_at(&conn, now, actor, proof::PROOF_EVENT, slug, detail);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_helpers::*;
    use crate::test_helpers_daemon::*;

    fn land_pr(s: &hive_store::Store, number: i64, task: &str, job: &str, jobs: &[&str]) {
        let mut d = json!({
            "project": "proj", "number": number, "url": format!("https://github.com/o/r/pull/{number}"),
            "kind": if task.is_empty() { "job" } else { "task" },
            "head": "hive/x", "base": "main", "to": "abc123", "opened": true, "jobs": jobs,
        });
        if !task.is_empty() {
            d["task"] = json!(task);
        }
        if !job.is_empty() {
            d["job"] = json!(job);
        }
        crate::util::event_at(&s.conn().unwrap(), TEST_NOW, "daemon", "land.pr", "proj", d);
    }

    fn job(s: &hive_store::Store, id: &str, source: &str, brief: &str) {
        s.conn()
            .unwrap()
            .execute(
                "INSERT INTO jobs (id, project, kind, title, brief, source, status, created_at) \
                 VALUES (?1, 'proj', 'task', 'The step', ?2, ?3, 'done', ?4)",
                rusqlite::params![id, brief, source, TEST_NOW],
            )
            .unwrap();
    }

    #[test]
    fn a_task_pull_request_is_asked_what_its_brief_says() {
        let _serial = crate::test_helpers::serial();
        let s = new_store();
        let (_proj, _repo, _bare) = push_fixture(&s);
        let brief = "Make the lane fair.\n\nProof:\n- a unit test\n- the check\n";
        let task = hive_tasks::new(&s, "proj", "Fair lane", brief, 0, "human").unwrap();
        land_pr(&s, 7, &task.id, "", &["J1"]);
        let asked = asked_of(&s, "proj", 7).unwrap();
        assert_eq!(asked.of, format!("task {}", task.id));
        assert_eq!(asked.title, "Fair lane");
        assert_eq!(asked.task, task.id);
        assert_eq!(asked.url, "https://github.com/o/r/pull/7");
        assert_eq!(
            asked
                .items
                .iter()
                .map(|i| i.text.as_str())
                .collect::<Vec<_>>(),
            ["a unit test", "the check"]
        );
        assert!(!asked.from_steps);
        let shown = show_lines(&asked).join("\n");
        assert!(
            shown.contains(&format!("Asked (task {}: Fair lane):", task.id)),
            "{shown}"
        );
        assert!(shown.contains("  Make the lane fair."), "{shown}");
        assert!(
            shown.contains("Proof - 2 checks; say of each in your verdict what you found:"),
            "{shown}"
        );
        assert!(
            shown.contains("  1. a unit test\n  2. the check"),
            "{shown}"
        );
        let note = brief_note(&s, &asked).unwrap();
        assert!(note.contains("names its proof: 2 checks"), "{note}");
        assert!(note.contains("`hive review merge 7` is refused"), "{note}");
        set_setting(&s, SETTING, "show");
        let note = brief_note(&s, &asked).unwrap();
        assert!(note.contains("review.proof = show"), "{note}");
        assert!(!note.contains("is refused"), "{note}");
    }

    #[test]
    fn a_task_whose_brief_names_no_proof_takes_its_steps() {
        let _serial = crate::test_helpers::serial();
        let s = new_store();
        let (_proj, _repo, _bare) = push_fixture(&s);
        let task = hive_tasks::new(&s, "proj", "Fair lane", "Make it fair.", 0, "human").unwrap();
        job(
            &s,
            "J1",
            &format!("task:{}", task.id),
            "Do a.\n\nProof: a test for a",
        );
        job(
            &s,
            "J2",
            &format!("task:{}:b", task.id),
            "Do b.\n\nProof: a test for b",
        );
        // The pull request delivers J2 alone: its items are the proof.
        land_pr(&s, 7, &task.id, "", &["J2"]);
        let asked = asked_of(&s, "proj", 7).unwrap();
        assert!(asked.from_steps);
        assert_eq!(asked.items.len(), 1);
        assert_eq!(asked.items[0].text, "a test for b");
        let shown = show_lines(&asked).join("\n");
        assert!(
            shown.contains("Proof, from the briefs of the task's steps - 1 check;"),
            "{shown}"
        );
        // Before the pull request has a number, the description reads the
        // steps it is about to deliver.
        let items = task_items_for(&s, "proj", &task.id, &["J1".to_string(), "J2".to_string()]);
        assert_eq!(
            items.iter().map(|i| i.text.as_str()).collect::<Vec<_>>(),
            ["a test for a", "a test for b"]
        );
    }

    #[test]
    fn a_job_pull_request_is_asked_what_its_job_says_and_others_nothing() {
        let _serial = crate::test_helpers::serial();
        let s = new_store();
        let (_proj, _repo, _bare) = push_fixture(&s);
        job(
            &s,
            "J9",
            "lead-idle:proj:1",
            "Tidy it.\n\nDone when: clippy is clean",
        );
        land_pr(&s, 8, "", "J9", &["J9"]);
        let asked = asked_of(&s, "proj", 8).unwrap();
        assert_eq!(asked.of, "job J9");
        assert_eq!(asked.title, "The step");
        assert_eq!(asked.task, "");
        assert_eq!(asked.items.len(), 1);
        assert_eq!(asked.items[0].text, "clippy is clean");
        // A pull request the store does not know, a task that is gone and a
        // job with no proof: nothing to check off, and nothing refused.
        assert_eq!(
            asked_of(&s, "proj", 99).unwrap(),
            Asked {
                number: 99,
                ..Asked::default()
            }
        );
        land_pr(&s, 10, "TASK-404", "", &[]);
        let gone = asked_of(&s, "proj", 10).unwrap();
        assert!(gone.of.is_empty() && gone.items.is_empty(), "{gone:?}");
        assert!(show_lines(&gone).is_empty());
        job(&s, "J10", "lead-idle:proj:2", "Tidy it.");
        land_pr(&s, 11, "", "J10", &["J10"]);
        let plain = asked_of(&s, "proj", 11).unwrap();
        assert!(plain.items.is_empty());
        assert!(brief_note(&s, &plain).is_none());
        assert!(
            show_lines(&plain)
                .join("\n")
                .contains("Proof: the brief names none."),
        );
        assert_eq!(merge_refusal(&s, 11, &[]), None);
    }

    #[test]
    fn a_long_brief_is_cut_and_names_where_it_is_whole() {
        let asked = Asked {
            number: 7,
            task: "TASK-001".into(),
            of: "task TASK-001".into(),
            title: "Long".into(),
            brief: "x".repeat(BRIEF_CHARS + 10),
            ..Asked::default()
        };
        let shown = show_lines(&asked).join("\n");
        assert!(
            shown
                .contains("[cut after 6000 characters; `hive task show TASK-001` prints it whole]"),
            "{}",
            &shown[shown.len() - 200..]
        );
        let empty = Asked {
            of: "job J1".into(),
            ..Asked::default()
        };
        assert!(
            show_lines(&empty)
                .join("\n")
                .contains("(no brief: the title is all that was asked)")
        );
    }

    fn checked(states: &[ProofState]) -> Vec<CheckedItem> {
        states
            .iter()
            .enumerate()
            .map(|(k, state)| CheckedItem {
                n: k + 1,
                text: format!("check {}", k + 1),
                state: *state,
            })
            .collect()
    }

    #[test]
    fn a_merge_names_every_check_met_or_later() {
        use ProofState::{Later, Met, NotMet, Open};
        let _serial = crate::test_helpers::serial();
        let s = new_store();
        assert_eq!(merge_refusal(&s, 7, &checked(&[Met, Later])), None);
        let (what, why, fix) = merge_refusal(&s, 7, &checked(&[Met, Open, Open])).unwrap();
        assert_eq!(
            what,
            "Pull request #7's proof has 2 checks this verdict does not name"
        );
        assert_eq!(why, "2. check 2; 3. check 3");
        assert!(
            fix.contains("hive review merge 7 --met 1,2 [--later 3]"),
            "{fix}"
        );
        // One that is not met is said first: it is the verdict that is wrong.
        let (what, why, fix) = merge_refusal(&s, 7, &checked(&[Open, NotMet])).unwrap();
        assert_eq!(
            what,
            "Pull request #7 has a check of its proof that is not met"
        );
        assert_eq!(why, "2. check 2");
        assert!(
            fix.starts_with("hive review changes 7 --unmet 2 --note"),
            "{fix}"
        );
        // `show` refuses nothing.
        set_setting(&s, SETTING, "show");
        assert_eq!(merge_refusal(&s, 7, &checked(&[Open, NotMet])), None);
    }

    #[test]
    fn what_a_verdict_said_reads_as_one_line_and_goes_into_the_note() {
        use ProofState::{Later, Met, NotMet, Open};
        assert_eq!(said(&[]), "");
        assert_eq!(said(&checked(&[Met])), "1 of 1 check met");
        assert_eq!(
            said(&checked(&[Met, Met, Later])),
            "2 of 3 checks met, 1 to see after the merge"
        );
        assert_eq!(
            said(&checked(&[Met, NotMet, Open])),
            "1 of 3 checks met, 1 not met, 1 not named"
        );
        assert!(any_named(&checked(&[Open, Later])));
        assert!(!any_named(&checked(&[Open, Open])));
        assert_eq!(
            note_with_unmet("Fix the test.\n", &checked(&[Met, NotMet, NotMet])),
            "Fix the test.\n\nNot met, of the proof the brief asks for:\n- 2. check 2\n- 3. check 3"
        );
        assert_eq!(
            note_with_unmet("Fix it.", &checked(&[Met, Open])),
            "Fix it."
        );
    }

    #[test]
    fn a_verdict_that_stands_records_the_checked_items() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        // The store's fixture clears HIVE_JOB, so the job is named after it.
        let s = new_store();
        let _job = hive_testutil::setenv("HIVE_JOB", "job-review-1");
        let asked = Asked {
            number: 7,
            url: "https://github.com/o/r/pull/7".into(),
            task: "TASK-001".into(),
            ..Asked::default()
        };
        // No proof, no event.
        record(
            &s,
            TEST_NOW,
            "reviewer-1",
            "proj",
            &asked,
            proof::VERDICT_MERGE,
            &[],
        );
        let list = checked(&[ProofState::Met, ProofState::Later]);
        record(
            &s,
            TEST_NOW,
            "reviewer-1",
            "proj",
            &asked,
            proof::VERDICT_MERGE,
            &list,
        );
        let conn = s.conn().unwrap();
        let got = proof::proof_event(&conn, "proj", 7).unwrap().unwrap();
        assert_eq!(got.actor, "reviewer-1");
        let detail: serde_json::Value = serde_json::from_str(&got.detail).unwrap();
        assert_eq!(detail["verdict"], "merge");
        assert_eq!(detail["task"], "TASK-001");
        assert_eq!(detail["job"], "job-review-1");
        assert_eq!(detail["url"], "https://github.com/o/r/pull/7");
        assert_eq!(proof::checked_of(&got.detail), list);
    }
}
