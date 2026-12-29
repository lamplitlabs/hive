import assert from "node:assert/strict";
import { register } from "node:module";
import { test } from "node:test";

// mode.ts imports ./inline-script extensionless, the way Next resolves it; the hub's
// test loader resolves that for node --test.
register("../components/project/tsx-test-loader.mjs", import.meta.url);

const {
  MODE_ATTR,
  MODE_BOOT_SCRIPT,
  MODE_KEY,
  MODES,
  applyMode,
  modeForKey,
  modeLabel,
  modeOf,
  otherMode,
  pageAfterSwitch,
  pageInMode,
  parseMode,
  parseStartMode,
  readMode,
  startMode,
  startModeWithin,
  START_WAIT_MS,
  switchWords,
  writeMode,
} = await import("./mode.ts");

const memory = (entries = {}) => {
  const m = new Map(Object.entries(entries));
  return { getItem: (k) => (m.has(k) ? m.get(k) : null), setItem: (k, v) => void m.set(k, v), removeItem: (k) => void m.delete(k), keys: () => [...m.keys()] };
};

const element = () => {
  const attrs = new Map();
  return { setAttribute: (k, v) => void attrs.set(k, v), removeAttribute: (k) => void attrs.delete(k), attrs };
};

test("the console starts in Code and only the one stored word puts it in Work", () => {
  assert.equal(MODE_KEY, "hive.mode");
  assert.equal(readMode(memory()), "code");
  assert.equal(readMode(memory({ [MODE_KEY]: "work" })), "work");
  assert.equal(readMode(memory({ [MODE_KEY]: "code" })), "code");
  assert.equal(readMode(memory({ [MODE_KEY]: "Work" })), "code", "an unknown value reads as the default");
  assert.equal(parseMode(undefined), "code");
  assert.equal(parseMode(null), "code");
  assert.equal(parseMode("both"), "code");
});

test("the owner's start mode is 'last' unless it is one of the two mode words", () => {
  assert.equal(parseStartMode("code"), "code");
  assert.equal(parseStartMode("work"), "work");
  assert.equal(parseStartMode("last"), "last");
  assert.equal(parseStartMode(undefined), "last", "an older hub sends none");
  assert.equal(parseStartMode(null), "last");
  assert.equal(parseStartMode(""), "last");
  assert.equal(parseStartMode("Work"), "last", "an unknown word does not move the console");
  assert.equal(parseStartMode(1), "last");
});

test("the console opens in the owner's preferred mode, or where this browser was left", () => {
  assert.equal(startMode("last", "code"), "code");
  assert.equal(startMode("last", "work"), "work");
  assert.equal(startMode("code", "work"), "code");
  assert.equal(startMode("code", "code"), "code");
  assert.equal(startMode("work", "code"), "work");
  assert.equal(startMode("work", "work"), "work");
  // What the start page does with an org answer, end to end.
  assert.equal(startMode(parseStartMode(undefined), readMode(memory({ [MODE_KEY]: "work" }))), "work");
  assert.equal(startMode(parseStartMode("code"), readMode(memory({ [MODE_KEY]: "work" }))), "code");
  assert.equal(startMode(parseStartMode("work"), readMode(memory())), "work");
});

test("the start page waits a bounded time for the hub's answer and falls back to 'last'", async () => {
  assert.equal(START_WAIT_MS, 1500);
  assert.equal(await startModeWithin(Promise.resolve({ owner_mode: "work" })), "work");
  assert.equal(await startModeWithin(Promise.resolve({ owner_mode: "code" })), "code");
  assert.equal(await startModeWithin(Promise.resolve({ owner_mode: "last" })), "last");
  assert.equal(await startModeWithin(Promise.resolve({})), "last", "an older hub sends no owner_mode");
  assert.equal(await startModeWithin(Promise.resolve(null)), "last");
  assert.equal(await startModeWithin(Promise.reject(new Error("hub down"))), "last", "a failed read forwards as before");
  // A hub that never answers: the wait ends by itself.
  const began = Date.now();
  assert.equal(await startModeWithin(new Promise(() => {}), 20), "last");
  assert.ok(Date.now() - began < 1000, "the wait is the one asked for");
  // An answer that comes after the wait does not change what was decided.
  let late;
  const slow = new Promise((resolve) => (late = resolve));
  const decided = startModeWithin(slow, 10);
  assert.equal(await decided, "last");
  late({ owner_mode: "work" });
  assert.equal(await decided, "last");
});

test("choosing Work writes the key and choosing Code removes it", () => {
  const storage = memory();
  writeMode(storage, "work");
  assert.deepEqual(storage.keys(), ["hive.mode"]);
  assert.equal(readMode(storage), "work");
  writeMode(storage, "code");
  assert.deepEqual(storage.keys(), [], "Code and untouched read the same");
  assert.equal(readMode(storage), "code");
});

test("the mark on the page follows the mode", () => {
  const html = element();
  applyMode(html, "work");
  assert.equal(html.attrs.get(MODE_ATTR), "work");
  applyMode(html, "code");
  assert.equal(html.attrs.has(MODE_ATTR), false);
});

