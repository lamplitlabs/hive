// Settings -> Computer use: the pure half of the card (spec: docs/design/
// computer-use.md 5.1). What GET /api/v1/computer sends, the allowlist
// setting read and written (owner.computer_use.allow, "project=a|b,
// other=c"), adding and removing apps and projects, what the app picker
// lists and how its search matches, which browser this console is open in,
// what a save changes, the three steps of setting up on this Mac (the
// helper and the two macOS permissions), what one press of Set up does next,
// and the words each state gets. No React and no "@/" imports, so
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
  /** What macOS grants the helper, as the last check saw it, whatever the mode; null: not checked since Hive started, or the helper is not ready. */
  grants: { screen: boolean | null; accessibility: boolean | null };
  /**
   * What macOS grants `hive` itself, read at the same checks (never by GET).
   * true is a problem: every agent's shell then has that permission, around
   * the rules of this card. null: not checked. `name` is what to call the
   * program ("hive", or the app the hub was started from) and `program` its
   * path; both "" while nothing was checked. Absent from an older hub.
   */
  hive?: { screen: boolean | null; accessibility: boolean | null; name?: string; program?: string } | null;
  /**
   * Only in the answer of POST computer/request: what the hub did before
   * the helper asked. `cleared` true: macOS's old entry for the helper was
   * removed first (or the permission was held already and nothing was
   * asked). false, with `why`: it could not be removed and macOS was asked
   * all the same, so the switch may not stay on (unclearedLine).
   */
  asked?: { what: GrantKind | string; cleared: boolean; why?: string } | null;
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

export type Tone = "ok" | "warn" | "bad" | "neutral" | "info";

// ----- setting up on this Mac: the helper and the two permissions -----------------

export const SETUP_TITLE = "Set up on this Mac";
/** Why there is a helper, said once. */
export const SETUP_HINT = "macOS gives the two permissions to a small helper, “" + HELPER_APP + "”, and not to hive, so no agent's shell has them.";

export const GRANTS: { what: GrantKind; title: string; purpose: string }[] = [
  { what: "screen", title: "Screen Recording", purpose: "to see" },
  { what: "accessibility", title: "Accessibility", purpose: "to click and type" },
];

/** The list in System Settings, Privacy & Security, that holds each permission, as macOS names it. */
export const PANES: Record<GrantKind, string> = { screen: "Screen & System Audio Recording", accessibility: "Accessibility" };

const grantTitle = (what: GrantKind) => GRANTS.find((g) => g.what === what)!.title;

type Checkable = Pick<ComputerPayload, "supported" | "mode" | "helper"> & Partial<Pick<ComputerPayload, "grants" | "checked_at">>;

/** Whether a check can see anything: Hive starts the helper only while it is this build's. The mode does not matter; a check is the owner's press. */
export function canCheck(d: Checkable | null | undefined): boolean {
  return !!d && d.supported && d.helper?.state === "ready";
}

/**
 * Whether the card asks once on its own: reading the card starts nothing
 * (GET computer answers from memory), so a hub that has not checked since
 * it started says `checked_at: null`, and the card then sends one check.
 * Not while the mode is Off: then nothing starts until the owner presses.
 */
export function needsFirstCheck(d: Checkable | null | undefined): boolean {
  return canCheck(d) && modeOf(d?.mode) !== "off" && !d?.checked_at;
}

/** What the card is doing on the Mac right now, and for which permission. */
export interface SetupNow {
  doing: "" | "building" | "checking" | "asking" | "waiting";
  what: GrantKind | null;
}
export const IDLE: SetupNow = { doing: "", what: null };

export type StepKey = "helper" | GrantKind;

export interface SetupStep {
  key: StepKey;
  title: string;
  /** What the permission is for: "to see". "" for the helper. */
  purpose: string;
  /** done: nothing left; now: being worked on; todo: the press does it; unknown: not checked; stuck: the press alone does not help, or did not. */
  state: "done" | "now" | "todo" | "unknown" | "stuck";
  tone: Tone;
  /** The short state: Done, To do, Not checked, Waiting for you... */
  status: string;
  /** A sentence under the line, where the state needs one; "" otherwise. */
  note: string;
  /** A command to show as copyable text; "" for none. */
  command: string;
}

