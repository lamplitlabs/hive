//! The proof a brief asks for, as a list the reviewer checks off (ADR-073,
//! point 5, "The proof of a brief as a list the reviewer checks off").
//!
//! A brief says how its work is proved in a part of its own: a line that
//! starts with `Proof:`, `Proved by:`, `How it is proved:`, `Done when:` or
//! `Acceptance:` (any case; a markdown heading, bold or a list mark around
//! it is fine, and so is a period for the colon: `PROOF. The check
//! passes.`), and what follows it. [`proof_items`] reads that part into
//! numbered items: each list line of it is one item, and a part written as
//! one paragraph is one item. It is pure, so every shape a brief takes is
//! tested without a store.
//!
//! The owner types a sentence and the lead turns it into steps, so a task's
//! own brief often names no proof while its steps' briefs do: a task's
//! proof is its own items, else its steps' ([`task_items`]).
//!
//! A review names each item in its verdict ([`check_off`]): met, not met,
//! or to be seen only after the merge. The verdict command writes the items
//! as checked in one [`PROOF_EVENT`] just before the verdict itself, under
//! [`PROOF_FIELD`]; [`checked_of`] reads them back, and [`task_proof`] is
//! what a task's lifecycle shows of them.

use serde::{Deserialize, Serialize};

/// One check of a brief's proof part, numbered from 1 in the order the
/// brief names them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ProofItem {
    pub n: usize,
    pub text: String,
}

/// What a review said of one item.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProofState {
    /// No verdict named it yet.
    #[default]
    Open,
    Met,
    NotMet,
    /// It can only be seen after the merge (a line in the daemon's log, a
    /// page on the live site).
    Later,
}

impl ProofState {
    pub fn as_str(self) -> &'static str {
        match self {
            ProofState::Open => "open",
            ProofState::Met => "met",
            ProofState::NotMet => "not_met",
            ProofState::Later => "later",
        }
    }
}

/// One item as a review left it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckedItem {
    pub n: usize,
    pub text: String,
    #[serde(default)]
    pub state: ProofState,
}

/// The field of a verdict event's detail that holds the checked items.
pub const PROOF_FIELD: &str = "proof";

/// The event a verdict command writes just before its verdict, when the
/// pull request's brief names a proof: subject the project, detail
/// `{project, number, url, verdict, proof}` (and `task` or `job`), with
/// `verdict` one of [`VERDICT_MERGE`], [`VERDICT_CHANGES`],
/// [`VERDICT_OWNER`]. An event of its own, so the verdict events and
/// everything that reads them stay as they are.
pub const PROOF_EVENT: &str = "review.proof";

/// The reviewer said merge (`hive review merge`).
pub const VERDICT_MERGE: &str = "merge";
/// The reviewer asked for changes (`hive review changes`).
pub const VERDICT_CHANGES: &str = "changes";
/// The reviewer handed the pull request to the owner (`hive review owner`).
pub const VERDICT_OWNER: &str = "owner";

/// A task's proof as its last review left it: what the lifecycle of the
/// task shows in its Review phase.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TaskProof {
    pub items: Vec<CheckedItem>,
    /// The pull request the items were checked on; 0 while no review named
    /// any of them.
    pub number: i64,
    /// `merged` once the pull request has merged; before that `approved`
    /// (the reviewer said merge), `changes` or `owner` (handed over). Empty
    /// while no review named an item.
    pub verdict: String,
    /// The reviewer, and when it gave the verdict.
    pub by: String,
    pub at: String,
}

/// The newest [`PROOF_EVENT`] of a pull request, as [`task_proof`] takes it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProofEvent {
    pub at: String,
    pub actor: String,
    pub detail: String,
}

/// What a task's lifecycle shows of its proof: `items` (the task's, from
/// [`task_items`]), each in the state the review `checked` left it. `None`
/// when there are no items. An item counts as checked only when the review
/// saw the same text under the same number, so a brief amended after its
/// review shows the changed items as open again; a review none of whose
/// items is still asked for counts as no review, and so does one that
/// named none of them. `merged` says whether the pull request has merged
/// since.
pub fn task_proof(
    items: &[ProofItem],
    checked: Option<&ProofEvent>,
    merged: bool,
) -> Option<TaskProof> {
    if items.is_empty() {
        return None;
    }
    let seen = checked.map(|e| checked_of(&e.detail)).unwrap_or_default();
    let state_of = |item: &ProofItem| {
        seen.iter()
            .find(|c| c.n == item.n && c.text == item.text)
            .map(|c| c.state)
    };
    // A review that named no check (`review.proof = show` lets one merge
    // that way) checked nothing off: it counts as no review.
    let reviewed = items
        .iter()
        .any(|i| state_of(i).is_some_and(|s| s != ProofState::Open));
    let items = items
        .iter()
        .map(|i| CheckedItem {
            n: i.n,
            text: i.text.clone(),
            state: state_of(i).unwrap_or_default(),
        })
        .collect();
    let Some(event) = checked.filter(|_| reviewed) else {
        return Some(TaskProof {
            items,
            number: 0,
            verdict: String::new(),
            by: String::new(),
            at: String::new(),
        });
    };
    let detail: serde_json::Value = serde_json::from_str(&event.detail).unwrap_or_default();
    // Once the pull request has merged, the line says who checked the items
    // and the states say what they found, whichever verdict that was.
    let verdict = match detail["verdict"].as_str().unwrap_or_default() {
        _ if merged => "merged",
        VERDICT_MERGE => "approved",
        VERDICT_CHANGES => "changes",
        VERDICT_OWNER => "owner",
        _ => "",
    };
    Some(TaskProof {
        items,
        number: detail["number"].as_i64().unwrap_or(0),
        verdict: verdict.to_string(),
        by: event.actor.clone(),
        at: event.at.clone(),
    })
}

