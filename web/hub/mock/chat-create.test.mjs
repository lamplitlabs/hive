import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import test from "node:test";

// The mock starts a conversation the way the hub's POST /chat does, so a
// `npm run dev:mock` run can take a new owner from the new-session box to
// the open session: the answer carries the conversation, the list serves it
// first, and GET chat/<id> opens it with the first message as its transcript.
const here = dirname(fileURLToPath(import.meta.url));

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

test("reusable Work sessions keep independent sandboxed artifacts with only the supplied test data", async () => {
  await withMock(async (api) => {
    const post = (path, body) => fetch(api + path, { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify(body) });
    const get = async (path) => (await fetch(api + path)).json();
    const agents = async () => (await get("chat?mode=work")).conversations.filter((c) => c.reusable_agent);
    const start = async (text) => {
      const { conversation } = await (await post("chat", { mode: "work", text, reusable_agent: true })).json();
      assert.equal(conversation.reusable_agent, true);
      assert.equal(conversation.auto_approve, false);
      const path = `chat/${conversation.id}`;
      assert.deepEqual((await get(path + "/artifacts")).artifacts, []);
      assert.equal((await fetch(api + path + "/artifacts/app.html")).status, 404);
      return path;
    };
    const send = async (path, name, bytes, kept = name) => {
      const r = await fetch(api + path + "/upload?name=" + encodeURIComponent(name), { method: "POST", body: bytes });
      const { attachment } = await r.json();
      assert.equal(attachment.name, kept);
      assert.equal((await post(path + "/message", { attachments: [attachment.name] })).status, 200);
      const detail = await get(path);
      assert.equal(detail.conversation.reusable_agent, true);
      assert.equal(detail.messages.at(-1).extra.attachments[0].name, kept);
      const file = await fetch(api + path + "/attachments/" + encodeURIComponent(kept));
      assert.equal(file.headers.get("content-security-policy"), "default-src 'none'; style-src 'unsafe-inline'");
      assert.equal(await file.text(), bytes);
    };
    const check = async (path, expected) => {
      const { artifacts } = await get(path + "/artifacts");
      assert.deepEqual(artifacts, (await get(path)).artifacts);
      assert.deepEqual(artifacts.map((a) => a.name), ["app.html"]);
      const page = await fetch(api + path + "/artifacts/app.html");
      assert.equal(page.headers.get("content-security-policy"), "sandbox allow-scripts");
      assert.equal(page.headers.get("x-frame-options"), "SAMEORIGIN");
      assert.equal(page.headers.get("cache-control"), "no-store");
      const html = await page.text();
      assert.equal(Buffer.byteLength(html), artifacts[0].size);
      assert.equal(html, `<!doctype html><meta charset="utf-8"><title>Test data</title><pre>Test data\n${expected}</pre>`);
      return artifacts[0].modified;
    };

    assert.deepEqual(await agents(), []);
    const a = await start("Sort <α> & β\nAscending");
    const b = await start("Find duplicates");
    assert.deepEqual((await agents()).map((c) => `chat/${c.id}`).sort(), [a, b].sort());
    await send(a, "one.txt", "private A");
    const firstA = await check(a, "Sort &lt;α&gt; &amp; β\nAscending\none.txt");
    assert.equal((await post(b + "/message", { attachments: ["one.txt"] })).status, 400);
    assert.equal((await fetch(api + b + "/attachments/one.txt")).status, 404);
    await send(b, "one.txt", "private B");
    const firstB = await check(b, "Find duplicates\none.txt");
    await send(a, "<notes>&.txt", "private C");
    const finalA = "Sort &lt;α&gt; &amp; β\nAscending\none.txt\n&lt;notes&gt;&amp;.txt";
    const secondA = await check(a, finalA);
    assert.notEqual(secondA, firstA);
    assert.equal(await check(b, "Find duplicates\none.txt"), firstB);
    await send(b, "one.txt", "private D", "one-2.txt");
    assert.notEqual(await check(b, "Find duplicates\none.txt\none-2.txt"), firstB);
    assert.equal(await check(a, finalA), secondA);
    assert.equal(await (await fetch(api + a + "/attachments/one.txt")).text(), "private A");
  });
});

