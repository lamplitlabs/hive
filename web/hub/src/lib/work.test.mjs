import assert from "node:assert/strict";
import { test } from "node:test";
import {
  FOLDER_KEY,
  MCP_MODES,
  MCP_MODE_LABEL,
  FOLDER_GONE,
  NOTHING_CHANGED,
  OWN_FOLDER,
  WORK_GREETING,
  WORK_PLACEHOLDER,
  WORK_STARTERS,
  WORK_TIP,
  bellLeadsTo,
  bellWords,
  canOpen,
  canPutBack,
  changedSummary,
  chatListPath,
  fileKind,
  fileStateTone,
  fileStateWord,
  filesView,
  folderGone,
  filesPageSummary,
  filterWorkSessions,
  folderChipHint,
  folderName,
  folderWords,
  mcpModeExplain,
  mcpModeOf,
  openedWords,
  originalsWords,
  putBackWords,
  readLastFolder,
  serversFor,
  sessionFileCount,
  splitPath,
  toolTitle,
  workNoteKind,
  toolFileKind,
  toolsChip,
  usedInWords,
  usedIn,
  workTools,
  writeLastFolder,
  statusLinesFor,
} from "./work.ts";

const memory = (entries = {}) => {
  const m = new Map(Object.entries(entries));
  return { getItem: (k) => (m.has(k) ? m.get(k) : null), setItem: (k, v) => void m.set(k, v), removeItem: (k) => void m.delete(k), keys: () => [...m.keys()] };
};

test("the Sessions list asks for one mode's sessions", () => {
  assert.equal(chatListPath("work"), "chat?mode=work");
  assert.equal(chatListPath("code"), "chat?mode=code");
  assert.equal(chatListPath("work", "closed=1"), "chat?mode=work&closed=1");
  assert.equal(chatListPath("code", "archived=1&before=2026-12-01T00%3A00%3A00Z"), "chat?mode=code&archived=1&before=2026-12-01T00%3A00%3A00Z");
  // The event refresh and invalidate("chat") match by prefix.
  assert.ok(chatListPath("work").startsWith("chat"));
});

test("Work's words are the ones the owner picked", () => {
  assert.equal(WORK_GREETING, "Tell an agent what you need. It works on your files and shows you what it changed.");
  assert.equal(WORK_PLACEHOLDER, "What do you need done? For example: in Q3-sales.xlsx, total the revenue by region and add a chart.");
  assert.deepEqual(WORK_STARTERS.map((s) => s.label), ["Clean up a spreadsheet", "Total it by month", "Summarise a document", "Search a data file"]);
  for (const s of WORK_STARTERS) assert.ok(s.text.length > s.label.length, s.label + " puts a whole request in the box");
  // The Work tools are Excel, a reader of documents and a data tool: no
  // starter and no tip promises a file none of them makes.
  const promised = WORK_STARTERS.map((s) => s.label + " " + s.text).join(" ") + " " + WORK_TIP.map((t) => t.title + " " + t.body).join(" ");
  assert.doesNotMatch(promised, /PowerPoint|slide|as a Word file|\.docx|\.pptx/i, "nothing a connected tool cannot make");
  assert.match(WORK_TIP[2].body, /Excel workbooks, reading PDF and Word files, totals over data files/);
  assert.equal(WORK_TIP.length, 3);
  const tip = WORK_TIP.map((t) => t.title + " " + t.body).join(" ");
  assert.match(tip, /in place/i);
  assert.match(tip, /put any file back/);
  assert.match(tip, /tools you connect/i);
  assert.doesNotMatch(tip + WORK_GREETING + WORK_PLACEHOLDER, /branch|worktree|pull request|MCP/i, "no Code words in Work");
});

test("a folder is named by its last part", () => {
  assert.equal(folderName("/Users/sam/Documents/Finance"), "Finance");
  assert.equal(folderName("/Users/sam/Documents/Finance/"), "Finance");
  assert.equal(folderName("C:\\Users\\sam\\Finance"), "Finance");
  assert.equal(folderName("/"), "/");
  assert.equal(folderName("~"), "~");
  assert.equal(folderName(""), "");
  assert.equal(folderName(undefined), "");
  assert.equal(folderWords({ folder: "/Users/sam/Documents/Finance" }), "Finance");
  assert.equal(folderWords({ folder: "" }), OWN_FOLDER);
  assert.equal(folderWords({}), OWN_FOLDER);
  assert.equal(folderWords(null), OWN_FOLDER);
  assert.match(folderChipHint(""), /folder of its own/);
  assert.match(folderChipHint("/Users/sam/Finance"), /\/Users\/sam\/Finance/);
});

