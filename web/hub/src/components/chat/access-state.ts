// The words and rules of the access card: a session's agent asks the owner
// for a place macOS keeps from it (Downloads, Desktop, Documents, another
// disk) or for 1Password. Pure: no React and no "@/" imports, so
// access-state.test.mjs drives it under node --test;
// components/chat/access-card.tsx draws the card and chat.tsx the answered
// row in the transcript.

/** The card as the hub sends it in `live.pending` (lib/api.ts ChatPendingAccess). */
export interface AccessLike {
  what?: string;
  path?: string;
  label?: string;
  why?: string;
  opens?: string;
  /** The program the macOS switch is for, as System Settings lists it. */
  program?: string;
  local_only?: boolean;
}

/**
 * The program whose switch opens a folder: `hive`, or what the hub names
 * (a terminal, when Hive was started from one).
 */
export function programOf(p: AccessLike | null | undefined): string {
  return clean(p?.program) || "hive";
}

/** The hub's limits for a handed-over file: those of an attachment. */
export const ACCESS_FILE_LIMIT = 8 * 1024 * 1024;
export const ACCESS_FILES_MAX = 12;

/** The folders of the home folder that have a switch of their own in macOS. */
const HOME_FOLDERS = ["Desktop", "Documents", "Downloads"];

const clean = (s: unknown) => (typeof s === "string" ? s.trim() : "");

/** The path without a trailing slash, and its parts under the home folder. */
function partsOf(path: string): string[] {
  return path
    .replace(/\/+$/, "")
    .split("/")
    .filter((x) => x && x !== "~");
}

export function isOnePassword(p: AccessLike | null | undefined): boolean {
  return clean(p?.what) === "1password";
}

/** Whether the card offers its buttons: not through the team's address. */
export function canAnswerAccess(p: AccessLike | null | undefined): boolean {
  return !p?.local_only;
}

/**
 * The place in the owner's words: "Your Downloads folder", "invoice.pdf in
 * your Downloads folder", or the name the hub gave it. A card without a
 * path (1Password's, or one from an older hub) reads by its label alone.
 */
export function placeName(p: AccessLike): string {
  const label = clean(p.label);
  const last = partsOf(clean(p.path)).at(-1) ?? "";
  const home = homeFolder(p);
  if (home) {
    const folder = "your " + home + " folder";
    return last && last !== home ? last + " in " + folder : "Your " + home + " folder";
  }
  if (label) return last && last !== label ? last + " in " + label : label;
  return last || "A folder on this Mac";
}

/**
 * The folder of the home folder the place is in, by its path (`~/Downloads/x`)
 * or, without a path, by the hub's name for it; "" for any other place.
 */
function homeFolder(p: AccessLike): string {
  const path = clean(p.path);
  const first = partsOf(path)[0] ?? "";
  if (path) return path.startsWith("~/") && HOME_FOLDERS.includes(first) ? first : "";
  const label = clean(p.label);
  return HOME_FOLDERS.includes(label) ? label : "";
}

/**
 * The path, when it says more than the name does: not for a home folder
 * or a file right inside one, which the name already spells out.
 */
export function placePath(p: AccessLike): string {
  const path = clean(p.path).replace(/\/+$/, "");
  if (!path) return "";
  return homeFolder(p) && partsOf(path).length <= 2 ? "" : path;
}

export interface AccessWords {
  /** The card's accessible name. */
  group: string;
  /** The line above the name; "" on the 1Password card, whose name is the heading. */
  lead: string;
  /** What is asked for, in the owner's words. */
  name: string;
  /** The path, when it says more than the name; "" otherwise. */
  path: string;
  /** The agent's reason. */
  why: string;
  /** The 1Password card's paragraph; "" on a folder card. */
  about: string;
  /** Through the team's address: the words that stand where the buttons would. */
  elsewhere: { title: string; body: string } | null;
}

export const ACCESS_WORDS = {
  files: {
    title: "Hand over the files",
    body: "Pick the files it needs. Copies go into this session; nothing else in the folder is read.",
    button: "Choose files…",
    input: "Files to hand over to the agent",
  },
  open: {
    title: "Open the whole folder",
    button: "Open macOS settings",
    again: "I switched it on",
  },
  allow: "Allow in this session",
  deny: {
    button: "Not now",
    placeholder: "Why not? (the agent reads this)",
    label: "Reason",
    back: "Back",
  },
};

/** What the card says when "I switched it on" finds the place still refused. */
export function stillRefused(p: AccessLike): string {
  return (
    "macOS still refuses it. Look whether the switch for " +
    programOf(p) +
    " is on. If it is, restart Hive: macOS can hold a new switch back from a program that was already running."
  );
}

/** What the "Open the whole folder" box says, by what opens the place. */
export function openBody(p: AccessLike): string {
  if (clean(p.opens) === "disk")
    return (
      "Full Disk Access for " +
      programOf(p) +
      " opens this place. Every session can then read all your files, until you switch it off."
    );
  // The switch in macOS carries the home folder's own name.
  const name = homeFolder(p);
  return (
    "Switch " +
    (name || "this folder") +
    " on for " +
    programOf(p) +
    " in macOS. Every session can then read it, until you switch it off."
  );
}

/**
 * What the card says when the hub answers `open` without `opened`: where
 * the switch is, so the owner can go there by hand.
 */
