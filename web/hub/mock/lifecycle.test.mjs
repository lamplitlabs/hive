import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { register } from "node:module";
import { dirname, join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { projectLifecycle, taskLifecycle } from "./lifecycle.mjs";

// task-groups.ts imports session-state extensionless, the way Next resolves
// it; the hub's test loader resolves it here.
register("../src/components/project/tsx-test-loader.mjs", import.meta.url);

const { jobWaitingForPr, ownerTurn } = await import("../src/components/chat/task-groups.ts");

const task = (over) => ({ id: "TASK-1", project: "demo", status: "open", lead: "", created_at: "2026-11-26T10:00:00Z", ...over });

test("the mock places a task on its phase with its marks", () => {
  const intake = taskLifecycle({ task: task() });
  assert.equal(intake.phase, "intake");
  assert.equal(intake.waits_on, "lead");
  assert.deepEqual(intake.steps.map((s) => s.state), ["current", "ahead", "ahead", "ahead", "ahead", "ahead"]);

  const build = taskLifecycle({
    task: task({ status: "in_progress", lead: "lead-a", origin: "chat:c-1" }),
    jobs: [{ id: "job-20261126T100500Z-abc123", kind: "task", status: "leased", harness_session: "run-1", created_at: "2026-11-26T10:05:00Z" }],
  });
  assert.equal(build.phase, "build");
  assert.equal(build.waits_on, "agent");
  assert.deepEqual(build.steps[0].left.map((m) => m.kind), ["task", "origin"]);
  assert.equal(build.steps[2].left[0].session, "run-1");
  assert.equal(build.phases.length, 6);

  const review = taskLifecycle({
    task: task({ status: "review", lead: "lead-a" }),
    jobs: [{ id: "job-x", kind: "task", status: "done", branch: "hive/a/job-x" }],
    delivery: { state: "needs_owner", number: 12, url: "https://github.com/o/r/pull/12", at: "2026-11-26T11:00:00Z", note: "" },
  });
  assert.equal(review.phase, "review");
  assert.equal(review.waits_on, "owner");
  assert.deepEqual(review.steps[4].left.map((m) => m.kind), ["pr", "verdict"]);

  const cancelled = taskLifecycle({ task: task({ status: "cancelled" }) });
  assert.equal(cancelled.phase, "cancelled");
  assert.equal(cancelled.steps[0].state, "passed");
  assert.equal(cancelled.steps[2].state, "skipped");
});

test("the mock groups a project's tasks by phase", () => {
  const p = projectLifecycle("demo", [{ task: task() }, { task: task({ id: "TASK-2", status: "done" }) }]);
  assert.deepEqual(p.phases.find((x) => x.phase === "intake").tasks, ["TASK-1"]);
  assert.deepEqual(p.phases.find((x) => x.phase === "done").tasks, ["TASK-2"]);
  assert.equal(p.phases.length, 8);
  assert.equal(p.tasks.length, 2);
  // By id, the later one first, as the hub lists them.
  const many = projectLifecycle("demo", ["TASK-002", "TASK-010", "TASK-001"].map((id) => ({ task: task({ id }) })));
  assert.deepEqual(many.tasks.map((r) => r.task), ["TASK-010", "TASK-002", "TASK-001"]);
  assert.deepEqual(many.phases.find((x) => x.phase === "intake").tasks, ["TASK-010", "TASK-002", "TASK-001"]);
});

// The cases crates/hive-hub/src/phases.rs writes into a store and reads
// back through the hub's routes: the mock answers every one with what the
// hub serializes, field for field (lifecycle-answers.json, written by the
// hub's test), and the Sessions list's owner rule waits on the owner where
// the hub does.
const here = dirname(fileURLToPath(import.meta.url));
const read = (name) => JSON.parse(readFileSync(join(here, name), "utf8"));
const { cases, defaults } = read("lifecycle-cases.json");
const { phases, answers } = read("lifecycle-answers.json");

// A case's `check` is its task_outcomes phase; the hub serves these as `checking`.
const HIVES_CHECK = new Set(["pending", "verify", "repair", "landing"]);

// A case as the mock reads a task detail, with the fixture's defaults for
// what the case leaves out and the store's clock for the events' time.
const detailOf = (c) => ({
  task: task({ ...c.task, checking: HIVES_CHECK.has(c.check), id: defaults.task_id, created_at: defaults.task_created_at }),
  jobs: c.jobs.map((j) => ({ created_at: defaults.job.created_at, finished_at: "", branch: "", ...j })),
  delivery: c.delivery ? { ...defaults.delivery, at: defaults.at, ...c.delivery } : null,
});

test("the mock answers every shared case with what the hub's route serializes", () => {
  assert.ok(cases.length >= 25);
  assert.deepEqual(Object.keys(answers).sort(), cases.map((c) => c.name).sort());
  for (const c of cases) {
    const { phases: mine, ...l } = taskLifecycle(detailOf(c));
    assert.deepEqual([l.phase, l.waits_on], [c.phase, c.waits_on], c.name);
    assert.deepEqual(l, answers[c.name], c.name);
    assert.deepEqual(mine, phases, c.name);
    const row = projectLifecycle("proj", [detailOf(c)]).tasks[0];
    assert.deepEqual(row, { task: l.task, phase: l.phase, waits_on: l.waits_on, note: l.note, rework: l.rework }, c.name);
  }
});

test("the Sessions list waits on the owner exactly where the hub does", () => {
  for (const c of cases) {
    const d = detailOf(c);
    const waiting = d.jobs.some((j) => j.kind !== "lead" && jobWaitingForPr(j.status, j.branch));
    const turn = ownerTurn(c.task.status, d.delivery && (waiting || !d.delivery.state.startsWith("held")) ? d.delivery.state : "", d.task.checking);
    // A closed task is the board's word, whoever's turn its pull request was.
    const open = c.phase !== "done" && c.phase !== "cancelled";
    assert.equal(turn && open, c.waits_on === "owner", c.name);
  }
});

test("a fixture task's proof rides on its lifecycle, and a task without one leaves the field out", () => {
  // The shared cases name no proof: the answers the Rust test writes stay as they are.
  for (const c of cases) assert.ok(!("proof" in taskLifecycle(detailOf(c))), c.name);
  const fixture = (id) => read("api/tasks/" + id + ".json");
  for (const id of ["TASK-001", "TASK-002", "TASK-003", "TASK-004"]) assert.ok(!("proof" in taskLifecycle(fixture(id))), id);

  // TASK-005: its pull request merged and the reviewer checked the proof off.
  const merged = taskLifecycle(fixture("TASK-005"));
  assert.equal(merged.phase, "done");
  assert.deepEqual(Object.keys(merged.proof), ["at", "by", "items", "number", "verdict"]);
  assert.deepEqual([merged.proof.verdict, merged.proof.by, merged.proof.number], ["merged", "granite", 228]);
  assert.deepEqual(merged.proof.items.map((i) => [i.n, i.state]), [[1, "met"], [2, "met"], [3, "later"]]);
  assert.equal(merged.steps.find((s) => s.phase === "review").left.find((m) => m.kind === "pr").id, String(merged.proof.number));

  // TASK-006: in review, sent back with one check not met and one the reviewer did not name.
  const back = taskLifecycle(fixture("TASK-006"));
  assert.deepEqual([back.phase, back.waits_on, back.rework], ["review", "lead", true]);
  assert.equal(back.proof.verdict, "changes");
  assert.deepEqual(back.proof.items.map((i) => i.state), ["met", "not_met", "open"]);

  // The brief ends with the same checks, one per list line under "Proof:".
  for (const id of ["TASK-005", "TASK-006"]) {
    const d = fixture(id);
    const lines = d.task.brief.split("\nProof:\n")[1].split("\n").map((l) => l.replace(/^- /, ""));
    assert.deepEqual(lines, d.proof.items.map((i) => i.text), id);
    assert.equal(d.revisions[0].brief, d.task.brief, id);
  }
});
