import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import test from "node:test";
import { splitSession, withSplitNotes } from "./split.mjs";

// The mock splits a session the way the hub's POST /chat with `split_from`
// does, so the console's Split button can be walked end to end without a
// hub: the new session is at the top level, opens with a note that names
// where it came from, and the first session keeps a line that opens it.
const here = dirname(fileURLToPath(import.meta.url));
const SOURCE = "chat-20261018T091500-a1b2c3";

async function withMock(fn, extra = {}) {
  const port = 20000 + Math.floor(Math.random() * 20000);
  const child = spawn(process.execPath, [join(here, "server.mjs")], {
    env: { ...process.env, HIVE_HUB_PORT: String(port), MOCK_DELAY_MS: "0", MOCK_JOIN: "off", ...extra },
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

const post = (api, body) => fetch(api + "chat", { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify(body) });

test("a split starts a top-level session that opens with where it came from", async () => {
  await withMock(async (api) => {
    const before = await (await fetch(api + "chat/" + SOURCE + "?since=0")).json();
    const said = before.messages.filter((m) => ["user", "assistant", "question", "answer"].includes(m.role)).length;
    assert.ok(said >= 2, "the source has a conversation to carry");

    const r = await post(api, { split_from: SOURCE, text: "Try the same toggle as a segmented control.", model: "ignored-model", auto_approve: false });
    assert.equal(r.status, 201);
    const { conversation: c } = await r.json();
    assert.notEqual(c.id, SOURCE);
    assert.equal(c.parent, "", "a split is not a sub-session");
    assert.equal(c.title, "Try the same toggle as a segmented control.");
    assert.equal(c.project, before.conversation.project, "it keeps the source's project when none is named");
    assert.equal(c.model, before.conversation.model, "its model is the source's, not the request's");
    assert.equal(c.auto_approve, before.conversation.auto_approve);
    assert.notEqual(c.branch, before.conversation.branch, "it works on a branch of its own");

    const d = await (await fetch(api + "chat/" + c.id + "?since=0")).json();
    assert.deepEqual(d.messages.map((m) => m.role), ["note", "user"]);
    assert.equal(d.messages[0].content, "Split from: " + before.conversation.title);
    assert.deepEqual(d.messages[0].extra, { split_from: SOURCE, title: before.conversation.title, upto: before.messages.at(-1).n, messages: said });
    assert.equal(d.messages[1].content, "Try the same toggle as a segmented control.");

    const after = await (await fetch(api + "chat/" + SOURCE + "?since=0")).json();
    assert.equal(after.messages.length, before.messages.length + 1);
    const left = after.messages.at(-1);
    assert.equal(left.role, "note");
    assert.equal(left.content, "Split off a new session: " + c.title);
    assert.deepEqual(left.extra, { split: c.id, title: c.title });
    assert.equal(left.n, before.messages.at(-1).n + 1);

    const list = await (await fetch(api + "chat")).json();
    assert.equal(list.conversations[0].id, c.id, "the new session leads the list");

    // A second split, into another project and up to the first reply only.
    const upto = before.messages.find((m) => m.role === "assistant").n;
    const r2 = await post(api, { split_from: SOURCE, upto, project: "demo-lib", title: "In the library", text: "Do the same there." });
    assert.equal(r2.status, 201);
    const second = (await r2.json()).conversation;
    assert.equal(second.project, "demo-lib");
    assert.equal(second.title, "In the library");
    const d2 = await (await fetch(api + "chat/" + second.id + "?since=0")).json();
    assert.equal(d2.messages[0].extra.upto, upto);
    assert.equal(d2.messages[0].extra.messages, before.messages.filter((m) => m.n <= upto && ["user", "assistant"].includes(m.role)).length);
    const twice = await (await fetch(api + "chat/" + SOURCE + "?since=0")).json();
    assert.deepEqual(twice.messages.slice(-2).map((m) => m.extra.split), [c.id, second.id]);

    // A split of a split: the note goes into the session this run holds.
    const r3 = await post(api, { split_from: c.id, text: "And once more." });
    assert.equal(r3.status, 201);
    const third = (await r3.json()).conversation;
    const held = await (await fetch(api + "chat/" + c.id + "?since=0")).json();
    assert.equal(held.messages.at(-1).extra.split, third.id);
  });
});

test("what a split refuses, in the hub's words", async () => {
  await withMock(async (api) => {
    const count = async () => (await (await fetch(api + "chat")).json()).conversations.length;
    const before = await count();
    const refused = async (body, status, what) => {
      const r = await post(api, body);
      assert.equal(r.status, status, JSON.stringify(body));
      assert.match((await r.json()).error, what);
    };
    await refused({ split_from: SOURCE, text: "  " }, 400, /Empty message/);
    await refused({ split_from: SOURCE, parent: SOURCE, text: "x" }, 400, /A split session is not a sub-session/);
    await refused({ split_from: SOURCE, upto: 99, text: "x" }, 400, /That message is not in the session/);
    for (const upto of [-1, "2", 1.5]) await refused({ split_from: SOURCE, upto, text: "x" }, 400, /Invalid upto/);
    await refused({ split_from: "chat-missing", text: "x" }, 409, /no such session: chat-missing/);
    await refused({ split_from: SOURCE, project: "nowhere", text: "x" }, 409, /no such project: nowhere/);
    assert.equal(await count(), before, "nothing was started");
  });
});

test("a Work session splits into a Work session, in the same picked folder", () => {
  const source = {
    conversation: { id: "chat-w", title: "Sort the invoices", project: "", mode: "work", folder: "/Users/sam/Invoices", work_project: "WP-001", model: "m1", reasoning: "high", auto_approve: false, lockdown: true },
    messages: [
      { n: 1, role: "user", content: "Sort them by month", extra: {} },
      { n: 2, role: "note", content: "Kept the originals", extra: { originals: "kept" } },
      { n: 3, role: "assistant", content: "Sorted.", extra: {} },
    ],
  };
  const r = splitSession({ source, sourceId: "chat-w", id: "chat-new", at: "2026-10-18T10:20:00Z", text: "Now by customer.", body: {} });
  const c = r.started.conversation;
  assert.equal(c.mode, "work");
  assert.equal(c.project, "");
  assert.equal(c.folder, "/Users/sam/Invoices");
  assert.equal(c.work_project, "WP-001");
  assert.equal(c.branch, "");
  assert.deepEqual([c.model, c.reasoning, c.auto_approve, c.lockdown], ["m1", "high", false, true]);
  assert.equal(r.started.messages[0].extra.messages, 2, "the note is not carried");
  assert.equal(r.started.files.own, false);
  assert.deepEqual(r.note.extra, { split: "chat-new", title: "Now by customer." });

  const own = splitSession({ source: { ...source, conversation: { ...source.conversation, folder: "" } }, sourceId: "chat-w", id: "chat-own", at: "2026-10-18T10:20:00Z", text: "x", body: {} });
  assert.equal(own.started.conversation.folder, "", "a source with a folder of its own gives the new one its own");
  assert.equal(own.started.files.own, true);

  const refused = splitSession({ source, sourceId: "chat-w", id: "x", at: "t", text: "x", body: { project: "demo-app" } });
  assert.deepEqual(refused.slice(0, 2), [400, "A work session has no project"]);

  assert.deepEqual(withSplitNotes([{ n: 4 }], [{ role: "note" }, { role: "note" }]).map((m) => m.n), [4, 5, 6]);
  assert.deepEqual(withSplitNotes([{ n: 4 }], undefined), [{ n: 4 }]);
});
