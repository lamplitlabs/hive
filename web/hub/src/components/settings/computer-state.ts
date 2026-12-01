// Settings -> Computer use: the pure half of the card (spec: docs/design/
// computer-use.md 5.1). What GET /api/v1/computer sends, the allowlist
// setting read and written (owner.computer_use.allow, "project=a|b,
// other=c"), adding and removing apps and projects, what the app picker
// lists and how its search matches, which browser this console is open in,
// what a save changes, and the words each state of the helper and of the
// two macOS permissions gets. No React and no "@/" imports, so
// computer-state.test.mjs drives it under node --test;
// components/settings/computer-use.tsx only renders.

export const MODE_SETTING = "owner.computer_use";
export const ALLOW_SETTING = "owner.computer_use.allow";

export type ComputerMode = "off" | "ask" | "on";
export type HelperState = "missing" | "ready" | "differs" | "no_toolchain" | "failed";
export type GrantKind = "screen" | "accessibility";

export interface ComputerApp {
  /** The bundle id, e.g. com.apple.Safari. Compared without regard to case. */
  id: string;
  /** The name people know it by; the id when the hub knows none (not installed, or `several`). */
  name: string;
  /** The helper saw it open at the last check. */
  running: boolean;
  /** The hub found it on this Mac. Absent reads as false. */
  installed?: boolean;
  /** GET computer/icon?id= has its picture. Absent reads as false, and then none is asked for. */
  icon?: boolean;
  /** More than one app on this Mac carries this id, so its name is not trusted. Absent reads as false. */
  several?: boolean;
  /** The name of a never-allowed app (Terminal, 1Password); "" when it may be picked. */
  refused: string;
}

export interface ComputerPayload {
  /** False off macOS; the rest is then empty. */
  supported: boolean;
  mode: ComputerMode | string;
  /** Project slug to the bundle ids allowed there. */
  allow: Record<string, string[]>;
  helper: { state: HelperState | string; detail: string; path: string };
  /** What the last check saw; null: not checked (the helper is asked only while it is ready and the mode is not off). */
  grants: { screen: boolean | null; accessibility: boolean | null };
  /** When the helper was last asked (RFC 3339); null: not since Hive started. GET computer starts nothing, POST computer/check does. */
  checked_at?: string | null;
  /** Every app installed on this Mac, plus every app already in `allow`, by name; listed also while Off and before the helper exists. */
  apps: ComputerApp[];
  /** The active projects' slugs. */
  projects: string[];
  /** Slug to the project's name, for every slug in `projects` and in `allow`. A slug that is absent is shown by its slug. */
  project_names?: Record<string, string>;
}

// ----- the allowlist ---------------------------------------------------------

/** One project's apps, in the order the owner picked them. */
export interface AllowEntry {
  project: string;
  apps: string[];
}

const same = (a: string, b: string) => a.toLowerCase() === b.toLowerCase();

/** The setting's value as entries: order kept, a repeated app or project folded, a project without apps dropped. */
export function parseAllow(value: string | null | undefined): AllowEntry[] {
  const out: AllowEntry[] = [];
  for (const raw of (value || "").split(/[,\n]/)) {
    const cut = raw.indexOf("=");
    if (cut < 0) continue;
    const project = raw.slice(0, cut).trim();
    if (!project) continue;
    let entry = out.find((e) => e.project === project);
    if (!entry) {
      entry = { project, apps: [] };
      out.push(entry);
    }
    for (const app of raw.slice(cut + 1).split("|")) {
      const id = app.trim();
      if (id && !entry.apps.some((x) => same(x, id))) entry.apps.push(id);
    }
  }
  return out.filter((e) => e.apps.length);
}

/** Whether `text` is a project slug as the store takes it: lower-case letters, digits, `.`, `_` and `-`. */
export function projectSlugShaped(text: string | null | undefined): boolean {
  return /^[a-z0-9._-]+$/.test(text ?? "");
}

/**
 * The value to save: "project=a|b, other=c". A project without apps is left
 * out. So is anything that is not a project slug or a bundle id: the value
 * is read back by splitting at `,`, `=` and `|`, and an app's id is
 * whatever the app says it is, so one with those characters in it would
 * name projects and apps the owner never chose. Nothing the card offers has
 * such an id (pickerGroups, togglePick); this is the last line.
 */
export function renderAllow(entries: readonly AllowEntry[]): string {
  return entries
    .map((e) => ({ project: e.project, apps: e.apps.filter((a) => bundleIdShaped(a)) }))
    .filter((e) => projectSlugShaped(e.project) && e.apps.length)
    .map((e) => e.project + "=" + e.apps.join("|"))
    .join(", ");
}

/** The entries of the `allow` object GET computer sends, in its order. */
export function allowEntries(allow: Record<string, string[]> | null | undefined): AllowEntry[] {
  return Object.entries(allow ?? {})
    .map(([project, apps]) => ({ project, apps: Array.isArray(apps) ? apps.filter((a) => typeof a === "string" && a) : [] }))
    .filter((e) => e.apps.length);
}

export function findApp(apps: readonly ComputerApp[], id: string): ComputerApp | undefined {
  return apps.find((a) => same(a.id, id));
}

/** `id` taken out of `project`'s apps. The project stays on the card (with none) until saved. */
export function removeApp(entries: readonly AllowEntry[], project: string, id: string): AllowEntry[] {
  return entries.map((e) => (e.project === project ? { ...e, apps: e.apps.filter((a) => !same(a, id)) } : e));
}

