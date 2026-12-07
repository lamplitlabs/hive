import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { readFile, stat } from "node:fs/promises";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import test from "node:test";

// A session's question can show a picture per choice (crates/hive-harness:
// the `question` tool's `pictures`, files of the session's artifacts). The
// mock keeps one session waiting on such a question, so the card with the
// takes side by side can be looked at offline, and answers POST
// chat/<id>/answer the way the hub does: the card goes, the transcript keeps
// the question and the pick.
const here = dirname(fileURLToPath(import.meta.url));
const SHOWN = "chat-20261018T103000-a11ce5";
const WORDED = "chat-20261018T101000-d4e5f6";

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
const post = (url, body) => fetch(url, { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify(body) });

test("the fixture's question names one picture per choice, each a file of the session's artifacts", async () => {
  const d = JSON.parse(await readFile(join(here, "api", "chat", SHOWN + ".json"), "utf8"));
  const q = d.live.pending;
  assert.equal(q.kind, "question");
  assert.equal(q.pictures.length, q.choices.length, "one picture per choice, in the choices' order");
  assert.equal(q.recommended, q.choices[0], "the hub sends the recommended choice first");
  for (const name of q.pictures) {
    assert.match(name, /^[^/\\]+\.(png|jpe?g|webp)$/i);
    assert.ok((await stat(join(here, "api", "chat", SHOWN, "artifacts", name))).size > 0, name);
    assert.ok(d.artifacts.some((a) => a.name === name), name + " is listed among the artifacts");
  }
  // The transcript row carries what the card does, so the answered question still shows its takes.
  const row = d.messages.at(-1);
  assert.deepEqual([row.role, row.content, row.extra.choices, row.extra.pictures], ["question", q.question, q.choices, q.pictures]);
});

test("the mock serves the takes and answers the question with one pick", async () => {
  await withMock(async (api) => {
    const before = await (await fetch(api + "chat/" + SHOWN)).json();
    const q = before.live.pending;
    assert.equal(before.live.status, "waiting");
    for (const name of q.pictures) {
      const r = await fetch(api + "chat/" + SHOWN + "/artifacts/" + encodeURIComponent(name));
      assert.equal(r.status, 200, name);
      assert.match(r.headers.get("content-type") ?? "", /^image\//, name);
    }
    assert.equal((await post(api + "chat/" + SHOWN + "/answer", { text: "  " })).status, 400, "an answer has words");
    assert.equal((await post(api + "chat/chat-nope/answer", { text: "x" })).status, 404);

    const r = await post(api + "chat/" + SHOWN + "/answer", { text: q.choices[1] });
    assert.equal(r.status, 200);
    const said = await r.json();
    assert.equal(said.conversation.status, "idle");
    assert.equal(said.conversation.live.pending, null, "the card is gone");

    const after = await (await fetch(api + "chat/" + SHOWN)).json();
    assert.equal(after.live.pending, null);
    assert.deepEqual(
      after.messages.slice(-2).map((m) => [m.role, m.content]),
      [
        ["question", q.question],
        ["answer", q.choices[1]],
      ],
      "the transcript keeps the question and the pick",
    );
    assert.deepEqual(after.messages.at(-2).extra.pictures, q.pictures, "and the pictures it showed");
    assert.equal((await post(api + "chat/" + SHOWN + "/answer", { text: q.choices[0] })).status, 409, "nothing waits any more");

    // A question asked in words is answered the same way, and has no pictures.
    const worded = await (await fetch(api + "chat/" + WORDED)).json();
    assert.equal(worded.live.pending.pictures, undefined);
    assert.equal((await post(api + "chat/" + WORDED + "/answer", { text: worded.live.pending.choices[0] })).status, 200);
    const listed = (await (await fetch(api + "chat")).json()).conversations.find((c) => c.id === WORDED);
    assert.deepEqual([listed.status, listed.live.pending], ["idle", null], "the list no longer says it asks you");
  });
});
