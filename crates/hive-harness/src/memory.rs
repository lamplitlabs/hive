//! Memory across runs and sessions: a Markdown file of bullets per project
//! and one for the user under `~/.hive/memory/`, read into the system
//! prompt at the start and extended by the `memory` tool (or `/memory` in
//! a session) as the model learns things the repository's files do not say.
//!
//! The files are plain and the owner may edit them: every line that starts
//! with `- ` is one memory, anything else (a heading, a blank line, a
//! comment) is kept as it is.

use std::cmp::Reverse;
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use hive_provider::Tool;
use serde_json::{Value, json};

/// The tool's name as the model sees it.
pub const MEMORY_TOOL: &str = "memory";
/// The most one file holds; past it `remember` refuses until something is
/// forgotten.
pub const MEMORY_FILE_LIMIT: usize = 64 * 1024;
/// How much of each file the system prompt carries.
pub const MEMORY_PROMPT_LIMIT: usize = 16 * 1024;
/// The longest single memory: a fact, not an essay.
pub const MEMORY_TEXT_LIMIT: usize = 600;
/// The user's own file, shared by every project.
pub const USER_FILE: &str = "user.md";
/// The directory under the Hive home.
pub const MEMORY_DIR: &str = "memory";
/// The key of the file every Work session reads
/// (`~/.hive/memory/work-sessions.md`): what the owner's desk work taught
/// about them and how they like it done. Not plain `work`: a project can
/// be called that, and its memory is a file of the same folder.
pub const WORK_KEY: &str = "work-sessions";

/// Whom a memory is for: this project, every Work session of the user
/// (a Work session's shelf, [`Memory::for_work`]), or the user in every
/// project.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    Project,
    Work,
    User,
}

impl Scope {
    pub fn parse(s: &str) -> Result<Scope, String> {
        match s.trim().to_ascii_lowercase().as_str() {
            "" | "project" | "repo" | "repository" => Ok(Scope::Project),
            "work" => Ok(Scope::Work),
            "user" | "global" | "me" => Ok(Scope::User),
            other => Err(format!("scope {other:?} is not project or user")),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Scope::Project => "project",
            Scope::Work => "work",
            Scope::User => "user",
        }
    }
}

/// The memory files of one run: the project's and the user's, and for a
/// Work session ([`Memory::for_work`]) the one every Work session shares
/// between them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Memory {
    dir: PathBuf,
    key: String,
    /// A Work session's memory: [`Scope::Work`] is one of its shelves.
    work: bool,
}

/// What `remember` and `forget` did, for the observation and the step.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    pub scope: Scope,
    pub path: PathBuf,
    pub count: usize,
}

impl Memory {
    /// Memory under `home` for the project `key` (see [`project_key`]).
    pub fn new(home: &str, key: &str) -> Memory {
        Memory {
            dir: Path::new(home).join(MEMORY_DIR),
            key: key.to_string(),
            work: false,
        }
    }

    /// Memory under `home` for a Work session - desk work on the owner's
    /// files. `work_project` is the id of the Work project the session
    /// belongs to (`WP-001`), or empty for none. Three shelves, read in
    /// this order: the project's own file ([`Scope::Project`], only with a
    /// project), the file every Work session shares ([`Scope::Work`],
    /// [`WORK_KEY`]) and the user's ([`Scope::User`]). Without a project
    /// `project` means the shared Work file, so the default scope always
    /// has a place.
    pub fn for_work(home: &str, work_project: &str) -> Memory {
        let work_project = work_project.trim();
        Memory {
            dir: Path::new(home).join(MEMORY_DIR),
            key: if work_project.is_empty() {
                WORK_KEY.to_string()
            } else {
                hive_store::work_project_memory_key(work_project)
            },
            work: true,
        }
    }

    pub fn key(&self) -> &str {
        &self.key
    }

    /// True for a Work session's memory ([`Memory::for_work`]).
    pub fn is_work(&self) -> bool {
        self.work
    }

    /// True for a Work session's memory that has a project's shelf.
    fn in_work_project(&self) -> bool {
        self.work && self.key != WORK_KEY
    }

    /// The shelves this memory reads, in reading order: the narrowest
    /// first.
    pub fn scopes(&self) -> Vec<Scope> {
        match (self.work, self.in_work_project()) {
            (false, _) => vec![Scope::Project, Scope::User],
            (true, true) => vec![Scope::Project, Scope::Work, Scope::User],
            (true, false) => vec![Scope::Work, Scope::User],
        }
    }

    /// The shelf a scope names here: a Work session in no project keeps
    /// what is meant for "the project" on the shared Work shelf. Refused:
    /// the Work shelf outside a Work session.
    pub fn shelf(&self, scope: Scope) -> Result<Scope, String> {
        match scope {
            Scope::Work if !self.work => Err(
                "memory: scope work is the shelf of Work sessions; use project or user here"
                    .to_string(),
            ),
            Scope::Project if self.work && !self.in_work_project() => Ok(Scope::Work),
            other => Ok(other),
        }
    }

    /// The key of the file a scope is kept in (its name without `.md`).
    pub fn key_of(&self, scope: Scope) -> String {
        match scope {
            Scope::Project => self.key.clone(),
            Scope::Work => WORK_KEY.to_string(),
            Scope::User => USER_FILE.trim_end_matches(".md").to_string(),
        }
    }

    /// The file of one scope.
    pub fn path(&self, scope: Scope) -> PathBuf {
        self.dir.join(format!("{}.md", self.key_of(scope)))
    }

