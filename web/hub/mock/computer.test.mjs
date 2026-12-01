import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { readFile, stat } from "node:fs/promises";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import test from "node:test";
import { COMPUTER_PRESETS, createComputerMock, parseAllow, remotePending } from "./computer.mjs";
import { BUTTON, SESSION, SHOT } from "./computer-shots.mjs";

const here = dirname(fileURLToPath(import.meta.url));
const json = async (rel) => JSON.parse(await readFile(join(here, "api", rel), "utf8"));

// The keys docs/design/computer-use.md 5.1 names and the console's
// components/settings/computer-state.ts reads.
const KEYS = ["allow", "apps", "checked_at", "grants", "helper", "mode", "projects", "supported"];
const AT = "2026-10-18T10:00:00Z";
const settings = () => [
  { name: "owner.computer_use", value: "ask" },
  { name: "owner.computer_use.allow", value: "demo-app=com.apple.Safari|com.apple.Notes, demo-lib=com.apple.Safari|com.apple.iWork.Pages" },
];
const mock = (preset = "", rows = settings()) => createComputerMock({ settings: rows, projects: () => ["demo-app", "demo-lib", "hive"], preset, now: () => AT });

test("GET computer answers from memory: nothing was checked until a check asks", () => {
  const m = mock();
  const cold = m.get();
  assert.equal(cold.status, 200);
  assert.deepEqual(Object.keys(cold.body).sort(), KEYS);
  assert.deepEqual([cold.body.checked_at, cold.body.grants], [null, { screen: null, accessibility: null }]);
  // No app is known to be open; the allowed ones are listed by their bundle id.
  assert.deepEqual(cold.body.apps.map((a) => [a.id, a.name, a.running]), [
    ["com.apple.Safari", "com.apple.Safari", false],
    ["com.apple.Notes", "com.apple.Notes", false],
    ["com.apple.iWork.Pages", "com.apple.iWork.Pages", false],
  ]);
  // The mode, the allowlist and the helper are known without asking.
  assert.deepEqual([cold.body.mode, cold.body.helper.state, Object.keys(cold.body.allow)], ["ask", "ready", ["demo-app", "demo-lib"]]);
  // A second read starts nothing either.
  assert.equal(m.get().body.checked_at, null);
  const checked = m.check();
  assert.equal(checked.status, 200);
  assert.deepEqual(Object.keys(checked.body).sort(), KEYS);
  assert.equal(checked.body.checked_at, AT);
  assert.deepEqual(checked.body.grants, { screen: true, accessibility: false });
  // And the read after it carries what the check saw.
  assert.deepEqual(m.get().body, checked.body);
});

test("a check asks nothing while the mode is Off or the helper is not this build's", () => {
  const rows = settings();
  rows[0].value = "off";
  const off = mock("", rows).check().body;
  assert.deepEqual([off.checked_at, off.grants], [null, { screen: null, accessibility: null }]);
  for (const preset of ["missing", "differs", "no_toolchain", "failed"]) {
    const v = mock(preset).check().body;
    assert.deepEqual([v.checked_at, v.grants, v.apps.some((a) => a.running)], [null, { screen: null, accessibility: null }, false], preset);
  }
});

test("a checked GET computer answers the documented shape", () => {
  const m = mock();
  m.check();
  const v = m.view();
  assert.deepEqual(Object.keys(v).sort(), KEYS);
  assert.equal(v.supported, true);
  assert.equal(v.mode, "ask");
  assert.deepEqual(v.allow, { "demo-app": ["com.apple.Safari", "com.apple.Notes"], "demo-lib": ["com.apple.Safari", "com.apple.iWork.Pages"] });
  assert.deepEqual(v.helper, { state: "ready", detail: "", path: "/home/owner/.hive/computer/Hive Computer Use.app" });
  assert.deepEqual(v.grants, { screen: true, accessibility: false });
  assert.deepEqual(v.projects, ["demo-app", "demo-lib", "hive"]);
  for (const a of v.apps) assert.deepEqual(Object.keys(a).sort(), ["id", "name", "refused", "running"]);
  // Six running apps, two of them never allowed, plus the allowed app that is not running.
  assert.equal(v.apps.filter((a) => a.running).length, 6);
  assert.deepEqual(v.apps.filter((a) => a.refused).map((a) => a.name), ["Terminal", "1Password"]);
  // An allowed app that is not open is known by its bundle id alone.
  assert.deepEqual(v.apps.filter((a) => !a.running), [{ id: "com.apple.iWork.Pages", name: "com.apple.iWork.Pages", running: false, refused: "" }]);
});

