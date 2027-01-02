import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import test from "node:test";
import {
  BOARD_FACT,
  MCP_MODES,
  SCANS_FACT,
  WORK_IDS,
  WORK_MEMORY_KEY,
  WORK_PROJECT_IDS,
  WORK_TOOLS,
  archiveSession,
  closeSession,
  createWorkProject,
  deleteWorkProject,
  fileBody,
  folderRefusal,
  keptNote,
  mcpModeOf,
  mcpModeRefusal,
  memoryEntry,
  messageSession,
  modeOfSession,
  moveSession,
  newWorkSession,
  noWork,
  openFile,
  projectOfNewSession,
  putBackNote,
  restoreFile,
  safeRel,
  sessionsOfMode,
  showsInFiles,
  unarchiveSession,
  updateWorkProject,
  workCatalogTool,
  workFilesList,
  workFixtures,
  workList,
  workMemoryFiles,
  workProjectMemoryKey,
  workProjectsList,
} from "./work.mjs";

// Work mode in the mock (mock/work.mjs), as the hub answers it: the Work
// sessions and their files, and which tools a mode may use. The pure parts
// first, then the routes through a running mock.
const NOW = "2026-12-08T09:00:00Z";
const LATER = "2026-12-08T09:05:00Z";
const DAY = 86_400_000;
// The rows of the fixtures' sessions, the ones a write changes.
const rowsOf = (work) => Object.values(work.sessions).map((d) => d.conversation);
const query = (s = "") => new URLSearchParams(s);
const here = dirname(fileURLToPath(import.meta.url));

test("a session without a mode is a Code session, and the list can ask for one mode", () => {
  const rows = [{ id: "a" }, { id: "b", mode: "work" }, { id: "c", mode: "code" }, { id: "d", mode: "" }];
  assert.equal(modeOfSession(rows[0]), "code");
  assert.equal(modeOfSession(rows[1]), "work");
  assert.deepEqual(sessionsOfMode(rows, "work").map((c) => c.id), ["b"]);
  assert.deepEqual(sessionsOfMode(rows, "code").map((c) => c.id), ["a", "c", "d"]);
  assert.equal(sessionsOfMode(rows, ""), rows, "no mode asked: every session, as before");
  assert.equal(sessionsOfMode(rows, "both"), rows, "an unknown mode filters nothing");
});

test("the fixtures hold the Work sessions: running, finished, waiting, and one whose folder is gone", () => {
  const { sessions } = workFixtures(NOW);
  assert.deepEqual(Object.keys(sessions).sort(), Object.values(WORK_IDS).sort());
  for (const d of Object.values(sessions)) {
    assert.equal(d.conversation.mode, "work");
    assert.equal(d.conversation.project, "", "a Work session has no project");
    assert.equal(d.conversation.branch, "", "and no branch");
    assert.equal(d.changes, null, "and no changes of a branch");
    assert.ok(d.files, "it has files instead");
    assert.ok(Date.parse(d.conversation.last_at) <= Date.parse(NOW), "dated back from now");
    assert.deepEqual(d.messages.map((m) => m.n), d.messages.map((_, i) => i + 1));
    assert.ok(d.steps.every((s) => s.session_id === d.session_id));
  }

  const running = sessions[WORK_IDS.finance];
  assert.equal(running.live.status, "running");
  assert.equal(running.conversation.folder, "/home/owner/Documents/Finance");
  assert.deepEqual({ own: running.files.own, originals: running.files.originals }, { own: false, originals: "kept" });
  const xlsx = running.files.changed.find((f) => f.path === "Q3-sales.xlsx");
  assert.deepEqual({ state: xlsx.state, original: xlsx.original }, { state: "changed", original: true });
  assert.deepEqual([...new Set(running.files.changed.map((f) => f.state))].sort(), ["added", "changed", "removed"]);
  const removed = running.files.changed.find((f) => f.state === "removed");
  assert.deepEqual({ at: removed.at, original: removed.original }, { at: "", original: true }, "a removed file has no time and can be put back");
  assert.ok(running.files.changed.filter((f) => f.state === "added").every((f) => !f.original), "a new file has no original");

  const done = sessions[WORK_IDS.boardPack];
  assert.equal(done.live.status, "idle", "work that is done stands idle until the owner finishes the session");
  assert.ok(Object.values(sessions).every((d) => d.conversation.status !== "closed" && d.live.status !== "closed"));
  assert.equal(done.conversation.folder, "", "no folder was picked");
  assert.deepEqual({ own: done.files.own, originals: done.files.originals }, { own: true, originals: "none" });
  assert.deepEqual(done.files.changed.map((f) => [f.path, f.state]), [["Board-pack-summary.docx", "added"]]);
  assert.ok(done.artifacts.length >= 2);

  const waiting = sessions[WORK_IDS.invoices];
  assert.equal(waiting.live.status, "waiting");
  assert.equal(waiting.live.pending.kind, "question");
  assert.ok(waiting.live.pending.choices.includes(waiting.live.pending.recommended));
  assert.equal(waiting.files.originals, "too big");
  assert.deepEqual(waiting.files.changed, []);
});

test("GET work/files lists the Work sessions newest first, with files and artifacts", () => {
  const { sessions } = workFixtures(NOW);
  const code = { conversation: { id: "chat-code", title: "Code", last_at: NOW }, files: null, artifacts: [] };
  // The page keeps to the sessions with something to show: of the finished
  // ones, the two that made a file.
  const shown = Object.values(sessions).filter(showsInFiles);
  const list = workFilesList([...shown, code]);
  assert.deepEqual(list.sessions.map((s) => s.id), [WORK_IDS.finance, WORK_IDS.invoices, WORK_IDS.boardPack, WORK_IDS.receipts, WORK_IDS.churn, WORK_IDS.scans]);
  assert.deepEqual(list.sessions.slice(3, 5).map((s) => s.changed.map((f) => f.path)), [["Receipts-by-category.xlsx"], ["Churn-by-month.xlsx"]]);
  const first = list.sessions[0];
  assert.deepEqual(Object.keys(first).sort(), ["artifacts", "changed", "folder", "id", "last_at", "missing", "originals", "own", "status", "title", "truncated"]);
  assert.deepEqual(list.sessions.map((s) => s.missing), [false, false, false, false, false, true], "the last one's folder is not there any more");
  assert.deepEqual(list.sessions[5].changed, [], "so it lists nothing");
  assert.equal(first.status, "running");
  const done = list.sessions[2];
  assert.deepEqual(Object.keys(done.artifacts[0]).sort(), ["at", "name", "size"], "an artifact is {name, size, at}");
  assert.ok(done.artifacts[0].at);
});

test("a folder is refused when it is not there, is the home folder or is a project's", () => {
  const home = "/home/owner";
  assert.equal(folderRefusal("/home/owner/Documents/Finance", { exists: true, registered: "", inside: "", home }), null);
  assert.equal(folderRefusal("Finance", { exists: true, home })[0], 400, "a relative path");
  // The hub's own words (crates/hive-harness work.rs validate_folder), each a 400.
  assert.deepEqual(folderRefusal("/home/owner/nope", { exists: false, home }).slice(0, 2), [400, "That folder is not there"]);
  const whole = folderRefusal("/home/owner/", { exists: true, home });
  assert.deepEqual(whole.slice(0, 2), [400, "Your home folder is too much for one session"]);
  assert.equal(folderRefusal("/", { exists: true, home })[1], "The whole disk is too much for one session");
  assert.equal(folderRefusal("/home", { exists: true, home })[1], "That folder holds your whole home folder");
  assert.equal(folderRefusal("/home/owner/.hive/work", { exists: true, home })[1], "That folder is Hive's own");
  const project = folderRefusal("/home/owner/src/demo-app", { exists: true, registered: "demo-app", inside: "", home });
  assert.deepEqual(project.slice(0, 2), [400, "That folder is project demo-app's code"]);
  assert.equal(folderRefusal("/home/owner/src/demo-app/web", { exists: true, registered: "", inside: "demo-app", home })[1], "That folder is project demo-app's code");
  for (const r of [whole, project]) assert.ok(r[1] && r[2] && r[3], "what, why and fix");
});

