// Pure helpers for the "Issue trackers" section of the Connections page and
// for the chip a task wears when a tracker filed it: what a card says about
// its last read, what it reads in plain words, the form (defaults, what is
// sent, what is wrong with it) and the chip's words. No React and no "@/"
// imports, so trackers-state.test.mjs can load it.
//
// Every label, placeholder, default and help text of the form comes from the
// hub's GET trackers/options; nothing about a kind is written down here.

import type { TaskExternal, Tracker, TrackerAuth, TrackerAuthOption, TrackerInput, TrackerKind, TrackerLink, TrackerLinkState, TrackerOptions, TrackerPatch, TrackerSync, TrackerTry } from "../../lib/api";
import { rel } from "../../lib/format";

export const TRACKER_SLUG = /^[a-z0-9][a-z0-9-]*$/;
export const TRACKER_MAX_NAME = 64;
// A reference to where a secret is kept, as hive-cred reads it.
export const SECRET_REF = /^(op:\/\/[^/]+\/[^/]+\/.+|keychain:\/\/[^/]+\/.+|file:\/\/\/.+)$/;
// The shapes of such a reference, as the form names them (the MCP dialog's words).
export const SECRET_SHAPES = "op://VAULT/ITEM/FIELD, keychain://SERVICE/ACCOUNT, or file:///ABSOLUTE/PATH";

const one = (n: number, a: string, many: string) => n + " " + (n === 1 ? a : many);
const firstLine = (s: string | null | undefined) => ((s || "").split("\n")[0] ?? "").trim();

// ----- a tracker's card -------------------------------------------------------

export type TrackerStateKind = "on" | "paused" | "failed" | "unread";

// The badge of a card, as StatusBadge wants it: `status` is a word
// statusKind maps (connected = done, paused, failed, pending = queued).
// "Paused" is the console's word for a disabled tracker.
export function trackerState(t: Pick<Tracker, "status" | "last_sync_at" | "last_sync_ok">): { kind: TrackerStateKind; status: string; label: string } {
  if (t.status === "disabled") return { kind: "paused", status: "paused", label: "Paused" };
  if (t.last_sync_ok === false) return { kind: "failed", status: "failed", label: "Could not read" };
  if (t.last_sync_ok === true && t.last_sync_at) return { kind: "on", status: "connected", label: "On" };
  return { kind: "unread", status: "pending", label: "Not read yet" };
}

// A tracker as one chip on the Tasks page: the words after its name ("3
// open", "Paused", "Could not read", "Not read yet"), the tone that picks the
// chip's look (paused = a dashed edge, bad = red with an alert icon), and the
// whole chip said aloud ("Shop board, Jira: 3 open").
export type ChipTone = "ok" | "paused" | "bad" | "neutral";

export function chipState(t: Pick<Tracker, "name" | "kind_title" | "status" | "last_sync_at" | "last_sync_ok" | "open_tasks">): { words: string; tone: ChipTone; label: string } {
  const state = trackerState(t);
  const tone: ChipTone = state.kind === "on" ? "ok" : state.kind === "paused" ? "paused" : state.kind === "failed" ? "bad" : "neutral";
  const words = state.kind === "on" ? (t.open_tasks || 0) + " open" : state.label;
  return { words, tone, label: t.name + ", " + t.kind_title + ": " + words };
}

// The last read in words: "Read 4 minutes ago: 3 open issues match; 1 filed",
// "Could not read 2 hours ago: Jira answered 401 ...", "Not read yet." or
// "Paused. Last read 3 days ago." `tone` picks the icon and the colour;
// the words alone say which it is.
export function syncLine(t: Pick<Tracker, "status" | "last_sync_at" | "last_sync_ok" | "last_sync_note">, now: number = Date.now()): { text: string; tone: "ok" | "bad" | "neutral" } {
  const note = firstLine(t.last_sync_note);
  const when = t.last_sync_at ? rel(t.last_sync_at, now) : "";
  if (t.status === "disabled") {
    if (!when || t.last_sync_ok === null) return { text: "Paused. Not read yet.", tone: "neutral" };
    return { text: t.last_sync_ok ? "Paused. Last read " + when + "." : "Paused. Could not read " + when + (note ? ": " + note : "."), tone: "neutral" };
  }
  if (!when || t.last_sync_ok === null) return { text: "Not read yet.", tone: "neutral" };
  if (t.last_sync_ok === false) return { text: "Could not read " + when + (note ? ": " + note : "."), tone: "bad" };
  return { text: "Read " + when + (note ? ": " + note : "."), tone: "ok" };
}

