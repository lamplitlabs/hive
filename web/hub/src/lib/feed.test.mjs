import assert from "node:assert/strict";
import { test } from "node:test";
import { addListPage, appendSince, closedLeft, fromLatest, keepNamed, keptScrollTop, mergeLatest, noPages, pageOf, prependEarlier, sinceOf, unionById, withParam } from "./feed.ts";

const id = (r) => r.id;
const rows = (from, to) => Array.from({ length: to - from }, (_, i) => ({ id: "m" + String(from + i).padStart(3, "0"), n: from + i }));
const ids = (f) => f.rows.map(id);

// What the hub would answer for a 250-row history: the latest `limit`
// rows in reading order, `before` the page before a row, `since` the rest.
function hub(all, { limit = 100, before = "", since = "" } = {}) {
  if (since) {
    const at = all.findIndex((r) => r.id === since);
    if (at < 0) return { messages: all.slice(-limit), has_more: all.length > limit, next_before: all.length > limit ? all[all.length - limit].id : null, reset: true };
    return { messages: all.slice(at + 1), has_more: false, next_before: null };
  }
  const end = before ? all.findIndex((r) => r.id === before) : all.length;
  const start = Math.max(0, end - limit);
  const more = start > 0;
  return { messages: all.slice(start, end), lead_work: { state: "idle" }, has_more: more, next_before: more ? all[start].id : null };
}

test("pageOf reads the rows, the cursor and the rest of the answer", () => {
  const p = pageOf({ messages: rows(0, 2), lead_work: { state: "running" }, has_more: true, next_before: "m000" }, "messages");
  assert.deepEqual(p.rows.map(id), ["m000", "m001"]);
  assert.deepEqual(p.meta, { lead_work: { state: "running" }, has_more: true, next_before: "m000" });
  assert.equal(p.hasMore, true);
  assert.equal(p.nextBefore, "m000");
  assert.equal(p.reset, false);
  const old = pageOf({ messages: rows(0, 1), next_before: null }, "messages");
  assert.equal(old.hasMore, false, "an older hub without has_more holds the whole list");
  assert.equal(old.nextBefore, "");
  assert.deepEqual(pageOf(undefined, "posts").rows, []);
});

test("the latest page, then Show earlier to the start, holds every row once in reading order", () => {
  const all = rows(0, 250);
  let f = fromLatest(pageOf(hub(all), "messages"));
  assert.deepEqual(ids(f), all.slice(150).map(id));
  assert.equal(f.hasMore, true);
  let pages = 1;
  while (f.hasMore) {
    f = prependEarlier(f, pageOf(hub(all, { before: f.nextBefore }), "messages"), id);
    pages++;
  }
  assert.equal(pages, 3);
  assert.deepEqual(ids(f), all.map(id));
  assert.equal(f.nextBefore, "");
  // A page that overlaps what is held does not repeat it.
  const again = prependEarlier(f, { rows: rows(0, 5), meta: {}, hasMore: false, nextBefore: "", reset: false }, id);
  assert.equal(again.rows.length, 250);
});

test("a poll asks since the newest row and appends only what is new", () => {
  let all = rows(0, 250);
  let f = fromLatest(pageOf(hub(all), "messages"));
  f = prependEarlier(f, pageOf(hub(all, { before: f.nextBefore }), "messages"), id);
  assert.equal(sinceOf(f, id), "m249");
  assert.equal(sinceOf(undefined, id), "");
  all = rows(0, 253);
  const page = pageOf(hub(all, { since: sinceOf(f, id) }), "messages");
  assert.deepEqual(page.rows.map(id), ["m250", "m251", "m252"]);
  f = appendSince(f, page, id);
  assert.equal(f.rows.length, 203, "the earlier page stays");
  assert.deepEqual(ids(f).slice(-3), ["m250", "m251", "m252"]);
  assert.equal(f.hasMore, true, "a since answer leaves the cursor alone");
  assert.equal(f.nextBefore, "m050");
  // Nothing new: same rows, fresh meta.
  const quiet = appendSince(f, { rows: [], meta: { lead_work: { state: "running" } }, hasMore: false, nextBefore: "", reset: false }, id);
  assert.equal(quiet.rows, f.rows);
  assert.deepEqual(quiet.meta, { lead_work: { state: "running" } });
});

test("a since answer replaces a line that changed where it stands and keeps out rows of unloaded pages", () => {
  const held = fromLatest({ rows: [{ id: "a", at: "2" }, { id: "job", at: "3", status: "running" }, { id: "c", at: "4" }], meta: {}, hasMore: true, nextBefore: "a", reset: false });
  const older = (r, first) => r.at < first.at;
  const f = appendSince(held, { rows: [{ id: "early", at: "1", status: "running" }, { id: "job", at: "3", status: "done" }, { id: "d", at: "5" }], meta: {}, hasMore: false, nextBefore: "", reset: false }, id, older);
  assert.deepEqual(ids(f), ["a", "job", "c", "d"]);
  assert.equal(f.rows[1].status, "done");
  // Once the whole history is held, nothing is older than an unloaded page.
  const whole = appendSince({ ...held, hasMore: false }, { rows: [{ id: "early", at: "1" }], meta: {}, hasMore: false, nextBefore: "", reset: false }, id, older);
  assert.deepEqual(ids(whole), ["a", "job", "c", "early"]);
});

