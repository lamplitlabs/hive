// Work mode's sessions as the sidebar and the Sessions page list them: the
// projects first, each a folder of its sessions, then the sessions that
// belong to no project under the day or the month they last moved. Every
// session is here, whatever its age, finished or not, so the one from last
// spring is picked up where it was left. Pure - no React, no DOM -
// so work-list.test.mjs can drive it.

import type { WorkProject } from "./api";

// What the list reads of a session (a `Conversation`, or a test's stand-in).
export interface WorkRow {
  id: string;
  title: string;
  status: string;
  parent?: string;
  work_project?: string;
  last_at?: string;
  created_at?: string;
  live?: { status: string; background?: unknown[] | null } | null;
}

// ----- when a session last moved --------------------------------------------

export const movedAt = (c: Pick<WorkRow, "last_at" | "created_at">): string => c.last_at || c.created_at || "";

const newestFirst = <T extends WorkRow>(a: T, b: T) => movedAt(b).localeCompare(movedAt(a)) || b.id.localeCompare(a.id);

const MONTHS = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
const DAY = 86_400_000;

// The start of the local day `now` falls in.
function dayStart(now: number): number {
  const d = new Date(now);
  return new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime();
}

// The heading a moment falls under, read from today: Today, Yesterday, Last
// 7 days, Last 30 days, then the month ("August"), with its year once it is
// not this one ("June 2025"). A session without a time sits under "Earlier".
export function dateHeading(at: string, now: number): string {
  const t = Date.parse(at);
  if (!Number.isFinite(t)) return "Earlier";
  const today = dayStart(now);
  if (t >= today) return "Today";
  if (t >= today - DAY) return "Yesterday";
  if (t >= today - 7 * DAY) return "Last 7 days";
  if (t >= today - 30 * DAY) return "Last 30 days";
  const d = new Date(t);
  const year = d.getFullYear();
  return MONTHS[d.getMonth()] + (year === new Date(now).getFullYear() ? "" : " " + year);
}

// A short "when" for a row that has room for one: "2h" today, "3d" this
// week, then the day ("12 Nov"), with the year once it is not this one.
export function movedShort(at: string, now: number): string {
  const t = Date.parse(at);
  if (!Number.isFinite(t)) return "";
  const s = Math.max(0, Math.round((now - t) / 1000));
  if (s < 60) return "now";
  if (s < 3600) return Math.round(s / 60) + "m";
  if (s < 86_400) return Math.round(s / 3600) + "h";
  if (s < 7 * 86_400) return Math.round(s / 86_400) + "d";
  const d = new Date(t);
  const day = d.getDate() + " " + MONTHS[d.getMonth()].slice(0, 3);
  return d.getFullYear() === new Date(now).getFullYear() ? day : day + " " + d.getFullYear();
}

// " ago" after a short when that is a span ("3d ago"), nothing after one
// that is a date ("12 Nov") or "now".
export function relAgo(at: string, now: number): string {
  const w = movedShort(at, now);
  return /^\d+[mhd]$/.test(w) ? " ago" : "";
}

// ----- a row's mark -----------------------------------------------------------

// What a row shows beside its title: a spinner while its agent works (its
// turn, a command it left running, or a sub-session of its own), a marigold
// dot when it waits on the owner, a tick once the owner finished it, nothing
// otherwise. Asking wins: it is the owner's move.
export type RowMark = "asks" | "working" | "finished" | null;

function oneMark(c: WorkRow): RowMark {
  const status = c.live?.status || c.status;
  if (status === "waiting") return "asks";
  if (status === "running") return "working";
  return Array.isArray(c.live?.background) && c.live.background.length ? "working" : null;
}

export function rowMark(c: WorkRow, subs: WorkRow[] = []): RowMark {
  const marks = [c, ...subs].map(oneMark);
  if (marks.includes("asks")) return "asks";
  if (marks.includes("working")) return "working";
  return (c.live?.status || c.status) === "closed" ? "finished" : null;
}

export const MARK_WORD: Record<"asks" | "working" | "finished", string> = {
  asks: "Waits for you",
  working: "Working",
  finished: "Finished",
};

// ----- the list -----------------------------------------------------------------

export interface ListRow<T extends WorkRow> {
  c: T;
  // Its sub-sessions: they do not get a row, they show inside the session.
  subs: T[];
  mark: RowMark;
}

export interface ProjectGroup<T extends WorkRow> {
  project: WorkProject;
  rows: ListRow<T>[];
  // Whether one of its sessions works or waits, so a folded folder says so.
  mark: RowMark;
}

export interface DateGroup<T extends WorkRow> {
  heading: string;
  rows: ListRow<T>[];
}

export interface WorkList<T extends WorkRow> {
  projects: ProjectGroup<T>[];
  dated: DateGroup<T>[];
  // Sessions on their own, in no project.
  loose: number;
  // Every top-level session the list holds.
  total: number;
}

// The top-level sessions with their sub-sessions, newest movement first. A
// sub-session whose parent is not among the rows stands as a row of its own.
export function listRows<T extends WorkRow>(rows: T[]): ListRow<T>[] {
  const ids = new Set(rows.map((c) => c.id));
  const byParent = new Map<string, T[]>();
  const top: T[] = [];
  for (const c of rows) {
    if (c.parent && c.parent !== c.id && ids.has(c.parent)) {
      const list = byParent.get(c.parent) ?? [];
      list.push(c);
      byParent.set(c.parent, list);
    } else top.push(c);
  }
  return top.sort(newestFirst).map((c) => {
    const subs = byParent.get(c.id) ?? [];
    return { c, subs, mark: rowMark(c, subs) };
  });
}

