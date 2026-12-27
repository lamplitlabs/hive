//! Which asks still wait for the owner (TASK-129). Nothing waits on the
//! owner by default: a project's lead decides the routine asks addressed to
//! the owner - proposals, questions, findings, handoffs and suggestions -
//! whatever `owner.presence` says. Only an ask at a hard stop stays the
//! owner's: money, a destructive or irreversible act, credentials,
//! publication, a Tier 2 decision (an ADR or an owner-only path), a command
//! a proposal would authorize (ADR-021) and the evolution loop's stop
//! question (ADR-043). The hub shows those few on the Sessions strip
//! (`decider: owner` on its question rows, with `hard_stop` naming why).

use std::sync::LazyLock;

/// Each hard stop with the words that put an ask there, lowercased.
/// Matched on word boundaries against the ask's summary and body once the
/// path-like tokens are gone. The list is the net, not the rule: an ask
/// names its hard stop on a `Hard stop: <class>` line ([`EXPLICIT`]), and
/// the briefs tell agents to write one.
static HARD_STOP_WORDS: LazyLock<Vec<(&'static str, regex::Regex)>> = LazyLock::new(|| {
    [
        (
            "money",
            r"\b(spend money|spends money|(raise|increase|lift|the|a|monthly|spending|cloud|azure) budget|billing|billed|invoice\w*|payment\w*|pay for|purchas\w*|subscription\w*|credit card|costs? money|compute requests?|paid (plan|tier|account|seat|version|service)s?|buy|buys|buying|bought|rent|rents|rented|renting|rental|usd|eur|gbp|dollars?|euros?|\d+ (a|per) month|(costs?|charges?|charged|fees?|pays?|paid|bills?|billed) ([\w.,]+ ){0,3}(a|per) month|monthly (fee|cost|price|bill)s?)\b|[$€£]\s?\d",
        ),
        (
            "a destructive or irreversible act",
            r"\b(irreversibl\w*|destructive|force[- ]push\w*|push (-f|--force)|rm -rf|drop (the |a |an |this |that )?(\w+ )?(tables?|databases?|columns?|schemas?)|wipe\w*|purg(e|es|ed|ing)|deallocat\w*|(delete|deletes|deleting|destroy|destroys|destroying) (the |a |an |this |that |these |those |all |every |old |stale |remote |unused |our |its )*([\w.-]+ )?(repos?|repository|repositories|databases?|accounts?|projects?|buckets?|resource groups?|vms?|machines?|history|backups?|branch|branches|tags?|releases?|tables?|users?|volumes?|disks?|data)\b|push (origin )?--delete|data migrations?|rewrite (the )?history|cannot be undone|can't be undone)\b",
        ),
        (
            "credentials",
            r"\b(credentials?|secrets?|passwords?|api[- ]keys?|(access|api|deploy|repository|repo|personal) tokens?|(the|a|your) token (that|to|which|for)|ssh keys?|signing keys?|private keys?|(github |personal access )?pats?|(rotate|rotates|rotating|revoke|revokes|revoking|regenerate|regenerating) (the |a |an |our |its |your )?(\w+ )?(tokens?|keys?|pats?|certificates?|certs?)|\w*_(api_key|secret|secret_key|access_key|password|auth_token|access_token|api_token)|(github|gh|npm|pypi|cargo|openai|anthropic|azure|aws|hf|huggingface)_token)\b",
        ),
        (
            "publication",
            r"\b(publish\w*|publication|deploy\w*|go live|goes live|go public|(to|into) (production|prod)|(ship|ships|shipping|push|pushes|pushing|roll|rolls|rolling|launch|launches|launching|release|releases|releasing|enable|enables|enabling) ((it|this|that|them|the [\w-]+|an? [\w-]+) )?(out )?(in|on) (production|prod)|ship (it |this |that )?to (users|customers)|public repo\w*|make ((it|\w+ [\w-]+|\w+ [\w-]+ [\w-]+) )?public|app store|play store|(cut|ship|tag|publish) (the |a |our )?(v?\d+(\.\d+)*|new|next|first) release|release (v?\d|to )|tag v?\d|(send|sends|sending|sent) (an? |the |our |this |that )?(\w+ )?(e-?mails?|newsletters?|announcements?)|e-?mail(s|ed|ing)? (it |this |that |them )?(to )?(the|a|an|all|every|our|each|your|that|this) (users?|customers?|subscribers?|clients?|partners?|list)|(send|sends|sending|sent|forward|forwards|forwarding|forwarded|share|shares|sharing|shared) (it|this|that|them|(the|a|an|our|this|that|these|those) [\w-]+)( [\w-]+)? (to|with) (the |a |an |all |every |our |each |your |that |this )?(customers?|subscribers?|partners?|press|public)|mailing list|press release|announce\w*)\b",
        ),
        (
            "a Tier 2 decision",
            r"\b(tier[- ]?2|owner[- ]only|project('s)? goal|hive goal set|(change|changes|set|reset|rewrite|replace|amend|edit|update) (the |this |our |its )?goal|(amend|amends|amending|change|changes|edit|edits|update|updates|rewrite|rewrites)\w* (to )?(the |its |our )?constitution|constitution(al)? (amendment|change)s?|relicens\w*|(change|changes|changing|switch|switches|switching|move|moves|moving) (the |our |its )?licen[cs]e|licen[cs]e (change|switch)\w*)\b",
        ),
    ]
    .into_iter()
    .map(|(why, re)| (why, regex::Regex::new(re).expect("hard stop regex")))
    .collect()
});