/** A project with no apps yet, at the end; unchanged when it is already there. */
export function addProject(entries: readonly AllowEntry[], project: string): AllowEntry[] {
  if (!project || entries.some((e) => e.project === project)) return entries.slice();
  return [...entries, { project, apps: [] }];
}

export function removeProject(entries: readonly AllowEntry[], project: string): AllowEntry[] {
  return entries.filter((e) => e.project !== project);
}

/** The projects that have no entry yet, in the order the hub lists them. */
export function projectsToAdd(projects: readonly string[], entries: readonly AllowEntry[]): string[] {
  return projects.filter((p) => !entries.some((e) => e.project === p));
}

// The never-allowed apps by kind, from the name the hub sends in `refused`
// (crates/hive-store/src/computer_use.rs NEVER_ALLOWED_APPS and
// NEVER_ALLOWED_PREFIXES): a terminal, an editor with a terminal of its
// own, a program that runs scripts, Finder, a window onto another machine,
// this Mac's settings, Hive itself, and what is left holds credentials.
const TERMINALS = ["terminal", "iterm2", "warp", "ghostty", "kitty", "alacritty", "wezterm", "hyper"];
const EDITORS = ["xcode", "visual studio code", "vscodium", "cursor", "windsurf", "android studio", "emacs", "macvim", "a jetbrains ide", "zed"];
const SCRIPTS = ["script editor", "automator", "shortcuts"];
const PROMPTS = ["the macos password prompt", "the login window"];

/** `text` as the start of a sentence: "the login window" gets its capital, iTerm2 keeps its own. */
const capital = (text: string) => (/^[a-z][A-Z]/.test(text) ? text : text.charAt(0).toUpperCase() + text.slice(1));

/** Why a never-allowed app cannot be picked; "" for one that can. */
export function refusedReason(app: Pick<ComputerApp, "name" | "refused">): string {
  const name = (app.refused || "").trim();
  if (!name) return "";
  const k = name.toLowerCase();
  const head = capital(name) + " is never allowed: ";
  if (TERMINALS.includes(k)) return head + "an agent typing there would run commands outside every rule";
  if (EDITORS.includes(k)) return head + "it has a terminal of its own, where an agent would run commands outside every rule";
  if (SCRIPTS.includes(k)) return head + "an agent typing there could run scripts outside every rule";
  if (k === "finder") return head + "it opens any program on this Mac";
  if (k === "screen sharing") return head + "it is a window onto another computer, outside every rule";
  if (k === "system settings") return head + "an agent there could change this Mac's settings and permissions";
  if (k === "hive") return head + "an agent that can click in Hive could approve its own actions";
  if (PROMPTS.includes(k)) return head + "it is where your password is typed";
  return head + "it holds your passwords and sign-ins";
}

// ----- projects and apps as the owner reads them ----------------------------------

/** A project by its name; the slug beside it only where it says something the name does not. */
export interface ProjectFace {
  name: string;
  /** The slug to show small beside the name; "" when the name is the slug (whatever the case). */
  slug: string;
}

export function projectFace(names: Record<string, string> | null | undefined, slug: string): ProjectFace {
  // The map's own entry only: `names["constructor"]` on a plain object is a function, not a name.
  const said: unknown = names && Object.hasOwn(names, slug) ? names[slug] : "";
  const name = (typeof said === "string" ? said.trim() : "") || slug;
  return { name, slug: same(name, slug) ? "" : slug };
}

const byName = (a: { name: string; id: string }, b: { name: string; id: string }) => a.name.localeCompare(b.name, "en", { sensitivity: "base" }) || a.id.localeCompare(b.id, "en");
const nameOf = (a: ComputerApp) => a.name?.trim() || a.id;

/**
 * Whether another listed app carries the name `id` shows. An app names
 * itself, so a look-alike can call itself Safari: both are then shown with
 * their id on the main line, where the owner tells them apart. Names are
 * compared without regard to case. An app shown by its id has no twin.
 */
export function sharesName(apps: readonly ComputerApp[], id: string): boolean {
  const app = findApp(apps, id);
  if (!app) return false;
  const name = nameOf(app);
  if (same(name, app.id)) return false;
  return apps.some((a) => !same(a.id, app.id) && same(nameOf(a), name));
}

export const NOT_INSTALLED = "not installed";
export const SEVERAL = "several apps on this Mac carry this id";
export const OWN_BROWSER = "This console is open in this browser";
/** Said when this Mac lists several apps of the browser's family (Chrome and Chrome Canary): the console cannot tell which it is open in. */
export const OWN_BROWSER_MAYBE = "This console may be open in this browser";
export const NOT_FOUND = "not found on this Mac";

/** The path of an app's picture under /api/v1; "" for an app without one, and then nothing is asked for. */
export function iconPath(app: Pick<ComputerApp, "id" | "icon" | "several"> | null | undefined): string {
  return app && app.icon === true && !app.several ? "computer/icon?id=" + encodeURIComponent(app.id) : "";
}

/** An allowed app as its chip shows it. */
export interface AppFace {
  id: string;
  /** The main line: the name, or the id when no name is known or trusted. */
  name: string;
  /** The id to show on the main line too, because another listed app has this name; "" otherwise. */
  twin: string;
  /** Said small on the chip: not installed, or why it is shown by its id; "". */
  note: string;
  /** Said in the warning colour: this is the browser the console is open in; "". */
  warning: string;
  /** The picture's path (iconPath); "" for the plain glyph. */
  icon: string;
  /** The tooltip: the id, which the chip's face leaves out, and what the chip says small. */
  title: string;
}

