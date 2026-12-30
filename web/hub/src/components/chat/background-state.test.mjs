import assert from "node:assert/strict";
import { test } from "node:test";
import {
  BACKGROUND_CATEGORIES,
  BACKGROUND_SHOWN,
  askedBy,
  backgroundAt,
  backgroundFinished,
  backgroundFootnote,
  backgroundKindWord,
  backgroundMood,
  backgroundPaused,
  backgroundQueuedAt,
  backgroundResultLine,
  backgroundTitle,
  backgroundWaitReason,
  backgroundWorking,
  endedEarlyWords,
  foldKey,
  isBackgroundCategory,
  mergeBackground,
  olderFrom,
  outcomeOf,
  repeatWords,
  resultAddsWords,
  shownBackground,
  transcriptSteps,
  waitTime,
  workingWords,
} from "./background-state.ts";

const row = (over = {}) => ({
  job: "job-1",
  project: "demo-app",
  kind: "review",
  category: "review",
  title: "Review PR #41: Cache the price lookup",
  source: "review:demo-app:41",
  created_by: "daemon",
  created_at: "2026-09-11T08:00:00Z",
  job_status: "done",
  agent: "fjord",
  session: "run-1",
  status: "submitted",
  started_at: "2026-09-11T08:01:00Z",
  updated_at: "2026-09-11T08:09:00Z",
  ended_at: "2026-09-11T08:09:00Z",
  steps: 8,
  cost: 0,
  runs: 1,
  result: "reviewed #41: merged.",
  ...over,
});
const step = (n, kind, content = "", over = {}) => ({ n, at: "2026-09-11T08:01:00Z", kind, content, command: "", exit_code: null, duration_ms: 0, prompt_tokens: 0, completion_tokens: 0, model: "", ...over });

test("polling and showing older results preserve the hub's queue order, including ties", () => {
  const queued = { job_status: "queued", queued_at: "2026-09-12T10:00:00Z" };
  const poll = [
    row({ title: "running", job_status: "leased" }),
    row({ title: "first", job: "job-a", ...queued }),
    row({ title: "second", job: "job-z", ...queued }),
    row({ title: "paused", ...queued, lead_paused: true }),
  ];
  const merged = mergeBackground(poll, [row({ title: "second" }), row({ title: "done" })]);
  assert.deepEqual(shownBackground(merged, true).going, poll);
});

test("a timer is neither working nor finished, and uses the local day", () => {
  const row = { job_status: "waiting", session: "previous", status: "submitted", result: "check back" };
  assert.equal(backgroundFinished(row), false);
  assert.equal(backgroundWorking(row), false);
  assert.equal(backgroundMood(row).word, "Waiting");
  assert.match(backgroundFootnote(row), /queue automatically/);
  const due = new Date(2026, 0, 2, 10, 30);
  const later = waitTime(due.toISOString(), +new Date(2026, 0, 1));
  const today = waitTime(due.toISOString(), +new Date(2026, 0, 2));
  assert.match(today, /10:30/);
  assert.ok(later.length > today.length);
  assert.equal(waitTime("not a date", 0), "");
});

test("the chips are the hub's six categories, each with words a person reads", () => {
  assert.deepEqual(
    BACKGROUND_CATEGORIES.map((c) => c.id),
    ["improve", "review", "research", "lead", "vote", "other"],
  );
  for (const c of BACKGROUND_CATEGORIES) {
    assert.ok(c.label && !/[_]/.test(c.label), c.id);
    assert.ok(c.hint.length > 20, c.id);
  }
  assert.equal(isBackgroundCategory("review"), true);
  assert.equal(isBackgroundCategory("upkeep"), false);
  assert.equal(isBackgroundCategory(""), false);
  assert.equal(isBackgroundCategory(null), false);
});