test("the mode and the allowlist follow the two settings", () => {
  const rows = settings();
  const m = mock("", rows);
  rows[0].value = "on";
  rows[1].value = "hive=com.apple.Safari";
  assert.equal(m.view().mode, "on");
  assert.deepEqual(m.view().allow, { hive: ["com.apple.Safari"] });
  // Off before any check: nothing was checked and no app is known to be open.
  rows[0].value = "off";
  const off = m.view();
  assert.equal(off.mode, "off");
  assert.deepEqual(off.grants, { screen: null, accessibility: null });
  assert.deepEqual(off.apps.filter((a) => a.running), []);
  assert.equal(off.helper.state, "ready");
  // Off after a check: what was seen is not shown (it counts while the feature is open), and comes back with the mode.
  rows[0].value = "ask";
  m.check();
  rows[0].value = "off";
  const later = m.view();
  assert.deepEqual([later.mode, later.checked_at, later.grants], ["off", null, { screen: null, accessibility: null }]);
  // The apps already allowed are still listed, by their bundle id, so the card can show and remove them.
  assert.deepEqual(later.apps, [{ id: "com.apple.Safari", name: "com.apple.Safari", running: false, refused: "" }]);
  // And Hive asks macOS for nothing while it is Off.
  assert.equal(m.request({ what: "accessibility" }).status, 409);
  rows[0].value = "ask";
  assert.deepEqual([m.view().checked_at, m.view().grants], [AT, { screen: true, accessibility: false }]);
});

test("Set up makes the helper ready and Ask macOS grants", () => {
  const rows = settings();
  const m = mock("missing", rows);
  const first = m.view();
  assert.equal(first.helper.state, "missing");
  assert.equal(first.mode, "off");
  assert.deepEqual(first.allow, {});
  assert.deepEqual(first.grants, { screen: null, accessibility: null });
  assert.equal(m.request({ what: "screen" }).status, 409);

  const set = m.setup();
  assert.equal(set.status, 200);
  assert.deepEqual(Object.keys(set.body).sort(), KEYS);
  assert.equal(set.body.helper.state, "ready");
  // Still Off: ready, but not asked.
  assert.deepEqual(set.body.grants, { screen: null, accessibility: null });

  rows[0].value = "ask";
  assert.deepEqual(m.check().body.grants, { screen: true, accessibility: false });
  const asked = m.request({ what: "accessibility" });
  assert.equal(asked.status, 200);
  assert.deepEqual(asked.body.grants, { screen: true, accessibility: true });
  assert.equal(asked.body.checked_at, AT);
  assert.equal(m.request({ what: "camera" }).status, 400);
  assert.equal(m.request({}).status, 400);
});

test("every preset is a state the card has words for", () => {
  assert.deepEqual(COMPUTER_PRESETS, ["", "missing", "differs", "no_toolchain", "failed", "unsupported", "remote", "silent"]);
  // A helper that does not answer: the check says why, once, and nothing was checked.
  const silent = mock("silent");
  const tried = silent.check().body;
  assert.deepEqual([tried.helper.state, tried.helper.detail, tried.checked_at, tried.grants], ["failed", "the helper did not answer within 20 seconds", null, { screen: null, accessibility: null }]);
  assert.deepEqual([silent.get().body.helper.state, silent.get().body.checked_at], ["ready", null]);
  assert.equal(mock("differs").view().helper.state, "differs");
  assert.equal(mock("differs").setup().body.helper.state, "ready");
  const tools = mock("no_toolchain");
  assert.equal(tools.view().helper.state, "no_toolchain");
  assert.equal(tools.setup().body.helper.state, "no_toolchain");
  const failed = mock("failed");
  assert.match(failed.view().helper.detail, /swiftc exited 1/);
  assert.equal(failed.setup().body.helper.state, "failed");
  const none = mock("unsupported").view();
  assert.equal(none.supported, false);
  assert.deepEqual([none.apps, none.projects, none.allow], [[], [], {}]);
  assert.equal(mock("unsupported").setup().status, 409);
});

