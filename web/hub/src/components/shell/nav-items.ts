// The sidebar's navigation, as data (spec "App shell" - Navigation in four
// groups). Pure: icons are named, not imported, so node --test can check the
// model and app-shell.tsx maps the names to lucide glyphs. The labels are what
// each page is about, not what the store calls it (Runs is the harness's log,
// Machines is compute). The sidebar shows only the first group, then the
// projects; Knowledge and System fold under one "More" (MORE_GROUPS), so a
// new owner meets two pages, not eleven. Get started (GET_STARTED_ITEM) is
// in no group: it sits with Sessions and Tasks while the machine is being
// set up and at the foot of More afterwards.
//
// That is Code mode. In Work mode (lib/mode.ts) the sidebar is laid out the
// way a chat program is: Files, Tools and Memory (WORK_SIDE_ITEMS), then the
// Work projects and every session under them (components/work). Sessions has
// no row of its own there - the list is the sessions - but keeps one on the
// folded rail and on the phone's bar (WORK_ITEMS), where no list fits.

import type { Mode } from "../../lib/mode";

export type NavIcon =
  | "sessions"
  | "tasks"
  | "files"
  | "records"
  | "reports"
  | "artifacts"
  | "votes"
  | "memory"
  | "runs"
  | "machines"
  | "connections"
  | "automations"
  | "insights"
  | "settings"
  | "start";

export type NavItem = {
  href: string;
  label: string;
  hint: string;
  icon: NavIcon;
  /** The G-chord's second key ("S" for G then S), for the pages that have one. */
  shortcut?: string;
  match: (pathname: string) => boolean;
};

export type NavGroup = { label: string | null; items: NavItem[] };

const under = (prefix: string) => (p: string) => p === prefix || p.startsWith(prefix + "/") || p.startsWith(prefix + "?");
const onSessions = (p: string) => p === "/" || p === "" || under("/chat")(p);

// Only the Code queue carries the page's own title, New session and decision count.
export function isCodeQueue(mode: Mode, pathname: string, params: Pick<URLSearchParams, "get">): boolean {
  return mode === "code" && onSessions(pathname) && !params.get("id") && !params.get("task") && !params.get("job");
}

const ARTIFACTS_ITEM: NavItem = { href: "/artifacts/", label: "Artifacts", hint: "Live trackers, checklists and apps on this Hive", icon: "artifacts", match: under("/artifacts") };
// Work has no fleet tasks to report on, so its row opens the report pages.
const WORK_REPORTS_ITEM: NavItem = { href: "/reports/?view=pages", label: "Reports", hint: "The page each finished session, job and schedule left", icon: "reports", match: under("/reports") };

export const NAV_GROUPS: NavGroup[] = [
  {
    label: null,
    items: [
      // The console opens on Sessions ("/" forwards there; TASK-129 removed Home and For you).
      { href: "/chat/", label: "Sessions", hint: "Ask an agent to work, watch it, answer what only you can decide", icon: "sessions", shortcut: "S", match: onSessions },
      { href: "/tasks/", label: "Tasks", hint: "The work you gave your agents", icon: "tasks", shortcut: "T", match: under("/tasks") },
      ARTIFACTS_ITEM,
    ],
  },
  {
    label: "Knowledge",
    items: [
      { href: "/records/", label: "Records", hint: "Decisions, plans, guides and notes", icon: "records", match: under("/records") },
      { href: "/reports/", label: "Reports", hint: "Every finished task: what merged, which release, and its evidence", icon: "reports", match: under("/reports") },
      { href: "/votes/", label: "Votes", hint: "Ideas your agents are voting on", icon: "votes", match: under("/votes") },
      { href: "/memory/", label: "Memory", hint: "What agents remembered across runs, file by file", icon: "memory", match: under("/memory") },
    ],
  },
  {
    label: "System",
    items: [
      { href: "/harness/", label: "Runs", hint: "Every agent run, step by step", icon: "runs", match: under("/harness") },
      { href: "/compute/", label: "Machines", hint: "Where agents run, and requests for more", icon: "machines", match: under("/compute") },
      { href: "/connections/", label: "Connections", hint: "Tools and skills agents can use", icon: "connections", match: under("/connections") },
      { href: "/automations/", label: "Automations", hint: "Standing jobs on a schedule, kept in each project's Hive file", icon: "automations", match: under("/automations") },
      // Merged work (/code-deliveries/) is opened from the Insights tiles and lights Insights.
      { href: "/insights/", label: "Insights", hint: "How your projects are doing over time, and the work merged", icon: "insights", match: (p) => under("/insights")(p) || under("/code-deliveries")(p) },
    ],
  },
];

