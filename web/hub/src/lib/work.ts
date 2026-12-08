// Work mode's pure parts: the words of the new-session box, the folder a
// session works in, which tools a mode may use, and how the files a session
// made or changed read. No React and no DOM, so work.test.mjs can drive it.
// Sessions (components/chat), the Files page (components/files) and Tools
// (components/connections) all read from here, so a thing is called the
// same in each.

import type { McpMode, McpServer, WorkFile, WorkFiles, WorkFilesSession } from "./api";
import type { Mode } from "./mode";

// ----- the session list -------------------------------------------------------

// The Sessions list of one mode (GET chat?mode=): Work lists Work sessions
// only and Code the rest. `extra` is a ready query part ("closed=1").
export function chatListPath(mode: Mode, extra = ""): string {
  return "chat?mode=" + mode + (extra ? "&" + extra : "");
}

// ----- the words --------------------------------------------------------------

export const WORK_GREETING = "Tell an agent what you need. It works on your files and shows you what it changed.";
export const WORK_PLACEHOLDER = "What do you need done? For example: in Q3-sales.xlsx, total the revenue by region and add a chart.";

export type WorkIcon = "sheet" | "table" | "doc" | "data" | "folder" | "undo" | "tools";

// Short starters under the box: the chip shows a few words, a click puts
// the whole request in the box to edit or send.
export const WORK_STARTERS: { icon: WorkIcon; label: string; text: string }[] = [
  { icon: "sheet", label: "Clean up a spreadsheet", text: "Clean up the spreadsheet in this folder: remove the duplicate rows, fix the date formats and tell me what you changed." },
  { icon: "table", label: "Total it by month", text: "Total the amounts by month in the spreadsheet in this folder and add the totals as a new sheet." },
  { icon: "doc", label: "Summarise a document", text: "Read the document in this folder and write me a one-page summary as a text file." },
  { icon: "data", label: "Search a data file", text: "In the CSV file in this folder, find the ten largest amounts and total them by customer. Save the answer as a new CSV file." },
];

// The one-time explainer under the box, in Work's words.
export const WORK_TIP: { icon: WorkIcon; title: string; body: string }[] = [
  { icon: "folder", title: "Your files, in place", body: "The agent works in the folder you pick and changes the files right there. Pick none and it gets a folder of its own." },
  { icon: "undo", title: "Originals are kept", body: "Hive keeps a copy of the folder as it was when the session started, so you can put any file back." },
  { icon: "tools", title: "Tools you connect", body: "Excel workbooks, reading PDF and Word files, totals over data files: the agent uses only the tools you connected under Tools." },
];

// ----- the folder -------------------------------------------------------------

// "Finance" for /Users/sam/Documents/Finance; the whole thing when it has no
// last part ("/", "~").
export function folderName(path: string | null | undefined): string {
  const p = (path || "").trim().replace(/[\\/]+$/, "");
  if (!p) return (path || "").trim();
  const cut = Math.max(p.lastIndexOf("/"), p.lastIndexOf("\\"));
  return p.slice(cut + 1) || p;
}

export const OWN_FOLDER = "A folder of its own";

// Where a Work session works, in a few words: the picked folder's name, or
// that it has a folder of its own.
export function folderWords(s: { folder?: string | null } | null | undefined): string {
  return folderName(s?.folder) || OWN_FOLDER;
}

// What the folder chip says under the new-session box.
export function folderChipHint(folder: string): string {
  return folder
    ? "The agent works in " + folder + " and changes the files there."
    : "No folder picked: the session gets a folder of its own. Pick one to work on files you already have.";
}

// The last folder picked, remembered in this browser so the next session
// starts where the last one worked.
export const FOLDER_KEY = "hive.work.folder";

export interface FolderStorage {
  getItem(key: string): string | null;
  setItem(key: string, value: string): void;
  removeItem(key: string): void;
}

export function readLastFolder(storage: FolderStorage | null | undefined): string {
  try {
    const v = storage?.getItem(FOLDER_KEY) || "";
    // Only an absolute path is a folder the hub can take.
    return /^(\/|~|[A-Za-z]:[\\/])/.test(v) ? v : "";
  } catch {
    return "";
  }
}