test("a new Work session starts with its folder and nothing changed", () => {
  const picked = newWorkSession({ id: "chat-x", at: NOW, text: "Total it by month\nand tell me", folder: "/home/owner/Documents/Finance", body: { auto_approve: false }, home: "/home/owner" });
  assert.equal(picked.conversation.title, "Total it by month");
  assert.deepEqual(
    { mode: picked.conversation.mode, folder: picked.conversation.folder, project: picked.conversation.project, branch: picked.conversation.branch, auto: picked.conversation.auto_approve },
    { mode: "work", folder: "/home/owner/Documents/Finance", project: "", branch: "", auto: false },
  );
  assert.deepEqual(picked.files, { folder: "/home/owner/Documents/Finance", own: false, originals: "kept", truncated: false, missing: false, changed: [] });
  assert.equal(picked.changes, null);
  assert.deepEqual(picked.messages.map((m) => [m.n, m.role]), [[1, "user"], [2, "note"]], "the hub says what it kept of the folder");
  assert.equal(picked.messages[1].content, keptNote("kept", "12 files", "1.8 MB"));
  const own = newWorkSession({ id: "chat-y", at: NOW, text: "Write a memo", folder: "", body: {}, home: "/home/owner" });
  assert.equal(own.conversation.folder, "");
  assert.deepEqual({ own: own.files.own, originals: own.files.originals }, { own: true, originals: "none" });
  assert.match(own.files.folder, /\/chat-y\/files$/, "a folder of its own");
  assert.deepEqual(own.messages.map((m) => m.role), ["user"], "nothing to keep of a folder of its own");
});

test("a path stays inside the session's folder", () => {
  assert.equal(safeRel("Q3-sales.xlsx"), "Q3-sales.xlsx");
  assert.equal(safeRel("charts/a.png"), "charts/a.png");
  assert.equal(safeRel(""), "");
  assert.equal(safeRel("../secrets.txt"), null);
  assert.equal(safeRel("charts/../../x"), null);
  assert.equal(safeRel("/etc/passwd"), null);
  assert.equal(safeRel("C:\\x"), null);
  assert.equal(safeRel("a//b"), null);
});

test("opening a file opens documents and shows anything else in its folder", () => {
  const files = { folder: "/f", changed: [{ path: "a.xlsx", state: "changed" }, { path: "run.sh", state: "added" }, { path: "gone.csv", state: "removed" }] };
  assert.deepEqual(openFile(files, "a.xlsx", false), { ok: true, revealed: false });
  assert.deepEqual(openFile(files, "a.xlsx", true), { ok: true, revealed: true });
  assert.deepEqual(openFile(files, "run.sh", false), { ok: true, revealed: true }, "never run as a program");
  assert.deepEqual(openFile(files, "", false), { ok: true, revealed: false }, "path \"\" is the folder");
  assert.deepEqual(openFile(files, "gone.csv", false).slice(0, 2), [404, "There is no file gone.csv in the session's folder"]);
  assert.equal(openFile(files, "nope.txt", false)[0], 404);
  assert.deepEqual(openFile(files, "../x", false).slice(0, 2), [400, "../x leads out of the session's folder"]);
  const remote = openFile(files, "a.xlsx", false, true);
  assert.deepEqual(remote.slice(0, 2), [403, "Files are opened on the machine that runs Hive"], "refused when the console is on another machine");
  assert.ok(remote[2] && remote[3]);
  const gone = openFile({ ...files, folder: "/Volumes/Archive/Scans", missing: true, changed: [] }, "", false);
  assert.deepEqual(gone.slice(0, 2), [409, "The folder of this session is not there: /Volumes/Archive/Scans"], "a folder that went away cannot be opened");
});

test("a file downloads as it is or as its original", () => {
  const files = { folder: "/f", originals: "kept", changed: [{ path: "a.csv", state: "changed", original: true }, { path: "new.docx", state: "added", original: false }, { path: "gone.csv", state: "removed", original: true }] };
  const now = fileBody(files, "a.csv", false);
  assert.deepEqual({ name: now.name, type: now.type }, { name: "a.csv", type: "text/csv; charset=utf-8" });
  const before = fileBody(files, "a.csv", true);
  assert.equal(before.name, "original-a.csv");
  assert.notEqual(before.body, now.body);
  assert.equal(fileBody(files, "new.docx", false).type, "application/octet-stream");
  assert.equal(fileBody(files, "new.docx", true)[0], 404, "a new file has no original");
  assert.equal(fileBody(files, "gone.csv", false)[0], 404, "a removed file is not there");
  assert.equal(fileBody(files, "gone.csv", true).name, "original-gone.csv");
  assert.equal(fileBody(files, "", false)[0], 400);
  assert.equal(fileBody(files, "../x", false)[0], 400);
  assert.equal(fileBody(files, "nope", false)[0], 404);
});

test("putting an original back takes the file off the list", () => {
  const files = { folder: "/f", own: false, originals: "kept", truncated: false, changed: [{ path: "a.xlsx", state: "changed", original: true }, { path: "new.docx", state: "added", original: false }] };
  const r = restoreFile(files, "a.xlsx");
  assert.deepEqual(r.files.changed.map((f) => f.path), ["new.docx"]);
  assert.equal(files.changed.length, 2, "the list given is left as it was");
  assert.deepEqual(Object.keys(r.files).sort(), ["changed", "folder", "originals", "own", "truncated"]);
  assert.deepEqual(restoreFile(files, "new.docx").slice(0, 2), [404, "There is no original of new.docx"], "nothing was there before a new file");
  assert.deepEqual(restoreFile(files, "nope.txt").slice(0, 2), [404, "There is no original of nope.txt"]);
  assert.equal(restoreFile(files, "")[0], 400);
  assert.equal(restoreFile({ ...files, missing: true }, "a.xlsx")[0], 409, "the folder is gone: nowhere to put it back");
  assert.equal(putBackNote("a.xlsx"), "You put a.xlsx back as it was before this session.");
});

test("a tool without a mode is a Code tool, and a Work tool names no project", () => {
  assert.deepEqual(MCP_MODES.map((m) => m.name), ["code", "work", "both"]);
  for (const m of MCP_MODES) assert.ok(m.explain.length > 10);
  assert.equal(mcpModeOf({}), "code");
  assert.equal(mcpModeOf({ mode: "work" }), "work");
  assert.equal(mcpModeOf({ mode: "both" }), "both");
  assert.equal(mcpModeRefusal({ name: "x", mode: "work", project: "" }), null);
  assert.equal(mcpModeRefusal({ name: "x", mode: "both", project: "demo-app" }), null);
  assert.equal(mcpModeRefusal({ name: "x", project: "demo-app" }), null, "no mode is code");
  assert.match(mcpModeRefusal({ name: "x", mode: "work", project: "demo-app" })[0], /no single project/);
  assert.match(mcpModeRefusal({ name: "x", mode: "desk", project: "" })[0], /Invalid mode/);
});

test("the Work tools are the three proven ones, each started with uvx", () => {
  assert.deepEqual(WORK_TOOLS.map((t) => t.name), ["excel", "markitdown", "duckdb"]);
  for (const t of WORK_TOOLS) {
    assert.equal(t.command, "uvx", t.name);
    assert.ok(t.args.length && t.docs.startsWith("https://") && t.about, t.name);
    assert.deepEqual(workCatalogTool(t), { name: t.name, title: t.title, about: t.about, docs: t.docs, transport: "stdio", auth: "none", shared: true, mode: "work" });
  }
});

// ----- Work projects, the list, and what Work remembers ----------------------