export function appFace(apps: readonly ComputerApp[], id: string, browser = ""): AppFace {
  const app = findApp(apps, id);
  const several = !!app?.several;
  const name = several || !app ? id : nameOf(app);
  // `installed` is optional in what the hub sends, and absent reads as false. An app the helper saw open is on this Mac wherever it lies, so nothing is said of it.
  const note = several ? SEVERAL : !app || (!app.installed && !app.running) ? NOT_INSTALLED : "";
  const warning = browserMark(apps, browser, id);
  return { id, name, twin: sharesName(apps, id) ? id : "", note, warning, icon: iconPath(app), title: [id, note, warning].filter(Boolean).join(" · ") };
}

/** How a sentence names an app: its name, with the id where another listed app has the same name. */
export function appLabel(apps: readonly ComputerApp[], id: string): string {
  const f = appFace(apps, id);
  return f.twin ? f.name + " (" + f.twin + ")" : f.name;
}

// ----- the browser this console is open in --------------------------------------------

/** The four browsers the console can tell, by the id of the release everybody uses. */
const BROWSERS: Record<string, string> = {
  "com.microsoft.edgemac": "Microsoft Edge",
  "com.google.Chrome": "Google Chrome",
  "com.apple.Safari": "Safari",
  "org.mozilla.firefox": "Firefox",
};

/**
 * The other apps of each browser's family, which say the same of
 * themselves as the release everybody uses: Chrome Canary, Beta and Dev
 * and Edge Beta, Dev and Canary carry the family's id with a word after it
 * (`com.google.Chrome.canary`); these do not.
 */
const KIN: Record<string, string[]> = {
  "com.apple.Safari": ["com.apple.SafariTechnologyPreview"],
  "org.mozilla.firefox": ["org.mozilla.firefoxdeveloperedition", "org.mozilla.nightly"],
};

/**
 * The browser this console is open in, as the bundle id of its family's
 * main release; "" when it cannot be told. Only a browser on a Mac counts
 * (the apps are this Mac's), and only one of the four that name
 * themselves: Edge says Edg/, Firefox says Firefox/, Safari says Version/
 * and Safari/ and neither Chrome nor Edg, and Chrome says Chrome/ and none
 * of the names the browsers built on it add. Anything else is none: a
 * wrong mark on an app would be worse than no mark.
 *
 * It is a family, not one app: Chrome Canary says exactly what Chrome
 * says, Safari Technology Preview what Safari says. `isBrowser` therefore
 * marks every listed app of the family, and `browserName` names one only
 * when the Mac lists exactly one. A browser built on Firefox or Safari
 * that sends their user agent to the letter is taken for them; nothing it
 * sends tells them apart.
 *
 * `brands` is what the browser says of itself beside the user agent
 * (navigator.userAgentData.brands, where there is one). Some browsers built
 * on Chrome send Chrome's user agent to the letter and differ only there,
 * so when brands are given, Chrome is Chrome only if they name it.
 */