test("through the team's address every computer route is refused and a computer approval is local only", () => {
  const m = mock("remote");
  for (const r of [m.get(), m.check(), m.setup(), m.request({ what: "screen" })]) {
    assert.equal(r.status, 403);
    assert.deepEqual(Object.keys(r.body).sort(), ["error", "fix", "why"]);
  }
  const pending = { kind: "approval", id: 4, tool: "computer", summary: "Click in Safari", detail: "click 512,300", reason: "", always: "computer(click:com.apple.Safari)", app_name: "Safari", must_ask: true, image: "shot-0002.jpg", mark: { x: 0.4, y: 0.3 } };
  const far = remotePending(pending);
  assert.deepEqual(Object.keys(far).sort(), ["always", "app_name", "detail", "id", "kind", "local_only", "must_ask", "reason", "summary", "tool"]);
  assert.deepEqual([far.local_only, far.detail, far.summary], [true, "", "Click in Safari"]);
  // An approval Auto could answer, and a question, pass as they are.
  const bash = { kind: "approval", id: 5, tool: "bash", summary: "git push", detail: "", reason: "", always: "bash(git push:*)" };
  assert.equal(remotePending(bash), bash);
  const ruled = { ...pending, must_ask: false };
  assert.equal(remotePending(ruled), ruled);
  assert.equal(remotePending(null), null);
});

test("the allowlist value is read the way the store writes it", () => {
  assert.deepEqual(parseAllow("a=x.y|z.w, b=x.y\nc="), { a: ["x.y", "z.w"], b: ["x.y"] });
  assert.deepEqual(parseAllow(""), {});
});

test("the settings fixture carries the two settings the card saves", async () => {
  const rows = (await json("settings.json")).settings;
  const mode = rows.find((s) => s.name === "owner.computer_use");
  const allow = rows.find((s) => s.name === "owner.computer_use.allow");
  assert.deepEqual([mode.kind, mode.default, mode.choices], ["choice", "off", ["off", "ask", "on"]]);
  assert.deepEqual([allow.kind, allow.default], ["text", ""]);
  assert.deepEqual(Object.keys(parseAllow(allow.value)), ["demo-app", "demo-lib"]);
});

