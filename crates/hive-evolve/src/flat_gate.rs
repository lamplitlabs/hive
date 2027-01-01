//! The flat-fixture gate. When a project's last `evolve.flat_cycles`
//! experiment cycles all tied (no variant moved its composite score past the
//! row's tolerance, so none was an improvement or a regression), the
//! fixtures are not telling a better variant from a worse one:
//! every further cycle costs a worker run and a measurement and teaches
//! nothing. The gate pauses the loop with one owner question on the project's
//! `evolution/loop-gate` thread. A fixture enabled since the streak began, or
//! the owner's answer or yes on that question (never an agent's: the pause
//! is the owner's like the stop), lets the loop run again; after a
//! review, `evolve.flat_cycles` new tied cycles must accumulate before it asks
//! again. The owner's No ("keep it paused") is no review: the No-decided
//! question stays the gate's open question, so the next plan pass neither
//! asks again nor reviews it itself (TASK-149). The gate is a pure read:
//! `plan` posts the question, the way it posts
//! the failed-experiment gate's.
//!
//! Judge noise is not a signal either way. A cycle is read fixture by fixture
//! from its archived matrix, leaving out the fixtures the discard dispute
//! scored as a tie and those that scored the same baseline commit two ways
//! inside the window: such a fixture neither breaks a streak (a difference it
//! reports is noise) nor makes one (its tie was a verdict, not a reading).
//! A fixture that flips the same commit both ways twice is retired by the
//! healer ([`crate::heal`]), with an event and a finding on the board. A
//! diff-scoped fixture's base is measured in each card's own scope, so its
//! base score is never compared across cycles: two cards on one commit that
//! touch different files score it two ways by design, not as noise.

use anyhow::Result;
use rusqlite::{OptionalExtension, params};

/// Summary of the owner question the gate asks for. The board coalesces open
/// owner questions by summary and the gate finds its own by it.
pub const FLAT_SUMMARY: &str = hive_store::EVOLUTION_FLAT_SUMMARY;

/// The setting that sizes the window: tied cycles in a row before the gate
/// fires; 0 turns the gate off and anything below 2 counts as 2.
pub const FLAT_CYCLES_SETTING: &str = "evolve.flat_cycles";

/// One archived experiment cycle of a flat streak.
#[derive(Debug, Clone, PartialEq)]
pub struct FlatCycle {
    pub id: String,
    pub baseline_score: f64,
    pub variant_score: f64,
    pub at: String,
    /// Whether the cycle was flat: its composite moved less than the row's
    /// tolerance (the Keep rule scored it neutral), or the fixtures that
    /// count read it as a tie. Only an improvement or a regression breaks a
    /// streak.
    pub tied: bool,
    /// The fixtures left out of that reading: disputed in this cycle, or
    /// scoring the same baseline commit two ways inside the window.
    pub skipped: Vec<String>,
}

/// The note the discard dispute leaves on a fixture scored as a tie.
const DISPUTED_NOTE: &str = "scored as a tie";

/// The window that fires the gate: the project's last N experiment cycles,
/// newest first, every one a tie, with no enabled fixture and no reviewed gate
/// question dated at or after the oldest of them.
#[derive(Debug, Clone, PartialEq)]
pub struct FlatStreak {
    pub cycles: Vec<FlatCycle>,
}

const QUESTION_SQL: &str = "q.project = ? AND q.kind = 'question' AND q.summary = ?";

/// The owner reviewed the question: said yes to it, answered it, or answered
/// later in its thread. The pause is the owner's like the loop's stop
/// (PR #278 review): only a human's answer counts, or the loop's own
/// heal and self-review answers (`evolve.heal`, `evolve.flat_wait_hours`,
/// which the owner sets); an agent's answer or a `no` leaves it paused.
const REVIEWED_SQL: &str =
    "(EXISTS (SELECT 1 FROM decisions d WHERE d.post_id = q.id AND d.answer = 'yes')
	OR EXISTS (SELECT 1 FROM posts a WHERE a.kind = 'answer' AND a.project = q.project
		AND (a.on_post = q.id OR (a.area = q.area AND a.thread = q.thread AND a.date > q.date))
		AND (a.agent = 'human' OR a.agent LIKE 'human:%'
			OR a.summary LIKE 'Evolution healed:%' OR a.summary LIKE 'Evolution resumed:%'
			OR a.summary LIKE 'Reviewed by the loop:%')))";

/// The review happened inside the window: the question itself, the decision
/// on it, or the answer to it is dated at or after the window's oldest cycle.
/// A review is a point in time; after it, a whole new window of tied cycles
/// must accumulate before the gate asks again, whichever question it lands
/// on (the gate coalesces onto an open question however old).
const REVIEWED_SINCE_SQL: &str = "(q.date >= ?3
	OR EXISTS (SELECT 1 FROM decisions d WHERE d.post_id = q.id AND d.answer = 'yes' AND d.decided_at >= ?3)
	OR EXISTS (SELECT 1 FROM posts a WHERE a.kind = 'answer' AND a.project = q.project AND a.date >= ?3
		AND (a.on_post = q.id OR (a.area = q.area AND a.thread = q.thread AND a.date > q.date))
		AND (a.agent = 'human' OR a.agent LIKE 'human:%'
			OR a.summary LIKE 'Evolution healed:%' OR a.summary LIKE 'Evolution resumed:%'
			OR a.summary LIKE 'Reviewed by the loop:%')))";

/// Closed without a review: the owner-inbox retire sweep ends a duplicate
/// question with a `result` post.
const CLOSED_SQL: &str =
    "EXISTS (SELECT 1 FROM posts r WHERE r.kind = 'result' AND r.on_post = q.id)";

/// The pause's own closure rule (TASK-149): the owner's No writes a
/// `declined` result on the question, but No means "keep it paused", so that
/// result does not close it - the question stays the gate's open question
/// and the next plan pass coalesces on it instead of asking again. Any other
/// result on it (the retire sweep's) still closes it.
const FLAT_CLOSED_SQL: &str =
    "EXISTS (SELECT 1 FROM posts r WHERE r.kind = 'result' AND r.on_post = q.id
	AND NOT (r.resolution = 'declined'
		AND EXISTS (SELECT 1 FROM decisions d WHERE d.post_id = q.id AND d.answer = 'no')))";

/// Whether the owner answered the gate's question No (keep it paused).
pub fn kept_paused(s: &hive_store::Store, question: &str) -> Result<bool> {
    if question.is_empty() {
        return Ok(false);
    }
    Ok(s.conn()?.query_row(
        "SELECT EXISTS (SELECT 1 FROM decisions WHERE post_id = ? AND answer = 'no')",
        [question],
        |r| r.get(0),
    )?)
}

/// The window size the store asks for: 0 when the gate is off.
pub fn flat_cycles(s: &hive_store::Store) -> usize {
    let n = s.setting_int(FLAT_CYCLES_SETTING);
    if n <= 0 { 0 } else { n.max(2) as usize }
}

pub fn tied(cycle: &FlatCycle) -> bool {
    cycle.tied
}

fn same_score(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9
}

/// Whether a cycle's composite stayed within its tolerance: neither an
/// improvement nor a regression by the Keep rule, so the cycle taught
/// nothing. A `+0.01` at tolerance `0.02` is flat.
fn within_tolerance(baseline: f64, variant: f64, tolerance: f64) -> bool {
    let delta = variant - baseline;
    delta > -tolerance && delta < tolerance
}