// When Hive reads it next: "Reads again in 11 minutes"; "" while paused.
export function nextReadText(t: Pick<Tracker, "status" | "next_sync_at">, now: number = Date.now()): string {
  if (t.status === "disabled" || !t.next_sync_at) return "";
  const at = Date.parse(t.next_sync_at);
  if (Number.isNaN(at)) return "";
  return at - now <= 60000 ? "Reads again in a moment" : "Reads again " + rel(t.next_sync_at, now);
}

// "every 15 minutes", "every hour", "every 2 hours", "every day".
export function everyWords(minutes: number): string {
  if (minutes > 0 && minutes % 1440 === 0) return minutes === 1440 ? "every day" : "every " + minutes / 1440 + " days";
  if (minutes > 0 && minutes % 60 === 0) return minutes === 60 ? "every hour" : "every " + minutes / 60 + " hours";
  return minutes === 1 ? "every minute" : "every " + minutes + " minutes";
}

// "a", "a and b", "a, b and c".
const andList = (items: string[]) => (items.length < 3 ? items.join(" and ") : items.slice(0, -1).join(", ") + " and " + items[items.length - 1]);
const listed = (filter: string) => andList(filter.split(",").map((s) => s.trim()).filter(Boolean));

// What a tracker reads, in plain words: "Open issues of SHOP that match
// labels = hive", "Open issues of acme/client labelled hive". The kind's
// own word for its filter (its label in the options) says whether the filter
// is a list of labels, a list of tags or a condition.
export function readsText(t: Pick<Tracker, "scope" | "filter" | "kind">, kind?: Pick<TrackerKind, "filter"> | null): string {
  const scope = t.scope.trim();
  const filter = t.filter.trim();
  const of = scope ? " of " + scope : "";
  if (!filter) return "Every open issue" + of;
  const word = (kind?.filter.label || "").toLowerCase();
  if (/\btags?\b/.test(word)) return "Open issues" + of + " tagged " + listed(filter);
  if (/\blabels?\b/.test(word)) return "Open issues" + of + " labelled " + listed(filter);
  return "Open issues" + of + " that match " + filter;
}

// How many of its tasks are open, of the most it keeps open at once.
export function openTasksText(t: Pick<Tracker, "open_tasks" | "max_open">): { text: string; full: boolean } {
  const full = t.open_tasks >= t.max_open;
  return { text: t.open_tasks + " of " + t.max_open + " tasks open" + (full ? ", so new issues wait" : ""), full };
}

// The section heading's note: how many are paused and how many could not be read.
export function trackersNote(rows: Pick<Tracker, "status" | "last_sync_at" | "last_sync_ok">[]): string {
  if (!rows.length) return "";
  const kinds = rows.map((t) => trackerState(t).kind);
  const paused = kinds.filter((k) => k === "paused").length;
  const failed = kinds.filter((k) => k === "failed").length;
  const parts: string[] = [];
  if (failed) parts.push(failed + " could not be read.");
  if (paused) parts.push(paused === rows.length ? (paused === 1 ? "It is paused." : "All paused.") : paused + " paused.");
  if (!parts.length) return rows.length === 1 ? "Hive reads it and files its issues as tasks." : "Hive reads them and files their issues as tasks.";
  return parts.join(" ");
}

// The brand mark of a kind, when the console has one ("jira", "github");
// "" otherwise, and the card shows an icon.
export function trackerLogo(kind: string): "jira" | "github" | "" {
  if (kind.startsWith("jira")) return "jira";
  if (kind === "github") return "github";
  return "";
}

// ----- an imported issue --------------------------------------------------------

// Where an issue lives, in the fewest words: the kind's title without a
// trailing "Issues" ("GitHub Issues" reads "GitHub"), because the key beside
// it already says it is an issue and a chip on a narrow card has no room.
export function trackerPlace(kindTitle: string): string {
  return kindTitle.replace(/\s+Issues$/, "") || "the tracker";
}