test("the mock session holds computer steps, their pictures and a waiting click", async () => {
  const d = await json("chat/" + SESSION + ".json");
  const computer = d.steps.filter((s) => s.kind === "computer");
  assert.ok(computer.length >= 5);
  // A computer step carries its result in `content`; no observation follows it.
  for (const [i, s] of d.steps.entries()) if (s.kind === "computer") assert.notEqual(d.steps[i + 1]?.kind, "observation");
  const shots = computer.filter((s) => s.image);
  assert.deepEqual(shots.map((s) => s.image), ["shot-0001.jpg", "shot-0002.jpg"]);
  // `image` is set on a screenshot step only.
  for (const s of shots) assert.equal(s.command, "screenshot");
  assert.ok(computer.some((s) => s.command.startsWith("click ") && s.exit_code === 0));
  assert.ok(computer.some((s) => s.command.startsWith("type ")));
  assert.ok(computer.some((s) => s.content.startsWith("refused (outside)") && s.exit_code === 1));

  const p = d.live.pending;
  assert.deepEqual(Object.keys(p).sort(), ["always", "app_name", "detail", "id", "image", "kind", "mark", "must_ask", "reason", "summary", "tool"]);
  assert.deepEqual([p.app_name, p.must_ask], ["Safari", true]);
  // What the agent types is one line: no line break and no tab reaches the keyboard.
  for (const s of computer) assert.doesNotMatch(s.command, /[\n\r\t]/, s.command);
  assert.deepEqual([p.kind, p.tool, p.always, p.image], ["approval", "computer", "computer(click:com.apple.Safari)", "shot-0002.jpg"]);
  assert.equal(d.live.status, "waiting");
  // The ring lands inside the drawn page's button.
  const x = p.mark.x * SHOT.width;
  const y = p.mark.y * SHOT.height;
  assert.ok(x > BUTTON.x && x < BUTTON.x + BUTTON.width, "x " + x);
  assert.ok(y > BUTTON.y && y < BUTTON.y + BUTTON.height, "y " + y);

  // Every picture named is a file of the session's artifacts, and listed.
  for (const name of [...shots.map((s) => s.image), p.image]) {
    const st = await stat(join(here, "api", "chat", SESSION, "artifacts", name));
    assert.ok(st.size > 5000, name);
    assert.equal(d.artifacts.find((a) => a.name === name)?.size, st.size, name);
  }
  const row = (await json("chat.json")).conversations.find((c) => c.id === SESSION);
  assert.equal(row.live.pending.tool, "computer");
});

test("the events fixture has computer.action events of each outcome shape", async () => {
  const events = (await json("events.json")).events.filter((e) => e.action === "computer.action");
  assert.equal(events.length, 3);
  for (const e of events) {
    assert.equal(e.subject, SESSION);
    assert.equal(e.detail.project, "demo-app");
    assert.ok(["ok", "denied", "refused"].includes(e.detail.outcome));
  }
  assert.deepEqual(events.map((e) => e.detail.action), ["screenshot", "type", "click"]);
  assert.equal(events[2].detail.code, "outside");
});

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

test("the mock server serves the card's routes and the session's pictures", async () => {
  await withMock(
    async (api) => {
      const post = (path, body, headers = {}) => fetch(api + path, { method: "POST", headers: { "content-type": "application/json", ...headers }, body: JSON.stringify(body) });
      const yes = { "X-Hive-Computer": "yes" };
      const first = await (await fetch(api + "computer")).json();
      assert.deepEqual(Object.keys(first).sort(), KEYS);
      assert.equal(first.checked_at, null);
      // The active projects only: the mock's two inactive ones are not offered.
      assert.deepEqual(first.projects, ["demo-app", "demo-lib", "hive"]);
      assert.equal(first.helper.state, "missing");
      assert.equal(first.mode, "off");

      // Like the hub, the two writes want the intent header.
      assert.equal((await post("computer/setup", {})).status, 403);
      assert.equal((await post("computer/request", { what: "screen" })).status, 403);
      assert.equal((await post("computer/check", {})).status, 403);
      const set = await post("computer/setup", {}, yes);
      assert.equal(set.status, 200);
      assert.equal((await set.json()).helper.state, "ready");

      // The mode is a setting like any other; the card's state follows it.
      const saved = await post("settings", { name: "owner.computer_use", value: "ask" }, { "X-Hive-Settings": "yes" });
      assert.equal(saved.status, 200);
      const allow = await post("settings", { name: "owner.computer_use.allow", value: "hive=com.apple.Safari" }, { "X-Hive-Settings": "yes" });
      assert.equal(allow.status, 200);
      // A read starts nothing; the check does, and the read after it carries what it saw.
      assert.equal((await (await fetch(api + "computer")).json()).checked_at, null);
      const checked = await (await post("computer/check", {}, yes)).json();
      assert.match(checked.checked_at, /^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\dZ$/);
      assert.deepEqual(checked.grants, { screen: true, accessibility: false });
      assert.deepEqual(await (await fetch(api + "computer")).json(), checked);
      const asked = await post("computer/request", { what: "accessibility" }, yes);
      assert.equal(asked.status, 200);
      const now = await asked.json();
      assert.deepEqual(now.grants, { screen: true, accessibility: true });
      assert.equal(now.mode, "ask");
      assert.deepEqual(now.allow, { hive: ["com.apple.Safari"] });
      assert.equal(now.apps.filter((a) => a.refused).length, 2);

      const shot = await fetch(api + "chat/" + SESSION + "/artifacts/shot-0002.jpg");
      assert.equal(shot.status, 200);
      assert.equal(shot.headers.get("content-type"), "image/jpeg");
      assert.ok((await shot.arrayBuffer()).byteLength > 5000);
      const detail = await (await fetch(api + "chat/" + SESSION)).json();
      assert.equal(detail.live.pending.image, "shot-0002.jpg");
    },
    { MOCK_COMPUTER: "missing" },
  );
});

