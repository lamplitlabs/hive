import assert from "node:assert/strict";
import { test } from "node:test";
import {
  MEASURE_KEYS,
  MEASURE_LABEL,
  MEASURE_PHASES,
  MEASURE_PHASE_LABEL,
  biggestPhaseLine,
  changesPer100,
  countedFrom,
  dayText,
  daysWords,
  durationText,
  httpUrl,
  leadTimeTile,
  measureTrend,
  measuresEmpty,
  measuresEmptyLine,
  measuresIntro,
  measuresPath,
  ownerWaitTile,
  perTaskText,
  phaseBarLabel,
  phaseParts,
  redTile,
  reviewTile,
  reworkTile,
} from "./measures.ts";

// The contract's example answer (GET /api/v1/measures?days=14), every block filled.
const payload = {
  project: "",
  days: 14,
  since: "2026-11-21T04:10:00Z",
  until: "2026-12-05T04:10:00Z",
  lead_time: {
    tasks: 91,
    median_minutes: 704,
    p90_minutes: 1967,
    before: { tasks: 77, median_minutes: 650, p90_minutes: 1800 },
    phases: [
      { phase: "plan", minutes: 4114 },
      { phase: "queue", minutes: 38291 },
      { phase: "work", minutes: 16796 },
      { phase: "deliver", minutes: 9661 },
      { phase: "review", minutes: 20933 },
    ],
    items: [
      { task: "TASK-231", project: "amistio-template", title: "Skip recent attempts", number: 426, url: "https://github.com/o/r/pull/426", created_at: "2026-12-04T11:05:26Z", merged_at: "2026-12-04T12:00:01Z", minutes: 55 },
    ],
    items_more: 90,
  },
  owner_wait: {
    waits: 18,
    open: 2,
    median_minutes: 235,
    minutes: 5400,
    before: { waits: 20, open: 0, median_minutes: 300, minutes: 7000 },
    items: [
      { kind: "pull_request", project: "amistio-template", number: 386, url: "https://github.com/o/r/pull/386", task: "", from: "2026-12-01T17:45:00Z", to: "2026-12-03T16:50:00Z", minutes: 2825 },
      { kind: "task", project: "blog", number: 0, url: "", task: "TASK-160", from: "2026-11-28T08:58:41Z", to: "", minutes: 9000 },
    ],
    items_more: 0,
  },
  review: {
    pull_requests: 194,
    merged: 163,
    changes: 15,
    handed_over: 23,
    changes_per_pr: 0.08,
    before: { pull_requests: 150, merged: 120, changes: 20, handed_over: 30, changes_per_pr: 0.13 },
    items: [{ project: "amistio-template", number: 412, url: "https://github.com/o/r/pull/412", changes: 2, handed_over: 0, merged: true }],
    items_more: 0,
  },
  red: {
    windows: 1,
    open: 0,
    minutes: 91,
    before: { windows: 0, open: 0, minutes: 0 },
    items: [
      { project: "amistio-template", branch: "main", from: "2026-11-11T13:24:00Z", to: "2026-11-11T14:55:00Z", minutes: 91, sha: "1b70ec38264a", failed: ["Deploy site (hivefleet.dev)"], green_sha: "311108c2350d", green_by: "manishtiwari25", fix_job: "job-20261111T132453Z-ddd5a4" },
    ],
    items_more: 0,
  },
  rework: {
    steps: 184,
    again: 12,
    share: 7,
    before: { steps: 150, again: 9, share: 6 },
    items: [{ task: "TASK-196", project: "amistio-template", job: "job-20261128T080224Z-158ed4", why: "after_pull_request" }],
    items_more: 11,
  },
};

const texts = (tile) => tile.lines.map((l) => l.text);

