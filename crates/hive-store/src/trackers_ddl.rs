/// Issue trackers (Jira, GitHub, GitLab, Azure DevOps) whose open issues
/// become tasks, and the link between each imported issue and its task.
///
/// `kind` and `auth` carry no CHECK: the catalogue of kinds lives in code
/// (`TRACKER_KINDS`, hive-trackers), and a CHECK would need the table rebuilt
/// every time a kind is added.
pub const TRACKERS_DDL: &[&str] = &[
    r####"CREATE TABLE IF NOT EXISTS trackers (
  id TEXT PRIMARY KEY,                -- TRK-001
  name TEXT NOT NULL UNIQUE,          -- slug [a-z0-9][a-z0-9-]*
  kind TEXT NOT NULL,                 -- jira-cloud, jira-dc, github, gitlab, azure-devops
  project TEXT NOT NULL,              -- the Hive project its tasks are filed in
  url TEXT NOT NULL,                  -- the site or API address, no trailing slash
  scope TEXT NOT NULL DEFAULT '',     -- Jira project key, owner/repo, group/project, Azure project
  filter TEXT NOT NULL DEFAULT '',    -- Jira: a JQL condition; the others: labels or tags, comma-separated
  auth TEXT NOT NULL DEFAULT 'none',  -- none, basic, bearer
  auth_user TEXT NOT NULL DEFAULT '', -- basic: the user or email; may be empty (a token alone)
  secret_ref TEXT NOT NULL DEFAULT '', -- hive_cred reference, never the secret
  status TEXT NOT NULL DEFAULT 'enabled' CHECK (status IN ('enabled','disabled')),
  every_minutes INTEGER NOT NULL DEFAULT 15, -- least minutes between two reads
  max_open INTEGER NOT NULL DEFAULT 10,      -- most of its tasks open at once
  priority INTEGER NOT NULL DEFAULT 10,      -- the priority its tasks are filed with
  last_sync_at TEXT NOT NULL DEFAULT '',
  last_sync_ok INTEGER,
  last_sync_note TEXT NOT NULL DEFAULT '',
  next_sync_at TEXT NOT NULL DEFAULT '',
  failures INTEGER NOT NULL DEFAULT 0,      -- reads that failed in a row; each one doubles the wait
  sync_until TEXT NOT NULL DEFAULT '',      -- a read of it is running until then: the daemon and the console never read it at once
  created_by TEXT NOT NULL,
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL
);"####,
    r####"CREATE INDEX IF NOT EXISTS trackers_project ON trackers (project, status, next_sync_at);"####,
    r####"CREATE TABLE IF NOT EXISTS tracker_links (
  tracker_id TEXT NOT NULL,           -- TRK-001
  external_id TEXT NOT NULL,          -- the tracker's own id of the issue, stable across renames
  project TEXT NOT NULL,              -- the Hive project of the task, so a forgotten project takes its links
  key TEXT NOT NULL,                  -- what people call the issue: SHOP-42, repo#17, AB#301
  url TEXT NOT NULL DEFAULT '',       -- the issue's page for a person
  task_id TEXT NOT NULL DEFAULT '',   -- TASK-NNN
  title TEXT NOT NULL DEFAULT '',     -- the issue's title as last read
  status TEXT NOT NULL DEFAULT '',    -- the tracker's own status word as last read
  state TEXT NOT NULL DEFAULT 'open' CHECK (state IN ('open','closed','gone')),
  digest TEXT NOT NULL DEFAULT '',    -- hash of the title and text the task was last written from
  first_seen_at TEXT NOT NULL,
  last_seen_at TEXT NOT NULL,
  PRIMARY KEY (tracker_id, external_id)
);"####,
    r####"CREATE INDEX IF NOT EXISTS tracker_links_task ON tracker_links (task_id);"####,
    r####"CREATE INDEX IF NOT EXISTS tracker_links_project ON tracker_links (project, url);"####,
];