test("an approval is answered with the id of the card it was drawn from", async () => {
  await withMock(async (api) => {
    const approve = (body) => fetch(api + "chat/" + SESSION + "/approve", { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify(body) });
    const before = await (await fetch(api + "chat/" + SESSION)).json();
    const id = before.live.pending.id;
    // The id of a card that is gone, or no number at all: refused, and the card still waits.
    assert.equal((await approve({ id: id + 1, decision: "allow" })).status, 409);
    assert.equal((await approve({ id: "the first", decision: "allow" })).status, 400);
    assert.equal((await approve({ id, decision: "perhaps" })).status, 400);
    assert.equal((await (await fetch(api + "chat/" + SESSION)).json()).live.pending.id, id);

    const ok = await approve({ id, decision: "always" });
    assert.equal(ok.status, 200);
    assert.equal((await ok.json()).conversation.live.pending, null);
    const after = await (await fetch(api + "chat/" + SESSION)).json();
    assert.equal(after.live.pending, null);
    assert.equal(after.live.status, "idle");
    const last = after.messages.at(-1);
    assert.deepEqual([last.role, last.content, last.extra], ["approval", before.live.pending.summary, { tool: "computer", decision: "always" }]);
    // The list no longer says it waits, and a second answer finds nothing.
    const row = (await (await fetch(api + "chat")).json()).conversations.find((c) => c.id === SESSION);
    assert.equal(row.live.pending, null);
    assert.equal((await approve({ id, decision: "allow" })).status, 409);
  });
  // A body without an id answers the card that waits, as an older console sends it.
  await withMock(async (api) => {
    const r = await fetch(api + "chat/" + SESSION + "/approve", { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ decision: "deny", reason: "not now" }) });
    assert.equal(r.status, 200);
    const after = await (await fetch(api + "chat/" + SESSION)).json();
    assert.deepEqual(after.messages.at(-1).extra, { tool: "computer", decision: "deny", reason: "not now" });
  });
});

test("the mock as the team's address: 403 on the card's routes, a local-only approval, no screenshot", async () => {
  await withMock(
    async (api) => {
      const yes = { "content-type": "application/json", "X-Hive-Computer": "yes" };
      const get = await fetch(api + "computer");
      assert.equal(get.status, 403);
      assert.deepEqual(Object.keys(await get.json()).sort(), ["error", "fix", "why"]);
      for (const path of ["computer/check", "computer/setup", "computer/request"])
        assert.equal((await fetch(api + path, { method: "POST", headers: yes, body: JSON.stringify({ what: "screen" }) })).status, 403, path);
      const d = await (await fetch(api + "chat/" + SESSION)).json();
      const p = d.live.pending;
      assert.deepEqual([p.local_only, p.must_ask, p.detail, p.image, p.mark], [true, true, "", undefined, undefined]);
      assert.ok(p.summary.length > 0);
      assert.equal((await fetch(api + "chat/" + SESSION + "/artifacts/shot-0002.jpg")).status, 403);
      const answer = await fetch(api + "chat/" + SESSION + "/approve", { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ id: p.id, decision: "allow" }) });
      assert.equal(answer.status, 403);
      // Everything else of the console is served as ever.
      assert.equal((await fetch(api + "settings")).status, 200);
    },
    { MOCK_COMPUTER: "remote" },
  );
});
