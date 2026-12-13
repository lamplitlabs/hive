import assert from "node:assert/strict";
import { test } from "node:test";
import { PROOF_STATE_WORD, lifecycleSession, markView, phaseColumns, phaseLabel, phaseLine, phasesSummary, progressLine, proofView, shortJob, stepViews, waitsOnWord } from "./lifecycle.ts";

// A task in Build, as GET tasks/{id}/lifecycle returns it.
const building = {
  task: "TASK-141",
  phase: "build",
  waits_on: "agent",
  note: "job-20261126T134608Z-6d882d is at work",
  rework: false,
  steps: [
    { phase: "intake", state: "passed", at: "2026-11-26T13:41:22Z", left: [{ kind: "task", id: "TASK-141", at: "2026-11-26T13:41:22Z" }, { kind: "origin", id: "chat:c-42" }], gate: "a lead takes the task up" },
    { phase: "shape", state: "passed", at: "2026-11-26T13:45:00Z", left: [{ kind: "lead", id: "job-20261126T134500Z-aaaaaa", note: "done", session: "run-lead" }], gate: "a job exists for the task" },
    { phase: "build", state: "current", at: "2026-11-26T13:46:08Z", left: [{ kind: "job", id: "job-20261126T134608Z-6d882d", note: "leased", session: "run-20261126T154346Z-237c5a" }], gate: "every step's run has ended" },
    { phase: "verify", state: "ahead", left: [], gate: "each step's own commits passed the check" },
    { phase: "review", state: "ahead", left: [], gate: "the reviewer says merge" },
    { phase: "deliver", state: "ahead", left: [], gate: "the pull request is merged" },
  ],
  phases: [
    { phase: "intake", label: "Intake", gate: "" },
    { phase: "shape", label: "Shape and plan", gate: "" },
  ],
};

test("phaseLine names the phase and who the task waits on", () => {
  assert.equal(phaseLine(building), "Build · an agent is at work");
  assert.equal(phaseLine({ phase: "review", waits_on: "owner" }), "Review · waits on you");
  assert.equal(phaseLine({ phase: "done", waits_on: "nobody" }), "Done");
  assert.equal(phaseLabel("shape"), "Shape and plan");
  assert.equal(phaseLabel("shape", [{ phase: "shape", label: "Plan", gate: "" }]), "Plan");
  assert.equal(phaseLabel("someday"), "someday");
  assert.equal(waitsOnWord("martians"), "");
});

test("stepViews keeps the order, the states and every mark", () => {
  const v = stepViews(building);
  assert.deepEqual(v.map((s) => s.phase), ["intake", "shape", "build", "verify", "review", "deliver"]);
  assert.deepEqual(v.map((s) => s.stateWord), ["Passed", "Passed", "Now", "Ahead", "Ahead", "Ahead"]);
  assert.equal(v[1].label, "Shape and plan");
  assert.equal(v[2].marks[0].text, "job 6d882d");
  assert.equal(v[2].marks[0].note, "at work");
  assert.deepEqual(v[2].marks[0].link, { to: "run", id: "run-20261126T154346Z-237c5a" });
  assert.equal(v[3].empty, "Nothing yet.");
  assert.equal(v[2].empty, "");
  assert.equal(progressLine(building), "Passed 2 of 6 phases");
  assert.equal(progressLine({ ...building, phase: "done" }), "Done: every phase passed");
  assert.equal(progressLine({ ...building, phase: "cancelled" }), "Cancelled after 2 of 6 phases");
  const skipped = stepViews({ ...building, steps: [{ phase: "review", state: "skipped", left: [], gate: "" }] });
  assert.equal(skipped[0].empty, "Passed over.");
});

