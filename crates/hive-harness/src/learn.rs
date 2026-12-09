//! Memory that builds by itself, slowly. A Work session's agent can keep
//! a fact with the `memory` tool, but it rarely thinks to; the owner's
//! habits and a project's conventions then have to be said again in the
//! next session. So after each reply of a Work session Hive asks the
//! session's model one small question beside the turn: did this exchange
//! teach something that will still matter in months? Almost always the
//! answer is `NONE`. When it is not, at most [`LEARN_MAX`] lines come
//! back, each for one of two shelves:
//!
//! - `you:` a lasting fact about the person or how they like their work
//!   done, kept in the file every Work session reads;
//! - `project:` a lasting fact about the Work project the session belongs
//!   to, kept in that project's file (in the shared one when the session
//!   is in no project).
//!
//! The call has no tools and never affects the turn: a failed answer, or
//! one that is not in that shape, keeps nothing. What is kept goes through
//! [`Memory::remember`], so the same fact twice is kept once, and the
//! session's transcript gets a line saying what was remembered, which the
//! owner can undo on the Memory page.

use crate::memory::{Memory, Scope};
use hive_provider::{LEARN_INITIATOR, Message, Request, Role};
use regex::Regex;
use std::sync::LazyLock;

/// The most facts one exchange may add.
pub const LEARN_MAX: usize = 2;

/// The model may answer with up to this many tokens: two short lines, with
/// room for a model that thinks aloud first (whose answer is then ignored).
pub const LEARN_TOKENS: i32 = 200;

/// The most characters one kept fact may have; a longer line is an essay,
/// not a fact, and is ignored.
pub const FACT_CHARS: usize = 300;

/// How much of each message goes into the request, from its start.
const MESSAGE_CHARS: usize = 600;

/// How many of the most recent messages the request shows.
const RECENT_MESSAGES: usize = 6;

/// How many of a shelf's newest memories the request shows, so the model
/// does not hand back what is already kept.
const KNOWN_ENTRIES: usize = 60;

const LEARN_SYSTEM: &str = "You keep the long-term memory of an assistant that does desk work for one person on their own files: spreadsheets, documents, slides, data. \
You are shown the last messages of a session and what is already remembered, and you decide whether this exchange taught something that will still be true and useful months from now. \
Usually it did not, and the right answer is the single word NONE.\n\
\n\
Keep a fact only when it is lasting and the person stated it or the exchange clearly showed it; never a guess. There are two kinds:\n\
you: a lasting fact about the person or how they like their work done - how they name files, which formats, units, currencies or wording they want, who the people they mention are, what they always or never want.\n\
project: a lasting fact about this project - where its files are and what they hold, the names used in them, a decision and its reason, a convention to follow.\n\
\n\
Never keep: what was just done or made in this session; a to-do, a plan or a deadline; anything that will be stale next week, such as a status, a figure that changes or today's date; anything already remembered, also when worded differently; a password, a key, an account or card number or any other secret.\n\
\n\
Answer with NONE, or with at most 2 lines, one fact per line, each a full sentence of under 200 characters that makes sense on its own, starting with `you:` or `project:`. Nothing else: no preamble, no bullets, no explanation.";

/// One message of the exchange as the request shows it.
pub struct Line<'a> {
    /// Who wrote it: `owner` or `agent`.
    pub who: &'a str,
    pub text: &'a str,
}

/// What one memory file already holds, as the request shows it.
pub struct Shelf<'a> {
    /// Whom it is about, in the request's words: "about the person and how
    /// they like their work done".
    pub about: &'a str,
    /// Its memories, oldest first (only the newest [`KNOWN_ENTRIES`] are
    /// shown).
    pub entries: &'a [String],
}

/// Which shelf a learned fact is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum About {
    /// The person and how they like their work done.
    You,
    /// The Work project the session belongs to.
    Project,
}

/// One line of the model's answer that is worth keeping.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fact {
    pub about: About,
    pub text: String,
}

