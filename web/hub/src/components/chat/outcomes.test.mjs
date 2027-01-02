import assert from "node:assert/strict";
import { test } from "node:test";
import { register } from "node:module";

register("../project/tsx-test-loader.mjs", import.meta.url);
const { finishable, finishedWords, outcomeIndex, outcomeList } = await import("./outcomes.ts");
const { sessionQueue } = await import("./session-queue.ts");

const merged = {
  id: "TASK-2", session: "original", project: "shop", title: "Calculate totals",
  state: "blocked", request: "Support foreign currencies.", note: "The browser did not start.",
  sha: "fee1abc", url: "", number: 42, at: "2026-09-05T12:00:00Z", checks: ["The order is priced in yen."], evidence: [""],
};
const verified = { ...merged, id: "TASK-1", session: "", project: "demo", at: "2026-09-01T12:00:00Z", number: 420, state: "verified" };
const rows = [merged, verified];

test("new updates have a strict seen cutoff but search still reaches older history", () => {
  const cutoff = Date.parse(verified.at);
  assert.deepEqual(outcomeList(rows, "", cutoff), [merged]);
  assert.deepEqual(outcomeList(rows, "", Date.parse(merged.at)), []);
  assert.deepEqual(outcomeList(rows, "", 0), rows);
  for (const query of [" Verified ", "demo", "PR #420"]) {
    assert.deepEqual(outcomeList(rows, query, cutoff), [verified]);
  }
  for (const query of ["#42", "PR 42", "42", "blocked", "shop"]) {
    assert.deepEqual(outcomeList(rows, query, cutoff), [merged]);
  }
  assert.deepEqual(outcomeList(rows, "FOREIGN CURRENCIES", cutoff), rows);
  assert.deepEqual(outcomeList([{ ...merged, state: "unknown" }, verified], "verified", 0), [verified]);
});

test("a closed session and a completed task are not done with outstanding checks", () => {
  const session = { id: merged.session, parent: "", status: "closed", created_at: verified.at };
  const task = { id: verified.id, title: verified.title, project: "demo", sessions: [], status: "done", last_at: verified.at };
  for (const state of ["needs_you", "blocked", "partial", "unknown", "verifying", "review", "working"]) {
    const index = outcomeIndex(rows.map((row) => ({ ...row, state })));
    const queue = sessionQueue([session], [task], "", index);
    assert.equal(queue.done.length, 0, state);
    assert.equal(queue.you.length + queue.active.length, 2, state);
    assert.equal(sessionQueue([session], [task], "#420", index).done.length, 0, state);
  }
  const index = outcomeIndex(rows);
  assert.equal(sessionQueue([session], [task], "#42", index).you[0].family.c.id, session.id);
  assert.equal(sessionQueue([session], [task], "#420", index).done[0].task.id, task.id);
});

test("finish all takes what nobody moves, and a question only when asked for", () => {
  const rows = ["blocked", "unknown", "needs_you", "working", "verified"].map((state) => ({
    ...merged, id: state, state, can_finish: ["blocked", "unknown", "needs_you"].includes(state),
  }));
  const ids = (filter) => finishable(rows, filter).map((r) => r.id);
  assert.deepEqual(ids("all"), ["blocked", "unknown"]);
  assert.deepEqual(finishable(rows.filter((r) => r.state === "needs_you"), "needs_you").map((r) => r.id), ["needs_you"]);
  assert.equal(finishedWords(1, 1), "Finished 1 result.");
  assert.equal(finishedWords(5, 3), "Finished 3 results. 2 changed meanwhile and were left alone.");
});

test("a finished result is done, and in the history alone", () => {
  const mine = { ...verified, state: "finished" };
  assert.deepEqual(outcomeList([merged, mine], "", 0), [merged], "no news to who finished it");
  assert.deepEqual(outcomeList([merged, mine], "", "all"), [merged, mine]);
  assert.deepEqual(outcomeList([merged, mine], "finished", 0), [mine]);
  const task = { id: mine.id, title: "x", project: "demo", sessions: [], status: "done", last_at: mine.at };
  assert.equal(sessionQueue([], [task], "", outcomeIndex([mine])).done.length, 1);
});
