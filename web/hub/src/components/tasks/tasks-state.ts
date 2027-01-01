// The Tasks page's logic without its markup, so node --test can read it:
// which board column a task sits in, which arrow its priority gets, the
// progress ring's dash, the list's sort, the New task review line, and
// which finished tasks a view asks the hub for (none until the owner asks).

export type TaskColumn = "planned" | "in_progress" | "review" | "done";

export const TASK_COLUMNS_ORDER: TaskColumn[] = ["planned", "in_progress", "review", "done"];

export const COLUMN_LABEL: Record<TaskColumn, string> = {
  planned: "Planned",
  in_progress: "In progress",
  review: "Asked you",
  done: "Done",
};

// The status a task is filed under: the store's own, except a merged task
// Hive is checking (`checking`, the hub's word), which is in `review` there
// and waits on nobody's answer. It counts as in progress.
export function stageOf(t: { status: string; checking?: boolean }): string {
  return t.checking ? "in_progress" : t.status;
}

// Whether the task waits for your answer.
export function asksYou(t: { status: string; checking?: boolean }): boolean {
  return stageOf(t) === "review";
}

// The status its badge names: "Being checked" while Hive checks it.
export function badgeStatus(t: { status: string; checking?: boolean }): string {
  return t.checking ? "checking" : t.status;
}

// The hub's count per status, filed the same way: the tasks being checked
// leave `review` for `in_progress`, so a count says what its filter shows.
export function stageCounts(p: { counts: Partial<Record<string, number>>; checking?: number } | null | undefined): Partial<Record<string, number>> | undefined {
  if (!p?.counts || !p.checking) return p?.counts;
  return { ...p.counts, review: Math.max(0, (p.counts.review ?? 0) - p.checking), in_progress: (p.counts.in_progress ?? 0) + p.checking };
}

// Which of the four board columns a task belongs in. `open` is a task the
// lead has not planned yet, so it sits with Planned; `review` is the lead
// stopped on a question for you; done and cancelled both rest in Done. A
// merged task Hive is checking is Hive's work, so it sits with In progress.
export function columnOf(t: { status: string; checking?: boolean }): TaskColumn {
  switch (stageOf(t)) {
    case "in_progress":
      return "in_progress";
    case "review":
      return "review";
    case "done":
    case "cancelled":
      return "done";
    default:
      return "planned";
  }
}

// The tasks of a list sorted into the four columns, keeping the list's
// order inside each. Every column is present, even when empty, so the
// board always shows four headings with a count.
export function groupByColumn<T extends { status: string; checking?: boolean }>(tasks: T[]): Record<TaskColumn, T[]> {
  const out: Record<TaskColumn, T[]> = { planned: [], in_progress: [], review: [], done: [] };
  for (const t of tasks) out[columnOf(t)].push(t);
  return out;
}

export type PriorityIcon = "up" | "flat" | "down";

// Which mark stands for a priority: an up arrow for high and urgent (30+),
// a flat bar for normal (10-29), a down arrow for low. Normal is never an
// arrow pointing right: beside a card's title that reads as "open". The
// word next to it comes from priorityWord(); the icon never carries the
// meaning alone.
export function priorityIcon(p: number): PriorityIcon {
  if (p >= 30) return "up";
  if (p >= 10) return "flat";
  return "down";
}

// The stroke-dasharray for a progress ring of radius `r`: the done arc,
// then the gap. Clamped so a ring never overflows (done > total) or goes
// negative; an empty total shows an empty ring.
export function ringDash(done: number, total: number, r: number): { dash: string; circumference: number; fraction: number } {
  const circumference = 2 * Math.PI * r;
  const fraction = total > 0 ? Math.min(1, Math.max(0, done / total)) : 0;
  const arc = circumference * fraction;
  const round = (n: number) => Math.round(n * 100) / 100;
  return { dash: round(arc) + " " + round(circumference - arc), circumference: round(circumference), fraction };
}

// "1 of 2 steps", "No steps yet" - the ring's label.
export function stepsLine(done: number, total: number): string {
  if (!total) return "No steps yet";
  return done + " of " + total + (total === 1 ? " step" : " steps");
}