    /// Whom a shelf is for, in a sentence: "the project", "the user", and
    /// in a Work session "this Work project" and "every Work session".
    pub fn whom(&self, scope: Scope) -> &'static str {
        match scope {
            Scope::Project if self.work => "this Work project",
            Scope::Project => "the project",
            Scope::Work => "every Work session",
            Scope::User => "the user",
        }
    }

    /// The file as shown to people: `~/...` where it lies under HOME.
    pub fn shown_path(&self, scope: Scope) -> String {
        tilde(&self.path(scope))
    }

    /// The memories of one scope, oldest first, without the bullet.
    pub fn entries(&self, scope: Scope) -> Vec<String> {
        fs::read_to_string(self.path(scope))
            .map(|text| {
                text.lines()
                    .filter_map(entry_of)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Adds one memory to a scope's file (created with a heading when new).
    /// The same text twice is kept once.
    pub fn remember(&self, scope: Scope, text: &str) -> Result<Change, String> {
        let scope = self.shelf(scope)?;
        let text = one_line(text);
        if text.is_empty() {
            return Err("memory: nothing to remember; give text".into());
        }
        if text.chars().count() > MEMORY_TEXT_LIMIT {
            return Err(format!(
                "memory: {} characters is too long for one memory; keep it under {MEMORY_TEXT_LIMIT} (a fact, not an essay)",
                text.chars().count()
            ));
        }
        let path = self.path(scope);
        let existing = fs::read_to_string(&path).unwrap_or_default();
        let count = existing.lines().filter_map(entry_of).count();
        if existing
            .lines()
            .filter_map(entry_of)
            .any(|e| strip_date(e) == text)
        {
            return Ok(Change { scope, path, count });
        }
        let line = format!("- [{}] {text}\n", today());
        if existing.len() + line.len() > MEMORY_FILE_LIMIT {
            return Err(format!(
                "memory: {} is full ({} bytes); forget what no longer holds before adding more",
                tilde(&path),
                existing.len()
            ));
        }
        fs::create_dir_all(&self.dir)
            .map_err(|e| format!("memory: {}: {e}", self.dir.display()))?;
        let mut out = if existing.is_empty() {
            match scope {
                // The same heading whichever way the shared Work file is
                // reached: a Work session's shelf, or the hub by its key.
                Scope::Project if self.key == WORK_KEY => {
                    "# Memory for every Work session\n\n".to_string()
                }
                Scope::Project => format!("# Memory for {}\n\n", self.key),
                Scope::Work => "# Memory for every Work session\n\n".to_string(),
                Scope::User => "# Memory for every project\n\n".to_string(),
            }
        } else if existing.ends_with('\n') {
            existing
        } else {
            format!("{existing}\n")
        };
        out.push_str(&line);
        write_atomically(&path, &out)?;
        Ok(Change {
            scope,
            path,
            count: count + 1,
        })
    }

    /// Removes the memory whose text contains `needle` (case-insensitive)
    /// from the given scope, or from either when none is given. Several
    /// matches are an error that lists them, so nothing goes by accident.
    pub fn forget(&self, scope: Option<Scope>, needle: &str) -> Result<Change, String> {
        let needle = one_line(needle);
        if needle.is_empty() {
            return Err("memory: nothing to forget; give part of the memory's text".into());
        }
        let scopes: Vec<Scope> = match scope {
            Some(s) => vec![self.shelf(s)?],
            None => self.scopes(),
        };
        let lower = needle.to_lowercase();
        let mut hits: Vec<(Scope, String)> = Vec::new();
        for s in &scopes {
            for e in self.entries(*s) {
                if e.to_lowercase().contains(&lower) {
                    hits.push((*s, e));
                }
            }
        }
        match hits.len() {
            0 => Err(format!(
                "memory: nothing remembered contains {needle:?}{}",
                if scope.is_some() {
                    ""
                } else {
                    "; memory list shows what there is"
                }
            )),
            1 => {
                let (s, entry) = hits.remove(0);
                let path = self.path(s);
                let text = fs::read_to_string(&path).unwrap_or_default();
                let kept: Vec<&str> = text
                    .lines()
                    .filter(|l| entry_of(l) != Some(entry.as_str()))
                    .collect();
                let mut out = kept.join("\n");
                if !out.is_empty() {
                    out.push('\n');
                }
                write_atomically(&path, &out)?;
                Ok(Change {
                    scope: s,
                    path,
                    count: kept.iter().filter_map(|l| entry_of(l)).count(),
                })
            }
            n => Err(format!(
                "memory: {n} memories contain {needle:?}; give more of the one to forget:\n{}",
                hits.iter()
                    .map(|(s, e)| format!("  ({}) {e}", s.as_str()))
                    .collect::<Vec<_>>()
                    .join("\n")
            )),
        }
    }

    /// Empties one scope's file.
    pub fn clear(&self, scope: Scope) -> Result<usize, String> {
        let scope = self.shelf(scope)?;
        let n = self.entries(scope).len();
        let path = self.path(scope);
        if path.exists() {
            fs::remove_file(&path).map_err(|e| format!("memory: {}: {e}", tilde(&path)))?;
        }
        Ok(n)
    }

    /// Every file for people and the model: path, count and entries.
    pub fn list(&self) -> String {
        let mut out = Vec::new();
        for scope in self.scopes() {
            let entries = self.entries(scope);
            out.push(format!(
                "{} memory ({}): {}",
                scope.as_str(),
                self.shown_path(scope),
                match entries.len() {
                    0 => "nothing yet".to_string(),
                    1 => "1 memory".to_string(),
                    n => format!("{n} memories"),
                }
            ));
            out.extend(entries.into_iter().map(|e| format!("  - {e}")));
        }
        out.join("\n")
    }

    /// One line for `/env`.
    pub fn describe(&self) -> String {
        let shelves: Vec<String> = self
            .scopes()
            .into_iter()
            .map(|scope| {
                format!(
                    "{} for {} ({})",
                    self.entries(scope).len(),
                    self.whom(scope),
                    self.shown_path(scope)
                )
            })
            .collect();
        format!("memory: {}", shelves.join(", "))
    }

    /// The `memory` tool as this memory offers it: a Work session's names
    /// its three shelves in words for desk work.
    pub fn tool(&self) -> Tool {
        if !self.work {
            return memory_tool();
        }
        let (project, enumerated, scope_words): (&str, Value, &str) = if self.in_work_project() {
            (
                "It is read at the start of every later session of this Work project (scope project, the default: the project's files, names, decisions and conventions), of every Work session of this person (scope work: how they like their work done, whatever the project), or of every session, Code ones too (scope user).",
                json!(["project", "work", "user"]),
                "project (default): this Work project, shared by all its sessions; work: every Work session of this person; user: every session, Code ones too.",
            )
        } else {
            (
                "This session is in no Work project, so it is read at the start of every later Work session of this person (scope work, also what project means here: how they like their work done) or of every session, Code ones too (scope user).",
                json!(["project", "work", "user"]),
                "work (default; project means the same here, the session being in no Work project): every Work session of this person; user: every session, Code ones too.",
            )
        };
        Tool {
            name: MEMORY_TOOL.to_string(),
            description: format!(
                "Remember something for later sessions: how the person names their files, which figures and formats they use, who is who, a decision and its reason, where things are kept - one short fact per call, under {MEMORY_TEXT_LIMIT} characters, that will still hold in months. {project} Do not store passwords, keys or account numbers, what was just done, or what the files themselves say. forget removes a memory that no longer holds (give enough of its text to match one); list shows everything remembered."
            ),
            parameters: memory_parameters(enumerated, scope_words),
        }
    }

    /// The original, file-order snapshot for callers with no task yet.
    /// The second value names the files that contributed.
    pub fn prompt_section(&self) -> (String, Vec<String>) {
        let mut out = String::new();
        let mut files = Vec::new();
        for scope in self.scopes() {
            let entries = self.entries(scope);
            if entries.is_empty() {
                continue;
            }
            let shown = self.shown_path(scope);
            let mut body = String::new();
            let mut left = 0;
            for e in &entries {
                let line = format!("- {e}\n");
                if body.len() + line.len() > MEMORY_PROMPT_LIMIT {
                    left += 1;
                } else {
                    body.push_str(&line);
                }
            }
            if left > 0 {
                body.push_str(&format!(
                    "[... {left} more in {shown}; memory list shows them all ...]\n"
                ));
            }
            out.push_str(&format!(
                "--- {} memory ({shown}) ---\n{body}",
                scope.as_str()
            ));
            files.push(shown);
        }
        (out, files)
    }

    /// Recall for this task only. The query is never stored or echoed. Each
    /// scope has its own byte budget, including its heading and any marker.
    /// Return just the paths whose entries made it into the prompt.
    pub fn prompt_for(&self, query: &str, budget: usize) -> (String, Vec<String>) {
        let mut out = String::new();
        let mut files = Vec::new();
        if budget == 0 {
            return (out, files);
        }
        let terms = keywords(query).collect::<BTreeSet<_>>();
        for scope in self.scopes() {
            let entries = self.entries(scope);
            // Stable sorting in reverse file order breaks same-day ties in
            // favour of the last addition, including undated, hand-edited notes.
            let mut ranked: Vec<_> = entries.iter().rev().collect();
            ranked.sort_by_cached_key(|entry| {
                let (day, text) = split_date(entry);
                let rule = text
                    .strip_prefix("[correction] ")
                    .or_else(|| text.strip_prefix("[preference] "));
                // Count different matching words, never repetitions. A durable
                // rule wins a tie on topic, not an unrelated or empty query.
                let hits = keywords(rule.unwrap_or(text))
                    .filter(|word| terms.contains(word))
                    .collect::<BTreeSet<_>>()
                    .len();
                Reverse((hits, hits > 0 && rule.is_some(), day))
            });

            // Prefer whole facts to path metadata when space is tight. Skip
            // oversized bullets instead of truncating a rule mid-sentence.
            let heading = format!("{} memory:\n", scope.as_str());
            let mut body = String::new();
            let mut left = 0;
            for entry in ranked {
                if heading.len() + body.len() + entry.len() + 3 > budget {
                    left += 1;
                    continue;
                }
                body.push_str("- ");
                body.push_str(entry);
                body.push('\n');
            }
            if body.is_empty() {
                continue;
            }
            let shown = self.shown_path(scope);
            let full = format!("--- {} memory ({shown}) ---\n", scope.as_str());
            let header = if full.len() + body.len() <= budget {
                full
            } else {
                heading
            };
            out.push_str(&header);
            out.push_str(&body);
            if left > 0 {
                let marker = format!("[... {left} more; memory list shows them all ...]\n");
                if header.len() + body.len() + marker.len() <= budget {
                    out.push_str(&marker);
                }
            }
            files.push(shown);
        }
        (out, files)
    }
}

/// Match whole words across punctuation (including paths and snake_case).
/// Ignore filler but keep short technical terms such as UI, CI and rg.
fn keywords(text: &str) -> impl Iterator<Item = String> {
    const FILLER: &[&str] = &[
        "an", "and", "are", "as", "at", "be", "by", "can", "do", "for", "from", "how", "in", "is",
        "it", "me", "my", "of", "ok", "on", "or", "please", "that", "the", "this", "to", "we",
        "with", "yes", "you",
    ];
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|word| word.chars().nth(1).is_some())
        .map(str::to_lowercase)
        .filter(|word| !FILLER.contains(&word.as_str()))
}

/// The system-prompt paragraph that carries the memory.
pub fn memory_paragraph(memory: &str) -> String {
    let text = memory.trim();
    if text.is_empty() {
        return String::new();
    }
    format!(
        "What you remembered in earlier runs and sessions follows. It may be out of date, so check it against the files where it matters; the memory tool adds to it or corrects it.\n{text}\n"
    )
}

/// The `memory` tool.
pub fn memory_tool() -> Tool {
    Tool {
        name: MEMORY_TOOL.to_string(),
        description: format!(
            "Remember something for later runs and sessions in this project: a convention the files do not state, a gotcha, a decision and its reason, where things live, how to run a check - one short fact per call, under {MEMORY_TEXT_LIMIT} characters. Later runs recall relevant or recent facts here (scope project, the default); only use scope user for a rule explicitly meant for every project. Do not store secrets, transcripts, or what the repository's files already say. forget removes a memory that no longer holds (give enough of its text to match one); list shows everything remembered."
        ),
        parameters: memory_parameters(
            json!(["project", "user"]),
            "project (default): this repository; user: every project of this user.",
        ),
    }
}

fn memory_parameters(scopes: Value, scope_words: &str) -> Value {
    json!({"type":"object","properties":{
        "action":{"type":"string","enum":["remember","forget","list"],"description":"remember adds text; forget removes the one memory containing text; list shows all."},
        "text":{"type":"string","description":"The fact to remember, or part of the memory to forget."},
        "kind":{"type":"string","enum":["correction","preference"],"description":"Optional for remember: a durable correction or preference the user explicitly gave. Save only the rule, never the conversation. Omit for ordinary facts."},
        "scope":{"type":"string","enum":scopes,"description":scope_words}
    },"required":["action"]})
}

/// A parsed `memory` call.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MemoryAction {
    Remember { scope: Scope, text: String },
    Forget { scope: Option<Scope>, text: String },
    List,
}

