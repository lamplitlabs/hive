import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { test } from "node:test";
import { chatList, keepSince, pageMessages, pageThread, windowActivity } from "./feeds.mjs";

// The mock pages the long feeds the way the hub does (TASK-206): the
// latest part in reading order, `before` walks back through every row once,
// `since` answers only what is new.
const q = (s = "") => new URLSearchParams(s);
const ids = (rows) => rows.map((r) => r.id);
const msgs = (n) => Array.from({ length: n }, (_, i) => ({ id: "MSG-" + String(i).padStart(4, "0"), body: "m" + i }));

// Walk a feed back to its start with `next(cursor)`; every row once.
function walk(first, key, next) {
  let got = ids(first[key]);
  let cursor = first.has_more ? first.next_before : null;
  let pages = 1;
  while (cursor) {
    const page = next(cursor);
    got = [...ids(page[key]), ...got];
    cursor = page.has_more ? page.next_before : null;
    pages++;
  }
  return { got, pages };
}

test("messages: the latest 100 in reading order, before walks back once, since appends", () => {
  const all = msgs(250);
  const first = pageMessages(all, q()).body;
  assert.deepEqual(ids(first.messages), ids(all.slice(150)));
  assert.equal(first.has_more, true);
  assert.equal(first.next_before, "MSG-0150");
  const { got, pages } = walk(first, "messages", (c) => pageMessages(all, q("before=" + c)).body);
  assert.equal(pages, 3);
  assert.deepEqual(got, ids(all));
  const since = pageMessages(all, q("since=MSG-0247")).body;
  assert.deepEqual(ids(since.messages), ["MSG-0248", "MSG-0249"]);
  assert.equal(since.has_more, false);
  assert.deepEqual(pageMessages(all, q("since=MSG-0249")).body.messages, []);
  assert.equal(pageMessages(all, q("limit=0")).body.messages.length, 250);
  assert.equal(pageMessages(all, q("limit=1001")).status, 400);
  assert.equal(pageMessages(all, q("limit=x")).status, 400);
});

test("thread: the latest 50 posts, before=<date>~<id> walks back once even through one date", () => {
  const posts = Array.from({ length: 120 }, (_, i) => ({ id: "p" + String(i).padStart(3, "0"), date: "2026-09-06T08:" + String(Math.floor(i / 2) % 60).padStart(2, "0") + ":00Z" }));
  const detail = { thread: { key: "runner/compute", posts: 120 }, posts: [...posts].reverse() };
  const first = pageThread(detail, q()).body;
  assert.deepEqual(ids(first.posts), ids(posts.slice(70)));
  assert.equal(first.thread.posts, 120, "the thread row still counts every post");
  assert.equal(first.next_before, posts[70].date + "~p070");
  const { got, pages } = walk(first, "posts", (c) => pageThread(detail, q("before=" + encodeURIComponent(c))).body);
  assert.equal(pages, 3);
  assert.deepEqual(got, ids(posts));
  assert.equal(pageThread(detail, q("limit=0")).body.posts.length, 120);
});

test("activity: the latest 400 lines, before walks back, since keeps the lines that can change", () => {
  const items = Array.from({ length: 900 }, (_, i) => ({ id: "l" + i, kind: "message", at: String(i).padStart(4, "0") }));
  items[3] = { id: "job:add:J1", kind: "job", status: "running", at: "0003" };
  items[5] = { id: "quiet:S1:1", kind: "quiet", run_id: "RUN-1", at: "0005" };
  items[7] = { id: "job:add:J2", kind: "job", status: "done", at: "0007" };
  const feed = { task_id: "TASK-1", items, runs: [{ id: "RUN-1", status: "running" }], total: 900, has_more: false, running: true, now: "x" };
  const first = windowActivity(feed, q()).body;
  assert.equal(first.items.length, 400);
  assert.equal(first.items[0].id, "l500");
  assert.equal(first.next_before, "l500");
  assert.equal("reset" in first, false);
  const { got } = walk(first, "items", (c) => windowActivity(feed, q("before=" + c)).body);
  assert.deepEqual(got, ids(items));
  const since = windowActivity(feed, q("since=l898")).body;
  assert.deepEqual(ids(since.items), ["job:add:J1", "quiet:S1:1", "l899"]);
  const gone = windowActivity(feed, q("since=nope")).body;
  assert.equal(gone.reset, true);
  assert.equal(gone.items.length, 400);
  assert.equal(windowActivity(feed, q("limit=0")).body.items.length, 900);
});