test("the last picked folder is remembered, and only a real path is read back", () => {
  const storage = memory();
  assert.equal(readLastFolder(storage), "");
  writeLastFolder(storage, "/Users/sam/Documents/Finance");
  assert.deepEqual(storage.keys(), [FOLDER_KEY]);
  assert.equal(FOLDER_KEY, "hive.work.folder");
  assert.equal(readLastFolder(storage), "/Users/sam/Documents/Finance");
  writeLastFolder(storage, "");
  assert.deepEqual(storage.keys(), [], "clearing the folder forgets it");
  assert.equal(readLastFolder(memory({ [FOLDER_KEY]: "Finance" })), "", "a relative path is not a folder the hub can take");
  assert.equal(readLastFolder(memory({ [FOLDER_KEY]: "~/Documents" })), "~/Documents");
  assert.equal(readLastFolder(memory({ [FOLDER_KEY]: "C:\\Finance" })), "C:\\Finance");
  assert.equal(readLastFolder(null), "");
  const broken = { getItem() { throw new Error("blocked"); }, setItem() { throw new Error("blocked"); }, removeItem() { throw new Error("blocked"); } };
  assert.equal(readLastFolder(broken), "");
  assert.doesNotThrow(() => writeLastFolder(broken, "/x"));
  assert.doesNotThrow(() => writeLastFolder(null, "/x"));
});

test("a tool without a mode is a Code tool, and each mode gets its own and the shared ones", () => {
  assert.deepEqual(MCP_MODES, ["code", "work", "both"]);
  assert.equal(mcpModeOf({}), "code");
  assert.equal(mcpModeOf({ mode: "" }), "code");
  assert.equal(mcpModeOf({ mode: "work" }), "work");
  assert.equal(mcpModeOf({ mode: "both" }), "both");
  assert.equal(mcpModeOf({ mode: "all" }), "code", "an unknown mode is not offered to Work");
  assert.equal(mcpModeOf(null), "code");
  assert.equal(usedIn("code", "code"), true);
  assert.equal(usedIn("code", "both"), true);
  assert.equal(usedIn("code", "work"), false);
  assert.equal(usedIn("work", "work"), true);
  assert.equal(usedIn("work", "both"), true);
  assert.equal(usedIn("work", "code"), false);
  const servers = [
    { name: "github", status: "enabled" },
    { name: "excel", mode: "work", status: "enabled" },
    { name: "word", mode: "work", status: "disabled" },
    { name: "search", mode: "both", status: "enabled" },
  ];
  assert.deepEqual(serversFor("code", servers).map((s) => s.name), ["github", "search"]);
  assert.deepEqual(serversFor("work", servers).map((s) => s.name), ["excel", "word", "search"]);
  assert.deepEqual(workTools(servers).map((s) => s.name), ["excel", "search"], "a switched-off tool is not one the agent has");
  assert.deepEqual(Object.keys(MCP_MODE_LABEL), ["code", "work", "both"]);
});

test("a tool's card says where it is used", () => {
  assert.equal(usedInWords("work"), "Work");
  assert.equal(usedInWords("code"), "Code");
  assert.equal(usedInWords("both"), "Code and Work");
});

test("a Work tool wears the mark of the kind of file it is for", () => {
  assert.equal(toolFileKind("excel"), "sheet");
  assert.equal(toolFileKind("markitdown"), "doc");
  assert.equal(toolFileKind("duckdb"), "data");
  assert.equal(toolFileKind("PowerPoint"), "slides");
  assert.equal(toolFileKind("word"), "doc");
  assert.equal(toolFileKind("github"), null);
  assert.equal(toolFileKind(""), null);
  assert.equal(toolFileKind(undefined), null);
});

test("the hub's own words for a mode win over the console's", () => {
  assert.match(mcpModeExplain("work"), /your files/);
  assert.match(mcpModeExplain("code", {}), /software projects/);
  assert.equal(mcpModeExplain("work", { modes: [{ name: "work", explain: "Desk work." }] }), "Desk work.");
  assert.match(mcpModeExplain("both", { modes: [{ name: "work", explain: "Desk work." }] }), /Code and in Work/);
});

test("the tools chip names the first few tools and counts the rest", () => {
  assert.equal(toolTitle("excel"), "Excel");
  assert.equal(toolTitle(""), "");
  assert.deepEqual(toolsChip(["excel", "markitdown"]), { text: "Excel, Markitdown", more: 0, title: "The agent can use: Excel, Markitdown. Add or remove tools under Tools." });
  const many = toolsChip(["excel", "word", "powerpoint", "duckdb", "markitdown"]);
  assert.equal(many.text, "Excel, Word, Powerpoint");
  assert.equal(many.more, 2);
  const none = toolsChip([]);
  assert.equal(none.text, "No tools yet");
  assert.equal(none.more, 0);
  assert.match(none.title, /under Tools/);
});

