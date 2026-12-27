use regex::Regex;
use std::collections::BTreeMap;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use crate::card_class::{CARD_CLASS_OPERATING_LAYER, card_class};
use crate::plan_context::{PlanContext, duplicate_gate, operating_layer_cap_gate};
use crate::tally::{Post, Suggestion};

static SIGNAL_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?im)^\s*(?:-\s*)?`?signal`?\s*:\s*(.+?)\s*$|\bsignal:\s*(\S+)").unwrap()
});

pub const OWNER_PATHS: &[&str] = hive_store::OWNER_PATHS;

pub const GATE_NET_VOTES: &str = "net votes <= 0: the planner takes score > 0 only";
pub const GATE_NO_CHECK: &str = "names no check: a card needs `Signal: check:<command>` that fails on the default branch and passes with its change (evolve.require_check)";
pub const GATE_OWNER: &str = "addressed to the owner; not a worker job";
pub const GATE_NO_EVIDENCE: &str =
    "without evidence: no Signal: line names an existing file, post, job, record or check";
pub const GATE_OWNER_PATHS: &str =
    "points at owner-only paths (constitution, evaluators, decisions, .github)";
pub const GATE_UNLANDED: &str =
    "Signal path is absent from the default branch (only on an unlanded branch); waits for landing";
pub const GATE_DUPLICATE: &str = "duplicate of";
pub const GATE_OPERATING_LAYER_CAP: &str = "operating-layer cap";
pub const GATE_LOOP_CAP: &str = "loop cap";
pub const GATE_NO_OP_CHECK: &str =
    "check selects no test: its `go test -run` regex matches nothing in `go test -list`";
pub const GATE_FILE_GONE: &str = "File: names a path whose whole tree is gone from the checkout; the card predates a move or removal";
pub const GATE_FILE_STALE: &str =
    "File holds none of the Signal's terms; the variable lives elsewhere now";

pub fn signal_tokens(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let split = Regex::new(r"[\s,;]+").unwrap();
    for m in SIGNAL_RE.captures_iter(text) {
        let raw = m.get(1).or_else(|| m.get(2)).map_or("", |m| m.as_str());
        let raw = raw
            .trim()
            .trim_matches(['`', '\'', '"', '(', ')', '[', ']', ',', ';']);
        for tok in split.split(raw) {
            // A trailing dot is punctuation; a leading one is a dotfile (`.nvmrc`,
            // `.github/workflows/ci.yml`) and stays.
            let tok = tok
                .trim_matches(['`', '\'', '"', '(', ')', '[', ']', ',', ';'])
                .trim_end_matches('.');
            if !tok.is_empty() {
                out.push(tok.to_string());
            }
        }
    }
    out
}

/// Prefixes a Signal token may carry in front of a store id (`post:2026...`, `job:job-...`).
const STORE_ID_PREFIXES: &[&str] = &["post:", "job:", "run:", "record:", "memory:"];

/// Whether `tok` names a row the store holds: a post, a job, a run or a record (an ADR, a
/// memory entry such as `MEM-...`). Such evidence outlives the run that produced it, unlike a
/// log under /tmp or a worker clone, and the gate accepts it as it accepts an existing file.
pub fn store_evidence(s: &hive_store::Store, tok: &str) -> bool {
    let bare = STORE_ID_PREFIXES
        .iter()
        .find_map(|p| tok.strip_prefix(p))
        .unwrap_or(tok);
    if bare.is_empty() {
        return false;
    }
    let Ok(conn) = s.conn() else {
        return false;
    };
    ["posts", "jobs", "runs", "records"].iter().any(|table| {
        conn.query_row(
            &format!("SELECT 1 FROM {table} WHERE id = ?"),
            [bare],
            |_| Ok(()),
        )
        .is_ok()
    })
}

fn rel_and_symbol(tok: &str) -> (String, String) {
    let rel = tok.split(':').next().unwrap_or("");
    let (rel, sym) = rel.split_once('#').unwrap_or((rel, ""));
    (rel.into(), sym.into())
}

fn rel_of_token(tok: &str) -> String {
    rel_and_symbol(tok).0
}

// Six or more hex characters: the sweep reads job ids the same way
// (sweep.rs SWEEP_JOB_ENTRY_RE), so a longer `new_id` suffix keeps a
// worker's clone path recognised here too.
static CLONE_PATH_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:^|/)job-\d{8}T\d{6}Z-[0-9a-f]{6,}/(.+)$").unwrap());

