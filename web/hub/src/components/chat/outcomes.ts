import type { Tone } from "./task-groups";

export const results = {
  needs_you: { word: "Needs you", tone: "wait" },
  blocked: { word: "Blocked", tone: "wait" },
  partial: { word: "Partial", tone: "wait" },
  review: { word: "In review", tone: "run" },
  verifying: { word: "Verifying", tone: "run" },
  verified: { word: "Verified", tone: "ok" },
  working: { word: "Working", tone: "run" },
  unknown: { word: "Not verified", tone: "neutral" },
  answered: { word: "Answered", tone: "neutral" },
  finished: { word: "Finished", tone: "neutral" },
  cancelled: { word: "Cancelled", tone: "neutral" },
} as const satisfies Record<string, { word: string; tone: Tone }>;

export type OutcomeState = keyof typeof results;
export interface Outcome {
  id: string;
  session: string;
  project: string;
  title: string;
  request: string;
  state: OutcomeState;
  note: string;
  url: string;
  sha: string;
  reviewer: string;
  at: string;
  job: string;
  number: number;
  revision: number;
  checks: string[];
  evidence: string[];
  can_resume: boolean;
  can_finish: boolean;
}

// The two kinds of rows use distinct IDs. A session's task is never a
// second queue item; its result belongs on the original conversation.
export function outcomeIndex(items: Outcome[]) {
  return new Map(items.map((item) => [item.session || item.id, item]));
}

export function matchesOutcome(item: Outcome, term: string) {
  if (!term) return true;
  // A bare PR number or #number should not match the digits of a different PR.
  const pr = term.match(/^(?:pr\s*)?#?(\d+)$/);
  if (pr) return !!item.number && item.number === Number(pr[1]);
  // An explicit result query must not turn “not verified” into “verified”.
  const state = (Object.keys(results) as OutcomeState[]).find((key) =>
    key === term || results[key].word.toLowerCase() === term);
  if (state) return item.state === state;
  return [item.project, item.title, item.request, item.id, item.note, item.url, item.sha,
    item.state, results[item.state].word, ...item.checks, ...item.evidence]
    .some((field) => field.toLowerCase().includes(term));
}

// `since` is the last visit, and "all" the whole history. What the owner
// finished is no news to them: it is in the history alone.
export function outcomeList(items: Outcome[], search: string, since: number | "all") {
  const term = search.trim().toLowerCase();
  // Search is always across all history, even after marking the updates seen.
  const all = since === "all" || !!term;
  return items.filter((item) => (all || (Date.parse(item.at) > since && item.state !== "finished")) && matchesOutcome(item, term));
}

// What "Finish all" ends: every listed result that nobody moves any more.
// One that asks the owner something is only among them once they picked
// "needs you", so a question is never closed along with the rest.
export function finishable(items: Outcome[], filter: OutcomeState | "all") {
  return items.filter((item) => item.can_finish && (filter === "needs_you" || item.state !== "needs_you"));
}

// What the hub answered, in words: a result that changed since the list was
// read is left as it is.
export function finishedWords(asked: number, finished: number) {
  const left = asked - finished;
  return "Finished " + finished + (finished === 1 ? " result." : " results.")
    + (left > 0 ? " " + left + " changed meanwhile and " + (left === 1 ? "was" : "were") + " left alone." : "");
}
