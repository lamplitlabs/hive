import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { test } from "node:test";
import { CATEGORIES, EARLIER_LIMIT, RESULT_CHARS, advanceBackground, backgroundDetail, backgroundList, categoryOf, stepCount, stopBackground } from "./background.mjs";
import { STEPS_KEPT_DAYS, backgroundFixtures } from "./background-fixtures.mjs";

// The same cases crates/hive-hub/src/chat_background.rs proves on the hub,
// and what the mock's own jobs must hold for the Sessions page to show
// every state it draws.
const NOW = "2026-09-11T09:00:00Z";
const params = (q = "") => new URLSearchParams(q);
const job = (id, over = {}) => ({
  id,
  project: "demo",
  kind: "improve",
  title: "Work " + id,
  brief: "Do " + id + ".",
  source: "daemon:sweep",
  status: "done",
  created_at: "2026-09-11T08:00:00Z",
  created_by: "daemon",
  lease_agent: "",
  agent: "",
  finished_at: "2026-09-11T08:10:00Z",
  result: "done - " + id,
  branch: "",
  ...over,
});
const session = (id, jobId, over = {}) => ({ id, job_id: jobId, agent: "fjord", status: "submitted", started_at: "2026-09-11T08:01:00Z", updated_at: "2026-09-11T08:09:00Z", ended_at: "2026-09-11T08:09:00Z", steps: 4, cost: 2, ...over });
const list = (jobs, sessions = [], q = "") => backgroundList(jobs, sessions, params(q), NOW);
const ids = (r) => r.body.sessions.map((s) => s.job);

test("three jobs of one title are one row that describes the newest", () => {
  const review = (id, at, over) => job(id, { kind: "review", title: "Review PR #7", created_at: at, ...over });
  const jobs = [review("job-a", "2026-09-11T06:00:00Z"), review("job-c", "2026-09-11T08:00:00Z", { result: "reviewed #7: merged." }), review("job-b", "2026-09-11T07:00:00Z")];
  const r = list(jobs, [session("run-c", "job-c", { agent: "cinder", steps: 9, cost: 3 })]);
  assert.equal(r.status, 200);
  assert.deepEqual(ids(r), ["job-c"]);
  const row = r.body.sessions[0];
  assert.equal(row.runs, 3);
  assert.deepEqual(
    [row.category, row.session, row.status, row.agent, row.steps, row.cost, row.result],
    ["review", "run-c", "submitted", "cinder", 9, 3, "reviewed #7: merged."],
  );
});

test("a fold is described by the job an agent works on, even behind a newer finished one", () => {
  const jobs = [
    job("job-old", { title: "Same", status: "leased", lease_agent: "ember", finished_at: "", result: "", created_at: "2026-09-11T07:00:00Z" }),
    job("job-new", { title: "Same", created_at: "2026-09-11T08:00:00Z" }),
  ];
  const r = list(jobs);
  assert.deepEqual(ids(r), ["job-old"]);
  assert.deepEqual([r.body.sessions[0].job_status, r.body.sessions[0].runs, r.body.working], ["leased", 2, 1]);
});

test("a row without a session reads its times and its agent from the job", () => {
  const r = list([job("job-a", { agent: "delta" })]);
  const row = r.body.sessions[0];
  assert.deepEqual(
    [row.session, row.status, row.agent, row.started_at, row.updated_at, row.ended_at, row.steps, row.cost],
    ["", "", "delta", "2026-09-11T08:00:00Z", "2026-09-11T08:10:00Z", "2026-09-11T08:10:00Z", 0, 0],
  );
});

test("a job of an owner's task is not a background session", () => {
  const r = list([job("job-task", { source: "task:TASK-001" }), job("job-own")]);
  assert.deepEqual(ids(r), ["job-own"]);
  assert.equal(r.body.counts.all, 1);
});

test("every job kind has its category", () => {
  const want = { improve: "improve", experiment: "improve", baseline: "improve", review: "review", reflect: "research", onboard: "research", answer: "research", lead: "lead", ballot: "vote", clean: "other", task: "other", "a-new-kind": "other", "": "other" };
  for (const [kind, category] of Object.entries(want)) assert.equal(categoryOf(kind), category, kind);
  assert.deepEqual(CATEGORIES, ["improve", "review", "research", "lead", "vote", "other"]);
});

