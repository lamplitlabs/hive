import assert from "node:assert/strict";
import { test } from "node:test";
import { EMPTY_LOG, LOG_MAX, addToLog, markRead, readLog, unreadCount, writeLog } from "./notify-log.ts";

const n = (tag) => ({ tag, title: "T " + tag, body: "b", href: "/x" });
const mem = () => {
  const m = new Map();
  return { getItem: (k) => m.get(k) ?? null, setItem: (k, v) => m.set(k, v) };
};

test("a shown notification is kept, newest first, and counts as unread until the bell opens", () => {
  let log = addToLog(EMPTY_LOG, [n("a")], 10);
  log = addToLog(log, [n("b")], 20);
  assert.deepEqual(log.items.map((x) => x.tag), ["b", "a"]);
  assert.equal(unreadCount(log), 2);
  log = markRead(log, 25);
  assert.equal(unreadCount(log), 0);
  log = addToLog(log, [n("c")], 30);
  assert.equal(unreadCount(log), 1);
});

test("the same tag replaces its earlier entry and the log is capped", () => {
  let log = EMPTY_LOG;
  for (let i = 0; i < LOG_MAX + 5; i++) log = addToLog(log, [n("t" + i)], i);
  log = addToLog(log, [n("t" + (LOG_MAX + 4))], 999);
  assert.equal(log.items.length, LOG_MAX);
  assert.equal(log.items.filter((x) => x.tag === "t" + (LOG_MAX + 4)).length, 1);
});

test("the log survives a round trip and a broken value reads as empty", () => {
  const s = mem();
  writeLog(s, addToLog(EMPTY_LOG, [n("a")], 5));
  assert.equal(readLog(s).items[0].title, "T a");
  s.setItem("hive.notify.log", "{oops");
  assert.deepEqual(readLog(s), EMPTY_LOG);
});
