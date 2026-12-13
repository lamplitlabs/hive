import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { readFile } from "node:fs/promises";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import test from "node:test";

import { KEPT_BYTES, STEP_SESSION, createTerminalMock, planAfterStep, stepWords } from "./terminal.mjs";

// The shared terminal and a step that waits for the owner, as the mock plays
// them (mock/terminal.mjs): one session waits at npm's "Enter OTP: " prompt
// with a step card, every other session gets a shell that echoes. The routes
// answer the way the hub does, so the Shell view and the card can be driven
// offline.
const here = dirname(fileURLToPath(import.meta.url));
const OTHER = "chat-20261018T100200-b9c0de";
const b64 = (text) => Buffer.from(text, "utf8").toString("base64");
const text = (data) => Buffer.from(data, "base64").toString("utf8");

// What a reader of one shell's stream was sent, in order.
function reader(m, id, since = null) {
  const events = [];
  const stop = m.attach(id, since, (event, data) => events.push([event, data]));
  return {
    events,
    stop,
    states: () => events.filter(([e]) => e === "state").map(([, d]) => d),
    printed: () => events.filter(([e]) => e === "out").map(([, d]) => text(d.data)).join(""),
  };
}

test("the step session's shell replays what the agent ran and stops at npm's prompt", () => {
  const m = createTerminalMock({ pace: 0 });
  assert.equal(m.isOpen(STEP_SESSION), true, "its shell is open from the start");
  assert.deepEqual(m.get(STEP_SESSION).body, { terminal: { available: true, open: true, why: "", cols: 100, rows: 30 } });
  const r = reader(m, STEP_SESSION);
  const [first] = r.states();
  assert.deepEqual([first.open, first.front, first.hidden, first.typing], [true, "npm", false, ""]);
  const shown = r.printed();
  for (const line of ["$ npm test", "$ npm run build", "$ npm publish"]) assert.ok(shown.includes(line), line);
  assert.ok(shown.endsWith("Enter OTP: "), "it waits at the prompt");
  assert.equal(first.at, Buffer.byteLength(shown), "`at` is the offset after the last byte sent");
});

test("what is typed is echoed, and Enter after a digit publishes and ends the program", () => {
  const ended = [];
  const m = createTerminalMock({ pace: 0, ended: (id) => ended.push(id) });
  const r = reader(m, STEP_SESSION);
  const before = r.printed().length;
  assert.deepEqual(m.input(STEP_SESSION, { data: b64("48") }).body, { ok: true });
  m.input(STEP_SESSION, { data: b64("3\x7f2") });
  assert.equal(r.printed().slice(before), "483\b \b2", "each key comes back, a backspace rubs one out");
  assert.deepEqual(ended, [], "npm still waits");

  m.input(STEP_SESSION, { data: b64("\r") });
  assert.ok(r.printed().endsWith("\r\n+ demo-lib@0.4.2\r\n$ "), "published, and the prompt is back");
  assert.equal(r.states().at(-1).front, "", "nothing is in front any more");
  assert.deepEqual(ended, [STEP_SESSION], "whoever waited on the program is told, once");
});

test("Enter without a digit asks again; Ctrl+C gives the keyboard back without publishing", () => {
  const ended = [];
  const m = createTerminalMock({ pace: 0, ended: (id) => ended.push(id) });
  const r = reader(m, STEP_SESSION);
  m.input(STEP_SESSION, { data: b64("\r") });
  assert.ok(r.printed().endsWith("\r\nEnter OTP: "));
  assert.equal(r.states().at(-1).front, "npm");
  m.input(STEP_SESSION, { data: b64("\x03") });
  assert.ok(r.printed().endsWith("^C\r\n$ "));
  assert.equal(r.printed().includes("+ demo-lib"), false);
  assert.deepEqual(ended, [STEP_SESSION]);
});

