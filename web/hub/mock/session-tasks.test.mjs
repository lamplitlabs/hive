import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { chatList } from "./feeds.mjs";
import { taskLifecycle } from "./lifecycle.mjs";
import {
  SESSION_TASK_SEEDS,
  followSession,
  messageRefusal,
  seedSessionTasks,
  servedTask,
  sessionOf,
  sessionTaskRow,
  sessionTaskStatus,
  taskIdOf,
  withoutSessionTasks,
  writeRefusal,
  writeWord,
} from "./session-tasks.mjs";
import { taskList } from "./tasks.mjs";

// A session's own task, as the hub answers it (crates/hive-hub/src/session_tasks.rs
// and crates/hive-store/src/session_tasks.rs hold the same cases): origin
// "session:<id>", `session: { id, status }`, no lead and no steps, a status
// that follows the session, every write refused, and not a task group of the
// Sessions page.
const here = dirname(fileURLToPath(import.meta.url));
const load = (rel) => JSON.parse(readFileSync(join(here, "api", rel), "utf8"));
const chat = load("chat.json");
const first = (id) => load("chat/" + id + ".json").messages.find((m) => m.role === "user").content;
const q = (s = "") => new URLSearchParams(s);
const WORKING = "chat-20261018T100200-b9c0de";
const ASKED = "chat-20261018T105000-0b1d55";
const conversation = (more = {}) => ({ id: "chat-1", title: "Fix the flaky checkout test", project: "one", status: "idle", parent: "", created_at: "2026-11-01T09:00:00Z", updated_at: "2026-11-01T09:05:00Z", ...more });
const own = (more = {}) => sessionTaskRow({ id: "TASK-001", conversation: conversation(more), brief: "Find out why checkout flakes." });

test("sessionOf reads the session out of an origin, and only out of a session's", () => {
  assert.equal(sessionOf({ origin: "session:chat-1" }), "chat-1");
  for (const origin of ["", "chat:chat-1", "job:job-1", "suggestion:SUG-007", "tracker:TRK-001:SHOP-51", "session:", undefined]) assert.equal(sessionOf({ origin }), null, String(origin));
  assert.equal(sessionOf(null), null);
});

test("a session's task follows its session's status", () => {
  assert.equal(sessionTaskStatus("running"), "in_progress");
  assert.equal(sessionTaskStatus("idle"), "in_progress", "an open session is still its task");
  assert.equal(sessionTaskStatus("ended"), "in_progress", "the agent's process ending finishes nothing");
  assert.equal(sessionTaskStatus("waiting"), "review", "the session asked the owner");
  assert.equal(sessionTaskStatus("closed"), "done");
  assert.equal(sessionTaskStatus("archived"), "cancelled", "put away unfinished");
  assert.equal(sessionTaskStatus("archived", "done"), "done", "a finished one stays finished");
});

test("the row of a session's task: its title and first message, no lead, no job, no step", () => {
  const t = own();
  assert.deepEqual(
    [t.id, t.project, t.title, t.brief, t.status, t.origin, t.created_by, t.lead, t.job_id, t.priority, t.current_rev],
    ["TASK-001", "one", "Fix the flaky checkout test", "Find out why checkout flakes.", "in_progress", "session:chat-1", "human", "", "", 10, 1],
  );
  assert.deepEqual([t.created_at, t.updated_at], ["2026-11-01T09:00:00Z", "2026-11-01T09:05:00Z"]);
  assert.deepEqual([t.jobs_total, t.jobs_queued, t.jobs_blocked, t.jobs_running, t.jobs_done, t.jobs_failed, t.working], [0, 0, 0, 0, 0, 0, []]);
  assert.equal(own({ status: "waiting" }).status, "review");
  assert.equal(own({ status: "closed" }).status, "done");
});