/// One archived row as the window reads it: `(id, baseline_score,
/// variant_score, tolerance, at, fixtures_json)`.
type WindowRow = (String, f64, f64, f64, String, String);

/// Whether a fixture counted inside the card's changed files on this
/// measurement: its base score is the card's own (`0.5` when the card
/// touched what it counts) and never comparable across cycles.
fn diff_scoped(scores: &crate::api::Scores, name: &str) -> bool {
    scores.diff_scoped.iter().any(|n| n == name)
}

/// The archived matrix of one row, as `(baseline, variant)`, when it has one.
fn archived_pair(fixtures_json: &str) -> Option<(crate::api::Scores, crate::api::Scores)> {
    let pair = serde_json::from_str::<crate::archive::ScorePair>(fixtures_json).ok()?;
    let baseline = crate::archive::public_scores(pair.baseline.as_ref()).ok()?;
    let variant = crate::archive::public_scores(pair.variant.as_ref()).ok()?;
    if baseline.fixtures.is_empty() || variant.fixtures.is_empty() {
        return None;
    }
    Some((baseline, variant))
}

/// Reads a window of archived rows ([`WindowRow`]) into cycles. A cycle
/// whose composite stayed within its tolerance is a tie: the Keep rule saw
/// neither an improvement nor a regression. One that moved past it is read
/// fixture by fixture from its archived matrix: a fixture that scored the
/// same baseline commit two ways inside the window, or that the dispute
/// scored as a tie in a cycle, is left out of that cycle's reading; a cycle
/// with no fixture left to read is a tie (nothing told the trees apart). A
/// row without an archived matrix is read from its totals.
fn read_window(rows: Vec<WindowRow>) -> Vec<FlatCycle> {
    let pairs: Vec<Option<(crate::api::Scores, crate::api::Scores)>> =
        rows.iter().map(|r| archived_pair(&r.5)).collect();
    // (name, kind) -> baseline commit -> the first score seen; a second
    // score on the same commit marks the fixture flaky in this window.
    let mut seen: std::collections::HashMap<
        (String, String),
        std::collections::HashMap<String, f64>,
    > = Default::default();
    let mut flaky: std::collections::HashSet<(String, String)> = Default::default();
    for (baseline, _) in pairs.iter().flatten() {
        if baseline.ref_name.is_empty() {
            continue;
        }
        for b in &baseline.fixtures {
            if diff_scoped(baseline, &b.name) {
                continue;
            }
            let key = (b.name.clone(), b.kind.clone());
            let first = *seen
                .entry(key.clone())
                .or_default()
                .entry(baseline.ref_name.clone())
                .or_insert(b.score);
            if !same_score(first, b.score) {
                flaky.insert(key);
            }
        }
    }
    rows.into_iter()
        .zip(pairs)
        .map(
            |((id, baseline_score, variant_score, tolerance, at, _), pair)| {
                let flat = within_tolerance(baseline_score, variant_score, tolerance);
                let (tied, skipped) = match pair {
                    None => (flat, Vec::new()),
                    Some((baseline, variant)) => {
                        let mut tied = true;
                        let mut skipped = Vec::new();
                        for b in &baseline.fixtures {
                            let Some(v) = variant
                                .fixtures
                                .iter()
                                .find(|v| v.name == b.name && v.kind == b.kind)
                            else {
                                continue;
                            };
                            if v.note.contains(DISPUTED_NOTE)
                                || flaky.contains(&(b.name.clone(), b.kind.clone()))
                            {
                                skipped.push(b.name.clone());
                                continue;
                            }
                            if !same_score(v.score, b.score) {
                                tied = false;
                            }
                        }
                        (tied || flat, skipped)
                    }
                };
                FlatCycle {
                    id,
                    baseline_score,
                    variant_score,
                    at,
                    tied,
                    skipped,
                }
            },
        )
        .collect()
}

/// The streak that fires the gate now, or `None` while the loop may plan:
/// the gate is off, fewer than N experiment cycles exist, one of the last N
/// moved, an enabled fixture is dated at or after the window's oldest cycle
/// (it was never measured by the whole window, so it may still discriminate),
/// or a gate question was reviewed inside the window (the question, its
/// decision or its answer dated at or after the window's oldest cycle).
/// Baseline refresh rows are not cycles: they tie by construction. Nor is an
/// experiment settled unmeasured: no fixture looked at it.
pub fn flat_streak(s: &hive_store::Store, project: &str) -> Result<Option<FlatStreak>> {
    let n = flat_cycles(s);
    if n == 0 {
        return Ok(None);
    }
    let conn = s.conn()?;
    let mut stmt = conn.prepare(&format!(
        "SELECT a.id, a.baseline_score, a.variant_score, a.tolerance, a.at, a.fixtures_json FROM evolution_archive a
		WHERE a.project = ? AND NOT {} AND a.sandbox != '{SETTLED_UNMEASURED}'
		ORDER BY a.at DESC, a.rowid DESC LIMIT ?",
        crate::status::BASELINE_ROW_SQL,
        SETTLED_UNMEASURED = crate::api::SETTLED_UNMEASURED
    ))?;
    let rows: Vec<WindowRow> = stmt
        .query_map(params![project, n as i64], |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
            ))
        })?
        .collect::<rusqlite::Result<_>>()?;
    let cycles = read_window(rows);
    if cycles.len() < n || !cycles.iter().all(tied) {
        return Ok(None);
    }
    let oldest = cycles[cycles.len() - 1].at.clone();
    let newer_fixture: bool = conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM evolution_fixtures WHERE project = ? AND enabled = 1 AND at >= ?)",
        params![project, oldest],
        |r| r.get(0),
    )?;
    if newer_fixture {
        return Ok(None);
    }
    let reviewed: bool = conn.query_row(
        &format!(
            "SELECT EXISTS (SELECT 1 FROM posts q WHERE {QUESTION_SQL} AND {REVIEWED_SQL} AND {REVIEWED_SINCE_SQL})"
        ),
        params![project, FLAT_SUMMARY, oldest],
        |r| r.get(0),
    )?;
    if reviewed {
        return Ok(None);
    }
    Ok(Some(FlatStreak { cycles }))
}

/// `(question, reason)`: both empty while the loop may plan. When the gate
/// fires, `question` is the open gate question to coalesce on, or empty when
/// the caller should post one, and `reason` says what was measured.
pub fn flat_fixture_gate(s: &hive_store::Store, project: &str) -> Result<(String, String)> {
    let Some(streak) = flat_streak(s, project)? else {
        return Ok((String::new(), String::new()));
    };
    Ok((open_flat_question(s, project)?, flat_reason(&streak)))
}

/// The gate's newest question that nobody has reviewed or closed, or empty.
/// A question the owner answered No is still open: the No keeps the pause
/// (it is no review), so the gate waits on that question rather than asking
/// the owner the same thing again.
pub fn open_flat_question(s: &hive_store::Store, project: &str) -> Result<String> {
    let conn = s.conn()?;
    Ok(conn
        .query_row(
            &format!(
                "SELECT q.id FROM posts q WHERE {QUESTION_SQL} AND NOT {REVIEWED_SQL} AND NOT {FLAT_CLOSED_SQL}
				ORDER BY q.date DESC, q.id DESC LIMIT 1"
            ),
            params![project, FLAT_SUMMARY],
            |r| r.get(0),
        )
        .optional()?
        .unwrap_or_default())
}