/// An explicit `Hard stop: <class>` line (or a summary that opens with
/// one): always honoured, whatever the other words say.
static EXPLICIT: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(r"(?im)^[ \t>*-]*(?:question:\s*)?hard[ -]stop:[ \t]*([^\n|]*)")
        .expect("explicit hard stop regex")
});

/// What an agent writes on a `Hard stop:` line to say there is none.
const NO_HARD_STOP: &[&str] = &["none", "no", "n/a", "na", "nothing", "not one"];

/// The none word that opens what follows the label on a none line.
static NONE_WORD: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(r"(?i)^[ \t]*(not one|nothing|none|n/a|na|no)\b").expect("none word regex")
});

/// Routine phrases that hold a hard-stop word, taken out before the words
/// are read (second review of pull request 278): a ruled-out Tier 2 ("not
/// Tier 2"), a part of the console named after the goal ("update the goal
/// panel"), agreement ("buy-in") and code that handles secrets ("the
/// secrets handling").
static ROUTINE_PHRASES: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(
        r"\b((not|no|never|nothing|isn't|is not|neither|nor|without) (a |an |any )?(tier[- ]?2|owner[- ]only)( (decision|change|path|work|item))?s?|goal (panel|card|page|view|section|tab|field|box|banner|editor|form|button|chip|strip|row|header|column|widget|component|ui|text box)s?|buy-ins?|secrets? (handling|scanning|scanners?|scans?|redaction|masking|detection|detectors?|filters?|checks?|lint\w*))\b",
    )
    .expect("routine phrases regex")
});

/// The prose of an ask: its fenced code blocks (```` ``` ```` or `~~~`)
/// and its indented blocks (four spaces or a tab after a blank line, as
/// Markdown reads them: a log tail, an output tail) dropped.
fn prose(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut fence: Option<&str> = None;
    let mut indented = false;
    let mut after_blank = true;
    for line in text.lines() {
        let t = line.trim_start();
        if let Some(f) = fence {
            if t.starts_with(f) {
                fence = None;
            }
            continue;
        }
        if t.starts_with("```") || t.starts_with("~~~") {
            fence = Some(&t[..3]);
            indented = false;
            continue;
        }
        let blank = t.is_empty();
        let code = !blank && (line.starts_with("    ") || line.starts_with('\t'));
        if code && (after_blank || indented) {
            indented = true;
            continue;
        }
        if !blank {
            indented = false;
        }
        after_blank = blank;
        out.push_str(line);
        out.push('\n');
    }
    out
}

/// Money written as an amount: `$26/month`, `40 USD`, `€5`. Tested on the
/// text before the path-like tokens go, since `$26/month` is one of them.
static AMOUNT: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(
        r"(?i)[$€£]\s?\d|\b\d+([.,]\d+)?\s?(usd|eur|gbp|dollars?|euros?)\b|\b(usd|eur|gbp)\s?\d",
    )
    .expect("amount regex")
});

/// The line the runner opens a worker's `QUESTION:` post with. It says
/// why any worker asks, so it is no evidence that this ask is at a hard
/// stop: the lead reads the question itself.
pub const WORKER_QUESTION_PREAMBLE: &str =
    "The worker stopped because this needs a real decision or crosses a hard stop.";

static PATH_TOKEN: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r"\S*/\S*").expect("path token regex"));