test("chat list: open sessions stay whatever their age, closed ones page back once", () => {
  const now = "2026-11-30T12:00:00Z";
  const edge = keepSince(now);
  assert.equal(edge, "2026-11-23T12:00:00Z");
  const conv = [
    { id: "open-old", status: "idle", last_at: "2025-01-01T00:00:00Z" },
    { id: "closed-new", status: "closed", last_at: "2026-11-29T00:00:00Z" },
    { id: "arch", status: "archived", last_at: "2026-11-29T00:00:00Z" },
    ...Array.from({ length: 230 }, (_, i) => ({ id: "c" + String(i).padStart(3, "0"), status: "closed", last_at: "2026-10-" + String(1 + Math.floor(i / 10)).padStart(2, "0") + "T00:00:00Z" })),
  ];
  const tasks = [
    { id: "TASK-1", status: "in_progress", updated_at: "2025-01-01T00:00:00Z" },
    { id: "TASK-2", status: "done", updated_at: "2026-11-29T00:00:00Z" },
    { id: "TASK-3", status: "done", updated_at: "2026-10-02T00:00:00Z" },
  ];
  const list = chatList(conv, tasks, q(), now).body;
  assert.deepEqual(ids(list.conversations), ["closed-new", "open-old"]);
  assert.deepEqual(ids(list.tasks), ["TASK-1", "TASK-2"]);
  assert.equal(list.done_total, 231);
  const first = chatList(conv, tasks, q("closed=1"), now).body;
  assert.equal(first.conversations.length, 50);
  const seen = [];
  const taskSeen = [];
  let page = first;
  for (;;) {
    seen.push(...ids(page.conversations));
    taskSeen.push(...ids(page.tasks));
    if (!page.has_more) break;
    page = chatList(conv, tasks, q("closed=1&before=" + encodeURIComponent(page.next_before)), now).body;
  }
  assert.equal(seen.length, 230, "every closed session older than the list's week once");
  assert.equal(new Set(seen).size, 230);
  assert.ok(!seen.includes("closed-new"), "the pages start under what the list holds");
  assert.deepEqual(taskSeen, ["TASK-3"], "the old finished task comes with its stretch");
  assert.deepEqual(ids(chatList(conv, tasks, q("archived=1"), now).body.conversations), ["arch"]);
  assert.deepEqual(ids(chatList(conv, tasks, q("all=1"), now).body.conversations), ["arch"]);
  assert.equal(chatList(conv, tasks, q("closed=1&limit=x"), now).status, 400);
});

// The routes of the running mock answer with the same shapes.
const here = dirname(fileURLToPath(import.meta.url));
async function withMock(fn) {
  const port = 20000 + Math.floor(Math.random() * 20000);
  const child = spawn(process.execPath, [join(here, "server.mjs")], {
    env: { ...process.env, HIVE_HUB_PORT: String(port), MOCK_DELAY_MS: "0", MOCK_JOIN: "off" },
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

test("the mock's routes page: messages, a thread, the chat list and an activity", async () => {
  await withMock(async (api) => {
    const get = async (p) => {
      const r = await fetch(api + p);
      assert.equal(r.status, 200, p);
      return r.json();
    };
    const m = await get("messages?limit=2");
    assert.equal(m.messages.length, 2);
    assert.equal(m.has_more, true);
    const back = await get("messages?limit=2&before=" + encodeURIComponent(m.next_before));
    assert.ok(back.messages.every((x) => !ids(m.messages).includes(x.id)));
    const last = m.messages[m.messages.length - 1].id;
    assert.deepEqual((await get("messages?since=" + encodeURIComponent(last))).messages, []);
    const t = await get("projects/commons/threads/" + encodeURIComponent("patterns/executor-images"));
    assert.equal(typeof t.has_more, "boolean");
    assert.ok(t.thread && Array.isArray(t.posts));
    const chat = await get("chat");
    assert.equal(typeof chat.done_total, "number");
    const closed = await get("chat?closed=1");
    assert.equal(typeof closed.has_more, "boolean");
    assert.ok(closed.conversations.every((c) => c.status === "closed"));
    const bad = await fetch(api + "messages?limit=x");
    assert.equal(bad.status, 400);
  });
});