export function writeLastFolder(storage: FolderStorage | null | undefined, folder: string): void {
  try {
    if (folder) storage?.setItem(FOLDER_KEY, folder);
    else storage?.removeItem(FOLDER_KEY);
  } catch {
    // private mode or storage disabled: the choice lasts for this page only
  }
}

// ----- tools ------------------------------------------------------------------

export const MCP_MODES: McpMode[] = ["code", "work", "both"];

// Which kind of work a tool is for. A server from before Work mode (or from
// an older hub) carries none and is a Code tool.
export function mcpModeOf(s: { mode?: string | null } | null | undefined): McpMode {
  return s?.mode === "work" || s?.mode === "both" ? s.mode : "code";
}

// Whether a tool with this mode is used in the console's mode: Code gets
// code and both, Work gets work and both.
export function usedIn(mode: Mode, tool: McpMode): boolean {
  return tool === "both" || tool === mode;
}

export function serversFor<T extends { mode?: string | null }>(mode: Mode, servers: T[]): T[] {
  return servers.filter((s) => usedIn(mode, mcpModeOf(s)));
}

// The tools a Work session starts with: connected for Work (or both) and switched on.
export function workTools<T extends Pick<McpServer, "status"> & { mode?: string | null }>(servers: T[]): T[] {
  return serversFor("work", servers).filter((s) => s.status === "enabled");
}

export const MCP_MODE_LABEL: Record<McpMode, string> = { code: "Code", work: "Work", both: "Both" };

// Where a tool is used, for its card and its details: "Work", "Code and Work".
export function usedInWords(tool: McpMode): string {
  return tool === "both" ? "Code and Work" : MCP_MODE_LABEL[tool];
}

// What each choice of "Used in" means, when the hub does not say (an older
// hub has no `modes` in mcp/options).
export const MCP_MODE_EXPLAIN: Record<McpMode, string> = {
  code: "Sessions and agents that work on your software projects.",
  work: "Work sessions, on your files.",
  both: "Every session, in Code and in Work.",
};

export function mcpModeExplain(mode: McpMode, options?: { modes?: { name: string; explain: string }[] } | null): string {
  return options?.modes?.find((m) => m.name === mode)?.explain || MCP_MODE_EXPLAIN[mode];
}

// The kind of file a Work tool is for, by its name, for its mark: "excel" is
// a spreadsheet tool, "duckdb" a data tool. null for a tool that names none.
export type ToolFileKind = "sheet" | "doc" | "slides" | "data";

const TOOL_KINDS: [RegExp, ToolFileKind][] = [
  [/excel|sheet|xlsx|numbers/, "sheet"],
  [/powerpoint|pptx|slides|keynote/, "slides"],
  [/word|docx|markitdown|document|pdf/, "doc"],
  [/duckdb|sqlite|csv|parquet|data/, "data"],
];

export function toolFileKind(name: string | null | undefined): ToolFileKind | null {
  const n = (name || "").toLowerCase();
  for (const [re, kind] of TOOL_KINDS) if (re.test(n)) return kind;
  return null;
}

// The tools chip under the new-session box: the first few names and how
// many more there are. "excel" reads as "Excel"; a name with more to it
// ("markitdown") is shown as it is, with its first letter raised.
export function toolTitle(name: string): string {
  const n = (name || "").trim();
  return n ? n[0].toUpperCase() + n.slice(1) : "";
}

export function toolsChip(names: string[], shown = 3): { text: string; more: number; title: string } {
  const all = names.map(toolTitle).filter(Boolean);
  if (!all.length) return { text: "No tools yet", more: 0, title: "No tools are connected for Work yet. Add Excel, a document reader or a data tool under Tools." };
  return {
    text: all.slice(0, shown).join(", "),
    more: Math.max(0, all.length - shown),
    title: "The agent can use: " + all.join(", ") + ". Add or remove tools under Tools.",
  };
}

// ----- files ------------------------------------------------------------------

const STATE_WORD: Record<string, string> = { added: "New", changed: "Changed", removed: "Removed" };

