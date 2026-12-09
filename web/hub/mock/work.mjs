// Work mode in the mock, as the hub answers it: Work sessions (one agent on
// a person's files, in a folder they pick), what each made or changed, the
// file a session's folder holds, putting an original back, opening a file on
// the machine Hive runs on, and which tools a mode may use.
// Pure (no server state, no clock, no disk) so mock/work.test.mjs can drive
// it; server.mjs keeps the sessions in memory and wires the routes.

const MIN = 60_000;
const iso = (ms) => new Date(ms).toISOString().replace(/\.\d{3}Z$/, "Z");

// ----- modes ----------------------------------------------------------------

// A session without a mode is a Code session (it is older than Work mode).
export const modeOfSession = (c) => (c && c.mode === "work" ? "work" : "code");

// GET chat?mode=work|code: only that mode's sessions; no mode, all of them.
export function sessionsOfMode(conversations, mode) {
  if (mode !== "work" && mode !== "code") return conversations;
  return conversations.filter((c) => modeOfSession(c) === mode);
}

export const MCP_MODES = [
  { name: "code", explain: "Sessions and agents that work on your software projects." },
  { name: "work", explain: "Work sessions, on your files." },
  { name: "both", explain: "Every session, in Code and in Work." },
];

// A server without a mode is a Code tool.
export const mcpModeOf = (s) => (s && (s.mode === "work" || s.mode === "both") ? s.mode : "code");

// What the hub refuses about a server's mode, as [error, why, fix]; null when it is fine.
export function mcpModeRefusal(row) {
  if (row.mode !== undefined && !MCP_MODES.some((m) => m.name === row.mode))
    return ["Invalid mode " + row.mode, "mode is one of " + MCP_MODES.map((m) => m.name).join(", "), "Pick Code, Work or Both."];
  if (row.mode === "work" && row.project)
    return ["A Work tool is for no single project", row.name + " names the project " + row.project + ", and Work sessions have no project.", "Leave the project empty, or pick Code or Both."];
  return null;
}

// The Work tools the mock starts with, and the catalogue's Work entries.
export const WORK_TOOLS = [
  {
    name: "excel",
    title: "Excel",
    about: "Excel workbooks on this computer: create them, read and write cells and formulas, format, add charts and pivot tables. Excel itself is not needed.",
    docs: "https://github.com/haris-musa/excel-mcp-server",
    command: "uvx",
    args: ["excel-mcp-server", "stdio"],
  },
  {
    name: "markitdown",
    title: "Read documents (MarkItDown)",
    about: "Reads PDF, Word, Excel and PowerPoint files as text, so an agent can work with what they say. It only reads. The first start downloads about 700 MB.",
    docs: "https://github.com/microsoft/markitdown",
    command: "uvx",
    args: ["markitdown-mcp"],
  },
  {
    name: "duckdb",
    title: "Data files (DuckDB)",
    about: "Totals, joins and filters over CSV, Excel and Parquet files with SQL, for data too big to read by eye.",
    docs: "https://github.com/motherduckdb/mcp-server-motherduck",
    command: "uvx",
    args: ["mcp-server-motherduck", "--db-path", ":memory:", "--read-write"],
  },
];

// The catalogue's entry of a Work tool (GET toolkit `catalog.tools`).
export const workCatalogTool = (t) => ({ name: t.name, title: t.title, about: t.about, docs: t.docs, transport: "stdio", auth: "none", shared: true, mode: "work" });

// A registered server row for a Work tool, as GET mcp lists it.
export function workServer(t, id, at) {
  return {
    id,
    name: t.name,
    project: "",
    mode: "work",
    transport: "stdio",
    command: t.command,
    args: t.args,
    url: "",
    auth: "none",
    auth_header: "Authorization",
    secret_ref: "",
    env: {},
    note: t.about,
    status: "enabled",
    last_check_at: at,
    last_check_ok: true,
    last_check_note: "connected",
    created_by: "owner",
    created_at: at,
    updated_at: at,
  };
}