test("the fixtures hold three Work projects, and every session names its project", () => {
  const work = workFixtures(NOW);
  const rows = rowsOf(work);
  assert.deepEqual(WORK_PROJECT_IDS, { tax: "WP-001", board: "WP-002", flat: "WP-003" });
  const { projects } = workProjectsList(work, rows);
  assert.deepEqual(
    projects.map((p) => [p.id, p.name, p.sessions, p.memories]),
    [
      ["WP-002", "Board pack Q3", 3, 3],
      ["WP-001", "Tax return 2026", 5, 4],
      ["WP-003", "Flat hunt Berlin", 2, 0],
    ],
    "the one that moved last comes first",
  );
  assert.deepEqual(Object.keys(projects[0]), ["id", "name", "folder", "note", "created_at", "updated_at", "sessions", "last_at", "memory_key", "memories"]);
  assert.deepEqual(projects.map((p) => p.folder), ["/home/owner/Documents/Board", "/home/owner/Documents/Tax 2026", ""]);
  assert.deepEqual(projects.map((p) => p.memory_key), ["work-project-wp-002", "work-project-wp-001", "work-project-wp-003"]);
  assert.match(projects[1].note, /^My German tax return for 2026/);
  assert.equal(projects[2].note, "", "a project needs no note and no folder");
  assert.equal(projects[0].last_at, work.sessions[WORK_IDS.boardPack].conversation.last_at, "last_at is its newest session's");

  const of = (id) => rows.filter((c) => c.work_project === id).map((c) => c.title);
  assert.deepEqual(of("WP-002").sort(), ["Chart the churn by month", "Check the numbers against the ledger", "Summarise the board pack as a one-page Word file"]);
  assert.equal(of("WP-001").length, 5);
  assert.deepEqual(of("WP-003").sort(), ["Compare the three flats in a table", "Draft the application letter"]);
  assert.deepEqual(of("").length, 7, "finance, invoices, scans, three more on their own and the archived one");
  assert.ok(rows.every((c) => typeof c.work_project === "string"), "every session names its project, or none");
  for (const k of ["finance", "invoices", "scans"]) assert.equal(work.sessions[WORK_IDS[k]].conversation.work_project, "", k);

  // A session of a project with a folder works there; the new ones read as
  // finished desk work: the request, the folder kept, the closing reply.
  const churn = work.sessions[WORK_IDS.churn];
  assert.equal(churn.conversation.folder, "/home/owner/Documents/Board");
  assert.deepEqual(churn.messages.map((m) => m.role), ["user", "note", "assistant"]);
  assert.deepEqual([churn.steps, churn.conversation.status, churn.live.status], [[], "idle", "idle"]);
  assert.match(churn.messages[2].content, /Churn-by-month\.xlsx/, "the reply names what it made");
  const flats = work.sessions[WORK_IDS.flats];
  assert.deepEqual(flats.messages.map((m) => m.role), ["user", "assistant"], "no folder picked: nothing was kept");
  assert.equal(flats.files.own, true);
});

test("the Work list is every session that is not archived, newest first, a page at a time", () => {
  const work = workFixtures(NOW);
  const rows = [...rowsOf(work), { id: "chat-code", status: "idle", last_at: NOW }, { id: "chat-old", mode: "code", status: "archived", last_at: NOW }];
  const all = workList(rows, query());
  assert.equal(all.conversations.length, 16);
  assert.ok(all.conversations.every((c) => c.mode === "work" && c.status !== "archived"));
  assert.deepEqual(
    { tasks: all.tasks, done_total: all.done_total, archived_total: all.archived_total, has_more: all.has_more, next_before: all.next_before },
    { tasks: [], done_total: 0, archived_total: 1, has_more: false, next_before: null },
  );
  const ids = all.conversations.map((c) => c.id);
  assert.deepEqual(ids, [...all.conversations].sort((a, b) => b.last_at.localeCompare(a.last_at) || b.id.localeCompare(a.id)).map((c) => c.id));
  assert.ok(!ids.includes(WORK_IDS.expenses), "the archived one is out of the list");
  // Whatever its age: the list reaches from this minute to over a year back.
  const age = (c) => (Date.parse(NOW) - Date.parse(c.last_at)) / DAY;
  assert.ok(age(all.conversations[0]) < 1 && age(all.conversations[15]) > 365);
  assert.ok(all.conversations.some((c) => age(c) > 7 && age(c) < 31) && all.conversations.some((c) => age(c) > 60 && age(c) < 365));

  // `before` is the page of rows strictly older than the cursor.
  const seen = [];
  let page = workList(rows, query("limit=5"));
  for (let i = 0; i < 4; i++) {
    seen.push(...page.conversations.map((c) => c.id));
    assert.equal(page.archived_total, 1, "every page carries it");
    if (!page.has_more) break;
    const last = page.conversations[page.conversations.length - 1];
    assert.equal(page.next_before, last.last_at + "~" + last.id);
    page = workList(rows, query("limit=5&before=" + encodeURIComponent(page.next_before)));
  }
  assert.deepEqual(seen, ids, "four pages of five, five, five and one");
  assert.equal(page.conversations.length, 1);
  assert.equal(page.next_before, null);
  assert.deepEqual(workList(rows, query("before=2000-01-01T00:00:00Z~x")).conversations, []);
  assert.equal(workList(rows, query("limit=0")).conversations.length, 1, "a page holds a row at least");
  for (const bad of ["limit=x", "limit=201", "limit=-1"]) assert.deepEqual(workList(rows, query(bad)).slice(0, 2), [400, "Invalid limit"], bad);
});

test("a Work project is made, changed and removed; its sessions stay, in no project", () => {
  const work = workFixtures(NOW);
  const rows = rowsOf(work);
  const made = createWorkProject(work, { name: "  Garden plans ", note: " Beds and a shed. " }, NOW, undefined, rows);
  assert.deepEqual(made.project, {
    id: "WP-004",
    name: "Garden plans",
    folder: "",
    note: "Beds and a shed.",
    created_at: NOW,
    updated_at: NOW,
    sessions: 0,
    last_at: "",
    memory_key: "work-project-wp-004",
    memories: 0,
  });
  assert.deepEqual(workProjectsList(work, rows).projects.map((p) => p.id), ["WP-002", "WP-001", "WP-003", "WP-004"], "one without sessions comes last");

  // What the hub refuses, each with what to do instead.
  for (const [input, error, fix] of [
    [{ name: "tax RETURN 2026" }, "A Work project is already called Tax return 2026 (WP-001)", "Pick another name or use that project."],
    [{ name: "   " }, "Invalid name", "Send a JSON object with a valid name."],
    [{ note: "no name" }, "Invalid name", "Send a JSON object with a valid name."],
    [{ name: "Two\nlines" }, "A Work project's name is one line", "Write the rest in its note."],
    [{ name: "x".repeat(81) }, "A Work project's name has at most 80 characters, not 81", "Write the rest in its note."],
    [{ name: "Notes", note: "n".repeat(2001) }, "A Work project's note has at most 2000 characters, not 2001", "Keep what every session of the project should know."],
    [{ name: "Notes", folder: 7 }, "Invalid folder", "Send a JSON object with a valid folder."],
  ]) {
    const r = createWorkProject(work, input, NOW, undefined, rows);
    assert.deepEqual([r[0], r[1], r[3]], [400, error, fix], JSON.stringify(input).slice(0, 40));
  }
  assert.equal(createWorkProject(work, { name: "x".repeat(80) }, NOW, undefined, rows).project.id, "WP-005", "80 characters is a name");
  // A folder is checked like a session's: the refusal is the folder's own.
  const gone = [400, "That folder is not there", "/nope does not exist on the machine Hive runs on.", "Pick another folder."];
  assert.equal(createWorkProject(work, { name: "Elsewhere", folder: "/nope" }, NOW, () => gone, rows), gone);
  assert.equal(work.projects.length, 5, "a refused one is not made");

  // Only what is given changes; an empty folder clears it.
  const changed = updateWorkProject(work, "WP-004", { name: " Garden ", folder: "/home/owner/Documents/Garden" }, LATER, (f) => f, rows).project;
  assert.deepEqual([changed.name, changed.folder, changed.note, changed.created_at, changed.updated_at], ["Garden", "/home/owner/Documents/Garden", "Beds and a shed.", NOW, LATER]);
  assert.equal(work.memory["work-project-wp-004"].project, "Garden", "its memory file goes by the new name");
  assert.equal(updateWorkProject(work, "WP-004", { folder: "" }, LATER, undefined, rows).project.folder, "");
  assert.equal(updateWorkProject(work, "WP-004", { name: "GARDEN" }, LATER, undefined, rows).project.name, "GARDEN", "its own name in another case is free");
  assert.deepEqual(updateWorkProject(work, "WP-004", { name: "flat hunt berlin" }, LATER, undefined, rows).slice(0, 2), [400, "A Work project is already called Flat hunt Berlin (WP-003)"]);
  assert.deepEqual(updateWorkProject(work, "WP-009", { name: "x" }, LATER, undefined, rows).slice(0, 2), [404, "No such Work project"]);

  // Removed: the project and what it remembered go, its sessions stay.
  const before = workList(rows, query()).conversations.length;
  assert.deepEqual(deleteWorkProject(work, "WP-002", rows), { ok: true, sessions: 3, memories: 3 });
  assert.ok(!work.projects.some((p) => p.id === "WP-002") && !("work-project-wp-002" in work.memory));
  for (const k of ["boardPack", "churn", "ledger"]) assert.equal(work.sessions[WORK_IDS[k]].conversation.work_project, "", k);
  assert.equal(workList(rows, query()).conversations.length, before, "none of them left the list");
  assert.deepEqual(deleteWorkProject(work, "WP-002", rows).slice(0, 2), [404, "No such Work project"]);
  // An archived session is not in sight, so it is not counted - and is let go all the same.
  archiveSession(work.sessions[WORK_IDS.letter], LATER);
  assert.deepEqual(deleteWorkProject(work, "WP-003", rows), { ok: true, sessions: 1, memories: 0 });
  assert.equal(work.sessions[WORK_IDS.letter].conversation.work_project, "");
  // An id is not given twice, also after the newest project went.
  deleteWorkProject(work, "WP-005", rows);
  assert.equal(createWorkProject(work, { name: "Again" }, LATER, undefined, rows).project.id, "WP-006");
});

