import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { register } from "node:module";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import test from "node:test";

// inbox-state.ts imports without extensions, the way Next resolves them.
register("../src/components/project/tsx-test-loader.mjs", import.meta.url);
const { buildInbox } = await import("../src/components/hive/inbox-state.ts");
const { connectionState } = await import("../src/components/connections/connections-state.ts");

// The mock's one expired sign-in, through its whole life: the card and the
// For you step say it, the mock sign-in mends it, signing out is no expiry.
const here = dirname(fileURLToPath(import.meta.url));
const wait = (ms) => new Promise((ok) => setTimeout(ok, ms));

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

const none = { data: undefined, error: undefined };
const steps = (payload) => buildInbox({ org: none, proposed: none, reg: none, compute: none, runner: none, service: none, settings: none, mcp: { data: payload, error: undefined } }).signIns.map((s) => s.name);

test("stripe's sign-in is expired until the mock signs in again", async () => {
  await withMock(async (api) => {
    const list = async () => (await fetch(api + "mcp")).json();
    const stripeOf = (p) => p.servers.find((s) => s.name === "stripe");

    const before = await list();
    const s = stripeOf(before);
    assert.equal(s.last_check_ok, true, "the old check still says it worked");
    assert.deepEqual([s.sign_in.signed_in, s.sign_in.state], [false, "expired"]);
    const hours = (Date.now() - Date.parse(s.sign_in.expired_at)) / 3_600_000;
    assert.ok(hours > 4.9 && hours < 5.1, "expired five hours ago: " + hours);
    assert.ok(Date.parse(s.last_check_at) < Date.parse(s.sign_in.expired_at), "checked before it expired");
    assert.equal(connectionState(s).label, "Sign-in expired");
    assert.deepEqual(steps(before), ["stripe"], "github-remote was never signed in and makes no step");

    const login = await fetch(api + "mcp/" + s.id + "/login", { method: "POST", headers: { "Content-Type": "application/json", "X-Hive-Hub": "1" }, body: "{}" });
    assert.equal(login.status, 200, await login.clone().text());
    let now = s;
    for (let i = 0; i < 40 && now.sign_in.state !== "ok"; i++) {
      await wait(250);
      now = stripeOf(await list());
    }
    assert.deepEqual([now.sign_in.signed_in, now.sign_in.state, now.sign_in.expired_at, now.sign_in.why], [true, "ok", "", ""]);
    assert.equal(connectionState(now).label, "Connected");
    assert.deepEqual(steps(await list()), []);

    const out = await fetch(api + "mcp/" + s.id + "/logout", { method: "POST", headers: { "Content-Type": "application/json", "X-Hive-Hub": "1" }, body: "{}" });
    assert.equal(out.status, 200, await out.clone().text());
    assert.equal(stripeOf(await list()).sign_in.state, "none");
    assert.deepEqual(steps(await list()), [], "signed out is not expired");
  });
});
