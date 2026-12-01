import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { readFile, stat } from "node:fs/promises";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import test from "node:test";
import { COMPUTER_PRESETS, bundleIdShaped, checkAllow, createComputerMock, iconSvg, neverAllowed, parseAllow, remotePending } from "./computer.mjs";
import { BUTTON, SESSION, SHOT } from "./computer-shots.mjs";

const here = dirname(fileURLToPath(import.meta.url));
const json = async (rel) => JSON.parse(await readFile(join(here, "api", rel), "utf8"));

// The keys docs/design/computer-use.md 5.1 names and the console's
// components/settings/computer-state.ts reads.
const KEYS = ["allow", "apps", "checked_at", "grants", "helper", "mode", "project_names", "projects", "supported"];
// What every row of `apps` carries.
const APP_KEYS = ["icon", "id", "installed", "name", "refused", "running", "several"];
// The mock's Mac: fifteen apps the owner may pick and four he may not.
const INSTALLED = 19;
const GONE = "com.bohemiancoding.sketch3";
const AT = "2026-10-18T10:00:00Z";
const settings = () => [
  { name: "owner.computer_use", value: "ask" },
  { name: "owner.computer_use.allow", value: "demo-app=com.apple.Safari|com.apple.Notes, demo-lib=com.apple.Safari|com.apple.iWork.Pages|" + GONE },
];
const mock = (preset = "", rows = settings()) => createComputerMock({ settings: rows, projects: () => ["demo-app", "demo-lib", "hive"], names: () => ({ "demo-app": "demo-app", "demo-lib": "demo-lib", hive: "hive" }), preset, now: () => AT });

test("GET computer answers from memory: nothing was checked until a check asks", () => {
  const m = mock();
  const cold = m.get();
  assert.equal(cold.status, 200);
  assert.deepEqual(Object.keys(cold.body).sort(), KEYS);
  assert.deepEqual([cold.body.checked_at, cold.body.grants], [null, { screen: null, accessibility: null }]);
  // No app is known to be open, and every installed one is listed by its name all the same: the hub reads the Applications folders itself.
  assert.equal(cold.body.apps.length, INSTALLED + 1);
  assert.deepEqual(cold.body.apps.filter((a) => a.running), []);
  assert.deepEqual(
    ["com.apple.Safari", "com.apple.Notes", "com.apple.iWork.Pages", GONE].map((id) => cold.body.apps.find((a) => a.id === id).name),
    ["Safari", "Notes", "Pages", GONE],
  );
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
  assert.deepEqual(v.allow, { "demo-app": ["com.apple.Safari", "com.apple.Notes"], "demo-lib": ["com.apple.Safari", "com.apple.iWork.Pages", GONE] });
  assert.deepEqual(v.helper, { state: "ready", detail: "", path: "/home/owner/.hive/computer/Hive Computer Use.app" });
  assert.deepEqual(v.grants, { screen: true, accessibility: false });
  assert.deepEqual(v.projects, ["demo-app", "demo-lib", "hive"]);
  assert.deepEqual(v.project_names, { "demo-app": "demo-app", "demo-lib": "Demo Library", hive: "hive" });
  for (const a of v.apps) assert.deepEqual(Object.keys(a).sort(), APP_KEYS, a.id);
  // Sorted by name, without regard to case.
  const names = v.apps.map((a) => a.name);
  assert.deepEqual(names, [...names].sort((a, b) => a.localeCompare(b, "en", { sensitivity: "base" })));
  // The well-known apps of a Mac, by the names people know them by.
  for (const name of ["Safari", "Notes", "Mail", "Calendar", "Preview", "Pages", "Numbers", "Keynote", "Music", "Figma", "Slack", "Microsoft Edge", "Google Chrome"])
    assert.ok(v.apps.some((a) => a.name === name && a.installed && a.icon && !a.refused), name);
  // Four open apps, one of them never allowed.
  assert.deepEqual(v.apps.filter((a) => a.running).map((a) => a.name), ["Figma", "Notes", "Safari", "Terminal"]);
  assert.deepEqual(v.apps.filter((a) => a.refused).map((a) => [a.name, a.refused]), [["1Password", "1Password"], ["System Settings", "System Settings"], ["Terminal", "Terminal"], ["Xcode", "Xcode"]]);
  // An allowed app that is not installed is known by its bundle id alone, and has no picture.
  assert.deepEqual(v.apps.filter((a) => !a.installed), [{ id: GONE, name: GONE, running: false, installed: false, icon: false, several: false, refused: "" }]);
  // An id several apps carry: the name is not trusted, so the id is sent, without a picture.
  assert.deepEqual(v.apps.filter((a) => a.several), [{ id: "org.videolan.vlc", name: "org.videolan.vlc", running: false, installed: true, icon: false, several: true, refused: "" }]);
  // Two different apps that call themselves the same.
  assert.deepEqual(v.apps.filter((a) => a.name === "Calendar").map((a) => a.id), ["com.apple.iCal", "com.example.Calendar"]);
  // No request is made for an app without a picture: the ones with one are exactly the installed ones whose id is theirs alone.
  for (const a of v.apps) assert.equal(a.icon, a.installed && !a.several, a.id);
});

