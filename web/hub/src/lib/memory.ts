// Memory: the pure parts of the Memory page - what the hub returns, how the
// files are named and grouped, how the search narrows the entries - so the
// node tests cover them without React.

import type { MemoryFile, MemoryPayload } from "@/lib/api";

// The file's name as a person reads it: "You, in every project" for the
// user's file, "Conversations" for the shared one, the project's slug else.
export function fileTitle(f: Pick<MemoryFile, "key" | "kind" | "project">): string {
  if (f.kind === "user") return "You, in every project";
  if (f.kind === "conversations") return "Sessions without a project";
  if (f.kind === "work") return WORK_FILE_TITLE;
  return f.project || f.key;
}

// The two kinds Work keeps: the file every Work session reads, and one per
// Work project. Code's page lists neither; Work's page lists them and the
// user's file, which a Work session reads too.
export const WORK_FILE_TITLE = "Every Work session";

export function isWorkKind(kind: MemoryFile["kind"]): boolean {
  return kind === "work" || kind === "work-project";
}

// What the file is for, in one line under its title.
export function fileHint(f: Pick<MemoryFile, "kind" | "project">): string {
  switch (f.kind) {
    case "user":
      return "Read by every run on every project: how you like things done.";
    case "conversations":
      return "Shared by sessions that are not attached to a project.";
    case "work":
      return "What all your Work sessions know about you and how you like desk work done.";
    case "work-project":
      return "What the sessions of this project share.";
    default:
      return f.project ? "Read by every run and session on this project." : "No project goes by this key any more; the file is still on disk.";
  }
}

// How many entries, as words: "nothing yet", "1 memory", "12 memories".
export function countWords(n: number): string {
  if (n === 0) return "nothing yet";
  return n === 1 ? "1 memory" : n.toLocaleString("en-US") + " memories";
}

// The files in the order the page shows them: the user's, the shared one,
// the registered projects (ones with entries first, then alphabetical),
// then files whose project is gone. `onlyWithEntries` drops the empty ones
// (the choices stay in the Add box). Work's two kinds are not Code's and
// drop out; memory-state.ts fileChoices orders them for Work's page.
export function orderFiles(files: MemoryFile[], onlyWithEntries: boolean): MemoryFile[] {
  const rank = (f: MemoryFile) => (f.kind === "user" ? 0 : f.kind === "conversations" ? 1 : f.project ? 2 : 3);
  const out = files.filter((f) => !isWorkKind(f.kind) && (!onlyWithEntries || f.entries.length > 0 || f.kind === "user"));
  return [...out].sort((a, b) => {
    const r = rank(a) - rank(b);
    if (r) return r;
    if (rank(a) === 2) {
      const e = (b.entries.length > 0 ? 1 : 0) - (a.entries.length > 0 ? 1 : 0);
      if (e) return e;
    }
    return fileTitle(a).localeCompare(fileTitle(b));
  });
}

// The entries of one file that match the search (case-insensitive, every
// word must appear), newest first when asked. Empty search keeps them all.
export function matchEntries(f: MemoryFile, search: string, newestFirst: boolean): MemoryFile["entries"] {
  const words = search.toLowerCase().split(/\s+/).filter(Boolean);
  const hit = words.length ? f.entries.filter((e) => words.every((w) => (e.day + " " + e.text).toLowerCase().includes(w))) : f.entries;
  return newestFirst ? [...hit].reverse() : hit;
}

// How many memories the given files hold together. The hub's `total` counts
// every file; a page that shows some of them counts those.
export function totalOf(files: Pick<MemoryFile, "entries">[]): number {
  return files.reduce((n, f) => n + f.entries.length, 0);
}

function filesWords(files: Pick<MemoryFile, "entries">[]): string {
  const withEntries = files.filter((f) => f.entries.length > 0).length;
  return withEntries === 1 ? "1 file" : withEntries + " files";
}

