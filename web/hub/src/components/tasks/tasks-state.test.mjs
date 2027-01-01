import test from "node:test";
import assert from "node:assert/strict";
import { asksYou, badgeStatus, closedWord, columnOf, countOf, finishedScope, groupByColumn, hiddenLine, matchesStatus, matchesText, mergePages, newestFirst, priorityIcon, reviewLine, ringDash, SESSION_WORD, sessionLine, sessionOf, shownLine, stageCounts, stageOf, stepsLine, taskHref, wantsNewTask, workedOn } from "./tasks-state.ts";
import { hrefs } from "../../lib/nav.ts";

test("every task status lands in one of the four board columns", () => {
  assert.equal(columnOf({ status: "open" }), "planned");
  assert.equal(columnOf({ status: "planned" }), "planned");
  assert.equal(columnOf({ status: "in_progress" }), "in_progress");
  assert.equal(columnOf({ status: "review" }), "review");
  assert.equal(columnOf({ status: "done" }), "done");
  assert.equal(columnOf({ status: "cancelled" }), "done");
  // Something the hub has not met yet still has a home.
  assert.equal(columnOf({ status: "weird" }), "planned");
});

test("the board keeps the list's order inside each column and shows every column", () => {
  const g = groupByColumn([
    { id: 1, status: "done" },
    { id: 2, status: "open" },
    { id: 3, status: "review" },
    { id: 4, status: "planned" },
    { id: 5, status: "cancelled" },
  ]);
  assert.deepEqual(Object.keys(g), ["planned", "in_progress", "review", "done"]);
  assert.deepEqual(g.planned.map((t) => t.id), [2, 4]);
  assert.deepEqual(g.in_progress, []);
  assert.deepEqual(g.review.map((t) => t.id), [3]);
  assert.deepEqual(g.done.map((t) => t.id), [1, 5]);
});

// A merged task stands in `review` while Hive checks it: nobody's answer.
test("a merged task Hive is checking is not filed, counted or shown as asking you", () => {
  const checked = { id: 1, status: "review", checking: true };
  const asked = { id: 2, status: "review", checking: false };
  const older = { id: 3, status: "review" }; // a hub that does not say
  const g = groupByColumn([checked, asked, older]);
  assert.deepEqual(g.review.map((t) => t.id), [2, 3]);
  assert.deepEqual(g.in_progress.map((t) => t.id), [1]);
  assert.deepEqual([checked, asked, older].map(asksYou), [false, true, true]);
  assert.deepEqual([checked, asked, older].map(stageOf), ["in_progress", "review", "review"]);
  assert.deepEqual([checked, asked].map(badgeStatus), ["checking", "review"]);
  assert.equal(matchesStatus(checked, "review"), false);
  assert.equal(matchesStatus(checked, "in_progress"), true);
  assert.equal(matchesStatus(checked, "active"), true);

  const counts = { open: 1, planned: 0, in_progress: 2, review: 3, done: 4, cancelled: 0 };
  const filed = stageCounts({ counts, checking: 1 });
  assert.equal(countOf(filed, "review"), 2);
  assert.equal(countOf(filed, "in_progress"), 3);
  assert.equal(countOf(filed, "active"), countOf(counts, "active"));
  assert.equal(stageCounts({ counts }), counts);
  assert.equal(stageCounts(undefined), undefined);
});

test("priority marks: up from 30, flat from 10, down below", () => {
  assert.equal(priorityIcon(50), "up");
  assert.equal(priorityIcon(30), "up");
  assert.equal(priorityIcon(29), "flat");
  assert.equal(priorityIcon(10), "flat");
  assert.equal(priorityIcon(9), "down");
  assert.equal(priorityIcon(0), "down");
});

test("the progress ring's dash is the done arc then the gap, clamped", () => {
  const half = ringDash(1, 2, 10);
  assert.equal(half.circumference, 62.83);
  assert.equal(half.fraction, 0.5);
  assert.equal(half.dash, "31.42 31.42");
  const none = ringDash(0, 3, 10);
  assert.equal(none.dash, "0 62.83");
  const full = ringDash(3, 3, 10);
  assert.equal(full.dash, "62.83 0");
  // More done than planned, or nothing planned: never past the ring.
  assert.equal(ringDash(5, 3, 10).dash, "62.83 0");
  assert.equal(ringDash(0, 0, 10).dash, "0 62.83");
  assert.equal(ringDash(2, 0, 10).fraction, 0);
});

test("the ring's words", () => {
  assert.equal(stepsLine(1, 2), "1 of 2 steps");
  assert.equal(stepsLine(1, 1), "1 of 1 step");
  assert.equal(stepsLine(0, 0), "No steps yet");
});

test("the status filter keeps today's params: active, a status, all", () => {
  assert.equal(matchesStatus({ status: "open" }, "active"), true);
  assert.equal(matchesStatus({ status: "review" }, ""), true);
  assert.equal(matchesStatus({ status: "done" }, "active"), false);
  assert.equal(matchesStatus({ status: "cancelled" }, "active"), false);
  assert.equal(matchesStatus({ status: "cancelled" }, "all"), true);
  assert.equal(matchesStatus({ status: "review" }, "review"), true);
  assert.equal(matchesStatus({ status: "open" }, "review"), false);
});

