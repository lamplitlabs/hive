// The project page's pure logic: what the header says about the repository
// and the project's health, and how the Overview's rows and the list of
// its pages are picked. No React and no "@/" imports, so node --test
// covers it (project-state.test.mjs).

export type RepoHost = "github" | "gitlab" | "bitbucket" | "git" | "local";

export interface RepoChip {
  host: RepoHost;
  // "owner/name" for a hosted remote, the folder's last segment otherwise.
  name: string;
  branch: string;
  // Where the chip points: the remote's web page, or "" for a local folder.
  href: string;
}

// The forge a host name belongs to: the forge's own name or a name under it
// (www.github.com). A name that only ends in the same letters, such as
// notgithub.com, is somebody else's host: it gets no forge logo and no link
// built as if it were the forge.
const FORGES: [string, RepoHost][] = [
  ["github.com", "github"],
  ["gitlab.com", "gitlab"],
  ["bitbucket.org", "bitbucket"],
];

function forgeOf(hostName: string): RepoHost {
  for (const [domain, host] of FORGES) {
    if (hostName === domain || hostName.endsWith("." + domain)) return host;
  }
  return "git";
}

// Read a git remote ("git@github.com:owner/app.git", "https://github.com/owner/app")
// into the host and the owner/name pair. Anything else is a plain git remote.
export function parseRemote(remote: string | null | undefined): { host: RepoHost; path: string; web: string } {
  const r = (remote || "").trim();
  if (!r) return { host: "local", path: "", web: "" };
  const m = /^(?:(?:ssh|https?|git):\/\/)?(?:[^@/]+@)?([^/:]+)[/:](.+?)(?:\.git)?\/?$/.exec(r);
  if (!m) return { host: "git", path: r, web: "" };
  const hostName = m[1].toLowerCase();
  const path = m[2];
  const host = forgeOf(hostName);
  const web = host === "git" ? (/^https?:\/\//.test(r) ? r.replace(/\.git$/, "") : "") : "https://" + hostName + "/" + path;
  return { host, path, web };
}

// The repository chip: a hosted remote shows owner/name and its logo, a
// local checkout shows the folder's name.
export function repoChip(info: { remote?: string | null; repo?: string | null; repo_name?: string | null; branch?: string | null } | null | undefined, card?: { path?: string | null; branch?: string | null } | null): RepoChip | null {
  if (!info && !card) return null;
  const remote = parseRemote(info?.remote);
  const folder = (info?.repo || card?.path || "").replace(/\/+$/, "");
  const folderName = info?.repo_name || folder.split("/").filter(Boolean).pop() || "";
  const branch = (info?.branch || card?.branch || "").trim();
  if (remote.host !== "local") return { host: remote.host, name: remote.path || folderName, branch, href: remote.web };
  if (!folderName && !branch) return null;
  return { host: "local", name: folderName, branch, href: "" };
}

export type HealthKind = "missing" | "stopped" | "failing" | "waits" | "working" | "step" | "quiet" | "no-board";

export interface Health {
  kind: HealthKind;
  // The status word the StatusBadge folds into its icon and tint.
  status: string;
  // The badge's text.
  label: string;
}

// How many failed jobs the header fetches to colour its badge, and the
// window that counts: a job that failed in the last day. The store keeps
// every job still marked failed, of every age - hundreds on a project that
// has run for months, most of them needing nothing - so the total alone
// would keep the badge red for good. Older failures stay on the Runs page.
export const RECENT_FAILURES_PAGE = 20;
const RECENT_FAILURE_MS = 24 * 60 * 60 * 1000;

export function recentFailures(jobs: { finished_at?: string | null }[] | null | undefined, now: number): number {
  return (jobs || []).filter((j) => {
    const t = Date.parse(j.finished_at || "");
    return Number.isFinite(t) && now - t < RECENT_FAILURE_MS;
  }).length;
}

// The one badge in the header: the project's state in a word, the same
// order the project card on Home uses, plus "no board" and jobs that failed
// in the last day (`failed`, from recentFailures).
export function projectHealth(p: {
  present?: boolean;
  missing?: boolean;
  error?: string;
  stop_present?: boolean;
  board_present?: boolean;
  claims_active?: number;
}, opts: { forYou?: number; step?: string | null; failed?: number } = {}): Health {
  // "lost" is the status word the badge reads as failed (red); "missing" has no mapping.
  if (p.error || p.missing || p.present === false) return { kind: "missing", status: "lost", label: "Missing on disk" };
  if (p.board_present === false) return { kind: "no-board", status: "warning", label: "No board" };
  if (p.stop_present) return { kind: "stopped", status: "stopped", label: "Self-improvement stopped" };
  if (opts.failed) return { kind: "failing", status: "failed", label: (opts.failed === 1 ? "1 job" : (opts.failed >= RECENT_FAILURES_PAGE ? RECENT_FAILURES_PAGE + "+" : opts.failed) + " jobs") + " failed today" };
  if (opts.forYou) return { kind: "waits", status: "waiting", label: opts.forYou === 1 ? "1 thing waits for you" : opts.forYou + " things wait for you" };
  if ((p.claims_active ?? 0) > 0) return { kind: "working", status: "running", label: "Agents are working" };
  if (opts.step) return { kind: "step", status: "pending", label: "Next step: " + opts.step };
  return { kind: "quiet", status: "ok", label: "All quiet" };
}

// Pick the open threads the Overview shows: the ones with activity first,
// capped at `limit`.
export function topThreads<T extends { last?: string; posts?: number; open_questions?: number; open_handoffs?: number }>(rows: T[], limit = 5): T[] {
  return [...rows]
    .sort((a, b) => (b.open_questions || 0) + (b.open_handoffs || 0) - ((a.open_questions || 0) + (a.open_handoffs || 0)) || (b.last || "").localeCompare(a.last || ""))
    .slice(0, limit);
}

// Three lines for the Health panel, each a plain phrase.
export function healthLines(input: {
  branch?: string;
  lastLanded?: string | null; // ISO date of the last code delivery, or null
  machines?: number | null; // machines that fit the project, null while unknown
  needsWords?: boolean; // whether the project names what it needs
  delivered?: number | string | null; // code deliveries in the window
}): { repository: string; machines: string; delivered: string } {
  const branch = input.branch ? "On " + input.branch : "Branch unknown";
  const repository = input.lastLanded ? branch + ", last merge " + input.lastLanded : branch + ", nothing merged yet";
  const machines =
    input.machines === null || input.machines === undefined
      ? "Machines: checking"
      : input.machines === 0
        ? input.needsWords
          ? "No machine fits its needs"
          : "No machine runs it"
        : input.machines === 1
          ? "Runs on 1 machine"
          : "Runs on " + input.machines + " machines";
  const n = input.delivered;
  const delivered = n === null || n === undefined || n === "…" ? "Merged work: counting" : n === "—" ? "Merged work: not counted yet" : n === 0 ? "No work merged yet" : n + (n === 1 ? " merge with code" : " merges with code");
  return { repository, machines, delivered };
}

// The open tasks the Overview lists: the ones being worked on (a merged one
// Hive is checking among them) first, then
// the ones in review, then the rest, each group newest first, capped.
export function openTaskRows<T extends { status: string; checking?: boolean; updated_at?: string }>(tasks: T[], limit = 5): T[] {
  const rank = (t: T) => (t.status === "in_progress" || t.checking ? 0 : t.status === "review" ? 1 : 2);
  return tasks
    .filter((t) => t.status !== "done" && t.status !== "cancelled")
    .sort((a, b) => rank(a) - rank(b) || (b.updated_at || "").localeCompare(a.updated_at || ""))
    .slice(0, limit);
}

// What a row of the Overview's "In this project" list says beside the
// page's name. The fixed line of each page lives in lib/nav.ts
// (PROJECT_PAGES); this adds what changes with the project: how many tasks
// and threads are open, whether self-improvement is on, off or stopped,
// that no machine can run the project, and when work was last merged.
export type ProjectPageKey = "work" | "board" | "team" | "evolution" | "rules" | "history";

export interface PageLine {
  note?: string; // takes the place of the page's fixed line
  count?: number; // the chip at the row's end
  state?: string; // a word that leads the row's line, where a count makes no sense: On, Off, Stopped
  warn?: boolean; // the note or the state names a problem
}

export function pageLines(f: {
  openTasks?: number;
  openThreads?: number;
  machines?: number | null; // machines that fit the project, null while unknown
  needsWords?: boolean; // whether the project names what it needs
  lastMerge?: string | null; // "2 hours ago", or null when nothing was merged
  loop?: string; // "on" or "off"
  stopped?: boolean;
  evolution?: boolean; // whether the project has its self-improvement records
}): Record<ProjectPageKey, PageLine> {
  const evolution: PageLine = f.stopped ? { state: "Stopped", warn: true } : f.evolution === false ? { state: "Not set up" } : f.loop === "on" ? { state: "On" } : f.loop === "off" ? { state: "Off" } : {};
  return {
    work: f.openTasks ? { count: f.openTasks } : {},
    board: f.openThreads ? { count: f.openThreads } : {},
    team: f.machines === 0 ? { note: f.needsWords ? "No machine fits its needs" : "No machine runs it", warn: true } : {},
    evolution,
    rules: {},
    history: f.lastMerge ? { note: "Last merge " + f.lastMerge } : {},
  };
}