test("a changed file reads as new, changed or removed", () => {
  assert.equal(fileStateWord("added"), "New");
  assert.equal(fileStateWord("changed"), "Changed");
  assert.equal(fileStateWord("removed"), "Removed");
  assert.equal(fileStateWord("renamed"), "Renamed", "a state a newer hub adds is shown as it is");
  assert.equal(fileStateWord(""), "Changed");
  assert.equal(fileStateTone("added"), "good");
  assert.equal(fileStateTone("changed"), "info");
  assert.equal(fileStateTone("removed"), "bad");
  assert.deepEqual(splitPath("reports/2026/Q3-sales.xlsx"), { name: "Q3-sales.xlsx", dir: "reports/2026" });
  assert.deepEqual(splitPath("Q3-sales.xlsx"), { name: "Q3-sales.xlsx", dir: "" });
  assert.deepEqual(splitPath("a\\b.docx"), { name: "b.docx", dir: "a" });
  assert.equal(fileKind("Q3-sales.xlsx"), "sheet");
  assert.equal(fileKind("notes/Summary.DOCX"), "doc");
  assert.equal(fileKind("deck.pptx"), "slides");
  assert.equal(fileKind("report.pdf"), "pdf");
  assert.equal(fileKind("export.csv"), "data");
  assert.equal(fileKind("chart.png"), "image");
  assert.equal(fileKind("README"), "file");
  assert.equal(fileKind(".hidden"), "file");
  assert.equal(fileKind("run.sh"), "file");
});

test("a removed file cannot be opened, and only a kept original can be put back", () => {
  assert.equal(canOpen({ state: "added" }), true);
  assert.equal(canOpen({ state: "changed" }), true);
  assert.equal(canOpen({ state: "removed" }), false);
  assert.equal(canPutBack({ original: true }), true);
  assert.equal(canPutBack({ original: false }), false);
  assert.equal(canPutBack({}), false);
  const changed = putBackWords({ path: "reports/Q3-sales.xlsx", state: "changed" });
  assert.equal(changed.title, "Put Q3-sales.xlsx back?");
  assert.match(changed.description, /What the agent changed in it is lost/);
  const removed = putBackWords({ path: "old.csv", state: "removed" });
  assert.match(removed.description, /comes back/);
  assert.doesNotMatch(removed.description, /lost/);
});

test("the originals line says what Hive holds for this session", () => {
  assert.match(originalsWords({ own: false, originals: "kept" }), /put any file back/);
  assert.match(originalsWords({ own: false, originals: "too big" }), /too big/);
  assert.match(originalsWords({ own: false, originals: "too big" }), /ask it to put one back/);
  assert.match(originalsWords({ own: true, originals: "none" }), /folder of its own/);
  assert.match(originalsWords({ own: false, originals: "none" }), /cannot be put back/);
});

test("the summary counts what changed, and says so when nothing did", () => {
  assert.equal(changedSummary([]), NOTHING_CHANGED);
  assert.equal(NOTHING_CHANGED, "Nothing changed yet.");
  assert.equal(changedSummary([{ state: "added" }]), "1 file: 1 new");
  assert.equal(changedSummary([{ state: "added" }, { state: "changed" }, { state: "changed" }, { state: "removed" }]), "4 files: 1 new, 2 changed, 1 removed");
  assert.equal(changedSummary([{ state: "renamed" }, { state: "changed" }]), "2 files: 2 changed", "an unknown state counts as changed");
});

test("a folder that is not there any more shows one line in the place of the list", () => {
  assert.equal(FOLDER_GONE, "This folder is not there any more. Put it back or connect the disk, then reload.");
  assert.equal(folderGone({ missing: true }), true);
  assert.equal(folderGone({ missing: false }), false);
  assert.equal(folderGone({}), false, "an older hub does not say: the folder is there");
  assert.equal(folderGone(null), false);
  assert.equal(filesView({ missing: true, changed: [] }), "gone");
  assert.equal(filesView({ missing: true, changed: [{ path: "a.xlsx" }] }), "gone", "nothing of a folder that is gone is offered to open or put back");
  assert.equal(filesView({ missing: false, changed: [{ path: "a.xlsx" }] }), "list");
  assert.equal(filesView({ changed: [] }), "empty");
  assert.equal(filesView({ missing: false }), "empty", "no list at all is nothing changed");
});

