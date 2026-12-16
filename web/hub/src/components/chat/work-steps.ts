// A Work session's steps in everyday words. The person in Work asked for
// something done with their files; "Called an MCP tool
// mcp__excel__create_chart {"filepath":…} 640ms" is the agent's machinery,
// not their answer. This module says each step as one short line - "Created
// chart · Q3-sales.xlsx" - with no tool id, no command line, no JSON and no
// timing, and leaves out what only the machinery cares about (Hive's own
// notes, how long the model thought). The technical view (the rows Code
// sessions show) stays one switch away: WORK_DETAILS_KEY.
//
// Pure: no React and no DOM, so work-steps.test.mjs drives it. It imports
// computer-words and browser-words without an extension, the way Next
// resolves them; the test registers the hub's loader for that.

import { browserStep } from "./browser-words";
import { computerStep } from "./computer-words";
import { terminalStep } from "./shell-state";

// What this module reads of a step (lib/api's HarnessStep carries more).
export interface PlainStepLike {
  kind: string;
  content: string;
  command: string;
  title?: string;
  exit_code?: number | null;
  image?: string;
}

// Which picture stands before a line. The component maps the name to a
// lucide icon, so this file stays free of React.
export type PlainIcon = "file" | "pen" | "search" | "globe" | "table" | "step" | "helper" | "pointer" | "note" | "alert";

export interface PlainStep {
  /** What the agent did: "Read data from Excel", "List the files in the folder". */
  words: string;
  /** What it did it to, when the step names one: a file's name, a site, a search. */
  subject: string;
  icon: PlainIcon;
}

// ----- the switch ------------------------------------------------------------

// This browser's choice to see a Work session the way a Code session
// reads: every tool call, the terminal and the pages. Off unless set.
export const WORK_DETAILS_KEY = "hive.work.details";

export const DETAILS_ON = "Show technical details";
export const DETAILS_OFF = "Hide technical details";
export const DETAILS_HINT = "Every command and tool call the agent ran, and its terminal.";

// ----- names -----------------------------------------------------------------

