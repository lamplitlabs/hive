// Work mode in the mock, as the hub answers it: Work sessions (one agent on
// a person's files, in a folder they pick), what each made or changed, the
// file a session's folder holds, putting an original back, opening a file on
// the machine Hive runs on, and which tools a mode may use. Work projects
// too: sessions the owner keeps together, the list of Work sessions (every
// one that is not archived), and what Work remembers.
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
// picked folder (or one of its own), and nothing changed yet. `project` is
// the Work project it starts in; the caller hands that project's folder
// when none was picked.
export function newWorkSession({ id, at, text, folder, body, home, project = null }) {
  const firstLine = (body.reusable_agent && body.title?.trim()) || text.split("\n").find((l) => l.trim())?.trim() || text;
  const own = !folder;
  const where = own ? home + "/.hive/work/chat/" + id + "/files" : folder;
  const conversation = {
    id,
    title: firstLine.length > 120 ? firstLine.slice(0, 119) + "\u2026" : firstLine,
    project: "",
    mode: "work",
    ...(body.reusable_agent === true ? { reusable_agent: true } : {}),
    folder: own ? "" : folder,
    work_project: project ? project.id : "",
    cwd: where,
    branch: "",
    status: "idle",
    session_id: "",
    provider: "copilot",
    model: String(body.model ?? ""),
    reasoning: String(body.reasoning ?? ""),
    auto_approve: body.auto_approve ?? !body.reusable_agent,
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

// ----- the list of Work sessions --------------------------------------------

const isWork = (c) => modeOfSession(c) === "work";
const movedAt = (c) => c.last_at || c.updated_at || "";
const newestFirst = (a, b) => movedAt(b).localeCompare(movedAt(a)) || b.id.localeCompare(a.id);

export const WORK_LIST = 200;
export const WORK_PAGE = 50;

// GET chat?mode=work: every Work session that is not archived, whatever its
// status or age (a Work session stays open for good, so Work has no "closed
// in the last week"), newest movement first. `before=<last_at>~<id>` is the
// page of rows strictly older than that one; `archived_total` counts the
// top-level sessions put away. A refusal is [status, error, why, fix].
export function workList(conversations, q) {
  const before = q.get("before") || "";
  const raw = q.get("limit");
  let limit = before ? WORK_PAGE : WORK_LIST;
  if (raw !== null && raw !== "") {
    if (!/^\d+$/.test(raw) || Number(raw) > WORK_LIST)
      return [400, "Invalid limit", "limit must be a non-negative integer within the supported range.", "Use a valid limit query parameter."];
    limit = Number(raw);
  }
  limit = Math.max(1, limit);
  const work = conversations.filter(isWork);
  const [at, id = ""] = before.split("~");
  const rows = work
    .filter((c) => c.status !== "archived" && (!before || movedAt(c) < at || (movedAt(c) === at && c.id < id)))
    .sort(newestFirst);
  const page = rows.slice(0, limit);
  const more = rows.length > limit;
  const last = page[page.length - 1];
  return {
    conversations: page,
    tasks: [],
    done_total: 0,
    archived_total: work.filter((c) => !c.parent && c.status === "archived").length,
    has_more: more,
    next_before: more && last ? movedAt(last) + "~" + last.id : null,
  };
}

// The Files page lists a seeded session that has something to show: files
// it made or changed, files it left, a folder that is gone, or work going on.
export const showsInFiles = (d) =>
  d.conversation.status !== "archived" &&
  (d.files.changed.length > 0 || (d.artifacts ?? []).length > 0 || d.files.missing === true || (d.live?.status || d.conversation.status) !== "idle");

// ----- putting a session away, and back --------------------------------------

// POST chat/<id>/close: a top-level Work session is never closed.
export const closeRefusal = (c) =>
  isWork(c) && !c.parent
    ? [409, "A Work session stays open", "Session " + c.id + " is desk work: it delivers no branch, so there is nothing to finish.", "Archive it to put it away; a message brings it back."]
    : null;

const setStatus = (d, status, at) => {
  d.conversation.status = status;
  d.conversation.note = "";
  d.conversation.updated_at = at;
  d.live = { ...d.live, status, note: "", stream: "", pending: null, version: (d.live?.version || 0) + 1 };
};

// POST chat/<id>/close on a Work session: refused at the top level; a
// sub-session's part ends, as a Code session's does.
export function closeSession(d, at) {
  const refused = closeRefusal(d.conversation);
  if (refused) return refused;
  if (d.conversation.status !== "closed") setStatus(d, "closed", at);
  return { conversation: d.conversation };
}

// POST chat/<id>/archive: the session leaves the list; it keeps its place in time.
export function archiveSession(d, at) {
  if (d.conversation.status !== "archived") setStatus(d, "archived", at);
  return { conversation: d.conversation };
}

// POST chat/<id>/unarchive: an archived Work session stands idle again, as it
// was left; one that is not archived is left as it is. A Code session: 400.
export function unarchiveSession(d, at) {
  const c = d.conversation;
  if (!isWork(c))
    return [400, "Only a Work session comes back from the archive", "Session " + c.id + " works on a project's code; its branch keeps what it did.", "Start a new session in the project, or read this one with `hive session show`."];
  if (c.status === "archived") setStatus(d, "idle", at);
  return { conversation: c };
}

// POST chat/<id>/message to a Work session: an archived one comes back first.
export function messageSession(d, text, at, attachments = []) {
  const said = String(text ?? "").trim();
  if (!said && !attachments.length) return [400, "Empty message", "text must not be empty.", "Say what the agent should do."];
  if (d.conversation.status === "archived") setStatus(d, "idle", at);
  const n = d.messages.reduce((m, x) => Math.max(m, x.n), 0) + 1;
  const extra = attachments.length ? { attachments } : {};
  d.messages = [...d.messages, { conversation_id: d.conversation.id, n, at, role: "user", content: said, extra }];
  d.conversation.last_at = at;
  d.conversation.updated_at = at;
  return { conversation: d.conversation };
}

// ----- Work projects ----------------------------------------------------------
// `work` is what the mock keeps: { sessions, projects, last, memory }.
// `conversations` are the rows of every session, the ones a write changes.

export const WORK_PROJECT_IDS = { tax: "WP-001", board: "WP-002", flat: "WP-003" };
export const WORK_PROJECT_NAME_MAX = 80;
export const WORK_PROJECT_NOTE_MAX = 2000;

// The file every Work session reads, and one Work project's own (WP-001
// keeps work-project-wp-001.md).
export const WORK_MEMORY_KEY = "work-sessions";
export const workProjectMemoryKey = (id) => "work-project-" + String(id).trim().toLowerCase();

// A project's sessions in sight: top level, not archived.
const inSight = (c, id) => isWork(c) && c.work_project === id && !c.parent && c.status !== "archived";

// One project as GET work/projects lists it.
export function workProjectListed(work, p, conversations = []) {
  const mine = conversations.filter((c) => inSight(c, p.id));
  const key = workProjectMemoryKey(p.id);
  return {
    id: p.id,
    name: p.name,
    folder: p.folder,
    note: p.note,
    created_at: p.created_at,
    updated_at: p.updated_at,
    sessions: mine.length,
    last_at: mine.reduce((m, c) => (movedAt(c) > m ? movedAt(c) : m), ""),
    memory_key: key,
    memories: work.memory[key]?.entries.length ?? 0,
  };
}

// GET work/projects: the one that moved last first, then by name.
export function workProjectsList(work, conversations = []) {
  const rows = work.projects.map((p) => workProjectListed(work, p, conversations));
  const name = (p) => p.name.toLowerCase();
  return { projects: rows.sort((a, b) => b.last_at.localeCompare(a.last_at) || name(a).localeCompare(name(b)) || a.id.localeCompare(b.id)) };
}

const PROJECT_RULE =
  "A Work project has a name of one line, up to " + WORK_PROJECT_NAME_MAX + " characters, that no other Work project has, and a note of up to " + WORK_PROJECT_NOTE_MAX + " characters.";
const invalid = (key, kind) => [400, "Invalid " + key, key + " must be a " + kind + ".", "Send a JSON object with a valid " + key + "."];
export const noWorkProject = (id, code = 404) => [
  code,
  "No such Work project",
  "There is no Work project " + id + ".",
  "Pick one of the Work projects (GET /api/v1/work/projects lists them), or leave work_project out.",
];

// What a write names of name, folder and note, as the store keeps them, or
// the refusal. `checkFolder(folder)` answers the folder as it is kept, or why
// a session cannot work there.
function projectFields(work, input, id, checkFolder) {
  const out = {};
  for (const key of ["name", "folder", "note"]) {
    if (!(key in input)) continue;
    if (typeof input[key] !== "string" || (key === "name" && !input[key].trim())) return invalid(key, key === "name" ? "non-empty string" : "string");
    out[key] = input[key].trim();
  }
  if (!id && out.name === undefined) return invalid("name", "non-empty string");
  if (out.folder) {
    const kept = checkFolder(out.folder);
    if (Array.isArray(kept)) return kept;
    out.folder = kept;
  }
  if (out.name !== undefined) {
    if (/[\n\r]/.test(out.name)) return [400, "A Work project's name is one line", PROJECT_RULE, "Write the rest in its note."];
    const n = [...out.name].length;
    if (n > WORK_PROJECT_NAME_MAX) return [400, "A Work project's name has at most " + WORK_PROJECT_NAME_MAX + " characters, not " + n, PROJECT_RULE, "Write the rest in its note."];
    const taken = work.projects.find((p) => p.id !== id && p.name.toLowerCase() === out.name.toLowerCase());
    if (taken) return [400, "A Work project is already called " + taken.name + " (" + taken.id + ")", PROJECT_RULE, "Pick another name or use that project."];
  }
  if (out.note !== undefined && [...out.note].length > WORK_PROJECT_NOTE_MAX)
    return [400, "A Work project's note has at most " + WORK_PROJECT_NOTE_MAX + " characters, not " + [...out.note].length, PROJECT_RULE, "Keep what every session of the project should know."];
  return out;
}

// POST work/projects {name, folder?, note?}: ids count up and are not given twice.
export function createWorkProject(work, input, at, checkFolder = (f) => f, conversations = []) {
  const f = projectFields(work, input ?? {}, "", checkFolder);
  if (Array.isArray(f)) return f;
  const n = Math.max(work.last ?? 0, ...work.projects.map((p) => Number(p.id.slice(3)) || 0)) + 1;
  const project = { id: "WP-" + String(n).padStart(3, "0"), name: f.name, folder: f.folder ?? "", note: f.note ?? "", created_at: at, updated_at: at };
  work.last = n;
  work.projects.push(project);
  work.memory[workProjectMemoryKey(project.id)] = workMemoryFile(workProjectMemoryKey(project.id), [], "", project);
  return { project: workProjectListed(work, project, conversations) };
}

// POST work/projects/<id> {name?, folder?, note?}: what is given changes; an
// empty folder clears it.
export function updateWorkProject(work, id, input, at, checkFolder = (f) => f, conversations = []) {
  const p = work.projects.find((x) => x.id === String(id).trim());
  if (!p) return noWorkProject(id);
  const f = projectFields(work, input ?? {}, p.id, checkFolder);
  if (Array.isArray(f)) return f;
  Object.assign(p, f, { updated_at: at });
  const file = work.memory[workProjectMemoryKey(p.id)];
  if (file) file.project = p.name;
  return { project: workProjectListed(work, p, conversations) };
}

// DELETE work/projects/<id>: the project and what it remembered go; its
// sessions stay, in no project. `sessions` is the count the list showed.
export function deleteWorkProject(work, id, conversations = []) {
  const i = work.projects.findIndex((x) => x.id === String(id).trim());
  if (i < 0) return noWorkProject(id);
  const p = work.projects[i];
  const key = workProjectMemoryKey(p.id);
  const sessions = conversations.filter((c) => inSight(c, p.id)).length;
  const memories = work.memory[key]?.entries.length ?? 0;
  for (const c of conversations) if (c.work_project === p.id) c.work_project = "";
  work.projects.splice(i, 1);
  delete work.memory[key];
  return { ok: true, sessions, memories };
}

// POST chat/<id>/project {work_project}: into a Work project, or out with "".
export function moveSession(work, c, body, at) {
  if (!body || typeof body.work_project !== "string")
    return [400, "Invalid work_project", "work_project is the id of a Work project, or empty for none.", 'Send work_project: "WP-001", or "" to take the session out of its project.'];
  if (!isWork(c))
    return [400, "Only a Work session belongs to a Work project", "Session " + c.id + " works on a project's code, on a branch of that project.", "Move a session of Work, or start a new Work session in the project."];
  if (c.parent) return [400, "A sub-session moves with the session that started it", "Session " + c.id + " is a sub-session of " + c.parent + ".", "Move session " + c.parent + " instead."];
  const to = body.work_project.trim();
  if (to && !work.projects.some((p) => p.id === to))
    return [400, "No such Work project", "There is no Work project " + to + ".", "Pick one of the Work projects, or leave the project out."];
  if (c.work_project !== to) {
    c.work_project = to;
    c.updated_at = at;
  }
  return { conversation: c };
}

// POST chat {mode:"work", work_project}: the project a new session starts
// in (null for none), or the refusal.
export function projectOfNewSession(work, mode, raw) {
  const id = String(raw ?? "").trim();
  if (!id) return null;
  if (mode !== "work")
    return [400, "Only a work session belongs to a Work project", "The request names Work project " + id + " and a code session works in a project's worktree.", "Leave work_project out, or start the session in Work."];
  return work.projects.find((p) => p.id === id) ?? noWorkProject(id, 400);
}

// ----- what Work remembers --------------------------------------------------

export const memoryEntry = (day, text) => ({ day, text, line: "[" + day + "] " + text });

// A memory file as GET memory lists it: the one every Work session reads
// (kind "work"), or one Work project's (kind "work-project", `project` its
// name and `work_project` its id). Listed also when it holds nothing.
export function workMemoryFile(key, entries, at, project = null) {
  return {
    key,
    kind: project ? "work-project" : "work",
    project: project ? project.name : "",
    ...(project ? { work_project: project.id } : {}),
    scope: "project",
    path: "~/.hive/memory/" + key + ".md",
    exists: entries.length > 0,
    size: entries.reduce((n, e) => n + e.line.length + 3, 0),
    updated_at: entries.length ? at : "",
    entries,
  };
}

// The Work files in the order GET memory shows them: the shared one, then
// one per Work project as the projects are listed.
export function workMemoryFiles(work, conversations = []) {
  return [work.memory[WORK_MEMORY_KEY], ...workProjectsList(work, conversations).projects.map((p) => work.memory[p.memory_key])].filter(Boolean);
}

// The note a Work session's transcript carries when Hive kept a fact by itself.
export const rememberedNote = (at, key, scope, text) => ({ at, role: "note", content: "Remembered: " + text, extra: { remembered: { key, scope, text } } });

// Work on a machine that has done none yet (MOCK_FRESH).
export const noWork = () => ({ sessions: {}, projects: [], last: 0, memory: { [WORK_MEMORY_KEY]: workMemoryFile(WORK_MEMORY_KEY, [], "") } });

// ----- the fixtures ---------------------------------------------------------

export const WORK_IDS = {
  finance: "chat-20261205T101500-f1a4ce",
  boardPack: "chat-20261204T160000-b0a2d9",
  invoices: "chat-20261205T094000-c7e113",
  scans: "chat-20261202T083000-9d3e57",
  // Finished desk work, in a Work project or on its own.
  churn: "chat-20261207T140500-3c8a1f",
  receipts: "chat-20261207T101000-7e2b44",
  lease: "chat-20261204T113000-a94d02",
  ledger: "chat-20261130T093000-5b17c6",
  missing: "chat-20261119T161500-e0f3a8",
  flats: "chat-20261112T184000-2d6b90",
  letter: "chat-20261109T201000-8c41e7",
  homeOffice: "chat-20261025T100000-f72a35",
  customers: "chat-20260831T143000-1e9c5d",
  anlageN: "chat-20260602T110000-b3d7a1",
  notice: "chat-20260403T090000-6a0e2c",
  phones: "chat-20251124T170000-c58f19",
  // Archived: out of the list until it is brought back.
  expenses: "chat-20251104T120000-4f2ab6",
};

// The two facts Hive kept by itself, each with a line in its session.
export const BOARD_FACT = "The board summary goes out as one page, numbers in EUR thousands.";
export const SCANS_FACT = "Name a scanned receipt with its date first, like 2026-11-03 Bakery.pdf, so a folder sorts by time.";

// The Work sessions, timed from `nowIso` so the list reads the same on any
// day: one running in a picked folder with changed files, one finished in a
// folder of its own with a new document and artifacts, one waiting on a
// question in a folder too big to keep a copy of, and an older one whose
// folder is not there any more.
export function workFixtures(nowIso, home = "/home/owner") {
  const now = Date.parse(nowIso);
  const ago = (min) => iso(now - Math.round(min * MIN));
  const sessions = {};

  function add({ id, title, project = "", folder, status, created, last, turns, cost, model = "", note = "", live, messages, steps, artifacts = [], files }) {
    const session_id = "run-" + id.slice(5, 13) + "-work-" + id.slice(-6) + "-1";
    const conversation = {
      id,
      title,
      project: "",
      mode: "work",
      folder,
      work_project: project,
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
    project: WORK_PROJECT_IDS.board,
    folder: "",
    // A Work session stays open when its agent is done: idle, never closed.
    status: "idle",
    created: 26 * 60,
    last: 25.5 * 60,
    turns: 2,
    cost: 0.5,
    messages: [
      { at: ago(26 * 60), role: "user", content: "Read the board pack I attached and write me a one-page summary as a Word file." },
      { at: ago(25.6 * 60), role: "assistant", content: "The summary is in **Board-pack-summary.docx**: five points and the three numbers the board asked about (revenue, churn, runway). The key points are in `key-points.md` too, if you want to paste them into an email." },
      rememberedNote(ago(25.5 * 60), workProjectMemoryKey(WORK_PROJECT_IDS.board), "project", BOARD_FACT),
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
      rememberedNote(ago(3 * 24 * 60 - 0.2), WORK_MEMORY_KEY, "work", SCANS_FACT),
    ],
    steps: [],
    files: { folder: "/Volumes/Archive/Scans", own: false, originals: "kept", truncated: false, missing: true, changed: [] },
  });

  // Finished desk work: the owner's request, the folder kept where one was
  // picked, and the agent's closing reply. `made` is a file it left there.
  const DAY = 24 * 60;
  function done({ id, title, project = "", folder = "", days, ask, reply, kept = ["12 files", "1.8 MB"], made = null, status = "idle" }) {
    const own = !folder;
    const end = days * DAY + (id.charCodeAt(id.length - 1) % 7) * 37;
    const start = end + 9;
    add({
      id,
      title,
      project,
      folder,
      status,
      created: start,
      last: end,
      turns: 1,
      cost: made ? 0.3 : 0.1,
      messages: [
        { at: ago(start), role: "user", content: ask },
        ...(own ? [] : [{ at: ago(start - 0.1), role: "note", content: keptNote("kept", kept[0], kept[1]), extra: { originals: "kept" } }]),
        { at: ago(end), role: "assistant", content: reply },
      ],
      steps: [],
      files: {
        folder: own ? home + "/.hive/work/chat/" + id + "/files" : folder,
        own,
        originals: own ? "none" : "kept",
        truncated: false,
        missing: false,
        changed: made ? [{ path: made[0], state: "added", size: made[1], at: ago(end + 1), original: false }] : [],
      },
    });
  }

  const P = WORK_PROJECT_IDS;
  const board = home + "/Documents/Board";
  const tax = home + "/Documents/Tax 2026";

  // Board pack Q3: the summary above, and two more sessions on the numbers.
  done({
    id: WORK_IDS.churn,
    title: "Chart the churn by month",
    project: P.board,
    folder: board,
    days: 2,
    kept: ["9 files", "3.1 MB"],
    ask: "Chart the churn by month for the board pack: logo churn and revenue churn, January to September.",
    reply: "The chart is in **Churn-by-month.xlsx**: one line each for logo churn and revenue churn, January to September, with the numbers on a second sheet. September is the low point at 1,8 %.",
    made: ["Churn-by-month.xlsx", 18_420],
  });
  done({
    id: WORK_IDS.ledger,
    title: "Check the numbers against the ledger",
    project: P.board,
    folder: board,
    days: 9,
    kept: ["8 files", "2.9 MB"],
    ask: "Check the revenue numbers in the board pack against the ledger export and tell me where they differ.",
    reply: "The pack and the ledger agree on eight of the nine months. July differs by 4.200 EUR: the pack counts a refund in August that the ledger books in July. Nothing else is off, and I changed no file.",
  });

  // Tax return 2026: five sessions over most of a year.
  done({
    id: WORK_IDS.receipts,
    title: "Sort the receipts into the tax categories",
    project: P.tax,
    folder: tax,
    days: 2,
    kept: ["143 files", "388.0 MB"],
    ask: "Sort this year's receipts into the tax categories and give me the total of each.",
    reply: "The receipts are sorted in **Receipts-by-category.xlsx**: one sheet per category, each receipt with its date and amount, and the totals on the first sheet. Six receipts fit no category; they are listed last.",
    made: ["Receipts-by-category.xlsx", 31_208],
  });
  done({
    id: WORK_IDS.missing,
    title: "List what is still missing for the return",
    project: P.tax,
    folder: tax,
    days: 20,
    kept: ["131 files", "352.6 MB"],
    ask: "What is still missing for the 2026 return? Go by what last year's return needed.",
    reply: "Three things are still missing:\n\n- the December payslip (it arrives in January)\n- the health insurer's yearly statement\n- the bank's tax certificate for the savings account\n\nEverything else last year's return needed is in the folder.",
  });
  done({
    id: WORK_IDS.homeOffice,
    title: "Add up the home-office days",
    project: P.tax,
    folder: tax,
    days: 45,
    kept: ["118 files", "301.2 MB"],
    ask: "Add up my home-office days for 2026 from the calendar export in this folder.",
    reply: "The calendar export counts **112 home-office days** from January to the end of October. I counted a day as home office when the calendar says so for the whole day; the nine half days are not in the 112.",
  });
  done({
    id: WORK_IDS.anlageN,
    title: "Fill in the Anlage N from the payslips",
    project: P.tax,
    folder: tax,
    days: 190,
    kept: ["74 files", "160.9 MB"],
    ask: "Read the payslips so far and tell me the numbers that go into the Anlage N.",
    reply: "From the five payslips so far: gross pay 31.250,00 EUR, income tax withheld 5.812,40 EUR, solidarity surcharge 0,00 EUR. These are the lines 6, 7 and 8 of the Anlage N; the rest waits for the year's last payslip.",
  });
  done({
    id: WORK_IDS.notice,
    title: "Find last year's assessment notice",
    project: P.tax,
    folder: tax,
    days: 250,
    kept: ["52 files", "97.3 MB"],
    ask: "Find last year's assessment notice in this folder; I need the date it was issued.",
    reply: "It is `2025/Steuerbescheid-2025.pdf`, issued on 14.03.2026. The notice follows the return except for one line: the home-office days were cut from 120 to 104.",
  });

  // Flat hunt Berlin: a project without a folder, each session in its own.
  done({
    id: WORK_IDS.flats,
    title: "Compare the three flats in a table",
    project: P.flat,
    days: 27,
    ask: "Compare the three flats from the listings I attached: rent, size, the way to work and what is wrong with each.",
    reply: "| Flat | Rent warm | Size | To work | What is wrong |\n| --- | --- | --- | --- | --- |\n| Prenzlauer Berg | 1.480 EUR | 62 m² | 25 min | fourth floor, no lift |\n| Friedrichshain | 1.390 EUR | 58 m² | 20 min | faces the main road |\n| Schöneberg | 1.620 EUR | 71 m² | 35 min | free only from March |\n\nFriedrichshain is the cheapest per square metre; Schöneberg the only one with a second room.",
  });
  done({
    id: WORK_IDS.letter,
    title: "Draft the application letter",
    project: P.flat,
    days: 30,
    ask: "Draft a short application letter to a landlord, in German: who we are, what we earn, when we can move in.",
    reply: "Here is the draft, eleven lines: who you are, both incomes with the employer's name, no pets, moving in from the first of the month. I left the landlord's name and the flat's address open, in brackets, so it fits any listing.",
  });

  // On their own, in no project.
  done({
    id: WORK_IDS.lease,
    title: "Summarise the lease as bullet points",
    days: 5,
    ask: "Summarise the lease I attached as bullet points: what I pay, what I may not do, how I get out.",
    reply: "- Rent 1.240 EUR cold, 210 EUR for heating and water, due on the third working day\n- Deposit: three months' cold rent\n- No subletting without the landlord's written yes\n- Notice: three months to the end of a month, in writing\n- Small repairs are yours up to 120 EUR each, 400 EUR a year",
  });
  done({
    id: WORK_IDS.customers,
    title: "Clean up the customer list",
    folder: home + "/Documents/Customers",
    days: 100,
    kept: ["4 files", "0.6 MB"],
    ask: "Clean up customers.csv: the same customer is in there more than once, and the postcodes are a mess.",
    reply: "The list had 1.312 rows and 1.187 customers: 125 rows named a customer a second time. I did not change the file - the duplicates are listed here by row, and 41 postcodes that are not five digits. Say the word and I write a cleaned copy beside it.",
  });
  done({
    id: WORK_IDS.phones,
    title: "Compare the two phone contracts",
    days: 380,
    ask: "Compare the two phone contracts I attached and tell me which is cheaper over two years.",
    reply: "Over 24 months the first contract costs 718,80 EUR and the second 654,00 EUR, the phone included. The second is cheaper by 64,80 EUR, and you can leave it after twelve months.",
  });
  // Put away: it shows under archived=1 and comes back with unarchive.
  done({
    id: WORK_IDS.expenses,
    title: "Old expense report for 2024",
    days: 400,
    status: "archived",
    ask: "Add up the 2024 expense report I attached by month.",
    reply: "2024 comes to 8.412,60 EUR. March is the highest month with 1.208,10 EUR, August the lowest with 301,45 EUR.",
  });

  const projects = [
    { id: P.tax, name: "Tax return 2026", folder: tax, note: "My German tax return for 2026. Receipts are scans named by date.", created_at: ago(252 * DAY), updated_at: ago(45 * DAY) },
    { id: P.board, name: "Board pack Q3", folder: board, note: "The quarterly pack for the board: numbers come from the finance workbook, the summary goes out as one page.", created_at: ago(10 * DAY), updated_at: ago(10 * DAY) },
    { id: P.flat, name: "Flat hunt Berlin", folder: "", note: "", created_at: ago(31 * DAY), updated_at: ago(31 * DAY) },
  ];

  // What Work remembers: the file every Work session reads, and one per project.
  const fact = (days, text) => memoryEntry(ago(days * DAY).slice(0, 10), text);
  const file = (key, entries, days, project) => [key, workMemoryFile(key, entries, ago(days * DAY), project)];
  const memory = Object.fromEntries([
    file(
      WORK_MEMORY_KEY,
      [
        fact(250, "Write numbers the German way: a comma for decimals and a point for thousands, like 1.234,56."),
        fact(190, "Dates are written the German way in a document, 03.11.2026."),
        fact(100, "Never overwrite a workbook: save the changed one as a copy beside it and say which is which."),
        fact(27, "A summary is one page: the points first, the detail after them."),
        fact(3, SCANS_FACT),
      ],
      3,
    ),
    file(
      workProjectMemoryKey(P.tax),
      [
        fact(250, "Last year's assessment notice is 2025/Steuerbescheid-2025.pdf; it cut the home-office days from 120 to 104."),
        fact(190, "The payslips are in Payslips, one PDF a month; December's arrives in January."),
        fact(45, "Home-office days come from the calendar export, whole days only."),
        fact(2, "The tax categories are Werbungskosten, Sonderausgaben, Haushaltsnahe Dienstleistungen and Außergewöhnliche Belastungen."),
      ],
      2,
      projects[0],
    ),
    file(
      workProjectMemoryKey(P.board),
      [
        fact(9, "The pack's numbers come from the finance workbook; the ledger export is the check, not the source."),
        fact(2, "Churn is shown by month as a line chart, logo churn and revenue churn together."),
        fact(1, BOARD_FACT),
      ],
      1,
      projects[1],
    ),
    file(workProjectMemoryKey(P.flat), [], 0, projects[2]),
  ]);

  return { sessions, projects, last: 3, memory };
}
