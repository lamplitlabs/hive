import assert from "node:assert/strict";
import { test } from "node:test";

const { MEMORY_REFRESH_MS, choiceNote, chosenFile, composerWords, emptyWords, fileChoices, fileNote, fileParam, keptNote, linkStep, modeOfFile, namedFile, nextParams, searchWords, shownEntries, shownFiles, sourceOf, sourceWords, undoNote, undoOffer, workHint, writeTarget } =
  await import("./memory-state.ts");

const entry = (day, text) => ({ day, text, line: day ? "[" + day + "] " + text : text });
const file = (key, kind, project, entries = [], extra = {}) => ({
  key,
  kind,
  project,
  path: "~/.hive/memory/" + key + ".md",
  exists: entries.length > 0,
  size: entries.length * 40,
  updated_at: entries.length ? "2026-11-05T10:00:00Z" : "",
  entries,
  ...extra,
});

const FILES = [
  file("hive", "project", "hive", []),
  file("demo-app", "project", "demo-app", [entry("2026-10-01", "Uses pnpm"), entry("", "Hand-written line")]),
  file("old-shop", "project", "", [entry("2026-01-01", "Gone project")]),
  file("conversations", "conversations", "", [entry("2026-10-20", "From a session")]),
  file("user", "user", "", [entry("2026-09-01", "Short replies")]),
  file("alpha", "project", "alpha", [entry("2026-10-02", "Alpha fact")]),
];

test("fileParam names the user's file 'user', the sessions file 'none' and a project by its key", () => {
  assert.equal(fileParam({ key: "user", kind: "user" }), "user");
  assert.equal(fileParam({ key: "conversations", kind: "conversations" }), "none");
  assert.equal(fileParam({ key: "demo-app", kind: "project" }), "demo-app");
});

test("chosenFile resolves ?file=, falls back to the older ?key=, then to the user's file", () => {
  assert.equal(chosenFile(FILES, "none").key, "conversations");
  assert.equal(chosenFile(FILES, "demo-app").key, "demo-app");
  assert.equal(chosenFile(FILES, "user").key, "user");
  assert.equal(chosenFile(FILES, null, "conversations").key, "conversations");
  assert.equal(chosenFile(FILES, null, null).key, "user");
  assert.equal(chosenFile(FILES, "no-such-file").key, "user");
  assert.equal(chosenFile([], "user"), null);
  const noUser = FILES.filter((f) => f.kind !== "user");
  assert.equal(chosenFile(noUser, "nothing").key, "hive");
});

test("fileChoices lists You, then the sessions file, then projects (with entries first, alphabetical), then orphans", () => {
  const c = fileChoices(FILES);
  assert.deepEqual(
    c.map((x) => [x.title, x.param, x.icon, x.count]),
    [
      ["You", "user", "user", 1],
      ["Sessions without a project", "none", "sessions", 1],
      ["alpha", "alpha", "project", 1],
      ["demo-app", "demo-app", "project", 2],
      ["hive", "hive", "project", 0],
      ["old-shop", "old-shop", "orphan", 1],
    ],
  );
});

test("sourceOf: a line kept from this page or written by hand is yours, the sessions file's lines are a session's, the rest an agent's", () => {
  const project = { kind: "project" };
  assert.equal(sourceOf(entry("2026-10-01", "x"), project), "agent");
  assert.equal(sourceOf(entry("", "x"), project), "you");
  assert.equal(sourceOf(entry("2026-10-01", "x"), { kind: "conversations" }), "session");
  assert.equal(sourceOf(entry("2026-10-01", "x"), { kind: "user" }), "agent");
  const mine = new Set(["[2026-10-01] x"]);
  assert.equal(sourceOf(entry("2026-10-01", "x"), project, mine), "you");
  assert.equal(sourceOf(entry("2026-10-01", "x"), { kind: "conversations" }, mine), "you");
  assert.equal(sourceWords("you"), "Kept by you");
  assert.equal(sourceWords("agent"), "Kept by an agent");
  assert.equal(sourceWords("session"), "Kept by a session");
});

test("shownEntries puts the newest first and narrows by every word of the search", () => {
  const f = file("demo-app", "project", "demo-app", [entry("2026-10-01", "Uses pnpm v11"), entry("2026-10-02", "Prefers short replies"), entry("2026-10-03", "pnpm overrides live in the workspace file")]);
  assert.deepEqual(
    shownEntries(f, "").map((e) => e.day),
    ["2026-10-03", "2026-10-02", "2026-10-01"],
  );
  assert.deepEqual(
    shownEntries(f, "pnpm").map((e) => e.day),
    ["2026-10-03", "2026-10-01"],
  );
  assert.deepEqual(
    shownEntries(f, "PNPM workspace").map((e) => e.day),
    ["2026-10-03"],
  );
  assert.deepEqual(shownEntries(f, "2026-10-02").map((e) => e.day), ["2026-10-02"]);
});