/// The repository-relative part of an absolute path into a worker clone
/// (`.../job-<stamp>-<hash>/<rel>`). Briefs said "a path in the clone" and
/// workers wrote the clone's absolute path, which the gate could only skip
/// once the clone was gone; the file it names is checked at the project's
/// checkout instead. A path to the clone's root or outside one is not evidence.
fn clone_relative(path: &str) -> Option<String> {
    CLONE_PATH_RE
        .captures(path)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().to_string())
}

/// The clean repository-relative path a Signal token names, if it names one
/// the project's checkout could hold.
fn signal_rel(project_path: &str, tok: &str) -> Option<String> {
    let mut rel = rel_of_token(tok);
    if Path::new(&rel).is_absolute() {
        rel = clone_relative(&rel)?;
    }
    if project_path.is_empty() || rel.is_empty() {
        return None;
    }
    let clean = clean_rel(&rel);
    if clean.is_empty() || clean == "." || clean.split('/').any(|p| p == "..") {
        return None;
    }
    Some(clean)
}

/// Whether a later post on the card's thread - an opinion, finding, answer or
/// vote - carries a Signal that resolves. A card whose own Signal named a log
/// or a clone can be given its evidence by the board instead of staying
/// eligible and unplannable for good.
pub fn thread_signal_resolves(s: &hive_store::Store, project_path: &str, post: &Post) -> bool {
    let Ok(conn) = s.conn() else {
        return false;
    };
    let Ok(mut stmt) = conn.prepare(
        "SELECT COALESCE(summary, ''), COALESCE(body, '') FROM posts WHERE project = ? AND area = ? AND thread = ? \
         AND id != ? AND kind IN ('opinion', 'finding', 'answer', 'vote') AND date >= ? ORDER BY date",
    ) else {
        return false;
    };
    let rows = stmt.query_map(
        rusqlite::params![post.project, post.area, post.thread, post.id, post.date],
        |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
    );
    match rows {
        Ok(rows) => rows
            .flatten()
            .any(|(summary, body)| signal_resolves(s, project_path, &summary, &body)),
        Err(_) => false,
    }
}

pub fn signal_resolves(
    s: &hive_store::Store,
    project_path: &str,
    summary: &str,
    body: &str,
) -> bool {
    let text = format!("{summary}\n{body}");
    for tok in signal_tokens(&text) {
        if tok.to_ascii_lowercase().starts_with("check:") && tok.len() > "check:".len() {
            return true;
        }
        if store_evidence(s, &tok) {
            return true;
        }
        let Some(clean) = signal_rel(project_path, &tok) else {
            continue;
        };
        if Path::new(project_path).join(&clean).exists() {
            return true;
        }
    }
    false
}

fn signal_paths(project_path: &str, summary: &str, body: &str) -> Vec<String> {
    let mut out = Vec::new();
    for tok in signal_tokens(&format!("{summary}\n{body}")) {
        let Some(clean) = signal_rel(project_path, &tok) else {
            continue;
        };
        if Path::new(project_path).join(&clean).exists() {
            out.push(clean);
        }
    }
    out
}

pub fn signal_unlanded(
    s: &hive_store::Store,
    project_path: &str,
    summary: &str,
    body: &str,
) -> bool {
    if project_path.is_empty() {
        return false;
    }
    for tok in signal_tokens(&format!("{summary}\n{body}")) {
        if tok.to_ascii_lowercase().starts_with("check:") && tok.len() > "check:".len() {
            return false;
        }
        if store_evidence(s, &tok) {
            return false;
        }
    }
    let paths = signal_paths(project_path, summary, body);
    if paths.is_empty() {
        return false;
    }
    let branch: String = match s.conn().ok().and_then(|conn| {
        conn.query_row(
            "SELECT default_branch FROM projects WHERE path = ?",
            [project_path],
            |r| r.get::<_, String>(0),
        )
        .ok()
    }) {
        Some(b) if !b.is_empty() => b,
        _ => return false,
    };
    let Some(head) = default_branch_head(project_path, &branch) else {
        return false;
    };
    for p in paths {
        if !landed_path_exists(project_path, &head, &p) {
            continue;
        }
        if let Some(sym) = signal_symbol(&format!("{summary}\n{body}"), &p)
            && !landed_symbol_exists(project_path, &head, &p, &sym)
        {
            continue;
        }
        return false;
    }
    true
}

fn signal_symbol(text: &str, p: &str) -> Option<String> {
    for tok in signal_tokens(text) {
        let (rel, sym) = rel_and_symbol(&tok);
        if !sym.is_empty() && clean_rel(&rel) == p {
            return Some(sym);
        }
    }
    None
}