/// A fact that was really added to a memory file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Kept {
    /// The key of the file it went to (`work-sessions`,
    /// `work-project-wp-001`).
    pub key: String,
    /// The shelf: [`Scope::Project`] for a Work project's file,
    /// [`Scope::Work`] for the one every Work session shares.
    pub scope: Scope,
    pub text: String,
    /// The file as shown to people.
    pub file: String,
    /// How many memories the file holds now.
    pub count: usize,
}

/// The request that asks `model` what the exchange `lines` (oldest first;
/// only the last [`RECENT_MESSAGES`] are shown) taught. `project` is the
/// name of the Work project the session belongs to, None for a session in
/// none; `shelves` is what the session's memory files already hold.
pub fn learn_request(
    model: &str,
    project: Option<&str>,
    lines: &[Line<'_>],
    shelves: &[Shelf<'_>],
) -> Request {
    let mut user = match project {
        Some(name) => format!(
            "This session belongs to the Work project \"{}\": a `project:` line is kept for every later session of that project.\n\n",
            name.trim()
        ),
        None => "This session is in no Work project: a `project:` line is kept with the `you:` ones, so use it only for a fact about the work in this session's folder that a later session will meet again.\n\n".to_string(),
    };
    user.push_str("Already remembered (do not hand back any of it, also not in other words):\n");
    let mut any = false;
    for shelf in shelves {
        if shelf.entries.is_empty() {
            continue;
        }
        any = true;
        user.push_str(shelf.about);
        user.push_str(":\n");
        let skip = shelf.entries.len().saturating_sub(KNOWN_ENTRIES);
        for entry in &shelf.entries[skip..] {
            user.push_str("- ");
            user.push_str(entry.trim());
            user.push('\n');
        }
    }
    if !any {
        user.push_str("(nothing yet)\n");
    }
    user.push_str("\nThe last messages of the session, oldest first:\n\n");
    let shown: Vec<&Line<'_>> = lines.iter().filter(|l| !l.text.trim().is_empty()).collect();
    let skip = shown.len().saturating_sub(RECENT_MESSAGES);
    for line in &shown[skip..] {
        user.push_str(line.who);
        user.push_str(": ");
        user.push_str(&head(line.text.trim(), MESSAGE_CHARS));
        user.push_str("\n\n");
    }
    user.push_str(
        "Answer with NONE (the usual answer), or with at most 2 lines starting with `you:` or `project:`.",
    );
    Request {
        model: model.to_string(),
        messages: vec![
            Message {
                content: LEARN_SYSTEM.to_string(),
                ..Message::new(Role::System)
            },
            Message {
                content: user,
                ..Message::new(Role::User)
            },
        ],
        tools: Vec::new(),
        max_tokens: LEARN_TOKENS,
        temperature: None,
        initiator: LEARN_INITIATOR.to_string(),
        reasoning: String::new(),
    }
}

/// The facts in a model's answer, read strictly: every line must be
/// `NONE` or start with `you:` or `project:`. An answer with `NONE` in it,
/// with a line of any other shape (a preamble, an explanation, a bullet
/// list of thoughts), or with nothing at all keeps nothing: a model that
/// did not answer in the shape asked for is not trusted with the rest.
/// Of the lines that are left the first [`LEARN_MAX`] count; one that is
/// empty, longer than [`FACT_CHARS`] or that looks like it carries a
/// secret ([`looks_secret`]) is dropped.
pub fn facts_from_answer(answer: &str) -> Vec<Fact> {
    let mut facts = Vec::new();
    for line in answer.lines().map(str::trim).filter(|l| !l.is_empty()) {
        if line.trim_end_matches('.').eq_ignore_ascii_case("none") {
            return Vec::new();
        }
        let Some((label, rest)) = line.split_once(':') else {
            return Vec::new();
        };
        let about = match label.trim().to_ascii_lowercase().as_str() {
            "you" => About::You,
            "project" => About::Project,
            _ => return Vec::new(),
        };
        facts.push(Fact {
            about,
            text: rest.split_whitespace().collect::<Vec<_>>().join(" "),
        });
    }
    facts
        .into_iter()
        .take(LEARN_MAX)
        .filter(|f| {
            !f.text.is_empty() && f.text.chars().count() <= FACT_CHARS && !looks_secret(&f.text)
        })
        .collect()
}

/// A password said outright, in the languages the owner writes in.
static SECRET_WORDS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)\b(password|passwort|passphrase|passcode|kennwort|pin|api[ _-]?key|secret|token)\b\s*(is|ist|lautet|=|:)\s*\S",
    )
    .unwrap()
});
/// The shapes keys and tokens come in.
static SECRET_SHAPES: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"-----BEGIN |\b(sk-[A-Za-z0-9_-]{16,}|gh[pousr]_[A-Za-z0-9]{20,}|github_pat_[A-Za-z0-9_]{20,}|xox[abprs]-[A-Za-z0-9-]{10,}|AKIA[0-9A-Z]{16}|eyJ[A-Za-z0-9_-]{20,})",
    )
    .unwrap()
});
/// Ten or more digits in a row, spaces and dashes between them allowed: an
/// account, a card or a tax number (a date has eight, a year four).
static LONG_NUMBER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\d(?:[ -]?\d){9,}").unwrap());

