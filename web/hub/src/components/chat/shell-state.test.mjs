import assert from "node:assert/strict";
import { test } from "node:test";
import {
  COMMANDS_BAR,
  HIDDEN_WORDS,
  PHONE_KEYS,
  SHELL_WORDS,
  STEP_WORDS,
  base64Of,
  bytesOf,
  checklistTitle,
  closedWords,
  createTyper,
  doneCount,
  hidesStepRow,
  keyName,
  keyboardBar,
  planItems,
  readFrames,
  retryDelay,
  shellFoot,
  shellSize,
  shellView,
  showsWho,
  startedOver,
  stepHead,
  stepInShell,
  stepLine,
  stepNote,
  stepRow,
  stepWhere,
  takeOut,
  terminalExit,
  terminalStep,
} from "./shell-state.ts";

const STEP = "Type the one-time code npm asks for";
const PLAN = ["plan: 2/5 done", "- [x] Run the tests", "- [x] Build the package", "- [~] (owner) " + STEP, "- [ ] Check the registry shows 0.4.2", "- [ ] Tag the release and write the notes"].join("\n");
const card = { kind: "step", id: 7, step: STEP, why: "npm wants the 6-digit code.", command: "npm publish", until: "program" };
const text = (bytes) => new TextDecoder().decode(bytes);
const b64 = (s) => Buffer.from(s, "utf8").toString("base64");

test("planItems reads whose each line is and never shows the mark", () => {
  const items = planItems(PLAN);
  assert.deepEqual(
    items.map((it) => [it.status, it.who, it.text]),
    [
      ["done", "agent", "Run the tests"],
      ["done", "agent", "Build the package"],
      ["doing", "you", STEP],
      ["todo", "agent", "Check the registry shows 0.4.2"],
      ["todo", "agent", "Tag the release and write the notes"],
    ],
  );
  assert.equal(doneCount(items), 2);
  assert.equal(showsWho(items), true);
  assert.equal(checklistTitle(items), "Working together");
  // A plan with no step of the owner's reads as it always did.
  const own = planItems("plan: 0/2 done\n- [ ] Read the code\n- [~] Write the fix");
  assert.deepEqual(own.map((it) => it.who), ["agent", "agent"]);
  assert.equal(showsWho(own), false);
  assert.equal(checklistTitle(own), "Plan");
  // Only the mark at the start of a line counts, and only that word.
  assert.deepEqual(planItems("- [ ] Ask (owner) for the code\n- [ ] (you) not a mark\n- [x] (owner)   Sign in").map((it) => [it.who, it.text]), [
    ["agent", "Ask (owner) for the code"],
    ["agent", "(you) not a mark"],
    ["you", "Sign in"],
  ]);
  assert.deepEqual(planItems(""), []);
  assert.deepEqual(planItems("plan: nothing yet"), []);
});

test("the card's head names the step's place in the plan", () => {
  const items = planItems(PLAN);
  assert.equal(stepLine(items, STEP), 2);
  assert.equal(stepHead(items, STEP), "Your turn · step 3 of 5");
  // Worded differently on the card: the owner's line that is not done yet.
  assert.equal(stepHead(items, "Enter the code"), "Your turn · step 3 of 5");
  // No plan, or a plan without a line of the owner's: just whose turn it is.
  assert.equal(stepHead([], STEP), "Your turn");
  assert.equal(stepHead(planItems("- [~] Run the tests"), STEP), "Your turn");
  // A line of the owner's that is done is not the one that waits.
  const two = planItems("- [x] (owner) Sign in\n- [~] (owner) Type the code");
  assert.equal(stepLine(two, "Sign in"), 1);
  assert.equal(stepHead(two, "Type the code"), "Your turn · step 2 of 2");
});

test("the card says where the step is done and what happens after", () => {
  assert.deepEqual(stepWhere(card), { terminal: true, then: "The agent carries on by itself once npm ends." });
  assert.deepEqual(stepWhere({ command: "ssh-add ~/.ssh/key", until: "you" }), { terminal: true, then: "Say done when you have, and the agent carries on." });
  assert.deepEqual(stepWhere({ command: "", until: "you" }), { terminal: false, then: "Say done when you have, and the agent carries on." });
  // "program" needs a command to wait on; without one the owner says done.
  assert.equal(stepWhere({ command: "  ", until: "program" }).terminal, false);
});