/// The proof a task's pull request is checked against.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TaskItems {
    pub items: Vec<ProofItem>,
    /// The task's own brief names no proof: the items are those of its
    /// steps' briefs, as the lead wrote them when it planned the task.
    pub from_steps: bool,
}

/// The items of several briefs as one list, numbered across them in order.
pub fn items_of_briefs<'a>(briefs: impl IntoIterator<Item = &'a str>) -> Vec<ProofItem> {
    briefs
        .into_iter()
        .flat_map(proof_items)
        .enumerate()
        .map(|(k, item)| ProofItem {
            n: k + 1,
            text: item.text,
        })
        .collect()
}

/// The proof of task `task_id`: the items of its own `brief`, and when
/// that names none, the items of its steps' briefs (the owner types a
/// sentence; the lead turns it into steps that each say how they are
/// proved). The steps are the jobs pull request `number` delivers (the
/// `jobs` of its newest `land.pr`), or every step of the task that was not
/// cancelled while there is no pull request (`number` 0). The review and
/// the task's lifecycle both read the items here, so both number them
/// alike.
pub fn task_items(
    conn: &rusqlite::Connection,
    project: &str,
    task_id: &str,
    brief: &str,
    number: i64,
) -> anyhow::Result<TaskItems> {
    let own = proof_items(brief);
    if !own.is_empty() {
        return Ok(TaskItems {
            items: own,
            from_steps: false,
        });
    }
    let delivered = delivered_jobs(conn, project, number)?;
    steps_items(conn, project, task_id, &delivered)
}