test("the hub's two Work notes are told from the other notes by what they carry", () => {
  assert.equal(workNoteKind({ originals: "kept" }), "kept");
  assert.equal(workNoteKind({ originals: "too big" }), "too big");
  assert.equal(workNoteKind({ put_back: "Q3-sales.xlsx" }), "put back");
  assert.equal(workNoteKind({ originals: "none" }), "", "nothing was kept: no such note");
  assert.equal(workNoteKind({ put_back: "" }), "");
  assert.equal(workNoteKind({ closed: "The summary is ready." }), "", "any other note stays an ordinary one");
  assert.equal(workNoteKind({}), "");
  assert.equal(workNoteKind(undefined), "");
});

test("the hub shows a file in its folder when it will not open it, in words that hold on every system", () => {
  assert.equal(openedWords({ reveal: false, folder: false }, { ok: true, revealed: false }), "Opened");
  assert.equal(openedWords({ reveal: false, folder: false }, { ok: true, revealed: true }), "Shown in its folder");
  assert.equal(openedWords({ reveal: true, folder: false }, { ok: true }), "Shown in its folder");
  assert.equal(openedWords({ reveal: false, folder: true }, { ok: true, revealed: false }), "Folder opened");
  assert.equal(openedWords({ reveal: false, folder: false }, undefined), "Opened", "an older hub says nothing");
});

const sessions = [
  { title: "Total Q3 sales by region", folder: "/Users/sam/Documents/Finance", changed: [{ path: "Q3-sales.xlsx", state: "changed" }, { path: "charts/regions.png", state: "added" }], artifacts: [] },
  { title: "Summarise the board pack", folder: "", changed: [{ path: "Summary.docx", state: "added" }], artifacts: [{ name: "summary-preview.pdf" }, { name: "notes.md" }] },
  { title: "Tidy the contact list", folder: "/Users/sam/Desktop/Contacts", changed: [], artifacts: [] },
];

test("the Files filter keeps a matching session whole, or only its matching files", () => {
  assert.equal(filterWorkSessions(sessions, ""), sessions);
  assert.equal(filterWorkSessions(sessions, "   "), sessions);
  const byTitle = filterWorkSessions(sessions, "q3");
  assert.equal(byTitle.length, 1);
  assert.equal(byTitle[0].changed.length, 2, "the title matched: every file stays");
  const byFolder = filterWorkSessions(sessions, "contacts");
  assert.deepEqual(byFolder.map((s) => s.title), ["Tidy the contact list"]);
  const byFile = filterWorkSessions(sessions, "regions");
  assert.equal(byFile.length, 1);
  assert.deepEqual(byFile[0].changed.map((f) => f.path), ["charts/regions.png"]);
  const byArtifact = filterWorkSessions(sessions, "preview");
  assert.deepEqual(byArtifact[0].artifacts.map((a) => a.name), ["summary-preview.pdf"]);
  assert.deepEqual(byArtifact[0].changed, []);
  assert.deepEqual(filterWorkSessions(sessions, "sales finance").map((s) => s.title), ["Total Q3 sales by region"], "words match in any order");
  assert.deepEqual(filterWorkSessions(sessions, "nothing-like-this"), []);
  assert.equal(sessions[1].artifacts.length, 2, "the rows given are left as they were");
});

test("Work leaves the runner out of the status lines and sends the bell's rows to Code", () => {
  const lines = [{ key: "runner", label: "Runner off" }, { key: "provider", label: "GitHub Copilot" }];
  assert.deepEqual(statusLinesFor("code", lines), lines);
  assert.deepEqual(statusLinesFor("work", lines), [lines[1]], "the hub runs a Work session's agent itself");
  assert.deepEqual(statusLinesFor("work", [lines[0]]), []);
  assert.equal(bellWords("code", "7 things wait on you"), "7 things wait on you");
  assert.equal(bellWords("work", "7 things wait on you"), "7 things wait on you in Code");
  assert.equal(bellWords("work", "1 thing waits on you"), "1 thing waits on you in Code");
  assert.equal(bellWords("work", "Nothing waits on you"), "Nothing waits on you");
  assert.equal(bellLeadsTo("work"), "code");
  assert.equal(bellLeadsTo("code"), null);
});

test("the Files page counts files and the sessions that have some", () => {
  assert.equal(sessionFileCount(sessions[0]), 2);
  assert.equal(sessionFileCount(sessions[1]), 3);
  assert.equal(sessionFileCount({}), 0);
  assert.equal(filesPageSummary(sessions), "5 files from 2 sessions");
  assert.equal(filesPageSummary([sessions[2]]), "No files yet");
  assert.equal(filesPageSummary([{ changed: [{ path: "a", state: "added" }], artifacts: [] }]), "1 file from 1 session");
  assert.equal(filesPageSummary([]), "No files yet");
});