test("a job's kind reads as a word, never as an identifier", () => {
  assert.equal(backgroundKindWord("improve"), "Improvement");
  assert.equal(backgroundKindWord("experiment"), "Experiment");
  assert.equal(backgroundKindWord("baseline"), "Measurement");
  assert.equal(backgroundKindWord("reflect"), "Research");
  assert.equal(backgroundKindWord("lead"), "Lead sitting");
  assert.equal(backgroundKindWord("ballot"), "Vote");
  assert.equal(backgroundKindWord("clean"), "Clean-up");
  // A kind this build has not met: its own name, spaced and capitalised.
  assert.equal(backgroundKindWord("pr_fix"), "Pr fix");
  assert.equal(backgroundKindWord(""), "Job");
});

test("a summary's outcome word is read by the runner's own rule", () => {
  // The cases of crates/hive-runner/src/brief.rs classify_outcome.
  for (const [summary, code] of [
    ["done - fixed the blocked: parser", "done"],
    ["Done: three tests added", "done"],
    ["done", "done"],
    ["nothing-to-do - 4f09ccbc already covers it", "nothing-to-do"],
    ["nothing_to_do: aurora-28 holds it", "nothing-to-do"],
    ["blocked: no login on the executor", "blocked"],
    ["BLOCKED - Tier 2 dependency", "blocked"],
    ["failed: the fixture still fails", "failed"],
    ["SUMMARY: failed - verify exit 1", "failed"],
    ["**done** - bolded by a markdown habit", "done"],
    ["Blocked : missing evidence", "blocked"],
    // No code: these are words.
    ["fixed the previously blocked fixture", ""],
    ["failed tests now pass", ""],
    ["done the parser rewrite", ""],
    ["diagnosis: failed parser guard", ""],
    ["reviewed #41: merged.", ""],
    ["", ""],
    ["   ", ""],
  ])
    assert.equal(outcomeOf(summary).code, code, summary);
  // What was said after the word, for a line whose chip already shows it.
  assert.equal(outcomeOf("done - fixed the parser").text, "Fixed the parser");
  assert.equal(outcomeOf("SUMMARY: nothing-to-do - the check is green.").text, "The check is green.");
  assert.equal(outcomeOf("done").text, "");
  // Without a code the words stay whole (less a stored SUMMARY: prefix).
  assert.equal(outcomeOf("reviewed #41: merged.").text, "reviewed #41: merged.");
  assert.equal(outcomeOf("SUMMARY: reviewed #41: merged.").text, "reviewed #41: merged.");
  assert.equal(outcomeOf(null).text, "");
});

test("one word per state, and a finished job reads by what its agent reported", () => {
  const word = (over) => backgroundMood(row(over));
  assert.deepEqual([word({ job_status: "leased", status: "running" }).word, word({ job_status: "leased", status: "running" }).tone], ["Working", "run"]);
  // Leased with no run yet: the agent is starting, the spinner still turns.
  assert.equal(word({ job_status: "leased", status: "" }).word, "Starting");
  assert.equal(word({ job_status: "leased", status: "" }).icon, "running");
  assert.equal(word({ job_status: "queued", status: "" }).word, "Queued");
  assert.equal(word({ job_status: "blocked", status: "" }).word, "Blocked");
  assert.equal(word({ job_status: "blocked", status: "" }).tone, "neutral", "held back before it started is not a failure");
  assert.deepEqual([word({ result: "done - merged" }).word, word({ result: "done - merged" }).tone], ["Done", "ok"]);
  assert.equal(word({ result: "reviewed #41: merged." }).word, "Done");
  // Found nothing to do: finished, quiet, not a failure.
  assert.deepEqual([word({ result: "nothing-to-do - all green" }).word, word({ result: "nothing-to-do - all green" }).tone], ["Nothing to do", "neutral"]);
  // The job is closed as done but its agent said it was blocked.
  assert.deepEqual([word({ result: "blocked: no login" }).word, word({ result: "blocked: no login" }).tone], ["Blocked", "bad"]);
  assert.equal(word({ job_status: "failed", result: "1 commit(s) but verify exit 1; nothing landed" }).word, "Failed");
  assert.equal(word({ job_status: "failed", result: "blocked: the card names no check" }).word, "Blocked");
  assert.equal(word({ job_status: "failed", result: "" }).tone, "bad");
  assert.equal(word({ job_status: "cancelled" }).word, "Cancelled");
  assert.equal(word({ job_status: "cancelled" }).tone, "neutral");
  // A state this build does not know: words, not an identifier.
  assert.equal(word({ job_status: "waiting_for_pr" }).word, "Waiting for pr");
  assert.equal(word({ job_status: "" }).word, "Unknown");
  // Every mood names an icon the status icon draws and a tone the chip colours.
  for (const st of ["leased", "queued", "blocked", "done", "failed", "cancelled", "odd"]) {
    const m = word({ job_status: st });
    assert.ok(["running", "done", "failed", "queued", "paused", "neutral"].includes(m.icon), st);
    assert.ok(["run", "wait", "ok", "neutral", "bad"].includes(m.tone), st);
    assert.ok(m.dot.startsWith("bg-"), st);
    // Pip holding a note with "!" says the owner is asked something: never here.
    assert.notEqual(m.pip, "waiting", st);
  }
});

