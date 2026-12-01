import assert from "node:assert/strict";
import { register } from "node:module";
import { test } from "node:test";

// The Board lists' page logic (TASK-205) without react: board-state.ts is
// pure, so this suite runs under node --test.
register("./tsx-test-loader.mjs", import.meta.url);

const { BOARD_PAGE, LIVE_SUGGESTIONS, boardListPath, cursorOf, finishedChips, hiddenLine, liveChips, liveRows, matchesThread, mergePages, shownLine, threadChips, threadStatus, threadStatusLine } = await import("./board-state.ts");

const word = (s) => s.charAt(0).toUpperCase() + s.slice(1);

test("the paths ask the hub for one status, a page and the page after a cursor", () => {
  assert.equal(boardListPath("demo app", "threads"), "projects/demo%20app/threads");
  assert.equal(boardListPath("hive", "threads", { status: "closed", in: "", q: "", limit: BOARD_PAGE }), "projects/hive/threads?status=closed&limit=100");
  assert.equal(boardListPath("hive", "threads", { status: "stale", in: "api", q: "page it", limit: 100, before: "2026-11-20T08:00:00Z~api/limits" }), "projects/hive/threads?status=stale&in=api&q=page+it&limit=100&before=2026-11-20T08%3A00%3A00Z%7Eapi%2Flimits");
  assert.equal(boardListPath("hive", "suggestions", { status: "finished", limit: 100 }), "projects/hive/suggestions?status=finished&limit=100");
  assert.equal(boardListPath("hive", "claims", { limit: 100, before: "~c-1" }), "projects/hive/claims?limit=100&before=%7Ec-1");
});

test("the overview's last stale claim names the cursor of the next page", () => {
  assert.equal(cursorOf({ id: "c-9", expires: "2026-11-01T00:00:00Z" }, "expires", "id"), "2026-11-01T00:00:00Z~c-9");
  // A claim without an expiry still pages: the time half is empty.
  assert.equal(cursorOf({ id: "c-9", expires: "" }, "expires", "id"), "~c-9");
  assert.equal(cursorOf(undefined, "expires", "id"), null);
  assert.equal(cursorOf({ expires: "x" }, "expires", "id"), null);
});

test("pages merge in order, each row once, the first read winning", () => {
  const a = [
    { key: "t3", v: "fresh" },
    { key: "t2", v: "fresh" },
  ];
  const b = [
    { key: "t2", v: "stale" },
    { key: "t1", v: "old" },
  ];
  assert.deepEqual(
    mergePages([a, b], (r) => r.key),
    [
      { key: "t3", v: "fresh" },
      { key: "t2", v: "fresh" },
      { key: "t1", v: "old" },
    ],
  );
  assert.deepEqual(
    mergePages([[], []], (r) => r.key),
    [],
  );
});

test("the lines say how many show and how many wait behind Show finished", () => {
  assert.equal(shownLine(100, 1600, "closed threads"), "100 of 1,600 closed threads shown");
  assert.equal(shownLine(20, 260), "20 of 260 shown");
  assert.equal(shownLine(12, 12, "threads"), "");
  assert.equal(hiddenLine(660), "660 finished suggestions are hidden.");
  assert.equal(hiddenLine(1), "1 finished suggestion is hidden.");
  assert.equal(hiddenLine(1405), "1,405 finished suggestions are hidden.");
});

test("the thread chips carry the hub's counts and the Open one counts what the badge counts", () => {
  assert.deepEqual(threadChips({ open: 37, stale: 1873, closed: 4461 }), [
    { id: "open", label: "Open", n: 37 },
    { id: "stale", label: "Stale", n: 1873 },
    { id: "closed", label: "Closed", n: 4461 },
  ]);
  assert.deepEqual(
    threadChips({ open: 2 }).map((c) => c.n),
    [2, 0, 0],
  );
  // Before the first answer the chips carry no count rather than a zero.
  assert.deepEqual(
    threadChips(undefined).map((c) => c.n),
    [undefined, undefined, undefined],
  );
  assert.equal(threadStatus("stale"), "stale");
  assert.equal(threadStatus("all"), "open");
  assert.equal(threadStatus(null), "open");
});

test("stale is said in words under its chip", () => {
  assert.equal(threadStatusLine("open", 30), "");
  assert.match(threadStatusLine("stale", 30), /nobody has posted in it for 30 days/);
  assert.match(threadStatusLine("stale", undefined), /30 days/);
  assert.match(threadStatusLine("stale", 14), /14 days/);
  assert.match(threadStatusLine("closed", 30), /settled/);
});

test("the rows on screen narrow to an area and words at once, as the hub's in and q do", () => {
  const t = { key: "api/limits", area: "api", summary: "Cap the Board lists" };
  assert.equal(matchesThread(t, "all", ""), true);
  assert.equal(matchesThread(t, "api", "board"), true);
  assert.equal(matchesThread(t, "api", "  LIMITS "), true);
  assert.equal(matchesThread(t, "evolution", ""), false);
  assert.equal(matchesThread(t, "all", "nothing"), false);
});

test("live suggestions keep the rank order and their chips name the live statuses only", () => {
  assert.deepEqual(LIVE_SUGGESTIONS, ["eligible", "needs votes"]);
  const counts = { eligible: 64, "needs votes": 3, closed: 848, rejected: 255, built: 179, tried: 123, carded: 3 };
  assert.deepEqual(liveChips(counts, 67, word), [
    { id: "live", label: "All live", n: 67 },
    { id: "eligible", label: "Eligible", n: 64 },
    { id: "needs votes", label: "Needs votes", n: 3 },
  ]);
  assert.deepEqual(liveChips({ eligible: 2 }, 2, word).map((c) => c.id), ["live", "eligible"]);
  assert.deepEqual(finishedChips(counts, 1408, word), [
    { id: "finished", label: "All finished", n: 1408 },
    { id: "closed", label: "Closed", n: 848 },
    { id: "rejected", label: "Rejected", n: 255 },
    { id: "built", label: "Built", n: 179 },
    { id: "tried", label: "Tried", n: 123 },
    { id: "carded", label: "Carded", n: 3 },
  ]);
  const rows = [{ status: "eligible", id: "b" }, { status: "needs votes", id: "a" }, { status: "eligible", id: "c" }];
  assert.deepEqual(liveRows(rows, "live").map((r) => r.id), ["b", "a", "c"]);
  assert.deepEqual(liveRows(rows, "eligible").map((r) => r.id), ["b", "c"]);
});