test("the boot script marks the page before paint and survives a storage that throws", () => {
  const run = (storage) => {
    const html = element();
    new Function("localStorage", "document", MODE_BOOT_SCRIPT)(storage, { documentElement: html });
    return html.attrs.get(MODE_ATTR);
  };
  assert.equal(run(memory({ [MODE_KEY]: "work" })), "work");
  assert.equal(run(memory()), undefined);
  assert.equal(run(memory({ [MODE_KEY]: "code" })), undefined);
  assert.equal(run({ getItem() { throw new Error("blocked"); } }), undefined);
});

test("a session without a mode is a Code session", () => {
  assert.equal(modeOf({ mode: "work" }), "work");
  assert.equal(modeOf({ mode: "code" }), "code");
  assert.equal(modeOf({}), "code", "an older hub sends none");
  assert.equal(modeOf({ mode: "" }), "code");
  assert.equal(modeOf(null), "code");
  assert.equal(modeOf(undefined), "code");
});

test("the switch has two sides, Code first, and the palette names the flip", () => {
  assert.deepEqual(MODES.map((m) => m.id), ["code", "work"]);
  assert.deepEqual(MODES.map((m) => m.label), ["Code", "Work"]);
  for (const m of MODES) assert.ok(m.hint.length > 10, m.id + " says what it is for");
  assert.equal(otherMode("code"), "work");
  assert.equal(otherMode("work"), "code");
  assert.equal(modeLabel("work"), "Work");
  assert.equal(switchWords("code"), "Switch to Work");
  assert.equal(switchWords("work"), "Switch to Code");
});

test("the arrows flip the switch, Home and End pick a side, other keys do nothing", () => {
  for (const key of ["ArrowRight", "ArrowDown", "ArrowLeft", "ArrowUp"]) {
    assert.equal(modeForKey(key, "code"), "work", key);
    assert.equal(modeForKey(key, "work"), "code", key);
  }
  assert.equal(modeForKey("Home", "work"), "code");
  assert.equal(modeForKey("End", "code"), "work");
  assert.equal(modeForKey("Tab", "code"), null);
  assert.equal(modeForKey("a", "work"), null);
});

test("flipping the switch leaves a page the new mode does not have", () => {
  // Sessions' list is in both; an open session belongs to one mode.
  assert.equal(pageAfterSwitch("/chat/", false, "work"), null);
  assert.equal(pageAfterSwitch("/chat/", true, "work"), "/chat/");
  assert.equal(pageAfterSwitch("/chat/", true, "code"), "/chat/");
  assert.equal(pageAfterSwitch("/", false, "work"), null);
  // Work has no tasks, projects or More pages.
  assert.equal(pageAfterSwitch("/tasks/", false, "work"), "/chat/");
  assert.equal(pageAfterSwitch("/project/", false, "work"), "/chat/");
  assert.equal(pageAfterSwitch("/records/", false, "work"), "/chat/");
  assert.equal(pageAfterSwitch("/automations/", false, "work"), "/chat/");
  // Reports, Tools, Memory and Settings are in both.
  assert.equal(pageAfterSwitch("/reports/", false, "work"), null);
  assert.equal(pageAfterSwitch("/reports/", false, "code"), null);
  assert.equal(pageAfterSwitch("/connections/", false, "work"), null);
  assert.equal(pageAfterSwitch("/connections/", false, "code"), null);
  assert.equal(pageAfterSwitch("/memory/", false, "work"), null);
  assert.equal(pageAfterSwitch("/memory/", false, "code"), null);
  assert.equal(pageAfterSwitch("/memory", false, "work"), null);
  assert.equal(pageAfterSwitch("/settings/", false, "work"), null);
  assert.equal(pageAfterSwitch("/settings/harness/", false, "code"), null);
  // Files is Work's.
  assert.equal(pageAfterSwitch("/files/", false, "work"), null);
  assert.equal(pageAfterSwitch("/files/", false, "code"), "/chat/");
  assert.equal(pageAfterSwitch("/tasks/", false, "code"), null);
  // A prefix is not a page: /filesystem is not /files.
  assert.equal(pageAfterSwitch("/chatter/", false, "work"), "/chat/");
  assert.equal(pageAfterSwitch("/memoryless/", false, "work"), "/chat/");
});

test("a page is in a mode when that mode's sidebar leads to it", () => {
  assert.equal(pageInMode("/files/", "work"), true);
  assert.equal(pageInMode("/files/", "code"), false);
  assert.equal(pageInMode("/tasks/", "work"), false);
  assert.equal(pageInMode("/tasks/", "code"), true);
  assert.equal(pageInMode("/reports/", "work"), true);
  assert.equal(pageInMode("/reports/", "code"), true);
  assert.equal(pageInMode("/connections/", "work"), true);
  assert.equal(pageInMode("/connections/", "code"), true);
  assert.equal(pageInMode("/memory/", "work"), true);
  assert.equal(pageInMode("/memory/", "code"), true);
  assert.equal(pageInMode("/settings/", "work"), true);
  assert.equal(pageInMode("/", "work"), true);
});