test("after the publish the agent types the next command itself, and the state says so", async () => {
  const m = createTerminalMock({ pace: 5 });
  const r = reader(m, STEP_SESSION);
  m.input(STEP_SESSION, { data: b64("482\r") });
  await new Promise((ok) => setTimeout(ok, 80));
  assert.deepEqual(r.states().slice(-2).map((s) => s.typing), ["agent", ""]);
  assert.ok(r.printed().endsWith("npm view demo-lib version\r\n0.4.2\r\n$ "));
});

test("a reader that comes back with `since` gets only what it missed", () => {
  const m = createTerminalMock({ pace: 0 });
  const first = reader(m, STEP_SESSION);
  const at = first.states()[0].at;
  first.stop();
  m.input(STEP_SESSION, { data: b64("482") });
  assert.equal(first.events.length, 2, "a reader that left is sent nothing more");

  const again = reader(m, STEP_SESSION, at);
  const outs = again.events.filter(([e]) => e === "out").map(([, d]) => d);
  assert.deepEqual(outs.map((d) => [d.at, text(d.data), d.reset]), [[at, "482", undefined]]);
  // Up to date: the state, and no bytes.
  assert.deepEqual(reader(m, STEP_SESSION, at + 3).events.map(([e]) => e), ["state"]);
  // Without `since` the kept scrollback is replayed from its start.
  assert.ok(reader(m, STEP_SESSION).printed().endsWith("Enter OTP: 482"));
});

test("bytes older than what is kept are gone: the reader is told to clear first", () => {
  const m = createTerminalMock();
  m.open(OTHER, { cols: 80, rows: 24 });
  const line = "x".repeat(1000);
  for (let i = 0; i < 300; i++) m.input(OTHER, { data: b64(line + "\r") });
  const r = reader(m, OTHER, 0);
  const [out] = r.events.filter(([e]) => e === "out").map(([, d]) => d);
  assert.equal(out.reset, true);
  assert.equal(Buffer.from(out.data, "base64").length, KEPT_BYTES);
  assert.equal(out.at + KEPT_BYTES, r.states()[0].at);
});

test("any other session has no shell until one is opened, and that one echoes", () => {
  const m = createTerminalMock();
  assert.equal(m.isOpen(OTHER), false);
  assert.deepEqual(m.get(OTHER).body.terminal, { available: true, open: false, why: "", cols: 0, rows: 0 });
  const r = reader(m, OTHER);
  assert.equal(r.states()[0].open, false, "the stream connects before a shell runs");
  assert.equal(m.input(OTHER, { data: b64("ls\r") }).status, 409);
  assert.equal(m.resize(OTHER, { cols: 80, rows: 24 }).status, 409);

  assert.deepEqual(m.open(OTHER, { cols: 90, rows: 20 }).body.terminal, { available: true, open: true, why: "", cols: 90, rows: 20 });
  assert.deepEqual(m.open(OTHER, { cols: 10, rows: 10 }).body.terminal.cols, 90, "opening an open shell changes nothing");
  assert.equal(r.states().at(-1).open, true, "the reader hears the shell start");
  m.input(OTHER, { data: b64("echo hi\r") });
  assert.equal(r.printed(), "$ echo hi\r\necho hi\r\n$ ");

  assert.deepEqual(m.resize(OTHER, { cols: 120, rows: 40 }).body, { ok: true });
  assert.deepEqual([r.states().at(-1).cols, r.states().at(-1).rows], [120, 40]);
});

test("a password prompt is read without showing what is typed", () => {
  const m = createTerminalMock();
  m.open(OTHER, { cols: 80, rows: 24 });
  const r = reader(m, OTHER);
  m.input(OTHER, { data: b64("sudo make install\r") });
  assert.deepEqual([r.states().at(-1).front, r.states().at(-1).hidden], ["sudo", true]);
  const before = r.printed();
  m.input(OTHER, { data: b64("hunter2") });
  assert.equal(r.printed(), before, "nothing typed comes back");
  m.input(OTHER, { data: b64("\r") });
  assert.deepEqual([r.states().at(-1).front, r.states().at(-1).hidden], ["", false]);
});