test("the category filter narrows the rows, never the counts, and refuses an unknown word", () => {
  const jobs = [job("job-i"), job("job-r", { kind: "review" }), job("job-v", { kind: "ballot" })];
  const r = list(jobs, [], "category=review");
  assert.deepEqual(ids(r), ["job-r"]);
  assert.deepEqual([r.body.counts.all, r.body.counts.improve, r.body.counts.review, r.body.counts.vote], [3, 1, 1, 1]);
  const bad = list(jobs, [], "category=reviews");
  assert.equal(bad.status, 400);
  assert.equal(bad.body.error, "Invalid category");
  assert.ok(bad.body.why && bad.body.fix);
});

// Seven finished folds an hour apart, one queued and one leased, both older than every finished one.
function paged() {
  const jobs = [];
  for (let i = 0; i < 7; i++) jobs.push(job("job-done-" + i, { created_at: "2026-09-11T0" + i + ":00:00Z" }));
  jobs.push(job("job-queued", { status: "queued", finished_at: "", result: "", created_at: "2026-09-01T00:00:00Z" }));
  jobs.push(job("job-leased", { status: "leased", lease_agent: "ember", finished_at: "", result: "", created_at: "2026-08-01T00:00:00Z" }));
  return jobs;
}

test("unfinished folds come first, the leased before the queued, and do not count against the limit", () => {
  const r = list(paged(), [], "limit=2");
  assert.deepEqual(ids(r), ["job-leased", "job-queued", "job-done-6", "job-done-5"]);
  assert.deepEqual([r.body.has_more, r.body.next_before], [true, "2026-09-11T05:00:00Z~job-done-5"]);
});

test("queued folds follow queue time and sequence, ahead of pauses and timers", () => {
  const queued = (id, over) => job(id, { status: "queued", finished_at: "", result: "", ...over });
  const jobs = [
    queued("retry", { created_at: "2026-09-01T00:00:00Z", queued_at: NOW }),
    queued("a", { queue_seq: 12 }),
    queued("z", { queue_seq: 11 }),
    queued("paused", { lead_paused: true, created_at: "2026-09-02T00:00:00Z" }),
    job("timer", { status: "waiting" }),
    job("leased", { status: "leased" }),
    job("done"),
  ];
  const r = list(jobs);
  assert.deepEqual(ids(r), ["leased", "z", "a", "retry", "timer", "paused", "done"]);
  const [leased, first, , retry, , paused] = r.body.sessions;
  assert.ok(!("queued_at" in leased));
  assert.equal(first.queued_at, first.created_at);
  assert.ok(!("lead_paused" in first));
  assert.equal(retry.queued_at, NOW);
  assert.deepEqual([paused.job_status, paused.lead_paused, paused.queued_at], ["queued", true, paused.created_at]);
  const detail = backgroundDetail(jobs, [], "paused").body.session;
  assert.deepEqual([detail.lead_paused, detail.queued_at], [true, paused.queued_at]);
});

test("a fold picks its first eligible job, using fixture order for ties without events", () => {
  const jobs = ["z", "a", "paused"].map((id) => job(id, { title: "One", status: "queued", lead_paused: id === "paused" }));
  jobs.push(job("waiting", { title: "One", status: "waiting", created_at: NOW }));
  const r = list(jobs);
  assert.deepEqual(ids(r), ["z"]);
  assert.equal(r.body.sessions[0].runs, 4);
});

test("paging with before walks every finished fold once", () => {
  const jobs = paged();
  // Two folds of one second: the id breaks the tie across a page edge.
  jobs.push(job("job-done-3b", { created_at: "2026-09-11T03:00:00Z" }));
  const seen = [];
  let r = list(jobs, [], "limit=1");
  seen.push(...ids(r).filter((id) => id.startsWith("job-done")));
  for (let guard = 0; r.body.has_more && guard < 20; guard++) {
    r = list(jobs, [], "limit=1&before=" + encodeURIComponent(r.body.next_before));
    assert.equal(r.body.sessions.length, 1, "a later page holds finished folds alone");
    seen.push(...ids(r));
  }
  assert.deepEqual(seen, ["job-done-6", "job-done-5", "job-done-4", "job-done-3b", "job-done-3", "job-done-2", "job-done-1", "job-done-0"]);
  assert.deepEqual([r.body.has_more, r.body.next_before], [false, null]);
});