test("a reset answer (the anchor is gone) starts over from the latest page", () => {
  const held = fromLatest({ rows: rows(0, 3), meta: {}, hasMore: false, nextBefore: "", reset: false });
  const f = appendSince(held, { rows: rows(7, 9), meta: { total: 9 }, hasMore: true, nextBefore: "m007", reset: true }, id);
  assert.deepEqual(ids(f), ["m007", "m008"]);
  assert.equal(f.nextBefore, "m007");
});

test("a route without since merges the latest page and keeps the earlier pages above it", () => {
  const all = rows(0, 120);
  const latest = (a) => pageOf({ posts: a.slice(-50), has_more: a.length > 50, next_before: a[a.length - 50].id }, "posts");
  let f = fromLatest(latest(all));
  f = prependEarlier(f, pageOf({ posts: all.slice(20, 70), has_more: true, next_before: "m020" }, "posts"), id);
  assert.equal(f.rows.length, 100);
  const grown = rows(0, 122);
  f = mergeLatest(f, latest(grown), id);
  assert.deepEqual(ids(f), grown.slice(20).map(id));
  assert.equal(f.nextBefore, "m020", "the cursor of the earlier pages stays");
  // More came than one page holds: start over from the latest page.
  const far = rows(0, 400);
  const over = mergeLatest(f, latest(far), id);
  assert.deepEqual(ids(over), far.slice(-50).map(id));
  // A short thread is its page.
  const short = mergeLatest(f, pageOf({ posts: rows(0, 3), has_more: false }, "posts"), id);
  assert.deepEqual(ids(short), ["m000", "m001", "m002"]);
});

test("withParam adds one query parameter, encoded", () => {
  assert.equal(withParam("messages?project=demo", "since", "MSG-1"), "messages?project=demo&since=MSG-1");
  assert.equal(withParam("projects/demo/threads/runner%2Fcompute", "before", "2026-11-30T09:00:00Z~p 1"), "projects/demo/threads/runner%2Fcompute?before=2026-11-30T09%3A00%3A00Z~p%201");
});

test("keptScrollTop moves the offset by the height added above", () => {
  assert.equal(keptScrollTop(0, 2000, 3500), 1500);
  assert.equal(keptScrollTop(40, 2000, 2000), 40);
  assert.equal(keptScrollTop(0, 2000, 1500), 0);
});

test("unionById keeps the fresh rows and adds each paged row once", () => {
  const fresh = [{ id: "open-old", v: 2 }, { id: "c1", v: 2 }];
  const pages = [{ id: "c1", v: 1 }, { id: "c2" }, { id: "c3" }, { id: "c2" }];
  assert.deepEqual(unionById(fresh, pages, id), [{ id: "open-old", v: 2 }, { id: "c1", v: 2 }, { id: "c2" }, { id: "c3" }]);
});

test("the Sessions list adds older pages under its default answer, each row once", () => {
  let held = noPages();
  assert.equal(held.loaded, false);
  held = addListPage(held, { conversations: [{ id: "c1" }, { id: "c2" }], tasks: [{ id: "TASK-1" }], has_more: true, next_before: "2026-11-01T00:00:00Z~c2" });
  assert.equal(held.loaded, true);
  assert.equal(held.nextBefore, "2026-11-01T00:00:00Z~c2");
  held = addListPage(held, { conversations: [{ id: "c2" }, { id: "c3" }], tasks: [{ id: "TASK-1" }, { id: "TASK-2" }], has_more: false, next_before: null });
  assert.deepEqual(held.conversations.map((c) => c.id), ["c1", "c2", "c3"]);
  assert.deepEqual(held.tasks.map((t) => t.id), ["TASK-1", "TASK-2"]);
  assert.equal(held.hasMore, false);
  assert.equal(held.nextBefore, "");
  // has_more without a cursor cannot page on.
  assert.equal(addListPage(noPages(), { conversations: [], has_more: true }).hasMore, false);
});

test("closedLeft counts the closed sessions the list does not hold", () => {
  assert.equal(closedLeft(10, [{ status: "closed" }, { status: "idle" }, { status: "closed" }]), 8);
  assert.equal(closedLeft(undefined, [{ status: "closed" }]), 0, "an older hub says nothing");
  assert.equal(closedLeft(1, [{ status: "closed" }, { status: "closed" }]), 0);
});

test("keepNamed holds every task the answers named, the newest copy winning", () => {
  const first = { lead_work: null, tasks: [{ id: "TASK-1", title: "One", status: "open" }] };
  // A poll names only the tasks its new messages are about.
  const poll = { lead_work: { state: "running" }, tasks: [{ id: "TASK-1", title: "One", status: "done" }, { id: "TASK-2", title: "Two", status: "open" }] };
  const kept = keepNamed(first, poll, "tasks");
  assert.deepEqual(kept.lead_work, { state: "running" });
  assert.deepEqual(kept.tasks.map((t) => t.id + ":" + t.status), ["TASK-1:done", "TASK-2:open"]);
  // A quiet poll names nothing and forgets nothing.
  assert.deepEqual(keepNamed(kept, { lead_work: null, tasks: [] }, "tasks").tasks.map((t) => t.id), ["TASK-1", "TASK-2"]);
  // An older hub that names no tasks at all leaves the meta as it came.
  assert.deepEqual(keepNamed({ lead_work: null }, { lead_work: null }, "tasks"), { lead_work: null });
});