// Projects in the order they were last worked in (a new, empty one first:
// it was just made), then by name.
export function projectOrder(projects: WorkProject[], lastOf: (id: string) => string): WorkProject[] {
  return [...projects].sort((a, b) => {
    const at = (p: WorkProject) => lastOf(p.id) || p.last_at || p.created_at || "";
    return at(b).localeCompare(at(a)) || a.name.localeCompare(b.name);
  });
}

// The whole list. A session whose project is not among `projects` (it was
// removed in another window) is listed by date, like one without a project.
export function workList<T extends WorkRow>(rows: T[], projects: WorkProject[], now: number): WorkList<T> {
  const all = listRows(rows.filter((c) => c.status !== "archived"));
  const known = new Set(projects.map((p) => p.id));
  const byProject = new Map<string, ListRow<T>[]>();
  const loose: ListRow<T>[] = [];
  for (const r of all) {
    const p = r.c.work_project || "";
    if (p && known.has(p)) {
      const list = byProject.get(p) ?? [];
      list.push(r);
      byProject.set(p, list);
    } else loose.push(r);
  }
  const groups = projectOrder(projects, (id) => movedAt(byProject.get(id)?.[0]?.c ?? {})).map((project) => {
    const list = byProject.get(project.id) ?? [];
    const marks = list.map((r) => r.mark);
    return { project, rows: list, mark: marks.includes("asks") ? "asks" : marks.includes("working") ? "working" : null } as ProjectGroup<T>;
  });
  const dated: DateGroup<T>[] = [];
  for (const r of loose) {
    const heading = dateHeading(movedAt(r.c), now);
    const last = dated[dated.length - 1];
    if (last && last.heading === heading) last.rows.push(r);
    else dated.push({ heading, rows: [r] });
  }
  return { projects: groups, dated, loose: loose.length, total: all.length };
}

// How many of a project's sessions the sidebar shows before "Show all".
export const SIDEBAR_PROJECT_ROWS = 6;

// ----- which folders stand open -------------------------------------------------

// The projects the owner unfolded, kept in this browser (like the sidebar's
// own fold): a JSON list of ids under OPEN_KEY.
export const OPEN_KEY = "hive.work.projects.open";

export function parseOpen(value: string | null | undefined): string[] {
  if (!value) return [];
  try {
    const v: unknown = JSON.parse(value);
    return Array.isArray(v) ? [...new Set(v.filter((x): x is string => typeof x === "string" && !!x))] : [];
  } catch {
    return [];
  }
}

export function toggleOpen(open: string[], id: string, on?: boolean): string[] {
  const has = open.includes(id);
  const want = on ?? !has;
  if (want === has) return open;
  return want ? [...open, id] : open.filter((x) => x !== id);
}

// A folder stands open when the owner unfolded it, when it holds the open
// session, or when its own page is the one on screen.
export function isOpen(open: string[], id: string, here: { project?: string; session?: WorkRow | null }): boolean {
  return open.includes(id) || here.project === id || here.session?.work_project === id;
}

// ----- the words ---------------------------------------------------------------

export const PROJECTS_EMPTY = "None yet. A project keeps sessions that belong together: they share what they learn.";
export const SESSIONS_EMPTY = "No sessions yet. Everything you start stays here, so you can pick it up again whenever you like.";
export const PROJECT_EMPTY = "No sessions in this project yet.";
// On a wide window the sidebar holds the list; the page says so once.
export const WORK_SESSIONS_STAY = "Every session stays in the list on the left, finished or not. Open one and carry on where you left it.";
export const PROJECT_ABOUT_PLACEHOLDER = "What is this project about? Every session in it reads this first.";
export const PROJECT_SHARES = "Sessions in a project share one memory, and each new one is told what the others did.";
export const NO_PROJECT = "No project";

// "Remembers 4 things" / "Remembers 1 thing" / "Remembers nothing yet".
export function remembersWords(n: number): string {
  return n > 0 ? "Remembers " + n + (n === 1 ? " thing" : " things") : "Remembers nothing yet";
}

// What a project's row says under its name on its own page.
export function projectCount(n: number): string {
  return n === 1 ? "1 session" : n + " sessions";
}

// The name a project form may send: one line, trimmed, 1 to 80 characters.
export const PROJECT_NAME_MAX = 80;
export function projectNameProblem(name: string, others: Pick<WorkProject, "id" | "name">[], self = ""): string {
  const n = name.replace(/\s+/g, " ").trim();
  if (!n) return "Give the project a name.";
  if (n.length > PROJECT_NAME_MAX) return "Keep the name under " + PROJECT_NAME_MAX + " characters.";
  if (others.some((p) => p.id !== self && p.name.trim().toLowerCase() === n.toLowerCase())) return "Another project is already called that.";
  return "";
}

// ----- addresses ----------------------------------------------------------------

// A project's own page: its sessions, what it is about, and a box that
// starts a session in it.
export const projectHref = (id: string): string => "/chat/?project=" + encodeURIComponent(id);

// One more page of older sessions, from the cursor the last page gave.
export function olderPath(nextBefore: string): string {
  return "chat?mode=work&before=" + encodeURIComponent(nextBefore);
}
