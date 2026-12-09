import assert from "node:assert/strict";
import { test } from "node:test";
import {
  addTargets,
  countWords,
  dayWords,
  fileHint,
  fileTitle,
  isWorkKind,
  keepsWorkMemory,
  learnHelp,
  learnLine,
  learnOf,
  matchEntries,
  orderFiles,
  summaryLine,
  textRoom,
  totalOf,
  WORK_FILE_TITLE,
  workSummaryLine,
} from "./memory.ts";

const entry = (day, text) => ({ day, text, line: day ? "[" + day + "] " + text : text });
const file = (key, kind, project, entries = [], over = {}) => ({
  key,
  kind,
  project,
  scope: kind === "user" ? "user" : "project",
  path: "~/.hive/memory/" + key + ".md",
  exists: entries.length > 0,
  size: entries.length * 40,
  updated_at: entries.length ? "2026-11-01T10:00:00Z" : "",
  entries,
  ...over,
});

const user = file("user", "user", "", [entry("2026-10-01", "prefers short replies")]);
const shared = file("conversations", "conversations", "");
const demo = file("demo-app", "project", "demo-app", [
  entry("2026-10-20", "tests need cargo test -p app"),
  entry("", "hand written, no date"),
  entry("2026-10-28", "the API lives in crates/api"),
]);
const quiet = file("quiet-app", "project", "quiet-app");
const orphan = file("old-project", "project", "", [entry("2026-03-04", "gone but remembered")]);

test("files are named for a person and explained in one line", () => {
  assert.equal(fileTitle(user), "You, in every project");
  assert.equal(fileTitle(shared), "Sessions without a project");
  assert.equal(fileTitle(demo), "demo-app");
  assert.equal(fileTitle(orphan), "old-project");
  assert.match(fileHint(user), /every run on every project/);
  assert.match(fileHint(shared), /not attached to a project/);
  assert.match(fileHint(demo), /this project/);
  assert.match(fileHint(orphan), /No project goes by this key/);
});

test("the order is you, conversations, projects with entries, quiet projects, then orphans", () => {
  const all = orderFiles([orphan, quiet, demo, shared, user], false).map((f) => f.key);
  assert.deepEqual(all, ["user", "conversations", "demo-app", "quiet-app", "old-project"]);
  const some = orderFiles([orphan, quiet, demo, shared, user], true).map((f) => f.key);
  assert.deepEqual(some, ["user", "demo-app", "old-project"], "empty files drop out but the user's stays");
});

test("search needs every word, ignores case, and newest first flips the file order", () => {
  assert.equal(matchEntries(demo, "", false)[0].text, "tests need cargo test -p app");
  assert.equal(matchEntries(demo, "", true)[0].text, "the API lives in crates/api");
  assert.deepEqual(
    matchEntries(demo, "CARGO app", false).map((e) => e.text),
    ["tests need cargo test -p app"],
  );
  assert.deepEqual(matchEntries(demo, "2026-10-28", false).map((e) => e.text), ["the API lives in crates/api"], "the day is searchable");
  assert.deepEqual(matchEntries(demo, "nothing here", false), []);
});

test("counts and the summary read as sentences", () => {
  assert.equal(countWords(0), "nothing yet");
  assert.equal(countWords(1), "1 memory");
  assert.equal(countWords(1234), "1,234 memories");
  const files = [user, shared, demo, quiet, orphan];
  assert.equal(
    summaryLine({ on: true, total: 5, files, dir: "~/.hive/memory" }),
    "5 memories across 3 files, read into every run's prompt in ~/.hive/memory.",
  );
  assert.match(summaryLine({ on: true, total: 0, files: [shared, quiet], dir: "~/.hive/memory" }), /^Nothing remembered yet/);
  assert.match(summaryLine({ on: false, total: 5, files, dir: "~/.hive/memory" }), /^Memory is off.*5 memories still on disk/);
  assert.match(summaryLine({ on: false, total: 0, files: [], dir: "~/.hive/memory" }), /^Memory is off.*Nothing is stored/);
});

test("the Add box offers the user's file first and skips orphans that are gone from disk", () => {
  const gone = file("vanished", "project", "", [], { exists: false });
  const targets = addTargets([orphan, gone, quiet, demo, shared, user]);
  assert.deepEqual(
    targets.map((t) => t.value),
    ["user", "conversations", "demo-app", "quiet-app", "old-project"],
  );
  assert.equal(targets[0].label, "You, in every project");
});

test("the text limit counts the one-line form the hub keeps", () => {
  assert.deepEqual(textRoom("  two   words ", 600), { left: 591, over: false });
  assert.deepEqual(textRoom("x".repeat(601), 600), { left: -1, over: true });
  assert.equal(textRoom("", 600).left, 600);
});

test("a day reads as a date and a missing one as nothing", () => {
  assert.equal(dayWords("2026-01-02"), "Jan 2, 2026");
  assert.equal(dayWords(""), "");
  assert.equal(dayWords("not-a-day"), "");
});

// ----- Work mode ------------------------------------------------------------

const workAll = file("work-sessions", "work", "", [entry("2026-12-01", "reports go in A4, one page")]);
const taxes = file("work-project-wp-002", "work-project", "Taxes 2026", [entry("2026-12-02", "the accountant is Ms Rao"), entry("2026-12-03", "receipts live in Scans")], { work_project: "WP-002" });
const move = file("work-project-wp-001", "work-project", "House move", [], { work_project: "WP-001" });