/// Whether an owner question other than this gate's is open on the
/// project's `evolution/loop-gate` thread: STOP, a hard stop, an
/// instruction-shaped post. Every gate on that thread reads a later answer
/// in it as its review, so the loop writes no answer there while one waits.
pub fn other_owner_question_open(s: &hive_store::Store, project: &str) -> Result<bool> {
    let conn = s.conn()?;
    Ok(conn.query_row(
        &format!(
            "SELECT EXISTS (SELECT 1 FROM posts q WHERE q.project = ? AND q.kind = 'question'
			AND q.area = 'evolution' AND q.thread = 'loop-gate' AND q.summary != ?
			AND NOT {REVIEWED_SQL} AND NOT {CLOSED_SQL})"
        ),
        params![project, FLAT_SUMMARY],
        |r| r.get(0),
    )?)
}

pub fn flat_reason(streak: &FlatStreak) -> String {
    let ids: Vec<&str> = streak.cycles.iter().rev().map(|c| c.id.as_str()).collect();
    let mut skipped: Vec<&str> = streak
        .cycles
        .iter()
        .flat_map(|c| c.skipped.iter().map(String::as_str))
        .collect();
    skipped.sort_unstable();
    skipped.dedup();
    let noise = if skipped.is_empty() {
        String::new()
    } else {
        format!(
            "; {} left out as judge noise - disputed, or scoring the same baseline commit two ways in the window",
            skipped.join(", ")
        )
    };
    format!(
        "the last {} experiment cycles all tied (no variant moved past its tolerance in {}{noise}); the fixtures cannot tell a better variant from a worse one, so the loop pauses until a fixture whose score moves is added or the question is answered",
        streak.cycles.len(),
        ids.join(", ")
    )
}

/// What the archive shows about one fixture across a project's experiment
/// cycles (a held-out fixture by its archive name, `H1`, `H2`, ...). The
/// owner reads it to pick the fixture to replace: one that never told a
/// variant from its baseline cannot pick a variant, and one that scored a
/// frozen tree two ways reports differences that are not signal.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct FixtureEvidence {
    pub name: String,
    /// Cycles whose archived matrix scored it on both trees.
    pub cycles: usize,
    /// Cycles where the variant scored differently from its baseline.
    pub told_apart: usize,
    /// Times its baseline score changed along with the baseline commit: it
    /// moves with the default branch, whatever the experiments do.
    pub moved_with_main: usize,
    /// It scored the same baseline commit two ways.
    pub flaky: bool,
    /// The most times its score on one baseline commit changed from one
    /// cycle to the next; two is a flip both ways, and the healer retires
    /// the fixture.
    pub flips: usize,
    /// Cycles where the discard dispute scored it as a tie.
    pub disputed: usize,
}

/// Flips on one commit at which the healer retires a fixture.
pub const RETIRE_FLIPS: usize = 2;

/// The evidence for every fixture the project's archived experiment cycles
/// scored, oldest cycle first, in the order the fixtures first appeared.
pub fn fixture_evidence(s: &hive_store::Store, project: &str) -> Result<Vec<FixtureEvidence>> {
    fixture_evidence_since(s, project, "")
}