// Settings sits in the owner row, not in a group, but the phone's More sheet
// and the page titles want it in the same shape.
export const SETTINGS_ITEM: NavItem = { href: "/settings/", label: "Settings", hint: "How Hive behaves on this machine", icon: "settings", match: under("/settings") };

// The path of a new owner, kept for good (app/get-started). The sidebar
// shows it under Tasks while a setup step is open (useSetupOpen) and as the
// last row of More once the machine is set up; the phone's More sheet always
// has it.
export const GET_STARTED_ITEM: NavItem = { href: "/get-started/", label: "Get started", hint: "The steps that set Hive up, and what it can do next", icon: "start", match: under("/get-started") };

export const NAV_ITEMS: NavItem[] = NAV_GROUPS.flatMap((g) => g.items);

// Work mode's whole sidebar. Sessions and Tools are the pages Code calls
// Sessions and Connections, showing Work's side of them; Files is Work's own.
export const FILES_ITEM: NavItem = { href: "/files/", label: "Files", hint: "What your sessions made and changed, file by file", icon: "files", match: under("/files") };
export const WORK_ITEMS: NavItem[] = [
  { href: "/chat/", label: "Sessions", hint: "Ask an agent to work on your files, watch it, answer what only you can decide", icon: "sessions", shortcut: "S", match: onSessions },
  FILES_ITEM,
  { href: "/connections/", label: "Tools", hint: "What an agent may use on your files: Excel, reading documents, data files", icon: "connections", match: under("/connections") },
];

// Work's Memory: the same page as Code's, showing what Work sessions read.
export const WORK_MEMORY_ITEM: NavItem = { href: "/memory/", label: "Memory", hint: "What your Work sessions remember about you and your projects", icon: "memory", match: under("/memory") };
// The rows of Work's sidebar above the projects and the sessions.
export const WORK_SIDE_ITEMS: NavItem[] = [FILES_ITEM, ARTIFACTS_ITEM, WORK_REPORTS_ITEM, WORK_ITEMS[2], WORK_MEMORY_ITEM];
// What the phone's More sheet adds in Work: its bar holds Sessions, Files and Tools.
const WORK_MORE: NavGroup[] = [{ label: null, items: [ARTIFACTS_ITEM, WORK_REPORTS_ITEM, WORK_MEMORY_ITEM] }];

// The first group's pages make the phone's bottom bar; the rest go under More.
export const PRIMARY_ITEMS: NavItem[] = NAV_GROUPS[0].items;
export const MORE_GROUPS: NavGroup[] = NAV_GROUPS.slice(1);

export function activeItem(pathname: string, items: NavItem[] = [...NAV_ITEMS, SETTINGS_ITEM, GET_STARTED_ITEM]): NavItem | undefined {
  return items.find((n) => n.match(pathname));
}

// The pages a mode's sidebar and phone bar lead with.
export function primaryItems(mode: Mode): NavItem[] {
  return mode === "work" ? WORK_ITEMS : PRIMARY_ITEMS;
}

// The groups under More: none in Work.
export function moreGroups(mode: Mode): NavGroup[] {
  return mode === "work" ? WORK_MORE : MORE_GROUPS;
}

// Every page a mode can name, the mode's own words first: the top bar and
// the browser tab call /connections/ "Tools" in Work and "Connections" in
// Code. The other mode's pages follow, so a page opened by its address
// (Files in Code, Tasks in Work) still has its name.
export function pagesFor(mode: Mode): NavItem[] {
  const code = [...NAV_ITEMS, SETTINGS_ITEM, GET_STARTED_ITEM, FILES_ITEM];
  return mode === "work" ? [...WORK_ITEMS, WORK_MEMORY_ITEM, ...code] : code;
}

// The page that is lit in a mode's navigation.
export function activeIn(mode: Mode, pathname: string): NavItem | undefined {
  return activeItem(pathname, pagesFor(mode));
}

// "G then H": what a tooltip says under the item's name.
export function shortcutWords(item: Pick<NavItem, "shortcut">): string | null {
  return item.shortcut ? "G then " + item.shortcut : null;
}

// The machine's name, as the sidebar header shows it: `org.host` is the raw
// host name ("manishs-mac", already without ".local" - but strip one anyway);
// dashes read as spaces. Empty or unknown falls back to "This machine".
export function machineName(host: string | null | undefined): string {
  const raw = (host || "").trim().replace(/\.local$/i, "").replace(/-+/g, " ").replace(/\s+/g, " ").trim();
  return raw || "This machine";
}