const zero = {
  project: "",
  days: 7,
  since: "2026-11-28T04:10:00Z",
  until: "2026-12-05T04:10:00Z",
  lead_time: { tasks: 0, median_minutes: 0, p90_minutes: 0, before: { tasks: 0, median_minutes: 0, p90_minutes: 0 }, phases: MEASURE_PHASES.map((phase) => ({ phase, minutes: 0 })), items: [], items_more: 0 },
  owner_wait: { waits: 0, open: 0, median_minutes: 0, minutes: 0, before: { waits: 0, open: 0, median_minutes: 0, minutes: 0 }, items: [], items_more: 0 },
  review: { pull_requests: 0, merged: 0, changes: 0, handed_over: 0, changes_per_pr: 0, before: { pull_requests: 0, merged: 0, changes: 0, handed_over: 0, changes_per_pr: 0 }, items: [], items_more: 0 },
  red: { windows: 0, open: 0, minutes: 0, before: { windows: 0, open: 0, minutes: 0 }, items: [], items_more: 0 },
  rework: { steps: 0, again: 0, share: 0, before: { steps: 0, again: 0, share: 0 }, items: [], items_more: 0 },
};

test("the path carries the day count and the optional project", () => {
  assert.equal(measuresPath(30), "measures?days=30");
  assert.equal(measuresPath(7, "demo-app"), "measures?days=7&project=demo-app");
  assert.equal(measuresPath(90, ""), "measures?days=90");
  assert.equal(measuresPath(90, null), "measures?days=90");
});

test("minutes read as the owner says them", () => {
  assert.equal(durationText(0), "0 min");
  assert.equal(durationText(55), "55 min");
  assert.equal(durationText(60), "1 h");
  assert.equal(durationText(704), "11 h 44 min");
  assert.equal(durationText(1440), "1 d");
  assert.equal(durationText(1967), "1 d 9 h");
  assert.equal(durationText(3060), "2 d 3 h");
  // From a day up the minutes round into the hours, and a full day carries over.
  assert.equal(durationText(2879), "2 d");
  assert.equal(durationText(-5), "0 min");
  assert.equal(durationText(undefined), "0 min");
});

test("days and dates", () => {
  assert.equal(daysWords(7), "7 days");
  assert.equal(daysWords(1), "24 hours");
  assert.equal(dayText("2026-12-04T11:05:26Z"), "Dec 4");
  assert.equal(dayText(""), "");
  assert.equal(dayText("soon"), "");
});

test("only http and https links leave the console", () => {
  assert.equal(httpUrl("https://github.com/o/r/pull/426"), "https://github.com/o/r/pull/426");
  assert.equal(httpUrl("http://localhost:3000/x"), "http://localhost:3000/x");
  assert.equal(httpUrl("javascript:alert(1)"), "");
  assert.equal(httpUrl("data:text/html,x"), "");
  assert.equal(httpUrl(""), "");
  assert.equal(httpUrl(undefined), "");
});

test("the trend: lower is better, and an empty period before draws nothing", () => {
  assert.deepEqual(measureTrend(704, 650, true, "time", 14), { arrow: "up", text: "8%", tone: "bad", words: "Up 8% on the 14 days before: worse", after: "longer than in the 14 days before" });
  assert.deepEqual(measureTrend(235, 300, true, "time", 7), { arrow: "down", text: "22%", tone: "ok", words: "Down 22% on the 7 days before: better", after: "shorter than in the 7 days before" });
  assert.equal(measureTrend(0.27, 0.19, true, "rate", 30).after, "more often than in the 30 days before");
  assert.equal(measureTrend(0.08, 0.13, true, "rate", 30).after, "less often than in the 30 days before");
  assert.deepEqual(measureTrend(10, 10, true, "time", 7), { arrow: "flat", text: "Same", tone: "neutral", words: "Same as the 7 days before", after: "as in the 7 days before" });
  assert.equal(measureTrend(1001, 1000, true, "time", 7).text, "Same");
  assert.equal(measureTrend(5, 0, false, "time", 7), null);
  assert.deepEqual(measureTrend(0.08, 0, true, "rate", 30), { arrow: "up", text: "Up", tone: "bad", words: "Up from none in the 30 days before: worse", after: "from none in the 30 days before" });
});

