// The Memory page's pure parts (spec "Memory"): which file the URL names,
// the files in the order the left pane lists them, the icon an entry's
// source gets, and the entries of the chosen file. No React, only type
// imports and the pure lib modules, so node --test covers it.

import type { MemoryEntry, MemoryFile } from "../../lib/api";
import type { Mode } from "../../lib/mode";

// The two kinds Work keeps (lib/memory.ts isWorkKind, repeated here because
// node resolves no extensionless import between .ts files): the file every
// Work session reads, and one per Work project.
function isWork(f: Pick<MemoryFile, "kind">): boolean {
  return f.kind === "work" || f.kind === "work-project";
}

// The file's name as a person reads it (lib/memory.ts fileTitle, repeated
// here for the same reason). A Work project's file carries the project's
// name in `project`.
function titleOf(f: Pick<MemoryFile, "key" | "kind" | "project">): string {
  if (f.kind === "user") return "You";
  if (f.kind === "conversations") return "Sessions without a project";
  if (f.kind === "work") return "Every Work session";
  return f.project || f.key;
}

// ----- which files ----------------------------------------------------------

// The files a mode's page shows. Work shows what a Work session reads, in
// this order: the file every Work session shares, each Work project's (in
// the hub's order), then the user's. Code shows the rest: the user's, the
// sessions without a project, and the Code projects; never Work's two.
export function shownFiles(files: MemoryFile[], mode: Mode): MemoryFile[] {
  if (mode === "work") {
    const of = (kind: MemoryFile["kind"]) => files.filter((f) => f.kind === kind);
    return [...of("work"), ...of("work-project"), ...of("user")];
  }
  return files.filter((f) => !isWork(f));
}

// The mode whose page shows a file; null for the user's, which both show.
export function modeOfFile(f: Pick<MemoryFile, "kind">): Mode | null {
  if (f.kind === "user") return null;
  return isWork(f) ? "work" : "code";
}

// ----- which file ---------------------------------------------------------

// How often the page reads /memory again (TASK-207): the payload holds every
// file, and a file changes only when a run remembers something.
export const MEMORY_REFRESH_MS = 60_000;

// The URL names the chosen file as ?file=user | ?file=none (the sessions
// without a project) | ?file=<slug>, which the page writes when a file is
// picked. ?key=<key> resolves too: it is what a link from elsewhere
// carries (lib/nav.ts hrefs.memory({ key })), a Work file's among them.
export const FILE_USER = "user";
export const FILE_NONE = "none";

export function fileParam(f: Pick<MemoryFile, "key" | "kind">): string {
  if (f.kind === "user") return FILE_USER;
  if (f.kind === "conversations") return FILE_NONE;
  return f.key;
}

// The file the URL names among the given ones, or null when it names none
// (or one that is not there). `legacyKey` is the ?key= parameter, which
// hrefs.memory({ key }) writes: /memory/?key=work-project-wp-001.
export function namedFile(files: MemoryFile[], param: string | null | undefined, legacyKey?: string | null): MemoryFile | null {
  const want = param || legacyKey;
  if (!want) return null;
  return files.find((f) => fileParam(f) === want) ?? files.find((f) => f.key === want) ?? null;
}

// The file in view: the one the URL names when the mode's page shows it,
// else the mode's first - the user's in Code, "Every Work session" in Work.
export function chosenFile(files: MemoryFile[], param: string | null | undefined, legacyKey?: string | null, mode: Mode = "code"): MemoryFile | null {
  const shown = shownFiles(files, mode);
  if (!shown.length) return null;
  return namedFile(shown, param, legacyKey) ?? shown.find((f) => f.kind === (mode === "work" ? "work" : "user")) ?? shown[0];
}

// The page's address after a file is picked or the search changes. The
// page writes ?file=; a link's ?key= goes, and what it named is carried
// over as ?file=<chosen>, so searching in a file a link opened stays in
// that file. An empty value drops its parameter.
export function nextParams(current: Record<string, string>, next: { file?: string; q?: string }, chosen: string): Record<string, string> {
  const params: Record<string, string> = {};
  for (const [k, v] of Object.entries(current)) if (k !== "key") params[k] = v;
  if (next.file !== undefined) params.file = next.file;
  else if (!params.file && current.key && chosen) params.file = chosen;
  if (next.q !== undefined) params.q = next.q;
  return Object.fromEntries(Object.entries(params).filter(([, v]) => v));
}