// The one sentence at the top: how much is remembered and where. `files`
// are the files the page shows, and only they are counted.
export function summaryLine(p: Pick<MemoryPayload, "on" | "files" | "dir">): string {
  const total = totalOf(p.files);
  const where = " in " + p.dir + ".";
  if (!p.on) return "Memory is off: runs do not read or write these files (Settings, Harness). " + (total ? countWords(total) + " still on disk" + where : "Nothing is stored" + where);
  if (!total) return "Nothing remembered yet. Agents keep a fact here when they learn something the files do not say; it is read into every later run's prompt. The files live" + where;
  return countWords(total) + " across " + filesWords(p.files) + ", read into every run's prompt" + where;
}

// The same sentence on Work's page, in Work's words: no folder, no prompt,
// and no "files" (in Work, Files is the page of the person's own
// documents). `files` are the ones Work's page shows. With memory off the
// notice above it says so; this says what is still there.
export function workSummaryLine(p: Pick<MemoryPayload, "on" | "files">): string {
  const total = totalOf(p.files);
  const count = countWords(total).replace(/^./, (c) => c.toUpperCase());
  if (!p.on) return total ? count + (total === 1 ? " is" : " are") + " still kept." : "Nothing is kept.";
  if (!total) return "Nothing remembered yet. What is kept here, your Work sessions read when they start.";
  return count + ", read by your Work sessions when they start.";
}

// The setting `work.learn` as the hub's settings list has it: "on" or
// "off", or nothing when the list is not loaded or the hub is older and
// has no such setting.
export function learnOf(settings: { name: string; value: string }[] | null | undefined): "on" | "off" | undefined {
  const value = settings?.find((s) => s.name === "work.learn")?.value;
  return value === "on" || value === "off" ? value : undefined;
}

// Whether the hub keeps memory for Work at all: it lists the file every
// Work session reads. A hub from before Work memory lists neither kind and
// has no learning step.
export function keepsWorkMemory(files: Pick<MemoryFile, "kind">[]): boolean {
  return files.some((f) => f.kind === "work");
}

// The line under Work's summary: who adds to these files. Unknown reads as
// the default (on) and names no setting; only a known "off" says Hive is
// not adding. `adding` is false when nothing can be added by Hive at all -
// memory is off (the notice says so) or the hub keeps no Work memory - and
// the line is left out.
export function learnLine(learn: "on" | "off" | undefined, adding: boolean = true): string {
  if (!adding) return "";
  if (learn === "off") return "Hive is not adding to these by itself: Keep what Work sessions learn is off in Settings. You can still add or forget a fact yourself.";
  return "Hive adds to these by itself, as sessions learn things that will still matter in months. You can add or forget a fact yourself.";
}

// The paragraph of Work's "How memory works" about Hive adding by itself:
// the sentence, and the words that lead to the setting when there is
// something to point at ("" when work.learn is unknown, or memory is off
// and the notice above already leads to Settings). It never says Hive is
// keeping things while it is not.
export function learnHelp(learn: "on" | "off" | undefined, memoryOn: boolean = true): { text: string; pointer: string } {
  const how = "fter a reply, Hive asks whether the exchange taught something that will still matter in months and keeps it here as one line; the session shows what it remembered";
  if (!memoryOn) return { text: "While memory is on: a" + how + ".", pointer: "" };
  if (learn === "off") return { text: "Hive can add to these by itself: a" + how + ". That is off now.", pointer: "Turn it on under" };
  return { text: "A" + how + ".", pointer: learn === "on" ? "You can switch that off under" : "" };
}

// The Add box's choices: the user's file first, then each file by title;
// `value` is the key the hub expects.
export function addTargets(files: MemoryFile[]): { value: string; label: string }[] {
  return orderFiles(files, false)
    .filter((f) => f.kind !== "project" || f.project || f.exists)
    .map((f) => ({ value: f.key, label: fileTitle(f) }));
}

// The remaining room for one memory, as the hub enforces it.
export function textRoom(text: string, limit: number): { left: number; over: boolean } {
  const n = Array.from(text.trim().split(/\s+/).join(" ")).length;
  return { left: limit - n, over: n > limit };
}

// A day as the entry carries it ("2026-01-02") or nothing for a hand-written line.
export function dayWords(day: string): string {
  if (!/^\d{4}-\d{2}-\d{2}$/.test(day)) return "";
  const d = new Date(day + "T00:00:00Z");
  return d.toLocaleDateString("en-US", { year: "numeric", month: "short", day: "numeric", timeZone: "UTC" });
}