test("the five parts come in their order with shares that add up to 100", () => {
  const parts = phaseParts(payload.lead_time);
  assert.deepEqual(parts.map((p) => p.phase), ["plan", "queue", "work", "deliver", "review"]);
  assert.deepEqual(parts.map((p) => p.label), ["Planning", "Waiting for a free agent", "An agent working", "Waiting for its pull request", "In review"]);
  assert.equal(parts.reduce((a, p) => a + p.share, 0), 100);
  assert.deepEqual(parts.map((p) => p.share), [4, 43, 19, 11, 23]);
  assert.equal(biggestPhaseLine(parts), "Mostly waiting for a free agent: 43% of the time.");
  assert.equal(phaseBarLabel(parts), "Planning 4%, Waiting for a free agent 43%, An agent working 19%, Waiting for its pull request 11%, In review 23%");
  for (const p of MEASURE_PHASES) assert.ok(MEASURE_PHASE_LABEL[p]);
});

test("the parts survive a shuffled, short or empty answer", () => {
  const shuffled = phaseParts({ phases: [{ phase: "review", minutes: 1 }, { phase: "plan", minutes: 1 }, { phase: "work", minutes: 1 }] });
  assert.deepEqual(shuffled.map((p) => p.minutes), [1, 0, 1, 0, 1]);
  assert.deepEqual(shuffled.map((p) => p.share), [34, 0, 33, 0, 33]);
  const none = phaseParts(zero.lead_time);
  assert.deepEqual(none.map((p) => p.share), [0, 0, 0, 0, 0]);
  assert.equal(biggestPhaseLine(none), "");
  assert.equal(phaseParts(undefined).length, 5);
});

test("task to merge: the middle time, the count and nine in ten", () => {
  const t = leadTimeTile(payload.lead_time, 14);
  assert.equal(t.value, "11 h 44 min");
  assert.deepEqual(texts(t), ["8% longer than in the 14 days before", "Half of the 91 tasks merged took less.", "9 in 10 took under 1 d 9 h."]);
  assert.equal(t.lines[0].trend.tone, "bad");
  assert.equal(t.lines[0].trend.arrow, "up");
  assert.equal(t.lines[1].trend, undefined);
  const one = leadTimeTile({ ...payload.lead_time, tasks: 1, median_minutes: 55, p90_minutes: 55, before: { tasks: 0, median_minutes: 0, p90_minutes: 0 } }, 7);
  assert.deepEqual(texts(one), ["The one task merged took this long."]);
  const none = leadTimeTile(zero.lead_time, 7);
  assert.equal(none.value, "Nothing merged");
  assert.deepEqual(texts(none), ["No task's pull request merged in the last 7 days."]);
  assert.equal(perTaskText(38291, 91), "on average 7 h 1 min a task");
  assert.equal(perTaskText(0, 0), "");
});

test("waited on you: how often, the middle wait and what still waits", () => {
  const t = ownerWaitTile(payload.owner_wait, 14);
  assert.equal(t.value, "3 h 55 min");
  assert.deepEqual(texts(t), ["22% shorter than in the 14 days before", "Work waited on you 18 times; half of the waits were shorter.", "2 still wait on you now."]);
  assert.equal(t.lines[0].trend.tone, "ok");
  assert.deepEqual(t.lines[2], { text: "2 still wait on you now.", you: true });
  assert.deepEqual(texts(ownerWaitTile({ ...payload.owner_wait, waits: 1, open: 1 }, 7)).slice(1), ["Work waited on you once.", "1 still waits on you now."]);
  assert.deepEqual(ownerWaitTile({ ...payload.owner_wait, open: 0 }, 7).lines[2], { text: "Nothing waits on you now." });
  // Nothing to compare with: no comparison line.
  assert.deepEqual(texts(ownerWaitTile({ ...payload.owner_wait, before: { waits: 0, open: 0, median_minutes: 0, minutes: 0 } }, 7)), ["Work waited on you 18 times; half of the waits were shorter.", "2 still wait on you now."]);
  const none = ownerWaitTile(zero.owner_wait, 7);
  assert.equal(none.value, "Never");
  assert.equal(none.tone, "ok");
  assert.deepEqual(texts(none), ["Nothing waited on you in the last 7 days."]);
});