test("Work's two kinds are named and explained in Work's words", () => {
  assert.equal(WORK_FILE_TITLE, "Every Work session");
  assert.equal(fileTitle(workAll), "Every Work session");
  assert.equal(fileTitle(taxes), "Taxes 2026", "a Work project's file goes by the project's name");
  assert.equal(fileTitle(move), "House move");
  assert.equal(fileTitle(user), "You, in every project", "the user's file is titled as before");
  assert.equal(fileHint(workAll), "What all your Work sessions know about you and how you like desk work done.");
  assert.equal(fileHint(taxes), "What the sessions of this project share.");
  assert.equal(isWorkKind("work"), true);
  assert.equal(isWorkKind("work-project"), true);
  assert.equal(isWorkKind("project"), false);
  assert.equal(isWorkKind("user"), false);
  assert.equal(isWorkKind("conversations"), false);
});

test("Code's order and Add box leave Work's two kinds out", () => {
  const all = [orphan, quiet, demo, move, taxes, workAll, shared, user];
  assert.deepEqual(orderFiles(all, false).map((f) => f.key), ["user", "conversations", "demo-app", "quiet-app", "old-project"]);
  assert.deepEqual(addTargets(all).map((t) => t.value), ["user", "conversations", "demo-app", "quiet-app", "old-project"]);
});

test("the summary counts only the files it is given", () => {
  const codeFiles = [user, shared, demo, quiet, orphan];
  const workFiles = [workAll, taxes, move, user];
  assert.equal(totalOf(codeFiles), 5);
  assert.equal(totalOf(workFiles), 4);
  assert.equal(totalOf([]), 0);
  // The hub's total covers every file; Code's sentence counts Code's alone.
  assert.equal(summaryLine({ on: true, total: 8, files: codeFiles, dir: "~/.hive/memory" }), "5 memories across 3 files, read into every run's prompt in ~/.hive/memory.");
  assert.equal(workSummaryLine({ on: true, files: workFiles }), "4 memories, read by your Work sessions when they start.");
  assert.equal(workSummaryLine({ on: true, files: [workAll, move] }), "1 memory, read by your Work sessions when they start.");
  // The hub's other files (conversations, Code projects) are not handed in, so they are not counted.
  assert.equal(workSummaryLine({ on: true, files: [workAll, taxes, move, user, shared, demo].filter((f) => isWorkKind(f.kind) || f.kind === "user") }), "4 memories, read by your Work sessions when they start.");
  assert.equal(workSummaryLine({ on: true, files: [move, file("work-sessions", "work", "")] }), "Nothing remembered yet. What is kept here, your Work sessions read when they start.");
  // With memory off the page's notice says so; the sentence says what is still there.
  assert.equal(workSummaryLine({ on: false, files: workFiles }), "4 memories are still kept.");
  assert.equal(workSummaryLine({ on: false, files: [workAll] }), "1 memory is still kept.");
  assert.equal(workSummaryLine({ on: false, files: [] }), "Nothing is kept.");
  // Work's sentence names no folder, no prompt and no "files" (Files is a page of its own in Work).
  assert.doesNotMatch(workSummaryLine({ on: true, files: workFiles }), /prompt|\.hive|run's|file/);
});

test("the line under Work's summary says who adds to the files, and names work.learn only when it is known to be off", () => {
  const on = "Hive adds to these by itself, as sessions learn things that will still matter in months. You can add or forget a fact yourself.";
  assert.equal(learnLine(undefined), on, "unknown reads as the default and names no setting");
  assert.equal(learnLine("on"), on);
  assert.match(learnLine("off"), /^Hive is not adding to these by itself: Keep what Work sessions learn is off in Settings\. You can still add or forget a fact yourself\.$/);
  assert.equal(learnLine("on", false), "", "with memory off the notice says it");
  assert.equal(learnLine("off", false), "");
  // A hub from before Work memory lists no Work file and learns nothing: the line is not claimed.
  assert.equal(keepsWorkMemory([user, shared, workAll, move]), true);
  assert.equal(keepsWorkMemory([file("work-sessions", "work", "")]), true, "listed also when empty");
  assert.equal(keepsWorkMemory([user, shared, demo]), false);
  assert.equal(keepsWorkMemory([]), false);
  assert.equal(learnLine(undefined, keepsWorkMemory([user])), "");
  assert.equal(learnOf([{ name: "work.learn", value: "off" }]), "off");
  assert.equal(learnOf([{ name: "harness.memory", value: "on" }, { name: "work.learn", value: "on" }]), "on");
  assert.equal(learnOf([{ name: "harness.memory", value: "on" }]), undefined, "an older hub has no such setting");
  assert.equal(learnOf([{ name: "work.learn", value: "maybe" }]), undefined);
  assert.equal(learnOf(undefined), undefined, "the settings are not loaded yet");
  assert.equal(learnOf(null), undefined);
});

test("'How memory works' never says Hive keeps things while it does not, and points at the setting only when it is known", () => {
  const how = "fter a reply, Hive asks whether the exchange taught something that will still matter in months and keeps it here as one line; the session shows what it remembered";
  assert.deepEqual(learnHelp(undefined), { text: "A" + how + ".", pointer: "" }, "unknown: the default, no setting named");
  assert.deepEqual(learnHelp("on"), { text: "A" + how + ".", pointer: "You can switch that off under" });
  assert.deepEqual(learnHelp("off"), { text: "Hive can add to these by itself: a" + how + ". That is off now.", pointer: "Turn it on under" });
  assert.deepEqual(learnHelp("on", false), { text: "While memory is on: a" + how + ".", pointer: "" }, "memory off: the notice leads to Settings");
  assert.deepEqual(learnHelp("off", false), learnHelp(undefined, false));
});
