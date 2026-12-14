// The bell's "Recent" list: every notification this browser showed the owner
// (a note on the page, a system notification or the app's), kept in
// localStorage so one missed while away can still be found. Newest first, at
// most LOG_MAX, and read-up-to marks what the owner has seen in the bell.

export const NOTIFY_LOG_KEY = "hive.notify.log";
export const LOG_MAX = 30;

export interface LoggedNotice {
  tag: string;
  title: string;
  body: string;
  href: string;
  at: number; // ms
}

export interface NotifyLog {
  items: LoggedNotice[];
  readAt: number; // ms: entries after this are unread
}

export const EMPTY_LOG: NotifyLog = { items: [], readAt: 0 };

export interface LogStorage {
  getItem(key: string): string | null;
  setItem(key: string, value: string): void;
}

export function readLog(s: LogStorage): NotifyLog {
  try {
    const v = JSON.parse(s.getItem(NOTIFY_LOG_KEY) || "null");
    if (!v || !Array.isArray(v.items)) return EMPTY_LOG;
    const items = v.items.filter((x: LoggedNotice) => x && typeof x.title === "string" && typeof x.href === "string" && typeof x.at === "number");
    return { items, readAt: typeof v.readAt === "number" ? v.readAt : 0 };
  } catch {
    return EMPTY_LOG;
  }
}

// A notice with a tag already in the log replaces it (as the notification
// itself does) and moves to the top.
export function addToLog(log: NotifyLog, notices: Omit<LoggedNotice, "at">[], now: number): NotifyLog {
  let items = log.items;
  for (const n of notices) items = [{ tag: n.tag, title: n.title, body: n.body, href: n.href, at: now }, ...items.filter((x) => x.tag !== n.tag)];
  return { items: items.slice(0, LOG_MAX), readAt: log.readAt };
}

export function unreadCount(log: NotifyLog): number {
  return log.items.filter((x) => x.at > log.readAt).length;
}

export function markRead(log: NotifyLog, now: number): NotifyLog {
  return { ...log, readAt: Math.max(now, ...log.items.map((x) => x.at)) };
}

// Tell the open bells in this tab that the log changed (other tabs hear the
// storage event).
export const LOG_EVENT = "hive-notify-log";

export function writeLog(s: LogStorage, log: NotifyLog): void {
  try {
    s.setItem(NOTIFY_LOG_KEY, JSON.stringify(log));
  } catch {
    return;
  }
  if (typeof window !== "undefined") window.dispatchEvent(new Event(LOG_EVENT));
}