export function fileStateWord(state: string): string {
  return STATE_WORD[state] ?? (state ? state[0].toUpperCase() + state.slice(1) : "Changed");
}

export type FileTone = "good" | "info" | "bad";

export function fileStateTone(state: string): FileTone {
  return state === "added" ? "good" : state === "removed" ? "bad" : "info";
}

// "Q3-sales.xlsx" and "reports/2026" for reports/2026/Q3-sales.xlsx.
export function splitPath(path: string): { name: string; dir: string } {
  const p = (path || "").replace(/\\/g, "/").replace(/\/+$/, "");
  const cut = p.lastIndexOf("/");
  return cut < 0 ? { name: p, dir: "" } : { name: p.slice(cut + 1), dir: p.slice(0, cut) };
}

export type FileKind = "sheet" | "doc" | "slides" | "pdf" | "data" | "image" | "text" | "file";

const KIND_BY_EXT: Record<string, FileKind> = {
  xlsx: "sheet", xls: "sheet", xlsm: "sheet", ods: "sheet", numbers: "sheet",
  docx: "doc", doc: "doc", odt: "doc", rtf: "doc", pages: "doc",
  pptx: "slides", ppt: "slides", odp: "slides", key: "slides",
  pdf: "pdf",
  csv: "data", tsv: "data", json: "data", parquet: "data", xml: "data",
  png: "image", jpg: "image", jpeg: "image", gif: "image", webp: "image", svg: "image", heic: "image",
  txt: "text", md: "text", html: "text",
};

// What kind of file a path names, for its icon.
export function fileKind(path: string): FileKind {
  const name = splitPath(path).name;
  const dot = name.lastIndexOf(".");
  if (dot <= 0) return "file";
  return KIND_BY_EXT[name.slice(dot + 1).toLowerCase()] ?? "file";
}

// A removed file is not there to open or show; it can only be put back.
export function canOpen(f: Pick<WorkFile, "state">): boolean {
  return f.state !== "removed";
}

// Whether the row offers "Put back": Hive holds the file as it was.
export function canPutBack(f: Pick<WorkFile, "original">): boolean {
  return f.original === true;
}

// What "Put back" asks before it runs: it overwrites the file.
export function putBackWords(f: Pick<WorkFile, "path" | "state">): { title: string; description: string; done: string } {
  const name = splitPath(f.path).name;
  return f.state === "removed"
    ? { title: "Put " + name + " back?", description: "The file comes back as it was when the session started.", done: name + " is back." }
    : {
        title: "Put " + name + " back?",
        description: "The file goes back to how it was when the session started. What the agent changed in it is lost.",
        done: name + " is back as it was.",
      };
}

// The line under a session's files saying what Hive holds of the folder as
// it was.
export function originalsWords(f: Pick<WorkFiles, "own" | "originals">): string {
  if (f.originals === "kept") return "Hive kept a copy of this folder as it was when the session started, so you can put any file back.";
  if (f.originals === "too big") return "This folder was too big for Hive to keep a copy of. The agent keeps its own copy of each file it changes; ask it to put one back.";
  return f.own
    ? "This session works in a folder of its own, so there were no originals to keep."
    : "Hive holds no originals for this session, so files cannot be put back from here.";
}

// "3 files: 1 new, 2 changed"; "Nothing changed yet." with none.
export const NOTHING_CHANGED = "Nothing changed yet.";

// The session's folder was moved, renamed or sits on a disk that is not
// connected: the hub lists nothing then, and this line stands in the place
// of the list - with no Open and no Put back, which have nowhere to go.
export const FOLDER_GONE = "This folder is not there any more. Put it back or connect the disk, then reload.";

export function folderGone(f: Pick<WorkFiles, "missing"> | null | undefined): boolean {
  return f?.missing === true;
}

// What stands where a session's list of files goes: the line above, the
// list, or that nothing changed.
export function filesView(f: Pick<WorkFiles, "missing" | "changed">): "gone" | "list" | "empty" {
  if (folderGone(f)) return "gone";
  return f.changed?.length ? "list" : "empty";
}