// ----- folders --------------------------------------------------------------

// Why the hub will not start a Work session in a folder, as
// [status, error, why, fix]; null when it will. `about` is what the machine
// says of the path: whether it is there, the project registered on it, the
// project it sits inside, and the home folder.
export function folderRefusal(folder, about) {
  if (!/^(\/|[A-Za-z]:[\\/])/.test(folder))
    return [400, "The folder must be a full path", folder + " does not start at the top of the disk.", "Pick the folder with the folder button, or write its full path."];
  if (!about.exists) return [400, "That folder is not there", folder + " does not exist on the machine Hive runs on.", "Pick a folder that exists."];
  const wide = (what) => [400, what, "An agent in a work session can change every file under its folder.", "Pick the folder that holds the files for this work, such as a folder inside Documents."];
  const at = folder.replace(/\/+$/, "") || "/";
  if (at === "/") return wide("The whole disk is too much for one session");
  if (about.home) {
    if (at === about.home) return wide("Your home folder is too much for one session");
    if (about.home.startsWith(at + "/")) return wide("That folder holds your whole home folder");
    const hive = about.home + "/.hive";
    if (at === hive || at.startsWith(hive + "/"))
      return [400, "That folder is Hive's own", hive + " is where Hive keeps its store and its work.", "Pick a folder with your documents in it."];
  }
  const project = about.registered || about.inside;
  if (project)
    return [400, "That folder is project " + project + "'s code", (about.root || folder) + " is a project's checkout: its agents work there on branches, in Code.", "Switch to Code for that project, or pick a folder with your documents in it."];
  return null;
}

// What the hub answers through the team front, or to a console on another
// machine: the owner's files stay on the machine Hive runs on.
export const FOLDER_REMOTE = [
  403,
  "A folder is picked on the machine that runs Hive",
  "The request names a folder on that machine's disk and did not come from a console on it.",
  "Open the console on 127.0.0.1 on that machine, or start the session without a folder.",
];
const offMachine = (what) => [
  403,
  what + " on the machine that runs Hive",
  "The files of a work session are the owner's own, so the team front does not serve or change them.",
  "Open the console on 127.0.0.1 on that machine.",
];
export const DOWNLOAD_REMOTE = offMachine("Files are downloaded");
export const RESTORE_REMOTE = offMachine("A file is put back");
export const OPEN_REMOTE = [
  403,
  "Files are opened on the machine that runs Hive",
  "Opening a file starts its program on that machine's screen, and this console is not on it.",
  "Open the console on 127.0.0.1 on that machine, or download the file.",
];
// A session that works on a project's code has no folder of files.
export const notWork = (id) => [409, "This is not a work session", "Session " + id + " works on a project's code; its changes are on its branch.", "Open the session's Changes."];

// ----- files ----------------------------------------------------------------

// What the hub opens with its app: documents and pictures. Anything else -
// a file that could run as a program among them - is shown in its folder.
const OPENS = new Set(["xlsx", "xls", "docx", "doc", "pptx", "ppt", "pdf", "csv", "tsv", "txt", "md", "rtf", "json", "png", "jpg", "jpeg", "gif", "webp", "heic", "svg"]);
const ext = (path) => {
  const name = String(path).split("/").pop() || "";
  const dot = name.lastIndexOf(".");
  return dot > 0 ? name.slice(dot + 1).toLowerCase() : "";
};

// A path inside the session's folder: relative, no step out of it.
export function safeRel(path) {
  const p = typeof path === "string" ? path.trim() : "";
  if (!p) return "";
  if (p.startsWith("/") || p.startsWith("\\") || /^[A-Za-z]:/.test(p)) return null;
  if (p.split(/[\\/]/).some((seg) => seg === ".." || seg === "")) return null;
  return p;
}

