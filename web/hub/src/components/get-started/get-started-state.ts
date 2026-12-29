// Pure logic of the Get started page (app/get-started): the whole path of a
// new owner as one checklist. The three setup steps are the setup card's own
// (setupSteps, sessions-state.ts), so the card on Sessions and this page can
// never disagree; this module adds the first piece of work, the steps an
// owner takes when they want (another machine, the console from anywhere,
// the Mac app) and the two places they come back to every day. Each state is
// read from an answer the console already fetches; nothing here fetches.
// Its imports are relative and pure, so node --test loads it through the
// hub's test loader (get-started-state.test.mjs).

import { isFirstRun, setupSteps, type SetupSnapshot, type SetupStep } from "../sessions/sessions-state";
import { docUrl } from "../../lib/site";

// The disk image a release carries for the Mac app (docs/mac-app.md).
export const MAC_APP_URL = "https://github.com/lamplitlabs/hive/releases/latest/download/Hive.dmg";

// ----- where the page is shown ----------------------------------------------

// "app": inside Hive.app (it has the app already). "mac": a browser on a
// Mac, where the app can be installed. "other": anything else.
export type Place = "app" | "mac" | "other";

export function placeOf(env: { userAgent?: string | null; touchPoints?: number; app?: boolean }): Place {
  if (env.app) return "app";
  const ua = env.userAgent || "";
  if (/iPhone|iPad|iPod/i.test(ua)) return "other";
  // An iPad asks for desktop pages as a Mac; a Mac has no touch screen.
  return /Macintosh|Mac OS X/i.test(ua) && (env.touchPoints ?? 0) <= 1 ? "mac" : "other";
}

// ----- what the API answers say ----------------------------------------------

// A count the page reads: a number once known, undefined while it loads,
// null when the read failed.
export type Known = number | null | undefined;

// The sessions the list holds (GET chat): the open ones, and every closed
// one (`done_total`; the list itself carries only the last week's). Archived
// sessions are not in either.
export function sessionCount(list: { conversations?: { status?: string }[] | null; done_total?: number } | undefined): number | undefined {
  if (!list) return undefined;
  const rows = list.conversations ?? [];
  if (typeof list.done_total !== "number") return rows.length;
  return rows.filter((c) => c.status !== "closed").length + list.done_total;
}

// Every task, whatever its status (GET tasks: `counts` names each status).
export function taskCount(payload: { counts?: Record<string, number> | null } | undefined): number | undefined {
  if (!payload) return undefined;
  return Object.values(payload.counts ?? {}).reduce((sum, n) => sum + (Number(n) || 0), 0);
}

// The machines besides this one (GET compute `executors`), removed ones left out.
export function otherMachines(compute: { executors?: { name?: string; kind?: string; status?: string }[] | null } | undefined): number | undefined {
  if (!compute) return undefined;
  return (compute.executors ?? []).filter((e) => e.kind !== "local" && e.name !== "local" && e.status !== "removed").length;
}

// The address of the front the owner opened the console to (the setting
// hub.allow_remote), "" while it is closed. A value an agent wrote does not
// count, as on the hub.
export function frontOrigin(settings: { available?: boolean; settings?: { name: string; value: string; updated_by?: string }[] | null } | undefined): string | undefined {
  if (!settings || !settings.available) return undefined;
  const s = (settings.settings ?? []).find((x) => x.name === "hub.allow_remote");
  const by = s?.updated_by ?? "";
  return s && s.value.trim() && (by === "human" || by.startsWith("human:")) ? s.value.trim() : "";
}

// ----- the page ---------------------------------------------------------------

export interface GetStartedSnapshot {
  setup: SetupSnapshot;
  sessions: Known;
  tasks: Known;
  machines: Known;
  // The front's address, "" when the console is closed to it, undefined when unknown.
  front: string | undefined;
  place: Place;
}

export interface GuideLink {
  label: string;
  href: string;
  // Opens outside the console (the documentation, a download).
  external?: boolean;
  download?: boolean;
}

// "done": in place. "todo": the owner's next thing to do. "open": theirs to
// take when they want. "checking": not read yet, or the read failed.
// "place": a part of the console they come back to, with no state.
export type GuideState = "done" | "todo" | "open" | "checking" | "place";

export interface GuideStep {
  id: string;
  title: string;
  note: string;
  state: GuideState;
  // The buttons, the main one first.
  actions: GuideLink[];
  // The guide that walks through it, on the website.
  guide: GuideLink | null;
}

export interface GetStarted {
  setup: SetupStep[];
  work: GuideStep;
  optional: GuideStep[];
  daily: GuideStep[];
  // The setup steps and the first work: how many are done.
  done: number;
  total: number;
  // The first of them that is not done: a setup step's id or "work".
  next: string | null;
  complete: boolean;
  lead: string;
  read: GuideLink[];
  // Where the documentation says how Hive is kept current.
  updates: GuideLink;
}

const guide = (file: string, label = "Guide"): GuideLink => ({ label, href: docUrl(file), external: true });
const count = (n: number, word: string) => n.toLocaleString("en-US") + " " + word + (n === 1 ? "" : "s");

