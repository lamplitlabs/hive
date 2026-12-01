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