impl MemoryAction {
    pub fn parse(arguments: &str) -> Result<MemoryAction, String> {
        let args: Value = serde_json::from_str(arguments).unwrap_or(Value::Null);
        if !args.is_object() {
            return Err("arguments must be a JSON object with an action".into());
        }
        let str_of = |key: &str| -> Result<String, String> {
            match args.get(key) {
                None | Some(Value::Null) => Ok(String::new()),
                Some(Value::String(s)) => Ok(s.trim().to_string()),
                Some(other) => Err(format!(
                    "argument {key} must be a string, not {}",
                    match other {
                        Value::Bool(_) => "a boolean",
                        Value::Number(_) => "a number",
                        Value::Array(_) => "an array",
                        _ => "an object",
                    }
                )),
            }
        };
        let action = str_of("action")?.to_ascii_lowercase();
        let text = str_of("text")?;
        let scope_given = !str_of("scope")?.is_empty();
        let scope = Scope::parse(&str_of("scope")?)?;
        match action.as_str() {
            "remember" | "add" | "store" | "save" => {
                // Ordinary Markdown, so the owner can inspect, edit and forget
                // a rule exactly as any other fact. No transcript or sidecar.
                let text = match str_of("kind")?.to_ascii_lowercase().as_str() {
                    "" => text,
                    "correction" | "preference" if text.is_empty() => {
                        return Err("nothing to remember; give text".into());
                    }
                    kind @ ("correction" | "preference") => format!("[{kind}] {text}"),
                    other => return Err(format!("kind {other:?} is not correction or preference")),
                };
                Ok(MemoryAction::Remember { scope, text })
            }
            "forget" | "remove" | "delete" => Ok(MemoryAction::Forget {
                scope: scope_given.then_some(scope),
                text,
            }),
            "list" | "show" | "" => Ok(MemoryAction::List),
            other => Err(format!(
                "unknown action {other}; use remember, forget or list"
            )),
        }
    }

