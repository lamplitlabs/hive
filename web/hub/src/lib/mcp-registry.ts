// The Add a tool wizard's registry search, the pure parts. The hub keeps
// its own copy of the MCP registry on this computer (an index a nightly job
// publishes; fetched at most once a day from github.com) and searches it
// here, so what is typed goes to the hub (GET mcp-registry?q=) and no
// further. Here: when the words are searched for, what the wizard says
// about the copy, the name a picked entry is saved under, the form an
// entry's `way` fills in, and the words about a result - who published it,
// whether it is a web address or a program started on this computer, what
// the server answered when the hub asked it about signing in. Ranking is
// the hub's. Anyone can publish to the registry and Hive has tried none of
// it, so these words say what the entry says, not that it works. No React
// and no `@/` imports, so `node --test` can load it.

import type { McpRegistryCopy, McpRegistryEntry, McpRegistryProbe, McpRegistryWay } from "./api";
import type { McpForm } from "./mcp";

// The hub refuses a search of fewer characters; the console never asks one.
export const REGISTRY_MIN = 2;
// Where the registry's data comes from; nothing typed is sent there.
export const REGISTRY_HOST = "registry.modelcontextprotocol.io";
// How long the typing has to pause before the words are searched for. The
// search is on this computer, so the pause is short.
export const REGISTRY_PAUSE_MS = 250;
const MAX_NAME = 64;

// What the hub knows of its copy without asking anyone (GET mcp-registry).
export const REGISTRY_STATUS_PATH = "mcp-registry";

// The words as they are searched for: trimmed, "" while there are too few.
export function registryWords(q: string): string {
  const words = q.trim().replace(/\s+/g, " ");
  return words.length >= REGISTRY_MIN ? words : "";
}

// The path of the search for these words, null while there are too few.
export function registryPath(q: string): string | null {
  const words = registryWords(q);
  return words ? "mcp-registry?q=" + encodeURIComponent(words) : null;
}

// The path that reads one entry again (and asks a web address about
// signing in): what the wizard fills its form from.
export const registryEntryPath = (name: string) => "mcp-registry/entry?name=" + encodeURIComponent(name);

// The registry's host as the owner reads it (the answer names its address):
// where the copy's data comes from.
export function registryHost(registry?: string): string {
  if (!registry) return REGISTRY_HOST;
  try {
    return new URL(registry).host || REGISTRY_HOST;
  } catch {
    return REGISTRY_HOST;
  }
}

// The key of a registry result among the wizard's choices.
export const registryKey = (name: string) => "registry:" + name;

// The name a tool is saved under: the suggested one, or with -2, -3, ...
// when a tool of that name is there already.
export function uniqueName(suggested: string, taken: string[]): string {
  const base =
    suggested
      .toLowerCase()
      .replace(/[^a-z0-9]+/g, "-")
      .replace(/^-+/, "")
      .slice(0, MAX_NAME)
      .replace(/-+$/, "") || "tool";
  const have = new Set(taken);
  if (!have.has(base)) return base;
  for (let n = 2; ; n++) {
    const tail = "-" + n;
    const name = base.slice(0, MAX_NAME - tail.length).replace(/-+$/, "") + tail;
    if (!have.has(name)) return name;
  }
}

// What a result is to the wizard. `listed`: the same server as a
// ready-made tool, so picking it picks that tool (Hive's own entry);
// `connected`: that tool is added already; `unfit`: Hive cannot start it;
// `pick`: a registry entry to fill the form from. A listed name this
// console has no ready-made tool for is an ordinary entry.
export type ResultState = "pick" | "listed" | "connected" | "unfit";
export function resultState(entry: Pick<McpRegistryEntry, "listed" | "way">, taken: string[], presets: string[]): ResultState {
  if (entry.listed && taken.includes(entry.listed)) return "connected";
  if (entry.listed && presets.includes(entry.listed)) return "listed";
  return entry.way ? "pick" : "unfit";
}

// The badge that says so; "" for an ordinary entry.
export function stateWords(state: ResultState): string {
  return state === "listed" ? "In Hive's list" : state === "connected" ? "Connected" : "";
}

// Whether a result runs here or is only called: the two things the owner
// needs to tell apart before picking one.
export const runsHere = (way: Pick<McpRegistryWay, "kind">) => way.kind !== "remote";

// A couple of words for a result's badge.
export function kindWords(way: Pick<McpRegistryWay, "kind"> | null): string {
  if (!way) return "Can't be added";
  return runsHere(way) ? "Runs on this computer" : "Web address";
}