const DONE = { state: "done", tone: "ok", status: "Done", note: "", command: "" } as const;
const TODO = { state: "todo", tone: "neutral", status: "To do", note: "", command: "" } as const;

function helperStep(helper: { state: string; detail?: string } | null | undefined, now: SetupNow): SetupStep {
  const line = { key: "helper", title: "Helper", purpose: "" } as const;
  if (helper?.state === "ready") return { ...line, ...DONE };
  if (now.doing === "building") return { ...line, state: "now", tone: "info", status: "Building…", note: "", command: "" };
  switch (helper?.state) {
    case "differs":
      // The hub says `differs` for an older Hive's helper, for one a newer
      // Xcode built, and for a program that is not Hive's build at all.
      return { ...line, state: "stuck", tone: "warn", status: "Needs a new build", note: "Hive was updated and builds a new helper. macOS gives its permissions to the exact program, so set it up again.", command: "" };
    case "no_toolchain":
      return { ...line, state: "stuck", tone: "warn", status: "Needs Xcode's command line tools", note: "Hive builds the helper on this Mac. Run this in Terminal, wait for the install to finish, then press Set up.", command: "xcode-select --install" };
    case "failed":
      // Why is told once, under the three lines (buildTrouble).
      return { ...line, state: "stuck", tone: "bad", status: "Failed", note: "", command: "" };
    default:
      return { ...line, ...TODO };
  }
}

/**
 * The three lines of the set-up block: the helper, then the two
 * permissions, each with what is left of it. A permission is not known
 * before there is a helper to hold it, so it is still to do; with a helper
 * and no check it is Not checked. The line being worked on says what is
 * happening to it.
 */
export function setupSteps(d: Checkable | null | undefined, now: SetupNow = IDLE): SetupStep[] {
  const ready = d?.helper?.state === "ready";
  return [
    helperStep(d?.helper, now),
    ...GRANTS.map((g): SetupStep => {
      const line = { key: g.what, title: g.title, purpose: g.purpose };
      const granted = ready ? d?.grants?.[g.what] : false;
      if (granted === true) return { ...line, ...DONE };
      if (now.what === g.what && now.doing === "asking") return { ...line, state: "now", tone: "info", status: "Asking macOS…", note: "", command: "" };
      if (now.what === g.what && now.doing === "waiting") return { ...line, state: "now", tone: "info", status: "Waiting for you", note: "", command: "" };
      if (granted !== false)
        return now.doing === "checking" ? { ...line, state: "now", tone: "info", status: "Checking…", note: "", command: "" } : { ...line, state: "unknown", tone: "neutral", status: "Not checked", note: "", command: "" };
      return { ...line, ...TODO };
    }),
  ];
}

/** Whether nothing is left to set up: the helper is this build's and macOS grants it both permissions. The block then shrinks to one line. */
export function setupDone(d: Checkable | null | undefined): boolean {
  return canCheck(d) && GRANTS.every((g) => d?.grants?.[g.what] === true);
}

/**
 * The one button of the block: Set up with nothing done, Set up again for
 * a helper that differs or failed, Continue with the helper there and a
 * permission missing. "" when there is nothing to press it for: all done,
 * not a Mac, or the permissions not checked yet (then Check is the button).
 */
export function setupButton(d: Checkable | null | undefined): "" | "Set up" | "Continue" | "Set up again" {
  if (!d || !d.supported) return "";
  const state = d.helper?.state;
  if (state === "differs" || state === "failed") return "Set up again";
  if (state !== "ready") return "Set up";
  return GRANTS.some((g) => d.grants?.[g.what] === false) ? "Continue" : "";
}

/**
 * Whether the button can be pressed: at rest, and while the card waits for
 * the owner in System Settings. Pressed then, the wait ends and the press
 * starts over: it looks first and asks macOS again only for what is still
 * off (what the owner does after removing an old entry by hand). Not while
 * a write is on its way.
 */