test("a session moves into a Work project and out of it, and a new one starts in one", () => {
  const work = workFixtures(NOW);
  const rows = rowsOf(work);
  const count = (id) => workProjectsList(work, rows).projects.find((p) => p.id === id).sessions;
  const lease = work.sessions[WORK_IDS.lease].conversation;
  const moved = lease.last_at;
  assert.equal(moveSession(work, lease, { work_project: " WP-003 " }, LATER).conversation, lease);
  assert.deepEqual([lease.work_project, lease.updated_at, lease.last_at], ["WP-003", LATER, moved], "a move is not movement: it keeps its place in the list");
  assert.equal(count("WP-003"), 3);
  moveSession(work, work.sessions[WORK_IDS.ledger].conversation, { work_project: "WP-001" }, LATER);
  assert.deepEqual([count("WP-002"), count("WP-001")], [2, 6], "from one project into another");
  assert.equal(moveSession(work, lease, { work_project: "" }, LATER).conversation.work_project, "");
  assert.equal(count("WP-003"), 2);

  for (const [c, body, error] of [
    [lease, {}, "Invalid work_project"],
    [lease, { work_project: 3 }, "Invalid work_project"],
    [lease, { work_project: "WP-077" }, "No such Work project"],
    [{ id: "chat-code", project: "demo-app" }, { work_project: "WP-001" }, "Only a Work session belongs to a Work project"],
    [{ id: "chat-sub", mode: "work", parent: "chat-top" }, { work_project: "WP-001" }, "A sub-session moves with the session that started it"],
  ]) {
    const r = moveSession(work, c, body, LATER);
    assert.deepEqual([r[0], r[1]], [400, error]);
    assert.ok(r[2] && r[3], "with why and what to do");
  }
  assert.equal(lease.work_project, "", "a refused move changes nothing");

  // POST chat {mode:"work", work_project}: the project, none, or a refusal.
  const tax = projectOfNewSession(work, "work", " WP-001 ");
  assert.equal(tax.name, "Tax return 2026");
  assert.equal(projectOfNewSession(work, "work", ""), null);
  assert.equal(projectOfNewSession(work, "code", undefined), null);
  assert.deepEqual(projectOfNewSession(work, "work", "WP-077").slice(0, 2), [400, "No such Work project"]);
  assert.deepEqual(projectOfNewSession(work, "code", "WP-001").slice(0, 2), [400, "Only a work session belongs to a Work project"]);
  // Without a folder of its own the session takes the project's.
  const started = newWorkSession({ id: "chat-new", at: NOW, text: "Scan the December payslip", folder: tax.folder, body: {}, home: "/home/owner", project: tax });
  assert.deepEqual([started.conversation.work_project, started.conversation.folder, started.files.own], ["WP-001", "/home/owner/Documents/Tax 2026", false]);
  const alone = newWorkSession({ id: "chat-alone", at: NOW, text: "x", folder: "", body: {}, home: "/home/owner" });
  assert.equal(alone.conversation.work_project, "", "a session on its own names no project");
});

test("the owner finishes a Work session: it keeps its place, and a message reopens it", () => {
  const work = workFixtures(NOW);
  const rows = rowsOf(work);
  const list = () => workList(rows, query()).conversations.map((c) => c.id);
  const ledger = work.sessions[WORK_IDS.ledger];
  const before = list();
  const moved = ledger.conversation.last_at;
  const done = closeSession(ledger, LATER).conversation;
  assert.deepEqual([done.status, done.note, done.last_at, ledger.live.status], ["closed", "closed by you", moved, "closed"]);
  assert.equal(ledger.messages.at(-1).extra.closed, "owner");
  const n = ledger.messages.length;
  closeSession(ledger, LATER);
  assert.equal(ledger.messages.length, n, "finished once");
  assert.deepEqual(list(), before, "still in the list, where it was");
  assert.equal(messageSession(ledger, "One more thing", LATER).conversation.status, "idle");
});

test("a Work session is archived, and comes back", () => {
  const work = workFixtures(NOW);
  const rows = rowsOf(work);
  const list = () => workList(rows, query());
  const ledger = work.sessions[WORK_IDS.ledger];
  const part = { conversation: { id: "chat-sub", mode: "work", parent: "chat-top", status: "idle" }, live: { status: "idle" } };
  assert.deepEqual([closeSession(part, LATER).conversation.status, part.live.status], ["closed", "closed"]);

  // Archived: out of the list and out of its project's count.
  const moved = ledger.conversation.last_at;
  assert.equal(archiveSession(ledger, LATER).conversation.status, "archived");
  assert.deepEqual([ledger.live.status, ledger.conversation.last_at], ["archived", moved]);
  assert.deepEqual([list().conversations.length, list().archived_total], [15, 2]);
  assert.equal(workProjectsList(work, rows).projects.find((p) => p.id === "WP-002").sessions, 2);
  // Back: idle, where it stood.
  assert.equal(unarchiveSession(ledger, LATER).conversation.status, "idle");
  assert.deepEqual([ledger.live.status, ledger.conversation.last_at, ledger.conversation.work_project], ["idle", moved, "WP-002"]);
  assert.deepEqual([list().conversations.length, list().archived_total], [16, 1]);

  // The fixtures' archived one comes back the same way.
  const old = work.sessions[WORK_IDS.expenses];
  assert.deepEqual([old.conversation.title, old.conversation.status, old.conversation.work_project], ["Old expense report for 2024", "archived", ""]);
  assert.ok((Date.parse(NOW) - Date.parse(old.conversation.last_at)) / DAY >= 400);
  unarchiveSession(old, LATER);
  assert.deepEqual([list().conversations.length, list().archived_total], [17, 0]);
  assert.equal(list().conversations[16].id, WORK_IDS.expenses, "it keeps its place in time: the oldest");

  // One that is not archived is left as it is; a Code session has no way back.
  const running = work.sessions[WORK_IDS.finance];
  assert.equal(unarchiveSession(running, LATER).conversation.status, "running");
  assert.equal(running.conversation.updated_at !== LATER, true);
  const code = unarchiveSession({ conversation: { id: "chat-code", status: "archived" }, live: {} }, LATER);
  assert.deepEqual([code[0], code[1]], [400, "Only a Work session comes back from the archive"]);

  // A message to an archived session brings it back first.
  archiveSession(old, LATER);
  const n = old.messages.length;
  assert.deepEqual(messageSession(old, "  ", LATER).slice(0, 2), [400, "Empty message"]);
  assert.equal(old.conversation.status, "archived");
  assert.equal(messageSession(old, " And by quarter? ", LATER).conversation.status, "idle");
  assert.deepEqual(old.messages[n], { conversation_id: WORK_IDS.expenses, n: n + 1, at: LATER, role: "user", content: "And by quarter?", extra: {} });
  assert.equal(list().conversations[0].id, WORK_IDS.expenses, "and it moved: the newest now");
});

