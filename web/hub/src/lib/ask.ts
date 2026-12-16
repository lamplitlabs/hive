// Ask (the console's quick answer box): the parts that need no browser.
// The panel in components/ask keeps one conversation per project in this
// tab's sessionStorage; the model only ever sees the last few turns.

import type { AskAnswer, AskSource, AskTurn } from "./api";

// Turns kept per project in this browser tab.
export const ASK_HISTORY_CAP = 20;
// Turns sent back with the next question so follow-ups make sense.
export const ASK_SEND_TURNS = 6;
// The server refuses longer questions (hive_ask::MAX_QUESTION).
export const ASK_MAX_QUESTION = 2000;

export const ASK_STARTERS = ["What waits for me?", "What is blocked, and on whom?", "What changed in the last day?", "What are the agents working on right now?"];

export type AskMessage =
  | { role: "user"; content: string; at: string }
  | {
      role: "assistant";
      content: string;
      at: string;
      sources: AskSource[];
      facts_only: boolean;
      note: string;
      model: string;
      provider: string;
      elapsed_ms: number;
    };

export function askStorageKey(project: string): string {
  return "hive.ask." + (project.trim() || "all");
}

export function trimHistory<T>(turns: T[], cap: number = ASK_HISTORY_CAP): T[] {
  return turns.length > cap ? turns.slice(turns.length - cap) : turns;
}

// What the model sees again: the last turns, words only.
export function historyForRequest(messages: AskMessage[], turns: number = ASK_SEND_TURNS): AskTurn[] {
  return trimHistory(messages, turns)
    .filter((m) => m.content.trim())
    .map((m) => ({ role: m.role, content: m.content }));
}

export function answerMessage(a: AskAnswer, at: string): AskMessage {
  return {
    role: "assistant",
    content: a.answer,
    at,
    sources: Array.isArray(a.sources) ? a.sources : [],
    facts_only: !!a.facts_only,
    note: a.note || "",
    model: a.model || "",
    provider: a.provider || "",
    elapsed_ms: a.elapsed_ms || 0,
  };
}

// A reason for a facts-only answer, in the owner's words, with the way out.
export function factsOnlyHint(note: string): string {
  const n = note.trim();
  if (!n) return "No model answered, so these are the matching facts.";
  if (n === "not signed in") return "No model is signed in, so these are the matching facts. Sign in on the Runs page for a worded answer.";
  if (n.startsWith("the model did not answer")) return "The model was too slow (" + n + "), so these are the matching facts. Ask again, or pick a faster Ask model in Settings.";
  if (n.startsWith("the model provider")) return "The model provider did not open (" + n + "), so these are the matching facts. Check the provider on the Runs page.";
  return "No model answered (" + n + "), so these are the matching facts.";
}

export function elapsedWord(ms: number): string {
  if (!ms || ms < 0) return "";
  return ms < 950 ? Math.round(ms) + " ms" : (ms / 1000).toFixed(1) + " s";
}

type StorageLike = Pick<Storage, "getItem" | "setItem" | "removeItem">;

export function readHistory(storage: StorageLike | null | undefined, project: string): AskMessage[] {
  if (!storage) return [];
  try {
    const raw = storage.getItem(askStorageKey(project));
    if (!raw) return [];
    const parsed: unknown = JSON.parse(raw);
    if (!Array.isArray(parsed)) return [];
    return trimHistory(parsed.filter(isMessage));
  } catch {
    return [];
  }
}

export function writeHistory(storage: StorageLike | null | undefined, project: string, messages: AskMessage[]): void {
  if (!storage) return;
  try {
    const key = askStorageKey(project);
    if (!messages.length) storage.removeItem(key);
    else storage.setItem(key, JSON.stringify(trimHistory(messages)));
  } catch {
    // A full or blocked storage loses the history, never the answer on screen.
  }
}

function isMessage(v: unknown): v is AskMessage {
  if (!v || typeof v !== "object") return false;
  const m = v as Record<string, unknown>;
  if (typeof m.content !== "string" || typeof m.at !== "string") return false;
  if (m.role === "user") return true;
  return m.role === "assistant" && Array.isArray(m.sources);
}