test("a task is served with its origin, and a session's with the session and its status now", () => {
  const served = servedTask(own({ status: "waiting" }));
  assert.equal(served.origin, "session:chat-1");
  assert.deepEqual(served.session, { id: "chat-1", status: "waiting" });
  // A task somebody filed: an origin of "" and no session; one a session's agent filed keeps "chat:...".
  const filed = servedTask({ id: "TASK-002", title: "Other" });
  assert.equal(filed.origin, "");
  assert.equal("session" in filed, false);
  const fleet = servedTask({ id: "TASK-003", origin: "chat:chat-1" });
  assert.equal(fleet.origin, "chat:chat-1");
  assert.equal("session" in fleet, false);
});

test("the task moves when its session does, and says so only when it changed", () => {
  const t = own({ status: "waiting" });
  assert.equal(followSession(t, "waiting", "2026-11-02T00:00:00Z"), false, "nothing moved");
  assert.equal(t.updated_at, "2026-11-01T09:05:00Z");
  assert.equal(followSession(t, "idle", "2026-11-02T00:00:00Z"), true, "answered");
  assert.deepEqual([t.status, servedTask(t).session.status, t.updated_at], ["in_progress", "idle", "2026-11-02T00:00:00Z"]);
  followSession(t, "closed", "2026-11-03T00:00:00Z");
  assert.equal(t.status, "done");
  followSession(t, "running", "2026-11-04T00:00:00Z");
  assert.equal(t.status, "in_progress", "the owner wrote again: the task is open again");
  followSession(t, "closed", "2026-11-05T00:00:00Z");
  followSession(t, "archived", "2026-11-06T00:00:00Z");
  assert.equal(t.status, "done", "a finished session put away stays done");
  const unfinished = own();
  followSession(unfinished, "archived", "2026-11-06T00:00:00Z");
  assert.equal(unfinished.status, "cancelled");
  // A task somebody filed follows no session.
  const filed = { id: "TASK-002", status: "planned", origin: "" };
  assert.equal(followSession(filed, "closed", "x"), false);
  assert.equal(filed.status, "planned");
});

test("amend, cancel and status are refused on a session's task, in the hub's words", () => {
  const t = own();
  for (const [action, body, what] of [
    ["amend", { title: "Another", brief: "Other words" }, "amended"],
    ["cancel", { reason: "no longer needed" }, "cancelled"],
    ["status", { status: "done" }, "finished"],
    ["status", { status: "in_progress", words: "go on" }, "moved"],
    ["status", { status: "cancelled" }, "cancelled"],
  ]) {
    assert.equal(writeWord(action, body), what);
    const [status, error, why, fix] = writeRefusal(t, writeWord(action, body));
    assert.equal(status, 409, action);
    assert.equal(error, "TASK-001 is a session's work and is not " + what + " here");
    assert.equal(why, "It follows its session: in progress while the session is open, done when the session is finished, cancelled when it is archived unfinished.");
    assert.equal(fix, "Open the session (chat-1) and write, finish or archive it there.");
  }
  assert.equal(writeRefusal({ id: "TASK-002", origin: "" }, "amended"), null);
  assert.equal(writeRefusal({ id: "TASK-003", origin: "chat:chat-1" }, "cancelled"), null);
});

test("a message on a session's task is refused: it would reach nobody", () => {
  const [status, error, why, fix] = messageRefusal(own());
  assert.equal(status, 400);
  assert.equal(error, "TASK-001 is the work of session chat-1; a message on it would reach nobody");
  assert.ok(why && fix.includes("chat-1"));
  assert.equal(messageRefusal({ id: "TASK-002", origin: "" }), null);
});