/// Whether a learned line looks like it carries a secret: the model is
/// told never to hand one back, and this is the second lock. It errs on
/// the side of dropping a fact (a phone number goes too): a fact lost is
/// said again some day, a secret kept sits in a plain file.
pub fn looks_secret(text: &str) -> bool {
    SECRET_WORDS.is_match(text) || SECRET_SHAPES.is_match(text) || LONG_NUMBER.is_match(text)
}

/// Writes `facts` to `memory` (a Work session's, [`Memory::for_work`]):
/// a `you:` fact to the shelf every Work session shares, a `project:` one
/// to the Work project's (the shared one for a session in no project).
/// Returns the ones really added: a fact the file already held, or one the
/// memory refused (a full file), is not among them.
pub fn keep(memory: &Memory, facts: &[Fact]) -> Vec<Kept> {
    let mut kept = Vec::new();
    for fact in facts {
        let wanted = match fact.about {
            About::You => Scope::Work,
            About::Project => Scope::Project,
        };
        let Ok(shelf) = memory.shelf(wanted) else {
            continue;
        };
        let before = memory.entries(shelf).len();
        let Ok(change) = memory.remember(shelf, &fact.text) else {
            continue;
        };
        if change.count <= before {
            continue;
        }
        kept.push(Kept {
            key: memory.key_of(change.scope),
            scope: change.scope,
            text: fact.text.clone(),
            file: memory.shown_path(change.scope),
            count: change.count,
        });
    }
    kept
}