test("a step's rows in the transcript are one plain line each", () => {
  const note = (state, over = {}) => stepNote({ step: { id: 7, state, step: STEP, ...over } });
  assert.deepEqual(stepRow(note("asked")), { tone: "you", lead: "Your step", step: STEP, reason: "" });
  assert.deepEqual(stepRow(note("done")), { tone: "done", lead: "You did it", step: STEP, reason: "" });
  assert.deepEqual(stepRow(note("program")), { tone: "done", lead: "The program ended, so the agent carried on", step: STEP, reason: "" });
  assert.deepEqual(stepRow(note("cant", { reason: " My phone is at home " })), { tone: "cant", lead: "You could not do it", step: STEP, reason: "My phone is at home" });
  assert.equal(stepRow(note("cant")).reason, "");
  // Any other row is not a step's.
  for (const extra of [null, undefined, {}, { step: "x" }, { step: { id: "7", state: "done", step: STEP } }, { tool: "bash" }]) assert.equal(stepNote(extra), null);
  // The asked row is left out while its card waits; every other row shows.
  assert.equal(hidesStepRow(note("asked"), card), true);
  assert.equal(hidesStepRow(note("asked"), { ...card, id: 8 }), false);
  assert.equal(hidesStepRow(note("asked"), null), false);
  assert.equal(hidesStepRow(note("asked"), { kind: "question", id: 7 }), false);
  assert.equal(hidesStepRow(note("done"), card), false);
  assert.equal(hidesStepRow(null, card), false);
});

test("a terminal step reads in plain words, and its exit is not the program's", () => {
  assert.deepEqual(terminalStep("type npm publish"), { words: "Typed in the shared terminal", subject: "npm publish" });
  assert.deepEqual(terminalStep("key ctrl+c"), { words: "Pressed a key in the shared terminal", subject: "Ctrl+C" });
  assert.deepEqual(terminalStep("read"), { words: "Read the shared terminal", subject: "" });
  assert.deepEqual(terminalStep(""), { words: "Used the shared terminal", subject: "" });
  assert.equal(keyName("enter"), "Enter");
  assert.equal(keyName("ctrl+shift+p"), "Ctrl+Shift+P");
  assert.equal(terminalExit(0), null, "0 says the call worked, not that the program ended well");
  assert.equal(terminalExit(null), null);
  assert.deepEqual(terminalExit(1), { text: "refused", bad: true });
});

test("the Terminal tab shows the shell when one is live or a step waits in it", () => {
  assert.equal(shellView({ terminal: true, pending: null, picked: null }), "shell");
  assert.equal(shellView({ terminal: undefined, pending: card, picked: null }), "shell");
  assert.equal(shellView({ terminal: false, pending: null, picked: null }), "commands");
  assert.equal(shellView({ terminal: undefined, pending: null, picked: null }), "commands", "an older hub says nothing: as before");
  // A step with nothing started in the shell, or another card, opens nothing.
  assert.equal(shellView({ terminal: false, pending: { ...card, command: "" }, picked: null }), "commands");
  assert.equal(shellView({ terminal: false, pending: { kind: "approval", id: 1 }, picked: null }), "commands");
  // The owner's pick wins either way.
  assert.equal(shellView({ terminal: true, pending: card, picked: "commands" }), "commands");
  assert.equal(shellView({ terminal: false, pending: null, picked: "shell" }), "shell");
  assert.equal(stepInShell(card), true);
  assert.equal(stepInShell({ ...card, command: " " }), false);
  assert.equal(stepInShell(null), false);
});

test("the bar says who has the keyboard", () => {
  assert.deepEqual(keyboardBar({ step: true }), { tone: "you", lead: "You have the keyboard", rest: "the agent waits", giveBack: true, hidden: "" });
  assert.deepEqual(keyboardBar({ step: false, typing: "agent" }), { tone: "agent", lead: "The agent is typing", rest: "you can type too", giveBack: false, hidden: "" });
  assert.deepEqual(keyboardBar({ step: false, typing: "" }), { tone: "shared", lead: "Shared shell", rest: "you and the agent both type here", giveBack: false, hidden: "" });
  // The owner's turn comes first, whatever the agent last typed.
  assert.equal(keyboardBar({ step: true, typing: "agent" }).tone, "you");
  // No shell runs (it ended, or none was started): the bar does not call it a shared shell.
  assert.deepEqual(keyboardBar({ step: false, open: false, typing: "agent", hidden: true }), { tone: "off", lead: "No shell is running", rest: "start one to type here", giveBack: false, hidden: "" });
  assert.equal(keyboardBar({ step: false, open: true }).tone, "shared");
  assert.equal(keyboardBar({ step: false }).tone, "shared", "before the stream said anything");
  assert.equal(keyboardBar({ step: true, open: false }).tone, "you", "a step of the owner's still shows as theirs");
  // A password prompt adds its line to each of them.
  for (const s of [{ step: true }, { step: false, typing: "agent" }, { step: false }]) assert.equal(keyboardBar({ ...s, hidden: true }).hidden, HIDDEN_WORDS);
  assert.equal(HIDDEN_WORDS, "What you type now is not shown");
  assert.equal(STEP_WORDS.giveBack, "Give it back");
  assert.equal(COMMANDS_BAR.lead, "Commands the agent ran");
});