// The hub's statuses: 404 a file or an original that is not there, 409 the
// session's folder itself is gone, 400 a path that is no file inside it.
const noFile = (rel) => [404, "There is no file " + rel + " in the session's folder", "it was moved, renamed or removed.", "reload the list of files."];
const noOriginal = (rel) => [
  404,
  "There is no original of " + rel,
  "Hive keeps a file as it was when the session started, and this one was not there then or was too big to keep.",
  "Look in the session's artifacts for a copy the agent kept.",
];
const badPath = (path) => [
  400,
  !String(path ?? "").trim() ? "No file was named" : /(^|[\\/])\.\.([\\/]|$)/.test(path) ? path + " leads out of the session's folder" : path + " is not a file inside the session's folder",
  "The path must name a file inside the session's folder.",
  "Pick a file from the session's list of files.",
];
const folderGone = (files) => [
  409,
  "The folder of this session is not there: " + files.folder,
  "it was moved, renamed or is on a disk that is not connected.",
  "put the folder back or connect the disk, then try again.",
];

// POST chat/{id}/open: { ok, revealed } or a refusal [status, error, why, fix].
// path "" is the folder itself.
export function openFile(files, path, reveal, remote = false) {
  if (remote) return OPEN_REMOTE;
  if (files.missing) return folderGone(files);
  if (path === "" || path === undefined || path === null) return { ok: true, revealed: false };
  const rel = safeRel(path);
  if (rel === null) return badPath(path);
  const f = files.changed.find((x) => x.path === rel);
  if (!f || f.state === "removed") return noFile(rel);
  return { ok: true, revealed: !!reveal || !OPENS.has(ext(rel)) };
}

const TYPES = { csv: "text/csv; charset=utf-8", txt: "text/plain; charset=utf-8", md: "text/markdown; charset=utf-8", json: "application/json", pdf: "application/pdf", png: "image/png", jpg: "image/jpeg", jpeg: "image/jpeg" };

// GET chat/{id}/file?path=REL[&original=1]: { name, type, body } or a refusal.
// The mock has no folder on disk: the body is a stand-in that says which
// file it stands for, so a download can be told from its original.
export function fileBody(files, path, original) {
  const rel = safeRel(path);
  if (rel === null || rel === "") return badPath(path ?? "");
  const f = files.changed.find((x) => x.path === rel);
  if (original) {
    if (!f || !f.original) return noOriginal(rel);
  } else {
    if (files.missing) return folderGone(files);
    if (!f || f.state === "removed") return noFile(rel);
  }
  const name = rel.split("/").pop();
  return {
    name: original ? "original-" + name : name,
    type: TYPES[ext(rel)] ?? "application/octet-stream",
    body: "Mock stand-in for " + (original ? "the original of " : "") + files.folder + "/" + rel + "\n",
  };
}

// POST chat/{id}/restore: the files after the original is back, or a refusal.
// A file that is back as it was no longer differs from the folder the
// session started with, so it leaves the list.
export function restoreFile(files, path) {
  const rel = safeRel(path);
  if (rel === null || rel === "") return badPath(path ?? "");
  if (files.missing) return folderGone(files);
  const f = files.changed.find((x) => x.path === rel);
  if (!f || !f.original) return noOriginal(rel);
  return { files: { ...files, changed: files.changed.filter((x) => x.path !== rel) } };
}

// The notes the hub writes into a Work session's transcript: what it kept
// of the folder when the session started, and a file the owner put back.
export const keptNote = (state, files, size) =>
  state === "kept"
    ? "Kept the folder as it is now (" + files + ", " + size + "). A file this session changes or removes can be put back from Files."
    : "This folder is too big to keep a copy of (" + files + ", " + size + "), so a file cannot be put back from Files. The agent is told to save its own copy of each file before it changes it.";
export const putBackNote = (rel) => "You put " + rel + " back as it was before this session.";