// Which of the status filter's words applies: the page keeps today's
// `status` search param (active = anything not closed; a status name; all).
export function matchesStatus(t: { status: string; checking?: boolean }, filter: string): boolean {
  if (!filter || filter === "active") return t.status !== "done" && t.status !== "cancelled";
  if (filter === "all") return true;
  return stageOf(t) === filter;
}

// The one-line review at the end of the New task form: "A high-priority
// task for demo-app, led by Pip." The lead's name is what the picker shows
// or, when the project has no named lead yet, "its lead agent".
export function reviewLine(input: { priorityWord: string; project: string; lead?: string }): string {
  const level = input.priorityWord.toLowerCase();
  const prio = level === "normal" ? "A task" : (level === "urgent" ? "An " : "A ") + level + "-priority task";
  const where = input.project ? " for " + input.project : "";
  const who = input.lead ? ", led by " + input.lead : ", led by its lead agent";
  return prio + where + who + ".";
}

// The "new" search param opens the New task dialog on load (/tasks/?new=1);
// other pages link here when they want the dialog without a button of
// their own. Anything truthy but "0" counts.
export function wantsNewTask(param: string | null | undefined): boolean {
  if (param === null || param === undefined) return false;
  return param !== "0" && param !== "false" && param !== "";
}

// ----- finished tasks: hidden until asked for --------------------------------
// Done and cancelled tasks only pile up, so no view loads them by itself:
// the hub lists the open ones (`status=active`) with a count per status, and
// the finished ones come a page at a time once the owner asks - by pressing
// Show finished, by picking Done, Cancelled or All, or by typing a search.

// What a view asks the hub's list for beyond the open tasks: `done`,
// `cancelled`, both (`closed`), or nothing. Under Open the board offers the
// done ones (its Done column never held cancelled tasks); Phases has a
// Cancelled column beside Done and offers both.
export type FinishedScope = "done" | "cancelled" | "closed";

export function finishedScope(input: { status: string; view: "board" | "list" | "phases"; shown: boolean; text: string }): FinishedScope | null {
  const status = input.status || "active";
  if (status === "done" || status === "cancelled") return status;
  if (status === "all") return "closed";
  // Planned, In progress, Asked you: live work only.
  if (status !== "active") return null;
  // The list under Open lists open tasks; Done and All are one pick away.
  if (input.view === "list") return null;
  if (!input.shown && !input.text.trim()) return null;
  return input.view === "phases" ? "closed" : "done";
}

// How many tasks a status filter stands for, from the hub's count per status
// (`counts` of GET /tasks): `active` is everything not closed, `closed` is
// done and cancelled, `all` is every task.
export function countOf(counts: Partial<Record<string, number>> | undefined, filter: string): number {
  if (!counts) return 0;
  const n = (s: string) => counts[s] ?? 0;
  if (filter === "all") return Object.values(counts).reduce((a: number, b) => a + (b ?? 0), 0);
  if (!filter || filter === "active") return n("open") + n("planned") + n("in_progress") + n("review");
  if (filter === "closed") return n("done") + n("cancelled");
  return n(filter);
}

// The hub's order: the task that changed last comes first; two that changed
// in the same second go by id, the later one first.
export function newestFirst(a: { id: string; updated_at: string }, b: { id: string; updated_at: string }): number {
  if (a.updated_at !== b.updated_at) return a.updated_at < b.updated_at ? 1 : -1;
  return a.id < b.id ? 1 : a.id > b.id ? -1 : 0;
}

// The pages of a list as one, newest first, each task once. A task that
// finished between two reads can sit on two pages; the first page given
// (the freshest read) says what it looks like.
export function mergePages<T extends { id: string; updated_at: string }>(pages: T[][]): T[] {
  const seen = new Map<string, T>();
  for (const page of pages) for (const t of page) if (!seen.has(t.id)) seen.set(t.id, t);
  return [...seen.values()].sort(newestFirst);
}

