//! The conversations the owner holds with an agent from the hub (`/chat`):
//! one row per conversation, one per message either way. The steps a turn
//! took are the harness session's (`harness_steps`), reached through
//! `session_id`; a conversation outlives its harness sessions (a hub
//! restart starts a new one with the messages carried over).
use crate::Column;

/// The newest status required in the conversations CHECK, for both schema probes.
pub(crate) const CHAT_STATUS_MARKER: &str = "'decision'";

pub const CHAT_DDL: &[&str] = &[
    r####"CREATE TABLE IF NOT EXISTS conversations (
  id TEXT PRIMARY KEY,                 -- chat-YYYYMMDDTHHMMSS-xxxxxx
  title TEXT NOT NULL DEFAULT '',
  project TEXT NOT NULL DEFAULT '',    -- '' = not attached yet; the agent decides
  cwd TEXT NOT NULL DEFAULT '',        -- where the agent works
  branch TEXT NOT NULL DEFAULT '',     -- hive/chat-<id> once a worktree exists
  status TEXT NOT NULL DEFAULT 'idle' CHECK (status IN ('idle','running','waiting','decision','ended','closed','archived')),
  session_id TEXT NOT NULL DEFAULT '', -- the current harness session
  provider TEXT NOT NULL DEFAULT '',
  model TEXT NOT NULL DEFAULT '',
  reasoning TEXT NOT NULL DEFAULT '',  -- effort the agent runs with; '' = the provider's default
  auto_approve INTEGER NOT NULL DEFAULT 1,
  created_by TEXT NOT NULL DEFAULT '',
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL,
  last_at TEXT NOT NULL DEFAULT '',    -- the newest message either way
  turns INTEGER NOT NULL DEFAULT 0,
  cost REAL NOT NULL DEFAULT 0,
  note TEXT NOT NULL DEFAULT '',       -- why it ended or waits, one line
  parent TEXT NOT NULL DEFAULT '',     -- the conversation this one is a sub-conversation of; '' = top level
  title_owner INTEGER NOT NULL DEFAULT 0, -- 1 once the owner named it by hand; the agent then leaves the title
  lockdown INTEGER NOT NULL DEFAULT 0, -- 1 = sandbox: the agent works offline, confined to its worktree
  mode TEXT NOT NULL DEFAULT 'code',   -- code = a project's code on a branch; work = desk work on the owner's files
  folder TEXT NOT NULL DEFAULT '',     -- work: the folder the owner picked; '' = a folder of the session's own
  work_project TEXT NOT NULL DEFAULT '', -- work: the Work project (work_projects.id) the session belongs to; '' = none
  reusable_job TEXT NOT NULL DEFAULT '', -- original job of a reusable Work agent; '' = ordinary session
  task_id TEXT NOT NULL DEFAULT ''     -- the task that is this session's work (tasks.origin = session:<id>); '' = none
);"####,
    r####"CREATE TABLE IF NOT EXISTS conversation_messages (
  conversation_id TEXT NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
  n INTEGER NOT NULL,
  at TEXT NOT NULL,
  role TEXT NOT NULL CHECK (role IN ('user','assistant','question','answer','approval','note')),
  content TEXT NOT NULL,
  extra TEXT NOT NULL DEFAULT '{}',    -- JSON: session, steps range, tool, decision
  PRIMARY KEY (conversation_id, n)
);"####,
    "CREATE INDEX IF NOT EXISTS idx_conversations_updated ON conversations(status, updated_at);",
    r####"CREATE TABLE IF NOT EXISTS work_projects (
  id TEXT PRIMARY KEY,                 -- WP-001
  name TEXT NOT NULL,
  folder TEXT NOT NULL DEFAULT '',     -- the folder its sessions start in; '' = each session picks
  note TEXT NOT NULL DEFAULT '',       -- the owner's words on what the project is about
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL
);"####,
    r####"CREATE TABLE IF NOT EXISTS work_automations (
  id INTEGER PRIMARY KEY AUTOINCREMENT, -- never reuse an id a cancellation or a wake could still name
  conversation_id TEXT NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
  title TEXT NOT NULL,
  prompt TEXT NOT NULL,
  schedule TEXT NOT NULL,              -- canonical JSON from the harness
  next_at INTEGER NOT NULL,            -- UTC epoch seconds
  UNIQUE (conversation_id, prompt, schedule)
);"####,
    "CREATE INDEX IF NOT EXISTS idx_work_automations_due ON work_automations(next_at);",
    r####"CREATE TRIGGER IF NOT EXISTS work_automations_archive AFTER UPDATE OF status ON conversations
WHEN NEW.status = 'archived' BEGIN
  DELETE FROM work_automations WHERE conversation_id = NEW.id;
END;"####,
];

/// Columns added after the first cut; `ensure_records` adds them to an
/// older table. `reasoning`: the effort the owner picks per conversation.
/// `parent`: the conversation a sub-conversation reports to.
pub const CHAT_COLUMNS: &[Column] = &[
    Column {
        table: r####"conversations"####,
        name: r####"reasoning"####,
        ddl: r####"TEXT NOT NULL DEFAULT ''"####,
    },
    Column {
        table: r####"conversations"####,
        name: r####"parent"####,
        ddl: r####"TEXT NOT NULL DEFAULT ''"####,
    },
    Column {
        table: r####"conversations"####,
        name: r####"title_owner"####,
        ddl: r####"INTEGER NOT NULL DEFAULT 0"####,
    },
    Column {
        table: r####"conversations"####,
        name: r####"lockdown"####,
        ddl: r####"INTEGER NOT NULL DEFAULT 0"####,
    },
    Column {
        table: r####"conversations"####,
        name: r####"mode"####,
        ddl: r####"TEXT NOT NULL DEFAULT 'code'"####,
    },
    Column {
        table: r####"conversations"####,
        name: r####"folder"####,
        ddl: r####"TEXT NOT NULL DEFAULT ''"####,
    },
    Column {
        table: r####"conversations"####,
        name: r####"work_project"####,
        ddl: r####"TEXT NOT NULL DEFAULT ''"####,
    },
    Column {
        table: r####"conversations"####,
        name: r####"reusable_job"####,
        ddl: r####"TEXT NOT NULL DEFAULT ''"####,
    },
    Column {
        table: r####"conversations"####,
        name: r####"task_id"####,
        ddl: r####"TEXT NOT NULL DEFAULT ''"####,
    },
];
