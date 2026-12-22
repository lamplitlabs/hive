// The Sessions page's pure logic (spec "Sessions"): which state icon a row
// in the list shows, the one-time tip under the new-session composer,
// which icon a tool call and a changed file get, and how consecutive tool
// calls fold into one row. Plain TypeScript without React or icons so
// node --test imports it directly; the components map the names returned
// here to lucide icons.

import type { HarnessStep, RunningCommand } from "@/lib/api";

// ----- the list -------------------------------------------------------------

// A row's state: working (the spinner - its turn runs, or the turn is over
// and a command or a sub-session it started still runs), asks (a marigold
// dot - the agent waits on you, or its pull request does and nobody is
// moving its branch), stopped (a marigold pause - Hive stopped its turn to
// restart and nothing carried it on, so it waits for a message), done (a
// tick), open (the quiet speech bubble). Status by icon and word, never
// colour alone.
export type SessionState = "working" | "asks" | "stopped" | "done" | "open";

// The row note Hive leaves on a conversation whose turn it stopped itself
// (RESTART_NOTE in crates/hive-harness/src/conversation.rs); the next turn
// clears it.
export const RESTART_NOTE = "Hive restarted during the last turn";

export interface SessionLike {
  id?: string;
  status: string;
  note?: string;
  // The session this one is a sub-session of; "" for a session of its own.
  parent?: string;
  live?: { status: string; background?: RunningCommand[] | null } | null;
  // `behind`: the session's branch holds commits the pull request has not
  // got (the hub's answer; absent from hubs older than the field).
  pr?: { state: string; behind?: boolean } | null;
}

// Pull request states that are the owner's turn (task-groups.ts
// PR_NEEDS_OWNER), spelled out here so this file imports nothing at runtime.
const PR_ASKS = new Set(["needs_owner", "review_failed", "held_for_owner"]);

// A sub-session works on its parent's branch, so the hub gives it the same
// pull request; the pull request is the parent's to answer for.
export function subSession(c: SessionLike): boolean {
  return !!c.parent && c.parent !== c.id;
}

// Whether the session's pull request waits on the owner now. A review that
// handed the pull request over spoke of the commit it read, so its ask
// stands only while nobody is moving the branch past that commit: the
// session's turn is over, no sub-session of it is at work, and the branch
// holds nothing the pull request lacks. The owner who writes again has the
// agent at work on the same branch: the row says Working, then that the
// pull request is being updated, and the ask comes back with the review of
// the new commit - or at once, when the turn changed nothing. A command the
// agent left running does not move the branch, so the ask stands over it.
// The row's word and section read the same answer (task-groups.ts
// sessionPrMood and groupOf; task-groups.test.mjs holds the two together).
export function prAsks(c: SessionLike, subs: SessionLike[] = []): boolean {
  if (!c.pr || !PR_ASKS.has(c.pr.state) || c.pr.behind || subSession(c)) return false;
  const status = c.live?.status || c.status;
  if (status === "running" || status === "waiting") return false;
  return !subs.some((k) => sessionState(k) === "working");
}

// The state by the session's own turn, whatever it left running.
function turnState(c: SessionLike, subs: SessionLike[] = []): SessionState {
  const status = c.live?.status || c.status;
  if (status === "waiting" || status === "decision") return "asks";
  if (status === "running") return "working";
  if (prAsks(c, subs)) return "asks";
  if (status === "closed" || status === "archived") return "done";
  if (status === "idle" && c.note === RESTART_NOTE) return "stopped";
  return "open";
}

// `subs` are the session's sub-sessions where the caller has them (a list
// row, the session's page). A session whose turn is over is still working
// while a command its agent left running, or a sub-session, goes on.
export function sessionState(c: SessionLike, subs: SessionLike[] = []): SessionState {
  return carriesOn(c, subs) ? "working" : turnState(c, subs);
}

// ----- what carries on after the turn ----------------------------------------

// A session's turn can be over while work it started goes on: a command its
// agent left running in the background (`live.background`), or a
// sub-session still at it. Such a session is neither idle nor done, and
// the list, the session's header and the card above its message box say so.
export interface Carried<T> {
  commands: RunningCommand[];
  subs: T[];
}