    /// The short form a step shows: `remember project: text`.
    pub fn spec(&self) -> String {
        match self {
            MemoryAction::Remember { scope, text } => {
                format!("remember {}: {}", scope.as_str(), one_line(text))
            }
            MemoryAction::Forget { scope, text } => format!(
                "forget{}: {}",
                scope
                    .map(|s| format!(" {}", s.as_str()))
                    .unwrap_or_default(),
                one_line(text)
            ),
            MemoryAction::List => "list".to_string(),
        }
    }

    /// What a permission rule matches: the scope of a change, `list` for a
    /// look.
    pub fn subject(&self) -> String {
        match self {
            MemoryAction::Remember { scope, .. } => scope.as_str().to_string(),
            MemoryAction::Forget { scope, .. } => {
                scope.map_or("project".to_string(), |s| s.as_str().to_string())
            }
            MemoryAction::List => "list".to_string(),
        }
    }
}

/// The key a project's memory file is named by: the fleet's project slug
/// when the run has one, else the repository's `origin` as a slug
/// (`github.com-owner-repo`), else the directory's path as one. A chat in
/// the owner's checkout and the jobs on the project's clones share a key
/// when the project is registered (the caller passes its slug).
pub fn project_key(cwd: &str, project: &str) -> String {
    let project = project.trim();
    if !project.is_empty() {
        return slug(project);
    }
    if let Some(remote) = origin_url(cwd) {
        return slug(&normalize_remote(&remote));
    }
    let abs = fs::canonicalize(cwd)
        .map(|p| p.display().to_string())
        .unwrap_or_else(|_| cwd.to_string());
    slug(abs.trim_start_matches('/'))
}

fn origin_url(cwd: &str) -> Option<String> {
    let out = Command::new("git")
        .args(["-C", cwd, "remote", "get-url", "origin"])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let url = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (!url.is_empty()).then_some(url)
}

/// `git@github.com:owner/repo.git`, `https://github.com/owner/repo.git`
/// and `ssh://git@github.com/owner/repo` all become `github.com/owner/repo`.
pub fn normalize_remote(url: &str) -> String {
    let mut s = url.trim();
    if let Some(i) = s.find("://") {
        s = &s[i + 3..];
    }
    if let Some(i) = s.find('@')
        && !s[..i].contains('/')
    {
        s = &s[i + 1..];
    }
    let s = s.replacen(':', "/", 1);
    let s = s.trim_end_matches('/');
    let s = s.strip_suffix(".git").unwrap_or(s);
    s.to_lowercase()
}