test("every installed app is listed while the mode is Off and before the helper exists", () => {
  const first = mock("missing").view();
  assert.deepEqual([first.mode, first.helper.state, first.allow, first.checked_at], ["off", "missing", {}, null]);
  assert.equal(first.apps.length, INSTALLED);
  assert.deepEqual(first.apps.filter((a) => a.running), []);
  assert.ok(first.apps.every((a) => a.installed));
  assert.deepEqual(first.project_names, { "demo-app": "demo-app", "demo-lib": "Demo Library", hive: "hive" });
  for (const preset of ["differs", "no_toolchain", "failed", "silent"]) assert.equal(mock(preset).view().apps.length, INSTALLED + 1, preset);
});

test("project_names names every project listed and every project allowed", () => {
  const rows = settings();
  rows[1].value = "demo-lib=com.apple.Safari, old-site=com.apple.Notes";
  const m = createComputerMock({ settings: rows, projects: () => ["demo-app", "demo-lib"], names: () => ({ "demo-app": "Demo App", "old-site": "Old site" }), now: () => AT });
  // The name the console's projects carry; the mock's own for demo-lib; the slug for one nobody named.
  assert.deepEqual(m.view().project_names, { "demo-app": "Demo App", "demo-lib": "Demo Library", "old-site": "Old site" });
  const bare = createComputerMock({ settings: rows, projects: () => ["hive"], now: () => AT });
  assert.deepEqual(bare.view().project_names, { hive: "hive", "demo-lib": "Demo Library", "old-site": "old-site" });
});