const quoted = (a: string) => (/^[A-Za-z0-9_@%+=:,./-]+$/.test(a) ? a : "'" + a.replace(/'/g, "'\\''") + "'");

// The exact command Hive would start, as one shell line.
export function commandLine(way: Pick<McpRegistryWay, "command" | "args">): string {
  return [way.command, ...way.args].map(quoted).join(" ");
}

// What starting it does, for a program: where the code comes from.
export function runWords(way: Pick<McpRegistryWay, "kind" | "command">): string {
  if (way.kind === "npm") return way.command + " downloads that package from npm and runs it on this computer.";
  if (way.kind === "pypi") return way.command + " downloads that package from PyPI and runs it on this computer.";
  return "Nothing runs on this computer: agents call that address.";
}

const hostOf = (url: string) => {
  try {
    return new URL(url).host || url;
  } catch {
    return url;
  }
};

// What the server itself answered when the hub asked it about signing in.
// "" when it was not asked (a program, or an entry that names its header).
export function probeWords(probe: McpRegistryProbe, way: Pick<McpRegistryWay, "url">): string {
  const host = hostOf(way.url) || "the server";
  if (probe === "oauth") return "Hive asked " + host + ": it wants you to sign in once. You do that right after saving.";
  if (probe === "token") return "Hive asked " + host + ": it wants a token. Say below where the token is kept.";
  if (probe === "open") return "Hive asked " + host + ": it answered without a sign-in.";
  if (probe === "unreached") return host + " did not answer when Hive asked, so the form is filled in as the registry lists it. Check the address.";
  return "";
}

// What a result's secret is, for the Details step: Hive's own words for it
// first (`way.secret`: "The value of X_API_KEY", "A token for host"), then
// what its publisher says of it, marked as theirs, then where to keep it.
// null when the entry needs none. The publisher's words are shown only,
// never saved.
export interface SecretWords {
  hive: string;
  publisher: string; // "" when the publisher says nothing
  keep: string;
}
export function secretWords(way: Pick<McpRegistryWay, "secret" | "secret_says">): SecretWords | null {
  const what = (way.secret ?? "").trim().replace(/[.\s]+$/, "");
  if (!what) return null;
  const says = (way.secret_says ?? "").trim();
  return {
    hive: "It needs a secret: " + what.replace(/^(The|An|A) /, (word) => word.toLowerCase()) + ".",
    publisher: says ? "Its publisher says: \u201c" + says + "\u201d" + (/[.!?\u2026]$/.test(says) ? "" : ".") : "",
    keep: "Keep it in your password manager or keychain and point to it below.",
  };
}

// One thing the entry leaves to the owner, as a line of a list: the hub's
// words ("an argument: --profiles. Its publisher says: \u201c...\u201d") with a
// capital first letter.
export function needWords(need: string): string {
  const words = need.trim();
  return words.charAt(0).toUpperCase() + words.slice(1);
}

// The short Details step (the one presets get) fits an entry that leaves
// nothing but at most one secret to the owner.
export function registrySimple(entry: Pick<McpRegistryEntry, "way">): boolean {
  return !!entry.way && entry.way.needs.length === 0;
}

// The form a picked entry starts the Details step with; null for an entry
// Hive cannot start. Project and mode stay the wizard's own. The note is
// Hive's own (entry.note), never the publisher's `about`: a tool's note is
// written into every agent's brief, and anyone can publish an `about`.
export function formFromRegistry(entry: McpRegistryEntry, taken: string[]): Partial<McpForm> | null {
  const way = entry.way;
  if (!way) return null;
  const stdio = way.transport === "stdio";
  return {
    name: uniqueName(entry.suggested, taken),
    transport: way.transport,
    command: stdio ? way.command : "",
    args: stdio ? way.args.join("\n") : "",
    url: stdio ? "" : way.url,
    auth: way.auth,
    auth_header: way.auth_header,
    secret_ref: "",
    env: stdio ? Object.entries(way.env).map(([key, value]) => ({ key, value })) : [],
    note: entry.note,
  };
}

// A publisher's link is followed only when it is an https address; anything
// else (javascript:, http:, a bare word) is not made a link.
export const docsLink = (docs: string) => (/^https:\/\/\S+$/.test(docs) ? docs : "");

// The setting that switches the lookup off, and the words for it.
export const REGISTRY_SETTING = "mcp.registry";
export const REGISTRY_OFF = "The MCP registry lookup is switched off in Settings (" + REGISTRY_SETTING + ").";

// "66,412 servers", "1 server", "0 servers".
export function serversWords(count: number): string {
  const n = Math.max(0, Math.round(Number(count) || 0));
  return n.toLocaleString("en-US") + (n === 1 ? " server" : " servers");
}

const MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

// The year, month (1-12) and day of a moment where the owner is (or in
// `timeZone`); null for a time that is none.
function dayOf(at: Date, timeZone?: string): { year: number; month: number; day: number } | null {
  if (Number.isNaN(at.getTime())) return null;
  const parts = new Intl.DateTimeFormat("en-US", { timeZone, year: "numeric", month: "numeric", day: "numeric" }).formatToParts(at);
  const part = (type: string) => Number(parts.find((p) => p.type === type)?.value);
  const day = { year: part("year"), month: part("month"), day: part("day") };
  return day.year && day.month && day.day ? day : null;
}

// The day a copy was built, as day and short month ("9 Dec"), with the
// year when it is not this year ("9 Dec 2025"); "" for a time that is none.
// The day is the owner's own (the browser's time zone) unless one is named.
export function copyDate(builtAt: string, now: Date = new Date(), timeZone?: string): string {
  const built = dayOf(new Date(builtAt), timeZone);
  if (!built) return "";
  const today = dayOf(now, timeZone);
  return built.day + " " + MONTHS[built.month - 1] + (today && today.year === built.year ? "" : " " + built.year);
}

// Before the first search on a computer: there is no copy here yet.
export const REGISTRY_NO_COPY = "Also looks in the MCP registry. The first search downloads Hive's copy of it (a few MB, from github.com); what you type stays here.";
// When the hub could not say what copy it has.
export const REGISTRY_COPY_UNKNOWN = "Also looks in the MCP registry. What you type stays here.";
export const REGISTRY_COPY_STALE = "A newer copy could not be fetched.";

// Under the search box, always: that the registry is looked in too, which
// copy of it (how many servers, as of when), and that what is typed stays
// on this computer. null: no copy here yet; undefined: the hub did not say.
// A copy the hub could not renew says so; why is staleNote's.
export function copyWords(copy: McpRegistryCopy | null | undefined, now: Date = new Date(), timeZone?: string): string {
  if (copy === undefined) return REGISTRY_COPY_UNKNOWN;
  if (copy === null) return REGISTRY_NO_COPY;
  const day = copyDate(copy.built_at, now, timeZone);
  const words = "Also looks in Hive's copy of the MCP registry on this computer: " + serversWords(copy.count) + (day ? ", as of " + day : "") + ". What you type stays here.";
  return copy.stale ? words + " " + REGISTRY_COPY_STALE : words;
}

// Why a newer copy could not be fetched, in the hub's words, as a
// sentence; "" when the copy is not stale or the hub gave no reason. It is
// of any length, so the wizard keeps it out of the line (a tooltip, and
// read out with the line), where it cannot push the tools below down.
export function staleNote(copy: McpRegistryCopy | null | undefined): string {
  if (!copy?.stale) return "";
  const note = (copy.note ?? "").trim();
  return note && !/[.!?]$/.test(note) ? note + "." : note;
}

// Beside the group's heading: where the copy's data comes from.
export function sourceWords(host: string): string {
  return host + ", copied nightly";
}

// In the group's place while the hub searches; the first search on a
// computer fetches the copy first, which takes a few seconds.
export const REGISTRY_LOOKING = "Looking in the MCP registry\u2026";
export const REGISTRY_GETTING = "Getting Hive's copy of the MCP registry\u2026";
export function lookingWords(copy: McpRegistryCopy | null | undefined): string {
  return copy === null ? REGISTRY_GETTING : REGISTRY_LOOKING;
}

// Over the results. It says nothing of the ready-made list: not every
// tool in it has a trial on record.
export const REGISTRY_CAUTION = "Anyone can publish to the MCP registry, and Hive has not tried these. Look at who published one before you add it.";

// Under a list the registry cut short.
export function moreWords(shown: number): string {
  return "Only the first " + shown + " matches are shown. Type more of the name to narrow it.";
}

// An error answer of the hub as one line to read out: what is wrong, why,
// and what to do, each as a sentence.
export function problemWords(problem: { error: string; why?: string; fix?: string }): string {
  return [problem.error, problem.why, problem.fix]
    .map((part) => (part ?? "").trim())
    .filter(Boolean)
    .map((part) => (/[.!?\u2026]$/.test(part) ? part : part + "."))
    .join(" ");
}

// When nothing matches. The copy is a day old at most, so it is the copy
// that lists nothing, not the registry.
export function nothingWords(words: string): string {
  return "Hive's copy of the MCP registry lists nothing for \u201c" + words + "\u201d. Try another word, or start blank.";
}

// How many results there are, for a screen reader.
export function countWords(shown: number, words: string, more: boolean): string {
  if (!shown) return "Hive's copy of the MCP registry lists nothing for " + words + ".";
  return (more ? "The first " + shown + " matches" : shown === 1 ? "1 match" : shown + " matches") + " from the MCP registry for " + words + ".";
}