/// A file-name-safe form: lowercase, `[a-z0-9._-]`, runs of anything else
/// as one dash, at most 100 characters.
pub fn slug(s: &str) -> String {
    let mut out = String::new();
    let mut dash = false;
    for c in s.chars() {
        let c = c.to_ascii_lowercase();
        if c.is_ascii_alphanumeric() || c == '.' || c == '_' {
            out.push(c);
            dash = false;
        } else if !dash && !out.is_empty() {
            out.push('-');
            dash = true;
        }
    }
    let out = out.trim_matches(|c| c == '-' || c == '.').to_string();
    let out: String = out.chars().take(100).collect();
    if out.is_empty() {
        "project".to_string()
    } else {
        out
    }
}

fn entry_of(line: &str) -> Option<&str> {
    let t = line.trim_end();
    t.strip_prefix("- ")
        .or_else(|| t.strip_prefix("* "))
        .map(str::trim)
        .filter(|e| !e.is_empty())
}

/// The text of an entry without the `[YYYY-MM-DD] ` the tool put first.
fn strip_date(entry: &str) -> &str {
    split_date(entry).1
}

/// An entry as the day it was remembered (when the tool wrote it with one)
/// and its text: `[2026-01-02] use rg` is `(Some("2026-01-02"), "use rg")`,
/// a hand-written `use rg` is `(None, "use rg")`.
pub fn split_date(entry: &str) -> (Option<&str>, &str) {
    if entry.len() > 12
        && entry.starts_with('[')
        && entry.as_bytes()[11] == b']'
        && entry.as_bytes()[5] == b'-'
        && entry.as_bytes()[8] == b'-'
        && entry[1..11]
            .bytes()
            .enumerate()
            .all(|(i, b)| matches!(i, 4 | 7) || b.is_ascii_digit())
    {
        (Some(&entry[1..11]), entry[12..].trim_start())
    } else {
        (None, entry)
    }
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn today() -> String {
    chrono::Utc::now().format("%Y-%m-%d").to_string()
}

fn tilde(path: &Path) -> String {
    let shown = path.display().to_string();
    match std::env::var("HOME") {
        Ok(home) if !home.is_empty() && shown.starts_with(&home) => {
            format!("~{}", &shown[home.len()..])
        }
        _ => shown,
    }
}

fn write_atomically(path: &Path, text: &str) -> Result<(), String> {
    let tmp = path.with_extension(format!("md.{}.tmp", std::process::id()));
    fs::write(&tmp, text).map_err(|e| format!("memory: {}: {e}", tilde(path)))?;
    fs::rename(&tmp, path).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        format!("memory: {}: {e}", tilde(path))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn memory() -> (tempfile::TempDir, Memory) {
        let dir = tempfile::tempdir().unwrap();
        let m = Memory::new(dir.path().to_str().unwrap(), "github.com-acme-app");
        (dir, m)
    }

    #[test]
    fn remember_appends_dated_bullets_once_each_and_forget_takes_one_out() {
        let (_dir, m) = memory();
        let c = m
            .remember(Scope::Project, "  tests need\n  cargo test -p app  ")
            .unwrap();
        assert_eq!(c.count, 1);
        assert_eq!(c.path, m.path(Scope::Project));
        let again = m
            .remember(Scope::Project, "tests need cargo test -p app")
            .unwrap();
        assert_eq!(again.count, 1, "the same text is kept once");
        m.remember(Scope::Project, "the API lives in crates/api")
            .unwrap();
        m.remember(Scope::User, "prefers the short reply").unwrap();
        let text = fs::read_to_string(m.path(Scope::Project)).unwrap();
        assert!(
            text.starts_with("# Memory for github.com-acme-app\n\n- ["),
            "{text}"
        );
        assert_eq!(text.matches("\n- [").count(), 2, "{text}");
        let entries = m.entries(Scope::Project);
        assert_eq!(entries.len(), 2);
        assert!(
            entries[0].ends_with("] tests need cargo test -p app"),
            "{entries:?}"
        );

        let err = m.forget(None, "the").unwrap_err();
        assert!(err.contains("2 memories contain \"the\""), "{err}");
        assert!(
            err.contains("(project) ") && err.contains("(user) "),
            "{err}"
        );
        let c = m.forget(None, "API lives").unwrap();
        assert_eq!((c.scope, c.count), (Scope::Project, 1));
        assert_eq!(m.entries(Scope::Project).len(), 1);
        let err = m.forget(Some(Scope::User), "API").unwrap_err();
        assert!(err.contains("nothing remembered contains \"API\""), "{err}");
        assert_eq!(m.clear(Scope::User).unwrap(), 1);
        assert!(m.entries(Scope::User).is_empty());
        assert!(!m.path(Scope::User).exists());
    }

    #[test]
    fn hand_edited_files_keep_their_other_lines() {
        let (_dir, m) = memory();
        fs::create_dir_all(m.path(Scope::Project).parent().unwrap()).unwrap();
        fs::write(
            m.path(Scope::Project),
            "# Notes\n\nSome prose.\n- hand written one\n* starred two\n\n## More\n- three",
        )
        .unwrap();
        assert_eq!(
            m.entries(Scope::Project),
            ["hand written one", "starred two", "three"]
        );
        m.remember(Scope::Project, "four").unwrap();
        m.forget(Some(Scope::Project), "two").unwrap();
        let text = fs::read_to_string(m.path(Scope::Project)).unwrap();
        assert!(
            text.starts_with("# Notes\n\nSome prose.\n- hand written one\n\n## More\n- three\n- ["),
            "{text}"
        );
        assert!(text.ends_with("] four\n"), "{text}");
    }

    #[test]
    fn limits_hold_for_one_memory_and_the_file() {
        let (_dir, m) = memory();
        let long = "x".repeat(MEMORY_TEXT_LIMIT + 1);
        let err = m.remember(Scope::Project, &long).unwrap_err();
        assert!(err.contains("too long for one memory"), "{err}");
        assert!(
            m.remember(Scope::Project, "")
                .unwrap_err()
                .contains("nothing to remember")
        );
        fs::create_dir_all(&m.dir).unwrap();
        fs::write(
            m.path(Scope::User),
            format!("# Memory\n{}", "- a\n".repeat(MEMORY_FILE_LIMIT / 4)),
        )
        .unwrap();
        let err = m.remember(Scope::User, "one more").unwrap_err();
        assert!(err.contains("is full"), "{err}");
    }

    #[test]
    fn the_prompt_section_carries_both_files_cut_with_a_marker() {
        let (_dir, m) = memory();
        assert_eq!(m.prompt_section(), (String::new(), Vec::new()));
        assert!(memory_paragraph("").is_empty());
        m.remember(Scope::User, "likes tabs").unwrap();
        for i in 0..200 {
            m.remember(Scope::Project, &format!("fact {i} {}", "y".repeat(100)))
                .unwrap();
        }
        let (text, files) = m.prompt_section();
        assert_eq!(files.len(), 2);
        assert!(text.starts_with("--- project memory ("), "{text}");
        assert!(text.contains("] fact 0 yyyy"), "{text}");
        assert!(text.contains("more in "), "{text}");
        assert!(text.contains("--- user memory ("), "{text}");
        assert!(text.contains("] likes tabs\n"), "{text}");
        let para = memory_paragraph(&text);
        assert!(
            para.starts_with("What you remembered in earlier runs"),
            "{para}"
        );
        let list = m.list();
        assert!(
            list.contains("project memory (") && list.contains("200 memories"),
            "{list}"
        );
        assert!(
            list.contains("user memory (") && list.contains("1 memory\n  - ["),
            "{list}"
        );
        let line = m.describe();
        assert!(line.starts_with("memory: 200 for the project ("), "{line}");
        assert!(line.contains(", 1 for the user ("), "{line}");
    }

    #[test]
    fn recall_ranks_distinct_hits_then_relevant_rules_then_recency() {
        let (_dir, m) = memory();
        let notes = "- [2025-01-01] src/ledger_export.rs\n\
                     - [2025-02-01] [correction] ledger uses cents\n\
                     - [2025-03-01] [preference] export as CSV\n\
                     - [2026-04-01] ledger ledger ledger\n\
                     - [2026-09-01] [correction] exportable reports\n\
                     - [2026-04-01] export formats\n\
                     - [2026-02-01] export defaults\n";
        fs::create_dir_all(&m.dir).unwrap();
        fs::write(m.path(Scope::Project), notes).unwrap();
        let query = "Please EXPORT the Ledger. private-query-only";
        let (text, files) = m.prompt_for(query, 1024);
        assert_eq!(
            text.lines()
                .filter_map(entry_of)
                .map(strip_date)
                .collect::<Vec<_>>(),
            [
                "src/ledger_export.rs",
                "[preference] export as CSV",
                "[correction] ledger uses cents",
                "export formats",
                "ledger ledger ledger",
                "export defaults",
                "[correction] exportable reports"
            ]
        );
        assert_eq!(files, [m.shown_path(Scope::Project)]);
        assert!(!text.contains("private-query-only"));
        assert_eq!(m.prompt_for(query, 1024), (text, files));
        assert_eq!(fs::read_to_string(m.path(Scope::Project)).unwrap(), notes);
        let (short, _) = m.prompt_for(query, 64);
        assert!(short.contains("src/ledger_export.rs"), "{short}");
        assert_eq!(short.lines().filter_map(entry_of).count(), 1);
    }

    #[test]
    fn tiny_queries_fall_back_to_recent_notes_but_keep_short_technical_terms() {
        let (_dir, m) = memory();
        m.remember(Scope::Project, "[correction] the CI is ok")
            .unwrap();
        m.remember(Scope::Project, "newest note").unwrap();
        for query in ["", "a", "the", "ok", "correction", "???"] {
            let (text, _) = m.prompt_for(query, 64);
            assert!(text.contains("newest note"), "{query}: {text}");
        }
        let (text, _) = m.prompt_for("ci?", 64);
        assert!(text.contains("the CI is ok"), "{text}");
    }

    #[test]
    fn budgets_are_per_shelf_in_bytes_and_never_split_a_fact() {
        let dir = tempfile::tempdir().unwrap();
        let m = Memory::for_work(dir.path().to_str().unwrap(), "WP-001");
        for scope in m.scopes() {
            m.remember(scope, "é€").unwrap();
            m.remember(scope, &"oversized".repeat(16)).unwrap();
        }
        let budget = format!("project memory:\n- [{}] é€\n", today()).len();
        let (text, files) = m.prompt_for("oversized", budget);
        assert!(text.len() <= 3 * budget);
        assert_eq!(text.matches("é€\n").count(), 3);
        assert!(!text.contains("oversized"));
        let paths: Vec<_> = m.scopes().into_iter().map(|s| m.shown_path(s)).collect();
        assert_eq!(files, paths);
        let (text, files) = m.prompt_for("", budget - 1);
        assert_eq!(files, paths[1..]);
        assert!(!text.contains("project memory"));
        for tiny in [0, 1, 12] {
            assert_eq!(m.prompt_for("", tiny), (String::new(), vec![]));
        }
    }

    #[test]
    fn explicit_rules_are_ordinary_project_bullets_that_can_be_listed_and_forgotten() {
        let (_dir, m) = memory();
        assert_eq!(
            m.tool().parameters["properties"]["kind"]["enum"],
            json!(["correction", "preference"])
        );
        for kind in ["correction", "preference"] {
            let args = json!({"action":"remember", "kind":kind, "text":"prefer CSV"});
            let MemoryAction::Remember { scope, text } =
                MemoryAction::parse(&args.to_string()).unwrap()
            else {
                panic!("{args}")
            };
            assert_eq!(scope, Scope::Project);
            assert_eq!(text, format!("[{kind}] prefer CSV"));
            m.remember(scope, &text).unwrap();
            assert_eq!(m.remember(scope, &text).unwrap().count, 1);
            assert!(m.list().contains(&text));
            assert!(!m.path(Scope::User).exists());
            m.forget(None, "prefer CSV").unwrap();
            assert_eq!(m.prompt_for("CSV", 256), (String::new(), vec![]));
        }
        for args in [
            json!({"action":"remember", "kind":"correction", "text":"  "}),
            json!({"action":"remember", "kind":"other", "text":"example"}),
            json!({"action":"remember", "kind":false, "text":"example"}),
        ] {
            assert!(MemoryAction::parse(&args.to_string()).is_err());
        }
    }

    #[test]
    fn actions_parse_with_scopes_and_describe_themselves() {
        let a = MemoryAction::parse(r#"{"action":"remember","text":" use  rg ","scope":"user"}"#)
            .unwrap();
        assert_eq!(
            a,
            MemoryAction::Remember {
                scope: Scope::User,
                text: "use  rg".into()
            }
        );
        assert_eq!(a.spec(), "remember user: use rg");
        assert_eq!(a.subject(), "user");
        let f = MemoryAction::parse(r#"{"action":"forget","text":"rg"}"#).unwrap();
        assert_eq!(
            f,
            MemoryAction::Forget {
                scope: None,
                text: "rg".into()
            }
        );
        assert_eq!(f.spec(), "forget: rg");
        assert_eq!(f.subject(), "project");
        let f =
            MemoryAction::parse(r#"{"action":"delete","text":"rg","scope":"project"}"#).unwrap();
        assert_eq!(f.spec(), "forget project: rg");
        assert_eq!(
            MemoryAction::parse(r#"{"action":"list"}"#).unwrap(),
            MemoryAction::List
        );
        assert!(
            MemoryAction::parse(r#"{"action":"dance"}"#)
                .unwrap_err()
                .contains("unknown action dance")
        );
        assert!(
            MemoryAction::parse(r#"{"action":"remember","scope":"team"}"#)
                .unwrap_err()
                .contains("scope \"team\" is not project or user")
        );
        assert!(
            MemoryAction::parse(r#"{"action":"remember","text":7}"#)
                .unwrap_err()
                .contains("text must be a string, not a number")
        );
        assert!(
            MemoryAction::parse("[]")
                .unwrap_err()
                .contains("JSON object")
        );
    }

    /// A Work session's memory has three shelves, read narrowest first:
    /// its Work project's, the one every Work session shares, the user's.
    /// Without a project the default scope lands on the shared shelf.
    #[test]
    fn a_work_sessions_memory_has_a_shelf_for_the_project_and_one_for_all_work() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().to_str().unwrap();
        let m = Memory::for_work(home, " WP-001 ");
        assert!(m.is_work());
        assert_eq!(m.key(), "work-project-wp-001");
        assert_eq!(m.scopes(), [Scope::Project, Scope::Work, Scope::User]);
        assert!(
            m.path(Scope::Project)
                .ends_with("memory/work-project-wp-001.md")
        );
        assert!(m.path(Scope::Work).ends_with("memory/work-sessions.md"));
        assert!(m.path(Scope::User).ends_with("memory/user.md"));
        assert_eq!(
            [
                m.key_of(Scope::Project),
                m.key_of(Scope::Work),
                m.key_of(Scope::User)
            ],
            ["work-project-wp-001", "work-sessions", "user"]
        );

        let c = m
            .remember(Scope::Project, "the ledger is ledger.xlsx")
            .unwrap();
        assert_eq!((c.scope, c.count), (Scope::Project, 1));
        let c = m.remember(Scope::Work, "totals in euros").unwrap();
        assert_eq!((c.scope, c.count), (Scope::Work, 1));
        m.remember(Scope::User, "prefers short replies").unwrap();
        assert!(
            fs::read_to_string(m.path(Scope::Work))
                .unwrap()
                .starts_with("# Memory for every Work session\n\n- ["),
        );
        // The prompt reads the three in that order, each under its name.
        let (text, files) = m.prompt_section();
        let at = |needle: &str| {
            text.find(needle)
                .unwrap_or_else(|| panic!("{needle}: {text}"))
        };
        assert!(
            at("--- project memory (") < at("the ledger is ledger.xlsx")
                && at("the ledger is ledger.xlsx") < at("--- work memory (")
                && at("--- work memory (") < at("totals in euros")
                && at("totals in euros") < at("--- user memory (")
                && at("--- user memory (") < at("prefers short replies"),
            "{text}"
        );
        assert_eq!(files.len(), 3);
        let list = m.list();
        assert!(
            list.contains("project memory (") && list.contains("work memory ("),
            "{list}"
        );
        assert!(
            m.describe().contains("1 for this Work project (")
                && m.describe().contains("1 for every Work session (")
                && m.describe().contains("1 for the user ("),
            "{}",
            m.describe()
        );
        // Forget without a scope looks on all three; clear takes a shelf.
        let c = m.forget(None, "euros").unwrap();
        assert_eq!((c.scope, c.count), (Scope::Work, 0));
        assert_eq!(m.clear(Scope::Project).unwrap(), 1);
        assert!(!m.path(Scope::Project).exists());

        // In no project: two shelves, and "project" means the shared one.
        let loose = Memory::for_work(home, "");
        assert_eq!(loose.key(), WORK_KEY);
        assert_eq!(loose.scopes(), [Scope::Work, Scope::User]);
        let c = loose
            .remember(Scope::Project, "reports go out as PDF")
            .unwrap();
        assert_eq!(c.scope, Scope::Work);
        assert_eq!(c.path, loose.path(Scope::Work));
        assert_eq!(loose.entries(Scope::Work), loose.entries(Scope::Project));
        let c = loose.forget(Some(Scope::Project), "PDF").unwrap();
        assert_eq!(c.scope, Scope::Work);
        let (text, _) = loose.prompt_section();
        assert!(!text.contains("--- project memory"), "{text}");

        // Outside Work nothing changes: two shelves, and `work` is refused.
        let code = Memory::new(home, "acme-app");
        assert!(!code.is_work());
        assert_eq!(code.scopes(), [Scope::Project, Scope::User]);
        for refused in [
            code.remember(Scope::Work, "x").map(|_| ()),
            code.forget(Some(Scope::Work), "x").map(|_| ()),
            code.clear(Scope::Work).map(|_| ()),
        ] {
            assert_eq!(
                refused.unwrap_err(),
                "memory: scope work is the shelf of Work sessions; use project or user here"
            );
        }
        assert_eq!(
            code.describe(),
            format!(
                "memory: 0 for the project ({}), 1 for the user ({})",
                code.shown_path(Scope::Project),
                code.shown_path(Scope::User)
            )
        );
    }

    /// The tool a Work session is offered speaks of desk work and names
    /// its shelves; every other run's is the one it always was.
    #[test]
    fn the_work_tool_names_its_shelves_in_words_for_desk_work() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().to_str().unwrap();
        assert_eq!(Memory::new(home, "acme-app").tool(), memory_tool());
        let plain = memory_tool();
        assert_eq!(
            plain.parameters["properties"]["scope"]["enum"],
            json!(["project", "user"])
        );

        let tool = Memory::for_work(home, "WP-001").tool();
        assert_eq!(tool.name, MEMORY_TOOL);
        assert_eq!(
            tool.parameters["properties"]["scope"]["enum"],
            json!(["project", "work", "user"])
        );
        assert_eq!(tool.parameters["required"], json!(["action"]));
        for says in [
            "how the person names their files",
            "scope project, the default",
            "every later session of this Work project",
            "scope work: how they like their work done",
            "Do not store passwords, keys or account numbers",
        ] {
            assert!(
                tool.description.contains(says),
                "{says:?}: {}",
                tool.description
            );
        }
        for not in ["repository", "this project (scope project)", "the clone"] {
            assert!(
                !tool.description.contains(not),
                "{not:?}: {}",
                tool.description
            );
        }
        let loose = Memory::for_work(home, "").tool();
        assert!(
            loose
                .description
                .contains("This session is in no Work project"),
            "{}",
            loose.description
        );
        assert!(
            loose.parameters["properties"]["scope"]["description"]
                .as_str()
                .unwrap()
                .starts_with("work (default; project means the same here"),
            "{}",
            loose.parameters
        );
        // A call names the shelf like any other scope.
        assert_eq!(
            MemoryAction::parse(r#"{"action":"remember","scope":"work","text":"euros"}"#).unwrap(),
            MemoryAction::Remember {
                scope: Scope::Work,
                text: "euros".into()
            }
        );
    }

    #[test]
    fn split_date_takes_the_tools_day_prefix_and_leaves_other_brackets() {
        assert_eq!(
            split_date("[2026-01-02] use rg"),
            (Some("2026-01-02"), "use rg")
        );
        assert_eq!(
            split_date("[2026-01-02]  spaced"),
            (Some("2026-01-02"), "spaced")
        );
        assert_eq!(split_date("use rg"), (None, "use rg"));
        assert_eq!(
            split_date("[TODO-12345] not a date"),
            (None, "[TODO-12345] not a date")
        );
        assert_eq!(split_date("[2026-01-02]"), (None, "[2026-01-02]"));
        assert_eq!(strip_date("[2026-01-02] x"), "x");
    }

    #[test]
    fn keys_come_from_the_project_slug_the_remote_or_the_path() {
        assert_eq!(project_key("/nowhere", " My Project "), "my-project");
        assert_eq!(
            normalize_remote("git@github.com:Acme/App.git"),
            "github.com/acme/app"
        );
        assert_eq!(
            normalize_remote("https://user@github.com/acme/app.git/"),
            "github.com/acme/app"
        );
        assert_eq!(
            normalize_remote("ssh://git@github.com/acme/app"),
            "github.com/acme/app"
        );
        assert_eq!(slug("github.com/acme/app"), "github.com-acme-app");
        assert_eq!(slug("/Users/me/src/app"), "users-me-src-app");
        assert_eq!(slug("///"), "project");
        assert_eq!(slug("a".repeat(150).as_str()).len(), 100);
        let dir = tempfile::tempdir().unwrap();
        let plain = project_key(dir.path().to_str().unwrap(), "");
        assert!(
            plain.ends_with(&slug(dir.path().file_name().unwrap().to_str().unwrap())),
            "{plain}"
        );
        let ok = Command::new("git")
            .args(["-C", dir.path().to_str().unwrap(), "init", "-q"])
            .status()
            .unwrap()
            .success();
        if ok {
            Command::new("git")
                .args([
                    "-C",
                    dir.path().to_str().unwrap(),
                    "remote",
                    "add",
                    "origin",
                    "git@github.com:acme/app.git",
                ])
                .status()
                .unwrap();
            assert_eq!(
                project_key(dir.path().to_str().unwrap(), ""),
                "github.com-acme-app"
            );
        }
    }
}