test("the line under an open session says whose work it is, in the tense of its state", () => {
  const line = (job_status, session = "run-1") => backgroundFootnote({ job_status, session });
  assert.match(line("leased"), /^Agents run this on their own\. Stop ends this run/);
  assert.match(line("leased", ""), /^Agents run this on their own\./, "leased and starting up");
  for (const st of ["done", "failed", "cancelled"]) {
    assert.match(line(st), /^Agents ran this on their own\./, st);
    // Over with no run in the store: it may have run where no record was
    // kept, so the line says only that none is recorded.
    assert.match(line(st, ""), /^Agents queued this on their own; no run of it is recorded here\./, st);
    assert.doesNotMatch(line(st, ""), /\bran\b|never|before one/, st);
  }
  // Not started yet: nothing ran, and it starts without the owner.
  for (const st of ["queued", "blocked"]) {
    assert.match(line(st, ""), /^Agents queued this on their own and will run it without you\./, st);
    assert.doesNotMatch(line(st, ""), /\bran\b/, st);
  }
});

test("a title reads without the ids the runner wrote into it", () => {
  const cases = [
    ["Implement suggestion 20260911T061200Z-aurora-2: the price list shows its currency once per column", "Implement suggestion: the price list shows its currency once per column"],
    ["Review PR #199: Implement suggestion 20261203T043038Z-lumen-163-2: a person can send a card", "Review PR #199: Implement suggestion: a person can send a card"],
    ["Retry job-20261203T115011Z-7c48b6: Implement suggestion 20261203T113153Z-willow-167-2: the check scores the wording", "Retry: Implement suggestion: the check scores the wording"],
    ["Answer question 20261201T060637Z-xenon-133: Release the writing helper?", "Answer question: Release the writing helper?"],
    ["Continue handoff 20261128T090612Z-copilot-golive-e56233df: Sign-in is on in production", "Continue handoff: Sign-in is on in production"],
    // An id nothing follows is what the title is about: it stays.
    ["Reflect on measured experiment B-128: discarded", "Reflect on measured experiment B-128: discarded"],
    ["Continue handoff 20261128T090612Z-copilot-golive", "Continue handoff 20261128T090612Z-copilot-golive"],
    ["Review PR #41: Cache the price lookup", "Review PR #41: Cache the price lookup"],
    ["Lead: find the next work for demo-app (owner idle)", "Lead: find the next work for demo-app (owner idle)"],
  ];
  for (const [title, want] of cases) assert.equal(backgroundTitle(title, "improve"), want);
  // No title at all: the kind's word, never an empty row.
  assert.equal(backgroundTitle("", "ballot"), "Vote");
  assert.equal(backgroundTitle("  ", "a_new_kind"), "A new kind");
});