test("a before that next_before did not give is refused, and so is a limit that is no number", () => {
  for (const q of ["before=2026-09-11T03:00:00Z", "before=~job-a", "before=2026-09-11T03:00:00Z~", "limit=ten", "limit=-1"]) {
    const r = list(paged(), [], q);
    assert.equal(r.status, 400, q);
    assert.ok(r.body.error && r.body.why && r.body.fix, q);
  }
  // A limit past the most a page holds is clamped, not refused; 0 reads as 1.
  assert.equal(list(paged(), [], "limit=100000").status, 200);
  assert.equal(list(paged(), [], "limit=0").body.sessions.filter((s) => s.job.startsWith("job-done")).length, 1);
});

test("counts are the last day and the unfinished; working is the leased; a project narrows both", () => {
  const jobs = [
    job("job-fresh"),
    job("job-old", { kind: "review", created_at: "2026-09-01T00:00:00Z" }),
    job("job-old-queued", { kind: "lead", status: "queued", finished_at: "", result: "", created_at: "2026-09-01T00:00:00Z" }),
    job("job-leased", { kind: "ballot", status: "leased", lease_agent: "ember", finished_at: "", result: "" }),
    job("job-other-project", { project: "other", kind: "review" }),
  ];
  const all = list(jobs);
  assert.deepEqual(all.body.counts, { all: 4, improve: 1, review: 1, research: 0, lead: 1, vote: 1, other: 0 });
  assert.equal(all.body.working, 1);
  const narrowed = list(jobs, [], "category=lead");
  assert.deepEqual(narrowed.body.counts, all.body.counts);
  assert.equal(narrowed.body.working, 1);
  const one = list(jobs, [], "project=other");
  assert.deepEqual([one.body.counts.all, one.body.counts.review, one.body.working, ids(one)], [1, 1, 0, ["job-other-project"]]);
});

test("a row's result is one line, clipped; the opened job has it whole", () => {
  const long = "done - first line\n\n  second   line " + "x".repeat(400);
  const jobs = [job("job-long", { result: long })];
  const row = list(jobs).body.sessions[0];
  assert.ok(!/\s{2,}|\n/.test(row.result));
  assert.ok(row.result.startsWith("done - first line second line x"));
  assert.equal(Array.from(row.result).length, RESULT_CHARS + 1);
  assert.ok(row.result.endsWith("…"));
  assert.equal(backgroundDetail(jobs, [], "job-long").body.session.result, long);
});

test("one job opens with its brief, its branch, its runs oldest first and the earlier jobs of its fold", () => {
  const jobs = [job("job-now", { title: "Nightly", brief: "Line one.\nLine two.", branch: "hive/x/job-now" })];
  for (let i = 0; i < EARLIER_LIMIT + 3; i++)
    jobs.push(job("job-e" + String(i).padStart(2, "0"), { title: "Nightly", created_at: "2026-09-" + String(i + 1).padStart(2, "0") + "T00:00:00Z", finished_at: "2026-09-" + String(i + 1).padStart(2, "0") + "T00:05:00Z", agent: "delta" }));
  jobs.push(job("job-task", { title: "Nightly", source: "task:TASK-009" }), job("job-elsewhere", { title: "Nightly", project: "other" }));
  const sessions = [session("run-2", "job-now", { started_at: "2026-09-11T08:05:00Z" }), session("run-1", "job-now", { status: "resumed" }), session("run-x", "job-e00")];
  const r = backgroundDetail(jobs, sessions, "job-now");
  assert.equal(r.status, 200);
  assert.deepEqual([r.body.session.brief, r.body.session.branch, r.body.session.runs, r.body.session.session], ["Line one.\nLine two.", "hive/x/job-now", EARLIER_LIMIT + 4, "run-2"]);
  assert.deepEqual(r.body.runs.map((s) => s.id), ["run-1", "run-2"]);
  assert.equal(r.body.earlier_total, EARLIER_LIMIT + 3);
  assert.equal(r.body.earlier.length, EARLIER_LIMIT);
  assert.deepEqual(r.body.earlier[0], { job: "job-e22", job_status: "done", agent: "delta", at: "2026-09-23T00:05:00Z", result: "done - job-e22" });
  assert.ok(!r.body.earlier.some((e) => e.job === "job-task" || e.job === "job-elsewhere"));

  // A task's job opens too (the page links to it from a run); it is its own fold.
  assert.equal(backgroundDetail(jobs, sessions, "job-task").body.earlier_total, 0);
  const none = backgroundDetail(jobs, sessions, "job-nope");
  assert.deepEqual([none.status, none.body.error], [404, "No such session"]);
  assert.equal(backgroundDetail(jobs, sessions, "job-elsewhere", "demo").status, 404, "a hub scoped to one project opens that project's jobs alone");
});