export function canPress(now: SetupNow): boolean {
  return now.doing === "" || now.doing === "waiting";
}

/** How long the card must have been waiting before the button starts the press over: the second click of a double-click must not ask macOS twice. */
export const PRESS_AGAIN_MS = 800;

/** Whether a press of the button while the card waits starts over: `since` is when the waiting began (0: not waiting). */
export function mayPressAgain(since: number, now: number): boolean {
  return since > 0 && now - since >= PRESS_AGAIN_MS;
}

/** What one press has already done, so each thing is done once. */
export interface SetupDone {
  /** POST computer/setup was sent. */
  built: boolean;
  /** POST computer/check was sent. */
  checked: boolean;
  /** The permissions macOS was asked for. */
  asked: GrantKind[];
}
export const NOTHING_DONE = (): SetupDone => ({ built: false, checked: false, asked: [] });

export type SetupMove =
  | { do: "setup" }
  | { do: "check" }
  | { do: "request"; what: GrantKind }
  /** macOS was asked: check again every WAIT_MS until the owner has switched it on. */
  | { do: "wait"; what: GrantKind }
  | { do: "done" }
  /** Nothing more this press can do; stopTrouble says why. */
  | { do: "stop" };

/** How long between two looks while the owner is in System Settings. */
export const WAIT_MS = 2000;
/** How long the card keeps looking for one permission. */
export const GIVE_UP_MS = 5 * 60 * 1000;
/** How many looks in a row may fail before the card stops waiting. */
export const MISSES = 3;

/**
 * What one press of the button does next, for the state the hub last
 * answered: build the helper when it is not this build's; look before
 * asking (asking makes macOS forget what it had, so a permission that is
 * already on is never asked for again); then Screen Recording and
 * Accessibility in turn, each asked for once and waited for.
 */
export function setupMove(d: Checkable | null | undefined, done: SetupDone): SetupMove {
  if (!d || !d.supported) return { do: "stop" };
  if (d.helper?.state !== "ready") return done.built ? { do: "stop" } : { do: "setup" };
  for (const g of GRANTS) {
    const granted = d.grants?.[g.what];
    if (granted === true) continue;
    // Asked for: it is the owner's turn, whatever the hub knows of it meanwhile.
    if (done.asked.includes(g.what)) return { do: "wait", what: g.what };
    // Setting up checks too; a helper that was there before is looked at first.
    if (!done.checked && (granted !== false || !done.built)) return { do: "check" };
    return granted === false ? { do: "request", what: g.what } : { do: "stop" };
  }
  return { do: "done" };
}

export const CHECKING = "Checking… the first check after Hive starts can take up to 20 seconds.";

/** The one line under the three (role=status) while something runs on the Mac; "" at rest. */
export function setupLine(now: SetupNow): string {
  switch (now.doing) {
    case "building":
      return "Building the helper… this takes about fifteen seconds.";
    case "checking":
      return CHECKING;
    case "asking":
      return now.what ? "Asking macOS for " + grantTitle(now.what) + "…" : "";
    case "waiting":
      return "macOS is asking you. Switch on “" + HELPER_APP + "” in System Settings. This page sees it by itself.";
    default:
      return "";
  }
}

/** After GIVE_UP_MS of waiting: what was waited for, and what to press. */
export function gaveUpLine(what: GrantKind): string {
  return (
    grantTitle(what) +
    " is still off after five minutes, so Hive stopped looking. Press Continue when you are ready. If you did switch it on: select “" +
    HELPER_APP +
    "” in that list in System Settings, press the minus button, then press Continue."
  );
}

/** Beside Check: when the helper was last asked; `ago` is the console's relative time ("5 minutes ago"). "" when it never was. */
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
  return canCheck(d) ? "The apps open on this Mac are listed after a check. Press Check." : "The apps open on this Mac are listed once the helper is set up.";
}