test("review: reviewed, merged, sent back, handed over", () => {
  const t = reviewTile(payload.review, 14);
  assert.equal(t.value, "194 pull requests");
  // The comparison is about how often work was sent back, so it follows that line.
  assert.deepEqual(texts(t), ["163 merged by the reviewer, 23 handed to you.", "Sent back for changes 15 times: 8 for every 100 pull requests.", "42% less often than in the 14 days before"]);
  assert.equal(t.lines[0].trend, undefined);
  assert.equal(t.lines[2].trend.tone, "ok");
  // From the counts (15 of 194 against 20 of 150), not from the rounded 0.08 against 0.13, which says 38%.
  assert.equal(t.lines[2].trend.words, "Down 42% on the 14 days before: better");
  // This machine's 30 days: 23 of 602 against 1 of 37 is 41% more often; 0.04 against 0.03 would say 33%.
  const real = reviewTile({ ...payload.review, pull_requests: 602, merged: 488, changes: 23, handed_over: 81, changes_per_pr: 0.04, before: { pull_requests: 37, merged: 32, changes: 1, handed_over: 3, changes_per_pr: 0.03 } }, 30);
  assert.equal(real.lines[2].trend.words, "Up 41% on the 30 days before: worse");
  // The same share of a different count is the same, not a change of a rounding's width.
  assert.equal(reviewTile({ ...payload.review, pull_requests: 20, changes: 4, before: { ...payload.review.before, pull_requests: 10, changes: 2 } }, 14).lines[2].trend.words, "Same as the 14 days before");
  assert.equal(changesPer100(payload.review), 8);
  // Two pull requests sent back twice is not "100 for every 100".
  assert.equal(reviewTile({ ...payload.review, pull_requests: 2, merged: 1, changes: 2, handed_over: 0, changes_per_pr: 1 }, 7).lines[1].text, "Sent back for changes twice.");
  assert.equal(reviewTile({ ...payload.review, changes: 0, changes_per_pr: 0 }, 7).lines[1].text, "None was sent back for changes.");
  assert.equal(reviewTile(zero.review, 7).value, "Nothing reviewed");
});

test("main branch red: never red is good news", () => {
  const green = redTile(zero.red, 7);
  assert.equal(green.value, "Never red");
  assert.equal(green.tone, "ok");
  assert.deepEqual(texts(green), ["The pipeline on every project's main branch stayed green for the whole 7 days."]);
  assert.deepEqual(texts(redTile(zero.red, 30, "demo-app")), ["The pipeline on the main branch stayed green for the whole 30 days."]);
  // A stretch can be long: it ends only with the next run that passed.
  assert.equal(redTile({ ...payload.red, minutes: 16560 }, 14).value, "11 d 12 h");
  const red = redTile(payload.red, 14);
  assert.equal(red.value, "1 h 31 min");
  assert.equal(red.tone, "neutral");
  assert.deepEqual(texts(red), ["Red once.", "Never red in the 14 days before."]);
  const still = redTile({ ...payload.red, windows: 3, open: 1, before: { windows: 2, open: 0, minutes: 30 } }, 7);
  assert.equal(still.tone, "bad");
  assert.deepEqual(texts(still), ["Red 3 times, and still red now.", "Red twice for 30 min in the 7 days before."]);
  assert.equal(redTile({ ...zero.red, before: { windows: 1, open: 0, minutes: 24 } }, 7).lines[1].text, "Red once for 24 min in the 7 days before.");
});