test("the words under the shell and for a shell that ended", () => {
  assert.equal(shellFoot({ connected: true, front: "npm" }), "Live shell · npm is running");
  assert.equal(shellFoot({ connected: true, front: "" }), "Live shell");
  assert.equal(shellFoot({ connected: false, front: "npm" }), "Reconnecting…");
  assert.equal(closedWords(0), "The shell ended.");
  assert.equal(closedWords(null), "The shell ended.");
  assert.equal(closedWords(130), "The shell ended (exit 130).");
  // The owner is told where they type that the agent reads the terminal.
  assert.equal(SHELL_WORDS.hint, "Type as in any terminal. The agent reads what it prints.");
});

test("no word a person reads uses a long dash as a pause", () => {
  const words = [...Object.values(STEP_WORDS), HIDDEN_WORDS, COMMANDS_BAR.lead, COMMANDS_BAR.rest, stepWhere(card).then, closedWords(1), shellFoot({ connected: true, front: "npm" })];
  for (const w of words) assert.equal(/[—–]/.test(w), false, w);
});

test("the phone keys send what a keyboard would", () => {
  const sent = Object.fromEntries(PHONE_KEYS.map((k) => [k.name, k.send]));
  assert.deepEqual(sent, { Enter: "\r", "Ctrl+C": "\x03", Tab: "\t", Esc: "\x1b", "←": "\x1b[D", "↑": "\x1b[A", "↓": "\x1b[B", "→": "\x1b[C" });
  for (const k of PHONE_KEYS) assert.ok(k.label.length > 2, "each key has a spoken name: " + k.name);
  assert.deepEqual(PHONE_KEYS.filter((k) => k.app).map((k) => k.app), ["\x1bOD", "\x1bOA", "\x1bOB", "\x1bOC"]);
});

test("readFrames takes whole frames and keeps the unfinished tail", () => {
  const state = { open: true, cols: 100, rows: 30, front: "npm", hidden: false, typing: "", at: 12 };
  const whole = "event: state\ndata: " + JSON.stringify(state) + "\n\n: ping\n\nevent: out\ndata: " + JSON.stringify({ at: 0, data: b64("hi") }) + "\n\nevent: clo";
  const r = readFrames(whole);
  assert.deepEqual(r.events, [{ event: "state", data: state }, { event: "out", data: { at: 0, data: b64("hi") } }]);
  assert.equal(r.rest, "event: clo");
  // The tail joins what arrives next; CRLF frames read the same.
  const next = readFrames(r.rest + 'sed\r\ndata: {"exit":null}\r\n\r\n');
  assert.deepEqual(next.events, [{ event: "closed", data: { exit: null } }]);
  assert.equal(next.rest, "");
  // Not JSON, no event name, a comment alone: nothing, and nothing thrown.
  assert.deepEqual(readFrames("event: out\ndata: {oops\n\ndata: {}\n\n: ping\n\n").events, []);
  assert.deepEqual(readFrames(""), { events: [], rest: "" });
});

test("base64 goes both ways, also for bytes that are not text", () => {
  const all = Uint8Array.from({ length: 256 }, (_, i) => i);
  assert.deepEqual([...bytesOf(base64Of(all))], [...all]);
  assert.equal(base64Of(new TextEncoder().encode("ü\r")), Buffer.from("ü\r", "utf8").toString("base64"));
  assert.equal(bytesOf("").length, 0);
  const big = new Uint8Array(200000).fill(65);
  assert.equal(bytesOf(base64Of(big)).length, 200000, "a large paste does not overflow the call stack");
});