// The two notes the hub writes into a Work session's transcript, told from
// the other notes by what they carry: what it kept of the folder when the
// session started (extra.originals "kept" | "too big"), and a file the
// owner put back (extra.put_back NAME). "" for any other note.
export function workNoteKind(extra: Record<string, unknown> | null | undefined): "kept" | "too big" | "put back" | "" {
  if (typeof extra?.put_back === "string" && extra.put_back) return "put back";
  if (extra?.originals === "kept" || extra?.originals === "too big") return extra.originals;
  return "";
}

export function changedSummary(changed: Pick<WorkFile, "state">[]): string {
  if (!changed.length) return NOTHING_CHANGED;
  const count = (state: string) => changed.filter((f) => f.state === state).length;
  const known = ["added", "changed", "removed"];
  const other = changed.filter((f) => !known.includes(f.state)).length;
  const parts = [
    count("added") ? count("added") + " new" : "",
    count("changed") + other ? count("changed") + other + " changed" : "",
    count("removed") ? count("removed") + " removed" : "",
  ].filter(Boolean);
  return changed.length + (changed.length === 1 ? " file: " : " files: ") + parts.join(", ");
}

// What the toast says once the hub opened a file. The hub opens document
// types only and never a file that could run as a program: such a file is
// shown in its folder instead (`revealed`). Hive runs on Linux and Windows
// too, so the words name no one file manager.
export function openedWords(asked: { reveal: boolean; folder: boolean }, answer: { revealed?: boolean } | null | undefined): string {
  if (asked.folder) return "Folder opened";
  if (asked.reveal || answer?.revealed) return "Shown in its folder";
  return "Opened";
}

// ----- the frame around Work's pages -------------------------------------------

// The status lines Work shows. A Work session's agent is run by the hub
// itself, so the runner (which starts the fleet's jobs on projects) being
// off stops nothing here; only the model provider does.
export function statusLinesFor<T extends { key: string }>(mode: Mode, lines: T[]): T[] {
  return mode === "work" ? lines.filter((l) => l.key !== "runner") : lines;
}

// The bell counts the decisions only the owner can make, and every one of
// them is about a project: in Work it says so, and a click on one goes to
// Code, where it is answered (bellLeadsTo).
export function bellWords(mode: Mode, words: string): string {
  return mode === "work" && !/^Nothing/.test(words) ? words + " in Code" : words;
}

// The mode a click in the bell switches the console to, or null to stay.
export function bellLeadsTo(mode: Mode): Mode | null {
  return mode === "work" ? "code" : null;
}

// ----- the Files page ---------------------------------------------------------

// How many things a session has to show: what it changed and what it left.
export function sessionFileCount(s: Pick<WorkFilesSession, "changed" | "artifacts">): number {
  return (s.changed?.length ?? 0) + (s.artifacts?.length ?? 0);
}

// The filter box: a session whose title or folder matches keeps all its
// files; otherwise it keeps the files and artifacts whose names match, and
// goes when none do. Words are matched each on its own, in any order.
export function filterWorkSessions<T extends Pick<WorkFilesSession, "title" | "folder" | "changed" | "artifacts">>(sessions: T[], query: string): T[] {
  const words = query.toLowerCase().split(/\s+/).filter(Boolean);
  if (!words.length) return sessions;
  const has = (text: string) => {
    const t = text.toLowerCase();
    return words.every((w) => t.includes(w));
  };
  const out: T[] = [];
  for (const s of sessions) {
    if (has(s.title + " " + s.folder)) {
      out.push(s);
      continue;
    }
    const changed = (s.changed ?? []).filter((f) => has(f.path));
    const artifacts = (s.artifacts ?? []).filter((a) => has(a.name));
    if (changed.length || artifacts.length) out.push({ ...s, changed, artifacts });
  }
  return out;
}

// "2 sessions, 7 files" for the page's count line.
export function filesPageSummary(sessions: Pick<WorkFilesSession, "changed" | "artifacts">[]): string {
  const files = sessions.reduce((n, s) => n + sessionFileCount(s), 0);
  const withFiles = sessions.filter((s) => sessionFileCount(s) > 0).length;
  if (!files) return "No files yet";
  return files + (files === 1 ? " file" : " files") + " from " + withFiles + (withFiles === 1 ? " session" : " sessions");
}