#[derive(Clone)]
struct Head {
    commit: String,
    ok: bool,
    at: Instant,
}
type LandedCache = (BTreeMap<String, Head>, BTreeMap<String, bool>);
static LANDED_CACHE: LazyLock<Mutex<LandedCache>> =
    LazyLock::new(|| Mutex::new((BTreeMap::new(), BTreeMap::new())));
const LANDED_HEAD_TTL: Duration = Duration::from_secs(5);
const LANDED_EXISTS_CAP: usize = 4096;

pub fn reset_landed_cache() {
    let mut c = LANDED_CACHE.lock().expect("landed cache poisoned");
    c.0.clear();
    c.1.clear();
}

#[cfg(test)]
pub(crate) fn expire_landed_head_cache_for_test() {
    let mut c = LANDED_CACHE.lock().expect("landed cache poisoned");
    for h in c.0.values_mut() {
        h.at -= LANDED_HEAD_TTL + Duration::from_secs(1);
    }
}

fn default_branch_head(project_path: &str, branch: &str) -> Option<String> {
    let key = format!("{project_path}\0{branch}");
    let now = Instant::now();
    {
        let c = LANDED_CACHE.lock().expect("landed cache poisoned");
        if let Some(h) = c.0.get(&key)
            && now.duration_since(h.at) < LANDED_HEAD_TTL
        {
            return h.ok.then(|| h.commit.clone());
        }
    }
    let out = landed_git(
        project_path,
        [
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("{branch}^{{commit}}"),
        ],
    )
    .output();
    let (ok, commit) = match out {
        Ok(out) if out.status.success() && !out.stdout.is_empty() => (
            true,
            String::from_utf8_lossy(&out.stdout).trim().to_string(),
        ),
        _ => (false, String::new()),
    };
    LANDED_CACHE
        .lock()
        .expect("landed cache poisoned")
        .0
        .insert(
            key,
            Head {
                commit: commit.clone(),
                ok,
                at: now,
            },
        );
    if !ok {
        crate::log_line(format!(
            "tally: {project_path}: default branch {branch:?} does not resolve to a commit; unlanded-Signal hold is inert (not falling back to HEAD)"
        ));
    }
    ok.then_some(commit)
}

fn landed_git<const N: usize>(project_path: &str, args: [&str; N]) -> Command {
    let mut cmd = Command::new(hive_gitenv::git_program());
    cmd.arg("-C").arg(project_path).args(args);
    cmd.stderr(Stdio::null());
    cmd.env_clear();
    for kv in hive_gitenv::env() {
        if let Some((k, v)) = kv.split_once('=') {
            cmd.env(k, v);
        }
    }
    cmd
}

fn landed_path_exists(project_path: &str, commit: &str, p: &str) -> bool {
    let key = format!("{project_path}\0{commit}\0{p}");
    {
        let c = LANDED_CACHE.lock().expect("landed cache poisoned");
        if let Some(v) = c.1.get(&key) {
            return *v;
        }
    }
    let spec = format!("{commit}:{}", p.replace('\\', "/"));
    let v = landed_git(project_path, ["cat-file", "-e", &spec])
        .status()
        .is_ok_and(|s| s.success());
    let mut c = LANDED_CACHE.lock().expect("landed cache poisoned");
    if c.1.len() >= LANDED_EXISTS_CAP {
        c.1.clear();
    }
    c.1.insert(key, v);
    v
}

fn landed_symbol_exists(project_path: &str, commit: &str, p: &str, sym: &str) -> bool {
    let key = format!("{project_path}\0{commit}\0{p}#{sym}");
    {
        let c = LANDED_CACHE.lock().expect("landed cache poisoned");
        if let Some(v) = c.1.get(&key) {
            return *v;
        }
    }
    let spec = format!("{commit}:{}", p.replace('\\', "/"));
    let out = landed_git(project_path, ["show", &spec]).output();
    let re = Regex::new(&format!(
        r"(^|[^A-Za-z0-9_]){}([^A-Za-z0-9_]|$)",
        regex::escape(sym)
    ))
    .unwrap();
    let v = out.is_err() || re.is_match(&String::from_utf8_lossy(&out.unwrap().stdout));
    let mut c = LANDED_CACHE.lock().expect("landed cache poisoned");
    if c.1.len() >= LANDED_EXISTS_CAP {
        c.1.clear();
    }
    c.1.insert(key, v);
    v
}

pub fn is_worker_post(s: &hive_store::Store, agent: &str) -> bool {
    s.conn()
        .ok()
        .and_then(|conn| {
            conn.query_row("SELECT kind FROM agents WHERE name = ?", [agent], |r| {
                r.get::<_, String>(0)
            })
            .ok()
        })
        .is_some_and(|kind| kind == "worker")
}

