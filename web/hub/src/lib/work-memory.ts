// What a Work session's transcript says of its memory, as pure words: the
// note the hub writes when a session kept a fact by itself, and how the
// console tells the owner that a session from months ago still knows where
// it stood. No React, no DOM: work-memory.test.mjs drives it.

// The note's `extra.remembered` (crates/hive-harness/src/learn.rs): the
// memory file's key, whose it is, and the fact.
export interface Remembered {
  key: string;
  scope: "project" | "work";
  text: string;
}

export function rememberedOf(extra: Record<string, unknown> | null | undefined): Remembered | null {
  const r = extra?.remembered;
  if (!r || typeof r !== "object") return null;
  const o = r as Record<string, unknown>;
  const key = typeof o.key === "string" ? o.key.trim() : "";
  if (!key) return null;
  return { key, scope: o.scope === "work" ? "work" : "project", text: typeof o.text === "string" ? o.text.trim() : "" };
}

// The file every Work session reads, and the prefix of a project's file.
export const WORK_MEMORY_KEY = "work-sessions";
const PROJECT_KEY = /^work-project-(.+)$/;

// The Work project a memory key belongs to ("work-project-wp-001" is
// WP-001), or "" for any other file.
export function projectOfKey(key: string): string {
  const m = PROJECT_KEY.exec(key.trim().toLowerCase());
  return m ? m[1].toUpperCase() : "";
}

// Where a fact was kept, as the link under it says: the project by its name,
// or every Work session.
export function rememberedWhere(r: Remembered, projects: { id: string; name: string }[]): string {
  const id = projectOfKey(r.key);
  if (id) {
    const name = projects.find((p) => p.id === id)?.name;
    return name ? "Kept for " + name : "Kept for this project";
  }
  return r.key === WORK_MEMORY_KEY ? "Kept for every Work session" : "Kept in memory";
}

const DAY = 86_400_000;

// How long ago a session last moved, for the line that greets the owner on
// coming back to it: "3 weeks", "5 months", "over a year". "" when it moved
// in the last two weeks (nothing to say) or the time is unknown.
export function awayWords(lastAt: string | null | undefined, now: number): string {
  const t = Date.parse(lastAt || "");
  if (!Number.isFinite(t)) return "";
  const days = Math.floor((now - t) / DAY);
  if (days < 14) return "";
  if (days < 60) return Math.round(days / 7) + " weeks";
  if (days < 365) return Math.round(days / 30) + " months";
  const years = Math.floor(days / 365);
  return years === 1 ? "over a year" : "over " + years + " years";
}

// The line over the box of a session left for a while: it is still open and
// the agent has what was said. "" when there is nothing to say.
export function pickUpLine(lastAt: string | null | undefined, now: number): string {
  const away = awayWords(lastAt, now);
  return away ? "You left this " + away + " ago. It is still open: write, and the agent carries on with everything said here." : "";
}