// The last part of a path or a file address: what a person calls the file.
export function fileNameOf(path: string): string {
  let p = (path || "").trim();
  if (/^file:\/\//i.test(p)) {
    try {
      p = decodeURIComponent(new URL(p).pathname);
    } catch {
      p = p.replace(/^file:\/\//i, "");
    }
  }
  p = p.replace(/[\\/]+$/, "");
  return p.split(/[\\/]/).pop() || p;
}

// A web address as the site a person knows: "example.com".
export function siteOf(url: string): string {
  try {
    return new URL(url).hostname.replace(/^www\./, "");
  } catch {
    return "";
  }
}

const clip = (t: string, max = 72) => (t.length > max ? t.slice(0, max - 1).trimEnd() + "…" : t);

const firstLine = (t: string) => (t || "").split("\n").find((l) => l.trim())?.trim() ?? "";

// ----- a connected tool ------------------------------------------------------

// The tools Work offers (lib/mcp-presets), by the name a person knows.
const TOOL_NAME: Record<string, string> = {
  excel: "Excel",
  markitdown: "the document reader",
  duckdb: "the data tool",
  playwright: "the browser",
};

// A tool's first word as something done: tools are named as orders
// ("create_chart"), a finished step reads as what happened.
const DONE: Record<string, string> = {
  add: "Added",
  append: "Added",
  apply: "Applied",
  check: "Checked",
  convert: "Converted",
  copy: "Copied",
  create: "Created",
  delete: "Removed",
  describe: "Looked at",
  execute: "Ran",
  export: "Exported",
  fetch: "Fetched",
  find: "Looked for",
  format: "Formatted",
  get: "Looked up",
  import: "Imported",
  insert: "Inserted",
  list: "Listed",
  load: "Loaded",
  make: "Made",
  merge: "Merged",
  move: "Moved",
  open: "Opened",
  query: "Queried",
  read: "Read",
  remove: "Removed",
  rename: "Renamed",
  run: "Ran",
  save: "Saved",
  search: "Searched",
  send: "Sent",
  set: "Set",
  update: "Updated",
  validate: "Checked",
  write: "Wrote",
};

// Words a tool's name spells in small letters.
const UPPER = new Set(["pdf", "csv", "sql", "url", "html", "json", "xml", "api", "id"]);

/** `mcp__excel__create_chart {…}` -> { server: "excel", tool: "create_chart" }. */
export function toolParts(s: PlainStepLike): { server: string; tool: string } {
  const id = ((s.command || "").trim() || (s.content || "").trim()).split(/\s/)[0] ?? "";
  const m = /^mcp__(.+?)__(.+)$/.exec(id);
  return m ? { server: m[1], tool: m[2] } : { server: "", tool: id };
}

// The file, page or search a tool call names. The arguments may be cut
// short, so each is read on its own rather than parsed as a whole.
function toolSubject(content: string): string {
  const arg = (keys: string) => {
    const m = new RegExp('"(?:' + keys + ')"\\s*:\\s*"((?:[^"\\\\]|\\\\.)*)"').exec(content || "");
    if (!m) return "";
    try {
      return JSON.parse('"' + m[1] + '"') as string;
    } catch {
      return m[1];
    }
  };
  const file = arg("filepath|file_path|filename|file|path|uri|source|target|output|output_path");
  if (file && !/^https?:\/\//i.test(file)) return fileNameOf(file);
  const url = arg("url") || (/^https?:\/\//i.test(file) ? file : "");
  if (url) return siteOf(url) || clip(url, 48);
  const query = arg("query|q|search");
  // A question in words is something to show; a line of SQL is not.
  if (query && !/\b(select|from|where|insert|update|create table)\b/i.test(query)) return clip(query, 48);
  return "";
}

function toolWords(server: string, tool: string): string {
  if (/^browser_navigate/.test(tool)) return "Opened a web page";
  if (/^browser_/.test(tool)) return "Used the browser";
  const words = tool.split(/[_\-.\s]+/).filter(Boolean);
  if (!words.length) return "Used " + (TOOL_NAME[server] ?? "a tool");
  const named = TOOL_NAME[server];
  const out = words.map((w, i) => {
    const low = w.toLowerCase();
    if (i === 0) return DONE[low] ?? low.charAt(0).toUpperCase() + low.slice(1);
    if (UPPER.has(low)) return low.toUpperCase();
    // The tool's own product, written the way people write it ("Excel").
    if (named && low === server.toLowerCase() && /^[A-Z]/.test(named)) return named;
    return low;
  });
  return out.join(" ");
}

// ----- one step ---------------------------------------------------------------

/**
 * A step as one line a person reads, or null for a step that is the
 * machinery's own (what came back, a note from Hive, the model's words,
 * the plan - those show elsewhere or not at all).
 */
export function plainStep(s: PlainStepLike): PlainStep | null {
  switch (s.kind) {
    case "command": {
      const said = (s.title ?? "").trim();
      return { words: said ? clip(said.replace(/[.\s]+$/, ""), 96) : "Worked on this computer", subject: "", icon: "step" };
    }
    case "process":
      return { words: "Waited for a longer step", subject: "", icon: "step" };
    // The session's shared terminal, where the agent and the person both type.
    case "terminal":
      return { words: terminalStep(s.command || s.content).words, subject: "", icon: "step" };
    case "read": {
      const paths = (s.content || s.command || "")
        .split("\n")
        .map((l) => l.trim().replace(/:\d+(-\d+)?$/, ""))
        .filter(Boolean);
      if (paths.length > 1) return { words: "Read " + paths.length + " files", subject: "", icon: "file" };
      return { words: "Read", subject: paths.length ? fileNameOf(paths[0]) : "a file", icon: "file" };
    }
    case "edit":
    case "write": {
      const path = firstLine(s.content || s.command)
        .replace(/\s+\(\d+ bytes\)$/, "")
        .split(/:\s/)[0]
        .trim();
      return { words: s.kind === "edit" ? "Changed" : "Wrote", subject: path ? fileNameOf(path) : "a file", icon: "pen" };
    }
    case "grep":
      return { words: "Searched your files", subject: "", icon: "search" };
    case "glob":
      return { words: "Looked through the folder", subject: "", icon: "search" };
    case "fetch": {
      const url = firstLine(s.content || s.command);
      return { words: "Read a web page", subject: siteOf(url), icon: "globe" };
    }
    case "search":
      return { words: "Searched the web", subject: clip(firstLine(s.content || s.command), 64), icon: "globe" };
    case "mcp": {
      const { server, tool } = toolParts(s);
      const subject = toolSubject(s.content || "");
      return { words: toolWords(server, tool), subject, icon: server === "playwright" ? "globe" : "table" };
    }
    case "skill":
      return { words: "Looked up how to do this", subject: "", icon: "note" };
    case "memory":
      return { words: "Made a note for next time", subject: "", icon: "note" };
    case "subagent":
      return { words: "Asked a helper", subject: "", icon: "helper" };
    case "task":
      return { words: "Set work aside for later", subject: "", icon: "note" };
    case "hook":
      return { words: "Ran one of your checks", subject: "", icon: "step" };
    case "computer":
      return { words: computerStep(s).label, subject: "", icon: "pointer" };
    // The session's shared browser: what the agent did on the page, and
    // where the page is when it opened one. No element name, no script.
    case "browser": {
      const b = browserStep(s);
      return { words: b.label, subject: b.subject, icon: "globe" };
    }
    case "error":
      return { words: "Something went wrong", subject: clip(firstLine(s.content), 80), icon: "alert" };
    default:
      return null;
  }
}

/** "Read · Q3-sales.xlsx": a step's line as one string (a title, a test). */
export function plainLine(s: PlainStepLike): string {
  const p = plainStep(s);
  return p ? (p.subject ? p.words + " · " + p.subject : p.words) : "";
}

// ----- a run of steps ----------------------------------------------------------

export interface PlainRow extends PlainStep {
  /** The step's number: the row's key. */
  n: number;
  /** The step came back with an error (a command that failed, a tool that refused). */
  failed: boolean;
}

interface ItemLike {
  step: PlainStepLike & { n: number; depth?: number };
  result: { exit_code: number | null } | null;
  thought?: number;
}

/**
 * The rows a run of steps shows in Work: the agent's own steps, in order.
 * A helper's steps stay out (the row that asked the helper stands for
 * them), and so does the time the model thought.
 */
export function plainRows(items: ItemLike[]): PlainRow[] {
  const out: PlainRow[] = [];
  for (const it of items) {
    if (it.thought || (it.step.depth ?? 0) > 0) continue;
    const p = plainStep(it.step);
    if (!p) continue;
    // A computer or browser step carries its own result; the others get theirs in what came back.
    const own = it.step.kind === "computer" || it.step.kind === "browser";
    const code = own ? it.step.exit_code : it.result?.exit_code;
    const refused = it.step.kind === "browser" && browserStep(it.step).bad;
    out.push({ ...p, n: it.step.n, failed: it.step.kind === "error" || refused || (typeof code === "number" && code !== 0) });
  }
  return out;
}

/** "1 step" / "6 steps": what a finished run folds to. */
export function plainCount(n: number): string {
  return n.toLocaleString("en-US") + (n === 1 ? " step" : " steps");
}

// ----- the running line ----------------------------------------------------------

/**
 * What the agent is doing right now, for the one line under a running
 * turn: its latest step said as something going on.
 */
export function plainLive(s: PlainStepLike | null | undefined): string {
  if (!s) return "Getting started…";
  if (s.kind === "assistant") return "Thinking…";
  if (s.kind === "plan") return "Planning the work…";
  if (s.kind === "observation" || s.kind === "note") return "Working…";
  if (s.kind === "error") return "Trying another way…";
  const p = plainStep(s);
  if (!p) return "Working…";
  if (s.kind === "command" && !(s.title ?? "").trim()) return "Working…";
  return (p.subject ? p.words + " · " + p.subject : p.words) + "…";
}

// ----- the words around it ---------------------------------------------------------

/** The header button that opens the side column. */
export function sideButton(open: boolean): { label: string; title: string } {
  return open ? { label: "Hide files", title: "Hide the files it made or changed" } : { label: "Show files", title: "Show the files it made or changed" };
}

/** The message box while the agent works and while it waits. */
export function plainPlaceholder(running: boolean): string {
  return running ? "Write to the agent while it works…" : "Tell the agent what to do next…";
}

/**
 * The two send buttons while the agent works: Code calls them Steer and
 * Queue; here they are a message sent now and one sent when it is done.
 */
export function plainSend(when: "now" | "later"): { label: string; title: string } {
  return when === "now"
    ? { label: "Send now", title: "Send now: the agent reads it before its next step (Enter)" }
    : { label: "Send when it is done", title: "Send when it is done: the agent reads it after this answer (⌘/Ctrl+Enter)" };
}

/** The line under the message box about the keys. */
export function plainKeysHint(running: boolean): string {
  return running ? "Enter sends it to the agent now, ⌘/Ctrl+Enter when it is done, Shift+Enter starts a new line." : "Enter sends, Shift+Enter starts a new line.";
}