/// Whether the card sends a worker to an owner-only path. The `File:` (or
/// `Path:`) line names what the job would edit, so it decides: one owner-only
/// path among its files holds the card, and a card whose files are all
/// agent-writable is a worker's job however many owner-only records its
/// `Signal:` cites as evidence (the ADR it read, the workflow that showed the
/// defect). Only a card that names no concrete file is read by the paths its
/// Signal names, since that is the one place it says where the change goes.
/// The landing refuses owner-only paths on an agent's branch regardless, so
/// this gate only spares the worker a job it could not land.
pub fn owner_targeted(summary: &str, body: &str) -> bool {
    let files = card_file_paths(body);
    if !files.is_empty() {
        return files.iter().any(|rel| is_owner_path(rel));
    }
    signal_tokens(&format!("{summary}\n{body}"))
        .iter()
        .any(|tok| is_owner_path(rel_of_token(tok).trim_start_matches('/')))
}

fn is_owner_path(rel: &str) -> bool {
    OWNER_PATHS.iter().any(|p| rel == *p || rel.starts_with(p))
}

/// The repository paths a card's `File:` (or `Path:`) line names, cleaned:
/// each comma-separated part that reads as one path (a slash or a dot, no
/// whitespace, not absolute). A file class in words ("the three git callers")
/// or a bare `none` is not a path, and a card naming only those has no File
/// for the owner gate to read. Globs stay, since `.github/workflows/*.yml` is
/// still under `.github/`.
pub fn card_file_paths(body: &str) -> Vec<String> {
    card_file_text(body)
        // `**File:** x` leaves the closing stars on the value.
        .trim_start_matches(['*', ' '])
        .split(',')
        .filter_map(|part| {
            let raw = part
                .trim()
                .trim_matches(['`', '\'', '"', '(', ')', '[', ']'])
                .trim_end_matches(['.', ':', ';']);
            if raw.is_empty()
                || raw.contains(char::is_whitespace)
                || !(raw.contains('/') || raw.contains('.'))
                || Path::new(raw).is_absolute()
            {
                return None;
            }
            let clean = clean_rel(raw);
            (!clean.is_empty() && clean != "." && !clean.split('/').any(|p| p == ".."))
                .then_some(clean)
        })
        .collect()
}

/// Whether the card's `File:` line names only paths that are gone from the checkout
/// together with their directories. A card that names a file to create keeps its directory
/// and passes; a card written against a tree that was since moved or removed (a port, a
/// rename of a whole package) does not, and no worker should be sent to look for it.
/// The card's `File:` (or `Path:`) text as written, backticks and quotes
/// stripped; empty when the card names none.
pub fn card_file_text(body: &str) -> String {
    let fields = crate::card_class::card_fields(body);
    crate::card_class::first_card_text(&[
        fields.get("file").cloned().unwrap_or_default(),
        fields.get("path").cloned().unwrap_or_default(),
    ])
    .trim()
    .trim_matches(['`', '\'', '"'])
    .to_string()
}

/// Whether any term derived from the card's Signal appears in the named
/// repository file. The planner uses this to flag a card whose `File:` exists
/// but holds no production path for the variable: the worker would land in the
/// wrong file and burn calls reconciling the stale pointer before touching the
/// real one. Terms compare lowercase so a prose term matches any case; an
/// identifier-shaped term (carrying `_` or `.`) compares verbatim so
/// `Landing` in a doc does not satisfy `landing.rs`.
pub fn signal_matches_file(project_path: &str, file: &str, signal: &str) -> bool {
    if project_path.is_empty() || file.is_empty() {
        return false;
    }
    let Some(clean) = signal_rel(project_path, file) else {
        return false;
    };
    let path = Path::new(project_path).join(&clean);
    // The Signal naming this very file (or a file under this directory) is the
    // trivial match: the card points at the evidence.
    let signal_names_file = signal_word_tokens(signal)
        .iter()
        .any(|tok| *tok == clean || tok.starts_with(&format!("{clean}/")));
    if signal_names_file && path.exists() {
        return true;
    }
    file_holds_any(&path, &signal_terms(signal))
}

/// Whether the card's `Variable:` names a code identifier its File holds
/// (`restartDrainDetail()`, `lead_due`, `watch_one`): the variable still
/// lives there whatever the Signal points at - a Signal often names the
/// evidence in another file (the daemon behind a console dialog, the check
/// that proves it), and only the Variable says what the job edits.
pub fn variable_matches_file(project_path: &str, file: &str, body: &str) -> bool {
    if project_path.is_empty() || file.is_empty() {
        return false;
    }
    let Some(clean) = signal_rel(project_path, file) else {
        return false;
    };
    let fields = crate::card_class::card_fields(body);
    let terms = code_terms(&fields.get("variable").cloned().unwrap_or_default());
    !terms.is_empty() && file_holds_any(&Path::new(project_path).join(clean), &terms)
}

