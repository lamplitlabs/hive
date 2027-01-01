import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { TASK_LIST_MAX, TASK_STATUSES, messageTasks, taskList } from "./tasks.mjs";

// The mock answers GET /tasks the way crates/hive-hub/src/task_list.rs does
// (its tests hold the same cases): { tasks, counts, checking, total, has_more,
// next_before }, newest change first.
const q = (s = "") => new URLSearchParams(s);
const fixture = JSON.parse(readFileSync(join(dirname(fileURLToPath(import.meta.url)), "api/tasks.json"), "utf8")).tasks;
const task = (n, status, updated_at, more = {}) => ({ id: "TASK-" + String(n).padStart(3, "0"), project: "one", title: "Task " + n, brief: "", status, updated_at, ...more });
const ids = (r) => r.body.tasks.map((t) => t.id);

const rows = [
  task(1, "open", "2026-11-01T09:00:00Z"),
  task(2, "done", "2026-11-05T09:00:00Z"),
  task(3, "done", "2026-11-05T09:00:00Z"),
  task(4, "cancelled", "2026-11-03T09:00:00Z"),
  task(5, "review", "2026-11-04T09:00:00Z"),
  task(6, "done", "2026-10-01T09:00:00Z", { project: "two", title: "Übersicht der Bestellungen", brief: "Show the Cart total" }),
];

test("the list answers with the hub's keys, and the fixture's tasks fit them", () => {
  const r = taskList(fixture, q());
  assert.equal(r.status, 200);
  assert.deepEqual(Object.keys(r.body).sort(), ["checking", "counts", "has_more", "next_before", "tasks", "total"]);
  assert.deepEqual(Object.keys(r.body.counts), TASK_STATUSES);
  assert.equal(r.body.total, fixture.length);
  assert.equal(r.body.has_more, false);
  assert.equal(r.body.next_before, null);
  const at = r.body.tasks.map((t) => t.updated_at);
  assert.deepEqual(at, [...at].sort().reverse(), "newest change first");
});

test("the task changed last comes first; the later id breaks a tie", () => {
  assert.deepEqual(ids(taskList(rows, q())), ["TASK-003", "TASK-002", "TASK-005", "TASK-004", "TASK-001", "TASK-006"]);
});

test("a status is one task status or a group, and the counts stay", () => {
  assert.deepEqual(ids(taskList(rows, q("status=active"))), ["TASK-005", "TASK-001"]);
  assert.deepEqual(ids(taskList(rows, q("status=closed"))), ["TASK-003", "TASK-002", "TASK-004", "TASK-006"]);
  assert.deepEqual(ids(taskList(rows, q("status=done"))), ["TASK-003", "TASK-002", "TASK-006"]);
  assert.equal(taskList(rows, q("status=nope")).status, 400);
  const counts = { open: 1, planned: 0, in_progress: 0, review: 1, done: 3, cancelled: 1 };
  for (const s of ["", "status=active", "status=closed", "status=done", "q=nothing+matches", "limit=1"]) assert.deepEqual(taskList(rows, q(s)).body.counts, counts, s);
  assert.equal(taskList(rows, q("status=closed")).body.total, 4);
});

test("a project is listed and counted alone", () => {
  const r = taskList(rows, q("project=two"));
  assert.deepEqual(ids(r), ["TASK-006"]);
  assert.deepEqual(r.body.counts, { open: 0, planned: 0, in_progress: 0, review: 0, done: 1, cancelled: 0 });
});

test("pages follow next_before through every row, a tie across the edge included", () => {
  const whole = ids(taskList(rows, q("status=closed")));
  const seen = [];
  let before = "";
  for (const want of [1, 1, 1, 1]) {
    const r = taskList(rows, q("status=closed&limit=1" + (before ? "&before=" + encodeURIComponent(before) : "")));
    assert.equal(r.body.tasks.length, want);
    assert.equal(r.body.total, 4);
    seen.push(...ids(r));
    assert.equal(r.body.has_more, seen.length < 4);
    before = r.body.next_before;
    if (seen.length < 4) assert.equal(before, r.body.tasks[0].updated_at + "~" + r.body.tasks[0].id);
  }
  assert.equal(before, null);
  assert.deepEqual(seen, whole);
});

test("q finds one piece of text in the id, the title and the brief, whatever its case", () => {
  assert.deepEqual(ids(taskList(rows, q("q=task-004"))), ["TASK-004"]);
  assert.deepEqual(ids(taskList(rows, q("q=" + encodeURIComponent("übersicht")))), ["TASK-006"]);
  assert.deepEqual(ids(taskList(rows, q("q=cart+TOTAL"))), ["TASK-006"]);
  assert.equal(taskList(rows, q("q=task")).body.total, 6);
  assert.equal(taskList(rows, q("q=task&limit=2")).body.has_more, true);
  assert.equal(taskList(rows, q("q=+++")).body.total, 6);
});

test("a bad limit or cursor is refused with its fix", () => {
  for (const bad of ["limit=0", "limit=" + (TASK_LIST_MAX + 1), "limit=x", "limit=-1", "before=nonsense", "before=" + encodeURIComponent("~TASK-001"), "before=" + encodeURIComponent("2026-01-01T00:00:00Z~")]) {
    const r = taskList(rows, q(bad));
    assert.equal(r.status, 400, bad);
    for (const k of ["error", "why", "fix"]) assert.ok(r.body[k], bad + " " + k);
  }
  assert.equal(taskList(rows, q("limit=" + TASK_LIST_MAX)).status, 200);
});

// The same cases as additions_messages_name_their_tasks in
// crates/hive-hub/src/additions.rs.
test("GET /messages names the tasks its messages are about, and the one asked for", () => {
  const tasks = [
    { id: "TASK-003", project: "one", title: "Nobody wrote here", status: "open", brief: "long" },
    { id: "TASK-001", project: "one", title: "Shipped long ago", status: "done", brief: "long" },
    { id: "TASK-002", project: "one", title: "Still open", status: "open", brief: "long" },
    { id: "TASK-004", project: "two", title: "Another project", status: "open", brief: "long" },
  ];
  const said = [{ task_id: "TASK-001" }, { task_id: null }, { task_id: "TASK-001" }, { task_id: "TASK-002" }];
  const shipped = { id: "TASK-001", title: "Shipped long ago", status: "done" };
  const open = { id: "TASK-002", title: "Still open", status: "open" };
  // Each task once, by id, with three fields and no brief; a task nobody wrote in is not named.
  assert.deepEqual(messageTasks(tasks, said, "one", null), [shipped, open]);
  assert.deepEqual(messageTasks(tasks, said.slice(3), "one", "TASK-002"), [open]);
  // The task asked for is named before anybody wrote in it, but not through another project.
  assert.deepEqual(messageTasks(tasks, [], "one", "TASK-003"), [{ id: "TASK-003", title: "Nobody wrote here", status: "open" }]);
  assert.deepEqual(messageTasks(tasks, [], "two", "TASK-003"), []);
  assert.deepEqual(messageTasks(tasks, [], "one", "TASK-999"), []);
  // Every project at once.
  assert.equal(messageTasks(tasks, [...said, { task_id: "TASK-004" }], null, null).length, 3);
});