test("the Sessions page's task groups leave a session's task out", () => {
  const rows = [own(), { id: "TASK-002", origin: "", status: "in_progress", updated_at: "2026-11-01T00:00:00Z" }, { id: "TASK-003", origin: "chat:chat-1", status: "planned", updated_at: "2026-11-01T00:00:00Z" }];
  assert.deepEqual(withoutSessionTasks(rows).map((t) => t.id), ["TASK-002", "TASK-003"]);
  // By id too: the groups of a fixture carry no origin.
  assert.deepEqual(withoutSessionTasks([{ id: "TASK-001" }, { id: "TASK-002" }], ["TASK-001"]).map((t) => t.id), ["TASK-002"]);
  const list = chatList([conversation()], withoutSessionTasks(rows), q(), "2026-11-02T00:00:00Z").body;
  assert.deepEqual(list.tasks.map((t) => t.id), ["TASK-002", "TASK-003"]);
  assert.deepEqual(list.conversations.map((c) => c.id), ["chat-1"], "the session is listed once, as itself");
  assert.equal(taskIdOf(rows, "chat-1"), "TASK-001");
  assert.equal(taskIdOf(rows, "chat-2"), "", "a session without a task names none");
});

test("the demo has two session tasks, tied to sessions the Sessions page already shows", () => {
  const rows = seedSessionTasks(chat.conversations, first);
  assert.deepEqual(rows.map((t) => [t.id, t.project, t.status, t.origin]), [
    ["TASK-015", "demo-app", "in_progress", "session:" + WORKING],
    ["TASK-016", "demo-app", "review", "session:" + ASKED],
  ]);
  assert.deepEqual(rows.map((t) => servedTask(t).session), [{ id: WORKING, status: "running" }, { id: ASKED, status: "waiting" }]);
  for (const t of rows) {
    const c = chat.conversations.find((x) => x.id === sessionOf(t));
    assert.ok(c, t.id + " names a session of the fixtures");
    assert.equal(c.parent, "", "a top-level session: a sub-session is a step of its parent's work");
    assert.deepEqual([t.title, t.project, t.created_at], [c.title, c.project, c.created_at]);
    assert.equal(t.brief, first(c.id), "the owner's first message");
    assert.deepEqual([t.lead, t.job_id, t.jobs_total, t.working.length], ["", "", 0, 0]);
  }
  assert.equal(chat.conversations.find((c) => c.id === ASKED).status, "waiting", "the session that asked waits in the fixtures themselves");
  // Their ids are free: no fixture task, tracker task or report uses them.
  const taken = new Set([...load("tasks.json").tasks.map((t) => t.id), ...load("trackers.json").links.map((l) => l.task_id), ...chat.tasks.map((t) => t.id)]);
  for (const s of SESSION_TASK_SEEDS) assert.equal(taken.has(s.id), false, s.id);
  // A session in no project, a sub-session and one the fixtures do not hold get none.
  const none = seedSessionTasks(
    [conversation({ id: "a", project: "" }), conversation({ id: "b", parent: "a" })],
    () => "",
    [{ id: "TASK-1", session: "a" }, { id: "TASK-2", session: "b" }, { id: "TASK-3", session: "gone" }],
  );
  assert.deepEqual(none, []);
});

test("GET /tasks counts a session's task like any other", () => {
  const rows = [...seedSessionTasks(chat.conversations, first), { id: "TASK-002", project: "demo-app", title: "x", brief: "", status: "planned", updated_at: "2026-09-01T00:00:00Z" }];
  const r = taskList(rows, q("status=active"));
  assert.equal(r.status, 200);
  assert.deepEqual([r.body.counts.in_progress, r.body.counts.review, r.body.counts.planned, r.body.total], [1, 1, 1, 3]);
});

test("the lifecycle of a session's task: at work in its session, or the session asked the owner", () => {
  const of = (status) => taskLifecycle({ task: { ...own(), status }, jobs: [] });
  let l = of("in_progress");
  assert.deepEqual([l.phase, l.waits_on, l.note], ["build", "agent", "session chat-1 works on it"]);
  assert.deepEqual(l.steps.find((s) => s.phase === "intake").left.map((m) => [m.kind, m.id]), [["task", "TASK-001"], ["origin", "session:chat-1"]]);
  l = of("review");
  assert.deepEqual([l.phase, l.waits_on, l.note], ["build", "owner", "the session asked the owner"]);
  l = of("done");
  assert.deepEqual([l.phase, l.waits_on], ["done", "nobody"]);
  l = of("cancelled");
  assert.deepEqual([l.phase, l.waits_on], ["cancelled", "nobody"]);
  // The same statuses on a task somebody filed still name the lead.
  const filed = (status) => taskLifecycle({ task: { ...own(), origin: "", status }, jobs: [] });
  assert.deepEqual([filed("in_progress").phase, filed("in_progress").waits_on], ["shape", "lead"]);
  assert.equal(filed("review").note, "the lead asked the owner");
});

