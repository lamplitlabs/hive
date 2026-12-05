import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { MEASURE_BLOCKS, MEASURE_COUNTS, MEASURE_PHASES, createMeasuresMock, emptyMeasures, median, p90, phaseMinutes, stepsOf } from "./measures.mjs";

const params = (q = "") => new URLSearchParams(q);
const fixture = JSON.parse(readFileSync(join(dirname(fileURLToPath(import.meta.url)), "api/measures.json"), "utf8"));
const PROJECTS = ["demo-app", "demo-lib", "hive"];
const mock = createMeasuresMock(fixture, PROJECTS);
const read = (q) => mock.read(params(q)).body;
const sum = (rows, key) => rows.reduce((a, r) => a + r[key], 0);

test("the fixture is the contract's answer for 90 days, every block and every row filled", () => {
  assert.deepEqual(Object.keys(fixture), ["project", "days", "since", "until", ...MEASURE_BLOCKS]);
  assert.equal(fixture.project, "");
  assert.equal(fixture.days, 90);
  assert.equal(fixture.until, "2026-09-07T09:00:00Z");
  assert.equal(Date.parse(fixture.until) - Date.parse(fixture.since), 90 * 86400000);
  for (const b of MEASURE_BLOCKS) {
    const block = fixture[b];
    for (const k of MEASURE_COUNTS[b]) {
      assert.equal(typeof block[k], "number", b + "." + k);
      assert.equal(typeof block.before[k], "number", b + ".before." + k);
    }
    assert.deepEqual(Object.keys(block.before), MEASURE_COUNTS[b], b);
    assert.ok(Array.isArray(block.items) && block.items.length > 0, b);
    assert.equal(block.items_more, 0, b);
  }
  assert.deepEqual(fixture.lead_time.phases.map((p) => p.phase), MEASURE_PHASES);
  const keys = (b) => Object.keys(fixture[b].items[0]);
  assert.deepEqual(keys("lead_time"), ["task", "project", "title", "number", "url", "created_at", "merged_at", "minutes"]);
  assert.deepEqual(keys("owner_wait"), ["kind", "project", "number", "url", "task", "from", "to", "minutes"]);
  assert.deepEqual(keys("review"), ["project", "number", "url", "changes", "handed_over", "merged"]);
  assert.deepEqual(keys("red"), ["project", "branch", "from", "to", "minutes", "sha", "failed", "green_sha", "green_by", "fix_job"]);
  assert.deepEqual(keys("rework"), ["task", "project", "job", "why"]);
});

test("the fixture's rows are believable: whole minutes, known projects, real links, each task once", () => {
  const tasks = fixture.lead_time.items;
  assert.equal(new Set(tasks.map((i) => i.task)).size, tasks.length);
  for (const i of tasks) {
    assert.ok(PROJECTS.includes(i.project), i.task);
    assert.match(i.task, /^TASK-\d{3}$/);
    assert.ok(i.title.length > 8, i.task);
    assert.ok(Number.isInteger(i.minutes) && i.minutes > 0, i.task);
    assert.equal(Math.round((Date.parse(i.merged_at) - Date.parse(i.created_at)) / 60000), i.minutes, i.task);
    assert.equal(i.url, "https://github.com/example/" + i.project + "/pull/" + i.number);
  }
  for (const i of fixture.owner_wait.items) {
    assert.ok(Number.isInteger(i.minutes) && i.minutes > 0);
    if (i.kind === "task") assert.ok(i.task && !i.number && !i.url);
    else assert.ok(i.kind === "pull_request" && i.number > 0 && i.url.startsWith("https://") && !i.task);
    if (i.to) assert.equal(Math.round((Date.parse(i.to) - Date.parse(i.from)) / 60000), i.minutes);
  }
  for (const i of fixture.review.items) assert.ok(i.changes + i.handed_over > 0, "only pull requests sent back or handed over are listed");
  for (const i of fixture.rework.items) {
    assert.match(i.job, /^job-\d{8}T\d{6}Z-[0-9a-f]{6}$/);
    assert.ok(["after_pull_request", "review_changes", "after_failed_step"].includes(i.why));
    assert.ok(tasks.some((t) => t.task === i.task && t.project === i.project), i.task);
  }
  for (const i of fixture.red.items) assert.ok(i.failed.length && i.sha.length === 40 && i.branch === "main");
});

test("90 days answers the fixture itself", () => {
  assert.deepEqual(read("days=90"), fixture);
});