test("done again: the share and how many of how many", () => {
  const t = reworkTile(payload.rework, 14);
  assert.equal(t.value, "7%");
  assert.deepEqual(texts(t), ["12 of 184 steps were done again.", "6% in the 14 days before."]);
  assert.deepEqual(texts(reworkTile({ ...payload.rework, again: 1, share: 1, before: { steps: 0, again: 0, share: 0 } }, 7)), ["1 of 184 steps was done again."]);
  const clean = reworkTile({ ...payload.rework, again: 0, share: 0 }, 7);
  assert.equal(clean.tone, "ok");
  assert.equal(clean.lines[0].text, "None of the 184 steps had to be done again.");
  assert.equal(reworkTile(zero.rework, 7).value, "Nothing yet");
});

test("an empty period is one calm line", () => {
  assert.equal(measuresEmpty(zero), true);
  assert.equal(measuresEmpty(null), true);
  assert.equal(measuresEmpty(payload), false);
  assert.equal(measuresEmpty({ ...zero, owner_wait: { ...zero.owner_wait, open: 1 } }), false);
  assert.equal(measuresEmpty({ ...zero, red: { ...zero.red, windows: 1 } }), false);
  assert.equal(measuresEmptyLine(7), "Nothing merged in the last 7 days, so there is nothing to measure yet.");
  assert.equal(measuresEmptyLine(30, "Demo app"), "Nothing merged on Demo app in the last 30 days, so there is nothing to measure yet.");
  assert.equal(measuresIntro(30), "How long a task took from its creation to its merge, and what held work up, in the last 30 days.");
});

test("every measure has its words", () => {
  assert.deepEqual(MEASURE_KEYS, ["lead_time", "owner_wait", "review", "red", "rework"]);
  assert.deepEqual(MEASURE_KEYS.map((k) => MEASURE_LABEL[k]), ["Task to merge", "Waited on you", "Review", "Main branch pipeline red", "Done again"]);
});

test("counted from: a task and its pull request, with what was left out", () => {
  const c = countedFrom(payload, "lead_time");
  assert.equal(c.summary, "Counted from 91 tasks, slowest first");
  assert.equal(c.more, "and 90 more");
  assert.equal(c.rows.length, 1);
  const r = c.rows[0];
  assert.deepEqual(r.lead, { text: "TASK-231", link: { to: "task", id: "TASK-231" }, mono: true });
  assert.deepEqual(r.also, { text: "#426", link: { to: "url", href: "https://github.com/o/r/pull/426" }, mono: false });
  assert.equal(r.text, "Skip recent attempts · amistio-template · Dec 4 to Dec 4");
  assert.equal(r.detail, "55 min");
  assert.equal(r.job, null);
  // One project asked for: its name is not repeated on every row.
  assert.equal(countedFrom({ ...payload, project: "amistio-template" }, "lead_time").rows[0].text, "Skip recent attempts · Dec 4 to Dec 4");
});

test("counted from: a pull request with a link that is not http stays plain text", () => {
  const bad = { ...payload, lead_time: { ...payload.lead_time, items: [{ ...payload.lead_time.items[0], url: "javascript:alert(1)" }] } };
  assert.equal(countedFrom(bad, "lead_time").rows[0].also.link, null);
  const none = { ...payload, lead_time: { ...payload.lead_time, items: [{ ...payload.lead_time.items[0], number: 0, url: "" }] } };
  assert.equal(countedFrom(none, "lead_time").rows[0].also, null);
});

test("counted from: the waits name who asked and what still waits", () => {
  const c = countedFrom(payload, "owner_wait");
  assert.equal(c.summary, "Counted from 18 waits, longest first");
  assert.equal(c.more, "");
  assert.deepEqual(c.rows[0].lead, { text: "Pull request #386", link: { to: "url", href: "https://github.com/o/r/pull/386" }, mono: false });
  assert.equal(c.rows[0].text, "The reviewer handed it to you · amistio-template · Dec 1 to Dec 3");
  assert.equal(c.rows[0].detail, "1 d 23 h");
  assert.deepEqual(c.rows[1].lead, { text: "TASK-160", link: { to: "task", id: "TASK-160" }, mono: true });
  assert.equal(c.rows[1].text, "The lead asked you · blog · since Nov 28");
  assert.equal(c.rows[1].detail, "Waiting for 6 d 6 h");
});