test("the finished rows say where they turn older than the day the chips count", () => {
  const now = Date.parse("2026-09-11T09:00:00Z");
  const at = (created_at) => ({ created_at });
  // Newest first, as the list holds them: two of the last day, then older ones.
  assert.equal(olderFrom([at("2026-09-11T08:00:00Z"), at("2026-09-10T09:00:01Z"), at("2026-09-10T08:59:59Z"), at("2026-09-01T00:00:00Z")], now), 2);
  // Exactly a day old still counts, as on the hub (created_at >= now - 24h).
  assert.equal(olderFrom([at("2026-09-10T09:00:00Z")], now), -1);
  assert.equal(olderFrom([at("2026-09-11T08:00:00Z")], now), -1, "all of the last day: no line");
  assert.equal(olderFrom([at("2026-09-01T00:00:00Z")], now), 0, "nothing of the last day: the line leads");
  assert.equal(olderFrom([], now), -1);
  assert.equal(olderFrom([at(""), at("not a time")], now), -1, "a row without a time is not called old");
});

test("finished and working follow the job, not the run", () => {
  for (const st of ["done", "failed", "cancelled"]) assert.equal(backgroundFinished({ job_status: st }), true, st);
  for (const st of ["queued", "leased", "blocked"]) assert.equal(backgroundFinished({ job_status: st }), false, st);
  assert.equal(backgroundWorking({ job_status: "leased" }), true);
  assert.equal(backgroundWorking({ job_status: "queued" }), false);
});

test("a row is dated by when it ended, else when it last moved", () => {
  assert.equal(backgroundAt(row()), "2026-09-11T08:09:00Z");
  assert.equal(backgroundAt(row({ ended_at: "" })), "2026-09-11T08:09:00Z");
  assert.equal(backgroundAt(row({ ended_at: "", updated_at: "" })), "2026-09-11T08:01:00Z");
  assert.equal(backgroundAt(row({ ended_at: "", updated_at: "", started_at: "" })), "2026-09-11T08:00:00Z");
});

test("a queued retry's age starts at queue entry, even with a previous run on the row", () => {
  const retry = row({ job_status: "queued", queued_at: "2026-09-12T10:00:00Z" });
  assert.equal(backgroundAt(retry), retry.queued_at);
  assert.equal(backgroundQueuedAt(retry), retry.queued_at);
  assert.equal(backgroundAt({ ...retry, queued_at: undefined }), retry.created_at);
  assert.equal(backgroundAt({ ...retry, job_status: "done" }), retry.ended_at);
});

test("a queued job with a paused lead is held, not waiting for a free agent", () => {
  const paused = row({ job_status: "queued", lead_paused: true, queued_at: "2026-09-12T10:00:00Z" });
  assert.equal(backgroundPaused(paused), true);
  assert.equal(backgroundFinished(paused), false);
  assert.equal(backgroundWorking(paused), false);
  assert.deepEqual(backgroundMood(paused), { ...backgroundMood(row({ job_status: "waiting" })), word: "Paused" });
  assert.equal(backgroundAt(paused), paused.queued_at);
  assert.match(backgroundWaitReason(paused), /lead is paused/);
  assert.doesNotMatch(backgroundWaitReason(paused), /free agent/);
  assert.match(backgroundFootnote(paused), /lead resumes/);
  const ready = { ...paused, lead_paused: false };
  assert.equal(backgroundMood(ready).word, "Queued");
  assert.match(backgroundWaitReason(ready), /free agent/);
  assert.match(backgroundWaitReason(row({ job_status: "blocked" })), /Held back/);
});

test("the same work queued again is one row that says how often", () => {
  assert.equal(repeatWords(1), "");
  assert.equal(repeatWords(0), "");
  assert.equal(repeatWords(2), "ran 2 times");
  assert.equal(repeatWords(1505), "ran 1,505 times");
});

test("a finished row's line is what it came to, without the word its chip shows", () => {
  assert.equal(backgroundResultLine(row({ result: "done - merged the fix" })), "Merged the fix");
  assert.equal(backgroundResultLine(row({ result: "reviewed #41: merged." })), "reviewed #41: merged.");
  assert.equal(backgroundResultLine(row({ job_status: "leased", result: "" })), "");
  assert.equal(backgroundResultLine(row({ job_status: "queued", result: "left over" })), "");
});