test("the default is 14 days, and the day count is checked like the hub's", () => {
  assert.equal(read("").days, 14);
  assert.equal(read("days=").days, 14);
  assert.equal(read("days=7").since, "2026-08-31T09:00:00Z");
  for (const bad of ["days=0", "days=91", "days=abc", "days=-3", "days=1.5"]) {
    const r = mock.read(params(bad));
    assert.equal(r.status, 400, bad);
    assert.deepEqual(Object.keys(r.body), ["error", "why", "fix"]);
  }
  const gone = mock.read(params("days=7&project=nope"));
  assert.equal(gone.status, 404);
  assert.equal(gone.body.error, "no such project");
});

test("30 days: about forty tasks, two waits still open, a red stretch, rows behind every number", () => {
  const m = read("days=30");
  assert.equal(m.lead_time.tasks, 41);
  assert.equal(m.lead_time.items.length, 41);
  assert.equal(m.owner_wait.open, 2);
  assert.equal(m.owner_wait.items.filter((i) => !i.to).length, 2);
  assert.equal(m.red.windows, 1);
  assert.equal(m.red.minutes, 91);
  assert.ok(m.red.items[0].fix_job && m.red.items[0].green_by);
  assert.ok(m.review.changes > 0 && m.review.handed_over > 0 && m.rework.again > 0);
  for (const b of MEASURE_BLOCKS) assert.ok(m[b].items.length > 0, b);
  // The task whose proof the reviewer checked off is one of the merged.
  assert.ok(m.lead_time.items.some((i) => i.task === "TASK-005" && i.minutes === 80));
});

test("every window's numbers are counted from its rows", () => {
  for (const q of ["days=7", "days=30", "days=90", "days=30&project=demo-app", "days=14&project=demo-lib"]) {
    const m = read(q);
    const l = m.lead_time;
    const mins = l.items.map((i) => i.minutes);
    assert.equal(l.tasks, l.items.length, q);
    assert.deepEqual(mins, mins.slice().sort((a, b) => b - a), q + ": slowest first");
    assert.equal(l.median_minutes, median(mins), q);
    assert.equal(l.p90_minutes, p90(mins), q);
    assert.ok(l.p90_minutes >= l.median_minutes, q);
    assert.equal(sum(l.phases, "minutes"), sum(l.items, "minutes"), q + ": the five parts add up to the whole");
    for (const i of l.items) assert.ok(Date.parse(i.merged_at) > Date.parse(m.since) && Date.parse(i.merged_at) <= Date.parse(m.until), q);

    const w = m.owner_wait;
    assert.equal(w.waits, w.items.length, q);
    assert.equal(w.minutes, sum(w.items, "minutes"), q);
    assert.equal(w.open, w.items.filter((i) => !i.to).length, q);
    const waits = w.items.map((i) => i.minutes);
    assert.deepEqual(waits, waits.slice().sort((a, b) => b - a), q + ": longest first");

    const r = m.review;
    assert.equal(r.changes, sum(r.items, "changes"), q);
    assert.equal(r.handed_over, sum(r.items, "handed_over"), q);
    assert.ok(r.merged <= r.pull_requests && r.items.length <= r.pull_requests, q);
    assert.equal(r.changes_per_pr, r.pull_requests ? Math.round((r.changes / r.pull_requests) * 100) / 100 : 0, q);

    assert.equal(m.red.windows, m.red.items.length, q);
    assert.equal(m.red.minutes, sum(m.red.items, "minutes"), q);

    const k = m.rework;
    assert.equal(k.again, k.items.length, q);
    assert.equal(k.steps, l.items.reduce((a, i) => a + stepsOf(i.task), 0) + k.again, q);
    assert.equal(k.share, k.steps ? Math.round((k.again / k.steps) * 100) : 0, q);
    const merged = new Set(l.items.map((i) => i.task));
    for (const i of k.items) assert.ok(merged.has(i.task), q + ": a step done again belongs to a task merged in the window");
  }
});