test("POST chat starts a conversation the list and GET chat/<id> serve", async () => {
  await withMock(async (api) => {
    const empty = await fetch(api + "chat", { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ text: "  " }) });
    assert.equal(empty.status, 400, "an empty message is refused");

    const r = await fetch(api + "chat", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ text: "Read the latest failing check and fix it.\nThen tell me.", project: "", auto_approve: true, lockdown: false }),
    });
    assert.equal(r.status, 201);
    const { conversation: c } = await r.json();
    assert.match(c.id, /^chat-\d{8}T\d{6}-[0-9a-f]{6}$/);
    assert.equal(c.title, "Read the latest failing check and fix it.");
    assert.equal(c.status, "idle");

    const list = await (await fetch(api + "chat")).json();
    assert.equal(list.conversations[0].id, c.id, "the new conversation leads the list");

    const d = await (await fetch(api + "chat/" + c.id + "?since=0")).json();
    assert.equal(d.conversation.id, c.id);
    assert.equal(d.messages.length, 1);
    assert.equal(d.messages[0].role, "user");
    assert.match(d.messages[0].content, /^Read the latest failing check/);
  });
});

// MOCK_FRESH=1 serves a brand-new machine: no projects, no sessions, nothing
// waiting, the provider signed out; what the run does shows up as usual.
test("MOCK_FRESH starts empty and keeps what the run adds", async () => {
  await withMock(
    async (api) => {
      const org = await (await fetch(api + "org")).json();
      assert.equal(org.projects.length, 0, "no projects");
      assert.equal(org.commons, null, "no shared board");
      const harness = await (await fetch(api + "harness")).json();
      assert.equal(harness.provider.login.logged_in, false, "provider signed out");
      const chat = await (await fetch(api + "chat")).json();
      assert.equal(chat.conversations.length + chat.tasks.length, 0, "no sessions");
      assert.equal(chat.done_total, 0, "no closed sessions either: Get started reads the first work as not done");
      const tasks = await (await fetch(api + "tasks")).json();
      assert.equal(tasks.tasks.length, 0, "no tasks");
      assert.ok(Object.values(tasks.counts).every((n) => n === 0), "no task in any status");
      const compute = await (await fetch(api + "compute")).json();
      assert.equal(compute.executors.length, 0, "no other machine");
      const sug = await (await fetch(api + "tasks/suggested?status=owner")).json();
      assert.ok(Object.values(sug).every((v) => !Array.isArray(v) || v.length === 0), "no suggestions waiting");

      const r = await fetch(api + "chat", { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ text: "Write a README" }) });
      const { conversation: c } = await r.json();
      const after = await (await fetch(api + "chat")).json();
      assert.deepEqual(after.conversations.map((x) => x.id), [c.id], "the session started in the run is listed");

      // The setup's last step: the runner is off until Hive is installed as a service, on afterwards.
      const before = await (await fetch(api + "runner")).json();
      assert.equal(before.daemon.state, "never started");
      await fetch(api + "service", { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ dry_run: false }) });
      const service = await (await fetch(api + "service")).json();
      assert.ok(service.service.units.every((u) => u.present && u.loaded), "both services loaded");
      const on = await (await fetch(api + "runner")).json();
      assert.equal(on.daemon.state, "alive", "a loaded service's runner is on");
    },
    { MOCK_FRESH: "1" },
  );
});

// MOCK_READY=1 is the machine of an owner who finished the setup: Hive is a
// background service, the runner is on and the sign-in is good, so Get
// started reads as done.
test("MOCK_READY starts with the services loaded, the runner on and the provider signed in", async () => {
  await withMock(
    async (api) => {
      const service = await (await fetch(api + "service")).json();
      assert.equal(service.service.installed, true);
      assert.ok(service.service.units.every((u) => u.present && u.loaded));
      const runner = await (await fetch(api + "runner")).json();
      assert.equal(runner.daemon.state, "alive");
      const harness = await (await fetch(api + "harness")).json();
      assert.equal(harness.provider.login.logged_in, true);
      assert.ok(Date.parse(harness.provider.login.expires_at) > Date.now(), "the sign-in has not lapsed");
      const chat = await (await fetch(api + "chat")).json();
      assert.ok(chat.conversations.length > 0, "the fixtures' sessions are there");
    },
    { MOCK_READY: "1" },
  );
});