// ----- from Ask into work ------------------------------------------------------
//
// Ask answers and changes nothing. When the answer shows there is something
// to do, the panel starts a session or gives a task that begins with the Ask
// conversation: it rides along as a block under the owner's own words, since
// that conversation lives in this browser tab and nowhere on the hub.

export type AskWork = "session" | "task";

export const ASK_WORK: Record<AskWork, { open: string; go: string; ask: string; hint: string; failed: string }> = {
  session: {
    open: "Start a session",
    go: "Start session",
    ask: "What should the agent do?",
    hint: "One agent starts on it now, in a session of its own.",
    failed: "The session did not start",
  },
  task: {
    open: "Give as a task",
    go: "Give task",
    ask: "What should the team do?",
    hint: "The project's lead agent plans it into steps and hands them out.",
    failed: "The task wasn't given",
  },
};

export function askAnswers(messages: AskMessage[]): number {
  return messages.filter((m) => m.role === "assistant" && m.content.trim()).length;
}

// The line over the box that offers the two ways on, once Ask has answered.
export const ASK_STRIP = "Take it from here";

// What rides along, as the form names it.
export function askCarryWord(answers: number): string {
  return "this Ask conversation (" + answers + (answers === 1 ? " answer" : " answers") + ")";
}

// The form's line under the box: what the work starts with, and what
// happens next. Where it runs is the project picked beside it.
export function askWorkLine(kind: AskWork, answers: number): string {
  return "Starts with " + askCarryWord(answers) + ". " + ASK_WORK[kind].hint;
}

// What the form still waits for, the first missing thing first; "" when it
// can go. `name` is the task's name as it will be made from the words (the
// hub wants three letters or more); a session's agent may pick the project,
// a task goes to one project's team.
export function askWorkMissing(kind: AskWork, text: string, project: string, name: string = text.trim()): string {
  if (!text.trim()) return kind === "task" ? "Say what the team should do." : "Say what the agent should do.";
  if (kind === "task" && name.trim().length < 3) return "Say a little more: the first line names the task.";
  if (kind === "task" && !project) return "Pick a project: a task goes to one project's team.";
  return "";
}

const ASK_MARK = "\n\n---\n## From Ask\n";
const oneLine = (s: string) => s.replace(/\s+/g, " ").trim();

// The Ask conversation as the block that rides along: each question, each
// answer and what the answer was based on, oldest first. "" when nothing
// was answered.
export function askContext(messages: AskMessage[], scope: string): string {
  const turns = messages.filter((m) => m.content.trim());
  if (!turns.some((m) => m.role === "assistant")) return "";
  const parts = turns.map((m) => {
    if (m.role === "user") return "**Asked:** " + m.content.trim();
    const based = m.sources.length
      ? "\n\nBased on:\n" + m.sources.map((s) => "- " + s.source + " " + s.id + (s.project ? " (" + s.project + ")" : "") + (s.summary ? ": " + oneLine(s.summary) : "")).join("\n")
      : "";
    return "**Answered" + (m.facts_only ? " (matching facts only, no model spoke)" : "") + ":**\n\n" + m.content.trim() + based;
  });
  return "Before starting this, the owner put the questions below to Hive's Ask panel about " + scope + ". Ask answered from what Hive knew at that moment, so check what the work depends on.\n\n" + parts.join("\n\n");
}

// The first message of a session, or a task's brief: the owner's words, then
// the Ask conversation.
export function withAskContext(text: string, messages: AskMessage[], scope: string): string {
  const context = askContext(messages, scope);
  return context ? text.trim() + ASK_MARK + context : text.trim();
}

// A message as the transcript shows it: the owner's words, and the Ask
// conversation it carried folded away under them.
export function splitAskContext(content: string): { text: string; ask: string; answers: number } {
  const at = content.lastIndexOf(ASK_MARK);
  if (at < 0) return { text: content, ask: "", answers: 0 };
  const ask = content.slice(at + ASK_MARK.length).trim();
  return { text: content.slice(0, at).trim(), ask, answers: (ask.match(/^\*\*Answered/gm) ?? []).length };
}