// What the page does when the URL names a file of the other mode. A link
// just followed (a "Remembered: ..." note in a Work session, the sidebar's
// project) moves the console to the file's mode, the way opening a session
// does. Once the page has honoured the link, the owner switching modes lets
// go of the file, so the page shows the new mode's first file and a reload
// does not switch back.
export type LinkStep = "stay" | "switch" | "let-go";

// The link the page last honoured, and whether the mode switch it asked for
// is still on its way (the page may look again before the console moved).
export interface LinkHeld {
  link: string;
  pending: boolean;
}

export function linkStep(named: Pick<MemoryFile, "kind"> | null, mode: Mode, link: string, held: LinkHeld | null): { step: LinkStep; held: LinkHeld } {
  const want = named ? modeOfFile(named) : null;
  if (!want || want === mode) return { step: "stay", held: { link, pending: false } };
  if (!held || held.link !== link) return { step: "switch", held: { link, pending: true } };
  return { step: held.pending ? "stay" : "let-go", held };
}

// ----- the left pane --------------------------------------------------------

export interface FileChoice {
  file: MemoryFile;
  param: string;
  title: string;
  count: number;
  // What the row's icon stands for: the owner, the shared sessions file, a
  // project (its avatar), a file whose project is gone, the file every
  // Work session reads, or a Work project's.
  icon: "user" | "sessions" | "project" | "orphan" | "work" | "work-project";
}

// The files as the left pane lists them: "You", "Sessions without a
// project", then every registered project (the ones with entries first),
// then files whose project is gone. Empty files stay, so the owner can add
// to them. In Work: "Every Work session", each Work project by its name,
// then "You" (shownFiles' order).
export function fileChoices(files: MemoryFile[], mode: Mode = "code"): FileChoice[] {
  const shown = shownFiles(files, mode);
  const rank = (f: MemoryFile) => (f.kind === "user" ? 0 : f.kind === "conversations" ? 1 : f.project ? 2 : 3);
  const ordered =
    mode === "work"
      ? shown
      : [...shown].sort((a, b) => {
          const r = rank(a) - rank(b);
          if (r) return r;
          if (rank(a) === 2) {
            const e = (b.entries.length > 0 ? 1 : 0) - (a.entries.length > 0 ? 1 : 0);
            if (e) return e;
          }
          return titleOf(a).localeCompare(titleOf(b));
        });
  return ordered.map((f) => ({
    file: f,
    param: fileParam(f),
    title: titleOf(f),
    count: f.entries.length,
    icon: f.kind === "user" ? "user" : f.kind === "conversations" ? "sessions" : isWork(f) ? (f.kind as "work" | "work-project") : f.project ? "project" : "orphan",
  }));
}

// The small line under a row of the left pane, when it has one.
export function choiceNote(c: Pick<FileChoice, "icon" | "count">): string {
  if (c.icon === "orphan") return "No project goes by this key any more";
  return (c.icon === "project" || c.icon === "work-project") && c.count === 0 ? "Nothing yet" : "";
}

// ----- the entries ----------------------------------------------------------

export type EntrySource = "you" | "agent" | "session";

// Who wrote an entry. The file carries no author: a bullet is "- [day]
// text" whoever kept it. So: a line the owner kept from this page (the hub
// remembers them for the session) or wrote by hand (no day in front) is
// theirs; a line in the sessions file or in one of Work's came from a
// session; the rest an agent's run kept.
export function sourceOf(entry: Pick<MemoryEntry, "day" | "line">, file: Pick<MemoryFile, "kind">, mine?: ReadonlySet<string>): EntrySource {
  if (mine?.has(entry.line) || !entry.day) return "you";
  if (file.kind === "conversations" || isWork(file)) return "session";
  return "agent";
}

export function sourceWords(s: EntrySource): string {
  return s === "you" ? "Kept by you" : s === "session" ? "Kept by a session" : "Kept by an agent";
}

// The chosen file's entries as the right pane shows them: newest first,
// narrowed by the search (every word must appear).
export function shownEntries(file: Pick<MemoryFile, "entries">, search: string): MemoryEntry[] {
  const words = search.toLowerCase().split(/\s+/).filter(Boolean);
  const hit = words.length ? file.entries.filter((e) => words.every((w) => (e.day + " " + e.text).toLowerCase().includes(w))) : file.entries;
  return [...hit].reverse();
}