// The commands a session's agent left running. An older hub's live state
// has no list.
export function backgroundOf(live: { background?: RunningCommand[] | null } | null | undefined): RunningCommand[] {
  const list = live?.background;
  return Array.isArray(list) ? list : [];
}

// Everything a session still has running, whatever its own turn does: its
// commands and the sub-sessions at work (their turn runs, or it is over and
// a command of theirs still runs). A sub-session that asks you or was
// stopped by a restart is your turn and is said as that, not here. An
// archived session was put away with all it ran.
export function carried<T extends SessionLike>(c: SessionLike, subs: T[] = []): Carried<T> {
  if ((c.live?.status || c.status) === "archived") return { commands: [], subs: [] };
  return { commands: backgroundOf(c.live), subs: subs.filter((k) => sessionState(k) === "working") };
}

// Whether that is what the session is known by: its own turn is over
// (idle, ended or finished) and nothing waits on you. While a turn runs the
// session is working anyway; a question, a pull request that needs you now
// (prAsks: not one whose branch a sub-session is still at work on) and a
// stop by a restart come first.
export function carriesOn(c: SessionLike, subs: SessionLike[] = []): boolean {
  const status = c.live?.status || c.status;
  if (prAsks(c, subs)) return false;
  if (status === "waiting" || status === "decision" || status === "running") return false;
  if (status === "idle" && c.note === RESTART_NOTE) return false;
  const on = carried(c, subs);
  return on.commands.length + on.subs.length > 0;
}

// Whether a session has anything of its own running: its turn, or a command
// its agent left running. What "2 other sessions are working right now"
// counts, each session once (a sub-session is a row of its own there).
export function atWork(c: SessionLike): boolean {
  return (c.live?.status || c.status) === "running" || carried(c).commands.length > 0;
}

const count = (n: number, word: string) => n + " " + word + (n === 1 ? "" : "s");

// The word a session carries while its turn is over and something still
// runs: "2 commands running", "1 sub-session working", "2 commands, 1
// sub-session". Empty when nothing runs.
export function carriedWord(on: { commands: unknown[]; subs: unknown[] }): string {
  const c = on.commands.length;
  const k = on.subs.length;
  if (c && k) return count(c, "command") + ", " + count(k, "sub-session");
  if (c) return count(c, "command") + " running";
  if (k) return count(k, "sub-session") + " working";
  return "";
}

// The card's heading. `over` says the session's own turn has ended, which
// is when the card is news: "2 commands still running".
export function carriedHeading(on: { commands: unknown[]; subs: unknown[] }, over: boolean): string {
  const c = on.commands.length;
  const k = on.subs.length;
  const still = over ? "still " : "";
  if (c && k) return count(c, "command") + " and " + count(k, "sub-session") + " " + still + "at work";
  if (c) return count(c, "command") + " " + still + "running";
  if (k) return count(k, "sub-session") + " " + still + "working";
  return "";
}

// Under the heading once the turn is over: why the session is not done.
export function carriedLine(on: { commands: unknown[]; subs: unknown[] }): string {
  return "The turn is over; " + (on.commands.length + on.subs.length === 1 ? "this carries on." : "these carry on.");
}

// What becomes of a command. One handed over (`process notify`) outlives
// the turn and wakes the agent with its result; one the agent still holds
// runs until the agent stops it, and ends with the agent's session, which
// Hive lets go once it has sat idle (the setting chat.idle_release_minutes).
export const KEPT_HINT = "The agent carries on when it ends";
export const HELD_HINT = "Ends when Hive lets the idle agent go";

export function commandHint(p: { kept: boolean }): string {
  return p.kept ? KEPT_HINT : HELD_HINT;
}

// What a command is called: the agent's sentence about it, or the command
// itself when it gave none. `plain` is a Work session read in everyday
// words (work-steps.ts), which shows no command line anywhere: there an
// unnamed command is "A step on this computer".
export const PLAIN_COMMAND = "A step on this computer";