// GET work/files: the Work sessions, newest first, with what each made or changed.
export function workFilesList(details) {
  const rows = details
    .filter((d) => d && d.files && modeOfSession(d.conversation) === "work")
    .map((d) => ({
      id: d.conversation.id,
      title: d.conversation.title,
      status: d.live?.status || d.conversation.status,
      last_at: d.conversation.last_at,
      folder: d.files.folder,
      own: d.files.own,
      originals: d.files.originals,
      truncated: d.files.truncated,
      missing: d.files.missing === true,
      changed: d.files.changed,
      artifacts: (d.artifacts ?? []).map((a) => ({ name: a.name, size: a.size, at: a.modified ?? a.at ?? "" })),
    }));
  return { sessions: rows.sort((a, b) => (b.last_at || "").localeCompare(a.last_at || "") || b.id.localeCompare(a.id)) };
}

// ----- a new session --------------------------------------------------------

// The session POST chat starts with mode "work": no project, no branch, the
// picked folder (or one of its own), and nothing changed yet.
export function newWorkSession({ id, at, text, folder, body, home }) {
  const firstLine = text.split("\n").find((l) => l.trim())?.trim() ?? text;
  const own = !folder;
  const where = own ? home + "/.hive/work/chat/" + id + "/files" : folder;
  const conversation = {
    id,
    title: firstLine.length > 120 ? firstLine.slice(0, 119) + "\u2026" : firstLine,
    project: "",
    mode: "work",
    folder: own ? "" : folder,
    cwd: where,
    branch: "",
    status: "idle",
    session_id: "",
    provider: "copilot",
    model: String(body.model ?? ""),
    reasoning: String(body.reasoning ?? ""),
    auto_approve: body.auto_approve !== false,
    lockdown: body.lockdown === true,
    created_by: "owner",
    created_at: at,
    updated_at: at,
    last_at: at,
    turns: 0,
    cost: 0,
    note: "",
    parent: "",
  };
  return {
    conversation,
    live: { status: "idle", note: "", stream: "", pending: null, queued: [], steered: [], background: [], turn_from: 0, turn_started_at: "", auto_approve: conversation.auto_approve, lockdown: conversation.lockdown, version: 1, session_id: "" },
    session_id: "",
    messages: [
      { conversation_id: id, n: 1, at, role: "user", content: text, extra: {} },
      // A picked folder is kept as it is before the agent touches it.
      ...(own ? [] : [{ conversation_id: id, n: 2, at, role: "note", content: keptNote("kept", "12 files", "1.8 MB"), extra: { originals: "kept" } }]),
    ],
    since: 0,
    steps: [],
    after: 0,
    artifacts: [],
    changes: null,
    files: { folder: where, own, originals: own ? "none" : "kept", truncated: false, missing: false, changed: [] },
    parent_title: "",
    children: [],
  };
}

// ----- the fixtures ---------------------------------------------------------

export const WORK_IDS = {
  finance: "chat-20261205T101500-f1a4ce",
  boardPack: "chat-20261204T160000-b0a2d9",
  invoices: "chat-20261205T094000-c7e113",
  scans: "chat-20261202T083000-9d3e57",
};