// What became of an issue in its tracker, in words: "" while it is open
// there, "closed in Jira Cloud", "no longer in the filter".
export function issueStateWords(state: TrackerLinkState | string, kindTitle: string): string {
  if (state === "closed") return "closed in " + trackerPlace(kindTitle);
  if (state === "gone") return "no longer in the filter";
  return "";
}

// One issue of a tracker's list: the tracker's own status word, then what
// became of it when it is no longer open there.
export function issueStatusText(l: Pick<TrackerLink, "status" | "state">, kindTitle: string): string {
  const said = issueStateWords(l.state, kindTitle);
  const status = l.status.trim();
  // "Done, closed in Jira Cloud"; a tracker whose word is just "closed" says it once.
  if (!said) return status;
  if (!status || (l.state === "closed" && status.toLowerCase() === "closed")) return said.charAt(0).toUpperCase() + said.slice(1);
  return status + ", " + said;
}

// The chip of a task an issue tracker filed: "SHOP-42 · Jira Cloud" linking
// to the issue, and next to it what became of the issue when it is closed
// or gone. `title` is the chip's tooltip.
export function externalChip(x: TaskExternal): { label: string; place: string; href: string; state: string; title: string } {
  const state = issueStateWords(x.state, x.kind_title);
  const where = trackerPlace(x.kind_title);
  return {
    label: x.key + " \u00b7 " + where,
    // The place alone: the chip drops it where there is no room for both (the key is what names the issue).
    place: where,
    href: x.url,
    state,
    title: "Open " + x.key + " in " + where + (x.status ? ". Its status there: " + x.status : "") + ". Filed by the tracker " + x.tracker_name + ".",
  };
}

// ----- the form -------------------------------------------------------------------

// The form as it is typed: every field a string, so a half-typed number is
// still what the person sees.
export interface TrackerForm {
  name: string;
  kind: string;
  project: string;
  url: string;
  scope: string;
  filter: string;
  auth: string;
  auth_user: string;
  secret_ref: string;
  every_minutes: string;
  max_open: string;
  priority: string;
}

export const kindOf = (options: TrackerOptions | null | undefined, kind: string): TrackerKind | undefined => options?.kinds.find((k) => k.kind === kind);
export const authOf = (kind: TrackerKind | undefined, auth: string): TrackerAuthOption | undefined => kind?.auths.find((a) => a.name === auth);

// A new tracker of `kind` (the first kind when none is named), with the
// kind's defaults and its first way to sign in.
export function emptyTrackerForm(options: TrackerOptions, project = "", kind = ""): TrackerForm {
  const k = kindOf(options, kind) ?? options.kinds[0];
  return {
    name: "",
    kind: k?.kind ?? "",
    project,
    url: k?.url.default ?? "",
    scope: "",
    filter: k?.filter.default ?? "",
    auth: k?.auths[0]?.name ?? "none",
    auth_user: "",
    secret_ref: "",
    every_minutes: String(options.defaults.every_minutes),
    max_open: String(options.defaults.max_open),
    priority: String(options.defaults.priority),
  };
}

// Another kind picked: the address and the filter follow the new kind's
// defaults unless the person wrote their own, the scope is asked again (a
// Jira project key is not a repository) and the sign-in is the new kind's first.
export function withKind(f: TrackerForm, kind: string, options: TrackerOptions): TrackerForm {
  const from = kindOf(options, f.kind);
  const to = kindOf(options, kind);
  if (!to || to.kind === f.kind) return f;
  const untouched = (value: string, was: string | undefined) => !value.trim() || value.trim() === (was ?? "");
  return {
    ...f,
    kind: to.kind,
    url: untouched(f.url, from?.url.default) ? (to.url.default ?? "") : f.url,
    filter: untouched(f.filter, from?.filter.default) ? (to.filter.default ?? "") : f.filter,
    scope: "",
    auth: to.auths[0]?.name ?? "none",
  };
}

export function formFromTracker(t: Tracker): TrackerForm {
  return {
    name: t.name,
    kind: t.kind,
    project: t.project,
    url: t.url,
    scope: t.scope,
    filter: t.filter,
    auth: t.auth,
    auth_user: t.auth_user,
    secret_ref: t.secret_ref,
    every_minutes: String(t.every_minutes),
    max_open: String(t.max_open),
    priority: String(t.priority),
  };
}

const slug = (s: string) =>
  s
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-+|-+$/g, "");