test("counted from: review lists only what was sent back or handed over", () => {
  const c = countedFrom(payload, "review");
  assert.equal(c.summary, "Counted from 194 pull requests");
  assert.equal(c.note, "Listed is the one that was sent back or handed to you.");
  assert.equal(c.rows[0].text, "Sent back twice · amistio-template");
  assert.equal(c.rows[0].detail, "Merged");
  const two = { ...payload, review: { ...payload.review, items: [payload.review.items[0], { project: "blog", number: 9, url: "", changes: 1, handed_over: 1, merged: false }], items_more: 3 } };
  const c2 = countedFrom(two, "review");
  assert.equal(c2.note, "Listed are the 5 that were sent back or handed to you, most first.");
  assert.equal(c2.rows[1].text, "Sent back once, handed to you · blog");
  assert.equal(c2.rows[1].detail, "Not merged yet");
  assert.equal(c2.rows[1].lead.link, null);
  assert.equal(c2.more, "and 3 more");
});

test("counted from: a red stretch names the failed workflow first, then who made it green and the fix job as text", () => {
  const c = countedFrom(payload, "red");
  assert.equal(c.summary, "Counted from 1 red stretch");
  assert.deepEqual(c.rows[0].lead, { text: "Deploy site (hivefleet.dev) failed", link: null, mono: false });
  assert.equal(c.rows[0].text, "amistio-template · main · from Nov 11 · green again by manishtiwari25");
  assert.deepEqual(c.rows[0].job, { text: "fix job ddd5a4", id: "job-20261111T132453Z-ddd5a4" });
  assert.equal(c.rows[0].detail, "1 h 31 min");
  const open = { ...payload, red: { ...payload.red, open: 1, items: [{ ...payload.red.items[0], to: "", green_sha: "", green_by: "", fix_job: "" }] } };
  assert.equal(countedFrom(open, "red").rows[0].text, "amistio-template · main · from Nov 11 · still red");
  const two = { ...payload, project: "amistio-template", red: { ...payload.red, items: [{ ...payload.red.items[0], failed: ["Build (macOS)", "Tests"] }, { ...payload.red.items[0], failed: [] }] } };
  assert.deepEqual(countedFrom(two, "red").rows.map((r) => r.lead.text), ["Build (macOS), Tests failed", "The pipeline failed"]);
  assert.equal(countedFrom(two, "red").rows[0].text, "main · from Nov 11 · green again by manishtiwari25");
  assert.equal(countedFrom(open, "red").rows[0].detail, "Red for 1 h 31 min");
  assert.equal(countedFrom(open, "red").rows[0].job, null);
});

test("counted from: a step done again says why", () => {
  const c = countedFrom(payload, "rework");
  assert.equal(c.summary, "Counted from 184 steps");
  assert.equal(c.note, "Listed are the 12 done again.");
  assert.equal(c.more, "and 11 more");
  assert.deepEqual(c.rows[0].lead, { text: "TASK-196", link: { to: "task", id: "TASK-196" }, mono: true });
  assert.equal(c.rows[0].text, "A step was added after its pull request was open · amistio-template");
  // A job is plain text: the answer names no run to open.
  assert.deepEqual(c.rows[0].job, { text: "job 158ed4", id: "job-20261128T080224Z-158ed4" });
  const why = (w) => countedFrom({ ...payload, rework: { ...payload.rework, items: [{ ...payload.rework.items[0], why: w }] } }, "rework").rows[0].text.split(" · ")[0];
  assert.equal(why("review_changes"), "The reviewer asked for changes");
  assert.equal(why("after_failed_step"), "A step was added after another had failed");
  assert.equal(why("something_new"), "Something_new");
});

test("counted from: nothing to list is no disclosure", () => {
  for (const k of MEASURE_KEYS) assert.equal(countedFrom(zero, k), null, k);
});
