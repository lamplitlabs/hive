import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import test from "node:test";
import { BOARD_LIST_MAX, busyBoard, cappedOverview, claimList, OVERVIEW_OPEN_THREADS, OVERVIEW_STALE_CLAIMS, suggestionList, threadList } from "./board.mjs";

// The mock's Board lists answer as crates/hive-hub/src/board_list.rs does:
// the same cases as its Rust tests, over a board of thousands of rows.

const here = dirname(fileURLToPath(import.meta.url));
const busy = busyBoard();
const ask = (query) => new URLSearchParams(query);

// Every page of a list, walked through its cursors.
function walk(list, rows, query, key) {
  const got = [];
  let pages = 0;
  let before = "";
  for (;;) {
    const r = list(ask(query + (before ? "&before=" + encodeURIComponent(before) : "")));
    assert.equal(r.status, 200, JSON.stringify(r.body));
    pages++;
    got.push(...r.body[rows].map((x) => x[key]));
    if (!r.body.has_more) {
      assert.equal(r.body.next_before, null);
      return { got, pages };
    }
    before = r.body.next_before;
    assert.ok(pages < 500, query + " never ends");
  }
}

const newestFirst = (rows, at, key) => rows.every((r, i) => i === 0 || rows[i - 1][at] > r[at] || (rows[i - 1][at] === r[at] && rows[i - 1][key] > r[key]));

test("threads answer the open ones and count every status", () => {
  const r = threadList(busy.threads, ask(""));
  assert.equal(r.status, 200);
  assert.deepEqual(r.body.counts, { open: 12, stale: 340, closed: 1600 });
  assert.equal(r.body.threads.length, 12);
  assert.ok(r.body.threads.every((t) => t.status === "open"));
  assert.ok(newestFirst(r.body.threads, "last", "key"));
  assert.equal(r.body.total, 12);
  assert.equal(r.body.has_more, false);
  assert.equal(r.body.next_before, null);
  assert.deepEqual(r.body.areas, ["api", "console", "evolution", "runner"]);
  assert.equal(r.body.stale_days, 30);
  // The default answer is a small part of the whole.
  const whole = JSON.stringify(busy.threads).length;
  assert.ok(JSON.stringify(r.body).length * 50 < whole, "the open threads weigh a fiftieth of every thread");
});

test("thread pages walk every row newest first with none twice", () => {
  for (const status of ["closed", "stale", "all"]) {
    const whole = threadList(busy.threads, ask("status=" + status)).body;
    assert.ok(newestFirst(whole.threads, "last", "key"), status);
    for (const limit of [1, 100, 200]) {
      if (limit === 1 && status !== "stale") continue;
      const { got, pages } = walk((q) => threadList(busy.threads, q), "threads", "status=" + status + "&limit=" + limit, "key");
      assert.deepEqual(got, whole.threads.map((t) => t.key), status + " limit " + limit);
      assert.equal(new Set(got).size, got.length, "none twice");
      assert.equal(pages, Math.max(1, Math.ceil(got.length / limit)));
    }
  }
  // Area and words narrow the rows and the total, never the counts.
  const r = threadList(busy.threads, ask("status=closed&in=api&q=CASE 12 "));
  assert.ok(r.body.threads.length > 0 && r.body.threads.every((t) => t.area === "api" && t.summary.includes("case 12")));
  assert.equal(r.body.total, r.body.threads.length);
  assert.equal(r.body.counts.closed, 1600);
});

test("suggestions answer the live ones in rank order and page the finished newest first", () => {
  const r = suggestionList(busy.suggestions, ask(""));
  assert.equal(r.status, 200);
  assert.deepEqual(
    r.body.suggestions.map((s) => s.status),
    [...Array(9).fill("eligible"), ...Array(4).fill("needs votes")],
  );
  assert.deepEqual(r.body.suggestions, busy.suggestions.slice(0, 13), "the board's rank order");
  assert.equal(r.body.live, 13);
  assert.equal(r.body.finished, 660);
  assert.deepEqual(r.body.counts, { eligible: 9, "needs votes": 4, built: 120, tried: 80, rejected: 60, closed: 400 });
  assert.equal(r.body.has_more, false);
  const whole = suggestionList(busy.suggestions, ask("status=finished")).body;
  assert.equal(whole.total, 660);
  assert.ok(newestFirst(whole.suggestions, "date", "id"));
  assert.ok(whole.suggestions.every((s) => s.status !== "eligible" && s.status !== "needs votes"));
  const { got } = walk((q) => suggestionList(busy.suggestions, q), "suggestions", "status=finished&limit=100", "id");
  assert.deepEqual(got, whole.suggestions.map((s) => s.id));
  assert.equal(new Set(got).size, 660);
  const built = suggestionList(busy.suggestions, ask("status=built&limit=7")).body;
  assert.equal(built.total, 120);
  assert.equal(built.suggestions.length, 7);
  assert.deepEqual(built.counts, r.body.counts);
});