/// Why the ask is the owner's alone; empty when it is a routine ask the
/// project's lead decides. `kind` is the post's kind (a question, a
/// suggestion, a finding, a handoff); `summary` and `body` its text.
pub fn hard_stop_ask(kind: &str, summary: &str, body: &str) -> String {
    if kind == "question" && summary == hive_store::EVOLUTION_STOP_SUMMARY {
        return "the evolution loop stopped (ADR-043)".into();
    }
    if kind == "question" && summary == hive_store::EVOLUTION_FLAT_SUMMARY {
        return "the evolution loop paused (flat fixtures)".into();
    }
    // Every explicit line is read: the first that names a class decides.
    // A line that says there is none (`Hard stop: none`) is no evidence
    // either way: its label goes before the words are read ("hard stop" on
    // it would otherwise count as naming one) and the rest of the line
    // stays, so `Hard stop: none - delete the old release tags?` is still
    // read for what it asks.
    let mut said_none = false;
    for c in EXPLICIT.captures_iter(&format!("{summary}\n{body}")) {
        // The class is the line's first words, before any explanation.
        let class = c[1]
            .split([';', ',', '.', '(', '\u{2014}'])
            .next()
            .unwrap_or_default()
            .split(" - ")
            .next()
            .unwrap_or_default()
            .trim()
            .to_lowercase();
        if NO_HARD_STOP.contains(&class.as_str()) {
            said_none = true;
            continue;
        }
        return if class.is_empty() {
            "names a hard stop".into()
        } else {
            format!("names a hard stop: {class}")
        };
    }
    // Every explicit line left is a none line (the first naming a class
    // returned above): its label and its none word go, and the rest of the
    // line is read like any other words - also when no space follows the
    // none word, `Hard stop: n/a,deletes the release tags` (the path rule
    // below would take `n/a,deletes` as one token otherwise).
    let (summary, body) = if said_none {
        let rest = |text: &str| {
            EXPLICIT
                .replace_all(text, |c: &regex::Captures| {
                    NONE_WORD.replace(&c[1], "").into_owned()
                })
                .into_owned()
        };
        (rest(summary), rest(body))
    } else {
        (summary.to_string(), body.to_string())
    };
    let what = crate::jobs::owner_only_proposal(&summary, &body);
    if !what.is_empty() {
        return what;
    }
    if crate::jobs::authorizes_command(&body) {
        return "authorizes a command (ADR-021)".into();
    }
    // What an ask quotes is not what it asks: a fenced code block or an
    // indented block (a pipeline finding's log tail, a watcher's output
    // tail) is not read for the words or the amounts. The owner's paths
    // and a command's marker are read in the whole text above.
    let (summary, body) = (prose(&summary), prose(&body));
    let (summary, body) = (summary.as_str(), body.as_str());
    // A path names a file, not an act: `deploy/azure/main.bicep` or
    // `scripts/publish.sh` in a routine handoff is not a publication.
    let body = body.replace(WORKER_QUESTION_PREAMBLE, "");
    if AMOUNT.is_match(&format!("{summary}\n{body}")) {
        return "is about money".into();
    }
    let text = PATH_TOKEN
        .replace_all(&format!("{summary}\n{body}").to_lowercase(), " ")
        .into_owned();
    let text = ROUTINE_PHRASES.replace_all(&text, " ").into_owned();
    if text.contains("hard stop") {
        return "names a hard stop".into();
    }
    HARD_STOP_WORDS
        .iter()
        .find(|(_, re)| re.is_match(&text))
        .map(|(why, _)| format!("is about {why}"))
        .unwrap_or_default()
}

/// Why an ask is the owner's alone, as the hub marks every row of the
/// owner's (`hard_stop`) and the lead's `decide` refuses it: a proposal a
/// compute request names is money whatever it says; any other ask is
/// [`hard_stop_ask`]. Empty when the project's lead decides it.
pub fn owner_only_ask(
    conn: &rusqlite::Connection,
    post_id: &str,
    kind: &str,
    summary: &str,
    body: &str,
) -> String {
    use rusqlite::OptionalExtension;
    let compute = conn
        .query_row(
            "SELECT 1 FROM compute_requests WHERE proposal_post = ? LIMIT 1",
            [post_id],
            |r| r.get::<_, i64>(0),
        )
        .optional()
        .ok()
        .flatten()
        .is_some();
    if compute {
        return "is about money: a compute request".into();
    }
    // The commons has no lead (`decide` takes only the post project's
    // lead, and no `commons-lead` is ever seated): an ask there is the
    // owner's, or nobody's (TASK-149 item 9).
    let commons = conn
        .query_row("SELECT project FROM posts WHERE id = ?", [post_id], |r| {
            r.get::<_, String>(0)
        })
        .optional()
        .ok()
        .flatten()
        .is_some_and(|p| p == hive_store::COMMONS_SLUG);
    if commons {
        return "is on the commons, which has no lead".into();
    }
    hard_stop_ask(kind, summary, body)
}

/// Whether the post is the question a lapsed owner's Merge put back
/// (`review.ask-lapsed` names it): the reviewer's daemon pass acts on the
/// pick itself - "Merge this commit" asks for the merge, "Wait for the
/// review of the new commit" asks nothing - so a pick queues no job.
pub fn is_lapsed_merge_question(conn: &rusqlite::Connection, post_id: &str) -> bool {
    use rusqlite::OptionalExtension;
    conn.query_row(
        "SELECT 1 FROM events WHERE action = 'review.ask-lapsed' AND json_extract(detail, '$.post') = ? LIMIT 1",
        [post_id],
        |r| r.get::<_, i64>(0),
    )
    .optional()
    .ok()
    .flatten()
    .is_some()
}

/// The pull request number of the owner's merge question
/// (`review::hand_to_owner` in the runner asks `Merge pull request #N?` or
/// `Merge pull request #N: title?...`); None for any other summary.
pub fn merge_question_number(summary: &str) -> Option<i64> {
    let rest = summary.strip_prefix("Merge pull request #")?;
    let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    let after = &rest[digits.len()..];
    if digits.is_empty() || !(after.starts_with('?') || after.starts_with(": ")) {
        return None;
    }
    digits.parse().ok()
}

