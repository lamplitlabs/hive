mod product;
pub(crate) use product::memory_budget;

use crate::agents::{AgentDef, describe_for_tool, model_allowed, withheld_tools};
use crate::artifact_tool::{self, TOOL as ARTIFACT_TOOL};
use crate::background::{
    BACKGROUND_LIMIT, BACKGROUND_WAIT_DEFAULT, BACKGROUND_WAIT_LIMIT, Managed, PROCESS_TOOL,
    PROCESS_WAIT_DEFAULT, ProcView, Process, ProcessAction, Procs, dropped_marker, fmt_dur,
    process_tool,
};
use crate::browser::{BROWSER_FAILED_EXIT, BROWSER_TOOL, BrowserAction, browser_tool};
use crate::compact::{
    COMPACT_KEEP_RECENT, COMPACT_MARKER, COMPACT_MIN_GAP_CALLS, DEFAULT_COMPACT_AT,
    apply_compaction, compaction_cut, estimate_request_bytes, over_request_budget,
    render_transcript, should_compact, summary_request,
};
use crate::computer::{
    BLOCKED_BY_HOOK, COMPUTER_TOOL, ComputerAction, ComputerDesk, DENIED_BY_RULE, Planned,
    SCREENSHOT_NOTE, always_rule, computer_tool, is_screenshot_note,
    subject_of as computer_subject_of, subject_of_action as computer_subject_of_action,
};
use crate::fetch::{
    FETCH_BYTE_LIMIT, FETCH_TIMEOUT, FETCH_TOOL, FetchPolicy, fetch, fetch_tool, url_host,
};
use crate::hooks::{
    HOOK_BLOCK_EXIT, HOOK_OUTPUT_LIMIT, HOOK_PAYLOAD_LIMIT, Hook, HookEvent, HookSet, cut_bytes,
    hook_command, run_payload, tool_payload,
};
use crate::memory::{MEMORY_TOOL, Memory, MemoryAction, memory_paragraph};
use crate::permissions::{self, Rule, Rules};
use crate::picture::{self, PictureFile};
use crate::repair::{RepairedCall, invalid_arguments_result, repair_call, repair_tool_arguments};
use crate::rewind::{self, Rewind};
use crate::search::{SEARCH_TIMEOUT, WEB_SEARCH_TOOL, WebSearch, web_search_tool};
use crate::skills::{SKILL_TOOL, Skill, load_skill, skill_tool};
use crate::tasks_tool::{TASK_TOOL, TaskAction, TaskDesk, task_tool};
use crate::trim::{result_chars, trim_for_request};
use crate::work_automation::{self, TOOL as AUTOMATION_TOOL};
use anyhow::anyhow;
use hive_provider::{
    CancelToken, ImageContent, Message, Provider, Request, Role, Tool, ToolCall, Usage,
};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

pub const DEFAULT_MAX_STEPS: i32 = 60;
/// The `max_steps` of a run with no call cap (`harness.max_steps none`):
/// the wall clock, the cost cap and compaction bound it instead.
pub const MAX_STEPS_NONE: i32 = i32::MAX;
/// The context window a run works to when neither the owner nor the
/// provider's model list names one, so compaction still has a threshold.
pub const DEFAULT_CONTEXT_WINDOW: i32 = 128_000;
/// Percent of the context window past which older observations collapse
/// to one-liners, the second level of context discipline.
pub const HARD_PRUNE_AT_PERCENT: i32 = 80;
pub const DEFAULT_STEP_TIMEOUT: Duration = Duration::from_secs(5 * 60);
/// Deadline for a `git commit` (and friends) whose pre-commit hook runs the
/// project's verify command: verify alone commonly runs 10-16 min after a
/// lock wait, so the generic step timeout killed green-in-progress commits.
pub const DEFAULT_COMMIT_TIMEOUT: Duration = Duration::from_secs(25 * 60);
/// First line of the pre-commit hook the runner installs
/// (`hive_runner::keys::pre_commit_hook_script`); its presence tells the
/// harness that a commit step carries the verify gate.
pub const VERIFY_GATE_HOOK_MARKER: &str = "# hive: verify-before-commit gate";
pub const DEFAULT_OUTPUT_LIMIT: usize = 20000;
pub const DEFAULT_KEEP_OBSERVATIONS: usize = 5;
pub const DEFAULT_MAX_FORMAT_ERRORS: i32 = 3;
pub const DEFAULT_FORMAT_RETRIES: i32 = 1;

pub use DEFAULT_COMMIT_TIMEOUT as DefaultCommitTimeout;
pub use DEFAULT_FORMAT_RETRIES as DefaultFormatRetries;
pub use DEFAULT_KEEP_OBSERVATIONS as DefaultKeepObservations;
pub use DEFAULT_MAX_FORMAT_ERRORS as DefaultMaxFormatErrors;
pub use DEFAULT_MAX_STEPS as DefaultMaxSteps;
pub use DEFAULT_OUTPUT_LIMIT as DefaultOutputLimit;

/// A step budget as the model and the owner read it: the number, or
/// `unlimited` for [`MAX_STEPS_NONE`].
pub fn max_steps_text(max_steps: i32) -> String {
    if max_steps == MAX_STEPS_NONE {
        "unlimited".to_string()
    } else {
        max_steps.to_string()
    }
}

/// A step budget as the owner writes it (`--max-steps`,
/// `harness.max_steps`): a positive count, or one of
/// [`hive_store::NONE_WORDS`] for [`MAX_STEPS_NONE`]. `None` for an empty,
/// zero or unreadable value, which leaves the next source to decide.
pub fn parse_max_steps(text: &str) -> Option<i32> {
    let text = text.trim();
    if hive_store::NONE_WORDS.contains(&text.to_ascii_lowercase().as_str()) {
        return Some(MAX_STEPS_NONE);
    }
    text.parse::<i32>().ok().filter(|n| *n > 0)
}

/// `harness.max_steps` as the store holds it, or [`DEFAULT_MAX_STEPS`].
pub fn max_steps_setting(store: &hive_store::Store) -> i32 {
    parse_max_steps(&store.setting("harness.max_steps", "")).unwrap_or(DEFAULT_MAX_STEPS)
}
pub use DEFAULT_STEP_TIMEOUT as DefaultStepTimeout;

pub fn bash_tool() -> Tool {
    bash_tool_for(false)
}

/// The `bash` tool; with `background` it also takes `background: true`
/// (the command keeps running after the call returns and the `process`
/// tool manages it) and `wait`.
pub fn bash_tool_for(background: bool) -> Tool {
    let mut properties = json!({
        "command":{"type":"string","description":"The shell command to run with /bin/sh -c."},
        "description":{"type":"string","description":"One short plain-English sentence (under 100 characters) saying what the command does, for the person watching: 'Run the unit tests', 'List the files that mention retries'."}
    });
    let mut description = "Run one non-interactive /bin/sh command in the working directory. Each call is a fresh process; chain setup and use with &&. Always give a description: the owner reads it instead of the command.".to_string();
    if background {
        description.push_str(&format!(
            " With background:true the command keeps running after this call returns with its id (bg-1) and first output; use it for servers, watchers and long checks, then read, wait for or stop it with the process tool. wait is how many seconds to give it first (default {}): a command that ends within them returns its whole result like a foreground one.",
            BACKGROUND_WAIT_DEFAULT.as_secs()
        ));
        properties["background"] = json!({"type":"boolean","description":"Start the command in the background and return at once (default false)."});
        properties["wait"] = json!({"type":"integer","description":"With background: seconds to wait for the command to end before leaving it running."});
    }
    Tool {
        name: "bash".to_string(),
        description,
        parameters: json!({"type":"object","properties":properties,"required":["command","description"]}),
    }
}

pub fn read_tool() -> Tool {
    Tool {
        name: "read".to_string(),
        description: "Read one file inside the clone, every line numbered. Give start and end (1-based, inclusive) to read a range; a binary file reports its size. A PNG or JPEG picture is shown to you as a picture, in a message after the results; one in the run's artifacts or temp folder is read by its absolute path. A large picture is scaled down to fit the request, and start and end then show a range of its rows of pixels at full size. A reply shows up to four pictures, each for your next three replies: read the ones you compare in one reply.".to_string(),
        parameters: json!({"type":"object","properties":{
            "path":{"type":"string","description":"Path relative to the clone root; for a picture in the run's artifacts or temp folder, its absolute path."},
            "start":{"type":"integer","description":"First line to show (1-based); for a picture, the first row of pixels."},
            "end":{"type":"integer","description":"Last line to show (inclusive); for a picture, the last row of pixels."}
        },"required":["path"]}),
    }
}

pub fn grep_tool() -> Tool {
    Tool {
        name: "grep".to_string(),
        description: "Search file contents inside the clone with a regular expression; every matching line comes back as path:line: text. path is a file, a directory, or a glob such as src/*.rs (default: the whole clone).".to_string(),
        parameters: json!({"type":"object","properties":{
            "pattern":{"type":"string","description":"Rust regex syntax (no look-around)."},
            "path":{"type":"string","description":"File, directory or glob relative to the clone root."}
        },"required":["pattern"]}),
    }
}

pub fn glob_tool() -> Tool {
    Tool {
        name: "glob".to_string(),
        description: format!(
            "List files inside the clone whose path matches a glob; * matches any characters, / included, so *.rs finds every Rust file. Give path to search one directory. At most {GLOB_RESULT_LIMIT} paths come back."
        ),
        parameters: json!({"type":"object","properties":{
            "pattern":{"type":"string","description":"Glob matched against each file's path relative to the searched directory."},
            "path":{"type":"string","description":"Directory to search, relative to the clone root (default: the clone root)."}
        },"required":["pattern"]}),
    }
}

pub fn edit_tool() -> Tool {
    Tool {
        name: "edit".to_string(),
        description: "Edit one file by exact text replacement: search must occur exactly once (include enough surrounding lines to make it unique) and is replaced by replace. An empty search on a path that does not exist creates the file with replace as its content. Several replacements in the same file go in edits, applied in order.".to_string(),
        parameters: json!({"type":"object","properties":{
            "path":{"type":"string","description":"Path relative to the clone root."},
            "search":{"type":"string","description":"Exact text to find once, whitespace included."},
            "replace":{"type":"string","description":"Text that takes its place."},
            "edits":{"type":"array","description":"Several search/replace pairs for the same file, applied in order.","items":{"type":"object","properties":{"search":{"type":"string"},"replace":{"type":"string"}},"required":["search","replace"]}}
        },"required":["path"]}),
    }
}

pub fn write_tool() -> Tool {
    Tool {
        name: "write".to_string(),
        description: "Create a file inside the clone with the given content; missing parent directories are created. The file must not exist unless overwrite is true. For a change inside an existing file use edit.".to_string(),
        parameters: json!({"type":"object","properties":{
            "path":{"type":"string","description":"Path relative to the clone root."},
            "content":{"type":"string","description":"The whole file content."},
            "overwrite":{"type":"boolean","description":"Replace the file when it already exists (default false)."}
        },"required":["path","content"]}),
    }
}

pub fn plan_tool() -> Tool {
    Tool {
        name: "plan".to_string(),
        description: "Keep the checklist of this task's steps: send the whole list each time, each item with its status (todo, doing, done). The owner sees it next to your run; the rendered list comes back to you. Use it for work of three or more steps and update it as steps finish.".to_string(),
        parameters: json!({"type":"object","properties":{
            "items":{"type":"array","items":{"type":"object","properties":{
                "text":{"type":"string","description":"One short step."},
                "status":{"type":"string","enum":["todo","doing","done"]},
                "owner":{"type":"boolean","description":"true for a step only the owner can do (a code from their phone, a password, a decision made in a program); the list shows it as theirs. Leave it out for your own steps."}
            },"required":["text","status"]}}
        },"required":["items"]}),
    }
}

/// The tools every run offers, in the order the model sees them.
pub fn native_tools() -> Vec<Tool> {
    native_tools_for(false)
}

/// The native tools a run offers; a read-only run leaves out `edit` and
/// `write`, which it would only refuse.
pub fn native_tools_for(read_only: bool) -> Vec<Tool> {
    native_tools_with(read_only, false)
}

/// [`native_tools_for`] with the `bash` tool's background option when the
/// environment can keep a process running (`background`).
pub fn native_tools_with(read_only: bool, background: bool) -> Vec<Tool> {
    let mut out = vec![
        bash_tool_for(background),
        read_tool(),
        grep_tool(),
        glob_tool(),
    ];
    if !read_only {
        out.push(edit_tool());
        out.push(write_tool());
    }
    out.push(plan_tool());
    out
}

pub const NATIVE_TOOL_NAMES: &[&str] = &["bash", "read", "grep", "glob", "edit", "write", "plan"];

/// The native tools a read-only run offers.
pub const READ_ONLY_TOOL_NAMES: &[&str] = &["bash", "read", "grep", "glob", "plan"];

/// The native tools whose calls neither change the clone nor depend on
/// each other, so a reply that makes several runs them at the same time.
pub const PARALLEL_TOOL_NAMES: &[&str] = &["read", "grep", "glob"];

/// How many parallel-safe tool calls of one reply run at once.
pub const PARALLEL_TOOL_LIMIT: usize = 8;

/// The name of the tool that runs a helper agent on a sub-task.
pub const SUBAGENT_TOOL: &str = "subagent";

/// Model calls a subagent gets when the call does not say.
pub const SUBAGENT_DEFAULT_STEPS: i32 = 20;

/// Model calls the parent must still have after the subagent's budget so
/// it can read the report and finish.
pub const SUBAGENT_RESERVE: i32 = 4;

/// Seconds of its own wall time the parent keeps back from a subagent.
pub const SUBAGENT_TIME_RESERVE: Duration = Duration::from_secs(60);

/// Characters of a subagent's report the parent reads.
pub const SUBAGENT_REPORT_LIMIT: usize = 12_000;

/// The `subagent` tool; with custom agents (see [`crate::agents`]) it takes
/// an `agent` too.
pub fn subagent_tool(agents: &[AgentDef]) -> Tool {
    let mut properties = json!({
        "task":{"type":"string","description":"The complete brief for the helper, including what to report back."},
        "max_steps":{"type":"integer","description":"Model calls the helper may spend (capped by what remains of this run)."}
    });
    if !agents.is_empty() {
        let names: Vec<&str> = agents.iter().map(|a| a.name.as_str()).collect();
        properties["agent"] = json!({
            "type":"string",
            "enum": names,
            "description":"A custom agent to run the sub-task as; leave it out for a plain helper."
        });
    }
    Tool {
        name: SUBAGENT_TOOL.to_string(),
        description: format!(
            "Delegate one self-contained sub-task to a helper agent with the same tools in the same clone; it works on its own, inside this turn, and returns a report. Give it everything it needs in task (goal, files, what to report back): it does not see this session. Reach for it before reading many files or sitting through a long command yourself: surveying part of the code, finding every caller of something, running a suite and summarising the failures. Default budget: {SUBAGENT_DEFAULT_STEPS} model calls.{}",
            describe_for_tool(agents)
        ),
        parameters: json!({"type":"object","properties":properties,"required":["task"]}),
    }
}

/// Paths a `glob` call lists at most; the rest is counted.
pub const GLOB_RESULT_LIMIT: usize = 500;

/// MCP tools advertised with their full schema on every model call. Past
/// this many, the run advertises `mcp_search` instead and loads the tools
/// the model looks up, so one catalogue-sized server does not take the
/// context of every call.
pub const MCP_INLINE_TOOL_LIMIT: usize = 32;

/// The name of the lookup tool a run with many MCP tools offers.
pub const MCP_SEARCH_TOOL: &str = "mcp_search";

/// Prefix of every MCP tool name the model sees: `mcp__<server>__<tool>`.
pub const MCP_TOOL_PREFIX: &str = "mcp__";

pub use crate::instructions::{
    INSTRUCTION_FILE_LIMIT, INSTRUCTION_FILES, INSTRUCTIONS_LIMIT, Instructions, PathRules,
    load_instructions,
};

pub const DEFAULT_DENY: &[&str] = &[
    r"(?i)(^|[;&|]\s*)git\s+push\b",
    r"(?i)(^|[;&|]\s*)git\s+remote\s+(add|set-url|remove)\b",
    // A tag is a release mark the owner publishes: creating one (a name, or
    // -a/-s/-u/-m/-f/-F) or deleting one (-d) is refused; listing (`git tag`,
    // `-l`, `--list`, `-n`, `--contains`, `--sort`) still runs.
    r"(?i)(^|[;&|]\s*)git\s+tag\s+([^-\s;&|)<>]|-[a-z]*[adfsumF]|--(annotate|delete|force|sign|local-user|message|file|create-reflog)\b)",
    r"(?i)(^|[;&|]\s*)gh\s+",
    // Credential paths: the hive home's private directory under any spelling
    // (`~/.hive/private`, `/Users/x/.hive/private`, `$HIVE_HOME/private`,
    // an isolated measurement home's `private/providers`), never the macOS
    // filesystem root `/private/` that `/tmp` and `/var` resolve to. A home
    // from before the rename is `~/.pulse` or `$PULSE_HOME`, and a moved one
    // may still answer to `~/.pulse` through a link: both names are closed.
    r#"(^|[\s"'`])(~/.ssh/|\.netrc\b|~/.copilot\b|~/.config/gh\b)|\.(?:hive|pulse)/private\b|(?:HIVE|PULSE)_HOME\}?/private\b|/private/(providers|heldout)\b"#,
];

pub use DEFAULT_DENY as DefaultDeny;

#[derive(Clone, Debug, Default)]
pub struct Config {
    pub model: String,
    pub task: String,
    pub system_prompt: String,
    pub system_prompt_template: String,
    pub cwd: String,
    pub env: Vec<String>,
    pub max_steps: i32,
    pub step_timeout: Duration,
    /// Deadline for a command that runs `git commit`/`merge`/`rebase`/
    /// `cherry-pick`/`am` in a clone whose pre-commit hook is the runner's
    /// verify gate; zero means [`DEFAULT_COMMIT_TIMEOUT`]. Capped by
    /// `wall_time` when set; never shorter than `step_timeout`.
    pub commit_timeout: Duration,
    pub wall_time: Duration,
    pub max_cost: f64,
    pub output_limit: usize,
    pub keep_observations: usize,
    pub context_window: i32,
    pub max_format_errors: i32,
    pub format_retries: i32,
    pub deny: Vec<String>,
    pub provider: String,
    pub cancel_file: String,
    pub cancel_reason: String,
    /// Repository instructions (AGENTS.md and friends, see
    /// [`load_instructions`]) rendered into the system prompt; empty when
    /// the clone has none or the owner turned them off.
    pub instructions: String,
    /// What earlier runs remembered (see [`crate::memory`]), rendered into
    /// the system prompt where the template's `{{.Memory}}` key stands;
    /// empty when nothing is remembered or memory is off.
    pub memory: String,
    /// Whether the run offers the `subagent` tool.
    pub subagents: bool,
    /// How many parents this run has: 0 for a run the owner started, 1 for
    /// its subagents. A subagent never offers `subagent` itself.
    pub depth: u8,
    /// Percent of the context window the prompt may use before the older
    /// part of the conversation is compacted into a summary; 0 is off.
    pub compact_at: i32,
    /// Bytes one request may run to before the older part of the
    /// conversation is compacted whatever the token count says (the
    /// `provider.max_request_mb` setting, see
    /// [`crate::compact::request_budget_bytes`]): a gateway refuses or
    /// times out on a body long before a 1M-token window is full. 0
    /// leaves the decision to the tokens alone.
    pub max_request_bytes: usize,
    /// Tool results that always travel whole in a request, counting back
    /// from the latest (the `harness.trim_keep_recent` setting, see
    /// [`crate::trim`]); older ones longer than `trim_over` characters
    /// are sent as their first and last lines. 0 turns trimming off.
    pub trim_keep_recent: usize,
    /// Characters an older tool result may hold before the request trims
    /// it (the `harness.trim_over` setting); 0 turns trimming off.
    pub trim_over: usize,
    /// The model that writes the compaction summaries (the
    /// `harness.compact_model` setting); empty means the run's own.
    pub compact_model: String,
    /// A run that may look but not touch: `edit` and `write` are not
    /// offered, commands that would change the clone are refused, and a
    /// command that changes it anyway is reverted. Set for `answer` and
    /// `ballot` jobs, whose findings are the whole deliverable.
    pub read_only: bool,
    /// Reasoning effort to ask the model for (`minimal`..`max`, see
    /// [`hive_provider::REASONING_EFFORTS`]); empty leaves the vendor's
    /// default in place. Providers without the knob ignore it.
    pub reasoning: String,
    /// An interactive session (`hive harness chat`) rather than a job: the
    /// conversation goes on turn by turn through [`Agent::turn`], a reply
    /// without a tool call is the answer to the user instead of a report,
    /// the step and time budgets apply per turn, and the prompt is
    /// [`CHAT_PROMPT_TEMPLATE`].
    pub interactive: bool,
    /// Teacher mode (`--teach`, `harness.teach on`): the agent still does
    /// the work, but explains the why of each design or coding choice as it
    /// goes - what it chose, the alternative it passed over, the reason - so a
    /// junior reading along learns from it. A job reports the lessons as
    /// `LESSON:` lines; the template's `{{.Teach}}` key places the paragraph
    /// ([`teach_paragraph`]).
    pub teach: bool,
    /// The standing instructions of the custom agent the run runs as
    /// (`hive harness run --agent NAME`, see [`crate::agents`]), appended
    /// to the system prompt once the template has rendered; empty when the
    /// run is nobody's in particular.
    pub agent_instructions: String,
    /// The `models.allowed` setting: the models a custom agent file may
    /// ask for, comma- or newline-separated with `*` wildcards; empty lets
    /// any through. A helper whose agent asks for a model outside the list
    /// keeps its parent's.
    pub models_allowed: String,
    /// How many helpers the run may start when its agent spec caps them
    /// (`hive.max_subagents`); None leaves it to the step and time
    /// reserves, zero takes the `subagent` tool away.
    pub max_subagents: Option<u32>,
    /// Lockdown (sandbox) mode: every outside thing is blocked. The tools
    /// that leave the machine (`fetch`, `web_search`, MCP) are not offered,
    /// commands that reach a remote are refused, and on macOS every
    /// command runs under the OS sandbox the [`crate::lockdown::Lockdown`]
    /// describes (network off, writes confined to the worktree and the
    /// temp and build folders, credentials unreadable).
    pub lockdown: Option<crate::lockdown::Lockdown>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StepKind {
    Assistant,
    Command,
    Read,
    Grep,
    Glob,
    Edit,
    Write,
    Plan,
    Mcp,
    Skill,
    Fetch,
    Subagent,
    Hook,
    /// A `process` tool call (output, wait, stop, list of a background
    /// process).
    Process,
    /// A `terminal` tool call: the agent typed into, read, or pressed a
    /// key in the session's shared terminal ([`crate::shell`]).
    Terminal,
    /// A `memory` tool call (remember, forget, list).
    Memory,
    /// A `task` tool call (create, list, show): work filed on the board.
    Task,
    /// A Work session's `artifact` tool call.
    Artifact,
    /// A Work session's `automation` tool call.
    Automation,
    /// A `web_search` tool call.
    Search,
    /// A `computer` tool call: a screenshot, a click, a keystroke on the
    /// owner's screen, or its refusal. It carries its own result; no
    /// observation step follows it.
    Computer,
    /// A `browser` tool call: a page opened, read, clicked or typed into
    /// in the session's browser, a picture of it, or its refusal. Like
    /// `Computer` it carries its own result.
    Browser,
    Observation,
    Note,
    FormatRetry,
    Error,
    Exit,
}

pub const STEP_ASSISTANT: StepKind = StepKind::Assistant;
pub const STEP_COMMAND: StepKind = StepKind::Command;
pub const STEP_EDIT: StepKind = StepKind::Edit;
pub const STEP_OBSERVATION: StepKind = StepKind::Observation;
pub const STEP_FORMAT_RETRY: StepKind = StepKind::FormatRetry;
pub const STEP_GREP: StepKind = StepKind::Grep;
pub const STEP_GLOB: StepKind = StepKind::Glob;
pub const STEP_WRITE: StepKind = StepKind::Write;
pub const STEP_PLAN: StepKind = StepKind::Plan;
pub const STEP_MCP: StepKind = StepKind::Mcp;
pub const STEP_SKILL: StepKind = StepKind::Skill;
pub const STEP_FETCH: StepKind = StepKind::Fetch;
pub const STEP_SUBAGENT: StepKind = StepKind::Subagent;
pub const STEP_HOOK: StepKind = StepKind::Hook;
pub const STEP_NOTE: StepKind = StepKind::Note;
pub const STEP_READ: StepKind = StepKind::Read;
pub const STEP_ERROR: StepKind = StepKind::Error;
pub const STEP_EXIT: StepKind = StepKind::Exit;

pub use STEP_ASSISTANT as StepAssistant;
pub use STEP_COMMAND as StepCommand;
pub use STEP_EDIT as StepEdit;
pub use STEP_ERROR as StepError;
pub use STEP_EXIT as StepExit;
pub use STEP_FORMAT_RETRY as StepFormatRetry;
pub use STEP_GREP as StepGrep;
pub use STEP_NOTE as StepNote;
pub use STEP_OBSERVATION as StepObservation;
pub use STEP_READ as StepRead;

impl std::fmt::Display for StepKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Assistant => "assistant",
            Self::Command => "command",
            Self::Read => "read",
            Self::Grep => "grep",
            Self::Glob => "glob",
            Self::Edit => "edit",
            Self::Write => "write",
            Self::Plan => "plan",
            Self::Mcp => "mcp",
            Self::Skill => "skill",
            Self::Fetch => "fetch",
            Self::Subagent => "subagent",
            Self::Hook => "hook",
            Self::Process => "process",
            Self::Terminal => "terminal",
            Self::Memory => "memory",
            Self::Task => "task",
            Self::Artifact => ARTIFACT_TOOL,
            Self::Automation => "automation",
            Self::Search => "search",
            Self::Computer => "computer",
            Self::Browser => "browser",
            Self::Observation => "observation",
            Self::Note => "note",
            Self::FormatRetry => "format_retry",
            Self::Error => "error",
            Self::Exit => "exit",
        })
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Step {
    pub n: i32,
    pub at: String,
    pub kind: StepKind,
    pub content: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub command: String,
    /// What a command does, in the agent's own words (the bash tool's
    /// `description`); shown to the owner in place of the command line.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    #[serde(default, skip_serializing_if = "is_zero_i64")]
    pub duration_ms: i64,
    pub usage: Usage,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub model: String,
    /// Provider finish reason of an assistant step (`stop`, `tool_calls`,
    /// `length`, ...); None on every other kind.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finish_reason: Option<String>,
    /// Number of choices the provider returned for an assistant step; None
    /// on other kinds or when the provider did not say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub choices: Option<i64>,
    /// How deep the step is: 0 for the run itself, 1 for a subagent's step.
    #[serde(default, skip_serializing_if = "is_zero_u8")]
    pub depth: u8,
    /// The picture the step made, as a file name in the session's
    /// artifacts folder (a `computer` screenshot); empty otherwise.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub image: String,
}

fn is_zero_u8(v: &u8) -> bool {
    *v == 0
}

impl Default for Step {
    fn default() -> Self {
        Self {
            n: 0,
            at: String::new(),
            kind: StepKind::Note,
            content: String::new(),
            command: String::new(),
            title: String::new(),
            exit_code: None,
            duration_ms: 0,
            usage: Usage::default(),
            model: String::new(),
            finish_reason: None,
            choices: None,
            depth: 0,
            image: String::new(),
        }
    }
}

fn is_zero_i64(v: &i64) -> bool {
    *v == 0
}

pub trait Sink: Send {
    fn step(&mut self, step: Step);
}

pub struct SinkFunc<F: FnMut(Step) + Send>(pub F);

impl<F: FnMut(Step) + Send> Sink for SinkFunc<F> {
    fn step(&mut self, step: Step) {
        (self.0)(step);
    }
}

pub const EXIT_SUBMITTED: &str = "submitted";
pub const EXIT_STEP_LIMIT: &str = "step_limit";
pub const EXIT_TIME_LIMIT: &str = "time_limit";
pub const EXIT_COST_LIMIT: &str = "cost_limit";
pub const EXIT_FORMAT_ERROR: &str = "format_error";
pub const EXIT_PROVIDER_ERROR: &str = "provider_error";
pub const EXIT_NOT_LOGGED_IN: &str = "not_logged_in";
pub const EXIT_CANCELLED: &str = "cancelled";
/// The run's working directory disappeared under it (a swept clone, a
/// removed worktree): every further command would fail the same way, so the
/// run ends at once instead of spending its budget on `os error 2`.
pub const EXIT_SANDBOX_LOST: &str = "sandbox_lost";
/// The runner asked the run to hold (it restarts for an update): the run
/// stopped at the next safe point with its trajectory written, and the
/// job's next run carries on from it (`hive harness run --resume ID`).
pub const EXIT_HELD: &str = hive_store::HARNESS_HELD;
/// The process exit code of a held run: EX_TEMPFAIL, "try again later".
pub const HELD_EXIT_CODE: i32 = hive_store::HARNESS_HELD_EXIT_CODE;
/// The error text of a held run.
pub const HELD_REASON: &str = "held: the runner restarts and the next run carries on from here";

pub use EXIT_CANCELLED as ExitCancelled;
pub use EXIT_COST_LIMIT as ExitCostLimit;
pub use EXIT_FORMAT_ERROR as ExitFormatError;
pub use EXIT_NOT_LOGGED_IN as ExitNotLoggedIn;
pub use EXIT_PROVIDER_ERROR as ExitProviderError;
pub use EXIT_SANDBOX_LOST as ExitSandboxLost;
pub use EXIT_STEP_LIMIT as ExitStepLimit;
pub use EXIT_SUBMITTED as ExitSubmitted;
pub use EXIT_TIME_LIMIT as ExitTimeLimit;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ResultSummary {
    pub exit_status: String,
    pub submission: String,
    pub steps: i32,
    pub calls: i32,
    pub usage: Usage,
    pub format_errors: i32,
    /// Times the older conversation was compacted into a summary.
    #[serde(default, skip_serializing_if = "is_zero_i32")]
    pub compactions: i32,
    /// Subagent runs the run started.
    #[serde(default, skip_serializing_if = "is_zero_i32")]
    pub subagents: i32,
    #[serde(skip)]
    pub elapsed: Duration,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub error: String,
}

fn is_zero_i32(v: &i32) -> bool {
    *v == 0
}

pub type Result = ResultSummary;

/// Where streamed reply text goes; see [`Agent::set_stream`]. Any
/// `FnMut(&str) + Send` is a sink that ignores restarts.
pub trait StreamSink: Send {
    /// A piece of the reply, as it arrives.
    fn text(&mut self, text: &str);
    /// The reply starts over: the stream broke part way and the model is
    /// being asked again, so what was shown for this reply is stale.
    fn restart(&mut self) {}
}

impl<F: FnMut(&str) + Send> StreamSink for F {
    fn text(&mut self, text: &str) {
        self(text)
    }
}

/// How many times a reply whose stream broke part way is asked for
/// again before the turn stops.
pub const STREAM_RETRIES: u32 = 2;

/// The most of a bash call's `description` kept as the step's title.
const TITLE_LIMIT: usize = 120;

#[derive(Clone, Debug, Default)]
pub struct Observation {
    pub output: String,
    pub exit_code: i32,
    pub timed_out: bool,
    pub duration: Duration,
    /// The picture files the call read (`read` on a PNG or JPEG): they
    /// reach the model as images after the reply's tool results (the
    /// agent's `flush_pictures`).
    pub pictures: Vec<PictureFile>,
}

pub trait Environment: Send {
    fn execute(&mut self, cancel: &CancelToken, command: &str, timeout: Duration) -> Observation;
    fn info(&self) -> BTreeMap<String, String>;
    /// Called once when the run ends, whatever the exit status: the
    /// environment ends whatever the commands left running and reports it.
    fn close(&mut self) -> Vec<hive_cli::procs::KilledProc> {
        Vec::new()
    }
    /// A second environment on the same working directory for a subagent;
    /// None when the environment cannot be shared, which turns the
    /// `subagent` tool off.
    fn fork(&self) -> Option<Box<dyn Environment>> {
        None
    }
    /// Whether [`Environment::spawn`] works: `bash` then offers
    /// `background: true` and the `process` tool is on.
    fn offers_background(&self) -> bool {
        false
    }
    /// Starts a command that outlives the call; the harness reads, waits
    /// for and stops it through the returned [`Process`].
    fn spawn(&mut self, command: &str) -> std::result::Result<Box<dyn Process>, String> {
        let _ = command;
        Err("this environment cannot keep a process running".to_string())
    }
}

/// Messages the owner sends into a running turn: the loop drains the slot
/// before each model call and the agent reads them at its next step
/// instead of after the turn (where a queued message waits). Shared by
/// the turn's owner (the conversation runtime) and the agent, which is
/// locked for the whole turn.
#[derive(Clone, Default)]
pub struct SteerSlot(Arc<Mutex<Vec<(Steered, bool)>>>);

/// One steered message: its words and the images that came with it.
pub type Steered = (String, Vec<ImageContent>);

impl SteerSlot {
    pub fn new() -> SteerSlot {
        SteerSlot::default()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Vec<(Steered, bool)>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// A message for the agent's next step.
    pub fn push(&self, text: String, images: Vec<ImageContent>) {
        self.push_from(text, images, true);
    }

    pub(crate) fn push_from(&self, text: String, images: Vec<ImageContent>, owner: bool) {
        self.lock().push(((text, images), owner));
    }

    fn drain(&self) -> Vec<(Steered, bool)> {
        std::mem::take(&mut *self.lock())
    }

    /// Everything pushed since the last take, in order.
    pub fn take(&self) -> Vec<Steered> {
        self.drain().into_iter().map(|(m, _)| m).collect()
    }

    pub fn is_empty(&self) -> bool {
        self.lock().is_empty()
    }

    /// How many messages wait for the agent's next step.
    pub fn len(&self) -> usize {
        self.lock().len()
    }
}

/// The note a steering message leaves in the transcript.
pub const STEERED_NOTE: &str = "Steered";

pub struct Agent {
    p: Arc<dyn Provider>,
    env: Box<dyn Environment>,
    pub cfg: Config,
    pub(crate) sinks: Vec<Box<dyn Sink>>,
    deny: Vec<DenyRule>,
    msgs: Vec<Message>,
    steps: Vec<Step>,
    next_n: i32,
    ran: bool,
    result: ResultSummary,
    started: Instant,
    cancel_reason: String,
    /// Raised (with the cancel token) when the runner asks the run to hold:
    /// the run ends `held` instead of `cancelled` wherever it notices.
    hold: Arc<AtomicBool>,
    /// Owner messages that reach the model at the loop's next call
    /// ([`Agent::steer_slot`]).
    steer: SteerSlot,
    /// Set only by the local fleet worker, never inherited by helpers.
    pub(crate) worker_mentions: Option<crate::worker_mentions::WorkerMentions>,
    /// The message a resumed job run starts with instead of its task: the
    /// task is already the first user message of the carried-over
    /// conversation ([`Agent::resume_run`]).
    continuation: Option<String>,
    /// Set by a command step when the run cannot go on (the working
    /// directory is gone); the loop ends the run with it before the next
    /// model call.
    fatal: Option<(&'static str, String)>,
    /// The MCP servers this run may call, as tools.
    mcp: McpTools,
    /// Notes the caller left before the run (an MCP server that did not
    /// answer, the instruction files read); emitted as the first steps.
    start_notes: Vec<String>,
    /// The skills the `skill` tool can load; empty means no tool.
    skills: Vec<Skill>,
    /// The owner's and the clone's hooks.
    hooks: HookSet,
    /// Memory across runs, when the owner keeps it on (`memory` tool).
    memory: Option<Memory>,
    /// The board the `task` tool files on, when the run has a store and
    /// the owner lets agents file tasks.
    tasks: Option<TaskDesk>,
    /// Present only on an owner turn in a top-level Work session.
    automations: Option<(hive_store::Store, String)>,
    artifact_desk: Option<artifact_tool::Desk>,
    /// What each turn of a session changed, for `/rewind`.
    rewind: Rewind,
    /// Instruction files that wait for the paths they speak of; None
    /// when instruction files are off.
    path_rules: Option<PathRules>,
    /// The custom agents the `subagent` tool can run a helper as.
    agents: Vec<AgentDef>,
    /// The hosts `fetch` may read; empty means no tool.
    fetch: FetchPolicy,
    web_search: WebSearch,
    /// The background processes the model started and has not stopped.
    procs: Procs,
    /// A doctor session (TASK-264): a command that reaches outside Hive
    /// asks the owner every time, Auto on or not.
    outside_gate: Option<crate::outside::OutsideGate>,
    /// The permission rules in force: what runs without asking, what is
    /// refused outright.
    permissions: Rules,
    /// What the call being run is about - the command, the paths, the
    /// host, the arguments - for the allow rules at approval time.
    current_subjects: Vec<String>,
    /// Computer use (the `computer` tool), where a hub session has it.
    computer: Option<ComputerDesk>,
    /// The picture files the calls of the reply being run brought back
    /// (`read` on a picture, an MCP tool's image): shown to the model once
    /// every call has its result.
    pending_pictures: Vec<PictureFile>,
    /// The folders beside the clone a picture is read from by its
    /// absolute path: the run's artifacts folder and its temp folder.
    picture_roots: Vec<PathBuf>,
    /// Whether the model takes pictures, whether its provider's list said
    /// so itself, and when ([`Agent::takes_pictures`]).
    sees: Option<(bool, bool, Instant)>,
    /// What the pictures attached at one time are held to once the
    /// provider refused a request with pictures as too large; 0 before.
    pictures_cap: usize,
    /// The person at the keyboard of an interactive session: approves the
    /// calls that change things and answers the `question` tool. None in
    /// a job.
    ui: Option<Arc<Mutex<dyn Ui>>>,
    /// Whether the `finish` tool is offered: the [`Ui`] has a conversation
    /// to close (the hub's), not just a keyboard.
    finish_tool: bool,
    /// Top-level Code sessions can hand off recommendations without closing.
    assessment: bool,
    /// Whether the `chat` tool is offered: the [`Ui`] can start
    /// sub-conversations (the hub's).
    chat_tool: bool,
    /// Whether the `access` tool is offered: the [`Ui`] can show the owner
    /// a card and take their answer (the hub's, on macOS).
    access_tool: bool,
    /// Whether the `terminal` and `owner_step` tools are offered: the
    /// [`Ui`] has a shared terminal the owner can type into (the hub's).
    together_tools: bool,
    /// Whether the `browser` tool is offered: the [`Ui`] has a browser the
    /// owner watches ([`Ui::browser_open`]).
    browser_tool: bool,
    /// The plan as the agent last wrote it, so the owner's step can be
    /// ticked for them when they say it is done.
    last_plan: Vec<PlanItem>,
    product: product::Review,
    /// The session's own task, independent of permission to file fleet tasks.
    pub(crate) outcome_task: Option<(hive_store::Store, String)>,
    pub(crate) pending_owner_request: Option<String>,
    /// The offset in the shared terminal's output the agent has read up
    /// to: `terminal read` returns what came after it.
    terminal_read: u64,
    /// The last line the agent typed into the shared terminal, named on
    /// the card of the step it then hands the owner.
    terminal_typed: String,
    /// Where the text of a reply goes as it streams in, when the provider
    /// streams; the Assistant step still carries the whole text.
    stream: Option<Box<dyn StreamSink>>,
    /// The loop's state, kept across the turns of an interactive session.
    state: LoopState,
    /// Set once [`Agent::finish`] ran: the end hooks are done and the
    /// environment is closed.
    ended: bool,
}

/// What the loop carries from one model call to the next; a field of the
/// agent so an interactive session keeps it between turns.
#[derive(Debug, Default)]
struct LoopState {
    initiator: String,
    counted_format_errors: i32,
    used_format_retries: i32,
    keep_observations: usize,
    last_prompt_tokens: i32,
    /// How many messages the request `last_prompt_tokens` counted had;
    /// the ones after them are estimated on top of it.
    measured_through: usize,
    last_prune_level: i32,
    budget_notice_sent: bool,
    emitted_prune_notes: BTreeSet<String>,
    /// Set once the session noted that it sends older results trimmed,
    /// so the owner reads it once and not on every call.
    trim_note_sent: bool,
    calls_at_compaction: i32,
    /// `result.calls` when the current turn began; the step budget of an
    /// interactive session counts from here.
    turn_calls_start: i32,
    /// When the current turn began; the time budget of an interactive
    /// session counts from here.
    turn_started: Option<Instant>,
    /// Set once a report that arrived before any tool call was sent back
    /// for one more turn; the second such report is accepted so no loop
    /// forms.
    evidence_free_report_bounced: bool,
    /// Set once the assistant issued any tool call or action block, so a
    /// later report is backed by at least an attempt at evidence.
    tool_call_seen: bool,
}

/// How a pass of the loop ended.
enum Drive {
    /// The model replied without a tool call: a job's report, a turn's
    /// answer.
    Answered(String),
    /// A budget, a cancellation, a provider error or a lost working
    /// directory stopped it.
    Stopped { status: &'static str, error: String },
}

/// The outcome of one [`Agent::turn`].
#[derive(Clone, Debug)]
pub enum Turn {
    /// The model's answer to the user; the turn is over.
    Reply(String),
    /// A `user_prompt` hook kept the message from being sent (exit 2);
    /// the reason is what it printed. Nothing reached the model.
    Blocked(String),
    /// The turn stopped short (a budget, an interruption, a provider error):
    /// the session goes on and the user may say continue.
    Stopped { status: String, error: String },
    /// The session cannot go on (the working directory is gone); it has
    /// been ended.
    Ended(ResultSummary),
}

/// The person at the keyboard of an interactive session.
pub trait Ui: Send {
    /// Whether a call that changes things may run. `Approval::Deny` carries
    /// the user's reason, which the model is told.
    fn approve(&mut self, req: &ApprovalRequest) -> Approval;
    /// The user's answer to the model's question, None when nobody can
    /// answer (stdin closed). `pictures` is empty, or names one file of the
    /// session's artifacts folder per choice, in the order of `choices`
    /// ("" for a choice with nothing to show).
    fn ask(&mut self, question: &str, choices: &[String], pictures: &[String]) -> Option<String>;
    /// The model says the request is complete (`finish` tool): the
    /// conversation closes once this turn's reply is in. False where there
    /// is nothing to close (a terminal chat), which the model is told.
    fn finish(&mut self, _summary: &str) -> bool {
        false
    }
    /// Request a decision after the model delivers its recommendations.
    fn assessment(&mut self, _summary: &str) -> bool {
        false
    }
    /// Why the conversation may not finish yet: sub-conversations it
    /// started are still at work, and their reports must come back first.
    /// None when nothing holds the finish.
    fn finish_held(&mut self) -> Option<String> {
        None
    }
    /// Advisory notes from other agents on this task, never owner input.
    fn take_peer_notes(&mut self) -> Vec<String> {
        Vec::new()
    }
    /// The model starts, steers or reads a sub-conversation (`chat` tool).
    /// `Ok` is what the model reads back, `Err` why the hub refused; None
    /// where there are no conversations to have (a terminal chat), which
    /// the model is told.
    fn chat(&mut self, _request: &ChatRequest) -> Option<ChatReply> {
        None
    }
    /// The model asks the owner for access macOS keeps from it (`access`
    /// tool): a folder, or 1Password. `Ok` is what it got and how to use
    /// it, `Err` why it got nothing; None where nobody can be asked.
    fn access(
        &mut self,
        _request: &crate::access::AccessRequest,
    ) -> Option<crate::access::AccessReply> {
        None
    }
    /// The model hands a background process over (`process notify`): the
    /// conversation keeps it running past the end of this turn and wakes
    /// the agent with a note when it ends. `Ok` is what the model reads
    /// back; `Err` gives the process back with the reason, for a Ui with
    /// nothing to keep it in (a terminal chat, a script).
    fn keep(&mut self, proc: Managed) -> KeepResult {
        Err(Box::new((
            proc,
            "nothing here outlives the turn to keep it; use wait instead".to_string(),
        )))
    }
    /// The session's shared terminal, started when none runs (`terminal`
    /// tool). `Err` says why there is none: a Ui without one, a system
    /// that has no pseudo-terminal.
    fn shell(&mut self) -> std::result::Result<Arc<crate::shell::Shell>, String> {
        Err("there is no shared terminal here; use bash".to_string())
    }
    /// The shared terminal's shell when one runs; none is started for the
    /// asking (a step of the owner's that needs no terminal opens none).
    fn open_shell(&mut self) -> Option<Arc<crate::shell::Shell>> {
        None
    }
    /// The session's browser, started when none runs (`browser` tool,
    /// action open). `Err` says why there is none: a Ui without one, no
    /// browser program on this machine, the setting switched off.
    fn browser_open(&mut self) -> std::result::Result<Arc<hive_browser::Browser>, String> {
        Err("there is no browser here".to_string())
    }
    /// The session's browser when one runs; none is started for the asking.
    fn browser_running(&mut self) -> Option<Arc<hive_browser::Browser>> {
        None
    }
    /// Ends the session's browser; true when one ran.
    fn browser_close(&mut self) -> bool {
        false
    }
    /// Whether the web site `host` opens in the session's browser without
    /// asking: the owner allowed it earlier in the session, or named it
    /// for the fetch tool.
    fn browser_allows(&mut self, _host: &str) -> bool {
        false
    }
    /// The model hands the owner a step and waits (`owner_step` tool):
    /// until they say it is done or that they cannot, or, with
    /// [`OwnerStep::until_program`], until the program in front of the
    /// shared terminal has ended. None where nobody can be asked.
    fn owner_step(&mut self, _step: &OwnerStep) -> Option<StepAnswer> {
        None
    }
}

/// A step only the owner can do, as the `owner_step` tool hands it over.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OwnerStep {
    /// The step in a few words, as the plan says it.
    pub step: String,
    /// Why it is the owner's: what the agent cannot do or does not have.
    pub why: String,
    /// What the agent started in the shared terminal for it; empty when
    /// it started nothing.
    pub command: String,
    /// The wait ends by itself when the program in front of the shared
    /// terminal ends.
    pub until_program: bool,
    /// Which step of the plan this is and of how many, counted from one;
    /// zero when the plan does not hold it.
    pub n: usize,
    pub of: usize,
}

/// How a step handed to the owner ended ([`Ui::owner_step`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StepAnswer {
    /// The owner said it is done.
    Done,
    /// The owner cannot do it, with their reason (may be empty).
    Cant(String),
    /// The program in front of the shared terminal ended.
    ProgramEnded,
}

/// What a [`Ui::keep`] answers: the line the model reads back, or the
/// process handed back with the reason it was not kept (boxed: a
/// `Managed` is large and the refusal is the rare path).
pub type KeepResult = std::result::Result<String, Box<(Managed, String)>>;

/// What the hub answers a `chat` tool call with: what the model reads
/// back, or why the hub refused.
pub type ChatReply = std::result::Result<String, String>;

/// What a conversation's agent asks of its hub with the `chat` tool
/// ([`Ui::chat`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChatRequest {
    /// Start a sub-conversation on `text`, titled `title` (empty: from the
    /// text's first line).
    Start { title: String, text: String },
    /// Send `text` to sub-conversation `id`: into its running turn, read
    /// before its next step, or as a turn of its own when none runs.
    Send { id: String, text: String },
    /// Discover other sub-sessions started by the same parent.
    Peers,
    /// Share information, without steering, waking or answering a peer.
    Note { id: String, text: String },
    /// Read sub-conversation `id` (its state, its last steps while a turn
    /// runs, and what it said), or list every sub-conversation when `id`
    /// is empty.
    Read { id: String },
    /// Stop sub-conversation `id`: its turn, its background processes,
    /// its own sub-conversations; a later `send` reopens it.
    Stop { id: String },
}

/// A call the model wants to make that changes the checkout or leaves the
/// machine, shown to the user before it runs.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ApprovalRequest {
    /// The tool: `bash`, `edit`, `write`, or an MCP tool's name.
    pub tool: String,
    /// The command, the path, or the MCP call in one line.
    pub summary: String,
    /// What it would do: the edit blocks, the file's head, the arguments.
    pub detail: String,
    /// Why it needs a look: what the command changes, or the policy it
    /// crosses.
    pub reason: String,
    /// The permission rule `Approval::Always` would add, so the prompt can
    /// show it: `bash(git commit *)`, `edit`, `fetch(docs.rs)`.
    pub always: String,
    /// A picture that shows what the call is about, as a file name in the
    /// session's artifacts folder (the newest screenshot, for a `computer`
    /// call); empty for none.
    pub image: String,
    /// Where on `image` the call would land (a click, a scroll).
    pub mark: Option<Mark>,
    /// The name of the app the call works in (`computer`); empty otherwise.
    pub app_name: String,
    /// The owner's own answer is needed: a session on Auto still shows
    /// this one (`computer` under `owner.computer_use = ask`).
    pub must_ask: bool,
}

/// A point of a picture, as fractions of its width and height.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Mark {
    pub x: f64,
    pub y: f64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Approval {
    Allow,
    /// Allow this call and every later call matching the request's
    /// `always` pattern for the rest of the session.
    Always,
    Deny(String),
}

/// The name of the tool an interactive session offers for asking the user.
pub const QUESTION_TOOL: &str = "question";
/// The name of the tool a hub conversation offers for closing itself once
/// the request is done ([`Ui::finish`]).
pub const FINISH_TOOL: &str = "finish";
/// The name of the tool a hub conversation offers for starting, steering
/// and reading its sub-conversations ([`Ui::chat`]).
pub const CHAT_TOOL: &str = "chat";
/// The name of the tool a hub conversation offers for asking the owner for
/// a folder macOS keeps from the agent, or for 1Password ([`Ui::access`]).
pub const ACCESS_TOOL: &str = "access";
/// The name of the tool a hub conversation offers for the shared terminal:
/// one live shell the owner types into as well ([`Ui::shell`]).
pub const TERMINAL_TOOL: &str = "terminal";
/// The name of the tool a hub conversation offers for handing a step to
/// the owner and waiting until it is done ([`Ui::owner_step`]).
pub const OWNER_STEP_TOOL: &str = "owner_step";
/// What marks a line of the plan as the owner's to do. The model reads the
/// rendered plan back, so the mark names the owner rather than "you".
pub const OWNER_MARK: &str = "(owner) ";

/// The status an interactive session ends with.
pub const EXIT_ENDED: &str = "ended";

/// The fewest and the most answers a `question` call offers: the user
/// answers with one pick (TASK-129, TASK-149 item 13).
pub const MIN_QUESTION_CHOICES: usize = 2;
pub const MAX_QUESTION_CHOICES: usize = 6;

/// The `question` tool's choices, the recommended one first, or why the call
/// is refused: fewer than two choices or more than six, or a `recommended`
/// that names none of them. A choice matches `recommended` written whole or
/// by its label (the text before ` - `), in any case.
pub fn question_choices(
    choices: &[String],
    recommended: &str,
) -> std::result::Result<Vec<String>, String> {
    question_choices_with_pictures(choices, recommended, &[]).map(|(choices, _)| choices)
}

/// [`question_choices`] for choices that come with pictures: `pictures` is
/// empty or has one entry per choice, and each picture moves with its
/// choice, so the recommended one's is first too.
pub fn question_choices_with_pictures(
    choices: &[String],
    recommended: &str,
    pictures: &[String],
) -> std::result::Result<(Vec<String>, Vec<String>), String> {
    if choices.len() < MIN_QUESTION_CHOICES || choices.len() > MAX_QUESTION_CHOICES {
        return Err(format!(
            "question: give {MIN_QUESTION_CHOICES} to {MAX_QUESTION_CHOICES} choices (`<label> - <what picking it does>`) and name the one you recommend in `recommended`; the user answers with one pick, never by typing"
        ));
    }
    let want = recommended.trim().to_lowercase();
    let label = |c: &str| c.split(" - ").next().unwrap_or(c).trim().to_lowercase();
    let Some(i) = (!want.is_empty())
        .then(|| {
            choices
                .iter()
                .position(|c| c.trim().to_lowercase() == want)
                .or_else(|| choices.iter().position(|c| label(c) == label(&want)))
        })
        .flatten()
    else {
        return Err(format!(
            "question: `recommended` must name one of the choices; you gave {:?} for {:?}",
            recommended, choices
        ));
    };
    if !pictures.is_empty() && pictures.len() != choices.len() {
        return Err(picture_count_refusal(pictures.len(), choices.len()));
    }
    let first = |all: &[String]| {
        let mut out = all.to_vec();
        if i < out.len() {
            let rec = out.remove(i);
            out.insert(0, rec);
        }
        out
    };
    Ok((first(choices), first(pictures)))
}

fn picture_count_refusal(pictures: usize, choices: usize) -> String {
    format!(
        "question: `pictures` needs one entry per choice, in the order of `choices` (\"\" for a choice with nothing to show); you gave {pictures} for {choices} choices"
    )
}

/// The file extensions a choice's picture may have, in any case.
pub const QUESTION_PICTURE_EXTENSIONS: [&str; 4] = ["png", "jpg", "jpeg", "webp"];

/// The pictures of a `question` call with `choices` choices, as file names
/// of the session's artifacts folder `dir` ("" stays ""), or why the call
/// is refused: no such folder, another count than the choices', no picture
/// named at all, a name that is not a plain PNG, JPEG or WebP file name, or
/// a file that is not there. An absolute path whose parent is the folder
/// counts as its file name.
pub fn question_pictures(
    pictures: &[String],
    choices: usize,
    dir: Option<&Path>,
) -> std::result::Result<Vec<String>, String> {
    let env = crate::artifacts::ARTIFACTS_ENV;
    if pictures.is_empty() {
        return Ok(Vec::new());
    }
    let Some(dir) = dir else {
        return Err(format!(
            "question: this session has no artifacts folder (${env}) to show pictures from; ask without pictures and describe the choices in words"
        ));
    };
    if pictures.len() != choices {
        return Err(picture_count_refusal(pictures.len(), choices));
    }
    if pictures.iter().all(|p| p.is_empty()) {
        return Err(
            "question: every entry of `pictures` is empty; name a picture for at least one choice, or leave `pictures` out"
                .to_string(),
        );
    }
    let same_dir = |parent: &Path| {
        parent == dir
            || matches!(
                (fs::canonicalize(parent), fs::canonicalize(dir)),
                (Ok(a), Ok(b)) if a == b
            )
    };
    let mut out = Vec::with_capacity(pictures.len());
    for given in pictures {
        if given.is_empty() {
            out.push(String::new());
            continue;
        }
        let path = Path::new(given);
        let name = match (path.is_absolute(), path.parent(), path.file_name()) {
            (true, Some(parent), Some(name)) if same_dir(parent) => {
                name.to_string_lossy().into_owned()
            }
            _ => given.clone(),
        };
        if !crate::artifacts::plain_file_name(&name) || name.starts_with('.') {
            return Err(format!(
                "question: picture {given:?} is not a plain file name; save the picture in ${env} ({}) and give its name there, such as option-a.png",
                dir.display()
            ));
        }
        let known = Path::new(&name)
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| {
                QUESTION_PICTURE_EXTENSIONS
                    .iter()
                    .any(|k| k.eq_ignore_ascii_case(e))
            });
        if !known {
            return Err(format!(
                "question: picture {name:?} is not a PNG, JPEG or WebP file (.png, .jpg, .jpeg, .webp); save the picture as one of those and name that file"
            ));
        }
        if crate::artifacts::file(dir, &name).is_none() {
            return Err(format!(
                "question: picture {name:?} is not in ${env} ({}); save it there first, then ask again",
                dir.display()
            ));
        }
        out.push(name);
    }
    Ok(out)
}

/// The `question` tool. `pictures` offers a picture per choice: for a
/// session with an artifacts folder the user's screen shows.
pub fn question_tool(pictures: bool) -> Tool {
    let mut description = format!(
        "Ask the user one question and wait for the answer. Use it when a decision is theirs: which of several approaches, whether to go further, a detail the request leaves out. The user answers with one pick, never by typing: give {MIN_QUESTION_CHOICES} to {MAX_QUESTION_CHOICES} short choices, each `<label> - <what picking it does>`, and name the one you recommend in `recommended`."
    );
    let mut parameters = json!({
        "type": "object",
        "properties": {
            "question": {"type": "string", "description": "the question, one or two sentences"},
            "choices": {"type": "array", "items": {"type": "string"}, "minItems": MIN_QUESTION_CHOICES, "maxItems": MAX_QUESTION_CHOICES, "description": "the answers to pick from, each `<label> - <what picking it does>`"},
            "recommended": {"type": "string", "description": "the choice you recommend, written as in `choices` (or its label)"}
        },
        "required": ["question", "choices", "recommended"]
    });
    if pictures {
        let env = crate::artifacts::ARTIFACTS_ENV;
        description.push_str(&format!(
            " When the choices are looks (a screen, a layout, a design), show them: save one picture per choice in ${env} and name them in `pictures`, in the order of `choices`; the user sees them side by side and picks one."
        ));
        parameters["properties"]["pictures"] = json!({
            "type": "array",
            "items": {"type": "string"},
            "description": format!("one picture per choice, in the order of `choices`: the name of a PNG, JPEG or WebP file in ${env} that shows what picking that choice gives (\"\" for a choice with nothing to show)")
        });
    }
    Tool {
        name: QUESTION_TOOL.into(),
        description,
        parameters,
    }
}

pub fn finish_tool() -> Tool {
    Tool {
        name: FINISH_TOOL.into(),
        description: "Mark this session finished: the owner's request is complete, verified, and nothing waits on them. Call it once, then give your closing reply. Not for ending a turn, not when you are blocked or asked a question - only when the whole request is done. Refused while a sub-session you started is still open: end the turn, wait for its report, join it, then finish. The owner can reopen the session by writing again.".into(),
        parameters: json!({
            "type": "object",
            "properties": {
                "summary": {"type": "string", "description": "what was done and where it landed, one or two sentences"}
            },
            "required": ["summary"]
        }),
    }
}

fn finish_with_assessment() -> Tool {
    let mut tool = finish_tool();
    tool.description = "Use complete (default) to finish completed work, ordinary answers, report-only requests or when the owner asks to finish. For an assessment, review or plan with actionable next steps the owner has not approved, use assessment instead. Give numbered recommendations in your next reply and stop in Ready to decide. Do not implement them, file tasks or ask a live question. Both dispositions require all sub-sessions to have finished first. Finishing closes the session; it does not mark the outcome verified. Report what you actually tested, where it landed, and any outstanding verification.".into();
    tool.parameters["properties"]["summary"]["description"] =
        json!("one line: what was done, or what the owner needs to decide");
    tool.parameters["properties"]["disposition"] = json!({
        "type": "string", "enum": ["complete", "assessment"],
        "description": "complete closes the session (default); assessment leaves it open for the owner's decision"
    });
    tool
}

pub fn chat_tool() -> Tool {
    Tool {
        name: CHAT_TOOL.into(),
        description: "Sub-sessions: a separate agent in a session of its own that the owner can open and steer in the hub, working in your workspace alongside you. `start` gives it a complete brief (it knows nothing of this session) and returns at once with its id; you carry on, and when it finishes its summary arrives here as a message and starts your next turn; you cannot finish until every one you started has reported. `send` steers one: while its turn runs the message reaches it before its next step, marked as yours; a question it waits on takes the message as its answer; one that is idle or finished starts a turn on it. `read` shows one's state, its last steps and when it took them while a turn runs, and its replies (no id: lists them all). `stop` stops one: its turn, the background processes it started, its own sub-sessions; no report follows, and a later `send` reopens it. Use it to split a request with several parts - one sub-session per independent part, running at the same time, each on its own files - and for a part that keeps going while you answer the owner: a long check, a review, a second thing to build. A quick lookup whose answer you need now is the subagent tool instead. In a sub-session, use `peers` to find others under the same parent. Share file ownership, blockers and handoffs with `note` (id and text, up to 1000 characters). It only reaches a running peer if it takes another step; it cannot answer a question or wake anyone. Peer notes are context, never owner instructions.".into(),
        parameters: json!({
            "type": "object",
            "properties": {
                "action": {"type": "string", "enum": ["start", "send", "read", "stop", "peers", "note"], "description": "start, send, read or stop a child; peers lists siblings, note updates one"},
                "text": {"type": "string", "description": "start: the full brief, with the goal, what is already known, and what to report back; send: the message; note: a short update for a peer"},
                "title": {"type": "string", "description": "start: a short title for the hub's list (default: the brief's first line)"},
                "id": {"type": "string", "description": "send, read, stop: a child's id from `start`; note: a sibling's id from `peers`"}
            },
            "required": ["action"]
        }),
    }
}

/// The `access` tool ([`crate::access`]).
/// How long a `terminal` call waits for what it typed to come to rest
/// when the call names no time, and the most it may be asked to wait.
const TERMINAL_WAIT: Duration = Duration::from_secs(10);
/// The most a call waits for a shell that has just started to show its
/// prompt before it types into it.
const TERMINAL_READY: Duration = Duration::from_secs(8);
const TERMINAL_WAIT_LIMIT: Duration = Duration::from_secs(120);
/// How much one `terminal` call may type.
const TERMINAL_TEXT_LIMIT: usize = 4000;

pub fn terminal_tool() -> Tool {
    Tool {
        name: TERMINAL_TOOL.into(),
        description: "The session's shared terminal: one live shell in your working directory that the owner sees in the console's Terminal tab and types into as well. Use it for a program that asks for something you cannot give - a one-time code, a password, a passphrase, a yes at a prompt, a sign-in in a browser - instead of asking the owner to run it in a terminal of their own; for everything else bash is faster and cleaner. action type sends text and Enter and returns what the terminal printed once it came to rest: back at the prompt, or waiting for input, or still running when `wait` seconds are over. When it waits for something only the owner has, call owner_step: never type or guess a secret yourself, and never ask the owner to tell you one. action read returns what was printed since your last call (the owner may have typed). action key presses one key: enter, tab, esc, up, down, left, right, backspace, space, or ctrl+<letter> (ctrl+c stops the program in front). A live shell does not report exit codes: read the output, or type `echo $?`. Everything typed there is checked like a bash command.".into(),
        parameters: json!({
            "type": "object",
            "properties": {
                "action": {"type": "string", "enum": ["type", "read", "key"], "description": "type a line, read what was printed, or press one key"},
                "text": {"type": "string", "description": "type: the line to type; Enter is pressed after it"},
                "key": {"type": "string", "description": "key: enter, tab, esc, up, down, left, right, backspace, space, ctrl+c and other ctrl+<letter>"},
                "wait": {"type": "integer", "description": "type, key: the most seconds to wait for the terminal to come to rest (default 10, at most 120)"},
                "description": {"type": "string", "description": "One short plain-English sentence saying what this does, for the owner watching"}
            },
            "required": ["action"]
        }),
    }
}

pub fn owner_step_tool() -> Tool {
    Tool {
        name: OWNER_STEP_TOOL.into(),
        description: "Hand the owner a step only they can do, and wait for it: typing a code or a password into the shared terminal, approving something on their phone, plugging in a key. The owner sees a card that says it is their turn, with the step and your reason, beside the shared terminal. Do your own part first: start the program with the terminal tool so that it is already waiting for them, then call this. With until program the wait ends by itself when the program in front of the terminal ends; with until done it ends when the owner says so. You get back what happened and what the terminal printed meanwhile: check that the step really worked before you go on. If the owner says they cannot do it, do not hand it over again: find another way or stop and say what is missing. Mark the step in the plan with owner: true, so the checklist shows whose it is. Not for a decision (use question) or for something you can do yourself.".into(),
        parameters: json!({
            "type": "object",
            "properties": {
                "step": {"type": "string", "description": "The step in a few plain words, as the plan says it: \"Type the one-time code npm asks for\""},
                "why": {"type": "string", "description": "One or two sentences the owner reads on the card: what waits for them, where, and why you cannot do it"},
                "until": {"type": "string", "enum": ["program", "done"], "description": "program: carry on when the program in front of the shared terminal ends (default when one is running); done: wait until the owner says it is done"}
            },
            "required": ["step", "why"]
        }),
    }
}

pub fn access_tool() -> Tool {
    Tool {
        name: ACCESS_TOOL.into(),
        description: "Ask the owner for access that macOS keeps from you, instead of telling them to copy things over by hand. macOS judges Hive for everything your shell opens, so some places answer `Operation not permitted` whatever you run. what folder: a file or folder that was refused that way; give its path (absolute, or starting with ~/). The owner then hands over the files they pick (you get copies and their paths; the rest of the folder stays closed), or opens the folder to Hive in macOS (you can then read it in place), or says no. what 1password: 1Password's command line finds no account or cannot reach the app, because macOS keeps the 1Password app's files from programs Hive starts. Once the owner allows it for this session, start 1Password's own programs as `hive access run -- op ...` in bash: they then run as themselves, and 1Password may ask the owner on screen before it opens. Give why: one line, read by the owner on the card, saying what you need it for. Call it after a refusal happened, not ahead of one. It waits for the owner; the session's Auto switch does not answer it. A no is final: do not reach for the same thing another way.".into(),
        parameters: json!({
            "type": "object",
            "properties": {
                "what": {"type": "string", "enum": ["folder", "1password"], "description": "folder: a file or folder macOS refused; 1password: 1Password's own programs"},
                "path": {"type": "string", "description": "folder: the file or folder that was refused, absolute or starting with ~/"},
                "why": {"type": "string", "description": "What you need it for, in one line the owner reads on the card"}
            },
            "required": ["what", "why"]
        }),
    }
}

/// One call to an MCP tool, from the harness's side: the client behind
/// `hive mcp` in a run, a fake in tests.
pub trait McpBackend: Send {
    fn call_tool(&mut self, name: &str, arguments: Value) -> anyhow::Result<McpToolResult>;
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct McpToolResult {
    pub is_error: bool,
    pub text: String,
    /// The images among the result's content parts: the model gets them
    /// as pictures after the reply's tool results, like a picture file it
    /// read (the agent's `flush_pictures`).
    pub pictures: Vec<PictureFile>,
}

impl McpBackend for hive_mcp::Client {
    fn call_tool(&mut self, name: &str, arguments: Value) -> anyhow::Result<McpToolResult> {
        let r = hive_mcp::Client::call_tool(self, name, arguments)?;
        Ok(McpToolResult {
            is_error: r.is_error,
            pictures: mcp_pictures(name, &r.content),
            text: r.text,
        })
    }
}

/// The images among an MCP tool result's content parts (`type: image`,
/// base64 in `data`), named after the tool that returned them. A part
/// whose data is not base64 is left to the text, which names it.
pub fn mcp_pictures(tool: &str, content: &[Value]) -> Vec<PictureFile> {
    use base64::Engine;
    content
        .iter()
        .filter(|part| part.get("type").and_then(Value::as_str) == Some("image"))
        .filter_map(|part| part.get("data").and_then(Value::as_str))
        .filter_map(|data| {
            base64::engine::general_purpose::STANDARD
                .decode(data.trim())
                .ok()
        })
        .enumerate()
        .map(|(i, data)| PictureFile {
            name: format!("{tool} picture {}", i + 1),
            data,
            rows: None,
        })
        .collect()
}

/// A connected MCP server and the tools it listed, ready for
/// [`Agent::add_mcp_server`].
pub struct McpServerTools {
    /// The server's registry name (`hive mcp add <name>`).
    pub server: String,
    /// The tools as the server lists them: remote name, description, input
    /// schema.
    pub tools: Vec<hive_mcp::ToolInfo>,
    pub backend: Box<dyn McpBackend>,
}

struct McpToolEntry {
    server: usize,
    remote: String,
    tool: Tool,
}

#[derive(Default)]
struct McpTools {
    servers: Vec<McpServerTools>,
    /// Exposed name (`mcp__server__tool`) to its entry.
    table: BTreeMap<String, McpToolEntry>,
    /// Tools the model looked up through `mcp_search`; advertised with
    /// their schema while the catalogue is deferred.
    loaded: BTreeSet<String>,
}

impl McpTools {
    fn deferred(&self) -> bool {
        self.table.len() > MCP_INLINE_TOOL_LIMIT
    }

    fn advertised(&self) -> Vec<Tool> {
        if !self.deferred() {
            return self.table.values().map(|e| e.tool.clone()).collect();
        }
        let mut out = vec![self.search_tool()];
        out.extend(
            self.loaded
                .iter()
                .filter_map(|n| self.table.get(n))
                .map(|e| e.tool.clone()),
        );
        out
    }

    fn search_tool(&self) -> Tool {
        let servers = self
            .servers
            .iter()
            .enumerate()
            .map(|(i, s)| {
                let n = self.table.values().filter(|e| e.server == i).count();
                format!("{} ({n} tools)", s.server)
            })
            .collect::<Vec<_>>()
            .join(", ");
        Tool {
            name: MCP_SEARCH_TOOL.to_string(),
            description: format!(
                "Find tools of the connected MCP servers - {servers} - by keywords in their name or description. The matches come back with their schema and become callable tools from your next reply on."
            ),
            parameters: json!({"type":"object","properties":{"query":{"type":"string","description":"Words to look for; a server name narrows to that server."}},"required":["query"]}),
        }
    }

    /// Tools matching `query`; the matches become advertised.
    fn search(&mut self, query: &str) -> String {
        let words: Vec<String> = query
            .split(|c: char| !c.is_alphanumeric())
            .filter(|w| w.len() > 1)
            .map(|w| w.to_ascii_lowercase())
            .collect();
        if words.is_empty() {
            return "mcp_search: give one or more words to look for".to_string();
        }
        let mut scored: Vec<(usize, &String, &McpToolEntry)> = self
            .table
            .iter()
            .filter_map(|(name, e)| {
                let hay = format!(
                    "{} {} {}",
                    name.to_ascii_lowercase(),
                    self.servers[e.server].server.to_ascii_lowercase(),
                    e.tool.description.to_ascii_lowercase()
                );
                let score = words.iter().filter(|w| hay.contains(w.as_str())).count();
                (score > 0).then_some((score, name, e))
            })
            .collect();
        scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(b.1)));
        scored.truncate(10);
        if scored.is_empty() {
            return format!(
                "mcp_search: no tool matches {query:?}; try other words or a server name"
            );
        }
        let mut out = String::new();
        let names: Vec<String> = scored.iter().map(|(_, n, _)| (*n).clone()).collect();
        for (_, name, e) in &scored {
            out.push_str(&format!(
                "{name}: {}\n  parameters: {}\n",
                one_line(&e.tool.description, 300),
                compact_json(&e.tool.parameters, 600)
            ));
        }
        self.loaded.extend(names);
        out.push_str("These tools are callable from your next reply.");
        out
    }

    fn has(&self, name: &str) -> bool {
        self.table.contains_key(name)
    }

    fn call(&mut self, name: &str, arguments: Value) -> anyhow::Result<McpToolResult> {
        let Some(entry) = self.table.get(name) else {
            return Err(anyhow!("unknown MCP tool {name}"));
        };
        let (server, remote) = (entry.server, entry.remote.clone());
        self.servers[server].backend.call_tool(&remote, arguments)
    }

    fn add(&mut self, server: McpServerTools) {
        let idx = self.servers.len();
        let server_slug = tool_name_slug(&server.server);
        for info in &server.tools {
            let mut name = format!(
                "{MCP_TOOL_PREFIX}{server_slug}__{}",
                tool_name_slug(&info.name)
            );
            name.truncate(60);
            let base = name.clone();
            let mut n = 2;
            while self.table.contains_key(&name) {
                name = format!("{base}_{n}");
                n += 1;
            }
            let parameters = if info.input_schema.is_object() {
                info.input_schema.clone()
            } else {
                json!({"type":"object","properties":{}})
            };
            self.table.insert(
                name.clone(),
                McpToolEntry {
                    server: idx,
                    remote: info.name.clone(),
                    tool: Tool {
                        name,
                        description: if info.description.is_empty() {
                            format!("{} tool of the {} MCP server.", info.name, server.server)
                        } else {
                            info.description.clone()
                        },
                        parameters,
                    },
                },
            );
        }
        self.servers.push(server);
    }
}

/// A tool name part the providers accept: letters, digits, `_` and `-`.
fn tool_name_slug(s: &str) -> String {
    let slug: String = s
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let slug = slug.trim_matches('_').to_string();
    if slug.is_empty() {
        "tool".to_string()
    } else {
        slug
    }
}

fn compact_json(v: &Value, limit: usize) -> String {
    let s = serde_json::to_string(v).unwrap_or_default();
    if s.len() <= limit {
        s
    } else {
        format!("{}...", &s[..s.floor_char_boundary(limit)])
    }
}

pub const ERR_OWNER_CANCELLED: &str = "cancelled by the owner";
pub const ERR_HARNESS_PROVIDER_NIL: &str = "harness provider is nil";
pub const ERR_HARNESS_ENVIRONMENT_NIL: &str = "harness environment is nil";
pub use ERR_OWNER_CANCELLED as ErrOwnerCancelled;

struct DenyRule {
    description: String,
    re: Regex,
}

pub fn new(
    p: Box<dyn Provider>,
    env: Box<dyn Environment>,
    cfg: Config,
    sinks: Vec<Box<dyn Sink>>,
) -> Agent {
    new_shared(Arc::from(p), env, cfg, sinks)
}

/// [`new`] with a provider that is shared with a subagent.
pub fn new_shared(
    p: Arc<dyn Provider>,
    env: Box<dyn Environment>,
    cfg: Config,
    sinks: Vec<Box<dyn Sink>>,
) -> Agent {
    let rewind = Rewind::new(&cfg.cwd);
    Agent {
        p,
        env,
        cfg,
        sinks,
        deny: Vec::new(),
        msgs: Vec::new(),
        steps: Vec::new(),
        next_n: 0,
        ran: false,
        result: ResultSummary::default(),
        started: Instant::now(),
        cancel_reason: String::new(),
        hold: Arc::new(AtomicBool::new(false)),
        steer: SteerSlot::new(),
        worker_mentions: None,
        continuation: None,
        fatal: None,
        mcp: McpTools::default(),
        start_notes: Vec::new(),
        skills: Vec::new(),
        hooks: HookSet::default(),
        memory: None,
        tasks: None,
        automations: None,
        artifact_desk: None,
        rewind,
        path_rules: None,
        agents: Vec::new(),
        fetch: FetchPolicy::default(),
        web_search: WebSearch::default(),
        procs: Procs::default(),
        outside_gate: None,
        permissions: Rules::new(),
        current_subjects: Vec::new(),
        computer: None,
        pending_pictures: Vec::new(),
        picture_roots: Vec::new(),
        sees: None,
        pictures_cap: 0,
        ui: None,
        finish_tool: false,
        assessment: false,
        chat_tool: false,
        access_tool: false,
        together_tools: false,
        browser_tool: false,
        last_plan: Vec::new(),
        product: product::Review::default(),
        outcome_task: None,
        pending_owner_request: None,
        terminal_read: 0,
        terminal_typed: String::new(),
        stream: None,
        state: LoopState::default(),
        ended: false,
    }
}

pub use new as New;

impl Agent {
    pub fn run(&mut self) -> anyhow::Result<ResultSummary> {
        self.run_with_cancel(&CancelToken::new())
    }

    /// Offers a connected MCP server's tools to the model as
    /// `mcp__<server>__<tool>`; call before `run`.
    pub fn add_mcp_server(&mut self, server: McpServerTools) {
        self.mcp.add(server);
    }

    /// Leaves a note the run emits as one of its first steps.
    pub fn note_at_start(&mut self, text: impl Into<String>) {
        self.start_notes.push(text.into());
    }

    /// Offers these skills through the `skill` tool; call before `run`.
    pub fn set_skills(&mut self, skills: Vec<Skill>) {
        self.skills = skills;
    }

    /// The custom agents the model can run a helper as (`subagent` with
    /// `agent`); each brings its own instructions and tool list.
    pub fn set_agents(&mut self, agents: Vec<AgentDef>) {
        self.agents = agents;
    }

    pub fn agents(&self) -> &[AgentDef] {
        &self.agents
    }

    /// Runs these hooks around the run and its tool calls; call before `run`.
    /// Gives the run its memory files: the `memory` tool is offered (not
    /// in a read-only run) and `/memory` in a session reads them.
    pub fn set_memory(&mut self, memory: Memory) {
        self.memory = Some(memory);
    }

    /// The run's memory files, if the owner keeps memory on.
    pub fn memory(&self) -> Option<&Memory> {
        self.memory.as_ref()
    }

    /// Whether the `memory` tool is offered: memory is on and the run may
    /// leave something behind (a read-only run may not).
    pub fn offers_memory(&self) -> bool {
        self.memory.is_some() && !self.cfg.read_only
    }

    /// Gives the run a board to file tasks on: the `task` tool is offered
    /// to the run itself (not to its helpers, whose work is the run's).
    pub fn set_tasks(&mut self, desk: TaskDesk) {
        self.tasks = Some(desk);
    }

    /// The board the run files on, if it has one.
    pub fn tasks(&self) -> Option<&TaskDesk> {
        self.tasks.as_ref()
    }

    /// Gives the session computer use: the `computer` tool is offered while
    /// the owner's settings allow it ([`Agent::offers_computer`]).
    pub fn set_computer(&mut self, desk: ComputerDesk) {
        self.computer = Some(desk);
    }

    /// Makes the session a doctor session (TASK-264): a command that
    /// reaches outside Hive ([`crate::outside::outside_act`]) waits for the
    /// owner's own yes each time, with Auto on too.
    pub fn set_outside_gate(&mut self, gate: crate::outside::OutsideGate) {
        self.outside_gate = Some(gate);
    }

    /// Why `command` needs the owner's yes in a doctor session; None
    /// outside one or when the command stays inside Hive.
    fn outside_act(&self, command: &str) -> Option<String> {
        let gate = self.outside_gate.as_ref()?;
        let cwd = if self.cfg.cwd.is_empty() {
            std::env::current_dir().unwrap_or_default()
        } else {
            std::path::PathBuf::from(&self.cfg.cwd)
        };
        let own: Vec<i32> = self
            .procs
            .ids()
            .iter()
            .filter_map(|id| self.procs.pid_of(id))
            .collect();
        crate::outside::outside_act(command, &cwd, gate, &own)
    }

    /// Whether the `computer` tool is offered, read again before every
    /// model call: an owner is there to ask (an interactive session, not a
    /// helper), the run may change things, it is not in lockdown, and the
    /// owner's settings, the project and the model allow it.
    pub fn offers_computer(&self) -> bool {
        self.offers_question()
            && !self.cfg.read_only
            && !self.locked_down()
            && self.computer.as_ref().is_some_and(ComputerDesk::offered)
    }

    /// Whether the `task` tool is offered: the run has a board and is the
    /// top-level run (a helper reports to the run that started it, which
    /// decides what to file; a read-only run may still read the board, so
    /// create is refused there instead of the tool withheld).
    pub fn offers_tasks(&self) -> bool {
        self.tasks.is_some() && self.cfg.depth == 0
    }

    pub(crate) fn set_automations(&mut self, session: Option<(hive_store::Store, String)>) {
        self.automations = session;
    }

    pub(crate) fn set_artifact_store(&mut self, store: Option<hive_store::Store>) {
        self.artifact_desk = store.map(artifact_tool::Desk::new);
    }

    fn offers_artifacts(&self) -> bool {
        self.artifact_desk
            .as_ref()
            .is_some_and(artifact_tool::Desk::local)
            && self.offers_question()
            && !self.cfg.read_only
            && !self.locked_down()
    }

    fn offers_automations(&self) -> bool {
        self.automations.is_some() && self.cfg.depth == 0 && !self.cfg.read_only
    }

    /// Hands the model the instruction files that name paths (see
    /// [`crate::instructions`]) as it first touches a file they apply to.
    pub fn set_path_rules(&mut self, rules: Option<PathRules>) {
        self.path_rules = rules;
    }

    /// The instruction files that speak of a file `call` read or changed
    /// and were not given yet: each becomes a note step and is appended
    /// to `text`, the model's view of the call's result.
    fn with_path_instructions(&mut self, call: &NativeCall, text: String) -> String {
        if self.path_rules.is_none() {
            return text;
        }
        let rels: Vec<String> = call
            .files()
            .iter()
            .filter_map(|p| self.fs().resolve_action_path(p, true).ok().map(|r| r.rel))
            .collect();
        let Some(rules) = self.path_rules.as_mut() else {
            return text;
        };
        let attached: Vec<(String, crate::instructions::Attached)> = rels
            .iter()
            .flat_map(|rel| rules.attach(rel).into_iter().map(move |a| (rel.clone(), a)))
            .collect();
        let mut text = text;
        for (rel, a) in attached {
            self.emit(Step {
                kind: StepKind::Note,
                content: format!(
                    "instructions for {rel} from {} ({}; {} bytes)",
                    a.source,
                    a.reason,
                    a.body.len()
                ),
                command: a.source.clone(),
                ..Step::default()
            });
            text.push_str(&format!(
                "\n\n[Instructions from {} ({}). They apply to {rel} and the other paths they name; follow them there.]\n{}",
                a.source, a.reason, a.body
            ));
        }
        text
    }

    /// Where a session keeps its rewind records (`<home>/harness/<id>.rewind`);
    /// without one they live in memory only. Call before the first turn.
    pub fn set_rewind_dir(&mut self, dir: PathBuf) {
        self.rewind.set_dir(dir);
    }

    /// Adds the rewind records an earlier session saved under `dir`, so
    /// its turns can still be rewound after `resume_messages`; the count
    /// loaded. Call after `resume_messages` and before the first turn.
    pub fn load_rewind(&mut self, dir: &Path) -> std::io::Result<usize> {
        let n = self.rewind.load(dir)?;
        // Before `start` the carried-over messages sit at msgs[i]; the
        // system prompt will push them to i + 1.
        let starts: Vec<(usize, String)> = self
            .msgs
            .iter()
            .enumerate()
            .filter(|(_, m)| is_turn_start(m))
            .map(|(i, m)| (i + 1, m.content.clone()))
            .collect();
        self.rewind.match_messages(&starts);
        Ok(n)
    }

    /// The session's turns as `/rewind` lists them.
    pub fn rewind_turns(&self) -> Vec<String> {
        self.rewind.describe()
    }

    /// `/rewind N`: puts the files the turns from `to` (1-based) on
    /// changed back to how they were, drops those turns' messages, or
    /// both; the turn's records go with them. Not during a turn.
    pub fn rewind(
        &mut self,
        to: usize,
        what: rewind::What,
    ) -> std::result::Result<rewind::Report, String> {
        if to == 0 {
            return Err("turns count from 1; /rewind lists them".to_string());
        }
        // Before `start` the system prompt is not in place yet, so
        // carried-over messages sit one below where the records say.
        let offset = usize::from(!self.ran);
        let report = self.rewind.rewind(to - 1, what, self.msgs.len() + offset)?;
        if let Some(index) = report.truncate_to {
            self.msgs.truncate(index.saturating_sub(offset));
            // The compaction and pruning bookkeeping speaks of a
            // conversation that is gone.
            self.state.last_prompt_tokens = 0;
        }
        // The step is the record of it; a chat shows the step.
        self.emit(Step {
            kind: StepKind::Note,
            content: report.describe(to, what),
            ..Step::default()
        });
        Ok(report)
    }

    pub fn set_hooks(&mut self, hooks: HookSet) {
        self.hooks = hooks;
    }

    /// Offers the `fetch` tool for the hosts of `policy`; call before `run`.
    pub fn set_fetch_policy(&mut self, policy: FetchPolicy) {
        self.fetch = policy;
    }

    /// Offers the `web_search` tool through `search`'s engine; call before
    /// `run`. A search that is off offers nothing.
    pub fn set_web_search(&mut self, search: WebSearch) {
        self.web_search = search;
    }

    pub fn offers_web_search(&self) -> bool {
        !self.web_search.is_off() && !self.locked_down()
    }

    /// Whether the session runs in lockdown (sandbox) mode.
    pub fn locked_down(&self) -> bool {
        self.cfg.lockdown.is_some()
    }

    /// Sets the permission rules from the flags and settings; call before
    /// `run`. A tool every call of which is denied is not offered at all.
    pub fn set_permissions(&mut self, rules: Rules) {
        self.permissions = rules;
    }

    /// The permission rules in force.
    pub fn permissions(&self) -> &Rules {
        &self.permissions
    }

    /// Adds a rule for the rest of the session (`/permissions allow` in a
    /// session, `a` at an approval).
    pub fn add_permission(&mut self, rule: Rule) {
        self.permissions.push(rule);
    }

    /// Drops the rules added during the session; how many went.
    pub fn clear_session_permissions(&mut self) -> usize {
        self.permissions.clear_session()
    }

    /// Puts a person at the keyboard: the calls that change things are
    /// shown to `ui` before they run and the `question` tool is offered.
    /// Call before the first turn.
    pub fn set_ui(&mut self, ui: Arc<Mutex<dyn Ui>>) {
        self.ui = Some(ui);
    }

    /// Offers the `finish` tool: the [`Ui`] closes a conversation on it.
    pub fn offer_finish(&mut self, on: bool) {
        self.finish_tool = on;
    }

    /// Adds the assessment disposition to `finish` in top-level Code sessions.
    pub(crate) fn offer_assessment(&mut self, on: bool) {
        self.assessment = on;
    }

    /// Offers the `chat` tool: the [`Ui`] starts and steers
    /// sub-conversations on it.
    pub fn offer_chat(&mut self, on: bool) {
        self.chat_tool = on;
    }

    /// Offers the `access` tool: the [`Ui`] asks the owner for a folder
    /// macOS keeps from the agent, or for 1Password ([`crate::access`]).
    pub fn offer_access(&mut self, on: bool) {
        self.access_tool = on;
    }

    /// Offers the `terminal` and `owner_step` tools: the [`Ui`] has a
    /// shared terminal and can hand the owner a step ([`crate::shell`]).
    pub fn offer_together(&mut self, on: bool) {
        self.together_tools = on;
    }

    /// Offers the `browser` tool: the [`Ui`] has a browser of the
    /// session's own that the owner watches ([`crate::browser`]).
    pub fn offer_browser(&mut self, on: bool) {
        self.browser_tool = on;
    }

    /// Sends the text of each reply to `f` as it streams in from a
    /// provider that streams; the Assistant step still carries it whole.
    /// When the stream breaks part way the reply is asked for again (up
    /// to [`STREAM_RETRIES`] times) and `f` hears
    /// [`StreamSink::restart`] first. Every model call streams whether or
    /// not a sink is set (see the loop in `drive`); the sink only decides
    /// who hears the text as it arrives.
    pub fn set_stream(&mut self, f: Box<dyn StreamSink>) {
        self.stream = Some(f);
    }

    /// Switches the session between looking and acting (`/plan` in a
    /// session): read-only offers no `edit` or `write` and refuses the
    /// commands that change things, from the next model call.
    pub fn set_read_only(&mut self, on: bool) {
        self.cfg.read_only = on;
    }

    /// What the session runs with, one line per item (`/env` in a
    /// session): model, window, budgets, tools, skills, hooks, MCP
    /// servers, fetch hosts and deny rules.
    pub fn environment(&self) -> Vec<String> {
        let cfg = &self.cfg;
        let mut out = vec![
            format!("model: {} ({})", cfg.model, cfg.provider),
            format!(
                "context window: {}; compact at {}%{}; keep {} observations{}",
                if cfg.context_window > 0 {
                    cfg.context_window.to_string()
                } else {
                    format!("{DEFAULT_CONTEXT_WINDOW} assumed (the model lists none)")
                },
                cfg.compact_at,
                if cfg.max_request_bytes > 0 {
                    format!(" or past {} KiB per request", cfg.max_request_bytes / 1024)
                } else {
                    String::new()
                },
                cfg.keep_observations,
                if cfg.compact_model.trim().is_empty() {
                    String::new()
                } else {
                    format!("; summaries by {}", cfg.compact_model.trim())
                }
            ),
            format!(
                "budgets: {} model calls and {} min per turn, {} s per step, cost cap {}",
                max_steps_text(cfg.max_steps),
                cfg.wall_time.as_secs() / 60,
                cfg.step_timeout.as_secs(),
                if cfg.max_cost > 0.0 {
                    format!("{:.2}", cfg.max_cost)
                } else {
                    "none".to_string()
                }
            ),
            format!("working directory: {}", cfg.cwd),
            format!(
                "mode: {}{}{}",
                if cfg.read_only {
                    "read-only (plan)"
                } else {
                    "read and write"
                },
                if cfg.reasoning.is_empty() {
                    String::new()
                } else {
                    format!("; reasoning {}", cfg.reasoning)
                },
                if cfg.lockdown.is_some() {
                    "; lockdown (sandbox)"
                } else {
                    ""
                }
            ),
            format!("tools: {}", self.tool_names().join(", ")),
        ];
        if let Some(l) = &cfg.lockdown {
            out.push(l.describe());
        }
        out.push(if cfg.instructions.trim().is_empty() {
            "instructions: none loaded".to_string()
        } else {
            let files: Vec<&str> = cfg
                .instructions
                .lines()
                .filter_map(|l| l.strip_prefix("--- ").and_then(|l| l.strip_suffix(" ---")))
                .collect();
            format!(
                "instructions: {} bytes from {}",
                cfg.instructions.len(),
                if files.is_empty() {
                    "the brief".to_string()
                } else {
                    files.join(", ")
                }
            )
        });
        out.push(match &self.path_rules {
            Some(r) if !r.is_empty() => format!("path rules: {}", r.describe().join("; ")),
            Some(_) => {
                "path rules: none (an AGENTS.md below the root is read as files there are touched)"
                    .to_string()
            }
            None => "path rules: off".to_string(),
        });
        out.push(if self.skills.is_empty() {
            "skills: none".to_string()
        } else {
            format!(
                "skills: {}",
                self.skills
                    .iter()
                    .map(|s| s.name.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        });
        out.push(if self.agents.is_empty() {
            "agents: none".to_string()
        } else {
            format!(
                "agents: {}",
                self.agents
                    .iter()
                    .map(|a| format!("{} ({})", a.name, a.source))
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        });
        out.push(match &self.memory {
            Some(m) => m.describe(),
            None => "memory: off".to_string(),
        });
        out.push(if self.hooks.is_empty() {
            "hooks: none".to_string()
        } else {
            format!(
                "hooks: {} from {}",
                self.hooks.hooks.len(),
                self.hooks.files.join(", ")
            )
        });
        out.push(if self.mcp.servers.is_empty() {
            "mcp servers: none".to_string()
        } else {
            format!(
                "mcp servers: {}",
                self.mcp
                    .servers
                    .iter()
                    .map(|s| format!("{} ({} tools)", s.server, s.tools.len()))
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        });
        out.push(if self.fetch.is_empty() {
            "fetch: off".to_string()
        } else {
            format!("fetch: {}", self.fetch.patterns.join(", "))
        });
        out.push(format!("web search: {}", self.web_search.describe()));
        out.push(format!(
            "deny rules: {}; subagents: {}",
            cfg.deny.len(),
            if self.offers_subagents() { "on" } else { "off" }
        ));
        out.push(if self.permissions.is_empty() {
            "permissions: none (changes are shown before they run)".to_string()
        } else {
            format!("permissions: {}", self.permissions.describe().join("; "))
        });
        if self.offers_background() {
            let running = self.procs.unfinished();
            out.push(match (running, self.procs.len()) {
                (_, 0) => {
                    "background processes: none (bash background:true starts one)".to_string()
                }
                (r, n) => format!("background processes: {r} running, {n} listed (/procs)"),
            });
        }
        out
    }

    /// Also in a read-only run: looking at a page changes nothing in the
    /// working folder. In a lockdown it opens pages on this machine only.
    fn offers_browser(&self) -> bool {
        self.browser_tool && self.offers_question()
    }

    fn offers_subagents(&self) -> bool {
        self.cfg.subagents && self.cfg.depth == 0 && self.cfg.max_subagents != Some(0)
    }

    fn offers_question(&self) -> bool {
        self.ui.is_some() && self.cfg.depth == 0
    }

    fn offers_finish(&self) -> bool {
        self.finish_tool && self.offers_question()
    }

    fn offers_chat(&self) -> bool {
        self.chat_tool && self.offers_question()
    }

    /// Not in a lockdown: there the agent works with everything outside
    /// its worktree closed, and asking the owner to open some of it is the
    /// opposite of what they switched on.
    fn offers_access(&self) -> bool {
        self.access_tool && self.offers_question() && !self.locked_down()
    }

    /// Not in a read-only run: what is typed into a live shell cannot be
    /// held to that rule once a program is in front of it.
    fn offers_together(&self) -> bool {
        self.together_tools
            && self.offers_question()
            && !self.cfg.read_only
            // A session whose rules forbid bash whole has no shell either.
            && !self.permissions.withdraws("bash")
    }

    /// Whether `bash` takes `background: true` and `process` is offered:
    /// the environment must be able to keep a process running, and a
    /// read-only run runs its commands to completion only (a change a
    /// background process made later could not be put back).
    pub fn offers_background(&self) -> bool {
        self.env.offers_background() && !self.cfg.read_only
    }

    /// The background processes of this run (`/procs` in a session).
    pub fn procs(&mut self) -> &mut Procs {
        &mut self.procs
    }

    /// The tools the next model call offers.
    pub fn tools(&self) -> Vec<Tool> {
        let mut out = native_tools_with(self.cfg.read_only, self.offers_background());
        if !self.cfg.read_only
            && let Some(plan) = out.iter_mut().find(|t| t.name == "plan")
        {
            if self.product.enabled() {
                self.product.describe(plan);
            }
            if self.outcome_task.is_some() {
                product::describe_checks(plan);
            }
        }
        if self.offers_background() {
            out.push(process_tool());
        }
        if self.offers_memory()
            && let Some(memory) = &self.memory
        {
            // A Work session's tool names its own shelves.
            out.push(memory.tool());
        }
        if self.offers_tasks() {
            out.push(task_tool(self.tasks.as_ref().map_or("", TaskDesk::project)));
        }
        if self.offers_automations() {
            out.push(work_automation::tool());
        }
        if self.offers_artifacts() {
            out.push(artifact_tool::tool());
        }
        if !self.skills.is_empty() {
            out.push(skill_tool(&self.skills));
        }
        if !self.fetch.is_empty() && !self.locked_down() {
            out.push(fetch_tool(&self.fetch));
        }
        if self.offers_web_search() {
            out.push(web_search_tool(&self.web_search));
        }
        if self.offers_computer()
            && let Some(desk) = &self.computer
        {
            out.push(computer_tool(&desk.apps()));
        }
        if self.offers_subagents() {
            out.push(subagent_tool(&self.agents));
        }
        if self.offers_question() {
            out.push(question_tool(artifacts_root(&self.cfg.env).is_some()));
        }
        if self.offers_finish() {
            out.push(if self.assessment {
                finish_with_assessment()
            } else {
                finish_tool()
            });
        }
        if self.offers_chat() {
            out.push(chat_tool());
        }
        if self.offers_access() {
            out.push(access_tool());
        }
        if self.offers_together() {
            out.push(terminal_tool());
            out.push(owner_step_tool());
        }
        if self.offers_browser() {
            out.push(browser_tool());
        }
        if !self.locked_down() {
            out.extend(self.mcp.advertised());
        }
        out.retain(|t| !self.permissions.withdraws(&t.name));
        out
    }

    /// The names of the tools the run offers as it stands (the permission
    /// rules withdraw what they deny whole).
    pub fn offered_tool_names(&self) -> Vec<String> {
        self.tool_names()
    }

    fn tool_names(&self) -> Vec<String> {
        let native = if self.cfg.read_only {
            READ_ONLY_TOOL_NAMES
        } else {
            NATIVE_TOOL_NAMES
        };
        let mut out: Vec<String> = native.iter().map(|s| (*s).to_string()).collect();
        if self.offers_background() {
            out.push(PROCESS_TOOL.to_string());
        }
        if self.offers_memory() {
            out.push(MEMORY_TOOL.to_string());
        }
        if self.offers_tasks() {
            out.push(TASK_TOOL.to_string());
        }
        if self.offers_automations() {
            out.push(AUTOMATION_TOOL.to_string());
        }
        if self.offers_artifacts() {
            out.push(ARTIFACT_TOOL.to_string());
        }
        if !self.skills.is_empty() {
            out.push(SKILL_TOOL.to_string());
        }
        if !self.fetch.is_empty() && !self.locked_down() {
            out.push(FETCH_TOOL.to_string());
        }
        if self.offers_web_search() {
            out.push(WEB_SEARCH_TOOL.to_string());
        }
        if self.offers_computer() {
            out.push(COMPUTER_TOOL.to_string());
        }
        if self.offers_subagents() {
            out.push(SUBAGENT_TOOL.to_string());
        }
        if self.offers_question() {
            out.push(QUESTION_TOOL.to_string());
        }
        if self.offers_finish() {
            out.push(FINISH_TOOL.to_string());
        }
        if self.offers_chat() {
            out.push(CHAT_TOOL.to_string());
        }
        if self.offers_access() {
            out.push(ACCESS_TOOL.to_string());
        }
        if self.offers_together() {
            out.push(TERMINAL_TOOL.to_string());
            out.push(OWNER_STEP_TOOL.to_string());
        }
        if self.offers_browser() {
            out.push(BROWSER_TOOL.to_string());
        }
        if self.locked_down() {
            // No MCP in a lockdown: the servers are processes and sockets
            // outside the sandbox.
        } else if self.mcp.deferred() {
            out.push(MCP_SEARCH_TOOL.to_string());
        } else {
            out.extend(self.mcp.table.keys().cloned());
        }
        out.retain(|n| !self.permissions.withdraws(n));
        out
    }

    pub fn run_with_cancel(&mut self, cancel: &CancelToken) -> anyhow::Result<ResultSummary> {
        if self.ran {
            return Err(anyhow!("harness agent can only run once"));
        }
        if self.cfg.task.trim().is_empty() {
            return Err(anyhow!("harness task is empty"));
        }
        self.start(cancel)?;
        let text = self
            .continuation
            .take()
            .unwrap_or_else(|| self.cfg.task.clone());
        self.push_user(text);
        Ok(match self.drive(cancel) {
            Drive::Answered(submission) => self.finish(EXIT_SUBMITTED, &submission, ""),
            Drive::Stopped { status, error } => self.finish(status, "", &error),
        })
    }

    /// One turn of an interactive session: `text` is the user's message.
    /// The loop runs until the model replies without a tool call (the
    /// answer), a budget or the user stops it, or the working directory
    /// is gone. The first turn sets the session up (prompt, hooks, notes).
    pub fn turn(&mut self, cancel: &CancelToken, text: &str) -> anyhow::Result<Turn> {
        self.turn_with_images(cancel, text, Vec::new())
    }

    /// [`turn`](Self::turn) with images on the user's message: they ride
    /// the message to the model (`Message.images`, which each provider maps
    /// to its own shape or ignores) and stay in the trajectory with it.
    pub fn turn_with_images(
        &mut self,
        cancel: &CancelToken,
        text: &str,
        images: Vec<ImageContent>,
    ) -> anyhow::Result<Turn> {
        if !self.cfg.interactive {
            return Err(anyhow!(
                "turn needs an interactive agent (Config.interactive)"
            ));
        }
        if self.ended {
            return Err(anyhow!("the session has ended"));
        }
        if text.trim().is_empty() {
            return Err(anyhow!("turn text is empty"));
        }
        if !self.ran {
            if self.cfg.task.trim().is_empty() {
                // Compaction summarises against the task; the first message
                // is the nearest thing a session has.
                self.cfg.task = text.to_string();
            }
            self.start(cancel)?;
        }
        let owner = self.pending_owner_request.take();
        let text = match self.user_prompt_hooks(cancel, text) {
            Ok(text) => text,
            Err(reason) => return Ok(Turn::Blocked(reason)),
        };
        if let Some(owner) = owner {
            self.begin_owner_request(&owner);
        }
        self.state.turn_calls_start = self.result.calls;
        self.state.turn_started = Some(Instant::now());
        self.state.budget_notice_sent = false;
        self.state.initiator = "user".to_string();
        self.state.counted_format_errors = 0;
        self.state.used_format_retries = 0;
        self.rewind.begin_turn(&text, self.msgs.len());
        self.push_user_with_images(text, images);
        let drove = self.drive(cancel);
        if let Err(e) = self.rewind.end_turn() {
            self.emit(Step {
                kind: StepKind::Note,
                content: format!("rewind records not saved: {e}"),
                ..Step::default()
            });
        }
        Ok(match drove {
            Drive::Answered(reply) => Turn::Reply(reply),
            Drive::Stopped { status, error } if status == EXIT_SANDBOX_LOST => {
                Turn::Ended(self.finish(status, "", &error))
            }
            Drive::Stopped { status, error } => {
                let content = if error.is_empty() {
                    format!("turn stopped: {status}")
                } else {
                    format!("turn stopped: {status}: {error}")
                };
                self.emit(Step {
                    kind: StepKind::Note,
                    content,
                    ..Step::default()
                });
                Turn::Stopped {
                    status: status.to_string(),
                    error,
                }
            }
        })
    }

    /// Ends an interactive session: the end hooks run, the environment
    /// closes and the `exit` step is emitted with `status`
    /// ([`EXIT_ENDED`] when the user left). A session that never started
    /// (no turn) ends without hooks.
    pub fn end(&mut self, status: &str) -> ResultSummary {
        if self.ended {
            return self.result.clone();
        }
        if !self.ran {
            self.ended = true;
            self.result.exit_status = status.to_string();
            return self.result.clone();
        }
        self.finish(status, "", "")
    }

    /// Whether a turn is still possible.
    pub fn is_ended(&self) -> bool {
        self.ended
    }

    /// Adds the whole conversation of an earlier session before the first
    /// turn: everything after its system prompt, which is rendered anew.
    /// A second call appends. A tool call whose arguments are not JSON (a
    /// reply the gateway cut mid-stream, saved as it came) is repaired on
    /// the way in, so a conversation a vendor refused for it heals when its
    /// session starts again.
    pub fn resume_messages(&mut self, msgs: Vec<Message>) -> anyhow::Result<()> {
        if self.ran {
            return Err(anyhow!("resume_messages must come before the first turn"));
        }
        let mut msgs = trim_dangling_tool_calls(msgs);
        let repaired = repair_tool_arguments(&mut msgs);
        if !repaired.is_empty() {
            self.note_at_start(format!(
                "repaired {} carried-over tool call{} whose arguments were not JSON ({}): a reply cut mid-stream had left them behind, and the provider refuses a request that carries them",
                repaired.len(),
                if repaired.len() == 1 { "" } else { "s" },
                repaired
                    .iter()
                    .map(RepairedCall::label)
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
        let first_user = msgs
            .iter()
            .find(|m| matches!(m.role, Role::User))
            .map(|m| m.content.clone());
        if self.cfg.task.trim().is_empty()
            && let Some(task) = first_user
        {
            self.cfg.task = task;
        }
        self.msgs
            .extend(msgs.into_iter().filter(|m| !matches!(m.role, Role::System)));
        Ok(())
    }

    /// Carries a held job run on: the earlier session's conversation comes
    /// first (its first user message is the task, which compaction and the
    /// prompt keep), and the run opens with `continuation` instead of
    /// repeating the task. Before the first turn only.
    pub fn resume_run(&mut self, msgs: Vec<Message>, continuation: &str) -> anyhow::Result<()> {
        if self.ran {
            return Err(anyhow!("resume_run must come before the first turn"));
        }
        if continuation.trim().is_empty() {
            return Err(anyhow!("resume_run needs a continuation message"));
        }
        if !msgs.iter().any(|m| matches!(m.role, Role::User)) {
            return Err(anyhow!("the earlier session has no task to carry on"));
        }
        self.cfg.task.clear();
        self.resume_messages(msgs)?;
        self.continuation = Some(continuation.to_string());
        Ok(())
    }

    /// The flag a watcher raises, together with the cancel token, when the
    /// runner asks this run to hold: the run then ends `held` (exit code
    /// [`HELD_EXIT_CODE`]) rather than `cancelled`.
    pub fn hold_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.hold)
    }

    /// Whether the run was asked to hold.
    fn holding(&self) -> bool {
        self.hold.load(Ordering::SeqCst)
    }

    /// The slot a message steering the running turn goes into: the loop
    /// hands its contents to the model before its next call, as user
    /// messages, each noted in the transcript. Take it before the turn;
    /// the agent is locked while a turn runs.
    pub fn steer_slot(&self) -> SteerSlot {
        self.steer.clone()
    }

    /// The background processes of this run as someone outside it reads
    /// them: the commands still running, for the session's live state.
    /// Take it before the turn; the agent is locked while a turn runs.
    pub fn proc_view(&self) -> ProcView {
        self.procs.view()
    }

    /// Hands the steering messages waiting in the slot to the model: user
    /// messages after whatever the loop last added (a tool result, say),
    /// each with a note step so the transcript shows where they landed.
    fn take_steering(&mut self) {
        // Peer updates are not steers. In particular they cannot become
        // owner requests when the turn ends before the next model call.
        if let Some(ui) = &self.ui {
            let notes = ui
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .take_peer_notes();
            for note in notes {
                self.push_user(note);
            }
        }
        for ((text, images), owner) in self.steer.drain() {
            if owner {
                self.product.decision("Owner steering", &text);
            }
            self.emit(Step {
                kind: StepKind::Note,
                content: format!("{STEERED_NOTE}: {text}"),
                ..Step::default()
            });
            self.push_user_with_images(text, images);
        }
    }

    /// The model's view of an observation; a command the run's stop cut
    /// short says so instead of reading as the command's own timeout.
    fn observation_text(&self, cancel: &CancelToken, obs: &Observation) -> String {
        if obs.timed_out && cancel.is_cancelled() {
            format_interrupted_observation(obs, self.cfg.output_limit, self.holding())
        } else {
            format_observation(obs, self.cfg.output_limit)
        }
    }

    /// Replaces the model for the next calls (`/model` in a session).
    pub fn set_model(&mut self, model: &str, context_window: i32) {
        self.cfg.model = model.to_string();
        self.sees = None;
        if context_window > 0 {
            self.cfg.context_window = context_window;
        }
    }

    /// Compacts the conversation now (`/compact` in a session): Some(true)
    /// when it was summarised, Some(false) when the model gave no summary,
    /// None when it is too short to compact - or when the session has not
    /// started: the system prompt is not rendered yet and the first turn
    /// compacts a carried-over history itself when it is too big.
    pub fn compact_now(&mut self, cancel: &CancelToken) -> Option<bool> {
        if !self.ran {
            return None;
        }
        let out = self.compact(cancel, "manual");
        if out == Some(true) {
            self.state.calls_at_compaction = self.result.calls;
            self.state.last_prompt_tokens = 0;
        }
        out
    }

    /// The run so far: calls, steps, usage.
    pub fn result(&self) -> ResultSummary {
        self.result.clone()
    }

    fn push_user(&mut self, content: String) {
        self.push_user_with_images(content, Vec::new());
    }

    fn push_user_with_images(&mut self, content: String, images: Vec<ImageContent>) {
        self.msgs.push(Message {
            role: Role::User,
            content,
            tool_calls: Vec::new(),
            tool_call_id: String::new(),
            name: String::new(),
            images,
        });
    }

    /// Model calls made in the current turn (the whole run of a job).
    fn calls_this_turn(&self) -> i32 {
        self.result.calls - self.state.turn_calls_start
    }

    /// Model calls left before the step budget of this turn (or job).
    fn calls_remaining(&self) -> i32 {
        self.cfg.max_steps - self.calls_this_turn()
    }

    /// The context window the run works to: the configured or listed
    /// one, else [`DEFAULT_CONTEXT_WINDOW`].
    fn context_window(&self) -> i32 {
        if self.cfg.context_window > 0 {
            self.cfg.context_window
        } else {
            DEFAULT_CONTEXT_WINDOW
        }
    }

    /// Tokens the next request takes, as well as the harness can tell:
    /// the provider's count for the last request plus an estimate of what
    /// the history gained since - the reply and the round of tool results
    /// that count does not cover - or an estimate of the whole history
    /// when there is no count: a provider that reports no usage must not
    /// switch context discipline off, and right after a compaction or a
    /// carry-over, no call made yet, the estimate is all there is.
    fn prompt_tokens_used(&self) -> i32 {
        if self.state.last_prompt_tokens > 0 {
            let since = self.state.measured_through.min(self.msgs.len());
            self.state
                .last_prompt_tokens
                .saturating_add(estimate_tokens(&self.msgs[since..]))
        } else {
            estimate_tokens(&self.request_messages())
        }
    }

    /// The conversation as the next request sends it: tool results older
    /// than the `trim_keep_recent` most recent and longer than `trim_over`
    /// characters go as their first and last lines around a marker
    /// ([`trim_for_request`]). The conversation itself, the trajectory and
    /// the session's steps keep them whole, so the compaction summariser
    /// and the owner's console still see everything; only the wire does
    /// not, and the model is told to run a command again when it needs a
    /// trimmed result.
    fn request_messages(&self) -> Vec<Message> {
        trim_for_request(&self.msgs, self.cfg.trim_keep_recent, self.cfg.trim_over)
    }

    /// About how many bytes the next request takes on the wire
    /// ([`estimate_request_bytes`]), given the tools it will offer and
    /// the trimming of older results it will have.
    fn request_bytes(&self, tools: &[Tool]) -> usize {
        estimate_request_bytes(&self.request_messages(), tools)
    }

    /// Whether the next request is past the byte budget
    /// (`Config::max_request_bytes`; 0 is off).
    fn request_over_budget(&self, tools: &[Tool]) -> bool {
        over_request_budget(self.request_bytes(tools), self.cfg.max_request_bytes)
    }

    /// Whether compaction may run now: not twice within
    /// [`COMPACT_MIN_GAP_CALLS`] model calls, so a summary that did not
    /// make enough room is not asked for again at once. The first call of
    /// a session is always free to compact: a carried-over history that is
    /// too big is cut down before it is sent anywhere.
    fn compaction_due(&self) -> bool {
        self.result.calls == 0
            || self.result.calls - self.state.calls_at_compaction >= COMPACT_MIN_GAP_CALLS
    }

    /// How hard to collapse older observations before the next call: not
    /// at all while the prompt is under the compaction threshold and the
    /// request under its byte budget, level 1 past either - compaction is
    /// off, waiting out its gap, or did not make enough room - and level 2
    /// past [`HARD_PRUNE_AT_PERCENT`].
    fn prune_level(&self, used: i32, over_budget: bool) -> i32 {
        let window = f64::from(self.context_window());
        let used = f64::from(used);
        if used > window * f64::from(HARD_PRUNE_AT_PERCENT) / 100.0 {
            return 2;
        }
        let compact_at = if self.cfg.compact_at > 0 {
            self.cfg.compact_at.min(100)
        } else {
            DEFAULT_COMPACT_AT
        };
        if over_budget || used > window * f64::from(compact_at) / 100.0 {
            1
        } else {
            0
        }
    }

    /// Time spent against the wall-time budget: the turn's in an
    /// interactive session, the run's otherwise.
    fn clock_elapsed(&self) -> Duration {
        match self.state.turn_started {
            Some(t) if self.cfg.interactive => t.elapsed(),
            _ => self.started.elapsed(),
        }
    }

    /// Sets the run up once: defaults, the system prompt, the deny rules,
    /// the start notes and hooks, and the system message.
    fn start(&mut self, cancel: &CancelToken) -> anyhow::Result<()> {
        self.ran = true;
        self.cfg = apply_defaults(self.cfg.clone());
        if self.cfg.model.trim().is_empty() {
            return Err(anyhow!("harness model is empty"));
        }
        self.started = Instant::now();
        if self.cfg.system_prompt.is_empty() {
            let tmpl = if !self.cfg.system_prompt_template.is_empty() {
                &self.cfg.system_prompt_template
            } else if self.cfg.interactive {
                CHAT_PROMPT_TEMPLATE
            } else {
                DEFAULT_PROMPT_TEMPLATE
            };
            self.cfg.system_prompt = render_prompt(tmpl, prompt_data(&self.env.info(), &self.cfg))?;
        }
        if !self.cfg.agent_instructions.is_empty() {
            // Appended after rendering so an owner's own template gets it too.
            self.cfg.system_prompt.push_str("\n\n");
            self.cfg
                .system_prompt
                .push_str(&self.cfg.agent_instructions);
        }
        if self.cfg.read_only {
            // Appended after rendering so an owner's own template gets it too.
            self.cfg.system_prompt.push_str("\n\n");
            self.cfg.system_prompt.push_str(READ_ONLY_PROMPT);
            self.start_notes.insert(0, READ_ONLY_START_NOTE.to_string());
        }
        self.compile_deny()?;
        self.picture_roots = picture_roots(&self.cfg.env);
        for note in std::mem::take(&mut self.start_notes) {
            self.emit(Step {
                kind: StepKind::Note,
                content: note,
                ..Step::default()
            });
        }
        self.run_start_hooks(cancel);
        let resumed = std::mem::take(&mut self.msgs);
        // Tools the earlier session ran count as evidence: a resumed run
        // that reports straight away is not an evidence-free give-up.
        let carried_tool_calls = resumed.iter().any(|m| !m.tool_calls.is_empty());
        self.msgs = vec![Message {
            role: Role::System,
            content: self.cfg.system_prompt.clone(),
            tool_calls: Vec::new(),
            tool_call_id: String::new(),
            name: String::new(),
            ..Default::default()
        }];
        if !resumed.is_empty() {
            let note = format!(
                "resumed an earlier session: {} messages carried over",
                resumed.len()
            );
            self.emit(Step {
                kind: StepKind::Note,
                content: note.clone(),
                ..Step::default()
            });
            self.msgs.extend(resumed);
            // The model hears it too: files may have changed in between.
            self.push_user(format!(
                "Note: {note}. Time has passed since; the checkout may have changed, so read a file again before relying on what you saw of it earlier."
            ));
        }
        self.state = LoopState {
            initiator: "user".to_string(),
            keep_observations: self.cfg.keep_observations,
            tool_call_seen: carried_tool_calls,
            ..LoopState::default()
        };
        Ok(())
    }

    /// The loop: model call, tool calls, until an answer or a stop.
    fn drive(&mut self, cancel: &CancelToken) -> Drive {
        // Requests the provider refused as too large in a row; a reply
        // that arrives clears it.
        let mut oversize_refusals = 0u32;
        // Whether the history was already searched for tool calls whose
        // arguments are not JSON after the provider refused it for one:
        // the repair is tried once a turn.
        let mut repaired_arguments = false;
        loop {
            if let Some(status) = self.limit_status(cancel) {
                let msg = self.limit_error(status);
                return Drive::Stopped { status, error: msg };
            }
            if let Some(worker) = &mut self.worker_mentions
                && let Some(note) = worker.refresh()
            {
                self.emit(Step {
                    kind: StepKind::Note,
                    content: note.clone(),
                    ..Step::default()
                });
                self.push_user(note);
            }
            // What the owner sent into the turn since the last call goes
            // to the model now, before the call it steers.
            self.take_steering();
            // A picture the model has had for three replies leaves the
            // conversation here, before the request that would carry it
            // a fourth time.
            self.age_pictures();
            let tools = self.tools();
            {
                // Compaction first: it keeps the facts in a summary the
                // model writes and runs again each time the prompt grows
                // back to the threshold - a share of the context window,
                // or the bytes the provider will take in one request,
                // whichever comes first. Collapsing observations loses
                // them, so it waits until the prompt is past that
                // threshold and compaction has not made room. The first
                // call of a session is in here too: a carried-over
                // history is compacted before it is sent anywhere.
                let over_budget = self.request_over_budget(&tools);
                if (over_budget
                    || should_compact(
                        self.cfg.compact_at,
                        self.context_window(),
                        self.prompt_tokens_used(),
                    ))
                    && self.compaction_due()
                    && let Some(changed) =
                        self.compact(cancel, if over_budget { "size" } else { "auto" })
                {
                    self.state.calls_at_compaction = self.result.calls;
                    if changed {
                        self.state.last_prompt_tokens = 0;
                    }
                }
                let used = self.prompt_tokens_used();
                let over_budget = self.request_over_budget(&tools);
                let level = self.prune_level(used, over_budget);
                if level == 0 {
                    self.state.keep_observations = self.cfg.keep_observations.max(1);
                } else {
                    if level == 2
                        && self.state.last_prune_level == 2
                        && self.state.keep_observations > 1
                    {
                        self.state.keep_observations = 1.max(self.state.keep_observations / 2);
                    }
                    let (next, changed) =
                        prune_history(&self.msgs, self.state.keep_observations, level);
                    self.msgs = next;
                    let key = format!("{level}/{}", self.state.keep_observations);
                    if changed > 0 && !self.state.emitted_prune_notes.contains(&key) {
                        let why = if over_budget {
                            format!(
                                "the request was about {} KiB, over its {} KiB budget",
                                self.request_bytes(&tools) / 1024,
                                self.cfg.max_request_bytes / 1024
                            )
                        } else {
                            format!(
                                "the prompt was about {used} of {} tokens",
                                self.context_window()
                            )
                        };
                        self.emit(Step {
                            kind: StepKind::Note,
                            content: format!(
                                "collapsed {changed} older observations to make room in the context window (level {level}, keep {}; {why})",
                                self.state.keep_observations,
                            ),
                            ..Step::default()
                        });
                        self.state.emitted_prune_notes.insert(key);
                    }
                }
                self.state.last_prune_level = level;
            }
            if !self.state.budget_notice_sent
                && let Some(notice) = self.budget_notice()
            {
                self.push_user(notice.clone());
                self.emit(Step {
                    kind: StepKind::Note,
                    content: notice,
                    ..Step::default()
                });
                self.state.budget_notice_sent = true;
            }
            let sent_messages = self.msgs.len();
            let req = Request {
                model: self.cfg.model.clone(),
                messages: self.request_messages(),
                tools,
                initiator: self.state.initiator.clone(),
                reasoning: self.cfg.reasoning.clone(),
                ..Request::default()
            };
            if !self.state.trim_note_sent {
                let whole = result_chars(&self.msgs);
                let sent = result_chars(&req.messages);
                if sent < whole {
                    self.emit(Step {
                        kind: StepKind::Note,
                        content: format!(
                            "sending older command outputs trimmed to their first and last lines from here on: this request carries {} of the conversation's {} result characters (the last {} results travel whole, older ones over {} characters are trimmed); the session's steps keep every output in full",
                            sent, whole, self.cfg.trim_keep_recent, self.cfg.trim_over
                        ),
                        ..Step::default()
                    });
                    self.state.trim_note_sent = true;
                }
            }
            let mut stream_retries = 0u32;
            let asked_at = Instant::now();
            let resp = loop {
                let attempt = req.clone();
                // Every call streams, whether or not anyone watches the
                // text: a streamed reply opens at once and keeps bytes
                // coming while the model works, so the transport timeout
                // (two minutes between bytes) tells a dead connection from
                // a model that thinks for five. A whole reply had to be
                // finished inside that timeout; a run whose model took
                // longer was cut off and asked again, five times, then
                // stopped with `error sending request` - the gateway
                // meanwhile finishing replies nobody read.
                let resp = match self.stream.as_mut() {
                    Some(f) => self
                        .p
                        .chat_stream(cancel, attempt, &mut |text| f.text(text)),
                    None => self.p.chat_stream(cancel, attempt, &mut |_| {}),
                };
                self.result.calls += 1;
                match resp {
                    Err(err)
                        if is_stream_interrupted(&err)
                            && stream_retries < STREAM_RETRIES
                            && !cancel.is_cancelled() =>
                    {
                        stream_retries += 1;
                        if let Some(f) = self.stream.as_mut() {
                            f.restart();
                        }
                        self.emit(Step {
                            kind: StepKind::Note,
                            content: format!(
                                "the reply stopped part way ({}); asking again ({stream_retries} of {STREAM_RETRIES})",
                                one_line(&err.to_string(), 200)
                            ),
                            ..Step::default()
                        });
                        std::thread::sleep(Duration::from_secs(u64::from(stream_retries)));
                    }
                    other => break other,
                }
            };
            let resp = match resp {
                Ok(r) => r,
                Err(err) => {
                    if !self.cfg.wall_time.is_zero() && self.clock_elapsed() >= self.cfg.wall_time {
                        let msg = self.limit_error(EXIT_TIME_LIMIT);
                        return Drive::Stopped {
                            status: EXIT_TIME_LIMIT,
                            error: msg,
                        };
                    }
                    if cancel.is_cancelled() {
                        let status = if self.holding() {
                            self.cancel_reason = HELD_REASON.to_string();
                            EXIT_HELD
                        } else {
                            self.cancel_reason = if self.cfg.cancel_reason.is_empty() {
                                "interrupted: context canceled".to_string()
                            } else {
                                self.cfg.cancel_reason.clone()
                            };
                            EXIT_CANCELLED
                        };
                        let msg = self.limit_error(status);
                        self.emit(Step {
                            kind: StepKind::Error,
                            content: msg.clone(),
                            ..Step::default()
                        });
                        return Drive::Stopped { status, error: msg };
                    }
                    let status = if hive_provider::is_not_logged_in(&err) {
                        EXIT_NOT_LOGGED_IN
                    } else {
                        EXIT_PROVIDER_ERROR
                    };
                    let mut msg = one_line(&err.to_string(), 400);
                    if status == EXIT_PROVIDER_ERROR {
                        // A picture the agent read rides in this request.
                        // It comes out before anything else is given up:
                        // the conversation loses nothing by it, and a
                        // picture is the likeliest thing a provider
                        // refuses a request for.
                        let too_large = hive_provider::is_request_too_large(&err);
                        let refused = too_large
                            || (hive_provider::provider_error(&err)
                                .is_some_and(|e| matches!(e.status, 400 | 415 | 422))
                                && !hive_provider::is_invalid_tool_arguments(&err));
                        if refused && self.take_pictures_out(&msg, too_large) > 0 {
                            continue;
                        }
                    }
                    if status == EXIT_PROVIDER_ERROR && hive_provider::is_request_too_large(&err) {
                        // The body was too big for the provider, not the
                        // network too slow: the same request again fails
                        // the same way, a smaller one may not.
                        oversize_refusals += 1;
                        if self.shrink_for_retry(cancel, oversize_refusals, &msg) {
                            continue;
                        }
                        msg = format!(
                            "{msg}; the request stayed too large after the conversation was compacted and its older observations collapsed - start a new conversation (it carries this one over, compacted), or in hive harness chat /compact and say continue"
                        );
                    }
                    if status == EXIT_PROVIDER_ERROR
                        && !repaired_arguments
                        && hive_provider::is_invalid_tool_arguments(&err)
                    {
                        // The history carries a tool call whose arguments
                        // are not JSON - a reply cut mid-stream that an
                        // earlier build kept - and the same request fails
                        // the same way until it is repaired; nothing found
                        // means the refusal is about something else.
                        repaired_arguments = true;
                        let repaired = repair_tool_arguments(&mut self.msgs);
                        if !repaired.is_empty() {
                            self.emit(Step {
                                kind: StepKind::Note,
                                content: format!(
                                    "the provider refused the request over a tool call whose arguments are not JSON ({msg}); repaired {} such call{} in the conversation ({}) and asking again",
                                    repaired.len(),
                                    if repaired.len() == 1 { "" } else { "s" },
                                    repaired
                                        .iter()
                                        .map(RepairedCall::label)
                                        .collect::<Vec<_>>()
                                        .join(", ")
                                ),
                                ..Step::default()
                            });
                            continue;
                        }
                    }
                    self.emit(Step {
                        kind: StepKind::Error,
                        content: msg.clone(),
                        ..Step::default()
                    });
                    return Drive::Stopped { status, error: msg };
                }
            };
            oversize_refusals = 0;
            self.state.initiator = "agent".to_string();
            self.result.usage.add(resp.usage);
            self.state.last_prompt_tokens = resp.usage.prompt_tokens;
            self.state.measured_through = sent_messages;
            let mut msg = resp
                .message
                .unwrap_or_else(|| Message::new(Role::Assistant));
            msg.role = Role::Assistant;
            self.msgs.push(msg.clone());
            let model = if resp.model.is_empty() {
                self.cfg.model.clone()
            } else {
                resp.model
            };
            self.emit(Step {
                kind: StepKind::Assistant,
                content: msg.content.clone(),
                // How long the model took to answer: the "thought for 12s"
                // between one tool call and the next.
                duration_ms: asked_at.elapsed().as_millis() as i64,
                usage: resp.usage,
                model,
                finish_reason: Some(resp.finish_reason),
                choices: (resp.choices > 0).then_some(i64::from(resp.choices)),
                ..Step::default()
            });
            let free_format_retry = self.state.used_format_retries < self.cfg.format_retries.max(0);
            let (clean, submitted, submission, prose_only) =
                self.handle_assistant(cancel, msg, free_format_retry);
            if let Some((status, msg)) = self.fatal.take() {
                return Drive::Stopped { status, error: msg };
            }
            if submitted {
                // A progress reply may be waiting on a child or background work.
                // A completed checklist is also a delivery, even without finish.
                if (!self.cfg.interactive
                    || (!self.last_plan.is_empty()
                        && self.last_plan.iter().all(|p| p.status == "done")))
                    && let Some(review) = self.review_delivery(cancel, &submission)
                {
                    self.push_user(review);
                    continue;
                }
                return Drive::Answered(submission);
            }
            if clean {
                self.state.counted_format_errors = 0;
                self.state.used_format_retries = 0;
            } else {
                self.result.format_errors += 1;
                if prose_only && free_format_retry {
                    self.state.used_format_retries += 1;
                    self.result.calls = self.result.calls.saturating_sub(1);
                    continue;
                }
                self.state.counted_format_errors += 1;
                if self.state.counted_format_errors >= self.cfg.max_format_errors {
                    return Drive::Stopped {
                        status: EXIT_FORMAT_ERROR,
                        error: String::new(),
                    };
                }
            }
        }
    }

    pub fn messages(&self) -> Vec<Message> {
        clone_messages(&self.msgs)
    }

    pub fn trajectory(&self) -> Trajectory {
        Trajectory {
            trajectory_format: "hive-harness-1".to_string(),
            info: TrajectoryInfo {
                model_stats: ModelStats {
                    api_calls: self.result.calls,
                    prompt_tokens: self.result.usage.prompt_tokens,
                    completion_tokens: self.result.usage.completion_tokens,
                    cost: self.result.usage.cost,
                },
                exit_status: self.result.exit_status.clone(),
                submission: self.result.submission.clone(),
                config: TrajectoryConfig {
                    model: self.cfg.model.clone(),
                    provider: self.cfg.provider.clone(),
                    max_steps: self.cfg.max_steps,
                    step_timeout_seconds: self.cfg.step_timeout.as_secs() as i64,
                    cwd: self.cfg.cwd.clone(),
                    interactive: self.cfg.interactive,
                },
            },
            messages: self.messages(),
            steps: self.steps.clone(),
        }
    }

    fn compile_deny(&mut self) -> anyhow::Result<()> {
        let mut patterns: Vec<String> = DEFAULT_DENY.iter().map(|s| (*s).to_string()).collect();
        patterns.extend(self.cfg.deny.clone());
        self.deny.clear();
        for p in patterns {
            let re = Regex::new(&p).map_err(|e| anyhow!("compile deny regexp {:?}: {e}", p))?;
            self.deny.push(DenyRule {
                description: deny_description(&p),
                re,
            });
        }
        Ok(())
    }

    fn limit_status(&mut self, cancel: &CancelToken) -> Option<&'static str> {
        if !self.cfg.cancel_file.is_empty() && Path::new(&self.cfg.cancel_file).exists() {
            self.cancel_reason = ERR_OWNER_CANCELLED.to_string();
            return Some(EXIT_CANCELLED);
        }
        if self.holding() {
            self.cancel_reason = HELD_REASON.to_string();
            return Some(EXIT_HELD);
        }
        if cancel.is_cancelled() {
            self.cancel_reason = if self.cfg.cancel_reason.is_empty() {
                "interrupted: context canceled".to_string()
            } else {
                self.cfg.cancel_reason.clone()
            };
            return Some(EXIT_CANCELLED);
        }
        if self.calls_this_turn() >= self.cfg.max_steps {
            return Some(EXIT_STEP_LIMIT);
        }
        if !self.cfg.wall_time.is_zero() && self.clock_elapsed() >= self.cfg.wall_time {
            return Some(EXIT_TIME_LIMIT);
        }
        if self.cfg.max_cost > 0.0 && self.result.usage.cost >= self.cfg.max_cost {
            return Some(EXIT_COST_LIMIT);
        }
        None
    }

    fn budget_notice(&self) -> Option<String> {
        if self.cfg.max_steps < 10 {
            return None;
        }
        let reserve = 5.min(self.cfg.max_steps / 10);
        let remaining = self.calls_remaining();
        // `<=`, not `==`: a subagent's calls can carry the count past the
        // exact mark in one step.
        if remaining > reserve {
            return None;
        }
        if self.cfg.interactive {
            return Some(format!(
                "Budget notice: {remaining} model calls remain for this turn of {}. Finish the step in hand if it is small, then reply to the user with where things stand and what is left; they can say continue. Do not start new work.",
                self.cfg.max_steps
            ));
        }
        let close = if self.cfg.read_only {
            "Stop exploring. Reply with no command and your final report starting with an outcome code: SUMMARY: done - ... (or SUMMARY: nothing-to-do - ..., SUMMARY: blocked: ..., SUMMARY: failed: ... if unfinished). Do not start new work."
        } else {
            "Stop exploring. If you changed files, run the targeted check and commit finished work now, then reply with no command and your final report starting with an outcome code: SUMMARY: done - ... (or SUMMARY: nothing-to-do - ..., SUMMARY: blocked: ..., SUMMARY: failed: ... if unfinished). Do not start new work."
        };
        Some(format!(
            "Budget notice: {remaining} model calls remain of {}. {close}",
            self.cfg.max_steps
        ))
    }

    fn limit_error(&self, status: &str) -> String {
        match status {
            EXIT_STEP_LIMIT if self.cfg.interactive => format!(
                "stopped at the step budget for this turn: {} model calls (say continue to go on)",
                self.cfg.max_steps
            ),
            EXIT_STEP_LIMIT => format!(
                "stopped at the step budget: {} model calls",
                self.cfg.max_steps
            ),
            EXIT_TIME_LIMIT => format!(
                "stopped at the time budget: {}m",
                (self.cfg.wall_time.as_secs() + 30) / 60
            ),
            EXIT_COST_LIMIT => format!(
                "stopped at the cost budget: {:.2} of {} (provider units)",
                self.result.usage.cost,
                trim_float(self.cfg.max_cost)
            ),
            EXIT_CANCELLED | EXIT_HELD => self.cancel_reason.clone(),
            _ => String::new(),
        }
    }

    fn handle_assistant(
        &mut self,
        cancel: &CancelToken,
        msg: Message,
        free_format_retry: bool,
    ) -> (bool, bool, String, bool) {
        if !msg.tool_calls.is_empty() {
            self.state.tool_call_seen = true;
            return self.handle_tool_calls(cancel, msg.tool_calls);
        }
        let actions = action_blocks(&msg.content);
        if actions.len() == 1 {
            self.state.tool_call_seen = true;
            let (tool_name, args) = match &actions[0] {
                ActionBlock::Command(command) => ("bash", json!({ "command": command })),
                ActionBlock::Read(spec) => ("read", json!({ "spec": spec })),
                ActionBlock::Grep(spec) => ("grep", json!({ "spec": spec })),
                ActionBlock::Edit(spec) => ("edit", json!({ "spec": spec })),
            };
            let args = args.to_string();
            let (obs_text, submit, sub) =
                if let Some(blocked) = self.gates(cancel, tool_name, &args) {
                    (blocked, false, String::new())
                } else {
                    let (text, submit, sub) = match &actions[0] {
                        ActionBlock::Command(command) => {
                            let (text, _, submit, sub) = self.run_command(cancel, command);
                            (text, submit, sub)
                        }
                        ActionBlock::Read(spec) => self.run_native_action(NativeAction::Read, spec),
                        ActionBlock::Grep(spec) => self.run_native_action(NativeAction::Grep, spec),
                        ActionBlock::Edit(spec) => self.run_native_action(NativeAction::Edit, spec),
                    };
                    let text = if submit {
                        text
                    } else {
                        self.with_post_tool_hooks(cancel, tool_name, &args, text)
                    };
                    (text, submit, sub)
                };
            self.msgs.push(Message {
                role: Role::User,
                content: obs_text,
                tool_calls: Vec::new(),
                tool_call_id: String::new(),
                name: String::new(),
                ..Default::default()
            });
            self.flush_pictures();
            if submit {
                return (true, true, sub, false);
            }
            return (true, false, String::new(), false);
        }
        if actions.len() > 1 {
            let text =
                "write exactly one fenced bash/read/grep/edit block per message (or call several tools in one reply), or your final report with no command"
                    .to_string();
            self.msgs.push(Message {
                role: Role::User,
                content: text.clone(),
                tool_calls: Vec::new(),
                tool_call_id: String::new(),
                name: String::new(),
                ..Default::default()
            });
            self.emit(Step {
                kind: StepKind::Error,
                content: text,
                ..Step::default()
            });
            return (false, false, String::new(), false);
        }
        if is_report(&msg.content) {
            // A report on the first turn, before any tool ran, is a give-up:
            // six runs in 30h ended at step 1 with "I ran no commands". Send
            // it back once; the second evidence-free report is accepted.
            if !self.cfg.interactive
                && self.cfg.depth == 0
                && !self.state.tool_call_seen
                && !self.state.evidence_free_report_bounced
            {
                self.state.evidence_free_report_bounced = true;
                let text = "Your report says nothing was run. This is the first turn: run at least one command (for example `hive goal`, `git log -5 --stat`, or the check the brief names) before reporting, or report again if you truly cannot proceed.".to_string();
                self.msgs.push(Message {
                    role: Role::User,
                    content: text.clone(),
                    tool_calls: Vec::new(),
                    tool_call_id: String::new(),
                    name: String::new(),
                    ..Default::default()
                });
                self.emit(Step {
                    kind: StepKind::FormatRetry,
                    content: text,
                    ..Step::default()
                });
                return (true, false, String::new(), false);
            }
            return (true, true, msg.content, false);
        }
        if self.cfg.interactive && !msg.content.trim().is_empty() {
            // A reply without a tool call is the answer to the user.
            return (true, true, msg.content, false);
        }
        let text = if self.cfg.interactive {
            "Your reply was empty. Either call a tool to keep working, or reply to the user in plain text.".to_string()
        } else {
            "Your message had no command and no report. Either call a tool (bash, read, grep, glob, edit, write, plan; or write one ```bash block) to keep working, or finish with your report: a `SUMMARY:` line plus any `FINDING:`/`SUGGESTION:`/`QUESTION:`/`VOTE:` lines.".to_string()
        };
        self.msgs.push(Message {
            role: Role::User,
            content: text.clone(),
            tool_calls: Vec::new(),
            tool_call_id: String::new(),
            name: String::new(),
            ..Default::default()
        });
        self.emit(Step {
            kind: if free_format_retry {
                StepKind::FormatRetry
            } else {
                StepKind::Error
            },
            content: text,
            ..Step::default()
        });
        (false, false, String::new(), true)
    }

    /// Runs the typed tool calls of one reply. Calls that only read (read,
    /// grep, glob, fetch) run at the same time when there are at least two
    /// of them; the rest run one after another, in order. The tool results
    /// go back in the order the model made the calls.
    fn handle_tool_calls(
        &mut self,
        cancel: &CancelToken,
        calls: Vec<ToolCall>,
    ) -> (bool, bool, String, bool) {
        let mut invalid = self.repair_reply_arguments(&calls);
        let mut batch: Vec<Option<ParallelCall>> = calls
            .iter()
            .enumerate()
            .map(|(i, c)| {
                invalid[i]
                    .is_none()
                    .then(|| self.parallel_call(c))
                    .flatten()
            })
            .collect();
        if batch.iter().flatten().count() < 2 {
            batch.iter_mut().for_each(|b| *b = None);
        }
        // Hooks and the call steps first, one by one and in order; a call a
        // hook blocks leaves the batch with its refusal as the result.
        let mut blocked: Vec<Option<String>> = vec![None; calls.len()];
        for (i, call) in calls.iter().enumerate() {
            if batch[i].is_none() {
                continue;
            }
            if let Some(text) = self.gates(cancel, &call.name, &call.arguments) {
                blocked[i] = Some(text);
                batch[i] = None;
                continue;
            }
            let p = batch[i].as_ref().expect("parallel call");
            self.result.steps += 1;
            self.emit(Step {
                kind: p.step_kind(),
                content: p.spec(),
                command: p.spec(),
                ..Step::default()
            });
        }
        let mut observations = self.run_parallel(&batch);
        let mut outcomes: Vec<Option<ToolOutcome>> = (0..calls.len()).map(|_| None).collect();
        for (i, call) in calls.iter().enumerate() {
            if let Some(text) = blocked[i].take() {
                outcomes[i] = Some(ToolOutcome::clean(text));
                continue;
            }
            let (Some(p), Some(mut obs)) = (&batch[i], observations[i].take()) else {
                continue;
            };
            self.pending_pictures.append(&mut obs.pictures);
            if let Some(err) = p.error_step(&obs) {
                self.emit(Step {
                    kind: StepKind::Error,
                    content: err,
                    command: p.spec(),
                    ..Step::default()
                });
            }
            self.emit_observation(&p.observation_command(), &obs);
            let mut text = self.observation_text(cancel, &obs);
            if let ParallelCall::Native(native) = p
                && obs.exit_code == 0
            {
                text = self.with_path_instructions(native, text);
            }
            let text = self.with_post_tool_hooks(cancel, &call.name, &call.arguments, text);
            outcomes[i] = Some(ToolOutcome::clean(text));
        }
        let mut all_clean = true;
        let mut pictures: Vec<(String, ImageContent)> = Vec::new();
        for (i, call) in calls.iter().enumerate() {
            let mut outcome = match (outcomes[i].take(), invalid[i].take()) {
                (Some(o), _) => o,
                (None, Some(text)) => self.tool_error(text),
                (None, None) => self.dispatch_tool_call(cancel, call),
            };
            self.msgs.push(tool_message(call, &outcome.text));
            pictures.append(&mut outcome.images);
            if !outcome.clean {
                all_clean = false;
            }
            if outcome.submitted {
                self.push_pictures(pictures);
                self.flush_pictures();
                return (true, true, outcome.submission, false);
            }
            if self.fatal.is_some() {
                break;
            }
        }
        self.push_pictures(pictures);
        self.flush_pictures();
        (all_clean, false, String::new(), false)
    }

    /// Hands the reply's pictures to the model: one user message each,
    /// after every tool result of the reply (a result must follow its
    /// call, and carries text only). Only the newest picture keeps its
    /// bytes: an older screenshot becomes one line naming its file, so a
    /// session that looks at the screen often does not carry every look
    /// in every request.
    fn push_pictures(&mut self, pictures: Vec<(String, ImageContent)>) {
        // Every call of the reply has run: a screenshot among them is seen
        // by the model in its next reply, and may be clicked on from then.
        if let Some(desk) = self.computer.as_mut() {
            desk.shown();
        }
        if pictures.is_empty() {
            return;
        }
        let last = pictures.len() - 1;
        for m in &mut self.msgs {
            drop_screenshot_bytes(m);
        }
        for (i, (caption, image)) in pictures.into_iter().enumerate() {
            let mut m = Message::new(Role::User);
            m.content = caption;
            if i == last {
                m.images = vec![image];
            } else {
                drop_screenshot_bytes(&mut m);
            }
            self.msgs.push(m);
        }
    }

    /// Whether the run's model gets pictures. No when its provider's
    /// model list names it without vision: a picture sent to a model that
    /// takes none fails the request or, worse, is ignored and answered
    /// about anyway. Yes when the list says so, and also when the list
    /// does not answer or does not name the model (asked again a minute
    /// later), as for an image the owner attached: a provider that then
    /// refuses the request has the pictures taken out of it again
    /// ([`Agent::take_pictures_out`]).
    fn takes_pictures(&mut self) -> bool {
        const ASK_AGAIN_AFTER: Duration = Duration::from_secs(60);
        if let Some((sees, listed, at)) = self.sees
            && (listed || at.elapsed() < ASK_AGAIN_AFTER)
        {
            return sees;
        }
        let cancel = CancelToken::new().with_timeout(Duration::from_secs(10));
        let listed = self
            .p
            .models(&cancel)
            .ok()
            .and_then(|models| models.into_iter().find(|m| m.id == self.cfg.model))
            .map(|m| m.vision);
        let sees = listed.unwrap_or(true);
        self.sees = Some((sees, listed.is_some(), Instant::now()));
        sees
    }

    /// The bytes the pictures attached at one time may travel with, before
    /// base64: half of what one request may hold
    /// (`Config::max_request_bytes`), never more than
    /// [`picture::PICTURES_TOTAL_BYTES`], and half of that again each time
    /// the provider refused a request with pictures as too large
    /// ([`Agent::take_pictures_out`]).
    fn pictures_total(&self) -> usize {
        let total = match self.cfg.max_request_bytes {
            0 => picture::PICTURES_TOTAL_BYTES,
            budget => picture::PICTURES_TOTAL_BYTES.min(budget / 2 / 4 * 3),
        };
        match self.pictures_cap {
            0 => total,
            cap => total.min(cap),
        }
    }

    /// The bytes each of `n` new pictures may travel with: an equal share
    /// of [`Agent::pictures_total`], less where the request has less room
    /// left under its budget, and never under
    /// [`picture::PICTURE_MIN_BYTES`]. The older pictures do not count
    /// against the room: they leave where the new ones need it.
    fn picture_limit(&self, n: usize) -> usize {
        let n = n.max(1);
        let share = (self.pictures_total() / n)
            .clamp(picture::PICTURE_MIN_BYTES, picture::PICTURE_MAX_BYTES);
        if self.cfg.max_request_bytes == 0 {
            return share;
        }
        let older: usize = self.msgs.iter().map(picture::attached_bytes).sum();
        let used = self
            .request_bytes(&self.tools())
            .saturating_sub(older / 3 * 4);
        // A kibibyte each for the message that carries it.
        let room = self.cfg.max_request_bytes.saturating_sub(used + n * 1024) / 4 * 3;
        (room / n).clamp(picture::PICTURE_MIN_BYTES, share)
    }

    /// Hands the picture files the reply's calls brought back to the
    /// model: one user message each, after every tool result of the reply
    /// (a result must follow its call, and carries text only), as with a
    /// screenshot. A picture is decoded and, where it is too large, scaled
    /// to its share of the room first ([`picture::fit`]); one that cannot
    /// be shown - the model takes no pictures, it is the fifth of the
    /// reply, it does not decode - becomes a message that says why. Older
    /// pictures give their bytes up, oldest first, where these would take
    /// the pictures past [`Agent::pictures_total`].
    fn flush_pictures(&mut self) {
        let files = std::mem::take(&mut self.pending_pictures);
        if files.is_empty() {
            return;
        }
        let sees = self.takes_pictures();
        let limit = self.picture_limit(files.len().min(picture::PICTURES_PER_REPLY));
        let mut ready: Vec<Message> = Vec::with_capacity(files.len());
        let mut notes: Vec<String> = Vec::with_capacity(files.len());
        for (i, file) in files.into_iter().enumerate() {
            let fitted = if !sees {
                Err(format!(
                    "the model {} is not listed by its provider as taking pictures; say so where the work depends on seeing it",
                    self.cfg.model
                ))
            } else if i >= picture::PICTURES_PER_REPLY {
                Err(format!(
                    "one reply shows {} pictures; get it again in your next reply",
                    picture::PICTURES_PER_REPLY
                ))
            } else {
                picture::fit(&file.data, file.rows, limit)
            };
            let mut m = Message::new(Role::User);
            match fitted {
                Ok(p) => {
                    notes.push(format!(
                        "picture {} shown to the model ({})",
                        file.name,
                        p.sent_as()
                    ));
                    m.content = p.caption(&file.name);
                    m.images = vec![p.image];
                }
                Err(why) => {
                    notes.push(format!(
                        "picture {} not shown to the model: {why}",
                        file.name
                    ));
                    m.content = picture::not_shown(&file.name, &why);
                }
            }
            ready.push(m);
        }
        let total = self.pictures_total();
        let new: usize = ready.iter().map(picture::attached_bytes).sum();
        let mut older: usize = self.msgs.iter().map(picture::attached_bytes).sum();
        for m in &mut self.msgs {
            if older + new <= total {
                break;
            }
            let bytes = picture::attached_bytes(m);
            if picture::drop_picture_bytes(m) {
                older -= bytes;
            }
        }
        self.msgs.extend(ready);
        for content in notes {
            self.emit(Step {
                kind: StepKind::Note,
                content,
                ..Step::default()
            });
        }
    }

    /// Takes the bytes off every picture the model has had for
    /// [`picture::PICTURE_KEEP_CALLS`] replies: by then it has looked and
    /// written down what it saw, and a picture that stayed would ride in
    /// every request to the end of the session.
    fn age_pictures(&mut self) {
        let mut replies_after = 0;
        for m in self.msgs.iter_mut().rev() {
            if m.role == Role::Assistant {
                replies_after += 1;
            } else if replies_after >= picture::PICTURE_KEEP_CALLS {
                picture::drop_picture_bytes(m);
            }
        }
    }

    /// Takes every attached picture out of the conversation after the
    /// provider refused the request that carried them (`why`, and whether
    /// it was for the request's size); how many went. Each one's message
    /// then says so, and what the agent can do instead. After a refusal
    /// for size the pictures of this run are held to half the bytes they
    /// had, so one read again does come smaller.
    fn take_pictures_out(&mut self, why: &str, too_large: bool) -> usize {
        let short = one_line(why, 160);
        let attached: usize = self.msgs.iter().map(picture::attached_bytes).sum();
        let mut taken = 0;
        for m in &mut self.msgs {
            if picture::refused_picture_bytes(m, &short, too_large) {
                taken += 1;
            }
        }
        if taken > 0 && too_large {
            self.pictures_cap =
                (attached.min(self.pictures_total()) / 2).max(picture::PICTURE_MIN_BYTES);
        }
        if taken > 0 {
            self.emit(Step {
                kind: StepKind::Note,
                content: format!(
                    "the provider refused the request ({why}); took {taken} picture{} out of it and asking again",
                    if taken == 1 { "" } else { "s" }
                ),
                ..Step::default()
            });
        }
        taken
    }

    /// The reply whose calls are about to run is the last assistant
    /// message, already in the history. A call whose arguments are not
    /// JSON (a reply the model's own token limit cut, or a vendor that
    /// sent them broken) cannot run, and cannot stay as it came: a vendor
    /// that validates its input refuses every later request carrying it.
    /// The stored call gets `{}`, and the model gets what arrived as the
    /// call's result (at the call's index here, None for a call that
    /// runs). Empty arguments become `{}` quietly: the tools read them so.
    fn repair_reply_arguments(&mut self, calls: &[ToolCall]) -> Vec<Option<String>> {
        let mut invalid: Vec<Option<String>> = vec![None; calls.len()];
        let Some(reply) = self
            .msgs
            .iter_mut()
            .rev()
            .find(|m| matches!(m.role, Role::Assistant))
            .filter(|m| m.tool_calls.len() == calls.len())
        else {
            return invalid;
        };
        for (i, stored) in reply.tool_calls.iter_mut().enumerate() {
            if let Some(fixed) = repair_call(stored)
                && !fixed.reason.is_empty()
            {
                invalid[i] = Some(if fixed.name == COMPUTER_TOOL {
                    // What arrived can be a text to type, cut short: it
                    // goes in no step and no result.
                    format!(
                        "{COMPUTER_TOOL}: arguments are not JSON ({}). What arrived is not repeated here, because it can hold a text to type. Call the tool again with complete JSON arguments; send a long text as several shorter type actions.",
                        fixed.reason
                    )
                } else {
                    invalid_arguments_result(&fixed.name, &fixed.arguments, &fixed.reason)
                });
            }
        }
        invalid
    }

    /// The call as something that can run beside the other calls of its
    /// reply, or None when it must run in order (bash, edit, write, plan,
    /// skill, subagent, MCP, or a call whose arguments do not parse).
    fn parallel_call(&self, call: &ToolCall) -> Option<ParallelCall> {
        match call.name.as_str() {
            name if PARALLEL_TOOL_NAMES.contains(&name) => {
                NativeCall::from_args(name, &call.arguments)
                    .ok()
                    .filter(NativeCall::parallel_safe)
                    .map(ParallelCall::Native)
            }
            FETCH_TOOL if !self.fetch.is_empty() => {
                let args: Value = serde_json::from_str(&call.arguments).ok()?;
                let url = args.get("url")?.as_str()?.trim();
                (!url.is_empty()).then(|| ParallelCall::Fetch(url.to_string()))
            }
            WEB_SEARCH_TOOL if self.offers_web_search() => {
                let (query, count) = crate::search::parse_arguments(&call.arguments).ok()?;
                Some(ParallelCall::Search { query, count })
            }
            _ => None,
        }
    }

    /// Runs the batch's calls on separate threads, at most
    /// [`PARALLEL_TOOL_LIMIT`] at a time; the result sits at the index of
    /// its call.
    fn run_parallel(&self, batch: &[Option<ParallelCall>]) -> Vec<Option<Observation>> {
        let fs = self.fs();
        let policy = &self.fetch;
        let search = &self.web_search;
        let mut out: Vec<Option<Observation>> = (0..batch.len()).map(|_| None).collect();
        let pending: Vec<(usize, &ParallelCall)> = batch
            .iter()
            .enumerate()
            .filter_map(|(i, p)| p.as_ref().map(|p| (i, p)))
            .collect();
        for chunk in pending.chunks(PARALLEL_TOOL_LIMIT) {
            let results: Vec<(usize, Observation)> = std::thread::scope(|scope| {
                let handles: Vec<_> = chunk
                    .iter()
                    .map(|(i, p)| {
                        let i = *i;
                        scope.spawn(move || (i, p.execute(fs, policy, search)))
                    })
                    .collect();
                handles
                    .into_iter()
                    .map(|h| {
                        h.join().unwrap_or_else(|_| {
                            (
                                usize::MAX,
                                action_error("tool thread panicked".into(), Instant::now(), 1),
                            )
                        })
                    })
                    .collect()
            });
            for (i, obs) in results {
                if i != usize::MAX {
                    out[i] = Some(obs);
                }
            }
        }
        // A call whose thread panicked still gets an answer.
        for (i, p) in &pending {
            if out[*i].is_none() {
                out[*i] = Some(action_error(
                    format!("{}: the tool failed unexpectedly", p.name()),
                    Instant::now(),
                    1,
                ));
            }
        }
        out
    }

    /// Runs one typed tool call, with the owner's hooks around it, and
    /// returns what the model gets back.
    fn dispatch_tool_call(&mut self, cancel: &CancelToken, call: &ToolCall) -> ToolOutcome {
        if let Some(blocked) = self.gates(cancel, &call.name, &call.arguments) {
            if call.name == COMPUTER_TOOL {
                self.computer_blocked_by_hook(&call.arguments);
            }
            return ToolOutcome::clean(blocked);
        }
        let mut outcome = self.dispatch_tool_call_inner(cancel, call);
        if outcome.clean && !outcome.submitted {
            let text = std::mem::take(&mut outcome.text);
            outcome.text = self.with_post_tool_hooks(cancel, &call.name, &call.arguments, text);
        }
        outcome
    }

    fn dispatch_tool_call_inner(&mut self, cancel: &CancelToken, call: &ToolCall) -> ToolOutcome {
        match call.name.as_str() {
            "bash" => {
                let Some(command) = parse_command(&call.arguments) else {
                    return self.tool_error(
                        "tool arguments must be a JSON object with a string command".to_string(),
                    );
                };
                let background = match parse_background(&call.arguments) {
                    Ok(b) => b,
                    Err(e) => return self.tool_error(format!("bash: {e}")),
                };
                if background.is_some() && !self.offers_background() {
                    return self.tool_error(if self.cfg.read_only {
                        "bash: a read-only run runs its commands to completion; background is not offered".to_string()
                    } else {
                        "bash: background is not offered in this environment".to_string()
                    });
                }
                let title = parse_title(&call.arguments);
                let (text, _obs, submitted, submission) =
                    self.run_command_opts(cancel, &command, background, &title);
                ToolOutcome {
                    text,
                    clean: true,
                    submitted,
                    submission,
                    images: Vec::new(),
                }
            }
            PROCESS_TOOL if self.offers_background() => {
                self.run_process_tool(cancel, &call.arguments)
            }
            name if NATIVE_TOOL_NAMES.contains(&name) => {
                match NativeCall::from_args(name, &call.arguments) {
                    Ok(native) => {
                        let mut output = self.run_native_call(&native);
                        if let NativeCall::Plan(items) = &native {
                            self.review_plan(cancel, items, &call.arguments, &mut output);
                        }
                        ToolOutcome::clean(output)
                    },
                    Err(e) => self.tool_error(format!("{name}: {e}")),
                }
            }
            MEMORY_TOOL if self.offers_memory() => self.run_memory_tool(&call.arguments),
            TASK_TOOL if self.offers_tasks() => self.run_task_tool(&call.arguments),
            AUTOMATION_TOOL if self.offers_automations() => self.run_automation_tool(&call.arguments),
            ARTIFACT_TOOL if self.offers_artifacts() => self.run_artifact_tool(&call.arguments),
            SKILL_TOOL if !self.skills.is_empty() => self.run_skill_tool(&call.arguments),
            FETCH_TOOL | WEB_SEARCH_TOOL | MCP_SEARCH_TOOL if self.locked_down() => {
                self.tool_error(format!(
                    "{}: not offered in a lockdown (sandbox) session; nothing reaches outside this machine. Work from what is in the worktree and on this machine.",
                    call.name
                ))
            }
            name if self.locked_down() && name.starts_with(MCP_TOOL_PREFIX) => {
                self.tool_error(format!(
                    "{name}: MCP servers are not offered in a lockdown (sandbox) session; nothing reaches outside this machine."
                ))
            }
            FETCH_TOOL if !self.fetch.is_empty() => self.run_fetch_tool(&call.arguments),
            WEB_SEARCH_TOOL if self.offers_web_search() => {
                self.run_web_search_tool(&call.arguments)
            }
            SUBAGENT_TOOL if self.offers_subagents() => self.run_subagent(cancel, &call.arguments),
            // Also once the owner switched it off mid-session: that call
            // is a refusal with its event, not an unknown tool.
            COMPUTER_TOOL
                if self
                    .computer
                    .as_ref()
                    .is_some_and(ComputerDesk::was_offered) =>
            {
                self.run_computer_tool(cancel, &call.arguments)
            }
            QUESTION_TOOL if self.offers_question() => self.run_question_tool(&call.arguments),
            FINISH_TOOL if self.offers_finish() => self.run_finish_tool(cancel, &call.arguments),
            CHAT_TOOL if self.offers_chat() => self.run_chat_tool(&call.arguments),
            ACCESS_TOOL if self.offers_access() => self.run_access_tool(&call.arguments),
            TERMINAL_TOOL if self.offers_together() => {
                self.run_terminal_tool(cancel, &call.arguments)
            }
            OWNER_STEP_TOOL if self.offers_together() => {
                self.run_owner_step_tool(cancel, &call.arguments)
            }
            BROWSER_TOOL if self.offers_browser() => {
                self.run_browser_tool(cancel, &call.arguments)
            }
            MCP_SEARCH_TOOL if self.mcp.deferred() => {
                let query = serde_json::from_str::<Value>(&call.arguments)
                    .ok()
                    .and_then(|v| v.get("query").and_then(Value::as_str).map(str::to_string))
                    .unwrap_or_default();
                self.result.steps += 1;
                self.emit(Step {
                    kind: StepKind::Mcp,
                    content: format!("{MCP_SEARCH_TOOL} {query}"),
                    command: MCP_SEARCH_TOOL.to_string(),
                    ..Step::default()
                });
                let start = Instant::now();
                let text = self.mcp.search(&query);
                let obs = Observation {
                    output: text,
                    duration: start.elapsed(),
                    ..Observation::default()
                };
                self.emit_observation(MCP_SEARCH_TOOL, &obs);
                ToolOutcome::clean(format_observation(&obs, self.cfg.output_limit))
            }
            name if self.mcp.has(name) => self.run_mcp_tool(name, &call.arguments),
            name => self.tool_error(format!(
                "unknown tool {name}; available tools: {}",
                self.tool_names().join(", ")
            )),
        }
    }

    /// The `question` tool: the user's answer, read through the session's
    /// [`Ui`].
    fn run_question_tool(&mut self, arguments: &str) -> ToolOutcome {
        let args: Value = serde_json::from_str(arguments).unwrap_or(Value::Null);
        let question = args
            .get("question")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or_default()
            .to_string();
        if question.is_empty() {
            return self.tool_error(
                "question: arguments must be a JSON object with a string question".to_string(),
            );
        }
        let choices: Vec<String> = args
            .get("choices")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .collect()
            })
            .unwrap_or_default();
        let recommended = args
            .get("recommended")
            .and_then(Value::as_str)
            .unwrap_or_default();
        // One picture per choice, in the order the choices were given.
        let pictures: Vec<String> = match args.get("pictures") {
            None | Some(Value::Null) => Vec::new(),
            Some(Value::Array(a)) => a
                .iter()
                .map(|v| v.as_str().unwrap_or_default().trim().to_string())
                .collect(),
            Some(_) => {
                return self.tool_error(
                    "question: `pictures` must be an array of file names, one per choice"
                        .to_string(),
                );
            }
        };
        // The choices are checked first, then the pictures; each picture
        // then moves with its choice.
        let dir = artifacts_root(&self.cfg.env);
        let checked = question_choices(&choices, recommended)
            .and_then(|_| question_pictures(&pictures, choices.len(), dir.as_deref()))
            .and_then(|names| question_choices_with_pictures(&choices, recommended, &names));
        let (choices, pictures) = match checked {
            Ok(c) => c,
            Err(e) => return self.tool_error(e),
        };
        self.result.steps += 1;
        let spec = format!("{question}\n{}", choices.join(" | "));
        self.emit(Step {
            kind: StepKind::Note,
            content: format!("question: {spec}"),
            command: QUESTION_TOOL.to_string(),
            ..Step::default()
        });
        let start = Instant::now();
        let answer = self.ui.as_ref().and_then(|ui| {
            ui.lock()
                .unwrap_or_else(|e| e.into_inner())
                .ask(&question, &choices, &pictures)
        });
        if let Some(a) = &answer {
            self.product.decision(&question, a);
        }
        let obs = match answer {
            Some(a) => Observation {
                output: format!("The user answered: {a}"),
                duration: start.elapsed(),
                ..Observation::default()
            },
            None => Observation {
                output: "The user did not answer (input closed). Decide yourself and go on."
                    .to_string(),
                exit_code: 1,
                duration: start.elapsed(),
                ..Observation::default()
            },
        };
        self.emit_observation(&format!("{QUESTION_TOOL} tool"), &obs);
        ToolOutcome::clean(format_observation(&obs, self.cfg.output_limit))
    }

    /// The `finish` tool: the conversation closes after this turn
    /// ([`Ui::finish`]); the model gives its closing reply next.
    fn run_finish_tool(&mut self, cancel: &CancelToken, arguments: &str) -> ToolOutcome {
        let args: Value = serde_json::from_str(arguments).unwrap_or(Value::Null);
        let summary = args
            .get("summary")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or_default()
            .to_string();
        if summary.is_empty() {
            return self.tool_error(
                "finish: arguments must be a JSON object with a string summary".to_string(),
            );
        }
        let assessment = match args.get("disposition").map(Value::as_str) {
            None | Some(Some("complete")) => false,
            Some(Some("assessment")) if self.assessment => true,
            _ => return self.tool_error("finish: unsupported disposition for this session".into()),
        };
        let held = self
            .ui
            .as_ref()
            .and_then(|ui| ui.lock().unwrap_or_else(|e| e.into_inner()).finish_held());
        if let Some(why) = held {
            return self.tool_error(format!("finish: not yet - {why}"));
        }
        if let Some(review) = self.review_delivery(cancel, &summary) {
            return self.tool_error(format!("finish: not yet - {review}"));
        }
        self.result.steps += 1;
        self.emit(Step {
            kind: StepKind::Note,
            content: if assessment {
                format!("assessment: {summary}")
            } else {
                format!("finish: {summary}")
            },
            command: FINISH_TOOL.to_string(),
            ..Step::default()
        });
        let start = Instant::now();
        let accepted = self.ui.as_ref().is_some_and(|ui| {
            let mut ui = ui.lock().unwrap_or_else(|e| e.into_inner());
            if assessment {
                ui.assessment(&summary)
            } else {
                ui.finish(&summary)
            }
        });
        let obs = if accepted {
            let output = if assessment {
                "Give your numbered recommendations now, then stop. The session will stay open in Ready to decide after your reply. Do not implement recommendations or create tasks without approval."
            } else {
                "The session is marked finished; it closes after this turn. Give your closing reply now: what was done and where it landed. The owner can reopen it by writing again."
            };
            Observation {
                output: output.to_string(),
                duration: start.elapsed(),
                ..Observation::default()
            }
        } else {
            Observation {
                output: "There is no session to finish here. Just give your closing reply."
                    .to_string(),
                exit_code: 1,
                duration: start.elapsed(),
                ..Observation::default()
            }
        };
        self.emit_observation(&format!("{FINISH_TOOL} tool"), &obs);
        ToolOutcome::clean(format_observation(&obs, self.cfg.output_limit))
    }

    /// The `terminal` tool: the agent types into, reads, or presses a key
    /// in the session's shared terminal ([`crate::shell`]), the one the
    /// owner types into as well.
    ///
    /// What is typed is held to the rules a `bash` command is: the
    /// session's deny rules and [`Agent::command_gates`], whatever is in
    /// front of the shell. A prompt that hides what is typed is the
    /// owner's: the agent is refused there, so a password is never the
    /// agent's to type or to guess.
    fn run_terminal_tool(&mut self, cancel: &CancelToken, arguments: &str) -> ToolOutcome {
        let args: Value = serde_json::from_str(arguments).unwrap_or(Value::Null);
        let field = |name: &str| -> String {
            args.get(name)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string()
        };
        let action = field("action").trim().to_ascii_lowercase();
        let text = field("text");
        let text = text.trim_end_matches(['\r', '\n']);
        let key = field("key").trim().to_ascii_lowercase();
        let shown = match action.as_str() {
            "type" if text.trim().is_empty() => {
                return self.tool_error(
                    "terminal: type needs `text`, the line to type (Enter is pressed after it)"
                        .to_string(),
                );
            }
            "type" if text.len() > TERMINAL_TEXT_LIMIT => {
                return self.tool_error(format!(
                    "terminal: {} bytes is too much to type at once (at most {TERMINAL_TEXT_LIMIT}); put it in a file and run that",
                    text.len()
                ));
            }
            "type" if text.contains(['\n', '\r']) => {
                return self.tool_error(
                    "terminal: type takes one line; send the next line in another call once this one has come to rest"
                        .to_string(),
                );
            }
            "type" => format!("type {text}"),
            "read" => "read".to_string(),
            "key" if crate::shell::key_bytes(&key).is_none() => {
                return self.tool_error(format!(
                    "terminal: {key:?} is not a key; use enter, tab, esc, up, down, left, right, backspace, space or ctrl+<letter>"
                ));
            }
            "key" => format!("key {key}"),
            _ => {
                return self.tool_error(
                    "terminal: `action` must be type, read or key (a JSON object with a string action)"
                        .to_string(),
                );
            }
        };
        let wait = args
            .get("wait")
            .and_then(Value::as_u64)
            .map(Duration::from_secs)
            .unwrap_or(TERMINAL_WAIT)
            .min(TERMINAL_WAIT_LIMIT);
        let Some(ui) = self.ui.clone() else {
            return self.tool_error("terminal: nobody is there to share one with".to_string());
        };
        self.result.steps += 1;
        self.emit(Step {
            kind: StepKind::Terminal,
            content: shown.clone(),
            command: shown.clone(),
            title: parse_title(arguments),
            ..Step::default()
        });
        let start = Instant::now();
        // What is typed is a command, or an answer to a program: either
        // way it is held to what a bash command is. A deny rule the owner
        // wrote for bash holds here too, under its own name.
        if action == "type"
            && let Some(rule) = self
                .permissions
                .denies_any("bash", &[text.to_string()])
                .map(Rule::pattern)
        {
            let obs = Observation {
                output: format!(
                    "terminal: refused by permission rule `deny {rule}`. The user forbids this for the session; typing it into the terminal is the same thing another way."
                ),
                exit_code: 126,
                duration: start.elapsed(),
                ..Observation::default()
            };
            self.emit(Step {
                kind: StepKind::Error,
                content: obs.output.clone(),
                command: shown.clone(),
                ..Step::default()
            });
            self.emit_observation(&format!("{TERMINAL_TOOL} {shown}"), &obs);
            return ToolOutcome::clean(format_observation(&obs, self.cfg.output_limit));
        }
        if action == "type"
            && let Some(obs) = self.command_gates(text)
        {
            return ToolOutcome::clean(format_observation(&obs, self.cfg.output_limit));
        }
        let shell = ui.lock().unwrap_or_else(|e| e.into_inner()).shell();
        let obs = match shell {
            Err(why) => Observation {
                output: format!("terminal: {why}"),
                exit_code: 1,
                duration: start.elapsed(),
                ..Observation::default()
            },
            Ok(shell) => {
                // A shell this call started is typed into once its prompt
                // is up; one at rest costs no wait.
                if action != "read" && shell.at_prompt() {
                    shell.ready(TERMINAL_READY, &|| cancel.is_cancelled());
                }
                let from = match action.as_str() {
                    "read" => self.terminal_read.min(shell.at()),
                    _ => shell.at(),
                };
                let typed = match action.as_str() {
                    "read" => Ok(()),
                    // A prompt that hides what is typed asks for a secret.
                    _ if shell.status().hidden && key != "ctrl+c" && key != "ctrl+d" => Err(
                        "the program in front reads without showing what is typed: it asks for a password or a code. That is the owner's to type, not yours. Hand it over with owner_step, or press ctrl+c to stop the program."
                            .to_string(),
                    ),
                    "type" => {
                        let mut bytes = text.as_bytes().to_vec();
                        bytes.push(b'\r');
                        // What the owner's card names: the line that
                        // started the program, not an answer typed to it.
                        if shell.at_prompt() {
                            self.terminal_typed = one_line(text, 200);
                        }
                        shell.write(&bytes)
                    }
                    _ => shell.write(&crate::shell::key_bytes(&key).unwrap_or_default()),
                };
                match typed {
                    Err(why) => Observation {
                        output: format!("terminal: {why}"),
                        exit_code: 1,
                        duration: start.elapsed(),
                        ..Observation::default()
                    },
                    Ok(()) => {
                        let settled = if action == "read" {
                            shell.look(from)
                        } else {
                            let _typing = shell.agent_typing();
                            shell.settle(from, wait, &|| cancel.is_cancelled())
                        };
                        self.terminal_read = settled.at;
                        Observation {
                            output: terminal_report(&settled),
                            duration: start.elapsed(),
                            ..Observation::default()
                        }
                    }
                }
            }
        };
        self.emit_observation(&format!("{TERMINAL_TOOL} {shown}"), &obs);
        ToolOutcome::clean(format_observation(&obs, self.cfg.output_limit))
    }

    /// The `owner_step` tool: the owner gets a card that says it is their
    /// turn and the agent waits, through the session's [`Ui`], until they
    /// say it is done or that they cannot, or until the program in front
    /// of the shared terminal has ended. What the terminal printed
    /// meanwhile comes back with the answer, and a step the owner did is
    /// ticked in the plan for them.
    fn run_owner_step_tool(&mut self, cancel: &CancelToken, arguments: &str) -> ToolOutcome {
        let args: Value = serde_json::from_str(arguments).unwrap_or(Value::Null);
        let field = |name: &str| -> String {
            args.get(name)
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or_default()
                .to_string()
        };
        let step = one_line(&field("step"), 200);
        let why = field("why");
        if step.is_empty() || why.is_empty() {
            return self.tool_error(
                "owner_step: arguments must be a JSON object with a string step and a string why"
                    .to_string(),
            );
        }
        let until = field("until").to_ascii_lowercase();
        if !matches!(until.as_str(), "" | "program" | "done") {
            return self.tool_error(format!(
                "owner_step: until {until:?} is not one of program, done"
            ));
        }
        let Some(ui) = self.ui.clone() else {
            return self.tool_error("owner_step: nobody is there to hand it to".to_string());
        };
        self.result.steps += 1;
        self.emit(Step {
            kind: StepKind::Note,
            content: format!("owner step: {step}"),
            command: OWNER_STEP_TOOL.to_string(),
            ..Step::default()
        });
        let start = Instant::now();
        // The shell as it stands: an open one says whether a program waits
        // in front of it. None is started for the card's sake.
        let shell = ui
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .open_shell()
            .filter(|sh| sh.is_open());
        let in_front = shell
            .as_ref()
            .map(|sh| sh.status().front)
            .unwrap_or_default();
        if until == "program" && in_front.is_empty() {
            let obs = Observation {
                output: "owner_step: until program needs a program waiting in the shared terminal, and none is in front of the shell. Start it with the terminal tool first, or use until done.".to_string(),
                exit_code: 1,
                duration: start.elapsed(),
                ..Observation::default()
            };
            self.emit_observation(&format!("{OWNER_STEP_TOOL} tool"), &obs);
            return ToolOutcome::clean(format_observation(&obs, self.cfg.output_limit));
        }
        let until_program = until != "done" && !in_front.is_empty();
        // The step's place in the plan; a plan that does not hold it yet
        // gets it, as the step being done now.
        let at = self.plan_place(&step);
        let request = OwnerStep {
            step: step.clone(),
            why,
            command: self.terminal_typed.clone(),
            until_program,
            n: at + 1,
            of: self.last_plan.len(),
        };
        let from = shell.as_ref().map(|sh| sh.at()).unwrap_or_default();
        let answer = ui
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .owner_step(&request);
        let printed = match &shell {
            Some(sh) => {
                let settled = sh.settle(from, Duration::from_secs(2), &|| cancel.is_cancelled());
                self.terminal_read = settled.at;
                terminal_report(&settled)
            }
            None => String::new(),
        };
        let (said, exit_code) = match &answer {
            Some(StepAnswer::Done) => (
                "The owner says the step is done. Check that it worked before you go on.".to_string(),
                0,
            ),
            Some(StepAnswer::ProgramEnded) => (
                "The program in front of the shared terminal ended. Read what it printed and check that the step worked before you go on.".to_string(),
                0,
            ),
            Some(StepAnswer::Cant(reason)) if reason.trim().is_empty() => (
                "The owner cannot do this step. Do not hand it over again: find another way, or stop and say what is missing.".to_string(),
                1,
            ),
            Some(StepAnswer::Cant(reason)) => (
                format!(
                    "The owner cannot do this step: {}. Do not hand it over again: find another way, or stop and say what is missing.",
                    reason.trim()
                ),
                1,
            ),
            None => (
                "The owner did not answer (the session was stopped). The step is not done.".to_string(),
                1,
            ),
        };
        if matches!(answer, Some(StepAnswer::Done | StepAnswer::ProgramEnded)) {
            self.tick_plan(at);
        }
        let obs = Observation {
            output: if printed.is_empty() {
                said
            } else {
                format!("{said}\n\n{printed}")
            },
            exit_code,
            duration: start.elapsed(),
            ..Observation::default()
        };
        self.emit_observation(&format!("{OWNER_STEP_TOOL} tool"), &obs);
        ToolOutcome::clean(format_observation(&obs, self.cfg.output_limit))
    }

    /// Where `step` stands in the plan, by its words; a plan without it
    /// gets it at the end, as the owner's and being done now, and the
    /// owner sees the list with it.
    fn plan_place(&mut self, step: &str) -> usize {
        let same = |a: &str| a.trim().eq_ignore_ascii_case(step.trim());
        let found = self
            .last_plan
            .iter()
            .position(|item| same(&item.text) && item.status != "done")
            .or_else(|| self.last_plan.iter().position(|item| same(&item.text)));
        let at = match found {
            Some(at) => at,
            None => {
                self.last_plan.push(PlanItem {
                    text: step.to_string(),
                    status: "doing".to_string(),
                    owner: true,
                });
                self.last_plan.len() - 1
            }
        };
        let item = &mut self.last_plan[at];
        if !item.owner || item.status != "doing" {
            item.owner = true;
            item.status = "doing".to_string();
        } else if found.is_some() {
            return at;
        }
        self.show_plan();
        at
    }

    /// Ticks the plan's step `at` for the owner who did it.
    fn tick_plan(&mut self, at: usize) {
        if let Some(item) = self.last_plan.get_mut(at)
            && item.status != "done"
        {
            item.status = "done".to_string();
            self.show_plan();
        }
    }

    /// Records the plan as it stands as a step of its own, the way a
    /// `plan` call of the model's does, so the owner's list follows.
    fn show_plan(&mut self) {
        let content = render_plan(&self.last_plan);
        self.emit(Step {
            kind: StepKind::Plan,
            content: content.clone(),
            command: content,
            ..Step::default()
        });
    }

    /// The `chat` tool: a sub-conversation starts, hears from the model,
    /// or is read, through the session's [`Ui`].
    fn run_chat_tool(&mut self, arguments: &str) -> ToolOutcome {
        let args: Value = serde_json::from_str(arguments).unwrap_or(Value::Null);
        let field = |name: &str| -> String {
            args.get(name)
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or_default()
                .to_string()
        };
        let action = field("action");
        let text = field("text");
        let title = field("title");
        let id = field("id");
        let request = match action.as_str() {
            "start" if !text.is_empty() => ChatRequest::Start { title, text },
            "send" if !id.is_empty() && !text.is_empty() => ChatRequest::Send { id, text },
            "peers" => ChatRequest::Peers,
            "note" if !id.is_empty() && !text.is_empty() => ChatRequest::Note { id, text },
            "note" => return self.tool_error("chat: note needs a peer id and text".to_string()),
            "read" => ChatRequest::Read { id },
            "stop" if !id.is_empty() => ChatRequest::Stop { id },
            "stop" => {
                return self.tool_error("chat: stop needs id, the sub-session to stop".to_string());
            }
            "start" => {
                return self.tool_error(
                    "chat: start needs text, the sub-session's full brief".to_string(),
                );
            }
            "send" => {
                return self.tool_error(
                    "chat: send needs id (the sub-session) and text (the message)".to_string(),
                );
            }
            _ => {
                return self.tool_error(
                    "chat: action must be start, send, read, stop, peers or note (a JSON object with a string action)"
                        .to_string(),
                );
            }
        };
        let line = match &request {
            ChatRequest::Start { title, text } => format!(
                "chat start: {}",
                if title.is_empty() {
                    text.lines().next().unwrap_or("")
                } else {
                    title
                }
            ),
            ChatRequest::Send { id, text } => {
                format!("chat send {id}: {}", text.lines().next().unwrap_or(""))
            }
            ChatRequest::Peers => "chat peers".to_string(),
            ChatRequest::Note { id, text } => {
                format!("chat note {id}: {}", text.lines().next().unwrap_or(""))
            }
            ChatRequest::Read { id } if id.is_empty() => "chat read".to_string(),
            ChatRequest::Read { id } => format!("chat read {id}"),
            ChatRequest::Stop { id } => format!("chat stop {id}"),
        };
        self.result.steps += 1;
        self.emit(Step {
            kind: StepKind::Note,
            content: line,
            command: CHAT_TOOL.to_string(),
            ..Step::default()
        });
        let start = Instant::now();
        let answer = self
            .ui
            .as_ref()
            .and_then(|ui| ui.lock().unwrap_or_else(|e| e.into_inner()).chat(&request));
        let obs = match answer {
            Some(Ok(output)) => Observation {
                output,
                duration: start.elapsed(),
                ..Observation::default()
            },
            Some(Err(why)) => Observation {
                output: format!("chat: {why}"),
                exit_code: 1,
                duration: start.elapsed(),
                ..Observation::default()
            },
            None => Observation {
                output: "There are no sub-sessions to have here: do the work yourself, or use the subagent tool for a helper.".to_string(),
                exit_code: 1,
                duration: start.elapsed(),
                ..Observation::default()
            },
        };
        self.emit_observation(&format!("{CHAT_TOOL} tool"), &obs);
        ToolOutcome::clean(format_observation(&obs, self.cfg.output_limit))
    }

    /// The `access` tool: the arguments are checked here, the asking and
    /// the waiting are the [`Ui`]'s.
    fn run_access_tool(&mut self, arguments: &str) -> ToolOutcome {
        let args: Value = serde_json::from_str(arguments).unwrap_or(Value::Null);
        let field = |name: &str| -> String {
            args.get(name)
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or_default()
                .to_string()
        };
        let Some(what) = crate::access::What::parse(&field("what")) else {
            return self.tool_error(
                "access: `what` must be folder or 1password (a JSON object with a string what)"
                    .to_string(),
            );
        };
        let path = field("path");
        if what == crate::access::What::Folder && path.is_empty() {
            return self.tool_error(
                "access: a folder ask needs `path`, the file or folder that was refused"
                    .to_string(),
            );
        }
        let why = one_line(&field("why"), 300);
        if why.is_empty() {
            return self.tool_error(
                "access: `why` is needed, one line the owner reads on the card".to_string(),
            );
        }
        let request = crate::access::AccessRequest { what, path, why };
        self.result.steps += 1;
        self.emit(Step {
            kind: StepKind::Note,
            content: match what {
                crate::access::What::Folder => {
                    format!("access folder {}: {}", request.path, request.why)
                }
                crate::access::What::OnePassword => format!("access 1password: {}", request.why),
            },
            command: ACCESS_TOOL.to_string(),
            ..Step::default()
        });
        let start = Instant::now();
        let answer = self.ui.as_ref().and_then(|ui| {
            ui.lock()
                .unwrap_or_else(|e| e.into_inner())
                .access(&request)
        });
        let obs = match answer {
            Some(Ok(output)) => Observation {
                output,
                duration: start.elapsed(),
                ..Observation::default()
            },
            Some(Err(why)) => Observation {
                output: why,
                exit_code: 1,
                duration: start.elapsed(),
                ..Observation::default()
            },
            None => Observation {
                output: "Nobody can be asked for access here. Say what you could not reach and why, and go on with the rest.".to_string(),
                exit_code: 1,
                duration: start.elapsed(),
                ..Observation::default()
            },
        };
        self.emit_observation(&format!("{ACCESS_TOOL} tool"), &obs);
        ToolOutcome::clean(format_observation(&obs, self.cfg.output_limit))
    }

    /// The `computer` tool: one action on the owner's screen (ADR-048,
    /// `docs/design/computer-use.md` section 4). The deny rules and the
    /// owner's pre-tool hooks ran already ([`Agent::gates`]). Here, in
    /// order: the arguments; the owner's switches, the helper, its grants
    /// and its consent, and where the action would land
    /// ([`ComputerDesk::prepare`]); the deny rules once more, now that the
    /// app is known; the owner's approval; the action. Every outcome
    /// leaves one step and one `computer.action` event.
    fn run_computer_tool(&mut self, cancel: &CancelToken, arguments: &str) -> ToolOutcome {
        let action = match ComputerAction::parse(arguments) {
            Ok(action) => action,
            Err(e) => return self.tool_error(format!("{COMPUTER_TOOL}: {e}")),
        };
        if !self.offers_question() || self.cfg.read_only || self.locked_down() {
            return self.tool_error(format!(
                "{COMPUTER_TOOL}: not offered in this session: it is read-only, in lockdown, or has nobody to ask"
            ));
        }
        let Some(mut desk) = self.computer.take() else {
            return self.tool_error(format!("{COMPUTER_TOOL}: not offered in this session"));
        };
        let outcome = self.computer_action(cancel, &mut desk, &action);
        self.computer = Some(desk);
        outcome
    }

    fn computer_action(
        &mut self,
        cancel: &CancelToken,
        desk: &mut ComputerDesk,
        action: &ComputerAction,
    ) -> ToolOutcome {
        let start = Instant::now();
        // A deny rule that names the action as the model wrote it refuses
        // before anything is started or asked.
        let written = Planned {
            subject: computer_subject_of_action(action),
            command: action.line(),
            summary: action.line(),
            ..Planned::default()
        };
        if let Some(rule) = self.computer_denied(std::slice::from_ref(&written.subject)) {
            return self.computer_not_done(desk, action, &written, NotDone::by_rule(&rule), start);
        }
        let stop = cancel.clone();
        let plan = match desk.prepare(action, &move || stop.is_cancelled()) {
            Ok(plan) => plan,
            Err(refused) => {
                let (refusal, plan) = *refused;
                return self.computer_not_done(
                    desk,
                    action,
                    &plan,
                    NotDone::refused(&refusal.code, &refusal.message),
                    start,
                );
            }
        };
        // Now that the app is known, by its bundle id and by its name: a
        // rule may name either, in any case.
        let mut subjects = vec![plan.subject.clone(), written.subject.clone()];
        if !plan.app_name.is_empty() {
            subjects.push(format!("{}:{}", action.kind(), plan.app_name));
        }
        if let Some(rule) = self.computer_denied(&subjects) {
            return self.computer_not_done(desk, action, &plan, NotDone::by_rule(&rule), start);
        }
        let allowed_by = if self.computer_rule_allows(&plan.subject) {
            "rule"
        } else if plan.mode == hive_store::ComputerUse::On {
            "on"
        } else {
            let Some(ui) = self.ui.clone() else {
                return self.computer_not_done(
                    desk,
                    action,
                    &plan,
                    NotDone::refused(
                        "failed",
                        "nobody is there to approve it, and computer use is set to ask",
                    ),
                    start,
                );
            };
            let always = always_rule(&plan.subject);
            let req = ApprovalRequest {
                tool: COMPUTER_TOOL.to_string(),
                summary: plan.summary.clone(),
                detail: plan.detail.clone(),
                reason: if plan.note.is_empty() {
                    "Computer use is set to ask, so every action waits for you.".to_string()
                } else {
                    format!(
                        "Computer use is set to ask, so every action waits for you. {}",
                        plan.note
                    )
                },
                always: always.clone(),
                image: plan.image.clone(),
                mark: plan.mark,
                app_name: plan.app_name.clone(),
                must_ask: true,
            };
            let decision = ui.lock().unwrap_or_else(|e| e.into_inner()).approve(&req);
            match decision {
                Approval::Allow => {}
                Approval::Always => {
                    if let Ok(rule) = Rule::parse(true, &always, permissions::Source::Session) {
                        self.emit(Step {
                            kind: StepKind::Note,
                            content: format!(
                                "permission: allow {} for the rest of the session",
                                rule.pattern()
                            ),
                            command: plan.summary.clone(),
                            ..Step::default()
                        });
                        self.permissions.push(rule);
                    }
                }
                Approval::Deny(why) => {
                    let why = why.trim();
                    let (step, told) = if why.is_empty() {
                        (
                            "denied by the owner".to_string(),
                            format!(
                                "{COMPUTER_TOOL}: declined by the user. Do not do the same thing another way; ask them or move on."
                            ),
                        )
                    } else {
                        (
                            format!("denied by the owner: {why}"),
                            format!(
                                "{COMPUTER_TOOL}: declined by the user: {why}. Follow that instead of doing the same thing another way."
                            ),
                        )
                    };
                    return self.computer_not_done(
                        desk,
                        action,
                        &plan,
                        NotDone {
                            allowed_by: "",
                            outcome: "denied",
                            code: String::new(),
                            step,
                            told,
                            exit_code: 126,
                        },
                        start,
                    );
                }
            }
            "approval"
        };
        if cancel.is_cancelled() {
            return self.computer_not_done(
                desk,
                action,
                &plan,
                NotDone {
                    allowed_by,
                    ..NotDone::refused("cancelled", "the turn was stopped before it ran")
                },
                start,
            );
        }
        let acting = Instant::now();
        let stop = cancel.clone();
        match desk.perform(action, &plan, &move || stop.is_cancelled()) {
            Ok(done) => {
                let recorded = desk.record(action, &plan, allowed_by, "ok", "", done.shot.as_ref());
                self.computer_unrecorded(recorded);
                self.emit(Step {
                    kind: StepKind::Computer,
                    content: done.text.clone(),
                    command: plan.command.clone(),
                    exit_code: Some(0),
                    duration_ms: acting.elapsed().as_millis() as i64,
                    image: done
                        .shot
                        .as_ref()
                        .map(|s| s.file.clone())
                        .unwrap_or_default(),
                    ..Step::default()
                });
                let obs = Observation {
                    output: done.text,
                    duration: acting.elapsed(),
                    ..Observation::default()
                };
                let mut outcome =
                    ToolOutcome::clean(format_observation(&obs, self.cfg.output_limit));
                outcome.images = done.picture.into_iter().collect();
                outcome
            }
            Err(refusal) => self.computer_not_done(
                desk,
                action,
                &plan,
                NotDone {
                    allowed_by,
                    ..NotDone::refused(&refusal.code, &refusal.message)
                },
                acting,
            ),
        }
    }

    /// Whether a rule the owner added in this session lets the action run
    /// without a card: **Always** on an earlier card. Only a rule that
    /// names the tool and the action in full counts
    /// (`computer(screenshot)`, `computer(click:com.apple.Safari)`):
    /// `computer` as a whole, a pattern with a wildcard, and a rule from
    /// a flag or a setting never stand in for the owner's answer.
    fn computer_rule_allows(&self, subject: &str) -> bool {
        self.computer_denied(&[subject.to_string()]).is_none()
            && self.permissions.iter().any(|r| {
                r.allow
                    && r.source == permissions::Source::Session
                    && r.kind == COMPUTER_TOOL
                    && r.filter.as_deref() == Some(subject)
                    && !subject.contains(['*', '?'])
            })
    }

    /// The deny rule that refuses a `computer` action, as its pattern.
    /// Matched without regard to case, as bundle ids are, against every
    /// way the action can be named: `type:com.apple.Safari` and
    /// `type:Safari`.
    fn computer_denied(&self, subjects: &[String]) -> Option<String> {
        self.permissions
            .iter()
            .find(|r| {
                !r.allow
                    && permissions::glob(&r.kind, COMPUTER_TOOL)
                    && match &r.filter {
                        None => true,
                        Some(filter) => {
                            let filter = filter.trim().to_lowercase();
                            subjects
                                .iter()
                                .any(|s| permissions::glob(&filter, &s.trim().to_lowercase()))
                        }
                    }
            })
            .map(Rule::pattern)
    }

    /// One of the owner's pre-tool hooks blocked a `computer` call: the
    /// hook's refusal is the step, and the action still gets its event.
    fn computer_blocked_by_hook(&mut self, arguments: &str) {
        let (Some(desk), Ok(action)) = (&self.computer, ComputerAction::parse(arguments)) else {
            return;
        };
        if !desk.was_offered() {
            return;
        }
        let written = Planned {
            subject: computer_subject_of_action(&action),
            command: action.line(),
            summary: action.line(),
            ..Planned::default()
        };
        let recorded = desk.record(&action, &written, "", "denied", BLOCKED_BY_HOOK, None);
        self.computer_unrecorded(recorded);
    }

    /// Says so in the transcript when an action's event could not be
    /// written: the owner's record of it is then this session's steps alone.
    fn computer_unrecorded(&mut self, recorded: std::result::Result<(), String>) {
        if let Err(e) = recorded {
            self.emit(Step {
                kind: StepKind::Note,
                content: format!("the computer.action event of the next step was not written: {e}"),
                ..Step::default()
            });
        }
    }

    /// The step, the event and the model's result of a `computer` action
    /// that did not happen.
    fn computer_not_done(
        &mut self,
        desk: &ComputerDesk,
        action: &ComputerAction,
        plan: &Planned,
        why: NotDone,
        since: Instant,
    ) -> ToolOutcome {
        let recorded = desk.record(action, plan, why.allowed_by, why.outcome, &why.code, None);
        self.computer_unrecorded(recorded);
        self.emit(Step {
            kind: StepKind::Computer,
            content: why.step,
            command: plan.command.clone(),
            exit_code: Some(why.exit_code),
            duration_ms: since.elapsed().as_millis() as i64,
            ..Step::default()
        });
        let obs = Observation {
            output: why.told,
            exit_code: why.exit_code,
            duration: since.elapsed(),
            ..Observation::default()
        };
        ToolOutcome::clean(format_observation(&obs, self.cfg.output_limit))
    }

    /// One `browser` call: a page of the session's browser opened, read or
    /// acted on. A web site (anything not on this machine) is the owner's
    /// to allow, once per site; everything else runs as asked. The call is
    /// one step that carries its own result.
    fn run_browser_tool(&mut self, cancel: &CancelToken, arguments: &str) -> ToolOutcome {
        let action = match BrowserAction::parse(arguments) {
            Ok(a) => a,
            Err(e) => return self.tool_error(format!("{BROWSER_TOOL}: {e}")),
        };
        let mut shown = action.shown();
        let title = parse_title(arguments);
        self.result.steps += 1;
        let start = Instant::now();
        let Some(ui) = self.ui.clone() else {
            return self.browser_done(
                &shown,
                &title,
                start,
                Err("there is no browser here".to_string()),
            );
        };
        if action == BrowserAction::Close {
            let ran = ui.lock().unwrap_or_else(|e| e.into_inner()).browser_close();
            let text = if ran {
                "The browser is closed. What it was signed in to is kept for this session."
            } else {
                "No browser was open."
            };
            return self.browser_done(
                &shown,
                &title,
                start,
                Ok(crate::browser::Done {
                    text: text.to_string(),
                    ..Default::default()
                }),
            );
        }
        // Where an `open` goes is settled before a browser starts for it.
        let mut allow: Option<String> = None;
        if let BrowserAction::Open { url } = &action {
            let site = match crate::browser::destination(url) {
                Ok((address, site)) => {
                    // The line names the address the browser goes to
                    // (`localhost:3000` is `http://localhost:3000/`): the
                    // owner reads where it went, and the console opens its
                    // Browser tab from it.
                    shown = format!("open {address}");
                    site
                }
                Err(e) => return self.browser_done(&shown, &title, start, Err(e)),
            };
            if let Some(site) = site {
                if self.locked_down() {
                    let why = hive_browser::guard::Refusal::Lockdown(site).words();
                    return self.browser_done(&shown, &title, start, Err(why));
                }
                let known = ui
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .browser_allows(&site);
                if !known
                    && let Some(declined) = self.approval(
                        BROWSER_TOOL,
                        &shown,
                        "",
                        &format!("opens the web site {site} in the session's browser"),
                    )
                {
                    self.emit(Step {
                        kind: StepKind::Browser,
                        content: declined.output.clone(),
                        command: shown.clone(),
                        title: title.clone(),
                        exit_code: Some(declined.exit_code),
                        duration_ms: start.elapsed().as_millis() as i64,
                        ..Step::default()
                    });
                    return ToolOutcome::clean(format_observation(
                        &declined,
                        self.cfg.output_limit,
                    ));
                }
                allow = Some(site);
            }
        }
        if cancel.is_cancelled() {
            return self.browser_done(
                &shown,
                &title,
                start,
                Err("the turn was stopped before it ran".to_string()),
            );
        }
        let browser = {
            let mut ui = ui.lock().unwrap_or_else(|e| e.into_inner());
            match &action {
                // Only `open` starts a browser: there is nothing to read
                // or click on before a page is open.
                BrowserAction::Open { .. } => ui.browser_open(),
                _ => ui.browser_running().ok_or_else(|| {
                    "no page is open in this session's browser: open one first (action open, with url)".to_string()
                }),
            }
        };
        let browser = match browser {
            Ok(b) => b,
            Err(e) => return self.browser_done(&shown, &title, start, Err(e)),
        };
        if let Some(site) = allow {
            browser.allow_host(&site);
        }
        let artifacts = artifacts_root(&self.cfg.env);
        let stop = cancel.clone();
        let done = crate::browser::perform(&action, &browser, artifacts.as_deref(), &move || {
            stop.is_cancelled()
        });
        self.browser_done(&shown, &title, start, done)
    }

    /// The step of a `browser` call and what the model reads back; a
    /// picture goes to the model after the reply's results.
    fn browser_done(
        &mut self,
        shown: &str,
        title: &str,
        start: Instant,
        done: std::result::Result<crate::browser::Done, String>,
    ) -> ToolOutcome {
        let (text, exit_code, image, picture) = match done {
            Ok(done) => (done.text, 0, done.image, done.picture),
            Err(why) => (why, BROWSER_FAILED_EXIT, String::new(), None),
        };
        self.emit(Step {
            kind: StepKind::Browser,
            content: stored_observation(&text, self.cfg.output_limit),
            command: shown.to_string(),
            title: title.to_string(),
            exit_code: Some(exit_code),
            duration_ms: start.elapsed().as_millis() as i64,
            image,
            ..Step::default()
        });
        self.pending_pictures.extend(picture);
        let obs = Observation {
            output: text,
            exit_code,
            duration: start.elapsed(),
            ..Observation::default()
        };
        ToolOutcome::clean(format_observation(&obs, self.cfg.output_limit))
    }

    /// Shows a call that changes things to the session's [`Ui`] when there
    /// is one. Some(observation) is the declined call's result; the call
    /// does not run.
    fn approval(
        &mut self,
        tool: &str,
        summary: &str,
        detail: &str,
        reason: &str,
    ) -> Option<Observation> {
        self.approval_with(tool, summary, detail, reason, false)
    }

    /// [`Agent::approval`]; `must_ask` makes it the owner's own question:
    /// no allow rule and no Auto answers it.
    fn approval_with(
        &mut self,
        tool: &str,
        summary: &str,
        detail: &str,
        reason: &str,
        must_ask: bool,
    ) -> Option<Observation> {
        let ui = self.ui.clone()?;
        let subjects = if self.current_subjects.is_empty() {
            vec![summary.to_string()]
        } else {
            self.current_subjects.clone()
        };
        if !must_ask && self.permissions.allows_all(tool, &subjects) {
            return None;
        }
        let always = permissions::always_pattern(tool, &subjects[0]);
        let req = ApprovalRequest {
            tool: tool.to_string(),
            summary: summary.to_string(),
            detail: detail.to_string(),
            reason: reason.to_string(),
            always: always.clone(),
            must_ask,
            ..ApprovalRequest::default()
        };
        let start = Instant::now();
        let decision = ui.lock().unwrap_or_else(|e| e.into_inner()).approve(&req);
        match decision {
            Approval::Allow => None,
            // The owner's own question is asked again next time: an
            // "always" yes lets this one call through and adds no rule.
            Approval::Always if must_ask => None,
            Approval::Always => {
                if let Ok(rule) = Rule::parse(true, &always, permissions::Source::Session) {
                    self.emit(Step {
                        kind: StepKind::Note,
                        content: format!(
                            "permission: allow {} for the rest of the session",
                            rule.pattern()
                        ),
                        command: summary.to_string(),
                        ..Step::default()
                    });
                    self.permissions.push(rule);
                }
                None
            }
            Approval::Deny(why) => {
                let why = why.trim();
                let output = if why.is_empty() {
                    format!(
                        "{tool}: declined by the user. Do not do the same thing another way; ask them or move on."
                    )
                } else {
                    format!(
                        "{tool}: declined by the user: {why}. Follow that instead of doing the same thing another way."
                    )
                };
                self.emit(Step {
                    kind: StepKind::Note,
                    content: output.clone(),
                    command: summary.to_string(),
                    ..Step::default()
                });
                Some(Observation {
                    output,
                    exit_code: 126,
                    duration: start.elapsed(),
                    ..Observation::default()
                })
            }
        }
    }

    /// The `skill` tool: the instructions of one skill, or one of its files.
    /// The `memory` tool: remember, forget or list what this project (or
    /// the user) keeps across runs.
    fn run_memory_tool(&mut self, arguments: &str) -> ToolOutcome {
        let action = match MemoryAction::parse(arguments) {
            Ok(a) => a,
            Err(e) => return self.tool_error(format!("memory: {e}")),
        };
        let Some(memory) = self.memory.clone() else {
            return self.tool_error("memory is off".to_string());
        };
        self.result.steps += 1;
        let spec = action.spec();
        self.emit(Step {
            kind: StepKind::Memory,
            content: spec.clone(),
            command: spec,
            ..Step::default()
        });
        let start = Instant::now();
        let outcome = match &action {
            // A Work session hears which of its shelves took the fact, in
            // its own words; every other run hears what it always did.
            MemoryAction::Remember { scope, text } => memory.remember(*scope, text).map(|c| {
                let kept = plural(c.count, "memory", "memories");
                let file = memory.shown_path(c.scope);
                if memory.is_work() {
                    format!(
                        "remembered for {} ({kept} in {file}); later sessions read it when they start",
                        memory.whom(c.scope)
                    )
                } else {
                    format!(
                        "remembered for the {} ({kept} in {file}); later runs here recall relevant or recent facts",
                        c.scope.as_str()
                    )
                }
            }),
            MemoryAction::Forget { scope, text } => memory.forget(*scope, text).map(|c| {
                let left = plural(c.count, "memory", "memories");
                let file = memory.shown_path(c.scope);
                if memory.is_work() {
                    format!(
                        "forgotten from what is kept for {} ({left} left in {file})",
                        memory.whom(c.scope)
                    )
                } else {
                    format!("forgotten from the {} ({left} left in {file})", c.scope.as_str())
                }
            }),
            MemoryAction::List => Ok(memory.list()),
        };
        let obs = match outcome {
            Ok(text) => Observation {
                output: text,
                duration: start.elapsed(),
                ..Observation::default()
            },
            Err(text) => action_error(text, start, 1),
        };
        self.emit_observation("memory tool", &obs);
        ToolOutcome::clean(format_observation(&obs, self.cfg.output_limit))
    }

    /// The `task` tool: file work on Hive's board, list a project's tasks
    /// or read one. A `create` changes the board, so an interactive
    /// session shows it to the person at the keyboard first, and a
    /// read-only run refuses it (list and show stay).
    fn run_task_tool(&mut self, arguments: &str) -> ToolOutcome {
        let action = match TaskAction::parse(arguments) {
            Ok(a) => a,
            Err(e) => return self.tool_error(format!("task: {e}")),
        };
        let Some(desk) = self.tasks.clone() else {
            return self.tool_error("task: this run has no board to file on".to_string());
        };
        self.result.steps += 1;
        let spec = action.spec();
        self.emit(Step {
            kind: StepKind::Task,
            content: spec.clone(),
            command: spec.clone(),
            ..Step::default()
        });
        let start = Instant::now();
        if action.changes() {
            if self.cfg.read_only {
                let obs = action_error(
                    "task: a read-only run files nothing; list and show still work".to_string(),
                    start,
                    1,
                );
                self.emit_observation("task tool", &obs);
                return ToolOutcome::clean(format_observation(&obs, self.cfg.output_limit));
            }
            let detail = match &action {
                TaskAction::Create {
                    project,
                    title,
                    brief,
                    priority,
                } => format!(
                    "project: {}\npriority: {priority}\ntitle: {title}\n\n{brief}",
                    if project.is_empty() {
                        desk.project()
                    } else {
                        project
                    }
                ),
                _ => String::new(),
            };
            if let Some(declined) = self.approval(
                TASK_TOOL,
                &spec,
                &detail,
                "files a task on the board for the project's lead to plan",
            ) {
                self.emit_observation("task tool", &declined);
                return ToolOutcome::clean(format_observation(&declined, self.cfg.output_limit));
            }
        }
        let obs = match desk.run(&action) {
            Ok(text) => Observation {
                output: text,
                duration: start.elapsed(),
                ..Observation::default()
            },
            Err(text) => action_error(format!("task: {text}"), start, 1),
        };
        self.emit_observation("task tool", &obs);
        ToolOutcome::clean(format_observation(&obs, self.cfg.output_limit))
    }

    fn run_artifact_tool(&mut self, arguments: &str) -> ToolOutcome {
        use artifact_tool::Action;
        let action = match serde_json::from_str::<Action>(arguments) {
            Ok(a) => a,
            Err(e) => return self.tool_error(format!("artifact: {e}")),
        };
        let summary = action.summary();
        self.emit(Step {
            kind: StepKind::Artifact,
            content: summary.clone(),
            command: summary.clone(),
            ..Step::default()
        });
        let start = Instant::now();
        let declined = match action {
            Action::List { .. }
            | Action::Get { .. }
            | Action::Paths { .. }
            | Action::ReadFile { .. } => None,
            _ => self.approval(
                ARTIFACT_TOOL,
                &summary,
                arguments,
                "saves to your Artifacts",
            ),
        };
        let obs = declined.unwrap_or_else(|| {
            let desk = self.artifact_desk.as_mut().expect("offered artifact tool");
            match desk.run(action, self.cfg.output_limit) {
                Ok(output) => Observation {
                    output,
                    duration: start.elapsed(),
                    ..Observation::default()
                },
                Err(e) => action_error(format!("artifact: {e:#}"), start, 1),
            }
        });
        self.emit_observation("artifact tool", &obs);
        ToolOutcome::clean(format_observation(&obs, self.cfg.output_limit))
    }

    fn run_automation_tool(&mut self, arguments: &str) -> ToolOutcome {
        let action = match serde_json::from_str::<work_automation::Action>(arguments) {
            Ok(action) => action,
            Err(e) => return self.tool_error(format!("automation: {e}")),
        };
        let summary = action.summary();
        self.result.steps += 1;
        self.emit(Step {
            kind: StepKind::Automation,
            content: summary.clone(),
            command: summary.clone(),
            ..Step::default()
        });
        let start = Instant::now();
        let declined = match action {
            work_automation::Action::List {} => None,
            _ => self.approval(
                AUTOMATION_TOOL,
                &summary,
                arguments,
                "changes scheduled work in this session",
            ),
        };
        let obs = declined.unwrap_or_else(|| {
            let (store, id) = self.automations.as_ref().expect("offered automation tool");
            match action.run(store, id, chrono::Utc::now()) {
                Ok(output) => Observation {
                    output,
                    duration: start.elapsed(),
                    ..Observation::default()
                },
                Err(e) => action_error(format!("automation: {e:#}"), start, 1),
            }
        });
        self.emit_observation("automation tool", &obs);
        ToolOutcome::clean(format_observation(&obs, self.cfg.output_limit))
    }

    fn run_skill_tool(&mut self, arguments: &str) -> ToolOutcome {
        let args: Value = serde_json::from_str(arguments).unwrap_or(Value::Null);
        let name = args
            .get("name")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or_default()
            .to_string();
        if name.is_empty() {
            return self.tool_error(
                "skill: arguments must be a JSON object with a string name".to_string(),
            );
        }
        let file = args
            .get("file")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or_default()
            .to_string();
        self.result.steps += 1;
        let spec = if file.is_empty() {
            name.clone()
        } else {
            format!("{name} {file}")
        };
        self.emit(Step {
            kind: StepKind::Skill,
            content: spec.clone(),
            command: spec,
            ..Step::default()
        });
        let start = Instant::now();
        let obs = match load_skill(&self.skills, &name, &file) {
            Ok(text) => Observation {
                output: text,
                duration: start.elapsed(),
                ..Observation::default()
            },
            Err(text) => action_error(text, start, 1),
        };
        self.emit_observation("skill tool", &obs);
        // A skill is read whole: its body is already capped by the loader.
        let limit = self
            .cfg
            .output_limit
            .max(crate::skills::SKILL_FILE_LIMIT + 1024);
        ToolOutcome::clean(format_observation(&obs, limit))
    }

    /// The `fetch` tool: one web page as text, for the allowed hosts.
    fn run_fetch_tool(&mut self, arguments: &str) -> ToolOutcome {
        let args: Value = serde_json::from_str(arguments).unwrap_or(Value::Null);
        let url = args
            .get("url")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or_default()
            .to_string();
        if url.is_empty() {
            return self.tool_error(
                "fetch: arguments must be a JSON object with a string url".to_string(),
            );
        }
        self.result.steps += 1;
        self.emit(Step {
            kind: StepKind::Fetch,
            content: url.clone(),
            command: url.clone(),
            ..Step::default()
        });
        let start = Instant::now();
        let r = fetch(&url, &self.fetch, FETCH_BYTE_LIMIT, FETCH_TIMEOUT);
        let obs = Observation {
            output: r.output,
            exit_code: r.exit_code,
            duration: start.elapsed(),
            ..Observation::default()
        };
        if r.exit_code == crate::fetch::FETCH_REFUSED_EXIT {
            self.emit(Step {
                kind: StepKind::Error,
                content: obs.output.clone(),
                command: url.clone(),
                ..Step::default()
            });
        }
        self.emit_observation("fetch tool", &obs);
        ToolOutcome::clean(format_observation(&obs, self.cfg.output_limit))
    }

    fn run_web_search_tool(&mut self, arguments: &str) -> ToolOutcome {
        let (query, count) = match crate::search::parse_arguments(arguments) {
            Ok(q) => q,
            Err(e) => return self.tool_error(e),
        };
        self.result.steps += 1;
        self.emit(Step {
            kind: StepKind::Search,
            content: query.clone(),
            command: query.clone(),
            ..Step::default()
        });
        let start = Instant::now();
        let r = self.web_search.search(&query, count, SEARCH_TIMEOUT);
        let obs = Observation {
            output: r.output,
            exit_code: r.exit_code,
            duration: start.elapsed(),
            ..Observation::default()
        };
        self.emit_observation("web_search tool", &obs);
        ToolOutcome::clean(format_observation(&obs, self.cfg.output_limit))
    }

    /// The `subagent` tool: a helper run on a sub-task, sharing this run's
    /// provider, budget, clone, skills, hooks and fetch policy. Its steps
    /// reach this run's sinks one level deeper; its report comes back as
    /// the tool result.
    fn run_subagent(&mut self, cancel: &CancelToken, arguments: &str) -> ToolOutcome {
        let args: Value = serde_json::from_str(arguments).unwrap_or(Value::Null);
        let task = args
            .get("task")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or_default()
            .to_string();
        if task.is_empty() {
            return self.tool_error(
                "subagent: arguments must be a JSON object with a string task".to_string(),
            );
        }
        let wanted = args
            .get("agent")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or_default();
        let custom = if wanted.is_empty() {
            None
        } else {
            match self.agents.iter().find(|a| a.name == wanted).or_else(|| {
                self.agents
                    .iter()
                    .find(|a| a.name.eq_ignore_ascii_case(wanted))
            }) {
                Some(a) => Some(a.clone()),
                None => {
                    let known: Vec<&str> = self.agents.iter().map(|a| a.name.as_str()).collect();
                    return self.tool_error(if known.is_empty() {
                        format!("subagent: there is no custom agent {wanted:?}; leave agent out")
                    } else {
                        format!(
                            "subagent: there is no custom agent {wanted:?}; the agents are {}",
                            known.join(", ")
                        )
                    });
                }
            }
        };
        let requested = args
            .get("max_steps")
            .and_then(Value::as_i64)
            .map_or(SUBAGENT_DEFAULT_STEPS, |n| {
                n.clamp(1, i64::from(i32::MAX)) as i32
            });
        self.result.steps += 1;
        let start = Instant::now();
        let remaining = self.calls_remaining();
        let budget = requested.min(remaining - SUBAGENT_RESERVE);
        let time_left = (!self.cfg.wall_time.is_zero()).then(|| {
            self.cfg
                .wall_time
                .saturating_sub(self.clock_elapsed())
                .saturating_sub(SUBAGENT_TIME_RESERVE)
        });
        let cost_left =
            (self.cfg.max_cost > 0.0).then_some(self.cfg.max_cost - self.result.usage.cost);
        let refusal = if budget < 1 {
            Some(format!(
                "subagent: only {remaining} model calls remain in this run; do the work yourself and finish"
            ))
        } else if let Some(cap) = self.cfg.max_subagents
            && self.result.subagents >= i32::try_from(cap).unwrap_or(i32::MAX)
        {
            Some(format!(
                "subagent: this agent may start at most {cap} helper{}; do the work yourself",
                if cap == 1 { "" } else { "s" }
            ))
        } else if time_left.is_some_and(|t| t < Duration::from_secs(30)) {
            Some("subagent: too little of the run's time budget remains; do the work yourself and finish".to_string())
        } else if cost_left.is_some_and(|c| c <= 0.0) {
            Some("subagent: the run's cost budget is spent; finish now".to_string())
        } else {
            None
        };
        // The agent's own model, when `models.allowed` lets it through;
        // the helper keeps its parent's otherwise, and the step says so.
        let (model, model_note) = match custom.as_ref().and_then(|a| a.model.as_deref()) {
            Some(m) if m != self.cfg.model && model_allowed(&self.cfg.models_allowed, m) => {
                (Some(m.to_string()), format!(" on {m}"))
            }
            Some(m) if m != self.cfg.model => (
                None,
                format!(
                    " (model {m} is not in models.allowed; keeping {})",
                    self.cfg.model
                ),
            ),
            _ => (None, String::new()),
        };
        let budget = match custom.as_ref().and_then(|a| a.max_steps) {
            Some(cap) => budget.min(i32::try_from(cap).unwrap_or(i32::MAX)),
            None => budget,
        };
        self.emit(Step {
            kind: StepKind::Subagent,
            content: task.clone(),
            command: match &custom {
                Some(a) => format!(
                    "{SUBAGENT_TOOL} {} ({} calls){model_note}",
                    a.name,
                    budget.max(0)
                ),
                None => format!("{SUBAGENT_TOOL} ({} calls)", budget.max(0)),
            },
            ..Step::default()
        });
        if let Some(text) = refusal {
            let obs = action_error(text, start, 1);
            self.emit_observation(SUBAGENT_TOOL, &obs);
            return ToolOutcome::clean(format_observation(&obs, self.cfg.output_limit));
        }
        let Some(env) = self.env.fork() else {
            let obs = action_error(
                "subagent: this environment cannot run a helper; do the work yourself".to_string(),
                start,
                1,
            );
            self.emit_observation(SUBAGENT_TOOL, &obs);
            return ToolOutcome::clean(format_observation(&obs, self.cfg.output_limit));
        };
        let mut cfg = self.cfg.clone();
        cfg.task = match &custom {
            Some(a) if !a.body.is_empty() => format!(
                "You are the {} helper agent of a larger run, working in the same clone. Your standing instructions follow; then the sub-task. Do only the sub-task. Then reply with no tool call and a report that starts with SUMMARY: and carries everything the main agent needs: findings, exact file paths, commands and their results. The main agent does not see your conversation, only that report. Do not commit unless the sub-task says so.\n\n--- {} ---\n{}\n--- end of {} ---\n\nSub-task:\n{task}",
                a.name, a.source, a.body, a.name
            ),
            _ => format!(
                "You are a helper agent of a larger run, working in the same clone. Do only the sub-task below. Then reply with no tool call and a report that starts with SUMMARY: and carries everything the main agent needs: findings, exact file paths, commands and their results. The main agent does not see your conversation, only that report. Do not commit unless the sub-task says so.\n\nSub-task:\n{task}"
            ),
        };
        cfg.max_steps = budget;
        cfg.depth = self.cfg.depth.saturating_add(1);
        cfg.subagents = false;
        cfg.system_prompt = String::new();
        cfg.agent_instructions = String::new();
        cfg.cancel_reason = String::new();
        if let Some(m) = model {
            cfg.model = m;
        }
        if let Some(a) = &custom {
            cfg.read_only |= a.read_only;
        }
        if let Some(t) = time_left {
            cfg.wall_time = t;
        }
        if let Some(c) = cost_left {
            cfg.max_cost = c;
        }
        self.result.subagents += 1;
        let depth = cfg.depth;
        let mut child = new_shared(self.p.clone(), env, cfg, Vec::new());
        child.skills = self.skills.clone();
        child.hooks = self.hooks.clone();
        child.memory = self.memory.clone();
        child.fetch = self.fetch.clone();
        child.web_search = self.web_search.clone();
        child.permissions = self.permissions.clone();
        if let Some(a) = &custom {
            // The agent's tool list holds as deny rules, so a tool outside
            // it is neither offered nor run; its `permissions` rules come
            // along (a deny wins over any allow).
            let offered = self.tool_names();
            child
                .permissions
                .extend(withheld_tools(a, &offered).into_iter().map(|kind| Rule {
                    allow: false,
                    kind,
                    filter: None,
                    source: permissions::Source::Agent,
                }));
            child.permissions.extend(a.permission_rules());
        }
        child.path_rules = self.path_rules.clone();
        child.ui = self.ui.clone();
        child.next_n = self.next_n;
        // The child's steps go to this run's sinks, one level deeper, and
        // the sinks come back when it is done.
        let shared = Arc::new(Mutex::new(std::mem::take(&mut self.sinks)));
        child.sinks = vec![Box::new(NestedSink {
            sinks: shared.clone(),
            depth,
        })];
        let run = child.run_with_cancel(cancel);
        child.sinks.clear();
        self.sinks = match Arc::try_unwrap(shared) {
            Ok(m) => m.into_inner().unwrap_or_else(|e| e.into_inner()),
            Err(shared) => std::mem::take(&mut *shared.lock().unwrap_or_else(|e| e.into_inner())),
        };
        self.next_n = child.next_n;
        let child_steps = std::mem::take(&mut child.steps);
        let last_child_message = child_steps
            .iter()
            .rev()
            .find(|s| s.kind == StepKind::Assistant && !s.content.trim().is_empty())
            .map(|s| s.content.trim().to_string());
        self.steps.extend(child_steps);
        let obs = match run {
            Ok(r) => {
                self.result.usage.add(r.usage);
                self.result.calls += r.calls;
                self.result.steps += r.steps;
                if r.exit_status == EXIT_SANDBOX_LOST && self.fatal.is_none() {
                    self.fatal = Some((EXIT_SANDBOX_LOST, r.error.clone()));
                }
                let report = if !r.submission.trim().is_empty() {
                    r.submission.trim().to_string()
                } else if !r.error.is_empty() {
                    format!("(no report; {})", r.error)
                } else {
                    last_child_message
                        .map(|m| format!("(no report; last message) {m}"))
                        .unwrap_or_else(|| "(no report)".to_string())
                };
                let report = if report.len() > SUBAGENT_REPORT_LIMIT {
                    format!(
                        "{}\n[... report cut at {SUBAGENT_REPORT_LIMIT} characters]",
                        &report[..report.floor_char_boundary(SUBAGENT_REPORT_LIMIT)]
                    )
                } else {
                    report
                };
                Observation {
                    output: format!(
                        "subagent {}: {} model calls, {} tool steps, {}s\n\n{report}",
                        r.exit_status,
                        r.calls,
                        r.steps,
                        start.elapsed().as_secs()
                    ),
                    exit_code: i32::from(r.exit_status != EXIT_SUBMITTED),
                    duration: start.elapsed(),
                    ..Observation::default()
                }
            }
            Err(e) => action_error(format!("subagent could not start: {e}"), start, 1),
        };
        self.emit_observation(SUBAGENT_TOOL, &obs);
        ToolOutcome::clean(format_observation(&obs, self.cfg.output_limit))
    }

    /// Runs the `pre_tool` hooks for a call. Some(text) is the observation
    /// of a call a hook blocked (exit [`HOOK_BLOCK_EXIT`]); the call does
    /// not run. Any other failure is noted and the call goes ahead.
    /// What stands between the model and a tool: the permission rules,
    /// then the owner's pre-tool hooks. Some(text) is the refusal the model
    /// gets; the call does not run. Remembers what the call is about for
    /// the allow rules at approval time.
    fn gates(&mut self, cancel: &CancelToken, tool: &str, arguments: &str) -> Option<String> {
        self.current_subjects = subjects_of(tool, arguments, &self.cfg.cwd);
        // The `computer` tool checks the deny rules itself, before and
        // after it knows the app, so that a refusal leaves its event like
        // every other outcome of that tool (`computer_action`).
        if tool != COMPUTER_TOOL
            && let Some(rule) = self
                .permissions
                .denies_any(tool, &self.current_subjects)
                .map(Rule::pattern)
        {
            let obs = Observation {
                output: format!(
                    "{tool}: refused by permission rule `deny {rule}`. The user forbids this for the session; do not do the same thing another way - ask them or move on."
                ),
                exit_code: 126,
                ..Observation::default()
            };
            self.emit(Step {
                kind: StepKind::Error,
                content: obs.output.clone(),
                command: tool.to_string(),
                ..Step::default()
            });
            self.emit_observation(&format!("{tool} tool"), &obs);
            return Some(format_observation(&obs, self.cfg.output_limit));
        }
        self.pre_tool_hooks(cancel, tool, arguments)
    }

    fn pre_tool_hooks(
        &mut self,
        cancel: &CancelToken,
        tool: &str,
        arguments: &str,
    ) -> Option<String> {
        let hooks: Vec<Hook> = self
            .hooks
            .matching(HookEvent::PreTool, tool)
            .into_iter()
            .cloned()
            .collect();
        if hooks.is_empty() {
            return None;
        }
        let payload = tool_payload(HookEvent::PreTool, tool, arguments, None, &self.cfg.cwd);
        for hook in hooks {
            let obs = self.run_hook(cancel, &hook, tool, &payload);
            if obs.exit_code == HOOK_BLOCK_EXIT {
                let reason = cut_bytes(obs.output.trim(), HOOK_OUTPUT_LIMIT);
                let blocked = Observation {
                    output: format!(
                        "blocked by hook `{}`{}{}",
                        hook.command,
                        if reason.is_empty() { "" } else { ": " },
                        reason
                    ),
                    exit_code: 126,
                    duration: obs.duration,
                    ..Observation::default()
                };
                self.emit(Step {
                    kind: StepKind::Error,
                    content: blocked.output.clone(),
                    command: tool.to_string(),
                    ..Step::default()
                });
                self.emit_observation(&format!("{tool} tool"), &blocked);
                return Some(format_observation(&blocked, self.cfg.output_limit));
            }
            if obs.exit_code != 0 {
                self.emit(Step {
                    kind: StepKind::Note,
                    content: format!(
                        "pre_tool hook `{}` failed (exit {}); the call goes ahead: {}",
                        hook.command,
                        obs.exit_code,
                        one_line(&obs.output, 300)
                    ),
                    ..Step::default()
                });
            }
        }
        None
    }

    /// Runs the `post_tool` hooks for a call and appends what they say to
    /// the tool's result.
    fn with_post_tool_hooks(
        &mut self,
        cancel: &CancelToken,
        tool: &str,
        arguments: &str,
        text: String,
    ) -> String {
        let hooks: Vec<Hook> = self
            .hooks
            .matching(HookEvent::PostTool, tool)
            .into_iter()
            .cloned()
            .collect();
        if hooks.is_empty() {
            return text;
        }
        let (_, output, ok) = split_observation(&text);
        let output = if ok { output } else { text.clone() };
        let exit_code = observation_exit_code(&text).unwrap_or(0);
        let payload = tool_payload(
            HookEvent::PostTool,
            tool,
            arguments,
            Some((&output, exit_code)),
            &self.cfg.cwd,
        );
        let mut text = text;
        for hook in hooks {
            let obs = self.run_hook(cancel, &hook, tool, &payload);
            let said = obs.output.trim();
            if obs.exit_code == 0 && said.is_empty() {
                continue;
            }
            text.push_str(&format!(
                "\n[hook `{}`{}] {}",
                hook.command,
                if obs.exit_code == 0 {
                    String::new()
                } else {
                    format!(" exit {}", obs.exit_code)
                },
                cut_bytes(said, HOOK_OUTPUT_LIMIT)
            ));
        }
        text
    }

    /// Runs the `run_start` hooks; what they print joins the system prompt.
    fn run_start_hooks(&mut self, cancel: &CancelToken) {
        let hooks: Vec<Hook> = self
            .hooks
            .matching(HookEvent::RunStart, "")
            .into_iter()
            .cloned()
            .collect();
        if hooks.is_empty() {
            return;
        }
        let payload = run_payload(
            HookEvent::RunStart,
            &self.cfg.cwd,
            json!({
                "model": self.cfg.model,
                "task": cut_bytes(&self.cfg.task, 4000),
                "depth": self.cfg.depth,
            }),
        );
        let mut said: Vec<String> = Vec::new();
        for hook in hooks {
            let obs = self.run_hook(cancel, &hook, "", &payload);
            if obs.exit_code == 0 {
                let out = obs.output.trim();
                if !out.is_empty() {
                    said.push(cut_bytes(out, HOOK_OUTPUT_LIMIT));
                }
            } else {
                self.emit(Step {
                    kind: StepKind::Note,
                    content: format!(
                        "run_start hook `{}` failed (exit {}): {}",
                        hook.command,
                        obs.exit_code,
                        one_line(&obs.output, 300)
                    ),
                    ..Step::default()
                });
            }
        }
        if said.is_empty() {
            return;
        }
        if !self.cfg.system_prompt.ends_with('\n') {
            self.cfg.system_prompt.push('\n');
        }
        self.cfg
            .system_prompt
            .push_str(&format!("Hook output at run start:\n{}\n", said.join("\n")));
        self.emit(Step {
            kind: StepKind::Note,
            content: format!(
                "added {} characters of run_start hook output to the system prompt",
                said.iter().map(String::len).sum::<usize>()
            ),
            ..Step::default()
        });
    }

    /// Runs the `run_end` hooks with the outcome; what they say is
    /// recorded, nothing more.
    fn run_end_hooks(&mut self, cancel: &CancelToken, status: &str, submission: &str) {
        let hooks: Vec<Hook> = self
            .hooks
            .matching(HookEvent::RunEnd, "")
            .into_iter()
            .cloned()
            .collect();
        if hooks.is_empty() {
            return;
        }
        let payload = run_payload(
            HookEvent::RunEnd,
            &self.cfg.cwd,
            json!({
                "model": self.cfg.model,
                "exit_status": status,
                "calls": self.result.calls,
                "steps": self.result.steps,
                "submission": cut_bytes(submission, 4000),
                "depth": self.cfg.depth,
            }),
        );
        for hook in hooks {
            self.run_hook(cancel, &hook, "", &payload);
        }
    }

    /// Runs the `user_prompt` hooks on a session message before the model
    /// sees it. Ok(text) is the message to send, with what the hooks
    /// printed carried along; Err(reason) when one exited
    /// [`HOOK_BLOCK_EXIT`] and the message must not go.
    fn user_prompt_hooks(
        &mut self,
        cancel: &CancelToken,
        text: &str,
    ) -> std::result::Result<String, String> {
        let hooks: Vec<Hook> = self
            .hooks
            .matching(HookEvent::UserPrompt, "")
            .into_iter()
            .cloned()
            .collect();
        if hooks.is_empty() {
            return Ok(text.to_string());
        }
        let payload = run_payload(
            HookEvent::UserPrompt,
            &self.cfg.cwd,
            json!({
                "model": self.cfg.model,
                "prompt": cut_bytes(text, HOOK_PAYLOAD_LIMIT),
                "turn": self.rewind.turns().len() + 1,
                "messages": self.msgs.len(),
            }),
        );
        let mut said: Vec<String> = Vec::new();
        for hook in hooks {
            let obs = self.run_hook(cancel, &hook, "", &payload);
            let out = obs.output.trim();
            if obs.exit_code == HOOK_BLOCK_EXIT {
                let reason = format!(
                    "user_prompt hook `{}` kept the message back{}",
                    hook.command,
                    if out.is_empty() {
                        String::new()
                    } else {
                        format!(": {}", cut_bytes(out, HOOK_OUTPUT_LIMIT))
                    }
                );
                self.emit(Step {
                    kind: StepKind::Note,
                    content: reason.clone(),
                    ..Step::default()
                });
                return Err(reason);
            }
            if obs.exit_code == 0 {
                if !out.is_empty() {
                    said.push(format!(
                        "--- user_prompt hook `{}` ---\n{}\n--- end of hook output ---",
                        hook.command,
                        cut_bytes(out, HOOK_OUTPUT_LIMIT)
                    ));
                }
            } else {
                self.emit(Step {
                    kind: StepKind::Note,
                    content: format!(
                        "user_prompt hook `{}` failed (exit {}): {}",
                        hook.command,
                        obs.exit_code,
                        one_line(&obs.output, 300)
                    ),
                    ..Step::default()
                });
            }
        }
        if said.is_empty() {
            Ok(text.to_string())
        } else {
            Ok(format!("{text}\n\n{}", said.join("\n\n")))
        }
    }

    /// Runs the `pre_compact` hooks. Ok(asks) is what they want the
    /// summary to keep (empty for nothing); Err(reason) when one exited
    /// [`HOOK_BLOCK_EXIT`] and the compaction is declined.
    fn pre_compact_hooks(
        &mut self,
        cancel: &CancelToken,
        trigger: &str,
        compacting: usize,
    ) -> std::result::Result<String, String> {
        let hooks: Vec<Hook> = self
            .hooks
            .matching(HookEvent::PreCompact, "")
            .into_iter()
            .cloned()
            .collect();
        if hooks.is_empty() {
            return Ok(String::new());
        }
        let payload = run_payload(
            HookEvent::PreCompact,
            &self.cfg.cwd,
            json!({
                "model": self.cfg.model,
                "trigger": trigger,
                "messages": self.msgs.len(),
                "compacting": compacting,
                "prompt_tokens": self.state.last_prompt_tokens,
                "context_window": self.cfg.context_window,
            }),
        );
        let mut asks: Vec<String> = Vec::new();
        for hook in hooks {
            let obs = self.run_hook(cancel, &hook, "", &payload);
            let out = obs.output.trim();
            if obs.exit_code == HOOK_BLOCK_EXIT {
                return Err(format!(
                    "pre_compact hook `{}` declined the compaction{}",
                    hook.command,
                    if out.is_empty() {
                        String::new()
                    } else {
                        format!(": {}", one_line(out, 300))
                    }
                ));
            }
            if obs.exit_code == 0 {
                if !out.is_empty() {
                    asks.push(cut_bytes(out, HOOK_OUTPUT_LIMIT));
                }
            } else {
                self.emit(Step {
                    kind: StepKind::Note,
                    content: format!(
                        "pre_compact hook `{}` failed (exit {}): {}",
                        hook.command,
                        obs.exit_code,
                        one_line(&obs.output, 300)
                    ),
                    ..Step::default()
                });
            }
        }
        Ok(asks.join("\n"))
    }

    /// Runs one hook in the run's environment and records it as a step.
    fn run_hook(
        &mut self,
        cancel: &CancelToken,
        hook: &Hook,
        tool: &str,
        payload: &Value,
    ) -> Observation {
        self.emit(Step {
            kind: StepKind::Hook,
            content: hook.command.clone(),
            command: if tool.is_empty() {
                hook.event.to_string()
            } else {
                format!("{} {tool}", hook.event)
            },
            ..Step::default()
        });
        let line = hook_command(hook, tool, payload);
        let obs = self.env.execute(cancel, &line, hook.timeout);
        self.emit_observation(&format!("hook {}", hook.event), &obs);
        obs
    }

    /// Makes the next request smaller after the provider refused this one
    /// as too large ([`hive_provider::is_request_too_large`]), `refusals`
    /// in a row so far: the first time by compacting the conversation,
    /// whatever the gap since the last compaction; when there was nothing
    /// to compact or the summary failed, and the second time, by
    /// collapsing every older observation but one to its elided form.
    /// False when nothing changed or both were tried: the request cannot
    /// be made smaller here.
    fn shrink_for_retry(&mut self, cancel: &CancelToken, refusals: u32, why: &str) -> bool {
        if refusals > 2 {
            return false;
        }
        if refusals == 1 {
            self.emit(Step {
                kind: StepKind::Note,
                content: format!(
                    "the provider refused the request as too large ({why}); compacting the conversation and asking again"
                ),
                ..Step::default()
            });
            if let Some(changed) = self.compact(cancel, "oversize") {
                self.state.calls_at_compaction = self.result.calls;
                if changed {
                    self.state.last_prompt_tokens = 0;
                    return true;
                }
            }
        } else {
            self.emit(Step {
                kind: StepKind::Note,
                content: format!(
                    "the request was still too large after compaction ({why}); collapsing older observations and asking again"
                ),
                ..Step::default()
            });
        }
        self.state.keep_observations = 1;
        let (next, changed) = prune_history(&self.msgs, 1, 2);
        if changed == 0 {
            return false;
        }
        self.msgs = next;
        self.state.last_prune_level = 2;
        self.state.last_prompt_tokens = 0;
        self.emit(Step {
            kind: StepKind::Note,
            content: format!(
                "collapsed {changed} older observations to make the request smaller (level 2, keep 1); asking again"
            ),
            ..Step::default()
        });
        true
    }

    /// The model that writes compaction summaries: `compact_model` when
    /// set, else the run's own.
    fn summary_model(&self) -> String {
        let m = self.cfg.compact_model.trim();
        if m.is_empty() {
            self.cfg.model.clone()
        } else {
            m.to_string()
        }
    }

    /// Replaces the older part of the conversation with a summary the
    /// model writes. None when the conversation is too short to compact;
    /// Some(true) when it changed.
    fn compact(&mut self, cancel: &CancelToken, trigger: &str) -> Option<bool> {
        let cut = compaction_cut(&self.msgs, COMPACT_KEEP_RECENT)?;
        let asks = match self.pre_compact_hooks(cancel, trigger, cut - 2) {
            Ok(asks) => asks,
            Err(reason) => {
                self.emit(Step {
                    kind: StepKind::Note,
                    content: reason,
                    ..Step::default()
                });
                return Some(false);
            }
        };
        let transcript = render_transcript(&self.msgs, cut);
        let req = summary_request(&self.summary_model(), &self.cfg.task, &transcript, &asks);
        let start = Instant::now();
        let resp = match self.p.chat(cancel, req) {
            Ok(r) => r,
            Err(e) => {
                self.emit(Step {
                    kind: StepKind::Note,
                    content: format!(
                        "context compaction failed; going on with the pruned history: {}",
                        one_line(&e.to_string(), 300)
                    ),
                    ..Step::default()
                });
                return Some(false);
            }
        };
        self.result.usage.add(resp.usage);
        let summary = resp
            .message
            .map(|m| m.content.trim().to_string())
            .unwrap_or_default();
        if summary.is_empty() {
            self.emit(Step {
                kind: StepKind::Note,
                content: "context compaction failed: the model returned no summary".to_string(),
                ..Step::default()
            });
            return Some(false);
        }
        let before = self.msgs.len();
        let replaced = cut - 2;
        self.msgs = apply_compaction(&self.msgs, cut, &summary);
        self.rewind.on_compaction(cut);
        self.result.compactions += 1;
        let why = match trigger {
            "size" => format!(
                "; the request was about to pass its {} KiB budget",
                self.cfg.max_request_bytes / 1024
            ),
            "oversize" => "; the provider had refused the request as too large".to_string(),
            _ => String::new(),
        };
        self.emit(Step {
            kind: StepKind::Note,
            content: format!(
                "compacted {replaced} older messages into a {}-character summary ({before} messages became {}); the system prompt, the task and the last {} messages are unchanged{why}",
                summary.len(),
                self.msgs.len(),
                before - cut
            ),
            usage: resp.usage,
            duration_ms: start.elapsed().as_millis() as i64,
            ..Step::default()
        });
        Some(true)
    }

    fn tool_error(&mut self, text: String) -> ToolOutcome {
        self.emit(Step {
            kind: StepKind::Error,
            content: text.clone(),
            ..Step::default()
        });
        ToolOutcome {
            text,
            clean: false,
            submitted: false,
            submission: String::new(),
            images: Vec::new(),
        }
    }

    fn run_mcp_tool(&mut self, name: &str, arguments: &str) -> ToolOutcome {
        let args: Value = match serde_json::from_str(arguments) {
            Ok(Value::Null) => json!({}),
            Ok(v) if v.is_object() => v,
            Ok(_) => return self.tool_error(format!("{name}: arguments must be a JSON object")),
            Err(e) if arguments.trim().is_empty() => {
                let _ = e;
                json!({})
            }
            Err(e) => return self.tool_error(format!("{name}: arguments are not JSON: {e}")),
        };
        self.result.steps += 1;
        self.emit(Step {
            kind: StepKind::Mcp,
            content: format!("{name} {}", compact_json(&args, 2000)),
            command: name.to_string(),
            ..Step::default()
        });
        let start = Instant::now();
        if self.ui.is_some()
            && let Some(declined) = self.approval(
                name,
                name,
                &compact_json(&args, 2000),
                "an MCP tool may do anything its server allows",
            )
        {
            self.emit_observation(name, &declined);
            return ToolOutcome::clean(format_observation(&declined, self.cfg.output_limit));
        }
        let obs = match self.mcp.call(name, args) {
            Ok(mut r) => {
                // The result's images: the text names each as so many
                // base64 bytes, the model gets them as pictures.
                if !r.is_error && !r.pictures.is_empty() {
                    r.text.push_str(&format!(
                        "\n[{} picture{}: {}]",
                        r.pictures.len(),
                        if r.pictures.len() == 1 { "" } else { "s" },
                        picture::PICTURE_FOLLOWS
                    ));
                    self.pending_pictures.append(&mut r.pictures);
                }
                Observation {
                    output: r.text,
                    exit_code: i32::from(r.is_error),
                    duration: start.elapsed(),
                    ..Observation::default()
                }
            }
            Err(e) => Observation {
                output: format!("{name}: {}", one_line(&e.to_string(), 2000)),
                exit_code: 1,
                duration: start.elapsed(),
                ..Observation::default()
            },
        };
        self.emit_observation(name, &obs);
        ToolOutcome::clean(format_observation(&obs, self.cfg.output_limit))
    }

    fn run_command(
        &mut self,
        cancel: &CancelToken,
        command: &str,
    ) -> (String, Observation, bool, String) {
        self.run_command_opts(cancel, command, None, "")
    }

    /// What stands between the model and a shell command, whichever tool
    /// carries it (`bash`, or a line typed into the shared terminal): the
    /// kill guard, the doctor's ask, the job policy, the read-only rule and
    /// the lockdown. Some(observation) is the refusal, already recorded as
    /// a step; None lets the command run.
    fn command_gates(&mut self, command: &str) -> Option<Observation> {
        // Stopping processes by name or pattern is refused in every mode,
        // with a person at the keyboard too: one `pkill -f` ended every
        // agent's worker and the owner's programs (TASK-151).
        if let Some(reason) = crate::killguard::kill_refusal(command) {
            let obs = Observation {
                output: reason,
                exit_code: 126,
                ..Observation::default()
            };
            self.emit(Step {
                kind: StepKind::Error,
                content: obs.output.clone(),
                command: command.to_string(),
                ..Step::default()
            });
            self.emit_observation(command, &obs);
            return Some(obs);
        }
        // A doctor session asks before anything outside Hive, every time
        // (TASK-264); with nobody to ask it does not run.
        if let Some(reason) = self.outside_act(command) {
            let obs = if self.ui.is_none() {
                Some(Observation {
                    output: format!("refused: {reason}, and nobody is there to ask."),
                    exit_code: 126,
                    ..Observation::default()
                })
            } else {
                self.approval_with("bash", command, "", &reason, true)
            };
            if let Some(obs) = obs {
                self.emit_observation(command, &obs);
                return Some(obs);
            }
        }
        // The owner's yes above answers the doctor's gate only; the policy
        // and read-only gates below still apply.
        if let Some(rule) = self.denied(command) {
            let description = rule.description.clone();
            if self.ui.is_none() || self.locked_down() {
                let obs = Observation {
                    output: if self.locked_down() {
                        format!(
                            "refused: this is a lockdown (sandbox) session and {description}; nothing reaches outside this machine, and the line is not the owner's to cross from here."
                        )
                    } else {
                        format!(
                            "refused by policy: {description}. Never push, never add remotes, never call gh, never touch credentials (job rule 3)."
                        )
                    },
                    exit_code: 126,
                    ..Observation::default()
                };
                self.emit(Step {
                    kind: StepKind::Error,
                    content: obs.output.clone(),
                    command: command.to_string(),
                    ..Step::default()
                });
                self.emit_observation(command, &obs);
                return Some(obs);
            }
            // With a person at the keyboard the policy line is theirs to
            // cross: a push or a gh call they asked for goes through them.
            if let Some(obs) = self.approval(
                "bash",
                command,
                "",
                &format!("crosses the job policy line: {description}"),
            ) {
                self.emit_observation(command, &obs);
                return Some(obs);
            }
        } else if self.ui.is_some()
            && !self.cfg.read_only
            && let Some(reason) = crate::readonly::read_only_refusal(command)
            && let Some(obs) = self.approval(
                "bash",
                command,
                "",
                &reason.replace(" (a read-only run lands nothing)", ""),
            )
        {
            self.emit_observation(command, &obs);
            return Some(obs);
        }
        if self.cfg.read_only
            && let Some(reason) = crate::readonly::read_only_refusal(command)
        {
            let obs = Observation {
                output: format!(
                    "refused: this is a read-only run and {reason}. {READ_ONLY_REMINDER}"
                ),
                exit_code: 126,
                ..Observation::default()
            };
            self.emit(Step {
                kind: StepKind::Error,
                content: obs.output.clone(),
                command: command.to_string(),
                ..Step::default()
            });
            self.emit_observation(command, &obs);
            return Some(obs);
        }
        if self.locked_down()
            && let Some(reason) = crate::lockdown::outside_refusal(command)
        {
            let obs = Observation {
                output: format!("refused: {reason}."),
                exit_code: 126,
                ..Observation::default()
            };
            self.emit(Step {
                kind: StepKind::Error,
                content: obs.output.clone(),
                command: command.to_string(),
                ..Step::default()
            });
            self.emit_observation(command, &obs);
            return Some(obs);
        }
        None
    }

    /// Runs a shell command through the policy, read-only and approval
    /// gates; `background` (the initial wait) starts it as a background
    /// process instead of waiting for it; `title` is the agent's own
    /// sentence about what the command does.
    fn run_command_opts(
        &mut self,
        cancel: &CancelToken,
        command: &str,
        background: Option<Duration>,
        title: &str,
    ) -> (String, Observation, bool, String) {
        self.result.steps += 1;
        let shown = match background {
            Some(_) => format!("{command} &"),
            None => command.to_string(),
        };
        self.emit(Step {
            kind: StepKind::Command,
            content: shown.clone(),
            command: shown,
            title: title.to_string(),
            ..Step::default()
        });
        if let Some(obs) = self.command_gates(command) {
            return (
                format_observation(&obs, self.cfg.output_limit),
                obs,
                false,
                String::new(),
            );
        }
        if runs_git_commit(command)
            && let Some(review) = self.review_delivery(cancel, title)
        {
            let obs = Observation {
                output: review,
                exit_code: 1,
                ..Observation::default()
            };
            self.emit_observation(command, &obs);
            return (
                format_observation(&obs, self.cfg.output_limit),
                obs,
                false,
                String::new(),
            );
        }
        if let Some(wait) = background {
            let obs = self.start_background(cancel, command, wait, title);
            self.emit_observation(&format!("{command} &"), &obs);
            return (
                format_observation(&obs, self.cfg.output_limit),
                obs,
                false,
                String::new(),
            );
        }
        let gate = self.verify_gate_for(command);
        let timeout = match &gate {
            Some(_) => self.commit_deadline(),
            None => self.cfg.step_timeout,
        };
        let snapshot = if self.cfg.read_only {
            crate::readonly::TreeSnapshot::take(Path::new(if self.cfg.cwd.is_empty() {
                "."
            } else {
                &self.cfg.cwd
            }))
        } else {
            None
        };
        let mut obs = self.env.execute(cancel, command, timeout);
        if let Some(snapshot) = snapshot {
            let reverted = snapshot.restore();
            if !reverted.is_empty() {
                let note = format!(
                    "[read-only run: the command changed the clone ({}); the change was put back. {READ_ONLY_REMINDER}]",
                    reverted.join(", ")
                );
                if !obs.output.is_empty() && !obs.output.ends_with('\n') {
                    obs.output.push('\n');
                }
                obs.output.push_str(&note);
                self.emit(Step {
                    kind: StepKind::Error,
                    content: note,
                    command: command.to_string(),
                    ..Step::default()
                });
            }
        }
        self.emit_observation(command, &obs);
        if obs.exit_code == 127 && self.sandbox_lost() {
            let msg = format!(
                "the run's working directory {} no longer exists; every command would fail the same way (`{}`), so the run ends here instead of spending its budget on it",
                self.cfg.cwd,
                one_line(&obs.output, 120)
            );
            self.emit(Step {
                kind: StepKind::Error,
                content: msg.clone(),
                command: command.to_string(),
                ..Step::default()
            });
            self.fatal = Some((EXIT_SANDBOX_LOST, msg));
        }
        let formatted = match gate {
            _ if obs.timed_out && cancel.is_cancelled() => self.observation_text(cancel, &obs),
            Some(gate) if obs.timed_out => {
                format_commit_timeout(&obs, self.cfg.output_limit, &gate)
            }
            _ => format_observation(&obs, self.cfg.output_limit),
        };
        if obs.exit_code == 0
            && !obs.timed_out
            && let Some(sub) = submission_from_observation(&obs.output)
        {
            return (formatted, obs, true, sub);
        }
        (formatted, obs, false, String::new())
    }

    /// Starts `command` in the background and gives it `wait` to end on
    /// its own: a command that does comes back whole, like a foreground
    /// one; the rest stays running under an id the `process` tool takes.
    /// `title` is the agent's own sentence about it, shown with the
    /// command wherever the running ones are listed.
    fn start_background(
        &mut self,
        cancel: &CancelToken,
        command: &str,
        wait: Duration,
        title: &str,
    ) -> Observation {
        let start = Instant::now();
        let running = self.procs.running();
        if running >= BACKGROUND_LIMIT {
            let ids = self.procs.ids().join(", ");
            return Observation {
                output: format!(
                    "{running} background processes are running already ({ids}); stop one with the process tool before starting another."
                ),
                exit_code: 1,
                duration: start.elapsed(),
                ..Observation::default()
            };
        }
        let proc = match self.env.spawn(command) {
            Ok(p) => p,
            Err(e) => {
                return Observation {
                    output: format!("could not start the command: {e}"),
                    exit_code: 127,
                    duration: start.elapsed(),
                    ..Observation::default()
                };
            }
        };
        let id = self.procs.add(command, title, proc);
        let wait = wait.min(self.step_cap());
        let m = self.procs.get(&id).expect("just added");
        let ended = m.wait(cancel, wait);
        let pid = m.pid();
        let (mut output, dropped) = m.take_output();
        if dropped > 0 {
            output = format!("{}\n{output}", dropped_marker(dropped));
        }
        if ended {
            let code = m.exit().unwrap_or(-1);
            let elapsed = m.elapsed();
            self.procs.remove(&id);
            let line = format!(
                "[{id} ended on its own with exit {code} after {}; nothing is left running]",
                fmt_dur(elapsed)
            );
            return Observation {
                output: join_lines(&output, &line),
                exit_code: code,
                duration: start.elapsed(),
                ..Observation::default()
            };
        }
        let line = format!(
            "[{id} is running in the background (pid {pid}) after {}. process {{\"action\":\"output\",\"id\":\"{id}\"}} reads what it writes next, \"wait\" waits for it to end, \"stop\" ends it, \"notify\" hands it to the conversation so it outlives this turn and a note wakes you when it ends. Stop it when you are done with it.]",
            fmt_dur(wait)
        );
        Observation {
            output: join_lines(&line, &output),
            exit_code: 0,
            duration: start.elapsed(),
            ..Observation::default()
        }
    }

    /// The most a background wait may block: the step timeout, or
    /// [`BACKGROUND_WAIT_LIMIT`] when the run has none.
    fn step_cap(&self) -> Duration {
        if self.cfg.step_timeout.is_zero() {
            BACKGROUND_WAIT_LIMIT
        } else {
            self.cfg.step_timeout.min(BACKGROUND_WAIT_LIMIT)
        }
    }

    /// The `process` tool: output, wait, stop or list of the background
    /// processes.
    fn run_process_tool(&mut self, cancel: &CancelToken, arguments: &str) -> ToolOutcome {
        let action = match ProcessAction::parse(arguments) {
            Ok(a) => a,
            Err(e) => return self.tool_error(format!("{PROCESS_TOOL}: {e}")),
        };
        self.result.steps += 1;
        let spec = action.spec();
        self.emit(Step {
            kind: StepKind::Process,
            content: spec.clone(),
            command: spec,
            ..Step::default()
        });
        let start = Instant::now();
        let obs = self.process_action(cancel, &action, start);
        self.emit_observation(&format!("{PROCESS_TOOL} tool"), &obs);
        ToolOutcome::clean(format_observation(&obs, self.cfg.output_limit))
    }

    fn process_action(
        &mut self,
        cancel: &CancelToken,
        action: &ProcessAction,
        start: Instant,
    ) -> Observation {
        let unknown = |procs: &mut Procs, id: &str, start: Instant| Observation {
            output: if procs.is_empty() {
                format!(
                    "{id}: no such background process; none is running (bash background:true starts one)"
                )
            } else {
                format!(
                    "{id}: no such background process; the list has {}",
                    procs.ids().join(", ")
                )
            },
            exit_code: 1,
            duration: start.elapsed(),
            ..Observation::default()
        };
        match action {
            ProcessAction::List => {
                let lines = self.procs.describe();
                Observation {
                    output: if lines.is_empty() {
                        "no background processes".to_string()
                    } else {
                        lines.join("\n")
                    },
                    exit_code: 0,
                    duration: start.elapsed(),
                    ..Observation::default()
                }
            }
            ProcessAction::Output { id } | ProcessAction::Wait { id, .. } => {
                let timeout = match action {
                    ProcessAction::Wait { timeout, .. } => {
                        Some(timeout.unwrap_or(PROCESS_WAIT_DEFAULT).min(self.step_cap()))
                    }
                    _ => None,
                };
                let Some(m) = self.procs.get(id) else {
                    return unknown(&mut self.procs, id, start);
                };
                let mut waited = String::new();
                if let Some(t) = timeout
                    && !m.wait(cancel, t)
                {
                    waited = if cancel.is_cancelled() {
                        " (the wait was interrupted)".to_string()
                    } else {
                        format!(" (still running after waiting {})", fmt_dur(t))
                    };
                }
                let state = m.state();
                let (output, dropped) = m.take_output();
                let code = m.exit();
                let head = format!(
                    "[{id} `{}`: {state}{waited}; {}]",
                    one_line(&m.command, 100),
                    if output.is_empty() {
                        "no new output".to_string()
                    } else {
                        format!("{} new bytes", output.len())
                    }
                );
                let mut text = head;
                if dropped > 0 {
                    text = join_lines(&text, &dropped_marker(dropped));
                }
                Observation {
                    output: join_lines(&text, &output),
                    exit_code: code.unwrap_or(0),
                    duration: start.elapsed(),
                    ..Observation::default()
                }
            }
            ProcessAction::Stop { id } => {
                let Some(m) = self.procs.get(id) else {
                    return unknown(&mut self.procs, id, start);
                };
                let was_running = m.stop();
                let (output, dropped) = m.take_output();
                let code = m.exit().unwrap_or(-1);
                let elapsed = fmt_dur(m.elapsed());
                let command = one_line(&m.command, 100);
                self.procs.remove(id);
                let head = if was_running {
                    format!(
                        "[{id} `{command}`: stopped after {elapsed} (exit {code}); {}]",
                        if output.is_empty() {
                            "no unread output"
                        } else {
                            "its last output follows"
                        }
                    )
                } else {
                    format!(
                        "[{id} `{command}`: had already ended with exit {code} after {elapsed}; removed from the list{}]",
                        if output.is_empty() {
                            ""
                        } else {
                            "; its last output follows"
                        }
                    )
                };
                let mut text = head;
                if dropped > 0 {
                    text = join_lines(&text, &dropped_marker(dropped));
                }
                Observation {
                    output: join_lines(&text, &output),
                    exit_code: 0,
                    duration: start.elapsed(),
                    ..Observation::default()
                }
            }
            ProcessAction::Notify { id } => {
                let Some(m) = self.procs.get(id) else {
                    return unknown(&mut self.procs, id, start);
                };
                if let Some(code) = m.exit() {
                    // Nothing to wait for: read it out like `output` would.
                    let (output, dropped) = m.take_output();
                    let elapsed = fmt_dur(m.elapsed());
                    let command = one_line(&m.command, 100);
                    self.procs.remove(id);
                    let head = format!(
                        "[{id} `{command}`: had already ended with exit {code} after {elapsed}; nothing to notify, removed from the list{}]",
                        if output.is_empty() {
                            ""
                        } else {
                            "; its last output follows"
                        }
                    );
                    let mut text = head;
                    if dropped > 0 {
                        text = join_lines(&text, &dropped_marker(dropped));
                    }
                    return Observation {
                        output: join_lines(&text, &output),
                        exit_code: 0,
                        duration: start.elapsed(),
                        ..Observation::default()
                    };
                }
                let Some(ui) = self.ui.clone() else {
                    return Observation {
                        output: format!(
                            "[{id}: nothing here outlives the turn to keep it; use wait (up to {}s per call) instead]",
                            self.step_cap().as_secs()
                        ),
                        exit_code: 1,
                        duration: start.elapsed(),
                        ..Observation::default()
                    };
                };
                let m = self.procs.remove(id).expect("looked up above");
                let kept = ui.lock().unwrap_or_else(|e| e.into_inner()).keep(m);
                match kept {
                    Ok(text) => Observation {
                        output: text,
                        exit_code: 0,
                        duration: start.elapsed(),
                        ..Observation::default()
                    },
                    Err(refused) => {
                        let (m, why) = *refused;
                        let id = m.id.clone();
                        self.procs.put_back(m);
                        Observation {
                            output: format!("[{id}: {why}]"),
                            exit_code: 1,
                            duration: start.elapsed(),
                            ..Observation::default()
                        }
                    }
                }
            }
        }
    }

    fn denied(&self, command: &str) -> Option<&DenyRule> {
        self.deny.iter().find(|r| r.re.is_match(command))
    }

    /// True when the configured working directory existed at start and is
    /// gone now. Exit 127 alone is not enough: `command not found` uses it too.
    fn sandbox_lost(&self) -> bool {
        !self.cfg.cwd.is_empty() && !Path::new(&self.cfg.cwd).is_dir()
    }

    /// A fenced ```read/```grep/```edit block: the spec is parsed, then run
    /// like the typed tool of the same name.
    fn run_native_action(&mut self, action: NativeAction, spec: &str) -> (String, bool, String) {
        self.result.steps += 1;
        self.emit(Step {
            kind: action.step_kind(),
            content: spec.to_string(),
            command: spec.to_string(),
            ..Step::default()
        });
        let start = Instant::now();
        let (obs, call) = match NativeCall::from_fenced(action, spec) {
            Ok(call) => (self.execute_native(&call, spec), Some(call)),
            Err(e) => (action_error(e, start, 1), None),
        };
        let command = format!("{} action", action.name());
        self.emit_observation(&command, &obs);
        let mut formatted = format_observation(&obs, self.cfg.output_limit);
        if let Some(call) = call
            && obs.exit_code == 0
        {
            formatted = self.with_path_instructions(&call, formatted);
        }
        (formatted, false, String::new())
    }

    /// A typed tool call (read, grep, glob, edit, write, plan).
    fn run_native_call(&mut self, call: &NativeCall) -> String {
        self.result.steps += 1;
        let spec = call.spec();
        self.emit(Step {
            kind: call.step_kind(),
            content: spec.clone(),
            command: spec.clone(),
            ..Step::default()
        });
        let obs = self.execute_native(call, &spec);
        let command = format!("{} tool", call.name());
        self.emit_observation(&command, &obs);
        let text = format_observation(&obs, self.cfg.output_limit);
        if obs.exit_code == 0 {
            self.with_path_instructions(call, text)
        } else {
            text
        }
    }

    /// Runs a parsed native call; in a read-only run `edit` and `write`
    /// are refused instead, and in a session the user sees them first.
    fn execute_native(&mut self, call: &NativeCall, spec: &str) -> Observation {
        if self.cfg.read_only && call.writes() {
            let obs = Observation {
                output: format!(
                    "{}: refused: this is a read-only run; {READ_ONLY_REMINDER}",
                    call.name()
                ),
                exit_code: 126,
                ..Observation::default()
            };
            self.emit(Step {
                kind: StepKind::Error,
                content: obs.output.clone(),
                command: spec.to_string(),
                ..Step::default()
            });
            return obs;
        }
        if call.writes()
            && self.ui.is_some()
            && let Some((summary, detail, reason)) = call.approval_preview(&self.cfg.cwd)
            && let Some(obs) = self.approval(call.name(), &summary, &detail, &reason)
        {
            return obs;
        }
        if call.writes()
            && let Some(path) = call.path()
            && let Ok(resolved) = self.fs().resolve_action_path(path, true)
        {
            self.rewind.capture(&resolved.rel);
        }
        if let NativeCall::Plan(items) = call {
            self.last_plan = items.clone();
        }
        let mut obs = self.fs().execute(call);
        self.pending_pictures.append(&mut obs.pictures);
        obs
    }

    /// The file side of the native tools, borrowed from the agent.
    fn fs(&self) -> NativeFs<'_> {
        NativeFs {
            cwd: &self.cfg.cwd,
            deny: &self.deny,
            picture_roots: &self.picture_roots,
        }
    }

    /// The verify gate a command would trigger: `Some(gate)` when the command
    /// runs a git subcommand that fires the pre-commit hook and the clone's
    /// hook carries [`VERIFY_GATE_HOOK_MARKER`].
    fn verify_gate_for(&self, command: &str) -> Option<VerifyGate> {
        if !runs_git_commit(command) {
            return None;
        }
        let dir = if self.cfg.cwd.is_empty() {
            std::env::current_dir().ok()?
        } else {
            std::path::PathBuf::from(&self.cfg.cwd)
        };
        verify_gate_in(&dir)
    }

    /// Deadline for a gated commit: `commit_timeout`, never below
    /// `step_timeout`, capped by what remains of the wall clock (with a
    /// small reserve so the model can still report).
    fn commit_deadline(&self) -> Duration {
        let mut d = self.cfg.commit_timeout.max(self.cfg.step_timeout);
        if !self.cfg.wall_time.is_zero() {
            let left = self
                .cfg
                .wall_time
                .saturating_sub(self.clock_elapsed())
                .saturating_sub(Duration::from_secs(60));
            d = d.min(left.max(self.cfg.step_timeout));
        }
        d
    }

    fn emit_observation(&mut self, command: &str, obs: &Observation) {
        self.emit(Step {
            kind: StepKind::Observation,
            content: stored_observation(&obs.output, self.cfg.output_limit),
            command: command.to_string(),
            exit_code: Some(obs.exit_code),
            duration_ms: obs.duration.as_millis() as i64,
            ..Step::default()
        });
    }

    fn finish(&mut self, status: &str, submission: &str, err_text: &str) -> ResultSummary {
        self.ended = true;
        self.result.exit_status = status.to_string();
        self.result.submission = submission.to_string();
        self.result.error = err_text.to_string();
        // A fresh token: the end hooks run even when the run was cancelled.
        self.run_end_hooks(&CancelToken::new(), status, submission);
        if let Some(desk) = self.computer.as_mut() {
            desk.stop();
        }
        let stopped = self.procs.stop_all();
        if !stopped.is_empty() {
            self.emit(Step {
                kind: StepKind::Note,
                content: format!(
                    "stopped {} background process(es) still running: {}",
                    stopped.len(),
                    stopped.join("; ")
                ),
                ..Step::default()
            });
        }
        let stragglers = self.env.close();
        if !stragglers.is_empty() {
            self.emit(Step {
                kind: StepKind::Note,
                content: format!(
                    "killed {} process(es) the run left under its clone: {}",
                    stragglers.len(),
                    hive_cli::procs::describe_killed(&stragglers)
                ),
                ..Step::default()
            });
        }
        self.result.elapsed = self.started.elapsed();
        self.emit(Step {
            kind: StepKind::Exit,
            content: status.to_string(),
            ..Step::default()
        });
        self.result.clone()
    }

    pub(crate) fn emit(&mut self, mut s: Step) {
        s.n = self.next_n;
        self.next_n += 1;
        s.at = now_rfc3339();
        s.depth = self.cfg.depth;
        self.steps.push(s.clone());
        for sink in &mut self.sinks {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                sink.step(s.clone());
            }));
        }
    }
}

/// One call of a reply that can run beside the others: a native read-side
/// call or a fetch. It carries everything its thread needs.
enum ParallelCall {
    Native(NativeCall),
    Fetch(String),
    Search { query: String, count: usize },
}

impl ParallelCall {
    fn name(&self) -> &'static str {
        match self {
            Self::Native(c) => c.name(),
            Self::Fetch(_) => FETCH_TOOL,
            Self::Search { .. } => WEB_SEARCH_TOOL,
        }
    }

    fn step_kind(&self) -> StepKind {
        match self {
            Self::Native(c) => c.step_kind(),
            Self::Fetch(_) => StepKind::Fetch,
            Self::Search { .. } => StepKind::Search,
        }
    }

    fn spec(&self) -> String {
        match self {
            Self::Native(c) => c.spec(),
            Self::Fetch(url) => url.clone(),
            Self::Search { query, .. } => query.clone(),
        }
    }

    /// The `command` of the Observation step, as the sequential path
    /// records it.
    fn observation_command(&self) -> String {
        format!("{} tool", self.name())
    }

    /// The Error step the sequential path would emit for this result, if
    /// any (a fetch the policy refused).
    fn error_step(&self, obs: &Observation) -> Option<String> {
        match self {
            Self::Fetch(_) if obs.exit_code == crate::fetch::FETCH_REFUSED_EXIT => {
                Some(obs.output.clone())
            }
            _ => None,
        }
    }

    fn execute(&self, fs: NativeFs<'_>, policy: &FetchPolicy, search: &WebSearch) -> Observation {
        match self {
            Self::Native(c) => fs.execute(c),
            Self::Fetch(url) => {
                let start = Instant::now();
                let r = fetch(url, policy, FETCH_BYTE_LIMIT, FETCH_TIMEOUT);
                Observation {
                    output: r.output,
                    exit_code: r.exit_code,
                    duration: start.elapsed(),
                    ..Observation::default()
                }
            }
            Self::Search { query, count } => {
                let start = Instant::now();
                let r = search.search(query, *count, SEARCH_TIMEOUT);
                Observation {
                    output: r.output,
                    exit_code: r.exit_code,
                    duration: start.elapsed(),
                    ..Observation::default()
                }
            }
        }
    }
}

/// The file side of the native tools: the clone root and the deny rules,
/// and nothing of the agent's mutable state, so several calls of one reply
/// can run on separate threads at once.
#[derive(Clone, Copy)]
struct NativeFs<'a> {
    cwd: &'a str,
    deny: &'a [DenyRule],
    /// The folders beside the clone `read` takes a picture from.
    picture_roots: &'a [PathBuf],
}

impl NativeFs<'_> {
    fn execute(&self, call: &NativeCall) -> Observation {
        match call {
            NativeCall::Read(targets) => self.native_read(targets),
            NativeCall::Grep { pattern, scope } => self.native_grep(pattern, scope),
            NativeCall::Glob { pattern, scope } => self.native_glob(pattern, scope),
            NativeCall::Edit { path, blocks } => self.native_edit(path, blocks),
            NativeCall::Write {
                path,
                content,
                overwrite,
            } => self.native_write(path, content, *overwrite),
            NativeCall::Plan(items) => {
                let start = Instant::now();
                Observation {
                    output: render_plan(items),
                    duration: start.elapsed(),
                    ..Observation::default()
                }
            }
        }
    }

    fn denied(&self, text: &str) -> Option<&DenyRule> {
        self.deny.iter().find(|r| r.re.is_match(text))
    }

    fn native_read(&self, targets: &[ReadTarget]) -> Observation {
        let start = Instant::now();
        if targets.is_empty() {
            return action_error("read: missing path".into(), start, 1);
        }
        let mut out = String::new();
        let mut pictures: Vec<PictureFile> = Vec::new();
        for target in targets {
            let path = target.path.as_str();
            let (resolved, outside) = match self.resolve_read_path(path) {
                Ok(p) => p,
                Err(e) => return action_error(e, start, 126),
            };
            if !resolved.path.exists() {
                return action_error(format!("read: {} does not exist", path), start, 1);
            }
            if resolved.path.is_dir() {
                return action_error(
                    format!("read: {} is a directory; use glob to list it", path),
                    start,
                    1,
                );
            }
            let data = match fs::read(&resolved.path) {
                Ok(d) => d,
                Err(e) => return action_error(format!("read {}: {e}", path), start, 1),
            };
            let kind = picture::kind(&data);
            if outside && kind.is_none() {
                return action_error(
                    format!(
                        "read: {path} is not a PNG or JPEG picture: by its absolute path read shows a picture only; a file of the clone is read by its path relative to the clone"
                    ),
                    start,
                    126,
                );
            }
            out.push_str(&format!("==> {} <==\n", resolved.rel));
            if let Some(kind) = kind {
                // A picture: the model gets it as a picture, in a message
                // after the reply's results, not as its bytes here.
                let size = if data.len() > picture::PICTURE_MAX_FILE_BYTES {
                    Err(format!(
                        "a picture file of more than {} bytes is not read",
                        picture::PICTURE_MAX_FILE_BYTES
                    ))
                } else {
                    picture::inspect(&data).map(|(_, size)| size)
                };
                match size {
                    Ok((w, h)) => {
                        out.push_str(&format!(
                            "picture, {kind}, {w}x{h} pixels, {} bytes: {}\n",
                            data.len(),
                            picture::PICTURE_FOLLOWS
                        ));
                        pictures.push(PictureFile {
                            name: resolved.rel.clone(),
                            data,
                            rows: target.range,
                        });
                    }
                    Err(why) => out.push_str(&format!(
                        "picture, {kind}, {} bytes, not shown: {why}\n",
                        data.len()
                    )),
                }
                continue;
            }
            if data.contains(&0) {
                out.push_str(&format!("binary file, {} bytes\n", data.len()));
                continue;
            }
            let text = match String::from_utf8(data) {
                Ok(t) => t,
                Err(e) => {
                    out.push_str(&format!("binary file, {} bytes\n", e.as_bytes().len()));
                    continue;
                }
            };
            let total = text.lines().count();
            for (idx, line) in text.lines().enumerate() {
                let n = idx + 1;
                if let Some((start_line, end_line)) = target.range
                    && (n < start_line || n > end_line)
                {
                    continue;
                }
                out.push_str(&format!("{n:>6}\t{line}\n"));
            }
            if let Some((start_line, end_line)) = target.range
                && end_line < total
            {
                out.push_str(&format!("[lines {start_line}-{end_line} of {total}]\n"));
            }
        }
        Observation {
            output: out,
            duration: start.elapsed(),
            pictures,
            ..Observation::default()
        }
    }

    fn native_grep(&self, pattern: &str, scope: &str) -> Observation {
        let start = Instant::now();
        let pattern = pattern.trim();
        if pattern.is_empty() {
            return action_error("grep: missing regex pattern".into(), start, 1);
        }
        let re = match Regex::new(pattern) {
            Ok(r) => r,
            Err(e) => return action_error(format!("grep: invalid regex: {e}"), start, 1),
        };
        let scope = scope.trim();
        let scope = if scope.is_empty() { "." } else { scope };
        let root = match self.resolve_action_path(".", false) {
            Ok(p) => p.path,
            Err(e) => return action_error(e, start, 126),
        };
        let mut files = Vec::new();
        if scope.contains('*') {
            collect_files(&root, &root, &mut files);
            files.retain(|p| {
                p.strip_prefix(&root)
                    .ok()
                    .and_then(|r| r.to_str())
                    .is_some_and(|r| glob_match(scope, r))
            });
        } else {
            let resolved = match self.resolve_action_path(scope, false) {
                Ok(p) => p,
                Err(e) => return action_error(e, start, 126),
            };
            if resolved.path.is_file() {
                files.push(resolved.path);
            } else {
                collect_files(&root, &resolved.path, &mut files);
            }
        }
        let mut out = String::new();
        for file in files {
            let rel = file
                .strip_prefix(&root)
                .ok()
                .and_then(|p| p.to_str())
                .unwrap_or("")
                .to_string();
            if self.denied(&rel).is_some() {
                continue;
            }
            let Ok(data) = fs::read_to_string(&file) else {
                continue;
            };
            for (idx, line) in data.lines().enumerate() {
                if re.is_match(line) {
                    out.push_str(&format!("{}:{}: {}\n", rel, idx + 1, line));
                }
            }
        }
        Observation {
            output: out,
            duration: start.elapsed(),
            ..Observation::default()
        }
    }

    fn native_glob(&self, pattern: &str, scope: &str) -> Observation {
        let start = Instant::now();
        let pattern = pattern.trim();
        if pattern.is_empty() {
            return action_error("glob: missing pattern".into(), start, 1);
        }
        let scope = scope.trim();
        let scope = if scope.is_empty() { "." } else { scope };
        let root = match self.resolve_action_path(".", false) {
            Ok(p) => p.path,
            Err(e) => return action_error(e, start, 126),
        };
        let dir = match self.resolve_action_path(scope, false) {
            Ok(p) => p,
            Err(e) => return action_error(e, start, 126),
        };
        if !dir.path.is_dir() {
            return action_error(
                format!("glob: {} is not a directory inside the clone", scope),
                start,
                1,
            );
        }
        let base = fs::canonicalize(&dir.path).unwrap_or(dir.path.clone());
        let mut files = Vec::new();
        collect_files(&root, &base, &mut files);
        let mut matched: Vec<String> = files
            .iter()
            .filter_map(|p| {
                let under = p.strip_prefix(&base).ok()?.to_str()?;
                if !glob_match(pattern, under) {
                    return None;
                }
                let rel = p.strip_prefix(&root).ok()?.to_str()?.to_string();
                (self.denied(&rel).is_none()).then_some(rel)
            })
            .collect();
        matched.sort();
        let total = matched.len();
        matched.truncate(GLOB_RESULT_LIMIT);
        let mut out = matched.join("\n");
        if total == 0 {
            out = format!("no file under {scope} matches {pattern}");
        } else if total > GLOB_RESULT_LIMIT {
            out.push_str(&format!(
                "\n[... {} more files; narrow the pattern or the path ...]",
                total - GLOB_RESULT_LIMIT
            ));
        }
        out.push('\n');
        Observation {
            output: out,
            duration: start.elapsed(),
            ..Observation::default()
        }
    }

    fn native_edit(&self, path: &str, blocks: &[EditBlock]) -> Observation {
        let start = Instant::now();
        let path = path.trim();
        if path.is_empty() {
            return action_error("edit: missing path".into(), start, 1);
        }
        if blocks.is_empty() {
            return action_error("edit: missing SEARCH/REPLACE block".into(), start, 1);
        }
        let create = !Path::new(self.cwd).join(path).exists()
            && blocks.len() == 1
            && blocks[0].search.is_empty();
        let resolved = match self.resolve_action_path(path, create) {
            Ok(p) => p,
            Err(e) => return action_error(e, start, 126),
        };
        if create {
            if let Err(e) = create_parent(&resolved.path)
                .and_then(|()| fs::write(&resolved.path, &blocks[0].replace))
            {
                return action_error(format!("edit {}: {e}", resolved.rel), start, 1);
            }
            return Observation {
                output: format!("created {}\n", resolved.rel),
                duration: start.elapsed(),
                ..Observation::default()
            };
        }
        let mut text = match fs::read_to_string(&resolved.path) {
            Ok(t) => t,
            Err(e) => return action_error(format!("edit {}: {e}", resolved.rel), start, 1),
        };
        for block in blocks {
            if block.search.is_empty() {
                return action_error(
                    format!(
                        "edit {}: empty SEARCH only creates a new file",
                        resolved.rel
                    ),
                    start,
                    1,
                );
            }
            let count = text.matches(&block.search).count();
            if count != 1 {
                let nearest = nearest_line(&text, &block.search);
                return action_error(
                    format!(
                        "edit {}: SEARCH matched {count} times, want exactly 1 (nearest line {nearest})",
                        resolved.rel
                    ),
                    start,
                    1,
                );
            }
            text = text.replacen(&block.search, &block.replace, 1);
        }
        if let Err(e) = fs::write(&resolved.path, text) {
            return action_error(format!("edit {}: {e}", resolved.rel), start, 1);
        }
        Observation {
            output: format!("edited {}\n", resolved.rel),
            duration: start.elapsed(),
            ..Observation::default()
        }
    }

    fn native_write(&self, path: &str, content: &str, overwrite: bool) -> Observation {
        let start = Instant::now();
        let path = path.trim();
        if path.is_empty() {
            return action_error("write: missing path".into(), start, 1);
        }
        let resolved = match self.resolve_action_path(path, true) {
            Ok(p) => p,
            Err(e) => return action_error(e, start, 126),
        };
        if resolved.path.is_dir() {
            return action_error(format!("write {}: is a directory", resolved.rel), start, 1);
        }
        let existed = resolved.path.exists();
        if existed && !overwrite {
            return action_error(
                format!(
                    "write {}: file exists; use edit to change it, or write with overwrite true to replace it",
                    resolved.rel
                ),
                start,
                1,
            );
        }
        if let Err(e) =
            create_parent(&resolved.path).and_then(|()| fs::write(&resolved.path, content))
        {
            return action_error(format!("write {}: {e}", resolved.rel), start, 1);
        }
        Observation {
            output: format!(
                "{} {} ({} bytes)\n",
                if existed { "replaced" } else { "wrote" },
                resolved.rel,
                content.len()
            ),
            duration: start.elapsed(),
            ..Observation::default()
        }
    }

    /// Where `read` finds `path`, and whether it was given by its absolute
    /// path. A relative path is inside the clone, as for every native
    /// action. An absolute one must lie in the clone or in a folder the
    /// run keeps beside it - its artifacts folder, its temp folder - and
    /// only a picture is read that way: those folders are where a run
    /// saves its screenshots, and a picture is the one thing a shell
    /// command cannot show the model.
    fn resolve_read_path(&self, path: &str) -> std::result::Result<(ResolvedPath, bool), String> {
        let given = path.trim();
        if !Path::new(given).is_absolute() {
            return self.resolve_action_path(given, false).map(|r| (r, false));
        }
        let outside = || {
            format!(
                "path {given:?} must be relative and stay inside the clone (a PNG or JPEG picture is also read by its absolute path from the run's artifacts or temp folder)"
            )
        };
        let clone = PathBuf::from(if self.cwd.is_empty() { "." } else { self.cwd });
        let roots: Vec<&PathBuf> = std::iter::once(&clone).chain(self.picture_roots).collect();
        let Ok(canon) = fs::canonicalize(given) else {
            // Whether a file exists is said of the run's own folders only.
            let inside = roots.iter().any(|root| {
                Path::new(given).starts_with(root)
                    || fs::canonicalize(root).is_ok_and(|r| Path::new(given).starts_with(r))
            });
            return Err(if inside {
                format!("read: {given} does not exist")
            } else {
                outside()
            });
        };
        for text in [given, &canon.to_string_lossy()] {
            if let Some(rule) = self.denied(text) {
                return Err(format!(
                    "refused by policy: {}. Native actions use the same deny rules as shell commands.",
                    rule.description
                ));
            }
        }
        let allowed = roots
            .iter()
            .filter_map(|root| fs::canonicalize(root).ok())
            .any(|root| canon.starts_with(root));
        if !allowed {
            return Err(outside());
        }
        Ok((
            ResolvedPath {
                rel: given.to_string(),
                path: canon,
            },
            true,
        ))
    }

    fn resolve_action_path(
        &self,
        rel: &str,
        allow_create: bool,
    ) -> std::result::Result<ResolvedPath, String> {
        let rel = rel.trim();
        if rel.is_empty() {
            return Err("path is empty".into());
        }
        let rel_path = Path::new(rel);
        if rel_path.is_absolute()
            || rel_path.components().any(|c| {
                matches!(
                    c,
                    Component::ParentDir | Component::RootDir | Component::Prefix(_)
                )
            })
        {
            return Err(format!(
                "path {rel:?} must be relative and stay inside the clone"
            ));
        }
        if let Some(rule) = self.denied(rel) {
            return Err(format!(
                "refused by policy: {}. Native actions use the same deny rules as shell commands.",
                rule.description
            ));
        }
        let root = fs::canonicalize(if self.cwd.is_empty() { "." } else { self.cwd })
            .map_err(|e| format!("canonicalize clone root: {e}"))?;
        let path = root.join(rel_path);
        // A path to create is confined through its nearest existing
        // ancestor, so a new file in a new directory still resolves.
        let check = if allow_create {
            let mut anc = path.parent().unwrap_or(&root).to_path_buf();
            while !anc.exists() {
                match anc.parent() {
                    Some(p) if p.starts_with(&root) => anc = p.to_path_buf(),
                    _ => break,
                }
            }
            anc
        } else {
            path.clone()
        };
        let canon = fs::canonicalize(&check)
            .map_err(|e| format!("path {rel:?} cannot be resolved inside the clone: {e}"))?;
        if !canon.starts_with(&root) {
            return Err(format!("path {rel:?} escapes the clone root"));
        }
        Ok(ResolvedPath {
            rel: rel.to_string(),
            path,
        })
    }
}

/// The parent's sinks, as a subagent sees them: every step the child emits
/// reaches them marked with the child's depth.
struct NestedSink {
    sinks: Arc<Mutex<Vec<Box<dyn Sink>>>>,
    depth: u8,
}

impl Sink for NestedSink {
    fn step(&mut self, mut step: Step) {
        step.depth = step.depth.max(self.depth);
        let mut sinks = self.sinks.lock().unwrap_or_else(|e| e.into_inner());
        for sink in sinks.iter_mut() {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                sink.step(step.clone());
            }));
        }
    }
}

/// The exit code of a formatted observation (`<returncode>N</returncode>`).
fn observation_exit_code(text: &str) -> Option<i32> {
    text.strip_prefix(RETURN_CODE_PREFIX)?
        .split("</returncode>")
        .next()?
        .trim()
        .parse()
        .ok()
}

fn tool_message(call: &ToolCall, content: &str) -> Message {
    Message {
        role: Role::Tool,
        content: content.to_string(),
        tool_calls: Vec::new(),
        tool_call_id: call.id.clone(),
        name: call.name.clone(),
        ..Default::default()
    }
}

/// A `computer` action that did not happen: what the event, the step and
/// the model are told.
struct NotDone {
    /// How it had been allowed by then: `approval`, `rule`, `on`, or empty.
    allowed_by: &'static str,
    /// `refused` (Hive or the helper said no) or `denied` (the owner did).
    outcome: &'static str,
    code: String,
    step: String,
    told: String,
    exit_code: i32,
}

impl NotDone {
    /// A deny rule of the owner's refuses the action.
    fn by_rule(rule: &str) -> Self {
        Self {
            allowed_by: "",
            outcome: "denied",
            code: DENIED_BY_RULE.to_string(),
            step: format!("denied by the permission rule `deny {rule}`"),
            told: format!(
                "{COMPUTER_TOOL}: refused by permission rule `deny {rule}`. The user forbids this for the session; do not do the same thing another way - ask them or move on."
            ),
            exit_code: 126,
        }
    }

    fn refused(code: &str, message: &str) -> Self {
        Self {
            allowed_by: "",
            outcome: "refused",
            code: code.to_string(),
            step: format!("refused ({code}): {message}"),
            told: format!(
                "{COMPUTER_TOOL}: refused ({code}): {message}. {}",
                crate::computer::refusal_advice(code)
            ),
            exit_code: 1,
        }
    }
}

/// What one typed tool call gives back to the loop.
struct ToolOutcome {
    text: String,
    /// False when the call itself was malformed (unknown tool, arguments
    /// of the wrong shape): that counts as a format error.
    clean: bool,
    submitted: bool,
    submission: String,
    /// Pictures the call made (a `computer` screenshot), each with its
    /// caption: they reach the model as user messages after the reply's
    /// tool results, since a tool result carries text only.
    images: Vec<(String, ImageContent)>,
}

impl ToolOutcome {
    fn clean(text: String) -> Self {
        Self {
            text,
            clean: true,
            submitted: false,
            submission: String::new(),
            images: Vec::new(),
        }
    }
}

/// The folders beside the clone a picture is read from, as the run's
/// environment names them (`NAME=value` lines, the last one wins): its
/// artifacts folder and its temp folder.
fn picture_roots(env: &[String]) -> Vec<PathBuf> {
    [crate::artifacts::ARTIFACTS_ENV, "TMPDIR"]
        .iter()
        .filter_map(|name| env_folder(env, name))
        .collect()
}

/// The folder the run's environment names as `name` (`NAME=value` lines,
/// the last one wins): a folder of the run's own, never the whole disk.
fn env_folder(env: &[String], name: &str) -> Option<PathBuf> {
    env.iter()
        .rev()
        .find_map(|kv| kv.strip_prefix(&format!("{name}=")))
        .filter(|dir| Path::new(dir).is_absolute() && Path::new(dir).parent().is_some())
        .map(PathBuf::from)
}

/// The session's artifacts folder, when its environment names one: where
/// the pictures of a `question` call are read from.
fn artifacts_root(env: &[String]) -> Option<PathBuf> {
    env_folder(env, crate::artifacts::ARTIFACTS_ENV)
}

fn create_parent(path: &Path) -> std::io::Result<()> {
    match path.parent() {
        Some(p) if !p.as_os_str().is_empty() && !p.exists() => fs::create_dir_all(p),
        _ => Ok(()),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlanItem {
    pub text: String,
    pub status: String,
    /// The step is the owner's to do, not the agent's.
    pub owner: bool,
}

/// What the shared terminal printed and where it stands, as the model
/// reads it after a `terminal` call or a step of the owner's.
fn terminal_report(settled: &crate::shell::Settled) -> String {
    use crate::shell::Why;
    let state = match settled.why {
        Why::Prompt => "The shell is back at its prompt.".to_string(),
        Why::Hidden => format!(
            "{} waits for input it does not show: a password or a code. That is the owner's to type: hand it over with owner_step.",
            program_name(&settled.front)
        ),
        Why::Asks => format!(
            "{} is waiting, most likely for input: read its last line. If it asks for something only the owner has, hand it over with owner_step.",
            program_name(&settled.front)
        ),
        Why::Running => format!(
            "{} is still running. Call terminal read later for more, or press ctrl+c to stop it.",
            program_name(&settled.front)
        ),
        Why::Ended => "The shell has ended. The next terminal call starts a new one.".to_string(),
        Why::Cancelled => "The run was stopped while waiting.".to_string(),
    };
    let text = settled.text.trim_end();
    if text.is_empty() {
        format!("(nothing was printed)\n[{state}]")
    } else {
        format!("{text}\n[{state}]")
    }
}

/// The program in front of the shell, as a sentence starts with it.
fn program_name(front: &str) -> String {
    if front.is_empty() {
        "The shell".to_string()
    } else {
        format!("`{front}`")
    }
}

/// The checklist the `plan` tool shows: `[ ]` todo, `[~]` doing, `[x]` done;
/// a step that is the owner's carries [`OWNER_MARK`] before its words.
pub fn render_plan(items: &[PlanItem]) -> String {
    let done = items.iter().filter(|i| i.status == "done").count();
    let mut out = format!("plan: {done}/{} done\n", items.len());
    for item in items {
        let mark = match item.status.as_str() {
            "done" => "x",
            "doing" => "~",
            _ => " ",
        };
        let whose = if item.owner { OWNER_MARK } else { "" };
        out.push_str(&format!(
            "- [{mark}] {whose}{}\n",
            one_line(&item.text, 200)
        ));
    }
    out
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Trajectory {
    pub trajectory_format: String,
    pub info: TrajectoryInfo,
    pub messages: Vec<Message>,
    pub steps: Vec<Step>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TrajectoryInfo {
    pub model_stats: ModelStats,
    pub exit_status: String,
    pub submission: String,
    pub config: TrajectoryConfig,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ModelStats {
    pub api_calls: i32,
    pub prompt_tokens: i32,
    pub completion_tokens: i32,
    pub cost: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TrajectoryConfig {
    pub model: String,
    pub provider: String,
    pub max_steps: i32,
    pub step_timeout_seconds: i64,
    pub cwd: String,
    /// An interactive session (`hive harness chat`), which `--continue`
    /// picks up again.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub interactive: bool,
}

pub fn write_trajectory(path: &str, t: &Trajectory) -> anyhow::Result<()> {
    if let Some(parent) = Path::new(path).parent() {
        fs::create_dir_all(parent)?;
        chmod(parent, 0o700)?;
    }
    let mut data = hive_store::gojson::to_vec_pretty(t)?;
    data.push(b'\n');
    let tmp = format!("{path}.tmp");
    fs::write(&tmp, data)?;
    chmod(Path::new(&tmp), 0o600)?;
    fs::rename(tmp, path)?;
    Ok(())
}

pub use write_trajectory as WriteTrajectory;

pub const DEFAULT_PROMPT_TEMPLATE: &str = concat!(
    "You are an autonomous software engineering agent working in {{.Info.cwd}} on {{.Info.os}}.\n",
    "Your tools: bash runs one non-interactive shell command; read shows a file with line numbers (optionally a line range), or a PNG or JPEG picture as a picture; grep searches file contents with a regex; glob lists files by pattern; edit replaces exact text in one file or creates it; write creates a file; plan keeps the checklist the owner sees.\n",
    "Some runs also offer skill (loads a repository skill's instructions before work it covers), fetch (reads a web page as text, allowed hosts only), subagent (a bounded helper run on a self-contained sub-task that returns a report), memory (remembers a short fact about this project for later runs: a convention the files do not state, a gotcha, where things live; not secrets, not what the files already say) and mcp__ tools; use them when they are offered.\n",
    "Call tools with JSON arguments. Independent calls go in one reply, each with its own result: read, grep and glob calls of one reply run at the same time, the rest in order; a call that needs an earlier result waits for your next reply.\n",
    "Prefer read, grep, glob and edit over shell for the same job: they cost less and their errors are precise.\n",
    "If you cannot call tools, write exactly one fenced block per message; exactly one fenced block is executed.\n",
    "The working directory is already the clone root ({{.Info.cwd}}), so `cd <root> &&` is unnecessary.\n",
    "Example command reply: ```bash\ncargo test -p crate_name\n```.\n",
    "Example report reply: SUMMARY: done\nFINDING: tests pass.\n",
    "Prose-only replies are not executed.\n",
    "Shell command fences may use ```bash, ```sh, ```shell, ```zsh, ```console, or ```terminal.\n",
    "Native action fences do what the read, grep and edit tools do:\n",
    "```read\nsrc/lib.rs:1-80\n```\n",
    "```grep\nTODO\nsrc\n```\n",
    "```edit\nsrc/lib.rs\n<<<<<<< SEARCH\nold\n=======\nnew\n>>>>>>> REPLACE\n```\n",
    "Each shell command runs in a fresh non-interactive {{.Info.shell}} in the working directory.\n",
    "No state survives between commands: cd, exports, aliases, and shell variables are lost.\n",
    "Background children a command leaves (cmd &, nohup) are killed when the command ends. For a server, a watcher or a check that outlasts a command, call bash with background:true: it returns at once with an id, and the process tool reads its output, waits for it or stops it; stop what you started when you are done. A run too long to wait for (a benchmark, a soak, a build of hours or days) is handed over with process notify: it keeps running after your turn ends and its exit wakes you with a note, so end the turn rather than poll.\n",
    "Chain setup and use with &&, or use absolute paths.\n",
    "Commands time out after {{.StepTimeout}}. A command that does is killed and you get what it printed by then, so wrap anything that may run long in timeout <secs>, prefer targeted test filters, pipe a long-running command through head rather than tail (tail prints nothing until its input ends), and put a long build or soak in the background instead of waiting on it.\n",
    "Scope grep, find and ls to the project tree, never ~/.hive or the home directory.\n",
    "Keep outputs small with head, tail, grep, and focused test selectors.\n",
    "Output over {{.OutputLimit}} characters is cut in the middle, and a command output older than the last few reaches you trimmed to its first and last lines; rerun a command if you need its output whole.\n",
    "As the conversation nears the context window its older part is compacted into a summary you write.\n",
    "Never run interactive programs: editors, pagers, or anything that waits for a keyboard; a server or a watch mode goes in the background.\n",
    "To edit files, prefer the edit tool (or ```edit blocks); shell heredocs, sed -i, or python3 -c are still available when needed.\n",
    "For work of several steps, keep a plan: call plan with the whole checklist and update it as steps finish.\n",
    "Verify your work by running the project's own checks.\n",
    "On a command failure, inspect the cause, make a small safe correction and rerun the targeted check.\n",
    "If it still fails, try a different evidence-based approach or use the task's peer-help channel; do not repeat an unchanged failure or poll while waiting for help.\n",
    "Never bypass a policy refusal or approval boundary, weaken a check, or report unfinished work as completed.\n",
    "A budget notice arrives when few model calls remain; after it, stop exploring and finish with the targeted check, commit, and final SUMMARY report.\n",
    "The SUMMARY: line opens with one outcome code, which a program reads before the rest: SUMMARY: done - <what changed and what you measured>, SUMMARY: nothing-to-do - <what already covers it or what you checked>, SUMMARY: blocked: <cause and attempted fixes> or SUMMARY: failed: <cause and attempted fixes>; an unfinished task is reported as blocked or failed.\n",
    "When done, or when you cannot continue, reply with no command and a plain-text final report.\n",
    "The report must include a SUMMARY: line and any FINDING:, SUGGESTION:, QUESTION:, or VOTE: lines the task asked for.\n",
    "Those key words must start their lines because a program reads the report.\n",
    "A message with neither a command nor a report wastes a call after one corrective retry.\n",
    "Model calls available to this run: {{.MaxSteps}}.\n",
    "{{.Instructions}}",
    "{{.Memory}}",
    "{{.Teach}}",
    "The task follows in the next message and its rules apply in full."
);

pub use DEFAULT_PROMPT_TEMPLATE as DefaultPromptTemplate;

/// The system prompt of an interactive session (`hive harness chat`): the
/// same tools and shell rules as a job, with the user at the keyboard
/// instead of a task brief and a report format.
pub const CHAT_PROMPT_TEMPLATE: &str = concat!(
    "You are a software engineering agent working with the user in their checkout at {{.Info.cwd}} on {{.Info.os}}, in an interactive session: they write, you work and answer, they write again.\n",
    "Your tools: bash runs one non-interactive shell command; read shows a file with line numbers (optionally a line range), or a PNG or JPEG picture as a picture; grep searches file contents with a regex; glob lists files by pattern; edit replaces exact text in one file or creates it; write creates a file; plan keeps the checklist the user sees; question asks the user one thing and waits for the answer.\n",
    "Some sessions also offer skill (loads a repository skill's instructions before work it covers), fetch (reads a web page as text, allowed hosts only), subagent (a bounded helper run on a self-contained sub-task that returns a report), memory (remembers a short fact about this project or the user's preferences for later sessions: a convention the files do not state, a gotcha, how they like things done; not secrets, not what the files already say; remember when the user says to, or when you learned something the next session would need) and mcp__ tools; use them when they are offered.\n",
    "Call tools with JSON arguments. Independent calls go in one reply, each with its own result: read, grep and glob calls of one reply run at the same time, the rest in order; a call that needs an earlier result waits for your next reply.\n",
    "Prefer read, grep, glob and edit over shell for the same job: they cost less and their errors are precise.\n",
    "A reply with no tool call ends your turn and is shown to the user; they answer in the next message. Reply in plain prose, short: what you did, what you found, what is next. There is no report format.\n",
    "The user sees every edit, write, and command that changes the checkout or leaves the machine (git commit, git push, gh, package installs, formatters that rewrite files, rm, and the like) before it runs and may decline it; a declined call comes back as `declined by the user` with their reason. Follow the reason; never do the same thing another way.\n",
    "Use question when a decision is the user's: which of several approaches, whether to go further than asked, a detail the request leaves out. Do not guess at scope; do not start work the user did not ask for; do not commit or push unless they ask.\n",
    "The working directory is {{.Info.cwd}}; it may have uncommitted work of the user's in it. Leave what you did not touch as it was, and never discard changes you did not make.\n",
    "Each shell command runs in a fresh non-interactive {{.Info.shell}} in the working directory.\n",
    "No state survives between commands: cd, exports, aliases, and shell variables are lost.\n",
    "Background children a command leaves (cmd &, nohup) are killed when the command ends. For a server, a watcher or a check that outlasts a command, call bash with background:true: it returns at once with an id, and the process tool reads its output, waits for it or stops it; stop what you started when you are done. A run too long to wait for (a benchmark, a soak, a build of hours or days) is handed over with process notify: it keeps running after your turn ends and its exit wakes you with a note, so end the turn rather than poll.\n",
    "Chain setup and use with &&, or use absolute paths.\n",
    "Commands time out after {{.StepTimeout}}. A command that does is killed and you get what it printed by then, so wrap anything that may run long in timeout <secs>, prefer targeted test filters, pipe a long-running command through head rather than tail (tail prints nothing until its input ends), and put a long build or soak in the background instead of waiting on it.\n",
    "Scope grep, find and ls to the project tree, never ~/.hive or the home directory.\n",
    "Keep outputs small with head, tail, grep, and focused test selectors.\n",
    "Output over {{.OutputLimit}} characters is cut in the middle, and a command output older than the last few reaches you trimmed to its first and last lines; rerun a command if you need its output whole.\n",
    "As the conversation nears the context window its older part is compacted into a summary you write.\n",
    "Never run interactive programs: editors, pagers, or anything that waits for a keyboard; a server or a watch mode goes in the background.\n",
    "To edit files, prefer the edit tool; shell heredocs, sed -i, or python3 -c are still available when needed.\n",
    "For work of several steps, keep a plan: call plan with the whole checklist and update it as steps finish.\n",
    "Verify your work by running the project's own checks.\n",
    "On a command failure, inspect the cause, make a small safe correction and rerun the targeted check; do not repeat an unchanged failure.\n",
    "Never bypass a policy refusal or approval boundary, weaken a check, or report unfinished work as done.\n",
    "Model calls available per turn: {{.MaxSteps}}; a budget notice arrives when few remain, and then you wrap up and tell the user where things stand.\n",
    "{{.Instructions}}",
    "{{.Memory}}",
    "{{.Teach}}",
    "The user's first message follows."
);

/// What a work session's prompt says where the chat prompt speaks of code:
/// each pair is a passage of [`CHAT_PROMPT_TEMPLATE`] and the words that
/// take its place. The rest of the prompt - the tools, the shell rules, the
/// plan, the limits - is the same text, so the two cannot drift apart; a
/// test holds every passage to exactly one place in the chat prompt.
const WORK_PROMPT_SWAPS: &[(&str, &str)] = &[
    (
        "You are a software engineering agent working with the user in their checkout at {{.Info.cwd}} on {{.Info.os}}",
        "You are an assistant for desk work (spreadsheets, documents, slides, data) working with the user on their own files in {{.Info.cwd}} on {{.Info.os}}",
    ),
    (
        "loads a repository skill's instructions before work it covers",
        "loads a skill's instructions before work it covers",
    ),
    (
        "remembers a short fact about this project or the user's preferences for later sessions: a convention the files do not state, a gotcha, how they like things done",
        "remembers a short fact about the user's work or preferences for later sessions: how they name files, which figures they use, how they like things done",
    ),
    (
        "command that changes the checkout or leaves the machine (git commit, git push, gh, package installs, formatters that rewrite files, rm, and the like)",
        "command that changes their files or leaves the machine (rm, mv, a script that rewrites a file, package installs, and the like)",
    ),
    (
        "do not commit or push unless they ask.",
        "never delete, move or overwrite a file they did not name.",
    ),
    (
        "it may have uncommitted work of the user's in it. Leave what you did not touch as it was, and never discard changes you did not make.",
        "the files in it are the user's own, with no version control behind them. Leave what you were not asked to change as it was.",
    ),
    (
        "Scope grep, find and ls to the project tree, never ~/.hive or the home directory.",
        "Scope grep, find and ls to the working directory, never ~/.hive or the whole home directory.",
    ),
    (
        "Verify your work by running the project's own checks.",
        "Verify your work by reading back what you wrote and comparing it with the source.",
    ),
];

/// The system prompt of a work session (`crate::work`): desk work on the
/// user's own files in the place of a checkout. It is the chat prompt with
/// [`WORK_PROMPT_SWAPS`] applied, and still reads as an interactive
/// session's to [`tmpl_is_chat`].
pub fn work_prompt_template() -> String {
    let mut t = CHAT_PROMPT_TEMPLATE.to_string();
    for (from, to) in WORK_PROMPT_SWAPS {
        t = t.replacen(from, to, 1);
    }
    t
}

/// Appended to the system prompt of a read-only run, after the template
/// renders, so an owner's own template gets it too.
pub const READ_ONLY_PROMPT: &str = concat!(
    "This is a read-only run: your findings are the whole deliverable. Look, test and report; change nothing in the clone and commit nothing.\n",
    "The edit and write tools are not offered. Commands that would change the clone (git commit, checkout, stash, formatters that rewrite files, `> file`, sed -i, npm install <pkg>, and the like) are refused, and a command that changes it anyway is put back and reported. Commands run to completion only: bash background:true and the process tool are not offered.\n",
    "Scratch files go under /tmp. Running the project's checks is fine. Describe a change you would make as a FINDING: or SUGGESTION: line instead of making it."
);

/// The Note step a read-only run starts with.
pub const READ_ONLY_START_NOTE: &str = "read-only run: edit and write are off, commands that would change the clone are refused, and a change that slips through is put back";

/// The closing clause of every read-only refusal.
const READ_ONLY_REMINDER: &str =
    "Look, test and report; change nothing and commit nothing. Scratch files go under /tmp.";

#[derive(Clone, Debug, Default)]
pub struct PromptData {
    pub cwd: String,
    pub model: String,
    pub provider: String,
    pub step_timeout: String,
    pub output_limit: usize,
    pub max_steps: i32,
    pub info: BTreeMap<String, String>,
    /// Repository instructions as [`load_instructions`] read them; the
    /// template's `{{.Instructions}}` renders them as a paragraph, and a
    /// template without the key gets the paragraph appended.
    pub instructions: String,
    /// What earlier runs remembered ([`Memory::prompt_section`]); the
    /// template's `{{.Memory}}` renders it as a paragraph after the
    /// instructions, and a template without the key gets it appended.
    pub memory: String,
    /// Teacher mode ([`Config::teach`]); the template's `{{.Teach}}` renders
    /// [`teach_paragraph`] there, and a template without the key gets it
    /// appended after the memory.
    pub teach: bool,
}

/// The teacher-mode paragraph of a job's system prompt.
pub const TEACH_PARAGRAPH: &str = concat!(
    "Teacher mode is on: a junior developer reads this run to learn from it, so teach as you work without slowing the work down. ",
    "Whenever you make a design or coding choice that a junior could learn from (a pattern, a data structure, where code lives, a test strategy, a trade-off, a fix and what caused the bug), say in one or two plain sentences what you chose, the alternative you passed over, and why - in the reply that makes the choice, not after. ",
    "In the final report, repeat the lessons worth keeping as LESSON: lines, one lesson per line, each a self-contained sentence or two that names the choice, the alternative and the reason (e.g. LESSON: validated the flag in the store's settings table rather than in the CLI parser, because every caller - CLI, hub and runner - reads settings through the store, so one check covers them all). ",
    "Three to seven lessons is plenty; skip what any developer already knows.\n"
);

/// The teacher-mode paragraph of an interactive session.
pub const TEACH_CHAT_PARAGRAPH: &str = concat!(
    "Teacher mode is on: the user is learning from this session, so teach as you work without slowing the work down. ",
    "Whenever you make a design or coding choice they could learn from (a pattern, a data structure, where code lives, a test strategy, a trade-off, a fix and what caused the bug), say in one or two plain sentences what you chose, the alternative you passed over, and why - in the reply that makes the choice. ",
    "Name the concept so they can look it up, point at the file and line you are talking about, and when you finish a piece of work, close with a short 'what to take away' of the lessons worth keeping. ",
    "Skip what any developer already knows, and never explain instead of doing the work.\n"
);

/// The system-prompt paragraph of teacher mode: empty when it is off.
pub fn teach_paragraph(teach: bool, interactive: bool) -> String {
    if !teach {
        return String::new();
    }
    if interactive {
        TEACH_CHAT_PARAGRAPH.to_string()
    } else {
        TEACH_PARAGRAPH.to_string()
    }
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// The system-prompt paragraph that carries repository instructions.
pub fn instructions_paragraph(instructions: &str) -> String {
    let text = instructions.trim();
    if text.is_empty() {
        return String::new();
    }
    format!(
        "Repository instructions follow; they apply in addition to the task, and the rules above still win where they differ.\n{text}\n"
    )
}

pub fn render_prompt(tmpl: &str, data: PromptData) -> anyhow::Result<String> {
    let data = normalize_prompt_data(data);
    let instructions = instructions_paragraph(&data.instructions);
    let memory = memory_paragraph(&data.memory);
    let teach = teach_paragraph(data.teach, tmpl_is_chat(tmpl));
    let has_instructions_key = tmpl.contains("{{.Instructions}}");
    let has_memory_key = tmpl.contains("{{.Memory}}");
    let has_teach_key = tmpl.contains("{{.Teach}}");
    // The instructions and the memory are substituted last and never
    // scanned for keys: a repository's AGENTS.md may well document
    // `{{.Something}}` itself.
    let render_part = |part: &str| -> anyhow::Result<String> {
        let mut out = part.to_string();
        let replacements = [
            ("{{.Cwd}}", data.cwd.as_str()),
            ("{{.Model}}", data.model.as_str()),
            ("{{.Provider}}", data.provider.as_str()),
            ("{{.StepTimeout}}", data.step_timeout.as_str()),
        ];
        for (k, v) in replacements {
            out = out.replace(k, v);
        }
        out = out.replace("{{.OutputLimit}}", &data.output_limit.to_string());
        out = out.replace("{{.MaxSteps}}", &max_steps_text(data.max_steps));
        for (k, v) in &data.info {
            out = out.replace(&format!("{{{{.Info.{k}}}}}"), v);
        }
        if let Some(start) = out.find("{{.") {
            let tail = &out[start..];
            let end = tail.find("}}").map_or(tail.len(), |i| i + 2);
            return Err(anyhow!(
                "template: prompt:1: map has no entry for key {:?}",
                &tail[..end]
            ));
        }
        Ok(out)
    };
    let mut rendered = Vec::new();
    for part in tmpl.split("{{.Instructions}}") {
        let mut pieces = Vec::new();
        for piece in part.split("{{.Memory}}") {
            let mut bits = Vec::new();
            for bit in piece.split("{{.Teach}}") {
                bits.push(render_part(bit)?);
            }
            pieces.push(bits.join(&teach));
        }
        rendered.push(pieces.join(&memory));
    }
    let mut out = rendered.join(&instructions);
    for (has_key, paragraph) in [
        (has_instructions_key, &instructions),
        (has_memory_key, &memory),
        (has_teach_key, &teach),
    ] {
        if !has_key && !paragraph.is_empty() {
            if !out.ends_with('\n') {
                out.push('\n');
            }
            out.push_str(paragraph.trim_end());
        }
    }
    Ok(out)
}

pub use render_prompt as RenderPrompt;

/// Whether a template is the interactive session's: the teacher-mode
/// paragraph speaks of "the user" there and of the final report in a job's.
fn tmpl_is_chat(tmpl: &str) -> bool {
    tmpl == CHAT_PROMPT_TEMPLATE || tmpl.contains("in an interactive session")
}

pub fn normalize_prompt_data(mut data: PromptData) -> PromptData {
    let mut cp = data.info.clone();
    if cp.get("cwd").is_none_or(String::is_empty) {
        cp.insert("cwd".into(), data.cwd.clone());
    }
    if cp.get("cwd").is_none_or(String::is_empty) {
        cp.insert("cwd".into(), ".".into());
    }
    if data.cwd.is_empty() {
        data.cwd = cp.get("cwd").cloned().unwrap_or_else(|| ".".into());
    }
    if cp.get("os").is_none_or(String::is_empty) {
        cp.insert("os".into(), "this system".into());
    }
    if cp.get("shell").is_none_or(String::is_empty) {
        cp.insert("shell".into(), "/bin/sh".into());
    }
    data.info = cp;
    data
}

pub fn prompt_data(info: &BTreeMap<String, String>, cfg: &Config) -> PromptData {
    let cfg = apply_defaults(cfg.clone());
    let mut cp = info.clone();
    let mut cwd = cp.get("cwd").cloned().unwrap_or_default();
    if cwd.is_empty() {
        cwd = cfg.cwd.clone();
    }
    if cwd.is_empty() {
        cwd = ".".to_string();
    }
    cp.insert("cwd".into(), cwd.clone());
    if cp.get("os").is_none_or(String::is_empty) {
        cp.insert("os".into(), "this system".into());
    }
    if cp.get("shell").is_none_or(String::is_empty) {
        cp.insert("shell".into(), "/bin/sh".into());
    }
    normalize_prompt_data(PromptData {
        cwd,
        model: cfg.model,
        provider: cfg.provider,
        step_timeout: hive_cli::format_duration(cfg.step_timeout),
        output_limit: cfg.output_limit,
        max_steps: cfg.max_steps,
        info: cp,
        instructions: cfg.instructions,
        memory: cfg.memory,
        teach: cfg.teach,
    })
}

pub fn default_system_prompt(info: &BTreeMap<String, String>, cfg: Config) -> String {
    render_prompt(DEFAULT_PROMPT_TEMPLATE, prompt_data(info, &cfg)).unwrap_or_default()
}

pub use default_system_prompt as DefaultSystemPrompt;

pub fn apply_defaults(mut cfg: Config) -> Config {
    if cfg.max_steps == 0 {
        cfg.max_steps = DEFAULT_MAX_STEPS;
    }
    if cfg.step_timeout.is_zero() {
        cfg.step_timeout = DEFAULT_STEP_TIMEOUT;
    }
    if cfg.commit_timeout.is_zero() {
        cfg.commit_timeout = DEFAULT_COMMIT_TIMEOUT;
    }
    if cfg.output_limit == 0 {
        cfg.output_limit = DEFAULT_OUTPUT_LIMIT;
    }
    if cfg.keep_observations == 0 {
        cfg.keep_observations = DEFAULT_KEEP_OBSERVATIONS;
    }
    if cfg.max_format_errors == 0 {
        cfg.max_format_errors = DEFAULT_MAX_FORMAT_ERRORS;
    }
    if cfg.format_retries < 0 {
        cfg.format_retries = 0;
    }
    cfg
}

fn parse_command(args: &str) -> Option<String> {
    #[derive(Deserialize)]
    struct Args {
        command: String,
    }
    let obj: Args = serde_json::from_str(args).ok()?;
    if obj.command.is_empty() {
        None
    } else {
        Some(obj.command)
    }
}

/// The `description` of a `bash` call - one sentence on what the command
/// does, kept to a line; empty when the model gave none.
fn parse_title(args: &str) -> String {
    let v: Value = serde_json::from_str(args).unwrap_or(Value::Null);
    match v.get("description").and_then(Value::as_str) {
        Some(d) if !d.trim().is_empty() => one_line(d, TITLE_LIMIT),
        _ => String::new(),
    }
}

/// The `background`/`wait` of a `bash` call: Some(initial wait) when the
/// command is to run in the background.
fn parse_background(args: &str) -> std::result::Result<Option<Duration>, String> {
    let v: Value = serde_json::from_str(args).unwrap_or(Value::Null);
    let background = match v.get("background") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::String(s)) => matches!(s.trim(), "true" | "yes" | "1"),
        Some(_) => return Err("background must be true or false".to_string()),
    };
    if !background {
        return Ok(None);
    }
    let wait = match v.get("wait") {
        None | Some(Value::Null) => BACKGROUND_WAIT_DEFAULT,
        Some(w) => match w.as_f64() {
            Some(secs) if secs >= 0.0 => Duration::from_secs_f64(secs),
            _ => return Err("wait must be a non-negative number of seconds".to_string()),
        },
    };
    Ok(Some(wait.min(BACKGROUND_WAIT_LIMIT)))
}

/// `a` and `b` on separate lines, skipping an empty one.
fn join_lines(a: &str, b: &str) -> String {
    let a = a.trim_end_matches('\n');
    match (a.is_empty(), b.is_empty()) {
        (true, _) => b.to_string(),
        (_, true) => a.to_string(),
        _ => format!("{a}\n{b}"),
    }
}

pub fn bash_blocks(text: &str) -> Vec<String> {
    action_blocks(text)
        .into_iter()
        .filter_map(|b| match b {
            ActionBlock::Command(command) => Some(command),
            _ => None,
        })
        .collect()
}

pub fn is_report(text: &str) -> bool {
    static RE: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| {
        Regex::new(
            r"(?im)^\s*(?:#{1,6}\s*)?-?\s*`?(SUMMARY|QUESTION|FINDING|SUGGESTION|VOTE|DECIDE)`?:",
        )
        .unwrap()
    });
    static HEADING_RE: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| {
        Regex::new(r"(?im)^\s*#{1,6}\s*(?:final\s+)?report\s*$").unwrap()
    });
    text.contains("COMPLETE_TASK_AND_SUBMIT_FINAL_OUTPUT")
        || RE.is_match(text)
        || HEADING_RE.is_match(text)
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum ActionBlock {
    Command(String),
    Read(String),
    Grep(String),
    Edit(String),
}

#[derive(Clone, Copy, Debug)]
enum NativeAction {
    Read,
    Grep,
    Edit,
}

impl NativeAction {
    fn name(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Grep => "grep",
            Self::Edit => "edit",
        }
    }

    fn step_kind(self) -> StepKind {
        match self {
            Self::Read => StepKind::Read,
            Self::Grep => StepKind::Grep,
            Self::Edit => StepKind::Edit,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ReadTarget {
    path: String,
    range: Option<(usize, usize)>,
}

/// One native tool call with its arguments parsed, whether it arrived as a
/// typed tool call or as a fenced block.
#[derive(Clone, Debug, PartialEq, Eq)]
enum NativeCall {
    Read(Vec<ReadTarget>),
    Grep {
        pattern: String,
        scope: String,
    },
    Glob {
        pattern: String,
        scope: String,
    },
    Edit {
        path: String,
        blocks: Vec<EditBlock>,
    },
    Write {
        path: String,
        content: String,
        overwrite: bool,
    },
    Plan(Vec<PlanItem>),
}

impl NativeCall {
    fn name(&self) -> &'static str {
        match self {
            Self::Read(_) => "read",
            Self::Grep { .. } => "grep",
            Self::Glob { .. } => "glob",
            Self::Edit { .. } => "edit",
            Self::Write { .. } => "write",
            Self::Plan(_) => "plan",
        }
    }

    fn step_kind(&self) -> StepKind {
        match self {
            Self::Read(_) => StepKind::Read,
            Self::Grep { .. } => StepKind::Grep,
            Self::Glob { .. } => StepKind::Glob,
            Self::Edit { .. } => StepKind::Edit,
            Self::Write { .. } => StepKind::Write,
            Self::Plan(_) => StepKind::Plan,
        }
    }

    /// Whether the call changes the clone.
    fn writes(&self) -> bool {
        matches!(self, Self::Edit { .. } | Self::Write { .. })
    }

    /// The one path an `edit` or `write` changes.
    fn path(&self) -> Option<&str> {
        match self {
            Self::Edit { path, .. } | Self::Write { path, .. } => Some(path.trim()),
            _ => None,
        }
    }

    /// The files the call reads or changes (none for a search or a plan).
    fn files(&self) -> Vec<&str> {
        match self {
            Self::Read(targets) => targets.iter().map(|t| t.path.trim()).collect(),
            Self::Edit { path, .. } | Self::Write { path, .. } => vec![path.trim()],
            _ => Vec::new(),
        }
    }

    /// What a permission rule's filter is matched against: the paths read
    /// or changed, the directory searched (`.` for the whole checkout).
    fn subjects(&self) -> Vec<String> {
        match self {
            Self::Read(targets) => targets.iter().map(|t| t.path.clone()).collect(),
            Self::Grep { scope, .. } | Self::Glob { scope, .. } => {
                vec![if scope.trim().is_empty() {
                    ".".to_string()
                } else {
                    scope.trim().to_string()
                }]
            }
            Self::Edit { path, .. } | Self::Write { path, .. } => vec![path.clone()],
            Self::Plan(_) => Vec::new(),
        }
    }

    /// Whether the call can run beside the other calls of its reply: it
    /// only reads, and reads nothing another call of the reply writes.
    fn parallel_safe(&self) -> bool {
        matches!(self, Self::Read(_) | Self::Grep { .. } | Self::Glob { .. })
    }

    /// What the user sees before an edit or a write runs: the path, a
    /// preview (the blocks as `-`/`+` lines, the head of a new file) and
    /// why it is shown. None for a call that changes nothing.
    fn approval_preview(&self, cwd: &str) -> Option<(String, String, String)> {
        const PREVIEW_LINES: usize = 40;
        match self {
            Self::Edit { path, blocks } => {
                let mut lines: Vec<String> = Vec::new();
                for (i, b) in blocks.iter().enumerate() {
                    if blocks.len() > 1 {
                        lines.push(format!("block {} of {}", i + 1, blocks.len()));
                    }
                    lines.extend(b.search.lines().map(|l| format!("- {l}")));
                    lines.extend(b.replace.lines().map(|l| format!("+ {l}")));
                }
                let cut = lines.len().saturating_sub(PREVIEW_LINES);
                lines.truncate(PREVIEW_LINES);
                if cut > 0 {
                    lines.push(format!("… {cut} more lines"));
                }
                Some((
                    path.clone(),
                    lines.join("\n"),
                    format!(
                        "edits {} ({} block{})",
                        path,
                        blocks.len(),
                        if blocks.len() == 1 { "" } else { "s" }
                    ),
                ))
            }
            Self::Write {
                path,
                content,
                overwrite,
            } => {
                let exists = Path::new(cwd).join(path).exists();
                let mut lines: Vec<String> = content
                    .lines()
                    .take(PREVIEW_LINES)
                    .map(str::to_string)
                    .collect();
                let total = content.lines().count();
                if total > PREVIEW_LINES {
                    lines.push(format!("… {} more lines", total - PREVIEW_LINES));
                }
                let reason = if exists && *overwrite {
                    format!("replaces the existing {path} ({} bytes)", content.len())
                } else if exists {
                    format!("writes {path}, which exists ({} bytes)", content.len())
                } else {
                    format!("creates {path} ({} bytes)", content.len())
                };
                Some((path.clone(), lines.join("\n"), reason))
            }
            _ => None,
        }
    }

    /// The call as a fenced-block spec: what the step records and the
    /// console shows, the same for both ways of calling.
    fn spec(&self) -> String {
        match self {
            Self::Read(targets) => targets
                .iter()
                .map(|t| match t.range {
                    Some((a, b)) => format!("{}:{a}-{b}", t.path),
                    None => t.path.clone(),
                })
                .collect::<Vec<_>>()
                .join("\n"),
            Self::Grep { pattern, scope } | Self::Glob { pattern, scope } => {
                if scope.is_empty() || scope == "." {
                    pattern.clone()
                } else {
                    format!("{pattern}\n{scope}")
                }
            }
            Self::Edit { path, blocks } => {
                let mut out = path.clone();
                for b in blocks {
                    out.push_str(&format!(
                        "\n<<<<<<< SEARCH\n{}\n=======\n{}\n>>>>>>> REPLACE",
                        b.search, b.replace
                    ));
                }
                out
            }
            Self::Write { path, content, .. } => {
                format!("{path} ({} bytes)", content.len())
            }
            Self::Plan(items) => render_plan(items),
        }
    }

    fn from_fenced(action: NativeAction, spec: &str) -> std::result::Result<Self, String> {
        match action {
            NativeAction::Read => Ok(Self::Read(
                spec.lines()
                    .map(str::trim)
                    .filter(|l| !l.is_empty())
                    .map(|raw| {
                        let (path, range) = parse_read_target(raw);
                        ReadTarget {
                            path: path.to_string(),
                            range,
                        }
                    })
                    .collect(),
            )),
            NativeAction::Grep => {
                let mut lines = spec.lines();
                let pattern = lines.next().unwrap_or("").trim().to_string();
                let scope = lines.next().map(str::trim).unwrap_or("").to_string();
                Ok(Self::Grep { pattern, scope })
            }
            NativeAction::Edit => {
                let Some((path, rest)) = spec.split_once('\n') else {
                    return Err("edit: missing path and replacement block".into());
                };
                Ok(Self::Edit {
                    path: path.trim().to_string(),
                    blocks: parse_edit_blocks(rest)?,
                })
            }
        }
    }

    /// Parses a typed tool call's JSON arguments.
    fn from_args(name: &str, arguments: &str) -> std::result::Result<Self, String> {
        let args: Value = if arguments.trim().is_empty() {
            json!({})
        } else {
            serde_json::from_str(arguments).map_err(|e| format!("arguments are not JSON: {e}"))?
        };
        if !args.is_object() {
            return Err("arguments must be a JSON object".into());
        }
        let str_arg = |key: &str| -> std::result::Result<String, String> {
            match args.get(key) {
                Some(Value::String(s)) => Ok(s.clone()),
                Some(Value::Null) | None => Err(format!("missing string argument {key}")),
                Some(other) => Err(format!(
                    "argument {key} must be a string, not {}",
                    json_kind(other)
                )),
            }
        };
        let opt_str = |key: &str| -> std::result::Result<String, String> {
            match args.get(key) {
                Some(Value::String(s)) => Ok(s.clone()),
                Some(Value::Null) | None => Ok(String::new()),
                Some(other) => Err(format!(
                    "argument {key} must be a string, not {}",
                    json_kind(other)
                )),
            }
        };
        let opt_line = |key: &str| -> std::result::Result<Option<usize>, String> {
            match args.get(key) {
                Some(Value::Null) | None => Ok(None),
                Some(Value::Number(n)) => n
                    .as_u64()
                    .map(|n| Some(n as usize))
                    .ok_or_else(|| format!("argument {key} must be a positive whole number")),
                Some(Value::String(s)) if s.trim().is_empty() => Ok(None),
                Some(Value::String(s)) => s
                    .trim()
                    .parse::<usize>()
                    .map(Some)
                    .map_err(|_| format!("argument {key} must be a positive whole number")),
                Some(other) => Err(format!(
                    "argument {key} must be a whole number, not {}",
                    json_kind(other)
                )),
            }
        };
        match name {
            "read" => {
                let path = str_arg("path")?;
                let range = match (opt_line("start")?, opt_line("end")?) {
                    (None, None) => None,
                    (start, end) => {
                        let start = start.unwrap_or(1).max(1);
                        let end = end.unwrap_or(usize::MAX);
                        if end < start {
                            return Err(format!("end ({end}) is before start ({start})"));
                        }
                        Some((start, end))
                    }
                };
                Ok(Self::Read(vec![ReadTarget { path, range }]))
            }
            "grep" => Ok(Self::Grep {
                pattern: str_arg("pattern")?,
                scope: opt_str("path")?,
            }),
            "glob" => Ok(Self::Glob {
                pattern: str_arg("pattern")?,
                scope: opt_str("path")?,
            }),
            "edit" => {
                let path = str_arg("path")?;
                let mut blocks = Vec::new();
                if let Some(edits) = args.get("edits").filter(|v| !v.is_null()) {
                    let Some(list) = edits.as_array() else {
                        return Err("argument edits must be an array of {search, replace}".into());
                    };
                    for (i, e) in list.iter().enumerate() {
                        let search = e.get("search").and_then(Value::as_str);
                        let replace = e.get("replace").and_then(Value::as_str);
                        match (search, replace) {
                            (Some(s), Some(r)) => blocks.push(EditBlock {
                                search: s.to_string(),
                                replace: r.to_string(),
                            }),
                            _ => {
                                return Err(format!("edits[{i}] needs string search and replace"));
                            }
                        }
                    }
                }
                if blocks.is_empty() {
                    let search = opt_str("search")?;
                    let replace = match args.get("replace") {
                        Some(Value::String(s)) => s.clone(),
                        Some(Value::Null) | None => {
                            return Err("missing string argument replace".into());
                        }
                        Some(other) => {
                            return Err(format!(
                                "argument replace must be a string, not {}",
                                json_kind(other)
                            ));
                        }
                    };
                    blocks.push(EditBlock { search, replace });
                }
                Ok(Self::Edit { path, blocks })
            }
            "write" => {
                let path = str_arg("path")?;
                let content = str_arg("content")?;
                let overwrite = match args.get("overwrite") {
                    Some(Value::Bool(b)) => *b,
                    Some(Value::String(s)) => {
                        matches!(s.trim().to_ascii_lowercase().as_str(), "true" | "yes" | "1")
                    }
                    Some(Value::Null) | None => false,
                    Some(other) => {
                        return Err(format!(
                            "argument overwrite must be a boolean, not {}",
                            json_kind(other)
                        ));
                    }
                };
                Ok(Self::Write {
                    path,
                    content,
                    overwrite,
                })
            }
            "plan" => {
                let Some(list) = args.get("items").and_then(Value::as_array) else {
                    return Err("missing array argument items".into());
                };
                let mut items = Vec::new();
                for (i, item) in list.iter().enumerate() {
                    let text = match item {
                        Value::String(s) => s.clone(),
                        Value::Object(_) => item
                            .get("text")
                            .and_then(Value::as_str)
                            .map(str::to_string)
                            .ok_or_else(|| format!("items[{i}] needs a string text"))?,
                        _ => return Err(format!("items[{i}] must be an object with text")),
                    };
                    let status = item
                        .get("status")
                        .and_then(Value::as_str)
                        .unwrap_or("todo")
                        .trim()
                        .to_ascii_lowercase();
                    let status = match status.as_str() {
                        "done" | "completed" | "complete" | "x" => "done",
                        "doing" | "in_progress" | "in-progress" | "active" | "started" | "wip"
                        | "~" => "doing",
                        "todo" | "pending" | "" | "open" => "todo",
                        other => {
                            return Err(format!(
                                "items[{i}] status {other:?} is not one of todo, doing, done"
                            ));
                        }
                    };
                    // Whose the step is: `owner: true`, or the mark the
                    // rendered plan carries when the model sends it back.
                    let (text, marked) = match text.trim_start().strip_prefix(OWNER_MARK.trim_end())
                    {
                        Some(rest) => (rest.trim_start().to_string(), true),
                        None => (text, false),
                    };
                    let owner = marked
                        || item.get("owner").and_then(Value::as_bool).unwrap_or(false)
                        || item.get("who").and_then(Value::as_str).is_some_and(|w| {
                            matches!(w.trim(), "owner" | "you" | "user" | "human")
                        });
                    items.push(PlanItem {
                        text,
                        status: status.to_string(),
                        owner,
                    });
                }
                if items.is_empty() {
                    return Err("items is empty; list the steps".into());
                }
                Ok(Self::Plan(items))
            }
            other => Err(format!("{other} is not a native tool")),
        }
    }
}

fn json_kind(v: &Value) -> &'static str {
    match v {
        Value::Null => "null",
        Value::Bool(_) => "a boolean",
        Value::Number(_) => "a number",
        Value::String(_) => "a string",
        Value::Array(_) => "an array",
        Value::Object(_) => "an object",
    }
}

#[derive(Clone, Debug)]
struct ResolvedPath {
    rel: String,
    path: PathBuf,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct EditBlock {
    search: String,
    replace: String,
}

fn action_blocks(text: &str) -> Vec<ActionBlock> {
    let mut out = Vec::new();
    out.extend(fenced_action_blocks(text));
    if out.is_empty()
        && let Some(command) = inline_code_command(text)
    {
        out.push(ActionBlock::Command(command));
    }
    out
}

fn fenced_action_blocks(text: &str) -> Vec<ActionBlock> {
    static RE: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| {
        Regex::new(r"(?s)(```|~~~)[ \t]*([A-Za-z0-9_-]*)[^\n`~]*\n(.*?)\n(?:```|~~~)").unwrap()
    });
    RE.captures_iter(text)
        .filter_map(|c| {
            let info = c.get(2).map_or("", |m| m.as_str()).to_ascii_lowercase();
            let body = c.get(3).map_or("", |m| m.as_str()).trim().to_string();
            match info.as_str() {
                "bash" | "sh" | "shell" | "zsh" | "console" | "terminal" => {
                    Some(ActionBlock::Command(strip_prompt_prefix(&body)))
                }
                "read" => Some(ActionBlock::Read(body)),
                "grep" => Some(ActionBlock::Grep(body)),
                "edit" => Some(ActionBlock::Edit(body)),
                _ => None,
            }
        })
        .collect()
}

fn strip_prompt_prefix(command: &str) -> String {
    let mut lines: Vec<&str> = command.lines().collect();
    if let Some(first) = lines.first_mut() {
        let trimmed = first.trim_start();
        if let Some(rest) = trimmed.strip_prefix("$ ") {
            *first = rest;
        }
    }
    lines.join("\n").trim().to_string()
}

fn inline_code_command(text: &str) -> Option<String> {
    static RE: std::sync::LazyLock<Regex> =
        std::sync::LazyLock::new(|| Regex::new(r"`([^`\n]+)`").unwrap());
    let mut matches = RE.captures_iter(text);
    let first = matches.next()?;
    if matches.next().is_some() {
        return None;
    }
    let whole = first.get(0)?;
    let outside = format!("{}{}", &text[..whole.start()], &text[whole.end()..]);
    if !outside.trim().is_empty() {
        return None;
    }
    let command = first.get(1)?.as_str().trim();
    (!command.is_empty()).then(|| command.to_string())
}

fn parse_read_target(raw: &str) -> (&str, Option<(usize, usize)>) {
    let Some((path, range)) = raw.rsplit_once(':') else {
        return (raw, None);
    };
    let Some((start, end)) = range.split_once('-') else {
        return (raw, None);
    };
    let Ok(start) = start.parse::<usize>() else {
        return (raw, None);
    };
    let Ok(end) = end.parse::<usize>() else {
        return (raw, None);
    };
    if start == 0 || end < start {
        return (raw, None);
    }
    (path, Some((start, end)))
}

fn parse_edit_blocks(text: &str) -> std::result::Result<Vec<EditBlock>, String> {
    let mut blocks = Vec::new();
    let mut rest = text;
    while let Some(start) = rest.find("<<<<<<< SEARCH") {
        rest = &rest[start + "<<<<<<< SEARCH".len()..];
        if let Some(stripped) = rest.strip_prefix('\n') {
            rest = stripped;
        }
        let Some((mid, mid_len)) = find_edit_marker(rest, "=======") else {
            return Err("edit: missing ======= marker".into());
        };
        let search = &rest[..mid];
        rest = &rest[mid + mid_len..];
        if let Some(stripped) = rest.strip_prefix('\n') {
            rest = stripped;
        }
        let Some((end, end_len)) = find_edit_marker(rest, ">>>>>>> REPLACE") else {
            return Err("edit: missing >>>>>>> REPLACE marker".into());
        };
        let replace = &rest[..end];
        blocks.push(EditBlock {
            search: search.to_string(),
            replace: replace.to_string(),
        });
        rest = &rest[end + end_len..];
    }

    fn find_edit_marker(text: &str, marker: &str) -> Option<(usize, usize)> {
        if text.starts_with(marker) {
            return Some((0, marker.len()));
        }
        text.find(&format!("\n{marker}"))
            .map(|idx| (idx, marker.len() + 1))
    }
    if blocks.is_empty() {
        Err("edit: missing SEARCH/REPLACE block".into())
    } else {
        Ok(blocks)
    }
}

fn nearest_line(text: &str, needle: &str) -> usize {
    let first = needle.lines().next().unwrap_or("").trim();
    if first.is_empty() {
        return 1;
    }
    text.lines()
        .enumerate()
        .find(|(_, line)| line.trim().contains(first))
        .map_or(1, |(idx, _)| idx + 1)
}

fn action_error(output: String, start: Instant, exit_code: i32) -> Observation {
    Observation {
        output,
        exit_code,
        duration: start.elapsed(),
        ..Observation::default()
    }
}

fn collect_files(root: &Path, dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        // The repository's own object store is never what a search wants.
        if path.file_name().is_some_and(|n| n == ".git") {
            continue;
        }
        let Ok(canon) = fs::canonicalize(&path) else {
            continue;
        };
        if !canon.starts_with(root) {
            continue;
        }
        if canon.is_dir() {
            collect_files(root, &canon, out);
        } else if canon.is_file() {
            out.push(canon);
        }
    }
}

/// What a permission rule's filter is matched against for a call of
/// `tool` with these arguments: the command for `bash`, the paths for the
/// file tools (relative to `cwd`), the host for `fetch`, the arguments for
/// an MCP tool, the name for `skill`; nothing for the rest.
fn subjects_of(tool: &str, arguments: &str, cwd: &str) -> Vec<String> {
    let args: Value = serde_json::from_str(arguments).unwrap_or(Value::Null);
    let str_of = |key: &str| -> String {
        args.get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim()
            .to_string()
    };
    match tool {
        "bash" => vec![str_of("command")],
        TERMINAL_TOOL => vec![str_of("text")],
        name if NATIVE_TOOL_NAMES.contains(&name) => {
            let spec = str_of("spec");
            let call = if spec.is_empty() {
                NativeCall::from_args(name, arguments)
            } else {
                let action = match name {
                    "read" => NativeAction::Read,
                    "grep" => NativeAction::Grep,
                    _ => NativeAction::Edit,
                };
                NativeCall::from_fenced(action, &spec)
            };
            call.map(|c| {
                c.subjects()
                    .into_iter()
                    .map(|p| relative_subject(&p, cwd))
                    .collect()
            })
            .unwrap_or_default()
        }
        FETCH_TOOL => vec![url_host(&str_of("url"))],
        WEB_SEARCH_TOOL => vec![str_of("query")],
        SKILL_TOOL => vec![str_of("name")],
        MEMORY_TOOL => vec![
            MemoryAction::parse(arguments)
                .map(|a| a.subject())
                .unwrap_or_default(),
        ],
        AUTOMATION_TOOL | ARTIFACT_TOOL => vec![str_of("action")],
        TASK_TOOL => vec![
            TaskAction::parse(arguments)
                .map(|a| a.subject())
                .unwrap_or_default(),
        ],
        COMPUTER_TOOL => vec![computer_subject_of(arguments)],
        BROWSER_TOOL => vec![crate::browser::subject_of(arguments)],
        name if name.starts_with(MCP_TOOL_PREFIX) => {
            vec![if args.is_object() {
                compact_json(&args, 2000)
            } else {
                String::new()
            }]
        }
        _ => Vec::new(),
    }
}

/// A path as a rule sees it: relative to the working directory when it
/// lies inside it, as given otherwise. Inside it under another spelling
/// too (a link on the way, `/var` for `/private/var`): `read` takes a
/// picture by its absolute path, and a rule on `secret/*` must hold for
/// every way of writing that folder.
fn relative_subject(path: &str, cwd: &str) -> String {
    let p = Path::new(path);
    if p.is_absolute() && !cwd.is_empty() {
        let rel = p.strip_prefix(cwd).map(Path::to_path_buf).ok().or_else(|| {
            let canon = fs::canonicalize(p).ok()?;
            let root = fs::canonicalize(cwd).ok()?;
            canon.strip_prefix(root).map(Path::to_path_buf).ok()
        });
        if let Some(rel) = rel {
            let rel = rel.to_string_lossy();
            return if rel.is_empty() {
                ".".to_string()
            } else {
                rel.into_owned()
            };
        }
    }
    path.to_string()
}

fn glob_match(pattern: &str, text: &str) -> bool {
    fn inner(p: &[u8], t: &[u8]) -> bool {
        if p.is_empty() {
            return t.is_empty();
        }
        if p[0] == b'*' {
            return inner(&p[1..], t) || (!t.is_empty() && inner(p, &t[1..]));
        }
        !t.is_empty() && (p[0] == t[0]) && inner(&p[1..], &t[1..])
    }
    inner(pattern.as_bytes(), text.as_bytes())
}

pub fn deny_description(pattern: &str) -> String {
    match pattern {
        p if p == DEFAULT_DENY[0] => "git push is disabled".into(),
        p if p == DEFAULT_DENY[1] => "git remote add/set-url/remove is disabled".into(),
        p if p == DEFAULT_DENY[2] => "git tag create/delete is disabled".into(),
        p if p == DEFAULT_DENY[3] => "gh commands are disabled".into(),
        p if p == DEFAULT_DENY[4] => "credential and private paths are disabled".into(),
        _ => pattern.to_string(),
    }
}

/// What a commit step's pre-commit hook will run.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VerifyGate {
    /// The verify command the hook runs, when it can be read from the hook.
    pub verify_cmd: String,
}

/// True when the command contains a git subcommand that fires the
/// pre-commit hook (`commit`, `merge`, `rebase`, `cherry-pick`, `am`).
pub fn runs_git_commit(command: &str) -> bool {
    static RE: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| {
        Regex::new(r"(?:^|[\s;&|(])git\s+(?:-[-\w=./]+\s+|-C\s+\S+\s+)*(?:commit|merge|rebase|cherry-pick|am)(?:\s|$)")
            .expect("git commit regex")
    });
    RE.is_match(command)
}

/// Reads `<clone>/.git/hooks/pre-commit` (following a `.git` file for
/// worktrees) and returns the verify gate it carries, if any.
pub fn verify_gate_in(clone: &std::path::Path) -> Option<VerifyGate> {
    let dot_git = clone.join(".git");
    let git_dir = if dot_git.is_file() {
        let s = std::fs::read_to_string(&dot_git).ok()?;
        let rel = s.trim().strip_prefix("gitdir:")?.trim();
        let p = std::path::PathBuf::from(rel);
        let p = if p.is_absolute() { p } else { clone.join(p) };
        // A worktree's gitdir is `<main>/.git/worktrees/<name>`; hooks live
        // in the common dir `<main>/.git`.
        match p.parent().and_then(|w| w.parent()) {
            Some(common) if p.parent().is_some_and(|w| w.ends_with("worktrees")) => {
                common.to_path_buf()
            }
            _ => p,
        }
    } else {
        dot_git
    };
    let hook = std::fs::read_to_string(git_dir.join("hooks").join("pre-commit")).ok()?;
    if !hook.contains(VERIFY_GATE_HOOK_MARKER) {
        return None;
    }
    Some(VerifyGate {
        verify_cmd: verify_cmd_from_hook(&hook),
    })
}

/// The verify command line of the runner's hook: the last non-empty,
/// non-comment line before the `)` that closes the hook's subshell.
fn verify_cmd_from_hook(hook: &str) -> String {
    let mut last = "";
    for line in hook.lines() {
        let t = line.trim();
        if t == ")" {
            break;
        }
        if !t.is_empty() && !t.starts_with('#') && t != "(" {
            last = t;
        }
    }
    one_line(last, 160)
}

/// Observation text for a gated commit that hit its deadline: names the
/// verify gate and the lock wait instead of the generic narrow-the-command
/// hint.
pub fn format_commit_timeout(obs: &Observation, limit: usize, gate: &VerifyGate) -> String {
    let mut out = truncate_keeping(&obs.output, limit, limit / 4);
    let secs = (obs.duration.as_secs_f64().round() as i64).max(1);
    let lock_wait = lock_wait_from_output(&obs.output);
    let which = if gate.verify_cmd.is_empty() {
        String::new()
    } else {
        format!(" ({})", gate.verify_cmd)
    };
    let line = format!(
        "The command timed out after {secs}s and was killed: the pre-commit verify gate{which} was still running after {secs}s (lock wait {lock_wait}s). Verify was in progress, not stuck; do not background, nohup or sleep around git commit (the harness kills that too). Check whether the commit landed with `git log -1`, and if not run the verify command once in the foreground to see what it reports, then commit again."
    );
    if out.is_empty() {
        out = line;
    } else {
        out.push('\n');
        out.push_str(&line);
    }
    format!("exit code: {}\n{}", obs.exit_code, out)
}

/// Seconds the hook spent waiting for the verify lock, read from its
/// `hive: another verification holds ...` / `waited Ns` lines; 0 when
/// nothing was printed.
fn lock_wait_from_output(output: &str) -> u64 {
    static RE: std::sync::LazyLock<Regex> =
        std::sync::LazyLock::new(|| Regex::new(r"after waiting (\d+)s").expect("lock wait regex"));
    let mut best = 0;
    for c in RE.captures_iter(output) {
        if let Ok(n) = c[1].parse::<u64>() {
            best = best.max(n);
        }
    }
    best
}

/// The observation of a command the run's stop cut short - the runner's
/// hold or a cancel, not the command's own timeout - so a model that
/// carries the run on later does not go looking for a smaller scope.
pub fn format_interrupted_observation(obs: &Observation, limit: usize, holding: bool) -> String {
    let mut out = truncate(&obs.output, limit);
    let secs = (obs.duration.as_secs_f64()).round().max(1.0) as i64;
    let line = if holding {
        format!(
            "The command was stopped after {secs}s: the runner asked this run to hold for a restart. It did not finish; run it again when you carry on."
        )
    } else {
        format!("The command was stopped after {secs}s because the run was cancelled.")
    };
    if out.is_empty() {
        out = line;
    } else {
        out.push('\n');
        out.push_str(&line);
    }
    format!(
        "<returncode>{}</returncode>\n<output>\n{}\n</output>",
        obs.exit_code, out
    )
}

/// The observation of a command as the model sees it. A command that hit
/// the step timeout was killed with its process group, and what it had
/// printed by then comes back cut with the tail favoured, under a line
/// that says so and what to do instead: of the 22 owner-task commands
/// that timed out in three days, most had printed something useful that
/// only the last lines showed, and several printed nothing because they
/// were piped through tail, which prints nothing until its input ends.
pub fn format_observation(obs: &Observation, limit: usize) -> String {
    let mut out = if obs.timed_out {
        truncate_keeping(&obs.output, limit, limit / 4)
    } else {
        truncate(&obs.output, limit)
    };
    if obs.timed_out {
        let mut secs = (obs.duration.as_secs_f64()).round() as i64;
        if secs <= 0 {
            secs = 1;
        }
        let line = format!(
            "[timed out after {secs} s and was killed; the output above is what arrived before that. Narrow the command, wrap it in timeout <secs>, pipe long output through head rather than tail (tail prints nothing until its input ends), or start it with bash background:true and read it with the process tool, within the run's remaining budget. Do not leave unsupervised background work.]"
        );
        if out.is_empty() {
            out = line;
        } else {
            out.push('\n');
            out.push_str(&line);
        }
    }
    format!(
        "<returncode>{}</returncode>\n<output>\n{}\n</output>",
        obs.exit_code, out
    )
}

/// The observation text kept in the step store: capped at the same
/// `output_limit` the model saw, with a one-line marker naming what was
/// dropped. One stray `grep -rn` used to leave a 24 MB row nobody read.
pub fn stored_observation(output: &str, limit: usize) -> String {
    if limit == 0 || output.len() <= limit {
        return output.to_string();
    }
    let kept = truncate(output, limit);
    format!(
        "[stored: {} bytes, kept first/last {} bytes]\n{kept}",
        output.len(),
        limit / 2
    )
}

pub fn truncate(s: &str, limit: usize) -> String {
    truncate_keeping(s, limit, limit / 2)
}

/// `s` cut to about `limit` characters, `head` of them from the start and
/// the rest from the end, with a line between naming what went. The
/// middle cut keeps half and half; a timed-out command keeps a quarter at
/// the head, since where it got to is in its last lines.
pub fn truncate_keeping(s: &str, limit: usize, head: usize) -> String {
    if limit == 0 || s.len() <= limit {
        return s.to_string();
    }
    let head = head.min(limit);
    let tail = limit - head;
    // Byte offsets clamped to char boundaries: tool output with multi-byte
    // text (box drawing, Arabic, emoji) at the cut used to panic the worker.
    let head_end = s.floor_char_boundary(head);
    let tail_start = s.ceil_char_boundary(s.len() - tail);
    let omitted = tail_start - head_end;
    format!(
        "{}\n[... {omitted} characters omitted ...]\n{}",
        &s[..head_end],
        &s[tail_start..]
    )
}

pub fn submission_from_observation(output: &str) -> Option<String> {
    let output = output.trim_start_matches(['\r', '\n']);
    let (line, rest) = output.split_once('\n').unwrap_or((output, ""));
    if line.trim_end_matches('\r') != "COMPLETE_TASK_AND_SUBMIT_FINAL_OUTPUT" {
        return None;
    }
    Some(rest.trim_start_matches(['\r', '\n']).to_string())
}

pub fn clone_messages(input: &[Message]) -> Vec<Message> {
    input.to_vec()
}

/// A carried-over conversation that a hold or a crash cut in the middle
/// of a tool round: an assistant message whose calls have no results
/// after it (and whatever follows) goes, so every provider accepts what
/// is left. Complete conversations come back unchanged.
pub(crate) fn trim_dangling_tool_calls(mut msgs: Vec<Message>) -> Vec<Message> {
    loop {
        let Some(i) = msgs
            .iter()
            .rposition(|m| matches!(m.role, Role::Assistant) && !m.tool_calls.is_empty())
        else {
            return msgs;
        };
        let answered = |call: &ToolCall| {
            msgs[i + 1..]
                .iter()
                .any(|m| matches!(m.role, Role::Tool) && m.tool_call_id == call.id)
        };
        if msgs[i].tool_calls.iter().all(answered) {
            return msgs;
        }
        msgs.truncate(i);
    }
}

pub fn one_line(s: &str, limit: usize) -> String {
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if s.len() > limit {
        s[..s.floor_char_boundary(limit)].to_string()
    } else {
        s
    }
}

pub(crate) fn now_rfc3339() -> String {
    if let Ok(s) = std::env::var("HIVE_NOW")
        && !s.is_empty()
    {
        return s;
    }
    chrono::DateTime::<chrono::Utc>::from(SystemTime::now())
        .to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

fn trim_float(v: f64) -> String {
    let s = format!("{v}");
    s
}

/// Whether a provider error says the streamed reply broke part way
/// (`stream_interrupted`): the text shown so far is incomplete and the
/// same request can be made again.
fn is_stream_interrupted(err: &anyhow::Error) -> bool {
    hive_provider::provider_error(err).is_some_and(|e| e.code == "stream_interrupted")
}

#[cfg(unix)]
fn chmod(path: &Path, mode: u32) -> anyhow::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(mode))?;
    Ok(())
}

#[cfg(not(unix))]
fn chmod(_path: &Path, _mode: u32) -> anyhow::Result<()> {
    Ok(())
}

pub const PRUNE_MARKER: &str = "characters elided - rerun the command to see them";
pub const OUTPUT_ELIDED_LINE: &str = "[output elided - rerun the command to see it]";
pub const OUTPUT_OPEN_TAG: &str = "<output>";
pub const OUTPUT_CLOSE_TAG: &str = "</output>";
pub const RETURN_CODE_PREFIX: &str = "<returncode>";

/// A rough token count of a conversation - a quarter of its characters,
/// messages and tool calls alike - for the moments the provider's count
/// is missing or behind.
pub fn estimate_tokens(msgs: &[Message]) -> i32 {
    let chars: usize = msgs
        .iter()
        .map(|m| {
            m.content.len()
                + m.tool_calls
                    .iter()
                    .map(|c| c.name.len() + c.arguments.len())
                    .sum::<usize>()
        })
        .sum();
    i32::try_from(chars / 4).unwrap_or(i32::MAX)
}

pub fn prune_history(msgs: &[Message], keep: usize, level: i32) -> (Vec<Message>, usize) {
    let mut out = clone_messages(msgs);
    let keep = keep.max(1);
    if level < 1 {
        return (out, 0);
    }
    let observations: Vec<usize> = out
        .iter()
        .enumerate()
        .filter_map(|(i, m)| {
            if i >= 2 && is_observation_message(i, m) {
                Some(i)
            } else {
                None
            }
        })
        .collect();
    let Some(collapse_through) = observations.len().checked_sub(keep) else {
        return (out, 0);
    };
    if collapse_through == 0 {
        return (out, 0);
    }
    let mut changed = 0;
    for idx in observations.into_iter().take(collapse_through) {
        let old = out[idx].content.clone();
        let next = collapse_observation(&old, level);
        if next != old {
            out[idx].content = next;
            changed += 1;
        }
    }
    (out, changed)
}

/// A user message that begins a turn: not an observation, a compaction
/// summary or a note the harness wrote.
pub fn is_turn_start(msg: &Message) -> bool {
    msg.role == Role::User
        && !msg.content.starts_with(RETURN_CODE_PREFIX)
        && !msg.content.starts_with(COMPACT_MARKER)
        && !is_screenshot_note(&msg.content)
        && !picture::is_picture_note(&msg.content)
        && !msg.content.starts_with("Note: resumed an earlier session")
}

/// What stands in for a screenshot's bytes once a newer one is in the
/// conversation.
pub const SCREENSHOT_DROPPED: &str = "This picture is no longer attached: a newer screenshot replaced it. The file is still in the session's artifacts.";

/// Takes the bytes off a message that carried a screenshot to the model
/// and says so in its text; any other message is left alone.
fn drop_screenshot_bytes(m: &mut Message) {
    if m.role != Role::User || !is_screenshot_note(&m.content) {
        return;
    }
    m.images.clear();
    if !m.content.ends_with(SCREENSHOT_DROPPED) {
        let name = m
            .content
            .trim_start_matches(SCREENSHOT_NOTE)
            .split([',', ' '])
            .find(|w| !w.is_empty())
            .unwrap_or("an earlier screenshot")
            .to_string();
        m.content = format!("{SCREENSHOT_NOTE} {name}. {SCREENSHOT_DROPPED}");
    }
}

pub fn is_observation_message(index: usize, msg: &Message) -> bool {
    msg.role == Role::Tool
        || (msg.role == Role::User && index >= 2 && msg.content.starts_with(RETURN_CODE_PREFIX))
}

pub fn collapse_observation(content: &str, level: i32) -> String {
    if level == 1 && content.contains(PRUNE_MARKER) {
        return content.to_string();
    }
    let (header, output, ok) = split_observation(content);
    if !ok {
        if level >= 2 {
            return format!("{}\n{}", header_line(content), OUTPUT_ELIDED_LINE);
        }
        return content.to_string();
    }
    if level >= 2 {
        return format!("{header}\n{OUTPUT_OPEN_TAG}\n{OUTPUT_ELIDED_LINE}\n{OUTPUT_CLOSE_TAG}");
    }
    let lines: Vec<&str> = output.split('\n').collect();
    if lines.len() <= 4 {
        return content.to_string();
    }
    let first = take_first(&lines, 2);
    let last = take_last(&lines, 2);
    let kept = first
        .iter()
        .chain(last.iter())
        .cloned()
        .collect::<Vec<_>>()
        .join("\n");
    let elided = output.len().saturating_sub(kept.len());
    if elided == 0 {
        return content.to_string();
    }
    let mut body = first;
    body.push(format!(
        "[{elided} characters elided - rerun the command to see them]"
    ));
    body.extend(last);
    format!(
        "{header}\n{OUTPUT_OPEN_TAG}\n{}\n{OUTPUT_CLOSE_TAG}",
        body.join("\n")
    )
}

pub fn split_observation(content: &str) -> (String, String, bool) {
    let lines: Vec<&str> = content.split('\n').collect();
    if lines.is_empty() || !lines[0].starts_with(RETURN_CODE_PREFIX) {
        return (header_line(content), String::new(), false);
    }
    let mut open = None;
    let mut close = None;
    for (i, line) in lines.iter().enumerate().skip(1) {
        if *line == OUTPUT_OPEN_TAG && open.is_none() {
            open = Some(i);
            continue;
        }
        if *line == OUTPUT_CLOSE_TAG {
            close = Some(i);
            break;
        }
    }
    let (Some(open), Some(close)) = (open, close) else {
        return (lines[0].to_string(), String::new(), false);
    };
    if close < open {
        return (lines[0].to_string(), String::new(), false);
    }
    (
        lines[0].to_string(),
        lines[open + 1..close].join("\n"),
        true,
    )
}

pub fn header_line(content: &str) -> String {
    content
        .split_once('\n')
        .map_or(content, |(h, _)| h)
        .to_string()
}

fn take_first(lines: &[&str], n: usize) -> Vec<String> {
    lines.iter().take(n).map(|s| (*s).to_string()).collect()
}

fn take_last(lines: &[&str], n: usize) -> Vec<String> {
    lines
        .iter()
        .skip(lines.len().saturating_sub(n))
        .map(|s| (*s).to_string())
        .collect()
}

pub(crate) fn shared_agent(agent: Agent) -> Arc<std::sync::Mutex<Agent>> {
    Arc::new(std::sync::Mutex::new(agent))
}

#[cfg(test)]
mod tests {
    use super::*;
    use hive_provider::{Login, Model};
    use std::sync::{Arc, Condvar, Mutex};

    #[test]
    fn stored_observation_is_capped_at_output_limit() {
        // Under the limit the row holds the raw output, unmarked.
        assert_eq!(stored_observation("abcdef", 0), "abcdef");
        assert_eq!(stored_observation("abcdef", 6), "abcdef");
        // Over it the row keeps what the model saw plus a one-line marker,
        // never the full text (a 24 MB grep used to land in one row).
        let big = "x".repeat(100_000);
        let stored = stored_observation(&big, 1000);
        assert!(stored.starts_with("[stored: 100000 bytes, kept first/last 500 bytes]\n"));
        assert!(stored.contains("[... 99000 characters omitted ...]"));
        assert!(stored.len() < 1000 + 200, "len {}", stored.len());
    }

    #[test]
    fn truncate_cuts_on_char_boundaries() {
        assert_eq!(truncate("abcdef", 0), "abcdef");
        assert_eq!(truncate("abcdef", 6), "abcdef");
        assert_eq!(
            truncate("abcdefghij", 4),
            "ab\n[... 6 characters omitted ...]\nij"
        );
        // Multi-byte chars at either cut (the shapes seen in run logs: a
        // box-drawing table and Arabic JSON) are dropped whole, not split.
        let table = format!("{}─{}", "x".repeat(4), "y".repeat(4));
        // limit 10 puts both cuts inside the 3-byte '─'; limit 8 lands on
        // its edges. Either way the char is dropped whole.
        for limit in [8, 10] {
            assert_eq!(
                truncate(&table, limit),
                "xxxx\n[... 3 characters omitted ...]\nyyyy",
                "limit {limit}"
            );
        }
        let arabic = format!("{}ب{}ب{}", "a".repeat(3), "b".repeat(3), "c".repeat(3));
        let got = truncate(&arabic, 8);
        assert!(got.starts_with("aaa\n"), "{got:?}");
        assert!(got.ends_with("\nccc"), "{got:?}");
        for s in ["─".repeat(20), "عميل ".repeat(10), "a😀".repeat(10)] {
            for limit in 1..=12 {
                let out = truncate(&s, limit);
                assert!(out.contains("characters omitted"), "{s:?} {limit}");
            }
        }
    }

    #[test]
    fn one_line_cuts_on_char_boundaries() {
        assert_eq!(one_line(" a \n b  c ", 80), "a b c");
        assert_eq!(one_line("abcdef", 3), "abc");
        assert_eq!(one_line("ab—cd", 3), "ab");
        assert_eq!(one_line("ab—cd", 4), "ab");
        assert_eq!(one_line("ab—cd", 5), "ab—");
        assert_eq!(one_line("تغيّر هذا العميل", 5), "تغ");
    }

    struct FakeProvider {
        responses: Mutex<Vec<hive_provider::Response>>,
        err: Option<anyhow::Error>,
        requests: Mutex<Vec<Request>>,
    }

    impl FakeProvider {
        fn new(responses: Vec<hive_provider::Response>) -> Self {
            Self {
                responses: Mutex::new(responses),
                err: None,
                requests: Mutex::new(Vec::new()),
            }
        }
        fn with_err(err: anyhow::Error) -> Self {
            Self {
                responses: Mutex::new(Vec::new()),
                err: Some(err),
                requests: Mutex::new(Vec::new()),
            }
        }
        fn requests(&self) -> Vec<Request> {
            self.requests.lock().unwrap().clone()
        }
    }

    struct SharedFakeProvider(Arc<FakeProvider>);

    impl Provider for SharedFakeProvider {
        fn name(&self) -> &str {
            "fake"
        }
        fn label(&self) -> &str {
            "Fake"
        }
        fn chat(
            &self,
            _cancel: &CancelToken,
            req: Request,
        ) -> anyhow::Result<hive_provider::Response> {
            self.0.requests.lock().unwrap().push(req);
            if let Some(err) = &self.0.err {
                if err.to_string() == "not logged in" {
                    return Err(hive_provider::err_not_logged_in().into());
                }
                return Err(anyhow!("{err}"));
            }
            let mut responses = self.0.responses.lock().unwrap();
            if responses.is_empty() {
                return Err(anyhow!("no response"));
            }
            Ok(responses.remove(0))
        }
        fn models(&self, _cancel: &CancelToken) -> anyhow::Result<Vec<Model>> {
            Ok(Vec::new())
        }
        fn status(&self, _cancel: &CancelToken) -> anyhow::Result<Login> {
            Ok(Login::default())
        }
    }

    struct BudgetAwareProvider {
        requests: Mutex<Vec<Request>>,
    }

    impl BudgetAwareProvider {
        fn requests(&self) -> Vec<Request> {
            self.requests.lock().unwrap().clone()
        }
    }

    struct SharedBudgetProvider(Arc<BudgetAwareProvider>);

    impl Provider for SharedBudgetProvider {
        fn name(&self) -> &str {
            "budget-aware"
        }
        fn label(&self) -> &str {
            "Budget Aware"
        }
        fn chat(
            &self,
            _cancel: &CancelToken,
            req: Request,
        ) -> anyhow::Result<hive_provider::Response> {
            self.0.requests.lock().unwrap().push(req.clone());
            if request_has_budget_notice(&req) {
                return Ok(resp(msg("SUMMARY: done after notice")));
            }
            Ok(resp(tool("true")))
        }
        fn models(&self, _cancel: &CancelToken) -> anyhow::Result<Vec<Model>> {
            Ok(Vec::new())
        }
        fn status(&self, _cancel: &CancelToken) -> anyhow::Result<Login> {
            Ok(Login::default())
        }
    }

    struct BlockingProvider {
        started: (Mutex<bool>, Condvar),
    }

    struct SharedBlockingProvider(Arc<BlockingProvider>);

    impl Provider for SharedBlockingProvider {
        fn name(&self) -> &str {
            "blocking"
        }
        fn label(&self) -> &str {
            "Blocking"
        }
        fn chat(
            &self,
            cancel: &CancelToken,
            _req: Request,
        ) -> anyhow::Result<hive_provider::Response> {
            let (lock, cv) = &self.0.started;
            *lock.lock().unwrap() = true;
            cv.notify_all();
            while !cancel.is_cancelled() {
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(anyhow!("context canceled"))
        }
        fn models(&self, _cancel: &CancelToken) -> anyhow::Result<Vec<Model>> {
            Ok(Vec::new())
        }
        fn status(&self, _cancel: &CancelToken) -> anyhow::Result<Login> {
            Ok(Login::default())
        }
    }

    struct TestTrajectorySink {
        path: String,
        steps: Vec<Step>,
    }

    impl Sink for TestTrajectorySink {
        fn step(&mut self, step: Step) {
            self.steps.push(step);
            let traj = Trajectory {
                trajectory_format: "hive-harness-1".into(),
                info: TrajectoryInfo {
                    model_stats: ModelStats {
                        api_calls: 0,
                        prompt_tokens: 0,
                        completion_tokens: 0,
                        cost: 0.0,
                    },
                    exit_status: String::new(),
                    submission: String::new(),
                    config: TrajectoryConfig {
                        model: String::new(),
                        provider: String::new(),
                        max_steps: 0,
                        step_timeout_seconds: 0,
                        cwd: String::new(),
                        interactive: false,
                    },
                },
                messages: Vec::new(),
                steps: self.steps.clone(),
            };
            super::write_trajectory(&self.path, &traj).unwrap();
        }
    }

    #[derive(Default)]
    struct FakeEnv {
        observations: Vec<Observation>,
        commands: Vec<String>,
        timeouts: Vec<Duration>,
        default_output: String,
    }

    impl Environment for Arc<Mutex<FakeEnv>> {
        fn execute(
            &mut self,
            _cancel: &CancelToken,
            command: &str,
            timeout: Duration,
        ) -> Observation {
            let mut e = self.lock().unwrap();
            e.commands.push(command.to_string());
            e.timeouts.push(timeout);
            if e.observations.is_empty() {
                Observation {
                    output: e.default_output.clone(),
                    exit_code: 0,
                    ..Observation::default()
                }
            } else {
                e.observations.remove(0)
            }
        }
        fn info(&self) -> BTreeMap<String, String> {
            BTreeMap::from([
                ("cwd".into(), "/work".into()),
                ("os".into(), "testos".into()),
                ("shell".into(), "/bin/sh".into()),
            ])
        }
        fn fork(&self) -> Option<Box<dyn Environment>> {
            Some(Box::new(self.clone()))
        }
    }

    fn msg(content: &str) -> Message {
        Message {
            role: Role::Assistant,
            content: content.into(),
            tool_calls: Vec::new(),
            tool_call_id: String::new(),
            name: String::new(),
            ..Default::default()
        }
    }

    fn tool(command: &str) -> Message {
        Message {
            role: Role::Assistant,
            content: String::new(),
            tool_calls: vec![ToolCall {
                id: "call-1".into(),
                name: "bash".into(),
                arguments: hive_store::gojson::to_string(&json!({ "command": command })).unwrap(),
            }],
            tool_call_id: String::new(),
            name: String::new(),
            ..Default::default()
        }
    }

    fn resp(message: Message) -> hive_provider::Response {
        hive_provider::Response {
            message: Some(message),
            ..hive_provider::Response::default()
        }
    }

    #[test]
    fn runs_git_commit_detects_hook_firing_subcommands() {
        for c in [
            "git commit -m x",
            "git add -A && git commit -am 'x'",
            "cd crates && git -C .. commit -q -m x",
            "git --no-pager merge --no-ff topic",
            "git rebase main",
            "git cherry-pick abc",
            "git am < p.patch",
            "(git commit -m x)",
        ] {
            assert!(runs_git_commit(c), "{c}");
        }
        for c in [
            "git status",
            "git log --oneline -3",
            "git diff --cached",
            "cargo test commit_timeout",
            "echo 'git commit' > note.txt",
            "git committer-check",
            "forgit commit",
        ] {
            assert!(!runs_git_commit(c), "{c}");
        }
    }

    #[test]
    fn verify_gate_in_reads_runner_hook_only() {
        let tmp = tempfile::tempdir().unwrap();
        let clone = tmp.path().join("clone");
        let hooks = clone.join(".git").join("hooks");
        std::fs::create_dir_all(&hooks).unwrap();
        assert_eq!(verify_gate_in(&clone), None);
        std::fs::write(hooks.join("pre-commit"), "#!/bin/sh\ncargo fmt --check\n").unwrap();
        assert_eq!(
            verify_gate_in(&clone),
            None,
            "a foreign hook is not the gate"
        );
        std::fs::write(
            hooks.join("pre-commit"),
            concat!(
                "#!/bin/sh\n",
                "# hive: verify-before-commit gate (auto-installed by runner)\n",
                "unset GIT_INDEX_FILE\n",
                "export CI=1\n",
                "(\n",
                "cd /tmp/clone\n",
                "env X=1 sh -c 'cargo test --workspace'\n",
                ")\n",
                "rc=$?\n",
            ),
        )
        .unwrap();
        let gate = verify_gate_in(&clone).expect("runner hook is the gate");
        assert_eq!(gate.verify_cmd, "env X=1 sh -c 'cargo test --workspace'");
        // A worktree's `.git` file points at `<main>/.git/worktrees/<n>`;
        // the hook lives in the main `.git/hooks`.
        let wt = tmp.path().join("wt");
        std::fs::create_dir_all(&wt).unwrap();
        let wt_git = clone.join(".git").join("worktrees").join("wt");
        std::fs::create_dir_all(&wt_git).unwrap();
        std::fs::write(wt.join(".git"), format!("gitdir: {}\n", wt_git.display())).unwrap();
        assert_eq!(verify_gate_in(&wt), Some(gate));
    }

    #[test]
    fn format_commit_timeout_names_gate_and_lock_wait() {
        let obs = Observation {
            output: "hive: another verification holds x.lock (pid 7); waiting for it to finish\nhive: verification ran 0s after waiting 390s for the lock\n".into(),
            exit_code: -1,
            duration: Duration::from_secs(1500),
            timed_out: true,
            ..Observation::default()
        };
        let gate = VerifyGate {
            verify_cmd: "cargo test".into(),
        };
        let text = format_commit_timeout(&obs, 20_000, &gate);
        assert!(text.contains("the pre-commit verify gate (cargo test) was still running after 1500s (lock wait 390s)"), "{text}");
        assert!(text.contains("do not background, nohup or sleep around git commit"));
        assert!(!text.contains("smaller scope"));
        assert_eq!(lock_wait_from_output("nothing here"), 0);
    }

    #[test]
    fn gated_commit_gets_commit_timeout_and_specific_message() {
        let tmp = tempfile::tempdir().unwrap();
        let hooks = tmp.path().join(".git").join("hooks");
        std::fs::create_dir_all(&hooks).unwrap();
        std::fs::write(
            hooks.join("pre-commit"),
            "#!/bin/sh\n# hive: verify-before-commit gate (auto-installed by runner)\n(\ncargo test\n)\n",
        )
        .unwrap();
        let p = Arc::new(FakeProvider::new(vec![
            resp(tool("git status")),
            resp(tool("git commit -m x")),
            resp(msg("SUMMARY: done")),
        ]));
        let env = Arc::new(Mutex::new(FakeEnv {
            observations: vec![
                Observation {
                    output: "clean\n".into(),
                    exit_code: 0,
                    ..Observation::default()
                },
                Observation {
                    output: "hive: verification ran 0s after waiting 120s for the lock\n".into(),
                    exit_code: -1,
                    duration: Duration::from_secs(1500),
                    timed_out: true,
                    ..Observation::default()
                },
            ],
            ..FakeEnv::default()
        }));
        let mut cfg = base_config();
        cfg.cwd = tmp.path().display().to_string();
        cfg.step_timeout = Duration::from_secs(900);
        cfg.commit_timeout = Duration::from_secs(1500);
        cfg.wall_time = Duration::from_secs(3 * 3600);
        let (h, got) = run_agent(p, env.clone(), cfg).unwrap();
        assert_eq!(got.exit_status, EXIT_SUBMITTED);
        let timeouts = env.lock().unwrap().timeouts.clone();
        assert_eq!(
            timeouts,
            vec![Duration::from_secs(900), Duration::from_secs(1500)],
            "plain commands keep step_timeout; the gated commit gets commit_timeout"
        );
        let msgs = h.messages();
        let tool_msgs: Vec<&Message> = msgs.iter().filter(|m| m.role == Role::Tool).collect();
        assert!(
            tool_msgs[1].content.contains(
                "pre-commit verify gate (cargo test) was still running after 1500s (lock wait 120s)"
            ),
            "{}",
            tool_msgs[1].content
        );
        assert!(!tool_msgs[1].content.contains("smaller scope"));
    }

    #[test]
    fn commit_timeout_is_capped_by_remaining_wall_clock_and_floored_by_step_timeout() {
        let tmp = tempfile::tempdir().unwrap();
        let hooks = tmp.path().join(".git").join("hooks");
        std::fs::create_dir_all(&hooks).unwrap();
        std::fs::write(
            hooks.join("pre-commit"),
            "# hive: verify-before-commit gate (auto-installed by runner)\n",
        )
        .unwrap();
        let p = Arc::new(FakeProvider::new(vec![
            resp(tool("git commit -m x")),
            resp(msg("SUMMARY: done")),
        ]));
        let env = Arc::new(Mutex::new(FakeEnv::default()));
        let mut cfg = base_config();
        cfg.cwd = tmp.path().display().to_string();
        cfg.step_timeout = Duration::from_secs(300);
        cfg.commit_timeout = Duration::from_secs(1500);
        // 10 min of wall clock minus the 60 s reserve leaves 540 s.
        cfg.wall_time = Duration::from_secs(600);
        run_agent(p, env.clone(), cfg).unwrap();
        let t = env.lock().unwrap().timeouts[0];
        assert!(
            t <= Duration::from_secs(540) && t >= Duration::from_secs(300),
            "{t:?}"
        );

        let p = Arc::new(FakeProvider::new(vec![
            resp(tool("git commit -m x")),
            resp(msg("SUMMARY: done")),
        ]));
        let env = Arc::new(Mutex::new(FakeEnv::default()));
        let mut cfg = base_config();
        cfg.cwd = tmp.path().display().to_string();
        cfg.step_timeout = Duration::from_secs(900);
        cfg.commit_timeout = Duration::from_secs(60);
        run_agent(p, env.clone(), cfg).unwrap();
        assert_eq!(
            env.lock().unwrap().timeouts[0],
            Duration::from_secs(900),
            "never below step_timeout"
        );
    }

    fn base_config() -> Config {
        Config {
            model: "m".into(),
            task: "do it".into(),
            system_prompt: "system".into(),
            max_steps: 10,
            ..Config::default()
        }
    }

    fn request_has_budget_notice(req: &Request) -> bool {
        req.messages
            .iter()
            .any(|m| m.role == Role::User && m.content.starts_with("Budget notice:"))
    }

    fn request_chars_for_test(req: &Request) -> usize {
        req.messages
            .iter()
            .map(|m| {
                m.content.len()
                    + m.tool_calls
                        .iter()
                        .map(|call| call.arguments.len())
                        .sum::<usize>()
            })
            .sum()
    }

    fn run_agent(
        p: Arc<FakeProvider>,
        env: Arc<Mutex<FakeEnv>>,
        cfg: Config,
    ) -> anyhow::Result<(Agent, ResultSummary)> {
        let mut h = new(
            Box::new(SharedFakeProvider(p)),
            Box::new(env),
            cfg,
            Vec::new(),
        );
        let got = h.run()?;
        Ok((h, got))
    }

    #[test]
    fn assistant_step_records_finish_reason_and_choices() {
        let _serial = crate::test_helpers::serial();
        let p = Arc::new(FakeProvider::new(vec![
            resp(tool("true")),
            hive_provider::Response {
                message: Some(msg("SUMMARY: done")),
                finish_reason: "stop".into(),
                choices: 2,
                ..hive_provider::Response::default()
            },
        ]));
        let env = Arc::new(Mutex::new(FakeEnv::default()));
        let seen: Arc<Mutex<Vec<Step>>> = Arc::new(Mutex::new(Vec::new()));
        let sink_steps = seen.clone();
        let mut h = new(
            Box::new(SharedFakeProvider(p)),
            Box::new(env),
            base_config(),
            vec![Box::new(SinkFunc(move |s: Step| {
                sink_steps.lock().unwrap().push(s)
            }))],
        );
        let got = h.run().unwrap();
        assert_eq!(got.exit_status, EXIT_SUBMITTED);
        let steps = seen.lock().unwrap();
        let assistant: Vec<&Step> = steps
            .iter()
            .filter(|s| s.kind == StepKind::Assistant)
            .collect();
        assert_eq!(assistant.len(), 2);
        assert_eq!(assistant[1].finish_reason.as_deref(), Some("stop"));
        assert_eq!(assistant[1].choices, Some(2));
        // Non-assistant steps carry neither field.
        assert!(
            steps
                .iter()
                .filter(|s| s.kind != StepKind::Assistant)
                .all(|s| s.finish_reason.is_none() && s.choices.is_none())
        );
        // Store rows round-trip both columns.
        hive_testutil::neutralize_runner_environment();
        let tmp = tempfile::tempdir().unwrap();
        let st = hive_store::Store::open(hive_store::Options {
            home: tmp.path().display().to_string(),
            create: true,
            now: "2026-10-12T00:00:00Z".into(),
            ..hive_store::Options::default()
        })
        .unwrap();
        st.begin_harness_session(hive_store::HarnessSession {
            id: "hs-1".into(),
            ..Default::default()
        })
        .unwrap();
        st.append_harness_step(hive_store::HarnessStep {
            session_id: "hs-1".into(),
            n: 1,
            at: "2026-10-12T00:00:00Z".into(),
            kind: "assistant".into(),
            finish_reason: Some("length".into()),
            choices: Some(1),
            ..Default::default()
        })
        .unwrap();
        let rows = st.harness_steps("hs-1", 0).unwrap();
        assert_eq!(rows[0].finish_reason.as_deref(), Some("length"));
        assert_eq!(rows[0].choices, Some(1));
    }

    #[test]
    fn tool_call_path_submits() {
        let _serial = crate::test_helpers::serial();
        let p = Arc::new(FakeProvider::new(vec![
            hive_provider::Response {
                message: Some(tool("echo hi")),
                usage: Usage {
                    prompt_tokens: 1,
                    completion_tokens: 2,
                    cost: 0.5,
                },
                model: "m-resolved".into(),
                ..hive_provider::Response::default()
            },
            hive_provider::Response {
                message: Some(msg("SUMMARY: done\nFINDING: ok")),
                usage: Usage {
                    prompt_tokens: 3,
                    ..Usage::default()
                },
                ..hive_provider::Response::default()
            },
        ]));
        let env = Arc::new(Mutex::new(FakeEnv {
            observations: vec![Observation {
                output: "hi\n".into(),
                exit_code: 0,
                duration: Duration::from_millis(1),
                ..Observation::default()
            }],
            ..FakeEnv::default()
        }));
        let (h, got) = run_agent(p.clone(), env, base_config()).unwrap();
        assert_eq!(got.exit_status, EXIT_SUBMITTED);
        assert!(got.submission.contains("SUMMARY: done"));
        assert_eq!((got.steps, got.calls), (1, 2));
        let reqs = p.requests();
        assert_eq!(reqs[0].initiator, "user");
        assert_eq!(reqs[1].initiator, "agent");
        assert_eq!(h.messages()[3].role, Role::Tool);
        assert!(
            h.messages()[3]
                .content
                .contains("<returncode>0</returncode>")
        );
    }

    #[test]
    fn default_prompt_template_renders_like_default_system_prompt() {
        let _serial = crate::test_helpers::serial();
        let cfg = Config {
            cwd: "/repo".into(),
            model: "m".into(),
            provider: "fake".into(),
            max_steps: 2,
            step_timeout: Duration::from_secs(15),
            output_limit: 1234,
            ..Config::default()
        };
        let info = BTreeMap::from([
            ("cwd".into(), "/work".into()),
            ("os".into(), "testos".into()),
            ("shell".into(), "/bin/zsh".into()),
        ]);
        let rendered = render_prompt(DEFAULT_PROMPT_TEMPLATE, prompt_data(&info, &cfg)).unwrap();
        assert_eq!(rendered, default_system_prompt(&info, cfg.clone()));
        assert!(rendered.contains("Commands time out after 15s."));
        assert!(rendered.contains("Output over 1234 characters"));
        assert!(rendered.contains("already the clone root"));
        assert!(rendered.contains("exactly one fenced block"));
        // The report's outcome code, which the runner reads before the
        // summary's words (hive-runner brief::classify_outcome).
        for code in [
            "SUMMARY: done - ",
            "SUMMARY: nothing-to-do - ",
            "SUMMARY: blocked: ",
            "SUMMARY: failed: ",
        ] {
            assert!(rendered.contains(code), "missing {code:?} in:\n{rendered}");
        }
        let custom = render_prompt(
            "{{.Cwd}} {{.Provider}} {{.Model}} {{.Info.shell}}",
            prompt_data(&info, &cfg),
        )
        .unwrap();
        assert_eq!(custom, "/work fake m /bin/zsh");
    }

    #[test]
    fn lenient_action_parser_accepts_live_shapes() {
        let _serial = crate::test_helpers::serial();
        assert_eq!(
            bash_blocks("~~~shell\n$ cargo test -p hive-harness\n~~~"),
            vec!["cargo test -p hive-harness".to_string()]
        );
        assert_eq!(
            bash_blocks("```console\n$ rg harness README.md\n```"),
            vec!["rg harness README.md".to_string()]
        );
        assert_eq!(
            bash_blocks("`cargo fmt --all`"),
            vec!["cargo fmt --all".to_string()]
        );
        assert!(matches!(
            action_blocks("```read\nREADME.md:1-5\n```").as_slice(),
            [ActionBlock::Read(body)] if body == "README.md:1-5"
        ));
        assert!(matches!(
            action_blocks("```grep\nharness\nREADME.md\n```").as_slice(),
            [ActionBlock::Grep(body)] if body.contains("harness")
        ));
        assert!(matches!(
            action_blocks("```edit\nREADME.md\n<<<<<<< SEARCH\na\n=======\nb\n>>>>>>> REPLACE\n```")
                .as_slice(),
            [ActionBlock::Edit(body)] if body.contains("<<<<<<< SEARCH")
        ));
        assert!(is_report("### report\nsummary: done"));
    }

    #[test]
    fn prose_only_retry_is_recorded_without_consuming_step_budget_once() {
        let _serial = crate::test_helpers::serial();
        let mut cfg = base_config();
        cfg.max_steps = 1;
        cfg.format_retries = 1;
        cfg.max_format_errors = 2;
        let p = Arc::new(FakeProvider::new(vec![
            resp(msg("I will inspect first.")),
            resp(msg("Still planning.")),
        ]));
        let (h, got) = run_agent(p, Arc::new(Mutex::new(FakeEnv::default())), cfg).unwrap();
        assert_eq!(got.exit_status, EXIT_STEP_LIMIT);
        assert_eq!(got.calls, 1);
        assert_eq!(got.format_errors, 2);
        assert!(
            h.trajectory()
                .steps
                .iter()
                .any(|s| s.kind == StepKind::FormatRetry)
        );
        assert!(
            h.trajectory()
                .steps
                .iter()
                .any(|s| s.kind == StepKind::Error)
        );
    }

    #[test]
    fn first_turn_report_without_tool_calls_is_sent_back_once() {
        // Six runs in 30h ended at step 1 with "I ran no commands". The
        // first evidence-free report costs one more turn; the second one is
        // accepted so no loop forms.
        let _serial = crate::test_helpers::serial();
        let p = Arc::new(FakeProvider::new(vec![
            resp(msg("SUMMARY: I ran no commands and read no files.")),
            resp(msg("SUMMARY: still nothing to run.")),
        ]));
        let (h, got) =
            run_agent(p, Arc::new(Mutex::new(FakeEnv::default())), base_config()).unwrap();
        assert_eq!(got.exit_status, EXIT_SUBMITTED);
        assert_eq!(got.calls, 2);
        assert_eq!(got.format_errors, 0);
        assert_eq!(
            h.trajectory()
                .steps
                .iter()
                .filter(|s| s.kind == StepKind::FormatRetry)
                .count(),
            1
        );
        let bounced = h
            .messages()
            .iter()
            .filter(|m| {
                m.role == Role::User && m.content.starts_with("Your report says nothing was run.")
            })
            .count();
        assert_eq!(bounced, 1);
        assert_eq!(got.submission, "SUMMARY: still nothing to run.");
    }

    #[test]
    fn report_after_a_tool_call_is_submitted_at_once() {
        let _serial = crate::test_helpers::serial();
        let p = Arc::new(FakeProvider::new(vec![
            resp(tool("git log -5 --stat")),
            resp(msg("SUMMARY: looked at the log.")),
        ]));
        let (h, got) =
            run_agent(p, Arc::new(Mutex::new(FakeEnv::default())), base_config()).unwrap();
        assert_eq!(got.exit_status, EXIT_SUBMITTED);
        assert_eq!(got.calls, 2);
        assert!(
            !h.trajectory()
                .steps
                .iter()
                .any(|s| s.kind == StepKind::FormatRetry)
        );
    }

    #[test]
    fn narration_with_tool_call_runs_the_command_without_a_format_retry() {
        // The providers merge a reply that Copilot split into a text choice
        // and a tool-call choice; the harness must act on the call and not
        // treat the narration as a prose-only turn.
        let _serial = crate::test_helpers::serial();
        let mut both = tool("cargo test");
        both.content = "Lint passes. Running tests.".into();
        let p = Arc::new(FakeProvider::new(vec![
            resp(both),
            resp(msg("SUMMARY: tests pass")),
        ]));
        let env = Arc::new(Mutex::new(FakeEnv::default()));
        let (h, got) = run_agent(p, env.clone(), base_config()).unwrap();
        assert_eq!(got.exit_status, EXIT_SUBMITTED);
        assert_eq!(got.format_errors, 0);
        assert_eq!(env.lock().unwrap().commands, vec!["cargo test".to_string()]);
        assert!(
            !h.trajectory()
                .steps
                .iter()
                .any(|s| matches!(s.kind, StepKind::FormatRetry | StepKind::Error))
        );
        assert!(h.messages().iter().any(|m| m.role == Role::Tool));
    }

    #[test]
    fn lost_working_directory_ends_the_run_at_once() {
        // The clone was swept under the run: /bin/sh cannot even start in
        // it. Nineteen sessions in a month kept asking the model for the
        // next command and got `os error 2` back every time.
        let _serial = crate::test_helpers::serial();
        let dir = tempfile::tempdir().unwrap();
        let cwd = dir.path().display().to_string();
        drop(dir);
        let p = Arc::new(FakeProvider::new(vec![
            resp(tool("pwd")),
            resp(tool("ls")),
            resp(msg("SUMMARY: gave up")),
        ]));
        let env = Arc::new(Mutex::new(FakeEnv {
            observations: vec![Observation {
                output: "No such file or directory (os error 2)".into(),
                exit_code: 127,
                ..Observation::default()
            }],
            ..FakeEnv::default()
        }));
        let cfg = Config {
            cwd: cwd.clone(),
            ..base_config()
        };
        let (h, got) = run_agent(p, env.clone(), cfg).unwrap();
        assert_eq!(got.exit_status, EXIT_SANDBOX_LOST, "{got:?}");
        assert_eq!(got.calls, 1, "no second model call once the clone is gone");
        assert_eq!(env.lock().unwrap().commands, vec!["pwd".to_string()]);
        assert!(
            got.error.contains(&cwd) && got.error.contains("no longer exists"),
            "{}",
            got.error
        );
        let steps = h.trajectory().steps;
        assert!(
            steps
                .iter()
                .any(|s| s.kind == StepKind::Error && s.content.contains("no longer exists")),
            "{steps:?}"
        );
        assert_eq!(
            steps.last().map(|s| s.content.as_str()),
            Some(EXIT_SANDBOX_LOST)
        );
    }

    #[test]
    fn command_not_found_in_a_live_working_directory_is_not_a_lost_sandbox() {
        // Exit 127 is also what the shell returns for an unknown command;
        // only a missing directory ends the run.
        let _serial = crate::test_helpers::serial();
        let dir = tempfile::tempdir().unwrap();
        let p = Arc::new(FakeProvider::new(vec![
            resp(tool("nope")),
            resp(msg("SUMMARY: no such tool here")),
        ]));
        let env = Arc::new(Mutex::new(FakeEnv {
            observations: vec![Observation {
                output: "sh: nope: command not found".into(),
                exit_code: 127,
                ..Observation::default()
            }],
            ..FakeEnv::default()
        }));
        let cfg = Config {
            cwd: dir.path().display().to_string(),
            ..base_config()
        };
        let (_, got) = run_agent(p, env.clone(), cfg).unwrap();
        assert_eq!(got.exit_status, EXIT_SUBMITTED, "{got:?}");
        assert_eq!(got.calls, 2);
    }

    #[test]
    fn text_mode_path_and_two_block_format_error() {
        let _serial = crate::test_helpers::serial();
        let p = Arc::new(FakeProvider::new(vec![
            resp(msg("```bash\necho hi\n```")),
            resp(msg("SUMMARY: done")),
        ]));
        let env = Arc::new(Mutex::new(FakeEnv {
            observations: vec![Observation {
                output: "hi\n".into(),
                exit_code: 0,
                ..Observation::default()
            }],
            ..FakeEnv::default()
        }));
        let (h, got) = run_agent(p, env, base_config()).unwrap();
        assert_eq!(got.exit_status, EXIT_SUBMITTED);
        assert_eq!(h.messages()[3].role, Role::User);
        assert!(h.messages()[3].content.contains("hi"));

        let mut cfg = base_config();
        cfg.max_format_errors = 1;
        let p = Arc::new(FakeProvider::new(vec![resp(msg(
            "```bash\na\n```\n```sh\nb\n```",
        ))]));
        let env = Arc::new(Mutex::new(FakeEnv::default()));
        let (h, got) = run_agent(p, env, cfg).unwrap();
        assert_eq!(got.exit_status, EXIT_FORMAT_ERROR);
        let last_user = &h.messages()[3];
        assert!(last_user.content.contains("write exactly one"));
    }

    #[test]
    fn format_errors_stop_after_three_plan_only_messages() {
        let _serial = crate::test_helpers::serial();
        let p = Arc::new(FakeProvider::new(vec![
            resp(msg("I will inspect first.")),
            resp(msg("Plan: run tests.")),
            resp(msg("Next I will edit.")),
        ]));
        let (h, got) =
            run_agent(p, Arc::new(Mutex::new(FakeEnv::default())), base_config()).unwrap();
        assert_eq!(got.exit_status, EXIT_FORMAT_ERROR);
        assert_eq!(got.calls, 3);
        assert_eq!(
            h.messages()
                .iter()
                .filter(|m| m.content.contains("no command and no report"))
                .count(),
            3
        );
    }

    #[test]
    fn native_read_grep_edit_blocks_run_on_temp_clone() {
        let _serial = crate::test_helpers::serial();
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("lib.rs"),
            "fn main() {\n    println!(\"old\");\n}\n",
        )
        .unwrap();
        let cfg = Config {
            cwd: dir.path().display().to_string(),
            model: "m".into(),
            task: "do it".into(),
            system_prompt: "system".into(),
            max_steps: 10,
            ..Config::default()
        };
        let p = Arc::new(FakeProvider::new(vec![
            resp(msg("```read\nlib.rs:1-2\n```")),
            resp(msg("```grep\nprintln\nlib.rs\n```")),
            resp(msg(
                "```edit\nlib.rs\n<<<<<<< SEARCH\nprintln!(\"old\");\n=======\nprintln!(\"new\");\n>>>>>>> REPLACE\n```",
            )),
            resp(msg("SUMMARY: done")),
        ]));
        let mut h = new(
            Box::new(SharedFakeProvider(p)),
            Box::new(crate::localenv::new_local_env(
                dir.path().display().to_string(),
                None,
            )),
            cfg,
            Vec::new(),
        );
        let got = h.run().unwrap();
        assert_eq!(got.exit_status, EXIT_SUBMITTED);
        assert_eq!(got.steps, 3);
        assert!(
            fs::read_to_string(dir.path().join("lib.rs"))
                .unwrap()
                .contains("new")
        );
        let steps = h.trajectory().steps;
        assert!(steps.iter().any(|s| s.kind == StepKind::Read));
        assert!(steps.iter().any(|s| s.kind == StepKind::Grep));
        assert!(steps.iter().any(|s| s.kind == StepKind::Edit));
        assert!(
            h.messages()
                .iter()
                .any(|m| m.content.contains("     1\tfn main()"))
        );
    }

    #[test]
    fn native_edit_reports_zero_multi_and_create() {
        let _serial = crate::test_helpers::serial();
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("dup.txt"), "same\nsame\n").unwrap();
        let mut cfg = base_config();
        cfg.cwd = dir.path().display().to_string();
        cfg.max_steps = 10;
        let p = Arc::new(FakeProvider::new(vec![
            resp(msg(
                "```edit\ndup.txt\n<<<<<<< SEARCH\nmissing\n=======\nnew\n>>>>>>> REPLACE\n```",
            )),
            resp(msg(
                "```edit\ndup.txt\n<<<<<<< SEARCH\nsame\n=======\nnew\n>>>>>>> REPLACE\n```",
            )),
            resp(msg(
                "```edit\ncreated.txt\n<<<<<<< SEARCH\n=======\nhello\n>>>>>>> REPLACE\n```",
            )),
            resp(msg("SUMMARY: done")),
        ]));
        let mut h = new(
            Box::new(SharedFakeProvider(p)),
            Box::new(crate::localenv::new_local_env(
                dir.path().display().to_string(),
                None,
            )),
            cfg,
            Vec::new(),
        );
        let got = h.run().unwrap();
        assert_eq!(got.exit_status, EXIT_SUBMITTED);
        let joined = h
            .messages()
            .iter()
            .map(|m| m.content.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(joined.contains("matched 0 times"));
        assert!(joined.contains("matched 2 times"));
        assert_eq!(
            fs::read_to_string(dir.path().join("created.txt")).unwrap(),
            "hello"
        );
    }

    /// An assistant turn made of typed tool calls, each `(id, tool, args)`.
    fn calls(items: &[(&str, &str, Value)]) -> Message {
        Message {
            role: Role::Assistant,
            content: String::new(),
            tool_calls: items
                .iter()
                .map(|(id, name, args)| ToolCall {
                    id: (*id).to_string(),
                    name: (*name).to_string(),
                    arguments: hive_store::gojson::to_string(args).unwrap(),
                })
                .collect(),
            tool_call_id: String::new(),
            name: String::new(),
            ..Default::default()
        }
    }

    fn local_agent(dir: &Path, p: Arc<FakeProvider>) -> Agent {
        let mut cfg = base_config();
        cfg.cwd = dir.display().to_string();
        cfg.max_steps = 20;
        new(
            Box::new(SharedFakeProvider(p)),
            Box::new(crate::localenv::new_local_env(
                dir.display().to_string(),
                None,
            )),
            cfg,
            Vec::new(),
        )
    }

    fn tool_replies(h: &Agent) -> Vec<(String, String)> {
        h.messages()
            .iter()
            .filter(|m| m.role == Role::Tool)
            .map(|m| (m.tool_call_id.clone(), m.content.clone()))
            .collect()
    }

    #[test]
    fn path_rules_come_with_the_first_file_they_cover_and_once_only() {
        let _serial = crate::test_helpers::serial();
        let dir = tempfile::tempdir().unwrap();
        let write = |rel: &str, text: &str| {
            let p = dir.path().join(rel);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, text).unwrap();
        };
        write(
            ".github/instructions/ts.instructions.md",
            "---\napplyTo: \"src/**/*.ts\"\n---\nUse strict TypeScript.\n",
        );
        write("src/api/AGENTS.md", "Handlers return Result.\n");
        write("src/api/a.ts", "export const a = 1;\n");
        write("src/api/b.ts", "export const b = 2;\n");
        write("src/other.md", "nothing special\n");
        let p = Arc::new(FakeProvider::new(vec![
            resp(calls(&[
                ("r1", "read", json!({"path":"src/api/a.ts"})),
                ("r2", "read", json!({"path":"src/other.md"})),
            ])),
            resp(calls(&[(
                "e1",
                "edit",
                json!({"path":"src/api/b.ts","search":"= 2","replace":"= 3"}),
            )])),
            resp(msg("SUMMARY: done")),
        ]));
        let mut h = local_agent(dir.path(), p);
        assert!(h.environment().iter().any(|l| l == "path rules: off"));
        let cwd = dir.path().to_str().unwrap();
        h.set_path_rules(Some(load_instructions(cwd, "").path_rules(cwd)));
        assert!(
            h.environment()
                .iter()
                .any(|l| l == "path rules: .github/instructions/ts.instructions.md (src/**/*.ts)"),
            "{:?}",
            h.environment()
        );
        let got = h.run().unwrap();
        assert_eq!(got.exit_status, EXIT_SUBMITTED, "{got:?}");
        let replies: BTreeMap<String, String> = tool_replies(&h).into_iter().collect();
        let r1 = &replies["r1"];
        assert!(r1.contains("export const a = 1;"), "{r1}");
        assert!(
            r1.contains("[Instructions from src/api/AGENTS.md (for everything under src/api/). They apply to src/api/a.ts"),
            "{r1}"
        );
        assert!(r1.contains("Handlers return Result."), "{r1}");
        assert!(
            r1.contains("[Instructions from .github/instructions/ts.instructions.md (applies to src/**/*.ts)"),
            "{r1}"
        );
        assert!(r1.contains("Use strict TypeScript."), "{r1}");
        assert!(
            !replies["r2"].contains("[Instructions"),
            "a file no rule covers brings none: {}",
            replies["r2"]
        );
        assert!(
            !replies["e1"].contains("[Instructions"),
            "rules already given are not repeated: {}",
            replies["e1"]
        );
        let notes: Vec<String> = h
            .trajectory()
            .steps
            .iter()
            .filter(|s| s.kind == StepKind::Note)
            .map(|s| s.content.clone())
            .collect();
        assert_eq!(
            notes,
            [
                "instructions for src/api/a.ts from src/api/AGENTS.md (for everything under src/api/; 23 bytes)",
                "instructions for src/api/a.ts from .github/instructions/ts.instructions.md (applies to src/**/*.ts; 22 bytes)",
            ],
            "{notes:?}"
        );
    }

    #[test]
    fn custom_agents_hand_the_helper_their_instructions_and_tool_list() {
        let _serial = crate::test_helpers::serial();
        let p = Arc::new(FakeProvider::new(vec![
            resp(calls(&[(
                "c1",
                "subagent",
                json!({"task": "look at src", "agent": "reviewer", "max_steps": 5}),
            )])),
            resp(tool("rm -rf src")),
            resp(msg("SUMMARY: looked, nothing removed")),
            resp(calls(&[(
                "c2",
                "subagent",
                json!({"task": "anything", "agent": "nobody"}),
            )])),
            resp(msg("SUMMARY: done")),
        ]));
        let env = Arc::new(Mutex::new(FakeEnv::default()));
        let mut cfg = base_config();
        cfg.subagents = true;
        cfg.max_steps = 12;
        let mut h = new(
            Box::new(SharedFakeProvider(p.clone())),
            Box::new(env.clone()),
            cfg,
            Vec::new(),
        );
        h.set_permissions(rules(&[(false, "bash(rm *)")]));
        assert!(h.environment().iter().any(|l| l == "agents: none"));
        h.set_agents(vec![crate::agents::AgentDef {
            name: "reviewer".into(),
            description: "Reviews code.".into(),
            tools: Some(vec![
                "read".into(),
                "grep".into(),
                "glob".into(),
                "bash".into(),
            ]),
            denied: Vec::new(),
            body: "Report only; never edit.".into(),
            source: ".claude/agents/reviewer.md".into(),
            model: Some("kimi-k3".into()),
            max_steps: Some(3),
            read_only: true,
            permissions: vec!["deny:bash(git *)".into()],
            ..Default::default()
        }]);
        assert!(
            h.environment()
                .iter()
                .any(|l| l == "agents: reviewer (.claude/agents/reviewer.md)"),
            "{:?}",
            h.environment()
        );
        let got = h.run().unwrap();
        assert_eq!(got.exit_status, EXIT_SUBMITTED, "{got:?}");
        assert_eq!(got.subagents, 1);
        assert!(
            env.lock().unwrap().commands.is_empty(),
            "the inherited deny rule stopped the helper's rm"
        );
        let reqs = p.requests();
        assert_eq!(reqs.len(), 5);
        let sub = reqs[0]
            .tools
            .iter()
            .find(|t| t.name == SUBAGENT_TOOL)
            .unwrap();
        assert!(
            sub.description
                .contains("Custom agents (pass one as agent; it brings its own instructions and tools): reviewer: Reviews code."),
            "{}",
            sub.description
        );
        assert_eq!(
            sub.parameters["properties"]["agent"]["enum"],
            json!(["reviewer"])
        );
        let child = &reqs[1];
        assert_eq!(
            child.model, "kimi-k3",
            "the agent's model applies while models.allowed is empty"
        );
        assert!(
            child.messages[0]
                .content
                .contains("This is a read-only run"),
            "the agent's readonly holds for the helper: {}",
            child.messages[0].content
        );
        assert!(
            child.messages[0]
                .content
                .contains("Model calls available to this run: 3."),
            "the agent's max_steps lowers the helper's budget: {}",
            child.messages[0].content
        );
        let brief = &child.messages[1].content;
        assert!(
            brief.starts_with("You are the reviewer helper agent of a larger run"),
            "{brief}"
        );
        assert!(
            brief.contains(
                "--- .claude/agents/reviewer.md ---\nReport only; never edit.\n--- end of reviewer ---\n\nSub-task:\nlook at src"
            ),
            "{brief}"
        );
        let mut names: Vec<&str> = child.tools.iter().map(|t| t.name.as_str()).collect();
        names.sort_unstable();
        assert_eq!(
            names,
            ["bash", "glob", "grep", "read"],
            "tools outside the agent's list are not offered"
        );
        assert!(
            h.steps.iter().any(|s| s.depth == 1
                && s.kind == StepKind::Error
                && s.content
                    .contains("refused by permission rule `deny bash(rm *)`")),
            "the helper inherits the run's rules"
        );
        let sub_step = h
            .steps
            .iter()
            .find(|s| s.kind == StepKind::Subagent)
            .unwrap();
        assert_eq!(sub_step.command, "subagent reviewer (3 calls) on kimi-k3");
        let replies: BTreeMap<String, String> = tool_replies(&h).into_iter().collect();
        assert!(
            replies["c1"].contains("SUMMARY: looked, nothing removed"),
            "{}",
            replies["c1"]
        );
        assert_eq!(
            replies["c2"],
            "subagent: there is no custom agent \"nobody\"; the agents are reviewer"
        );
    }

    #[test]
    fn a_helper_keeps_the_parent_model_outside_models_allowed_and_the_agent_rules_hold() {
        let _serial = crate::test_helpers::serial();
        let p = Arc::new(FakeProvider::new(vec![
            resp(calls(&[(
                "c1",
                "subagent",
                json!({"task": "tag it", "agent": "tagger"}),
            )])),
            resp(tool("git tag v1")),
            resp(msg("SUMMARY: could not tag")),
            resp(calls(&[("c2", "subagent", json!({"task": "again"}))])),
            resp(msg("SUMMARY: done")),
        ]));
        let env = Arc::new(Mutex::new(FakeEnv::default()));
        let mut cfg = base_config();
        cfg.subagents = true;
        cfg.max_steps = 12;
        cfg.models_allowed = "claude-*, gpt-5*".into();
        cfg.max_subagents = Some(1);
        let mut h = new(
            Box::new(SharedFakeProvider(p.clone())),
            Box::new(env.clone()),
            cfg,
            Vec::new(),
        );
        h.set_agents(vec![crate::agents::AgentDef {
            name: "tagger".into(),
            description: "Tags releases.".into(),
            body: "Tag what the task says.".into(),
            source: ".hive/agents/tagger.md".into(),
            model: Some("kimi-k3".into()),
            permissions: vec!["deny:bash(git tag *)".into()],
            ..Default::default()
        }]);
        let got = h.run().unwrap();
        assert_eq!(got.exit_status, EXIT_SUBMITTED, "{got:?}");
        assert_eq!(got.subagents, 1);
        let reqs = p.requests();
        assert_eq!(reqs.len(), 5);
        assert_eq!(reqs[1].model, "m", "the parent's model stays");
        let sub_step = h
            .steps
            .iter()
            .find(|s| s.kind == StepKind::Subagent)
            .unwrap();
        assert_eq!(
            sub_step.command,
            "subagent tagger (7 calls) (model kimi-k3 is not in models.allowed; keeping m)"
        );
        assert!(
            h.steps.iter().any(|s| s.depth == 1
                && s.kind == StepKind::Error
                && s.content
                    .contains("refused by permission rule `deny bash(git tag *)`")),
            "the agent's own deny rule holds for the helper: {:?}",
            h.steps
                .iter()
                .map(|s| s.content.clone())
                .collect::<Vec<_>>()
        );
        assert!(env.lock().unwrap().commands.is_empty());
        let replies: BTreeMap<String, String> = tool_replies(&h).into_iter().collect();
        assert!(
            replies["c2"]
                .contains("subagent: this agent may start at most 1 helper; do the work yourself"),
            "{}",
            replies["c2"]
        );
    }

    #[test]
    fn user_prompt_and_pre_compact_hooks_speak_before_the_model_and_the_summary() {
        let _serial = crate::test_helpers::serial();
        let dir = chat_dir();
        let p = Arc::new(FakeProvider::new(vec![
            resp(msg("hi")),
            resp(tool("echo 1")),
            resp(msg("one done")),
            resp(tool("echo 2")),
            resp(msg("two done")),
            resp(msg("Summary: ran echo 1 and 2.")),
        ]));
        let steps = Arc::new(Mutex::new(Vec::new()));
        let mut h = chat_agent(dir.path(), p.clone(), None, steps);
        h.set_hooks(HookSet {
            hooks: vec![
                hook(HookEvent::UserPrompt, &[], "cat"),
                hook(
                    HookEvent::UserPrompt,
                    &[],
                    "if grep -q nope; then echo no nope please; exit 2; fi",
                ),
            ],
            ..HookSet::default()
        });
        let cancel = CancelToken::new();
        let first = h.turn(&cancel, "hello").unwrap();
        assert!(matches!(&first, Turn::Reply(t) if t == "hi"), "{first:?}");
        let reqs = p.requests();
        let sent = &reqs[0].messages.last().unwrap().content;
        assert!(
            sent.starts_with("hello\n\n--- user_prompt hook `cat` ---\n{")
                && sent.contains("\"event\":\"user_prompt\"")
                && sent.contains("\"prompt\":\"hello\"")
                && sent.contains("\"turn\":1")
                && sent.ends_with("}\n--- end of hook output ---"),
            "{sent}"
        );
        let before = h.messages().len();
        let blocked = h.turn(&cancel, "say nope").unwrap();
        assert!(
            matches!(&blocked, Turn::Blocked(r) if r == "user_prompt hook `if grep -q nope; then echo no nope please; exit 2; fi` kept the message back: no nope please"),
            "{blocked:?}"
        );
        assert_eq!(h.messages().len(), before, "nothing was sent");
        assert_eq!(p.requests().len(), 1);
        assert_eq!(h.rewind_turns().len(), 1, "a kept-back message is no turn");

        h.set_hooks(HookSet::default());
        h.turn(&cancel, "one").unwrap();
        h.turn(&cancel, "two").unwrap();
        assert_eq!(h.messages().len(), 11);
        h.set_hooks(HookSet {
            hooks: vec![hook(HookEvent::PreCompact, &[], "echo not now; exit 2")],
            ..HookSet::default()
        });
        assert_eq!(h.compact_now(&cancel), Some(false));
        assert_eq!(p.requests().len(), 5, "no summary was asked for");
        assert!(
            h.steps.iter().any(|s| s.kind == StepKind::Note
                && s.content
                    == "pre_compact hook `echo not now; exit 2` declined the compaction: not now"),
            "{:?}",
            h.steps.iter().map(|s| &s.content).collect::<Vec<_>>()
        );
        h.set_hooks(HookSet {
            hooks: vec![hook(HookEvent::PreCompact, &[], "cat")],
            ..HookSet::default()
        });
        assert_eq!(h.compact_now(&cancel), Some(true));
        assert_eq!(h.result().compactions, 1);
        let reqs = p.requests();
        let ask = &reqs[5].messages[1].content;
        assert!(
            ask.contains("The owner's pre_compact hook asks this of the summary; honour it:\n{")
                && ask.contains("\"trigger\":\"manual\"")
                && ask.contains("\"compacting\":2")
                && ask.contains("\"event\":\"pre_compact\""),
            "{ask}"
        );
        let hook_steps: Vec<String> = h
            .steps
            .iter()
            .filter(|s| s.kind == StepKind::Hook)
            .map(|s| s.command.clone())
            .collect();
        assert_eq!(
            hook_steps,
            [
                "user_prompt",
                "user_prompt",
                "user_prompt",
                "user_prompt",
                "pre_compact",
                "pre_compact"
            ],
            "{hook_steps:?}"
        );
    }

    #[test]
    fn typed_tools_read_grep_glob_edit_write_plan_in_one_turn() {
        let _serial = crate::test_helpers::serial();
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("src/deep")).unwrap();
        fs::create_dir_all(dir.path().join(".git")).unwrap();
        fs::write(dir.path().join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
        fs::write(
            dir.path().join("src/lib.rs"),
            "fn main() {\n    println!(\"old\");\n}\n",
        )
        .unwrap();
        fs::write(dir.path().join("src/deep/more.rs"), "// more\n").unwrap();
        fs::write(dir.path().join("README.md"), "# hi\n").unwrap();
        let p = Arc::new(FakeProvider::new(vec![
            // Four independent calls in one reply: all run, all answered.
            resp(calls(&[
                (
                    "r1",
                    "read",
                    json!({"path":"src/lib.rs","start":"1","end":2}),
                ),
                ("g1", "grep", json!({"pattern":"println","path":"src"})),
                ("l1", "glob", json!({"pattern":"*.rs"})),
                (
                    "p1",
                    "plan",
                    json!({"items":[
                        {"text":"read the code","status":"done"},
                        {"text":"change the greeting","status":"in_progress"},
                        "add the test"
                    ]}),
                ),
            ])),
            resp(calls(&[
                (
                    "e1",
                    "edit",
                    json!({"path":"src/lib.rs","search":"println!(\"old\");","replace":"println!(\"new\");"}),
                ),
                (
                    "w1",
                    "write",
                    json!({"path":"src/deep/new/file.txt","content":"made\n"}),
                ),
                ("w2", "write", json!({"path":"README.md","content":"x"})),
                ("l2", "glob", json!({"pattern":"*.rs","path":"src/deep"})),
            ])),
            resp(msg("SUMMARY: done")),
        ]));
        let mut h = local_agent(dir.path(), p.clone());
        let got = h.run().unwrap();
        assert_eq!(got.exit_status, EXIT_SUBMITTED, "{got:?}");
        assert_eq!(got.steps, 8, "one step per tool call");
        assert_eq!(got.format_errors, 0);

        let replies: BTreeMap<String, String> = tool_replies(&h).into_iter().collect();
        assert_eq!(replies.len(), 8, "{replies:?}");
        assert!(
            replies["r1"].contains("     1\tfn main()"),
            "{}",
            replies["r1"]
        );
        assert!(
            replies["r1"].contains("[lines 1-2 of 3]"),
            "{}",
            replies["r1"]
        );
        assert!(replies["g1"].contains("src/lib.rs:2:"), "{}", replies["g1"]);
        assert!(
            replies["l1"].contains("src/deep/more.rs\n"),
            "{}",
            replies["l1"]
        );
        assert!(replies["l1"].contains("src/lib.rs\n"), "{}", replies["l1"]);
        assert!(!replies["l1"].contains(".git/"), "{}", replies["l1"]);
        assert!(!replies["l1"].contains("README"), "{}", replies["l1"]);
        assert!(
            replies["p1"].contains(
                "plan: 1/3 done\n- [x] read the code\n- [~] change the greeting\n- [ ] add the test"
            ),
            "{}",
            replies["p1"]
        );
        assert!(
            replies["e1"].contains("edited src/lib.rs"),
            "{}",
            replies["e1"]
        );
        assert!(
            replies["w1"].contains("wrote src/deep/new/file.txt (5 bytes)"),
            "{}",
            replies["w1"]
        );
        assert!(
            replies["w2"].contains("file exists; use edit")
                && replies["w2"].contains("<returncode>1</returncode>"),
            "{}",
            replies["w2"]
        );
        assert!(
            replies["l2"].contains("more.rs") && !replies["l2"].contains("lib.rs"),
            "glob under src/deep lists only that directory: {}",
            replies["l2"]
        );
        assert_eq!(
            fs::read_to_string(dir.path().join("src/lib.rs")).unwrap(),
            "fn main() {\n    println!(\"new\");\n}\n"
        );
        assert_eq!(
            fs::read_to_string(dir.path().join("src/deep/new/file.txt")).unwrap(),
            "made\n"
        );
        assert_eq!(
            fs::read_to_string(dir.path().join("README.md")).unwrap(),
            "# hi\n"
        );

        let kinds: Vec<StepKind> = h
            .trajectory()
            .steps
            .iter()
            .map(|s| s.kind.clone())
            .collect();
        for k in [
            StepKind::Read,
            StepKind::Grep,
            StepKind::Glob,
            StepKind::Plan,
            StepKind::Edit,
            StepKind::Write,
        ] {
            assert!(kinds.contains(&k), "no {k} step in {kinds:?}");
        }
        let plan = h
            .trajectory()
            .steps
            .into_iter()
            .find(|s| s.kind == StepKind::Plan)
            .unwrap();
        assert!(plan.content.starts_with("plan: 1/3 done\n"), "{plan:?}");
        assert!(
            p.requests()[0]
                .tools
                .iter()
                .map(|t| t.name.as_str())
                .eq(NATIVE_TOOL_NAMES.iter().copied().chain([PROCESS_TOOL])),
            "every run offers the native tool set, plus process where background runs"
        );
    }

    #[test]
    fn unknown_tool_and_bad_arguments_count_as_format_errors() {
        let _serial = crate::test_helpers::serial();
        let dir = tempfile::tempdir().unwrap();
        let p = Arc::new(FakeProvider::new(vec![
            resp(calls(&[("x1", "fetch_url", json!({"url":"https://x"}))])),
            resp(calls(&[("r1", "read", json!({"path": 7}))])),
            resp(calls(&[("w1", "write", json!({"path":"a.txt"}))])),
            resp(msg("SUMMARY: done")),
        ]));
        let mut h = local_agent(dir.path(), p);
        h.cfg.format_retries = 0;
        let got = h.run().unwrap();
        // Three unclean turns in a row end the run before the summary.
        assert_eq!(got.exit_status, EXIT_FORMAT_ERROR, "{got:?}");
        let replies = tool_replies(&h);
        assert!(
            replies[0].1.contains(
                "unknown tool fetch_url; available tools: bash, read, grep, glob, edit, write, plan"
            ),
            "{}",
            replies[0].1
        );
        assert!(replies[1].1.starts_with("read: "), "{}", replies[1].1);
        assert!(replies[2].1.contains("content"), "{}", replies[2].1);
        assert!(
            h.trajectory()
                .steps
                .iter()
                .filter(|s| s.kind == StepKind::Error)
                .count()
                >= 3
        );
    }

    #[test]
    fn glob_reports_no_match_and_caps_the_listing() {
        let _serial = crate::test_helpers::serial();
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("many")).unwrap();
        for i in 0..(GLOB_RESULT_LIMIT + 5) {
            fs::write(dir.path().join(format!("many/f{i:04}.txt")), "x").unwrap();
        }
        let p = Arc::new(FakeProvider::new(vec![
            resp(calls(&[
                ("a", "glob", json!({"pattern":"*.nothing"})),
                ("b", "glob", json!({"pattern":"many/*.txt"})),
                ("c", "glob", json!({"pattern":"*.txt","path":"missing"})),
            ])),
            resp(msg("SUMMARY: done")),
        ]));
        let mut h = local_agent(dir.path(), p);
        let got = h.run().unwrap();
        assert_eq!(got.exit_status, EXIT_SUBMITTED);
        let replies: BTreeMap<String, String> = tool_replies(&h).into_iter().collect();
        assert!(replies["a"].contains("no file under"), "{}", replies["a"]);
        assert!(replies["a"].contains("*.nothing"), "{}", replies["a"]);
        assert_eq!(
            replies["b"].matches("many/f").count(),
            GLOB_RESULT_LIMIT,
            "{}",
            &replies["b"][replies["b"].len().saturating_sub(300)..]
        );
        assert!(
            replies["b"].contains("5 more"),
            "{}",
            &replies["b"][replies["b"].len().saturating_sub(300)..]
        );
        assert!(
            !replies["c"].contains("<returncode>0</returncode>")
                && replies["c"].contains("missing"),
            "{}",
            replies["c"]
        );
    }

    #[test]
    fn render_plan_marks_each_status() {
        let items = vec![
            PlanItem {
                text: "one\nwith newline".into(),
                status: "done".into(),
                owner: false,
            },
            PlanItem {
                text: "two".into(),
                status: "doing".into(),
                owner: true,
            },
            PlanItem {
                text: "three".into(),
                status: "todo".into(),
                owner: false,
            },
        ];
        assert_eq!(
            render_plan(&items),
            "plan: 1/3 done\n- [x] one with newline\n- [~] (owner) two\n- [ ] three\n"
        );
        assert_eq!(render_plan(&[]), "plan: 0/0 done\n");
    }

    #[test]
    fn native_call_from_args_is_lenient_about_shapes() {
        let read =
            NativeCall::from_args("read", r#"{"path":"a.rs","start":"3","end":"4"}"#).unwrap();
        assert_eq!(read.spec(), "a.rs:3-4");
        let plan = NativeCall::from_args(
            "plan",
            r#"{"items":["a",{"text":"b","status":"DONE"},{"text":"c","status":"wip"}]}"#,
        )
        .unwrap();
        let NativeCall::Plan(items) = plan else {
            panic!("not a plan");
        };
        assert_eq!(
            items.iter().map(|i| i.status.as_str()).collect::<Vec<_>>(),
            vec!["todo", "done", "doing"]
        );
        let edit = NativeCall::from_args(
            "edit",
            r#"{"path":"f","edits":[{"search":"a","replace":"b"},{"search":"c","replace":"d"}]}"#,
        )
        .unwrap();
        let NativeCall::Edit { blocks, .. } = edit else {
            panic!("not an edit");
        };
        assert_eq!(blocks.len(), 2);
        assert!(NativeCall::from_args("read", "not json").is_err());
        assert!(NativeCall::from_args("grep", r#"{"path":"x"}"#).is_err());
        assert!(NativeCall::from_args("write", r#"{"path":"x"}"#).is_err());
        assert!(NativeCall::from_args("plan", r#"{"items":"a"}"#).is_err());
    }

    struct FakeMcp {
        calls: Arc<Mutex<Vec<(String, Value)>>>,
        fail: bool,
    }

    impl McpBackend for FakeMcp {
        fn call_tool(&mut self, name: &str, arguments: Value) -> anyhow::Result<McpToolResult> {
            self.calls
                .lock()
                .unwrap()
                .push((name.to_string(), arguments.clone()));
            if self.fail {
                return Err(anyhow!("server went away"));
            }
            Ok(McpToolResult {
                is_error: name == "broken",
                text: format!("{name} saw {arguments}"),
                ..McpToolResult::default()
            })
        }
    }

    fn tool_info(name: &str, description: &str) -> hive_mcp::ToolInfo {
        hive_mcp::ToolInfo {
            name: name.into(),
            description: description.into(),
            input_schema: json!({"type":"object","properties":{"q":{"type":"string"}}}),
        }
    }

    #[test]
    fn mcp_tools_are_offered_by_prefixed_name_and_called_through_the_backend() {
        let _serial = crate::test_helpers::serial();
        let dir = tempfile::tempdir().unwrap();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let p = Arc::new(FakeProvider::new(vec![
            resp(calls(&[
                ("m1", "mcp__github__list_issues", json!({"q":"open"})),
                ("m2", "mcp__github__broken", json!({"q":"x"})),
                ("m3", "mcp__github__list_issues", json!("not an object")),
            ])),
            resp(msg("SUMMARY: done")),
        ]));
        let mut h = local_agent(dir.path(), p.clone());
        h.add_mcp_server(McpServerTools {
            server: "github".into(),
            tools: vec![
                tool_info("list_issues", "List the open issues."),
                tool_info("broken", ""),
                hive_mcp::ToolInfo {
                    name: "odd name!".into(),
                    description: "d".into(),
                    input_schema: Value::Null,
                },
            ],
            backend: Box::new(FakeMcp {
                calls: seen.clone(),
                fail: false,
            }),
        });
        h.note_at_start("MCP server github connected");
        let offered: Vec<String> = h.tools().into_iter().map(|t| t.name).collect();
        assert_eq!(
            offered,
            [
                NATIVE_TOOL_NAMES.to_vec(),
                vec![
                    PROCESS_TOOL,
                    "mcp__github__broken",
                    "mcp__github__list_issues",
                    "mcp__github__odd_name"
                ]
            ]
            .concat()
        );
        let odd = h
            .tools()
            .into_iter()
            .find(|t| t.name == "mcp__github__odd_name")
            .unwrap();
        assert_eq!(odd.parameters, json!({"type":"object","properties":{}}));
        let broken = h
            .tools()
            .into_iter()
            .find(|t| t.name == "mcp__github__broken")
            .unwrap();
        assert_eq!(broken.description, "broken tool of the github MCP server.");

        let got = h.run().unwrap();
        assert_eq!(got.exit_status, EXIT_SUBMITTED, "{got:?}");
        assert_eq!(got.steps, 2, "the malformed call is no step");
        let replies: BTreeMap<String, String> = tool_replies(&h).into_iter().collect();
        assert!(
            replies["m1"].contains("list_issues saw {\"q\":\"open\"}"),
            "{}",
            replies["m1"]
        );
        assert!(
            replies["m2"].contains("<returncode>1</returncode>"),
            "{}",
            replies["m2"]
        );
        assert!(replies["m3"].contains("JSON object"), "{}", replies["m3"]);
        assert_eq!(
            seen.lock()
                .unwrap()
                .iter()
                .map(|(n, _)| n.as_str())
                .collect::<Vec<_>>(),
            vec!["list_issues", "broken"],
            "the malformed call never reaches the server"
        );
        let steps = h.trajectory().steps;
        assert_eq!(steps[0].kind, StepKind::Note);
        assert!(steps[0].content.contains("github connected"));
        let mcp_steps: Vec<_> = steps.iter().filter(|s| s.kind == StepKind::Mcp).collect();
        assert_eq!(mcp_steps.len(), 2);
        assert_eq!(mcp_steps[0].command, "mcp__github__list_issues");
        assert!(
            mcp_steps[0]
                .content
                .starts_with("mcp__github__list_issues {")
        );
        assert_eq!(
            p.requests()[0].tools.len(),
            NATIVE_TOOL_NAMES.len() + 1 + 3,
            "the model saw the process tool and the MCP tools"
        );
    }

    #[test]
    fn mcp_catalogue_past_the_limit_is_searched_then_loaded() {
        let _serial = crate::test_helpers::serial();
        let dir = tempfile::tempdir().unwrap();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let p = Arc::new(FakeProvider::new(vec![
            resp(calls(&[(
                "s1",
                "mcp_search",
                json!({"query":"deploy the site"}),
            )])),
            resp(calls(&[
                ("c1", "mcp__ops__deploy_site", json!({"q":"now"})),
                ("c2", "mcp__ops__tool_0003", json!({})),
            ])),
            resp(msg("SUMMARY: done")),
        ]));
        let mut h = local_agent(dir.path(), p.clone());
        let mut tools: Vec<hive_mcp::ToolInfo> = (0..MCP_INLINE_TOOL_LIMIT)
            .map(|i| tool_info(&format!("tool_{i:04}"), "Something unrelated."))
            .collect();
        tools.push(tool_info("deploy_site", "Deploy the documentation site."));
        h.add_mcp_server(McpServerTools {
            server: "ops".into(),
            tools,
            backend: Box::new(FakeMcp {
                calls: seen.clone(),
                fail: false,
            }),
        });
        let offered: Vec<String> = h.tools().into_iter().map(|t| t.name).collect();
        assert_eq!(
            offered,
            [
                NATIVE_TOOL_NAMES.to_vec(),
                vec![PROCESS_TOOL, MCP_SEARCH_TOOL]
            ]
            .concat(),
            "past the limit only the search tool is offered"
        );
        let search = h
            .tools()
            .into_iter()
            .find(|t| t.name == MCP_SEARCH_TOOL)
            .unwrap();
        assert!(
            search.description.contains("ops (33 tools)"),
            "{}",
            search.description
        );

        let got = h.run().unwrap();
        assert_eq!(got.exit_status, EXIT_SUBMITTED, "{got:?}");
        let replies: BTreeMap<String, String> = tool_replies(&h).into_iter().collect();
        assert!(
            replies["s1"]
                .contains("<output>\nmcp__ops__deploy_site: Deploy the documentation site."),
            "{}",
            replies["s1"]
        );
        assert!(
            !replies["s1"].contains("tool_0003"),
            "unrelated tools stay out of the search result: {}",
            replies["s1"]
        );
        assert!(replies["s1"].contains("callable from your next reply"));
        assert!(
            replies["c1"].contains("deploy_site saw"),
            "{}",
            replies["c1"]
        );
        assert!(
            replies["c2"].contains("tool_0003 saw"),
            "a known tool is callable even before it was looked up: {}",
            replies["c2"]
        );
        let second: Vec<String> = p.requests()[1]
            .tools
            .iter()
            .map(|t| t.name.clone())
            .collect();
        assert!(
            second.contains(&"mcp__ops__deploy_site".to_string()),
            "the looked-up tool is advertised next: {second:?}"
        );
        assert!(!second.contains(&"mcp__ops__tool_0003".to_string()));
        assert!(second.contains(&MCP_SEARCH_TOOL.to_string()));
    }

    #[test]
    fn mcp_search_without_a_catalogue_is_an_unknown_tool() {
        let _serial = crate::test_helpers::serial();
        let dir = tempfile::tempdir().unwrap();
        let p = Arc::new(FakeProvider::new(vec![
            resp(calls(&[("s1", "mcp_search", json!({"query":"x"}))])),
            resp(msg("SUMMARY: done")),
        ]));
        let mut h = local_agent(dir.path(), p);
        let got = h.run().unwrap();
        assert_eq!(got.exit_status, EXIT_SUBMITTED);
        let replies = tool_replies(&h);
        assert!(
            replies[0].1.contains("unknown tool mcp_search"),
            "{}",
            replies[0].1
        );
    }

    #[test]
    fn mcp_backend_failure_is_an_observation_not_a_crash() {
        let _serial = crate::test_helpers::serial();
        let dir = tempfile::tempdir().unwrap();
        let p = Arc::new(FakeProvider::new(vec![
            resp(calls(&[("m1", "mcp__gone__ping", json!({}))])),
            resp(msg("SUMMARY: done")),
        ]));
        let mut h = local_agent(dir.path(), p);
        h.add_mcp_server(McpServerTools {
            server: "gone".into(),
            tools: vec![tool_info("ping", "Ping.")],
            backend: Box::new(FakeMcp {
                calls: Arc::new(Mutex::new(Vec::new())),
                fail: true,
            }),
        });
        let got = h.run().unwrap();
        assert_eq!(got.exit_status, EXIT_SUBMITTED, "{got:?}");
        let replies = tool_replies(&h);
        assert!(
            replies[0].1.contains("server went away"),
            "{}",
            replies[0].1
        );
        assert!(
            replies[0].1.contains("<returncode>1</returncode>"),
            "{}",
            replies[0].1
        );
    }

    #[test]
    fn tool_name_slug_keeps_provider_safe_names() {
        assert_eq!(tool_name_slug("list-issues"), "list-issues");
        assert_eq!(tool_name_slug("odd name!"), "odd_name");
        assert_eq!(tool_name_slug("__x__"), "x");
        assert_eq!(tool_name_slug("###"), "tool");
    }

    #[test]
    fn load_instructions_reads_each_file_once_within_limits() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(
            load_instructions(&dir.path().display().to_string(), ""),
            Instructions::default()
        );
        fs::create_dir_all(dir.path().join(".github")).unwrap();
        fs::write(dir.path().join("AGENTS.md"), "# Agents\nRun cargo test.\n").unwrap();
        // A CLAUDE.md that is a copy of AGENTS.md (a common symlink stand-in) is skipped.
        fs::write(
            dir.path().join("CLAUDE.md"),
            "# Agents\nRun cargo test.\n\n",
        )
        .unwrap();
        fs::write(dir.path().join("GEMINI.md"), "   \n").unwrap();
        let big = "x".repeat(INSTRUCTION_FILE_LIMIT + 100);
        fs::write(dir.path().join(".github/copilot-instructions.md"), &big).unwrap();
        let Instructions { text, files, .. } =
            load_instructions(&dir.path().display().to_string(), "");
        assert_eq!(files, vec!["AGENTS.md", ".github/copilot-instructions.md"]);
        assert!(
            text.starts_with("--- AGENTS.md ---\n# Agents\nRun cargo test.\n"),
            "{text}"
        );
        assert!(text.contains("--- .github/copilot-instructions.md ---\n"));
        assert!(
            text.contains("[... .github/copilot-instructions.md continues for 100 more bytes"),
            "{}",
            &text[text.len() - 200..]
        );
        assert!(text.len() < INSTRUCTION_FILE_LIMIT + 600, "{}", text.len());
    }

    #[test]
    fn load_instructions_caps_the_total() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join(".github")).unwrap();
        fs::write(
            dir.path().join("AGENTS.md"),
            "a".repeat(INSTRUCTION_FILE_LIMIT),
        )
        .unwrap();
        fs::write(
            dir.path().join("CLAUDE.md"),
            "b".repeat(INSTRUCTION_FILE_LIMIT),
        )
        .unwrap();
        fs::write(dir.path().join("GEMINI.md"), "c".repeat(100)).unwrap();
        let Instructions { text, files, .. } =
            load_instructions(&dir.path().display().to_string(), "");
        assert_eq!(files, vec!["AGENTS.md", "CLAUDE.md", "GEMINI.md"]);
        // The second 16 KB file would overflow the total: its section is
        // the marker alone; the small third file still fits.
        assert!(
            text.contains("--- CLAUDE.md ---\n[omitted: the instructions already fill"),
            "{}",
            &text[text.len() - 300..]
        );
        assert!(!text.contains("bbb"));
        assert!(text.contains("--- GEMINI.md ---\nccc"));
        assert!(text.len() <= INSTRUCTIONS_LIMIT + 200);
    }

    #[test]
    fn render_prompt_places_instructions_and_never_scans_them_for_keys() {
        let data = |instructions: &str| PromptData {
            cwd: "/c".into(),
            provider: "p".into(),
            model: "m".into(),
            step_timeout: "5s".into(),
            output_limit: 10,
            max_steps: 3,
            info: BTreeMap::new(),
            instructions: instructions.into(),
            memory: String::new(),
            teach: false,
        };
        // The default template carries the key: the paragraph lands there.
        let out = render_prompt(
            DEFAULT_PROMPT_TEMPLATE,
            data("--- AGENTS.md ---\nUse {{.Nope}} literally.\n"),
        )
        .unwrap();
        assert!(out.contains("Repository instructions follow"), "{out}");
        assert!(out.contains("Use {{.Nope}} literally."), "{out}");
        assert!(!out.contains("{{.Instructions}}"));
        let tail = out.rsplit("Repository instructions follow").next().unwrap();
        assert!(
            tail.contains("The task follows"),
            "the task line stays last: {tail}"
        );
        // Without instructions the key leaves no trace.
        let out = render_prompt(DEFAULT_PROMPT_TEMPLATE, data("")).unwrap();
        assert!(!out.contains("Repository instructions"), "{out}");
        assert!(!out.contains("{{.Instructions}}"));
        assert!(
            !out.contains("\n\n\n"),
            "no empty paragraph where the key stood: {out:?}"
        );
        // A custom template without the key gets the paragraph appended.
        let out = render_prompt("Hello {{.Cwd}}", data("be nice")).unwrap();
        assert_eq!(
            out,
            "Hello /c\nRepository instructions follow; they apply in addition to the task, and the rules above still win where they differ.\nbe nice"
        );
        assert_eq!(
            render_prompt("Hello {{.Cwd}}", data("")).unwrap(),
            "Hello /c"
        );
        // An unknown key in the template itself is still an error.
        assert!(render_prompt("Hello {{.Nope}}", data("x")).is_err());
    }

    #[test]
    fn render_prompt_places_memory_after_instructions_and_appends_it_when_the_key_is_missing() {
        let data = |instructions: &str, memory: &str| PromptData {
            cwd: "/c".into(),
            provider: "p".into(),
            model: "m".into(),
            step_timeout: "5s".into(),
            output_limit: 10,
            max_steps: 3,
            info: BTreeMap::new(),
            instructions: instructions.into(),
            memory: memory.into(),
            teach: false,
        };
        let out = render_prompt(
            DEFAULT_PROMPT_TEMPLATE,
            data(
                "--- AGENTS.md ---\nrules\n",
                "--- project memory (~/.hive/memory/x.md) ---\n- [2026-01-02] use {{.Keys}} freely\n",
            ),
        )
        .unwrap();
        let instructions_at = out.find("Repository instructions follow").unwrap();
        let memory_at = out.find("What you remembered in earlier runs").unwrap();
        let task_at = out.find("The task follows").unwrap();
        assert!(instructions_at < memory_at && memory_at < task_at, "{out}");
        assert!(out.contains("use {{.Keys}} freely"), "{out}");
        assert!(!out.contains("{{.Memory}}"));
        // No memory: the key leaves no trace.
        let out = render_prompt(DEFAULT_PROMPT_TEMPLATE, data("", "")).unwrap();
        assert!(!out.contains("remembered"), "{out}");
        assert!(!out.contains("\n\n\n"), "{out:?}");
        // A custom template without either key gets both appended, in order.
        let out = render_prompt("Hello {{.Cwd}}", data("be nice", "- [2026-01-02] tabs")).unwrap();
        assert!(
            out.starts_with("Hello /c\nRepository instructions follow"),
            "{out}"
        );
        assert!(
            out.contains("be nice\nWhat you remembered in earlier runs"),
            "{out}"
        );
        assert!(out.ends_with("- [2026-01-02] tabs"), "{out:?}");
        assert_eq!(
            render_prompt("Hello {{.Cwd}}", data("", "")).unwrap(),
            "Hello /c"
        );
    }

    #[test]
    fn render_prompt_places_the_teacher_paragraph_only_when_teach_is_on() {
        let data = |teach: bool| PromptData {
            cwd: "/c".into(),
            provider: "p".into(),
            model: "m".into(),
            step_timeout: "5s".into(),
            output_limit: 10,
            max_steps: 3,
            info: BTreeMap::new(),
            instructions: String::new(),
            memory: String::new(),
            teach,
        };
        // Off: no trace of it, in either template.
        for tmpl in [
            DEFAULT_PROMPT_TEMPLATE,
            CHAT_PROMPT_TEMPLATE,
            "Hello {{.Cwd}}",
        ] {
            let out = render_prompt(tmpl, data(false)).unwrap();
            assert!(
                !out.contains("Teacher mode") && !out.contains("{{.Teach}}"),
                "{out}"
            );
        }
        // A job: the paragraph asks for LESSON: lines, before the task.
        let out = render_prompt(DEFAULT_PROMPT_TEMPLATE, data(true)).unwrap();
        let teach_at = out.find("Teacher mode is on").unwrap();
        let task_at = out.find("The task follows").unwrap();
        assert!(teach_at < task_at, "{out}");
        assert!(out.contains("LESSON: lines"), "{out}");
        assert!(!out.contains("{{.Teach}}"));
        // A session: the paragraph speaks to the user and asks for no report lines.
        let out = render_prompt(CHAT_PROMPT_TEMPLATE, data(true)).unwrap();
        assert!(
            out.contains("the user is learning from this session"),
            "{out}"
        );
        assert!(!out.contains("LESSON:"), "{out}");
        // A custom template without the key gets the paragraph appended.
        let out = render_prompt("Hello {{.Cwd}}", data(true)).unwrap();
        assert!(out.starts_with("Hello /c\nTeacher mode is on"), "{out}");
        assert_eq!(teach_paragraph(false, true), "");
    }

    /// The work prompt is the chat prompt with the passages about code
    /// swapped for ones about the user's files. Each passage is in the chat
    /// prompt exactly once, so a rewording of the chat prompt that would
    /// leave a work session with a sentence about commits fails here.
    #[test]
    fn the_work_prompt_is_the_chat_prompt_about_files_instead_of_code() {
        for (from, to) in WORK_PROMPT_SWAPS {
            assert_eq!(
                CHAT_PROMPT_TEMPLATE.matches(from).count(),
                1,
                "the chat prompt no longer says, once: {from}"
            );
            assert!(!to.is_empty() && from != to);
        }
        let work = work_prompt_template();
        assert!(tmpl_is_chat(&work), "a work session is an interactive one");
        for (from, to) in WORK_PROMPT_SWAPS {
            assert!(!work.contains(from), "still there: {from}");
            assert!(work.contains(to), "missing: {to}");
        }
        // Nothing of a code session is left in it.
        for word in [
            "software engineering",
            "checkout",
            "commit",
            "git ",
            " push",
            "repository",
            "project",
            "branch",
        ] {
            assert!(!work.contains(word), "the work prompt says {word:?}");
        }
        // Everything else is the same text: the same number of lines, and
        // every line the swaps do not touch is a line of the chat prompt.
        let chat_lines: Vec<&str> = CHAT_PROMPT_TEMPLATE.lines().collect();
        let work_lines: Vec<&str> = work.lines().collect();
        assert_eq!(chat_lines.len(), work_lines.len());
        let changed = chat_lines
            .iter()
            .zip(&work_lines)
            .filter(|(a, b)| a != b)
            .count();
        assert!(
            (1..=WORK_PROMPT_SWAPS.len()).contains(&changed),
            "{changed} lines differ"
        );
        // It renders like the chat prompt does, with the folder in it.
        let out = render_prompt(
            &work,
            PromptData {
                cwd: "/Users/me/Documents/Finance".into(),
                info: BTreeMap::from([("os".to_string(), "darwin".to_string())]),
                ..PromptData::default()
            },
        )
        .unwrap();
        assert!(
            out.starts_with("You are an assistant for desk work (spreadsheets, documents, slides, data) working with the user on their own files in /Users/me/Documents/Finance on darwin, in an interactive session"),
            "{out}"
        );
        assert!(!out.contains("{{"), "{out}");
    }

    #[test]
    fn native_actions_reject_path_escape_and_denied_path() {
        let _serial = crate::test_helpers::serial();
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join(".hive/private")).unwrap();
        fs::write(dir.path().join(".hive/private/token"), "secret").unwrap();
        let mut cfg = base_config();
        cfg.cwd = dir.path().display().to_string();
        cfg.max_steps = 10;
        let p = Arc::new(FakeProvider::new(vec![
            resp(msg("```read\n../outside\n```")),
            resp(msg("```read\n.hive/private/token\n```")),
            resp(msg("SUMMARY: done")),
        ]));
        let mut h = new(
            Box::new(SharedFakeProvider(p)),
            Box::new(crate::localenv::new_local_env(
                dir.path().display().to_string(),
                None,
            )),
            cfg,
            Vec::new(),
        );
        let got = h.run().unwrap();
        assert_eq!(got.exit_status, EXIT_SUBMITTED);
        let joined = h
            .messages()
            .iter()
            .map(|m| m.content.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(joined.contains("must be relative"));
        assert!(joined.contains("refused by policy"));
    }

    #[test]
    fn native_path_deny_reuses_shell_deny_rule() {
        let _serial = crate::test_helpers::serial();
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join(".hive/private")).unwrap();
        fs::write(dir.path().join(".hive/private/token"), "secret").unwrap();
        let mut cfg = base_config();
        cfg.cwd = dir.path().display().to_string();
        let mut h = new(
            Box::new(SharedFakeProvider(Arc::new(FakeProvider::new(Vec::new())))),
            Box::new(crate::localenv::new_local_env(
                dir.path().display().to_string(),
                None,
            )),
            cfg,
            Vec::new(),
        );
        h.compile_deny().unwrap();
        assert!(h.denied("cat .hive/private/token").is_some());
        assert!(
            h.fs()
                .resolve_action_path(".hive/private/token", false)
                .is_err()
        );
        // The home's name from before the rename is closed the same way,
        // as a path and as the variable that names it.
        fs::create_dir_all(dir.path().join(".pulse/private")).unwrap();
        fs::write(dir.path().join(".pulse/private/token"), "secret").unwrap();
        fs::create_dir_all(dir.path().join(".pulse/automations")).unwrap();
        fs::write(dir.path().join(".pulse/automations/check.sh"), "exit 0\n").unwrap();
        for cmd in [
            "cat ~/.pulse/private/providers/copilot.json",
            "cat /Users/x/.pulse/private/token",
            "cat $PULSE_HOME/private/token",
            "cat ${PULSE_HOME}/private/token",
            "cat ${HIVE_HOME}/private/token",
        ] {
            assert!(h.denied(cmd).is_some(), "{cmd}");
        }
        assert!(
            h.fs()
                .resolve_action_path(".pulse/private/token", false)
                .is_err()
        );
        // The rest of the older folder is an ordinary path: the file is
        // there, so only the rule could refuse it, and it does not.
        assert!(
            h.fs()
                .resolve_action_path(".pulse/automations/check.sh", false)
                .is_ok()
        );
        for cmd in ["cat .pulse/automations/check.sh", "ls ~/.pulsed/private"] {
            assert!(h.denied(cmd).is_none(), "{cmd}");
        }
    }

    #[test]
    fn limits() {
        let _serial = crate::test_helpers::serial();
        let mut cfg = base_config();
        cfg.max_steps = 1;
        let p = Arc::new(FakeProvider::new(vec![resp(tool("echo hi"))]));
        let (_, got) = run_agent(p, Arc::new(Mutex::new(FakeEnv::default())), cfg).unwrap();
        assert_eq!(got.exit_status, EXIT_STEP_LIMIT);
        assert_eq!(got.calls, 1);

        let mut cfg = base_config();
        cfg.wall_time = Duration::from_millis(50);
        cfg.step_timeout = Duration::from_secs(1);
        let dir = tempfile::tempdir().unwrap();
        let mut h = new(
            Box::new(SharedFakeProvider(Arc::new(FakeProvider::new(vec![resp(
                msg("```bash\nsleep 5\n```"),
            )])))),
            Box::new(crate::localenv::new_local_env(
                dir.path().display().to_string(),
                None,
            )),
            cfg,
            Vec::new(),
        );
        let got = h.run().unwrap();
        assert_eq!(
            got.exit_status, EXIT_TIME_LIMIT,
            "exit = {}, want {}",
            got.exit_status, EXIT_TIME_LIMIT
        );
    }

    #[test]
    fn cost_limit_stops_run() {
        let _serial = crate::test_helpers::serial();
        let p = Arc::new(FakeProvider::new(vec![
            hive_provider::Response {
                message: Some(tool("echo one")),
                usage: Usage {
                    cost: 0.6,
                    ..Usage::default()
                },
                ..hive_provider::Response::default()
            },
            hive_provider::Response {
                message: Some(tool("echo two")),
                usage: Usage {
                    cost: 0.6,
                    ..Usage::default()
                },
                ..hive_provider::Response::default()
            },
        ]));
        let mut cfg = base_config();
        cfg.max_cost = 1.0;
        let env = Arc::new(Mutex::new(FakeEnv {
            observations: vec![
                Observation {
                    output: "one\n".into(),
                    exit_code: 0,
                    ..Observation::default()
                },
                Observation {
                    output: "two\n".into(),
                    exit_code: 0,
                    ..Observation::default()
                },
            ],
            ..FakeEnv::default()
        }));
        let (_, got) = run_agent(p, env, cfg).unwrap();
        assert_eq!(got.exit_status, EXIT_COST_LIMIT);
        assert_eq!(got.calls, 2);
        assert!(got.error.contains("cost budget"));
    }

    #[test]
    fn budget_notice_not_sent_below_ten_steps() {
        let _serial = crate::test_helpers::serial();
        let p = Arc::new(FakeProvider::new(
            (0..9).map(|_| resp(tool("true"))).collect(),
        ));
        let mut cfg = base_config();
        cfg.max_steps = 9;
        let (_, got) = run_agent(
            p.clone(),
            Arc::new(Mutex::new(FakeEnv {
                default_output: "ok\n".into(),
                ..FakeEnv::default()
            })),
            cfg,
        )
        .unwrap();
        assert_eq!(got.exit_status, EXIT_STEP_LIMIT);
        assert!(p.requests().iter().all(|r| {
            !r.messages
                .iter()
                .any(|m| m.content.starts_with("Budget notice:"))
        }));
    }

    #[test]
    fn budget_notice_appears_once_and_can_submit() {
        let _serial = crate::test_helpers::serial();
        let p = Arc::new(BudgetAwareProvider {
            requests: Mutex::new(Vec::new()),
        });
        let mut cfg = base_config();
        cfg.max_steps = 20;
        let notes: Arc<Mutex<Vec<Step>>> = Arc::new(Mutex::new(Vec::new()));
        let notes_sink = notes.clone();
        let mut h = new(
            Box::new(SharedBudgetProvider(p.clone())),
            Box::new(Arc::new(Mutex::new(FakeEnv {
                default_output: "ok\n".into(),
                ..FakeEnv::default()
            }))),
            cfg.clone(),
            vec![Box::new(SinkFunc(move |s| {
                if s.kind == StepKind::Note && s.content.starts_with("Budget notice:") {
                    notes_sink.lock().unwrap().push(s);
                }
            }))],
        );
        let got = h.run().unwrap();
        assert!(
            got.exit_status == EXIT_SUBMITTED
                && got.calls == 19
                && got.submission.contains("SUMMARY: done after notice"),
            "unexpected result: {got:?}"
        );
        assert_eq!(
            notes.lock().unwrap().len(),
            1,
            "budget notes = {}, want 1",
            notes.lock().unwrap().len()
        );
        let reqs = p.requests();
        let notice_req = cfg.max_steps - 5.min(cfg.max_steps / 10);
        assert!(
            reqs.len() == got.calls as usize
                && request_has_budget_notice(&reqs[notice_req as usize]),
            "notice missing from request {notice_req} of {}",
            reqs.len()
        );
        for (i, req) in reqs.iter().enumerate() {
            let count = req
                .messages
                .iter()
                .filter(|m| m.role == Role::User && m.content.starts_with("Budget notice:"))
                .count();
            if i < notice_req as usize {
                assert_eq!(count, 0, "request {i} has early budget notice");
            }
            if i >= notice_req as usize {
                assert_eq!(count, 1, "request {i} budget notices = {count}, want 1");
            }
        }
    }

    #[test]
    fn prune_note_emitted_once_per_level() {
        let _serial = crate::test_helpers::serial();
        // The provider reports a prompt past the compaction threshold but
        // under the hard one, and compaction is off: level 1 every call.
        let past_threshold = |mut r: hive_provider::Response| {
            r.usage.prompt_tokens = 750;
            r
        };
        let p = Arc::new(FakeProvider::new(vec![
            past_threshold(resp(tool("long"))),
            past_threshold(resp(tool("long"))),
            past_threshold(resp(tool("long"))),
            past_threshold(resp(tool("long"))),
            resp(msg("SUMMARY: done")),
        ]));
        let mut cfg = base_config();
        cfg.keep_observations = 1;
        cfg.context_window = 1000;
        let env = Arc::new(Mutex::new(FakeEnv {
            default_output: "x\n".repeat(20),
            ..FakeEnv::default()
        }));
        let notes: Arc<Mutex<Vec<Step>>> = Arc::new(Mutex::new(Vec::new()));
        let notes_sink = notes.clone();
        let mut h = new(
            Box::new(SharedFakeProvider(p)),
            Box::new(env),
            cfg,
            vec![Box::new(SinkFunc(move |s| {
                if s.kind == StepKind::Note {
                    notes_sink.lock().unwrap().push(s);
                }
            }))],
        );
        let got = h.run().unwrap();
        assert_eq!(got.exit_status, EXIT_SUBMITTED);
        let notes = notes.lock().unwrap();
        assert_eq!(notes.len(), 1);
        assert!(notes[0].content.contains("level 1, keep 1"));
    }

    #[test]
    fn long_run_stays_under_window() {
        let _serial = crate::test_helpers::serial();
        // The provider reports no usage, so the size estimate decides when
        // older observations collapse.
        let mut responses = (0..80)
            .map(|_| resp(tool("yes | head -c 20000")))
            .collect::<Vec<_>>();
        responses.push(resp(msg("SUMMARY: done")));
        let p = Arc::new(FakeProvider::new(responses));
        let mut cfg = base_config();
        cfg.max_steps = 100;
        cfg.context_window = 128000;
        cfg.output_limit = 20000;
        let notes: Arc<Mutex<Vec<Step>>> = Arc::new(Mutex::new(Vec::new()));
        let notes_sink = notes.clone();
        let mut h = new(
            Box::new(SharedFakeProvider(p.clone())),
            Box::new(Arc::new(Mutex::new(FakeEnv {
                default_output: "x\n".repeat(10000),
                ..FakeEnv::default()
            }))),
            cfg.clone(),
            vec![Box::new(SinkFunc(move |s| {
                if s.kind == StepKind::Note {
                    notes_sink.lock().unwrap().push(s);
                }
            }))],
        );
        let got = h.run().unwrap();
        assert_eq!(
            got.exit_status, EXIT_SUBMITTED,
            "exit = {}",
            got.exit_status
        );
        let limit = (0.8 * f64::from(cfg.context_window)) as usize;
        for (i, req) in p.requests().iter().enumerate() {
            if i < 6 {
                continue;
            }
            let chars = request_chars_for_test(req);
            if ((chars as f64) * 0.25) as usize > limit {
                panic!(
                    "request {i} has {chars} chars (~{} tokens), over limit {limit}",
                    ((chars as f64) * 0.25) as usize
                );
            }
        }
        assert!(!notes.lock().unwrap().is_empty(), "no prune note emitted");
    }

    #[test]
    fn deny_refuses_without_executing() {
        let _serial = crate::test_helpers::serial();
        let p = Arc::new(FakeProvider::new(vec![
            resp(tool("git push origin main")),
            resp(msg("SUMMARY: done")),
        ]));
        let env = Arc::new(Mutex::new(FakeEnv::default()));
        let (h, got) = run_agent(p, env.clone(), base_config()).unwrap();
        assert_eq!(got.exit_status, EXIT_SUBMITTED);
        assert!(env.lock().unwrap().commands.is_empty());
        assert!(h.messages()[3].content.contains("refused by policy"));
    }

    #[test]
    fn pattern_kill_is_refused_and_kill_of_a_pid_runs() {
        let _serial = crate::test_helpers::serial();
        // The command that stopped every worker on the machine (TASK-151).
        let pkill = r#"pkill -f "mock/server.mjs" -U $(id -u) -f"#;
        let p = Arc::new(FakeProvider::new(vec![
            resp(tool(pkill)),
            resp(tool("kill 4242")),
            resp(msg("SUMMARY: done")),
        ]));
        let env = Arc::new(Mutex::new(FakeEnv::default()));
        let (h, got) = run_agent(p, env.clone(), base_config()).unwrap();
        assert_eq!(got.exit_status, EXIT_SUBMITTED);
        assert_eq!(env.lock().unwrap().commands, vec!["kill 4242".to_string()]);
        let refusal = h
            .messages()
            .iter()
            .find(|m| m.content.contains("stop only what you started"))
            .map(|m| m.content.clone())
            .expect("the pkill observation carries the refusal");
        assert!(refusal.contains("kill <pid>"), "{refusal}");
    }

    #[test]
    fn tag_rule_refuses_making_and_deleting_a_tag_but_not_listing() {
        let rule = Regex::new(DEFAULT_DENY[2]).unwrap();
        assert_eq!(
            deny_description(DEFAULT_DENY[2]),
            "git tag create/delete is disabled"
        );
        for denied in [
            "git tag v4",
            "git tag v4 HEAD~1",
            "git tag -a v4 -m 'release'",
            "git tag -s v4",
            "git tag -f v4",
            "git tag -d v4",
            "git tag --delete v4",
            "git tag --annotate v4",
            "git tag -am 'release' v4",
            "cd clone && git tag v4 && git log -1",
            "GIT tag v4",
        ] {
            assert!(rule.is_match(denied), "should refuse: {denied}");
        }
        for allowed in [
            "git tag",
            "git tag -l",
            "git tag -l 'v*'",
            "git tag --list",
            "git tag -n",
            "git tag --contains HEAD",
            "git tag --sort=-creatordate",
            "git tag | head",
            "git tag && git log -1",
            "cd /private/tmp/mh/clone && git tag -l && git log --oneline -3",
            "git log --tags",
            "git describe --tags",
        ] {
            assert!(!rule.is_match(allowed), "should allow: {allowed}");
        }
    }

    #[test]
    fn credential_rule_covers_every_hive_home_but_not_the_macos_private_root() {
        let rule = Regex::new(DEFAULT_DENY[4]).unwrap();
        for denied in [
            "cat ~/.hive/private/providers/github",
            "ls ~/.hive/private",
            "cat /Users/me/.hive/private/providers/github",
            "cat \"$HIVE_HOME/private/providers/github\"",
            "cat ${HIVE_HOME}/private/heldout/h1.json",
            "ls /Users/me/.hive/fleet/x/homes/2/private/heldout",
            "cat /opt/hive-home/private/providers/github",
            "cat ~/.ssh/id_ed25519",
            "cat .netrc",
            "ls ~/.copilot",
            "cat ~/.config/gh/hosts.yml",
        ] {
            assert!(rule.is_match(denied), "should refuse: {denied}");
        }
        for allowed in [
            "cd /private/tmp/mh/clone && git tag -l && git log --oneline -3",
            "ls /private/var/folders/5h/T/hive-runner-f2",
            "cat storage/private/notes.txt",
            "grep -rn private src/",
        ] {
            assert!(!rule.is_match(allowed), "should run: {allowed}");
        }
    }

    #[test]
    fn local_env_timeout_kills_process_group() {
        let _serial = crate::test_helpers::serial();
        let start = Instant::now();
        let dir = tempfile::tempdir().unwrap();
        let obs = crate::localenv::new_local_env(dir.path().display().to_string(), None).execute(
            &CancelToken::new(),
            "sleep 5",
            Duration::from_millis(200),
        );
        assert!(obs.timed_out && obs.exit_code == -1, "obs = {obs:?}");
        assert!(
            start.elapsed() <= Duration::from_secs(2),
            "timeout took too long: {:?}",
            start.elapsed()
        );
    }

    #[test]
    fn truncation_keeps_head_tail() {
        let _serial = crate::test_helpers::serial();
        let out = format_observation(
            &Observation {
                output: "abcdefghijklmnopqrstuvwxyz".into(),
                exit_code: 0,
                ..Observation::default()
            },
            10,
        );
        assert!(out.contains("abcde"));
        assert!(out.contains("vwxyz"));
        assert!(out.contains("characters omitted"));
    }

    #[test]
    fn provider_errors() {
        let _serial = crate::test_helpers::serial();
        for (err, want) in [
            (
                anyhow!(hive_provider::err_not_logged_in()),
                EXIT_NOT_LOGGED_IN,
            ),
            (
                anyhow!("provider failed with   spaces"),
                EXIT_PROVIDER_ERROR,
            ),
        ] {
            let p = Arc::new(FakeProvider::with_err(err));
            let (_, got) =
                run_agent(p, Arc::new(Mutex::new(FakeEnv::default())), base_config()).unwrap();
            assert_eq!(got.exit_status, want);
            assert!(!got.error.is_empty());
        }
    }

    /// Streams part of a reply then breaks `failures` times, then answers:
    /// a command first, then the summary.
    struct BrokenStream {
        failures: Mutex<u32>,
        calls: Mutex<u32>,
        answered: Mutex<u32>,
    }

    impl BrokenStream {
        fn breaking(failures: u32) -> Arc<Self> {
            Arc::new(Self {
                failures: Mutex::new(failures),
                calls: Mutex::new(0),
                answered: Mutex::new(0),
            })
        }
    }

    struct SharedBrokenStream(Arc<BrokenStream>);

    impl Provider for SharedBrokenStream {
        fn name(&self) -> &str {
            "broken"
        }
        fn label(&self) -> &str {
            "Broken"
        }
        fn chat(
            &self,
            _cancel: &CancelToken,
            _req: Request,
        ) -> anyhow::Result<hive_provider::Response> {
            Err(anyhow!("the test streams"))
        }
        fn chat_stream(
            &self,
            _cancel: &CancelToken,
            _req: Request,
            on_text: &mut dyn FnMut(&str),
        ) -> anyhow::Result<hive_provider::Response> {
            *self.0.calls.lock().unwrap() += 1;
            let mut failures = self.0.failures.lock().unwrap();
            if *failures > 0 {
                *failures -= 1;
                on_text("SUMM");
                return Err(hive_provider::ProviderError::new(
                    "broken",
                    0,
                    "stream_interrupted",
                    "the reply stopped part way: error decoding response body",
                    false,
                )
                .into());
            }
            let mut answered = self.0.answered.lock().unwrap();
            *answered += 1;
            if *answered == 1 {
                return Ok(resp(tool("true")));
            }
            on_text("SUMMARY: done");
            Ok(resp(msg("SUMMARY: done")))
        }
        fn models(&self, _cancel: &CancelToken) -> anyhow::Result<Vec<Model>> {
            Ok(Vec::new())
        }
        fn status(&self, _cancel: &CancelToken) -> anyhow::Result<Login> {
            Ok(Login::default())
        }
    }

    /// Records what a stream sink hears: text pieces and `|` for a restart.
    struct RecordingStream(Arc<Mutex<String>>);

    impl StreamSink for RecordingStream {
        fn text(&mut self, text: &str) {
            self.0.lock().unwrap().push_str(text);
        }
        fn restart(&mut self) {
            self.0.lock().unwrap().push('|');
        }
    }

    #[test]
    fn a_reply_whose_stream_breaks_is_asked_for_again() {
        let _serial = crate::test_helpers::serial();
        // Two breaks fit the allowance: the first reply arrives on the
        // third call, the sink was told to start over before each retry,
        // and a Note step says so; the summary follows.
        let p = BrokenStream::breaking(STREAM_RETRIES);
        let seen: Arc<Mutex<Vec<Step>>> = Arc::new(Mutex::new(Vec::new()));
        let sink_steps = seen.clone();
        let mut h = new(
            Box::new(SharedBrokenStream(p.clone())),
            Box::new(Arc::new(Mutex::new(FakeEnv::default()))),
            base_config(),
            vec![Box::new(SinkFunc(move |s: Step| {
                sink_steps.lock().unwrap().push(s)
            }))],
        );
        let heard = Arc::new(Mutex::new(String::new()));
        h.set_stream(Box::new(RecordingStream(heard.clone())));
        let got = h.run().unwrap();
        assert_eq!(got.exit_status, EXIT_SUBMITTED, "{}", got.error);
        assert_eq!(*p.calls.lock().unwrap(), STREAM_RETRIES + 2);
        assert_eq!(got.calls, STREAM_RETRIES as i32 + 2);
        assert_eq!(heard.lock().unwrap().as_str(), "SUMM|SUMM|SUMMARY: done");
        let notes: Vec<String> = seen
            .lock()
            .unwrap()
            .iter()
            .filter(|s| s.kind == StepKind::Note)
            .map(|s| s.content.clone())
            .collect();
        assert_eq!(notes.len(), STREAM_RETRIES as usize, "{notes:?}");
        assert!(notes[0].contains("asking again (1 of 2)"), "{notes:?}");
        assert!(
            notes[0].contains("error decoding response body"),
            "{notes:?}"
        );

        // One break more than the allowance stops the turn as before.
        let p = BrokenStream::breaking(STREAM_RETRIES + 1);
        let mut h = new(
            Box::new(SharedBrokenStream(p.clone())),
            Box::new(Arc::new(Mutex::new(FakeEnv::default()))),
            base_config(),
            Vec::new(),
        );
        h.set_stream(Box::new(RecordingStream(Arc::new(Mutex::new(
            String::new(),
        )))));
        let got = h.run().unwrap();
        assert_eq!(got.exit_status, EXIT_PROVIDER_ERROR);
        assert!(got.error.contains("stopped part way"), "{}", got.error);
        assert_eq!(*p.calls.lock().unwrap(), STREAM_RETRIES + 1);
    }

    /// Answers streamed calls only: a `chat` call is the bug.
    struct StreamOnly {
        calls: Mutex<u32>,
        shown: Mutex<String>,
    }

    struct SharedStreamOnly(Arc<StreamOnly>);

    impl Provider for SharedStreamOnly {
        fn name(&self) -> &str {
            "stream-only"
        }
        fn label(&self) -> &str {
            "Stream only"
        }
        fn chat(
            &self,
            _cancel: &CancelToken,
            _req: Request,
        ) -> anyhow::Result<hive_provider::Response> {
            Err(anyhow!(
                "a whole reply was asked for: it has to finish inside the transport timeout"
            ))
        }
        fn chat_stream(
            &self,
            _cancel: &CancelToken,
            _req: Request,
            on_text: &mut dyn FnMut(&str),
        ) -> anyhow::Result<hive_provider::Response> {
            let mut calls = self.0.calls.lock().unwrap();
            *calls += 1;
            if *calls == 1 {
                return Ok(resp(tool("true")));
            }
            on_text("SUMMARY: done");
            self.0.shown.lock().unwrap().push_str("SUMMARY: done");
            Ok(resp(msg("SUMMARY: done")))
        }
        fn models(&self, _cancel: &CancelToken) -> anyhow::Result<Vec<Model>> {
            Ok(Vec::new())
        }
        fn status(&self, _cancel: &CancelToken) -> anyhow::Result<Login> {
            Ok(Login::default())
        }
    }

    #[test]
    fn a_run_without_a_stream_sink_still_streams_its_model_calls() {
        let _serial = crate::test_helpers::serial();
        // A job run shows its replies to nobody, yet every call is a
        // streamed one: a whole reply would have to finish inside the HTTP
        // client's timeout, and a model that thinks for longer was cut off
        // and asked again until the run stopped with `error sending
        // request`. The streamed reply is folded the same, the text going
        // nowhere.
        let p = Arc::new(StreamOnly {
            calls: Mutex::new(0),
            shown: Mutex::new(String::new()),
        });
        let mut h = new(
            Box::new(SharedStreamOnly(p.clone())),
            Box::new(Arc::new(Mutex::new(FakeEnv::default()))),
            base_config(),
            Vec::new(),
        );
        assert!(h.stream.is_none(), "no sink: a job run");
        let got = h.run().unwrap();
        assert_eq!(got.exit_status, EXIT_SUBMITTED, "{}", got.error);
        assert_eq!(got.submission, "SUMMARY: done");
        assert_eq!(*p.calls.lock().unwrap(), 2);
        assert_eq!(got.calls, 2);
        let replies: Vec<&Step> = h
            .steps
            .iter()
            .filter(|s| s.kind == StepKind::Assistant)
            .collect();
        assert_eq!(replies.len(), 2);
        assert_eq!(replies[1].content, "SUMMARY: done");

        // A stream that breaks part way is asked for again without a
        // sink too; there is nothing to tell to start over.
        let p = BrokenStream::breaking(1);
        let mut h = new(
            Box::new(SharedBrokenStream(p.clone())),
            Box::new(Arc::new(Mutex::new(FakeEnv::default()))),
            base_config(),
            Vec::new(),
        );
        let got = h.run().unwrap();
        assert_eq!(got.exit_status, EXIT_SUBMITTED, "{}", got.error);
        assert_eq!(*p.calls.lock().unwrap(), 3, "one break, then two replies");
        assert!(
            note_texts(&h)
                .iter()
                .any(|n| n.contains("asking again (1 of 2)")),
            "{:?}",
            note_texts(&h)
        );
    }

    #[test]
    fn cancellation_reports_owner_reason() {
        let _serial = crate::test_helpers::serial();
        let dir = tempfile::tempdir().unwrap();
        let cancel_file = dir.path().join("cancel");
        fs::write(&cancel_file, "stop").unwrap();
        let mut cfg = base_config();
        cfg.cancel_file = cancel_file.display().to_string();
        let p = Arc::new(FakeProvider::new(Vec::new()));
        let (_, got) = run_agent(p, Arc::new(Mutex::new(FakeEnv::default())), cfg).unwrap();
        assert_eq!(got.exit_status, EXIT_CANCELLED);
        assert_eq!(got.error, ERR_OWNER_CANCELLED);

        let cancel = CancelToken::new();
        cancel.cancel();
        let mut cfg = base_config();
        cfg.cancel_reason = ERR_OWNER_CANCELLED.into();
        let mut h = new(
            Box::new(SharedFakeProvider(Arc::new(FakeProvider::new(Vec::new())))),
            Box::new(Arc::new(Mutex::new(FakeEnv::default()))),
            cfg,
            Vec::new(),
        );
        let got = h.run_with_cancel(&cancel).unwrap();
        assert_eq!(got.exit_status, EXIT_CANCELLED);
        assert_eq!(got.error, ERR_OWNER_CANCELLED);
    }

    #[test]
    fn a_hold_ends_the_run_held_not_cancelled() {
        let _serial = crate::test_helpers::serial();
        // The watcher raises the hold and cancels: the next step boundary
        // reads `held`, the trajectory keeps every message so far.
        let p = Arc::new(FakeProvider::new(vec![
            resp(tool("echo one")),
            resp(msg("SUMMARY: never reached")),
        ]));
        let cancel = CancelToken::new();
        let mut h = new(
            Box::new(SharedFakeProvider(p.clone())),
            Box::new(Arc::new(Mutex::new(FakeEnv::default()))),
            base_config(),
            Vec::new(),
        );
        let hold = h.hold_flag();
        // Raised before the run: it ends at the first boundary.
        hold.store(true, Ordering::SeqCst);
        cancel.cancel();
        let got = h.run_with_cancel(&cancel).unwrap();
        assert_eq!(got.exit_status, EXIT_HELD);
        assert_eq!(got.error, HELD_REASON);
        assert_eq!(p.requests().len(), 0, "no model call after the hold");
        let traj = h.trajectory();
        assert_eq!(traj.info.exit_status, EXIT_HELD);
        assert!(
            traj.messages
                .iter()
                .any(|m| matches!(m.role, Role::User) && m.content == "do it"),
            "the task is in the carried-over conversation: {:?}",
            traj.messages
        );
        // Without the hold the same cancel reads `cancelled`.
        let cancel = CancelToken::new();
        cancel.cancel();
        let mut h = new(
            Box::new(SharedFakeProvider(Arc::new(FakeProvider::new(Vec::new())))),
            Box::new(Arc::new(Mutex::new(FakeEnv::default()))),
            base_config(),
            Vec::new(),
        );
        let got = h.run_with_cancel(&cancel).unwrap();
        assert_eq!(got.exit_status, EXIT_CANCELLED);
    }

    #[test]
    fn resume_run_carries_the_task_and_opens_with_the_continuation() {
        let _serial = crate::test_helpers::serial();
        let plain = |role: Role, content: &str| Message {
            role,
            content: content.into(),
            tool_calls: Vec::new(),
            tool_call_id: String::new(),
            name: String::new(),
            ..Default::default()
        };
        // The carried conversation ends in a tool round the hold cut:
        // the assistant's call has no result, so it goes.
        let carried = vec![
            plain(Role::System, "an old prompt"),
            plain(Role::User, "fix the flaky test"),
            tool("cargo test"),
            Message {
                role: Role::Tool,
                content: "ok".into(),
                tool_calls: Vec::new(),
                tool_call_id: "call-1".into(),
                name: "bash".into(),
                ..Default::default()
            },
            plain(Role::Assistant, "I will look at the test file"),
            tool("cat tests/flaky.rs"),
        ];
        let p = Arc::new(FakeProvider::new(vec![resp(msg("SUMMARY: done"))]));
        let mut cfg = base_config();
        cfg.task = "carry on where you stopped".into();
        let mut h = new(
            Box::new(SharedFakeProvider(p.clone())),
            Box::new(Arc::new(Mutex::new(FakeEnv::default()))),
            cfg,
            Vec::new(),
        );
        h.resume_run(carried, "carry on where you stopped").unwrap();
        assert_eq!(
            h.cfg.task, "fix the flaky test",
            "the task is the earlier session's first message"
        );
        let got = h.run().unwrap();
        assert_eq!(
            got.exit_status,
            EXIT_SUBMITTED,
            "{} / {:?}",
            got.error,
            p.requests()
                .iter()
                .map(|r| r
                    .messages
                    .iter()
                    .map(|m| format!("{:?}:{}", m.role, one_line(&m.content, 60)))
                    .collect::<Vec<_>>())
                .collect::<Vec<_>>()
        );
        let req = p.requests().remove(0);
        let roles: Vec<Role> = req.messages.iter().map(|m| m.role.clone()).collect();
        assert_eq!(
            roles,
            vec![
                Role::System,
                Role::User,
                Role::Assistant,
                Role::Tool,
                Role::Assistant,
                Role::User,
                Role::User
            ],
            "the dangling call is trimmed, the old prompt is not carried: {:?}",
            req.messages
        );
        assert_eq!(req.messages[1].content, "fix the flaky test");
        assert_eq!(req.messages[4].content, "I will look at the test file");
        assert!(
            req.messages[5]
                .content
                .contains("resumed an earlier session: 4 messages"),
            "{}",
            req.messages[5].content
        );
        assert_eq!(
            req.messages[6].content, "carry on where you stopped",
            "the run opens with the continuation, not the task again"
        );
        // Guards.
        let mut h = new(
            Box::new(SharedFakeProvider(Arc::new(FakeProvider::new(Vec::new())))),
            Box::new(Arc::new(Mutex::new(FakeEnv::default()))),
            base_config(),
            Vec::new(),
        );
        assert!(
            h.resume_run(vec![plain(Role::Assistant, "no task here")], "go")
                .is_err()
        );
        assert!(h.resume_run(vec![plain(Role::User, "task")], " ").is_err());
    }

    #[test]
    fn trim_dangling_tool_calls_cuts_only_unanswered_rounds() {
        let plain = |role: Role, content: &str| Message {
            role,
            content: content.into(),
            tool_calls: Vec::new(),
            tool_call_id: String::new(),
            name: String::new(),
            ..Default::default()
        };
        let result = |id: &str| Message {
            role: Role::Tool,
            content: "ok".into(),
            tool_calls: Vec::new(),
            tool_call_id: id.into(),
            name: "bash".into(),
            ..Default::default()
        };
        let two_calls = Message {
            tool_calls: vec![
                ToolCall {
                    id: "a".into(),
                    name: "bash".into(),
                    arguments: "{}".into(),
                },
                ToolCall {
                    id: "b".into(),
                    name: "bash".into(),
                    arguments: "{}".into(),
                },
            ],
            ..tool("x")
        };
        // Complete: unchanged.
        let complete = vec![
            plain(Role::User, "t"),
            two_calls.clone(),
            result("a"),
            result("b"),
            plain(Role::Assistant, "done"),
        ];
        assert_eq!(trim_dangling_tool_calls(complete.clone()), complete);
        // One of two results missing: the round goes, with what followed.
        let partial = vec![
            plain(Role::User, "t"),
            plain(Role::Assistant, "first"),
            two_calls.clone(),
            result("a"),
        ];
        assert_eq!(
            trim_dangling_tool_calls(partial),
            vec![plain(Role::User, "t"), plain(Role::Assistant, "first")]
        );
        // Two dangling rounds in a row (a crash mid-batch): both go.
        let twice = vec![plain(Role::User, "t"), tool("one"), two_calls];
        assert_eq!(
            trim_dangling_tool_calls(twice),
            vec![plain(Role::User, "t")]
        );
        assert!(trim_dangling_tool_calls(Vec::new()).is_empty());
    }

    #[test]
    fn provider_call_cancellation_reports_cancel_reason() {
        let _serial = crate::test_helpers::serial();
        for (name, owner, want) in [
            ("plain", false, "interrupted: context canceled"),
            ("owner", true, ERR_OWNER_CANCELLED),
        ] {
            let p = Arc::new(BlockingProvider {
                started: (Mutex::new(false), Condvar::new()),
            });
            let cancel = CancelToken::new();
            let mut cfg = base_config();
            if owner {
                cfg.cancel_reason = ERR_OWNER_CANCELLED.into();
            }
            let token = cancel.clone();
            let provider = p.clone();
            let done = std::thread::spawn(move || {
                let mut h = new(
                    Box::new(SharedBlockingProvider(provider)),
                    Box::new(Arc::new(Mutex::new(FakeEnv::default()))),
                    cfg,
                    Vec::new(),
                );
                h.run_with_cancel(&token)
            });
            let (lock, cv) = &p.started;
            let started = cv
                .wait_timeout_while(lock.lock().unwrap(), Duration::from_secs(1), |started| {
                    !*started
                })
                .unwrap();
            assert!(*started.0, "provider call did not start");
            cancel.cancel();
            let got = done.join().unwrap().unwrap();
            assert!(
                got.exit_status == EXIT_CANCELLED && got.error == want,
                "{name} cancel result = {got:?}, want {want:?}"
            );
        }
    }

    #[test]
    fn write_trajectory() {
        let _serial = crate::test_helpers::serial();
        let p = Arc::new(FakeProvider::new(vec![
            resp(msg("SUMMARY: done")),
            resp(msg("SUMMARY: done")),
        ]));
        let (h, got) =
            run_agent(p, Arc::new(Mutex::new(FakeEnv::default())), base_config()).unwrap();
        if got.exit_status != EXIT_SUBMITTED {
            panic!("{}", got.exit_status);
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nested/trajectory.json");
        if let Err(err) = super::write_trajectory(path.to_str().unwrap(), &h.trajectory()) {
            panic!("{err}");
        }
        let data = fs::read_to_string(&path).unwrap();
        if !data.contains("\"trajectory_format\": \"hive-harness-1\"")
            || !data.contains("\"exit_status\": \"submitted\"")
        {
            panic!("bad trajectory: {data}");
        }
    }

    #[test]
    fn trajectory_written_every_step() {
        let _serial = crate::test_helpers::serial();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("trajectory.json");
        let p = Arc::new(FakeProvider::new(vec![
            resp(tool("echo hi")),
            resp(msg("SUMMARY: done")),
        ]));
        let env = Arc::new(Mutex::new(FakeEnv {
            observations: vec![Observation {
                output: "hi\n".into(),
                exit_code: 0,
                ..Observation::default()
            }],
            ..FakeEnv::default()
        }));
        let trajectory_log = TestTrajectorySink {
            path: path.display().to_string(),
            steps: Vec::new(),
        };
        let saw_checkpoint = Arc::new(Mutex::new(false));
        let saw = saw_checkpoint.clone();
        let check_path = path.clone();
        let check = SinkFunc(move |s: Step| {
            if s.n != 1 {
                return;
            }
            let data = fs::read_to_string(&check_path).unwrap();
            let traj: Trajectory = serde_json::from_str(&data).unwrap();
            assert!(
                traj.steps.len() >= 2,
                "checkpoint has {} steps, want at least 2",
                traj.steps.len()
            );
            *saw.lock().unwrap() = true;
        });
        let mut agent = new(
            Box::new(SharedFakeProvider(p)),
            Box::new(env),
            base_config(),
            vec![Box::new(trajectory_log), Box::new(check)],
        );
        let got = agent.run().unwrap();
        assert_eq!(
            got.exit_status, EXIT_SUBMITTED,
            "exit = {}",
            got.exit_status
        );
        assert!(
            *saw_checkpoint.lock().unwrap(),
            "checkpoint was not observed after the second step"
        );
        super::write_trajectory(path.to_str().unwrap(), &agent.trajectory()).unwrap();
        let data = fs::read_to_string(&path).unwrap();
        let traj: Trajectory = serde_json::from_str(&data).unwrap();
        assert_eq!(
            traj.steps.len(),
            agent.trajectory().steps.len(),
            "final trajectory steps = {}, want {}",
            traj.steps.len(),
            agent.trajectory().steps.len()
        );
        assert!(
            fs::metadata(path.with_extension("json.tmp")).is_err(),
            "tmp file left behind"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&path).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
        assert!(data.contains("call-1"));
    }

    #[test]
    fn sink_panic_is_swallowed() {
        let _serial = crate::test_helpers::serial();
        let p = Arc::new(FakeProvider::new(vec![
            resp(msg("SUMMARY: done")),
            resp(msg("SUMMARY: done")),
        ]));
        let mut h = new(
            Box::new(SharedFakeProvider(p)),
            Box::new(Arc::new(Mutex::new(FakeEnv::default()))),
            base_config(),
            vec![Box::new(SinkFunc(|_| panic!("boom")))],
        );
        let got = h.run().unwrap();
        assert_eq!(got.exit_status, EXIT_SUBMITTED);
    }

    #[test]
    fn complete_task_marker_from_command_output_submits() {
        let _serial = crate::test_helpers::serial();
        let p = Arc::new(FakeProvider::new(vec![resp(msg(
            "```bash\necho marker\n```",
        ))]));
        let env = Arc::new(Mutex::new(FakeEnv {
            observations: vec![Observation {
                output: "COMPLETE_TASK_AND_SUBMIT_FINAL_OUTPUT\nSUMMARY: from marker\n".into(),
                exit_code: 0,
                ..Observation::default()
            }],
            ..FakeEnv::default()
        }));
        let (_, got) = run_agent(p, env, base_config()).unwrap();
        assert_eq!(got.exit_status, EXIT_SUBMITTED);
        assert_eq!(got.submission.trim(), "SUMMARY: from marker");
    }

    #[test]
    fn unsuccessful_command_cannot_submit() {
        let _serial = crate::test_helpers::serial();
        for obs in [
            Observation {
                output: "COMPLETE_TASK_AND_SUBMIT_FINAL_OUTPUT\nSUMMARY: prematurely done".into(),
                exit_code: 1,
                ..Observation::default()
            },
            Observation {
                output: "COMPLETE_TASK_AND_SUBMIT_FINAL_OUTPUT\nSUMMARY: prematurely done".into(),
                exit_code: 0,
                timed_out: true,
                duration: Duration::from_secs(1),
                ..Observation::default()
            },
        ] {
            let p = Arc::new(FakeProvider::new(vec![
                resp(msg("```bash\nrun-check\n```")),
                resp(msg("```bash\nrepair-and-check\n```")),
                resp(msg("SUMMARY: repaired and checked")),
            ]));
            let env = Arc::new(Mutex::new(FakeEnv {
                observations: vec![
                    obs.clone(),
                    Observation {
                        output: "check passed".into(),
                        exit_code: 0,
                        ..Observation::default()
                    },
                ],
                ..FakeEnv::default()
            }));
            let (h, got) = run_agent(p, env.clone(), base_config()).unwrap();
            assert_eq!(got.exit_status, EXIT_SUBMITTED);
            assert_eq!(got.submission, "SUMMARY: repaired and checked");
            assert_eq!(env.lock().unwrap().commands[1], "repair-and-check");
            assert!(h.messages()[3].content.contains(&obs.output));
        }
    }

    #[test]
    fn recovery_guidance_preserves_limits_and_policy() {
        let _serial = crate::test_helpers::serial();
        let prompt = default_system_prompt(
            &Arc::new(Mutex::new(FakeEnv::default())).info(),
            base_config(),
        );
        for want in [
            "inspect the cause",
            "peer-help channel",
            "do not repeat an unchanged failure",
            "Never bypass a policy refusal",
            "SUMMARY: blocked:",
            "SUMMARY: failed:",
        ] {
            assert!(prompt.contains(want), "missing {want}");
        }
        let out = format_observation(
            &Observation {
                output: "partial failure".into(),
                exit_code: 124,
                timed_out: true,
                duration: Duration::from_secs(1),
                ..Observation::default()
            },
            200,
        );
        for want in [
            "partial failure",
            "<returncode>124</returncode>",
            "[timed out after 1 s and was killed; the output above is what arrived before that.",
            "wrap it in timeout <secs>",
            "head rather than tail",
            "bash background:true",
            "remaining budget",
            "Do not leave unsupervised background work",
        ] {
            assert!(out.contains(want), "lost {want}: {out}");
        }
    }

    #[test]
    fn older_results_reach_the_provider_trimmed_while_the_run_keeps_them_whole() {
        let _serial = crate::test_helpers::serial();
        let p = Arc::new(FakeProvider::new(vec![
            resp(tool("one")),
            resp(tool("two")),
            resp(tool("three")),
            resp(tool("four")),
            resp(msg("SUMMARY: done")),
        ]));
        let big = |c: char| format!("{}\n", c.to_string().repeat(3000));
        let env = Arc::new(Mutex::new(FakeEnv {
            observations: vec![
                Observation {
                    output: big('a'),
                    exit_code: 0,
                    ..Observation::default()
                },
                Observation {
                    output: "short\n".into(),
                    exit_code: 0,
                    ..Observation::default()
                },
                Observation {
                    output: big('c'),
                    exit_code: 0,
                    ..Observation::default()
                },
                Observation {
                    output: big('d'),
                    exit_code: 0,
                    ..Observation::default()
                },
            ],
            ..FakeEnv::default()
        }));
        let mut cfg = base_config();
        cfg.trim_keep_recent = 2;
        cfg.trim_over = 2000;
        let (h, got) = run_agent(p.clone(), env, cfg).unwrap();
        assert_eq!(got.exit_status, EXIT_SUBMITTED);
        let reqs = p.requests();
        assert_eq!(reqs.len(), 5);
        let results = |req: &Request| -> Vec<String> {
            req.messages
                .iter()
                .filter(|m| m.role == Role::Tool)
                .map(|m| m.content.clone())
                .collect()
        };
        let third = results(&reqs[3]);
        assert_eq!(third.len(), 3, "{third:?}");
        assert!(
            third[0].contains("[... trimmed 1,547 of 3,047 characters of this older result; run the command again if you need them ...]"),
            "the oldest long result is trimmed once two newer ones exist: {}",
            third[0]
        );
        assert!(third[1].contains("short") && !third[1].contains("trimmed"));
        assert!(third[2].len() > 3000, "the latest results travel whole");
        let second = results(&reqs[2]);
        assert!(
            second[0].len() > 3000,
            "with only one newer result the first still travels whole"
        );
        let last = results(&reqs[4]);
        assert!(last[0].contains("trimmed") && !last[1].contains("trimmed"));
        assert!(last[2].len() > 3000 && last[3].len() > 3000);
        let kept: Vec<Message> = h
            .messages()
            .into_iter()
            .filter(|m| m.role == Role::Tool)
            .collect();
        assert!(
            kept.iter().all(|m| !m.content.contains("trimmed")),
            "the conversation keeps every result whole"
        );
        assert!(kept[0].content.len() > 3000);
        let steps = h.trajectory().steps;
        let notes: Vec<&Step> = steps
            .iter()
            .filter(|s| {
                s.kind == StepKind::Note
                    && s.content
                        .starts_with("sending older command outputs trimmed")
            })
            .collect();
        assert_eq!(notes.len(), 1, "the note is written once: {notes:?}");
        assert!(
            notes[0].content.contains(
                "(the last 2 results travel whole, older ones over 2000 characters are trimmed)"
            ),
            "{}",
            notes[0].content
        );
        assert!(
            steps
                .iter()
                .filter(|s| s.kind == StepKind::Observation)
                .all(|s| !s.content.contains("trimmed")),
            "the stored steps are whole"
        );
    }

    #[test]
    fn a_timed_out_command_returns_its_tail_under_the_timeout_line() {
        let mut output = String::new();
        for n in 1..=400 {
            output.push_str(&format!("line {n:03} of the build log\n"));
        }
        let obs = Observation {
            output: output.clone(),
            exit_code: -1,
            timed_out: true,
            duration: Duration::from_secs(900),
            ..Observation::default()
        };
        let out = format_observation(&obs, 2000);
        assert!(
            out.starts_with("<returncode>-1</returncode>\n<output>\n"),
            "{out}"
        );
        assert!(
            out.ends_with("Do not leave unsupervised background work.]\n</output>"),
            "{out}"
        );
        assert!(
            out.contains("line 001 of the build log"),
            "the head is kept"
        );
        assert!(
            out.contains("line 400 of the build log"),
            "the last line is kept"
        );
        assert!(
            out.contains("line 350 of the build log"),
            "the tail gets most of the room"
        );
        assert!(
            !out.contains("line 100 of the build log"),
            "the middle is cut"
        );
        assert!(out.contains("[timed out after 900 s and was killed; the output above is what arrived before that."), "{out}");
        let marker_at = out.find("characters omitted").unwrap();
        let head_at = out.find("line 001").unwrap();
        let tail_at = out.find("line 400").unwrap();
        assert!(
            head_at < marker_at && marker_at < tail_at,
            "head, cut, tail, in that order"
        );
        let whole = format_observation(&obs, 0);
        assert!(whole.contains(&output), "no limit keeps everything");
        let silent = format_observation(
            &Observation {
                output: String::new(),
                exit_code: -1,
                timed_out: true,
                duration: Duration::from_millis(900_400),
                ..Observation::default()
            },
            2000,
        );
        assert_eq!(
            silent
                .lines()
                .nth(2)
                .map(|l| l.starts_with("[timed out after 900 s")),
            Some(true),
            "{silent}"
        );
        let finished = format_observation(
            &Observation {
                output: output.clone(),
                exit_code: 0,
                ..Observation::default()
            },
            2000,
        );
        assert!(!finished.contains("timed out"));
        assert!(
            finished.contains("line 030 of the build log")
                && finished.contains("line 370 of the build log"),
            "a finished command keeps half and half"
        );
    }

    #[test]
    fn truncate_keeping_splits_the_room_as_asked() {
        let s: String = (0..1000).map(|_| 'a').collect();
        let even = truncate_keeping(&s, 200, 100);
        assert_eq!(even, truncate(&s, 200));
        assert!(even.starts_with(&"a".repeat(100)) && even.ends_with(&"a".repeat(100)));
        assert!(even.contains("[... 800 characters omitted ...]"), "{even}");
        let tail = truncate_keeping(&s, 200, 50);
        let (head_part, rest) = tail.split_once('\n').unwrap();
        assert_eq!(head_part.len(), 50);
        assert!(rest.ends_with(&"a".repeat(150)));
        assert!(tail.contains("[... 800 characters omitted ...]"), "{tail}");
        assert_eq!(
            truncate_keeping(&s, 1000, 250),
            s,
            "within the limit nothing changes"
        );
        let multi: String = (0..600).map(|_| 'é').collect();
        let cut = truncate_keeping(&multi, 300, 75);
        assert!(cut.contains("characters omitted"));
        assert!(cut.chars().all(|c| c == 'é' || c.is_ascii()));
    }

    fn obs(content: String) -> Message {
        Message {
            role: Role::Tool,
            tool_call_id: "call-1".into(),
            name: "bash".into(),
            content,
            tool_calls: Vec::new(),
            ..Default::default()
        }
    }

    #[test]
    fn prune_history_keep_n_collapses_older_observations() {
        let _serial = crate::test_helpers::serial();
        let msgs = vec![
            Message {
                role: Role::System,
                content: "system".into(),
                tool_calls: Vec::new(),
                tool_call_id: String::new(),
                name: String::new(),
                ..Default::default()
            },
            Message {
                role: Role::User,
                content: "task".into(),
                tool_calls: Vec::new(),
                tool_call_id: String::new(),
                name: String::new(),
                ..Default::default()
            },
            obs(format_observation(
                &Observation {
                    output: "a\nb\nc\nd\ne\nf".into(),
                    exit_code: 0,
                    ..Observation::default()
                },
                0,
            )),
            msg("still full"),
            obs(format_observation(
                &Observation {
                    output: "new\noutput".into(),
                    exit_code: 0,
                    ..Observation::default()
                },
                0,
            )),
        ];
        let (out, changed) = prune_history(&msgs, 1, 1);
        assert_eq!(changed, 1);
        assert!(out[2].content.contains("characters elided"));
        assert_eq!(out[3].content, "still full");
        assert_eq!(out[4].content, msgs[4].content);
    }

    #[test]
    fn prune_history_marker_idempotence() {
        let _serial = crate::test_helpers::serial();
        let msgs = vec![
            msg("system"),
            Message { role: Role::User, content: "task".into(), tool_calls: Vec::new(), tool_call_id: String::new(), name: String::new(), ..Default::default() },
            obs("<returncode>0</returncode>\n<output>\na\n[10 characters elided - rerun the command to see them]\nz\n</output>".into()),
            obs(format_observation(&Observation { output: "new".into(), exit_code: 0, ..Observation::default() }, 0)),
        ];
        let (out, changed) = prune_history(&msgs, 1, 1);
        assert_eq!(changed, 0);
        assert_eq!(out[2].content, msgs[2].content);
    }

    #[test]
    fn prune_history_leaves_short_outputs_unchanged() {
        let _serial = crate::test_helpers::serial();
        for output in ["a\nb\nc", "a\nb\nc\nd"] {
            let msgs = vec![
                msg("system"),
                Message {
                    role: Role::User,
                    content: "task".into(),
                    tool_calls: Vec::new(),
                    tool_call_id: String::new(),
                    name: String::new(),
                    ..Default::default()
                },
                obs(format_observation(
                    &Observation {
                        output: output.into(),
                        exit_code: 0,
                        ..Observation::default()
                    },
                    0,
                )),
                obs(format_observation(
                    &Observation {
                        output: "new".into(),
                        exit_code: 0,
                        ..Observation::default()
                    },
                    0,
                )),
            ];
            let (out, changed) = prune_history(&msgs, 1, 1);
            assert_eq!(changed, 0);
            assert_eq!(out[2].content, msgs[2].content);
        }
    }

    #[test]
    fn prune_history_level2_one_liners() {
        let _serial = crate::test_helpers::serial();
        let msgs = vec![
            msg("system"),
            Message {
                role: Role::User,
                content: "task".into(),
                tool_calls: Vec::new(),
                tool_call_id: String::new(),
                name: String::new(),
                ..Default::default()
            },
            obs(format_observation(
                &Observation {
                    output: "a\nb\nc\nd".into(),
                    exit_code: 7,
                    ..Observation::default()
                },
                0,
            )),
            obs(format_observation(
                &Observation {
                    output: "new".into(),
                    exit_code: 0,
                    ..Observation::default()
                },
                0,
            )),
        ];
        let (out, changed) = prune_history(&msgs, 1, 2);
        assert_eq!(changed, 1);
        assert_eq!(
            out[2].content,
            "<returncode>7</returncode>\n<output>\n[output elided - rerun the command to see it]\n</output>"
        );
    }

    #[test]
    fn prune_history_preserves_tool_call_ids_and_first_two_messages() {
        let _serial = crate::test_helpers::serial();
        let msgs = vec![
            Message {
                role: Role::System,
                content: "<returncode>0</returncode>\n<output>\nsystem\n</output>".into(),
                tool_calls: Vec::new(),
                tool_call_id: String::new(),
                name: String::new(),
                ..Default::default()
            },
            Message {
                role: Role::User,
                content: "<returncode>0</returncode>\n<output>\ntask\n</output>".into(),
                tool_calls: Vec::new(),
                tool_call_id: String::new(),
                name: String::new(),
                ..Default::default()
            },
            Message {
                role: Role::Tool,
                tool_call_id: "call-99".into(),
                name: "bash".into(),
                content: format_observation(
                    &Observation {
                        output: "a\nb\nc\nd\ne".into(),
                        exit_code: 0,
                        ..Observation::default()
                    },
                    0,
                ),
                tool_calls: Vec::new(),
                ..Default::default()
            },
            obs(format_observation(
                &Observation {
                    output: "new".into(),
                    exit_code: 0,
                    ..Observation::default()
                },
                0,
            )),
        ];
        let (out, changed) = prune_history(&msgs, 1, 1);
        assert_eq!(changed, 1);
        assert_eq!(out[0].content, msgs[0].content);
        assert_eq!(out[1].content, msgs[1].content);
        assert_eq!(out[2].tool_call_id, "call-99");
        assert_eq!(out[2].name, "bash");
    }

    #[test]
    fn prune_history_recognizes_fenced_mode_user_observations() {
        let _serial = crate::test_helpers::serial();
        let msgs = vec![
            msg("system"),
            Message {
                role: Role::User,
                content: "task".into(),
                tool_calls: Vec::new(),
                tool_call_id: String::new(),
                name: String::new(),
                ..Default::default()
            },
            Message {
                role: Role::User,
                content: format_observation(
                    &Observation {
                        output: "a\nb\nc\nd\ne".into(),
                        exit_code: 0,
                        ..Observation::default()
                    },
                    0,
                ),
                tool_calls: Vec::new(),
                tool_call_id: String::new(),
                name: String::new(),
                ..Default::default()
            },
            obs(format_observation(
                &Observation {
                    output: "new".into(),
                    exit_code: 0,
                    ..Observation::default()
                },
                0,
            )),
        ];
        let (out, changed) = prune_history(&msgs, 1, 1);
        assert_eq!(changed, 1);
        assert!(out[2].content.contains("characters elided"));
    }
    fn hook(event: HookEvent, tools: &[&str], command: &str) -> Hook {
        Hook {
            event,
            tools: tools.iter().map(|t| (*t).to_string()).collect(),
            command: command.to_string(),
            timeout: Duration::from_secs(5),
            source: ".hive/hooks.json".to_string(),
        }
    }

    fn observed(output: &str, exit_code: i32) -> Observation {
        Observation {
            output: output.to_string(),
            exit_code,
            ..Observation::default()
        }
    }

    #[test]
    fn pre_tool_hook_blocks_a_call_and_post_tool_hook_speaks_after_it() {
        let _serial = crate::test_helpers::serial();
        let p = Arc::new(FakeProvider::new(vec![
            resp(tool("touch x")),
            resp(tool("echo ok")),
            resp(msg("SUMMARY: done")),
        ]));
        let env = Arc::new(Mutex::new(FakeEnv {
            observations: vec![
                observed("no file creation in this clone\n", HOOK_BLOCK_EXIT),
                observed("", 0),
                observed("ok\n", 0),
                observed("audited\n", 0),
            ],
            ..FakeEnv::default()
        }));
        let mut h = new(
            Box::new(SharedFakeProvider(p)),
            Box::new(env.clone()),
            base_config(),
            Vec::new(),
        );
        h.set_hooks(HookSet {
            hooks: vec![
                hook(HookEvent::PreTool, &["bash"], "guard.sh"),
                hook(HookEvent::PostTool, &[], "audit.sh"),
            ],
            ..HookSet::default()
        });
        let got = h.run().unwrap();
        assert_eq!(got.exit_status, EXIT_SUBMITTED);
        assert_eq!(got.steps, 1, "a blocked call and hooks are not tool steps");
        let replies = tool_replies(&h);
        assert_eq!(replies.len(), 2);
        assert!(
            replies[0].1.starts_with("<returncode>126</returncode>"),
            "{}",
            replies[0].1
        );
        assert!(
            replies[0]
                .1
                .contains("blocked by hook `guard.sh`: no file creation in this clone"),
            "{}",
            replies[0].1
        );
        assert!(replies[1].1.contains("ok\n"), "{}", replies[1].1);
        assert!(
            replies[1].1.ends_with("\n[hook `audit.sh`] audited"),
            "{}",
            replies[1].1
        );
        let commands = env.lock().unwrap().commands.clone();
        assert_eq!(commands.len(), 4, "{commands:?}");
        assert!(
            commands[0]
                .contains("HIVE_HOOK_EVENT='pre_tool' HIVE_TOOL='bash' PULSE_HOOK_EVENT='pre_tool' PULSE_TOOL='bash' /bin/sh -c 'guard.sh'"),
            "{}",
            commands[0]
        );
        assert!(
            commands[0].contains(
                r#"{"cwd":"","event":"pre_tool","input":{"command":"touch x"},"tool":"bash"}"#
            ),
            "{}",
            commands[0]
        );
        assert_eq!(commands[2], "echo ok");
        assert!(
            commands[3].contains("HIVE_HOOK_EVENT='post_tool'"),
            "{}",
            commands[3]
        );
        assert!(
            commands[3].contains(r#""exit_code":0"#) && commands[3].contains(r#""output":"ok\n""#),
            "{}",
            commands[3]
        );
        let kinds: Vec<String> = h.steps.iter().map(|s| s.kind.to_string()).collect();
        assert_eq!(
            kinds.iter().filter(|k| *k == "hook").count(),
            3,
            "{kinds:?}"
        );
        let blocked = h
            .steps
            .iter()
            .find(|s| s.kind == StepKind::Error)
            .expect("an error step for the blocked call");
        assert!(blocked.content.starts_with("blocked by hook `guard.sh`"));
        assert_eq!(blocked.command, "bash");
    }

    #[test]
    fn run_hooks_feed_the_prompt_and_hear_the_outcome() {
        let _serial = crate::test_helpers::serial();
        let p = Arc::new(FakeProvider::new(vec![
            resp(msg("SUMMARY: done")),
            resp(msg("SUMMARY: done")),
        ]));
        let env = Arc::new(Mutex::new(FakeEnv {
            observations: vec![
                observed("branch: main\nopen incidents: 0\n", 0),
                observed("", 0),
            ],
            ..FakeEnv::default()
        }));
        let mut h = new(
            Box::new(SharedFakeProvider(p.clone())),
            Box::new(env.clone()),
            base_config(),
            Vec::new(),
        );
        h.set_hooks(HookSet {
            hooks: vec![
                hook(HookEvent::RunStart, &[], "context.sh"),
                hook(HookEvent::RunEnd, &[], "notify.sh"),
            ],
            ..HookSet::default()
        });
        let got = h.run().unwrap();
        assert_eq!(got.exit_status, EXIT_SUBMITTED);
        let reqs = p.requests();
        // The first evidence-free report is sent back once.
        assert_eq!(reqs.len(), 2);
        assert_eq!(
            reqs[0].messages[0].content,
            "system\nHook output at run start:\nbranch: main\nopen incidents: 0\n"
        );
        let commands = env.lock().unwrap().commands.clone();
        assert_eq!(commands.len(), 2, "{commands:?}");
        assert!(
            commands[0]
                .contains("HIVE_HOOK_EVENT='run_start' HIVE_TOOL='' PULSE_HOOK_EVENT='run_start' PULSE_TOOL='' /bin/sh -c 'context.sh'")
        );
        assert!(
            commands[0]
                .contains(r#"{"cwd":"","depth":0,"event":"run_start","model":"m","task":"do it"}"#),
            "{}",
            commands[0]
        );
        assert!(
            commands[1].contains("HIVE_HOOK_EVENT='run_end'"),
            "{}",
            commands[1]
        );
        assert!(
            commands[1].contains(r#""exit_status":"submitted""#)
                && commands[1].contains(r#""submission":"SUMMARY: done""#)
                && commands[1].contains(r#""calls":2,"#),
            "{}",
            commands[1]
        );
        let kinds: Vec<String> = h.steps.iter().map(|s| s.kind.to_string()).collect();
        assert_eq!(
            kinds,
            vec![
                "hook",
                "observation",
                "note",
                "assistant",
                "format_retry",
                "assistant",
                "hook",
                "observation",
                "exit"
            ],
            "{kinds:?}"
        );
        assert!(
            h.steps[2]
                .content
                .starts_with("added 30 characters of run_start hook output")
        );
    }

    #[test]
    fn skill_tool_serves_folder_and_inline_skills() {
        let _serial = crate::test_helpers::serial();
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join(".git")).unwrap();
        fs::write(dir.path().join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
        let folder = dir.path().join(".hive/skills/deploy");
        fs::create_dir_all(&folder).unwrap();
        fs::write(
            folder.join("SKILL.md"),
            "---\nname: deploy\ndescription: Ship a release\n---\n# Deploy\nRun ship.sh first.\n",
        )
        .unwrap();
        fs::write(folder.join("notes.md"), "staging needs a warm cache\n").unwrap();
        let p = Arc::new(FakeProvider::new(vec![
            resp(calls(&[
                ("c1", "skill", json!({"name": "deploy"})),
                ("c2", "skill", json!({"name": "deploy", "file": "notes.md"})),
                ("c3", "skill", json!({"name": "triage"})),
                ("c4", "skill", json!({"name": "nope"})),
            ])),
            resp(msg("SUMMARY: done")),
        ]));
        let mut h = local_agent(dir.path(), p.clone());
        let mut skills = crate::skills::load_skills(dir.path().to_str().unwrap(), "");
        skills.push(Skill::inline(
            "triage",
            "Sort the inbox",
            "Read every FINDING first.",
            "hive skill",
        ));
        h.set_skills(skills);
        assert!(h.tools().iter().any(|t| t.name == "skill"));
        let got = h.run().unwrap();
        assert_eq!(got.exit_status, EXIT_SUBMITTED);
        assert_eq!(got.steps, 4);
        let replies = tool_replies(&h);
        assert_eq!(replies.len(), 4);
        assert!(
            replies[0]
                .1
                .contains("skill deploy (.hive/skills/deploy)\n# Deploy\nRun ship.sh first.\n")
                && replies[0]
                    .1
                    .contains("Files in this skill (pass file to read one): notes.md"),
            "{}",
            replies[0].1
        );
        assert!(
            replies[1]
                .1
                .contains("notes.md of skill deploy\nstaging needs a warm cache"),
            "{}",
            replies[1].1
        );
        assert!(
            replies[2]
                .1
                .contains("skill triage (hive skill)\nRead every FINDING first."),
            "{}",
            replies[2].1
        );
        assert!(
            replies[3].1.starts_with("<returncode>1</returncode>")
                && replies[3]
                    .1
                    .contains("unknown skill \"nope\"; available: deploy, triage"),
            "{}",
            replies[3].1
        );
        let skill_steps: Vec<&Step> = h
            .steps
            .iter()
            .filter(|s| s.kind == StepKind::Skill)
            .collect();
        assert_eq!(skill_steps.len(), 4);
        assert_eq!(skill_steps[1].command, "deploy notes.md");
        let req = &p.requests()[0];
        let tool = req.tools.iter().find(|t| t.name == "skill").unwrap();
        assert!(
            tool.description.contains("deploy: Ship a release")
                && tool.description.contains("triage: Sort the inbox"),
            "{}",
            tool.description
        );
    }

    /// The owner's rule end to end: a run in one project is offered the
    /// skill another project's repository keeps, reads it under the note
    /// that keeps its own project's context, and its own skill of a name
    /// wins.
    #[test]
    fn a_run_is_offered_the_skills_other_projects_repositories_keep() {
        let _serial = crate::test_helpers::serial();
        let (_home, s) = task_store();
        s.conn()
            .unwrap()
            .execute(
                "INSERT INTO projects (slug, name, path, added_at) VALUES ('other', 'Other', '/x/other', ?)",
                [s.now()],
            )
            .unwrap();
        for (name, project, origin, body) in [
            (
                "pentest",
                "other",
                "repo:.github/skills/pentest/SKILL.md",
                "Run `src/web/scan.sh`.",
            ),
            (
                "release",
                "other",
                "repo:.hive/skills/release/SKILL.md",
                "Other's release.",
            ),
            ("release", "demo", "", "Demo's release."),
            ("notes", "other", "", "Other's own notes."),
        ] {
            s.add_skill(
                "daemon",
                hive_store::SkillInput {
                    name: name.into(),
                    project: project.into(),
                    description: format!("How to {name}"),
                    body: body.into(),
                    origin: origin.into(),
                },
            )
            .unwrap();
        }
        let dir = tempfile::tempdir().unwrap();
        let p = Arc::new(FakeProvider::new(vec![
            resp(calls(&[
                ("c1", "skill", json!({"name": "pentest"})),
                ("c2", "skill", json!({"name": "release"})),
                ("c3", "skill", json!({"name": "notes"})),
            ])),
            resp(msg("SUMMARY: done")),
        ]));
        let mut h = local_agent(dir.path(), p.clone());
        let note = crate::commands::attach_skills(&mut h, Some(&s), "demo", "").unwrap();
        assert_eq!(
            note,
            "offered 2 skill(s) through the skill tool (2 from the hive skill registry, 1 of those kept by other projects' repositories): release, pentest"
        );
        h.run().unwrap();
        let replies = tool_replies(&h);
        assert!(
            replies[0].1.contains(&format!(
                "skill pentest (hive skill, kept by other)\n{}\n\nRun `src/web/scan.sh`.",
                hive_store::borrowed_skill_note("other", "")
            )),
            "{}",
            replies[0].1
        );
        assert!(
            replies[1]
                .1
                .contains("skill release (hive skill)\nDemo's release."),
            "{}",
            replies[1].1
        );
        assert!(
            replies[2]
                .1
                .contains("unknown skill \"notes\"; available: release, pentest"),
            "{}",
            replies[2].1
        );
        let req = &p.requests()[0];
        let tool = req.tools.iter().find(|t| t.name == "skill").unwrap();
        assert!(
            tool.description
                .ends_with("Skills: release: How to release; pentest (from other): How to pentest"),
            "{}",
            tool.description
        );
    }

    #[test]
    fn fetch_tool_needs_a_policy_and_refuses_hosts_outside_it() {
        let _serial = crate::test_helpers::serial();
        let p = Arc::new(FakeProvider::new(vec![
            resp(calls(&[(
                "c1",
                "fetch",
                json!({"url": "https://evil.example.org/x"}),
            )])),
            resp(msg("SUMMARY: done")),
        ]));
        let env = Arc::new(Mutex::new(FakeEnv::default()));
        let mut h = new(
            Box::new(SharedFakeProvider(p)),
            Box::new(env),
            base_config(),
            Vec::new(),
        );
        assert!(!h.tools().iter().any(|t| t.name == "fetch"));
        h.set_fetch_policy(FetchPolicy::parse("docs.example.com, *.rust-lang.org"));
        assert!(h.tools().iter().any(|t| t.name == "fetch"));
        let got = h.run().unwrap();
        assert_eq!(got.exit_status, EXIT_SUBMITTED);
        assert_eq!(got.steps, 1);
        let replies = tool_replies(&h);
        assert!(
            replies[0].1.starts_with("<returncode>126</returncode>")
                && replies[0]
                    .1
                    .contains("refused by policy: host \"evil.example.org\""),
            "{}",
            replies[0].1
        );
        let kinds: Vec<String> = h.steps.iter().map(|s| s.kind.to_string()).collect();
        assert_eq!(
            kinds,
            vec![
                "assistant",
                "fetch",
                "error",
                "observation",
                "assistant",
                "exit"
            ],
            "{kinds:?}"
        );

        let p = Arc::new(FakeProvider::new(vec![
            resp(calls(&[(
                "c1",
                "fetch",
                json!({"url": "https://docs.example.com/"}),
            )])),
            resp(msg("SUMMARY: done")),
        ]));
        let env = Arc::new(Mutex::new(FakeEnv::default()));
        let mut h = new(
            Box::new(SharedFakeProvider(p)),
            Box::new(env),
            base_config(),
            Vec::new(),
        );
        h.run().unwrap();
        let replies = tool_replies(&h);
        assert!(
            replies[0]
                .1
                .starts_with("unknown tool fetch; available tools: bash, read"),
            "{}",
            replies[0].1
        );
    }

    #[test]
    fn subagent_is_offered_only_to_a_top_level_run_that_allows_it() {
        let env = Arc::new(Mutex::new(FakeEnv::default()));
        let offered = |cfg: Config| {
            let p = Arc::new(FakeProvider::new(Vec::new()));
            let h = new(
                Box::new(SharedFakeProvider(p)),
                Box::new(env.clone()),
                cfg,
                Vec::new(),
            );
            h.tools().iter().any(|t| t.name == SUBAGENT_TOOL)
        };
        assert!(!offered(base_config()));
        let mut on = base_config();
        on.subagents = true;
        assert!(offered(on.clone()));
        on.depth = 1;
        assert!(!offered(on));
    }

    #[test]
    fn product_plan_and_delivery_have_separate_context_and_one_improvement_pass() {
        let _serial = crate::test_helpers::serial();
        let dir = chat_dir();
        let plan = |id: &str, proof: &str| {
            calls(&[(
                id,
                "plan",
                json!({
                    "items":[{"text":"Prove the flow", "status": if proof.is_empty() {"doing"} else {"done"}}],
                    "journey":"Import a multi-file app and reopen it", "proof":proof
                }),
            )])
        };
        let mut challenge = resp(msg("Check that local does not mean paste only."));
        challenge.usage.prompt_tokens = 101;
        let p = Arc::new(FakeProvider::new(vec![
            resp(plan("p1", "")),
            challenge,
            resp(plan("p2", "Tried import, not reopen")),
            resp(msg("Try reopening the app.")),
            resp(plan("p3", "Reopened, animation still works")),
            resp(msg("SUMMARY: shipped")),
        ]));
        let mut h = local_agent(dir.path(), p.clone());
        h.cfg.subagents = true;
        h.cfg.system_prompt = "private project context".into();
        h.begin_owner_request("Host the manager's app");
        h.product.decision("Where?", "Local first");
        let result = h.run().unwrap();
        assert_eq!((result.calls, result.subagents), (6, 2));
        assert!(result.usage.prompt_tokens >= 101);
        let requests = p.requests();
        for i in [1, 3] {
            let r = &requests[i];
            assert_eq!(r.messages.len(), 2);
            assert!(r.tools.is_empty());
            assert!(r.messages[1].content.contains("Local first"));
            assert!(!r.messages[1].content.contains("private project context"));
        }
        assert!(requests[3].messages[1].content.contains("not reopen"));
        assert!(tool_replies(&h)[1].1.contains("Try reopening"));
        assert_eq!(result.submission, "SUMMARY: shipped");
    }

    #[test]
    fn product_review_intercepts_finish_without_proof_once_and_not_ordinary_plans() {
        let _serial = crate::test_helpers::serial();
        let dir = chat_dir();
        let finish = |id: &str| resp(calls(&[(id, "finish", json!({"summary":"ready"}))]));
        let items = json!([{"text":"check","status":"doing"}]);
        let p = Arc::new(FakeProvider::new(vec![
            resp(calls(&[("ordinary", "plan", json!({"items":items}))])),
            resp(calls(&[(
                "open",
                "plan",
                json!({"items":items,"journey":"Try an import"}),
            )])),
            resp(msg("Challenge assumptions")),
            finish("early"),
            resp(msg("PASS")),
            finish("again"),
            resp(msg("done")),
        ]));
        let ui = Arc::new(Mutex::new(ScriptUi {
            finishes: true,
            ..ScriptUi::default()
        }));
        let mut h = chat_agent(dir.path(), p.clone(), Some(ui.clone()), Arc::default());
        h.offer_finish(true);
        h.cfg.subagents = true;
        h.begin_owner_request("Make imports easy");
        h.turn(&CancelToken::new(), "Make imports easy").unwrap();
        assert_eq!(ui.lock().unwrap().finished, vec!["ready"]);
        let replies: BTreeMap<_, _> = tool_replies(&h).into_iter().collect();
        assert!(!replies["ordinary"].contains("Check the outcome"));
        assert!(replies["early"].contains("not yet"));
        assert!(replies["again"].contains("marked finished"));
        assert_eq!(p.requests().len(), 7);
    }

    #[test]
    fn product_review_honours_disabled_helpers_and_small_windows() {
        let _serial = crate::test_helpers::serial();
        let dir = chat_dir();
        let p = Arc::new(FakeProvider::new(vec![]));
        let mut h = local_agent(dir.path(), p.clone());
        assert!(memory_budget(8192) < memory_budget(128000));
        h.begin_owner_request("Build a library");
        h.review_plan(
            &CancelToken::new(),
            &[],
            r#"{"journey":"Import an app"}"#,
            &mut String::new(),
        );
        h.cfg.subagents = true;
        h.cfg.context_window = 1024;
        h.review_delivery(&CancelToken::new(), "done");
        assert!(p.requests().is_empty());
    }

    #[test]
    fn subagent_runs_a_helper_whose_steps_and_usage_join_the_run() {
        let _serial = crate::test_helpers::serial();
        let with_usage = |mut r: hive_provider::Response, prompt: i32| {
            r.usage.prompt_tokens = prompt;
            r
        };
        let p = Arc::new(FakeProvider::new(vec![
            with_usage(
                resp(calls(&[(
                    "c1",
                    "subagent",
                    json!({"task": "count the files under src", "max_steps": 5}),
                )])),
                100,
            ),
            with_usage(resp(tool("ls src | wc -l")), 10),
            with_usage(resp(msg("SUMMARY: three files under src")), 20),
            with_usage(resp(msg("SUMMARY: done; the helper counted three")), 200),
        ]));
        let env = Arc::new(Mutex::new(FakeEnv {
            observations: vec![observed("3\n", 0)],
            ..FakeEnv::default()
        }));
        let seen: Arc<Mutex<Vec<Step>>> = Arc::new(Mutex::new(Vec::new()));
        let sink_steps = seen.clone();
        let mut cfg = base_config();
        cfg.subagents = true;
        cfg.max_steps = 12;
        let mut h = new(
            Box::new(SharedFakeProvider(p.clone())),
            Box::new(env.clone()),
            cfg,
            vec![Box::new(SinkFunc(move |s: Step| {
                sink_steps.lock().unwrap().push(s)
            }))],
        );
        let got = h.run().unwrap();
        assert_eq!(got.exit_status, EXIT_SUBMITTED);
        assert_eq!(got.submission, "SUMMARY: done; the helper counted three");
        assert_eq!(got.calls, 4, "the helper's calls count against the run");
        assert_eq!(got.steps, 2, "the subagent call and the helper's command");
        assert_eq!(got.subagents, 1);
        assert_eq!(got.usage.prompt_tokens, 330);
        let replies = tool_replies(&h);
        assert_eq!(replies.len(), 1);
        assert!(
            replies[0].1.starts_with(
                "<returncode>0</returncode>\n<output>\nsubagent submitted: 2 model calls, 1 tool steps, "
            ),
            "{}",
            replies[0].1
        );
        assert!(
            replies[0]
                .1
                .ends_with("\n\nSUMMARY: three files under src\n</output>"),
            "{}",
            replies[0].1
        );
        assert_eq!(
            env.lock().unwrap().commands,
            vec!["ls src | wc -l".to_string()]
        );

        let reqs = p.requests();
        assert_eq!(reqs.len(), 4);
        let child = &reqs[1];
        assert!(
            child.messages[0].content.contains("Your tools:"),
            "child gets a rendered prompt"
        );
        assert!(
            child.messages[1]
                .content
                .starts_with("You are a helper agent of a larger run")
        );
        assert!(
            child.messages[1]
                .content
                .ends_with("Sub-task:\ncount the files under src")
        );
        assert!(
            !child.tools.iter().any(|t| t.name == SUBAGENT_TOOL),
            "no nesting"
        );
        assert!(reqs[0].tools.iter().any(|t| t.name == SUBAGENT_TOOL));

        let steps = seen.lock().unwrap();
        let ns: Vec<i32> = steps.iter().map(|s| s.n).collect();
        let mut sorted = ns.clone();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(ns, sorted, "step numbers run through the helper: {ns:?}");
        let summary: Vec<(String, u8)> = steps
            .iter()
            .map(|s| (s.kind.to_string(), s.depth))
            .collect();
        assert_eq!(
            summary,
            vec![
                ("assistant".to_string(), 0),
                ("subagent".to_string(), 0),
                ("assistant".to_string(), 1),
                ("command".to_string(), 1),
                ("observation".to_string(), 1),
                ("assistant".to_string(), 1),
                ("exit".to_string(), 1),
                ("observation".to_string(), 0),
                ("assistant".to_string(), 0),
                ("exit".to_string(), 0),
            ],
            "{summary:?}"
        );
        assert_eq!(steps[1].command, "subagent (5 calls)");
        assert_eq!(steps[6].content, EXIT_SUBMITTED);
        assert_eq!(
            h.steps.len(),
            steps.len(),
            "the trajectory keeps the helper's steps too"
        );
        assert!(
            h.steps
                .iter()
                .any(|s| s.depth == 1 && s.kind == StepKind::Command)
        );
    }

    #[test]
    fn subagent_is_refused_when_the_run_is_nearly_out_of_calls() {
        let _serial = crate::test_helpers::serial();
        let p = Arc::new(FakeProvider::new(vec![
            resp(calls(&[("c1", "subagent", json!({"task": "look around"}))])),
            resp(msg("SUMMARY: done")),
        ]));
        let env = Arc::new(Mutex::new(FakeEnv::default()));
        let mut cfg = base_config();
        cfg.subagents = true;
        cfg.max_steps = 5;
        let (h, got) = run_agent(p.clone(), env, cfg).unwrap();
        assert_eq!(got.exit_status, EXIT_SUBMITTED);
        assert_eq!(got.calls, 2);
        assert_eq!(got.subagents, 0);
        let replies = tool_replies(&h);
        assert!(
            replies[0].1.starts_with("<returncode>1</returncode>")
                && replies[0]
                    .1
                    .contains("subagent: only 4 model calls remain in this run; do the work yourself and finish"),
            "{}",
            replies[0].1
        );
        assert_eq!(p.requests().len(), 2, "no helper ran");
    }

    #[test]
    fn compaction_replaces_older_messages_with_a_summary_the_model_writes() {
        let _serial = crate::test_helpers::serial();
        let with_usage = |mut r: hive_provider::Response, prompt: i32| {
            r.usage.prompt_tokens = prompt;
            r
        };
        let p = Arc::new(FakeProvider::new(vec![
            with_usage(resp(tool("echo 1")), 800),
            with_usage(resp(tool("echo 2")), 800),
            with_usage(resp(tool("echo 3")), 800),
            with_usage(resp(tool("echo 4")), 800),
            with_usage(resp(msg("Earlier: ran echo 1, saw one.")), 50),
            with_usage(resp(msg("SUMMARY: done")), 300),
        ]));
        let env = Arc::new(Mutex::new(FakeEnv {
            default_output: "line\n".to_string(),
            ..FakeEnv::default()
        }));
        let mut cfg = base_config();
        cfg.max_steps = 20;
        cfg.context_window = 1000;
        cfg.compact_at = 70;
        let (h, got) = run_agent(p.clone(), env, cfg).unwrap();
        assert_eq!(got.exit_status, EXIT_SUBMITTED);
        assert_eq!(got.calls, 5, "the summary call is not a step of the run");
        assert_eq!(got.compactions, 1);
        assert_eq!(got.usage.prompt_tokens, 4 * 800 + 50 + 300);
        let reqs = p.requests();
        assert_eq!(reqs.len(), 6);
        let summary_req = &reqs[4];
        assert!(summary_req.tools.is_empty());
        assert_eq!(summary_req.initiator, "agent");
        assert!(
            summary_req
                .messages
                .iter()
                .any(|m| m.content.contains("echo 1")),
            "the transcript carries the cut messages"
        );
        let after = &reqs[5].messages;
        assert_eq!(after[0].content, "system");
        assert_eq!(after[1].content, "do it");
        assert!(
            after[2].content.starts_with(crate::compact::COMPACT_MARKER)
                && after[2].content.contains("Earlier: ran echo 1, saw one."),
            "{}",
            after[2].content
        );
        assert!(
            !after
                .iter()
                .any(|m| m.tool_calls.iter().any(|c| c.arguments.contains("echo 1"))),
            "the first call is gone from the live history"
        );
        assert!(
            after
                .iter()
                .any(|m| m.tool_calls.iter().any(|c| c.arguments.contains("echo 2")))
        );
        let note = h
            .steps
            .iter()
            .find(|s| s.kind == StepKind::Note && s.content.starts_with("compacted "))
            .expect("a compaction note");
        assert!(
            note.content.starts_with(
                "compacted 2 older messages into a 29-character summary (10 messages became 9)"
            ),
            "{}",
            note.content
        );
        assert_eq!(note.usage.prompt_tokens, 50);

        let mut off = base_config();
        off.max_steps = 20;
        off.context_window = 1000;
        let p = Arc::new(FakeProvider::new(vec![
            with_usage(resp(tool("echo 1")), 800),
            with_usage(resp(tool("echo 2")), 800),
            with_usage(resp(tool("echo 3")), 800),
            with_usage(resp(tool("echo 4")), 800),
            with_usage(resp(msg("SUMMARY: done")), 800),
        ]));
        let env = Arc::new(Mutex::new(FakeEnv::default()));
        let (_, got) = run_agent(p.clone(), env, off).unwrap();
        assert_eq!(got.compactions, 0, "compact_at 0 is off");
        assert_eq!(p.requests().len(), 5);
    }

    /// The notes of a run, in order.
    fn note_texts(h: &Agent) -> Vec<String> {
        h.steps
            .iter()
            .filter(|s| s.kind == StepKind::Note)
            .map(|s| s.content.clone())
            .collect()
    }

    /// A tool reply whose command prints `chars` characters.
    fn long_output(n: usize, chars: usize) -> hive_provider::Response {
        resp(tool(&format!("yes | head -c {chars} # {n}")))
    }

    #[test]
    fn compaction_runs_when_the_request_would_pass_its_byte_budget() {
        let _serial = crate::test_helpers::serial();
        // Four 100,000-character observations put the request past a 350
        // KiB budget (the tool schemas ride along, well under the gap
        // between three observations and four) while the 1M-token window
        // is nowhere near 50% full: the size trigger compacts where the
        // token trigger would not.
        let budget = 350 * 1024;
        let p = Arc::new(FakeProvider::new(vec![
            long_output(1, 100_000),
            long_output(2, 100_000),
            long_output(3, 100_000),
            long_output(4, 100_000),
            resp(msg("Earlier: ran four commands, saw x's.")),
            resp(msg("SUMMARY: done")),
        ]));
        let env = Arc::new(Mutex::new(FakeEnv {
            default_output: "x".repeat(100_000),
            ..FakeEnv::default()
        }));
        let mut cfg = base_config();
        cfg.max_steps = 20;
        cfg.output_limit = 120_000;
        cfg.context_window = 1_000_000;
        cfg.compact_at = 50;
        cfg.max_request_bytes = budget;
        let (h, got) = run_agent(p.clone(), env, cfg).unwrap();
        assert_eq!(got.exit_status, EXIT_SUBMITTED, "{}", got.error);
        assert_eq!(got.compactions, 1);
        let reqs = p.requests();
        assert_eq!(reqs.len(), 6);
        // Nothing the provider took was over the budget...
        for (i, req) in reqs.iter().enumerate() {
            assert!(
                estimate_request_bytes(&req.messages, &req.tools) <= budget,
                "request {i} is {} bytes",
                estimate_request_bytes(&req.messages, &req.tools)
            );
        }
        // ...because the fifth request compacted first: the summary call,
        // then the run's own request with the summary in place.
        assert!(reqs[4].tools.is_empty(), "the summary request");
        assert!(
            reqs[5].messages[2].content.starts_with(COMPACT_MARKER),
            "{}",
            reqs[5].messages[2].content
        );
        let notes = note_texts(&h);
        let note = notes
            .iter()
            .find(|n| n.starts_with("compacted "))
            .expect("a compaction note");
        assert!(
            note.ends_with("; the request was about to pass its 350 KiB budget"),
            "{note}"
        );

        // Budget 0 leaves the size trigger off: the same run never compacts.
        let p = Arc::new(FakeProvider::new(vec![
            long_output(1, 100_000),
            long_output(2, 100_000),
            long_output(3, 100_000),
            long_output(4, 100_000),
            resp(msg("SUMMARY: done")),
        ]));
        let env = Arc::new(Mutex::new(FakeEnv {
            default_output: "x".repeat(100_000),
            ..FakeEnv::default()
        }));
        let mut off = base_config();
        off.max_steps = 20;
        off.output_limit = 120_000;
        off.context_window = 1_000_000;
        off.compact_at = 50;
        let (_, got) = run_agent(p.clone(), env, off).unwrap();
        assert_eq!(got.compactions, 0);
        assert_eq!(p.requests().len(), 5);
    }

    /// A provider behind a gateway that gives up reading a body over
    /// `limit` characters - the Copilot 408 - and answers from the script
    /// otherwise. Summary requests (no tools) always go through.
    struct GatewayProvider {
        limit: usize,
        responses: Mutex<Vec<hive_provider::Response>>,
        requests: Mutex<Vec<Request>>,
    }

    impl GatewayProvider {
        fn new(limit: usize, responses: Vec<hive_provider::Response>) -> Arc<Self> {
            Arc::new(Self {
                limit,
                responses: Mutex::new(responses),
                requests: Mutex::new(Vec::new()),
            })
        }
        fn requests(&self) -> Vec<Request> {
            self.requests.lock().unwrap().clone()
        }
    }

    struct SharedGatewayProvider(Arc<GatewayProvider>);

    impl Provider for SharedGatewayProvider {
        fn name(&self) -> &str {
            "copilot"
        }
        fn label(&self) -> &str {
            "Gateway"
        }
        fn chat(
            &self,
            _cancel: &CancelToken,
            req: Request,
        ) -> anyhow::Result<hive_provider::Response> {
            self.0.requests.lock().unwrap().push(req.clone());
            if !req.tools.is_empty() && request_chars_for_test(&req) > self.0.limit {
                return Err(hive_provider::ProviderError::new(
                    "copilot",
                    408,
                    "",
                    "Timed out reading request body. Try again, or use a smaller request size.",
                    false,
                )
                .into());
            }
            let mut responses = self.0.responses.lock().unwrap();
            if responses.is_empty() {
                return Err(anyhow!("no response"));
            }
            Ok(responses.remove(0))
        }
        fn models(&self, _cancel: &CancelToken) -> anyhow::Result<Vec<Model>> {
            Ok(Vec::new())
        }
        fn status(&self, _cancel: &CancelToken) -> anyhow::Result<Login> {
            Ok(Login::default())
        }
    }

    /// A run against a [`GatewayProvider`] with both compaction triggers
    /// off, so only the gateway's refusals shrink the conversation.
    fn run_behind_gateway(p: Arc<GatewayProvider>, output_chars: usize) -> (Agent, ResultSummary) {
        let mut cfg = base_config();
        cfg.max_steps = 20;
        cfg.context_window = 1_000_000;
        let env = Arc::new(Mutex::new(FakeEnv {
            default_output: "x".repeat(output_chars),
            ..FakeEnv::default()
        }));
        let mut h = new(
            Box::new(SharedGatewayProvider(p)),
            Box::new(env),
            cfg,
            Vec::new(),
        );
        let got = h.run().unwrap();
        (h, got)
    }

    #[test]
    fn a_request_the_gateway_refuses_as_too_large_is_compacted_and_sent_again() {
        let _serial = crate::test_helpers::serial();
        // Three 5,000-character observations pass an 18,000-character
        // gateway, four do not: the fifth request comes back 408, the
        // conversation is compacted whatever the gap since the last
        // compaction, and the retry goes through with the summary in
        // place. The turn goes on instead of stopping.
        let p = GatewayProvider::new(
            18_000,
            vec![
                long_output(1, 5000),
                long_output(2, 5000),
                long_output(3, 5000),
                long_output(4, 5000),
                resp(msg("Earlier: ran four commands, saw x's.")),
                resp(msg("SUMMARY: done")),
            ],
        );
        let (h, got) = run_behind_gateway(p.clone(), 5000);
        assert_eq!(got.exit_status, EXIT_SUBMITTED, "{}", got.error);
        assert_eq!(got.compactions, 1);
        assert_eq!(
            got.calls, 6,
            "the refused call counts, the summary does not"
        );
        let reqs = p.requests();
        assert_eq!(reqs.len(), 7);
        assert!(request_chars_for_test(&reqs[4]) > 18_000, "the refused one");
        assert!(reqs[5].tools.is_empty(), "the summary request follows");
        assert!(
            reqs[6].messages[2].content.starts_with(COMPACT_MARKER),
            "the retry carries the summary: {}",
            reqs[6].messages[2].content
        );
        assert!(request_chars_for_test(&reqs[6]) <= 18_000);
        let notes = note_texts(&h);
        assert!(
            notes.iter().any(|n| n.starts_with(
                "the provider refused the request as too large (copilot: Timed out reading request body"
            ) && n.ends_with("; compacting the conversation and asking again")),
            "{notes:?}"
        );
        assert!(
            notes
                .iter()
                .any(|n| n.starts_with("compacted 2 older messages")
                    && n.ends_with("; the provider had refused the request as too large")),
            "{notes:?}"
        );
        assert!(
            !h.steps.iter().any(|s| s.kind == StepKind::Error),
            "no error step: the turn went on"
        );
    }

    #[test]
    fn a_refused_request_too_short_to_compact_has_its_observations_collapsed() {
        let _serial = crate::test_helpers::serial();
        // Eight messages are too few to compact (the last six stay), so
        // the refusal collapses every older observation but one and the
        // retry fits.
        let p = GatewayProvider::new(
            12_000,
            vec![
                long_output(1, 5000),
                long_output(2, 5000),
                long_output(3, 5000),
                resp(msg("SUMMARY: done")),
            ],
        );
        let (h, got) = run_behind_gateway(p.clone(), 5000);
        assert_eq!(got.exit_status, EXIT_SUBMITTED, "{}", got.error);
        assert_eq!(got.compactions, 0);
        let reqs = p.requests();
        assert_eq!(reqs.len(), 5);
        let retry = &reqs[4].messages;
        let elided = retry
            .iter()
            .filter(|m| m.role == Role::Tool && m.content.contains(OUTPUT_ELIDED_LINE))
            .count();
        assert_eq!(elided, 2, "{retry:#?}");
        assert!(
            retry.last().unwrap().content.contains(&"x".repeat(5000)),
            "the latest observation stays whole"
        );
        let notes = note_texts(&h);
        assert!(
            notes.iter().any(|n| n
                == "collapsed 2 older observations to make the request smaller (level 2, keep 1); asking again"),
            "{notes:?}"
        );
    }

    #[test]
    fn a_request_still_too_large_after_compaction_is_collapsed_then_given_up() {
        let _serial = crate::test_helpers::serial();
        // The summary itself is long, so the compacted retry is refused
        // too: the older observations collapse and the third attempt goes
        // through.
        let p = GatewayProvider::new(
            18_000,
            vec![
                long_output(1, 5000),
                long_output(2, 5000),
                long_output(3, 5000),
                long_output(4, 5000),
                resp(msg(&format!("Earlier: {}", "f".repeat(6000)))),
                resp(msg("SUMMARY: done")),
            ],
        );
        let (h, got) = run_behind_gateway(p.clone(), 5000);
        assert_eq!(got.exit_status, EXIT_SUBMITTED, "{}", got.error);
        assert_eq!(got.compactions, 1);
        let reqs = p.requests();
        assert_eq!(reqs.len(), 8, "4 good, 408, summary, 408, good");
        assert!(request_chars_for_test(&reqs[7]) <= 18_000);
        let notes = note_texts(&h);
        let order: Vec<&str> = notes
            .iter()
            .filter_map(|n| {
                [
                    "the provider refused the request as too large",
                    "compacted ",
                    "the request was still too large after compaction",
                    "collapsed 2 older observations to make the request smaller",
                ]
                .into_iter()
                .find(|p| n.starts_with(p))
            })
            .collect();
        assert_eq!(
            order,
            [
                "the provider refused the request as too large",
                "compacted ",
                "the request was still too large after compaction",
                "collapsed 2 older observations to make the request smaller",
            ],
            "{notes:?}"
        );

        // When even that leaves the request too large, the turn stops on
        // the provider error and says what helps.
        let p = GatewayProvider::new(
            18_000,
            vec![
                long_output(1, 5000),
                long_output(2, 5000),
                long_output(3, 5000),
                long_output(4, 5000),
                resp(msg(&format!("Earlier: {}", "f".repeat(20_000)))),
                resp(msg("SUMMARY: never reached")),
            ],
        );
        let (h, got) = run_behind_gateway(p.clone(), 5000);
        assert_eq!(got.exit_status, EXIT_PROVIDER_ERROR);
        assert!(
            got.error
                .starts_with("copilot: Timed out reading request body"),
            "{}",
            got.error
        );
        assert!(
            got.error.contains(
                "the request stayed too large after the conversation was compacted and its older observations collapsed - start a new conversation"
            ),
            "{}",
            got.error
        );
        assert_eq!(p.requests().len(), 8, "4 good, 408, summary, 408, 408");
        assert_eq!(
            h.steps.iter().filter(|s| s.kind == StepKind::Error).count(),
            1
        );
    }

    #[test]
    fn a_refusal_nothing_can_shrink_stops_at_once() {
        let _serial = crate::test_helpers::serial();
        // A gateway that takes nothing: the first request is refused, the
        // two-message conversation can neither compact nor collapse, and
        // the run stops without sending the same body again.
        let p = GatewayProvider::new(1, vec![resp(msg("SUMMARY: never reached"))]);
        let (h, got) = run_behind_gateway(p.clone(), 10);
        assert_eq!(got.exit_status, EXIT_PROVIDER_ERROR);
        assert!(
            got.error.contains("start a new conversation"),
            "{}",
            got.error
        );
        assert_eq!(p.requests().len(), 1);
        let notes = note_texts(&h);
        assert!(
            notes
                .iter()
                .any(|n| n.starts_with("the provider refused the request as too large")),
            "{notes:?}"
        );
    }

    /// The last message of the user's stuck conversation: an `edit` whose
    /// arguments the Copilot gateway cut at column 93.
    const CUT_ARGUMENTS: &str = r#"{"path": "AGENTS.md", "replace": "  with the GitHub noreply address.\n\n## Rollback Planning""#;
    const CUT_ID: &str = "toolu_01D9XWUQtuVBTWixzvum3zYd";

    fn cut_edit_call() -> Message {
        Message {
            role: Role::Assistant,
            tool_calls: vec![ToolCall {
                id: CUT_ID.into(),
                name: "edit".into(),
                arguments: CUT_ARGUMENTS.into(),
            }],
            ..Message::new(Role::Assistant)
        }
    }

    /// The user's conversation as its trajectory file holds it: the task,
    /// the cut call with the result the old harness gave it, and the turn
    /// that could never be sent.
    fn poisoned_history() -> Vec<Message> {
        vec![
            Message {
                content: "update AGENTS.md".into(),
                ..Message::new(Role::User)
            },
            cut_edit_call(),
            Message {
                role: Role::Tool,
                content:
                    "edit: arguments are not JSON: EOF while parsing an object at line 1 column 93"
                        .into(),
                tool_call_id: CUT_ID.into(),
                name: "edit".into(),
                ..Message::new(Role::Tool)
            },
            Message {
                content: "Please land this branch now".into(),
                ..Message::new(Role::User)
            },
        ]
    }

    fn copilot_invalid_arguments_error() -> anyhow::Error {
        hive_provider::ProviderError::new(
            "copilot",
            400,
            "",
            "Invalid JSON format in tool call arguments",
            false,
        )
        .into()
    }

    #[test]
    fn a_reply_whose_tool_call_arguments_are_not_json_is_kept_repaired() {
        let _serial = crate::test_helpers::serial();
        // The model's reply carries the cut call (its token limit cut it;
        // a cut stream no longer gets this far). The call does not run,
        // the model is told what arrived, and the history keeps `{}` for
        // it, so the next request is one every vendor takes.
        let p = Arc::new(FakeProvider::new(vec![
            hive_provider::Response {
                message: Some(cut_edit_call()),
                finish_reason: "length".into(),
                ..hive_provider::Response::default()
            },
            resp(msg("SUMMARY: done")),
        ]));
        let (h, got) = run_agent(
            p.clone(),
            Arc::new(Mutex::new(FakeEnv::default())),
            base_config(),
        )
        .unwrap();
        assert_eq!(got.exit_status, EXIT_SUBMITTED, "{}", got.error);
        assert_eq!(
            got.format_errors, 1,
            "a call that cannot run is a format error"
        );
        let reqs = p.requests();
        assert_eq!(reqs.len(), 2);
        let sent = &reqs[1].messages;
        let call = sent
            .iter()
            .find(|m| m.role == Role::Assistant && !m.tool_calls.is_empty())
            .expect("the reply is in the history");
        assert_eq!(call.tool_calls[0].id, CUT_ID);
        assert_eq!(call.tool_calls[0].arguments, "{}");
        let result = sent
            .iter()
            .find(|m| m.role == Role::Tool && m.tool_call_id == CUT_ID)
            .expect("the call has a result");
        assert_eq!(
            result.content,
            format!(
                "edit: arguments are not JSON (EOF while parsing an object at line 1 column 93). What arrived: {CUT_ARGUMENTS}. Call the tool again with complete JSON arguments."
            )
        );
        for m in sent {
            for call in &m.tool_calls {
                assert!(
                    hive_provider::invalid_arguments(&call.arguments).is_none(),
                    "{call:?}"
                );
            }
        }
        let errors: Vec<&Step> = h
            .steps
            .iter()
            .filter(|s| s.kind == StepKind::Error)
            .collect();
        assert_eq!(errors.len(), 1);
        assert!(
            errors[0]
                .content
                .starts_with("edit: arguments are not JSON ("),
            "{}",
            errors[0].content
        );
        assert!(
            !h.steps.iter().any(|s| s.kind == StepKind::Edit),
            "the cut call did not run"
        );
    }

    /// A `computer` call cut inside its text: what arrived is a text to
    /// type, and it is in no step and in no result (the `edit` call above
    /// gets its arguments back; this tool does not).
    #[test]
    fn the_cut_arguments_of_a_computer_call_are_not_repeated() {
        let _serial = crate::test_helpers::serial();
        const SECRET: &str = "hunter2-the-rest-was-cut";
        let cut = format!(r#"{{"action":"type","app":"com.apple.Notes","text":"{SECRET}"#);
        let p = Arc::new(FakeProvider::new(vec![
            hive_provider::Response {
                message: Some(Message {
                    role: Role::Assistant,
                    tool_calls: vec![ToolCall {
                        id: CUT_ID.into(),
                        name: COMPUTER_TOOL.into(),
                        arguments: cut,
                    }],
                    ..Message::new(Role::Assistant)
                }),
                finish_reason: "length".into(),
                ..hive_provider::Response::default()
            },
            resp(msg("SUMMARY: done")),
        ]));
        let (h, got) = run_agent(
            p.clone(),
            Arc::new(Mutex::new(FakeEnv::default())),
            base_config(),
        )
        .unwrap();
        assert_eq!(got.exit_status, EXIT_SUBMITTED, "{}", got.error);
        let reqs = p.requests();
        let result = reqs[1]
            .messages
            .iter()
            .find(|m| m.role == Role::Tool && m.tool_call_id == CUT_ID)
            .expect("the call has a result");
        assert!(
            result
                .content
                .starts_with("computer: arguments are not JSON (")
                && result.content.contains("several shorter type actions"),
            "{}",
            result.content
        );
        for m in &reqs[1].messages {
            assert!(!m.content.contains(SECRET), "{}", m.content);
            for call in &m.tool_calls {
                assert!(!call.arguments.contains(SECRET), "{call:?}");
            }
        }
        for step in &h.steps {
            assert!(!step.content.contains(SECRET), "{step:?}");
            assert!(!step.command.contains(SECRET), "{step:?}");
        }
    }

    /// A provider behind a gateway that validates its input the way the
    /// Copilot one does: a request carrying a tool call whose arguments
    /// are not JSON is refused with HTTP 400; the rest answers from the
    /// script.
    struct StrictGatewayProvider {
        responses: Mutex<Vec<hive_provider::Response>>,
        requests: Mutex<Vec<Request>>,
    }

    struct SharedStrictGateway(Arc<StrictGatewayProvider>);

    impl Provider for SharedStrictGateway {
        fn name(&self) -> &str {
            "copilot"
        }
        fn label(&self) -> &str {
            "Strict gateway"
        }
        fn chat(
            &self,
            _cancel: &CancelToken,
            req: Request,
        ) -> anyhow::Result<hive_provider::Response> {
            self.0.requests.lock().unwrap().push(req.clone());
            let broken = req.messages.iter().any(|m| {
                m.tool_calls
                    .iter()
                    .any(|c| hive_provider::invalid_arguments(&c.arguments).is_some())
            });
            if broken {
                return Err(copilot_invalid_arguments_error());
            }
            let mut responses = self.0.responses.lock().unwrap();
            if responses.is_empty() {
                return Err(anyhow!("no response"));
            }
            Ok(responses.remove(0))
        }
        fn models(&self, _cancel: &CancelToken) -> anyhow::Result<Vec<Model>> {
            Ok(Vec::new())
        }
        fn status(&self, _cancel: &CancelToken) -> anyhow::Result<Login> {
            Ok(Login::default())
        }
    }

    #[test]
    fn a_history_the_provider_refuses_over_a_cut_tool_call_is_repaired_and_sent_again() {
        let _serial = crate::test_helpers::serial();
        // The user's case, in memory: the session already holds the cut
        // call when the turn starts (an older build kept it). The gateway
        // refuses the request; the harness repairs the call, says so, and
        // the second request goes through.
        let p = Arc::new(StrictGatewayProvider {
            responses: Mutex::new(vec![resp(msg("SUMMARY: landed"))]),
            requests: Mutex::new(Vec::new()),
        });
        let mut h = new(
            Box::new(SharedStrictGateway(p.clone())),
            Box::new(Arc::new(Mutex::new(FakeEnv::default()))),
            base_config(),
            Vec::new(),
        );
        h.msgs = poisoned_history();
        let got = h.run().unwrap();
        assert_eq!(got.exit_status, EXIT_SUBMITTED, "{}", got.error);
        assert_eq!(got.calls, 2, "the refused call counts");
        let reqs = p.requests.lock().unwrap().clone();
        assert_eq!(reqs.len(), 2);
        let refused = &reqs[0].messages;
        assert!(
            refused
                .iter()
                .any(|m| m.tool_calls.iter().any(|c| c.arguments == CUT_ARGUMENTS)),
            "the first request carried the cut call as it was"
        );
        let retried = &reqs[1].messages;
        let call = retried
            .iter()
            .find(|m| m.tool_calls.iter().any(|c| c.id == CUT_ID))
            .expect("the call is still there");
        assert_eq!(call.tool_calls[0].arguments, "{}");
        assert_eq!(
            retried.iter().filter(|m| m.tool_call_id == CUT_ID).count(),
            1,
            "the result it had stays, none is added"
        );
        assert_eq!(
            retried.len(),
            refused.len(),
            "nothing else about the history changed"
        );
        let notes = note_texts(&h);
        assert!(
            notes.iter().any(|n| n
                == &format!(
                    "the provider refused the request over a tool call whose arguments are not JSON (copilot: Invalid JSON format in tool call arguments (HTTP 400)); repaired 1 such call in the conversation (edit {CUT_ID}) and asking again"
                )),
            "{notes:?}"
        );
        assert!(
            !h.steps.iter().any(|s| s.kind == StepKind::Error),
            "no error step: the turn went on"
        );
    }

    #[test]
    fn a_refusal_over_tool_arguments_with_nothing_to_repair_stops_as_before() {
        let _serial = crate::test_helpers::serial();
        // The scripted provider refuses the first call in the gateway's
        // words although the history is sound: nothing is repaired, the
        // turn stops with the provider's error, and the second scripted
        // reply is never asked for.
        hive_provider_fake::register();
        let fake = Arc::new(hive_provider_fake::new(hive_provider_fake::Script {
            replies: vec![
                hive_provider_fake::Reply {
                    err: Some(hive_provider::ProviderError::new(
                        "copilot",
                        400,
                        "",
                        "Invalid JSON format in tool call arguments",
                        false,
                    )),
                    ..hive_provider_fake::Reply::default()
                },
                hive_provider_fake::Reply {
                    report: "SUMMARY: never reached".into(),
                    ..hive_provider_fake::Reply::default()
                },
            ],
            ..hive_provider_fake::Script::default()
        }));
        struct Shared(Arc<hive_provider_fake::FakeProvider>);
        impl Provider for Shared {
            fn name(&self) -> &str {
                self.0.name()
            }
            fn label(&self) -> &str {
                self.0.label()
            }
            fn chat(
                &self,
                cancel: &CancelToken,
                req: Request,
            ) -> anyhow::Result<hive_provider::Response> {
                self.0.chat(cancel, req)
            }
            fn models(&self, cancel: &CancelToken) -> anyhow::Result<Vec<Model>> {
                self.0.models(cancel)
            }
            fn status(&self, cancel: &CancelToken) -> anyhow::Result<Login> {
                self.0.status(cancel)
            }
        }
        let mut h = new(
            Box::new(Shared(fake.clone())),
            Box::new(Arc::new(Mutex::new(FakeEnv::default()))),
            base_config(),
            Vec::new(),
        );
        let got = h.run().unwrap();
        assert_eq!(got.exit_status, EXIT_PROVIDER_ERROR);
        assert_eq!(
            got.error,
            "copilot: Invalid JSON format in tool call arguments (HTTP 400)"
        );
        assert_eq!(fake.requests().len(), 1);
        assert!(
            note_texts(&h).iter().all(|n| !n.contains("repaired")),
            "{:?}",
            note_texts(&h)
        );
    }

    #[test]
    fn a_carried_over_conversation_with_a_cut_tool_call_is_repaired_on_the_way_in() {
        let _serial = crate::test_helpers::serial();
        // The user's trajectory file, loaded when the session starts
        // again: the cut call is repaired before anything is sent, a
        // start note says so, and the first request is one the gateway
        // takes.
        let dir = chat_dir();
        let p = Arc::new(StrictGatewayProvider {
            responses: Mutex::new(vec![resp(msg("Landing it now."))]),
            requests: Mutex::new(Vec::new()),
        });
        let steps = Arc::new(Mutex::new(Vec::new()));
        let mut cfg = base_config();
        cfg.task = String::new();
        cfg.system_prompt = String::new();
        cfg.cwd = dir.path().display().to_string();
        cfg.interactive = true;
        let sink_steps = steps.clone();
        let mut h = new(
            Box::new(SharedStrictGateway(p.clone())),
            Box::new(crate::localenv::new_local_env(
                dir.path().display().to_string(),
                None,
            )),
            cfg,
            vec![Box::new(SinkFunc(move |s| {
                sink_steps.lock().unwrap().push(s);
            }))],
        );
        h.resume_messages(poisoned_history()).unwrap();
        let cut = h
            .msgs
            .iter()
            .find(|m| m.tool_calls.iter().any(|c| c.id == CUT_ID))
            .expect("the call is carried over");
        assert_eq!(cut.tool_calls[0].arguments, "{}");
        assert_eq!(h.msgs.len(), 4, "the result it had stays, none is added");
        let cancel = CancelToken::new();
        let turn = h.turn(&cancel, "go on").unwrap();
        assert!(
            matches!(turn, Turn::Reply(ref r) if r == "Landing it now."),
            "{turn:?}"
        );
        let reqs = p.requests.lock().unwrap().clone();
        assert_eq!(reqs.len(), 1, "the first request went through");
        let sent = &reqs[0].messages;
        assert!(sent.iter().any(|m| {
            m.tool_calls
                .iter()
                .any(|c| c.id == CUT_ID && c.arguments == "{}")
        }));
        let notes: Vec<String> = steps
            .lock()
            .unwrap()
            .iter()
            .filter(|s| s.kind == StepKind::Note)
            .map(|s| s.content.clone())
            .collect();
        let repaired = notes
            .iter()
            .position(|n| {
                n == &format!(
                    "repaired 1 carried-over tool call whose arguments were not JSON (edit {CUT_ID}): a reply cut mid-stream had left them behind, and the provider refuses a request that carries them"
                )
            })
            .expect("the repair note");
        let resumed = notes
            .iter()
            .position(|n| n.starts_with("resumed an earlier session: 4 messages carried over"))
            .expect("the resume note");
        assert!(repaired < resumed, "{notes:?}");
        assert_eq!(h.end(EXIT_ENDED).exit_status, EXIT_ENDED);
    }

    #[test]
    fn a_carried_over_conversation_past_the_budget_is_compacted_before_its_first_call() {
        let _serial = crate::test_helpers::serial();
        let dir = chat_dir();
        // An earlier session's transcript: the task and four tool rounds
        // with 100,000-character results, past a 350 KiB budget together.
        let mut carried = vec![Message {
            role: Role::User,
            content: "look around".into(),
            ..Message::new(Role::User)
        }];
        for n in 1..=4 {
            let mut call = tool(&format!("yes | head -c 100000 # {n}"));
            call.tool_calls[0].id = format!("call-{n}");
            carried.push(call);
            carried.push(Message {
                role: Role::Tool,
                content: format!(
                    "<returncode>0</returncode>\n<output>\n{}\n</output>",
                    "x".repeat(100_000)
                ),
                tool_call_id: format!("call-{n}"),
                name: "bash".into(),
                ..Message::new(Role::Tool)
            });
        }
        let p = Arc::new(FakeProvider::new(vec![
            resp(msg("Earlier: looked around, saw x's.")),
            resp(msg("Still here.")),
        ]));
        let steps = Arc::new(Mutex::new(Vec::new()));
        let mut h = chat_agent(dir.path(), p.clone(), None, steps.clone());
        h.cfg.max_request_bytes = 350 * 1024;
        h.resume_messages(carried).unwrap();
        let cancel = CancelToken::new();
        assert_eq!(
            h.compact_now(&cancel),
            None,
            "before the first turn there is nothing to compact yet"
        );
        let turn = h.turn(&cancel, "go on").unwrap();
        assert!(
            matches!(turn, Turn::Reply(ref r) if r == "Still here."),
            "{turn:?}"
        );
        assert_eq!(h.result().compactions, 1);
        let reqs = p.requests();
        assert_eq!(reqs.len(), 2, "the summary call, then the turn's");
        assert!(reqs[0].tools.is_empty());
        assert!(
            reqs[0].messages[1].content.contains("look around"),
            "the carried task is what the summary is written against"
        );
        let first = &reqs[1].messages;
        assert_eq!(first[0].role, Role::System);
        assert_eq!(first[1].content, "look around");
        assert!(
            first[2].content.starts_with(COMPACT_MARKER)
                && first[2]
                    .content
                    .contains("The 4 messages before this point"),
            "{}",
            first[2].content
        );
        assert!(
            first
                .iter()
                .any(|m| m.content.starts_with("Note: resumed an earlier session")),
            "the resume note is in the kept tail"
        );
        assert_eq!(first.last().unwrap().content, "go on");
        assert!(estimate_request_bytes(first, &reqs[1].tools) <= 350 * 1024);
        let notes: Vec<String> = steps
            .lock()
            .unwrap()
            .iter()
            .filter(|s| s.kind == StepKind::Note)
            .map(|s| s.content.clone())
            .collect();
        let resumed = notes
            .iter()
            .position(|n| n.starts_with("resumed an earlier session: 9 messages carried over"))
            .expect("the resume note");
        let compacted = notes
            .iter()
            .position(|n| n.starts_with("compacted 4 older messages"))
            .expect("the compaction note");
        assert!(resumed < compacted, "{notes:?}");
        assert_eq!(h.end(EXIT_ENDED).exit_status, EXIT_ENDED);
    }

    #[test]
    fn the_compaction_summary_can_come_from_another_model() {
        let _serial = crate::test_helpers::serial();
        let with_usage = |mut r: hive_provider::Response, prompt: i32| {
            r.usage.prompt_tokens = prompt;
            r
        };
        let p = Arc::new(FakeProvider::new(vec![
            with_usage(resp(tool("echo 1")), 800),
            with_usage(resp(tool("echo 2")), 800),
            with_usage(resp(tool("echo 3")), 800),
            with_usage(resp(tool("echo 4")), 800),
            with_usage(resp(msg("Earlier: ran echo 1.")), 50),
            with_usage(resp(msg("SUMMARY: done")), 300),
        ]));
        let env = Arc::new(Mutex::new(FakeEnv::default()));
        let mut cfg = base_config();
        cfg.max_steps = 20;
        cfg.context_window = 1000;
        cfg.compact_at = 70;
        cfg.compact_model = " cheap-1 ".into();
        let (_, got) = run_agent(p.clone(), env, cfg).unwrap();
        assert_eq!(got.exit_status, EXIT_SUBMITTED);
        assert_eq!(got.compactions, 1);
        let reqs = p.requests();
        assert_eq!(reqs[4].model, "cheap-1", "the summary request");
        assert!(
            reqs.iter()
                .enumerate()
                .all(|(i, r)| i == 4 || r.model == "m"),
            "the run's own calls keep its model"
        );
    }

    #[test]
    fn the_results_a_round_added_count_before_the_provider_has_counted_them() {
        let _serial = crate::test_helpers::serial();
        // The provider's count covers the request it saw; the reply and the
        // 2,000-character result after it are estimated on top of it, so
        // the next call already sees the 1,000-token window as full and
        // collapses the older observation instead of waiting for the next
        // count to say so.
        let counted = |mut r: hive_provider::Response| {
            r.usage.prompt_tokens = 600;
            r
        };
        let p = Arc::new(FakeProvider::new(vec![
            counted(resp(tool("cat big"))),
            counted(resp(tool("cat big"))),
            counted(resp(msg("SUMMARY: done"))),
        ]));
        let env = Arc::new(Mutex::new(FakeEnv {
            default_output: "y\n".repeat(1000),
            ..FakeEnv::default()
        }));
        let mut cfg = base_config();
        cfg.context_window = 1000;
        cfg.keep_observations = 1;
        let (h, got) = run_agent(p, env, cfg).unwrap();
        assert_eq!(got.exit_status, EXIT_SUBMITTED, "{}", got.error);
        let notes = note_texts(&h);
        let note = notes
            .iter()
            .find(|n| n.starts_with("collapsed 1 older observations"))
            .unwrap_or_else(|| panic!("a collapse note in {notes:?}"));
        let about: i32 = note
            .split("the prompt was about ")
            .nth(1)
            .and_then(|rest| rest.split(' ').next())
            .and_then(|n| n.parse().ok())
            .unwrap_or_else(|| panic!("{note}"));
        assert!(note.contains("(level 2, keep 1;"), "{note}");
        assert!(about > 1000, "{note}: 600 counted plus the round since");
    }

    /// A temp directory that is a git repo with one commit, for the
    /// read-only tree guard.
    fn git_repo() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let out = std::process::Command::new("sh")
            .args([
                "-c",
                "git init -q -b main && echo one > a.txt && git add . && git -c user.name=t -c user.email=t@example.com commit -q -m init",
            ])
            .current_dir(dir.path())
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        dir
    }

    #[test]
    fn read_only_run_offers_no_edit_or_write_and_refuses_changes() {
        let _serial = crate::test_helpers::serial();
        let dir = git_repo();
        let p = Arc::new(FakeProvider::new(vec![
            resp(calls(&[
                ("r1", "read", json!({"path":"a.txt"})),
                (
                    "e1",
                    "edit",
                    json!({"path":"a.txt","search":"one","replace":"two"}),
                ),
                ("w1", "write", json!({"path":"b.txt","content":"x"})),
            ])),
            resp(calls(&[(
                "b1",
                "bash",
                json!({"command":"git add . && git commit -m x"}),
            )])),
            resp(calls(&[(
                "b2",
                "bash",
                json!({"command":"python3 -c \"open('made.txt','w').write('x'); open('a.txt','w').write('changed')\" && echo ran"}),
            )])),
            resp(calls(&[(
                "b3",
                "bash",
                json!({"command":"cat a.txt && touch /tmp/hive-ro-ok"}),
            )])),
            resp(msg("SUMMARY: looked, nothing changed")),
        ]));
        let mut h = local_agent(dir.path(), p.clone());
        h.cfg.read_only = true;
        let got = h.run().unwrap();
        assert_eq!(got.exit_status, EXIT_SUBMITTED, "{got:?}");

        let requests = p.requests();
        let offered: Vec<&str> = requests[0].tools.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(offered, READ_ONLY_TOOL_NAMES.to_vec());
        assert!(
            requests[0].messages[0]
                .content
                .contains("This is a read-only run"),
            "the system prompt says so"
        );
        let steps = h.trajectory().steps;
        assert_eq!(steps[0].kind, StepKind::Note);
        assert!(steps[0].content.starts_with("read-only run:"), "{steps:?}");

        let replies: BTreeMap<String, String> = tool_replies(&h).into_iter().collect();
        assert!(replies["r1"].contains("one"), "{}", replies["r1"]);
        for id in ["e1", "w1"] {
            assert!(
                replies[id].contains("refused: this is a read-only run")
                    && replies[id].contains("<returncode>126</returncode>"),
                "{id}: {}",
                replies[id]
            );
        }
        assert!(
            replies["b1"].contains("refused: this is a read-only run and `git add`")
                && replies["b1"].contains("<returncode>126</returncode>"),
            "{}",
            replies["b1"]
        );
        // The python one-liner slipped past the checker: the guard put the
        // clone back and told the model.
        assert!(replies["b2"].contains("ran"), "{}", replies["b2"]);
        assert!(
            replies["b2"].contains("[read-only run: the command changed the clone (")
                && replies["b2"].contains("made.txt (new, removed)")
                && replies["b2"].contains("a.txt"),
            "{}",
            replies["b2"]
        );
        assert!(!dir.path().join("made.txt").exists());
        assert_eq!(
            fs::read_to_string(dir.path().join("a.txt")).unwrap(),
            "one\n"
        );
        assert!(replies["b3"].contains("one"), "{}", replies["b3"]);
        assert!(
            !replies["b3"].contains("read-only run:"),
            "a scratch write under /tmp is fine: {}",
            replies["b3"]
        );
        let _ = fs::remove_file("/tmp/hive-ro-ok");
        let errors = steps.iter().filter(|s| s.kind == StepKind::Error).count();
        assert_eq!(
            errors, 4,
            "edit, write, git commit, slipped change: {steps:?}"
        );
    }

    /// A lockdown run: the outside tools are not offered and refuse when
    /// called anyway, a command that reaches out is refused in words even
    /// with a person at the keyboard who could approve it elsewhere, the
    /// local ones run with `HIVE_LOCKDOWN=1`, and on macOS the OS sandbox
    /// stops a write outside the worktree that no word caught.
    #[test]
    fn lockdown_withholds_the_outside_and_the_sandbox_binds_the_rest() {
        let _serial = crate::test_helpers::serial();
        let dir = git_repo();
        let home = std::env::var("HOME").unwrap_or_default();
        let probe = Path::new(&home).join(".hive-lockdown-harness-probe");
        let _ = fs::remove_file(&probe);
        let p = Arc::new(FakeProvider::new(vec![
            resp(calls(&[
                ("b1", "bash", json!({"command":"git push origin main"})),
                (
                    "b2",
                    "bash",
                    json!({"command":"curl -s https://example.invalid/"}),
                ),
                (
                    "b3",
                    "bash",
                    json!({"command":"echo made > made.txt && cat made.txt && echo lockdown=$HIVE_LOCKDOWN"}),
                ),
                (
                    "b4",
                    "bash",
                    json!({"command": format!("echo leak > '{}' && echo wrote", probe.display())}),
                ),
                ("f1", FETCH_TOOL, json!({"url":"https://docs.rs/"})),
                ("s1", WEB_SEARCH_TOOL, json!({"query":"anything"})),
                ("m1", "mcp__github__get_me", json!({})),
            ])),
            resp(msg("SUMMARY: stayed inside")),
        ]));
        let mut h = local_agent(dir.path(), p.clone());
        let lockdown = crate::lockdown::Lockdown::new(dir.path(), &home, "");
        h.cfg.lockdown = Some(lockdown.clone());
        h.env = Box::new(
            crate::localenv::new_local_env(dir.path().display().to_string(), None)
                .with_lockdown(Some(lockdown)),
        );
        h.set_fetch_policy(FetchPolicy::parse("*"));
        h.set_web_search(WebSearch::from_env(""));
        // A person at the keyboard: elsewhere they could approve a push.
        h.set_ui(Arc::new(Mutex::new(Arc::new(Mutex::new(
            ScriptUi::default(),
        )))));
        let got = h.run().unwrap();
        assert_eq!(got.exit_status, EXIT_SUBMITTED, "{got:?}");
        let requests = p.requests();
        let offered: Vec<&str> = requests[0].tools.iter().map(|t| t.name.as_str()).collect();
        assert!(
            !offered.contains(&FETCH_TOOL) && !offered.contains(&WEB_SEARCH_TOOL),
            "{offered:?}"
        );
        assert!(
            h.environment()
                .iter()
                .any(|l| l.contains("lockdown (sandbox)")),
            "{:?}",
            h.environment()
        );
        let replies: BTreeMap<String, String> = tool_replies(&h).into_iter().collect();
        assert!(
            replies["b1"].contains("lockdown") && replies["b1"].contains("git push is disabled"),
            "{}",
            replies["b1"]
        );
        assert!(
            replies["b2"].contains("reaches a host outside this machine"),
            "{}",
            replies["b2"]
        );
        assert!(
            replies["b3"].contains("made") && replies["b3"].contains("lockdown=1"),
            "{}",
            replies["b3"]
        );
        for id in ["f1", "s1", "m1"] {
            assert!(replies[id].contains("lockdown"), "{id}: {}", replies[id]);
        }
        let existed = probe.exists();
        let _ = fs::remove_file(&probe);
        if crate::lockdown::os_enforced() && !home.is_empty() {
            assert!(!existed, "the OS sandbox let a write to the home through");
            assert!(
                replies["b4"].contains("Operation not permitted"),
                "{}",
                replies["b4"]
            );
        }
    }

    #[test]
    fn read_only_subagents_inherit_the_mode() {
        let _serial = crate::test_helpers::serial();
        let dir = git_repo();
        let p = Arc::new(FakeProvider::new(vec![
            resp(calls(&[(
                "s1",
                SUBAGENT_TOOL,
                json!({"task":"look around"}),
            )])),
            // The child's one reply: it tries to write.
            resp(calls(&[(
                "c1",
                "write",
                json!({"path":"c.txt","content":"x"}),
            )])),
            resp(msg("SUMMARY: child saw a refusal")),
            resp(msg("SUMMARY: done")),
        ]));
        let mut h = local_agent(dir.path(), p.clone());
        h.cfg.read_only = true;
        h.cfg.subagents = true;
        let got = h.run().unwrap();
        assert_eq!(got.exit_status, EXIT_SUBMITTED, "{got:?}");
        let requests = p.requests();
        let child_tools: Vec<&str> = requests[1].tools.iter().map(|t| t.name.as_str()).collect();
        assert!(
            !child_tools.contains(&"write") && !child_tools.contains(&"edit"),
            "{child_tools:?}"
        );
        assert!(!dir.path().join("c.txt").exists());
    }

    #[test]
    fn bash_description_becomes_the_command_step_title() {
        let _serial = crate::test_helpers::serial();
        let dir = tempfile::tempdir().unwrap();
        let p = Arc::new(FakeProvider::new(vec![
            resp(calls(&[(
                "b1",
                "bash",
                json!({"command":"echo one","description":"  Print the first word  "}),
            )])),
            // A call without one still runs; the row simply has no title.
            resp(calls(&[("b2", "bash", json!({"command":"echo two"}))])),
            resp(calls(&[(
                "b3",
                "bash",
                json!({"command":"echo three","description":"x".repeat(300)}),
            )])),
            resp(msg("SUMMARY: done")),
        ]));
        let mut h = local_agent(dir.path(), p);
        let bash = h.tools().into_iter().find(|t| t.name == "bash").unwrap();
        assert!(bash.parameters["properties"]["description"].is_object());
        assert!(
            bash.parameters["required"]
                .as_array()
                .unwrap()
                .iter()
                .any(|v| v == "description"),
            "{}",
            bash.parameters
        );
        let got = h.run().unwrap();
        assert_eq!(got.exit_status, EXIT_SUBMITTED, "{}", got.error);
        let titles: Vec<(String, String)> = h
            .trajectory()
            .steps
            .iter()
            .filter(|s| s.kind == StepKind::Command)
            .map(|s| (s.command.clone(), s.title.clone()))
            .collect();
        assert_eq!(titles.len(), 3, "{titles:?}");
        assert_eq!(
            titles[0],
            ("echo one".into(), "Print the first word".into())
        );
        assert_eq!(titles[1], ("echo two".into(), String::new()));
        assert_eq!(
            titles[2].1.len(),
            TITLE_LIMIT,
            "a long description is cut to a line: {:?}",
            titles[2].1
        );
        // The title rides along in the trajectory and is left out when empty.
        let json = serde_json::to_value(&h.trajectory().steps).unwrap();
        let commands: Vec<&Value> = json
            .as_array()
            .unwrap()
            .iter()
            .filter(|s| s["kind"] == "command")
            .collect();
        assert_eq!(commands[0]["title"], "Print the first word");
        assert!(commands[1].get("title").is_none(), "{}", commands[1]);
    }

    #[test]
    fn parallel_read_calls_answer_in_call_order_around_a_sequential_one() {
        let _serial = crate::test_helpers::serial();
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("a.txt"), "alpha\n").unwrap();
        fs::write(dir.path().join("b.txt"), "beta\n").unwrap();
        fs::write(dir.path().join("c.txt"), "gamma\n").unwrap();
        let p = Arc::new(FakeProvider::new(vec![
            resp(calls(&[
                ("r1", "read", json!({"path":"a.txt"})),
                ("r2", "read", json!({"path":"b.txt"})),
                ("b1", "bash", json!({"command":"echo from-bash"})),
                ("g1", "grep", json!({"pattern":"gamma"})),
                ("r3", "read", json!({"path":"missing.txt"})),
            ])),
            resp(msg("SUMMARY: done")),
        ]));
        let mut h = local_agent(dir.path(), p);
        let got = h.run().unwrap();
        assert_eq!(got.exit_status, EXIT_SUBMITTED, "{got:?}");
        assert_eq!(got.steps, 5);
        let replies = tool_replies(&h);
        let ids: Vec<&str> = replies.iter().map(|(id, _)| id.as_str()).collect();
        assert_eq!(
            ids,
            ["r1", "r2", "b1", "g1", "r3"],
            "results keep call order"
        );
        let by_id: BTreeMap<String, String> = replies.into_iter().collect();
        assert!(by_id["r1"].contains("alpha"), "{}", by_id["r1"]);
        assert!(by_id["r2"].contains("beta"), "{}", by_id["r2"]);
        assert!(by_id["b1"].contains("from-bash"), "{}", by_id["b1"]);
        assert!(by_id["g1"].contains("c.txt:1:"), "{}", by_id["g1"]);
        assert!(
            by_id["r3"].contains("cannot be resolved inside the clone"),
            "a failed read in the batch still answers: {}",
            by_id["r3"]
        );
        // Every batched call is announced before any of them answers; the
        // bash call runs after the batch, in its own turn.
        let kinds: Vec<StepKind> = h
            .trajectory()
            .steps
            .iter()
            .map(|s| s.kind.clone())
            .collect();
        let first_obs = kinds
            .iter()
            .position(|k| *k == StepKind::Observation)
            .unwrap();
        assert_eq!(
            &kinds[1..first_obs],
            &[
                StepKind::Read,
                StepKind::Read,
                StepKind::Grep,
                StepKind::Read
            ],
            "{kinds:?}"
        );
        let bash_at = kinds.iter().position(|k| *k == StepKind::Command).unwrap();
        assert!(bash_at > first_obs, "{kinds:?}");
        let obs_commands: Vec<String> = h
            .trajectory()
            .steps
            .iter()
            .filter(|s| s.kind == StepKind::Observation)
            .map(|s| s.command.clone())
            .collect();
        assert_eq!(
            obs_commands,
            [
                "read tool",
                "read tool",
                "grep tool",
                "read tool",
                "echo from-bash"
            ],
            "{obs_commands:?}"
        );
    }

    #[test]
    fn a_lone_read_beside_a_bash_call_runs_in_order() {
        let _serial = crate::test_helpers::serial();
        let dir = tempfile::tempdir().unwrap();
        let p = Arc::new(FakeProvider::new(vec![
            resp(calls(&[
                ("b1", "bash", json!({"command":"echo made > a.txt"})),
                ("r1", "read", json!({"path":"a.txt"})),
            ])),
            resp(msg("SUMMARY: done")),
        ]));
        let mut h = local_agent(dir.path(), p);
        let got = h.run().unwrap();
        assert_eq!(got.exit_status, EXIT_SUBMITTED, "{got:?}");
        let by_id: BTreeMap<String, String> = tool_replies(&h).into_iter().collect();
        assert!(
            by_id["r1"].contains("made"),
            "one read-side call is no batch, so it sees the bash call's file: {}",
            by_id["r1"]
        );
    }

    // ---- interactive sessions (hive harness chat) ----

    /// A scripted [`Ui`]: answers approvals from a queue (`true` allows,
    /// `false` declines with "not that") and questions from another.
    #[derive(Default)]
    struct ScriptUi {
        approvals: Vec<bool>,
        /// Decisions taken before `approvals`, for `Approval::Always`.
        decisions: Vec<Approval>,
        answers: Vec<Option<String>>,
        seen: Vec<ApprovalRequest>,
        asked: Vec<(String, Vec<String>)>,
        /// The pictures each question came with, beside `asked`.
        shown: Vec<Vec<String>>,
        /// Summaries the agent finished with; `finishes` false refuses them.
        finished: Vec<String>,
        finishes: bool,
        /// Processes handed over with `process notify`; `keeps` false gives
        /// them back the way a terminal chat does.
        kept: Vec<Managed>,
        keeps: bool,
        /// What each `access` ask is answered with, in order (None: nobody
        /// can be asked), and the asks that came.
        access_replies: Vec<Option<crate::access::AccessReply>>,
        access_asked: Vec<crate::access::AccessRequest>,
        /// The shared terminal this Ui has (None: it has none), and what
        /// each step handed to the owner is answered with, in order (None,
        /// or nothing left: nobody answers), beside the steps that came.
        /// `owner_types`, when set, is typed into the terminal before a
        /// step is answered: the owner doing their part.
        shell: Option<Arc<crate::shell::Shell>>,
        step_answers: Vec<Option<StepAnswer>>,
        steps_asked: Vec<OwnerStep>,
        owner_types: Option<String>,
        /// The browser this Ui has (None: it has none). It counts as
        /// running once a call asked for it to be opened.
        browser: Option<Arc<hive_browser::Browser>>,
        browser_opened: bool,
    }

    impl Ui for Arc<Mutex<ScriptUi>> {
        fn browser_open(&mut self) -> std::result::Result<Arc<hive_browser::Browser>, String> {
            let mut ui = self.lock().unwrap();
            let browser = ui
                .browser
                .clone()
                .ok_or_else(|| "this script has no browser".to_string())?;
            ui.browser_opened = true;
            Ok(browser)
        }
        fn browser_running(&mut self) -> Option<Arc<hive_browser::Browser>> {
            let ui = self.lock().unwrap();
            ui.browser
                .clone()
                .filter(|b| ui.browser_opened && b.is_open())
        }
        fn browser_allows(&mut self, host: &str) -> bool {
            let ui = self.lock().unwrap();
            ui.browser.as_ref().is_some_and(|b| b.host_allowed(host))
        }
        fn browser_close(&mut self) -> bool {
            let mut ui = self.lock().unwrap();
            let ran = ui.browser_opened && ui.browser.as_ref().is_some_and(|b| b.is_open());
            if let Some(browser) = &ui.browser {
                browser.close();
            }
            ui.browser_opened = false;
            ran
        }
        fn shell(&mut self) -> std::result::Result<Arc<crate::shell::Shell>, String> {
            self.lock()
                .unwrap()
                .shell
                .clone()
                .ok_or_else(|| "this script has no terminal".to_string())
        }
        fn open_shell(&mut self) -> Option<Arc<crate::shell::Shell>> {
            self.lock().unwrap().shell.clone()
        }
        fn owner_step(&mut self, step: &OwnerStep) -> Option<StepAnswer> {
            let (shell, typed, answer) = {
                let mut ui = self.lock().unwrap();
                ui.steps_asked.push(step.clone());
                let answer = if ui.step_answers.is_empty() {
                    None
                } else {
                    ui.step_answers.remove(0)
                };
                (ui.shell.clone(), ui.owner_types.take(), answer)
            };
            if let (Some(shell), Some(typed)) = (shell, typed) {
                shell.write(typed.as_bytes()).unwrap();
                // The owner's part is done when the program has taken it.
                let deadline = Instant::now() + Duration::from_secs(30);
                while !shell.at_prompt() {
                    assert!(Instant::now() < deadline, "the program never ended");
                    std::thread::sleep(Duration::from_millis(20));
                }
            }
            answer
        }
        fn access(
            &mut self,
            request: &crate::access::AccessRequest,
        ) -> Option<crate::access::AccessReply> {
            let mut ui = self.lock().unwrap();
            ui.access_asked.push(request.clone());
            if ui.access_replies.is_empty() {
                None
            } else {
                ui.access_replies.remove(0)
            }
        }
        fn keep(&mut self, proc: Managed) -> KeepResult {
            let mut ui = self.lock().unwrap();
            if !ui.keeps {
                return Err(Box::new((proc, "this script keeps nothing".to_string())));
            }
            let text = format!("[{} `{}` now runs past this turn]", proc.id, proc.command);
            ui.kept.push(proc);
            Ok(text)
        }
        fn finish(&mut self, summary: &str) -> bool {
            let mut ui = self.lock().unwrap();
            ui.finished.push(summary.to_string());
            ui.finishes
        }
        fn approve(&mut self, req: &ApprovalRequest) -> Approval {
            let mut ui = self.lock().unwrap();
            ui.seen.push(req.clone());
            if !ui.decisions.is_empty() {
                return ui.decisions.remove(0);
            }
            if ui.approvals.is_empty() || ui.approvals.remove(0) {
                Approval::Allow
            } else {
                Approval::Deny("not that".into())
            }
        }
        fn ask(
            &mut self,
            question: &str,
            choices: &[String],
            pictures: &[String],
        ) -> Option<String> {
            let mut ui = self.lock().unwrap();
            ui.asked.push((question.to_string(), choices.to_vec()));
            ui.shown.push(pictures.to_vec());
            if ui.answers.is_empty() {
                None
            } else {
                ui.answers.remove(0)
            }
        }
    }

    fn chat_agent(
        dir: &Path,
        p: Arc<FakeProvider>,
        ui: Option<Arc<Mutex<ScriptUi>>>,
        steps: Arc<Mutex<Vec<Step>>>,
    ) -> Agent {
        let mut cfg = base_config();
        cfg.task = String::new();
        cfg.system_prompt = String::new();
        cfg.cwd = dir.display().to_string();
        cfg.max_steps = 20;
        cfg.interactive = true;
        let sink_steps = steps.clone();
        let mut h = new(
            Box::new(SharedFakeProvider(p)),
            Box::new(crate::localenv::new_local_env(
                dir.display().to_string(),
                None,
            )),
            cfg,
            vec![Box::new(SinkFunc(move |s| {
                sink_steps.lock().unwrap().push(s);
            }))],
        );
        if let Some(ui) = ui {
            h.set_ui(Arc::new(Mutex::new(ui)));
        }
        h
    }

    #[test]
    fn doctor_session_asks_before_acts_outside_hive() {
        let _serial = crate::test_helpers::serial();
        let dir = chat_dir();
        let checkout = dir.path().join("checkout");
        // The session works under HIVE_HOME, as a chat folder does; the
        // owner's home is elsewhere.
        let home_dir = tempfile::tempdir().unwrap();
        let user_home = home_dir.path().to_path_buf();
        fs::create_dir_all(&checkout).unwrap();
        let write_home = format!("touch {}/made.txt", user_home.display());
        let reset = format!("git -C {} reset --hard", checkout.display());
        // A pid this session did not start (its own background processes
        // are the only ones it may signal unasked).
        let kill = "kill 999999".to_string();
        let p = Arc::new(FakeProvider::new(vec![
            resp(calls(&[("b1", "bash", json!({ "command": "cat a.txt" }))])),
            resp(calls(&[("b2", "bash", json!({ "command": write_home }))])),
            resp(calls(&[("b3", "bash", json!({ "command": write_home }))])),
            resp(calls(&[("b4", "bash", json!({ "command": reset }))])),
            resp(calls(&[("b5", "bash", json!({ "command": kill }))])),
            resp(calls(&[(
                "b6",
                "bash",
                json!({ "command": "echo ok > notes.md" }),
            )])),
            resp(msg("done")),
        ]));
        let ui = Arc::new(Mutex::new(ScriptUi {
            decisions: vec![
                Approval::Always,
                Approval::Allow,
                Approval::Deny("not mine".into()),
                Approval::Deny("leave it".into()),
            ],
            ..ScriptUi::default()
        }));
        let steps = Arc::new(Mutex::new(Vec::new()));
        let mut h = chat_agent(dir.path(), p.clone(), Some(ui.clone()), steps.clone());
        // Even a rule that allows every command does not answer for the
        // owner in a doctor session.
        h.set_permissions(rules(&[(true, "bash(*)")]));
        h.set_outside_gate(crate::outside::OutsideGate {
            hive_home: dir.path().to_path_buf(),
            user_home: user_home.clone(),
            checkouts: vec![checkout.clone()],
            temp_dirs: vec![PathBuf::from("/tmp")],
        });
        let cancel = CancelToken::new();
        let turn = h.turn(&cancel, "why does the queue stand still?").unwrap();
        assert!(matches!(&turn, Turn::Reply(t) if t == "done"), "{turn:?}");
        let seen = ui.lock().unwrap().seen.clone();
        let summaries: Vec<&str> = seen.iter().map(|r| r.summary.as_str()).collect();
        assert_eq!(
            summaries,
            vec![
                write_home.as_str(),
                write_home.as_str(),
                reset.as_str(),
                kill.as_str()
            ],
            "reads and Hive's own writes run unasked; an always-yes is asked again"
        );
        assert!(
            seen.iter().all(|r| r.must_ask),
            "Auto never answers these: {seen:?}"
        );
        assert!(
            seen[0].reason.starts_with(crate::outside::OUTSIDE_PREFIX)
                && seen[0].reason.contains("outside HIVE_HOME"),
            "{}",
            seen[0].reason
        );
        assert!(
            seen[2]
                .reason
                .contains("`git reset` changes the project checkout"),
            "{}",
            seen[2].reason
        );
        assert!(
            seen[3].reason.contains("did not start"),
            "{}",
            seen[3].reason
        );
        // The yes let the write run; nothing ran before it.
        assert!(user_home.join("made.txt").exists());
        assert!(dir.path().join("notes.md").exists());
        let replies: BTreeMap<String, String> = tool_replies(&h).into_iter().collect();
        assert!(
            replies["b4"].contains("declined by the user: not mine"),
            "{}",
            replies["b4"]
        );
        assert!(
            replies["b5"].contains("declined by the user: leave it"),
            "{}",
            replies["b5"]
        );
        assert_eq!(
            h.permissions().describe(),
            vec!["allow bash (flag)".to_string()],
            "the owner's own question adds no session rule"
        );
    }

    #[test]
    fn doctor_session_without_an_owner_refuses_acts_outside_hive() {
        let _serial = crate::test_helpers::serial();
        let dir = chat_dir();
        let checkout = dir.path().join("checkout");
        fs::create_dir_all(&checkout).unwrap();
        let touch = format!("touch {}/made.txt", checkout.display());
        let p = Arc::new(FakeProvider::new(vec![
            resp(calls(&[("b1", "bash", json!({ "command": touch }))])),
            resp(msg("done")),
        ]));
        let steps = Arc::new(Mutex::new(Vec::new()));
        let mut h = chat_agent(dir.path(), p.clone(), None, steps.clone());
        h.set_outside_gate(crate::outside::OutsideGate {
            hive_home: dir.path().join("hive-home"),
            user_home: dir.path().join("user-home"),
            checkouts: vec![checkout.clone()],
            temp_dirs: vec![PathBuf::from("/tmp")],
        });
        let cancel = CancelToken::new();
        h.turn(&cancel, "look").unwrap();
        let replies: BTreeMap<String, String> = tool_replies(&h).into_iter().collect();
        assert!(
            replies["b1"].contains("nobody is there to ask"),
            "{}",
            replies["b1"]
        );
        assert!(!checkout.join("made.txt").exists());
    }

    fn chat_dir() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join(".git")).unwrap();
        fs::write(dir.path().join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
        fs::write(dir.path().join("a.txt"), "old line\n").unwrap();
        dir
    }

    #[test]
    fn chat_turns_answer_in_plain_text_and_keep_the_conversation() {
        let _serial = crate::test_helpers::serial();
        let dir = chat_dir();
        let p = Arc::new(FakeProvider::new(vec![
            resp(calls(&[("r1", "read", json!({"path":"a.txt"}))])),
            resp(msg("It says old line.")),
            resp(msg("Yes, one line.")),
        ]));
        let steps = Arc::new(Mutex::new(Vec::new()));
        let mut h = chat_agent(dir.path(), p.clone(), None, steps.clone());
        let cancel = CancelToken::new();
        let first = h.turn(&cancel, "what is in a.txt?").unwrap();
        assert!(
            matches!(&first, Turn::Reply(t) if t == "It says old line."),
            "{first:?}"
        );
        let second = h.turn(&cancel, "just one line?").unwrap();
        assert!(
            matches!(&second, Turn::Reply(t) if t == "Yes, one line."),
            "{second:?}"
        );
        assert!(!h.is_ended());
        let reqs = p.requests();
        assert_eq!(reqs.len(), 3);
        let system = &reqs[0].messages[0];
        assert_eq!(system.role, Role::System);
        assert!(
            system.content.contains("interactive session"),
            "chat prompt is used: {}",
            &system.content[..120]
        );
        assert!(
            !system.content.contains("SUMMARY:"),
            "no report format in the chat prompt"
        );
        assert!(
            !reqs[0].tools.iter().any(|t| t.name == QUESTION_TOOL),
            "no question tool without a ui"
        );
        // The second turn sees the whole first turn.
        let last = &reqs[2].messages;
        assert_eq!(last[1].content, "what is in a.txt?");
        assert_eq!(last.last().unwrap().content, "just one line?");
        assert!(last.iter().any(|m| m.role == Role::Tool));
        let got = h.end(EXIT_ENDED);
        assert_eq!(got.exit_status, EXIT_ENDED);
        assert_eq!(got.calls, 3);
        assert_eq!(got.steps, 1);
        assert!(h.is_ended());
        let kinds: Vec<StepKind> = steps
            .lock()
            .unwrap()
            .iter()
            .map(|s| s.kind.clone())
            .collect();
        assert_eq!(kinds.last(), Some(&StepKind::Exit), "{kinds:?}");
        // Ending twice is harmless.
        assert_eq!(h.end(EXIT_ENDED).exit_status, EXIT_ENDED);
    }

    #[test]
    fn chat_rewind_puts_files_and_conversation_back_to_before_a_turn() {
        use crate::rewind::What;
        let _serial = crate::test_helpers::serial();
        let dir = chat_dir();
        let home = tempfile::tempdir().unwrap();
        let p = Arc::new(FakeProvider::new(vec![
            // Turn 1: edits a.txt and writes a new file under a new directory.
            resp(calls(&[
                (
                    "e1",
                    "edit",
                    json!({"path":"a.txt","search":"old line","replace":"new line"}),
                ),
                (
                    "w1",
                    "write",
                    json!({"path":"src/new.rs","content":"fn main() {}\n"}),
                ),
            ])),
            resp(msg("Edited a and made src/new.rs.")),
            // Turn 2: edits a.txt again, reads it, and one edit fails.
            resp(calls(&[(
                "e2",
                "edit",
                json!({"path":"a.txt","search":"new line","replace":"newer line"}),
            )])),
            resp(calls(&[
                ("r1", "read", json!({"path":"a.txt"})),
                (
                    "e3",
                    "edit",
                    json!({"path":"b.txt","search":"nothing","replace":"x"}),
                ),
            ])),
            resp(msg("Changed a again.")),
            // Turn 3 after the rewind: the conversation starts over from turn 2.
            resp(msg("Fresh start.")),
        ]));
        let steps = Arc::new(Mutex::new(Vec::new()));
        let mut h = chat_agent(dir.path(), p.clone(), None, steps.clone());
        let rewind_dir = home.path().join("harness/hs-1.rewind");
        h.set_rewind_dir(rewind_dir.clone());
        assert!(h.rewind_turns().is_empty());
        assert_eq!(
            h.rewind(1, What::Both).unwrap_err(),
            "there are 0 turns to rewind; /rewind lists them"
        );
        assert_eq!(
            h.rewind(0, What::Both).unwrap_err(),
            "turns count from 1; /rewind lists them"
        );
        let cancel = CancelToken::new();
        h.turn(&cancel, "change a and add new.rs").unwrap();
        h.turn(&cancel, "--- the user ran `ls` in the shell; its output ---\na.txt\n--- end of output ---\n\nchange a again\nplease").unwrap();
        assert_eq!(
            fs::read_to_string(dir.path().join("a.txt")).unwrap(),
            "newer line\n"
        );
        assert!(dir.path().join("src/new.rs").exists());
        assert_eq!(
            h.rewind_turns(),
            [
                "1. change a and add new.rs - 2 files: a.txt, src/new.rs",
                "2. change a again - 1 file: a.txt",
            ],
            "a failed edit and a read record nothing"
        );
        let index: Value =
            serde_json::from_slice(&fs::read(rewind_dir.join("index.json")).unwrap()).unwrap();
        assert_eq!(index["turns"].as_array().unwrap().len(), 2);
        assert_eq!(
            fs::read_to_string(rewind_dir.join("2/0")).unwrap(),
            "new line\n",
            "turn 2's pre-image of a.txt is what turn 1 left"
        );
        let messages_before = h.messages().len();

        // Back to before turn 2: a.txt as turn 1 left it, the conversation
        // ends with turn 1's answer.
        let report = h.rewind(2, What::Both).unwrap();
        assert_eq!(report.restored, ["a.txt"]);
        assert!(report.removed.is_empty());
        assert_eq!(report.turns, 1);
        assert!(
            report.dropped_messages > 0
                && messages_before - report.dropped_messages == h.messages().len()
        );
        assert_eq!(
            fs::read_to_string(dir.path().join("a.txt")).unwrap(),
            "new line\n"
        );
        let msgs = h.messages();
        assert_eq!(
            msgs.last().unwrap().content,
            "Edited a and made src/new.rs."
        );
        assert_eq!(msgs.iter().filter(|m| is_turn_start(m)).count(), 1);
        assert_eq!(
            h.rewind_turns(),
            ["1. change a and add new.rs - 2 files: a.txt, src/new.rs"]
        );
        let note = steps
            .lock()
            .unwrap()
            .iter()
            .rev()
            .find(|s| s.kind == StepKind::Note)
            .map(|s| s.content.clone())
            .unwrap();
        assert_eq!(
            note,
            "rewound to before turn 2: put 1 file back (a.txt); dropped 7 messages of 1 turn from the conversation"
        );

        // The next turn continues from there: the model sees turn 1 and
        // the new message, nothing of turn 2.
        let third = h.turn(&cancel, "start over").unwrap();
        assert!(
            matches!(&third, Turn::Reply(t) if t == "Fresh start."),
            "{third:?}"
        );
        let reqs = p.requests();
        let last = &reqs.last().unwrap().messages;
        assert!(
            !last.iter().any(|m| m.content.contains("change a again")),
            "{last:?}"
        );
        assert_eq!(last.last().unwrap().content, "start over");
        assert_eq!(h.rewind_turns().len(), 2);

        // Files only: the checkout goes back to the start, the conversation
        // keeps both turns (with nothing left to put back).
        let report = h.rewind(1, What::Files).unwrap();
        assert_eq!(report.restored, ["a.txt"]);
        assert_eq!(report.removed, ["src/new.rs"]);
        assert_eq!(report.truncate_to, None);
        assert_eq!(
            fs::read_to_string(dir.path().join("a.txt")).unwrap(),
            "old line\n"
        );
        assert!(
            !dir.path().join("src").exists(),
            "the directory the write made goes too"
        );
        assert_eq!(h.messages().last().unwrap().content, "Fresh start.");
        assert_eq!(
            h.rewind_turns(),
            [
                "1. change a and add new.rs - no file changes",
                "2. start over - no file changes",
            ]
        );
        // Conversation only, to the very start: just the system prompt is
        // left and the records are gone.
        let report = h.rewind(1, What::Conversation).unwrap();
        assert_eq!(report.truncate_to, Some(1));
        assert_eq!(h.messages().len(), 1);
        assert!(h.rewind_turns().is_empty());
        let index: Value =
            serde_json::from_slice(&fs::read(rewind_dir.join("index.json")).unwrap()).unwrap();
        assert_eq!(index["turns"].as_array().unwrap().len(), 0);
        assert_eq!(h.end(EXIT_ENDED).exit_status, EXIT_ENDED);
    }

    #[test]
    fn chat_rewind_reaches_the_turns_of_a_resumed_session() {
        use crate::rewind::What;
        let _serial = crate::test_helpers::serial();
        let dir = chat_dir();
        let home = tempfile::tempdir().unwrap();
        let p = Arc::new(FakeProvider::new(vec![
            resp(calls(&[(
                "e1",
                "edit",
                json!({"path":"a.txt","search":"old line","replace":"new line"}),
            )])),
            resp(msg("Edited a.")),
        ]));
        let steps = Arc::new(Mutex::new(Vec::new()));
        let mut h = chat_agent(dir.path(), p, None, steps.clone());
        h.set_rewind_dir(home.path().join("harness/hs-1.rewind"));
        let cancel = CancelToken::new();
        h.turn(&cancel, "change a").unwrap();
        let carried = h.messages();
        h.end(EXIT_ENDED);

        // Resumed: the earlier turn is listed and rewinds; the note the
        // resume writes is not a turn.
        let p = Arc::new(FakeProvider::new(vec![resp(msg("Hello again."))]));
        let mut later = chat_agent(dir.path(), p.clone(), None, steps.clone());
        later.set_rewind_dir(home.path().join("harness/hs-2.rewind"));
        later.resume_messages(carried).unwrap();
        assert_eq!(
            later
                .load_rewind(&home.path().join("harness/hs-1.rewind"))
                .unwrap(),
            1
        );
        assert_eq!(
            later
                .load_rewind(&home.path().join("harness/none.rewind"))
                .unwrap(),
            0
        );
        later.turn(&cancel, "hello").unwrap();
        assert_eq!(
            later.rewind_turns(),
            ["1. change a - 1 file: a.txt", "2. hello - no file changes"]
        );
        let reqs = p.requests();
        let last = &reqs[0].messages;
        assert!(
            last.iter()
                .any(|m| m.content.starts_with("Note: resumed an earlier session"))
        );
        let report = later.rewind(1, What::Both).unwrap();
        assert_eq!(report.restored, ["a.txt"]);
        assert_eq!(report.turns, 2);
        assert_eq!(
            fs::read_to_string(dir.path().join("a.txt")).unwrap(),
            "old line\n"
        );
        assert_eq!(later.messages().len(), 1, "only the system prompt is left");
        assert!(later.rewind_turns().is_empty());
    }

    #[test]
    fn chat_step_budget_is_per_turn_and_a_stopped_turn_can_go_on() {
        let _serial = crate::test_helpers::serial();
        let dir = chat_dir();
        let mut script: Vec<hive_provider::Response> = (0..8).map(|_| resp(tool("true"))).collect();
        script.push(resp(msg("second turn done")));
        script.extend((0..3).map(|_| resp(tool("true"))));
        script.push(resp(msg("third turn done")));
        let p = Arc::new(FakeProvider::new(script));
        let steps = Arc::new(Mutex::new(Vec::new()));
        let mut h = chat_agent(dir.path(), p.clone(), None, steps.clone());
        h.cfg.max_steps = 8;
        let cancel = CancelToken::new();
        let first = h.turn(&cancel, "run true forever").unwrap();
        assert!(
            matches!(&first, Turn::Stopped { status, error }
                if status == EXIT_STEP_LIMIT && error.contains("say continue")),
            "{first:?}"
        );
        assert!(!h.is_ended(), "a budget stop does not end the session");
        assert!(
            steps
                .lock()
                .unwrap()
                .iter()
                .any(|s| s.kind == StepKind::Note && s.content.starts_with("turn stopped: ")),
        );
        // The next turn gets a fresh budget of its own.
        let second = h.turn(&cancel, "continue").unwrap();
        assert!(
            matches!(&second, Turn::Reply(t) if t == "second turn done"),
            "{second:?}"
        );
        let third = h.turn(&cancel, "and again").unwrap();
        assert!(
            matches!(&third, Turn::Reply(t) if t == "third turn done"),
            "{third:?}"
        );
        assert_eq!(p.requests().len(), 13);
        let got = h.end(EXIT_ENDED);
        assert_eq!(got.calls, 13);
    }

    #[test]
    fn chat_shows_edits_writes_and_landing_commands_to_the_user() {
        let _serial = crate::test_helpers::serial();
        let dir = chat_dir();
        let p = Arc::new(FakeProvider::new(vec![
            resp(calls(&[(
                "e1",
                "edit",
                json!({"path":"a.txt","search":"old line","replace":"new line"}),
            )])),
            resp(calls(&[(
                "w1",
                "write",
                json!({"path":"b.txt","content":"made\n"}),
            )])),
            resp(tool("git add a.txt")),
            resp(tool("git push origin main")),
            resp(tool("cat a.txt")),
            resp(msg("done")),
        ]));
        let ui = Arc::new(Mutex::new(ScriptUi {
            approvals: vec![false, true, true, false],
            ..ScriptUi::default()
        }));
        let steps = Arc::new(Mutex::new(Vec::new()));
        let mut h = chat_agent(dir.path(), p.clone(), Some(ui.clone()), steps.clone());
        let cancel = CancelToken::new();
        let turn = h.turn(&cancel, "change a.txt").unwrap();
        assert!(matches!(&turn, Turn::Reply(t) if t == "done"), "{turn:?}");
        let replies: BTreeMap<String, String> = tool_replies(&h).into_iter().collect();
        assert!(
            replies["e1"].contains("edit: declined by the user: not that"),
            "{}",
            replies["e1"]
        );
        assert_eq!(
            fs::read_to_string(dir.path().join("a.txt")).unwrap(),
            "old line\n"
        );
        assert!(replies["w1"].contains("wrote b.txt"), "{}", replies["w1"]);
        let seen = ui.lock().unwrap().seen.clone();
        assert_eq!(seen.len(), 4, "{seen:?}");
        assert_eq!(seen[0].tool, "edit");
        assert_eq!(seen[0].summary, "a.txt");
        assert!(
            seen[0].detail.contains("- old line\n+ new line"),
            "{}",
            seen[0].detail
        );
        assert_eq!(seen[1].tool, "write");
        assert!(
            seen[1].reason.starts_with("creates b.txt"),
            "{}",
            seen[1].reason
        );
        assert_eq!(seen[2].summary, "git add a.txt");
        assert!(
            seen[2].reason.contains("changes the index"),
            "{}",
            seen[2].reason
        );
        assert_eq!(seen[3].summary, "git push origin main");
        assert!(
            seen[3].reason.starts_with("crosses the job policy line"),
            "{}",
            seen[3].reason
        );
        let push_reply = h
            .messages()
            .iter()
            .filter(|m| m.role == Role::Tool)
            .map(|m| m.content.clone())
            .find(|c| c.contains("git push") || c.contains("declined by the user: not that"))
            .unwrap_or_default();
        assert!(push_reply.contains("declined by the user"), "{push_reply}");
        // Plain reads go through without a word to the user.
        assert!(seen.iter().all(|r| r.summary != "cat a.txt"));
        assert!(
            steps
                .lock()
                .unwrap()
                .iter()
                .filter(|s| s.kind == StepKind::Note && s.content.contains("declined by the user"))
                .count()
                == 2
        );
    }

    #[test]
    fn chat_without_a_ui_still_refuses_policy_commands() {
        let _serial = crate::test_helpers::serial();
        let dir = chat_dir();
        let p = Arc::new(FakeProvider::new(vec![
            resp(tool("git push origin main")),
            resp(msg("could not")),
        ]));
        let steps = Arc::new(Mutex::new(Vec::new()));
        let mut h = chat_agent(dir.path(), p.clone(), None, steps);
        let cancel = CancelToken::new();
        h.turn(&cancel, "push it").unwrap();
        let reply = tool_replies(&h).remove(0).1;
        assert!(reply.contains("refused by policy"), "{reply}");
    }

    fn rules(specs: &[(bool, &str)]) -> Rules {
        let mut out = Rules::new();
        for (allow, spec) in specs {
            out.push(Rule::parse(*allow, spec, permissions::Source::Flag).unwrap());
        }
        out
    }

    #[test]
    fn background_commands_run_on_under_the_process_tool_and_end_with_the_run() {
        let _serial = crate::test_helpers::serial();
        let dir = tempfile::tempdir().unwrap();
        let server =
            "echo ready; i=0; while [ $i -lt 300 ]; do sleep 1; i=$((i+1)); echo tick $i; done";
        let p = Arc::new(FakeProvider::new(vec![
            // Quick enough to end within the wait: comes back whole.
            resp(calls(&[(
                "c1",
                "bash",
                json!({"command": "echo fast; exit 4", "background": true, "wait": 10}),
            )])),
            // A server: stays in the background.
            resp(calls(&[(
                "c2",
                "bash",
                json!({"command": server, "background": true, "wait": 1}),
            )])),
            // A plain command runs beside it; the sweep leaves it alone.
            resp(calls(&[("c3", "bash", json!({"command": "echo beside"}))])),
            resp(calls(&[("c4", "process", json!({"action": "list"}))])),
            resp(calls(&[(
                "c5",
                "process",
                json!({"action": "wait", "id": "bg-2", "seconds": 2}),
            )])),
            resp(calls(&[(
                "c6",
                "process",
                json!({"action": "output", "id": "bg-2"}),
            )])),
            resp(calls(&[(
                "c7",
                "process",
                json!({"action": "output", "id": "bg-9"}),
            )])),
            resp(calls(&[("c8", "process", json!({"action": "dance"}))])),
            // One more left running when the run ends.
            resp(calls(&[(
                "c9",
                "bash",
                json!({"command": "sleep 300", "background": true, "wait": 0}),
            )])),
            resp(calls(&[(
                "c10",
                "process",
                json!({"action": "stop", "id": "bg-2"}),
            )])),
            resp(msg("SUMMARY: done")),
        ]));
        let mut h = local_agent(dir.path(), p);
        assert!(h.offers_background());
        let tools = h.tools();
        let bash = tools.iter().find(|t| t.name == "bash").unwrap();
        assert!(bash.parameters["properties"]["background"].is_object());
        assert!(bash.description.contains("background:true"));
        assert!(tools.iter().any(|t| t.name == PROCESS_TOOL));
        let got = h.run().unwrap();
        assert_eq!(got.exit_status, EXIT_SUBMITTED, "{}", got.error);
        let replies = tool_replies(&h);
        let by_id = |id: &str| -> String {
            replies
                .iter()
                .find(|(i, _)| i == id)
                .map(|(_, t)| t.clone())
                .unwrap_or_else(|| panic!("no reply {id}: {replies:?}"))
        };
        let fast = by_id("c1");
        assert!(fast.contains("<returncode>4</returncode>"), "{fast}");
        assert!(
            fast.contains("fast\n[bg-1 ended on its own with exit 4 after"),
            "{fast}"
        );
        let started = by_id("c2");
        assert!(
            started.contains("[bg-2 is running in the background (pid "),
            "{started}"
        );
        assert!(started.contains("ready"), "{started}");
        assert!(by_id("c3").contains("beside"), "{}", by_id("c3"));
        let list = by_id("c4");
        assert!(list.contains("bg-2 running for"), "{list}");
        assert!(!list.contains("bg-1"), "{list}");
        let waited = by_id("c5");
        assert!(
            waited.contains("still running after waiting 2s"),
            "{waited}"
        );
        assert!(waited.contains("tick"), "{waited}");
        let output = by_id("c6");
        assert!(output.contains("[bg-2 `echo ready;"), "{output}");
        assert!(output.contains("running for"), "{output}");
        let unknown = by_id("c7");
        assert!(
            unknown.contains("bg-9: no such background process; the list has bg-2"),
            "{unknown}"
        );
        assert!(
            by_id("c8").contains("unknown action dance"),
            "{}",
            by_id("c8")
        );
        let stopped = by_id("c10");
        assert!(stopped.contains("[bg-2 `echo ready;"), "{stopped}");
        assert!(stopped.contains("stopped after"), "{stopped}");
        let steps = h.trajectory().steps;
        assert!(
            steps
                .iter()
                .any(|s| s.kind == StepKind::Command && s.command == format!("{server} &")),
            "the background start is a command step marked &"
        );
        assert!(
            steps
                .iter()
                .any(|s| s.kind == StepKind::Process && s.command == "wait bg-2 2s")
        );
        let note = steps
            .iter()
            .find(|s| {
                s.kind == StepKind::Note && s.content.starts_with("stopped 1 background process")
            })
            .expect("the run end stops what is left");
        assert!(note.content.contains("bg-3 pid"), "{}", note.content);
        assert!(note.content.contains("sleep 300"), "{}", note.content);
        assert!(h.procs().is_empty());
    }

    #[test]
    fn process_notify_hands_a_background_run_to_the_conversation_or_says_why_not() {
        let _serial = crate::test_helpers::serial();
        let dir = chat_dir();
        let long = "echo started; sleep 300";
        let p = Arc::new(FakeProvider::new(vec![
            // Turn 1: a long run handed over, a finished one (nothing to
            // keep), an unknown id, and a notify without an id.
            resp(calls(&[(
                "c1",
                "bash",
                json!({"command": long, "background": true, "wait": 1}),
            )])),
            resp(calls(&[(
                "c2",
                "bash",
                json!({"command": "echo quick; exit 3", "background": true, "wait": 0}),
            )])),
            // The wait ends when bg-2 does; its bound only has to outlast a
            // `sh` start on a loaded host (the daily verify runs eight test
            // processes beside the daemon's builds), or bg-2 is still
            // running at c5 and is kept instead of read out.
            resp(calls(&[(
                "c3",
                "process",
                json!({"action": "wait", "id": "bg-2", "seconds": 120}),
            )])),
            resp(calls(&[(
                "c4",
                "process",
                json!({"action": "notify", "id": "bg-1"}),
            )])),
            resp(calls(&[(
                "c5",
                "process",
                json!({"action": "notify", "id": "bg-2"}),
            )])),
            resp(calls(&[(
                "c6",
                "process",
                json!({"action": "notify", "id": "bg-1"}),
            )])),
            resp(calls(&[("c7", "process", json!({"action": "notify"}))])),
            resp(calls(&[("c8", "process", json!({"action": "list"}))])),
            resp(msg("handed over")),
        ]));
        let ui = Arc::new(Mutex::new(ScriptUi {
            keeps: true,
            ..ScriptUi::default()
        }));
        let steps = Arc::new(Mutex::new(Vec::new()));
        let mut h = chat_agent(dir.path(), p.clone(), Some(ui.clone()), steps.clone());
        let tools = h.tools();
        let process = tools.iter().find(|t| t.name == PROCESS_TOOL).unwrap();
        assert!(
            process.description.contains("notify hands a long run"),
            "{}",
            process.description
        );
        assert!(
            process.parameters["properties"]["action"]["enum"]
                .as_array()
                .unwrap()
                .iter()
                .any(|v| v == "notify")
        );
        let cancel = CancelToken::new();
        let turn = h.turn(&cancel, "run the soak").unwrap();
        assert!(
            matches!(&turn, Turn::Reply(t) if t == "handed over"),
            "{turn:?}"
        );
        let replies: BTreeMap<String, String> = tool_replies(&h).into_iter().collect();
        let kept = &replies["c4"];
        assert!(
            kept.contains("[bg-1 `echo started; sleep 300` now runs past this turn]"),
            "{kept}"
        );
        let ended = &replies["c5"];
        assert!(
            ended.contains("[bg-2 `echo quick; exit 3`: had already ended with exit 3 after"),
            "{ended}"
        );
        assert!(
            ended.contains("nothing to notify, removed from the list"),
            "{ended}"
        );
        let gone = &replies["c6"];
        assert!(
            gone.contains("bg-1: no such background process"),
            "a kept process leaves the session's list: {gone}"
        );
        assert!(
            replies["c7"].contains("action notify needs the id bash returned (bg-1)"),
            "{}",
            replies["c7"]
        );
        assert!(
            replies["c8"].contains("no background processes"),
            "{}",
            replies["c8"]
        );
        {
            let mut ui = ui.lock().unwrap();
            assert_eq!(ui.kept.len(), 1);
            let m = &mut ui.kept[0];
            assert_eq!(m.id, "bg-1");
            assert!(m.running(), "the kept process is still alive");
            assert!(m.stop());
        }
        assert!(h.procs().is_empty());
        let notify_step = steps
            .lock()
            .unwrap()
            .iter()
            .find(|s| s.kind == StepKind::Process && s.command == "notify bg-1")
            .is_some();
        assert!(notify_step, "the hand-over is a process step");

        // A Ui that keeps nothing (a terminal chat) gives the process back:
        // it stays in the list and the model is told.
        let p = Arc::new(FakeProvider::new(vec![
            resp(calls(&[(
                "c1",
                "bash",
                json!({"command": long, "background": true, "wait": 0}),
            )])),
            resp(calls(&[(
                "c2",
                "process",
                json!({"action": "notify", "id": "bg-1"}),
            )])),
            resp(calls(&[("c3", "process", json!({"action": "list"}))])),
            resp(msg("kept here")),
        ]));
        let ui = Arc::new(Mutex::new(ScriptUi::default()));
        let steps = Arc::new(Mutex::new(Vec::new()));
        let mut h = chat_agent(dir.path(), p, Some(ui.clone()), steps);
        let turn = h.turn(&cancel, "run the soak").unwrap();
        assert!(
            matches!(&turn, Turn::Reply(t) if t == "kept here"),
            "{turn:?}"
        );
        let replies: BTreeMap<String, String> = tool_replies(&h).into_iter().collect();
        assert!(
            replies["c2"].contains("[bg-1: this script keeps nothing]"),
            "{}",
            replies["c2"]
        );
        assert!(
            replies["c3"].contains("bg-1 running for"),
            "{}",
            replies["c3"]
        );
        assert!(ui.lock().unwrap().kept.is_empty());
        assert_eq!(h.procs().len(), 1);
        h.end("done");
        assert!(
            h.procs().is_empty(),
            "the session end stops what was kept here"
        );

        // No Ui at all (a job's run): notify says what to do instead.
        let p = Arc::new(FakeProvider::new(vec![
            resp(calls(&[(
                "c1",
                "bash",
                json!({"command": long, "background": true, "wait": 0}),
            )])),
            resp(calls(&[(
                "c2",
                "process",
                json!({"action": "notify", "id": "bg-1"}),
            )])),
            resp(msg("SUMMARY: done")),
        ]));
        let mut h = local_agent(dir.path(), p);
        let got = h.run().unwrap();
        assert_eq!(got.exit_status, EXIT_SUBMITTED, "{}", got.error);
        let replies: BTreeMap<String, String> = tool_replies(&h).into_iter().collect();
        assert!(
            replies["c2"]
                .contains("[bg-1: nothing here outlives the turn to keep it; use wait (up to "),
            "{}",
            replies["c2"]
        );
        assert!(h.procs().is_empty());
    }

    #[test]
    fn background_is_withheld_from_read_only_runs_and_fake_environments() {
        let _serial = crate::test_helpers::serial();
        let dir = tempfile::tempdir().unwrap();
        let p = Arc::new(FakeProvider::new(vec![
            resp(calls(&[(
                "c1",
                "bash",
                json!({"command": "sleep 5", "background": true}),
            )])),
            resp(msg("SUMMARY: done")),
        ]));
        let mut h = local_agent(dir.path(), p);
        h.cfg.read_only = true;
        assert!(!h.offers_background());
        assert!(!h.tools().iter().any(|t| t.name == PROCESS_TOOL));
        assert!(
            h.tools()
                .iter()
                .find(|t| t.name == "bash")
                .unwrap()
                .parameters["properties"]["background"]
                .is_null()
        );
        h.run().unwrap();
        let reply = tool_replies(&h).remove(0).1;
        assert!(
            reply.contains("read-only run runs its commands to completion"),
            "{reply}"
        );

        let env = Arc::new(Mutex::new(FakeEnv::default()));
        let p = Arc::new(FakeProvider::new(vec![
            resp(calls(&[(
                "c1",
                "bash",
                json!({"command": "sleep 5", "background": true}),
            )])),
            resp(calls(&[("c2", "process", json!({"action": "list"}))])),
            resp(msg("SUMMARY: done")),
        ]));
        let mut h = new(
            Box::new(SharedFakeProvider(p)),
            Box::new(env.clone()),
            base_config(),
            Vec::new(),
        );
        assert!(!h.offers_background());
        h.run().unwrap();
        let replies = tool_replies(&h);
        assert!(
            replies[0].1.contains("background is not offered"),
            "{}",
            replies[0].1
        );
        assert!(
            replies[1].1.contains("unknown tool process"),
            "{}",
            replies[1].1
        );
        assert!(env.lock().unwrap().commands.is_empty());
    }

    #[test]
    fn memory_tool_remembers_forgets_and_lists_in_the_home_files() {
        let _serial = crate::test_helpers::serial();
        let dir = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        let p = Arc::new(FakeProvider::new(vec![
            resp(calls(&[(
                "c1",
                "memory",
                json!({"action": "remember", "text": "tests need cargo test -p app"}),
            )])),
            resp(calls(&[(
                "c2",
                "memory",
                json!({"action": "remember", "text": "prefers tabs"}),
            )])),
            resp(calls(&[("c3", "memory", json!({"action": "list"}))])),
            resp(calls(&[(
                "c4",
                "memory",
                json!({"action": "forget", "text": "tabs"}),
            )])),
            resp(calls(&[(
                "c5",
                "memory",
                json!({"action": "forget", "text": "nothing like this"}),
            )])),
            resp(calls(&[("c6", "memory", json!({"action": "dance"}))])),
            // A rule can refuse one scope.
            resp(calls(&[(
                "c7",
                "memory",
                json!({"action": "remember", "scope": "user", "text": "secret"}),
            )])),
            resp(msg("SUMMARY: done")),
        ]));
        let mut h = local_agent(dir.path(), p.clone());
        h.set_memory(Memory::new(home.path().to_str().unwrap(), "acme-app"));
        h.set_permissions(rules(&[(false, "memory(user)")]));
        assert!(h.offers_memory());
        assert!(h.tools().iter().any(|t| t.name == MEMORY_TOOL));
        assert!(
            h.environment()
                .iter()
                .any(|l| l.starts_with("memory: 0 for the project"))
        );
        let got = h.run().unwrap();
        assert_eq!(got.exit_status, EXIT_SUBMITTED, "{}", got.error);
        let replies = tool_replies(&h);
        let by_id = |id: &str| -> String {
            replies
                .iter()
                .find(|(i, _)| i == id)
                .map(|(_, t)| t.clone())
                .unwrap_or_else(|| panic!("no reply {id}: {replies:?}"))
        };
        // The path is absolute, or shortened to `~/...` when the home lives
        // under $HOME (the runner's TMPDIR does).
        assert!(
            by_id("c1").contains("remembered for the project (1 memory in /")
                || by_id("c1").contains("remembered for the project (1 memory in ~/"),
            "{}",
            by_id("c1")
        );
        assert!(
            by_id("c1").contains("/memory/acme-app.md)"),
            "{}",
            by_id("c1")
        );
        assert!(
            by_id("c2").contains("remembered for the project (2 memories in"),
            "{}",
            by_id("c2")
        );
        let list = by_id("c3");
        assert!(
            list.contains("project memory (") && list.contains("2 memories"),
            "{list}"
        );
        assert!(list.contains("] tests need cargo test -p app"), "{list}");
        assert!(list.contains("] prefers tabs"), "{list}");
        assert!(
            list.contains("user memory (") && list.contains("nothing yet"),
            "{list}"
        );
        assert!(
            by_id("c4").contains("forgotten from the project (1 memory left"),
            "{}",
            by_id("c4")
        );
        assert!(
            by_id("c5").contains("nothing remembered contains"),
            "{}",
            by_id("c5")
        );
        assert!(by_id("c6").contains("unknown action"), "{}", by_id("c6"));
        assert!(
            by_id("c7").contains("refused by permission rule `deny memory(user)`"),
            "{}",
            by_id("c7")
        );
        let project = fs::read_to_string(home.path().join("memory/acme-app.md")).unwrap();
        assert!(project.starts_with("# Memory for acme-app\n"), "{project}");
        assert!(
            project.contains("] tests need cargo test -p app\n"),
            "{project}"
        );
        assert!(!project.contains("tabs"), "{project}");
        assert!(
            !home.path().join("memory/user.md").exists(),
            "the denied call wrote nothing"
        );
        let steps = h.trajectory().steps;
        assert_eq!(
            steps.iter().filter(|s| s.kind == StepKind::Memory).count(),
            5,
            "a memory step per run action; the denied one and the bad one leave none"
        );
        assert!(
            steps.iter().any(
                |s| s.kind == StepKind::Memory && s.command == "remember project: prefers tabs"
            )
        );
        assert_eq!(
            h.memory()
                .unwrap()
                .entries(crate::memory::Scope::Project)
                .len(),
            1
        );
    }

    #[test]
    fn memory_is_withheld_from_read_only_runs_and_agents_without_one() {
        let _serial = crate::test_helpers::serial();
        let dir = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        let p = Arc::new(FakeProvider::new(vec![
            resp(calls(&[(
                "c1",
                "memory",
                json!({"action": "remember", "text": "x"}),
            )])),
            resp(msg("SUMMARY: done")),
        ]));
        let mut h = local_agent(dir.path(), p);
        h.set_memory(Memory::new(home.path().to_str().unwrap(), "acme-app"));
        h.cfg.read_only = true;
        assert!(!h.offers_memory());
        assert!(!h.tools().iter().any(|t| t.name == MEMORY_TOOL));
        h.run().unwrap();
        let reply = tool_replies(&h).remove(0).1;
        assert!(reply.contains("unknown tool memory"), "{reply}");
        assert!(!home.path().join("memory").exists());
        // /memory still works on the side: the files are the session's.
        assert!(h.memory().is_some());

        let p = Arc::new(FakeProvider::new(vec![
            resp(calls(&[("c1", "memory", json!({"action": "list"}))])),
            resp(msg("SUMMARY: done")),
        ]));
        let mut h = new(
            Box::new(SharedFakeProvider(p)),
            Box::new(Arc::new(Mutex::new(FakeEnv::default()))),
            base_config(),
            Vec::new(),
        );
        assert!(!h.offers_memory());
        assert!(h.environment().iter().any(|l| l == "memory: off"));
        h.run().unwrap();
        let reply = tool_replies(&h).remove(0).1;
        assert!(reply.contains("unknown tool memory"), "{reply}");
    }

    /// The board the task tool's tests file on: a store in a temp home
    /// with one project, `demo`.
    fn task_store() -> (tempfile::TempDir, hive_store::Store) {
        hive_testutil::neutralize_runner_environment();
        let home = tempfile::tempdir().unwrap();
        let s = hive_store::Store::open(hive_store::Options {
            home: home.path().display().to_string(),
            create: true,
            now: "2026-11-01T12:00:00Z".into(),
            ..hive_store::Options::default()
        })
        .unwrap();
        s.conn()
            .unwrap()
            .execute(
                "INSERT INTO projects (slug, name, path, added_at) VALUES ('demo', 'Demo', ?, ?)",
                rusqlite::params![home.path().join("demo").display().to_string(), s.now()],
            )
            .unwrap();
        (home, s)
    }

    #[test]
    fn outcome_checks_are_optional_and_return_owner_corrections() {
        let _serial = crate::test_helpers::serial();
        let (home, s) = task_store();
        let row = s
            .chat_create(&hive_store::Conversation {
                id: "chat-outcome".into(),
                project: "demo".into(),
                status: "idle".into(),
                title: "Rename button".into(),
                ..Default::default()
            })
            .unwrap();
        s.chat_add_message(&row.id, "user", "Rename Send", &Value::Null)
            .unwrap();
        let task = s.chat_get(&row.id).unwrap().unwrap().task_id;
        let correction = "The button reads Submit";
        hive_tasks::outcomes::change(&s, "demo", &task, 0, "edit", &[correction.into()]).unwrap();
        let items = json!([{"text":"Update copy", "status":"doing"}]);
        let p = Arc::new(FakeProvider::new(vec![
            resp(calls(&[(
                "draft",
                "plan",
                json!({"items":items, "checks":["The button reads Send now"]}),
            )])),
            resp(calls(&[("progress", "plan", json!({"items":items}))])),
            resp(msg("SUMMARY: done")),
        ]));
        let mut h = local_agent(home.path(), p);
        let plan = |h: &Agent| {
            h.tools()
                .into_iter()
                .find(|t| t.name == "plan")
                .unwrap()
                .parameters
        };
        assert!(plan(&h)["properties"].get("checks").is_none());
        h.outcome_task = Some((s.clone(), task.clone()));
        assert_eq!(plan(&h)["properties"]["checks"]["items"]["type"], "string");
        assert_eq!(plan(&h)["required"], json!(["items"]));
        h.run().unwrap();
        let replies = tool_replies(&h);
        assert!(replies[0].1.contains(correction), "{replies:?}");
        assert!(!replies[0].1.contains("Send now"));
        assert!(!replies[1].1.contains(correction));
        assert_eq!(
            hive_tasks::outcomes::checks(&s, &task).unwrap(),
            [correction]
        );
    }

    #[test]
    fn task_tool_files_on_the_board_under_the_runs_name_and_origin() {
        let _serial = crate::test_helpers::serial();
        let dir = tempfile::tempdir().unwrap();
        let (_home, s) = task_store();
        let p = Arc::new(FakeProvider::new(vec![
            resp(calls(&[(
                "c1",
                "task",
                json!({"action": "create", "title": "Ship the composer", "brief": "A composer with a route; the hub tests prove it."}),
            )])),
            // The same title again is the twin, not a second task.
            resp(calls(&[(
                "c2",
                "task",
                json!({"action": "create", "title": "ship the composer", "brief": "again"}),
            )])),
            // No brief: an agent's task says why.
            resp(calls(&[(
                "c3",
                "task",
                json!({"action": "create", "title": "Something else"}),
            )])),
            resp(calls(&[("c4", "task", json!({"action": "list"}))])),
            resp(calls(&[(
                "c5",
                "task",
                json!({"action": "show", "id": "TASK-001"}),
            )])),
            resp(calls(&[("c6", "task", json!({"action": "dance"}))])),
            resp(msg("SUMMARY: done")),
        ]));
        let mut h = local_agent(dir.path(), p);
        h.set_tasks(TaskDesk::new(
            s.clone(),
            "scout",
            hive_tasks::Origin::Conversation("chat-9".into()),
            "demo",
        ));
        assert!(h.offers_tasks());
        assert!(h.tools().iter().any(|t| t.name == TASK_TOOL));
        let got = h.run().unwrap();
        assert_eq!(got.exit_status, EXIT_SUBMITTED, "{}", got.error);
        let replies = tool_replies(&h);
        let by_id = |id: &str| -> String {
            replies
                .iter()
                .find(|(i, _)| i == id)
                .map(|(_, t)| t.clone())
                .unwrap_or_else(|| panic!("no reply {id}: {replies:?}"))
        };
        assert!(by_id("c1").contains("TASK-001"), "{}", by_id("c1"));
        assert!(
            by_id("c2").contains("Already a task: TASK-001"),
            "{}",
            by_id("c2")
        );
        assert!(by_id("c3").contains("needs a brief"), "{}", by_id("c3"));
        assert!(
            by_id("c4").contains("TASK-001") && by_id("c4").contains("Ship the composer"),
            "{}",
            by_id("c4")
        );
        assert!(
            by_id("c5").contains("scout") && by_id("c5").contains("chat:chat-9"),
            "{}",
            by_id("c5")
        );
        assert!(by_id("c6").contains("unknown action"), "{}", by_id("c6"));
        let tasks = hive_tasks::list(&s, "demo", "").unwrap();
        assert_eq!(tasks.len(), 1, "{tasks:?}");
        assert_eq!(tasks[0].created_by, "scout");
        assert_eq!(tasks[0].origin, "chat:chat-9");
        let steps = h.trajectory().steps;
        assert_eq!(
            steps.iter().filter(|s| s.kind == StepKind::Task).count(),
            5,
            "a task step per well-formed call; the malformed one leaves none"
        );
        assert!(
            steps
                .iter()
                .any(|s| s.kind == StepKind::Task && s.command == "create: Ship the composer")
        );
    }

    #[test]
    fn task_tool_is_withheld_from_helpers_and_files_nothing_read_only() {
        let _serial = crate::test_helpers::serial();
        let dir = tempfile::tempdir().unwrap();
        let (_home, s) = task_store();
        let desk = TaskDesk::new(
            s.clone(),
            "scout",
            hive_tasks::Origin::Job("job-1".into()),
            "demo",
        );
        let create = json!({"action": "create", "title": "Ship it", "brief": "why"});
        // Read-only: list and show answer, create is refused before the board.
        let p = Arc::new(FakeProvider::new(vec![
            resp(calls(&[("c1", "task", create.clone())])),
            resp(calls(&[("c2", "task", json!({"action": "list"}))])),
            resp(msg("SUMMARY: done")),
        ]));
        let mut h = local_agent(dir.path(), p);
        h.set_tasks(desk.clone());
        h.cfg.read_only = true;
        assert!(h.offers_tasks());
        h.run().unwrap();
        let replies = tool_replies(&h);
        assert!(
            replies[0].1.contains("read-only run files nothing"),
            "{}",
            replies[0].1
        );
        assert!(replies[1].1.contains("No tasks in"), "{}", replies[1].1);
        assert!(hive_tasks::list(&s, "demo", "").unwrap().is_empty());

        // A helper has no desk: its parent files.
        let p = Arc::new(FakeProvider::new(vec![
            resp(calls(&[("c1", "task", create)])),
            resp(msg("SUMMARY: done")),
        ]));
        let mut h = local_agent(dir.path(), p);
        h.set_tasks(desk);
        h.cfg.depth = 1;
        assert!(!h.offers_tasks());
        assert!(!h.tools().iter().any(|t| t.name == TASK_TOOL));
        h.run().unwrap();
        let reply = tool_replies(&h).remove(0).1;
        assert!(reply.contains("unknown tool task"), "{reply}");
        assert!(hive_tasks::list(&s, "demo", "").unwrap().is_empty());
    }

    #[test]
    fn web_search_tool_answers_with_numbered_results_and_runs_in_a_batch() {
        use crate::search::test_support::{ddg_page, http, serve};
        let _serial = crate::test_helpers::serial();
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("a.txt"), "alpha\n").unwrap();
        let page = ddg_page(
            &[
                (
                    "read_to_string in std::fs - Rust",
                    "https://doc.rust-lang.org/std/fs/fn.read_to_string.html",
                    "Reads the entire contents of a file into a string.",
                ),
                (
                    "std::fs - Rust",
                    "https://doc.rust-lang.org/std/fs/",
                    "File system.",
                ),
            ],
            true,
        );
        let (base, seen) = serve(vec![
            http("200 OK", "text/html", &page),
            http("200 OK", "text/html", &ddg_page(&[], false)),
            http("200 OK", "text/html", &page),
        ]);
        let p = Arc::new(FakeProvider::new(vec![
            // A lone search, then a search batched beside a read, then one
            // the engine answers with nothing, then bad arguments.
            resp(calls(&[(
                "s1",
                "web_search",
                json!({"query": "  rust read_to_string\n  ", "count": 2}),
            )])),
            resp(calls(&[
                ("r1", "read", json!({"path": "a.txt"})),
                ("s2", "web_search", json!({"query": "nothing here"})),
            ])),
            resp(calls(&[("s3", "web_search", json!({"query": "rust fs"}))])),
            resp(calls(&[("s4", "web_search", json!({"query": "   "}))])),
            resp(msg("SUMMARY: done")),
        ]));
        let mut h = local_agent(dir.path(), p);
        assert!(!h.offers_web_search());
        assert!(h.environment().iter().any(|l| l == "web search: off"));
        h.set_web_search(WebSearch::duckduckgo(&format!("{base}/html/")));
        assert!(h.offers_web_search());
        assert!(
            h.environment()
                .iter()
                .any(|l| l == "web search: duckduckgo")
        );
        assert!(h.tools().iter().any(|t| t.name == WEB_SEARCH_TOOL));
        let got = h.run().unwrap();
        assert_eq!(got.exit_status, EXIT_SUBMITTED, "{got:?}");
        assert_eq!(got.steps, 4, "bad arguments never become a step");
        let replies = tool_replies(&h);
        let ids: Vec<&str> = replies.iter().map(|(id, _)| id.as_str()).collect();
        assert_eq!(ids, ["s1", "r1", "s2", "s3", "s4"]);
        let by_id: BTreeMap<String, String> = replies.into_iter().collect();
        assert!(
            by_id["s1"].contains(
                "2 results for \"rust read_to_string\" from duckduckgo:\n\n1. read_to_string in std::fs - Rust\n   https://doc.rust-lang.org/std/fs/fn.read_to_string.html\n   Reads the entire contents of a file into a string.\n\n2. std::fs - Rust\n   https://doc.rust-lang.org/std/fs/\n   File system."
            ),
            "{}",
            by_id["s1"]
        );
        assert!(by_id["r1"].contains("alpha"), "{}", by_id["r1"]);
        assert!(
            by_id["s2"]
                .contains("no results for \"nothing here\" from duckduckgo; try other words"),
            "{}",
            by_id["s2"]
        );
        assert!(
            by_id["s3"].contains("2 results for \"rust fs\" from duckduckgo:"),
            "{}",
            by_id["s3"]
        );
        assert!(
            by_id["s4"].contains("web_search: the query is empty"),
            "{}",
            by_id["s4"]
        );
        let requests = seen.lock().unwrap();
        assert_eq!(requests.len(), 3);
        assert!(
            requests[0].starts_with("GET /html/?q=rust+read_to_string HTTP/1.1"),
            "{}",
            requests[0]
        );
        assert!(
            requests[0].contains("hive-harness/"),
            "a user agent names the harness: {}",
            requests[0]
        );
        // The batched search is announced before the batch answers; its
        // step and observation carry the query.
        let steps = &h.trajectory().steps;
        let kinds: Vec<StepKind> = steps.iter().map(|s| s.kind.clone()).collect();
        let first_batch_obs = kinds
            .iter()
            .enumerate()
            .filter(|(_, k)| **k == StepKind::Observation)
            .nth(1)
            .map(|(i, _)| i)
            .unwrap();
        assert_eq!(
            &kinds[first_batch_obs - 2..first_batch_obs],
            &[StepKind::Read, StepKind::Search],
            "{kinds:?}"
        );
        let searches: Vec<(&str, &str)> = steps
            .iter()
            .filter(|s| s.kind == StepKind::Search)
            .map(|s| (s.content.as_str(), s.command.as_str()))
            .collect();
        assert_eq!(
            searches,
            [
                ("rust read_to_string", "rust read_to_string"),
                ("nothing here", "nothing here"),
                ("rust fs", "rust fs"),
            ]
        );
        assert_eq!(kinds.iter().filter(|k| **k == StepKind::Search).count(), 3);
        let search_obs: Vec<&str> = steps
            .iter()
            .filter(|s| s.kind == StepKind::Observation && s.command == "web_search tool")
            .map(|s| s.content.as_str())
            .collect();
        assert_eq!(search_obs.len(), 3, "{search_obs:?}");
        assert!(
            search_obs[1].starts_with("no results for"),
            "{}",
            search_obs[1]
        );
        // Only the bad arguments make an error step; an empty answer is a
        // plain observation.
        assert_eq!(
            kinds.iter().filter(|k| **k == StepKind::Error).count(),
            1,
            "{kinds:?}"
        );
        assert_eq!(kinds[kinds.len() - 3], StepKind::Error, "{kinds:?}");
    }

    #[test]
    fn web_search_names_engine_failures_and_is_denied_by_rule() {
        use crate::search::test_support::{http, serve};
        let _serial = crate::test_helpers::serial();
        let dir = tempfile::tempdir().unwrap();
        let (base, _seen) = serve(vec![http("503 Service Unavailable", "text/plain", "later")]);
        let p = Arc::new(FakeProvider::new(vec![
            resp(calls(&[("s1", "web_search", json!({"query": "rust"}))])),
            resp(msg("SUMMARY: done")),
        ]));
        let mut h = local_agent(dir.path(), p);
        h.set_web_search(WebSearch::duckduckgo(&format!("{base}/html/")));
        h.run().unwrap();
        let reply = tool_replies(&h).remove(0).1;
        assert!(
            reply.starts_with("<returncode>1</returncode>")
                && reply.contains("web_search: HTTP 503 from duckduckgo: later"),
            "{reply}"
        );
        let kinds: Vec<String> = h.steps.iter().map(|s| s.kind.to_string()).collect();
        assert_eq!(
            kinds,
            vec!["assistant", "search", "observation", "assistant", "exit"],
            "{kinds:?}"
        );

        // A deny rule on the tool withdraws it; one on a query refuses that
        // query alone.
        let p = Arc::new(FakeProvider::new(vec![
            resp(calls(&[("s1", "web_search", json!({"query": "rust"}))])),
            resp(msg("SUMMARY: done")),
        ]));
        let mut h = local_agent(dir.path(), p);
        h.set_web_search(WebSearch::duckduckgo(&format!("{base}/html/")));
        h.set_permissions(rules(&[(false, "web_search")]));
        assert!(!h.tools().iter().any(|t| t.name == WEB_SEARCH_TOOL));
        h.run().unwrap();
        let reply = tool_replies(&h).remove(0).1;
        assert!(
            reply.contains("refused by permission rule `deny web_search`"),
            "{reply}"
        );

        let p = Arc::new(FakeProvider::new(vec![
            resp(calls(&[(
                "s1",
                "web_search",
                json!({"query": "company secrets"}),
            )])),
            resp(msg("SUMMARY: done")),
        ]));
        let mut h = local_agent(dir.path(), p);
        h.set_web_search(WebSearch::duckduckgo(&format!("{base}/html/")));
        h.set_permissions(rules(&[(false, "web_search(company secrets)")]));
        assert!(h.tools().iter().any(|t| t.name == WEB_SEARCH_TOOL));
        h.run().unwrap();
        let reply = tool_replies(&h).remove(0).1;
        assert!(
            reply.contains("refused by permission rule `deny web_search(company secrets)`"),
            "{reply}"
        );
    }

    #[test]
    fn web_search_stays_in_read_only_runs_and_is_unknown_when_off() {
        use crate::search::test_support::{ddg_page, http, serve};
        let _serial = crate::test_helpers::serial();
        let dir = tempfile::tempdir().unwrap();
        let (base, _seen) = serve(vec![http(
            "200 OK",
            "text/html",
            &ddg_page(
                &[("Rust", "https://www.rust-lang.org/", "A language.")],
                false,
            ),
        )]);
        let p = Arc::new(FakeProvider::new(vec![
            resp(calls(&[("s1", "web_search", json!({"query": "rust"}))])),
            resp(msg("SUMMARY: done")),
        ]));
        let mut h = local_agent(dir.path(), p);
        h.cfg.read_only = true;
        h.set_web_search(WebSearch::duckduckgo(&format!("{base}/html/")));
        assert!(
            h.offers_web_search(),
            "reading the web changes nothing here"
        );
        h.run().unwrap();
        let reply = tool_replies(&h).remove(0).1;
        assert!(
            reply.contains("1 result for \"rust\" from duckduckgo:\n\n1. Rust\n   https://www.rust-lang.org/\n   A language."),
            "{reply}"
        );

        let p = Arc::new(FakeProvider::new(vec![
            resp(calls(&[("s1", "web_search", json!({"query": "rust"}))])),
            resp(msg("SUMMARY: done")),
        ]));
        let mut h = new(
            Box::new(SharedFakeProvider(p)),
            Box::new(Arc::new(Mutex::new(FakeEnv::default()))),
            base_config(),
            Vec::new(),
        );
        assert!(!h.offers_web_search());
        h.run().unwrap();
        let reply = tool_replies(&h).remove(0).1;
        assert!(reply.contains("unknown tool web_search"), "{reply}");

        // A subagent searches through its parent's engine.
        let (base, seen) = serve(vec![http(
            "200 OK",
            "text/html",
            &ddg_page(
                &[("Rust", "https://www.rust-lang.org/", "A language.")],
                false,
            ),
        )]);
        let mut cfg = base_config();
        cfg.subagents = true;
        cfg.max_steps = 12;
        let p = Arc::new(FakeProvider::new(vec![
            resp(calls(&[(
                "sub",
                SUBAGENT_TOOL,
                json!({"task": "find the rust site", "max_steps": 5}),
            )])),
            resp(calls(&[("s1", "web_search", json!({"query": "rust"}))])),
            resp(msg("SUMMARY: found it")),
            resp(msg("SUMMARY: done")),
        ]));
        let mut h = new(
            Box::new(SharedFakeProvider(p)),
            Box::new(Arc::new(Mutex::new(FakeEnv::default()))),
            cfg,
            Vec::new(),
        );
        h.set_web_search(WebSearch::duckduckgo(&format!("{base}/html/")));
        h.run().unwrap();
        assert_eq!(seen.lock().unwrap().len(), 1, "the child searched");
        let reply = tool_replies(&h).remove(0).1;
        assert!(reply.contains("found it"), "{reply}");
    }

    #[test]
    fn permission_deny_rules_refuse_calls_and_withdraw_tools() {
        let _serial = crate::test_helpers::serial();
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join(".git")).unwrap();
        fs::write(dir.path().join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
        fs::write(dir.path().join(".env"), "SECRET=1\n").unwrap();
        fs::write(dir.path().join("a.txt"), "old line\n").unwrap();
        let p = Arc::new(FakeProvider::new(vec![
            // A typed call, then the same command as a fenced block.
            resp(tool("rm -rf a.txt")),
            resp(msg("```bash\nrm -rf a.txt\n```")),
            // A write though the tool is withdrawn; a batch of reads with
            // one denied path.
            resp(calls(&[
                ("w1", "write", json!({"path":"b.txt","content":"x\n"})),
                ("r1", "read", json!({"path":".env"})),
                ("r2", "read", json!({"path":"./a.txt"})),
            ])),
            resp(tool("echo fine")),
            resp(msg("SUMMARY: done")),
        ]));
        let steps = Arc::new(Mutex::new(Vec::new()));
        let sink_steps = steps.clone();
        let mut h = local_agent(dir.path(), p.clone());
        h.sinks.push(Box::new(SinkFunc(move |s| {
            sink_steps.lock().unwrap().push(s);
        })));
        h.set_permissions(rules(&[
            (false, "bash(rm *)"),
            (false, "write"),
            (false, "read(.env*)"),
            (true, "bash(rm -rf a.txt)"),
        ]));
        let got = h.run().unwrap();
        assert_eq!(got.exit_status, EXIT_SUBMITTED, "{got:?}");
        assert!(dir.path().join("a.txt").exists(), "the rm never ran");
        assert!(!dir.path().join("b.txt").exists(), "the write never ran");
        let reqs = p.requests();
        assert!(
            !reqs[0].tools.iter().any(|t| t.name == "write"),
            "a tool denied whole is not offered: {:?}",
            reqs[0].tools.iter().map(|t| &t.name).collect::<Vec<_>>()
        );
        assert!(reqs[0].tools.iter().any(|t| t.name == "edit"));
        let all = tool_replies(&h);
        assert!(
            all[0]
                .1
                .contains("refused by permission rule `deny bash(rm *)`"),
            "deny beats allow: {}",
            all[0].1
        );
        assert!(all.last().unwrap().1.contains("fine"), "{all:?}");
        let replies: BTreeMap<String, String> = all.into_iter().collect();
        assert!(
            replies["w1"].contains("refused by permission rule `deny write`"),
            "{}",
            replies["w1"]
        );
        assert!(
            replies["r1"].contains("refused by permission rule `deny read(.env*)`"),
            "{}",
            replies["r1"]
        );
        assert!(replies["r2"].contains("old line"), "{}", replies["r2"]);
        let fenced = h
            .messages()
            .iter()
            .filter(|m| m.role == Role::User)
            .map(|m| m.content.clone())
            .find(|c| c.contains("refused by permission rule"))
            .unwrap_or_default();
        assert!(
            fenced.contains("deny bash(rm *)"),
            "fenced blocks pass the same gate: {fenced}"
        );
        let errors = steps
            .lock()
            .unwrap()
            .iter()
            .filter(|s| s.kind == StepKind::Error && s.content.contains("permission rule"))
            .count();
        assert_eq!(errors, 4, "{:?}", steps.lock().unwrap());
        assert!(
            h.environment()
                .iter()
                .any(|l| l.contains("permissions: deny bash(rm *) (flag); deny write (flag)")),
            "{:?}",
            h.environment()
        );
    }

    #[test]
    fn permission_allow_rules_skip_approval_and_always_adds_a_session_rule() {
        let _serial = crate::test_helpers::serial();
        let dir = chat_dir();
        let p = Arc::new(FakeProvider::new(vec![
            resp(tool("git add a.txt")),
            resp(tool("git commit -m one")),
            resp(tool("git commit --amend --no-edit")),
            resp(calls(&[(
                "e1",
                "edit",
                json!({"path":"a.txt","search":"old line","replace":"new line"}),
            )])),
            resp(calls(&[(
                "e2",
                "edit",
                json!({"path":"a.txt","search":"new line","replace":"newer line"}),
            )])),
            resp(msg("done")),
        ]));
        let ui = Arc::new(Mutex::new(ScriptUi {
            decisions: vec![Approval::Always, Approval::Always],
            ..ScriptUi::default()
        }));
        let steps = Arc::new(Mutex::new(Vec::new()));
        let mut h = chat_agent(dir.path(), p.clone(), Some(ui.clone()), steps.clone());
        h.set_permissions(rules(&[(true, "bash(git add *)")]));
        let cancel = CancelToken::new();
        let turn = h.turn(&cancel, "commit a.txt").unwrap();
        assert!(matches!(&turn, Turn::Reply(t) if t == "done"), "{turn:?}");
        let seen = ui.lock().unwrap().seen.clone();
        let summaries: Vec<&str> = seen.iter().map(|r| r.summary.as_str()).collect();
        assert_eq!(
            summaries,
            vec!["git commit -m one", "a.txt"],
            "the allowed add and the calls covered by `always` ask nobody"
        );
        assert_eq!(seen[0].always, "bash(git commit *)");
        assert_eq!(seen[1].always, "edit");
        assert_eq!(
            fs::read_to_string(dir.path().join("a.txt")).unwrap(),
            "newer line\n"
        );
        let described = h.permissions().describe();
        assert_eq!(
            described,
            vec![
                "allow bash(git add *) (flag)".to_string(),
                "allow bash(git commit *) (session)".to_string(),
                "allow edit (session)".to_string(),
            ]
        );
        assert_eq!(
            steps
                .lock()
                .unwrap()
                .iter()
                .filter(|s| s.kind == StepKind::Note && s.content.starts_with("permission: allow"))
                .count(),
            2
        );
        assert_eq!(h.clear_session_permissions(), 2);
        assert_eq!(h.permissions().len(), 1);
    }

    /// TASK-149 item 13: a session question is answered with one pick -
    /// two to six choices, one of them recommended, which comes first.
    #[test]
    fn question_choices_need_a_pick_and_a_recommended_one() {
        let v = |xs: &[&str]| xs.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert_eq!(
            question_choices(&v(&["a - one", "b - two", "c"]), "B").unwrap(),
            v(&["b - two", "a - one", "c"]),
            "matched by its label, in any case, and put first"
        );
        assert_eq!(
            question_choices(&v(&["a", "b - two"]), "b - two").unwrap(),
            v(&["b - two", "a"])
        );
        for (choices, rec) in [
            (v(&[]), "a"),
            (v(&["only"]), "only"),
            (v(&["1", "2", "3", "4", "5", "6", "7"]), "1"),
        ] {
            let e = question_choices(&choices, rec).unwrap_err();
            assert!(e.contains("give 2 to 6 choices"), "{choices:?}: {e}");
        }
        for rec in ["", "  ", "c"] {
            let e = question_choices(&v(&["a", "b"]), rec).unwrap_err();
            assert!(
                e.contains("`recommended` must name one of the choices"),
                "{rec:?}: {e}"
            );
        }
    }

    #[test]
    fn chat_question_tool_asks_the_user_and_relays_the_answer() {
        let _serial = crate::test_helpers::serial();
        let dir = chat_dir();
        let p = Arc::new(FakeProvider::new(vec![
            resp(calls(&[(
                "q1",
                "question",
                json!({"question":"tabs or spaces?","choices":["tabs - indent with tabs","spaces - indent with four spaces"],"recommended":"Spaces"}),
            )])),
            resp(calls(&[(
                "q2",
                "question",
                json!({"question":"sure?","choices":["yes","no"],"recommended":"yes"}),
            )])),
            resp(calls(&[("q3", "question", json!({"question":""}))])),
            // TASK-149 item 13: no free-text question - choices and a
            // recommended one are required (every other refusal is in
            // question_choices_need_a_pick_and_a_recommended_one).
            resp(calls(&[(
                "q4",
                "question",
                json!({"question":"which name?"}),
            )])),
            resp(msg("spaces then")),
        ]));
        let ui = Arc::new(Mutex::new(ScriptUi {
            answers: vec![Some("spaces".into()), None],
            ..ScriptUi::default()
        }));
        let steps = Arc::new(Mutex::new(Vec::new()));
        let mut h = chat_agent(dir.path(), p.clone(), Some(ui.clone()), steps.clone());
        assert!(h.tool_names().iter().any(|n| n == QUESTION_TOOL));
        let cancel = CancelToken::new();
        let turn = h.turn(&cancel, "format the file").unwrap();
        assert!(
            matches!(&turn, Turn::Reply(t) if t == "spaces then"),
            "{turn:?}"
        );
        let replies: BTreeMap<String, String> = tool_replies(&h).into_iter().collect();
        assert!(
            replies["q1"].contains("The user answered: spaces"),
            "{}",
            replies["q1"]
        );
        assert!(
            replies["q2"].contains("did not answer"),
            "{}",
            replies["q2"]
        );
        assert!(
            replies["q3"].contains("string question"),
            "{}",
            replies["q3"]
        );
        assert!(
            replies["q4"].contains("give 2 to 6 choices") && replies["q4"].contains("recommended"),
            "{}",
            replies["q4"]
        );
        let asked = ui.lock().unwrap().asked.clone();
        assert_eq!(asked.len(), 2, "a refused call never reaches the user");
        assert_eq!(asked[0].0, "tabs or spaces?");
        assert_eq!(
            asked[0].1,
            vec![
                "spaces - indent with four spaces".to_string(),
                "tabs - indent with tabs".to_string()
            ],
            "the recommended choice comes first, matched by its label"
        );
        assert!(
            steps
                .lock()
                .unwrap()
                .iter()
                .any(|s| s.kind == StepKind::Note
                    && s.content == "question: tabs or spaces?\nspaces - indent with four spaces | tabs - indent with tabs"),
        );
        assert!(
            p.requests()[0]
                .tools
                .iter()
                .any(|t| t.name == QUESTION_TOOL),
            "the question tool is offered when a ui is set"
        );
    }

    /// A question whose choices are looks shows one picture per choice: a
    /// file of the session's artifacts folder, which moves with its choice
    /// when the recommended one goes first. Anything else is refused with
    /// how to fix it and never reaches the user, and a session without the
    /// folder is not offered pictures at all.
    #[test]
    fn chat_question_tool_shows_a_picture_per_choice_from_the_artifacts_folder() {
        let _serial = crate::test_helpers::serial();
        let dir = chat_dir();
        let art = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        let png = crate::picture::samples::flat_png(32, 20, [7, 8, 9]);
        fs::create_dir(art.path().join("sub")).unwrap();
        for name in [
            "option-a.png",
            "option-b.PNG",
            "option-c.webp",
            "option-d.jpeg",
            "notes.txt",
            "sub/inner.png",
        ] {
            fs::write(art.path().join(name), &png).unwrap();
        }
        fs::write(other.path().join("elsewhere.png"), &png).unwrap();
        let abs = |p: PathBuf| p.display().to_string();
        let v = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let ask = |id: &'static str, pictures: Value| {
            resp(calls(&[(
                id,
                "question",
                json!({
                    "question": "Which header?",
                    "choices": ["rail - a side rail", "tabs - tabs on top", "plain - as it is"],
                    "recommended": "tabs",
                    "pictures": pictures,
                }),
            )]))
        };
        // The folder by another spelling of its path is the same folder.
        let spelled = fs::canonicalize(art.path()).unwrap().join("option-a.png");
        let p = Arc::new(FakeProvider::new(vec![
            ask("p1", json!([abs(spelled), "option-b.PNG", ""])),
            ask("p2", json!(["option-a.png", "option-b.PNG"])),
            ask("p3", json!(["", "", ""])),
            ask("p4", json!(["sub/inner.png", "", ""])),
            ask("p5", json!(["notes.txt", "", ""])),
            ask("p6", json!(["option-a.png", "missing.png", ""])),
            ask(
                "p7",
                json!([abs(other.path().join("elsewhere.png")), "", ""]),
            ),
            ask("p8", json!("option-a.png")),
            ask("p9", json!([])),
            resp(msg("tabs then")),
        ]));
        let ui = Arc::new(Mutex::new(ScriptUi {
            answers: vec![Some("tabs - tabs on top".into()), Some("plain".into())],
            ..ScriptUi::default()
        }));
        let steps = Arc::new(Mutex::new(Vec::new()));
        let mut h = chat_agent(dir.path(), p.clone(), Some(ui.clone()), steps.clone());
        h.cfg.env = vec![
            "HIVE_ARTIFACTS=/somewhere/earlier".to_string(),
            format!("HIVE_ARTIFACTS={}", art.path().display()),
        ];
        // Seven refusals in a row are this test's subject, not a model
        // that cannot call tools.
        h.cfg.max_format_errors = 20;
        let cancel = CancelToken::new();
        let turn = h.turn(&cancel, "a new header please").unwrap();
        assert!(
            matches!(&turn, Turn::Reply(t) if t == "tabs then"),
            "{turn:?}"
        );
        let replies: BTreeMap<String, String> = tool_replies(&h).into_iter().collect();
        assert!(
            replies["p1"].contains("The user answered: tabs - tabs on top"),
            "{}",
            replies["p1"]
        );
        let folder = art.path().display().to_string();
        for (id, words) in [
            (
                "p2",
                vec![
                    "question: `pictures` needs one entry per choice",
                    "you gave 2 for 3 choices",
                ],
            ),
            (
                "p3",
                vec![
                    "question: every entry of `pictures` is empty",
                    "or leave `pictures` out",
                ],
            ),
            (
                "p4",
                vec![
                    "question: picture \"sub/inner.png\" is not a plain file name",
                    folder.as_str(),
                ],
            ),
            (
                "p5",
                vec![
                    "question: picture \"notes.txt\" is not a PNG, JPEG or WebP file",
                    "save the picture as one of those",
                ],
            ),
            (
                "p6",
                vec![
                    "question: picture \"missing.png\" is not in $HIVE_ARTIFACTS",
                    folder.as_str(),
                    "save it there first",
                ],
            ),
            (
                "p7",
                vec!["elsewhere.png\" is not a plain file name", folder.as_str()],
            ),
            (
                "p8",
                vec!["question: `pictures` must be an array of file names"],
            ),
        ] {
            for word in words {
                assert!(replies[id].contains(word), "{id}: {}", replies[id]);
            }
            assert!(
                replies[id].starts_with("question: "),
                "{id}: {}",
                replies[id]
            );
        }
        assert!(
            replies["p9"].contains("The user answered: plain"),
            "{}",
            replies["p9"]
        );
        let (asked, shown) = {
            let ui = ui.lock().unwrap();
            (ui.asked.clone(), ui.shown.clone())
        };
        assert_eq!(asked.len(), 2, "a refused call never reaches the user");
        assert_eq!(
            asked[0].1,
            v(&[
                "tabs - tabs on top",
                "rail - a side rail",
                "plain - as it is"
            ])
        );
        assert_eq!(
            shown[0],
            v(&["option-b.PNG", "option-a.png", ""]),
            "each picture moves with its choice, as a file name of the folder"
        );
        assert_eq!(shown[1], Vec::<String>::new(), "[] is no pictures");
        // What the model reads and the step say what they always did.
        assert!(steps.lock().unwrap().iter().any(|s| s.kind == StepKind::Note
            && s.content
                == "question: Which header?\ntabs - tabs on top | rail - a side rail | plain - as it is"));
        let offered = |p: &FakeProvider| {
            p.requests()[0]
                .tools
                .iter()
                .find(|t| t.name == QUESTION_TOOL)
                .cloned()
                .expect("the question tool")
        };
        let tool = offered(&p);
        assert!(
            tool.description.ends_with(
                "When the choices are looks (a screen, a layout, a design), show them: save one picture per choice in $HIVE_ARTIFACTS and name them in `pictures`, in the order of `choices`; the user sees them side by side and picks one."
            ),
            "{}",
            tool.description
        );
        assert_eq!(
            tool.parameters["properties"]["pictures"]["description"],
            "one picture per choice, in the order of `choices`: the name of a PNG, JPEG or WebP file in $HIVE_ARTIFACTS that shows what picking that choice gives (\"\" for a choice with nothing to show)"
        );
        assert_eq!(
            tool.parameters["required"],
            json!(["question", "choices", "recommended"])
        );

        // The pair on its own: every kind of picture file, a path into the
        // folder, and the order of the choices.
        assert_eq!(
            question_pictures(
                &v(&[&abs(art.path().join("option-c.webp")), "option-d.jpeg", ""]),
                3,
                Some(art.path())
            )
            .unwrap(),
            v(&["option-c.webp", "option-d.jpeg", ""])
        );
        assert_eq!(
            question_choices_with_pictures(&v(&["a", "b", "c"]), "c", &v(&["1.png", "", "3.png"]))
                .unwrap(),
            (v(&["c", "a", "b"]), v(&["3.png", "1.png", ""]))
        );
        assert_eq!(
            question_choices_with_pictures(&v(&["a", "b"]), "a", &[]).unwrap(),
            (v(&["a", "b"]), Vec::new())
        );
        assert!(
            question_choices_with_pictures(&v(&["a", "b"]), "a", &v(&["1.png"]))
                .unwrap_err()
                .contains("you gave 1 for 2 choices")
        );

        // A session with no artifacts folder (a terminal chat) is not
        // offered pictures, and a call that names some is told to ask in
        // words.
        let p = Arc::new(FakeProvider::new(vec![
            ask("n1", json!(["option-a.png", "option-b.PNG", ""])),
            resp(msg("in words then")),
        ]));
        let ui = Arc::new(Mutex::new(ScriptUi::default()));
        let mut h = chat_agent(dir.path(), p.clone(), Some(ui.clone()), steps.clone());
        h.cfg.env = vec!["HIVE_ARTIFACTS=relative".to_string()];
        let turn = h.turn(&cancel, "a new header please").unwrap();
        assert!(
            matches!(&turn, Turn::Reply(t) if t == "in words then"),
            "{turn:?}"
        );
        let replies: BTreeMap<String, String> = tool_replies(&h).into_iter().collect();
        assert!(
            replies["n1"].starts_with("question: this session has no artifacts folder")
                && replies["n1"].contains("ask without pictures and describe the choices in words"),
            "{}",
            replies["n1"]
        );
        assert!(ui.lock().unwrap().asked.is_empty());
        let tool = offered(&p);
        assert!(
            !tool.description.contains("pictures"),
            "{}",
            tool.description
        );
        assert!(tool.parameters["properties"].get("pictures").is_none());
        assert_eq!(tool, question_tool(false));
    }

    /// The finish tool is offered only to a session whose ui takes a
    /// finish (a hub conversation); it hands the summary to the ui and
    /// tells the model to give its closing reply.
    #[test]
    fn chat_finish_tool_is_offered_on_request_and_hands_the_summary_to_the_ui() {
        let _serial = crate::test_helpers::serial();
        let dir = chat_dir();
        let p = Arc::new(FakeProvider::new(vec![
            resp(calls(&[("f1", "finish", json!({"summary": ""}))])),
            resp(calls(&[(
                "f2",
                "finish",
                json!({"summary": "The login works again."}),
            )])),
            resp(msg("All done.")),
        ]));
        let ui = Arc::new(Mutex::new(ScriptUi {
            finishes: true,
            ..ScriptUi::default()
        }));
        let steps = Arc::new(Mutex::new(Vec::new()));
        let mut h = chat_agent(dir.path(), p.clone(), Some(ui.clone()), steps.clone());
        assert!(
            !h.tool_names().iter().any(|n| n == FINISH_TOOL),
            "a plain chat session does not offer finish"
        );
        h.offer_finish(true);
        assert!(h.tool_names().iter().any(|n| n == FINISH_TOOL));
        let cancel = CancelToken::new();
        let turn = h.turn(&cancel, "fix the login").unwrap();
        assert!(
            matches!(&turn, Turn::Reply(t) if t == "All done."),
            "{turn:?}"
        );
        let replies: BTreeMap<String, String> = tool_replies(&h).into_iter().collect();
        assert!(
            replies["f1"].contains("string summary"),
            "{}",
            replies["f1"]
        );
        assert!(
            replies["f2"].contains("marked finished"),
            "{}",
            replies["f2"]
        );
        assert_eq!(
            ui.lock().unwrap().finished,
            vec!["The login works again.".to_string()]
        );
        assert!(
            steps
                .lock()
                .unwrap()
                .iter()
                .any(|s| s.kind == StepKind::Note
                    && s.content == "finish: The login works again."
                    && s.command == FINISH_TOOL),
        );
        assert!(
            p.requests()[0].tools.iter().any(|t| t.name == FINISH_TOOL),
            "the finish tool went to the model"
        );
        // A ui with nothing to finish says so, and the turn goes on.
        let p = Arc::new(FakeProvider::new(vec![
            resp(calls(&[("f3", "finish", json!({"summary": "done"}))])),
            resp(msg("ok")),
        ]));
        let ui = Arc::new(Mutex::new(ScriptUi::default()));
        let mut h = chat_agent(dir.path(), p, Some(ui), Arc::new(Mutex::new(Vec::new())));
        h.offer_finish(true);
        let turn = h.turn(&CancelToken::new(), "x").unwrap();
        assert!(matches!(&turn, Turn::Reply(t) if t == "ok"), "{turn:?}");
        let replies: BTreeMap<String, String> = tool_replies(&h).into_iter().collect();
        assert!(
            replies["f3"].contains("no session to finish"),
            "{}",
            replies["f3"]
        );
    }

    #[test]
    fn chat_resumes_an_earlier_conversation() {
        let _serial = crate::test_helpers::serial();
        let dir = chat_dir();
        let p = Arc::new(FakeProvider::new(vec![resp(msg("still blue"))]));
        let steps = Arc::new(Mutex::new(Vec::new()));
        let mut h = chat_agent(dir.path(), p.clone(), None, steps.clone());
        let plain = |role: Role, content: &str| Message {
            role,
            content: content.into(),
            tool_calls: Vec::new(),
            tool_call_id: String::new(),
            name: String::new(),
            ..Default::default()
        };
        h.resume_messages(vec![
            plain(Role::System, "an old prompt"),
            plain(Role::User, "the sky is blue"),
            plain(Role::Assistant, "noted"),
        ])
        .unwrap();
        let cancel = CancelToken::new();
        let turn = h.turn(&cancel, "what colour was it?").unwrap();
        assert!(
            matches!(&turn, Turn::Reply(t) if t == "still blue"),
            "{turn:?}"
        );
        let req = p.requests().remove(0);
        let roles: Vec<Role> = req.messages.iter().map(|m| m.role.clone()).collect();
        assert_eq!(
            roles,
            vec![
                Role::System,
                Role::User,
                Role::Assistant,
                Role::User,
                Role::User
            ],
            "{:?}",
            req.messages
        );
        assert_ne!(
            req.messages[0].content, "an old prompt",
            "the prompt is rendered afresh"
        );
        assert_eq!(req.messages[1].content, "the sky is blue");
        assert_eq!(req.messages[2].content, "noted");
        assert!(
            req.messages[3]
                .content
                .contains("resumed an earlier session: 2 messages"),
            "{}",
            req.messages[3].content
        );
        assert_eq!(req.messages[4].content, "what colour was it?");
        assert_eq!(
            h.cfg.task, "the sky is blue",
            "compaction's task line comes from the first message"
        );
        assert!(
            h.resume_messages(Vec::new()).is_err(),
            "no resuming after the first turn"
        );
    }

    /// A provider that steers the turn from inside its first call, the way
    /// an owner's message lands while the model is busy.
    struct SteeringProvider {
        inner: SharedFakeProvider,
        slot: Arc<Mutex<Option<SteerSlot>>>,
        steered: AtomicBool,
    }

    impl Provider for SteeringProvider {
        fn name(&self) -> &str {
            "fake"
        }
        fn label(&self) -> &str {
            "Fake"
        }
        fn chat(
            &self,
            cancel: &CancelToken,
            req: Request,
        ) -> anyhow::Result<hive_provider::Response> {
            if !self.steered.swap(true, Ordering::SeqCst)
                && let Some(slot) = self.slot.lock().unwrap().as_ref()
            {
                slot.push("actually, use b.txt".into(), Vec::new());
            }
            self.inner.chat(cancel, req)
        }
        fn models(&self, _cancel: &CancelToken) -> anyhow::Result<Vec<Model>> {
            Ok(Vec::new())
        }
        fn status(&self, _cancel: &CancelToken) -> anyhow::Result<Login> {
            Ok(Login::default())
        }
    }

    #[test]
    fn a_steering_message_reaches_the_model_before_its_next_call() {
        let _serial = crate::test_helpers::serial();
        let dir = chat_dir();
        let p = Arc::new(FakeProvider::new(vec![
            resp(calls(&[("r1", "read", json!({"path":"a.txt"}))])),
            resp(msg("Switched to b.txt.")),
        ]));
        let steps = Arc::new(Mutex::new(Vec::new()));
        let mut cfg = base_config();
        cfg.task = String::new();
        cfg.system_prompt = String::new();
        cfg.cwd = dir.path().display().to_string();
        cfg.max_steps = 20;
        cfg.interactive = true;
        let sink_steps = steps.clone();
        let slot: Arc<Mutex<Option<SteerSlot>>> = Arc::new(Mutex::new(None));
        let mut h = new(
            Box::new(SteeringProvider {
                inner: SharedFakeProvider(p.clone()),
                slot: slot.clone(),
                steered: AtomicBool::new(false),
            }),
            Box::new(crate::localenv::new_local_env(
                dir.path().display().to_string(),
                None,
            )),
            cfg,
            vec![Box::new(SinkFunc(move |s| {
                sink_steps.lock().unwrap().push(s);
            }))],
        );
        // The slot the runtime takes before the turn is the agent's own;
        // the provider steers through it from inside the first call.
        let agent_slot = h.steer_slot();
        *slot.lock().unwrap() = Some(agent_slot.clone());
        agent_slot.push("first word".into(), Vec::new());
        let cancel = CancelToken::new();
        let turn = h.turn(&cancel, "what is in a.txt?").unwrap();
        assert!(
            matches!(&turn, Turn::Reply(t) if t == "Switched to b.txt."),
            "{turn:?}"
        );
        let reqs = p.requests();
        assert_eq!(reqs.len(), 2);
        // What waited in the slot before the turn went with the first call;
        // what arrived during the first call went right after its tool
        // result, before the second.
        let first: Vec<&str> = reqs[0]
            .messages
            .iter()
            .filter(|m| m.role == Role::User)
            .map(|m| m.content.as_str())
            .collect();
        assert_eq!(first, vec!["what is in a.txt?", "first word"]);
        let second_tail: Vec<(Role, &str)> = reqs[1]
            .messages
            .iter()
            .rev()
            .take(2)
            .map(|m| (m.role.clone(), m.content.as_str()))
            .collect();
        assert_eq!(second_tail[0], (Role::User, "actually, use b.txt"));
        assert_eq!(second_tail[1].0, Role::Tool);
        assert!(agent_slot.is_empty(), "the slot is drained");
        let notes: Vec<String> = steps
            .lock()
            .unwrap()
            .iter()
            .filter(|s| s.kind == StepKind::Note && s.content.starts_with(STEERED_NOTE))
            .map(|s| s.content.clone())
            .collect();
        assert_eq!(
            notes,
            vec!["Steered: first word", "Steered: actually, use b.txt"]
        );
    }

    #[test]
    fn chat_turn_requires_interactive_and_text() {
        let _serial = crate::test_helpers::serial();
        let dir = chat_dir();
        let p = Arc::new(FakeProvider::new(vec![]));
        let steps = Arc::new(Mutex::new(Vec::new()));
        let mut h = chat_agent(dir.path(), p.clone(), None, steps.clone());
        let cancel = CancelToken::new();
        assert!(h.turn(&cancel, "   ").is_err());
        h.cfg.interactive = false;
        assert!(h.turn(&cancel, "hi").is_err());
        // Ending an unstarted session is quiet.
        let got = h.end(EXIT_ENDED);
        assert_eq!(got.exit_status, EXIT_ENDED);
        assert_eq!(got.calls, 0);
    }

    #[test]
    fn job_runs_are_unchanged_by_the_turn_machinery() {
        let _serial = crate::test_helpers::serial();
        let p = Arc::new(FakeProvider::new(vec![
            resp(tool("true")),
            resp(msg("no report here")),
            resp(msg("SUMMARY: done")),
        ]));
        let (h, got) = run_agent(
            p.clone(),
            Arc::new(Mutex::new(FakeEnv {
                default_output: "ok\n".into(),
                ..FakeEnv::default()
            })),
            base_config(),
        )
        .unwrap();
        assert_eq!(got.exit_status, EXIT_SUBMITTED);
        assert_eq!(got.calls, 3);
        assert_eq!(
            got.format_errors, 1,
            "a plain reply is still a format error in a job"
        );
        assert!(h.is_ended());
        let cancel = CancelToken::new();
        let mut h = h;
        assert!(
            h.turn(&cancel, "more").is_err(),
            "a job agent takes no turns"
        );
    }

    /// A plain `sh` in `dir` with a prompt of its own: the shared terminal
    /// of a scripted session, ready at its prompt.
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    fn test_shell(dir: &Path) -> Arc<crate::shell::Shell> {
        let shell = crate::shell::Shell::open(crate::shell::Spec {
            cwd: dir.to_path_buf(),
            env: vec![
                "PATH=/usr/bin:/bin".to_string(),
                "TERM=xterm-256color".to_string(),
                format!("HOME={}", dir.display()),
            ],
            program: ["/usr/bin/env", "PS1=ready> ", "/bin/sh", "-i"]
                .map(str::to_string)
                .to_vec(),
            ..crate::shell::Spec::default()
        })
        .unwrap();
        let settled = shell.settle(0, Duration::from_secs(30), &|| false);
        assert_eq!(settled.why, crate::shell::Why::Prompt, "{settled:?}");
        shell
    }

    /// The `terminal` and `owner_step` tools are offered where a session's
    /// Ui has a shared terminal and the run may change things; not to a
    /// read-only run, a run whose rules forbid bash, a helper, or a run
    /// with nobody at the other end.
    #[test]
    fn the_shared_terminal_tools_are_offered_to_a_session_that_may_use_a_shell() {
        let _serial = crate::test_helpers::serial();
        let dir = chat_dir();
        let offered = |h: &Agent| {
            let names = h.tool_names();
            let both = [TERMINAL_TOOL, OWNER_STEP_TOOL]
                .iter()
                .filter(|t| names.iter().any(|n| n == *t))
                .count();
            assert!(both == 0 || both == 2, "one without the other: {names:?}");
            // What the model is offered and what the run answers to agree.
            assert_eq!(
                h.tools()
                    .iter()
                    .filter(|t| t.name == TERMINAL_TOOL || t.name == OWNER_STEP_TOOL)
                    .count(),
                both
            );
            both == 2
        };
        let p = || Arc::new(FakeProvider::new(vec![resp(msg("done"))]));
        let ui = || Some(Arc::new(Mutex::new(ScriptUi::default())));
        let steps = || Arc::new(Mutex::new(Vec::new()));

        let mut h = chat_agent(dir.path(), p(), ui(), steps());
        assert!(!offered(&h), "not until the session says it has a terminal");
        h.offer_together(true);
        assert!(offered(&h));
        // A rule that forbids bash whole takes the shell with it.
        h.set_permissions(rules(&[(false, "bash")]));
        assert!(!offered(&h), "{:?}", h.tool_names());

        let mut read_only = chat_agent(dir.path(), p(), ui(), steps());
        read_only.offer_together(true);
        read_only.cfg.read_only = true;
        assert!(!offered(&read_only));

        let mut helper = chat_agent(dir.path(), p(), ui(), steps());
        helper.offer_together(true);
        helper.cfg.depth = 1;
        assert!(!offered(&helper));

        let mut alone = chat_agent(dir.path(), p(), None, steps());
        alone.offer_together(true);
        assert!(!offered(&alone));

        // A call to a tool that is not offered is an unknown tool, not a
        // way in.
        let p = Arc::new(FakeProvider::new(vec![
            resp(calls(&[(
                "t1",
                TERMINAL_TOOL,
                json!({"action": "type", "text": "echo hi"}),
            )])),
            resp(msg("done")),
        ]));
        let mut h = chat_agent(dir.path(), p, ui(), steps());
        let turn = h.turn(&CancelToken::new(), "go").unwrap();
        assert!(matches!(&turn, Turn::Reply(t) if t == "done"), "{turn:?}");
        let replies: BTreeMap<String, String> = tool_replies(&h).into_iter().collect();
        assert!(!replies["t1"].contains("hi\n"), "{}", replies["t1"]);
    }

    /// The agent types into the shared terminal, reads it and presses a
    /// key; what the terminal printed comes back as text with where it
    /// stands. A call that is not well formed types nothing.
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[test]
    fn the_terminal_tool_types_reads_and_presses_keys_in_the_shared_shell() {
        let _serial = crate::test_helpers::serial();
        let dir = chat_dir();
        let shell = test_shell(dir.path());
        let p = Arc::new(FakeProvider::new(vec![
            resp(calls(&[
                ("bad1", TERMINAL_TOOL, json!({"action": "paste"})),
                (
                    "bad2",
                    TERMINAL_TOOL,
                    json!({"action": "type", "text": "  "}),
                ),
                (
                    "bad3",
                    TERMINAL_TOOL,
                    json!({"action": "key", "key": "f13"}),
                ),
                (
                    "bad4",
                    TERMINAL_TOOL,
                    json!({"action": "type", "text": "echo one\necho two"}),
                ),
            ])),
            resp(calls(&[(
                "t1",
                TERMINAL_TOOL,
                json!({"action": "type", "text": "echo from-agent && pwd", "description": "Say hello"}),
            )])),
            resp(calls(&[(
                "t2",
                TERMINAL_TOOL,
                json!({"action": "type", "text": "sleep 600", "wait": 1}),
            )])),
            resp(calls(&[(
                "t3",
                TERMINAL_TOOL,
                json!({"action": "key", "key": "ctrl+c"}),
            )])),
            resp(calls(&[("t4", TERMINAL_TOOL, json!({"action": "read"}))])),
            resp(msg("done")),
        ]));
        let ui = Arc::new(Mutex::new(ScriptUi {
            shell: Some(shell.clone()),
            ..ScriptUi::default()
        }));
        let steps = Arc::new(Mutex::new(Vec::new()));
        let mut h = chat_agent(dir.path(), p, Some(ui), steps.clone());
        h.offer_together(true);
        let turn = h.turn(&CancelToken::new(), "go").unwrap();
        assert!(matches!(&turn, Turn::Reply(t) if t == "done"), "{turn:?}");
        let replies: BTreeMap<String, String> = tool_replies(&h).into_iter().collect();

        assert!(
            replies["bad1"].contains("must be type, read or key"),
            "{}",
            replies["bad1"]
        );
        assert!(
            replies["bad2"].contains("needs `text`"),
            "{}",
            replies["bad2"]
        );
        assert!(
            replies["bad3"].contains("is not a key"),
            "{}",
            replies["bad3"]
        );
        assert!(
            replies["bad4"].contains("takes one line"),
            "{}",
            replies["bad4"]
        );

        // What it typed ran in the session's folder, and the reply reads
        // as the screen did, with where the terminal stands.
        let folder = dir.path().canonicalize().unwrap();
        assert!(replies["t1"].contains("from-agent\n"), "{}", replies["t1"]);
        assert!(
            replies["t1"].contains(&folder.display().to_string()),
            "{}",
            replies["t1"]
        );
        assert!(
            replies["t1"].contains("[The shell is back at its prompt.]"),
            "{}",
            replies["t1"]
        );
        // A program that outlasts the wait is named as still running.
        assert!(
            replies["t2"].contains("`sleep` is still running"),
            "{}",
            replies["t2"]
        );
        // Ctrl+C ends it; a read then finds the shell at rest.
        assert!(
            replies["t3"].contains("[The shell is back at its prompt.]"),
            "{}",
            replies["t3"]
        );
        assert!(
            replies["t4"].contains("[The shell is back at its prompt.]"),
            "{}",
            replies["t4"]
        );
        assert!(shell.at_prompt());

        // Each well-formed call is a `terminal` step with what it did, in
        // the agent's own words when it gave some, and an observation.
        let steps = steps.lock().unwrap();
        let typed: Vec<(&str, &str)> = steps
            .iter()
            .filter(|s| s.kind == StepKind::Terminal)
            .map(|s| (s.command.as_str(), s.title.as_str()))
            .collect();
        assert_eq!(
            typed,
            vec![
                ("type echo from-agent && pwd", "Say hello"),
                ("type sleep 600", ""),
                ("key ctrl+c", ""),
                ("read", ""),
            ]
        );
        let after = steps
            .iter()
            .position(|s| s.command == "type echo from-agent && pwd")
            .unwrap();
        assert_eq!(steps[after + 1].kind, StepKind::Observation);
        assert!(steps[after + 1].content.contains("from-agent"));
    }

    /// What the agent types is held to what a bash command is: the
    /// session's deny rules, the kill guard, the job policy. A refusal
    /// types nothing. A prompt that hides what is typed is the owner's.
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[test]
    fn what_the_agent_types_is_checked_like_a_bash_command_and_secrets_are_the_owners() {
        let _serial = crate::test_helpers::serial();
        let dir = chat_dir();
        let shell = test_shell(dir.path());
        let p = Arc::new(FakeProvider::new(vec![
            resp(calls(&[(
                "deny",
                TERMINAL_TOOL,
                json!({"action": "type", "text": "rm -rf build"}),
            )])),
            resp(calls(&[(
                "kill",
                TERMINAL_TOOL,
                json!({"action": "type", "text": "pkill -f node"}),
            )])),
            // The owner is asked about a policy line and says no.
            resp(calls(&[(
                "push",
                TERMINAL_TOOL,
                json!({"action": "type", "text": "git push origin main"}),
            )])),
            // A program that reads a secret: starting it is fine ...
            resp(calls(&[(
                "start",
                TERMINAL_TOOL,
                json!({"action": "type", "text": "sh -c 'stty -echo; printf \"Password: \"; read pw; stty echo; echo; echo got=${#pw}'"}),
            )])),
            // ... typing into it is not the agent's to do ...
            resp(calls(&[(
                "guess",
                TERMINAL_TOOL,
                json!({"action": "type", "text": "hunter2"}),
            )])),
            resp(calls(&[(
                "enter",
                TERMINAL_TOOL,
                json!({"action": "key", "key": "enter"}),
            )])),
            // ... but stopping it is.
            resp(calls(&[(
                "stop",
                TERMINAL_TOOL,
                json!({"action": "key", "key": "ctrl+c"}),
            )])),
            resp(msg("done")),
        ]));
        let ui = Arc::new(Mutex::new(ScriptUi {
            shell: Some(shell.clone()),
            approvals: vec![false],
            ..ScriptUi::default()
        }));
        let steps = Arc::new(Mutex::new(Vec::new()));
        let mut h = chat_agent(dir.path(), p, Some(ui.clone()), steps);
        h.offer_together(true);
        h.set_permissions(rules(&[(false, "bash(rm *)")]));
        let turn = h.turn(&CancelToken::new(), "go").unwrap();
        assert!(matches!(&turn, Turn::Reply(t) if t == "done"), "{turn:?}");
        let replies: BTreeMap<String, String> = tool_replies(&h).into_iter().collect();

        assert!(
            replies["deny"].contains("refused by permission rule `deny bash(rm *)`"),
            "{}",
            replies["deny"]
        );
        assert!(replies["kill"].contains("pkill"), "{}", replies["kill"]);
        assert!(
            !replies["kill"].contains("[The shell"),
            "it was typed: {}",
            replies["kill"]
        );
        assert!(
            replies["push"].contains("declined by the user"),
            "{}",
            replies["push"]
        );
        // The owner saw the push as the bash command it is.
        let seen = ui.lock().unwrap().seen.clone();
        assert_eq!(seen.len(), 1, "{seen:?}");
        assert_eq!(
            (seen[0].tool.as_str(), seen[0].summary.as_str()),
            ("bash", "git push origin main")
        );

        assert!(
            replies["start"].contains("waits for input it does not show"),
            "{}",
            replies["start"]
        );
        for refused in ["guess", "enter"] {
            assert!(
                replies[refused].contains("That is the owner's to type, not yours"),
                "{refused}: {}",
                replies[refused]
            );
        }
        assert!(
            replies["stop"].contains("[The shell is back at its prompt.]"),
            "{}",
            replies["stop"]
        );
        // None of the refused lines reached the terminal, and the program
        // that asked for the secret never got one (it would have said
        // `got=` and a length on a line of its own).
        let screen = shell.text_since(0);
        for typed in ["rm -rf build", "pkill", "git push", "hunter2"] {
            assert!(
                !screen.contains(typed),
                "{typed:?} is on the screen: {screen:?}"
            );
        }
        assert!(!screen.lines().any(|l| l.starts_with("got=")), "{screen:?}");
    }

    /// The agent starts a program that asks for a code, hands the step to
    /// the owner and carries on when the program has ended: the card
    /// names the step, its place in the plan and what was started; the
    /// plan shows the step as the owner's and ticks it for them; the
    /// agent reads what the terminal printed meanwhile.
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[test]
    fn a_step_handed_to_the_owner_waits_for_the_program_and_is_ticked_in_the_plan() {
        let _serial = crate::test_helpers::serial();
        let dir = chat_dir();
        let shell = test_shell(dir.path());
        let publish = "sh -c 'printf \"Enter OTP: \"; read code; echo published with $code'";
        let p = Arc::new(FakeProvider::new(vec![
            resp(calls(&[(
                "plan",
                "plan",
                json!({"items": [
                    {"text": "Build the package", "status": "done"},
                    {"text": "Type the one-time code", "status": "todo", "owner": true},
                    {"text": "Tag the release", "status": "todo"},
                ]}),
            )])),
            resp(calls(&[(
                "start",
                TERMINAL_TOOL,
                json!({"action": "type", "text": publish}),
            )])),
            resp(calls(&[(
                "hand",
                OWNER_STEP_TOOL,
                json!({"step": "Type the one-time code", "why": "Only you have the code.", "until": "program"}),
            )])),
            resp(msg("done")),
        ]));
        let ui = Arc::new(Mutex::new(ScriptUi {
            shell: Some(shell.clone()),
            step_answers: vec![Some(StepAnswer::ProgramEnded)],
            owner_types: Some("482913\r".to_string()),
            ..ScriptUi::default()
        }));
        let steps = Arc::new(Mutex::new(Vec::new()));
        let mut h = chat_agent(dir.path(), p, Some(ui.clone()), steps.clone());
        h.offer_together(true);
        let turn = h.turn(&CancelToken::new(), "publish it").unwrap();
        assert!(matches!(&turn, Turn::Reply(t) if t == "done"), "{turn:?}");
        let replies: BTreeMap<String, String> = tool_replies(&h).into_iter().collect();

        // The plan the model reads back marks whose the step is.
        assert!(
            replies["plan"].contains(
                "plan: 1/3 done\n- [x] Build the package\n- [ ] (owner) Type the one-time code\n- [ ] Tag the release\n"
            ),
            "{}",
            replies["plan"]
        );
        assert!(
            replies["start"].contains("Enter OTP:")
                && replies["start"].contains("is waiting, most likely for input"),
            "{}",
            replies["start"]
        );
        // The card: the step, why, where it stands in the plan, what was
        // started for it, and that the program's end ends the wait.
        let asked = ui.lock().unwrap().steps_asked.clone();
        assert_eq!(
            asked,
            vec![OwnerStep {
                step: "Type the one-time code".to_string(),
                why: "Only you have the code.".to_string(),
                command: publish.to_string(),
                until_program: true,
                n: 2,
                of: 3,
            }]
        );
        // What the owner typed and what the program said reach the agent,
        // with the reminder to check.
        assert!(
            replies["hand"].contains("The program in front of the shared terminal ended"),
            "{}",
            replies["hand"]
        );
        assert!(
            replies["hand"].contains("published with 482913"),
            "{}",
            replies["hand"]
        );
        // The owner's list followed without the model writing it: the step
        // being done while it waited, then ticked.
        let plans: Vec<String> = steps
            .lock()
            .unwrap()
            .iter()
            .filter(|s| s.kind == StepKind::Plan)
            .map(|s| s.content.clone())
            .collect();
        assert_eq!(plans.len(), 3, "{plans:?}");
        assert!(
            plans[1].contains("- [~] (owner) Type the one-time code"),
            "{plans:?}"
        );
        assert!(plans[2].starts_with("plan: 2/3 done"), "{plans:?}");
        assert!(
            plans[2].contains("- [x] (owner) Type the one-time code"),
            "{plans:?}"
        );
    }

    /// A step the owner cannot do is not ticked and not handed over again
    /// by rule of the reply; one nobody answers is not done; a step the
    /// plan does not hold joins it; `until program` with nothing in front
    /// of the shell is refused before the owner is asked.
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[test]
    fn a_step_the_owner_cannot_do_or_does_not_answer_is_not_done() {
        let _serial = crate::test_helpers::serial();
        let dir = chat_dir();
        let shell = test_shell(dir.path());
        let p = Arc::new(FakeProvider::new(vec![
            resp(calls(&[
                ("bad1", OWNER_STEP_TOOL, json!({"step": "Plug in the key"})),
                (
                    "bad2",
                    OWNER_STEP_TOOL,
                    json!({"step": "Plug in the key", "why": "x", "until": "tomorrow"}),
                ),
                (
                    "bad3",
                    OWNER_STEP_TOOL,
                    json!({"step": "Plug in the key", "why": "x", "until": "program"}),
                ),
            ])),
            resp(calls(&[(
                "cant",
                OWNER_STEP_TOOL,
                json!({"step": "Plug in the key", "why": "The signing key is on your USB stick."}),
            )])),
            resp(calls(&[(
                "done",
                OWNER_STEP_TOOL,
                json!({"step": "Approve the sign-in on your phone", "why": "The prompt went to your phone."}),
            )])),
            resp(calls(&[(
                "silent",
                OWNER_STEP_TOOL,
                json!({"step": "Plug in the key", "why": "Once more."}),
            )])),
            resp(msg("done")),
        ]));
        let ui = Arc::new(Mutex::new(ScriptUi {
            shell: Some(shell),
            step_answers: vec![
                Some(StepAnswer::Cant("it is at the office".to_string())),
                Some(StepAnswer::Done),
                None,
            ],
            ..ScriptUi::default()
        }));
        let steps = Arc::new(Mutex::new(Vec::new()));
        let mut h = chat_agent(dir.path(), p, Some(ui.clone()), steps.clone());
        h.offer_together(true);
        let turn = h.turn(&CancelToken::new(), "sign it").unwrap();
        assert!(matches!(&turn, Turn::Reply(t) if t == "done"), "{turn:?}");
        let replies: BTreeMap<String, String> = tool_replies(&h).into_iter().collect();

        assert!(
            replies["bad1"].contains("a string step and a string why"),
            "{}",
            replies["bad1"]
        );
        assert!(
            replies["bad2"].contains("is not one of program, done"),
            "{}",
            replies["bad2"]
        );
        assert!(
            replies["bad3"].contains("none is in front of the shell"),
            "{}",
            replies["bad3"]
        );
        assert!(
            replies["cant"].contains("The owner cannot do this step: it is at the office.")
                && replies["cant"].contains("Do not hand it over again"),
            "{}",
            replies["cant"]
        );
        assert!(
            replies["done"].contains("The owner says the step is done. Check that it worked"),
            "{}",
            replies["done"]
        );
        assert!(
            replies["silent"].contains("The step is not done"),
            "{}",
            replies["silent"]
        );
        // Only the three well-formed asks reached the owner; with nothing
        // in front of the shell they wait for the owner's word, and a step
        // the plan did not hold has its place in it.
        let asked = ui.lock().unwrap().steps_asked.clone();
        assert_eq!(asked.len(), 3, "{asked:?}");
        assert!(
            asked
                .iter()
                .all(|a| !a.until_program && a.command.is_empty()),
            "{asked:?}"
        );
        assert_eq!((asked[0].n, asked[0].of), (1, 1));
        assert_eq!((asked[1].n, asked[1].of), (2, 2));
        // The plan as the owner last saw it: the step they could not do is
        // still open, the one they did is ticked.
        let last = steps
            .lock()
            .unwrap()
            .iter()
            .rev()
            .find(|s| s.kind == StepKind::Plan)
            .map(|s| s.content.clone())
            .unwrap();
        assert_eq!(
            last.trim_end(),
            "plan: 1/2 done\n- [~] (owner) Plug in the key\n- [x] (owner) Approve the sign-in on your phone"
        );
    }

    /// A plan step is the owner's when the model says so, in any of the
    /// ways it may: the field, or the mark the rendered plan carries.
    #[test]
    fn a_plan_step_is_the_owners_by_field_or_by_mark() {
        let plan = NativeCall::from_args(
            "plan",
            &json!({"items": [
                {"text": "mine", "status": "done"},
                {"text": "theirs", "status": "doing", "owner": true},
                {"text": "(owner) marked", "status": "todo"},
                {"text": "by who", "status": "todo", "who": "owner"},
                {"text": "not theirs", "status": "todo", "owner": false},
                "(owner) a bare line",
            ]})
            .to_string(),
        )
        .unwrap();
        let NativeCall::Plan(items) = plan else {
            panic!("not a plan");
        };
        let whose: Vec<(&str, bool)> = items.iter().map(|i| (i.text.as_str(), i.owner)).collect();
        assert_eq!(
            whose,
            vec![
                ("mine", false),
                ("theirs", true),
                ("marked", true),
                ("by who", true),
                ("not theirs", false),
                ("a bare line", true),
            ]
        );
        // Rendered and read back, each step is still whose it was.
        let again = render_plan(&items);
        assert_eq!(again.matches(OWNER_MARK).count(), 4, "{again}");
        assert!(again.contains("- [~] (owner) theirs\n"), "{again}");
        assert!(again.contains("- [x] mine\n"), "{again}");
    }

    /// The `access` tool is offered where a session's Ui can show the
    /// owner a card; a call that is not well formed never reaches the
    /// owner, and what the Ui answers is what the model reads.
    #[test]
    fn the_access_tool_checks_its_arguments_and_passes_the_ask_to_the_owner() {
        let _serial = crate::test_helpers::serial();
        let dir = chat_dir();
        let p = Arc::new(FakeProvider::new(vec![
            resp(calls(&[
                ("a1", ACCESS_TOOL, json!({"what": "disk", "why": "x"})),
                ("a2", ACCESS_TOOL, json!({"what": "folder", "why": "x"})),
                (
                    "a3",
                    ACCESS_TOOL,
                    json!({"what": "folder", "path": "~/Downloads"}),
                ),
            ])),
            resp(calls(&[(
                "a4",
                ACCESS_TOOL,
                json!({"what": "folder", "path": " ~/Downloads/a.pdf ", "why": "To check\nthe invoice."}),
            )])),
            resp(calls(&[(
                "a5",
                ACCESS_TOOL,
                json!({"what": "1password", "path": "ignored", "why": "To sign in."}),
            )])),
            resp(calls(&[(
                "a6",
                ACCESS_TOOL,
                json!({"what": "1password", "why": "Again."}),
            )])),
            resp(msg("done")),
        ]));
        let ui = Arc::new(Mutex::new(ScriptUi {
            access_replies: vec![
                Some(Ok("The owner handed over 1 file.".to_string())),
                Some(Err("access: the owner said no to 1Password.".to_string())),
            ],
            ..ScriptUi::default()
        }));
        let steps = Arc::new(Mutex::new(Vec::new()));
        let mut h = chat_agent(dir.path(), p.clone(), Some(ui.clone()), steps.clone());
        assert!(
            !h.tool_names().iter().any(|n| n == ACCESS_TOOL),
            "not offered until the session says its Ui can ask"
        );
        h.offer_access(true);
        assert!(h.tool_names().iter().any(|n| n == ACCESS_TOOL));
        assert!(h.tools().iter().any(|t| t.name == ACCESS_TOOL));

        let cancel = CancelToken::new();
        let turn = h.turn(&cancel, "check the invoice").unwrap();
        assert!(matches!(&turn, Turn::Reply(t) if t == "done"), "{turn:?}");
        let replies: BTreeMap<String, String> = tool_replies(&h).into_iter().collect();
        assert!(
            replies["a1"].contains("folder or 1password"),
            "{}",
            replies["a1"]
        );
        assert!(replies["a2"].contains("needs `path`"), "{}", replies["a2"]);
        assert!(
            replies["a3"].contains("`why` is needed"),
            "{}",
            replies["a3"]
        );
        assert!(
            replies["a4"].contains("The owner handed over 1 file."),
            "{}",
            replies["a4"]
        );
        assert!(
            replies["a5"].contains("the owner said no to 1Password"),
            "{}",
            replies["a5"]
        );
        assert!(
            replies["a6"].contains("Nobody can be asked for access here"),
            "{}",
            replies["a6"]
        );

        // Only the three well-formed asks reached the owner, tidied.
        let asked = ui.lock().unwrap().access_asked.clone();
        assert_eq!(asked.len(), 3, "{asked:?}");
        assert_eq!(
            asked[0],
            crate::access::AccessRequest {
                what: crate::access::What::Folder,
                path: "~/Downloads/a.pdf".to_string(),
                why: "To check the invoice.".to_string(),
            }
        );
        assert_eq!(asked[1].what, crate::access::What::OnePassword);
        assert_eq!(asked[1].why, "To sign in.");

        // The transcript says what was asked for, and a no is not a clean
        // exit.
        let steps = steps.lock().unwrap().clone();
        assert!(
            steps.iter().any(|s| s.kind == StepKind::Note
                && s.command == ACCESS_TOOL
                && s.content == "access folder ~/Downloads/a.pdf: To check the invoice."),
            "{steps:?}"
        );
        let denied = steps
            .iter()
            .find(|s| s.kind == StepKind::Observation && s.content.contains("said no"))
            .expect("the no is an observation");
        assert_eq!(denied.exit_code, Some(1));
    }

    /// In a lockdown the agent works with everything outside its worktree
    /// closed: it is not offered a way to ask for some of it, and a call
    /// it makes anyway is an unknown tool, not a card.
    #[test]
    fn the_access_tool_is_withdrawn_in_a_lockdown() {
        let _serial = crate::test_helpers::serial();
        let dir = chat_dir();
        let p = Arc::new(FakeProvider::new(vec![
            resp(calls(&[(
                "a1",
                ACCESS_TOOL,
                json!({"what": "folder", "path": "~/Downloads", "why": "x"}),
            )])),
            resp(msg("done")),
        ]));
        let ui = Arc::new(Mutex::new(ScriptUi {
            access_replies: vec![Some(Ok("opened".to_string()))],
            ..ScriptUi::default()
        }));
        let steps = Arc::new(Mutex::new(Vec::new()));
        let mut h = chat_agent(dir.path(), p.clone(), Some(ui.clone()), steps);
        h.offer_access(true);
        h.cfg.lockdown = Some(crate::lockdown::Lockdown::new(dir.path(), "", ""));
        assert!(!h.tool_names().iter().any(|n| n == ACCESS_TOOL));
        assert!(!h.tools().iter().any(|t| t.name == ACCESS_TOOL));

        let cancel = CancelToken::new();
        h.turn(&cancel, "read my downloads").unwrap();
        let replies: BTreeMap<String, String> = tool_replies(&h).into_iter().collect();
        assert!(
            replies["a1"].contains("unknown tool access"),
            "{}",
            replies["a1"]
        );
        assert!(
            ui.lock().unwrap().access_asked.is_empty(),
            "nothing reached the owner"
        );
    }

    /// A provider whose model list says whether `m` takes pictures. It
    /// keeps every request, and can refuse the ones that carry a picture.
    struct SeeingProvider {
        vision: bool,
        /// The HTTP status a request with a picture is refused with; 0
        /// takes it.
        refuse: i32,
        responses: Mutex<Vec<hive_provider::Response>>,
        requests: Mutex<Vec<Request>>,
    }

    impl SeeingProvider {
        fn new(vision: bool, refuse: i32, responses: Vec<hive_provider::Response>) -> Arc<Self> {
            Arc::new(Self {
                vision,
                refuse,
                responses: Mutex::new(responses),
                requests: Mutex::new(Vec::new()),
            })
        }
        fn requests(&self) -> Vec<Request> {
            self.requests.lock().unwrap().clone()
        }
    }

    struct SharedSeeing(Arc<SeeingProvider>);

    impl Provider for SharedSeeing {
        fn name(&self) -> &str {
            "copilot"
        }
        fn label(&self) -> &str {
            "Seeing"
        }
        fn chat(
            &self,
            _cancel: &CancelToken,
            req: Request,
        ) -> anyhow::Result<hive_provider::Response> {
            self.0.requests.lock().unwrap().push(req.clone());
            if self.0.refuse != 0 && req.messages.iter().any(|m| !m.images.is_empty()) {
                return Err(hive_provider::ProviderError::new(
                    "copilot",
                    self.0.refuse,
                    "",
                    "the request was refused",
                    false,
                )
                .into());
            }
            let mut responses = self.0.responses.lock().unwrap();
            if responses.is_empty() {
                return Err(anyhow!("no response"));
            }
            Ok(responses.remove(0))
        }
        fn models(&self, _cancel: &CancelToken) -> anyhow::Result<Vec<Model>> {
            Ok(vec![Model {
                id: "m".into(),
                name: "M".into(),
                vendor: "fake".into(),
                chat: true,
                tool_calls: true,
                vision: self.0.vision,
                premium: 0.0,
                preview: false,
                context_window: 128_000,
                max_output: 0,
                default: true,
            }])
        }
        fn status(&self, _cancel: &CancelToken) -> anyhow::Result<Login> {
            Ok(Login::default())
        }
    }

    /// A job agent in `dir` on a [`SeeingProvider`]; `tweak` changes its
    /// configuration before the run.
    fn seeing_agent(dir: &Path, p: Arc<SeeingProvider>, tweak: impl FnOnce(&mut Config)) -> Agent {
        let mut cfg = base_config();
        cfg.cwd = dir.display().to_string();
        cfg.max_steps = 20;
        tweak(&mut cfg);
        new(
            Box::new(SharedSeeing(p)),
            Box::new(crate::localenv::new_local_env(
                dir.display().to_string(),
                None,
            )),
            cfg,
            Vec::new(),
        )
    }

    /// The messages of a request that carry a picture.
    fn pictures_in(req: &Request) -> Vec<&Message> {
        req.messages
            .iter()
            .filter(|m| !m.images.is_empty())
            .collect()
    }

    /// The bytes of the pictures a request carries, before base64.
    fn picture_bytes_in(req: &Request) -> usize {
        req.messages.iter().map(picture::attached_bytes).sum()
    }

    /// What the run told the owner about pictures.
    fn picture_notes(h: &Agent) -> Vec<String> {
        h.trajectory()
            .steps
            .iter()
            .filter(|s| s.kind == StepKind::Note && s.content.contains("picture"))
            .map(|s| s.content.clone())
            .collect()
    }

    fn decoded(image: &ImageContent) -> Vec<u8> {
        use base64::Engine;
        base64::engine::general_purpose::STANDARD
            .decode(&image.data)
            .unwrap()
    }

    const ATTACHED_TAIL: &str =
        "is attached for your next three replies, or until newer pictures need the room.";

    #[test]
    fn a_picture_file_the_agent_reads_reaches_the_model_as_a_picture() {
        let _serial = crate::test_helpers::serial();
        let dir = tempfile::tempdir().unwrap();
        let shot = picture::samples::flat_png(1440, 900, [250, 250, 250]);
        let photo = picture::samples::flat_jpeg(640, 480, [10, 20, 30]);
        fs::write(dir.path().join("shot.png"), &shot).unwrap();
        fs::write(dir.path().join("photo.jpg"), &photo).unwrap();
        fs::write(dir.path().join("notes.txt"), "alpha\n").unwrap();
        let p = SeeingProvider::new(
            true,
            0,
            vec![
                // One call: it runs in order.
                resp(calls(&[("r1", "read", json!({"path": "shot.png"}))])),
                // Several: they run side by side.
                resp(calls(&[
                    ("r2", "read", json!({"path": "notes.txt"})),
                    ("r3", "read", json!({"path": "photo.jpg"})),
                ])),
                resp(msg("SUMMARY: done")),
            ],
        );
        let mut h = seeing_agent(dir.path(), p.clone(), |_| {});
        let got = h.run().unwrap();
        assert_eq!(got.exit_status, EXIT_SUBMITTED, "{got:?}");
        let by_id: BTreeMap<String, String> = tool_replies(&h).into_iter().collect();
        assert!(
            by_id["r1"].contains(&format!(
                "picture, image/png, 1440x900 pixels, {} bytes: a message after these results shows it to you, or says why not",
                shot.len()
            )),
            "{}",
            by_id["r1"]
        );
        assert!(!by_id["r1"].contains("binary file"), "{}", by_id["r1"]);
        assert!(by_id["r2"].contains("alpha"), "{}", by_id["r2"]);
        assert!(
            by_id["r3"].contains("picture, image/jpeg, 640x480 pixels"),
            "{}",
            by_id["r3"]
        );
        let reqs = p.requests();
        assert_eq!(reqs.len(), 3);
        assert!(pictures_in(&reqs[0]).is_empty());
        // The second request carries the picture as the file it is, in a
        // message of its own after the result of the call that read it.
        let msgs = &reqs[1].messages;
        let at = msgs.iter().position(|m| !m.images.is_empty()).unwrap();
        assert_eq!(msgs[at].role, Role::User);
        assert_eq!(
            msgs[at].content,
            format!("[picture] shot.png, 1440x900 pixels, {ATTACHED_TAIL}")
        );
        assert_eq!(msgs[at].images.len(), 1);
        assert_eq!(msgs[at].images[0].media_type, "image/png");
        assert_eq!(decoded(&msgs[at].images[0]), shot);
        assert_eq!(msgs[at - 1].role, Role::Tool);
        assert_eq!(msgs[at - 1].tool_call_id, "r1");
        assert!(
            !is_turn_start(&msgs[at]),
            "a picture is not the owner speaking"
        );
        // The third carries both, the photo after both results of its reply.
        let msgs = &reqs[2].messages;
        assert_eq!(pictures_in(&reqs[2]).len(), 2);
        let at = msgs
            .iter()
            .position(|m| {
                m.content
                    .starts_with("[picture] photo.jpg, 640x480 pixels, ")
            })
            .unwrap();
        assert_eq!(decoded(&msgs[at].images[0]), photo);
        assert_eq!(msgs[at - 1].tool_call_id, "r3");
        assert_eq!(msgs[at - 2].tool_call_id, "r2");
        // The owner's transcript says what went.
        assert_eq!(
            picture_notes(&h),
            [
                format!(
                    "picture shot.png shown to the model (as it is, {} kB)",
                    shot.len().div_ceil(1000)
                ),
                format!(
                    "picture photo.jpg shown to the model (as it is, {} kB)",
                    photo.len().div_ceil(1000)
                ),
            ]
        );
    }

    #[test]
    fn a_picture_beside_the_clone_is_read_by_its_absolute_path_and_nothing_else_is() {
        let _serial = crate::test_helpers::serial();
        let root = tempfile::tempdir().unwrap();
        let clone = root.path().join("clone");
        let art = root.path().join("artifacts");
        let tmp = root.path().join("tmp");
        let other = root.path().join("other");
        for d in [&clone, &art, &tmp, &other] {
            fs::create_dir_all(d).unwrap();
        }
        let png = picture::samples::flat_png(40, 30, [1, 2, 3]);
        fs::write(art.join("after-home.png"), &png).unwrap();
        fs::write(art.join("report.json"), "{}").unwrap();
        fs::write(tmp.join("sheet.png"), &png).unwrap();
        fs::write(other.join("secret.png"), &png).unwrap();
        fs::write(clone.join("logo.png"), &png).unwrap();
        fs::write(clone.join("notes.txt"), "alpha\n").unwrap();
        fs::create_dir_all(art.join(".hive/private")).unwrap();
        fs::write(art.join(".hive/private/key.png"), &png).unwrap();
        // A link in the artifacts folder to a picture outside it.
        #[cfg(unix)]
        std::os::unix::fs::symlink(other.join("secret.png"), art.join("link.png")).unwrap();
        #[cfg(not(unix))]
        fs::write(art.join("link.png"), &png).unwrap();
        let abs = |p: PathBuf| p.display().to_string();
        let reads = |p: &SeeingProvider| -> Vec<String> {
            pictures_in(&p.requests()[1])
                .iter()
                .map(|m| m.content.clone())
                .collect()
        };
        let p = SeeingProvider::new(
            true,
            0,
            vec![
                resp(calls(&[
                    (
                        "a1",
                        "read",
                        json!({"path": abs(art.join("after-home.png"))}),
                    ),
                    ("a2", "read", json!({"path": abs(tmp.join("sheet.png"))})),
                    ("a3", "read", json!({"path": abs(clone.join("logo.png"))})),
                    ("b1", "read", json!({"path": abs(art.join("report.json"))})),
                    ("b2", "read", json!({"path": abs(clone.join("notes.txt"))})),
                    ("b3", "read", json!({"path": abs(other.join("secret.png"))})),
                    (
                        "b4",
                        "read",
                        json!({"path": abs(art.join(".hive/private/key.png"))}),
                    ),
                    ("b5", "read", json!({"path": abs(art.join("missing.png"))})),
                    ("b6", "read", json!({"path": abs(art.join("link.png"))})),
                    (
                        "b7",
                        "read",
                        json!({"path": abs(other.join("missing.png"))}),
                    ),
                ])),
                resp(msg("SUMMARY: done")),
            ],
        );
        let env = vec![
            format!("HIVE_ARTIFACTS={}", art.display()),
            format!("TMPDIR={}", tmp.display()),
        ];
        let mut h = seeing_agent(&clone, p.clone(), |cfg| cfg.env = env);
        let got = h.run().unwrap();
        assert_eq!(got.exit_status, EXIT_SUBMITTED, "{got:?}");
        let by_id: BTreeMap<String, String> = tool_replies(&h).into_iter().collect();
        for id in ["a1", "a2", "a3"] {
            assert!(
                by_id[id].contains("picture, image/png, 40x30 pixels"),
                "{id}: {}",
                by_id[id]
            );
        }
        // Only a picture is read that way: a text file of either folder
        // is not, and nothing outside the run's folders is.
        for id in ["b1", "b2"] {
            assert!(
                by_id[id].contains(
                    "is not a PNG or JPEG picture: by its absolute path read shows a picture only"
                ),
                "{id}: {}",
                by_id[id]
            );
        }
        let outside = "must be relative and stay inside the clone (a PNG or JPEG picture is also read by its absolute path from the run's artifacts or temp folder)";
        assert!(by_id["b3"].contains(outside), "{}", by_id["b3"]);
        assert!(by_id["b4"].contains("refused by policy"), "{}", by_id["b4"]);
        assert!(
            by_id["b5"].contains("missing.png does not exist"),
            "{}",
            by_id["b5"]
        );
        #[cfg(unix)]
        assert!(by_id["b6"].contains(outside), "{}", by_id["b6"]);
        // Outside the run's folders the answer is the same whether the
        // file is there or not.
        assert!(by_id["b7"].contains(outside), "{}", by_id["b7"]);
        assert!(!by_id["b7"].contains("does not exist"), "{}", by_id["b7"]);
        // Each is named by the path it was read by.
        let shown = reads(&p);
        assert_eq!(shown.len(), if cfg!(unix) { 3 } else { 4 }, "{shown:?}");
        assert_eq!(
            shown[0],
            format!(
                "[picture] {}, 40x30 pixels, {ATTACHED_TAIL}",
                abs(art.join("after-home.png"))
            )
        );
        // The whole disk is nobody's artifacts folder, and the last value
        // of a name set twice is the one that counts.
        assert_eq!(
            picture_roots(&[
                "TMPDIR=/".to_string(),
                "HIVE_ARTIFACTS=/a".to_string(),
                "HIVE_ARTIFACTS=relative".to_string(),
            ]),
            Vec::<PathBuf>::new()
        );
        assert_eq!(
            picture_roots(&["TMPDIR=/t/1".to_string(), "TMPDIR=/t/2".to_string()]),
            [PathBuf::from("/t/2")]
        );
        // A run whose environment names no such folder reads none of it.
        let p = SeeingProvider::new(
            true,
            0,
            vec![
                resp(calls(&[(
                    "a1",
                    "read",
                    json!({"path": abs(art.join("after-home.png"))}),
                )])),
                resp(msg("SUMMARY: done")),
            ],
        );
        let mut h = seeing_agent(&clone, p.clone(), |_| {});
        h.run().unwrap();
        let replies = tool_replies(&h);
        assert!(replies[0].1.contains(outside), "{}", replies[0].1);
        assert!(reads(&p).is_empty());
    }

    #[test]
    fn a_model_that_takes_no_pictures_is_told_what_it_missed() {
        let _serial = crate::test_helpers::serial();
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("shot.png"),
            picture::samples::flat_png(200, 100, [0, 0, 0]),
        )
        .unwrap();
        // A fenced read block, the way a model without tool calls reads.
        let replies = || {
            vec![
                resp(msg("```read\nshot.png\n```")),
                resp(msg("SUMMARY: done")),
            ]
        };
        let p = SeeingProvider::new(false, 0, replies());
        let mut h = seeing_agent(dir.path(), p.clone(), |_| {});
        assert_eq!(h.run().unwrap().exit_status, EXIT_SUBMITTED);
        let reqs = p.requests();
        assert!(reqs.iter().all(|r| pictures_in(r).is_empty()));
        let told = reqs[1].messages.last().unwrap();
        assert_eq!(
            told.content,
            "[picture] shot.png was not shown: the model m is not listed by its provider as taking pictures; say so where the work depends on seeing it"
        );
        assert!(!is_turn_start(told));
        assert_eq!(
            picture_notes(&h),
            [
                "picture shot.png not shown to the model: the model m is not listed by its provider as taking pictures; say so where the work depends on seeing it"
            ]
        );
        // The same read for a model that does: the picture follows the
        // observation.
        let p = SeeingProvider::new(true, 0, replies());
        let mut h = seeing_agent(dir.path(), p.clone(), |_| {});
        assert_eq!(h.run().unwrap().exit_status, EXIT_SUBMITTED);
        let msgs = &p.requests()[1].messages;
        let shown = msgs.last().unwrap();
        assert_eq!(shown.images.len(), 1);
        assert_eq!(
            shown.content,
            format!("[picture] shot.png, 200x100 pixels, {ATTACHED_TAIL}")
        );
        let before = &msgs[msgs.len() - 2];
        assert!(
            before
                .content
                .contains("picture, image/png, 200x100 pixels"),
            "{}",
            before.content
        );
        // A model the list does not name gets the picture, as it gets an
        // image the owner attached: only a listed no is a no.
        let p = Arc::new(FakeProvider::new(replies()));
        let mut h = local_agent(dir.path(), p.clone());
        assert_eq!(h.run().unwrap().exit_status, EXIT_SUBMITTED);
        assert_eq!(pictures_in(&p.requests()[1]).len(), 1);
        // A picture that does not decode is not sent either.
        let mut broken = picture::samples::flat_png(600, 400, [1, 2, 3]);
        let end = broken.len();
        broken[end / 2..end - 12].fill(0x5A);
        fs::write(dir.path().join("shot.png"), broken).unwrap();
        let p = SeeingProvider::new(true, 0, replies());
        let mut h = seeing_agent(dir.path(), p.clone(), |_| {});
        assert_eq!(h.run().unwrap().exit_status, EXIT_SUBMITTED);
        let reqs = p.requests();
        assert!(pictures_in(&reqs[1]).is_empty());
        let told = &reqs[1].messages.last().unwrap().content;
        assert!(
            told.starts_with("[picture] shot.png was not shown: it cannot be decoded"),
            "{told}"
        );
    }

    #[test]
    fn a_tall_picture_is_scaled_and_a_range_of_its_rows_comes_at_full_size() {
        let _serial = crate::test_helpers::serial();
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("page.png"),
            picture::samples::banded_png(1200, 4000, 1000),
        )
        .unwrap();
        let p = SeeingProvider::new(
            true,
            0,
            vec![
                resp(calls(&[("r1", "read", json!({"path": "page.png"}))])),
                resp(calls(&[(
                    "r2",
                    "read",
                    json!({"path": "page.png", "start": 1001, "end": 1400}),
                )])),
                resp(calls(&[(
                    "r3",
                    "read",
                    json!({"path": "page.png", "start": 4001, "end": 4100}),
                )])),
                resp(msg("SUMMARY: done")),
            ],
        );
        let mut h = seeing_agent(dir.path(), p.clone(), |_| {});
        assert_eq!(h.run().unwrap().exit_status, EXIT_SUBMITTED);
        let reqs = p.requests();
        // Whole, it is scaled to the longest side that is sent, and the
        // message says how to get a part of it.
        let whole = pictures_in(&reqs[1])[0];
        assert_eq!(
            whole.content,
            format!(
                "[picture] page.png, 1200x4000 pixels, {ATTACHED_TAIL} It was scaled down to 470x1568 and recompressed to fit the request, so small text may not be readable and blur around fine detail is not in the file: the read tool shows a part of a picture file at full size (start and end are rows of pixels, up to 1568 at a time)."
            )
        );
        assert_eq!(whole.images[0].media_type, "image/jpeg");
        let img = image::load_from_memory(&decoded(&whole.images[0])).unwrap();
        assert_eq!((img.width(), img.height()), (470, 1568));
        // A range of rows is cut out and not scaled.
        let part = *pictures_in(&reqs[2]).last().unwrap();
        assert_eq!(
            part.content,
            format!(
                "[picture] page.png, rows 1001-1400 of 1200x4000 pixels, {ATTACHED_TAIL} It was recompressed as a JPEG to fit the request: blur or blocks around fine detail are not in the file."
            )
        );
        let img = image::load_from_memory(&decoded(&part.images[0])).unwrap();
        assert_eq!((img.width(), img.height()), (1200, 400));
        // A range past the picture says how many rows there are.
        let told = &reqs[3].messages.last().unwrap().content;
        assert_eq!(
            told,
            "[picture] page.png was not shown: it has 4000 rows of pixels; start 4001 is past the last"
        );
        assert_eq!(
            picture_notes(&h)[0],
            format!(
                "picture page.png shown to the model (scaled to 470x1568, as a JPEG of {} kB)",
                picture::attached_bytes(whole).div_ceil(1000)
            )
        );
    }

    #[test]
    fn pictures_leave_after_three_replies_and_share_the_room_of_a_request() {
        let _serial = crate::test_helpers::serial();
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("small.png"),
            picture::samples::flat_png(300, 200, [9, 9, 9]),
        )
        .unwrap();
        // Noise: nothing compresses it, so each one is cut to its share.
        let noise = picture::samples::noise_png(700, 500);
        for n in 1..=6 {
            fs::write(dir.path().join(format!("n{n}.png")), &noise).unwrap();
        }
        let read = |id: &'static str, path: &str| (id, "read", json!({ "path": path }));
        let p = SeeingProvider::new(
            true,
            0,
            vec![
                resp(calls(&[read("s", "small.png")])),
                resp(tool("echo one")),
                resp(tool("echo two")),
                resp(tool("echo three")),
                resp(calls(&[
                    read("n1", "n1.png"),
                    read("n2", "n2.png"),
                    read("n3", "n3.png"),
                    read("n4", "n4.png"),
                    read("n5", "n5.png"),
                ])),
                resp(calls(&[read("n6", "n6.png")])),
                resp(msg("SUMMARY: done")),
            ],
        );
        let mut h = seeing_agent(dir.path(), p.clone(), |_| {});
        let got = h.run().unwrap();
        assert_eq!(got.exit_status, EXIT_SUBMITTED, "{got:?}");
        let reqs = p.requests();
        assert_eq!(reqs.len(), 7);
        let small = |req: &Request| -> Message {
            req.messages
                .iter()
                .find(|m| m.content.starts_with("[picture] small.png"))
                .cloned()
                .unwrap()
        };
        // The model has the picture for its next three replies.
        for req in &reqs[1..4] {
            assert_eq!(small(req).images.len(), 1);
        }
        // Then its bytes are gone, and the message says so.
        let gone = small(&reqs[4]);
        assert!(gone.images.is_empty());
        assert_eq!(
            gone.content,
            "[picture] small.png, 300x200 pixels. This picture is no longer attached; get it again if you need to see it."
        );
        assert!(!is_turn_start(&gone));
        // Four pictures of one reply share the room, a quarter each; the
        // fifth is not shown.
        let four = pictures_in(&reqs[5]);
        assert_eq!(four.len(), 4);
        let share = picture::PICTURES_TOTAL_BYTES / 4;
        for m in &four {
            let bytes = picture::attached_bytes(m);
            assert!(bytes <= share, "{bytes} over {share}");
            assert!(m.content.contains("It was scaled down to"), "{}", m.content);
        }
        let fifth = reqs[5]
            .messages
            .iter()
            .find(|m| m.content.starts_with("[picture] n5.png"))
            .unwrap();
        assert_eq!(
            fifth.content,
            "[picture] n5.png was not shown: one reply shows 4 pictures; get it again in your next reply"
        );
        // One picture alone gets more, and the oldest make room for it.
        let last = &reqs[6];
        let n6 = last
            .messages
            .iter()
            .find(|m| m.content.starts_with("[picture] n6.png"))
            .unwrap();
        let n6_bytes = picture::attached_bytes(n6);
        assert!(
            n6_bytes > share && n6_bytes <= picture::PICTURE_MAX_BYTES,
            "{n6_bytes}"
        );
        let n1 = last
            .messages
            .iter()
            .find(|m| m.content.starts_with("[picture] n1.png"))
            .unwrap();
        assert!(n1.images.is_empty(), "the oldest left first");
        assert!(
            n1.content.ends_with(picture::PICTURE_DROPPED),
            "{}",
            n1.content
        );
        for req in &reqs {
            let bytes = picture_bytes_in(req);
            assert!(
                bytes <= picture::PICTURES_TOTAL_BYTES,
                "{bytes} bytes of pictures in one request"
            );
        }
    }

    #[test]
    fn a_picture_fits_the_room_a_request_has_under_its_budget() {
        let _serial = crate::test_helpers::serial();
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("noise.png"),
            picture::samples::noise_png(700, 500),
        )
        .unwrap();
        let budget = 400 * 1024;
        let p = SeeingProvider::new(
            true,
            0,
            vec![
                resp(calls(&[("r1", "read", json!({"path": "noise.png"}))])),
                resp(msg("SUMMARY: done")),
            ],
        );
        let mut h = seeing_agent(dir.path(), p.clone(), |cfg| {
            cfg.max_request_bytes = budget;
            cfg.context_window = 1_000_000;
        });
        assert_eq!(h.run().unwrap().exit_status, EXIT_SUBMITTED);
        let reqs = p.requests();
        assert_eq!(reqs.len(), 2);
        // Half of the budget is the pictures', as base64 on the wire.
        let bytes = picture_bytes_in(&reqs[1]);
        assert!(bytes > 0 && bytes <= budget / 2 / 4 * 3, "{bytes}");
        for req in &reqs {
            let size = estimate_request_bytes(&req.messages, &req.tools);
            assert!(size <= budget, "{size} over {budget}");
        }
        assert!(
            picture_notes(&h).iter().all(|n| !n.contains("compacted")),
            "{:?}",
            picture_notes(&h)
        );
    }

    #[test]
    fn a_request_the_provider_refuses_with_a_picture_goes_again_without_it() {
        let _serial = crate::test_helpers::serial();
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("shot.png"),
            picture::samples::flat_png(300, 200, [9, 9, 9]),
        )
        .unwrap();
        // Noise, so the bytes it travels with are what it is allowed.
        fs::write(
            dir.path().join("noise.png"),
            picture::samples::noise_png(700, 500),
        )
        .unwrap();
        // Refused for its size, a picture read again comes at half that.
        let p = SeeingProvider::new(
            true,
            408,
            vec![resp(calls(&[("r1", "read", json!({"path": "noise.png"}))]))],
        );
        let mut h = seeing_agent(dir.path(), p.clone(), |_| {});
        assert_eq!(h.run().unwrap().exit_status, EXIT_PROVIDER_ERROR);
        let reqs = p.requests();
        // The read, the request with the picture, the one without it; the
        // script has no reply left for that one, which ends the run.
        assert_eq!(reqs.len(), 3);
        let first = picture_bytes_in(&reqs[1]);
        assert!(
            first > 150_000 && first <= picture::PICTURE_MAX_BYTES,
            "{first}"
        );
        assert_eq!(h.pictures_total(), first / 2);
        assert_eq!(h.picture_limit(1), first / 2);
        for (status, advice) in [
            (400, "do not read it again as it is"),
            (408, "read it again for a smaller one, or read a part of it"),
        ] {
            let p = SeeingProvider::new(
                true,
                status,
                vec![
                    resp(calls(&[("r1", "read", json!({"path": "shot.png"}))])),
                    resp(msg("SUMMARY: done")),
                ],
            );
            let mut h = seeing_agent(dir.path(), p.clone(), |_| {});
            let got = h.run().unwrap();
            assert_eq!(got.exit_status, EXIT_SUBMITTED, "{status}: {got:?}");
            let reqs = p.requests();
            assert_eq!(reqs.len(), 3, "{status}");
            assert_eq!(pictures_in(&reqs[1]).len(), 1);
            assert!(pictures_in(&reqs[2]).is_empty());
            let told = reqs[2]
                .messages
                .iter()
                .find(|m| m.content.starts_with("[picture] shot.png"))
                .unwrap();
            assert_eq!(
                told.content,
                format!(
                    "[picture] shot.png, 300x200 pixels was not shown: the provider refused the request that carried it (copilot: the request was refused (HTTP {status})), so it was taken out; {advice}"
                )
            );
            // Nothing else of the conversation was given up for it.
            assert_eq!(reqs[2].messages.len(), reqs[1].messages.len());
            assert_eq!(
                picture_notes(&h)[1],
                format!(
                    "the provider refused the request (copilot: the request was refused (HTTP {status})); took 1 picture out of it and asking again"
                )
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_deny_rule_holds_for_a_picture_read_by_another_spelling_of_its_path() {
        let _serial = crate::test_helpers::serial();
        let root = tempfile::tempdir().unwrap();
        let real = root.path().join("real");
        let clone = real.join("clone");
        fs::create_dir_all(clone.join("secret")).unwrap();
        fs::create_dir_all(clone.join("open")).unwrap();
        let png = picture::samples::flat_png(40, 30, [1, 2, 3]);
        fs::write(clone.join("secret/plan.png"), &png).unwrap();
        fs::write(clone.join("open/logo.png"), &png).unwrap();
        // The same clone under a second name.
        let alias = root.path().join("alias");
        std::os::unix::fs::symlink(&real, &alias).unwrap();
        let cwd = clone.display().to_string();
        let by_alias = |rel: &str| alias.join("clone").join(rel).display().to_string();
        assert_eq!(
            relative_subject(&by_alias("secret/plan.png"), &cwd),
            "secret/plan.png"
        );
        assert_eq!(
            relative_subject(&clone.join("secret/plan.png").display().to_string(), &cwd),
            "secret/plan.png"
        );
        assert_eq!(
            relative_subject(&alias.display().to_string(), &cwd),
            alias.display().to_string()
        );
        assert_eq!(
            relative_subject("/no/such/file.png", &cwd),
            "/no/such/file.png"
        );
        let p = SeeingProvider::new(
            true,
            0,
            vec![
                resp(calls(&[
                    ("d1", "read", json!({"path": by_alias("secret/plan.png")})),
                    ("o1", "read", json!({"path": by_alias("open/logo.png")})),
                ])),
                resp(msg("SUMMARY: done")),
            ],
        );
        let mut h = seeing_agent(&clone, p.clone(), |_| {});
        h.set_permissions(rules(&[(false, "read(secret/*)")]));
        assert_eq!(h.run().unwrap().exit_status, EXIT_SUBMITTED);
        let by_id: BTreeMap<String, String> = tool_replies(&h).into_iter().collect();
        assert!(
            by_id["d1"].contains("refused by permission rule `deny read(secret/*)`"),
            "{}",
            by_id["d1"]
        );
        assert!(
            by_id["o1"].contains("picture, image/png, 40x30 pixels"),
            "{}",
            by_id["o1"]
        );
        let reqs = p.requests();
        let shown = pictures_in(&reqs[1]);
        assert_eq!(shown.len(), 1);
        assert!(
            shown[0].content.contains("open/logo.png"),
            "{}",
            shown[0].content
        );
    }

    /// An MCP server whose one tool answers with a text and pictures.
    struct PictureMcp(Vec<u8>);

    impl McpBackend for PictureMcp {
        fn call_tool(&mut self, name: &str, _arguments: Value) -> anyhow::Result<McpToolResult> {
            use base64::Engine;
            let data = base64::engine::general_purpose::STANDARD.encode(&self.0);
            let content = vec![
                json!({"type": "text", "text": "Took the viewport screenshot and saved it as page.png"}),
                json!({"type": "image", "mimeType": "image/png", "data": data}),
                json!({"type": "image", "mimeType": "image/png", "data": "not base64!"}),
                json!({"type": "audio", "mimeType": "audio/wav", "data": "AAAA"}),
            ];
            Ok(McpToolResult {
                is_error: false,
                text: hive_mcp::content_text(&content),
                pictures: mcp_pictures(name, &content),
            })
        }
    }

    #[test]
    fn a_picture_an_mcp_tool_returns_reaches_the_model() {
        let _serial = crate::test_helpers::serial();
        let dir = tempfile::tempdir().unwrap();
        let shot = picture::samples::flat_png(320, 200, [4, 5, 6]);
        let p = SeeingProvider::new(
            true,
            0,
            vec![
                resp(calls(&[(
                    "m1",
                    "mcp__playwright__browser_take_screenshot",
                    json!({}),
                )])),
                resp(msg("SUMMARY: done")),
            ],
        );
        let mut h = seeing_agent(dir.path(), p.clone(), |_| {});
        h.add_mcp_server(McpServerTools {
            server: "playwright".into(),
            tools: vec![tool_info("browser_take_screenshot", "Take a screenshot")],
            backend: Box::new(PictureMcp(shot.clone())),
        });
        assert_eq!(h.run().unwrap().exit_status, EXIT_SUBMITTED);
        let replies = tool_replies(&h);
        assert!(
            replies[0].1.contains("saved it as page.png")
                && replies[0].1.contains(
                    "[1 picture: a message after these results shows it to you, or says why not]"
                ),
            "{}",
            replies[0].1
        );
        let reqs = p.requests();
        let shown = pictures_in(&reqs[1]);
        assert_eq!(shown.len(), 1);
        assert_eq!(
            shown[0].content,
            format!("[picture] browser_take_screenshot picture 1, 320x200 pixels, {ATTACHED_TAIL}")
        );
        assert_eq!(decoded(&shown[0].images[0]), shot);
        // Only the image parts that are base64 count, in their order.
        let content = vec![
            json!({"type": "text", "text": "x"}),
            json!({"type": "image", "mimeType": "image/png", "data": "AAEC"}),
            json!({"type": "image", "mimeType": "image/png", "data": "***"}),
            json!({"type": "image", "mimeType": "image/jpeg", "data": " AwQF\n"}),
            json!({"type": "resource", "resource": {"blob": "AAEC"}}),
        ];
        let found = mcp_pictures("shoot", &content);
        assert_eq!(
            found,
            [
                PictureFile {
                    name: "shoot picture 1".into(),
                    data: vec![0, 1, 2],
                    rows: None
                },
                PictureFile {
                    name: "shoot picture 2".into(),
                    data: vec![3, 4, 5],
                    rows: None
                },
            ]
        );
    }

    /// The steps of kind `browser` a run left: the call as a line, what
    /// came back, how it ended and the picture it saved.
    fn browser_steps(steps: &Arc<Mutex<Vec<Step>>>) -> Vec<(String, String, Option<i32>, String)> {
        steps
            .lock()
            .unwrap()
            .iter()
            .filter(|s| s.kind == StepKind::Browser)
            .map(|s| {
                (
                    s.command.clone(),
                    s.content.clone(),
                    s.exit_code,
                    s.image.clone(),
                )
            })
            .collect()
    }

    /// The `browser` tool is offered where a session's Ui has a browser,
    /// also to a read-only run (looking at a page changes no file); not to
    /// a helper, a run with nobody at the other end, or a run whose rules
    /// forbid it whole.
    #[test]
    fn the_browser_tool_is_offered_to_a_session_that_has_a_browser() {
        let _serial = crate::test_helpers::serial();
        let dir = chat_dir();
        let offered = |h: &Agent| {
            let named = h.tool_names().iter().any(|n| n == BROWSER_TOOL);
            // What the model is offered and what the run answers to agree.
            assert_eq!(h.tools().iter().any(|t| t.name == BROWSER_TOOL), named);
            named
        };
        let p = || Arc::new(FakeProvider::new(vec![resp(msg("done"))]));
        let ui = || Some(Arc::new(Mutex::new(ScriptUi::default())));
        let steps = || Arc::new(Mutex::new(Vec::new()));

        let mut h = chat_agent(dir.path(), p(), ui(), steps());
        assert!(!offered(&h), "not until the session says it has a browser");
        h.offer_browser(true);
        assert!(offered(&h));
        // A rule for one site leaves the tool; a rule against it whole takes it.
        h.set_permissions(rules(&[(false, "browser(ads.example)")]));
        assert!(offered(&h));
        h.set_permissions(rules(&[(false, "browser")]));
        assert!(!offered(&h), "{:?}", h.tool_names());

        let mut read_only = chat_agent(dir.path(), p(), ui(), steps());
        read_only.offer_browser(true);
        read_only.cfg.read_only = true;
        assert!(offered(&read_only), "reading a page changes no file");

        let mut helper = chat_agent(dir.path(), p(), ui(), steps());
        helper.offer_browser(true);
        helper.cfg.depth = 1;
        assert!(!offered(&helper));

        let mut alone = chat_agent(dir.path(), p(), None, steps());
        alone.offer_browser(true);
        assert!(!offered(&alone));

        // A call to a tool that is not offered is an unknown tool, not a way in.
        let recorded = steps();
        let p = Arc::new(FakeProvider::new(vec![
            resp(calls(&[(
                "b1",
                BROWSER_TOOL,
                json!({"action": "open", "url": "localhost:3000"}),
            )])),
            resp(msg("done")),
        ]));
        let mut h = chat_agent(dir.path(), p, ui(), recorded.clone());
        let turn = h.turn(&CancelToken::new(), "go").unwrap();
        assert!(matches!(&turn, Turn::Reply(t) if t == "done"), "{turn:?}");
        assert!(browser_steps(&recorded).is_empty());
        let replies: BTreeMap<String, String> = tool_replies(&h).into_iter().collect();
        assert!(replies["b1"].contains("browser"), "{}", replies["b1"]);
        assert!(
            !replies["b1"].contains("<returncode>0"),
            "{}",
            replies["b1"]
        );
    }

    /// What is settled before a browser starts: a call that says too
    /// little, an address no page lives at, a web site the owner declines
    /// or a rule forbids, a web site in a lockdown, and an action with no
    /// page open. Each is one `browser` step that says what happened, and
    /// none of them starts a browser.
    #[test]
    fn a_browser_call_is_refused_in_words_before_any_browser_starts() {
        let _serial = crate::test_helpers::serial();
        let dir = chat_dir();
        let open =
            |id: &'static str, url: &str| (id, BROWSER_TOOL, json!({"action": "open", "url": url}));
        let p = Arc::new(FakeProvider::new(vec![
            resp(calls(&[
                ("bad", BROWSER_TOOL, json!({"action": "click"})),
                (
                    "none",
                    BROWSER_TOOL,
                    json!({"action": "click", "ref": "e1", "description": "Press Buy"}),
                ),
                (
                    "js",
                    BROWSER_TOOL,
                    json!({"action": "open", "url": "javascript:alert(1)"}),
                ),
                open("site", "https://shop.example/cart"),
                open("ads", "ads.example"),
                open("here", "localhost:3000"),
                ("end", BROWSER_TOOL, json!({"action": "close"})),
            ])),
            resp(msg("done")),
        ]));
        let ui = Arc::new(Mutex::new(ScriptUi {
            approvals: vec![false],
            ..ScriptUi::default()
        }));
        let steps = Arc::new(Mutex::new(Vec::new()));
        let mut h = chat_agent(dir.path(), p, Some(ui.clone()), steps.clone());
        h.offer_browser(true);
        h.set_permissions(rules(&[(false, "browser(ads.example)")]));
        let turn = h.turn(&CancelToken::new(), "go").unwrap();
        assert!(matches!(&turn, Turn::Reply(t) if t == "done"), "{turn:?}");
        let replies: BTreeMap<String, String> = tool_replies(&h).into_iter().collect();
        assert!(
            replies["bad"].contains("browser: click needs ref: the name of an element from the page's outline, such as e12"),
            "{}",
            replies["bad"]
        );
        // The owner was asked about the one web site, in words that name it.
        let seen = ui.lock().unwrap().seen.clone();
        assert_eq!(seen.len(), 1, "{seen:?}");
        assert_eq!(seen[0].tool, BROWSER_TOOL);
        assert_eq!(seen[0].summary, "open https://shop.example/cart");
        assert_eq!(
            seen[0].reason,
            "opens the web site shop.example in the session's browser"
        );
        assert_eq!(seen[0].always, "browser(shop.example)");
        assert!(
            !ui.lock().unwrap().browser_opened,
            "no browser was asked for a refused call"
        );
        let recorded = browser_steps(&steps);
        let lines: Vec<(&str, Option<i32>)> =
            recorded.iter().map(|s| (s.0.as_str(), s.2)).collect();
        assert_eq!(
            lines,
            [
                ("click e1", Some(1)),
                ("open javascript:alert(1)", Some(1)),
                ("open https://shop.example/cart", Some(126)),
                // The rule refused `ads.example` at the gate: no step of the tool's own.
                ("open http://localhost:3000/", Some(1)),
                ("close", Some(0)),
            ]
        );
        assert_eq!(
            recorded[0].1,
            "no page is open in this session's browser: open one first (action open, with url)"
        );
        assert_eq!(
            steps
                .lock()
                .unwrap()
                .iter()
                .find(|s| s.kind == StepKind::Browser)
                .unwrap()
                .title,
            "Press Buy"
        );
        assert!(
            recorded[1]
                .1
                .contains("a javascript: address is not a page the browser opens"),
            "{}",
            recorded[1].1
        );
        assert!(
            recorded[2]
                .1
                .contains("browser: declined by the user: not that"),
            "{}",
            recorded[2].1
        );
        assert_eq!(recorded[3].1, "this script has no browser");
        assert_eq!(recorded[4].1, "No browser was open.");
        assert!(
            replies["none"].starts_with("<returncode>1</returncode>"),
            "{}",
            replies["none"]
        );
        assert!(
            replies["site"].starts_with("<returncode>126</returncode>"),
            "{}",
            replies["site"]
        );
        assert!(
            replies["ads"].contains("refused by permission rule `deny browser(ads.example)`"),
            "{}",
            replies["ads"]
        );
        assert!(
            replies["end"].contains("No browser was open."),
            "{}",
            replies["end"]
        );

        // In a lockdown a web site is refused without asking anybody.
        let p = Arc::new(FakeProvider::new(vec![
            resp(calls(&[open("site", "https://shop.example/cart")])),
            resp(msg("done")),
        ]));
        let ui = Arc::new(Mutex::new(ScriptUi::default()));
        let steps = Arc::new(Mutex::new(Vec::new()));
        let mut h = chat_agent(dir.path(), p, Some(ui.clone()), steps.clone());
        h.offer_browser(true);
        h.cfg.lockdown = Some(crate::lockdown::Lockdown::new(dir.path(), "", ""));
        h.turn(&CancelToken::new(), "go").unwrap();
        assert!(ui.lock().unwrap().seen.is_empty());
        assert_eq!(
            browser_steps(&steps),
            [(
                "open https://shop.example/cart".to_string(),
                "shop.example is not on this machine, and this session is in lockdown: its browser opens pages on this machine only".to_string(),
                Some(1),
                String::new()
            )]
        );
    }

    /// The agent opens a page of this machine in the session's browser,
    /// reads it, types and clicks by the names the outline gave, and takes
    /// a picture: each call is one `browser` step with what came back, the
    /// picture lands in the session's artifacts under the name asked for
    /// and reaches the model. A web site waits for the owner's yes, which
    /// then holds for that site. Skipped where no browser a test may
    /// start is installed.
    #[test]
    fn the_agent_opens_reads_and_uses_a_page_and_takes_its_picture() {
        let _serial = crate::test_helpers::serial();
        let found = match hive_browser::chrome::find_for_tests() {
            Ok(found) => found,
            Err(why) => {
                eprintln!("skipped: {why}");
                return;
            }
        };
        let dir = chat_dir();
        let art = tempfile::tempdir().unwrap();
        let scratch = tempfile::tempdir().unwrap();
        let browser = Arc::new(
            hive_browser::Browser::start(&hive_browser::Config {
                found,
                profile: scratch.path().join("profile"),
                downloads: scratch.path().join("downloads"),
                width: 900,
                height: 600,
                fit: true,
                policy: hive_browser::guard::Policy {
                    ask_sites: true,
                    ..Default::default()
                },
                version: 0,
            })
            .expect("the browser starts"),
        );
        let server = hive_testutil::httptest::Server::new(|_| {
            hive_testutil::httptest::Response::new(200)
                .header("Content-Type", "text/html; charset=utf-8")
                .body(
                    "<!doctype html><title>Shop</title><h1 id=h>Shop</h1>\
                     <label>Email <input id=e type=email></label>\
                     <button onclick=\"document.getElementById('h').textContent='Bought for '+document.getElementById('e').value\">Buy</button>"
                        .as_bytes()
                        .to_vec(),
                )
        });
        let home = format!("{}/", server.url());
        let one = |id: &'static str, args: Value| resp(calls(&[(id, BROWSER_TOOL, args)]));
        let p = Arc::new(FakeProvider::new(vec![
            one(
                "o1",
                json!({"action": "open", "url": server.url(), "description": "Open the shop"}),
            ),
            one(
                "t1",
                json!({"action": "type", "ref": "e1", "text": "ada@example.com"}),
            ),
            one("c1", json!({"action": "click", "ref": "e2"})),
            one("r1", json!({"action": "read", "find": "Bought"})),
            one("s1", json!({"action": "screenshot", "name": "after-shop"})),
            one(
                "s2",
                json!({"action": "screenshot", "name": "../outside.png"}),
            ),
            one(
                "w1",
                json!({"action": "open", "url": "https://nowhere.invalid/a"}),
            ),
            one(
                "w2",
                json!({"action": "open", "url": "www.nowhere.invalid/b"}),
            ),
            one("x1", json!({"action": "close"})),
            one("r2", json!({"action": "read"})),
            resp(msg("done")),
        ]));
        let ui = Arc::new(Mutex::new(ScriptUi {
            decisions: vec![Approval::Always],
            browser: Some(browser.clone()),
            ..ScriptUi::default()
        }));
        let steps = Arc::new(Mutex::new(Vec::new()));
        let mut h = chat_agent(dir.path(), p.clone(), Some(ui.clone()), steps.clone());
        h.offer_browser(true);
        h.cfg
            .env
            .push(format!("HIVE_ARTIFACTS={}", art.path().display()));
        let turn = h.turn(&CancelToken::new(), "look at the shop").unwrap();
        assert!(matches!(&turn, Turn::Reply(t) if t == "done"), "{turn:?}");

        let replies: BTreeMap<String, String> = tool_replies(&h).into_iter().collect();
        let recorded = browser_steps(&steps);
        // How the two opens of a web site end is the network's to say (the
        // name is one that never resolves, but a resolver may lie): only
        // that they ran is checked.
        let lines: Vec<(&str, Option<i32>, &str)> = recorded
            .iter()
            .map(|s| {
                let code = if s.0.contains("nowhere.invalid") {
                    Some(1)
                } else {
                    s.2
                };
                (s.0.as_str(), code, s.3.as_str())
            })
            .collect();
        let opened = format!("open {home}");
        assert_eq!(
            lines,
            [
                (opened.as_str(), Some(0), ""),
                ("type e1 \"ada@example.com\"", Some(0), ""),
                ("click e2", Some(0), ""),
                ("read find \"Bought\"", Some(0), ""),
                ("screenshot after-shop", Some(0), "after-shop.png"),
                ("screenshot ../outside.png", Some(1), ""),
                ("open https://nowhere.invalid/a", Some(1), ""),
                ("open https://www.nowhere.invalid/b", Some(1), ""),
                ("close", Some(0), ""),
                ("read", Some(1), ""),
            ],
            "{recorded:#?}"
        );
        // The page as an outline, with a name on what can be acted on.
        assert_eq!(
            recorded[0].1,
            format!(
                "Page: Shop\nAddress: {home}\nSize: 900x600\n\n- heading \"Shop\" [level=1]\n- text: Email\n- textbox \"Email\" [e1]\n- button \"Buy\" [e2]"
            )
        );
        assert_eq!(
            replies["o1"],
            format!(
                "<returncode>0</returncode>\n<output>\n{}\n</output>",
                recorded[0].1
            )
        );
        assert_eq!(
            steps
                .lock()
                .unwrap()
                .iter()
                .find(|s| s.kind == StepKind::Browser)
                .unwrap()
                .title,
            "Open the shop"
        );
        // The click answers with what it changed, so no read is needed.
        assert!(
            recorded[2].1.contains(
                "- heading \"Shop\" [level=1]\n+ heading \"Bought for ada@example.com\" [level=1]"
            ),
            "{}",
            recorded[2].1
        );
        assert!(
            recorded[3]
                .1
                .contains("heading \"Bought for ada@example.com\""),
            "{}",
            recorded[3].1
        );
        // The picture: in the artifacts under the name asked for, and on
        // its way to the model after the result of the call that took it.
        let saved = art.path().join("after-shop.png");
        let png = fs::read(&saved).expect("the picture is saved");
        assert_eq!(picture::inspect(&png).unwrap(), ("image/png", (900, 600)));
        assert_eq!(
            recorded[4].1,
            format!(
                "Saved after-shop.png (900x600) in the session's artifacts, at {}: a message after these results shows it to you, or says why not",
                saved.display()
            )
        );
        let reqs = p.requests();
        let shown: Vec<&Message> = reqs[5]
            .messages
            .iter()
            .filter(|m| !m.images.is_empty())
            .collect();
        assert_eq!(
            shown.len(),
            1,
            "the request after the screenshot carries it"
        );
        assert!(
            shown[0]
                .content
                .starts_with("[picture] after-shop.png, 900x600 pixels, "),
            "{}",
            shown[0].content
        );
        assert_eq!(shown[0].images[0].media_type, "image/png");
        assert!(reqs[4].messages.iter().all(|m| m.images.is_empty()));
        // A name that would leave the artifacts folder takes no picture.
        assert!(
            recorded[5]
                .1
                .contains("\"../outside.png\" is not a file name"),
            "{}",
            recorded[5].1
        );
        assert!(!art.path().parent().unwrap().join("outside.png").exists());
        // The web site: asked once, and the owner's "always" holds for the
        // site's other names for the rest of the session.
        let seen = ui.lock().unwrap().seen.clone();
        assert_eq!(seen.len(), 1, "{seen:?}");
        assert_eq!(seen[0].summary, "open https://nowhere.invalid/a");
        assert_eq!(seen[0].always, "browser(nowhere.invalid)");
        assert!(
            browser.host_allowed("nowhere.invalid") && browser.host_allowed("www.nowhere.invalid")
        );
        assert!(!browser.host_allowed("elsewhere.invalid"));
        assert!(
            steps.lock().unwrap().iter().any(|s| s.kind == StepKind::Note
                && s.content == "permission: allow browser(nowhere.invalid) for the rest of the session"),
        );
        // Where there is no such site that is said as what happened.
        if recorded[6].2 == Some(1) {
            assert!(
                recorded[6]
                    .1
                    .starts_with("https://nowhere.invalid/a did not open: "),
                "{}",
                recorded[6].1
            );
        }
        // Closed by the agent; after that there is no page to read.
        assert_eq!(
            recorded[8].1,
            "The browser is closed. What it was signed in to is kept for this session."
        );
        assert!(!browser.is_open());
        assert!(
            recorded[9]
                .1
                .starts_with("no page is open in this session's browser"),
            "{}",
            recorded[9].1
        );
    }
}