test("stale claims page newest first and the overview carries the newest twenty and five open threads", () => {
  const o = cappedOverview(busy.overview);
  assert.equal(o.stale_claims.length, OVERVIEW_STALE_CLAIMS);
  assert.equal(o.claims_expired, 260);
  assert.equal(o.open_threads.length, OVERVIEW_OPEN_THREADS);
  assert.equal(o.threads_open, 12);
  // The ones with an open question first, then the newest.
  assert.ok(o.open_threads.slice(0, 3).every((t) => t.open_questions === 1));
  const whole = claimList(busy.claims, ask("")).body;
  assert.equal(whole.total, 260);
  assert.ok(newestFirst(whole.claims, "expires", "id"));
  assert.deepEqual(o.stale_claims, whole.claims.slice(0, 20));
  const first = claimList(busy.claims, ask("limit=20")).body;
  assert.deepEqual(first.claims, o.stale_claims);
  assert.equal(first.has_more, true);
  const { got, pages } = walk((q) => claimList(busy.claims, q), "claims", "status=stale&limit=100", "id");
  assert.deepEqual(got, whole.claims.map((c) => c.id));
  assert.equal(pages, 3);
  // A claim that never had an expiry pages too: its cursor's time half is empty.
  const loose = [...busy.claims.slice(0, 3), { id: "no-expiry", expires: "" }];
  assert.deepEqual(walk((q) => claimList(loose, q), "claims", "limit=1", "id").got.at(-1), "no-expiry");
});

test("bad board list queries are refused with why and fix", () => {
  const cases = [
    [threadList, busy.threads, "status=finished", "Invalid thread status"],
    [threadList, busy.threads, "limit=0", "Invalid limit"],
    [threadList, busy.threads, "limit=" + (BOARD_LIST_MAX + 1), "Invalid limit"],
    [threadList, busy.threads, "limit=-1", "Invalid limit"],
    [threadList, busy.threads, "limit=ten", "Invalid limit"],
    [threadList, busy.threads, "before=2026-09-01", "Invalid before"],
    [threadList, busy.threads, "before=2026-09-01~", "Invalid before"],
    [suggestionList, busy.suggestions, "status=Built!", "Invalid suggestion status"],
    [suggestionList, busy.suggestions, "limit=5", "Invalid limit"],
    [suggestionList, busy.suggestions, "status=live&before=a~b", "Invalid limit"],
    [suggestionList, busy.suggestions, "status=finished&limit=999", "Invalid limit"],
    [claimList, busy.claims, "status=active", "Invalid claim status"],
    [claimList, busy.claims, "before=nothing", "Invalid before"],
  ];
  for (const [list, rows, query, error] of cases) {
    const r = list(rows, ask(query));
    assert.equal(r.status, 400, query);
    assert.equal(r.body.error, error, query);
    assert.ok(r.body.why && r.body.fix, query);
  }
  assert.equal(threadList(busy.threads, ask("limit=200&status=all")).status, 200);
  assert.equal(claimList(busy.claims, ask("before=~zzz")).body.total, 260);
});

test("the fixtures answer through the same lists", async () => {
  for (const slug of ["hive", "demo-app", "demo-lib", "commons"]) {
    const read = async (route) => JSON.parse(await readFile(join(here, "api/projects", slug, route + ".json"), "utf8"));
    const threads = await read("threads");
    const open = threadList(threads, ask("")).body;
    assert.equal(open.counts.open + open.counts.stale + open.counts.closed, threads.length, slug);
    const overview = await read("overview");
    assert.equal(cappedOverview(overview).threads_open, open.counts.open, slug + ": the badge, the heading and the Open chip agree");
    const live = suggestionList(await read("suggestions"), ask("")).body;
    assert.equal(live.live + live.finished, (await read("suggestions")).length, slug);
  }
});