test("fileNote counts the entries and names the file, or says there is no file yet", () => {
  assert.equal(fileNote({ exists: true, entries: [1, 2], path: "~/.hive/memory/demo-app.md" }), "2 memories in ~/.hive/memory/demo-app.md");
  assert.equal(fileNote({ exists: true, entries: [1], path: "p" }), "1 memory in p");
  assert.equal(fileNote({ exists: false, entries: [], path: "p" }), "Nothing yet; no file yet");
});

test("emptyWords and undoNote speak to the file and the day", () => {
  assert.match(emptyWords({ kind: "user" }), /every project/);
  assert.match(emptyWords({ kind: "conversations" }), /Sessions/);
  assert.match(emptyWords({ kind: "project" }), /Agents keep a fact/);
  assert.equal(undoNote({ day: "2026-10-01" }, "2026-11-06"), "Back in the file, dated today instead of 2026-10-01.");
  assert.equal(undoNote({ day: "2026-11-06" }, "2026-11-06"), "Back in the file.");
  assert.equal(undoNote({ day: "" }, "2026-11-06"), "Back in the file.");
});

test("the memory page polls once a minute, not every 15 s", () => {
  assert.equal(MEMORY_REFRESH_MS, 60_000);
});

// ----- Work mode ------------------------------------------------------------

// What the hub sends once Work keeps memory, in its order: user,
// conversations, work, the Work projects, then the Code projects.
const WORK_ALL = file("work-sessions", "work", "", [entry("2026-12-01", "Reports go in A4, one page")]);
const WP_TAXES = file("work-project-wp-002", "work-project", "Taxes 2026", [entry("2026-12-02", "The accountant is Ms Rao"), entry("2026-12-03", "Receipts live in Scans")], { work_project: "WP-002" });
const WP_MOVE = file("work-project-wp-001", "work-project", "House move", [], { work_project: "WP-001" });
const USER = FILES.find((f) => f.kind === "user");
const HUB = [USER, FILES.find((f) => f.kind === "conversations"), WORK_ALL, WP_TAXES, WP_MOVE, ...FILES.filter((f) => f.kind === "project")];

test("Work shows what a Work session reads: every Work session, each Work project, then You", () => {
  assert.deepEqual(
    shownFiles(HUB, "work").map((f) => f.key),
    ["work-sessions", "work-project-wp-002", "work-project-wp-001", "user"],
    "Work projects keep the hub's order; conversations and Code projects are not Work's",
  );
  assert.deepEqual(
    fileChoices(HUB, "work").map((x) => [x.title, x.param, x.icon, x.count]),
    [
      ["Every Work session", "work-sessions", "work", 1],
      ["Taxes 2026", "work-project-wp-002", "work-project", 2],
      ["House move", "work-project-wp-001", "work-project", 0],
      ["You", "user", "user", 1],
    ],
  );
  // An older hub sends neither Work kind: Work's page still has the user's file.
  assert.deepEqual(shownFiles(FILES, "work").map((f) => f.key), ["user"]);
  assert.deepEqual(shownFiles([], "work"), []);
});

test("Code shows what it always did and never Work's two kinds", () => {
  assert.deepEqual(
    fileChoices(HUB, "code").map((x) => x.title),
    fileChoices(FILES).map((x) => x.title),
  );
  assert.deepEqual(fileChoices(HUB).map((x) => x.title), ["You", "Sessions without a project", "alpha", "demo-app", "hive", "old-shop"]);
  assert.ok(shownFiles(HUB, "code").every((f) => f.kind !== "work" && f.kind !== "work-project"));
  assert.equal(shownFiles(HUB, "code").length, FILES.length);
});

test("a row of the left pane says 'Nothing yet' for an empty project of either mode", () => {
  const rows = fileChoices(HUB, "work");
  assert.deepEqual(rows.map(choiceNote), ["", "", "Nothing yet", ""]);
  assert.equal(choiceNote({ icon: "orphan", count: 3 }), "No project goes by this key any more");
  assert.equal(choiceNote({ icon: "project", count: 0 }), "Nothing yet");
  assert.equal(choiceNote({ icon: "project", count: 2 }), "");
  assert.equal(choiceNote({ icon: "work", count: 0 }), "", "the pane's own empty state says it");
});