test("the window before is counted from the rows of the days before", () => {
  const now = read("days=30");
  const mid = createMeasuresMock({ ...fixture, until: "2026-08-08T09:00:00Z" }, PROJECTS).read(params("days=30")).body;
  assert.deepEqual(now.lead_time.before, { tasks: mid.lead_time.tasks, median_minutes: mid.lead_time.median_minutes, p90_minutes: mid.lead_time.p90_minutes });
  assert.equal(now.lead_time.before.tasks, 31);
  assert.equal(now.rework.before.steps, mid.rework.steps);
  // Open waits and open pull requests belong to the window that ends now.
  assert.equal(now.owner_wait.before.open, 0);
  // Past the fixture's days, the fixture's own `before` stands in.
  assert.deepEqual(read("days=90").owner_wait.before, fixture.owner_wait.before);
  assert.deepEqual(read("days=60").lead_time.before, fixture.lead_time.before);
});

test("a project narrows the rows and the counts", () => {
  const all = read("days=30");
  const parts = PROJECTS.map((p) => read("days=30&project=" + p));
  for (const [n, p] of PROJECTS.entries()) {
    assert.equal(parts[n].project, p);
    for (const b of MEASURE_BLOCKS) for (const i of parts[n][b].items) assert.equal(i.project, p, b);
  }
  assert.equal(sum(parts.map((m) => m.lead_time), "tasks"), all.lead_time.tasks);
  assert.equal(sum(parts.map((m) => m.owner_wait), "waits"), all.owner_wait.waits);
  assert.equal(sum(parts.map((m) => m.owner_wait), "open"), all.owner_wait.open);
  assert.equal(sum(parts.map((m) => m.review), "pull_requests"), all.review.pull_requests);
  assert.equal(sum(parts.map((m) => m.red), "windows"), all.red.windows);
  assert.equal(sum(parts.map((m) => m.rework), "again"), all.rework.again);
  assert.ok(parts[0].lead_time.tasks > 0 && parts[0].lead_time.tasks < all.lead_time.tasks);
  // A project's share of the fixture's own `before` never exceeds the whole.
  const far = read("days=90&project=demo-lib");
  assert.ok(far.lead_time.before.tasks > 0 && far.lead_time.before.tasks < fixture.lead_time.before.tasks);
  assert.ok(far.review.before.merged <= far.review.before.pull_requests);
  assert.ok(far.rework.before.again <= far.rework.before.steps);
});

test("the list stops at the cap and says how many rows it left out", () => {
  const capped = createMeasuresMock(fixture, PROJECTS, { cap: 10 }).read(params("days=30")).body;
  assert.equal(capped.lead_time.tasks, 41);
  assert.equal(capped.lead_time.items.length, 10);
  assert.equal(capped.lead_time.items_more, 31);
  assert.equal(capped.red.items_more, 0);
  // The counts still cover every row.
  assert.equal(capped.lead_time.median_minutes, read("days=30").lead_time.median_minutes);
});

test("an empty window answers the same shape with zeros", () => {
  const empty = createMeasuresMock(emptyMeasures(fixture), PROJECTS).read(params("days=30")).body;
  assert.deepEqual(Object.keys(empty), Object.keys(fixture));
  for (const b of MEASURE_BLOCKS) {
    for (const k of MEASURE_COUNTS[b]) {
      assert.equal(empty[b][k], 0, b + "." + k);
      assert.equal(empty[b].before[k], 0, b + ".before." + k);
    }
    assert.deepEqual(empty[b].items, []);
    assert.equal(empty[b].items_more, 0);
  }
  assert.deepEqual(empty.lead_time.phases, MEASURE_PHASES.map((phase) => ({ phase, minutes: 0 })));
  // A day in which nothing merged is as empty.
  const quiet = createMeasuresMock({ ...fixture, until: "2026-01-01T00:00:00Z" }, PROJECTS).read(params("days=1")).body;
  assert.equal(quiet.lead_time.tasks, 0);
  assert.equal(quiet.rework.steps, 0);
});

test("a task's minutes split into five whole parts that add up", () => {
  for (const i of fixture.lead_time.items.slice(0, 20)) {
    const parts = phaseMinutes(i);
    assert.equal(parts.length, 5);
    assert.ok(parts.every((n) => Number.isInteger(n) && n >= 0), i.task);
    assert.equal(parts.reduce((a, b) => a + b, 0), i.minutes, i.task);
    assert.deepEqual(phaseMinutes(i), parts, "the same on every read");
  }
  assert.equal(median([]), 0);
  assert.equal(median([5, 1, 9]), 5);
  assert.equal(median([4, 2]), 3);
  assert.equal(p90([]), 0);
  assert.equal(p90([1, 2, 3, 4, 5, 6, 7, 8, 9, 10]), 9);
});