export function commandName(p: { title: string; command: string }, plain = false): string {
  return p.title.trim() || (plain ? PLAIN_COMMAND : p.command.trim());
}

// The sub-sessions a finished session leaves behind: still working, waiting
// on you, or stopped by a restart with nothing carrying them on. A quiet
// (open) or finished one is not counted, also while a command it left
// running goes on: its turn is over and its report came back, so its work
// is not missing from anything (the card above the message box names it).
export function unfinished<T extends SessionLike>(subs: T[]): T[] {
  return subs.filter((k) => {
    const s = turnState(k);
    return s === "working" || s === "asks" || s === "stopped";
  });
}

// The StatusIcon kind each state draws (status-badge.tsx); "open" has no
// status kind and draws MessageSquare muted instead.
export const SESSION_STATE_ICON: Record<SessionState, string | null> = {
  working: "running",
  asks: "waiting",
  stopped: "paused",
  done: "done",
  open: null,
};

export const SESSION_STATE_WORD: Record<SessionState, string> = {
  working: "Working",
  asks: "Asked you",
  stopped: "Stopped by a restart",
  done: "Done",
  open: "Open",
};

// ----- the one-time tip -----------------------------------------------------

// Where the dismissal lives; `storage` is injectable so tests (and a hub
// rendered without a window) need no localStorage.
export const TIP_KEY = "hive.hub.tip.new-session";
// Work mode's tip has its own flag: its words are other words.
export const WORK_TIP_KEY = "hive.hub.tip.work-session";

export interface TipStorage {
  getItem(key: string): string | null;
  setItem(key: string, value: string): void;
}

function tipStorage(storage?: TipStorage | null): TipStorage | null {
  if (storage) return storage;
  try {
    return typeof localStorage === "undefined" ? null : localStorage;
  } catch {
    return null;
  }
}

export function tipDismissed(storage?: TipStorage | null, key: string = TIP_KEY): boolean {
  const s = tipStorage(storage);
  if (!s) return false;
  try {
    return s.getItem(key) === "1";
  } catch {
    return false;
  }
}

export function dismissTip(storage?: TipStorage | null, key: string = TIP_KEY): void {
  const s = tipStorage(storage);
  if (!s) return;
  try {
    s.setItem(key, "1");
  } catch {
    // Private mode or a full store: the tip comes back next time, no harm.
  }
}

// ----- tool calls -----------------------------------------------------------

// The icon name a tool call row shows, by the step's kind (the harness
// records "command" for bash, "fetch" for fetch and web_search, "subagent"
// for subagent and chat) or by the tool's name when a step kind is not
// known. Names are lucide icons; the component resolves them.
export type ToolIconName =
  | "Terminal"
  | "SquareTerminal"
  | "FilePen"
  | "FileText"
  | "Globe"
  | "Search"
  | "Bot"
  | "MousePointerClick"
  | "Wrench";

export function toolIcon(name: string | null | undefined): ToolIconName {
  const k = (name || "").trim().toLowerCase();
  switch (k) {
    case "bash":
    case "shell":
    case "command":
    case "observation":
    case "process":
      return "Terminal";
    // What the agent typed, read or pressed in the session's shared terminal.
    case "terminal":
      return "SquareTerminal";
    case "edit":
    case "write":
      return "FilePen";
    case "read":
      return "FileText";
    case "fetch":
    case "web_search":
    case "browser":
    case "page":
      return "Globe";
    case "grep":
    case "glob":
    case "search":
      return "Search";
    case "subagent":
    case "chat":
    case "task":
      return "Bot";
    // The computer tool (ADR-048): the agent sees and works apps on screen.
    case "computer":
      return "MousePointerClick";
    default:
      return "Wrench";
  }
}

// What a tool call row says in mono: the command for a shell step, the
// path for a file step, the first non-empty line of the content otherwise.
export function toolSummary(s: {
  kind: string;
  command: string;
  content: string;
  title?: string;
}): string {
  const first = (t: string) =>
    (t || "").split("\n").find((l) => l.trim())?.trim() ?? "";
  if (s.kind === "command") return first(s.command) || s.title || "";
  return first(s.command) || first(s.content) || s.title || "";
}