test("Work remembers in one file every session reads and one per project", () => {
  const work = workFixtures(NOW);
  const rows = rowsOf(work);
  const files = () => workMemoryFiles(work, rows);
  assert.equal(WORK_MEMORY_KEY, "work-sessions");
  assert.equal(workProjectMemoryKey(" WP-001 "), "work-project-wp-001");
  // The shared one first, then the projects' as the projects are listed; each also when empty.
  assert.deepEqual(
    files().map((f) => [f.key, f.kind, f.project, f.work_project, f.exists, f.entries.length]),
    [
      ["work-sessions", "work", "", undefined, true, 5],
      ["work-project-wp-002", "work-project", "Board pack Q3", "WP-002", true, 3],
      ["work-project-wp-001", "work-project", "Tax return 2026", "WP-001", true, 4],
      ["work-project-wp-003", "work-project", "Flat hunt Berlin", "WP-003", false, 0],
    ],
  );
  const [shared, board, , flat] = files();
  assert.deepEqual(Object.keys(shared), ["key", "kind", "project", "scope", "path", "exists", "size", "updated_at", "entries"]);
  assert.deepEqual(Object.keys(board), ["key", "kind", "project", "work_project", "scope", "path", "exists", "size", "updated_at", "entries"]);
  assert.deepEqual([shared.scope, shared.path, board.scope, board.path], ["project", "~/.hive/memory/work-sessions.md", "project", "~/.hive/memory/work-project-wp-002.md"]);
  assert.deepEqual([flat.size, flat.updated_at, flat.entries], [0, "", []]);
  for (const f of files()) {
    assert.ok(f.entries.every((e) => /^\d{4}-\d\d-\d\d$/.test(e.day) && e.line === "[" + e.day + "] " + e.text), f.key);
    assert.deepEqual(f.entries.map((e) => e.day), f.entries.map((e) => e.day).sort(), f.key + " lists the oldest first");
    assert.ok(f.entries.every((e) => e.day <= NOW.slice(0, 10)), f.key + " is dated back from now");
  }
  // How the owner likes desk work done.
  const said = shared.entries.map((e) => e.text).join("\n");
  for (const about of [/comma for decimals/, /03\.11\.2026/, /Never overwrite a workbook/, /one page/, /date first/]) assert.match(said, about);

  // What Hive kept by itself has a line in the session it came from, right
  // after the agent's last reply.
  const pack = work.sessions[WORK_IDS.boardPack].messages;
  assert.deepEqual(pack.slice(-2).map((m) => m.role), ["assistant", "note"]);
  assert.deepEqual(
    [pack[pack.length - 1].content, pack[pack.length - 1].extra],
    ["Remembered: " + BOARD_FACT, { remembered: { key: "work-project-wp-002", scope: "project", text: BOARD_FACT } }],
  );
  assert.equal(BOARD_FACT, "The board summary goes out as one page, numbers in EUR thousands.");
  assert.ok(board.entries.some((e) => e.text === BOARD_FACT), "and the fact is in the project's file");
  const scans = work.sessions[WORK_IDS.scans].messages;
  assert.deepEqual(scans[scans.length - 1].extra, { remembered: { key: "work-sessions", scope: "work", text: SCANS_FACT } });
  assert.ok(shared.entries.some((e) => e.text === SCANS_FACT));

  // A project's count follows its file: a fact remembered, a fact forgotten.
  const memories = (id) => workProjectsList(work, rows).projects.find((p) => p.id === id).memories;
  flat.entries.push(memoryEntry("2026-12-08", "Two rooms and a balcony."));
  assert.equal(memories("WP-003"), 1);
  board.entries.splice(0, 1);
  assert.equal(memories("WP-002"), 2);
  // A new project gets an empty file, listed last; a removed one's goes.
  createWorkProject(work, { name: "Garden" }, NOW, undefined, rows);
  deleteWorkProject(work, "WP-001", rows);
  assert.deepEqual(files().map((f) => [f.key, f.entries.length]), [["work-sessions", 5], ["work-project-wp-002", 2], ["work-project-wp-003", 1], ["work-project-wp-004", 0]]);
  // A machine that has done no Work yet still lists the shared file.
  assert.deepEqual(workMemoryFiles(noWork(), []).map((f) => [f.key, f.exists, f.entries.length]), [["work-sessions", false, 0]]);
});

// ----- through the running mock ---------------------------------------------

async function withMock(fn, extra = {}) {
  const port = 20000 + Math.floor(Math.random() * 20000);
  const child = spawn(process.execPath, [join(here, "server.mjs")], {
    env: { ...process.env, HIVE_HUB_PORT: String(port), MOCK_DELAY_MS: "0", MOCK_JOIN: "off", ...extra },
    stdio: ["ignore", "pipe", "pipe"],
  });
  try {
    await new Promise((ok, no) => {
      const t = setTimeout(() => no(new Error("the mock did not start")), 10000);
      child.stdout.on("data", (b) => {
        if (String(b).includes("mock hub on")) {
          clearTimeout(t);
          ok();
        }
      });
      child.on("exit", (code) => no(new Error("the mock exited " + code)));
    });
    await fn("http://127.0.0.1:" + port + "/api/v1/");
  } finally {
    child.kill();
  }
}

const json = (body, method = "POST") => ({ method, headers: { "content-type": "application/json" }, body: JSON.stringify(body) });
const get = async (url) => (await fetch(url)).json();

test("GET chat?mode= lists one mode's sessions, and no mode lists them all", async () => {
  await withMock(async (api) => {
    const work = await get(api + "chat?mode=work");
    // Every Work session that is not archived, whatever its age: none is closed.
    assert.equal(work.conversations.length, 16);
    assert.deepEqual(work.conversations.slice(0, 3).map((c) => c.id), [WORK_IDS.finance, WORK_IDS.invoices, WORK_IDS.boardPack]);
    assert.ok(work.conversations.every((c) => c.mode === "work" && c.project === ""));
    assert.deepEqual(work.tasks, [], "Work has no tasks");
    assert.equal(work.done_total, 0, "nothing of Work is closed");
    assert.equal(work.conversations[0].live.status, "running", "a row carries its live state");
    assert.equal(work.conversations[1].live.pending.kind, "question");

    const code = await get(api + "chat?mode=code");
    assert.ok(code.conversations.length > 0);
    assert.ok(code.conversations.every((c) => c.mode !== "work"));
    assert.ok(code.tasks.length > 0, "Code keeps its tasks");

    const all = await get(api + "chat");
    assert.equal(all.conversations.length, work.conversations.length + code.conversations.length);
    assert.equal(all.done_total, work.done_total + code.done_total);

    const closed = await get(api + "chat?mode=work&closed=1");
    assert.ok(closed.conversations.every((c) => c.mode === "work"), "the paged lists are one mode's too");
  });
});

test("GET chat/<id> of a Work session has files and no changes; a Code one has no files", async () => {
  await withMock(async (api) => {
    const d = await get(api + "chat/" + WORK_IDS.finance + "?since=0&after=-1");
    assert.equal(d.conversation.mode, "work");
    assert.equal(d.conversation.folder, "/home/owner/Documents/Finance");
    assert.equal(d.changes, null);
    assert.deepEqual(Object.keys(d.files).sort(), ["changed", "folder", "missing", "originals", "own", "truncated"]);
    assert.deepEqual(Object.keys(d.files.changed[0]).sort(), ["at", "original", "path", "size", "state"]);
    assert.equal(d.live.status, "running");
    assert.ok(d.steps.some((s) => s.kind === "mcp"), "the agent used a connected tool");

    const code = await get(api + "chat/chat-20261018T091500-a1b2c3");
    assert.equal(code.files ?? null, null, "a Code session has no files");
    assert.ok(code.changes, "and keeps its changes");
  });
});

