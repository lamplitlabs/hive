// The session view's words for computer use (ADR-048, docs/design/
// computer-use.md 5.2): what a `computer` step shows, what the approval
// card for the `computer` tool says, what its Always choice allows, and
// where the ring sits on the screenshot. Pure: no React and no "@/"
// imports, so computer-words.test.mjs drives it under node --test;
// components/chat/chat.tsx renders it.

// ----- a step ------------------------------------------------------------------

export interface ComputerStepView {
  /** What the agent did, in plain words: "Clicked", "Took a screenshot". */
  label: string;
  /** The request, the way other tool steps show theirs: "click left 412,233 · Safari". */
  request: string;
  /** What came back: "clicked left at 412,233 in Safari". */
  result: string;
  /** A screenshot step's picture, a file name in the session's artifacts; "" otherwise. */
  image: string;
  /** The action was not done: refused, denied or failed. */
  bad: boolean;
}

const DID: Record<string, string> = {
  screenshot: "Took a screenshot",
  click: "Clicked",
  scroll: "Scrolled",
  type: "Typed",
  key: "Pressed a key",
  focus: "Brought an app to the front",
};
const TRIED: Record<string, string> = {
  screenshot: "Could not take a screenshot",
  click: "Could not click",
  scroll: "Could not scroll",
  type: "Could not type",
  key: "Could not press a key",
  focus: "Could not bring an app to the front",
};

/** What a step of kind `computer` shows. It carries its result itself; no observation follows it. */
export function computerStep(s: { command?: string; content?: string; image?: string | null; exit_code?: number | null }): ComputerStepView {
  const request = (s.command || "").trim();
  const result = (s.content || "").trim();
  const code = s.exit_code;
  const bad = (typeof code === "number" && code !== 0) || /^(refused|denied|not allowed)\b/i.test(result);
  const action = (/^[a-z_]+/i.exec(request)?.[0] ?? "").toLowerCase();
  return {
    label: (bad ? TRIED[action] : DID[action]) ?? (bad ? "Could not use the computer" : "Used the computer"),
    request: request || result.split("\n")[0] || "",
    result,
    image: typeof s.image === "string" ? s.image.trim() : "",
    bad,
  };
}

// ----- the approval card -------------------------------------------------------

export interface ComputerApproval {
  tool: string;
  summary: string;
  always: string;
  image?: string | null;
  mark?: { x: number; y: number } | null;
  app_name?: string | null;
  /** Auto does not answer this one. */
  must_ask?: boolean;
  /** Seen through the team's address: it is answered on the Mac that runs Hive. */
  local_only?: boolean;
}

export function isComputerApproval(p: { tool?: string } | null | undefined): boolean {
  return (p?.tool || "").trim() === "computer";
}

/** The card's heading: the summary as a sentence, "Click left at 412,233 in Safari". */
export function approvalHeading(summary: string | null | undefined): string {
  const t = (summary || "").trim().replace(/\s+/g, " ");
  if (!t) return "Use the computer";
  return t.charAt(0).toUpperCase() + t.slice(1);
}

/** `computer(click:com.apple.Safari)` as its parts; null for anything else. */
export function parseAlways(always: string | null | undefined): { action: string; app: string } | null {
  const m = /^computer\(\s*([a-z_]+)\s*(?::\s*([^)]*?))?\s*\)$/i.exec((always || "").trim());
  if (!m) return null;
  return { action: m[1].toLowerCase(), app: (m[2] || "").trim() };
}

/** The app a summary names: "click left at 412,233 in Safari", "focus Safari" and "bring Safari to the front" name Safari. */
export function appInSummary(summary: string | null | undefined): string {
  const t = (summary || "").trim();
  const m = /\s(?:in|into|of)\s+([^,;:]+?)\s*$/.exec(t) ?? /^bring\s+(.+?)\s+to the front$/i.exec(t) ?? /^focus\s+(?:on\s+)?([^,;:]+?)\s*$/i.exec(t);
  return m ? m[1].trim() : "";
}

const ALWAYS: Record<string, (app: string) => string> = {
  click: (app) => "clicks in " + app,
  type: (app) => "typing in " + app,
  key: (app) => "key presses in " + app,
  scroll: (app) => "scrolling in " + app,
  focus: (app) => "bringing " + app + " to the front",
};

/**
 * What the Always choice allows, in words: "Always allow clicks in Safari in
 * this session". "" for an empty rule (no Always choice). The app's name
 * comes from the hub when it sends one, else from the summary, else it is
 * the bundle id. A rule of another tool keeps the plain "Always allow".
 */
export function alwaysLabel(p: Pick<ComputerApproval, "always" | "summary" | "app_name">): string {
  const rule = (p.always || "").trim();
  if (!rule) return "";
  const r = parseAlways(rule);
  if (!r) return "Always allow";
  if (r.action === "screenshot") return "Always allow screenshots in this session";
  const words = ALWAYS[r.action];
  const app = (p.app_name || "").trim() || appInSummary(p.summary) || r.app;
  if (!words || !app) return "Always allow this in this session";
  return "Always allow " + words(app) + " in this session";
}

/** Where the ring's centre sits on the picture, in percent; null without a usable mark. */
export function markPosition(mark: { x?: unknown; y?: unknown } | null | undefined): { left: string; top: string } | null {
  if (!mark) return null;
  const { x, y } = mark;
  if (typeof x !== "number" || typeof y !== "number" || !Number.isFinite(x) || !Number.isFinite(y)) return null;
  if (x < 0 || x > 1 || y < 0 || y > 1) return null;
  const pct = (v: number) => Math.round(v * 10000) / 100 + "%";
  return { left: pct(x), top: pct(y) };
}

/** Under the picture: what it is, and what the ring means when there is one. */
export function imageCaption(marked: boolean): string {
  return marked ? "The newest screenshot. The ring marks where it would land." : "The newest screenshot.";
}

/**
 * Under the heading when the session is on Auto and this card waits all the
 * same (`must_ask`): the owner switched Auto on and would wonder why it
 * asks. Short, because the hub's own reason ("Computer use is set to ask,
 * so every action waits for you.") stands right above it. "" when there is
 * nothing to explain.
 */
export function mustAskNote(p: { must_ask?: boolean } | null | undefined, auto: boolean): string {
  return p?.must_ask && auto ? "Auto does not answer this one. It waits for your own yes." : "";
}

/** A card seen through the team's address (`local_only`): no picture, no detail and no buttons, and these words instead. */
export const LOCAL_ONLY = {
  title: "Answer this on the Mac that runs Hive",
  body: "This console is open at your team's address. What an agent does on your screen is shown and answered on that Mac only, so there is no picture here and no button.",
};

/** Whether the card offers its buttons: not through the team's address. */
export function canAnswerHere(p: { local_only?: boolean } | null | undefined): boolean {
  return !p?.local_only;
}