/// Whether the file at `path` - or, for a directory, any file under it -
/// holds one of `terms`.
fn file_holds_any(path: &Path, terms: &[SignalTerm]) -> bool {
    if terms.is_empty() {
        return false;
    }
    let read = |path: &Path| {
        std::fs::read_to_string(path).ok().map(|body| {
            let lower = body.to_lowercase();
            terms.iter().any(|term| {
                if term.ident {
                    body.contains(term.text.as_str())
                } else {
                    lower.contains(term.text.as_str())
                }
            })
        })
    };
    if let Some(found) = read(path) {
        return found;
    }
    if path.is_dir() {
        // A File that names a directory matches when any file in it does.
        let mut stack = vec![path.to_path_buf()];
        while let Some(dir) = stack.pop() {
            let Ok(entries) = std::fs::read_dir(&dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let entry_path = entry.path();
                if entry_path.is_dir() {
                    stack.push(entry_path);
                } else if let Some(true) = read(&entry_path) {
                    return true;
                }
            }
        }
    }
    false
}

/// The code identifiers in a card's prose: words carrying `_`, `.` or `::`,
/// a call's `()`, or a lowerCamel inner capital - never plain words, so prose
/// that happens to share a word with a file is no match.
fn code_terms(text: &str) -> Vec<SignalTerm> {
    let mut terms: Vec<SignalTerm> = Vec::new();
    for word in text.split(|c: char| c.is_whitespace() || c == ',' || c == ';') {
        let call = word.contains("()");
        let w = word.trim_matches(|c: char| !c.is_alphanumeric() && c != '_');
        let w = w.split("::").last().unwrap_or(w).trim_end_matches("()");
        if w.len() < 4 {
            continue;
        }
        let camel = w
            .chars()
            .zip(w.chars().skip(1))
            .any(|(a, b)| a.is_ascii_lowercase() && b.is_ascii_uppercase());
        if call || camel || w.contains('_') || w.contains('.') {
            terms.push(SignalTerm {
                text: w.to_string(),
                ident: true,
            });
        }
    }
    terms.sort_by(|a, b| a.text.cmp(&b.text));
    terms.dedup_by(|a, b| a.text == b.text);
    terms
}

struct SignalTerm {
    text: String,
    /// Identifier-shaped term (carries `_` or `.`): matched case-sensitively
    /// so a prose mention of the word in another file does not satisfy it.
    ident: bool,
}

/// Terms of a card's Signal: the basename of any repository path in it, the
/// name after `check:`, and every word of five letters or more or carrying a
/// digit (`verify_failures`, `base_red_detail`, `redbase.rs`).
fn signal_terms(signal: &str) -> Vec<SignalTerm> {
    let mut terms: Vec<SignalTerm> = Vec::new();
    for tok in signal_word_tokens(signal) {
        if let Some(rest) = tok.strip_prefix("check:") {
            if !rest.is_empty() {
                terms.push(SignalTerm {
                    text: rest.to_lowercase(),
                    ident: false,
                });
            }
            continue;
        }
        let base = tok
            .rsplit('/')
            .next()
            .unwrap_or_default()
            .trim_matches(['`', '\'', '"', '(', ')', '[', ']', ',', ';']);
        let is_path = tok.contains('/') || Path::new(&tok).extension().is_some();
        let term = if is_path && !base.is_empty() {
            base.to_string()
        } else {
            tok.trim_matches(['`', '\'', '"', '(', ')', '[', ']', ',', ';'])
                .to_string()
        };
        if term.is_empty() {
            continue;
        }
        let ident = term.contains('_') || term.contains('.');
        if !ident && term.len() < 5 && !term.chars().any(|c| c.is_ascii_digit()) {
            continue;
        }
        terms.push(SignalTerm {
            text: if ident { term } else { term.to_lowercase() },
            ident,
        });
    }
    terms.sort_by(|a, b| a.text.cmp(&b.text));
    terms.dedup_by(|a, b| a.text == b.text && a.ident == b.ident);
    terms
}

/// Text that carries the card's Signal: a `Signal:` line in the body when the
/// card declares one, else the post's summary line (a plain suggestion's
/// signal lives in the summary after `Signal:`).
fn signal_text_of(summary: &str, body: &str) -> String {
    let declared = body
        .lines()
        .find_map(|line| line.trim().strip_prefix("Signal:").map(str::trim))
        .filter(|rest| !rest.is_empty());
    match declared {
        Some(rest) => rest.to_string(),
        None => summary.to_string(),
    }
}