// The Work sessions, timed from `nowIso` so the list reads the same on any
// day: one running in a picked folder with changed files, one finished in a
// folder of its own with a new document and artifacts, one waiting on a
// question in a folder too big to keep a copy of, and an older one whose
// folder is not there any more.
export function workFixtures(nowIso, home = "/home/owner") {
  const now = Date.parse(nowIso);
  const ago = (min) => iso(now - Math.round(min * MIN));
  const sessions = {};

  function add({ id, title, folder, status, created, last, turns, cost, model = "", note = "", live, messages, steps, artifacts = [], files }) {
    const session_id = "run-" + id.slice(5, 13) + "-work-" + id.slice(-6) + "-1";
    const conversation = {
      id,
      title,
      project: "",
      mode: "work",
      folder,
      cwd: files.folder,
      branch: "",
      status,
      session_id,
      provider: "copilot",
      model,
      reasoning: "",
      auto_approve: true,
      lockdown: false,
      created_by: "owner",
      created_at: ago(created),
      updated_at: ago(last),
      last_at: ago(last),
      turns,
      cost,
      note,
      parent: "",
    };
    sessions[id] = {
      conversation,
      live: { status, note, stream: "", pending: null, queued: [], steered: [], background: [], turn_from: 0, turn_started_at: "", auto_approve: true, lockdown: false, version: steps.length + 1, session_id, ...live },
      session_id,
      messages: messages.map((m, i) => ({ conversation_id: id, n: i + 1, extra: {}, ...m })),
      since: 0,
      steps: steps.map((s, i) => ({ session_id, n: i, command: "", exit_code: null, duration_ms: 0, prompt_tokens: 0, completion_tokens: 0, model: "", ...s })),
      after: steps.length ? steps.length - 1 : 0,
      artifacts,
      changes: null,
      files,
      parent_title: "",
      children: [],
    };
  }

  // Running, in the owner's Finance folder: a changed workbook that can be put back.
  // The finance session's plan as the plan tool records it: `done` items
  // ticked, item `doing` in progress.
  const PLAN = ["Read the workbook", "Total the revenue by region", "Write the totals to a file of their own", "Move the old totals file out of the way", "Add a chart beside the totals"];
  const plan = (done, doing) => "plan: " + done + "/" + PLAN.length + " done\n" + PLAN.map((t, i) => "- [" + (i < done ? "x" : i === doing ? "~" : " ") + "] " + t).join("\n");

  add({
    id: WORK_IDS.finance,
    title: "Total the Q3 revenue by region and add a chart",
    folder: home + "/Documents/Finance",
    status: "running",
    created: 12,
    last: 0.6,
    turns: 1,
    cost: 0.3,
    model: "claude-sonnet-4.5",
    live: { stream: "The totals by region are in a new Summary sheet. Adding the chart next to them now.", turn_started_at: ago(2.2) },
    messages: [
      { at: ago(12), role: "user", content: "In Q3-sales.xlsx, total the revenue by region and add a chart. Keep the old totals file out of the way." },
      { at: ago(11.9), role: "note", content: keptNote("kept", "38 files", "4.6 MB"), extra: { originals: "kept" } },
    ],
    // What a real Work session's steps look like: a plan it keeps ticking,
    // commands with the agent's own words for them, and tool calls.
    steps: [
      { at: ago(2.1), kind: "assistant", content: "I'll read the workbook first to see how the sales rows are laid out.", duration_ms: 1800, prompt_tokens: 2140, completion_tokens: 38, model: "claude-sonnet-4.5" },
      { at: ago(2.08), kind: "plan", content: plan(0, 0), command: plan(0, 0) },
      { at: ago(2.05), kind: "command", title: "List the files in the Finance folder", content: "ls -la ~/Documents/Finance && find ~/Documents/Finance -maxdepth 2 -name '*.csv'", command: "ls -la ~/Documents/Finance && find ~/Documents/Finance -maxdepth 2 -name '*.csv'" },
      { at: ago(2.04), kind: "observation", content: "total 312\n-rw-r--r--  1 owner  staff  148212 Q3-sales.xlsx\n-rw-r--r--  1 owner  staff    2210 old-totals.csv", exit_code: 0, duration_ms: 140 },
      { at: ago(2.0), kind: "mcp", content: 'mcp__excel__read_data_from_excel {"filepath":"Q3-sales.xlsx","sheet_name":"Sales"}', command: "mcp__excel__read_data_from_excel" },
      { at: ago(1.9), kind: "observation", content: "Sales: 1,284 rows, columns Date, Region, Product, Units, Revenue. Regions: North, South, East, West.", exit_code: 0, duration_ms: 640 },
      { at: ago(1.85), kind: "plan", content: plan(1, 1), command: plan(1, 1) },
      { at: ago(1.6), kind: "mcp", content: 'mcp__excel__create_pivot_table {"filepath":"Q3-sales.xlsx","sheet_name":"Sales","rows":["Region"],"values":["Revenue"]}', command: "mcp__excel__create_pivot_table" },
      { at: ago(1.5), kind: "observation", content: "Summary sheet written: North 412,300; South 388,950; East 501,120; West 297,640.", exit_code: 0, duration_ms: 910 },
      { at: ago(1.1), kind: "mcp", content: 'mcp__excel__write_data_to_excel {"filepath":"Q3-by-region.xlsx","sheet_name":"By region"}', command: "mcp__excel__write_data_to_excel" },
      { at: ago(1.0), kind: "observation", content: "Q3-by-region.xlsx written (4 rows).", exit_code: 0, duration_ms: 520 },
      { at: ago(0.95), kind: "command", title: "Move the old totals file into an archive folder", content: "mkdir -p ~/Documents/Finance/archive && mv ~/Documents/Finance/old-totals.csv ~/Documents/Finance/archive/", command: "mkdir -p ~/Documents/Finance/archive && mv ~/Documents/Finance/old-totals.csv ~/Documents/Finance/archive/" },
      { at: ago(0.9), kind: "observation", content: "", exit_code: 0, duration_ms: 90 },
      { at: ago(0.85), kind: "plan", content: plan(4, 4), command: plan(4, 4) },
      { at: ago(0.7), kind: "mcp", content: 'mcp__excel__create_chart {"filepath":"Q3-sales.xlsx","sheet_name":"Summary","chart_type":"bar"}', command: "mcp__excel__create_chart" },
    ],
    files: {
      folder: home + "/Documents/Finance",
      own: false,
      originals: "kept",
      truncated: false,
      missing: false,
      changed: [
        { path: "Q3-sales.xlsx", state: "changed", size: 148_212, at: ago(0.7), original: true },
        { path: "Q3-by-region.xlsx", state: "added", size: 9_840, at: ago(1.0), original: false },
        { path: "charts/revenue-by-region.png", state: "added", size: 41_377, at: ago(0.8), original: false },
        { path: "archive/old-totals.csv", state: "removed", size: 0, at: "", original: true },
      ],
    },
  });

  // Finished, in a folder of its own: a new Word file and what the agent left beside it.
  add({
    id: WORK_IDS.boardPack,
    title: "Summarise the board pack as a one-page Word file",
    folder: "",
    status: "closed",
    created: 26 * 60,
    last: 25.5 * 60,
    turns: 2,
    cost: 0.5,
    note: "The summary is in Board-pack-summary.docx: five points and the three numbers the board asked about.",
    live: { status: "closed", note: "The summary is in Board-pack-summary.docx: five points and the three numbers the board asked about." },
    messages: [
      { at: ago(26 * 60), role: "user", content: "Read the board pack I attached and write me a one-page summary as a Word file." },
      { at: ago(25.6 * 60), role: "assistant", content: "The summary is in **Board-pack-summary.docx**: five points and the three numbers the board asked about (revenue, churn, runway). The key points are in `key-points.md` too, if you want to paste them into an email." },
      { at: ago(25.5 * 60), role: "note", content: "The agent finished this conversation: The summary is in Board-pack-summary.docx.", extra: { closed: "agent" } },
    ],
    steps: [
      { at: ago(26 * 60 - 1), kind: "mcp", content: 'mcp__markitdown__convert_to_markdown {"uri":"file:///home/owner/.hive/work/chat/chat-20261204T160000-b0a2d9/attachments/board-pack.pdf"}', command: "mcp__markitdown__convert_to_markdown" },
      { at: ago(26 * 60 - 2), kind: "observation", content: "board-pack.pdf: 38 pages read as text.", exit_code: 0, duration_ms: 4200 },
      { at: ago(25.7 * 60), kind: "assistant", content: "Writing the summary to Board-pack-summary.docx.", duration_ms: 2100, prompt_tokens: 18400, completion_tokens: 520, model: "claude-sonnet-4.5" },
    ],
    artifacts: [
      { name: "key-points.md", size: 612, modified: ago(25.6 * 60) },
      { name: "summary-preview.txt", size: 1480, modified: ago(25.6 * 60) },
    ],
    files: {
      folder: home + "/.hive/work/chat/" + WORK_IDS.boardPack + "/files",
      own: true,
      originals: "none",
      truncated: false,
      missing: false,
      changed: [{ path: "Board-pack-summary.docx", state: "added", size: 23_904, at: ago(25.6 * 60), original: false }],
    },
  });

  // Waiting on a question, in a folder too big to keep a copy of: nothing changed yet.
  const question = "Downloads holds 212 PDF files and 31 of them look like invoices. Which ones should the list cover?";
  const choices = ["This year's - the 19 invoices dated 2026", "All 31 - every file that looks like an invoice", "Let me pick - show me the 31 names first"];
  add({
    id: WORK_IDS.invoices,
    title: "List the invoices in Downloads in a spreadsheet",
    folder: home + "/Downloads",
    status: "waiting",
    created: 35,
    last: 31,
    turns: 1,
    cost: 0.2,
    live: { status: "waiting", pending: { kind: "question", id: 3, question, choices, recommended: choices[0] }, turn_started_at: ago(35) },
    messages: [
      { at: ago(35), role: "user", content: "Go through my Downloads folder and list the invoices in a spreadsheet: who it is from, the date and the amount." },
      { at: ago(34.9), role: "note", content: keptNote("too big", "847 files", "3.2 GB"), extra: { originals: "too big" } },
      { at: ago(31), role: "question", content: question, extra: { choices, recommended: choices[0], steps: [0, 2] } },
    ],
    steps: [
      { at: ago(34.5), kind: "assistant", content: "I'll look at what the folder holds before I read anything.", duration_ms: 1500, prompt_tokens: 1980, completion_tokens: 30, model: "gpt-4.1" },
      { at: ago(34), kind: "command", content: "$ ls ~/Downloads | wc -l\n     847", command: "ls ~/Downloads | wc -l", exit_code: 0, duration_ms: 120 },
      { at: ago(33), kind: "observation", content: "847 files: 212 PDF, 31 of them with invoice, receipt or Rechnung in the name.", exit_code: 0, duration_ms: 300 },
    ],
    files: { folder: home + "/Downloads", own: false, originals: "too big", truncated: false, missing: false, changed: [] },
  });

  // Done days ago on a disk that is not connected now: the folder is not
  // there, so nothing is listed and nothing can be opened or put back.
  add({
    id: WORK_IDS.scans,
    title: "Rename the scanned receipts by date",
    folder: "/Volumes/Archive/Scans",
    status: "idle",
    created: 3 * 24 * 60 + 20,
    last: 3 * 24 * 60,
    turns: 1,
    cost: 0.2,
    messages: [
      { at: ago(3 * 24 * 60 + 20), role: "user", content: "Rename the scanned receipts in this folder so each name starts with its date, like 2026-11-03 Bakery.pdf." },
      { at: ago(3 * 24 * 60 + 19.9), role: "note", content: keptNote("kept", "64 files", "212.4 MB"), extra: { originals: "kept" } },
      { at: ago(3 * 24 * 60), role: "assistant", content: "All 64 receipts are renamed: each name now starts with the date printed on the receipt. Three had no date I could read; I left those as they were and listed them in `no-date.txt`." },
    ],
    steps: [],
    files: { folder: "/Volumes/Archive/Scans", own: false, originals: "kept", truncated: false, missing: true, changed: [] },
  });

  return { sessions };
}
