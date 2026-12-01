import test from "node:test";
import assert from "node:assert/strict";
import { aboutTasks, pickableTasks, takesAnswer } from "./about-tasks.ts";

const task = (id, status = "open", title = "Title of " + id) => ({ id, status, title, brief: "The whole brief" });
const named = (id, status = "done", title = "Title of " + id) => ({ id, status, title });

test("the chat knows each task the hub named, and a task loaded whole wins", () => {
  const about = aboutTasks([named("TASK-001"), named("TASK-002", "review", "Stale title")], [task("TASK-002", "in_progress", "Fresh title"), undefined]);
  assert.deepEqual([...about.keys()], ["TASK-001", "TASK-002"]);
  assert.equal(about.get("TASK-001").title, "Title of TASK-001");
  assert.equal(about.get("TASK-001").status, "done");
  assert.equal(about.get("TASK-002").title, "Fresh title");
  assert.equal(about.get("TASK-002").status, "in_progress");
  // An older hub names no tasks: what was loaded is all there is.
  assert.deepEqual([...aboutTasks(undefined, [task("TASK-003")]).keys()], ["TASK-003"]);
  assert.equal(aboutTasks(undefined, []).size, 0);
});

test("a finished task takes no answer; an unknown one still does", () => {
  for (const s of ["open", "planned", "in_progress", "review"]) assert.equal(takesAnswer({ status: s }), true, s);
  for (const s of ["done", "cancelled"]) assert.equal(takesAnswer({ status: s }), false, s);
  assert.equal(takesAnswer(undefined), true);
});

test("a session can be about an open task, or the one picked though it finished", () => {
  const open = [task("TASK-009"), task("TASK-007", "review")];
  const about = aboutTasks([named("TASK-002"), named("TASK-007", "review")], open);
  const ids = (picked) => pickableTasks(open, about, picked).map((t) => t.id);
  assert.deepEqual(ids(null), ["TASK-009", "TASK-007"]);
  assert.deepEqual(ids("TASK-007"), ["TASK-009", "TASK-007"], "an open one is not listed twice");
  assert.deepEqual(ids("TASK-002"), ["TASK-009", "TASK-007", "TASK-002"], "the finished one picked follows the open ones");
  assert.deepEqual(ids("TASK-404"), ["TASK-009", "TASK-007"], "a task nobody knows adds nothing");
  // A list that still holds a finished task (a read that has not caught up) leaves it out.
  assert.deepEqual(pickableTasks([task("TASK-001", "done")], new Map(), null), []);
});