test("GET computer/icon answers a drawn tile for an app with a picture and says why not for the rest", () => {
  const m = mock();
  const safari = m.icon("com.apple.Safari");
  assert.deepEqual([safari.status, safari.type], [200, "image/svg+xml"]);
  assert.match(safari.body, /^<svg xmlns="http:\/\/www\.w3\.org\/2000\/svg" viewBox="0 0 64 64"/);
  // A rounded square in a colour of the id, with the app's first letter.
  assert.match(safari.body, /<rect [^>]*rx="13" fill="hsl\(\d+ 52% 44%\)"\/>/);
  assert.match(safari.body, />S<\/text>/);
  // The id is compared without regard to case, and the same id gets the same tile.
  assert.equal(m.icon("COM.APPLE.SAFARI").body, safari.body);
  assert.notEqual(m.icon("com.apple.Notes").body.match(/hsl\((\d+)/)[1], safari.body.match(/hsl\((\d+)/)[1]);
  // A never-allowed app is installed and has a picture: the picker shows it when a search finds it.
  assert.equal(m.icon("com.apple.Terminal").status, 200);
  // No picture: not installed, or several apps carry the id.
  assert.equal(m.icon(GONE).status, 404);
  assert.equal(m.icon("org.videolan.vlc").status, 404);
  // Not a bundle id.
  for (const id of ["", "Safari", "com.apple.*", "com..apple", "a".repeat(80) + "." + "b".repeat(80)]) assert.equal(m.icon(id).status, 400, id);
  // Another website's request is refused; the console's own and a typed address are served.
  assert.equal(m.icon("com.apple.Safari", "cross-site").status, 403);
  assert.equal(m.icon("com.apple.Safari", "same-site").status, 403);
  for (const site of ["same-origin", "none", ""]) assert.equal(m.icon("com.apple.Safari", site).status, 200, site);
  assert.equal(mock("remote").icon("com.apple.Safari").status, 403);
  assert.equal(mock("unsupported").icon("com.apple.Safari").status, 404);
  // The letter is text, never markup.
  assert.doesNotMatch(iconSvg("com.example.x", "<script>"), /<script>/);
  assert.match(iconSvg("com.example.x", ""), />C<\/text>/);
});

test("the allowlist is refused in the store's words", () => {
  assert.equal(checkAllow(""), "");
  assert.equal(checkAllow("demo-app=com.apple.Safari|com.apple.Notes, demo-lib=com.apple.Safari"), "");
  assert.equal(checkAllow("demo-app=com.apple.Safari\ndemo-lib=com.example.my_app-2"), "");
  assert.equal(
    checkAllow("demo-app=com.apple.Safari|com.apple.Terminal"),
    "owner.computer_use.allow: Terminal (com.apple.Terminal) is never allowed: an agent working there would be outside every rule (a terminal runs what is typed, a password manager holds your credentials, and Hive's own windows are where its actions are approved)",
  );
  assert.match(checkAllow("web=COM.APPLE.TERMINAL"), /^owner\.computer_use\.allow: Terminal \(COM\.APPLE\.TERMINAL\) is never allowed/);
  assert.match(checkAllow("web=com.1password.beta"), /1Password \(com\.1password\.beta\) is never allowed/);
  assert.match(checkAllow("web=dev.hivefleet.hive"), /Hive \(dev\.hivefleet\.hive\) is never allowed/);
  assert.equal(checkAllow("web=com.apple.*"), "owner.computer_use.allow: `com.apple.*` is a wildcard; name each app by its bundle id, such as com.apple.Safari");
  assert.equal(checkAllow("web=*"), "owner.computer_use.allow: `*` is a wildcard; name each app by its bundle id, such as com.apple.Safari");
  assert.equal(checkAllow("web=Safari"), "owner.computer_use.allow: `Safari` is not a bundle id, such as com.apple.Safari (osascript -e 'id of app \"Safari\"' prints one)");
  assert.match(checkAllow("web=com.apple.Safari;rm -rf"), /is not a bundle id/);
  assert.match(checkAllow("Web=com.apple.Safari"), /`Web` is not a project slug/);
  assert.match(checkAllow("web="), /`web` names no app/);
  assert.match(checkAllow("com.apple.Safari"), /has no `=`/);

  assert.deepEqual(["com.apple.Terminal", "com.googlecode.ITERM2", "com.apple.dt.Xcode", "com.jetbrains.intellij", "com.apple.Safari", ""].map(neverAllowed), ["Terminal", "iTerm2", "Xcode", "a JetBrains IDE", "", ""]);
  assert.deepEqual(["com.apple.Safari", "a.b", "com.example.my_app-2", "Safari", "com..apple", ".com.apple", "com.apple.", "com.apple.S afari", "com.äpple.x", "a." + "b".repeat(154), "a." + "b".repeat(153)].map(bundleIdShaped), [true, true, true, false, false, false, false, false, false, false, true]);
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
  // The apps are still listed, none of them as open, so the card can show them and the owner can pick.
  assert.equal(later.apps.length, INSTALLED);
  assert.deepEqual(later.apps.filter((a) => a.running), []);
  assert.deepEqual(later.apps.find((a) => a.id === "com.apple.Safari"), { id: "com.apple.Safari", name: "Safari", running: false, installed: true, icon: true, several: false, refused: "" });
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
  assert.deepEqual([none.apps, none.projects, none.project_names, none.allow], [[], [], {}, {}]);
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
  assert.deepEqual({ ...parseAllow("a=x.y|z.w, b=x.y\nc=") }, { a: ["x.y", "z.w"], b: ["x.y"] });
  assert.deepEqual({ ...parseAllow("") }, {});
  // A project named like something every object has is a project like any other.
  assert.deepEqual({ ...parseAllow("constructor=com.apple.Notes, toString=x.y, __proto__=a.b") }, { constructor: ["com.apple.Notes"], toString: ["x.y"], ["__proto__"]: ["a.b"] });
});

test("a project named like something every object has is listed like any other", () => {
  const settings = [
    { name: "owner.computer_use", value: "ask" },
    { name: "owner.computer_use.allow", value: "constructor=com.apple.Notes, demo-app=com.apple.Safari" },
  ];
  const body = createComputerMock({ settings, projects: () => ["demo-app"], names: () => ({}) }).view();
  assert.deepEqual(body.allow, { constructor: ["com.apple.Notes"], "demo-app": ["com.apple.Safari"] });
  assert.equal(body.project_names.constructor, "constructor");
  assert.equal(typeof body.project_names["demo-app"], "string");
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
      // The apps of the Mac are there to pick from before anything is set up, and the projects have their names.
      assert.equal(first.apps.length, INSTALLED);
      assert.deepEqual(first.project_names, { "demo-app": "demo-app", "demo-lib": "Demo Library", hive: "hive" });

      // An app's picture: a drawn tile the browser may keep for an hour; JSON says why there is none.
      const icon = await fetch(api + "computer/icon?id=com.apple.Safari");
      assert.deepEqual([icon.status, icon.headers.get("content-type"), icon.headers.get("cache-control")], [200, "image/svg+xml", "private, max-age=3600"]);
      assert.match(await icon.text(), /^<svg /);
      assert.equal((await fetch(api + "computer/icon?id=org.videolan.vlc")).status, 404);
      const bad = await fetch(api + "computer/icon?id=Safari");
      assert.deepEqual([bad.status, bad.headers.get("content-type")], [400, "application/json; charset=utf-8"]);
      assert.equal((await fetch(api + "computer/icon")).status, 400);
      assert.equal((await fetch(api + "computer/icon?id=com.apple.Safari", { headers: { "Sec-Fetch-Site": "cross-site" } })).status, 403);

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
      // A never-allowed app is refused in the store's words, and nothing is kept.
      const refused = await post("settings", { name: "owner.computer_use.allow", value: "hive=com.apple.Safari|com.apple.Terminal" }, { "X-Hive-Settings": "yes" });
      assert.equal(refused.status, 400);
      const why = await refused.json();
      assert.match(why.error, /^owner\.computer_use\.allow: Terminal \(com\.apple\.Terminal\) is never allowed: /);
      assert.deepEqual([why.why, why.fix], ["The value does not satisfy this setting's rule.", "Use a value shown in GET /api/v1/settings."]);
      assert.deepEqual((await (await fetch(api + "computer")).json()).allow, { hive: ["com.apple.Safari"] });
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
      assert.equal(now.apps.filter((a) => a.refused).length, 4);
      assert.deepEqual(now.apps.filter((a) => a.running).map((a) => a.name), ["Figma", "Notes", "Safari", "Terminal"]);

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
      // Nor is a picture of an app on that Mac.
      assert.equal((await fetch(api + "computer/icon?id=com.apple.Safari")).status, 403);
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