test("a link names its file by ?key= (hrefs.memory) or ?file=, in the mode that shows it", () => {
  // /memory/?key=work-project-wp-001, as the sidebar and a Remembered note link.
  assert.equal(chosenFile(HUB, null, "work-project-wp-001", "work").key, "work-project-wp-001");
  assert.equal(chosenFile(HUB, null, "work-sessions", "work").key, "work-sessions");
  assert.equal(chosenFile(HUB, "work-project-wp-002", null, "work").key, "work-project-wp-002");
  assert.equal(chosenFile(HUB, "user", null, "work").key, "user");
  // No file named: Work opens on what every Work session reads, Code on You.
  assert.equal(chosenFile(HUB, null, null, "work").key, "work-sessions");
  assert.equal(chosenFile(HUB, null, null, "code").key, "user");
  assert.equal(chosenFile(HUB, null, null).key, "user");
  // A file the mode does not show is not chosen there.
  assert.equal(chosenFile(HUB, null, "work-project-wp-001", "code").key, "user");
  assert.equal(chosenFile(HUB, "demo-app", null, "work").key, "work-sessions");
  assert.equal(chosenFile(HUB, "none", null, "work").key, "work-sessions");
  // An older hub in Work: the user's file is all there is.
  assert.equal(chosenFile(FILES, null, null, "work").key, "user");
  assert.equal(chosenFile([], null, "work-sessions", "work"), null);
  // namedFile says which file a link means, whatever the mode.
  assert.equal(namedFile(HUB, null, "work-project-wp-001").key, "work-project-wp-001");
  assert.equal(namedFile(HUB, "none", null).key, "conversations");
  assert.equal(namedFile(HUB, null, null), null);
  assert.equal(namedFile(HUB, "gone", null), null);
});

test("the address keeps the file a link opened when the search changes", () => {
  // /memory/?key=work-project-wp-001, then a word typed in the search box.
  assert.deepEqual(nextParams({ key: "work-project-wp-001" }, { q: "rao" }, "work-project-wp-001"), { file: "work-project-wp-001", q: "rao" });
  assert.deepEqual(nextParams({ key: "demo-app", q: "old" }, { q: "" }, "demo-app"), { file: "demo-app" }, "an emptied search drops ?q=");
  // Picking a file writes ?file= and lets go of ?key=.
  assert.deepEqual(nextParams({ key: "work-project-wp-001", q: "rao" }, { file: "user" }, "work-project-wp-001"), { file: "user", q: "rao" });
  // ?file= already there wins over a stray ?key=.
  assert.deepEqual(nextParams({ file: "none", key: "demo-app" }, { q: "x" }, "none"), { file: "none", q: "x" });
  // No link, no file: the search alone, as before.
  assert.deepEqual(nextParams({}, { q: "x" }, "user"), { q: "x" });
  // Letting go of a file (the mode was switched) clears both.
  assert.deepEqual(nextParams({ key: "work-project-wp-001" }, { file: "" }, "work-sessions"), {});
  assert.deepEqual(nextParams({ file: "demo-app", q: "x" }, { file: "" }, "user"), { q: "x" });
});

test("each file belongs to one mode's page, the user's to both", () => {
  assert.equal(modeOfFile({ kind: "work" }), "work");
  assert.equal(modeOfFile({ kind: "work-project" }), "work");
  assert.equal(modeOfFile({ kind: "project" }), "code");
  assert.equal(modeOfFile({ kind: "conversations" }), "code");
  assert.equal(modeOfFile({ kind: "user" }), null);
});

test("a link to the other mode's file moves the console once, and a later switch lets go of it", () => {
  const link = "work-project-wp-001";
  // Followed in Code: the console moves to Work.
  let r = linkStep(WP_MOVE, "code", link, null);
  assert.equal(r.step, "switch");
  // The page looks again before the console has moved: nothing more happens.
  r = linkStep(WP_MOVE, "code", link, r.held);
  assert.equal(r.step, "stay");
  // The console is in Work now: the file is in view.
  r = linkStep(WP_MOVE, "work", link, r.held);
  assert.equal(r.step, "stay");
  assert.equal(r.held.pending, false);
  // The owner flips to Code on the same address: the page lets go of the file.
  r = linkStep(WP_MOVE, "code", link, r.held);
  assert.equal(r.step, "let-go");
  // With the file gone from the address there is nothing to follow.
  r = linkStep(null, "code", "", r.held);
  assert.equal(r.step, "stay");
  // The other way round: a Code project's file opened while in Work.
  assert.equal(linkStep({ kind: "project" }, "work", "demo-app", null).step, "switch");
  // The user's file is on both pages, and a file of this mode stays.
  assert.equal(linkStep({ kind: "user" }, "work", "user", null).step, "stay");
  assert.equal(linkStep(WP_MOVE, "work", link, null).step, "stay");
  // A second link, followed after the first was honoured, switches again.
  const first = linkStep(WP_MOVE, "work", link, null).held;
  assert.equal(linkStep({ kind: "project" }, "work", "demo-app", first).step, "switch");
});