// "1.2s", "340ms", "2m 5s": how long a call took, from its duration or
// from the result's; nothing under 100 ms is worth printing.
export function toolDuration(ms: number | null | undefined): string {
  const n = Math.max(0, Math.round(ms ?? 0));
  if (n < 100) return "";
  if (n < 1000) return n + "ms";
  const s = Math.round(n / 1000);
  if (s < 60) return (n < 10000 ? (n / 1000).toFixed(1) : String(s)) + "s";
  const m = Math.floor(s / 60);
  return s % 60 ? m + "m " + (s % 60) + "s" : m + "m";
}

// Consecutive tool calls fold under one "N tool calls · Xs" row: a run of
// two or more items that are plain tool calls (not a thought, not a note)
// becomes a group; anything else stands alone. The caller keeps the items'
// rendering; this only decides the folds.
export interface ToolCallLike {
  step: { kind: string; duration_ms: number };
  result: { duration_ms: number } | null;
  thought?: number;
}

export type ToolGroup<T extends ToolCallLike> =
  | { kind: "one"; item: T }
  | { kind: "many"; items: T[]; ms: number };

const TOOL_KINDS = new Set([
  "command",
  "read",
  "grep",
  "glob",
  "edit",
  "write",
  "mcp",
  "skill",
  "fetch",
  "process",
  "memory",
  "search",
  "subagent",
  "task",
  "hook",
  "computer",
  "terminal",
  "browser",
]);

export function isToolCall(it: ToolCallLike): boolean {
  return !it.thought && TOOL_KINDS.has(it.step.kind);
}

export function callMs(it: ToolCallLike): number {
  return Math.max(0, it.result?.duration_ms || it.step.duration_ms || 0);
}

export function groupToolCalls<T extends ToolCallLike>(
  items: T[],
  min = 2,
): ToolGroup<T>[] {
  const out: ToolGroup<T>[] = [];
  let run: T[] = [];
  const flush = () => {
    if (run.length >= min)
      out.push({
        kind: "many",
        items: run,
        ms: run.reduce((n, it) => n + callMs(it), 0),
      });
    else for (const it of run) out.push({ kind: "one", item: it });
    run = [];
  };
  for (const it of items) {
    if (isToolCall(it)) {
      run.push(it);
      continue;
    }
    flush();
    out.push({ kind: "one", item: it });
  }
  flush();
  return out;
}

// "3 tool calls · 4.2s"
export function toolGroupLabel(n: number, ms: number): string {
  const d = toolDuration(ms);
  return `${n} tool call${n === 1 ? "" : "s"}` + (d ? ` · ${d}` : "");
}

// ----- changed files --------------------------------------------------------

export type FileIconName =
  | "FileCode"
  | "FileJson"
  | "FileText"
  | "Image"
  | "File";

const CODE = new Set([
  "ts",
  "tsx",
  "rs",
  "js",
  "mjs",
  "cjs",
  "jsx",
  "py",
  "go",
  "sh",
  "css",
  "sql",
  "html",
  "htm",
  "toml",
  "yaml",
  "yml",
]);
const IMAGE = new Set(["png", "jpg", "jpeg", "gif", "webp", "svg", "avif"]);
const TEXT = new Set(["md", "markdown", "txt", "log", "csv", "tsv"]);

export function fileIcon(path: string | null | undefined): FileIconName {
  const name = (path || "").split("/").pop() || "";
  const dot = name.lastIndexOf(".");
  const ext = dot >= 0 ? name.slice(dot + 1).toLowerCase() : "";
  if (ext === "json") return "FileJson";
  if (CODE.has(ext)) return "FileCode";
  if (IMAGE.has(ext)) return "Image";
  if (TEXT.has(ext)) return "FileText";
  return "File";
}

// Steps that count as a HarnessStep tool call, for callers typed on the
// wire shape.
export function stepIsToolCall(s: Pick<HarnessStep, "kind">): boolean {
  return TOOL_KINDS.has(s.kind);
}