/// Whitespace/punctuation-split words of a Signal string, cleaned the way
/// `signal_rel` cleans a token. Unlike `signal_tokens` (which only reads text
/// after a `Signal:` marker), this sees every word of a bare signal like
/// `crates/src/keys.rs`.
fn signal_word_tokens(signal: &str) -> Vec<String> {
    signal
        .split(|c: char| c.is_whitespace() || c == ',' || c == ';')
        .filter(|w| !w.is_empty())
        .map(|w| match w.rfind("check:") {
            // A `check:NAME` token keeps its name: rel_and_symbol would cut
            // the token at the ':' and drop it.
            Some(at) => format!("check:{}", rel_of_token(&w[at + "check:".len()..])),
            None => rel_of_token(w),
        })
        .filter(|w| !w.is_empty() && w != "check:")
        .collect()
}

pub fn card_file_gone(project_path: &str, body: &str) -> bool {
    if project_path.is_empty() {
        return false;
    }
    let fields = crate::card_class::card_fields(body);
    let value = crate::card_class::first_card_text(&[
        fields.get("file").cloned().unwrap_or_default(),
        fields.get("path").cloned().unwrap_or_default(),
    ]);
    let mut concrete = 0;
    for part in value.split(',') {
        let raw = part
            .trim()
            .trim_matches(['`', '\'', '"', '(', ')', '[', ']'])
            .trim_end_matches(['.', ':', ';']);
        // A file class ("the three git callers", "src/**/*.rs") is not a path to look up.
        if raw.is_empty()
            || raw.contains(char::is_whitespace)
            || raw.contains(['*', '?', '{', '}'])
            || Path::new(raw).is_absolute()
        {
            continue;
        }
        let clean = clean_rel(raw);
        if clean.is_empty() || clean == "." || clean.split('/').any(|p| p == "..") {
            continue;
        }
        concrete += 1;
        let full = Path::new(project_path).join(&clean);
        if full.exists() {
            return false;
        }
        // A pre-rename crate path (crates/pulse-<name>/...) whose renamed
        // sibling crates/hive-<name>/ exists names code that moved: the
        // card must be filed again against the new path.
        if renamed_crate_path(project_path, &clean) {
            continue;
        }
        // A new file may go anywhere under a tree that exists, however deep; only a
        // path whose whole top-level tree is missing predates a move or removal.
        let Some((top, _)) = clean.split_once('/') else {
            return false;
        };
        if Path::new(project_path).join(top).exists() {
            return false;
        }
    }
    concrete > 0
}

/// True when `clean` sits under `crates/pulse-<name>/`, that crate is gone,
/// and `crates/hive-<name>/` exists: the crates were renamed from pulse-* to
/// hive-*, so the card predates the rename.
fn renamed_crate_path(project_path: &str, clean: &str) -> bool {
    let Some(rest) = clean.strip_prefix("crates/pulse-") else {
        return false;
    };
    let Some((name, _)) = rest.split_once('/') else {
        return false;
    };
    if name.is_empty() {
        return false;
    }
    let root = Path::new(project_path).join("crates");
    !root.join(format!("pulse-{name}")).exists() && root.join(format!("hive-{name}")).is_dir()
}

pub fn in_flight_gate(sg: &Suggestion) -> String {
    if sg.job.is_empty() || sg.job_status.is_empty() {
        return String::new();
    }
    match sg.job_status.as_str() {
        "queued" | "leased" | "waiting" | "blocked" => {
            format!("{} as job {}", sg.job_status, sg.job)
        }
        _ => String::new(),
    }
}

pub fn plan_gate(
    s: &hive_store::Store,
    project_path: &str,
    sg: &Suggestion,
    post: Option<&Post>,
) -> String {
    plan_gate_with(s, PlanContext::default(), project_path, sg, post)
}