/**
 * Why a check saw nothing: the hub answers a check it could not make with
 * the helper as `failed` and the reason in `detail`, though the helper was
 * built. "" when the check went through, or when the helper was not ready
 * before (then `failed` is the helper's own state, said on its line).
 */
export function checkFailure(before: Pick<ComputerPayload, "helper"> | null | undefined, after: Pick<ComputerPayload, "helper"> | null | undefined): string {
  if (before?.helper?.state !== "ready" || after?.helper?.state !== "failed") return "";
  return (after.helper.detail || "").trim() || "The helper did not start.";
}

const sentence = (text: string | null | undefined): string => {
  const t = (text ?? "").trim();
  return t ? t + (/[.!?…]$/.test(t) ? "" : ".") : "";
};

/** What went wrong in the block, said in the block (role=alert) until the next press. */
export interface SetupTrouble {
  /** What went wrong, as a sentence: "macOS was not asked." */
  title: string;
  why: string;
  /** What the owner does about it, by hand where Hive could not. */
  fix: string;
}

/** A write of the set-up that was refused or did not arrive: the hub's error, why and fix, each as a sentence. */
export function setupTrouble(e: { error?: string; why?: string; fix?: string } | null | undefined): SetupTrouble {
  return { title: sentence(e?.error) || "Hive couldn't finish setting up.", why: sentence(e?.why), fix: sentence(e?.fix) };
}

/** What the hub calls a request that never reached macOS (its 502). */
export const NOT_ASKED = "macOS was not asked";

/**
 * A check that did not go through: what happened as one sentence (the
 * reason is the helper's, in its own lower-case words), and what to press.
 * `d` is what the card shows, so the button named is the one that is there:
 * Continue while a permission is known to be off, Check otherwise.
 */
export function checkTrouble(why?: string | null, d?: Checkable | null): SetupTrouble {
  const t = sentence(why);
  return { title: t ? "Hive couldn't check the permissions: " + t : "Hive couldn't check the permissions.", why: "", fix: "Press " + (setupButton(d) || "Check") + " to try again." };
}

/** A helper that could not be built or started, in the hub's own words. null for every other state: a missing compiler has its own line. */
export function buildTrouble(d: Pick<ComputerPayload, "helper"> | null | undefined): SetupTrouble | null {
  if (d?.helper?.state !== "failed") return null;
  return { title: "Hive couldn't set up the helper.", why: sentence(d.helper.detail), fix: "Press Set up again to try once more." };
}

/** Why a press stopped (setupMove said stop): the build failed, or the helper is there and its permissions could not be read. null when the helper's own line says it. */
export function stopTrouble(d: Checkable | null | undefined): SetupTrouble | null {
  if (!d || !d.supported) return null;
  return d.helper?.state === "ready" ? checkTrouble(null, d) : buildTrouble(d);
}

// ----- one press of the button, from the first write to the last -------------------

/** What the walk needs from the page: the writes, the clock, and where to say what it is doing. */
export interface SetupIo {
  /** POST computer/setup, computer/check and computer/request; each answers the card's object or throws the hub's error. */
  setup(): Promise<ComputerPayload>;
  check(): Promise<ComputerPayload>;
  request(what: GrantKind): Promise<ComputerPayload>;
  /** Waits `ms`, or less when the owner comes back to the window. */
  sleep(ms: number): Promise<void>;
  /** The time, in milliseconds. */
  clock(): number;
  /** False once the card is gone from the page: nothing more is sent or said. */
  alive(): boolean;
  /** What is happening now, for the three lines and the line under them. */
  say(now: SetupNow): void;
  /** Something the owner should know while the press goes on (unclearedLine); it stays until the next press. */
  warn(line: string): void;
  /** A newer answer of the hub, for the card to show. */
  take(data: ComputerPayload): void;
}

export type SetupEnd =
  /** The helper is this build's and holds both permissions. */
  | { end: "done" }
  /** The press could not go on; `trouble` says why (null: the helper's own line does). */
  | { end: "stopped"; trouble: SetupTrouble | null }
  /** The owner did not switch `what` on within GIVE_UP_MS. */
  | { end: "gave_up"; what: GrantKind }
  /** The card went away. */
  | { end: "gone" };