// A name to start from: what is read, then the tracker's family
// ("shop-jira", "client-github"); a number is added when it is taken.
export function suggestedName(kind: string, scope: string, taken: string[] = []): string {
  const family = slug(kind.split("-")[0] ?? "") || "tracker";
  const last = slug(scope.split("/").filter(Boolean).pop() ?? "");
  const base = (last && last !== family ? last + "-" + family : family).slice(0, TRACKER_MAX_NAME - 3);
  if (!taken.includes(base)) return base;
  for (let n = 2; ; n++) if (!taken.includes(base + "-" + n)) return base + "-" + n;
}

const whole = (s: string) => (/^\d+$/.test(s.trim()) ? Number(s.trim()) : NaN);

// What the form sends. The user and the secret reference travel only when
// the chosen sign-in asks for them.
export function trackerInput(f: TrackerForm, options: TrackerOptions): TrackerInput {
  const auth = authOf(kindOf(options, f.kind), f.auth);
  return {
    name: f.name.trim(),
    kind: f.kind,
    project: f.project,
    url: f.url.trim().replace(/\/+$/, ""),
    scope: f.scope.trim(),
    filter: f.filter.trim(),
    auth: f.auth as TrackerAuth,
    auth_user: auth?.user_label ? f.auth_user.trim() : "",
    secret_ref: auth?.secret_label ? f.secret_ref.trim() : "",
    every_minutes: whole(f.every_minutes),
    max_open: whole(f.max_open),
    priority: whole(f.priority),
  };
}

// Only what differs from the saved tracker, for PATCH.
export function trackerPatch(t: Tracker, f: TrackerForm, options: TrackerOptions): TrackerPatch {
  const next = trackerInput(f, options);
  const out: Record<string, unknown> = {};
  for (const [k, v] of Object.entries(next)) if ((t as unknown as Record<string, unknown>)[k] !== v) out[k] = v;
  return out as TrackerPatch;
}

// The plain words a label of the options may start with. Only these lose
// their capital inside a sentence; a product's name and an acronym keep it.
const PLAIN_FIRST_WORDS = new Set(["access", "account", "app", "application", "basic", "bearer", "client", "deploy", "email", "group", "key", "password", "passphrase", "personal", "private", "project", "secret", "service", "token", "user", "username"]);

// A label of the options inside a sentence: "Personal access token"
// becomes "personal access token"; "API token", "GitHub token" and
// "Atlassian API token" stay as the hub wrote them.
export function inSentence(label: string): string {
  const first = (label.split(/\s+/)[0] ?? "").toLowerCase();
  return PLAIN_FIRST_WORDS.has(first) && label.charAt(0) !== label.charAt(0).toLowerCase() && label.slice(1, first.length) === first.slice(1) ? label.charAt(0).toLowerCase() + label.slice(1) : label;
}

// What is wrong with the form, as sentences; none when it can be sent.
// `saving` adds what only a saved tracker needs (a name of its own and a
// Hive project): "Try it" reads the tracker without them. The rules are the
// hub's, so the console refuses what the hub would refuse.
export function validateTrackerForm(f: TrackerForm, options: TrackerOptions, o: { saving: boolean; taken?: string[] } = { saving: true }): string[] {
  const errors: string[] = [];
  const kind = kindOf(options, f.kind);
  if (!kind) return ["Pick the kind of tracker."];
  if (o.saving) {
    const name = f.name.trim();
    if (!name) errors.push("Give the tracker a name.");
    else if (!TRACKER_SLUG.test(name) || name.length > TRACKER_MAX_NAME) errors.push("The name is lowercase letters, digits and dashes, " + TRACKER_MAX_NAME + " at most, such as shop-jira.");
    else if (o.taken?.includes(name)) errors.push("Another tracker is named " + name + " already.");
    if (!f.project) errors.push("Pick the Hive project its tasks go to.");
  }
  const url = f.url.trim();
  if (!url) errors.push(kind.url.label + " is missing" + (kind.url.placeholder ? ", for example " + kind.url.placeholder + "." : "."));
  else if (!/^https?:\/\/[^\s/]+/.test(url)) errors.push(kind.url.label + " starts with https:// (or http://).");
  if (kind.scope.required && !f.scope.trim()) errors.push(kind.scope.label + " is missing" + (kind.scope.placeholder ? ", for example " + kind.scope.placeholder + "." : "."));
  const auth = authOf(kind, f.auth);
  if (!auth) errors.push("Pick how Hive signs in.");
  else if (auth.secret_label) {
    const ref = f.secret_ref.trim();
    if (!ref) errors.push("Say where the " + inSentence(auth.secret_label) + " is kept.");
    else if (!SECRET_REF.test(ref)) errors.push("Give a reference to where the " + inSentence(auth.secret_label) + " is kept (op://, keychain:// or file://), never the secret itself.");
  }
  const [minEvery, maxEvery] = options.limits.every_minutes;
  const every = whole(f.every_minutes);
  if (Number.isNaN(every) || every < minEvery || every > maxEvery) errors.push("How often is a whole number of minutes from " + minEvery + " to " + maxEvery + ".");
  const [minOpen, maxOpen] = options.limits.max_open;
  const open = whole(f.max_open);
  if (Number.isNaN(open) || open < minOpen || open > maxOpen) errors.push("The most open tasks at once is a whole number from " + minOpen + " to " + maxOpen + ".");
  return errors;
}