pub fn plan_gate_with(
    s: &hive_store::Store,
    ctx: PlanContext,
    project_path: &str,
    sg: &Suggestion,
    post: Option<&Post>,
) -> String {
    let gate = in_flight_gate(sg);
    if !gate.is_empty() {
        return gate;
    }
    if let Some(dup) = ctx.duplicates.get(&sg.id)
        && !dup.is_empty()
    {
        return duplicate_gate(dup);
    }
    // A card that names a check needs no votes when the check decides
    // (evolve.check_skips_quorum): only a net-down vote holds it.
    let check_decides = sg.checked && s.setting_bool(hive_store::EVOLVE_CHECK_SKIPS_QUORUM);
    if sg.score < 0 || (sg.score == 0 && !check_decides) {
        return GATE_NET_VOTES.into();
    }
    // A card that names no check is held `names no check` only once the
    // gates below have spoken: a card whose File is gone or stale, whose
    // Signal resolves nowhere or that targets owner paths stays dead when a
    // check is added, so the no-check verdict would point its author (and
    // the card job that asks for the check) at the wrong repair.
    let needs_check = !sg.checked && s.setting_bool(hive_store::EVOLVE_REQUIRE_CHECK);
    let mut summary = sg.summary.as_str();
    let mut body = "";
    let mut agent = sg.agent.as_str();
    if let Some(post) = post {
        if post.for_owner {
            return GATE_OWNER.into();
        }
        if !post.summary.is_empty() {
            summary = &post.summary;
        }
        body = &post.body;
        agent = &post.agent;
    }
    if card_file_gone(project_path, body) {
        return GATE_FILE_GONE.into();
    }
    // A card whose Signal names a live repository path but whose existing File
    // holds none of the Signal's terms, nor a code identifier its Variable
    // names, is stale: the variable moved files and the worker would land in
    // the wrong file reconciling the pointer. Hold it so the next card names
    // the file the evidence actually lives in. Cards whose signal is a check
    // or a store post carry no production path to match a File against; the
    // other gates speak for them.
    if post.is_some() {
        let file_text = card_file_text(body);
        let signal_text = signal_text_of(summary, body);
        // A live path: one the checkout holds. The words of a check's
        // command (`check:cargo test -p hive-runner ...`) are no path, so a
        // check Signal leaves the File to the other gates.
        let pointer = signal_text.split("check:").next().unwrap_or("");
        let signal_has_path = signal_word_tokens(pointer).iter().any(|tok| {
            signal_rel(project_path, tok)
                .is_some_and(|rel| Path::new(project_path).join(rel).exists())
        });
        if !file_text.is_empty()
            && signal_has_path
            && is_worker_post(s, agent)
            && signal_resolves(s, project_path, summary, body)
            && !signal_matches_file(project_path, &file_text, &signal_text)
            && !variable_matches_file(project_path, &file_text, body)
        {
            return GATE_FILE_STALE.into();
        }
    }
    if let Some(post) = post
        && is_worker_post(s, agent)
    {
        if !signal_resolves(s, project_path, summary, body)
            && !thread_signal_resolves(s, project_path, post)
        {
            return GATE_NO_EVIDENCE.into();
        }
        if owner_targeted(summary, body) {
            return GATE_OWNER_PATHS.into();
        }
        if signal_unlanded(s, project_path, summary, body) {
            return GATE_UNLANDED.into();
        }
        if run_check_is_no_op(project_path, summary, body) {
            return GATE_NO_OP_CHECK.into();
        }
    }
    if needs_check {
        return GATE_NO_CHECK.into();
    }
    if ctx.loop_cap > 0
        && ctx.loop_today >= ctx.loop_cap
        && crate::card_class::card_about_loop(summary, body)
    {
        return crate::plan_context::loop_cap_gate(ctx.loop_today, ctx.loop_cap);
    }
    if ctx.operating_layer_cap_set
        && !ctx.operating_layer_filled
        && ctx.operating_layer_today >= ctx.operating_layer_cap
        && card_class(summary, body) == CARD_CLASS_OPERATING_LAYER
    {
        return operating_layer_cap_gate(ctx.operating_layer_today, ctx.operating_layer_cap);
    }
    String::new()
}