test("the review line names the priority, the project and the lead", () => {
  assert.equal(reviewLine({ priorityWord: "High", project: "demo-app", lead: "Pip" }), "A high-priority task for demo-app, led by Pip.");
  assert.equal(reviewLine({ priorityWord: "Urgent", project: "demo-app", lead: "Pip" }), "An urgent-priority task for demo-app, led by Pip.");
  assert.equal(reviewLine({ priorityWord: "Normal", project: "demo-app" }), "A task for demo-app, led by its lead agent.");
  assert.equal(reviewLine({ priorityWord: "Low", project: "" }), "A low-priority task, led by its lead agent.");
});

test("?new=1 opens the dialog; 0, false and nothing do not", () => {
  assert.equal(wantsNewTask("1"), true);
  assert.equal(wantsNewTask("true"), true);
  assert.equal(wantsNewTask("0"), false);
  assert.equal(wantsNewTask("false"), false);
  assert.equal(wantsNewTask(""), false);
  assert.equal(wantsNewTask(null), false);
  assert.equal(wantsNewTask(undefined), false);
});

test("no view loads finished tasks until the owner asks", () => {
  const ask = (status, view, shown = false, text = "") => finishedScope({ status, view, shown, text });
  // The page as it opens: board, list and phases load open tasks only.
  for (const view of ["board", "list", "phases"]) assert.equal(ask("active", view), null, view);
  assert.equal(ask("", "board"), null);
  // Show finished fills the board's Done column; Phases has Cancelled beside Done.
  assert.equal(ask("active", "board", true), "done");
  assert.equal(ask("active", "phases", true), "closed");
  // A search is asking: it reaches the finished ones as well.
  assert.equal(ask("active", "board", false, "login"), "done");
  assert.equal(ask("active", "phases", false, " login "), "closed");
  assert.equal(ask("active", "board", false, "   "), null);
  // The list under Open stays a list of open tasks, searched or not.
  assert.equal(ask("active", "list", true, "login"), null);
  // Picking a status is asking, in every view.
  for (const view of ["board", "list", "phases"]) {
    assert.equal(ask("done", view), "done");
    assert.equal(ask("cancelled", view), "cancelled");
    assert.equal(ask("all", view), "closed");
    // The live statuses never need them.
    for (const live of ["open", "planned", "in_progress", "review"]) assert.equal(ask(live, view, true, "x"), null, live);
  }
});

test("the filter's counts come from the hub's count per status", () => {
  const counts = { open: 1, planned: 2, in_progress: 3, review: 4, done: 181, cancelled: 19 };
  assert.equal(countOf(counts, "active"), 10);
  assert.equal(countOf(counts, ""), 10);
  assert.equal(countOf(counts, "closed"), 200);
  assert.equal(countOf(counts, "all"), 210);
  assert.equal(countOf(counts, "done"), 181);
  assert.equal(countOf(counts, "review"), 4);
  assert.equal(countOf(counts, "weird"), 0);
  assert.equal(countOf(undefined, "all"), 0);
  assert.equal(countOf({ done: 2 }, "active"), 0);
});

test("newest first: the latest change leads, the later id breaks a tie", () => {
  const rows = [
    { id: "TASK-009", updated_at: "2026-11-01T09:00:00Z" },
    { id: "TASK-010", updated_at: "2026-11-03T09:00:00Z" },
    { id: "TASK-002", updated_at: "2026-11-03T09:00:00Z" },
    { id: "TASK-200", updated_at: "2026-10-01T09:00:00Z" },
  ];
  assert.deepEqual([...rows].sort(newestFirst).map((t) => t.id), ["TASK-010", "TASK-002", "TASK-009", "TASK-200"]);
});

test("pages merge into one list, newest first, each task once, the first page's copy kept", () => {
  const head = [
    { id: "TASK-5", updated_at: "2026-11-05T00:00:00Z", title: "fresh" },
    { id: "TASK-4", updated_at: "2026-11-04T00:00:00Z", title: "four" },
  ];
  const older = [
    { id: "TASK-4", updated_at: "2026-11-04T00:00:00Z", title: "stale copy" },
    { id: "TASK-3", updated_at: "2026-11-03T00:00:00Z", title: "three" },
  ];
  const merged = mergePages([head, older, []]);
  assert.deepEqual(merged.map((t) => t.id), ["TASK-5", "TASK-4", "TASK-3"]);
  assert.equal(merged[1].title, "four");
  assert.deepEqual(mergePages([]), []);
});

test("the search matches the id, the title and the brief, whatever the case", () => {
  const t = { id: "TASK-042", title: "Übersicht der Bestellungen", brief: "Show the Cart total" };
  assert.equal(matchesText(t, ""), true);
  assert.equal(matchesText(t, "   "), true);
  assert.equal(matchesText(t, "task-042"), true);
  assert.equal(matchesText(t, "übersicht"), true);
  assert.equal(matchesText(t, " cart TOTAL "), true);
  assert.equal(matchesText(t, "cart  total"), false);
  assert.equal(matchesText({ id: "TASK-1", title: "x" }, "brief"), false);
});