// The one line beside the file's title in Code: how many entries and the
// file they are in. Work's page names no file on disk and shows the count
// chip alone, so it gets no note.
export function fileNote(f: Pick<MemoryFile, "exists" | "entries" | "path">, mode: Mode = "code"): string {
  if (mode === "work") return "";
  const n = f.entries.length;
  const count = n === 0 ? "Nothing yet" : n === 1 ? "1 memory" : n.toLocaleString("en-US") + " memories";
  return f.exists ? count + " in " + f.path : count + "; no file yet";
}

// What the toast says after a fact is kept: how many the file holds now
// and who reads it next. Code names the file on disk; Work does not.
export function keptNote(count: number, path: string, mode: Mode = "code"): string {
  const n = count === 1 ? "1 memory" : count.toLocaleString("en-US") + " memories";
  return mode === "work" ? n + " here now; sessions read " + (count === 1 ? "it" : "them") + " from their next start." : n + " in " + path + "; runs read it from their next start.";
}

// What the file is for, in one line under its title, where Work's page
// says it in its own words; "" where lib/memory.ts fileHint stands.
export function workHint(f: Pick<MemoryFile, "kind">, mode: Mode): string {
  return mode === "work" && f.kind === "user" ? "Read by every session, in Work and in Code: how you like things done." : "";
}

// The words of the empty state for a file with nothing in it. `learning`
// is whether Hive adds to Work's files by itself right now (memory on and
// work.learn not known to be off): when it does not, the words do not
// promise a fact that will not come.
export function emptyWords(f: Pick<MemoryFile, "kind">, mode: Mode = "code", learning: boolean = true): string {
  if (isWork(f) && !learning) return "Nothing yet. Add a fact yourself with Remember something.";
  if (f.kind === "work") return "Nothing yet. A fact appears here when a session learns something about you or how you like desk work done, or add one yourself.";
  if (f.kind === "work-project") return "Nothing yet. A fact appears here when a session of this project learns one, or add one yourself.";
  if (f.kind === "user") {
    return mode === "work"
      ? "Nothing yet. A fact kept here reaches every session, in Work and in Code: how you like replies, what you never want done."
      : "Nothing yet. A fact kept here reaches every project: how you like replies, what you never want done, which tools you prefer.";
  }
  if (f.kind === "conversations") return "Nothing yet. Sessions that are not attached to a project keep what they learn here.";
  return "Nothing yet. Agents keep a fact here when they learn something the project's files do not say.";
}

// The search box's words: Code searches a file, Work the memories in view.
export function searchWords(mode: Mode = "code"): string {
  return mode === "work" ? "Search these memories…" : "Search this file…";
}

// ----- writing --------------------------------------------------------------

// What a write names (MemoryWrite without its text): the file's key, and
// the scope for the kinds that have always sent it. Work's two files go by
// their key alone, as the hub expects.
export function writeTarget(f: Pick<MemoryFile, "key" | "kind" | "scope">): { key: string; scope?: "user" | "project" } {
  return isWork(f) ? { key: f.key } : { key: f.key, scope: f.scope };
}

// The words of the box a fact is added in: whom it is for, what to write
// and what to keep out. Work's page speaks of sessions and desk work,
// Code's of agents and a repository.
export interface ComposerWords {
  title: string;
  placeholder: string;
  avoid: string;
}

export function composerWords(f: Pick<MemoryFile, "key" | "kind" | "project">, mode: Mode = "code"): ComposerWords {
  const title = f.kind === "user" ? "you" : f.kind === "work" ? "every Work session" : titleOf(f);
  if (mode === "work" || isWork(f)) {
    return {
      title,
      placeholder: "One short fact your sessions should know next time: how you name files, how you like a report laid out, what you never want done.",
      avoid: "Not for secrets.",
    };
  }
  return {
    title,
    placeholder: "One short fact agents should know next time: a convention the files do not state, a gotcha, how you like things done.",
    avoid: "Not for secrets, or what the repository's files already say.",
  };
}

// What forgetting and then undoing does to an entry: the text comes back
// under today's day, since the file keeps no other record. Pure so the test
// states it; the component shows it in the toast. Work's page says "where
// it was": there, "file" is a word for the person's own documents.
export function undoNote(entry: Pick<MemoryEntry, "day">, today: string, mode: Mode = "code"): string {
  const back = mode === "work" ? "Back where it was" : "Back in the file";
  return entry.day && entry.day !== today ? back + ", dated today instead of " + entry.day + "." : back + ".";
}

// The same, offered in the toast right after a forget.
export function undoOffer(entry: Pick<MemoryEntry, "day">, today: string, mode: Mode = "code"): string {
  return undoNote(entry, today, mode).replace(/^Back/, "Undo puts it back");
}
