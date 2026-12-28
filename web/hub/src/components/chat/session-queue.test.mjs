import assert from "node:assert/strict";
import { test } from "node:test";
import { register } from "node:module";

register("../project/tsx-test-loader.mjs", import.meta.url);
const { sessionQueue } = await import("./session-queue.ts");
const session = (id, status, more = {}) => ({
  id, status, parent: "", created_at: "2026-10-18T10:00:00Z", ...more,
});
const task = { id: "TASK-12", project: "shop", title: "Ship it", status: "in_progress", sessions: [], needs_you: true, last_at: "2026-10-17" };

test("a waiting child brings its parent to the owner once, alongside tasks", () => {
  const rows = [session("parent", "closed"), session("child", "waiting", { parent: "parent", title: "Approval" })];
  const queue = sessionQueue(rows, [task], "");
  assert.equal(queue.you.length, 2);
  assert.equal(queue.done.length, 0);
  assert.equal(queue.active.length, 0);
  assert.equal(sessionQueue(rows, [task], " approval ").you[0].family.c.id, "parent");
  assert.equal(sessionQueue(rows, [task], "task-12").you[0].task.id, task.id);
});

test("archived children remain searchable separately from an active parent", () => {
  const rows = [session("parent", "running"), session("child", "archived", { parent: "parent", title: "Contrast" })];
  const groups = sessionQueue(rows, [], "contrast");
  assert.equal(groups.archived[0].family.c.id, "child");
  assert.equal(groups.active.length, 0);
});

test("search includes done work without folding archived results into it", () => {
  const rows = [
    session("one", "running", { project: "Shop" }),
    session("two", "closed", { title: "Shop release" }),
    session("three", "archived", { folder: "/tmp/shop" }),
  ];
  const groups = sessionQueue(rows, [], "SHOP");
  assert.equal(groups.active[0].family.c.id, "one");
  assert.equal(groups.done[0].family.c.id, "two");
  assert.equal(groups.archived[0].family.c.id, "three");
  assert.deepEqual(sessionQueue(rows, [task], "no results"), { you: [], active: [], done: [], archived: [] });
});