/// The items of a task's steps' briefs: those of `jobs` when it names any
/// (the steps a pull request delivers), else of every step of the task that
/// was not cancelled.
pub fn steps_items(
    conn: &rusqlite::Connection,
    project: &str,
    task_id: &str,
    jobs: &[String],
) -> anyhow::Result<TaskItems> {
    let delivered = jobs;
    let briefs: Vec<String> = if delivered.is_empty() {
        let source = format!("task:{task_id}");
        conn.prepare(
            "SELECT brief FROM jobs WHERE project = ?1 AND kind != 'lead' AND status != 'cancelled' \
             AND (source = ?2 OR (source >= ?2 || ':' AND source < ?2 || ';')) \
             ORDER BY created_at, id",
        )?
        .query_map(rusqlite::params![project, source], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?
    } else {
        conn.prepare(
            "SELECT brief FROM jobs WHERE project = ?1 \
             AND id IN (SELECT value FROM json_each(?2)) ORDER BY created_at, id",
        )?
        .query_map(
            rusqlite::params![project, serde_json::to_string(delivered)?],
            |r| r.get(0),
        )?
        .collect::<rusqlite::Result<_>>()?
    };
    Ok(TaskItems {
        items: items_of_briefs(briefs.iter().map(String::as_str)),
        from_steps: true,
    })
}

/// The jobs pull request `number` of `project` delivers, as its newest
/// `land.pr` names them; empty when there is none.
fn delivered_jobs(
    conn: &rusqlite::Connection,
    project: &str,
    number: i64,
) -> anyhow::Result<Vec<String>> {
    use rusqlite::OptionalExtension;
    if number <= 0 {
        return Ok(Vec::new());
    }
    let detail: Option<String> = conn
        .query_row(
            "SELECT detail FROM events WHERE action = 'land.pr' AND subject = ?1 \
             AND json_valid(detail) AND json_extract(detail, '$.number') = ?2 \
             ORDER BY seq DESC LIMIT 1",
            rusqlite::params![project, number],
            |r| r.get(0),
        )
        .optional()?;
    let detail: serde_json::Value = detail
        .and_then(|d| serde_json::from_str(&d).ok())
        .unwrap_or_default();
    Ok(detail["jobs"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|j| j.as_str().map(str::to_string))
        .collect())
}

/// Read the review from the same task-scoped trail as its receipt. Unlike
/// a separate number lookup this respects identity and opening boundaries.
pub(crate) fn latest_review(events: &[crate::LandEvent]) -> Option<ProofEvent> {
    events
        .iter()
        .rev()
        .find(|e| e.action == PROOF_EVENT)
        .map(|e| ProofEvent {
            at: e.at.clone(),
            actor: e.actor.clone(),
            detail: e.detail.clone(),
        })
}

/// The newest [`PROOF_EVENT`] of pull request `number` of `project`; `None`
/// when no review checked its proof off. The `(action, subject, seq)` index
/// serves it.
pub fn proof_event(
    conn: &rusqlite::Connection,
    project: &str,
    number: i64,
) -> anyhow::Result<Option<ProofEvent>> {
    use rusqlite::OptionalExtension;
    if number <= 0 {
        return Ok(None);
    }
    Ok(conn
        .query_row(
            "SELECT at, actor, detail FROM events WHERE action = ?1 AND subject = ?2 \
             AND json_valid(detail) AND json_extract(detail, '$.number') = ?3 \
             ORDER BY seq DESC LIMIT 1",
            rusqlite::params![PROOF_EVENT, project, number],
            |r| {
                Ok(ProofEvent {
                    at: r.get(0)?,
                    actor: r.get(1)?,
                    detail: r.get(2)?,
                })
            },
        )
        .optional()?)
}

/// The item numbers a verdict's flag names: `1,3`, `1 3`, or `all` for
/// every one of `count` items. Empty for an empty list. The error is a
/// sentence for the reviewer.
pub fn numbers(list: &str, count: usize) -> Result<Vec<usize>, String> {
    let list = list.trim();
    if list.eq_ignore_ascii_case("all") {
        return Ok((1..=count).collect());
    }
    let mut out = Vec::new();
    for word in list.split(|c: char| c == ',' || c.is_whitespace()) {
        if word.is_empty() {
            continue;
        }
        let n: usize = word
            .parse()
            .map_err(|_| format!("{word:?} is not an item number: write 1,2 or all"))?;
        if !out.contains(&n) {
            out.push(n);
        }
    }
    Ok(out)
}

/// The items as a verdict names them: every item of the proof, each `met`,
/// `not_met`, `later`, or still `open` when the verdict left it out. The
/// error is a sentence for the reviewer: a number that names no item, or
/// one named in two ways.
pub fn check_off(
    items: &[ProofItem],
    met: &[usize],
    not_met: &[usize],
    later: &[usize],
) -> Result<Vec<CheckedItem>, String> {
    let named = [
        (met, ProofState::Met),
        (not_met, ProofState::NotMet),
        (later, ProofState::Later),
    ];
    for (list, _) in &named {
        if let Some(n) = list.iter().find(|n| !items.iter().any(|i| i.n == **n)) {
            return Err(match items.len() {
                0 => format!("the brief names no proof, so there is no item {n} to check off"),
                1 => format!("the proof has 1 item; {n} names none"),
                count => format!("the proof has {count} items; {n} names none"),
            });
        }
    }
    items
        .iter()
        .map(|item| {
            let said: Vec<ProofState> = named
                .iter()
                .filter(|(list, _)| list.contains(&item.n))
                .map(|(_, state)| *state)
                .collect();
            if said.len() > 1 {
                return Err(format!(
                    "item {} is named in two ways: it is met, not met or to be seen after the merge",
                    item.n
                ));
            }
            Ok(CheckedItem {
                n: item.n,
                text: item.text.clone(),
                state: said.first().copied().unwrap_or_default(),
            })
        })
        .collect()
}

/// The numbers of the items in `state`.
pub fn in_state(checked: &[CheckedItem], state: ProofState) -> Vec<usize> {
    checked
        .iter()
        .filter(|c| c.state == state)
        .map(|c| c.n)
        .collect()
}

/// The checked items a verdict event's detail carries; empty when it
/// carries none (a verdict from before the checklist, a pull request whose
/// brief names no proof).
pub fn checked_of(detail: &str) -> Vec<CheckedItem> {
    serde_json::from_str::<serde_json::Value>(detail)
        .ok()
        .and_then(|d| d.get(PROOF_FIELD).cloned())
        .and_then(|p| serde_json::from_value(p).ok())
        .unwrap_or_default()
}

/// The words that open a proof part, lowercase. A longer one stands before
/// the shorter one it starts with.
const LABELS: [&str; 5] = [
    "how it is proved",
    "proved by",
    "proof",
    "done when",
    "acceptance",
];

/// Characters a label line may carry between its label and its colon
/// (`Acceptance criteria:`, `Proof (run these):`).
const LABEL_TAIL_CHARS: usize = 30;

/// Characters of one item; a longer one is cut and ends in `…`.
const ITEM_CHARS: usize = 600;

/// The items of the proof parts of `brief`, in order, numbered from 1.
/// Empty when the brief names no proof.
pub fn proof_items(brief: &str) -> Vec<ProofItem> {
    let lines: Vec<&str> = brief.lines().collect();
    let mut texts: Vec<String> = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let Some(first) = opens(lines[i]) else {
            i += 1;
            continue;
        };
        i += 1;
        // What stands before the first list line, and the list lines with
        // the lines that continue them.
        let mut intro: Vec<&str> = Vec::new();
        let mut items: Vec<Vec<&str>> = Vec::new();
        let mut list_indent = 0;
        if !first.is_empty() {
            intro.push(first);
        }
        while i < lines.len() {
            let line = lines[i];
            if line.trim().is_empty() {
                // A blank line ends the part, except inside a list written
                // with blank lines between its items, and after a label
                // line that stands alone above its list.
                let next = lines[i + 1..].iter().find(|l| !l.trim().is_empty());
                let list_follows =
                    next.is_some_and(|l| list_text(l).is_some() && opens(l).is_none());
                if list_follows && (!items.is_empty() || intro.is_empty()) {
                    i += 1;
                    continue;
                }
                break;
            }
            if opens(line).is_some() || line.trim_start().starts_with('#') {
                break;
            }
            let indent = line.len() - line.trim_start().len();
            match list_text(line) {
                // A list line indented under an item belongs to that item.
                Some(_) if !items.is_empty() && indent > list_indent + 1 => {
                    if let Some(item) = items.last_mut() {
                        item.push(line);
                    }
                }
                Some(text) => {
                    if items.is_empty() {
                        list_indent = indent;
                    }
                    items.push(vec![text]);
                }
                None => match items.last_mut() {
                    Some(item) => item.push(line),
                    None => intro.push(line),
                },
            }
            i += 1;
        }
        if items.is_empty() {
            texts.push(item_text(&intro));
        } else {
            texts.extend(items.iter().map(|item| item_text(item)));
        }
    }
    texts
        .into_iter()
        .filter(|t| !t.is_empty())
        .enumerate()
        .map(|(k, text)| ProofItem { n: k + 1, text })
        .collect()
}