export function notOpened(p: AccessLike): string {
  const pane = clean(p.opens) === "disk" ? "Full Disk Access" : "Files and Folders";
  return (
    "macOS settings did not open. Open System Settings yourself, go to Privacy & Security, then " +
    pane +
    ", and switch " +
    programOf(p) +
    " on."
  );
}

export function accessWords(p: AccessLike): AccessWords {
  const far = !canAnswerAccess(p);
  if (isOnePassword(p))
    return {
      group: "The agent asks for 1Password",
      lead: "",
      name: "The agent asks for 1Password",
      path: "",
      why: clean(p.why),
      about:
        "macOS keeps the 1Password app from programs Hive starts. Allowing lets this session start 1Password's own tools as themselves, until the session is finished. When and how 1Password then asks you itself, and how long its yes holds, are 1Password's settings, not Hive's.",
      elsewhere: far
        ? {
            title: "Answer this on the Mac that runs Hive",
            body: "This console is open at your team's address. 1Password on that Mac is allowed from that Mac only, so there is no button here.",
          }
        : null,
    };
  return {
    group: "The agent asks for access to a folder",
    lead: far
      ? "macOS keeps this folder from the agent."
      : "macOS keeps this folder from the agent. May it read it?",
    name: placeName(p),
    path: placePath(p),
    why: clean(p.why),
    about: "",
    elsewhere: far
      ? {
          title: "Answer this on the Mac that runs Hive",
          body: "This console is open at your team's address. A folder on that Mac is opened or handed over on that Mac only, so there is no button here.",
        }
      : null,
  };
}

// ----- the files the owner picked ----------------------------------------------

/** A size in MB with one decimal, rounded up so a file over a limit never reads as the limit. */
export function megabytes(bytes: number): string {
  const mb = Math.ceil((Math.max(0, bytes) / (1024 * 1024)) * 10) / 10;
  return mb.toFixed(1) + " MB";
}

/**
 * Whether the picked files can be handed over: 1 to 12 files, each from 1
 * byte to 8 MB. "" when they can; otherwise the refusal, which names the
 * file and its size and says what to do instead.
 */
export function pickedRefusal(files: readonly { name: string; size: number }[]): string {
  if (!files.length) return "No file was picked. Choose the files the agent needs.";
  if (files.length > ACCESS_FILES_MAX)
    return (
      "That is " +
      files.length +
      " files; one card hands over up to " +
      ACCESS_FILES_MAX +
      ". Pick fewer, or open the whole folder instead."
    );
  for (const f of files) {
    if (!f.size) return f.name + " is empty (0 MB), so there is nothing to hand over. Pick the other files without it.";
    if (f.size > ACCESS_FILE_LIMIT)
      return (
        f.name +
        " is " +
        megabytes(f.size) +
        "; a file handed over here goes up to " +
        megabytes(ACCESS_FILE_LIMIT).replace(".0", "") +
        ". Open the whole folder instead, or put the file in the project and tell the agent its path."
      );
  }
  return "";
}

/** The button's words while copies go up: which one is on its way. */
export function copying(at: number, total: number): string {
  return total > 1 ? "Copying " + Math.min(at, total) + " of " + total + "…" : "Copying…";
}

/** A copy that did not arrive: said on the card, and nothing is sent to the agent. */
export function copyFailed(name: string, why: string): string {
  const said = clean(why).replace(/[.\s]+$/, "");
  return name + " could not be copied" + (said ? ": " + said : "") + ". Nothing was handed over; choose the files again.";
}

// ----- the answered card, in the transcript ------------------------------------

export interface AccessRow {
  /** Allowed (a check) or not (a warning sign). */
  ok: boolean;
  /** The first words, shown strong: "Handed over 2 files", "Opened", "Not now". */
  strong: string;
  /** The rest of the sentence, starting with its own space or colon. */
  rest: string;
  /** The owner's reason for a no; "" otherwise. */
  reason: string;
  /** The whole line: strong + rest, then " - " and the reason. */
  text: string;
}

/**
 * The transcript row of an answered access card (role "approval",
 * extra.tool "access") in words: "Handed over 2 files from ~/Downloads",
 * "Opened ~/Downloads to Hive", "Allowed 1Password in this session",
 * "Not now: ~/Downloads - <reason>". A card nobody said no to (the turn
 * was stopped, the place went away while it waited) reads "Not answered",
 * so the owner's "Not now" is only ever the owner's. Null for any other
 * approval row.
 */
export function accessRow(
  content: string,
  extra: Record<string, unknown> | null | undefined,
): AccessRow | null {
  if (!extra || extra.tool !== "access") return null;
  const onePassword = extra.what === "1password";
  const place = clean(content) || (onePassword ? "1Password" : "the folder");
  const ok = extra.decision === "allow";
  const reason = ok ? "" : clean(extra.reason);
  const how = clean(extra.how);
  const count = Number(extra.files);
  // "stopped" and "gone" are the hub's, with its reason: nobody said no.
  let strong = how === "stopped" || how === "gone" ? "Not answered" : "Not now";
  let rest = ": " + place;
  if (ok && onePassword) {
    strong = "Allowed";
    rest = " " + place + " in this session";
  } else if (ok && how === "files") {
    strong = count >= 1 ? "Handed over " + count + (count === 1 ? " file" : " files") : "Handed over files";
    rest = " from " + place;
  } else if (ok && how === "folder") {
    strong = "Opened";
    rest = " " + place + " to Hive";
  } else if (ok) {
    strong = "Allowed";
    rest = " " + place;
  }
  return { ok, strong, rest, reason, text: strong + rest + (reason ? " - " + reason : "") };
}