test("markView makes every id a link where one exists", () => {
  assert.deepEqual(markView({ kind: "task", id: "TASK-1" }).link, { to: "task", id: "TASK-1" });
  const origin = markView({ kind: "origin", id: "chat:c-42" });
  assert.equal(origin.text, "from a conversation");
  assert.deepEqual(origin.link, { to: "chat", id: "c-42" });
  assert.equal(markView({ kind: "origin", id: "job:job-20261126T134608Z-abc123" }).text, "from job abc123");
  assert.equal(markView({ kind: "origin", id: "suggestion:SUG-007" }).text, "from SUG-007");
  // A session's own task was not filed from the session: it is the session's work, and opens it.
  const own = markView({ kind: "origin", id: "session:chat-20261018T100200-b9c0de" });
  assert.equal(own.text, "a session's own work");
  assert.deepEqual(own.link, { to: "chat", id: "chat-20261018T100200-b9c0de" });
  assert.equal(markView({ kind: "origin", id: "session:" }).link, null);
  const pr = markView({ kind: "pr", id: "276", url: "https://github.com/o/r/pull/276" });
  assert.equal(pr.text, "PR #276");
  assert.deepEqual(pr.link, { to: "url", href: "https://github.com/o/r/pull/276" });
  assert.equal(markView({ kind: "pr", id: "276" }).link, null);
  assert.equal(markView({ kind: "merge", id: "276", url: "u" }).text, "merged #276");
  assert.equal(markView({ kind: "verdict", id: "changes_requested", note: "add a test" }).text, "changes asked");
  assert.equal(markView({ kind: "verdict", id: "changes_requested", note: "add a test" }).note, "add a test");
  assert.equal(markView({ kind: "verdict", id: "something_new" }).text, "something new");
  const branch = markView({ kind: "branch", id: "hive/fjord-93/job-1", note: "job-20261126T134608Z-6d882d" });
  assert.equal(branch.note, "from job 6d882d");
  assert.equal(branch.link, null);
  // A job with no run yet has no link.
  assert.equal(markView({ kind: "job", id: "job-x", note: "queued" }).link, null);
  assert.equal(markView({ kind: "job", id: "job-x", note: "queued" }).note, "queued");
  assert.equal(shortJob("job-20261126T134608Z-6d882d"), "6d882d");
  assert.equal(shortJob("job-custom"), "job-custom");
});

const tasks = [{ id: "TASK-1" }, { id: "TASK-2" }, { id: "TASK-3" }, { id: "TASK-9" }];
const project = {
  project: "demo",
  phases: [
    { phase: "intake", label: "Intake", gate: "", tasks: ["TASK-1"] },
    { phase: "shape", label: "Shape and plan", gate: "", tasks: [] },
    { phase: "build", label: "Build", gate: "", tasks: ["TASK-2"] },
    { phase: "verify", label: "Verify", gate: "", tasks: [] },
    { phase: "review", label: "Review", gate: "", tasks: ["TASK-3", "TASK-7"] },
    { phase: "deliver", label: "Deliver", gate: "", tasks: [] },
    { phase: "done", label: "Done", gate: "", tasks: [] },
    { phase: "cancelled", label: "Cancelled", gate: "", tasks: [] },
  ],
  tasks: [
    { task: "TASK-1", phase: "intake", waits_on: "lead", note: "", rework: false },
    { task: "TASK-2", phase: "build", waits_on: "agent", note: "", rework: false },
    { task: "TASK-3", phase: "review", waits_on: "owner", note: "the reviewer handed it to you", rework: true },
    { task: "TASK-7", phase: "review", waits_on: "reviewer", note: "", rework: false },
  ],
};

test("a session's task: the mark that names the task opens the session", () => {
  const own = {
    ...building,
    task: "TASK-015",
    note: "session chat-20261018T100200-b9c0de works on it",
    steps: building.steps.map((s) => (s.phase === "intake" ? { ...s, left: [{ kind: "task", id: "TASK-015" }, { kind: "origin", id: "session:chat-20261018T100200-b9c0de" }] } : s)),
  };
  assert.equal(lifecycleSession(own), "chat-20261018T100200-b9c0de");
  const intake = stepViews(own).find((s) => s.phase === "intake");
  assert.deepEqual(intake.marks.map((m) => m.link), [{ to: "chat", id: "chat-20261018T100200-b9c0de" }, { to: "chat", id: "chat-20261018T100200-b9c0de" }]);
  assert.deepEqual(intake.marks.map((m) => m.text), ["TASK-015", "a session's own work"]);
  // A task somebody filed from a conversation keeps its own page.
  assert.equal(lifecycleSession(building), "");
  assert.deepEqual(stepViews(building).find((s) => s.phase === "intake").marks[0].link, { to: "task", id: "TASK-141" });
});

