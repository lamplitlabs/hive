// Settings -> Computer use: the pure half of the card (spec: docs/design/
// computer-use.md 5.1). What GET /api/v1/computer sends, the allowlist
// setting read and written (owner.computer_use.allow, "project=a|b,
// other=c"), adding and removing apps and projects, and the words each
// state of the helper and of the two macOS permissions gets. No React and
// no "@/" imports, so computer-state.test.mjs drives it under node --test;
// components/settings/computer-use.tsx only renders.

export const MODE_SETTING = "owner.computer_use";
export const ALLOW_SETTING = "owner.computer_use.allow";

export type ComputerMode = "off" | "ask" | "on";
export type HelperState = "missing" | "ready" | "differs" | "no_toolchain" | "failed";
export type GrantKind = "screen" | "accessibility";

export interface ComputerApp {
  /** The bundle id, e.g. com.apple.Safari. */
  id: string;
  name: string;
  running: boolean;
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
  /** The apps running at the last check, plus every app already in `allow`. */
  apps: ComputerApp[];
  /** The active projects' slugs. */
  projects: string[];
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

/** The value to save: "project=a|b, other=c". A project without apps is left out. */
export function renderAllow(entries: readonly AllowEntry[]): string {
  return entries
    .filter((e) => e.project && e.apps.length)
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

/** The name people know an app by; its bundle id when the list does not hold it. */
export function appName(apps: readonly ComputerApp[], id: string): string {
  return findApp(apps, id)?.name?.trim() || id;
}

/** Whether `id` may be added to `project`: never a never-allowed app, never twice. */
export function canAddApp(entries: readonly AllowEntry[], apps: readonly ComputerApp[], project: string, id: string): boolean {
  if (!project || !id.trim()) return false;
  if (findApp(apps, id)?.refused) return false;
  return !entries.find((e) => e.project === project)?.apps.some((a) => same(a, id));
}

/** `id` added at the end of `project`'s apps; unchanged when it may not be added. */
export function addApp(entries: readonly AllowEntry[], apps: readonly ComputerApp[], project: string, id: string): AllowEntry[] {
  if (!canAddApp(entries, apps, project, id)) return entries.slice();
  if (!entries.some((e) => e.project === project)) return [...entries, { project, apps: [id] }];
  return entries.map((e) => (e.project === project ? { ...e, apps: [...e.apps, id] } : e));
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
// (crates/hive-store/src/computer_use.rs NEVER_ALLOWED_APPS).
const TERMINALS = ["terminal", "iterm2", "warp", "ghostty", "kitty", "alacritty", "wezterm", "hyper"];

/** Why a never-allowed app cannot be picked; "" for one that can. */
export function refusedReason(app: Pick<ComputerApp, "name" | "refused">): string {
  const name = (app.refused || "").trim();
  if (!name) return "";
  const k = name.toLowerCase();
  const head = name.charAt(0).toUpperCase() + name.slice(1) + " is never allowed: ";
  if (TERMINALS.includes(k)) return head + "an agent typing there would run commands outside every rule";
  if (k === "script editor") return head + "an agent typing there could run scripts outside every rule";
  if (k === "system settings") return head + "an agent there could change this Mac's settings and permissions";
  if (k === "hive") return head + "an agent that can click in Hive could approve its own actions";
  return head + "it holds your passwords and sign-ins";
}

/** One line of the app picker. */
export interface AppChoice {
  id: string;
  name: string;
  /** Under the name: the bundle id, or why it cannot be picked. */
  note: string;
  disabled: boolean;
  running: boolean;
}

/** What the picker of `project` lists: every known app not yet picked there; a never-allowed one is listed, disabled, with its reason. */
export function appChoices(entries: readonly AllowEntry[], apps: readonly ComputerApp[], project: string): AppChoice[] {
  const have = entries.find((e) => e.project === project)?.apps ?? [];
  return apps
    .filter((a) => !have.some((x) => same(x, a.id)))
    .map((a) => {
      const reason = refusedReason(a);
      return { id: a.id, name: a.name?.trim() || a.id, note: reason || a.id + (a.running ? "" : " · not running"), disabled: !!reason, running: a.running };
    });
}

/** What saving changes, one plain line per project, for the confirm dialog. */
export function allowChanges(before: readonly AllowEntry[], after: readonly AllowEntry[], apps: readonly ComputerApp[]): string[] {
  const names = (ids: string[]) => ids.map((id) => appName(apps, id)).join(", ");
  const kept = after.filter((e) => e.apps.length);
  const lines: string[] = [];
  for (const e of kept) {
    const old = before.find((b) => b.project === e.project);
    if (!old) {
      lines.push(e.project + ": agents may use " + names(e.apps) + ".");
      continue;
    }
    const added = e.apps.filter((a) => !old.apps.some((x) => same(x, a)));
    const removed = old.apps.filter((a) => !e.apps.some((x) => same(x, a)));
    const parts = [added.length ? "add " + names(added) : "", removed.length ? "remove " + names(removed) : ""].filter(Boolean);
    if (parts.length) lines.push(e.project + ": " + parts.join("; ") + ".");
  }
  for (const b of before) if (!kept.some((e) => e.project === b.project)) lines.push(b.project + ": no computer use any more.");
  return lines;
}

// ----- the words ---------------------------------------------------------------

export const INTRO = "An agent in one of your sessions can see and control the apps you pick, with the mouse and keyboard. Every action is shown in the session and recorded, and a window of the helper asks you once per session.";
export const UNSUPPORTED = "Computer use needs macOS. This machine is not a Mac, so there is nothing to set up here.";
export const CAUTION = "Do not pick the browser this console is open in. An agent that can click in the console can approve its own actions.";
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
 * Under the apps when no open app is known: why. The hub lists the apps
 * already allowed whatever it saw, by their bundle id, so the test is
 * whether a check saw this Mac, not whether the list is empty. "" once it did.
 */
export function appsNote(d: (Checkable & { apps?: readonly ComputerApp[] }) | null | undefined, checking = false): string {
  if (d?.checked_at || d?.apps?.some((a) => a.running)) return "";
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