/// For a line that opens a proof part, the text after its colon (empty when
/// the line holds the label alone); `None` for any other line.
fn opens(line: &str) -> Option<&str> {
    let t = line.trim_start();
    let heading = t.starts_with('#');
    let t = t.trim_start_matches('#').trim_start();
    let t = list_text(t).unwrap_or(t);
    let t = t.strip_prefix("**").unwrap_or(t);
    // ASCII lowercase keeps every byte offset of `t`.
    let lower = t.to_ascii_lowercase();
    let label = LABELS.iter().find(|l| lower.starts_with(**l))?;
    let after = &t[label.len()..];
    // The label is a word of its own: `Proofread: ...` opens nothing.
    if after.chars().next().is_some_and(char::is_alphanumeric) {
        return None;
    }
    // `PROOF. The record is accepted by the owner. ...`: a label closed by
    // a period, as some briefs write it. `Proof.md` opens nothing.
    let bare = after.strip_prefix("**").unwrap_or(after);
    if let Some(rest) = bare.strip_prefix('.') {
        let rest = rest.strip_prefix("**").unwrap_or(rest);
        if rest.is_empty() || rest.starts_with(char::is_whitespace) {
            return Some(rest.trim());
        }
    }
    match after.find(':') {
        Some(colon) if label_tail(&after[..colon]) => {
            let rest = after[colon + 1..].trim_start();
            Some(rest.strip_prefix("**").unwrap_or(rest).trim())
        }
        // `## Proof`, a heading with no colon.
        None if heading && after.trim().trim_end_matches('*').trim().is_empty() => Some(""),
        _ => None,
    }
}

/// Whether `tail`, what a line carries between its label and its colon, is
/// still the label's: nothing, bold marks, or a few words set off from it
/// (`Acceptance criteria`, `Proof (run these)`, `Proved by, on the mock`).
/// `Proof.md lists the checks:` and `Proof of concept:` open nothing.
fn label_tail(tail: &str) -> bool {
    let tail = tail.strip_prefix("**").unwrap_or(tail);
    if tail.chars().count() > LABEL_TAIL_CHARS {
        return false;
    }
    let set_off = tail.is_empty() || tail.starts_with([' ', '\t', ',', '(']);
    set_off && !tail.trim_start().to_ascii_lowercase().starts_with("of ")
}

/// The text of a list line after its mark (`- `, `* `, `+ `, `1. `, `1) `);
/// `None` for any other line.
fn list_text(line: &str) -> Option<&str> {
    let t = line.trim_start();
    for mark in ["- ", "* ", "+ "] {
        if let Some(rest) = t.strip_prefix(mark) {
            return Some(rest);
        }
    }
    let digits = t.bytes().take_while(u8::is_ascii_digit).count();
    if (1..=3).contains(&digits) {
        let rest = &t[digits..];
        return rest.strip_prefix(". ").or_else(|| rest.strip_prefix(") "));
    }
    None
}

