"use client";

import { useCallback, useSyncExternalStore } from "react";
import { WORK_DETAILS_KEY } from "@/components/chat/work-steps";

// Whether an open conversation or task shows its work panel (the changes,
// the terminal, the files and pages the agent opened) beside the
// transcript. Hidden by default, so a new owner meets a conversation and
// nothing else; "Show work" in the header opens it, and the choice stays in
// this browser for every session after. The server snapshot is hidden, so
// the static export hydrates the same markup every time.
const KEY = "hive.chat.work";

// A yes/no choice this browser keeps in localStorage, read through
// useSyncExternalStore so every open view follows a change at once.
function flag(key: string) {
  const listeners = new Set<() => void>();
  const read = (): boolean => {
    try {
      return window.localStorage.getItem(key) === "1";
    } catch {
      return false;
    }
  };
  const subscribe = (cb: () => void) => {
    listeners.add(cb);
    window.addEventListener("storage", cb);
    return () => {
      listeners.delete(cb);
      window.removeEventListener("storage", cb);
    };
  };
  const write = (next: boolean) => {
    try {
      window.localStorage.setItem(key, next ? "1" : "0");
    } catch {
      // private mode or storage disabled: the choice lasts for this page only
    }
    listeners.forEach((l) => l());
  };
  return { read, subscribe, write };
}

const panel = flag(KEY);

export function useWorkPanel(): [boolean, (open: boolean) => void] {
  const open = useSyncExternalStore(panel.subscribe, panel.read, () => false);
  const set = useCallback((next: boolean) => panel.write(next), []);
  return [open, set];
}

// Whether a Work session reads the way a Code session does: every command
// and tool call as its own row, the terminal and the pages beside it. Off
// by default - a Work session is for a person and their files, and shows
// its steps in everyday words (work-steps.ts); "Show technical details" in
// the session's menu turns it on for this browser.
const details = flag(WORK_DETAILS_KEY);

export function useWorkDetails(): [boolean, (on: boolean) => void] {
  const on = useSyncExternalStore(details.subscribe, details.read, () => false);
  const set = useCallback((next: boolean) => details.write(next), []);
  return [on, set];
}

// Whether the checklist over the shared terminal is folded to its one line
// ("Working together · 2/5 done"), so the shell gets the room. Open by
// default; the fold stays in this browser.
const checklist = flag("hive.chat.checklist.folded");

export function useChecklistFolded(): [boolean, (folded: boolean) => void] {
  const folded = useSyncExternalStore(checklist.subscribe, checklist.read, () => false);
  const set = useCallback((next: boolean) => checklist.write(next), []);
  return [folded, set];
}