// ----- over HTTP: the routes as mock/server.mjs wires them ---------------------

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
const post = (url, body) => fetch(url, { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify(body) });
const get = async (url) => (await fetch(url)).json();

test("the mock server lists the session tasks, refuses their writes and keeps the Sessions page as it was", async () => {
  await withMock(async (api) => {
    const list = await get(api + "tasks");
    const byId = Object.fromEntries(list.tasks.map((t) => [t.id, t]));
    // Every task says where it came from.
    for (const t of list.tasks) assert.equal(typeof t.origin, "string", t.id);
    assert.equal(byId["TASK-002"].origin, "");
    assert.equal(byId["TASK-009"].origin, "tracker:TRK-001:SHOP-51");
    assert.equal("session" in byId["TASK-002"], false);
    assert.ok(list.tasks.every((t) => !Object.keys(t).some((k) => k.startsWith("_"))), "no mock-only field is served");
    // The two sessions' own tasks.
    const working = byId["TASK-015"];
    const asked = byId["TASK-016"];
    assert.deepEqual([working.status, working.origin, working.session], ["in_progress", "session:" + WORKING, { id: WORKING, status: "running" }]);
    assert.deepEqual([asked.status, asked.origin, asked.session], ["review", "session:" + ASKED, { id: ASKED, status: "waiting" }]);
    assert.deepEqual([working.lead, working.job_id, working.jobs_total, working.working, working.created_by], ["", "", 0, [], "human"]);
    assert.equal(working.title, "Speed up the product search");
    assert.equal(working.brief, "The product search takes two seconds on the big catalogue. Find out why and fix it.");
    // The counts include them.
    assert.equal(list.counts.in_progress, list.tasks.filter((t) => t.status === "in_progress").length);
    assert.equal(list.counts.review, list.tasks.filter((t) => t.status === "review").length);
    // One task on its own carries the same.
    const one = await get(api + "tasks/TASK-016");
    assert.deepEqual([one.task.status, one.task.origin, one.task.session], ["review", "session:" + ASKED, { id: ASKED, status: "waiting" }]);
    assert.deepEqual(one.messages, []);
    assert.equal((await get(api + "tasks/TASK-002")).task.origin, "");
    // Its lifecycle.
    const life = await get(api + "tasks/TASK-015/lifecycle");
    assert.deepEqual([life.phase, life.waits_on, life.note], ["build", "agent", "session " + WORKING + " works on it"]);
    const project = await get(api + "tasks/lifecycle?project=demo-app");
    assert.deepEqual(project.tasks.filter((r) => r.task === "TASK-016").map((r) => [r.phase, r.waits_on, r.note]), [["build", "owner", "the session asked the owner"]]);

    // Every write is refused, and nothing moved.
    for (const [path, body, what] of [
      ["amend", { title: "Another", brief: "Other words" }, "amended"],
      ["cancel", { reason: "no longer needed" }, "cancelled"],
      ["status", { status: "done" }, "finished"],
      ["status", { status: "in_progress", words: "go on" }, "moved"],
    ]) {
      const r = await post(api + "tasks/TASK-015/" + path, body);
      assert.equal(r.status, 409, path);
      const said = await r.json();
      assert.deepEqual(Object.keys(said).sort(), ["error", "fix", "why"]);
      assert.equal(said.error, "TASK-015 is a session's work and is not " + what + " here");
      assert.ok(said.fix.includes(WORKING), said.fix);
    }
    const message = await post(api + "messages", { project: "demo-app", task_id: "TASK-015", body: "and the header" });
    assert.equal(message.status, 400);
    assert.ok((await message.json()).error.includes("is the work of session " + WORKING));
    const after = (await get(api + "tasks/TASK-015")).task;
    assert.deepEqual([after.status, after.title, after.current_rev], ["in_progress", "Speed up the product search", 1]);
    // A task somebody filed still takes them.
    assert.equal((await post(api + "tasks/TASK-001/amend", { brief: "Other words" })).status, 200);
    assert.equal((await post(api + "messages", { project: "demo-app", task_id: "TASK-001", body: "and the header" })).status, 201);
    // A reply to a task in review clears the pending decision on return.
    assert.equal((await get(api + "tasks/TASK-003")).task.status, "review");
    assert.equal((await post(api + "messages", { project: "demo-lib", task_id: "TASK-003", body: "Go ahead" })).status, 201);
    assert.equal((await get(api + "tasks/TASK-003")).task.status, "in_progress");
    assert.equal((await post(api + "tasks/TASK-003/status", { status: "done", words: "Looks good" })).status, 200);
    assert.equal((await get(api + "tasks/TASK-003")).task.status, "done");

    // The Sessions page: every session once, its task named on its row, and no group for a session's task.
    const sessions = await get(api + "chat?mode=code");
    const ids = sessions.conversations.map((c) => c.id);
    assert.equal(new Set(ids).size, ids.length, "no session is listed twice");
    assert.deepEqual(sessions.tasks.map((t) => t.id), chat.tasks.filter((t) => t.status !== "done" && t.status !== "cancelled").map((t) => t.id), "the task groups are the fixture's, as before");
    assert.equal(sessions.tasks.some((t) => t.id === "TASK-015" || t.id === "TASK-016"), false);
    const rows = Object.fromEntries(sessions.conversations.map((c) => [c.id, c.task_id]));
    assert.equal(rows[WORKING], "TASK-015");
    assert.equal(rows[ASKED], "TASK-016");
    for (const c of sessions.conversations) assert.equal(typeof c.task_id, "string", c.id);
    assert.equal(rows["chat-20261018T101000-d4e5f6"], "", "a session in no project has no task");
    assert.equal(rows["chat-20261018T100500-5ea4c4"], "", "a sub-session has none either");
    assert.equal((await get(api + "chat/" + WORKING)).conversation.task_id, "TASK-015");

    // A new Code session of a project is a task from its first message on; one in no project is not.
    const started = await (await post(api + "chat", { text: "Tidy the checkout styles\nand the header.", project: "demo-app" })).json();
    const mine = (await get(api + "tasks")).tasks.find((t) => t.origin === "session:" + started.conversation.id);
    assert.ok(mine, "the new session has a task");
    assert.equal(started.conversation.task_id, mine.id);
    assert.deepEqual([mine.title, mine.brief, mine.status, mine.session, mine.lead], ["Tidy the checkout styles", "Tidy the checkout styles\nand the header.", "in_progress", { id: started.conversation.id, status: "idle" }, ""]);
    const loose = await (await post(api + "chat", { text: "What changed last week?" })).json();
    assert.equal(loose.conversation.task_id, "");
    assert.equal((await get(api + "tasks")).tasks.some((t) => t.origin === "session:" + loose.conversation.id), false);
    assert.equal((await get(api + "chat?mode=code")).tasks.some((t) => t.id === mine.id), false, "nor is it a task group of the Sessions page");
  });
});

test("a brand-new machine has no session task either", async () => {
  await withMock(
    async (api) => {
      const tasks = await get(api + "tasks");
      assert.equal(tasks.tasks.length, 0);
      assert.ok(Object.values(tasks.counts).every((n) => n === 0));
    },
    { MOCK_FRESH: "1" },
  );
});