/// The start of `s`, at most `limit` characters, with a mark when cut.
fn head(s: &str, limit: usize) -> String {
    if s.chars().count() <= limit {
        return s.to_string();
    }
    let cut: String = s.chars().take(limit).collect();
    format!("{}…", cut.trim_end())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fact(about: About, text: &str) -> Fact {
        Fact {
            about,
            text: text.to_string(),
        }
    }

    #[test]
    fn the_request_shows_the_last_messages_and_what_is_already_remembered() {
        let many: Vec<String> = (0..10).map(|i| format!("message {i}")).collect();
        let mut lines: Vec<Line<'_>> = many
            .iter()
            .enumerate()
            .map(|(i, text)| Line {
                who: if i % 2 == 0 { "owner" } else { "agent" },
                text,
            })
            .collect();
        let long = "x".repeat(MESSAGE_CHARS + 50);
        lines.push(Line {
            who: "owner",
            text: &long,
        });
        lines.push(Line {
            who: "agent",
            text: "   ",
        });
        let you: Vec<String> = (0..70).map(|i| format!("habit {i}")).collect();
        let of_project = vec!["[2026-03-01] the ledger is ledger.xlsx".to_string()];
        let shelves = [
            Shelf {
                about: "about this project",
                entries: &of_project,
            },
            Shelf {
                about: "about the person and how they like their work done",
                entries: &you,
            },
            Shelf {
                about: "about the person, from every kind of session",
                entries: &[],
            },
        ];
        let req = learn_request("fake-1", Some(" Tax 2026 "), &lines, &shelves);
        assert_eq!(req.model, "fake-1");
        assert_eq!(req.initiator, LEARN_INITIATOR);
        assert_eq!(req.max_tokens, LEARN_TOKENS);
        assert!(req.tools.is_empty(), "the call has no tools");
        assert_eq!(req.messages.len(), 2);
        assert!(matches!(req.messages[0].role, Role::System));
        let system = &req.messages[0].content;
        for says in [
            "the right answer is the single word NONE",
            "you: a lasting fact about the person",
            "project: a lasting fact about this project",
            "what was just done or made in this session",
            "a to-do, a plan or a deadline",
            "stale next week",
            "anything already remembered",
            "a password, a key, an account or card number",
            "at most 2 lines",
        ] {
            assert!(system.contains(says), "{says:?} is not in: {system}");
        }
        let user = &req.messages[1].content;
        assert!(
            user.starts_with("This session belongs to the Work project \"Tax 2026\""),
            "{user}"
        );
        // What is remembered: each shelf with entries under its words, the
        // newest 60 of a long one, an empty one left out.
        assert!(
            user.contains("about this project:\n- [2026-03-01] the ledger is ledger.xlsx\n"),
            "{user}"
        );
        assert!(
            user.contains("about the person and how they like their work done:\n- habit 10\n"),
            "{user}"
        );
        assert!(!user.contains("- habit 9\n"), "{user}");
        assert!(user.contains("- habit 69\n"), "{user}");
        assert!(!user.contains("from every kind of session"), "{user}");
        // The last six messages that say something, each cut at 600.
        assert!(!user.contains("message 4"), "{user}");
        assert!(user.contains("agent: message 5\n\n"), "{user}");
        assert!(user.contains("agent: message 9\n\n"), "{user}");
        assert!(
            user.contains(&format!("owner: {}…\n\n", "x".repeat(MESSAGE_CHARS))),
            "{user}"
        );
        assert!(
            user.ends_with("starting with `you:` or `project:`."),
            "{user}"
        );

        // A session in no project, with nothing remembered yet.
        let req = learn_request("fake-1", None, &lines[..2], &[]);
        let user = &req.messages[1].content;
        assert!(
            user.starts_with("This session is in no Work project"),
            "{user}"
        );
        assert!(
            user.contains("Already remembered (do not hand back any of it, also not in other words):\n(nothing yet)\n"),
            "{user}"
        );
    }

    #[test]
    fn the_answer_is_read_strictly() {
        // Nothing worth keeping, the usual answer, however it is written.
        for none in ["NONE", "none", " None. ", "", "  \n \n", "NONE\n"] {
            assert!(facts_from_answer(none).is_empty(), "{none:?}");
        }
        // One of each kind; the label's case and the spaces do not matter.
        assert_eq!(
            facts_from_answer(
                "you: They want totals in euros,   two decimals.\nProject:  The ledger is ledger.xlsx, sheet 2026.\n"
            ),
            [
                fact(About::You, "They want totals in euros, two decimals."),
                fact(About::Project, "The ledger is ledger.xlsx, sheet 2026."),
            ]
        );
        assert_eq!(
            facts_from_answer("YOU : Reports go to Ms Rao as PDF."),
            [fact(About::You, "Reports go to Ms Rao as PDF.")]
        );
        // More than two lines: the first two count.
        assert_eq!(
            facts_from_answer("you: one.\nyou: two.\nproject: three.\nyou: four."),
            [fact(About::You, "one."), fact(About::You, "two.")]
        );
        // Anything else in the answer and nothing is kept: a preamble, an
        // explanation after the lines, a bullet, another label, NONE
        // beside a fact.
        for junk in [
            "Here is what I learned:\nyou: They like euros.",
            "you: They like euros.\nI kept it short as asked.",
            "- you: They like euros.",
            "user: They like euros.",
            "They like euros.",
            "you: They like euros.\nNONE",
            "NONE\nyou: They like euros.",
            "**you:** They like euros.",
        ] {
            assert!(facts_from_answer(junk).is_empty(), "{junk:?}");
        }
        // A line with no fact after its label, or an essay, is dropped;
        // the other line stays.
        assert!(
            facts_from_answer(&format!(
                "you:   \nproject: {}",
                "long ".repeat(FACT_CHARS / 5 + 1)
            ))
            .is_empty()
        );
        assert_eq!(
            facts_from_answer("you:\nproject: The invoices are in Invoices/2026."),
            [fact(About::Project, "The invoices are in Invoices/2026.")]
        );
    }

    #[test]
    fn a_line_that_looks_like_a_secret_is_not_kept() {
        for secret in [
            "The portal password is hunter2.",
            "Das Passwort lautet Sommer2026!",
            "The API key: sk-abcdefghijklmnopqrstuv",
            "Their token = ghp_abcdefghijklmnopqrstuvwxyz0123",
            "The account is DE89 3704 0044 0532 0130 00.",
            "The card number is 4111 1111 1111 1111.",
            "The PIN is 4921.",
            "-----BEGIN OPENSSH PRIVATE KEY-----",
        ] {
            assert!(looks_secret(secret), "{secret}");
            assert!(
                facts_from_answer(&format!("you: {secret}")).is_empty(),
                "{secret}"
            );
        }
        for fine in [
            "The password for the portal is kept in 1Password under Tax.",
            "The return for 2026 is due on 2027-07-31.",
            "Invoices are numbered like 2026-0412.",
            "They name files Steuererklaerung_2026_final_v2.xlsx.",
            "The token ring in the logo must stay blue.",
        ] {
            assert!(!looks_secret(fine), "{fine}");
        }
    }

    #[test]
    fn facts_go_to_their_shelf_and_only_new_ones_count() {
        let home = tempfile::tempdir().unwrap();
        let at = home.path().to_str().unwrap();
        // A session of a Work project: `you:` to the shelf every Work
        // session shares, `project:` to the project's own.
        let memory = Memory::for_work(at, "WP-001");
        let facts = [
            fact(About::You, "They want totals in euros."),
            fact(About::Project, "The ledger is ledger.xlsx."),
        ];
        let kept = keep(&memory, &facts);
        assert_eq!(
            kept.iter()
                .map(|k| (k.key.as_str(), k.scope, k.text.as_str(), k.count))
                .collect::<Vec<_>>(),
            [
                (
                    "work-sessions",
                    Scope::Work,
                    "They want totals in euros.",
                    1
                ),
                (
                    "work-project-wp-001",
                    Scope::Project,
                    "The ledger is ledger.xlsx.",
                    1
                ),
            ]
        );
        assert!(kept[0].file.ends_with("/memory/work-sessions.md"));
        assert!(kept[1].file.ends_with("/memory/work-project-wp-001.md"));
        // The same facts again add nothing.
        assert!(keep(&memory, &facts).is_empty());
        assert_eq!(memory.entries(Scope::Work).len(), 1);
        assert_eq!(memory.entries(Scope::Project).len(), 1);

        // A session in no project keeps both kinds on the shared shelf.
        let loose = Memory::for_work(at, "");
        let kept = keep(
            &loose,
            &[fact(About::Project, "The folder holds the 2026 receipts.")],
        );
        assert_eq!(kept.len(), 1);
        assert_eq!(
            (kept[0].key.as_str(), kept[0].scope, kept[0].count),
            ("work-sessions", Scope::Work, 2)
        );
        assert!(!home.path().join("memory/work-project-.md").exists());
    }
}
