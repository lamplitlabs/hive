// The console's mode: Code (agents build and fix software projects) or Work
// (one agent does desk work on a person's files, in a folder they pick).
// Pure, so mode.test.mjs can drive it; use-mode.ts owns the React hook and
// the real localStorage.
//
// The choice is this browser's, like the theme and the sidebar, so it lives
// in localStorage under MODE_KEY. `<html>` carries MODE_ATTR="work" while the
// console is in Work, and the `in-work:` / `in-code:` Tailwind variants
// (globals.css) style by it. A tiny script in the document head
// (MODE_BOOT_SCRIPT) sets the attribute before the first paint, the way
// next-themes sets the theme, so a reload in Work never shows Code's sidebar
// for a frame.

import { scriptLiteral } from "./inline-script";

export type Mode = "code" | "work";

export const MODE_KEY = "hive.mode";
export const MODE_ATTR = "data-mode";
export const DEFAULT_MODE: Mode = "code";

// The two sides of the switch, in the order it shows them.
export const MODES: { id: Mode; label: string; hint: string }[] = [
  { id: "code", label: "Code", hint: "Agents build and fix your software projects" },
  { id: "work", label: "Work", hint: "An agent works on your files: spreadsheets, documents, slides" },
];

// The subset of Storage the mode uses, so tests can pass a Map-backed one.
export interface ModeStorage {
  getItem(key: string): string | null;
  setItem(key: string, value: string): void;
  removeItem(key: string): void;
}

// The subset of Element the mode touches on <html>.
export interface ModeElement {
  setAttribute(name: string, value: string): void;
  removeAttribute(name: string): void;
}

// Anything but the one word "work" reads as Code: an older hub sends no mode
// and an unknown stored value must not strand the console.
export function parseMode(value: unknown): Mode {
  return value === "work" ? "work" : DEFAULT_MODE;
}

// The owner's setting `owner.mode`: which mode the console opens in from its
// start address. "last" is the mode this browser was left in; "code" and
// "work" open in that mode whatever the browser remembers.
export type StartMode = "last" | Mode;

export const DEFAULT_START_MODE: StartMode = "last";

// Anything but the two mode words reads as "last": an older hub sends no
// owner_mode, and an unknown word must not move the console by itself.
export function parseStartMode(value: unknown): StartMode {
  return value === "code" || value === "work" ? value : DEFAULT_START_MODE;
}

// The mode the console opens in: the owner's preferred one, or with "last"
// the one this browser has stored.
export function startMode(owner: StartMode, stored: Mode): Mode {
  return owner === "last" ? stored : owner;
}

// How long the start page waits for the hub to name the owner's start mode.
export const START_WAIT_MS = 1500;

// The owner's start mode from the hub's `org` answer, waiting at most `ms`.
// A hub that is slow, down or older answers "last", so the start page never
// hangs on it and never moves the console on a guess.
export function startModeWithin(org: Promise<{ owner_mode?: unknown } | null | undefined>, ms: number = START_WAIT_MS): Promise<StartMode> {
  return new Promise((resolve) => {
    const timer = setTimeout(() => resolve(DEFAULT_START_MODE), ms);
    org.then(
      (o) => {
        clearTimeout(timer);
        resolve(parseStartMode(o?.owner_mode));
      },
      () => {
        clearTimeout(timer);
        resolve(DEFAULT_START_MODE);
      },
    );
  });
}

export function readMode(storage: ModeStorage): Mode {
  return parseMode(storage.getItem(MODE_KEY));
}

// Code is the default, so choosing it removes the key rather than writing
// "code": a cleared storage and a never-touched one read the same.
export function writeMode(storage: ModeStorage, mode: Mode): void {
  if (mode === "work") storage.setItem(MODE_KEY, "work");
  else storage.removeItem(MODE_KEY);
}

export function applyMode(el: ModeElement, mode: Mode): void {
  if (mode === "work") el.setAttribute(MODE_ATTR, "work");
  else el.removeAttribute(MODE_ATTR);
}

// Runs inline in <head> before React: reads the choice and marks <html>.
// Storage can throw (private mode, disabled); then the console starts in Code.
export const MODE_BOOT_SCRIPT = `(function(){try{if(localStorage.getItem(${scriptLiteral(MODE_KEY)})==="work")document.documentElement.setAttribute(${scriptLiteral(MODE_ATTR)},"work")}catch(e){}})()`;

// A session's mode. A session from before Work mode (or from an older hub)
// carries none and is a Code session.
export function modeOf(session: { mode?: string | null } | null | undefined): Mode {
  return parseMode(session?.mode);
}

export function otherMode(mode: Mode): Mode {
  return mode === "work" ? "code" : "work";
}

export function modeLabel(mode: Mode): string {
  return mode === "work" ? "Work" : "Code";
}

// What the command palette calls the flip.
export function switchWords(mode: Mode): string {
  return "Switch to " + modeLabel(otherMode(mode));
}

// The radiogroup's keys: the arrows move to the other side and choose it,
// Home and End pick the first and the last. Null for any other key.
export function modeForKey(key: string, mode: Mode): Mode | null {
  switch (key) {
    case "ArrowRight":
    case "ArrowDown":
    case "ArrowLeft":
    case "ArrowUp":
      return otherMode(mode);
    case "Home":
      return "code";
    case "End":
      return "work";
    default:
      return null;
  }
}

// The pages Work has: Sessions, Files, Artifacts, Reports, Tools
// (/connections), Memory (what Work sessions read), and Settings (shared).
const WORK_PAGES = ["/chat", "/files", "/artifacts", "/reports", "/connections", "/memory", "/settings"];
// The one page only Work links to.
const WORK_ONLY = ["/files"];

const under = (pathname: string, prefix: string) => pathname === prefix || pathname.startsWith(prefix + "/");

// Where the console goes when the switch is flipped to `to`, or null to stay
// on the page. An open session belongs to one mode, so flipping away from it
// leads to the other mode's Sessions; a page the new mode does not have
// (Tasks or a project in Work, Files in Code) leads there too. Sessions'
// own list, Artifacts, Reports, Tools, Memory and Settings are in both and
// stay.
export function pageAfterSwitch(pathname: string, sessionOpen: boolean, to: Mode): string | null {
  const home = "/chat/";
  const p = pathname.replace(/\/+$/, "") || "/";
  if (p === "/" || under(p, "/chat")) return sessionOpen ? home : null;
  if (to === "work") return WORK_PAGES.some((w) => under(p, w)) ? null : home;
  return WORK_ONLY.some((w) => under(p, w)) ? home : null;
}

// Whether a page is one the sidebar links to in `mode`; the console does not
// flip modes by itself for a page, so this is for marks. It flips for what
// belongs to one mode: a session, and a link to one memory file of the
// other mode (components/memory/memory-state.ts linkStep).
export function pageInMode(pathname: string, mode: Mode): boolean {
  const p = pathname.replace(/\/+$/, "") || "/";
  if (p === "/") return true;
  if (mode === "work") return WORK_PAGES.some((w) => under(p, w));
  return !WORK_ONLY.some((w) => under(p, w));
}