test("phaseColumns groups the page's tasks by the hub's phases", () => {
  const cols = phaseColumns(project, tasks);
  // Cancelled shows only when it holds a task.
  assert.deepEqual(cols.map((c) => c.phase), ["intake", "shape", "build", "verify", "review", "deliver", "done"]);
  const ids = (p) => cols.find((c) => c.phase === p).tasks.map((t) => t.task.id);
  // TASK-9 was filed after the hub read: it waits in Intake.
  assert.deepEqual(ids("intake"), ["TASK-1", "TASK-9"]);
  assert.equal(cols[0].tasks[1].note, "not placed yet");
  assert.deepEqual(ids("build"), ["TASK-2"]);
  // TASK-7 is filtered out by the page, so it is left out here too.
  assert.deepEqual(ids("review"), ["TASK-3"]);
  const review = cols.find((c) => c.phase === "review").tasks[0];
  assert.equal(review.waits, "waits on you");
  assert.equal(review.rework, true);
  assert.equal(phasesSummary(cols), "4 open tasks, most in Intake; 1 waits on you.");
});

test("phaseColumns without a hub answer places nothing", () => {
  const cols = phaseColumns(null, tasks);
  assert.equal(cols.reduce((a, c) => a + c.tasks.length, 0), 0);
  assert.equal(phasesSummary(cols), "No open task. Everything here is done or cancelled.");
  const withCancelled = phaseColumns({ ...project, phases: undefined, tasks: [{ task: "TASK-1", phase: "cancelled", waits_on: "nobody", note: "cancelled", rework: false }] }, tasks);
  assert.ok(withCancelled.some((c) => c.phase === "cancelled" && c.tasks.length === 1));
});

test("phaseColumns puts the owner's waits first in each column", () => {
  const p = {
    project: "demo",
    phases: [{ phase: "review", label: "Review", gate: "", tasks: ["T3", "T2", "T1"] }],
    tasks: [
      { task: "T3", phase: "review", waits_on: "runner", note: "", rework: false },
      { task: "T2", phase: "review", waits_on: "reviewer", note: "", rework: false },
      { task: "T1", phase: "review", waits_on: "owner", note: "", rework: false },
    ],
  };
  const ts = ["T1", "T2", "T3"].map((id) => ({ id, title: id }));
  const review = phaseColumns(p, ts).find((c) => c.phase === "review");
  assert.deepEqual(review.tasks.map((t) => t.task.id), ["T1", "T2", "T3"]);
  assert.equal(review.tasks[0].waits, "waits on you");
});

test("Done and Cancelled read in the page's order, so an older page adds below", () => {
  const p = {
    project: "demo",
    // The hub lists a phase's tasks by id, the later one first.
    phases: [
      { phase: "build", label: "Build", gate: "", tasks: ["T9", "T8"] },
      { phase: "done", label: "Done", gate: "", tasks: ["T7", "T5", "T4", "T2"] },
      { phase: "cancelled", label: "Cancelled", gate: "", tasks: ["T6", "T3"] },
    ],
    tasks: ["T9", "T8", "T7", "T6", "T5", "T4", "T3", "T2"].map((task) => ({ task, phase: task > "T7" ? "build" : task === "T6" || task === "T3" ? "cancelled" : "done", waits_on: "nobody", note: "", rework: false })),
  };
  const t = (id) => ({ id, title: id });
  const ids = (cols, phase) => cols.find((c) => c.phase === phase).tasks.map((x) => x.task.id);
  // The page's list is newest change first: T2 finished last, then T7; T3 was cancelled after T6.
  const page = ["T8", "T9", "T2", "T3", "T7", "T6"].map(t);
  const first = phaseColumns(p, page);
  assert.deepEqual(ids(first, "done"), ["T2", "T7"]);
  assert.deepEqual(ids(first, "cancelled"), ["T3", "T6"]);
  // The open phases keep the hub's order.
  assert.deepEqual(ids(first, "build"), ["T9", "T8"]);
  // The next page of finished tasks goes under the ones already there.
  const more = phaseColumns(p, [...page, ...["T5", "T4"].map(t)]);
  assert.deepEqual(ids(more, "done"), ["T2", "T7", "T5", "T4"]);
});

