import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import test from "node:test";
import {
  MCP_MODES,
  WORK_IDS,
  WORK_TOOLS,
  fileBody,
  folderRefusal,
  keptNote,
  mcpModeOf,
  mcpModeRefusal,
  modeOfSession,
  newWorkSession,
  openFile,
  putBackNote,
  restoreFile,
  safeRel,
  sessionsOfMode,
  workCatalogTool,
  workFilesList,
  workFixtures,
} from "./work.mjs";

// Work mode in the mock (mock/work.mjs), as the hub answers it: the Work
// sessions and their files, and which tools a mode may use. The pure parts
// first, then the routes through a running mock.
const NOW = "2026-12-08T09:00:00Z";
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
  assert.equal(done.live.status, "closed");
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
  const list = workFilesList([...Object.values(sessions), code]);
  assert.deepEqual(list.sessions.map((s) => s.id), [WORK_IDS.finance, WORK_IDS.invoices, WORK_IDS.boardPack, WORK_IDS.scans]);
  const first = list.sessions[0];
  assert.deepEqual(Object.keys(first).sort(), ["artifacts", "changed", "folder", "id", "last_at", "missing", "originals", "own", "status", "title", "truncated"]);
  assert.deepEqual(list.sessions.map((s) => s.missing), [false, false, false, true], "the last one's folder is not there any more");
  assert.deepEqual(list.sessions[3].changed, [], "so it lists nothing");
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
    // The finished one closed a day ago: inside the week the default list keeps.
    assert.deepEqual(work.conversations.map((c) => c.id), [WORK_IDS.finance, WORK_IDS.invoices, WORK_IDS.boardPack, WORK_IDS.scans]);
    assert.ok(work.conversations.every((c) => c.mode === "work" && c.project === ""));
    assert.deepEqual(work.tasks, [], "Work has no tasks");
    assert.equal(work.done_total, 1, "done_total counts that mode");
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