export function consoleBrowser(userAgent: string | null | undefined, brands: readonly string[] = []): string {
  const ua = userAgent || "";
  if (!/\bMacintosh\b/.test(ua) || /\b(iPhone|iPad|iPod|Android|Mobile)\b/.test(ua)) return "";
  if (/\bEdg\//.test(ua)) return "com.microsoft.edgemac";
  if (/\bEdg/.test(ua)) return "";
  if (/\bFirefox\/\d/.test(ua)) return /\b(Seamonkey|Waterfox|LibreWolf|Zen|Floorp|Mullvad|Tor)\b/i.test(ua) ? "" : "org.mozilla.firefox";
  if (/Chrom(e|ium)/.test(ua)) {
    if (!/\bChrome\/\d/.test(ua) || /\b(OPR|Opera|Vivaldi|YaBrowser|Brave|Arc|DuckDuckGo|Electron|HeadlessChrome|Chromium|SamsungBrowser|Whale|Sidekick)\b/.test(ua)) return "";
    const said = brands.map((b) => b.trim().toLowerCase()).filter(Boolean);
    return !said.length || said.includes("google chrome") ? "com.google.Chrome" : "";
  }
  // DuckDuckGo for Mac and Orion send Safari's user agent with a word of their own after it.
  if (/\b(Ddg|DuckDuckGo|Orion|Kagi)\b/i.test(ua)) return "";
  if (/\bVersion\/\d/.test(ua) && /\bSafari\/\d/.test(ua)) return "com.apple.Safari";
  return "";
}

/**
 * Whether `id` is an app of the browser family `browser` names
 * (consoleBrowser's answer): the family's own id, that id with a word
 * after it (`com.google.Chrome.canary`), or one of its kin.
 */
export function isBrowser(browser: string | null | undefined, id: string): boolean {
  if (!browser || !id) return false;
  const family = browser.toLowerCase();
  const app = id.toLowerCase();
  if (app === family || app.startsWith(family + ".")) return true;
  const kin = KIN[Object.keys(KIN).find((k) => same(k, browser)) ?? ""] ?? [];
  return kin.some((k) => same(k, id));
}

/**
 * The name of the console's browser; "" when it cannot be told or when it
 * could be one of several. With exactly one app of the family on this Mac
 * it is that app, by the name the Mac lists. With none listed it is the
 * family's usual name. With two or more (Chrome and Chrome Canary) no name
 * is given: the console cannot tell which of them it is open in.
 */
export function browserName(apps: readonly ComputerApp[], browser: string | null | undefined): string {
  if (!browser) return "";
  const family = apps.filter((a) => isBrowser(browser, a.id));
  if (family.length > 1) return "";
  // The name this Mac lists for it; the name everybody uses when the Mac lists none or shows the app by its id.
  const app = family[0];
  if (app && !app.several && !same(nameOf(app), app.id)) return nameOf(app);
  return BROWSERS[Object.keys(BROWSERS).find((k) => same(k, browser)) ?? ""] || "";
}

/**
 * What an app's chip or row says when it is of the console's browser
 * family; "" for any other app. Sure when it is the only such app this Mac
 * lists, "may be" when there are several.
 */
export function browserMark(apps: readonly ComputerApp[], browser: string | null | undefined, id: string): string {
  if (!isBrowser(browser, id)) return "";
  const others = apps.filter((a) => isBrowser(browser, a.id) && !same(a.id, id)).length;
  return others ? OWN_BROWSER_MAYBE : OWN_BROWSER;
}

/** The standing caution over the apps, naming the browser when it is known. */
export function cautionLine(apps: readonly ComputerApp[], browser: string | null | undefined): string {
  const name = browserName(apps, browser);
  return name ? CAUTION + " This console is open in " + name + "." : CAUTION;
}

// ----- the app picker ---------------------------------------------------------------

/** Whether `text` has the shape of a bundle id: reverse-DNS words of ASCII letters, digits, `-` and `_`, at least two, at most 155 characters. */
export function bundleIdShaped(text: string | null | undefined): boolean {
  const id = text ?? "";
  const parts = id.split(".");
  return parts.length >= 2 && id.length <= 155 && parts.every((p) => /^[A-Za-z0-9_-]+$/.test(p));
}

/** The search text as a bundle id to add by hand; "" when it is not one. */
export function typedId(query: string | null | undefined): string {
  const id = (query || "").trim();
  return bundleIdShaped(id) ? id : "";
}

const wordsOf = (query: string | null | undefined) => (query || "").toLowerCase().split(/\s+/).filter(Boolean);

/**
 * How well an app answers a search, lower first; -1 when it does not. Every
 * word of the search has to be in the app's name or in its bundle id,
 * whatever the case; an empty search takes every app. A name that starts
 * with the search comes first, then one with a word that does, then a name
 * that holds it, then a match in the id alone.
 */
export function searchRank(app: Pick<ComputerApp, "id" | "name" | "refused">, query: string | null | undefined): number {
  const words = wordsOf(query);
  if (!words.length) return 0;
  const name = (app.name || "").toLowerCase();
  const id = app.id.toLowerCase();
  const known = (app.refused || "").toLowerCase();
  if (!words.every((w) => name.includes(w) || id.includes(w) || known.includes(w))) return -1;
  const first = words[0];
  if (name.startsWith(first)) return 0;
  if (name.split(/[^a-z0-9]+/).some((w) => w.startsWith(first))) return 1;
  if (words.every((w) => name.includes(w))) return 2;
  return 3;
}

/** One line of the app picker. */
export interface PickerRow {
  id: string;
  /** The main line: the name, or the id when no name is known or trusted. */
  name: string;
  /** The id to show on the main line too, because another listed app has this name; "" otherwise. */
  twin: string;
  /** Said small beside the id: not installed, not found, or why it is shown by its id; "". */
  note: string;
  /** Why it can never be picked; "" for one that can. */
  reason: string;
  /** This is the browser the console is open in; "". */
  warning: string;
  /** The picture's path (iconPath); "" for the plain glyph. */
  icon: string;
  running: boolean;
  /** Picked for the project as the picker stands now. */
  checked: boolean;
  /** Listed to say why, not to be picked. */
  disabled: boolean;
  /** The row that offers the search text itself, for an app this Mac does not list: "Use com.example.app". */
  typed: boolean;
}

/** The small line under a picker row's name: the id, unless the main line already shows it, and what there is to say of the app. */
export function pickerSub(row: Pick<PickerRow, "id" | "name" | "twin" | "note" | "typed">): { id: string; note: string } {
  const shown = row.typed || !!row.twin || same(row.name, row.id);
  return { id: shown ? "" : row.id, note: row.note };
}

export interface PickerGroup {
  key: "open" | "rest" | "never" | "typed";
  heading: string;
  rows: PickerRow[];
}

/**
 * What the picker lists for a search: the apps open now first, then the
 * rest, each by how well it matches and then by name. A never-allowed app
 * is listed only when the search finds it, last and disabled, with why. An
 * id picked by hand is listed under its own heading so it can be taken
 * back. When nothing matches and the search has the shape of a bundle id,
 * one row offers it as typed.
 */
export function pickerGroups(listedApps: readonly ComputerApp[], o: { query?: string; picked?: readonly string[]; browser?: string } = {}): PickerGroup[] {
  // An app whose id is not a bundle id cannot be on the list (renderAllow), so it is not offered.
  const apps = listedApps.filter((a) => bundleIdShaped(a.id));
  const picked = (o.picked ?? []).filter((id) => bundleIdShaped(id));
  const searching = wordsOf(o.query).length > 0;
  const has = (id: string) => picked.some((x) => same(x, id));
  const listed = (id: string) => apps.some((a) => same(a.id, id));
  // An id picked by hand: listed as the hub would list an app it cannot find.
  const all: ComputerApp[] = [...apps];
  for (const id of picked) if (!all.some((a) => same(a.id, id))) all.push({ id, name: id, running: false, installed: false, refused: "" });
  const rows = all
    .map((app) => {
      const face = appFace(all, app.id, o.browser);
      const reason = refusedReason(app);
      const checked = has(app.id);
      const row: PickerRow = { id: app.id, name: face.name, twin: face.twin, note: listed(app.id) ? face.note : NOT_FOUND, reason, warning: face.warning, icon: face.icon, running: !!app.running, checked, disabled: !!reason && !checked, typed: false };
      return { row, rank: searchRank(app, o.query) };
    })
    .filter((x) => x.rank >= 0)
    .sort((a, b) => a.rank - b.rank || byName(a.row, b.row))
    .map((x) => x.row);
  // A never-allowed app that is ticked all the same (an older list) stays where it can be unticked.
  const never = rows.filter((r) => r.reason && !r.checked);
  const may = rows.filter((r) => listed(r.id) && (!r.reason || r.checked));
  const open = may.filter((r) => r.running);
  const rest = may.filter((r) => !r.running);
  const hand = rows.filter((r) => !listed(r.id));
  // The search text itself, when it is a bundle id no listed or picked app has. Also beside apps that
  // match it in part, once it is three words long (com.google.Chrome while only Chrome Canary is
  // listed); a shorter one that finds apps (com.apple) is a search, not an id. Whether the store
  // takes it is the store's to say: a never-allowed id is refused on Save, with why.
  const typed = typedId(o.query);
  const found = open.length + rest.length + hand.length + (searching ? never.length : 0);
  if (typed && !all.some((a) => same(a.id, typed)) && (!found || typed.split(".").length >= 3))
    hand.push({ id: typed, name: "Use " + typed, twin: "", note: NOT_FOUND, reason: "", warning: browserMark(all, o.browser, typed), icon: "", running: false, checked: false, disabled: false, typed: true });
  const groups: PickerGroup[] = [];
  if (open.length) groups.push({ key: "open", heading: "Open now", rows: open });
  if (rest.length) groups.push({ key: "rest", heading: open.length ? "Other apps" : "Apps on this Mac", rows: rest });
  if (hand.length) groups.push({ key: "typed", heading: "Typed by hand", rows: hand });
  if (searching && never.length) groups.push({ key: "never", heading: "Never allowed", rows: never });
  return groups;
}

/** `id` picked or taken back, in the order picked; a never-allowed app is not picked, nor is anything that is not a bundle id. */
export function togglePick(picked: readonly string[], apps: readonly ComputerApp[], id: string): string[] {
  if (picked.some((x) => same(x, id))) return picked.filter((x) => !same(x, id));
  if (!bundleIdShaped(id) || findApp(apps, id)?.refused) return picked.slice();
  return [...picked, id];
}

/**
 * The picker's choice written into the draft: `project` gets exactly
 * `picked`, the apps it had first and in their order, the new ones after
 * them in the order picked. A project that was not listed is added at the
 * end once it has an app, and not for none; one that was listed stays, also
 * with none, until saved.
 */
export function applyPicks(entries: readonly AllowEntry[], project: string, picked: readonly string[]): AllowEntry[] {
  if (!projectSlugShaped(project)) return entries.slice();
  const ids: string[] = [];
  for (const id of picked) if (bundleIdShaped(id) && !ids.some((x) => same(x, id))) ids.push(id);
  const old = entries.find((e) => e.project === project);
  if (!old) return ids.length ? [...entries, { project, apps: ids }] : entries.slice();
  const kept = old.apps.filter((a) => ids.some((x) => same(x, a)));
  const added = ids.filter((id) => !old.apps.some((a) => same(a, id)));
  return entries.map((e) => (e.project === project ? { ...e, apps: [...kept, ...added] } : e));
}

/**
 * Whether Enter may tick the highlighted row. The list highlights its
 * first row as soon as the picker opens, before the owner chose anything
 * and before a screen reader is told which row it is; an Enter then (the
 * one that opened the picker, held a moment too long) would tick an app
 * nobody chose. So Enter counts only once the owner has `aimed`: typed in
 * the search, moved with an arrow key, or pointed at a row.
 */
export function enterTicks(aimed: boolean): boolean {
  return aimed;
}
/** The keys that move the highlight in the picker's list (cmdk): after one of them, the highlighted row is the owner's choice. */
export function aimsWith(key: string, ctrl = false): boolean {
  return key === "ArrowDown" || key === "ArrowUp" || key === "Home" || key === "End" || (ctrl && (key === "n" || key === "p" || key === "j" || key === "k"));
}

/** Under the picker's list: how many apps the project has as it stands. */
export function pickedLine(count: number): string {
  return count === 1 ? "1 app picked" : count > 1 ? count + " apps picked" : "No app picked";
}

/** The picker's empty list: nothing matches, or there is nothing to list. */
export function pickerEmpty(query: string | null | undefined): { title: string; hint: string } {
  const q = (query || "").trim();
  return {
    title: q ? "No app matches “" + q + "”" : "Hive found no apps on this Mac",
    hint: "To add an app that is not listed, type its bundle id, such as com.example.app.",
  };
}

// ----- what saving changes -------------------------------------------------------------

/** What saving changes for one project. */
export interface AllowChange {
  project: string;
  /** "add Notes and Mail; remove Safari.", "agents may use Safari.", "no computer use any more." */
  text: string;
}

const list = (words: string[]) => (words.length < 2 ? words.join("") : words.slice(0, -1).join(", ") + " and " + words[words.length - 1]);

/** What saving changes, one plain line per project, for the confirm dialog. */
export function allowChanges(before: readonly AllowEntry[], after: readonly AllowEntry[], apps: readonly ComputerApp[]): AllowChange[] {
  const names = (ids: string[]) => list(ids.map((id) => appLabel(apps, id)));
  const kept = after.filter((e) => e.apps.length);
  const lines: AllowChange[] = [];
  for (const e of kept) {
    const old = before.find((b) => b.project === e.project);
    if (!old) {
      lines.push({ project: e.project, text: "agents may use " + names(e.apps) + "." });
      continue;
    }
    const added = e.apps.filter((a) => !old.apps.some((x) => same(x, a)));
    const removed = old.apps.filter((a) => !e.apps.some((x) => same(x, a)));
    const parts = [added.length ? "add " + names(added) : "", removed.length ? "remove " + names(removed) : ""].filter(Boolean);
    if (parts.length) lines.push({ project: e.project, text: parts.join("; ") + "." });
  }
  for (const b of before) if (!kept.some((e) => e.project === b.project)) lines.push({ project: b.project, text: "no computer use any more." });
  return lines;
}

/**
 * How many apps a save adds and takes away, over all projects. The order
 * of the apps and of the projects is not counted: it changes nothing an
 * agent may do. 0 means there is nothing to save.
 */
export function unsavedCount(before: readonly AllowEntry[], after: readonly AllowEntry[]): number {
  let n = 0;
  const projects = new Set([...before, ...after].map((e) => e.project));
  for (const project of projects) {
    const old = before.find((e) => e.project === project)?.apps ?? [];
    const now = after.find((e) => e.project === project)?.apps ?? [];
    n += now.filter((a) => !old.some((x) => same(x, a))).length + old.filter((a) => !now.some((x) => same(x, a))).length;
  }
  return n;
}

/**
 * Whether the draft says what is saved: the same apps for the same
 * projects, and no project waiting for its apps. The card then shows the
 * saved list again, in its own order (an app taken out and ticked again
 * would otherwise sit at the end with nothing to save).
 */
export function sameAsSaved(saved: readonly AllowEntry[], entries: readonly AllowEntry[]): boolean {
  return unsavedCount(saved, entries) === 0 && entries.every((e) => e.apps.length > 0);
}

/** The owner's unsaved changes: the list as they made it, and the saved value they made it over. */
export interface AllowDraft {
  base: string;
  entries: AllowEntry[];
}

/**
 * What became of a draft now that `saved` is the saved list. It stands
 * while the saved list is the one it was made over. Once that is another
 * list the draft is over, for good (`forget`): it does not come back when
 * the list later returns to the old value. `lost` says whether anything of
 * the owner's went with it. Nothing did when the saved list now is what
 * the draft asked for, which is how the owner's own save lands; otherwise
 * somebody changed the list somewhere else, and the card says so.
 */
export function draftNow(draft: AllowDraft | null | undefined, saved: readonly AllowEntry[]): { entries: AllowEntry[] | null; forget: boolean; lost: boolean } {
  if (!draft) return { entries: null, forget: false, lost: false };
  if (draft.base === renderAllow(saved)) return { entries: draft.entries, forget: false, lost: false };
  return { entries: null, forget: true, lost: unsavedCount(saved, draft.entries) > 0 };
}
/** Said in the block after a draft was dropped, until the owner's next change. */
export const DRAFT_DROPPED = "This list was changed somewhere else. Your changes that were not saved are gone; the list below is what is saved now.";

/** Beside Save while the draft differs from what is saved; "" when it does not. */
export function unsavedLine(count: number): string {
  return count === 1 ? "1 change not saved" : count > 1 ? count + " changes not saved" : "";
}

/** Why the console's own browser should not be picked, naming it; "" when the browser cannot be told. */
export function browserWarning(apps: readonly ComputerApp[], browser: string | null | undefined): string {
  if (!browser) return "";
  const name = browserName(apps, browser);
  const head = name ? name + " is the browser this console is open in." : "A browser you picked may be the one this console is open in.";
  return head + " An agent that can click in the console can approve its own actions.";
}

/** In the confirm dialog when this save lets agents into the console's own browser; "" otherwise. */
export function saveWarning(before: readonly AllowEntry[], after: readonly AllowEntry[], apps: readonly ComputerApp[], browser: string | null | undefined): string {
  if (!browser) return "";
  const had = (project: string) => before.find((e) => e.project === project)?.apps.some((a) => isBrowser(browser, a));
  if (!after.some((e) => e.apps.some((a) => isBrowser(browser, a)) && !had(e.project))) return "";
  return browserWarning(apps, browser);
}

/**
 * What the store answered when it refused the list (400), as the confirm
 * dialog says it: its own sentence without the setting's name in front. It
 * names the app and why (a never-allowed app, a wildcard, not a bundle
 * id). "" for any other failure, which the console says as it always does.
 */
export function saveRefusal(status: number | null | undefined, error: string | null | undefined): string {
  let text = (error || "").trim();
  if (status !== 400 || !text) return "";
  for (const head of [ALLOW_SETTING + ": ", ALLOW_SETTING + " "]) if (text.startsWith(head)) text = text.slice(head.length).trim();
  text = capital(text);
  return /[.!?]$/.test(text) ? text : text + ".";
}
export const REFUSED_TITLE = "Hive did not save this list.";
export const REFUSED_FIX = "Take that app out of the list, then save again.";

// ----- the words ---------------------------------------------------------------

export const INTRO = "An agent in one of your sessions can see and control the apps you pick, with the mouse and keyboard. Every action is shown in the session and recorded, and a window of the helper asks you once per session.";
export const UNSUPPORTED = "Computer use needs macOS. This machine is not a Mac, so there is nothing to set up here.";
export const CAUTION = "Do not pick the browser this console is open in. An agent that can click in the console can approve its own actions.";
export const APPS_HINT = "Picked for each project: an agent sees and controls these apps and nothing else on the screen. A project that is not listed gets no computer use.";
/** With no project listed: the one sentence over the one button. */
export const NO_PROJECTS = "No project has apps yet: add one, then pick the apps agents may use in it.";
/** Under a list that holds apps while the mode is Off: picking is not switching on. */
export const OFF_APPS = "Computer use is Off, so agents cannot use these apps yet. Switch it on above when you are ready.";
/** With every project taken off a saved list, before it is saved. */
export const NO_PROJECTS_LEFT = "No project is listed any more. Once you save, agents can use no app on this Mac.";
/** With no project in Hive at all. */
export const NO_PROJECTS_YET = "Hive has no project yet. Add one first, then pick its apps here.";
/** The same for a console that may not change settings. */
export const NO_PROJECTS_READ = "No project has apps yet, so agents cannot use any app on this Mac.";
/** In a project left without apps. */
export const NO_APPS = "No app picked. Agents get no computer use in this project, and saving leaves it out of the list.";
export const HELPER_APP = "Hive Computer Use";

export const MODES: { value: ComputerMode; label: string }[] = [
  { value: "off", label: "Off" },
  { value: "ask", label: "Ask every time" },
  { value: "on", label: "On" },
];

/** The mode the card shows for whatever the hub sent: anything unknown is Off. */
export function modeOf(mode: string | null | undefined): ComputerMode {
  return mode === "ask" || mode === "on" ? mode : "off";
}

export function modeLabel(mode: string | null | undefined): string {
  return MODES.find((m) => m.value === modeOf(mode))!.label;
}

/** The line under the mode switch: what the chosen mode does. */
export function modeNote(mode: string | null | undefined): string {
  switch (modeOf(mode)) {
    case "ask":
      return "Every action waits for your OK, also in a session set to Auto.";
    case "on":
      return "Actions inside the apps you picked run without asking.";
    default:
      return "Agents cannot see or control anything on this Mac.";
  }
}

export type Tone = "ok" | "warn" | "bad" | "neutral";

export interface HelperView {
  tone: Tone;
  /** The short state: Ready, Not set up... */
  status: string;
  /** The sentence under it. */
  detail: string;
  /** The button that POSTs computer/setup; "" for none. */
  action: "" | "Set up" | "Set up again";
  /** A command to show as copyable text; "" for none. */
  command: string;
}

export const SETTING_UP = "Setting up… this takes about ten seconds.";

/** What the Helper block says for each `helper.state`. */
export function helperView(helper: { state: string; detail?: string } | null | undefined): HelperView {
  const detail = (helper?.detail || "").trim();
  switch (helper?.state) {
    case "ready":
      return { tone: "ok", status: "Ready", detail: "The helper is set up on this Mac.", action: "", command: "" };
    case "differs":
      // The hub says `differs` for an older Hive's helper, for one a newer
      // Xcode built, and for a program that is not Hive's build at all.
      return { tone: "warn", status: "Not the helper this Hive builds", detail: "What is installed differs from what this Hive builds: another version of Hive or of Xcode built it, or the program was changed. Hive does not start it. Set it up again; macOS then asks for the two permissions once more.", action: "Set up again", command: "" };
    case "no_toolchain":
      return { tone: "warn", status: "Needs Xcode's command line tools", detail: "Hive builds the helper on this Mac, and that needs Xcode's command line tools. Run this in Terminal, wait for the install to finish, then check again.", action: "", command: "xcode-select --install" };
    case "failed":
      return { tone: "bad", status: "Setting up failed", detail: detail || "Hive could not build the helper.", action: "Set up again", command: "" };
    default:
      return { tone: "neutral", status: "Not set up", detail: "A small program Hive builds on this Mac. It holds the two macOS permissions, so they belong to it and not to Hive.", action: "Set up", command: "" };
  }
}

export const GRANTS: { what: GrantKind; title: string; purpose: string }[] = [
  { what: "screen", title: "Screen Recording", purpose: "to see" },
  { what: "accessibility", title: "Accessibility", purpose: "to click and type" },
];

export interface GrantView {
  tone: Tone;
  /** Granted, Not granted or Not checked. */
  status: string;
  /** Why it was not checked; "" otherwise. */
  note: string;
  /** Whether the row offers Ask macOS. */
  canAsk: boolean;
}

export const NOT_CHECKED = "Checked once the helper is set up and the mode is not Off.";
export const NOT_CHECKED_YET = "Not checked since Hive started. Press Check again.";
export const CHECKING = "Checking… the first check after Hive starts can take up to 20 seconds.";
export const ASK_NOTE = "macOS shows its own question and opens its settings, where you switch on “" + HELPER_APP + "”. Then come back and press Check again. Grant it only right after you pressed Ask macOS here.";

/** What a permission row says: true is Granted, false Not granted (with Ask macOS), null Not checked (with why). */
export function grantView(granted: boolean | null | undefined, why: string = NOT_CHECKED): GrantView {
  if (granted === true) return { tone: "ok", status: "Granted", note: "", canAsk: false };
  if (granted === false) return { tone: "warn", status: "Not granted", note: "", canAsk: true };
  return { tone: "neutral", status: "Not checked", note: why, canAsk: false };
}

type Checkable = Pick<ComputerPayload, "supported" | "mode" | "helper"> & Partial<Pick<ComputerPayload, "grants" | "checked_at">>;

/** Whether a check can see anything: Hive starts the helper only while it is this build's and the mode is not Off. */
export function canCheck(d: Checkable | null | undefined): boolean {
  return !!d && d.supported && modeOf(d.mode) !== "off" && d.helper?.state === "ready";
}

/**
 * Whether the card asks once on its own: reading the card starts nothing
 * (GET computer answers from memory), so a hub that has not checked since
 * it started says `checked_at: null`, and the card then sends one check.
 */
export function needsFirstCheck(d: Checkable | null | undefined): boolean {
  return canCheck(d) && !d?.checked_at;
}

/**
 * One permission row for the state the hub sent. While a check runs an
 * unknown row says so and a known one stays. The hub sends what it saw
 * only while the mode is not Off; should a grant come under Off all the
 * same it is shown without Ask macOS, which is offered only when Hive may
 * start the helper.
 */
export function grantRow(d: Checkable | null | undefined, what: GrantKind, checking = false, failed = false): GrantView {
  const granted = d?.grants?.[what];
  if (granted !== true && granted !== false) {
    if (checking) return { tone: "neutral", status: "Checking…", note: "", canAsk: false };
    // A check that just failed is told once, under the rows, with what to do.
    return grantView(null, !canCheck(d) ? NOT_CHECKED : failed ? "" : NOT_CHECKED_YET);
  }
  const v = grantView(granted);
  return { ...v, canAsk: v.canAsk && canCheck(d) };
}

/** Beside Check again: when the helper was last asked; `ago` is the console's relative time ("5 minutes ago"). "" when it never was. */
export function checkedLine(checkedAt: string | null | undefined, ago: string): string {
  return checkedAt && ago ? "Last checked " + ago : "";
}

/**
 * Under the apps when Hive knows no app of this Mac to pick from: why. The
 * hub lists every installed app whatever the mode and the helper, and then
 * there is nothing to say. It also lists the apps already allowed, by their
 * bundle id, so the test is whether it saw this Mac's apps (installed, or
 * open at a check), not whether the list is empty.
 */
export function appsNote(d: (Checkable & { apps?: readonly ComputerApp[] }) | null | undefined, checking = false): string {
  if (d?.checked_at || d?.apps?.some((a) => a.running || a.installed)) return "";
  if (checking) return "Looking for the apps open on this Mac…";
  return canCheck(d) ? "The apps open on this Mac are listed after a check. Press Check again." : "The apps open on this Mac are listed once the helper is set up and the mode is not Off.";
}

/**
 * Why a check saw nothing: the hub answers a check it could not make with
 * the helper as `failed` and the reason in `detail`, though the helper was
 * built. "" when the check went through, or when the helper was not ready
 * before (then `failed` is the helper's own state, said in its block).
 */
export function checkFailure(before: Pick<ComputerPayload, "helper"> | null | undefined, after: Pick<ComputerPayload, "helper"> | null | undefined): string {
  if (before?.helper?.state !== "ready" || after?.helper?.state !== "failed") return "";
  return (after.helper.detail || "").trim() || "The helper did not start.";
}

const troubleLine = (lead: string, why: string | null | undefined, then: string): string => {
  const t = (why ?? "").trim();
  return t ? lead + t + (/[.!?…]$/.test(t) ? "" : ".") + " " + then : "";
};

/** The line under the permission rows when a check did not go through: what happened, as one sentence, and what to do. "" without a reason. */
export function checkFailedLine(why: string | null | undefined): string {
  return troubleLine("Hive couldn't check the permissions: ", why, "Press Check again.");
}

/** The same for Ask macOS, when the helper could not be started to ask. */
export function askFailedLine(why: string | null | undefined): string {
  return troubleLine("Hive couldn't ask macOS: ", why, "Press Ask macOS again.");
}

// ----- what the permissions mean, and how to take them away ---------------------

export const PERMISSIONS_NOTE =
  "macOS gives these two permissions to the helper on this Mac, not to one session. Hive's rules stop an agent's mistakes. They do not stop an agent that sets out to break the helper from its own shell. To take the permissions away, remove " +
  HELPER_APP +
  " from Screen Recording and from Accessibility in System Settings, Privacy & Security.";
export const OFF_NOTE = "Off stops Hive from using the helper; the two macOS permissions stay granted until you remove them.";

/**
 * The standing caution of the permissions block: shown once there is a
 * helper that can hold the permissions, also while the mode is Off (Off
 * takes none away, and says so first). "" when there is nothing to say:
 * not a Mac, or no helper yet.
 */
export function permissionsNote(d: Pick<ComputerPayload, "supported" | "mode" | "helper"> | null | undefined): string {
  if (!d || !d.supported || !d.helper || d.helper.state === "missing") return "";
  return modeOf(d.mode) === "off" ? OFF_NOTE + " " + PERMISSIONS_NOTE : PERMISSIONS_NOTE;
}

// ----- the console opened at the team's address ---------------------------------

/** GET computer answers 403 there: computer use is set up and answered on the Mac that runs Hive. */
export const REMOTE = {
  title: "Computer use is set up on the Mac that runs Hive",
  body: "This console is open at your team's address, which does not reach that Mac's screen. Open the console on the Mac itself to set up computer use, change it or see what it is set to.",
};

/** Whether a failed read of the card is that refusal, and not Hive being out of reach. */
export function isRemote(status: number | null | undefined): boolean {
  return status === 403;
}

/** Whether the owner's search words bring the card up. */
export const COMPUTER_WORDS = "computer use screen mouse keyboard click type screenshot desktop apps app helper permission permissions screen recording accessibility macos mac control safari";
