import assert from "node:assert/strict";
import { test } from "node:test";
import { ApiError, api, apiConditional, chatAttachments, isChatImage, settle, tagToSend, writeHeaders } from "./api.ts";

function fakeFetch(status, body) {
  return async () =>
    new Response(body, {
      status,
      headers: { "Content-Type": "application/json" },
    });
}

test("api surfaces a 200 with a non-JSON body as an ApiError instead of data", async () => {
  const saved = globalThis.fetch;
  globalThis.fetch = fakeFetch(200, "<html>proxy down</html>");
  try {
    await assert.rejects(api("org"), (e) => {
      assert.ok(e instanceof ApiError);
      assert.equal(e.status, 200);
      assert.equal(e.message, "unreadable response");
      assert.match(e.why, /HTTP 200/);
      assert.match(e.why, /not JSON/);
      assert.ok(e.fix.length > 0);
      return true;
    });
  } finally {
    globalThis.fetch = saved;
  }
});

test("api keeps the status and explains a failed reply whose body is not JSON", async () => {
  const saved = globalThis.fetch;
  globalThis.fetch = fakeFetch(502, "Bad Gateway");
  try {
    await assert.rejects(api("org"), (e) => {
      assert.ok(e instanceof ApiError);
      assert.equal(e.status, 502);
      assert.equal(e.message, "HTTP 502");
      assert.match(e.why, /not JSON/);
      return true;
    });
  } finally {
    globalThis.fetch = saved;
  }
});

test("api still returns parsed JSON on success", async () => {
  const saved = globalThis.fetch;
  globalThis.fetch = fakeFetch(200, JSON.stringify({ ok: true }));
  try {
    assert.deepEqual(await api("org"), { ok: true });
  } finally {
    globalThis.fetch = saved;
  }
});

test("isChatImage names the files that render as thumbnails in the thread", () => {
  // A pasted screenshot and the formats the hub serves as image/*.
  for (const name of ["shot.png", "photo.jpg", "photo.jpeg", "anim.gif", "pic.webp", "scan.bmp", "icon.svg", "SHOT.PNG"]) {
    assert.equal(isChatImage({ name, size: 1, modified: "" }), true, name);
  }
  // Anything else stays a download chip: notes, archives, and a file with no extension.
  for (const name of ["notes.md", "code.ts", "archive.zip", "README", ".png"]) {
    assert.equal(isChatImage({ name, size: 1, modified: "" }), false, name);
  }
});

test("chatAttachments keeps only well-formed entries from a message's extras", () => {
  assert.deepEqual(chatAttachments({ id: "m1", role: "user", content: "", at: "", extra: undefined }), []);
  const good = { name: "shot.png", size: 4, modified: "2026-10-25T00:00:00Z" };
  const list = chatAttachments({ id: "m1", role: "user", content: "", at: "", extra: { attachments: [good, { size: 4 }, "nope", null] } });
  assert.deepEqual(list, [good]);
});

// TASK-210: the task screen's poll names the version it holds and keeps it
// when the hub answers 304.
test("apiConditional sends the held tag and reads a 304 as unchanged", async () => {
  const saved = globalThis.fetch;
  const seen = [];
  globalThis.fetch = async (href, init) => {
    const tag = new Headers(init?.headers).get("If-None-Match") ?? "";
    seen.push({ href, tag });
    if (tag === '"v1"') return new Response(null, { status: 304, headers: { ETag: '"v1"' } });
    return new Response(JSON.stringify({ task: { id: "TASK-1", title: "Impressum" } }), {
      status: 200,
      headers: { "Content-Type": "application/json", ETag: '"v1"' },
    });
  };
  try {
    const first = await apiConditional("tasks/TASK-1");
    assert.equal(first.same, false);
    assert.equal(first.tag, '"v1"');
    assert.equal(first.data.task.title, "Impressum");
    assert.equal(seen[0].tag, "", "the first load asks for the whole reply");

    const again = await apiConditional("tasks/TASK-1", first.tag);
    assert.deepEqual(again, { same: true, tag: '"v1"' });
    assert.equal(seen[1].href, "/api/v1/tasks/TASK-1");
    assert.equal(seen[1].tag, '"v1"');
  } finally {
    globalThis.fetch = saved;
  }
});

test("apiConditional takes a changed reply and its new tag; an untagged route stays plain", async () => {
  const saved = globalThis.fetch;
  globalThis.fetch = async () =>
    new Response(JSON.stringify({ n: 2 }), {
      status: 200,
      headers: { "Content-Type": "application/json", ETag: '"v2"' },
    });
  try {
    assert.deepEqual(await apiConditional("tasks/TASK-1", '"v1"'), { same: false, tag: '"v2"', data: { n: 2 } });
  } finally {
    globalThis.fetch = saved;
  }
  globalThis.fetch = async () => new Response(JSON.stringify({ n: 3 }), { status: 200 });
  try {
    assert.deepEqual(await apiConditional("org"), { same: false, tag: "", data: { n: 3 } });
  } finally {
    globalThis.fetch = saved;
  }
});

test("apiConditional still throws the hub's error on a failed poll", async () => {
  const saved = globalThis.fetch;
  globalThis.fetch = fakeFetch(400, JSON.stringify({ error: "No task TASK-9" }));
  try {
    await assert.rejects(apiConditional("tasks/TASK-9", '"v1"'), (e) => e instanceof ApiError && e.status === 400);
  } finally {
    globalThis.fetch = saved;
  }
});

test("settle keeps the very same data on 304 and takes new data on 200", () => {
  const held = { data: { task: { id: "TASK-1" } }, tag: '"v1"' };
  assert.equal(tagToSend(held), '"v1"');
  const kept = settle(held, { same: true, tag: '"v1"' });
  assert.equal(kept.data, held.data, "same object: nothing re-renders for an unchanged poll");
  assert.equal(kept.tag, '"v1"');
  const next = settle(held, { same: false, tag: '"v2"', data: { task: { id: "TASK-1", title: "new" } } });
  assert.equal(next.data.task.title, "new");
  assert.equal(next.tag, '"v2"');
  // An empty cache never asks "changed since?", and a stray 304 leaves it empty.
  assert.equal(tagToSend({ data: undefined, tag: '"v1"' }), "");
  assert.deepEqual(settle({ data: undefined, tag: "" }, { same: true, tag: '"v1"' }), { data: undefined, tag: "" });
});

test("a write states its intent in a header where the hub asks for one", () => {
  const json = { "Content-Type": "application/json" };
  assert.deepEqual(writeHeaders("chat/c1/message"), json);
  assert.deepEqual(writeHeaders("settings/board.model"), { ...json, "X-Hive-Settings": "yes" });
  assert.deepEqual(writeHeaders("computer/setup"), { ...json, "X-Hive-Computer": "yes" });
  // The shared terminal: every write to it, and nothing else of a session.
  for (const action of ["open", "input", "resize", "close"])
    assert.deepEqual(writeHeaders("chat/c1/terminal/" + action), { ...json, "X-Hive-Terminal": "yes" }, action);
  // The shared browser: the same for every write to it.
  for (const action of ["open", "nav", "input", "select", "resize", "dialog", "tab", "probe", "pick", "close"])
    assert.deepEqual(writeHeaders("chat/c1/browser/" + action), { ...json, "X-Hive-Browser": "yes" }, action);
  assert.deepEqual(writeHeaders("chat/browser/message"), json, "a session named browser is a session");
  assert.deepEqual(writeHeaders("chat/c1/step"), json);
  assert.deepEqual(writeHeaders("chat/terminal/message"), json, "a session named terminal is a session");
});