/// One item's lines as one line: whitespace folded, a markdown checkbox
/// dropped, cut at [`ITEM_CHARS`].
fn item_text(lines: &[&str]) -> String {
    let joined = lines
        .iter()
        .flat_map(|l| l.split_whitespace())
        .collect::<Vec<_>>()
        .join(" ");
    let text = ["[ ] ", "[x] ", "[X] "]
        .iter()
        .find_map(|b| joined.strip_prefix(b))
        .unwrap_or(&joined)
        .trim();
    if text.chars().count() <= ITEM_CHARS {
        return text.to_string();
    }
    let cut: String = text.chars().take(ITEM_CHARS - 1).collect();
    format!("{}…", cut.trim_end())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(brief: &str) -> Vec<String> {
        proof_items(brief).into_iter().map(|i| i.text).collect()
    }

    #[test]
    fn a_brief_without_a_proof_part_has_no_items() {
        assert!(proof_items("").is_empty());
        assert!(proof_items("Fix the flaky test.\n\nIt fails one run in five.").is_empty());
        // The word alone, in a sentence or as part of another word, opens
        // nothing.
        assert!(proof_items("The proof is in the pudding.").is_empty());
        assert!(proof_items("Proofread: the README, twice.").is_empty());
        assert!(proof_items("Proof.md lists the checks: none yet.").is_empty());
        assert!(proof_items("Proof of concept: the spike in /tmp.").is_empty());
        assert!(proof_items("Proof-reading: twice.").is_empty());
        assert!(proof_items("Proof").is_empty());
    }

    #[test]
    fn a_proof_written_as_one_paragraph_is_one_item() {
        let brief = "What to change: the lane picks fairly.\n\n\
                     Proof: a unit test beside the old one. Two projects, and\n\
                     within two picks \"z\" must be served. Run the project's verify.\n\n\
                     Planning note. Start from main.";
        assert_eq!(
            texts(brief),
            [
                "a unit test beside the old one. Two projects, and within two picks \"z\" must be served. Run the project's verify."
            ]
        );
        assert_eq!(proof_items(brief)[0].n, 1);
    }

    #[test]
    fn each_list_line_is_one_item_numbered_in_order() {
        let brief = "Proof:\n\
                     - a test that fails on main today\n\
                     \x20 and passes with the change\n\
                     - the project's check\n\
                     \x20   - on macOS and on Linux\n\
                     - [ ] a before/after report\n\n\
                     Leave the settings alone.";
        let items = proof_items(brief);
        assert_eq!(
            items.iter().map(|i| i.n).collect::<Vec<_>>(),
            [1, 2, 3],
            "{items:?}"
        );
        assert_eq!(
            items.iter().map(|i| i.text.as_str()).collect::<Vec<_>>(),
            [
                "a test that fails on main today and passes with the change",
                "the project's check - on macOS and on Linux",
                "a before/after report",
            ]
        );
    }

    /// A label closed by a period keeps the whole sentence after it, a
    /// colon further on included (two briefs of November read this way).
    #[test]
    fn a_label_closed_by_a_period_keeps_what_follows_whole() {
        assert_eq!(
            texts("PROOF. Tests: drafting yields a proposal; a dismissal suppresses a re-draft."),
            ["Tests: drafting yields a proposal; a dismissal suppresses a re-draft."]
        );
        assert_eq!(
            texts("Proof. The project's check; tests for 2, 3 and 4."),
            ["The project's check; tests for 2, 3 and 4."]
        );
    }

    /// The example brief of `docs/how-to/tasks.md`: its `Done when:` list
    /// is the proof, and the `Leave alone:` list after it is not.
    #[test]
    fn the_how_to_guides_example_brief_reads_as_two_checks() {
        let brief = "Limit each API key to 600 requests a minute on the public API (`/v1/*`).\n\
                     One client's runaway script slowed the API for everyone last week.\n\n\
                     Done when:\n\
                     - a key over the limit gets HTTP 429 with a `Retry-After` header;\n\
                     - `npm test` passes, with a new test that proves the limit.\n\n\
                     Leave alone:\n\
                     - the admin API under `/admin`;\n\
                     - the format of every existing response.\n";
        assert_eq!(
            texts(brief),
            [
                "a key over the limit gets HTTP 429 with a `Retry-After` header;",
                "`npm test` passes, with a new test that proves the limit.",
            ]
        );
    }

    #[test]
    fn a_numbered_list_and_a_loose_list_read_the_same() {
        assert_eq!(
            texts("Done when:\n1. the route answers 200\n2) the page shows the number\n"),
            ["the route answers 200", "the page shows the number"]
        );
        // Blank lines between the items, and between the label and its list.
        assert_eq!(
            texts("Proof:\n\n- one\n\n- two\n\nAfter the list, prose."),
            ["one", "two"]
        );
    }

    #[test]
    fn every_label_opens_a_part_in_any_dress() {
        for (brief, want) in [
            ("Proved by: the hub test", "the hub test"),
            ("How it is proved: the hub test", "the hub test"),
            ("done when: the hub test", "the hub test"),
            ("Acceptance criteria: the hub test", "the hub test"),
            ("**Proof:** the hub test", "the hub test"),
            ("**Proof**: the hub test", "the hub test"),
            ("## Proof\nthe hub test", "the hub test"),
            ("### Proof:\nthe hub test", "the hub test"),
            ("- Proof: the hub test", "the hub test"),
            ("  PROOF (run it): the hub test", "the hub test"),
            (
                "Proved by, on the mock at both sizes: the hub test",
                "the hub test",
            ),
            ("PROOF. the hub test", "the hub test"),
            ("**Proof.** the hub test", "the hub test"),
            ("Proof.\nthe hub test", "the hub test"),
        ] {
            assert_eq!(texts(brief), [want], "{brief:?}");
        }
    }

    #[test]
    fn a_paragraph_before_the_list_is_not_an_item() {
        assert_eq!(
            texts("Proof: all of these pass.\n- the unit test\n- the check\n"),
            ["the unit test", "the check"]
        );
        // A list after a blank line does not belong to a proof that was a
        // full paragraph: it is the brief's next part.
        assert_eq!(
            texts("Proof: tests for 1, 2 and 3.\n\n1. the first change\n2. the second\n"),
            ["tests for 1, 2 and 3."]
        );
    }

    #[test]
    fn a_part_ends_at_a_heading_and_at_the_next_label() {
        assert_eq!(
            texts("Proof: the unit test\n## Notes\n- not a check\n"),
            ["the unit test"]
        );
        // Two parts: their items are numbered across both.
        let items = proof_items("Proof: the unit test\nDone when: the page shows it\n");
        assert_eq!(
            items,
            [
                ProofItem {
                    n: 1,
                    text: "the unit test".into()
                },
                ProofItem {
                    n: 2,
                    text: "the page shows it".into()
                },
            ]
        );
    }

    #[test]
    fn a_verdict_names_each_item() {
        let items = proof_items("Proof:\n- a test\n- the check\n- the log line after the merge\n");
        let checked = check_off(&items, &[1, 2], &[], &[3]).unwrap();
        assert_eq!(
            checked.iter().map(|c| c.state).collect::<Vec<_>>(),
            [ProofState::Met, ProofState::Met, ProofState::Later]
        );
        assert_eq!(checked[2].text, "the log line after the merge");
        // An item the verdict left out stays open.
        let checked = check_off(&items, &[1], &[2], &[]).unwrap();
        assert_eq!(in_state(&checked, ProofState::Open), [3]);
        assert_eq!(in_state(&checked, ProofState::NotMet), [2]);
        assert_eq!(in_state(&checked, ProofState::Met), [1]);
    }

    #[test]
    fn a_verdict_that_names_an_item_wrongly_is_refused_in_words() {
        let items = proof_items("Proof:\n- a test\n- the check\n");
        assert_eq!(
            check_off(&items, &[3], &[], &[]).unwrap_err(),
            "the proof has 2 items; 3 names none"
        );
        assert_eq!(
            check_off(&items, &[1], &[1], &[]).unwrap_err(),
            "item 1 is named in two ways: it is met, not met or to be seen after the merge"
        );
        assert_eq!(
            check_off(&[], &[1], &[], &[]).unwrap_err(),
            "the brief names no proof, so there is no item 1 to check off"
        );
        assert_eq!(
            check_off(&items[..1], &[], &[], &[2]).unwrap_err(),
            "the proof has 1 item; 2 names none"
        );
        // Nothing named is not an error: every item stays open.
        assert_eq!(
            in_state(&check_off(&items, &[], &[], &[]).unwrap(), ProofState::Open),
            [1, 2]
        );
    }

    #[test]
    fn item_numbers_read_from_a_flag() {
        assert_eq!(numbers("1,3", 3).unwrap(), [1, 3]);
        assert_eq!(numbers(" 2 , 1 1 ", 3).unwrap(), [2, 1]);
        assert_eq!(numbers("all", 3).unwrap(), [1, 2, 3]);
        assert_eq!(numbers("ALL", 0).unwrap(), Vec::<usize>::new());
        assert_eq!(numbers("", 3).unwrap(), Vec::<usize>::new());
        assert_eq!(
            numbers("1,two", 3).unwrap_err(),
            "\"two\" is not an item number: write 1,2 or all"
        );
    }

    #[test]
    fn checked_items_travel_in_the_verdict_event() {
        let items = proof_items("Proof:\n- a test\n- the check\n");
        let checked = check_off(&items, &[1], &[], &[2]).unwrap();
        let detail = serde_json::json!({"number": 7, PROOF_FIELD: checked}).to_string();
        assert!(detail.contains("\"state\":\"later\""), "{detail}");
        assert_eq!(checked_of(&detail), checked);
        assert_eq!(ProofState::NotMet.as_str(), "not_met");
        assert_eq!(
            serde_json::to_value(ProofState::NotMet).unwrap(),
            serde_json::json!(ProofState::NotMet.as_str())
        );
        // A verdict without the field, a field of another shape, no JSON.
        assert!(checked_of("{\"number\": 7}").is_empty());
        assert!(checked_of("{\"proof\": \"yes\"}").is_empty());
        assert!(checked_of("not json").is_empty());
        // An item written without a state reads as open.
        assert_eq!(
            checked_of("{\"proof\": [{\"n\": 1, \"text\": \"a test\"}]}"),
            [CheckedItem {
                n: 1,
                text: "a test".into(),
                state: ProofState::Open
            }]
        );
    }

    fn review(
        verdict: &str,
        brief: &str,
        met: &[usize],
        not_met: &[usize],
        later: &[usize],
    ) -> ProofEvent {
        let checked = check_off(&proof_items(brief), met, not_met, later).unwrap();
        ProofEvent {
            at: "2026-12-04T11:59:40Z".into(),
            actor: "yarrow-175".into(),
            detail: serde_json::json!({
                "project": "demo", "number": 426, "verdict": verdict, PROOF_FIELD: checked
            })
            .to_string(),
        }
    }

    #[test]
    fn a_task_shows_its_proof_as_the_last_review_left_it() {
        let brief = "Do it.\n\nProof:\n- a test\n- the check\n- the log line after the merge\n";
        // No proof in the brief: nothing to show, whatever a review said.
        assert_eq!(task_proof(&proof_items("Do it."), None, true), None);
        // Not reviewed yet: every item open, no verdict.
        let open = task_proof(&proof_items(brief), None, false).unwrap();
        assert_eq!(open.items.len(), 3);
        assert!(open.items.iter().all(|i| i.state == ProofState::Open));
        assert_eq!(
            (open.number, open.verdict.as_str(), open.by.as_str()),
            (0, "", "")
        );
        // The reviewer said merge: approved until the merge, merged after.
        let said = review(VERDICT_MERGE, brief, &[1, 2], &[], &[3]);
        let approved = task_proof(&proof_items(brief), Some(&said), false).unwrap();
        assert_eq!(approved.verdict, "approved");
        assert_eq!(approved.number, 426);
        assert_eq!(approved.by, "yarrow-175");
        assert_eq!(approved.at, "2026-12-04T11:59:40Z");
        assert_eq!(
            approved.items.iter().map(|i| i.state).collect::<Vec<_>>(),
            [ProofState::Met, ProofState::Met, ProofState::Later]
        );
        assert_eq!(
            task_proof(&proof_items(brief), Some(&said), true)
                .unwrap()
                .verdict,
            "merged"
        );
        // Changes asked, and a hand-over, whether merged since or not.
        let back = review(VERDICT_CHANGES, brief, &[1], &[2], &[]);
        let changes = task_proof(&proof_items(brief), Some(&back), false).unwrap();
        assert_eq!(changes.verdict, "changes");
        assert_eq!(in_state(&changes.items, ProofState::NotMet), [2]);
        assert_eq!(in_state(&changes.items, ProofState::Open), [3]);
        // Merged since: the line names who checked, the states stay.
        let merged_since = task_proof(&proof_items(brief), Some(&back), true).unwrap();
        assert_eq!(merged_since.verdict, "merged");
        assert_eq!(in_state(&merged_since.items, ProofState::NotMet), [2]);
        let handed = review(VERDICT_OWNER, brief, &[1, 2, 3], &[], &[]);
        assert_eq!(
            task_proof(&proof_items(brief), Some(&handed), false)
                .unwrap()
                .verdict,
            "owner"
        );
        assert_eq!(
            task_proof(&proof_items(brief), Some(&handed), true)
                .unwrap()
                .verdict,
            "merged"
        );
        // What the lifecycle route serializes.
        assert_eq!(
            serde_json::to_value(&approved).unwrap()["items"][2],
            serde_json::json!({"n": 3, "text": "the log line after the merge", "state": "later"})
        );
    }

    #[test]
    fn a_brief_amended_after_its_review_shows_the_changed_items_open() {
        let brief = "Proof:\n- a test\n- the check\n";
        let said = review(VERDICT_MERGE, brief, &[1, 2], &[], &[]);
        // Item 2 was reworded: it is open again, item 1 keeps its state.
        let amended = "Proof:\n- a test\n- the check on Linux too\n";
        let p = task_proof(&proof_items(amended), Some(&said), false).unwrap();
        assert_eq!(in_state(&p.items, ProofState::Met), [1]);
        assert_eq!(in_state(&p.items, ProofState::Open), [2]);
        assert_eq!(p.verdict, "approved");
        // A proof rewritten whole: the old review says nothing of it.
        let rewritten = "Proof:\n- the page shows the number\n";
        let p = task_proof(&proof_items(rewritten), Some(&said), true).unwrap();
        assert_eq!(in_state(&p.items, ProofState::Open), [1]);
        assert_eq!(
            (p.number, p.verdict.as_str(), p.by.as_str(), p.at.as_str()),
            (0, "", "", "")
        );
        // A review that named none of the checks checked nothing off.
        let silent = review(VERDICT_MERGE, brief, &[], &[], &[]);
        let p = task_proof(&proof_items(brief), Some(&silent), true).unwrap();
        assert_eq!((p.number, p.verdict.as_str(), p.by.as_str()), (0, "", ""));
        assert_eq!(in_state(&p.items, ProofState::Open), [1, 2]);
        // An event that carries no items (not a proof event's shape).
        let empty = ProofEvent {
            detail: "{\"number\": 426, \"verdict\": \"merge\"}".into(),
            ..Default::default()
        };
        assert_eq!(
            task_proof(&proof_items(brief), Some(&empty), true)
                .unwrap()
                .verdict,
            ""
        );
    }

    fn store() -> (tempfile::TempDir, hive_store::Store) {
        let _guard = hive_testutil::env_lock();
        unsafe {
            std::env::set_var("HIVE_JOB", "");
        }
        let home = tempfile::tempdir().unwrap();
        let s = hive_store::Store::open(hive_store::Options {
            home: home.path().display().to_string(),
            create: true,
            now: "2026-12-04T12:00:00Z".into(),
            ..hive_store::Options::default()
        })
        .unwrap();
        (home, s)
    }

    fn step(s: &hive_store::Store, id: &str, source: &str, status: &str, brief: &str) {
        s.conn()
            .unwrap()
            .execute(
                "INSERT INTO jobs (id, project, kind, title, brief, source, status, created_at) \
                 VALUES (?1, 'demo', 'task', 'step', ?2, ?3, ?4, ?1)",
                rusqlite::params![id, brief, source, status],
            )
            .unwrap();
    }

    fn event(s: &hive_store::Store, actor: &str, action: &str, detail: serde_json::Value) {
        s.conn()
            .unwrap()
            .execute(
                "INSERT INTO events (at, actor, action, subject, detail) \
                 VALUES ('2026-12-04T12:00:00Z', ?1, ?2, 'demo', ?3)",
                rusqlite::params![actor, action, detail.to_string()],
            )
            .unwrap();
    }

    fn texts_of(items: &TaskItems) -> Vec<(usize, &str)> {
        items.items.iter().map(|i| (i.n, i.text.as_str())).collect()
    }

    #[test]
    fn a_tasks_proof_is_its_own_or_else_its_steps() {
        let (_home, s) = store();
        let conn = s.conn().unwrap();
        step(
            &s,
            "J1",
            "task:TASK-001",
            "done",
            "Do a.\n\nProof: a test for a",
        );
        step(
            &s,
            "J2",
            "task:TASK-001:ui",
            "done",
            "Do b.\n\nProof:\n- a test for b\n- a picture",
        );
        step(&s, "J3", "task:TASK-001:old", "cancelled", "Proof: dropped");
        step(&s, "J4", "task:TASK-0011", "done", "Proof: another task's");
        // The task's own brief wins, and its steps are not read.
        let own = task_items(&conn, "demo", "TASK-001", "Proof: the owner's check", 0).unwrap();
        assert_eq!(texts_of(&own), [(1, "the owner's check")]);
        assert!(!own.from_steps);
        // A brief that names none: its steps' items, numbered across them,
        // without the cancelled step and without another task's.
        let steps = task_items(&conn, "demo", "TASK-001", "Make it fast.", 0).unwrap();
        assert_eq!(
            texts_of(&steps),
            [(1, "a test for a"), (2, "a test for b"), (3, "a picture")]
        );
        assert!(steps.from_steps);
        // With a pull request: only the steps it delivers.
        event(
            &s,
            "daemon",
            "land.pr",
            serde_json::json!({"project": "demo", "number": 9, "task": "TASK-001", "jobs": ["J2"]}),
        );
        let delivered = task_items(&conn, "demo", "TASK-001", "Make it fast.", 9).unwrap();
        assert_eq!(
            texts_of(&delivered),
            [(1, "a test for b"), (2, "a picture")]
        );
        // No step names a proof either: no items.
        let none = task_items(&conn, "demo", "TASK-002", "Make it fast.", 0).unwrap();
        assert!(none.items.is_empty());
    }

    #[test]
    fn the_newest_proof_event_of_a_pull_request_is_read_back() {
        let (_home, s) = store();
        let conn = s.conn().unwrap();
        assert_eq!(proof_event(&conn, "demo", 9).unwrap(), None);
        assert_eq!(proof_event(&conn, "demo", 0).unwrap(), None);
        let items = proof_items("Proof:\n- a test\n- the check\n");
        for (actor, verdict, met) in [
            ("ash-1", VERDICT_CHANGES, vec![1]),
            ("birch-2", VERDICT_MERGE, vec![1, 2]),
        ] {
            let checked = check_off(&items, &met, &[], &[]).unwrap();
            event(
                &s,
                actor,
                PROOF_EVENT,
                serde_json::json!({"project": "demo", "number": 9, "verdict": verdict, PROOF_FIELD: checked}),
            );
        }
        // Another pull request's, and another project's, are not this one's.
        event(
            &s,
            "cedar-3",
            PROOF_EVENT,
            serde_json::json!({"project": "demo", "number": 10, "verdict": VERDICT_OWNER}),
        );
        let got = proof_event(&conn, "demo", 9).unwrap().unwrap();
        assert_eq!(got.actor, "birch-2");
        assert_eq!(got.at, "2026-12-04T12:00:00Z");
        let shown = task_proof(&items, Some(&got), true).unwrap();
        assert_eq!(shown.verdict, "merged");
        assert_eq!(in_state(&shown.items, ProofState::Met), [1, 2]);
        assert_eq!(proof_event(&conn, "other", 9).unwrap(), None);
    }

    #[test]
    fn a_long_item_is_cut() {
        let long = "x".repeat(ITEM_CHARS + 50);
        let items = proof_items(&format!("Proof: {long}"));
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].text.chars().count(), ITEM_CHARS);
        assert!(items[0].text.ends_with('…'));
        // Characters are counted, not bytes.
        let wide = "é".repeat(ITEM_CHARS);
        assert_eq!(proof_items(&format!("Proof: {wide}"))[0].text, wide);
    }
}
