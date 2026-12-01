// A project's Board lists in the console (TASK-205): what is live comes
// whole, the finished rows a page at a time from the hub
// (crates/hive-hub/src/board_list.rs), newest first, and "Show older" adds
// the next page under the ones on screen. Pure: no react and no "@/"
// imports, so node --test runs it (board-state.test.mjs).

export const BOARD_PAGE = 100;
export const THREAD_STATUSES = ["open", "stale", "closed"] as const;
export type ThreadStatus = (typeof THREAD_STATUSES)[number];
// The two a vote or the planner still moves; every other status is finished
// (carded, built, tried, rejected, expired, closed).
export const LIVE_SUGGESTIONS = ["eligible", "needs votes"];

// One page as the hub answers it.
export interface Page<T> {
  rows: T[];
  total: number;
  has_more: boolean;
  next_before: string | null;
}

type Params = Record<string, string | number | undefined | null>;

// projects/<slug>/<route>?<params>, empty parameters left out.
export function boardListPath(slug: string, route: "threads" | "suggestions" | "claims", params: Params = {}): string {
  const q = new URLSearchParams();
  for (const [k, v] of Object.entries(params)) if (v !== undefined && v !== null && v !== "") q.set(k, String(v));
  const s = q.toString();
  return "projects/" + encodeURIComponent(slug) + "/" + route + (s ? "?" + s : "");
}

// The cursor that names `row` the way the hub writes next_before:
// "<time>~<key>". The overview's stale claims are the first page of
// GET claims, so the next page starts after the last of them.
export function cursorOf(row: Record<string, unknown> | undefined, at: string, key: string): string | null {
  if (!row || !row[key]) return null;
  return String(row[at] ?? "") + "~" + String(row[key]);
}

// The pages of a list as one, in the order given, each row once. A row
// that moved between two reads can sit on two pages; the first page given
// (the freshest read) says what it looks like.
export function mergePages<T>(pages: T[][], keyOf: (row: T) => string): T[] {
  const seen = new Set<string>();
  const out: T[] = [];
  for (const page of pages)
    for (const row of page) {
      const k = keyOf(row);
      if (!seen.has(k)) {
        seen.add(k);
        out.push(row);
      }
    }
  return out;
}

// "100 of 1,600 closed threads shown" while some are not on screen yet,
// nothing once they all are.
export function shownLine(shown: number, total: number, what = ""): string {
  if (total <= shown) return "";
  return count(shown) + " of " + count(total) + (what ? " " + what : "") + " shown";
}

// "660 finished suggestions are hidden." - what stands where they would.
export function hiddenLine(n: number, what = "finished suggestion"): string {
  return (n === 1 ? "1 " + what + " is" : count(n) + " " + what + "s are") + " hidden.";
}

const count = (n: number) => n.toLocaleString("en-US");

// The Threads tab's chips, counted by the hub over the whole project: the
// Open chip, the tab badge and the Overview heading count the same open
// threads.
export function threadChips(counts: Partial<Record<string, number>> | undefined): { id: ThreadStatus; label: string; n: number | undefined }[] {
  const n = (s: string) => (counts ? (counts[s] ?? 0) : undefined);
  return [
    { id: "open", label: "Open", n: n("open") },
    { id: "stale", label: "Stale", n: n("stale") },
    { id: "closed", label: "Closed", n: n("closed") },
  ];
}

export const threadStatus = (v: string | null | undefined): ThreadStatus => (v === "stale" || v === "closed" ? v : "open");

// What a status means, said under the chips.
export function threadStatusLine(status: ThreadStatus, staleDays: number | undefined): string {
  const days = staleDays && staleDays > 0 ? staleDays : 30;
  if (status === "stale") return "Stale: still open, but nobody has posted in it for " + days + " days. Newest activity first.";
  if (status === "closed") return "Closed: a post settled it. Newest activity first.";
  return "";
}

// The rows already on screen narrowed to an area and the words typed, the
// way the hub's `in` and `q` narrow them, so typing narrows at once.
export function matchesThread(t: { key: string; area: string; summary: string }, area: string, text: string): boolean {
  if (area && area !== "all" && t.area !== area) return false;
  const words = text.trim().toLowerCase();
  return !words || t.key.toLowerCase().includes(words) || t.summary.toLowerCase().includes(words);
}

// The live suggestions' chips: every live one, then each live status the
// hub counted at least once.
export function liveChips(counts: Partial<Record<string, number>> | undefined, live: number | undefined, word: (s: string) => string): { id: string; label: string; n: number | undefined }[] {
  const chips: { id: string; label: string; n: number | undefined }[] = [{ id: "live", label: "All live", n: live }];
  for (const s of LIVE_SUGGESTIONS) if ((counts?.[s] ?? 0) > 0) chips.push({ id: s, label: word(s), n: counts?.[s] });
  return chips;
}

// The finished suggestions' chips: all of them, then each finished status
// the hub counted, the most first.
export function finishedChips(counts: Partial<Record<string, number>> | undefined, finished: number | undefined, word: (s: string) => string): { id: string; label: string; n: number | undefined }[] {
  const rest = Object.entries(counts ?? {})
    .filter(([s, n]) => !LIVE_SUGGESTIONS.includes(s) && (n ?? 0) > 0)
    .sort((a, b) => (b[1] ?? 0) - (a[1] ?? 0) || a[0].localeCompare(b[0]));
  return [{ id: "finished", label: "All finished", n: finished }, ...rest.map(([s, n]) => ({ id: s, label: word(s), n }))];
}

// The live suggestions under a chip ("live" is every one), in the hub's
// rank order.
export function liveRows<T extends { status: string }>(rows: T[], chip: string): T[] {
  return chip === "live" ? rows : rows.filter((s) => s.status === chip);
}