static RUN_CHECK_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"go test\s+((?:[^\s'"`]+\s+)*?)-run[= ]+(?:'([^']*)'|"([^"]*)"|`([^`]*)`|([^'"`\s]+))((?:[ \t]+[^\s'"`]+)*)"#).unwrap()
});

#[cfg(test)]
type ListTestsHook = fn(&str, &[String], &str) -> std::io::Result<Vec<String>>;

#[cfg(test)]
static LIST_TESTS_HOOK: LazyLock<Mutex<Option<ListTestsHook>>> = LazyLock::new(|| Mutex::new(None));

#[cfg(test)]
pub(crate) fn set_list_tests_hook(hook: Option<ListTestsHook>) {
    *LIST_TESTS_HOOK.lock().expect("list tests hook poisoned") = hook;
}

fn run_check_regex(caps: &regex::Captures<'_>) -> String {
    (2..=5)
        .find_map(|i| {
            caps.get(i)
                .map(|m| m.as_str().to_string())
                .filter(|s| !s.is_empty())
        })
        .unwrap_or_default()
}

fn list_tests(dir: &str, pkgs: &[String], regex: &str) -> std::io::Result<Vec<String>> {
    #[cfg(test)]
    if let Some(hook) = *LIST_TESTS_HOOK.lock().expect("list tests hook poisoned") {
        return hook(dir, pkgs, regex);
    }
    let out = Command::new("go")
        .args(["test"])
        .args(pkgs)
        .args(["-list", regex])
        .current_dir(dir)
        .output()?;
    if !out.status.success() {
        return Err(std::io::Error::other("go test -list failed"));
    }
    Ok(String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(str::trim)
        .filter(|line| {
            !line.is_empty()
                && !line.starts_with("ok ")
                && !line.starts_with('?')
                && !line.contains(' ')
        })
        .map(str::to_string)
        .collect())
}

pub fn run_check_is_no_op(project_path: &str, summary: &str, body: &str) -> bool {
    if project_path.is_empty() {
        return false;
    }
    for m in RUN_CHECK_RE.captures_iter(&format!("{summary}\n{body}")) {
        let re = run_check_regex(&m);
        let mut pkgs: Vec<String> = Vec::new();
        for tok in m.get(1).map_or("", |m| m.as_str()).split_whitespace() {
            if tok.starts_with('-') || (tok.contains("..") && !tok.ends_with("...")) {
                pkgs.clear();
                break;
            }
            pkgs.push(tok.into());
        }
        for tok in m.get(6).map_or("", |m| m.as_str()).split_whitespace() {
            if tok.starts_with('-') {
                continue;
            }
            if !tok.starts_with("./") && !tok.starts_with("...") {
                break;
            }
            if tok.contains("..") && !tok.ends_with("...") {
                break;
            }
            pkgs.push(tok.trim_end_matches(['.', ',', ';']).into());
        }
        if pkgs.is_empty() || re.is_empty() {
            continue;
        }
        if Regex::new(&re).is_err() {
            return true;
        }
        match list_tests(project_path, &pkgs, &re) {
            Ok(names) if names.is_empty() => return true,
            _ => {}
        }
    }
    false
}

fn clean_rel(p: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    let normalized = p.replace('\\', "/");
    for part in normalized.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                if parts.last().is_some_and(|x| *x != "..") {
                    parts.pop();
                } else {
                    parts.push("..");
                }
            }
            _ => parts.push(part),
        }
    }
    parts.join("/")
}

#[cfg(test)]
mod renamed_crate_tests {
    use super::card_file_gone;
    use std::fs;

    #[test]
    fn card_file_gone_holds_pre_rename_crate_paths() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir_all(root.join("crates/hive-tally/src")).unwrap();
        fs::write(root.join("crates/hive-tally/src/gate.rs"), "").unwrap();
        let repo = root.display().to_string();
        let gone = |body: &str| card_file_gone(&repo, body);
        assert!(
            gone("File: crates/pulse-tally/src/gate.rs"),
            "renamed crate"
        );
        assert!(
            gone("File: crates/pulse-tally/src/new.rs"),
            "new file, renamed crate"
        );
        assert!(
            !gone("File: crates/pulse-tally/src/gate.rs, crates/hive-tally/src/gate.rs"),
            "one named file exists"
        );
        assert!(
            !gone("File: crates/pulse-new/src/lib.rs"),
            "no hive sibling: a new crate"
        );
        assert!(
            !gone("File: crates/pulse-tally"),
            "the crate directory itself"
        );
        fs::create_dir_all(root.join("crates/pulse-tally/src")).unwrap();
        assert!(
            !gone("File: crates/pulse-tally/src/gate.rs"),
            "a pulse crate that still exists takes new files"
        );
    }
}

#[cfg(test)]
mod clone_path_tests {
    use super::clone_relative;

    #[test]
    fn clone_relative_reads_job_ids_with_six_or_more_hex_characters() {
        let at = |id: &str| clone_relative(&format!("/Users/w/.hive/work/{id}/docs/a.md"));
        assert_eq!(
            at("job-20260929T160938Z-3b72b7").as_deref(),
            Some("docs/a.md")
        );
        assert_eq!(
            at("job-20260929T160938Z-3b72b7c0ffee").as_deref(),
            Some("docs/a.md"),
            "a longer random suffix is still a job clone"
        );
        assert_eq!(
            at("job-20260929T160938Z-3b72b").as_deref(),
            None,
            "too short"
        );
        assert_eq!(
            clone_relative("/Users/w/.hive/work/job-20260929T160938Z-3b72b7c0ffee"),
            None
        );
    }
}