/// [`fixture_evidence`] from the cycles archived at or after `since` (an
/// RFC 3339 time; empty for all of them).
pub fn fixture_evidence_since(
    s: &hive_store::Store,
    project: &str,
    since: &str,
) -> Result<Vec<FixtureEvidence>> {
    let conn = s.conn()?;
    let mut stmt = conn.prepare(&format!(
        "SELECT a.fixtures_json FROM evolution_archive a
		WHERE a.project = ? AND a.at >= ? AND NOT {}
		ORDER BY a.at ASC, a.rowid ASC",
        crate::status::BASELINE_ROW_SQL
    ))?;
    let rows: Vec<String> = stmt
        .query_map(params![project, since], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    let mut out: Vec<FixtureEvidence> = Vec::new();
    // Per fixture: the last baseline (commit, score) and, per baseline
    // commit, the last score seen there and the flips so far.
    let mut last: Vec<(String, f64)> = Vec::new();
    let mut by_commit: Vec<std::collections::HashMap<String, (f64, usize)>> = Vec::new();
    for json in rows {
        let Ok(pair) = serde_json::from_str::<crate::archive::ScorePair>(&json) else {
            continue;
        };
        let (Ok(baseline), Ok(variant)) = (
            crate::archive::public_scores(pair.baseline.as_ref()),
            crate::archive::public_scores(pair.variant.as_ref()),
        ) else {
            continue;
        };
        for b in &baseline.fixtures {
            let Some(v) = variant
                .fixtures
                .iter()
                .find(|v| v.name == b.name && v.kind == b.kind)
            else {
                continue;
            };
            let i = match out.iter().position(|e| e.name == b.name) {
                Some(i) => i,
                None => {
                    out.push(FixtureEvidence {
                        name: b.name.clone(),
                        ..Default::default()
                    });
                    last.push((String::new(), f64::NAN));
                    by_commit.push(Default::default());
                    out.len() - 1
                }
            };
            let e = &mut out[i];
            e.cycles += 1;
            if v.note.contains(DISPUTED_NOTE) {
                e.disputed += 1;
            } else if (v.score - b.score).abs() > 1e-9 {
                e.told_apart += 1;
            }
            // A diff-scoped base is measured in the card's own scope, so its
            // score belongs to that cycle alone: another card on the same
            // commit scores it differently by design, which is neither a
            // flip nor a move with the default branch.
            if diff_scoped(&baseline, &b.name) {
                continue;
            }
            let (commit, score) = &last[i];
            if !commit.is_empty() && *commit != baseline.ref_name && (b.score - score).abs() > 1e-9
            {
                e.moved_with_main += 1;
            }
            last[i] = (baseline.ref_name.clone(), b.score);
            if !baseline.ref_name.is_empty() {
                let entry = by_commit[i]
                    .entry(baseline.ref_name.clone())
                    .or_insert((b.score, 0));
                if (entry.0 - b.score).abs() > 1e-9 {
                    *entry = (b.score, entry.1 + 1);
                    e.flaky = true;
                    e.flips = e.flips.max(entry.1);
                }
            }
        }
    }
    Ok(out)
}

/// One fixture's evidence as the question body shows it.
pub fn evidence_line(e: &FixtureEvidence) -> String {
    let mut line = if e.told_apart == 0 {
        format!(
            "told no variant from its baseline in {} cycle{}",
            e.cycles,
            if e.cycles == 1 { "" } else { "s" }
        )
    } else {
        format!(
            "told a variant from its baseline in {} of {} cycles",
            e.told_apart, e.cycles
        )
    };
    if e.moved_with_main > 0 {
        line.push_str(&format!(
            "; moved {} time{} with the default branch",
            e.moved_with_main,
            if e.moved_with_main == 1 { "" } else { "s" }
        ));
    }
    if e.flaky {
        line.push_str(
            "; scored the same baseline commit two ways, so a difference it reports is not a signal on its own",
        );
    }
    if e.disputed > 0 {
        line.push_str(&format!(
            "; scored as a tie by the discard dispute in {} cycle{}",
            e.disputed,
            if e.disputed == 1 { "" } else { "s" }
        ));
    }
    line
}

/// The one sentence `hive evolve status` adds to the gate's reason: what
/// the archive says about the fixtures, or empty before any cycle was scored.
pub fn evidence_summary(evidence: &[FixtureEvidence]) -> String {
    let scored: Vec<&FixtureEvidence> = evidence.iter().filter(|e| e.cycles > 0).collect();
    if scored.is_empty() {
        return String::new();
    }
    let cycles = scored.iter().map(|e| e.cycles).max().unwrap_or(0);
    let moving: Vec<&str> = scored
        .iter()
        .filter(|e| e.told_apart > 0)
        .map(|e| e.name.as_str())
        .collect();
    let flaky: Vec<&str> = scored
        .iter()
        .filter(|e| e.flaky)
        .map(|e| e.name.as_str())
        .collect();
    let mut line = if moving.is_empty() {
        let tied: Vec<&str> = scored.iter().map(|e| e.name.as_str()).collect();
        format!(
            "no fixture ({}) told a variant from its baseline in {cycles} cycles",
            tied.join(", ")
        )
    } else {
        format!(
            "only {} told a variant from its baseline in {cycles} cycles",
            moving.join(", ")
        )
    };
    if !flaky.is_empty() {
        line.push_str(&format!(
            "; {} scored the same baseline commit two ways",
            flaky.join(", ")
        ));
    }
    line
}

/// The one-line owner step `hive evolve status` names while the gate holds.
pub fn flat_owner_step(project: &str, question: &str) -> String {
    let answer = if question.is_empty() {
        "answer the loop's question on the evolution/loop-gate thread".to_string()
    } else {
        format!("answer question {question}")
    };
    format!(
        "add a fixture whose score moves (hive evolve fixture add --project {project} --name NAME --metric --scorer CMD) or {answer}"
    )
}

/// The body of the gate question: the tied cycles with their scores, the
/// enabled fixtures, and the next human step with the commands that take it.
pub fn flat_fixture_question_body(s: &hive_store::Store, project: &str) -> Result<String> {
    let streak = flat_streak(s, project)?;
    let n = streak
        .as_ref()
        .map(|st| st.cycles.len())
        .unwrap_or_else(|| flat_cycles(s))
        .max(1);
    let mut body = format!(
        "The last {n} experiment cycles of {project} all tied: no variant moved its score past the tolerance, so the fixtures cannot tell a better variant from a worse one. Every further cycle would cost a worker run and a measurement and teach nothing, so the loop pauses.\n\nTied cycles (oldest first; baseline -> variant score, archived at):\n"
    );
    for c in streak.iter().flat_map(|st| st.cycles.iter().rev()) {
        body.push_str(&format!(
            "- {}: {:.4} -> {:.4}, {}{}\n",
            c.id,
            c.baseline_score,
            c.variant_score,
            c.at,
            if c.skipped.is_empty() {
                String::new()
            } else {
                format!(" ({} left out as judge noise)", c.skipped.join(", "))
            }
        ));
    }
    body.push_str(
        "\nEnabled fixtures (name: kind, metric, weight; what the archived cycles show):\n",
    );
    let fixtures = crate::fixtures::list_fixtures(s, project, true)?;
    let evidence = fixture_evidence(s, project)?;
    if fixtures.is_empty() {
        body.push_str("- none\n");
    }
    for f in &fixtures {
        body.push_str(&format!(
            "- {}: {}, metric {}, weight {}",
            f.name,
            f.kind,
            if f.metric { "yes" } else { "no" },
            f.weight
        ));
        if let Some(e) = evidence.iter().find(|e| e.name == f.name && e.cycles > 0) {
            body.push_str(&format!("; {}", evidence_line(e)));
        }
        body.push('\n');
    }
    for e in evidence
        .iter()
        .filter(|e| e.cycles > 0 && heldout_name(&e.name))
    {
        body.push_str(&format!("- {} (held-out): {}\n", e.name, evidence_line(e)));
    }
    body.push_str(&format!(
        "\nNext human step, one of:\n\
         - Add a fixture whose score moves with the change, usually a metric fixture that scores the frozen tree directly:\n    \
         hive evolve fixture add --project {project} --name NAME --metric --scorer 'hive evolve score metric --higher --scale S -- CMD ARGS...'\n  \
         (--lower scores a number that should shrink; any --scorer whose score differs between variants works). The loop runs again on its own once the fixture is enabled; hive evolve fixture list --project {project} shows the current set.\n\
         - Or answer this question to let the loop run {n} more cycles as they are; it asks again after {n} more tied cycles:\n    \
         hive post answer --project {project} --area evolution --thread loop-gate --on QUESTION_ID --summary 'Reviewed: run {n} more cycles'\n  \
         (QUESTION_ID is this post's id).\n\
         - hive settings set evolve.flat_cycles 0 turns this gate off.\n"
    ));
    // The owner answers with one pick (TASK-129); without answers the
    // console would not show the pause to the owner at all.
    body.push('\n');
    body.push_str(hive_board::FLAT_PAUSE_ANSWERS);
    if crate::heal::heal_enabled(s) {
        let wait = crate::heal::flat_wait_hours(s);
        body.push_str(&format!(
            "\nThe loop heals first (evolve.heal on): it derives metric fixtures from the project's tree where it can and re-arms a derived one whose count reached its scale, posting what it did here. {}\n",
            if wait > 0 {
                format!(
                    "Unanswered for {wait} h (evolve.flat_wait_hours), this question is reviewed by the loop itself: {n} more cycles run as the fixtures are, and it asks again after {n} more tied cycles; hive settings set evolve.flat_wait_hours 0 leaves the review to you."
                )
            } else {
                "The review of this question is yours alone (evolve.flat_wait_hours 0).".to_string()
            }
        ));
    }
    Ok(body)
}

fn heldout_name(name: &str) -> bool {
    crate::measure::heldout_name(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stamp(s: &hive_store::Store, offset: i64) -> String {
        let now = chrono::DateTime::parse_from_rfc3339(&s.now()).unwrap();
        (now + chrono::Duration::seconds(offset)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
    }

    /// A project with one enabled fixture dated well before every cycle the
    /// tests archive, one agent to post as, and a window of `n` cycles.
    fn gate_store(n: &str) -> hive_store::Store {
        let s = crate::test_helpers::test_store();
        crate::test_helpers_plan::disable_project_hook();
        crate::test_helpers::test_project(&s, "demo");
        crate::test_helpers::fixture(&s, "demo", "F01", "printf 1", 1.0);
        s.conn()
            .unwrap()
            .execute(
                "UPDATE evolution_fixtures SET at = ? WHERE project = 'demo'",
                [stamp(&s, -1000)],
            )
            .unwrap();
        crate::test_helpers::join_test_agent(&s, "tester");
        s.set_setting("human", FLAT_CYCLES_SETTING, n).unwrap();
        s
    }

    fn cycle(s: &hive_store::Store, id: &str, baseline: f64, variant: f64, offset: i64) {
        s.conn()
            .unwrap()
            .execute(
                "INSERT INTO evolution_archive (id, project, suggestion_post, hypothesis, branch,
				baseline_score, variant_score, tolerance, kept, fixtures_json, at)
				VALUES (?, 'demo', 'S-1', 'one constant', '', ?, ?, 0.02, ?, '{}', ?)",
                params![
                    id,
                    baseline,
                    variant,
                    (variant + 0.02 >= baseline) as i64,
                    stamp(s, offset)
                ],
            )
            .unwrap();
    }

    fn tie(s: &hive_store::Store, id: &str, offset: i64) {
        cycle(s, id, 0.5, 0.5, offset);
    }

    fn gate_post(s: &hive_store::Store, kind: &str, on: &str, offset: i64) -> String {
        gate_post_as(s, kind, on, offset, "human")
    }

    fn gate_post_as(
        s: &hive_store::Store,
        kind: &str,
        on: &str,
        offset: i64,
        answerer: &str,
    ) -> String {
        hive_board::create_post(
            s,
            hive_board::PostInput {
                kind: kind.into(),
                project: "demo".into(),
                area: "evolution".into(),
                thread: "loop-gate".into(),
                for_owner: kind == "question",
                agent: if kind == "question" {
                    "tester".into()
                } else {
                    answerer.into()
                },
                summary: if kind == "question" {
                    FLAT_SUMMARY.into()
                } else {
                    "Reviewed: run 3 more cycles".into()
                },
                body: "gate".into(),
                on: on.into(),
                date: stamp(s, offset),
                ..Default::default()
            },
        )
        .unwrap()
        .id
    }

    #[test]
    fn fires_after_n_tied_cycles_and_names_them() {
        let _serial = crate::test_helpers::serial();
        let s = gate_store("3");
        tie(&s, "B-001", -30);
        tie(&s, "B-002", -20);
        tie(&s, "B-003", -10);
        let (question, reason) = flat_fixture_gate(&s, "demo").unwrap();
        assert!(question.is_empty(), "no question exists yet: {question}");
        assert!(
            reason.starts_with("the last 3 experiment cycles all tied")
                && reason.contains("B-001, B-002, B-003"),
            "{reason}"
        );
        let body = flat_fixture_question_body(&s, "demo").unwrap();
        for want in [
            "- B-001: 0.5000 -> 0.5000, ",
            "- B-003: 0.5000 -> 0.5000, ",
            "- F01: public, metric no, weight 1\n",
            "hive evolve fixture add --project demo --name NAME --metric --scorer",
            "hive post answer --project demo --area evolution --thread loop-gate --on QUESTION_ID",
            "hive settings set evolve.flat_cycles 0",
        ] {
            assert!(body.contains(want), "body lacks {want:?}:\n{body}");
        }
        assert_eq!(
            flat_owner_step("demo", "Q-1"),
            "add a fixture whose score moves (hive evolve fixture add --project demo --name NAME --metric --scorer CMD) or answer question Q-1"
        );
    }

    /// One archived cycle with a real matrix: `metric` scores `m` on both
    /// trees, `request` scores `rb` on the baseline (commit `commit`) and `rv`
    /// on the variant, and one held-out fixture ties at 1.
    fn scored_cycle(
        s: &hive_store::Store,
        id: &str,
        commit: &str,
        m: f64,
        rb: f64,
        rv: f64,
        offset: i64,
    ) {
        let tree = |r#ref: &str, request: f64| {
            let fixtures = vec![
                crate::api::FixtureScore {
                    name: "metric".into(),
                    kind: "public".into(),
                    score: m,
                    weight: 2.0,
                    metric: true,
                    note: String::new(),
                    runs: Vec::new(),
                },
                crate::api::FixtureScore {
                    name: "request".into(),
                    kind: "public".into(),
                    score: request,
                    weight: 1.0,
                    metric: false,
                    note: String::new(),
                    runs: Vec::new(),
                },
                crate::api::FixtureScore {
                    name: "H1".into(),
                    kind: "heldout".into(),
                    score: 1.0,
                    weight: 1.0,
                    metric: false,
                    note: String::new(),
                    runs: Vec::new(),
                },
            ];
            crate::api::Scores {
                project: "demo".into(),
                ref_name: r#ref.into(),
                total: crate::dispute::weighted_total(&fixtures),
                fixtures,
                heldout: 1,
                ..Default::default()
            }
        };
        let baseline = tree(commit, rb);
        let variant = tree(&format!("v-{id}"), rv);
        let pair = crate::archive::ScorePair {
            baseline: Some(baseline.clone()),
            variant: Some(variant.clone()),
        };
        s.conn()
            .unwrap()
            .execute(
                "INSERT INTO evolution_archive (id, project, suggestion_post, hypothesis, branch,
				baseline_score, variant_score, tolerance, kept, fixtures_json, at)
				VALUES (?, 'demo', 'S-1', 'one constant', '', ?, ?, 0.02, ?, ?, ?)",
                params![
                    id,
                    baseline.total,
                    variant.total,
                    (variant.total + 0.02 >= baseline.total) as i64,
                    serde_json::to_string(&pair).unwrap(),
                    stamp(s, offset)
                ],
            )
            .unwrap();
    }

    #[test]
    fn the_question_says_which_fixture_never_moves_and_which_one_is_noise() {
        let _serial = crate::test_helpers::serial();
        let s = gate_store("3");
        crate::test_helpers::fixture(&s, "demo", "metric", "printf 1", 2.0);
        crate::test_helpers::fixture(&s, "demo", "request", "printf 1", 1.0);
        s.conn()
            .unwrap()
            .execute(
                "UPDATE evolution_fixtures SET at = ? WHERE project = 'demo'",
                [stamp(&s, -1000)],
            )
            .unwrap();
        // The metric moved only when the default branch did (c1 -> c2); the
        // request fixture flipped the variant once (a discard) and scored
        // commit c2 two ways across cycles; the rest tied.
        scored_cycle(&s, "B-001", "c1", 0.50, 1.0, 1.0, -70);
        scored_cycle(&s, "B-002", "c1", 0.50, 1.0, 0.0, -60);
        scored_cycle(&s, "B-003", "c2", 0.46, 1.0, 1.0, -50);
        scored_cycle(&s, "B-004", "c2", 0.46, 0.0, 0.0, -40);
        scored_cycle(&s, "B-005", "c2", 0.46, 1.0, 1.0, -30);
        scored_cycle(&s, "B-006", "c2", 0.46, 1.0, 1.0, -20);
        let evidence = fixture_evidence(&s, "demo").unwrap();
        assert_eq!(
            evidence,
            vec![
                FixtureEvidence {
                    name: "metric".into(),
                    cycles: 6,
                    told_apart: 0,
                    moved_with_main: 1,
                    flaky: false,
                    flips: 0,
                    disputed: 0,
                },
                FixtureEvidence {
                    name: "request".into(),
                    cycles: 6,
                    told_apart: 1,
                    moved_with_main: 0,
                    flaky: true,
                    flips: 2,
                    disputed: 0,
                },
                FixtureEvidence {
                    name: "H1".into(),
                    cycles: 6,
                    told_apart: 0,
                    moved_with_main: 0,
                    flaky: false,
                    flips: 0,
                    disputed: 0,
                },
            ]
        );
        assert_eq!(
            evidence_summary(&evidence),
            "only request told a variant from its baseline in 6 cycles; request scored the same baseline commit two ways"
        );
        let (question, reason) = flat_fixture_gate(&s, "demo").unwrap();
        assert!(question.is_empty());
        assert!(reason.contains("B-004, B-005, B-006"), "{reason}");
        let body = flat_fixture_question_body(&s, "demo").unwrap();
        for want in [
            "- F01: public, metric no, weight 1\n",
            "- metric: public, metric no, weight 2; told no variant from its baseline in 6 cycles; moved 1 time with the default branch\n",
            "- request: public, metric no, weight 1; told a variant from its baseline in 1 of 6 cycles; scored the same baseline commit two ways, so a difference it reports is not a signal on its own\n",
            "- H1 (held-out): told no variant from its baseline in 6 cycles\n",
        ] {
            assert!(body.contains(want), "body lacks {want:?}:\n{body}");
        }
        let status = crate::readiness::planning_status(
            &s,
            &crate::status::LoopStatus {
                project: "demo".into(),
                level: "D".into(),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(status.state, "blocked", "{}", status.reason);
        assert!(
            status.reason.contains(
                "; only request told a variant from its baseline in 6 cycles; request scored the same baseline commit two ways; the loop first derives fixtures from the tree; owner: add a fixture"
            ),
            "{}",
            status.reason
        );
        // Before any scored cycle the summary is empty and the body says
        // nothing it cannot show.
        assert_eq!(evidence_summary(&[]), "");
        let plain = evidence_summary(&[FixtureEvidence {
            name: "metric".into(),
            cycles: 3,
            ..Default::default()
        }]);
        assert_eq!(
            plain,
            "no fixture (metric) told a variant from its baseline in 3 cycles"
        );
        // With nothing moving the summary names every tied fixture, so the
        // owner sees which fixture to repair without opening the question.
        let tied = evidence_summary(&[
            FixtureEvidence {
                name: "metric".into(),
                cycles: 3,
                ..Default::default()
            },
            FixtureEvidence {
                name: "request".into(),
                cycles: 3,
                ..Default::default()
            },
        ]);
        assert_eq!(
            tied,
            "no fixture (metric, request) told a variant from its baseline in 3 cycles"
        );
    }

    /// One archived cycle with a matrix of two public fixtures: `metric`
    /// scores `mb`/`mv` and `request` scores `rb`/`rv` (baseline commit
    /// `commit`); `note` goes on the variant's request fixture.
    fn noisy_cycle(
        s: &hive_store::Store,
        id: &str,
        commit: &str,
        (mb, mv): (f64, f64),
        (rb, rv): (f64, f64),
        note: &str,
        offset: i64,
    ) {
        let tree = |r#ref: &str, metric: f64, request: f64, note: &str| {
            let fixtures = vec![
                crate::api::FixtureScore {
                    name: "metric".into(),
                    kind: "public".into(),
                    score: metric,
                    weight: 1.0,
                    metric: true,
                    note: String::new(),
                    runs: Vec::new(),
                },
                crate::api::FixtureScore {
                    name: "request".into(),
                    kind: "public".into(),
                    score: request,
                    weight: 1.0,
                    metric: false,
                    note: note.into(),
                    runs: Vec::new(),
                },
            ];
            crate::api::Scores {
                project: "demo".into(),
                ref_name: r#ref.into(),
                total: crate::dispute::weighted_total(&fixtures),
                fixtures,
                ..Default::default()
            }
        };
        let baseline = tree(commit, mb, rb, "");
        let variant = tree(&format!("v-{id}"), mv, rv, note);
        let pair = crate::archive::ScorePair {
            baseline: Some(baseline.clone()),
            variant: Some(variant.clone()),
        };
        s.conn()
            .unwrap()
            .execute(
                "INSERT INTO evolution_archive (id, project, suggestion_post, hypothesis, branch,
				baseline_score, variant_score, tolerance, kept, fixtures_json, at)
				VALUES (?, 'demo', 'S-1', 'one constant', '', ?, ?, 0.02, 1, ?, ?)",
                params![
                    id,
                    baseline.total,
                    variant.total,
                    serde_json::to_string(&pair).unwrap(),
                    stamp(s, offset)
                ],
            )
            .unwrap();
    }

    #[test]
    fn judge_noise_neither_breaks_a_streak_nor_makes_one() {
        let _serial = crate::test_helpers::serial();
        let s = gate_store("3");
        let same = (0.5, 0.5);
        // request scored baseline commit c1 two ways inside the window (1
        // then 0) and "told apart" the variant in B-002 - the difference a
        // fixture like that reports is noise, so the window still tied.
        noisy_cycle(&s, "B-001", "c1", same, (1.0, 1.0), "", -30);
        noisy_cycle(&s, "B-002", "c1", same, (1.0, 0.0), "", -20);
        noisy_cycle(&s, "B-003", "c1", same, (0.0, 0.0), "", -10);
        let streak = flat_streak(&s, "demo").unwrap().expect("a flat window");
        assert!(streak.cycles.iter().all(tied));
        assert_eq!(streak.cycles[1].skipped, ["request"]);
        assert_eq!(
            streak.cycles[1].variant_score, 0.25,
            "the totals still differ"
        );
        let (_, reason) = flat_fixture_gate(&s, "demo").unwrap();
        assert!(
            reason.contains(
                "B-001, B-002, B-003; request left out as judge noise - disputed, or scoring the same baseline commit two ways in the window)"
            ),
            "{reason}"
        );
        let body = flat_fixture_question_body(&s, "demo").unwrap();
        assert!(
            body.contains("- B-002: 0.7500 -> 0.2500, ")
                && body.contains(" (request left out as judge noise)\n"),
            "{body}"
        );
        // A fixture that is steady on its commit and moves the variant
        // breaks the streak as ever.
        noisy_cycle(&s, "B-004", "c2", (0.5, 0.6), (1.0, 1.0), "", -5);
        assert_eq!(flat_streak(&s, "demo").unwrap(), None);
        // A disputed fixture (scored as a tie by the second measurement)
        // is no reading either: its tie does not make a cycle tied when
        // the fixtures that count moved, and its cycle names it.
        let s = gate_store("2");
        let disputed = "baseline 1.0000 then 0.0000, variant 0.0000 then 0.0000; scored as a tie";
        noisy_cycle(&s, "B-001", "c1", same, (1.0, 1.0), "", -30);
        noisy_cycle(&s, "B-002", "c1", (0.5, 0.6), (1.0, 1.0), disputed, -20);
        assert_eq!(flat_streak(&s, "demo").unwrap(), None);
        noisy_cycle(&s, "B-003", "c1", same, (1.0, 1.0), "", -10);
        noisy_cycle(&s, "B-004", "c1", same, (1.0, 1.0), disputed, -5);
        let streak = flat_streak(&s, "demo").unwrap().expect("a flat window");
        assert_eq!(streak.cycles[0].skipped, ["request"]);
        assert!(streak.cycles[1].skipped.is_empty());
        let evidence = fixture_evidence(&s, "demo").unwrap();
        let request = evidence.iter().find(|e| e.name == "request").unwrap();
        assert_eq!(
            (request.told_apart, request.disputed, request.flips),
            (0, 2, 0)
        );
        assert!(
            evidence_line(request)
                .ends_with("; scored as a tie by the discard dispute in 2 cycles"),
            "{}",
            evidence_line(request)
        );
    }

    /// Two cards on one base commit that touch different files score a
    /// diff-scoped fixture's base two ways (a count over each card's own
    /// files), which is the scope at work, not judge noise: the fixture is
    /// neither flaky nor left out, nor does the healer count flips on it.
    #[test]
    fn a_diff_scoped_base_is_per_card_and_never_a_flip() {
        let _serial = crate::test_helpers::serial();
        let s = gate_store("3");
        let scoped = |id: &str, commit: &str, (rb, rv): (f64, f64), offset: i64| {
            let tree = |r#ref: &str, request: f64| {
                let fixtures = vec![crate::api::FixtureScore {
                    name: "request".into(),
                    kind: "public".into(),
                    score: request,
                    weight: 1.0,
                    metric: true,
                    note: String::new(),
                    runs: Vec::new(),
                }];
                crate::api::Scores {
                    project: "demo".into(),
                    ref_name: r#ref.into(),
                    total: crate::dispute::weighted_total(&fixtures),
                    fixtures,
                    diff_scoped: vec!["request".into()],
                    ..Default::default()
                }
            };
            let pair = crate::archive::ScorePair {
                baseline: Some(tree(commit, rb)),
                variant: Some(tree(&format!("v-{id}"), rv)),
            };
            s.conn()
                .unwrap()
                .execute(
                    "INSERT INTO evolution_archive (id, project, suggestion_post, hypothesis, branch,
					baseline_score, variant_score, tolerance, kept, fixtures_json, at)
					VALUES (?, 'demo', 'S-1', 'one constant', '', ?, ?, 0.02, 0, ?, ?)",
                    params![
                        id,
                        rb,
                        rv,
                        serde_json::to_string(&pair).unwrap(),
                        stamp(&s, offset)
                    ],
                )
                .unwrap();
        };
        // The base scores 0.5 where the card touched what the fixture
        // counts and 1.0 (nothing to count) where it did not.
        scoped("B-001", "c1", (0.5, 0.5), -30);
        scoped("B-002", "c1", (1.0, 1.0), -20);
        scoped("B-003", "c1", (0.5, 0.5), -10);
        let evidence = fixture_evidence(&s, "demo").unwrap();
        let request = evidence.iter().find(|e| e.name == "request").unwrap();
        assert_eq!(
            (
                request.cycles,
                request.flaky,
                request.flips,
                request.moved_with_main
            ),
            (3, false, 0, 0)
        );
        let streak = flat_streak(&s, "demo").unwrap().expect("a flat window");
        assert!(streak.cycles.iter().all(|c| c.skipped.is_empty()));
        // A card that moves it inside its own scope breaks the streak: it is
        // read, not left out as noise.
        scoped("B-004", "c1", (0.5, 0.6), -5);
        assert_eq!(flat_streak(&s, "demo").unwrap(), None);
    }

    #[test]
    fn baseline_refresh_rows_are_not_cycles() {
        let _serial = crate::test_helpers::serial();
        let s = gate_store("3");
        tie(&s, "B-001", -30);
        tie(&s, "B-002", -20);
        s.conn()
            .unwrap()
            .execute(
                "INSERT INTO evolution_archive (id, project, suggestion_post, hypothesis, branch,
				baseline_score, variant_score, tolerance, kept, fixtures_json, at)
				VALUES ('B-003', 'demo', '', 'baseline', '', 0.5, 0.5, 0.02, 1, '{}', ?)",
                [stamp(&s, -10)],
            )
            .unwrap();
        let (_, reason) = flat_fixture_gate(&s, "demo").unwrap();
        assert!(
            reason.is_empty(),
            "a baseline row counted as a cycle: {reason}"
        );
        tie(&s, "B-004", -5);
        let (_, reason) = flat_fixture_gate(&s, "demo").unwrap();
        assert!(reason.contains("B-001, B-002, B-004"), "{reason}");
    }

    #[test]
    fn quiet_while_one_cycle_in_the_window_moved() {
        let _serial = crate::test_helpers::serial();
        let s = gate_store("3");
        tie(&s, "B-001", -40);
        cycle(&s, "B-002", 0.5, 0.6, -30);
        tie(&s, "B-003", -20);
        tie(&s, "B-004", -10);
        let (question, reason) = flat_fixture_gate(&s, "demo").unwrap();
        assert!(
            question.is_empty() && reason.is_empty(),
            "a moved cycle inside the window fired the gate: {reason}"
        );
        cycle(&s, "B-005", 0.5, 0.5 + 1e-12, -5);
        let (_, reason) = flat_fixture_gate(&s, "demo").unwrap();
        assert!(
            reason.contains("B-003, B-004, B-005"),
            "a difference below 1e-9 is a tie: {reason}"
        );
    }

    #[test]
    fn an_experiment_settled_unmeasured_is_no_flat_cycle() {
        let s = gate_store("2");
        tie(&s, "B-001", -20);
        s.conn()
            .unwrap()
            .execute(
                "INSERT INTO evolution_archive (id, project, suggestion_post, hypothesis, branch,
                baseline_score, variant_score, tolerance, kept, fixtures_json, sandbox, at)
                VALUES ('B-002', 'demo', 'S-1', 'one constant', '', 0, 0, 0.02, 0, '{}', ?, ?)",
                params![crate::api::SETTLED_UNMEASURED, stamp(&s, -10)],
            )
            .unwrap();
        assert!(flat_streak(&s, "demo").unwrap().is_none());
        tie(&s, "B-003", -5);
        assert!(flat_streak(&s, "demo").unwrap().is_some());
    }

    #[test]
    fn a_cycle_inside_the_tolerance_is_flat() {
        let _serial = crate::test_helpers::serial();
        let s = gate_store("3");
        tie(&s, "B-001", -40);
        // +0.01 at tolerance 0.02: the Keep rule scored it neutral, so the
        // cycle taught nothing and the streak holds.
        cycle(&s, "B-002", 0.5, 0.51, -30);
        // -0.015: not a regression either.
        cycle(&s, "B-003", 0.5, 0.485, -20);
        let streak = flat_streak(&s, "demo").unwrap().expect("streak");
        assert!(streak.cycles.iter().all(tied), "{streak:?}");
        let (_, reason) = flat_fixture_gate(&s, "demo").unwrap();
        assert!(
            reason.contains("B-001, B-002, B-003")
                && reason.contains("no variant moved past its tolerance"),
            "a +0.01 cycle inside the tolerance counts as flat: {reason}"
        );
        // Exactly the tolerance is an improvement by the Keep rule: not flat.
        cycle(&s, "B-004", 0.5, 0.52, -10);
        assert_eq!(flat_streak(&s, "demo").unwrap(), None);
        // A regression past the tolerance breaks the streak as well.
        tie(&s, "B-005", -8);
        tie(&s, "B-006", -6);
        cycle(&s, "B-007", 0.5, 0.47, -4);
        assert_eq!(flat_streak(&s, "demo").unwrap(), None);
        // The row's own tolerance decides, not the setting's default: +0.06
        // is an improvement at 0.02 but flat at the 0.1 this row was
        // measured with.
        s.conn()
            .unwrap()
            .execute(
                "INSERT INTO evolution_archive (id, project, suggestion_post, hypothesis, branch,
				baseline_score, variant_score, tolerance, kept, fixtures_json, at)
				VALUES ('B-008', 'demo', 'S-1', 'one constant', '', 0.5, 0.56, 0.1, 0, '{}', ?)",
                [stamp(&s, -3)],
            )
            .unwrap();
        tie(&s, "B-009", -2);
        tie(&s, "B-010", -1);
        let streak = flat_streak(&s, "demo").unwrap().expect("streak");
        assert_eq!(
            streak
                .cycles
                .iter()
                .map(|c| c.id.as_str())
                .collect::<Vec<_>>(),
            ["B-010", "B-009", "B-008"]
        );
    }

    #[test]
    fn quiet_with_fewer_than_n_cycles() {
        let _serial = crate::test_helpers::serial();
        let s = gate_store("3");
        tie(&s, "B-001", -20);
        tie(&s, "B-002", -10);
        let (question, reason) = flat_fixture_gate(&s, "demo").unwrap();
        assert!(
            question.is_empty() && reason.is_empty(),
            "two ties fired a three-cycle gate: {reason}"
        );
        tie(&s, "B-003", -5);
        assert!(!flat_fixture_gate(&s, "demo").unwrap().1.is_empty());
    }

    #[test]
    fn quiet_while_an_enabled_fixture_is_newer_than_the_window() {
        let _serial = crate::test_helpers::serial();
        let s = gate_store("3");
        tie(&s, "B-001", -30);
        tie(&s, "B-002", -20);
        tie(&s, "B-003", -10);
        let added = crate::test_helpers::fixture(&s, "demo", "F02", "printf 1", 1.0);
        let (_, reason) = flat_fixture_gate(&s, "demo").unwrap();
        assert!(
            reason.is_empty(),
            "a fixture the window never measured did not hold the gate: {reason}"
        );
        crate::fixtures::set_fixture_enabled(&s, "demo", &added.name, false, "human").unwrap();
        let (_, reason) = flat_fixture_gate(&s, "demo").unwrap();
        assert!(!reason.is_empty(), "a disabled fixture held the gate");
        crate::fixtures::set_fixture_enabled(&s, "demo", &added.name, true, "human").unwrap();
        tie(&s, "B-004", 1);
        tie(&s, "B-005", 2);
        assert!(flat_fixture_gate(&s, "demo").unwrap().1.is_empty());
        tie(&s, "B-006", 3);
        let (_, reason) = flat_fixture_gate(&s, "demo").unwrap();
        assert!(
            reason.contains("B-004, B-005, B-006"),
            "a window measured entirely after the fixture should fire: {reason}"
        );
    }

    #[test]
    fn coalesces_on_the_open_question() {
        let _serial = crate::test_helpers::serial();
        let s = gate_store("3");
        tie(&s, "B-001", -30);
        tie(&s, "B-002", -20);
        tie(&s, "B-003", -10);
        let question = gate_post(&s, "question", "", -9);
        let (found, reason) = flat_fixture_gate(&s, "demo").unwrap();
        assert_eq!(found, question, "{reason}");
        assert!(!reason.is_empty());
        tie(&s, "B-004", -5);
        assert_eq!(flat_fixture_gate(&s, "demo").unwrap().0, question);
    }

    #[test]
    fn quiet_after_the_review_until_n_new_tied_cycles() {
        let _serial = crate::test_helpers::serial();
        let s = gate_store("3");
        tie(&s, "B-001", -30);
        tie(&s, "B-002", -20);
        tie(&s, "B-003", -10);
        let question = gate_post(&s, "question", "", -9);
        // The pause is the owner's like the stop: an agent's answer does
        // not resume the loop (PR #278 review, point 4).
        gate_post_as(&s, "answer", &question, -9, "tester");
        let (found, _) = flat_fixture_gate(&s, "demo").unwrap();
        assert_eq!(found, question, "an agent's answer resumed the loop");
        gate_post(&s, "answer", &question, -8);
        let (found, reason) = flat_fixture_gate(&s, "demo").unwrap();
        assert!(
            found.is_empty() && reason.is_empty(),
            "the answered question did not clear the gate: {found} {reason}"
        );
        tie(&s, "B-004", -7);
        tie(&s, "B-005", -6);
        assert!(
            flat_fixture_gate(&s, "demo").unwrap().1.is_empty(),
            "two new ties re-fired a three-cycle gate"
        );
        tie(&s, "B-006", -5);
        let (found, reason) = flat_fixture_gate(&s, "demo").unwrap();
        assert!(
            found.is_empty() && reason.contains("B-004, B-005, B-006"),
            "three new ties should ask again with a fresh question: {found} {reason}"
        );
    }

    #[test]
    fn a_decision_is_a_review_too() {
        let _serial = crate::test_helpers::serial();
        let s = gate_store("3");
        tie(&s, "B-001", -30);
        tie(&s, "B-002", -20);
        tie(&s, "B-003", -10);
        let question = gate_post(&s, "question", "", -9);
        hive_board::decide(&s, &question, "yes", "keep going", "human").unwrap();
        let (found, reason) = flat_fixture_gate(&s, "demo").unwrap();
        assert!(
            found.is_empty() && reason.is_empty(),
            "a decided question did not clear the gate: {found} {reason}"
        );
    }

    #[test]
    fn the_owners_no_keeps_the_loop_paused() {
        let _serial = crate::test_helpers::serial();
        let s = gate_store("3");
        tie(&s, "B-001", -30);
        tie(&s, "B-002", -20);
        tie(&s, "B-003", -10);
        let question = gate_post(&s, "question", "", -9);
        // The pause asks with answers, so the owner sees it with one pick.
        let body = flat_fixture_question_body(&s, "demo").unwrap();
        assert!(hive_board::ask_options(&body).ready(), "{body}");
        assert_eq!(
            hive_board::hard_stop_ask("question", FLAT_SUMMARY, "gate"),
            "the evolution loop paused (flat fixtures)"
        );
        hive_board::decide(&s, &question, "no", "keep it paused", "human").unwrap();
        let (_, reason) = flat_fixture_gate(&s, "demo").unwrap();
        assert!(!reason.is_empty(), "a no resumed the loop");
    }

    #[test]
    fn zero_turns_the_gate_off_and_one_counts_as_two() {
        let _serial = crate::test_helpers::serial();
        let s = gate_store("0");
        for (i, offset) in (-60..0).step_by(10).enumerate() {
            tie(&s, &format!("B-{:03}", i + 1), offset);
        }
        assert_eq!(flat_cycles(&s), 0);
        let (question, reason) = flat_fixture_gate(&s, "demo").unwrap();
        assert!(
            question.is_empty() && reason.is_empty(),
            "evolve.flat_cycles=0 still fired: {reason}"
        );
        s.conn()
            .unwrap()
            .execute("DELETE FROM settings WHERE name = ?", [FLAT_CYCLES_SETTING])
            .unwrap();
        assert_eq!(flat_cycles(&s), 6, "the default window is six cycles");
        assert!(
            flat_fixture_gate(&s, "demo")
                .unwrap()
                .1
                .contains("the last 6 experiment cycles")
        );
        s.conn()
            .unwrap()
            .execute(
                "INSERT INTO settings (name, value, updated_at, updated_by) VALUES (?, '1', ?, 'test')",
                params![FLAT_CYCLES_SETTING, s.now()],
            )
            .unwrap();
        assert_eq!(flat_cycles(&s), 2, "a window below two counts as two");
    }
}