test("the mock's own jobs show every state the page draws", () => {
  const bg = backgroundFixtures(NOW);
  for (const s of bg.sessions) {
    const j = bg.jobs.find((x) => x.id === s.job_id);
    assert.ok(j, s.id + " has its job");
    assert.equal(s.job_title, j.title);
    const steps = bg.steps[s.id];
    steps.forEach((step, i) => {
      assert.equal(step.n, i, s.id + " numbers its steps from 0 without a gap");
      if (i) assert.ok(step.at >= steps[i - 1].at, s.id + " steps go forward in time");
    });
    if (steps.length) {
      // As on the hub, a run's `steps` counts its tool calls, not its transcript's rows.
      assert.equal(s.steps, stepCount(steps), s.id);
      assert.ok(s.steps > 0 && s.steps < steps.length, s.id);
      assert.ok(steps.at(-1).at <= NOW && steps[0].at >= s.started_at, s.id + " steps lie inside the run");
      if (s.status !== "running") assert.equal(steps.at(-1).kind, "exit", s.id + " ends with its exit");
    } else {
      // Counts without steps: the hub dropped the transcript of an old run.
      assert.ok(s.steps > 0 && Date.parse(NOW) - Date.parse(s.ended_at) > STEPS_KEPT_DAYS * 86_400_000, s.id);
    }
    for (const key of ["id", "run_id", "job_id", "agent", "project", "executor", "provider", "model", "cwd", "status", "exit_status", "submission", "error", "steps", "calls", "prompt_tokens", "completion_tokens", "cost", "started_at", "updated_at", "ended_at", "trajectory", "cancel_requested_at"])
      assert.ok(key in s, s.id + " has " + key);
  }
  assert.equal(new Set(bg.jobs.map((j) => j.id)).size, bg.jobs.length, "job ids are unique");
  for (const j of bg.jobs) {
    assert.ok(j.brief.split("\n").length >= 4, j.id + " has a brief of several lines");
    assert.ok(!j.source.startsWith("task:"), j.id);
    assert.ok(["demo-app", "demo-lib", "hive"].includes(j.project), j.id);
  }

  const r = backgroundList(bg.jobs, bg.sessions, params(), NOW);
  assert.equal(r.body.has_more, true);
  const rows = r.body.sessions;
  assert.deepEqual(rows.slice(0, 2).map((s) => s.job_status), ["leased", "waiting"]);
  assert.equal(Date.parse(rows[1].wait_until), Date.parse(NOW) + 45 * 60000);
  assert.equal(rows.filter((s) => s.job_status === "leased").length, 1);
  assert.equal(rows.filter((s) => s.job_status === "waiting").length, 1);
  assert.equal(r.body.working, 1);
  for (const c of CATEGORIES) assert.ok(r.body.counts[c] > 0, "the last day has a " + c + " session");
  assert.equal(rows[1].session, "", "the waiting one has no run yet");
  assert.ok(rows.some((s) => s.job_status === "failed") && rows.some((s) => s.runs > 1));

  // The whole list, paged: every fold once, and a cancelled one among them.
  const seen = rows.map((s) => s.job);
  for (let page = r, guard = 0; page.body.has_more && guard < 20; guard++) {
    page = backgroundList(bg.jobs, bg.sessions, params("before=" + encodeURIComponent(page.body.next_before)), NOW);
    seen.push(...page.body.sessions.map((s) => s.job));
  }
  assert.equal(new Set(seen).size, seen.length);
  assert.equal(seen.length, new Set(bg.jobs.map((j) => j.project + "\n" + j.kind + "\n" + j.title)).size);
  assert.ok(bg.jobs.some((j) => j.status === "cancelled"));

  const twice = backgroundDetail(bg.jobs, bg.sessions, "job-nightly-improve").body;
  assert.deepEqual(twice.runs.map((s) => s.status), ["resumed", "submitted"]);
  const reviewed = backgroundDetail(bg.jobs, bg.sessions, "job-review-38-4").body;
  assert.deepEqual([reviewed.session.runs, reviewed.earlier_total, reviewed.earlier[0].job], [4, 3, "job-review-38-3"]);
});