test("exit and close end the shell: the reader gets `closed`, and open starts a new one", () => {
  const m = createTerminalMock();
  m.open(OTHER, { cols: 80, rows: 24 });
  const r = reader(m, OTHER);
  m.input(OTHER, { data: b64("exit\r") });
  assert.deepEqual(r.events.at(-1), ["closed", { exit: 0 }]);
  assert.equal(m.isOpen(OTHER), false);

  const at = r.states().at(-1).at;
  m.open(OTHER, { cols: 80, rows: 24 });
  const out = r.events.at(-1);
  assert.deepEqual([out[0], text(out[1].data), out[1].reset, out[1].at], ["out", "$ ", undefined, at], "a new shell carries on at the same offsets, clearing nothing");
  assert.deepEqual(m.close(OTHER).body.terminal.open, false);
  assert.deepEqual(r.events.at(-1), ["closed", { exit: null }]);
  assert.equal(m.close(OTHER).status, 200, "closing a closed shell is harmless");
});

test("a bad body is refused in the hub's words", () => {
  const m = createTerminalMock();
  for (const body of [{}, { cols: 0, rows: 24 }, { cols: 80.5, rows: 24 }, { cols: "80", rows: 24 }]) {
    const r = m.open(OTHER, body);
    assert.equal(r.status, 400);
    assert.deepEqual(Object.keys(r.body), ["error", "why", "fix"]);
  }
  m.open(OTHER, { cols: 80, rows: 24 });
  for (const body of [{}, { data: "" }, { data: "not base64!" }, { data: 7 }]) assert.equal(m.input(OTHER, body).status, 400);
});

test("through the team's address there is no shell: the reason is said, every write is refused", () => {
  const m = createTerminalMock({ remote: true });
  const t = m.get(STEP_SESSION).body.terminal;
  assert.deepEqual([t.available, t.open], [false, false]);
  assert.match(t.why, /Mac that runs Hive/);
  assert.equal(m.isOpen(STEP_SESSION), false);
  assert.equal(m.attach(STEP_SESSION, null, () => {}), null);
  for (const r of [m.open(OTHER, { cols: 80, rows: 24 }), m.input(OTHER, { data: b64("x") }), m.resize(OTHER, { cols: 80, rows: 24 }), m.close(OTHER)]) assert.equal(r.status, 403);
});

test("an archived session has no shell to have", () => {
  const t = createTerminalMock().get(OTHER, { archived: true }).body.terminal;
  assert.equal(t.available, false);
  assert.match(t.why, /archived/);
});

test("the transcript's words for a step, and the plan with the owner's line ticked", () => {
  const step = "Type the one-time code npm asks for";
  assert.equal(stepWords("asked", step), "Your step: " + step);
  assert.equal(stepWords("done", step), "You did it: " + step);
  assert.equal(stepWords("cant", step, "no phone here"), "You could not do it: " + step + " (no phone here)");
  assert.equal(stepWords("cant", step), "You could not do it: " + step);
  assert.equal(stepWords("program", step), "The program ended, so the agent carried on: " + step);

  const plan = ["plan: 1/3 done", "- [x] Build the package", "- [~] (owner) " + step, "- [ ] Check the registry shows 0.4.2"].join("\n");
  assert.equal(planAfterStep(plan, step), ["plan: 2/3 done", "- [x] Build the package", "- [x] (owner) " + step, "- [~] Check the registry shows 0.4.2"].join("\n"));
  assert.equal(planAfterStep(plan, "Something else"), null);
});

// ----- the routes, through the mock server -----------------------------------------