// The hub's search (`q`): one piece of text found in the id, the title or
// the brief, whatever its case. The page applies the same rule to the rows
// it already holds, so typing narrows them at once.
export function matchesText(t: { id: string; title: string; brief?: string }, text: string): boolean {
  const words = text.trim().toLowerCase();
  if (!words) return true;
  return t.id.toLowerCase().includes(words) || t.title.toLowerCase().includes(words) || (t.brief || "").toLowerCase().includes(words);
}

// The line under a list that is not whole: "20 of 181 shown", or with what
// the rows are where the place does not say: "20 of 181 finished tasks shown".
export function shownLine(shown: number, total: number, what = ""): string {
  if (total <= shown) return "";
  return shown + " of " + total + (what ? " " + what : "") + " shown";
}

// What the rows under Done and Cancelled together are called: "finished
// tasks" reads as done ones, so a project with cancelled tasks names both.
export function closedWord(counts: Partial<Record<string, number>> | undefined): string {
  return (counts?.cancelled ?? 0) > 0 ? "finished and cancelled tasks" : "finished tasks";
}

// "1 finished task is hidden." - what stands where finished tasks would.
// Where cancelled tasks have a place of their own (Phases) they are named
// apart: "35 finished and 6 cancelled tasks are hidden."
export function hiddenLine(done: number, cancelled = 0): string {
  if (!cancelled) return (done === 1 ? "1 finished task is" : done + " finished tasks are") + " hidden.";
  if (!done) return (cancelled === 1 ? "1 cancelled task is" : cancelled + " cancelled tasks are") + " hidden.";
  return done + " finished and " + cancelled + " cancelled tasks are hidden.";
}

// ----- a session's task --------------------------------------------------------
// Every top-level Code session of a project has a task of its own, so the
// Tasks page lists session work too. Its `origin` is "session:<session id>".
// It has no lead and no steps; opening it opens the session, and nothing
// about it is changed from here (the hub refuses).

// The id of the session a task stands for; null for every other task (one
// the owner filed, one a session's agent filed for the fleet - "chat:..." -
// a job's, a suggestion's, an issue tracker's).
export function sessionOf(task: { origin?: string | null } | null | undefined): string | null {
  const o = task?.origin ?? "";
  if (!o.startsWith("session:")) return null;
  return o.slice("session:".length).trim() || null;
}

// Where opening a task goes: its page on the Sessions page ("/chat/?task=ID",
// lib/nav hrefs.task), or - a session's task - the session itself
// ("/chat/?id=...", hrefs.conversations). Written out here so this module
// stays free of imports; the test holds it to the two hrefs.
export function taskHref(task: { id: string; origin?: string | null }): string {
  const session = sessionOf(task);
  return "/chat/?" + new URLSearchParams(session ? { id: session } : { task: task.id }).toString();
}

// What a session's task says under its title, from the session's own status.
// `asks` is the one the owner has to answer (the card's marked block); a
// finished or archived session says nothing more than its status.
export interface SessionLine {
  text: string;
  tone: "working" | "open" | "asks" | "none";
}

export function sessionLine(status: string | null | undefined): SessionLine {
  switch (status) {
    case "running":
      return { text: "Working now", tone: "working" };
    case "idle":
    case "ended":
      return { text: "Open. Write in the session to go on.", tone: "open" };
    case "decision":
      return { text: "Ready to decide. Choose what to implement or mark the session done.", tone: "asks" };
    case "waiting":
      return { text: "The session asked you something. Answer it in the session.", tone: "asks" };
    default:
      return { text: "", tone: "none" };
  }
}

// What stands where a task's lead would: "Session" for a session's task.
export const SESSION_WORD = "Session";

// Whether somebody is at a task this minute: an agent at one of its steps,
// or - a session's task - the session itself at work. The page's first line
// counts these ("agents are working on 2 right now").
export function workedOn(task: { origin?: string | null; working?: unknown[] | null; session?: { status?: string | null } | null }): boolean {
  if ((task.working?.length ?? 0) > 0) return true;
  return sessionOf(task) !== null && task.session?.status === "running";
}