test("the mock's jobs are dated back from the clock they are made at", () => {
  const a = backgroundFixtures(NOW);
  const b = backgroundFixtures("2026-12-03T12:00:00Z");
  const shift = Date.parse("2026-12-03T12:00:00Z") - Date.parse(NOW);
  assert.equal(a.jobs.length, b.jobs.length);
  a.jobs.forEach((j, i) => assert.equal(Date.parse(b.jobs[i].created_at) - Date.parse(j.created_at), shift, j.id));
  assert.deepEqual(backgroundFixtures(NOW), a, "the same clock gives the same jobs");
});

test("a running run takes its next step when it is advanced, until it has none left", () => {
  const bg = backgroundFixtures(NOW);
  const run = bg.sessions.find((s) => s.status === "running");
  const had = bg.steps[run.id].length;
  const left = bg.pending[run.id].length;
  assert.ok(left > 0);
  const counted = run.steps;
  assert.equal(advanceBackground(bg, "2026-09-11T09:00:04Z"), true);
  // The next step is an edit: one more row and one more tool call.
  assert.deepEqual([bg.steps[run.id].length, run.steps, run.updated_at, bg.steps[run.id].at(-1).n, bg.steps[run.id].at(-1).at], [had + 1, counted + 1, "2026-09-11T09:00:04Z", had, "2026-09-11T09:00:04Z"]);
  // Then its result: a row, and no tool call.
  advanceBackground(bg, "2026-09-11T09:00:08Z");
  assert.deepEqual([bg.steps[run.id].length, run.steps], [had + 2, counted + 1]);
  for (let i = 2; i < left; i++) advanceBackground(bg, "2026-09-11T09:01:00Z");
  assert.equal(advanceBackground(bg, "2026-09-11T09:02:00Z"), false);
  assert.equal(run.status, "running", "the mock never finishes a job by itself");
});

test("Stop ends a running job's run and cancels the job, or queues it again", () => {
  const bg = backgroundFixtures(NOW);
  const id = bg.jobs.find((j) => j.status === "leased").id;
  assert.equal(stopBackground(bg, "job-nope", false, NOW), null, "not a background job: the caller looks elsewhere");
  const waiting = bg.jobs.find((j) => j.status === "waiting");
  for (const status of ["queued", "waiting"]) {
    const fixture = { ...bg, jobs: [{ ...waiting, status }] };
    assert.equal(stopBackground(fixture, waiting.id, false, NOW).status, 409);
  }

  const at = "2026-09-11T09:00:30Z";
  const r = stopBackground(bg, id, false, at);
  assert.equal(r.status, 200);
  assert.deepEqual(r.body, { job: id, run: "run-improve-currency", executor: "local", requeue: false });
  const d = backgroundDetail(bg.jobs, bg.sessions, id).body;
  assert.deepEqual([d.session.job_status, d.session.status, d.session.ended_at, d.session.result], ["cancelled", "cancelled", at, "cancelled by the owner"]);
  assert.equal(bg.steps[d.runs[0].id].at(-1).kind, "exit");
  assert.equal(d.runs[0].steps, stepCount(bg.steps[d.runs[0].id]));
  assert.equal(advanceBackground(bg, "2026-09-11T09:01:00Z"), false, "a stopped run takes no more steps");
  assert.equal(stopBackground(bg, id, false, at).status, 409, "a second Stop finds nothing in flight");

  const again = backgroundFixtures(NOW);
  again.jobs.push(job("already-queued", { status: "queued", queued_at: at }));
  assert.equal(stopBackground(again, id, true, at).body.requeue, true);
  const q = backgroundDetail(again.jobs, again.sessions, id).body.session;
  assert.deepEqual([q.job_status, q.agent, q.result, q.status], ["queued", "fjord", "", "cancelled"]);
  assert.equal(q.queued_at, at);
  assert.deepEqual(ids(list(again.jobs, again.sessions)).slice(0, 2), ["already-queued", id]);
});