test("takeOut draws each byte once, also after a reconnect that replays some", () => {
  // In order: all of it.
  let r = takeOut(0, { at: 0, data: b64("Enter OTP: ") });
  assert.deepEqual([text(r.bytes), r.reset, r.at], ["Enter OTP: ", false, 11]);
  r = takeOut(11, { at: 11, data: b64("482") });
  assert.deepEqual([text(r.bytes), r.at], ["482", 14]);
  // Replayed from before what is drawn: only the new part.
  r = takeOut(14, { at: 11, data: b64("482\r\n+ ok") });
  assert.deepEqual([text(r.bytes), r.at], ["\r\n+ ok", 20]);
  // All of it drawn already: nothing, and the offset stays.
  r = takeOut(20, { at: 0, data: b64("Enter OTP: ") });
  assert.deepEqual([r.bytes.length, r.reset, r.at], [0, false, 20]);
  // Reset: clear and draw everything sent, wherever it starts.
  r = takeOut(20, { at: 500, data: b64("$ "), reset: true });
  assert.deepEqual([text(r.bytes), r.reset, r.at], ["$ ", true, 502]);
  // A new shell starts over below the old offset: its reset still draws.
  r = takeOut(502, { at: 0, data: b64("$ "), reset: true });
  assert.deepEqual([text(r.bytes), r.reset, r.at], ["$ ", true, 2]);
  // Nothing drawn yet (or just cleared): whatever comes is taken whole.
  r = takeOut(null, { at: 9000, data: b64("kept tail") });
  assert.deepEqual([text(r.bytes), r.reset, r.at], ["kept tail", false, 9009]);
  // A chunk that ends inside a character stays bytes: the halves join in the terminal.
  const euro = new TextEncoder().encode("€");
  const half = takeOut(0, { at: 0, data: Buffer.from(euro.subarray(0, 2)).toString("base64") });
  const rest = takeOut(half.at, { at: 2, data: Buffer.from(euro.subarray(2)).toString("base64") });
  assert.equal(text(Uint8Array.from([...half.bytes, ...rest.bytes])), "€");
});

test("a hub that started over is noticed by its lower offset", () => {
  assert.equal(startedOver(5000, { at: 12 }), true);
  assert.equal(startedOver(5000, { at: 5000 }), false);
  assert.equal(startedOver(5000, { at: 5200 }), false, "ahead of us: bytes are on their way");
  assert.equal(startedOver(null, { at: 0 }), false, "nothing drawn: nothing to clear");
});

test("the stream is tried again sooner at first, never slower than every 10 s", () => {
  assert.deepEqual([0, 1, 2, 3, 4, 9, 99].map(retryDelay), [1000, 2000, 4000, 8000, 10000, 10000, 10000]);
});

test("typing sends one request at a time and batches what is typed meanwhile", async () => {
  const sent = [];
  const gates = [];
  let flying = 0;
  let most = 0;
  const typer = createTyper((data) => {
    sent.push(Buffer.from(data, "base64").toString("utf8"));
    most = Math.max(most, ++flying);
    return new Promise((ok) => gates.push(() => (flying--, ok())));
  });
  const settle = () => new Promise((ok) => setTimeout(ok, 0));
  typer.type("4");
  typer.type("8");
  typer.type("2");
  typer.type("");
  await settle();
  assert.deepEqual(sent, ["4"], "the first key leaves at once; the next wait for it");
  assert.equal(typer.busy(), true);
  gates.shift()();
  await settle();
  assert.deepEqual(sent, ["4", "82"], "what was typed meanwhile leaves together, in order");
  typer.type("\r");
  gates.shift()();
  await settle();
  assert.deepEqual(sent, ["4", "82", "\r"]);
  gates.shift()();
  await settle();
  assert.equal(most, 1, "never two requests in flight");
  assert.equal(typer.busy(), false);
  // Idle again: the next key leaves at once.
  typer.type("ü");
  await settle();
  assert.equal(sent.at(-1), "ü", "text travels as UTF-8");
  gates.shift()();
});

test("a failed request drops what waited and says so once; typing works again after", async () => {
  const sent = [];
  const failures = [];
  let fail = true;
  const typer = createTyper(
    async (data) => {
      sent.push(Buffer.from(data, "base64").toString("utf8"));
      if (fail) throw new Error("409");
    },
    (e) => failures.push(e.message),
  );
  typer.type("a");
  typer.type("b");
  await new Promise((ok) => setTimeout(ok, 0));
  assert.deepEqual(sent, ["a"], "keys typed into a shell that is gone do not arrive later");
  assert.deepEqual(failures, ["409"]);
  fail = false;
  typer.type("c");
  await new Promise((ok) => setTimeout(ok, 0));
  assert.deepEqual(sent, ["a", "c"]);
  // Mouse reports are raw bytes, one per character.
  typer.binary("\x1b[M\xe0");
  await new Promise((ok) => setTimeout(ok, 0));
  assert.deepEqual([...Buffer.from(sent.at(-1), "latin1")].length > 0, true);
});

test("the size told to the shell is whole numbers the hub takes", () => {
  assert.deepEqual(shellSize(100, 30), { cols: 100, rows: 30 });
  assert.deepEqual(shellSize(100.9, 30.2), { cols: 100, rows: 30 });
  for (const [c, r] of [[0, 0], [1, 30], [NaN, 30], [100, Infinity], [1001, 30]]) assert.equal(shellSize(c, r), null);
});