async function withMock(fn, extra = {}) {
  const port = 20000 + Math.floor(Math.random() * 20000);
  const child = spawn(process.execPath, [join(here, "server.mjs")], {
    env: { ...process.env, HIVE_HUB_PORT: String(port), MOCK_DELAY_MS: "0", MOCK_JOIN: "off", MOCK_AGENT_TYPES_MS: "0", ...extra },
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
// A write to the terminal carries the intent header, as the console sends
// it (writeHeaders in src/lib/api.ts); the other writes do not.
const post = (url, body, headers = /\/terminal\//.test(url) ? { "X-Hive-Terminal": "yes" } : {}) =>
  fetch(url, { method: "POST", headers: { "content-type": "application/json", ...headers }, body: JSON.stringify(body) });
const get = async (url) => (await fetch(url)).json();

// Reads a stream until `until(events)` holds, then hangs up.
async function readStream(url, until, ms = 5000) {
  const stop = new AbortController();
  const timer = setTimeout(() => stop.abort(), ms);
  const res = await fetch(url, { signal: stop.signal });
  const events = [];
  let buf = "";
  try {
    for await (const chunk of res.body.pipeThrough(new TextDecoderStream())) {
      buf += chunk;
      for (let cut = buf.indexOf("\n\n"); cut >= 0; cut = buf.indexOf("\n\n")) {
        const frame = buf.slice(0, cut);
        buf = buf.slice(cut + 2);
        const event = /^event: (.*)$/m.exec(frame)?.[1];
        const data = /^data: (.*)$/m.exec(frame)?.[1];
        if (event && data) events.push([event, JSON.parse(data)]);
      }
      if (until(events)) break;
    }
  } catch (e) {
    if (e.name !== "AbortError") throw e;
  } finally {
    clearTimeout(timer);
    stop.abort();
  }
  return { res, events };
}

test("the fixture waits on a step of the owner's, in the shape the hub sends", async () => {
  const d = JSON.parse(await readFile(join(here, "api", "chat", STEP_SESSION + ".json"), "utf8"));
  assert.deepEqual(d.live.pending, {
    kind: "step",
    id: 7,
    step: "Type the one-time code npm asks for",
    why: "npm wants the 6-digit code from your authenticator app, and only you have it.",
    command: "npm publish",
    until: "program",
  });
  assert.equal(d.live.terminal, true);
  assert.equal(d.conversation.title, "Publish 0.4.2 of demo-lib");
  const plan = d.steps.findLast((s) => s.kind === "plan");
  assert.equal(plan.content.split("\n")[3], "- [~] (owner) Type the one-time code npm asks for");
  const typed = d.steps.findIndex((s) => s.kind === "terminal");
  assert.deepEqual([d.steps[typed].command, d.steps[typed].content, d.steps[typed + 1].kind], ["type npm publish", "type npm publish", "observation"]);
  assert.equal(d.steps.some((s) => s.kind === "command" && s.command === "npm publish"), false, "the publish runs in the shared shell, not as a command of its own");
  const asked = d.messages.at(-1);
  assert.deepEqual([asked.role, asked.content, asked.extra.step.state, asked.extra.step.id], ["note", "Your step: Type the one-time code npm asks for", "asked", 7]);

  const list = JSON.parse(await readFile(join(here, "api", "chat.json"), "utf8"));
  const row = list.conversations.find((c) => c.id === STEP_SESSION);
  assert.deepEqual(row.live.pending, d.live.pending, "the list's row waits on the same card");
});

test("GET terminal says what there is; an unknown session is 404", async () => {
  await withMock(async (api) => {
    assert.deepEqual(await get(api + "chat/" + STEP_SESSION + "/terminal"), { terminal: { available: true, open: true, why: "", cols: 100, rows: 30 } });
    assert.deepEqual(await get(api + "chat/" + OTHER + "/terminal"), { terminal: { available: true, open: false, why: "", cols: 0, rows: 0 } });
    assert.equal((await fetch(api + "chat/chat-nope/terminal")).status, 404);
    assert.equal((await fetch(api + "chat/chat-nope/terminal/stream")).status, 404);
    assert.equal((await post(api + "chat/chat-nope/terminal/open", { cols: 80, rows: 24 })).status, 404);
    // `live.terminal` follows the shell: absent where none ever ran.
    assert.equal((await get(api + "chat/" + STEP_SESSION)).live.terminal, true);
    assert.equal("terminal" in (await get(api + "chat/" + OTHER)).live, false);
  });
});

test("typing the code over the routes: the stream echoes it, the card goes, the agent carries on", async () => {
  await withMock(async (api) => {
    const base = api + "chat/" + STEP_SESSION;
    const first = await readStream(base + "/terminal/stream", (ev) => ev.some(([e]) => e === "out"));
    assert.match(first.res.headers.get("content-type"), /^text\/event-stream/);
    assert.equal(first.events[0][0], "state", "the state comes first");
    assert.equal(first.events[0][1].front, "npm");
    const at = first.events[0][1].at;
    assert.ok(text(first.events[1][1].data).endsWith("Enter OTP: "));

    assert.deepEqual(await (await post(base + "/terminal/input", { data: b64("482") })).json(), { ok: true });
    assert.equal((await get(base)).live.pending.kind, "step", "the card waits while npm does");
    assert.deepEqual(await (await post(base + "/terminal/input", { data: b64("\r") })).json(), { ok: true });

    const rest = await readStream(base + "/terminal/stream?since=" + at, (ev) => ev.some(([e, d]) => e === "out" && text(d.data).includes("+ demo-lib@0.4.2")));
    const printed = rest.events.filter(([e]) => e === "out").map(([, d]) => text(d.data)).join("");
    assert.equal(printed, "482\r\n+ demo-lib@0.4.2\r\n$ ", "only what came after `since`");
    assert.equal(rest.events[0][1].front, "");

    const after = await get(base);
    assert.deepEqual([after.live.pending, after.live.status, after.conversation.status], [null, "running", "running"]);
    const note = after.messages.at(-1);
    assert.equal(note.role, "note");
    assert.equal(note.content, "The program ended, so the agent carried on: Type the one-time code npm asks for");
    assert.deepEqual([note.extra.step.id, note.extra.step.state], [7, "program"]);
    assert.ok(note.n > after.messages.at(-2).n);
    const plan = after.steps.findLast((s) => s.kind === "plan").content.split("\n");
    assert.deepEqual(plan.slice(0, 1).concat(plan.slice(3, 5)), ["plan: 3/5 done", "- [x] (owner) Type the one-time code npm asks for", "- [~] Check the registry shows 0.4.2"]);
    assert.equal(after.steps.at(-1).n, Math.max(...after.steps.map((s) => s.n)), "the new plan is the newest step");
    // The list's row moved on too.
    const row = (await get(api + "chat")).conversations.find((c) => c.id === STEP_SESSION);
    assert.deepEqual([row.status, row.live.pending], ["running", null]);
    // Nothing waits any more, so a late "done" is refused.
    assert.equal((await post(base + "/step", { pending: 7, decision: "done" })).status, 409);
  });
});

test("POST step: done ticks the owner's line, cant keeps the reason, and a bad body is refused", async () => {
  await withMock(async (api) => {
    const base = api + "chat/" + STEP_SESSION;
    assert.equal((await post(base + "/step", { pending: 7, decision: "later" })).status, 400);
    assert.equal((await post(base + "/step", { decision: "done" })).status, 400, "the card's id is required");
    assert.equal((await post(base + "/step", { pending: 6, decision: "done" })).status, 409, "another card than the one that waits");
    assert.equal((await post(api + "chat/chat-nope/step", { pending: 7, decision: "done" })).status, 404);
    assert.equal((await post(api + "chat/" + OTHER + "/step", { pending: 7, decision: "done" })).status, 409, "nothing waits there");

    const r = await post(base + "/step", { pending: 7, decision: "done" });
    assert.equal(r.status, 200);
    const said = await r.json();
    assert.deepEqual([said.conversation.status, said.conversation.live.pending, said.conversation.live.status], ["running", null, "running"]);
    const after = await get(base);
    assert.deepEqual([after.messages.at(-1).content, after.messages.at(-1).extra.step.state], ["You did it: Type the one-time code npm asks for", "done"]);
    assert.equal(after.steps.findLast((s) => s.kind === "plan").content.split("\n")[0], "plan: 3/5 done");
  });
  await withMock(async (api) => {
    const base = api + "chat/" + STEP_SESSION;
    const r = await post(base + "/step", { pending: 7, decision: "cant", reason: " My phone is at home " });
    assert.equal(r.status, 200);
    const after = await get(base);
    const note = after.messages.at(-1);
    assert.equal(note.content, "You could not do it: Type the one-time code npm asks for (My phone is at home)");
    assert.deepEqual([note.extra.step.state, note.extra.step.reason], ["cant", "My phone is at home"]);
    assert.equal(after.live.pending, null);
    assert.equal(after.steps.findLast((s) => s.kind === "plan").content.split("\n")[0], "plan: 2/5 done", "the plan is not ticked for a step that was not done");
  });
});

test("a shell opened in another session echoes over the routes, and close ends it", async () => {
  await withMock(async (api) => {
    const base = api + "chat/" + OTHER + "/terminal";
    // A write that does not state the owner's press is refused, whatever it is.
    for (const action of ["open", "input", "resize", "close"]) {
      const r = await post(base + "/" + action, { cols: 80, rows: 24, data: b64("ls\r") }, {});
      assert.equal(r.status, 403, action);
      assert.equal((await r.json()).error, "missing X-Hive-Terminal: yes");
    }
    assert.equal((await get(api + "chat/" + OTHER + "/terminal")).terminal.open, false, "nothing was opened");
    assert.equal((await post(base + "/input", { data: b64("ls\r") })).status, 409);
    assert.equal((await post(base + "/resize", { cols: 80, rows: 24 })).status, 409);
    assert.equal((await post(base + "/open", {})).status, 400);
    assert.deepEqual((await (await post(base + "/open", { cols: 80, rows: 24 })).json()).terminal, { available: true, open: true, why: "", cols: 80, rows: 24 });
    assert.equal((await get(api + "chat/" + OTHER)).live.terminal, true);
    assert.deepEqual(await (await post(base + "/resize", { cols: 132, rows: 43 })).json(), { ok: true });
    await post(base + "/input", { data: b64("pwd\r") });
    const { events } = await readStream(base + "/stream", (ev) => ev.some(([e]) => e === "out"));
    assert.deepEqual([events[0][1].cols, events[0][1].rows, events[0][1].front], [132, 43, ""]);
    assert.equal(text(events[1][1].data), "$ pwd\r\npwd\r\n$ ");
    assert.deepEqual((await (await post(base + "/close", {})).json()).terminal.open, false);
    assert.equal(Boolean((await get(api + "chat/" + OTHER)).live.terminal), false);
  });
});

test("through the team's address: the reason on GET, 403 on the stream and the writes; the card is still answered", async () => {
  await withMock(
    async (api) => {
      const base = api + "chat/" + STEP_SESSION;
      const t = (await get(base + "/terminal")).terminal;
      assert.equal(t.available, false);
      assert.match(t.why, /Mac that runs Hive/);
      assert.equal((await fetch(base + "/terminal/stream")).status, 403);
      const refused = await post(base + "/terminal/open", { cols: 80, rows: 24 });
      assert.equal(refused.status, 403);
      assert.deepEqual(Object.keys(await refused.json()), ["error", "why", "fix"]);
      assert.equal((await post(base + "/step", { pending: 7, decision: "done" })).status, 200, "the card is answered wherever the console is open");
    },
    { MOCK_COMPUTER: "remote" },
  );
});