// ----- over the mock itself ------------------------------------------------------
const here = dirname(fileURLToPath(import.meta.url));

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

test("the mock serves background sessions beside the conversations, and Stop ends one", async () => {
  await withMock(async (api) => {
    const r = await fetch(api + "chat/background");
    assert.equal(r.status, 200);
    const listed = await r.json();
    assert.deepEqual([listed.working, listed.has_more, listed.sessions[0].job_status], [1, true, "leased"]);
    const first = listed.sessions[0];

    const opened = await (await fetch(api + "chat/background/" + first.job)).json();
    assert.equal(opened.session.job, first.job);
    assert.ok(opened.session.brief.length > 100);
    const run = opened.runs.at(-1).id;
    assert.equal(run, first.session);

    // The run opens like any run, whole and from a step on.
    const whole = await (await fetch(api + "harness/sessions/" + run)).json();
    assert.equal(whole.steps[0].n, 0);
    assert.ok(whole.steps.length > whole.session.steps && whole.session.steps > 0);
    const later = await (await fetch(api + "harness/sessions/" + run + "?after=3")).json();
    assert.deepEqual([later.after, later.steps[0].n], [3, 4]);

    assert.equal((await fetch(api + "chat/background?category=nope")).status, 400);
    assert.equal((await fetch(api + "chat/background/job-nope")).status, 404);
    assert.equal((await post(api + "chat/background", {})).status, 405);
    assert.equal((await fetch(api + "chat/background/" + first.job + "/more")).status, 404);

    // Conversations answer as before: `background` is no conversation's id.
    const chat = await (await fetch(api + "chat")).json();
    assert.ok(Array.isArray(chat.conversations) && chat.conversations.length > 0);
    assert.ok(!("sessions" in chat));
    const one = await fetch(api + "chat/" + chat.conversations[0].id);
    assert.equal(one.status, 200);
    assert.equal((await one.json()).conversation.id, chat.conversations[0].id);
    // Its job is in the store and left no files (the Runs page asks when it opens the run).
    const files = await fetch(api + "jobs/" + first.job + "/artifacts");
    assert.equal(files.status, 200);
    assert.deepEqual(await files.json(), { job: first.job, artifacts: [] });
    assert.equal((await fetch(api + "jobs/job-nope/artifacts")).status, 404);
    // The Runs page lists its own runs, not the background ones.
    const runs = await (await fetch(api + "harness/sessions")).json();
    assert.ok(!runs.sessions.some((s) => s.id === run));

    const stopped = await post(api + "jobs/" + first.job + "/stop", { requeue: false });
    assert.equal(stopped.status, 200);
    assert.deepEqual(await stopped.json(), { job: first.job, run, executor: "local", requeue: false });
    const after = await (await fetch(api + "chat/background")).json();
    assert.equal(after.working, 0);
    assert.equal(after.sessions.find((s) => s.job === first.job).job_status, "cancelled");
    assert.equal((await post(api + "jobs/" + first.job + "/stop", {})).status, 409);
  });
});

test("a hub nobody has set up yet has no background sessions", async () => {
  await withMock(
    async (api) => {
      const listed = await (await fetch(api + "chat/background")).json();
      assert.deepEqual([listed.sessions, listed.counts.all, listed.working, listed.has_more, listed.next_before], [[], 0, 0, false, null]);
    },
    { MOCK_FRESH: "1" },
  );
});