/// The event that ties the owner's merge question (`post`) to the commit it
/// named (`head`), written by the runner as it hands a pull request over
/// (`review::notify_owner`).
pub const MERGE_QUESTION_ACTION: &str = "review.owner-asked";

/// Whether a yes on `post_id` asks for the merge itself: the question named
/// the commit it is about ([`MERGE_QUESTION_ACTION`]), the yes is the
/// owner's own, and it carries no note. The runner's next pass asks for the
/// merge of that commit, so the yes queues no job. A note may be a condition
/// ("yes, but fix the title first") and a merge cannot be undone: such a yes
/// queues its job as any other and merges nothing. So does a yes on a
/// question from before the event, whose text said that a yes only records
/// the go-ahead. `words` are the decision's, `body` the question's.
pub fn yes_asks_the_merge(
    conn: &rusqlite::Connection,
    post_id: &str,
    body: &str,
    words: &str,
    decided_by: &str,
) -> bool {
    use rusqlite::OptionalExtension;
    if decided_by != hive_store::HUMAN_AGENT {
        return false;
    }
    let words = words.trim();
    let bare = words.is_empty()
        || crate::ask_options::ask_options(body)
            .options
            .iter()
            .any(|o| o.answer == "yes" && crate::jobs::option_words(o, "") == words);
    bare && conn
        .query_row(
            "SELECT 1 FROM events WHERE action = ? AND json_valid(detail)
             AND json_extract(detail, '$.post') = ? AND COALESCE(json_extract(detail, '$.head'), '') != '' LIMIT 1",
            [MERGE_QUESTION_ACTION, post_id],
            |r| r.get::<_, i64>(0),
        )
        .optional()
        .ok()
        .flatten()
        .is_some()
}

/// Whether `p` is the owner's merge question of a pull request that was
/// merged or closed since it was asked (a `land.merged` or `land.pr-closed`
/// event of that project's pull request as new as the question). A yes on
/// it is stale: nothing is left to merge, so it queues no job.
pub fn is_settled_merge_question(conn: &rusqlite::Connection, p: &crate::posts::Post) -> bool {
    use rusqlite::OptionalExtension;
    if p.kind != "question" {
        return false;
    }
    let Some(number) = merge_question_number(&p.summary) else {
        return false;
    };
    conn.query_row(
        "SELECT 1 FROM events WHERE action IN ('land.merged', 'land.pr-closed')
         AND json_valid(detail) AND json_extract(detail, '$.number') = ?
         AND COALESCE(NULLIF(json_extract(detail, '$.project'), ''), subject) = ?
         AND at >= ? LIMIT 1",
        rusqlite::params![number, p.project, p.date],
        |r| r.get::<_, i64>(0),
    )
    .optional()
    .ok()
    .flatten()
    .is_some()
}

/// Whether `post_id` is the security watcher's finding about a major
/// dependency upgrade: the one test the hub and the runner share, read from
/// the `security.major` event the watcher writes with the post it told,
/// never from the finding's words (PR #278 review).
pub fn is_security_major_finding(conn: &rusqlite::Connection, post_id: &str) -> bool {
    use rusqlite::OptionalExtension;
    conn.query_row(
        "SELECT 1 FROM events WHERE action = 'security.major' AND json_extract(detail, '$.post') = ? LIMIT 1",
        [post_id],
        |r| r.get::<_, i64>(0),
    )
    .optional()
    .ok()
    .flatten()
    .is_some()
}

/// The posts that are the watcher's major-upgrade findings, of `project`
/// or of every project ([`is_security_major_finding`] for every post at
/// once).
pub fn security_major_findings(
    conn: &rusqlite::Connection,
    project: Option<&str>,
) -> rusqlite::Result<std::collections::BTreeSet<String>> {
    let mut stmt = conn.prepare(
        "SELECT json_extract(detail, '$.post') FROM events WHERE action = 'security.major' AND (?1 IS NULL OR subject = ?1)",
    )?;
    let rows = stmt.query_map([project], |r| r.get::<_, Option<String>>(0))?;
    let mut out = std::collections::BTreeSet::new();
    for r in rows {
        if let Some(id) = r? {
            out.insert(id);
        }
    }
    Ok(out)
}

/// The answers the security watcher writes on a major-upgrade finding, for
/// one posted before it wrote them (an older finding has no `Recommended:`
/// line): with `dependencies.major_updates = ask` such a finding is the
/// owner's, and the owner answers with one pick.
pub const SECURITY_MAJOR_ANSWERS: &str = "Yes: Upgrade it\nNo: Leave it to me\nRecommended: Yes - the job lands only when the project's checks pass on the new major\n";

/// `body` with the watcher's answers to a major upgrade appended when it
/// names none ready to pick ([`crate::ask_options`]).
pub fn with_security_major_answers(body: &str) -> String {
    if crate::ask_options::ask_options(body).ready() {
        return body.to_string();
    }
    format!("{}\n\n{SECURITY_MAJOR_ANSWERS}", body.trim_end())
}