test("a list that is not whole says how much of it shows", () => {
  assert.equal(shownLine(20, 181), "20 of 181 shown");
  assert.equal(shownLine(20, 181, "finished tasks"), "20 of 181 finished tasks shown");
  assert.equal(shownLine(181, 181), "");
  assert.equal(shownLine(0, 0), "");
  assert.equal(hiddenLine(1), "1 finished task is hidden.");
  assert.equal(hiddenLine(181), "181 finished tasks are hidden.");
  assert.equal(hiddenLine(35, 6), "35 finished and 6 cancelled tasks are hidden.");
  assert.equal(hiddenLine(0, 1), "1 cancelled task is hidden.");
  assert.equal(hiddenLine(0, 6), "6 cancelled tasks are hidden.");
  assert.equal(closedWord({ done: 3, cancelled: 2 }), "finished and cancelled tasks");
  assert.equal(closedWord({ done: 3, cancelled: 0 }), "finished tasks");
  assert.equal(closedWord(undefined), "finished tasks");
});

test("sessionOf names the session a task is the own work of, and no other origin", () => {
  assert.equal(sessionOf({ origin: "session:chat-20261018T100200-b9c0de" }), "chat-20261018T100200-b9c0de");
  // Filed by the owner, by a session's agent for the fleet, by a job, from a suggestion, by an issue tracker.
  for (const origin of ["", "chat:chat-20261018T100200-b9c0de", "job:job-20261126T134608Z-abc123", "suggestion:SUG-007", "tracker:TRK-001:SHOP-51"]) assert.equal(sessionOf({ origin }), null, origin);
  // An older hub sends no origin; a bare prefix names nothing.
  assert.equal(sessionOf({}), null);
  assert.equal(sessionOf({ origin: null }), null);
  assert.equal(sessionOf(null), null);
  assert.equal(sessionOf(undefined), null);
  assert.equal(sessionOf({ origin: "session:" }), null);
  assert.equal(sessionOf({ origin: "session: " }), null);
  assert.equal(sessionOf({ origin: "a session:chat-1" }), null);
});

test("taskHref opens a session's task as its session and any other task as its page", () => {
  const filed = { id: "TASK-002", origin: "" };
  const own = { id: "TASK-015", origin: "session:chat-20261018T100200-b9c0de" };
  assert.equal(taskHref(filed), "/chat/?task=TASK-002");
  assert.equal(taskHref(own), "/chat/?id=chat-20261018T100200-b9c0de");
  // The same addresses lib/nav gives: a task's page and a session.
  for (const t of [filed, { id: "TASK-003" }, { id: "TASK 7&x", origin: "chat:c-1" }]) assert.equal(taskHref(t), hrefs.task(t.id));
  for (const id of ["chat-20261018T100200-b9c0de", "c 1&x=y"]) assert.equal(taskHref({ id: "TASK-1", origin: "session:" + id }), hrefs.conversations(id));
});

test("sessionLine says what a session's task does now, and never names a lead", () => {
  assert.deepEqual(sessionLine("running"), { text: "Working now", tone: "working" });
  assert.deepEqual(sessionLine("idle"), { text: "Open. Write in the session to go on.", tone: "open" });
  assert.deepEqual(sessionLine("ended"), sessionLine("idle"));
  assert.deepEqual(sessionLine("decision"), { text: "Ready to decide. Choose what to implement or mark the session done.", tone: "asks" });
  assert.deepEqual(sessionLine("waiting"), { text: "The session asked you something. Answer it in the session.", tone: "asks" });
  // Finished, put away, removed (the hub sends ""), or a word this console has not met: nothing more to say.
  for (const status of ["closed", "archived", "", undefined, null, "weird"]) assert.deepEqual(sessionLine(status), { text: "", tone: "none" }, String(status));
  for (const status of ["running", "idle", "ended", "waiting", "closed", "archived"]) assert.doesNotMatch(sessionLine(status).text, /lead/i, status);
  assert.equal(SESSION_WORD, "Session");
});

test("workedOn: an agent at a step, or a session's task whose session is at work", () => {
  assert.equal(workedOn({ working: [{ job: "job-1" }] }), true);
  assert.equal(workedOn({ working: [] }), false);
  assert.equal(workedOn({}), false);
  const own = (status) => ({ origin: "session:chat-1", working: [], session: { id: "chat-1", status } });
  assert.equal(workedOn(own("running")), true);
  for (const status of ["idle", "waiting", "ended", "closed", "archived", ""]) assert.equal(workedOn(own(status)), false, status);
  // Only a session's own task reads its session; one without the field (an older hub) is not at work.
  assert.equal(workedOn({ origin: "chat:chat-1", session: { status: "running" } }), false);
  assert.equal(workedOn({ origin: "session:chat-1" }), false);
});