test("older pages join the polled list once per fold, the polled row winning", () => {
  const going = row({ job: "job-9", title: "Implement a suggestion", kind: "improve", job_status: "leased", created_at: "2026-09-11T08:50:00Z" });
  const a = row({ job: "job-5", title: "A", created_at: "2026-09-11T05:00:00Z" });
  const b = row({ job: "job-4", title: "B", created_at: "2026-09-11T04:00:00Z" });
  // The fold of A got a newer job since the older page was read.
  const aOld = row({ job: "job-2", title: "A", created_at: "2026-09-10T05:00:00Z" });
  const c = row({ job: "job-1", title: "C", created_at: "2026-09-09T05:00:00Z" });
  const d = row({ job: "job-0", title: "D", created_at: "2026-09-10T09:00:00Z" });
  const merged = mergeBackground([going, a, b], [c, aOld, d, c]);
  assert.deepEqual(
    merged.map((s) => s.job),
    ["job-9", "job-5", "job-4", "job-0", "job-1"],
    "the hub's order first, then the older folds newest first, each fold once",
  );
  assert.deepEqual(mergeBackground([], []), []);
  // The fold is project, kind and title together.
  assert.notEqual(foldKey(row()), foldKey(row({ project: "demo-lib" })));
  assert.notEqual(foldKey(row()), foldKey(row({ kind: "improve" })));
  assert.notEqual(foldKey(row()), foldKey(row({ title: "Review PR #42" })));
  assert.equal(foldKey(row()), foldKey(row({ job: "job-77", created_at: "x" })));
});

test("everything still going shows; finished rows fold past the first few", () => {
  const rows = [
    row({ job: "g1", job_status: "leased" }),
    row({ job: "g2", job_status: "queued" }),
    ...Array.from({ length: BACKGROUND_SHOWN + 3 }, (_, i) => row({ job: "f" + i, title: "T" + i })),
  ];
  const folded = shownBackground(rows, false);
  assert.deepEqual(folded.going.map((s) => s.job), ["g1", "g2"]);
  assert.equal(folded.finished.length, BACKGROUND_SHOWN);
  assert.equal(folded.hidden, 3);
  const all = shownBackground(rows, true);
  assert.equal(all.finished.length, BACKGROUND_SHOWN + 3);
  assert.equal(all.hidden, 0);
  // Many going at once are never folded away.
  const busy = shownBackground(Array.from({ length: 12 }, (_, i) => row({ job: "g" + i, title: "G" + i, job_status: "leased" })), false);
  assert.equal(busy.going.length, 12);
  assert.equal(busy.hidden, 0);
});

test("the heading's line counts the agents at work", () => {
  assert.equal(workingWords(0), "Nothing running right now");
  assert.equal(workingWords(-1), "Nothing running right now");
  assert.equal(workingWords(1), "1 agent working now");
  assert.equal(workingWords(3), "3 agents working now");
});

test("the brief says who asked", () => {
  const name = (id) => (id === "demo-app-lead" ? "Project lead" : id);
  assert.equal(askedBy("daemon", name), "The runner asked");
  assert.equal(askedBy("", name), "The runner asked");
  assert.equal(askedBy("human", name), "You asked");
  assert.equal(askedBy("demo-app-lead", name), "Project lead asked");
  assert.equal(askedBy("quartz", name), "quartz asked");
});

test("the run's own exit is not a step of the transcript; a helper's is", () => {
  const steps = [step(0, "assistant", "Looking."), step(1, "subagent", "check"), step(2, "exit", "submitted", { depth: 1 }), step(3, "assistant", "SUMMARY: done - ok"), step(4, "exit", "submitted")];
  assert.deepEqual(transcriptSteps(steps).map((s) => s.n), [0, 1, 2, 3]);
  assert.deepEqual(transcriptSteps([]), []);
});