/// The answers of the improvement loop's flat-fixture pause
/// (hive-evolve flat_gate): the owner's call, like the loop's stop.
pub const FLAT_PAUSE_ANSWERS: &str = "Yes: Run more cycles - the loop plans again with the fixtures as they are and asks again after as many tied cycles\nNo: Keep it paused - the loop waits until a fixture whose score moves is enabled\nRecommended: No - more tied cycles cost worker runs and teach nothing until a fixture tells variants apart\n";

/// The answers a question of the daemon offers when its body names none
/// (TASK-129: the owner answers every question with one pick). The daemon
/// asks about this machine - a login, a hand, a held drain - which a person
/// fixes on the machine; a lead seat or a toolkit entry carries a marker
/// line, and a yes acts on it.
pub fn daemon_default_answers(body: &str) -> &'static str {
    static MARKER: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r"(?m)^[ \t]*(lead-role|toolkit):[ \t]*\S").expect("daemon marker regex")
    });
    match MARKER.captures(body).map(|c| c[1].to_string()).as_deref() {
        Some("lead-role") => {
            "Yes: Seat the lead - the daemon seats the lead role the marker line names; it fixes what it can and never decides for you\n\
No: Not now - no lead is seated; the daemon may suggest it again later\n\
Recommended: Yes - nobody owns this concern now, and a lead can be removed again with one command\n"
        }
        Some("toolkit") => {
            "Yes: Add it - the daemon adds the tool or skill the marker line names (a server that needs a secret waits until you put it in place)\n\
No: Not now - nothing is added; the daemon may suggest it again later\n\
Recommended: Yes - the project shows the signal it answers, and it can be removed again with one command\n"
        }
        _ => {
            "Yes: Hand it to an agent - a job looks into what it names and reports back\n\
No: I handle it - the question closes; the daemon asks again if it still holds\n\
Recommended: No - it is about this machine; do what the post says on it\n"
        }
    }
}

/// Whether `kind`/`agent`/`summary` is a question the daemon asked for a
/// person to act on at the machine (a restart drain, a sign-in, a lead
/// seat, the toolkit): the owner's, answered with the daemon's own answers
/// when it names none. Two questions are the exception: the daemon posts
/// them, but they ask the project's lead for a routine decision, so they
/// are the lead's like any other routine ask - the planner's stuck-thread
/// question (TASK-149 item 5) and the question about a held card that names
/// no hard stop (hive-runner recover.rs `post_hold_question`).
pub fn daemon_owner_question(kind: &str, agent: &str, summary: &str) -> bool {
    let summary = summary.trim();
    kind == "question"
        && agent == "daemon"
        && !summary.starts_with(hive_store::STUCK_THREAD_SUMMARY)
        && !summary.starts_with(hive_store::HELD_CARD_SUMMARY)
}