test("the words of Work's page: titles' notes, empty states, the add box and the toast", () => {
  assert.equal(fileNote({ exists: true, entries: [1, 2], path: "~/.hive/memory/work-sessions.md" }, "work"), "", "Work names no file on disk");
  assert.equal(fileNote({ exists: true, entries: [1, 2], path: "p" }, "code"), "2 memories in p");
  assert.match(workHint({ kind: "user" }, "work"), /every session, in Work and in Code/);
  assert.equal(workHint({ kind: "user" }, "code"), "");
  assert.equal(workHint({ kind: "work" }, "work"), "", "lib/memory.ts fileHint says it");
  assert.match(emptyWords({ kind: "work" }), /^Nothing yet\. A fact appears here when a session learns .*, or add one yourself\.$/);
  assert.match(emptyWords({ kind: "work-project" }), /^Nothing yet\. A fact appears here when a session of this project learns one, or add one yourself\.$/);
  // Hive is not adding by itself (memory off, or work.learn off): no fact is promised.
  assert.equal(emptyWords({ kind: "work" }, "work", false), "Nothing yet. Add a fact yourself with Remember something.");
  assert.equal(emptyWords({ kind: "work-project" }, "work", false), "Nothing yet. Add a fact yourself with Remember something.");
  assert.match(emptyWords({ kind: "user" }, "work", false), /every session, in Work and in Code/, "the user's words do not depend on it");
  assert.match(emptyWords({ kind: "user" }, "work"), /every session, in Work and in Code/);
  assert.match(emptyWords({ kind: "user" }, "code"), /every project/);
  assert.match(emptyWords({ kind: "project" }, "code"), /Agents keep a fact/);

  const all = composerWords(WORK_ALL, "work");
  assert.equal(all.title, "every Work session");
  assert.match(all.placeholder, /your sessions should know/);
  assert.equal(all.avoid, "Not for secrets.");
  assert.equal(composerWords(WP_TAXES, "work").title, "Taxes 2026");
  assert.equal(composerWords(USER, "work").title, "you");
  assert.doesNotMatch(composerWords(USER, "work").avoid, /repository/);
  const code = composerWords(FILES[1], "code");
  assert.equal(code.title, "demo-app");
  assert.match(code.placeholder, /agents should know/);
  assert.match(code.avoid, /repository/);
  assert.equal(composerWords(USER).title, "you");

  assert.equal(undoNote({ day: "2026-10-01" }, "2026-11-06", "work"), "Back where it was, dated today instead of 2026-10-01.");
  assert.equal(undoNote({ day: "" }, "2026-11-06", "work"), "Back where it was.");
  assert.equal(undoOffer({ day: "2026-10-01" }, "2026-11-06", "work"), "Undo puts it back where it was, dated today instead of 2026-10-01.");
  assert.equal(undoOffer({ day: "2026-10-01" }, "2026-11-06"), "Undo puts it back in the file, dated today instead of 2026-10-01.");
  assert.equal(undoOffer({ day: "2026-11-06" }, "2026-11-06", "code"), "Undo puts it back in the file.");

  assert.equal(searchWords("work"), "Search these memories…");
  assert.equal(searchWords("code"), "Search this file…");
  assert.equal(searchWords(), "Search this file…");

  assert.equal(keptNote(3, "~/.hive/memory/work-sessions.md", "work"), "3 memories here now; sessions read them from their next start.");
  assert.equal(keptNote(1, "p", "work"), "1 memory here now; sessions read it from their next start.");
  assert.equal(keptNote(2, "~/.hive/memory/demo-app.md", "code"), "2 memories in ~/.hive/memory/demo-app.md; runs read it from their next start.");
  assert.equal(keptNote(1, "p"), "1 memory in p; runs read it from their next start.");
});

test("a write names Work's files by key alone and the rest as before", () => {
  assert.deepEqual(writeTarget({ key: "work-sessions", kind: "work", scope: "project" }), { key: "work-sessions" });
  assert.deepEqual(writeTarget({ key: "work-project-wp-001", kind: "work-project", scope: "project" }), { key: "work-project-wp-001" });
  assert.deepEqual(writeTarget({ key: "demo-app", kind: "project", scope: "project" }), { key: "demo-app", scope: "project" });
  assert.deepEqual(writeTarget({ key: "user", kind: "user", scope: "user" }), { key: "user", scope: "user" });
  assert.deepEqual(writeTarget({ key: "conversations", kind: "conversations", scope: "project" }), { key: "conversations", scope: "project" });
});

test("a line a Work session kept wears the session's mark", () => {
  assert.equal(sourceOf(entry("2026-12-01", "x"), { kind: "work" }), "session");
  assert.equal(sourceOf(entry("2026-12-01", "x"), { kind: "work-project" }), "session");
  assert.equal(sourceOf(entry("", "x"), { kind: "work" }), "you");
  assert.equal(sourceOf(entry("2026-12-01", "x"), { kind: "work" }, new Set(["[2026-12-01] x"])), "you");
});