/**
 * Under the waiting line when the hub could not remove macOS's old entry
 * for the helper before asking: the switch in System Settings may then
 * not stay on, and this is what to do about it by hand. "" when the entry
 * was cleared, or the answer says nothing of it.
 */
export function unclearedLine(asked: ComputerPayload["asked"]): string {
  if (!asked || asked.cleared !== false) return "";
  const why = (asked.why ?? "").trim().replace(/[.\s]+$/, "");
  return "Hive could not clear macOS's old entry for the helper" + (why ? " (" + why + ")" : "") + ". If the switch does not stay on: in System Settings select “" + HELPER_APP + "” in the list, press the minus button, then press Continue here.";
}

/** What a write threw, as the hub's error, why and fix (the console's ApiError carries the three). */
function told(e: unknown): { error: string; why: string; fix: string } {
  const o = (e ?? {}) as { message?: unknown; why?: unknown; fix?: unknown };
  const text = (v: unknown) => (typeof v === "string" ? v : "");
  return { error: text(o.message) || (typeof e === "string" ? e : ""), why: text(o.why), fix: text(o.fix) };
}

/**
 * One press of Set up, Continue or Set up again: the moves of setupMove in
 * order, one write at a time, each answer taken before the next. After
 * macOS was asked it looks every WAIT_MS (sooner when `sleep` is cut
 * short) until the permission is on, for GIVE_UP_MS at most, and then goes
 * on to the next one. A write the hub refuses stops the press with the
 * hub's words (macOS was not asked, and what to do by hand); a look that
 * fails is tried again, MISSES times in a row at most.
 */
export async function runSetup(start: ComputerPayload, io: SetupIo): Promise<SetupEnd> {
  const done = NOTHING_DONE();
  let cur = start;
  // When macOS was last asked, and how many looks in a row failed since.
  let since = 0;
  let misses = 0;
  let missed = "";
  const take = (data: ComputerPayload) => {
    cur = data;
    io.take(data);
  };
  try {
    for (;;) {
      if (!io.alive()) return { end: "gone" };
      const move = setupMove(cur, done);
      if (move.do === "done") return { end: "done" };
      if (move.do === "stop") return { end: "stopped", trouble: stopTrouble(cur) };
      if (move.do === "setup") {
        io.say({ doing: "building", what: null });
        done.built = true;
        // Another program from here on: what macOS was asked for the old one does not count.
        done.asked = [];
        const data = await io.setup();
        if (!io.alive()) return { end: "gone" };
        take(data);
        continue;
      }
      if (move.do === "check") {
        io.say({ doing: "checking", what: null });
        done.checked = true;
        const data = await io.check();
        if (!io.alive()) return { end: "gone" };
        // A check that could not start the helper says why in the helper's place, this once: said, not shown as the helper's state.
        const why = checkFailure(cur, data);
        if (why) return { end: "stopped", trouble: checkTrouble(why, cur) };
        take(data);
        continue;
      }
      if (move.do === "request") {
        io.say({ doing: "asking", what: move.what });
        done.asked.push(move.what);
        // A refusal (502, macOS was not asked) ends the press below, with the hub's why and what to do by hand.
        const data = await io.request(move.what);
        if (!io.alive()) return { end: "gone" };
        const why = checkFailure(cur, data);
        if (why) return { end: "stopped", trouble: setupTrouble({ error: NOT_ASKED + ": " + why }) };
        take(data);
        // macOS's old entry for the helper is still there: asked all the same, and said.
        const uncleared = unclearedLine(data.asked);
        if (uncleared) io.warn(uncleared);
        since = io.clock();
        misses = 0;
        continue;
      }
      io.say({ doing: "waiting", what: move.what });
      if (io.clock() - since >= GIVE_UP_MS) return { end: "gave_up", what: move.what };
      await io.sleep(WAIT_MS);
      if (!io.alive()) return { end: "gone" };
      try {
        const data = await io.check();
        if (!io.alive()) return { end: "gone" };
        missed = checkFailure(cur, data);
        if (!missed) take(data);
      } catch (e) {
        if (!io.alive()) return { end: "gone" };
        missed = told(e).error || "Hive did not answer";
      }
      misses = missed ? misses + 1 : 0;
      if (misses >= MISSES) return { end: "stopped", trouble: checkTrouble(missed, cur) };
    }
  } catch (e) {
    if (!io.alive()) return { end: "gone" };
    return { end: "stopped", trouble: setupTrouble(told(e)) };
  }
}

