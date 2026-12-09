"use client";

// Work's sessions and projects for whoever lists them: the sidebar, the
// Sessions page and a project's page read the same answer (`chat?mode=work`
// is every Work session that is not archived, newest first) and the same
// older pages, so "Show older" in one shows in the others.

import { useCallback, useMemo, useSyncExternalStore } from "react";
import { showApiError } from "@/components/hive/confirm";
import { api, type ChatListResponse, type ChatTask, type Conversation, type WorkProject } from "@/lib/api";
import { addListPage, noPages, unionById, type ListPages } from "@/lib/feed";
import { invalidate, useApi, useNow } from "@/lib/use-api";
import { chatListPath } from "@/lib/work";
import { OPEN_KEY, olderPath, parseOpen, toggleOpen, workList } from "@/lib/work-list";

// ----- the older pages, held once for the whole console -----------------------

interface Held {
  pages: ListPages<Conversation, ChatTask>;
  busy: boolean;
}
const EMPTY: Held = { pages: noPages<Conversation, ChatTask>(), busy: false };
let held: Held = EMPTY;
const listeners = new Set<() => void>();
function setHeld(next: Held) {
  held = next;
  listeners.forEach((l) => l());
}
function subscribe(cb: () => void) {
  listeners.add(cb);
  return () => {
    listeners.delete(cb);
  };
}

async function loadOlder(cursor: string) {
  if (held.busy || !cursor) return;
  setHeld({ ...held, busy: true });
  try {
    const page = await api<ChatListResponse>(olderPath(cursor));
    setHeld({ pages: addListPage(held.pages, page), busy: false });
  } catch (e) {
    setHeld({ ...held, busy: false });
    showApiError(e, "The older sessions did not load.");
  }
}

// After a write that changes what the lists show: sessions, projects, files
// and the memory counts.
export function refreshWork() {
  invalidate((p) => p.startsWith("chat") || p.startsWith("work/") || p.startsWith("memory"));
}

export function useWorkSessions() {
  const list = useApi<ChatListResponse>(chatListPath("work"), { refresh: 5000 });
  // A hub from before Work projects has no such route: no projects, then.
  const projects = useApi<{ projects: WorkProject[] }>("work/projects", { refresh: 15000 });
  const older = useSyncExternalStore(subscribe, () => held, () => EMPTY);
  const now = useNow(60000);
  const rows = useMemo(
    () => unionById(list.data?.conversations ?? [], older.pages.conversations, (c) => c.id),
    [list.data, older.pages],
  );
  const all = useMemo(() => projects.data?.projects ?? [], [projects.data]);
  const view = useMemo(() => workList(rows, all, now), [rows, all, now]);
  const cursor = older.pages.loaded ? older.pages.nextBefore : list.data?.has_more ? (list.data.next_before ?? "") : "";
  const more = useCallback(() => void loadOlder(cursor), [cursor]);
  return {
    rows,
    projects: all,
    view,
    now,
    loading: list.loading && !list.data,
    error: !list.data ? list.error : "",
    hasMore: !!cursor,
    // Sessions the owner put away; they come back from the Sessions page.
    archived: list.data?.archived_total ?? 0,
    busy: older.busy,
    more,
  };
}

// ----- which project folders stand open (this browser's) -----------------------

const openListeners = new Set<() => void>();
let openRaw: string | null = null;
function readOpenRaw(): string {
  if (openRaw !== null) return openRaw;
  try {
    return window.localStorage.getItem(OPEN_KEY) ?? "";
  } catch {
    return "";
  }
}
function subscribeOpen(cb: () => void) {
  openListeners.add(cb);
  const onStorage = (e: StorageEvent) => {
    if (e.key !== null && e.key !== OPEN_KEY) return;
    openRaw = null;
    cb();
  };
  window.addEventListener("storage", onStorage);
  return () => {
    openListeners.delete(cb);
    window.removeEventListener("storage", onStorage);
  };
}

export function useOpenProjects(): [string[], (id: string, on?: boolean) => void] {
  const raw = useSyncExternalStore(subscribeOpen, readOpenRaw, () => "");
  const open = useMemo(() => parseOpen(raw), [raw]);
  const set = useCallback((id: string, on?: boolean) => {
    const next = JSON.stringify(toggleOpen(parseOpen(readOpenRaw()), id, on));
    // Held here too, so the fold works for this page when storage refuses.
    openRaw = next;
    try {
      window.localStorage.setItem(OPEN_KEY, next);
    } catch {
      // private mode or storage disabled
    }
    openListeners.forEach((l) => l());
  }, []);
  return [open, set];
}
