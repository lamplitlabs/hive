// The shared browser as the mock plays it (mock/browser.mjs), and the routes
// mock/server.mjs gives it: the contract the console's Browser tab is built
// against. Run with `npm test`.
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { dirname, join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { BROWSER_PAGE, BROWSER_SESSION, addressOf, createBrowserMock } from "./browser.mjs";

const ID = "chat-20261018T100200-b9c0de";
const here = dirname(fileURLToPath(import.meta.url));

// A browser with nothing to wait for: pages load at once, the agent does nothing.
const quick = (opts = {}) => createBrowserMock({ load: 0, pace: 0, ...opts });
const stateOf = (m, id = ID) => m.get(id).body.browser;
const svgOf = (frame) => Buffer.from(frame.data, "base64").toString("utf8");
const now = async (m, id = ID, args = { version: 0, seq: 0, wait: 0 }) => (await m.poll(id, args).done).body;
const mouse = (action, x, y) => ({ type: "mouse", action, x, y, button: action === "move" ? "none" : "left", clicks: 1, modifiers: 0 });
const click = (m, x, y, id = ID) => m.input(id, { events: [mouse("move", x, y), mouse("down", x, y), mouse("up", x, y)] }).body;
const key = (k, text = k.length === 1 ? k : "", modifiers = 0) => ({ type: "key", action: "down", key: k, code: "", key_code: 0, text, modifiers, repeat: false });

// Where things are on the fake page at 1280x800: the content column is 560
// wide and starts at x 360.
const FIELD = [400, 206];
const BUTTON = [400, 350];
const SORT = [400, 288];
const CLEAR = [380, 408];
const RENAME = [380, 438];
const HELP = [380, 468];

test("an address as typed: local ones get http, others https, and some are refused", () => {
  assert.deepEqual(addressOf("localhost:3000"), { url: "http://localhost:3000/" });
  assert.deepEqual(addressOf("127.0.0.1:8080/a?b=1"), { url: "http://127.0.0.1:8080/a?b=1" });
  assert.deepEqual(addressOf("example.com/docs"), { url: "https://example.com/docs" });
  assert.deepEqual(addressOf(" http://localhost:5173/ "), { url: "http://localhost:5173/" });
  assert.deepEqual(addressOf(""), { url: "" });
  for (const bad of ["file:///etc/passwd", "chrome://settings", "javascript:alert(1)", "ftp://example.com/"]) {
    const r = addressOf(bad);
    assert.ok(r.error && r.hint, bad);
    assert.equal(r.url, undefined, bad);
  }
  assert.ok(addressOf("http://localhost:3000/chat/", ["http://localhost:3000"]).error, "the console's own address");
});

test("no browser runs until one is opened, and the state has every field of the contract", () => {
  const m = quick();
  assert.equal(m.isOpen(ID), false);
  assert.deepEqual(stateOf(m), {
    available: true, why: "", open: false, url: "", title: "", loading: false, can_back: false, can_forward: false,
    width: 1280, height: 800, fit: true, agent: false, dialog: null, tabs: [], engine: "Chromium 159", scheme: "auto", version: 0,
  });
  for (const call of ["nav", "input", "select", "resize", "dialog", "tab", "probe", "pick"]) {
    const r = m[call](ID, {});
    assert.equal(r.status, 409, call);
    assert.ok(r.body.error && r.body.hint, call);
  }
  assert.equal(m.close(ID).body.browser.open, false, "closing nothing is harmless");
});

test("open starts the browser, goes to the address and sizes the page", () => {
  const m = quick();
  const s = m.open(ID, { url: "localhost:5173", width: 900, height: 600, fit: true }).body.browser;
  assert.equal(s.open, true);
  assert.equal(s.url, "http://localhost:5173/");
  assert.equal(s.title, "Demo shop");
  assert.deepEqual([s.width, s.height, s.fit], [900, 600, true]);
  assert.deepEqual(s.tabs, [{ id: s.tabs[0].id, title: "Demo shop", url: "http://localhost:5173/", current: true }]);
  assert.equal(m.isOpen(ID), true);
  assert.ok(s.version > 0);
  // Open again with nothing to say: the same browser, the same page.
  const again = m.open(ID, {}).body.browser;
  assert.equal(again.url, s.url);
  assert.equal(again.tabs[0].id, s.tabs[0].id);
  // A refused address leaves it where it was.
  const no = m.open(ID, { url: "file:///etc/passwd" });
  assert.equal(no.status, 400);
  assert.ok(no.body.error && no.body.hint);
  assert.equal(stateOf(m).url, s.url);
  // The console itself is never opened, whether named at the start or with the request.
  assert.equal(quick({ own: ["http://localhost:3000"] }).open(ID, { url: "localhost:3000/chat/" }).status, 400);
  assert.equal(m.open(ID, { url: "localhost:4612/chat/" }, ["http://localhost:4612"]).status, 400);
});

test("a browser with no address shows an empty page", async () => {
  const m = quick();
  const s = m.open(ID, {}).body.browser;
  assert.deepEqual([s.open, s.url, s.title], [true, "", ""]);
  const { frame } = await now(m);
  assert.equal(frame.mime, "image/svg+xml");
  assert.doesNotMatch(svgOf(frame), /Find a product/);
});

test("the picture is drawn from the page: what is typed shows, the button counts", async () => {
  const m = quick();
  m.open(ID, { url: "localhost:5173" });
  const first = await now(m);
  assert.deepEqual([first.frame.width, first.frame.height, first.frame.mime], [1280, 800, "image/svg+xml"]);
  assert.match(svgOf(first.frame), /^<svg [^>]*width="1280" height="800"/);
  assert.match(svgOf(first.frame), /Find a product/);
  assert.match(svgOf(first.frame), /Type a product name/);
  assert.match(svgOf(first.frame), /Searched 0 times/);

  // Typing lands nowhere until the field has the keyboard.
  m.input(ID, { events: [key("x")] });
  assert.doesNotMatch(svgOf((await now(m)).frame), />x</);
  assert.equal(click(m, ...FIELD).cursor, "text");
  m.input(ID, { events: [key("l"), key("a"), key("m"), key("p"), key("s"), key("Backspace"), { type: "text", text: " shade" }] });
  const typed = await now(m);
  assert.match(svgOf(typed.frame), />lamp shade</);
  assert.ok(typed.frame.seq > first.frame.seq, "each change is a newer picture");
  assert.equal(typed.browser.version, first.browser.version, "typing changes the picture, not the state");

  assert.equal(click(m, ...BUTTON).cursor, "pointer");
  click(m, ...BUTTON);
  const counted = svgOf((await now(m)).frame);
  assert.match(counted, /Searched 2 times/);
  assert.match(counted, /Lamp shade, linen/, "the results the search found");
  // Enter in the field searches too; a press that is let go elsewhere does not.
  click(m, ...FIELD);
  m.input(ID, { events: [key("Enter", "\r")] });
  m.input(ID, { events: [mouse("down", ...BUTTON), mouse("up", 20, 700)] });
  assert.match(svgOf((await now(m)).frame), /Searched 3 times/);
});

test("copy and cut answer with what is selected; the wheel scrolls a long page", async () => {
  const m = quick();
  m.open(ID, { url: "localhost:5173", width: 800, height: 400 });
  click(m, 300, 206);
  m.input(ID, { events: [{ type: "text", text: "oak" }] });
  assert.equal(m.input(ID, { events: [key("c", "", 4)] }).body.copied, "oak", "Cmd+C");
  assert.match(svgOf((await now(m)).frame), />oak</);
  assert.equal(m.input(ID, { events: [key("x", "", 2)] }).body.copied, "oak", "Ctrl+X");
  assert.doesNotMatch(svgOf((await now(m)).frame), />oak</);
  assert.equal(m.input(ID, { events: [key("c", "", 4)] }).body.copied, undefined, "nothing selected, nothing copied");

  const before = (await now(m)).frame;
  m.input(ID, { events: [{ type: "wheel", x: 300, y: 200, dx: 0, dy: 120, modifiers: 0 }] });
  const after = (await now(m)).frame;
  assert.ok(after.seq > before.seq);
  assert.match(svgOf(after), /translate\(0 -120\)/);
  m.input(ID, { events: [{ type: "wheel", x: 300, y: 200, dx: 0, dy: -5000, modifiers: 0 }] });
  assert.match(svgOf((await now(m)).frame), /translate\(0 0\)/, "never past the top");
});

test("a list is not passed to the page: the answer carries it, and a choice sets it", async () => {
  const m = quick();
  m.open(ID, { url: "localhost:5173" });
  const before = (await now(m)).frame.seq;
  const r = m.input(ID, { events: [mouse("down", ...SORT)] }).body;
  assert.deepEqual({ x: r.select.x, y: r.select.y, w: r.select.w, h: r.select.h }, { x: 360, y: 268, w: 560, h: 40 });
  assert.deepEqual(r.select.options.map((o) => [o.value, o.selected, o.disabled]), [["match", true, false], ["price", false, false], ["new", false, false], ["stock", false, true]]);
  assert.equal((await now(m)).frame.seq, before, "the page saw no click");
  assert.deepEqual(m.select(ID, { ref: r.select.ref, value: "price" }).body, { ok: true });
  assert.match(svgOf((await now(m)).frame), /Price, low to high/);
  assert.equal(m.input(ID, { events: [mouse("down", ...SORT)] }).body.select.options[1].selected, true);
  assert.equal(m.select(ID, { ref: r.select.ref, value: "stock" }).status, 400, "a greyed choice is refused");
  assert.equal(m.select(ID, { ref: "at:5,5", value: "new" }).status, 400, "a ref that names no list");
});

test("a page dialog stops everything until it is answered", async () => {
  const m = quick();
  m.open(ID, { url: "localhost:5173" });
  click(m, ...FIELD);
  m.input(ID, { events: [{ type: "text", text: "kettle" }] });
  click(m, ...CLEAR);
  assert.deepEqual(stateOf(m).dialog, { kind: "confirm", message: "Clear the search?", default: "" });
  // Nothing reaches the page while it waits.
  click(m, ...BUTTON);
  assert.match(svgOf((await now(m)).frame), /Searched 0 times/);
  const kept = m.dialog(ID, { accept: false }).body.browser;
  assert.equal(kept.dialog, null);
  assert.match(svgOf((await now(m)).frame), />kettle</, "Cancel keeps the search");
  click(m, ...CLEAR);
  m.dialog(ID, { accept: true });
  assert.doesNotMatch(svgOf((await now(m)).frame), />kettle</, "OK clears it");
  assert.equal(m.dialog(ID, { accept: true }).status, 409, "nothing to answer");

  // A prompt carries what it suggests and takes what is typed.
  click(m, ...RENAME);
  assert.deepEqual(stateOf(m).dialog, { kind: "prompt", message: "What is the shop called?", default: "Demo shop" });
  const named = m.dialog(ID, { accept: true, text: "Lamp corner" }).body.browser;
  assert.equal(named.title, "Lamp corner");
  assert.match(svgOf((await now(m)).frame), />Lamp corner</);
});

test("a link can open a second page; pages are switched and closed", () => {
  const m = quick();
  const one = m.open(ID, { url: "localhost:5173" }).body.browser.tabs[0].id;
  click(m, ...HELP);
  const s = stateOf(m);
  assert.equal(s.tabs.length, 2);
  assert.deepEqual(s.tabs.map((t) => t.current), [false, true]);
  assert.equal(s.url, "http://localhost:5173/help");
  assert.equal(s.title, "Help - Demo shop");
  const two = s.tabs[1].id;
  assert.equal(m.tab(ID, { id: one }).body.browser.url, "http://localhost:5173/");
  assert.equal(m.tab(ID, { id: "nope" }).status, 404);
  const closed = m.tab(ID, { id: one, close: true }).body.browser;
  assert.deepEqual(closed.tabs.map((t) => [t.id, t.current]), [[two, true]]);
  // The last page closed: the browser has nothing left and ends.
  assert.equal(m.tab(ID, { id: two, close: true }).body.browser.open, false);
  assert.equal(m.isOpen(ID), false);
});

test("back, forward, reload and stop", () => {
  const m = quick();
  m.open(ID, { url: "localhost:5173" });
  assert.deepEqual([stateOf(m).can_back, stateOf(m).can_forward], [false, false]);
  m.open(ID, { url: "localhost:5173/help" });
  assert.deepEqual([stateOf(m).can_back, stateOf(m).can_forward], [true, false]);
  const back = m.nav(ID, { action: "back" }).body.browser;
  assert.deepEqual([back.url, back.can_back, back.can_forward], ["http://localhost:5173/", false, true]);
  assert.equal(m.nav(ID, { action: "forward" }).body.browser.url, "http://localhost:5173/help");
  assert.equal(m.nav(ID, { action: "forward" }).body.browser.url, "http://localhost:5173/help", "nowhere further to go");
  assert.equal(m.nav(ID, { action: "reload" }).body.browser.url, "http://localhost:5173/help");
  assert.equal(m.nav(ID, { action: "sideways" }).status, 400);

  // A page that takes a moment says so, and stop ends the wait.
  const slow = createBrowserMock({ load: 60000, pace: 0 });
  assert.equal(slow.open(ID, { url: "localhost:5173" }).body.browser.loading, true);
  assert.equal(slow.nav(ID, { action: "stop" }).body.browser.loading, false);
});

test("resize keeps the size inside its limits and carries the page's colours", async () => {
  const m = quick();
  m.open(ID, { url: "localhost:5173" });
  let s = m.resize(ID, { width: 390, height: 844, fit: false }).body.browser;
  assert.deepEqual([s.width, s.height, s.fit, s.scheme], [390, 844, false, "auto"]);
  assert.deepEqual([(await now(m)).frame.width, (await now(m)).frame.height], [390, 844]);
  s = m.resize(ID, { width: 10, height: 99999, fit: true }).body.browser;
  assert.deepEqual([s.width, s.height, s.fit], [320, 1600, true]);
  const light = svgOf((await now(m)).frame);
  s = m.resize(ID, { width: 800, height: 600, fit: true, scheme: "dark" }).body.browser;
  assert.equal(s.scheme, "dark");
  assert.notEqual(svgOf((await now(m)).frame).match(/fill="(#[0-9a-f]+)"/)[1], light.match(/fill="(#[0-9a-f]+)"/)[1], "a dark page is drawn dark");
  assert.equal(m.resize(ID, { width: 800, height: 600, fit: true }).body.browser.scheme, "dark", "left as it was when not named");
});

test("probe says what is under the pointer and pick describes it", () => {
  const m = quick();
  m.open(ID, { url: "localhost:5173" });
  assert.deepEqual(m.probe(ID, { x: BUTTON[0], y: BUTTON[1] }).body, { rect: { x: 360, y: 330, w: 112, h: 40 }, label: "button#go.primary" });
  assert.deepEqual(m.probe(ID, { x: 20, y: 700 }).body, { rect: null, label: "" });
  const { pick } = m.pick(ID, { x: BUTTON[0], y: BUTTON[1] }).body;
  assert.deepEqual(Object.keys(pick).sort(), ["classes", "components", "href", "html", "id", "label", "rect", "role", "selector", "src", "tag", "text", "title", "url"]);
  assert.deepEqual([pick.tag, pick.id, pick.classes, pick.text, pick.role, pick.selector], ["button", "go", ["primary"], "Search", "button", "#go"]);
  assert.equal(pick.url, "http://localhost:5173/");
  assert.equal(pick.html, '<button id="go" class="primary">Search</button>');
  assert.deepEqual(pick.rect, { x: 360, y: 330, w: 112, h: 40 });
  assert.equal(m.pick(ID, { x: 20, y: 700 }).status, 404);
  // Scrolled, the box is where the picture shows it.
  m.resize(ID, { width: 800, height: 300, fit: false });
  m.input(ID, { events: [{ type: "wheel", x: 100, y: 100, dx: 0, dy: 100, modifiers: 0 }] });
  assert.equal(m.probe(ID, { x: 200, y: 250 }).body.rect.y, 230);
});

test("the poll answers at once for news and otherwise waits for it", async () => {
  const m = quick();
  m.open(ID, { url: "localhost:5173" });
  const first = await now(m);
  assert.ok(first.frame && first.browser.open);
  const held = { version: first.browser.version, seq: first.frame.seq, wait: 20 };

  // Nothing new: it waits. A picture: it answers with it, state unchanged.
  let got = null;
  const waiting = m.poll(ID, held);
  void waiting.done.then((r) => (got = r.body));
  await new Promise((ok) => setTimeout(ok, 20));
  assert.equal(got, null, "still waiting");
  click(m, ...FIELD);
  await waiting.done;
  assert.ok(got.frame.seq > first.frame.seq);
  assert.equal(got.browser.version, first.browser.version);

  // Only the state changed (a dialog answered with Cancel): no picture comes with it.
  click(m, ...CLEAR);
  const asked = await now(m);
  assert.ok(asked.browser.dialog);
  const stateOnly = m.poll(ID, { version: asked.browser.version, seq: asked.frame.seq, wait: 20 });
  m.dialog(ID, { accept: false });
  const told = (await stateOnly.done).body;
  assert.equal(told.frame, null);
  assert.equal(told.browser.dialog, null);
  assert.ok(told.browser.version > asked.browser.version);
  told.frame = asked.frame;

  // The wait runs out: the same state and no picture.
  const quiet = await m.poll(ID, { version: told.browser.version, seq: told.frame.seq, wait: 0.05 }).done;
  assert.deepEqual([quiet.body.frame, quiet.body.browser.version], [null, told.browser.version]);

  // Hung up on: the waiter is let go.
  const dropped = m.poll(ID, { version: told.browser.version, seq: told.frame.seq, wait: 20 });
  dropped.cancel();
  assert.equal((await dropped.done).body.frame, null);

  // Closed while someone waits: told at once, and no picture of nothing.
  const open = m.poll(ID, { version: told.browser.version, seq: told.frame.seq, wait: 20 });
  m.close(ID);
  const end = (await open.done).body;
  assert.deepEqual([end.browser.open, end.frame], [false, null]);
  assert.equal((await now(m)).frame, null, "no browser, no picture");
});

test("the session with a browser from the start: the agent is on the page and carries on by itself", async () => {
  const m = createBrowserMock({ load: 0, pace: 1 });
  assert.equal(m.isOpen(BROWSER_SESSION), true);
  const s = stateOf(m, BROWSER_SESSION);
  assert.deepEqual([s.open, s.url, s.agent, s.title], [true, BROWSER_PAGE, true, "Demo shop"]);
  let seen = await now(m, BROWSER_SESSION);
  assert.match(svgOf(seen.frame), />desk lamp</);
  // Polling is what sets the agent off; it types, searches and then lets go.
  let last = svgOf(seen.frame);
  for (let i = 0; i < 80 && seen.browser.agent; i++) {
    seen = (await m.poll(BROWSER_SESSION, { version: seen.browser.version, seq: seen.frame?.seq ?? 0, wait: 2 }).done).body;
    if (seen.frame) last = svgOf(seen.frame);
    else seen.frame = { seq: 1e9 };
  }
  assert.equal(seen.browser.agent, false, "the agent left the page");
  assert.match(svgOf((await now(m, BROWSER_SESSION)).frame), />lamp shade</);
  assert.match(svgOf((await now(m, BROWSER_SESSION)).frame), /Searched 3 times/);
  assert.ok(last);
  // Another session has none until asked, and the agent is not on it.
  assert.equal(m.isOpen(ID), false);
});

test("a machine with no browser to run, and the team's address", () => {
  for (const opts of [{ off: true }, { remote: true }]) {
    const m = quick(opts);
    const s = stateOf(m, BROWSER_SESSION);
    assert.equal(s.available, false);
    assert.equal(s.open, false);
    assert.ok(s.why.length > 20);
    assert.equal(m.isOpen(BROWSER_SESSION), false);
    const r = m.open(ID, { url: "localhost:5173" });
    assert.equal(r.status, 409);
    assert.ok(r.body.error && r.body.hint);
  }
});

// ----- over HTTP, as the console calls it -------------------------------------------

async function withServer(fn, env = {}) {
  const port = 21000 + Math.floor(Math.random() * 20000);
  const child = spawn(process.execPath, [join(here, "server.mjs")], {
    env: { ...process.env, HIVE_HUB_PORT: String(port), MOCK_DELAY_MS: "0", MOCK_AGENT_BROWSES_MS: "0", ...env },
    stdio: ["ignore", "pipe", "inherit"],
  });
  try {
    await new Promise((ok, no) => {
      child.stdout.on("data", (b) => /hive mock hub/.test(String(b)) && ok());
      child.on("exit", (code) => no(new Error("the mock exited " + code)));
    });
    await fn("http://127.0.0.1:" + port + "/api/v1/");
  } finally {
    child.kill();
  }
}
// A write to the browser carries the intent header, as the console sends it
// (writeHeaders in src/lib/api.ts).
const post = (url, body, headers = { "X-Hive-Browser": "yes" }) => fetch(url, { method: "POST", headers: { "content-type": "application/json", ...headers }, body: JSON.stringify(body) });

test("the server's routes: state, the writes with their header, the poll and live.browser", async () => {
  await withServer(async (api) => {
    const base = api + "chat/" + ID + "/browser";
    assert.equal((await (await fetch(base)).json()).browser.open, false);
    assert.equal((await (await fetch(api + "chat/" + ID)).json()).live.browser, undefined, "a session without one keeps its shape");

    // Unknown session, missing header.
    assert.equal((await fetch(api + "chat/chat-nope/browser")).status, 404);
    assert.equal((await fetch(api + "chat/chat-nope/browser/poll")).status, 404);
    assert.equal((await post(api + "chat/chat-nope/browser/open", {})).status, 404);
    const bare = await post(base + "/open", { url: "localhost:5173" }, {});
    assert.equal(bare.status, 403);
    assert.ok((await bare.json()).hint);
    assert.equal((await post(base + "/input", { events: [] })).status, 409, "no browser runs yet");

    const opened = await (await post(base + "/open", { url: "localhost:5173", width: 900, height: 600, fit: true })).json();
    assert.deepEqual([opened.browser.open, opened.browser.url, opened.browser.width], [true, "http://localhost:5173/", 900]);
    assert.equal((await (await fetch(api + "chat/" + ID)).json()).live.browser, true);
    const row = (await (await fetch(api + "chat")).json()).conversations.find((c) => c.id === ID);
    assert.equal(row.live.browser, true, "the list says it too");

    // The mock's own address is the console's: refused.
    const self = await post(base + "/open", { url: new URL(api).host + "/chat/" });
    assert.equal(self.status, 400);

    // The poll: the newest picture at once, then it waits for the next.
    const first = await (await fetch(base + "/poll?version=0&seq=0&wait=20")).json();
    assert.equal(first.frame.mime, "image/svg+xml");
    assert.match(svgOf(first.frame), /Find a product/);
    const waiting = fetch(base + "/poll?version=" + first.browser.version + "&seq=" + first.frame.seq + "&wait=20").then((r) => r.json());
    // At 900 wide the button starts at x 170.
    const input = await (await post(base + "/input", { events: [mouse("move", 200, 350), mouse("down", 200, 350), mouse("up", 200, 350)] })).json();
    assert.deepEqual(input, { ok: true, cursor: "pointer" });
    const next = await waiting;
    assert.ok(next.frame.seq > first.frame.seq);
    const idle = await (await fetch(base + "/poll?version=" + next.browser.version + "&seq=1000000&wait=0.05")).json();
    assert.equal(idle.frame, null);

    // The other writes answer in the contract's shapes.
    assert.equal((await (await post(base + "/nav", { action: "reload" })).json()).browser.url, "http://localhost:5173/");
    assert.equal((await (await post(base + "/resize", { width: 390, height: 844, fit: false, scheme: "dark" })).json()).browser.scheme, "dark");
    // At 390 wide the page's column starts at x 24.
    assert.equal((await (await post(base + "/probe", { x: 60, y: 350 })).json()).label, "button#go.primary");
    assert.equal((await (await post(base + "/pick", { x: 60, y: 350 })).json()).pick.tag, "button");
    assert.equal((await post(base + "/pick", { x: 5, y: 800 })).status, 404);

    const closed = await (await post(base + "/close", {})).json();
    assert.equal(closed.browser.open, false);
    assert.equal((await (await fetch(api + "chat/" + ID)).json()).live.browser, undefined);
  });
});

test("the session whose agent opened a browser says so from the start, with its steps", async () => {
  await withServer(async (api) => {
    const d = await (await fetch(api + "chat/" + BROWSER_SESSION)).json();
    assert.equal(d.live.browser, true);
    const steps = d.steps.filter((s) => s.kind === "browser");
    assert.deepEqual(steps.map((s) => s.command.split(" ")[0]), ["open", "type", "click", "screenshot"]);
    const shot = steps.find((s) => s.image);
    assert.ok(d.artifacts.some((a) => a.name === shot.image), "the picture is one of the session's files");
    const file = await fetch(api + "chat/" + BROWSER_SESSION + "/artifacts/" + shot.image);
    assert.equal(file.status, 200);
    assert.equal(file.headers.get("content-type"), "image/png");
    const s = (await (await fetch(api + "chat/" + BROWSER_SESSION + "/browser")).json()).browser;
    assert.deepEqual([s.open, s.agent, s.url], [true, true, BROWSER_PAGE]);
  });
});

test("MOCK_BROWSER=off: nothing to run, and the session says no browser", async () => {
  await withServer(
    async (api) => {
      const s = (await (await fetch(api + "chat/" + BROWSER_SESSION + "/browser")).json()).browser;
      assert.equal(s.available, false);
      assert.ok(s.why);
      assert.equal((await (await fetch(api + "chat/" + BROWSER_SESSION)).json()).live.browser, undefined);
      assert.equal((await post(api + "chat/" + ID + "/browser/open", { url: "localhost:5173" })).status, 409);
    },
    { MOCK_BROWSER: "off" },
  );
});