// ----- hive itself holding a permission ------------------------------------------

export interface HiveWarning {
  /** The permissions macOS grants the program itself. */
  kinds: GrantKind[];
  title: string;
  body: string;
  /** The program's path, shown small; "" when the hub sent none. */
  program: string;
}

const CAN: Record<GrantKind, string> = { screen: "see the screen", accessibility: "click and type" };

/**
 * The warning when macOS grants a permission to the program that runs the
 * agents (hive, or the app it was started from) and not only to the
 * helper: every agent's shell then has it, around the rules of this card.
 * null when it holds none, or nothing was checked.
 */
export function hiveWarning(d: Pick<ComputerPayload, "hive"> | null | undefined): HiveWarning | null {
  const h = d?.hive;
  const kinds = GRANTS.filter((g) => h?.[g.what] === true).map((g) => g.what);
  if (!h || !kinds.length) return null;
  const plain = (h.name || "").trim() || "hive";
  const own = plain.toLowerCase() === "hive";
  const name = "“" + plain + "”";
  return {
    kinds,
    title: name + " itself also has " + kinds.map(grantTitle).join(" and ") + " on this Mac.",
    body:
      // hive itself is what runs every agent; another program (a terminal) is what this console was started from.
      (own ? "Hive's agents run under it, so every agent's shell can " : "This console was started from it, so the shell of every agent in your sessions can ") +
      kinds.map((k) => CAN[k]).join(", and ") +
      " without the rules of this card. Switch " +
      name +
      " off in System Settings, Privacy & Security, under " +
      kinds.map((k) => PANES[k]).join(" and under ") +
      ". Nothing in Hive needs it.",
    program: (h.program || "").trim(),
  };
}

/**
 * What the card shows: the last read of GET computer, or what a write
 * answered when that is newer. The hub reads hive's own grants on the
 * owner's press only; should a read of the same check know nothing of
 * them, what the write saw stands, so the warning does not go away by
 * itself a moment after it came.
 */
export function cardState(read: ComputerPayload | undefined, readAt: number, answered: { data: ComputerPayload; at: number } | null): ComputerPayload | undefined {
  if (!answered) return read;
  if (!read || answered.at >= readAt) return answered.data;
  const seen = answered.data.hive;
  const unknown = read.hive?.screen == null && read.hive?.accessibility == null;
  return unknown && seen && !!read.checked_at && read.checked_at === answered.data.checked_at ? { ...read, hive: seen } : read;
}

/** The button that opens a pane of System Settings: named by its permission when the block shows more than one. */
export function openLabel(what: GrantKind, alone = true): string {
  return alone ? "Open System Settings" : "Open " + grantTitle(what) + " settings";
}

// ----- what the permissions mean, and how to take them away ---------------------

/** The small fold under the block: closed until the owner opens it. */
export const PERMISSIONS_SUMMARY = "What these permissions mean";
export const PERMISSIONS_NOTE =
  "The permissions belong to the helper, not to one session, and stay while Computer use is Off. Hive's rules stop an agent's mistakes, not an agent that sets out to break the helper from its own shell. To take them away, switch “" +
  HELPER_APP +
  "” off in System Settings, Privacy & Security, under " +
  PANES.screen +
  " and under " +
  PANES.accessibility +
  ".";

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
export const COMPUTER_WORDS = "computer use screen mouse keyboard click type screenshot desktop apps app helper set up setup permission permissions screen recording accessibility system settings macos mac control safari";
