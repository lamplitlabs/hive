// Split a session: the parts that need no browser. A split is a new
// top-level session that starts with another session's conversation (POST
// chat with `split_from`). It is not a sub-session: it has no parent and
// reports back to nobody. The hub leaves one note in each of the two
// sessions, and the transcript shows each as a line that opens the other.

import type { ChatCreateInput, ConversationMessage } from "./api";

type Row = Pick<ConversationMessage, "role" | "content" | "n"> & { extra?: Record<string, unknown> };

const named = (v: unknown) => Array.isArray(v) && v.length > 0;

// Whether the new session's agent reads this row again: what the owner said
// (or attached), what the agent answered, a question it asked and the answer
// to it. Notes, approvals and the like stay behind (hive-harness
// `transcript_line`).
export function carried(m: Row): boolean {
  if (m.role === "question" || m.role === "answer") return true;
  if (m.role === "assistant") return m.content.trim() !== "";
  if (m.role === "user") return m.content.trim() !== "" || named(m.extra?.attachments) || named(m.extra?.images);
  return false;
}

// How many rows a split carries: all of them, or those up to row `upto`.
export function carriedCount(messages: Row[], upto = 0): number {
  return messages.filter((m) => carried(m) && (upto <= 0 || m.n <= upto)).length;
}

export const messagesWord = (n: number) => n + (n === 1 ? " message" : " messages");

// About how much of a conversation the new agent reads at once: past this
// many characters it gets the newest part and a line that says how to read
// the rest (hive-harness `TRANSCRIPT_CARRY_CHARS`).
export const SPLIT_CARRY_CHARS = 120_000;

export function carriedChars(messages: Row[], upto = 0): number {
  return messages.filter((m) => carried(m) && (upto <= 0 || m.n <= upto)).reduce((sum, m) => sum + m.content.length, 0);
}

// The panel's "It starts with" card, for a Code or a Work session. `long`:
// the conversation is more than the agent reads at once.
export function carryLines(count: number, work: boolean, folder = "", long = false): { title: string; detail: string } {
  if (!count)
    return {
      title: "Nothing yet",
      detail: "Nothing has been said in this session, so the new one starts with your message alone.",
    };
  const kept = work
    ? folder
      ? "It works in the same folder, " + folder + "."
      : "It gets a folder of its own; the files made here stay with this session."
    : "The files it changed stay with this session.";
  return {
    title: "This whole conversation",
    detail:
      messagesWord(count) +
      ": what you asked and what the agent answered. " +
      (long ? "It is long, so the agent reads the newest part and looks up the rest when it needs it. " : "") +
      kept,
  };
}

// Why a split can't start yet, or "" when it can: an agent needs a model
// provider to think with. `provider` is the sign-in as the Sessions page
// reads it; unknown (still loading) never blocks.
export function splitBlock(provider: { label: string; loggedIn: boolean; expired: boolean } | null | undefined): string {
  if (!provider) return "";
  if (provider.expired) return provider.label + " sign-in expired. Sign in again on the Sessions page, then split.";
  if (!provider.loggedIn) return "Connect a model provider on the Sessions page first: an agent needs one to think with.";
  return "";
}

// Why the session's own project cannot take the new session, or "" when it
// can: the project was removed or switched off since the session started,
// and the hub refuses a session in it. `active` is the slugs of the active
// projects; unknown (still loading) never blocks.
export function splitProjectGone(project: string, active: string[] | null | undefined): string {
  if (!project || !active || active.includes(project)) return "";
  return project + " is no longer an active project. Pick another one for the new session.";
}

// What the panel says under its title.
export function splitAbout(work: boolean): string {
  return work
    ? "A session of its own that starts with this conversation. It does not report back here; this session stays as it is."
    : "A session of its own that starts with this conversation. It works on a branch of its own and does not report back here; this session stays as it is.";
}

// The write: the new session's first message, the session it is split off
// and, for a Code session, the project it works in ("" keeps the source's).
export function splitInput(source: string, text: string, project = ""): ChatCreateInput {
  const p = project.trim();
  return { text: text.trim(), split_from: source, ...(p ? { project: p } : {}) };
}

const str = (v: unknown) => (typeof v === "string" ? v : "");

// The note that opens a split session: where it came from and how much of
// that conversation it carries.
export interface SplitFrom {
  id: string;
  title: string;
  messages: number;
  // The conversation is longer than what an agent is handed at the start:
  // it read the newest part, and was told how to read the rest.
  long: boolean;
}
export function splitFromOf(extra: Record<string, unknown> | null | undefined): SplitFrom | null {
  const id = str(extra?.split_from);
  if (!id) return null;
  const n = Number(extra?.messages);
  return { id, title: str(extra?.title), messages: Number.isFinite(n) && n > 0 ? Math.floor(n) : 0, long: extra?.long === true };
}

// What the new session's opening line says after the name of the session it
// was split from.
export function splitFromWords(from: SplitFrom): string {
  if (!from.messages) return ". Nothing had been said there yet.";
  return (
    ". It starts with that conversation (" +
    messagesWord(from.messages) +
    (from.long ? "; it is long, so the agent read the newest part and looks up the rest when it needs it" : "") +
    ")."
  );
}

// The note left in the session that was split: the session split off it.
export interface SplitTo {
  id: string;
  title: string;
}
export function splitToOf(extra: Record<string, unknown> | null | undefined): SplitTo | null {
  const id = str(extra?.split);
  return id ? { id, title: str(extra?.title) } : null;
}