function workStep(sessions: Known, tasks: Known): GuideStep {
  const held = [tasks ? count(tasks, "task") : "", sessions ? count(sessions, "session") : ""].filter(Boolean);
  const known = typeof sessions === "number" && typeof tasks === "number";
  const failed = sessions === null || tasks === null;
  const state: GuideState = held.length ? "done" : known ? "todo" : "checking";
  return {
    id: "work",
    title: "Give Hive its first work",
    note: held.length
      ? "Hive holds " + held.join(" and ")
      : known
        ? "Start a session to work with one agent, or give a task for your agents to plan"
        : failed
          ? "Hive could not read your sessions and tasks"
          : "Checking your sessions and tasks…",
    state,
    actions: [
      { label: "Start a session", href: "/chat/?new=1" },
      { label: "Give a task", href: "/tasks/?new=1" },
    ],
    guide: guide("how-to/tasks.md"),
  };
}

function optionalSteps(s: GetStartedSnapshot): GuideStep[] {
  const machines = s.machines;
  const steps: GuideStep[] = [
    {
      id: "machine",
      title: "Add another machine",
      note: machines ? count(machines, "other machine") + " listed on Machines" : "Pair a Linux machine over SSH, or join a Mac or Linux machine with a code, so jobs run there too",
      state: machines ? "done" : typeof machines === "number" ? "open" : "checking",
      actions: [{ label: "Machines", href: "/compute/" }],
      guide: guide("how-to/add-a-machine.md"),
    },
    {
      id: "anywhere",
      title: "Reach the console from your phone or anywhere",
      note: s.front
        ? "Open through " + s.front
        : "A phone or another computer reaches the console through a web address you run yourself; Hive ships none",
      state: s.front ? "done" : s.front === "" ? "open" : "checking",
      // Settings, This machine, at the part "Reaching the console from anywhere".
      actions: [{ label: "Settings", href: "/settings/#remote" }],
      guide: guide("console.md#reaching-the-console-from-anywhere"),
    },
  ];
  // The Mac app: offered in a browser on a Mac, never inside the app itself.
  // Nothing says whether it is installed, so it has no tick.
  if (s.place === "mac")
    steps.push({
      id: "mac-app",
      title: "Hive for Mac",
      note: "The console in its own window, with a Dock icon and Mac notifications; needs macOS 13.3 or later",
      state: "open",
      actions: [{ label: "Download", href: MAC_APP_URL, external: true, download: true }],
      guide: guide("mac-app.md"),
    });
  return steps;
}

const DAILY: GuideStep[] = [
  {
    id: "needs-you",
    title: "Answer what waits for you",
    note: "Sessions lists the asks only you can answer: money, what cannot be undone, credentials and publication",
    state: "place",
    actions: [{ label: "Sessions", href: "/chat/" }],
    guide: guide("how-to/what-needs-you.md"),
  },
  {
    id: "pull-requests",
    title: "Review and merge the work",
    note: "Finished work arrives as a pull request a second agent reviews; Reports lists each finished task with its pull request",
    state: "place",
    actions: [{ label: "Reports", href: "/reports/" }],
    guide: guide("how-to/pull-requests.md"),
  },
];

export function getStarted(s: GetStartedSnapshot): GetStarted {
  const setup = setupSteps(s.setup);
  const work = workStep(s.sessions, s.tasks);
  const done = setup.filter((x) => x.done).length + (work.state === "done" ? 1 : 0);
  const total = setup.length + 1;
  const open = setup.find((x) => !x.done);
  const next = open ? open.id : work.state === "todo" ? work.id : null;
  const complete = done === total;
  return {
    setup,
    work,
    optional: optionalSteps(s),
    daily: DAILY,
    done,
    total,
    next,
    complete,
    lead: complete ? "Hive is set up. This page stays here as a map of what it can do next." : done + " of " + total + " steps done. Do them in order: each one makes the next possible.",
    read: [guide("", "The guide"), guide("how-to/first-project.md", "Set up your first project"), guide("how-to/console-tour.md", "A tour of the console")],
    updates: guide("release.md#hive-update", "About updates"),
  };
}

// Whether the machine is still being set up, for the sidebar: the setup card
// is on Sessions (isFirstRun: no model provider or no project), or the
// runner is not a background service yet. The runner's heartbeat and the
// owner's pause do not count: a busy or paused runner on a machine that is
// set up must not move the entry about. Undefined until the inputs are
// read, so the entry does not jump while the console loads.
export function setupOpen(s: SetupSnapshot, known: boolean): boolean | undefined {
  if (!known) return undefined;
  return isFirstRun(s) || s.daemon.setup !== null;
}

// Where a done setup step lives, for the page's quiet button; null for the
// project step, whose button opens the Add project dialog again.
export function setupPlace(id: SetupStep["id"]): GuideLink | null {
  if (id === "provider") return { label: "Settings", href: "/settings/#harness" };
  if (id === "running") return { label: "Settings", href: "/settings/#daemon" };
  return null;
}