test("why a run ended early is said once", () => {
  const words = (o) => endedEarlyWords({ word: "", error: "", moodWord: "Failed", result: "", resultShown: true, ...o });
  // It finished by itself: nothing to add.
  assert.equal(words({ error: "ignored" }), "");
  // A stop: the run and the job both say "cancelled by the owner", and the box leads with Cancelled.
  assert.equal(words({ word: "Cancelled", error: "cancelled by the owner", moodWord: "Cancelled", result: "cancelled by the owner" }), "");
  assert.equal(
    words({ word: "Cancelled", error: "cancelled by the owner", moodWord: "Cancelled", result: "Cancelled by the owner: harness stopped: cancelled after 14 model calls" }),
    "",
    "the result holds the error, whatever its case",
  );
  // The same word, an error the result does not hold: the error alone, as a sentence.
  assert.equal(words({ word: "Cancelled", error: "interrupted: context canceled", moodWord: "Cancelled", result: "Superseded." }), "Interrupted: context canceled.");
  // The result is not shown (the transcript ends with it): the error is not dropped for it.
  assert.equal(words({ word: "Cancelled", error: "cancelled by the owner", moodWord: "Cancelled", result: "cancelled by the owner", resultShown: false }), "Cancelled by the owner.");
  // Another word than the box leads with: the word, then the error.
  assert.equal(
    words({ word: "Cancelled", error: "interrupted: context canceled", result: "1 commit(s) but verify exit 2; nothing landed" }),
    "The run ended early: Cancelled. Interrupted: context canceled.",
  );
  assert.equal(words({ word: "Hit the step limit", error: "The run reached 60 steps.", result: "worker exited 3" }), "The run ended early: Hit the step limit. The run reached 60 steps.");
  assert.equal(words({ word: "Model provider error", result: "worker exited 3" }), "The run ended early: Model provider error.");
});

test("the closing line carries the result only when the transcript does not end with it", () => {
  const said = [step(0, "command", "", { command: "ls" }), step(1, "assistant", "SUMMARY: done - I posted the card.\n\nIt has a check."), step(2, "assistant", "", {})];
  // The agent's last message is the result: nothing to add.
  assert.equal(resultAddsWords("done - I posted the card.\n\nIt has a check.", said), false);
  // The stored result is clipped or reflowed: still the same words.
  assert.equal(resultAddsWords("done - I posted the card. It has a check.", said), false);
  assert.equal(resultAddsWords("done - I posted the card.", said), false);
  // The runner closed the job in its own words.
  assert.equal(resultAddsWords("1 commit(s) but verify exit 1; nothing landed", said), true);
  // The agent's summary with the runner's note after it (seen on 36 of 38
  // improvement jobs in a real store): the note is bookkeeping, not news.
  const long = [step(0, "assistant", "I added the card.\n\nSUMMARY: done - a person can send a Mother's Day card in any of the 33 languages; typecheck and 683 tests pass.\n\nFINDING: next dev rewrites next-env.d.ts.")];
  assert.equal(resultAddsWords("done - a person can send a Mother's Day card in any of the 33 languages; typecheck and 683 tests pass. (verify exit 0)", long), false);
  assert.equal(resultAddsWords("done - a person can send a Mother's Day card in any of the 33 languages; typecheck and 683 tests pass. (verified earlier by hook at 2026-12-03T06:15:52Z (tree 924b7aa8ca28), same verify command)", long), false);
  // A summary the message only starts like is news.
  assert.equal(resultAddsWords("done - a person can pick a card, but the runner found the check red afterwards and kept the commits on a branch for the owner to look at", long), true);
  // The summary sits in the middle of a longer last message.
  assert.equal(resultAddsWords("done - a person can send a Mother's Day card in any of the 33 languages; typecheck and 683 tests pass.", long), false);
  // No message at all (steps pruned, or the run never spoke).
  assert.equal(resultAddsWords("done - merged", []), true);
  assert.equal(resultAddsWords("done - merged", [step(0, "command")]), true);
  // A helper's words are not the run's last word.
  assert.equal(resultAddsWords("done - merged", [step(0, "assistant", "done - merged", { depth: 1 })]), true);
  // Nothing was said: nothing to add.
  assert.equal(resultAddsWords("", said), false);
  assert.equal(resultAddsWords("   ", []), false);
});