test("POST chat starts a Work session in a picked folder, or in one of its own", async () => {
  await withMock(async (api) => {
    const r = await fetch(api + "chat", json({ text: "Total it by month", mode: "work", folder: "/home/owner/Documents/Finance", auto_approve: true }));
    assert.equal(r.status, 201);
    const { conversation: c } = await r.json();
    assert.deepEqual({ mode: c.mode, folder: c.folder, project: c.project, branch: c.branch }, { mode: "work", folder: "/home/owner/Documents/Finance", project: "", branch: "" });

    const list = await get(api + "chat?mode=work");
    assert.equal(list.conversations[0].id, c.id, "it leads the Work list");
    assert.ok(!(await get(api + "chat?mode=code")).conversations.some((x) => x.id === c.id), "and is not in Code's");
    const d = await get(api + "chat/" + c.id);
    assert.deepEqual(d.files, { folder: "/home/owner/Documents/Finance", own: false, originals: "kept", truncated: false, missing: false, changed: [] });
    assert.equal(d.changes, null);
    const kept = d.messages.find((m) => m.role === "note");
    assert.match(kept.content, /^Kept the folder as it is now \(\d+ files, [\d.]+ [KMG]B\)\. A file this session changes or removes can be put back from Files\.$/);
    assert.equal(kept.extra.originals, "kept");
    assert.equal((await get(api + "work/files")).sessions[0].id, c.id);

    const own = await (await fetch(api + "chat", json({ text: "Write a memo", mode: "work" }))).json();
    assert.equal(own.conversation.folder, "");
    assert.equal((await get(api + "chat/" + own.conversation.id)).files.own, true);

    // The hub's refusals, each as what / why / fix.
    for (const [body, status, words] of [
      [{ text: "x", mode: "work", folder: "/home/owner/nope" }, 400, /^That folder is not there$/],
      [{ text: "x", mode: "work", folder: "/home/owner" }, 400, /^Your home folder is too much for one session$/],
      [{ text: "x", mode: "work", folder: "~" }, 400, /^Your home folder is too much for one session$/],
      [{ text: "x", mode: "work", folder: "/home" }, 400, /^That folder holds your whole home folder$/],
      [{ text: "x", mode: "work", folder: "/home/owner/src/demo-app" }, 400, /^That folder is project demo-app's code$/],
      [{ text: "x", mode: "work", project: "demo-app" }, 400, /no project/],
      [{ text: "x", mode: "desk" }, 400, /Invalid mode/],
      [{ text: "x", folder: "/home/owner/Documents" }, 400, /^Only a work session has a folder$/],
    ]) {
      const bad = await fetch(api + "chat", json(body));
      assert.equal(bad.status, status, JSON.stringify(body));
      const e = await bad.json();
      assert.match(e.error, words, JSON.stringify(body));
      assert.ok(e.why && e.fix, "why and fix: " + JSON.stringify(body));
    }

    // A Code session still starts as before, with no mode.
    const plain = await (await fetch(api + "chat", json({ text: "Fix the build", project: "demo-app" }))).json();
    assert.equal(plain.conversation.project, "demo-app");
    assert.ok((await get(api + "chat?mode=code")).conversations.some((x) => x.id === plain.conversation.id));
  });
});

test("a Work session's files download, open and go back", async () => {
  await withMock(async (api) => {
    const base = api + "chat/" + WORK_IDS.finance;
    const file = await fetch(base + "/file?path=" + encodeURIComponent("Q3-sales.xlsx"));
    assert.equal(file.status, 200);
    assert.match(file.headers.get("content-disposition"), /attachment; filename="Q3-sales\.xlsx"/);
    const original = await fetch(base + "/file?path=Q3-sales.xlsx&original=1");
    assert.equal(original.status, 200);
    assert.match(original.headers.get("content-disposition"), /original-Q3-sales\.xlsx/);
    assert.notEqual(await original.text(), await file.text());
    assert.equal((await fetch(base + "/file?path=Q3-by-region.xlsx&original=1")).status, 404, "a new file has no original");
    assert.equal((await fetch(base + "/file?path=..%2Fx")).status, 400);
    assert.equal((await fetch(base + "/file")).status, 400);

    assert.deepEqual(await (await fetch(base + "/open", json({ path: "Q3-sales.xlsx" }))).json(), { ok: true, revealed: false });
    assert.deepEqual(await (await fetch(base + "/open", json({ path: "Q3-sales.xlsx", reveal: true }))).json(), { ok: true, revealed: true });
    assert.deepEqual(await (await fetch(base + "/open", json({ path: "" }))).json(), { ok: true, revealed: false }, "the folder");
    const nope = await fetch(base + "/open", json({ path: "nope.txt" }));
    assert.equal(nope.status, 404);
    assert.equal((await nope.json()).error, "There is no file nope.txt in the session's folder");
    const out = await fetch(base + "/open", json({ path: "../other/x.txt" }));
    assert.equal(out.status, 400, "a path that leads out of the folder");
    assert.match((await out.json()).error, /leads out of the session's folder/);

    const back = await fetch(base + "/restore", json({ path: "Q3-sales.xlsx" }));
    assert.equal(back.status, 200);
    const { files } = await back.json();
    assert.ok(!files.changed.some((f) => f.path === "Q3-sales.xlsx"), "back as it was: it no longer differs");
    const after = await get(base);
    assert.deepEqual(after.files, files, "GET chat/<id> shows the same list");
    const note = after.messages.at(-1);
    assert.deepEqual({ role: note.role, content: note.content, extra: note.extra }, { role: "note", content: "You put Q3-sales.xlsx back as it was before this session.", extra: { put_back: "Q3-sales.xlsx" } }, "the transcript says so");
    assert.ok(!(await get(api + "work/files")).sessions.find((s) => s.id === WORK_IDS.finance).changed.some((f) => f.path === "Q3-sales.xlsx"));
    const again = await fetch(base + "/restore", json({ path: "Q3-sales.xlsx" }));
    assert.equal(again.status, 404, "it is no longer on the list");
    assert.equal((await again.json()).error, "There is no original of Q3-sales.xlsx");
    const added = await fetch(base + "/restore", json({ path: "Q3-by-region.xlsx" }));
    assert.equal(added.status, 404, "a file the session made has no original");
    const e = await added.json();
    assert.equal(e.error, "There is no original of Q3-by-region.xlsx");
    assert.ok(e.why && e.fix);

    // A Code session has no folder of files.
    const code = await fetch(api + "chat/chat-20261018T091500-a1b2c3/open", json({ path: "" }));
    assert.equal(code.status, 404);
    const started = await (await fetch(api + "chat", json({ text: "Fix the build", project: "demo-app" }))).json();
    const notWork = await fetch(api + "chat/" + started.conversation.id + "/restore", json({ path: "a.txt" }));
    assert.equal(notWork.status, 409);
    assert.equal((await notWork.json()).error, "This is not a work session");
  });
});

test("a session whose folder is not there lists nothing and refuses to open or put back", async () => {
  await withMock(async (api) => {
    const base = api + "chat/" + WORK_IDS.scans;
    const d = await get(base);
    assert.deepEqual({ missing: d.files.missing, changed: d.files.changed, originals: d.files.originals }, { missing: true, changed: [], originals: "kept" });
    const row = (await get(api + "work/files")).sessions.find((s) => s.id === WORK_IDS.scans);
    assert.deepEqual({ missing: row.missing, changed: row.changed }, { missing: true, changed: [] });
    assert.ok((await get(api + "work/files")).sessions.filter((s) => s.id !== WORK_IDS.scans).every((s) => s.missing === false), "the others say they are there");
    for (const [path, body] of [["/open", { path: "" }], ["/open", { path: "a.pdf" }], ["/restore", { path: "a.pdf" }]]) {
      const r = await fetch(base + path, json(body));
      assert.equal(r.status, 409, path + " " + JSON.stringify(body));
      const e = await r.json();
      assert.match(e.error, /^The folder of this session is not there: \/Volumes\/Archive\/Scans$/);
      assert.ok(e.why && e.fix);
    }
    assert.equal((await fetch(base + "/file?path=a.pdf")).status, 409);
  });
});

test("open is refused when the console is not on the machine Hive runs on", async () => {
  await withMock(
    async (api) => {
      const base = api + "chat/" + WORK_IDS.finance;
      // The owner's files stay on the machine Hive runs on: nothing is
      // opened, downloaded or put back from another one, and no folder is picked.
      for (const [r, words] of [
        [await fetch(base + "/open", json({ path: "Q3-sales.xlsx" })), "Files are opened on the machine that runs Hive"],
        [await fetch(base + "/file?path=Q3-sales.xlsx"), "Files are downloaded on the machine that runs Hive"],
        [await fetch(base + "/restore", json({ path: "Q3-sales.xlsx" })), "A file is put back on the machine that runs Hive"],
        [await fetch(api + "chat", json({ text: "x", mode: "work", folder: "/home/owner/Documents" })), "A folder is picked on the machine that runs Hive"],
      ]) {
        assert.equal(r.status, 403, words);
        const e = await r.json();
        assert.equal(e.error, words);
        assert.ok(e.why && e.fix);
      }
      // The names of what changed are still listed, and a session with no folder starts.
      assert.ok((await get(base)).files.changed.length > 0);
      assert.equal((await fetch(api + "chat", json({ text: "x", mode: "work" }))).status, 201);
    },
    { MOCK_COMPUTER: "remote" },
  );
});

test("a waiting Work session takes its answer", async () => {
  await withMock(async (api) => {
    const before = await get(api + "chat/" + WORK_IDS.invoices);
    const pending = before.live.pending;
    const r = await fetch(api + "chat/" + WORK_IDS.invoices + "/answer", json({ text: pending.choices[0] }));
    assert.equal(r.status, 200);
    const after = await get(api + "chat/" + WORK_IDS.invoices);
    assert.equal(after.live.pending, null);
    assert.equal(after.messages.at(-1).role, "answer");
    assert.equal((await get(api + "chat?mode=work")).conversations.find((c) => c.id === WORK_IDS.invoices).live.pending, null);
  });
});

test("MCP servers carry a mode, and a Work tool takes no project", async () => {
  await withMock(async (api) => {
    const { servers } = await get(api + "mcp");
    assert.ok(servers.every((s) => ["code", "work", "both"].includes(s.mode)), "every server says its mode");
    assert.deepEqual(servers.filter((s) => s.mode === "work").map((s) => s.name), ["excel", "markitdown"]);
    assert.ok(servers.filter((s) => s.mode === "work").every((s) => s.project === "" && s.status === "enabled"));
    assert.ok(servers.some((s) => s.mode === "code"));

    const options = await get(api + "mcp/options");
    assert.deepEqual(options.modes.map((m) => m.name), ["code", "work", "both"]);
    assert.ok(options.modes.every((m) => m.explain));
    assert.ok(options.transports.length && options.auths.length, "the rest of the options are as before");

    const duck = WORK_TOOLS.find((t) => t.name === "duckdb");
    const add = await fetch(api + "mcp", json({ name: duck.name, mode: "work", transport: "stdio", command: duck.command, args: duck.args, note: duck.about }));
    assert.equal(add.status, 200);
    const { server } = await add.json();
    assert.deepEqual({ mode: server.mode, project: server.project }, { mode: "work", project: "" });
    const connect = await fetch(api + "mcp/" + server.id + "/connect", json({}));
    assert.equal(connect.status, 200);
    assert.ok((await connect.json()).tools.length > 0);

    const plain = await (await fetch(api + "mcp", json({ name: "plain-tool", transport: "stdio", command: "npx", args: ["x"] }))).json();
    assert.equal(plain.server.mode, "code", "no mode sent: a Code tool");

    const bad = await fetch(api + "mcp", json({ name: "desk-tool", mode: "work", project: "demo-app", transport: "stdio", command: "uvx" }));
    assert.equal(bad.status, 400);
    assert.match((await bad.json()).error, /no single project/);
    assert.equal((await fetch(api + "mcp", json({ name: "odd-tool", mode: "desk", transport: "stdio", command: "uvx" }))).status, 400);

    const both = await fetch(api + "mcp/" + server.id, json({ mode: "both" }, "PATCH"));
    assert.equal(both.status, 200);
    assert.equal((await both.json()).server.mode, "both");
    assert.equal((await get(api + "mcp")).servers.find((s) => s.id === server.id).mode, "both");

    const catalog = (await get(api + "toolkit")).catalog.tools;
    assert.ok(catalog.every((t) => ["code", "work", "both"].includes(t.mode)), "the catalogue's tools say their mode");
    assert.deepEqual(catalog.filter((t) => t.mode === "work").map((t) => t.name), ["excel", "markitdown", "duckdb"]);
  });
});

test("MOCK_FRESH has no Work session and no Work tool, and keeps what the run adds", async () => {
  await withMock(
    async (api) => {
      const work = await get(api + "chat?mode=work");
      assert.equal(work.conversations.length + work.tasks.length, 0);
      assert.equal(work.done_total, 0);
      assert.deepEqual((await get(api + "work/files")).sessions, []);
      assert.ok(!(await get(api + "mcp")).servers.some((s) => s.mode === "work"), "no Work tool connected yet");
      assert.equal((await fetch(api + "chat/" + WORK_IDS.finance)).status, 404);

      const { conversation: c } = await (await fetch(api + "chat", json({ text: "Tidy the contact list", mode: "work" }))).json();
      assert.deepEqual((await get(api + "chat?mode=work")).conversations.map((x) => x.id), [c.id]);
      assert.deepEqual((await get(api + "chat?mode=code")).conversations, [], "and it is not a Code session");
      assert.deepEqual((await get(api + "work/files")).sessions.map((s) => s.id), [c.id]);
    },
    { MOCK_FRESH: "1" },
  );
});

test("the Work projects, the list and a session's place in it, through the mock", async () => {
  await withMock(async (api) => {
    const post = async (path, body = {}) => {
      const r = await fetch(api + path, json(body));
      return [r.status, await r.json()];
    };
    const listed = async () => (await get(api + "work/projects")).projects.map((p) => [p.id, p.sessions, p.memories]);
    assert.deepEqual(await listed(), [["WP-002", 3, 3], ["WP-001", 5, 4], ["WP-003", 2, 0]]);

    // Every session names its Work project: "" for a Code session.
    const work = await get(api + "chat?mode=work");
    assert.deepEqual([work.conversations.length, work.archived_total, work.has_more, work.next_before], [16, 1, false, null]);
    assert.equal(work.conversations.filter((c) => c.work_project === "WP-001").length, 5);
    const code = await get(api + "chat?mode=code");
    assert.ok(code.conversations.length > 0 && code.conversations.every((c) => c.work_project === ""));
    assert.ok(!("archived_total" in code), "Code's list is as it was");
    assert.equal((await get(api + "chat/" + WORK_IDS.receipts)).conversation.work_project, "WP-001");
    assert.equal((await get(api + "chat/" + code.conversations[0].id)).conversation.work_project, "");

    // A page at a time, and the archived page beside it.
    const first = await get(api + "chat?mode=work&limit=6");
    assert.deepEqual([first.conversations.length, first.has_more, first.archived_total], [6, true, 1]);
    const second = await get(api + "chat?mode=work&limit=6&before=" + encodeURIComponent(first.next_before));
    assert.deepEqual(second.conversations.map((c) => c.id), work.conversations.slice(6, 12).map((c) => c.id));
    assert.equal((await fetch(api + "chat?mode=work&limit=x")).status, 400);
    assert.deepEqual((await get(api + "chat?mode=work&archived=1")).conversations.map((c) => c.title), ["Old expense report for 2024"]);

    // Finished, archived and back, by hand or by a message.
    const [finished, row] = await post("chat/" + WORK_IDS.ledger + "/close");
    assert.deepEqual([finished, row.conversation.status], [200, "closed"]);
    const [back, old] = await post("chat/" + WORK_IDS.expenses + "/unarchive");
    assert.deepEqual([back, old.conversation.status, old.conversation.id], [200, "idle", WORK_IDS.expenses]);
    assert.equal((await get(api + "chat?mode=work")).archived_total, 0);
    assert.deepEqual((await post("chat/" + WORK_IDS.ledger + "/archive"))[1].conversation.status, "archived");
    assert.deepEqual(await listed(), [["WP-002", 2, 3], ["WP-001", 5, 4], ["WP-003", 2, 0]], "an archived session is out of its project's count");
    assert.equal((await get(api + "chat/" + WORK_IDS.ledger)).conversation.status, "archived");
    const [sent, said] = await post("chat/" + WORK_IDS.ledger + "/message", { text: "And August?" });
    assert.deepEqual([sent, said.conversation.status], [200, "idle"]);
    const now = await get(api + "chat?mode=work");
    assert.deepEqual([now.conversations.length, now.archived_total, now.conversations[0].id], [17, 0, WORK_IDS.ledger]);
    assert.equal((await get(api + "chat/" + WORK_IDS.ledger)).messages.at(-1).content, "And August?");
    // Only Work has these two.
    const other = code.conversations[0].id;
    assert.deepEqual([(await post("chat/" + other + "/unarchive"))[0], (await post("chat/" + other + "/project", { work_project: "WP-001" }))[0]], [400, 400]);
    assert.deepEqual([(await post("chat/chat-nowhere/unarchive"))[0], (await post("chat/chat-nowhere/project", { work_project: "" }))[0]], [404, 404]);

    // A project made and changed; its folder is checked like a session's.
    const [made, garden] = await post("work/projects", { name: " Garden plans ", folder: "/home/owner/Documents/Reports", note: "Beds and a shed." });
    assert.deepEqual([made, garden.project.id, garden.project.name, garden.project.folder, garden.project.sessions], [201, "WP-004", "Garden plans", "/home/owner/Documents/Reports", 0]);
    const [taken, again] = await post("work/projects", { name: "TAX RETURN 2026" });
    assert.deepEqual([taken, again.error, again.fix], [400, "A Work project is already called Tax return 2026 (WP-001)", "Pick another name or use that project."]);
    assert.deepEqual([(await post("work/projects", { name: "X", folder: "/home/owner/nowhere" }))[1].error, (await post("work/projects", { name: "X", folder: "/home/owner/src/demo-app" }))[0]], ["That folder is not there", 400]);
    const [ok, renamed] = await post("work/projects/WP-004", { name: "Garden", folder: "" });
    assert.deepEqual([ok, renamed.project.name, renamed.project.folder, renamed.project.note], [200, "Garden", "", "Beds and a shed."]);
    assert.deepEqual([(await post("work/projects/WP-009", { name: "x" }))[0], (await fetch(api + "work/projects/WP-009", { method: "DELETE" })).status], [404, 404]);

    // A session starts in a project and takes its folder; one moves.
    const [started, { conversation: c }] = await post("chat", { text: "Scan the December payslip", mode: "work", work_project: "WP-001" });
    assert.deepEqual([started, c.work_project, c.folder], [201, "WP-001", "/home/owner/Documents/Tax 2026"]);
    const [, picked] = await post("chat", { text: "x", mode: "work", work_project: "WP-001", folder: "/home/owner/Documents/Finance" });
    assert.equal(picked.conversation.folder, "/home/owner/Documents/Finance", "a folder it names wins");
    assert.equal((await post("chat", { text: "x", mode: "work", work_project: "WP-003" }))[1].conversation.folder, "", "a project without a folder gives none");
    assert.deepEqual([(await post("chat", { text: "x", mode: "work", work_project: "WP-077" }))[1].error, (await post("chat", { text: "x", work_project: "WP-001" }))[1].error], ["No such Work project", "Only a work session belongs to a Work project"]);
    assert.equal((await post("chat", { text: "x" }))[1].conversation.work_project, "");
    const [movedTo, lease] = await post("chat/" + WORK_IDS.lease + "/project", { work_project: "WP-004" });
    assert.deepEqual([movedTo, lease.conversation.work_project], [200, "WP-004"]);
    assert.deepEqual([(await post("chat/" + WORK_IDS.lease + "/project", { work_project: "WP-077" }))[0], (await post("chat/" + WORK_IDS.lease + "/project"))[0]], [400, 400]);
    // (By id: three of them moved within this second, so their order is the clock's.)
    assert.deepEqual((await listed()).sort((a, b) => a[0].localeCompare(b[0])), [["WP-001", 7, 4], ["WP-002", 3, 3], ["WP-003", 3, 0], ["WP-004", 1, 0]]);

    // Removed: what it remembered goes with it, its sessions stay.
    const gone = await fetch(api + "work/projects/WP-002", { method: "DELETE" });
    assert.deepEqual([gone.status, await gone.json()], [200, { ok: true, sessions: 3, memories: 3 }]);
    assert.deepEqual((await listed()).map((p) => p[0]).sort(), ["WP-001", "WP-003", "WP-004"]);
    const pack = await get(api + "chat/" + WORK_IDS.boardPack);
    assert.deepEqual([pack.conversation.work_project, pack.conversation.status], ["", "idle"]);
    assert.equal((await get(api + "chat?mode=work")).conversations.length, 20, "none left the list");

    // The Files page keeps to the sessions with something to show.
    const files = (await get(api + "work/files")).sessions;
    assert.ok([WORK_IDS.finance, WORK_IDS.boardPack, WORK_IDS.invoices, WORK_IDS.scans, WORK_IDS.receipts, WORK_IDS.churn].every((id) => files.some((s) => s.id === id)));
    assert.ok(![WORK_IDS.ledger, WORK_IDS.lease, WORK_IDS.expenses, WORK_IDS.phones].some((id) => files.some((s) => s.id === id)));
  });
});

test("Work's memory files, what Hive kept by itself and the mode the console opens in, through the mock", async () => {
  await withMock(async (api) => {
    const keys = async () => (await get(api + "memory")).files.map((f) => f.key);
    const memories = async () => Object.fromEntries((await get(api + "work/projects")).projects.map((p) => [p.id, p.memories]));
    const m = await get(api + "memory");
    // After the user's and the conversations' files, before the projects'.
    assert.deepEqual(m.files.slice(0, 7).map((f) => [f.key, f.kind]), [
      ["user", "user"],
      ["conversations", "conversations"],
      ["work-sessions", "work"],
      ["work-project-wp-002", "work-project"],
      ["work-project-wp-001", "work-project"],
      ["work-project-wp-003", "work-project"],
      ["demo-app", "project"],
    ]);
    assert.equal(m.total, m.files.reduce((n, f) => n + f.entries.length, 0), "the total counts the Work facts too");
    assert.deepEqual(m.files.slice(2, 6).map((f) => [f.project, f.work_project ?? "", f.entries.length]), [["", "", 5], ["Board pack Q3", "WP-002", 3], ["Tax return 2026", "WP-001", 4], ["Flat hunt Berlin", "WP-003", 0]]);

    // A fact remembered and one forgotten: the file and the project's count follow.
    const wrote = await fetch(api + "memory", json({ key: "work-project-wp-003", scope: "project", text: "Two rooms and a balcony." }));
    const { file, count } = await wrote.json();
    assert.deepEqual([wrote.status, count, file.kind, file.work_project, file.exists, file.entries[0].text], [201, 1, "work-project", "WP-003", true, "Two rooms and a balcony."]);
    assert.equal((await (await fetch(api + "memory", json({ key: "work-sessions", text: "Reports go out as PDF." }))).json()).count, 6);
    const forgot = await fetch(api + "memory/forget", json({ key: "work-project-wp-001", text: "Home-office days come from" }));
    assert.deepEqual([forgot.status, (await forgot.json()).count], [200, 3]);
    assert.deepEqual(await memories(), { "WP-002": 3, "WP-001": 3, "WP-003": 1 });
    assert.equal((await get(api + "memory")).total, m.total + 1);

    // A new project's empty file is listed; a removed one's goes, and takes no more writes.
    await fetch(api + "work/projects", json({ name: "Garden" }));
    assert.deepEqual((await fetch(api + "work/projects/WP-002", { method: "DELETE" }).then((r) => r.json())).memories, 3);
    assert.deepEqual((await keys()).slice(2, 6), ["work-sessions", "work-project-wp-001", "work-project-wp-003", "work-project-wp-004"]);
    assert.equal((await fetch(api + "memory", json({ key: "work-project-wp-002", text: "x" }))).status, 404);

    // What Hive kept by itself is a line in the session.
    const note = (await get(api + "chat/" + WORK_IDS.boardPack)).messages.at(-1);
    assert.deepEqual([note.role, note.content, note.extra.remembered.scope], ["note", "Remembered: " + BOARD_FACT, "project"]);
    assert.deepEqual((await get(api + "chat/" + WORK_IDS.scans)).messages.at(-1).extra.remembered, { key: "work-sessions", scope: "work", text: SCANS_FACT });

    // The two settings, and the mode on the org answer.
    const settings = (await get(api + "settings")).settings;
    const row = (name) => settings.find((s) => s.name === name);
    assert.deepEqual([row("owner.mode").kind, row("owner.mode").choices, row("owner.mode").default, row("owner.mode").value], ["choice", ["last", "code", "work"], "last", "last"]);
    assert.deepEqual([row("work.learn").kind, row("work.learn").choices, row("work.learn").default, row("work.learn").value], ["choice", ["on", "off"], "on", "on"]);
    assert.equal(settings.findIndex((s) => s.name === "owner.mode") + 1, settings.findIndex((s) => s.name === "owner.name"), "beside the owner's name");
    assert.equal((await get(api + "org")).owner_mode, "last");
    assert.equal((await fetch(api + "settings", json({ name: "owner.mode", value: "work" }))).status, 200);
    assert.equal((await get(api + "org")).owner_mode, "work");
    assert.equal((await fetch(api + "settings", json({ name: "owner.mode", value: "desk" }))).status, 400);
    assert.equal((await fetch(api + "settings", json({ name: "work.learn", value: "off" }))).status, 200);
  });
});

test("MOCK_FRESH has no Work project and remembers nothing of Work yet", async () => {
  await withMock(
    async (api) => {
      assert.deepEqual((await get(api + "work/projects")).projects, []);
      const work = await get(api + "chat?mode=work");
      assert.deepEqual([work.conversations, work.archived_total, work.has_more], [[], 0, false]);
      const file = (await get(api + "memory")).files.find((f) => f.kind === "work");
      assert.deepEqual([file.key, file.exists, file.entries], ["work-sessions", false, []]);
      const made = await (await fetch(api + "work/projects", json({ name: "Tax return 2026" }))).json();
      assert.equal(made.project.id, "WP-001", "the first one made");
      const { conversation: c } = await (await fetch(api + "chat", json({ text: "Sort the receipts", mode: "work", work_project: "WP-001" }))).json();
      assert.deepEqual((await get(api + "work/projects")).projects.map((p) => [p.id, p.sessions, p.last_at === c.last_at]), [["WP-001", 1, true]]);
    },
    { MOCK_FRESH: "1" },
  );
});
