"use client";

import { useCallback, useSyncExternalStore } from "react";
import { applyMode, DEFAULT_MODE, MODE_KEY, readMode, startMode, writeMode, type Mode, type StartMode } from "./mode";

// The console's mode and the one way to change it. Every part that reads it
// (the sidebar, the phone's bar, Sessions, Tools, the palette) re-renders
// when it flips. The server snapshot is Code, so the static export hydrates
// the same markup every time; the boot script in layout.tsx has already
// marked <html> when the stored choice is Work, and the `in-work:` /
// `in-code:` variants hide the other mode's parts until the first client
// render agrees with it.
const listeners = new Set<() => void>();

// Storage can refuse (private mode): the choice then lasts for this page.
let held: Mode | null = null;

function read(): Mode {
  if (held) return held;
  try {
    return readMode(window.localStorage);
  } catch {
    return DEFAULT_MODE;
  }
}

function tell() {
  applyMode(document.documentElement, read());
  listeners.forEach((l) => l());
}

// Another tab's flip arrives as a storage event: the mark follows the stored
// choice here too, so two tabs never disagree.
function onStorage(e: StorageEvent) {
  if (e.key !== null && e.key !== MODE_KEY) return;
  held = null;
  tell();
}

function subscribe(cb: () => void) {
  listeners.add(cb);
  if (listeners.size === 1) window.addEventListener("storage", onStorage);
  return () => {
    listeners.delete(cb);
    if (!listeners.size) window.removeEventListener("storage", onStorage);
  };
}

// Flip the console from anywhere (a hook is not needed to write).
export function setConsoleMode(next: Mode): void {
  if (read() === next) return;
  try {
    writeMode(window.localStorage, next);
    held = null;
  } catch {
    held = next;
  }
  tell();
}

// Open the console the way the owner's setting `owner.mode` says: "code" or
// "work" puts it in that mode, "last" leaves it where this browser was. The
// start page calls this before it forwards to Sessions. Returns the mode the
// console is in afterwards.
export function openInStartMode(owner: StartMode): Mode {
  const mode = startMode(owner, read());
  setConsoleMode(mode);
  return mode;
}

export function useMode(): [Mode, (mode: Mode) => void] {
  const mode = useSyncExternalStore(subscribe, read, () => DEFAULT_MODE);
  const set = useCallback((next: Mode) => setConsoleMode(next), []);
  return [mode, set];
}