// The contract's example: GET tasks/{id}/lifecycle of a task whose brief ends with its proof.
const proof = {
  items: [
    { n: 1, text: "a unit test beside next_experiment_skips_recent_attempts", state: "met" },
    { n: 2, text: "the project's check passes", state: "met" },
    { n: 3, text: "after landing, the daemon log shows a lamplitlabs experiment", state: "later" },
  ],
  number: 426,
  verdict: "merged",
  by: "yarrow-175",
  at: "2026-12-04T11:59:40Z",
};
const unchecked = { items: proof.items.map((i) => ({ ...i, state: "open" })), number: 0, verdict: "", by: "", at: "" };

test("the proof says who checked it and where, and each check's state in a word", () => {
  const v = proofView({ phase: "done", proof });
  assert.equal(v.line, "Checked by yarrow-175 on pull request #426");
  assert.equal(v.at, "2026-12-04T11:59:40Z");
  assert.deepEqual(v.rows.map((r) => [r.n, r.state, r.word]), [[1, "met", "Met"], [2, "met", "Met"], [3, "later", "After the merge"]]);
  assert.equal(v.rows[0].text, "a unit test beside next_experiment_skips_recent_attempts");
  assert.deepEqual(PROOF_STATE_WORD, { met: "Met", not_met: "Not met", later: "After the merge", open: "Not checked yet" });
});

test("the proof's line follows the verdict", () => {
  const line = (over, phase = "review") => proofView({ phase, proof: { ...proof, ...over } }).line;
  assert.equal(line({ verdict: "approved" }, "deliver"), "Approved by yarrow-175 on pull request #426; not merged yet");
  assert.equal(line({ verdict: "changes" }), "The reviewer asked for changes");
  assert.equal(line({ verdict: "owner" }), "Handed to you");
  // A verdict without a name or a number says what it knows.
  assert.equal(line({ verdict: "merged", by: "" }, "done"), "Checked on pull request #426");
  assert.equal(line({ verdict: "merged", number: 0 }, "done"), "Checked by yarrow-175");
  // No verdict named the checks: before a review, and on a task that ended without one.
  assert.equal(proofView({ phase: "build", proof: unchecked }).line, "The reviewer checks these off");
  assert.equal(proofView({ phase: "review", proof: unchecked }).line, "The reviewer checks these off");
  assert.equal(proofView({ phase: "done", proof: unchecked }).line, "No review checked these off");
  assert.equal(proofView({ phase: "cancelled", proof: unchecked }).line, "No review checked these off");
  assert.equal(proofView({ phase: "done", proof: unchecked }).at, "");
});

test("a check the reviewer did not name stays not checked yet, also under a verdict", () => {
  const some = { ...proof, verdict: "changes", items: [{ n: 1, text: "a", state: "met" }, { n: 2, text: "b", state: "not_met" }, { n: 3, text: "c", state: "open" }, { n: 4, text: "d", state: "skipped_by_a_newer_hub" }] };
  const v = proofView({ phase: "review", proof: some });
  assert.deepEqual(v.rows.map((r) => r.word), ["Met", "Not met", "Not checked yet", "Not checked yet"]);
  assert.deepEqual(v.rows.map((r) => r.state), ["met", "not_met", "open", "open"]);
});

test("no proof in the answer draws nothing, and the proof rides on the Review phase only", () => {
  assert.equal(proofView(building), null);
  assert.equal(proofView({ phase: "review", proof: { ...proof, items: [] } }), null);
  assert.ok(stepViews(building).every((s) => s.proof === null));
  const v = stepViews({ ...building, proof });
  assert.deepEqual(v.map((s) => (s.proof ? s.phase : "")).filter(Boolean), ["review"]);
  assert.equal(v[4].proof.rows.length, 3);
});