// Whether "Try it" can read the tracker with what is typed so far.
export function canTry(f: TrackerForm, options: TrackerOptions): boolean {
  return validateTrackerForm(f, options, { saving: false }).length === 0;
}

// Whether the form can be saved.
export function formReady(f: TrackerForm, options: TrackerOptions, taken: string[] = []): boolean {
  return validateTrackerForm(f, options, { saving: true, taken }).length === 0;
}

// A help text with its web addresses set apart, so the page can make them links.
export function helpParts(text: string): { text: string; href?: string }[] {
  const out: { text: string; href?: string }[] = [];
  const re = /https?:\/\/[^\s)]+/g;
  let at = 0;
  for (const m of text.matchAll(re)) {
    // A full stop or a comma right after an address belongs to the sentence.
    const url = m[0].replace(/[.,;:]+$/, "");
    const start = m.index ?? 0;
    if (start > at) out.push({ text: text.slice(at, start) });
    out.push({ text: url, href: url });
    at = start + url.length;
  }
  if (at < text.length) out.push({ text: text.slice(at) });
  return out;
}

// ----- what a read answered -----------------------------------------------------------

// The line above the sample of a try: how many of the matching issues are shown.
export function sampleHeading(r: Pick<TrackerTry, "matches" | "sample">): string {
  const n = r.sample.length;
  if (!n) return r.matches === 0 ? "No open issue matches yet. Hive files the first one that does." : "";
  if (r.matches !== null && r.matches > n) return "The first " + n + " of " + r.matches + " issues Hive would file as tasks";
  return n === 1 ? "The issue Hive would file as a task" : "The " + n + " issues Hive would file as tasks";
}

// The toast after "Sync now": what was read and what it did.
export function syncToast(name: string, r: Pick<TrackerSync, "ok" | "note" | "filed">): { ok: boolean; title: string; description: string } {
  if (!r.ok) return { ok: false, title: "Hive could not read " + name, description: firstLine(r.note) };
  const filed = r.filed.length;
  return { ok: true, title: filed ? name + ": " + one(filed, "new task", "new tasks") : name + ": nothing new", description: firstLine(r.note) };
}

// The toast after "Test": the tracker answered, or why it did not.
export function testToast(name: string, r: Pick<TrackerTry, "ok" | "note">): { ok: boolean; title: string; description: string } {
  return r.ok ? { ok: true, title: name + " answers", description: firstLine(r.note) } : { ok: false, title: name + " did not answer", description: firstLine(r.note) };
}

// What removing a tracker does, said before it is done: the tasks stay.
export function removeWords(t: Pick<Tracker, "name" | "linked" | "kind_title">): string {
  const tasks = t.linked === 0 ? "It has filed no task yet." : t.linked === 1 ? "The task it filed stays as it is." : "The " + t.linked + " tasks it filed stay as they are.";
  return "Hive stops reading " + t.name + ". " + tasks + " Nothing changes in " + (t.kind_title || "the tracker") + ".";
}

// The toast once it is removed.
export function removedText(name: string, tasksKept: number): string {
  return "Removed " + name + "." + (tasksKept ? " " + (tasksKept === 1 ? "Its task stays." : "Its " + tasksKept + " tasks stay.") : "");
}