/// `body` with the answers the owner picks from when the asker wrote
/// none ready to pick: the watcher's for a major upgrade (`major`), the
/// loop's for its flat-fixture pause, the daemon's for a question the
/// daemon asked (`agent`), also one posted before it wrote answers. Any
/// other body comes back as it is.
pub fn with_default_owner_answers(
    kind: &str,
    agent: &str,
    summary: &str,
    body: &str,
    major: bool,
) -> String {
    if major {
        return with_security_major_answers(body);
    }
    if crate::ask_options::ask_options(body).ready() {
        return body.to_string();
    }
    // The loop's stop keeps the console's own pair (keep paused, carry
    // on). The daemon asks it, and the daemon's "Hand it to an agent" would
    // record a yes: the loop would run on past its stop with no job started.
    if kind == "question" && summary == hive_store::EVOLUTION_STOP_SUMMARY {
        return body.to_string();
    }
    if kind == "question" && summary == hive_store::EVOLUTION_FLAT_SUMMARY {
        return format!("{}\n\n{FLAT_PAUSE_ANSWERS}", body.trim_end());
    }
    if daemon_owner_question(kind, agent, summary) {
        return format!("{}\n\n{}", body.trim_end(), daemon_default_answers(body));
    }
    body.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_ask_on_the_commons_is_the_owners() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE posts (id TEXT PRIMARY KEY, project TEXT);
             CREATE TABLE compute_requests (proposal_post TEXT);
             INSERT INTO posts VALUES ('p-commons', 'commons'), ('p-proj', 'proj');",
        )
        .unwrap();
        let ask = |id| owner_only_ask(&conn, id, "proposal", "Rename the helper?", "");
        assert_eq!(ask("p-commons"), "is on the commons, which has no lead");
        assert_eq!(ask("p-proj"), "");
    }

    /// TASK-149 items 2, 3 and 7: each routine phrase the net caught
    /// beside the real ask it still catches.
    #[test]
    fn the_net_lets_routine_phrases_through_and_keeps_the_real_ones() {
        for (summary, body, want) in [
            // "a month" is a frequency, not a price.
            (
                "Fix the flaky upload test?",
                "It failed twice a month since August.",
                "",
            ),
            ("Keep the plan?", "It costs 40 a month.", "is about money"),
            (
                "Keep the runner?",
                "Hosting runs 12 per month.",
                "is about money",
            ),
            // Agreement is no purchase.
            (
                "Rename the parser?",
                "We have the team's buy-in on the new name.",
                "",
            ),
            ("Buy a domain for the docs?", "", "is about money"),
            // Something that works in production is not shipped by the ask.
            (
                "Keep the retry?",
                "The old retry works in prod; keep it.",
                "",
            ),
            (
                "Go ahead?",
                "Roll it out in production tonight.",
                "is about publication",
            ),
            (
                "Go ahead?",
                "Ship it to prod tonight.",
                "is about publication",
            ),
            // A Tier 2 ruled out is not one.
            ("Split the module?", "This is Tier 1 work, not Tier 2.", ""),
            (
                "Tier 2: move the store to Postgres?",
                "",
                "is about a Tier 2 decision",
            ),
            // The goal panel is a part of the console, not the goal.
            (
                "Fix the layout?",
                "Update the goal panel so the text wraps.",
                "",
            ),
            (
                "Update the goal to name the console?",
                "",
                "is about a Tier 2 decision",
            ),
            // Code that handles secrets is not a secret.
            (
                "Tidy the redactor?",
                "It simplifies the secrets handling in hive-bus.",
                "",
            ),
            (
                "Rotate the secrets of the deploy?",
                "",
                "is about credentials",
            ),
            // A pipeline finding's log tail quotes the workflow's env.
            (
                "CI is red on main",
                "Failed: ci.\n\nci, last lines of the failed steps:\n\n    env:\n      GITHUB_TOKEN: ***\n    error: test failed\n\nFix the test.",
                "",
            ),
            (
                "Fix the test?",
                "Logs:\n\n```\nrm -rf target && cargo publish --dry-run\n```\n\nThe test reads a stale fixture.",
                "",
            ),
            (
                "CI is red on main",
                "Put GITHUB_TOKEN in the recipe?\n\n    error: no token\n",
                "is about credentials",
            ),
            // Item 3: sending something outside the machine is publication.
            ("Email the customer the report?", "", "is about publication"),
            (
                "Go on?",
                "Send the report to the customers tonight.",
                "is about publication",
            ),
            ("Fix the e-mail template's footer?", "", ""),
            ("Go on?", "Send the report to the lead.", ""),
            // Item 7: the none word goes from a none line, a space after it
            // or not, and the rest of the line is read.
            (
                "Go on?",
                "Hard stop: n/a,deletes the release tags\n",
                "is about a destructive or irreversible act",
            ),
            (
                "Go on?",
                "Hard stop: none,deletes the release tags\n",
                "is about a destructive or irreversible act",
            ),
            ("Go on?", "Hard stop: n/a,renames the helper\n", ""),
        ] {
            assert_eq!(
                hard_stop_ask("question", summary, body),
                want,
                "{summary} / {body}"
            );
        }
    }

    #[test]
    fn a_major_upgrade_is_named_by_the_watchers_event_and_gets_its_answers() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE events (seq INTEGER PRIMARY KEY, action TEXT, subject TEXT, detail TEXT);
             INSERT INTO events (action, subject, detail) VALUES ('security.major', 'one', '{\"post\":\"P-major\"}');
             INSERT INTO events (action, subject, detail) VALUES ('security.unfixable', 'one', '{\"post\":\"P-unfixable\"}');",
        )
        .unwrap();
        assert!(is_security_major_finding(&conn, "P-major"));
        assert!(!is_security_major_finding(&conn, "P-unfixable"));
        assert!(!is_security_major_finding(&conn, "P-words-only"));
        let all = security_major_findings(&conn, None).unwrap();
        assert_eq!(all.into_iter().collect::<Vec<_>>(), vec!["P-major"]);
        assert!(
            security_major_findings(&conn, Some("two"))
                .unwrap()
                .is_empty()
        );
        // An older finding without answers gets the watcher's; one with
        // answers keeps its own.
        let o = crate::ask_options::ask_options(&with_security_major_answers("Dependabot #7."));
        assert!(o.ready());
        assert_eq!(o.options[0].label, "Upgrade it");
        let own =
            "Dependabot #20.\n\nYes: Upgrade it\nNo: Leave it to me\nRecommended: No - not yet";
        assert_eq!(with_security_major_answers(own), own);
    }

    /// The classes the PR #278 review found the word list missed, one line
    /// each, and the explicit `Hard stop:` line that is always honoured.
    #[test]
    fn the_hard_stop_net_catches_the_classes_and_the_explicit_line_wins() {
        for (text, want) in [
            ("Move to the $26/month plan?", "is about money"),
            ("It costs 40 USD a month.", "is about money"),
            ("Buy a domain for the site?", "is about money"),
            ("Rent a GPU box for the evals?", "is about money"),
            ("Switch to the paid tier of the API?", "is about money"),
            ("Rotate the GitHub PAT?", "is about credentials"),
            ("Put OPENAI_API_KEY in the recipe?", "is about credentials"),
            ("Ship to prod tonight?", "is about publication"),
            ("Make this repo public?", "is about publication"),
            ("Cut the 1.0 release?", "is about publication"),
            ("Send an e-mail to the beta users?", "is about publication"),
            (
                "Delete the old branches?",
                "is about a destructive or irreversible act",
            ),
            (
                "Run git push --force on main?",
                "is about a destructive or irreversible act",
            ),
            (
                "Drop the events table?",
                "is about a destructive or irreversible act",
            ),
            (
                "Delete the v0 tags and releases?",
                "is about a destructive or irreversible act",
            ),
            ("Change the project goal?", "is about a Tier 2 decision"),
            (
                "Amend the constitution for the new loop?",
                "is about a Tier 2 decision",
            ),
            (
                "Tier 2: move the store to Postgres?",
                "is about a Tier 2 decision",
            ),
            (
                "Owner-only: rename the product?",
                "is about a Tier 2 decision",
            ),
            (
                "Switch the licence to Apache-2.0?",
                "is about a Tier 2 decision",
            ),
        ] {
            assert_eq!(hard_stop_ask("question", text, ""), want, "{text}");
        }
        // Routine words stay the lead's.
        for text in [
            "Delete the unused helper?",
            "Fix the production build warning?",
            "Raise the test timeout to 30 s?",
            "Bump the patch release notes wording?",
        ] {
            assert_eq!(hard_stop_ask("question", text, ""), "", "{text}");
        }
        // The explicit line is the rule; the words are only the net.
        assert_eq!(
            hard_stop_ask(
                "question",
                "Go ahead with it?",
                "Why: see the thread.\nHard stop: money\n"
            ),
            "names a hard stop: money"
        );
        assert_eq!(
            hard_stop_ask("question", "Hard stop: credentials - the deploy key", ""),
            "names a hard stop: credentials"
        );
        // `Hard stop: none` says there is none: the words decide, as without
        // the line (second review of pull request 278).
        assert_eq!(
            hard_stop_ask(
                "handoff",
                "Tidy the helper",
                "Hard stop: none\nRemove the unused helper function.\n"
            ),
            ""
        );
        assert_eq!(
            hard_stop_ask(
                "question",
                "Clean up?",
                "Hard stop: n/a\nThis force-pushes main.\n"
            ),
            "is about a destructive or irreversible act"
        );
        // A none line is still read for what follows on it: the words, and
        // the paths and names only the owner decides on.
        assert_eq!(
            hard_stop_ask(
                "question",
                "Go on?",
                "Hard stop: none - Delete the old release tags?\n"
            ),
            "is about a destructive or irreversible act"
        );
        assert_eq!(
            hard_stop_ask(
                "question",
                "Go on?",
                "Hard stop: none, but it deletes the release tags\n"
            ),
            "is about a destructive or irreversible act"
        );
        assert!(
            !hard_stop_ask(
                "suggestion",
                "Tidy the workflow",
                "Hard stop: none - edits .github/workflows/ci.yml\n"
            )
            .is_empty()
        );
        assert!(!hard_stop_ask("suggestion", "Hard stop: none - accept ADR-081", "").is_empty());
        // A line that says none does not hide a line that names one.
        assert_eq!(
            hard_stop_ask(
                "question",
                "Go on?",
                "Hard stop: none\nLater in the thread:\nHard stop: money\n"
            ),
            "names a hard stop: money"
        );
        // Two phrases the net caught before it was widened, and lost.
        assert_eq!(
            hard_stop_ask("question", "Remove them?", "Delete the repos we left."),
            "is about a destructive or irreversible act"
        );
        assert_eq!(
            hard_stop_ask("question", "Open it up?", "Make public the roadmap."),
            "is about publication"
        );
        // The loop's flat-fixture pause is the owner's like its stop.
        assert_eq!(
            hard_stop_ask("question", hive_store::EVOLUTION_FLAT_SUMMARY, ""),
            "the evolution loop paused (flat fixtures)"
        );
        let answered = with_default_owner_answers(
            "question",
            "evolve",
            hive_store::EVOLUTION_FLAT_SUMMARY,
            "paused",
            false,
        );
        assert!(
            crate::ask_options::ask_options(&answered).ready(),
            "{answered}"
        );
    }

    /// A daemon question without answers, also one from before it wrote
    /// them, is shown with the daemon's own; a lead seat and a toolkit
    /// entry say what a yes does there and recommend it.
    #[test]
    fn a_daemon_question_gets_the_daemons_answers() {
        let login =
            with_default_owner_answers("question", "daemon", "Login wanted", "Sign in.", false);
        let o = crate::ask_options::ask_options(&login);
        assert!(o.ready(), "{login}");
        assert!(login.contains("Hand it to an agent"), "{login}");
        let seat = with_default_owner_answers(
            "question",
            "daemon",
            "Seat a security lead?",
            "Nobody owns it.\n\nlead-role: proj security\n",
            false,
        );
        assert!(seat.contains("Yes: Seat the lead"), "{seat}");
        assert!(seat.contains("Recommended: Yes"), "{seat}");
        let tool = with_default_owner_answers(
            "question",
            "daemon",
            "Connect GitHub?",
            "toolkit: proj tool github\n",
            false,
        );
        assert!(tool.contains("Yes: Add it"), "{tool}");
        // An agent's bare question is left as it is: it goes to its lead.
        assert_eq!(
            with_default_owner_answers("question", "proj-lead", "Go on?", "Bare.", false),
            "Bare."
        );
        // The loop's stop is the daemon's question too, and keeps the
        // console's own pair: "Hand it to an agent" would record a yes and
        // the loop would run on (second review of pull request 278).
        let stop = with_default_owner_answers(
            "question",
            "daemon",
            hive_store::EVOLUTION_STOP_SUMMARY,
            "The loop stopped: a constraint was violated.",
            false,
        );
        assert_eq!(stop, "The loop stopped: a constraint was violated.");
        assert!(!crate::ask_options::ask_options(&stop).ready());
    }

    /// The daemon posts two questions that ask the project's lead, not a
    /// person at the machine: the planner's stuck thread and a held card
    /// that names no hard stop. Neither gets the daemon's own answers
    /// ("Hand it to an agent"), which only the owner picks.
    #[test]
    fn the_daemons_held_card_and_stuck_thread_questions_are_the_leads() {
        let held = format!("{} the count falls", hive_store::HELD_CARD_SUMMARY);
        let stuck = format!(
            "{} 3 worker jobs in a row changed no code; lead decision needed",
            hive_store::STUCK_THREAD_SUMMARY
        );
        for summary in [held.as_str(), stuck.as_str(), "  Held card: padded"] {
            assert!(
                !daemon_owner_question("question", "daemon", summary),
                "{summary}"
            );
            assert_eq!(
                with_default_owner_answers("question", "daemon", summary, "Bare.", false),
                "Bare.",
                "{summary}"
            );
        }
        // Any other question of the daemon's stays the owner's, the held
        // card at a hard stop among them.
        for summary in ["Login wanted", "Needs the owner: the count falls"] {
            assert!(
                daemon_owner_question("question", "daemon", summary),
                "{summary}"
            );
        }
        // Only the daemon's question counts: an agent's is its lead's anyway.
        assert!(!daemon_owner_question("question", "aurora", "Login wanted"));
        assert!(!daemon_owner_question("finding", "daemon", "Login wanted"));
    }

    #[test]
    fn routine_asks_are_the_leads_and_hard_stops_the_owners() {
        for (kind, summary, body, want) in [
            // Routine: the lead decides these whatever owner.presence says.
            (
                "question",
                "Retry the flaky landing?",
                "The worker stopped because this needs a real decision or crosses a hard stop.\n\nRetry the flaky landing?\n",
                "",
            ),
            (
                "question",
                "Ship the rename?",
                "Yes: Rename it\nNo: Keep it",
                "",
            ),
            (
                "handoff",
                "Run the queued cleanup?",
                "Tier 1 work in crates/hive-runner.",
                "",
            ),
            (
                "suggestion",
                "Retire the obsolete stress-test suggestion",
                "It no longer applies at HEAD.",
                "",
            ),
            (
                "finding",
                "Dependabot #30 (low): no patched version of hono exists yet",
                "Yes: Look for a way around it\nNo: Keep watching",
                "",
            ),
            // Hard stops: these wait for the owner on the Sessions strip.
            (
                "question",
                hive_store::EVOLUTION_STOP_SUMMARY,
                "",
                "the evolution loop stopped (ADR-043)",
            ),
            (
                "question",
                "Raise the cap?",
                "hive settings set compute.max_vms 3",
                "changes compute.max_vms",
            ),
            (
                "question",
                "Merge pull request #224?",
                "Why it waits for you:\n- touches .github/workflows/checks.yml",
                "points at .github/",
            ),
            ("suggestion", "Accept ADR-071?", "", "names ADR-071"),
            (
                "suggestion",
                "Pair the VM",
                "pair: vm1\n",
                "authorizes a command (ADR-021)",
            ),
            (
                "question",
                "Keep the VM size or move to a 4-core one?",
                "A bigger VM costs money every hour.",
                "is about money",
            ),
            (
                "finding",
                "For the owner: the Homebrew tap is live",
                "The token that lets a release write its formulae is yours to place.",
                "is about credentials",
            ),
            (
                "question",
                "Put the new wording on hivefleet.dev now?",
                "It is a publication, so it is the owner's.",
                "is about publication",
            ),
            (
                "question",
                "Clean up the old runs?",
                "This force-pushes main and cannot be undone.",
                "is about a destructive or irreversible act",
            ),
            (
                "question",
                "Go on?",
                "This crosses a hard stop.",
                "names a hard stop",
            ),
            // A path is not an act, and a time budget is not money.
            (
                "handoff",
                "Finish the bicep lint",
                "Edit deploy/azure/main.bicep and scripts/publish.sh; the token budget of the brief is fine.",
                "",
            ),
        ] {
            assert_eq!(hard_stop_ask(kind, summary, body), want, "{summary}");
        }
    }
}
