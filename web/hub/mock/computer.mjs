// Computer use mock for `computer` (crates/hive-hub/src/computer.rs,
// docs/design/computer-use.md 5.1): whether an agent may see and work the
// owner's screen, the helper that holds the two macOS permissions, the
// grants, the apps allowed per project and the apps of this Mac to pick from.
// Pure functions over in-memory state, so the shape is testable without a
// server: createComputerMock({ settings, projects, names, preset }).
//
// GET computer answers { supported, mode, allow, helper, grants, hive,
// checked_at, apps, projects, project_names } from memory and starts
// nothing. `apps` is
// every app installed on the Mac (the hub reads the Applications folders
// itself, so they are listed while the mode is Off and before the helper
// exists), plus every app in `allow`; `running` is what the last check saw,
// and so are `grants` (what macOS grants the helper) and `hive` (what it
// grants the program `hive` itself, with that program's name and path: true
// there is a problem the card warns about); `checked_at` says when that was
// (null: this hub has not checked since it started). None of it depends on
// the mode: a check is the owner's press and works while Off too. GET
// computer/icon?id= answers an app's picture: here a drawn tile, a rounded
// square in a colour of the id with the app's first letter, never an app's
// own artwork.
//
// The four writes each answer the same object. POST computer/setup builds
// the helper and checks. POST computer/check asks the helper what macOS
// grants (nothing while the helper is not ready). POST computer/request
// {what} builds the helper first when it is missing or differs, forgets
// macOS's old entry and has the helper ask: it answers at once, with the
// grant still false, and the grant turns true at a later check, as it does
// once the owner has switched it on in System Settings (the first check
// here, the fifth under `waiting`). Its answer, and only its, also carries
// `asked` {what, cleared, why}: cleared is true when the old entry was
// removed first, or the permission was held already and nothing was asked;
// false, with why, when it could not be removed and macOS was asked all
// the same (`uncleared`). 502 "macOS was not asked" when the helper could
// not be started. POST computer/open {what} opens that pane of
// System Settings and asks nothing. So Settings -> Computer use can be
// clicked through offline. The mode and the allowlist are the two settings
// owner.computer_use and owner.computer_use.allow, saved through POST
// settings like any other; checkAllow refuses what the store refuses.
//
// MOCK_COMPUTER picks another starting state for the card:
//   missing       the helper was never set up, the mode is Off, no apps
//                 (what an owner sees first)
//   differs       what is installed is not what this Hive builds (another
//                 Hive or Xcode built it, or the program was changed)
//   no_toolchain  no Swift compiler; Set up does not help
//   failed        the build failed; `detail` says why
//   unsupported   not macOS: supported is false and the rest is empty
//   remote        the console as the team's address serves it: computer use
//                 is the owner's Mac only, so the four routes answer 403, a
//                 waiting computer approval is `local_only` (remotePending)
//                 and the session's screenshots are not served
//   silent         the helper is built but does not answer: a check answers
//                 the object with the helper as `failed` and the reason, and
//                 nothing checked; the read after it says ready, not checked;
//                 a request answers 502
//   waiting       the helper is ready and neither permission is granted; a
//                 request's grant turns true only at the fifth check after
//                 it, so the card's waiting line stays for ten seconds
//   hive_holds    both permissions are granted to the helper, and macOS also
//                 grants Screen Recording to `hive` itself; computer/open for
//                 that pane lets the next check see it switched off
//   not_asked     checks work, and a request answers 502 "macOS was not
//                 asked" with why and what to do by hand
//   uncleared     a request could not remove macOS's old entry for the
//                 helper and asked all the same (asked.cleared false, with
//                 why); the grant comes at the fifth check, as in `waiting`
export const COMPUTER_PRESETS = ["", "missing", "differs", "no_toolchain", "failed", "unsupported", "remote", "silent", "waiting", "hive_holds", "not_asked", "uncleared"];
// Why the old entry could not be removed, as the hub would say it.
const UNCLEARED = "tccutil reset exited 1";
const SILENT = "the helper did not answer within 20 seconds";
const capital = (t) => t.charAt(0).toUpperCase() + t.slice(1);
const UNSUPPORTED = { status: 409, body: { error: "Computer use needs macOS", why: "This machine is not a Mac.", fix: "Run Hive on a Mac to use it." } };
const BAD_WHAT = { status: 400, body: { error: "Invalid body", why: "what must be screen or accessibility.", fix: "Send {\"what\":\"screen\"} or {\"what\":\"accessibility\"}." } };
// The two panes of System Settings, Privacy & Security, as macOS names them.
const PANES = { screen: "Screen & System Audio Recording", accessibility: "Accessibility" };
// The program whose own grants `hive` reports, as the hub names it.
const HIVE_NAME = "hive";
const HIVE_PROGRAM = "/Users/owner/.hive/bin/hive";
const NO_HIVE = { screen: null, accessibility: null, name: "", program: "" };
const KINDS = ["screen", "accessibility"];
// How many checks after a request the grant shows up.
const WAITING_CHECKS = 5;

// What the team's address answers on every computer route.
export const REMOTE_REFUSAL = {
  status: 403,
  body: {
    error: "Computer use is set up on the Mac that runs Hive",
    why: "The request came through the team front or named another host.",
    fix: "Open the console on 127.0.0.1 on that Mac.",
  },
};

/**
 * A waiting approval as the team's address sends it (hive-hub chat.rs
 * live_json): one that needs the owner's own answer (`must_ask`, a computer
 * action under Ask) keeps its summary and loses what is on the owner's
 * screen: the text to be typed, the picture and the point on it.
 */
export function remotePending(pending) {
  if (!pending || pending.kind !== "approval" || !pending.must_ask) return pending;
  const far = { ...pending, detail: "", local_only: true };
  delete far.image;
  delete far.mark;
  return far;
}

const MODE = "owner.computer_use";
const ALLOW = "owner.computer_use.allow";
const HELPER_PATH = "/home/owner/.hive/computer/Hive Computer Use.app";

// The apps installed on the mock's Mac, as the hub finds them in the
// Applications folders. `refused` names a never-allowed app, else "".
// Two of them are there for what the card has to say: VLC is installed
// twice (`several`: the hub trusts neither name and sends the id), and a
// second app calls itself Calendar (the card then shows both ids).
const INSTALLED = [
  { id: "com.apple.iCal", name: "Calendar" },
  { id: "com.example.Calendar", name: "Calendar" },
  { id: "com.figma.Desktop", name: "Figma" },
  { id: "com.google.Chrome", name: "Google Chrome" },
  { id: "com.apple.iWork.Keynote", name: "Keynote" },
  { id: "com.apple.mail", name: "Mail" },
  { id: "com.microsoft.edgemac", name: "Microsoft Edge" },
  { id: "com.apple.Music", name: "Music" },
  { id: "com.apple.Notes", name: "Notes" },
  { id: "com.apple.iWork.Numbers", name: "Numbers" },
  { id: "com.apple.iWork.Pages", name: "Pages" },
  { id: "com.apple.Preview", name: "Preview" },
  { id: "com.apple.Safari", name: "Safari" },
  { id: "com.tinyspeck.slackmacgap", name: "Slack" },
  { id: "org.videolan.vlc", name: "VLC", several: true },
  { id: "com.1password.1password", name: "1Password", refused: "1Password" },
  { id: "com.apple.systempreferences", name: "System Settings", refused: "System Settings" },
  { id: "com.apple.Terminal", name: "Terminal", refused: "Terminal" },
  { id: "com.apple.dt.Xcode", name: "Xcode", refused: "Xcode" },
];
// The apps the helper sees open at a check (its `apps` op): four, one of them never-allowed.
const OPEN = ["com.apple.Safari", "com.apple.Notes", "com.figma.Desktop", "com.apple.Terminal"];

// The apps no list may name (crates/hive-store/src/computer_use.rs
// NEVER_ALLOWED_APPS and NEVER_ALLOWED_PREFIXES), with the name the refusal uses.
const NEVER = [
  ["com.apple.Terminal", "Terminal"],
  ["com.googlecode.iterm2", "iTerm2"],
  ["dev.warp.Warp-Stable", "Warp"],
  ["dev.warp.Warp", "Warp"],
  ["com.mitchellh.ghostty", "Ghostty"],
  ["net.kovidgoyal.kitty", "kitty"],
  ["org.alacritty", "Alacritty"],
  ["com.github.wez.wezterm", "WezTerm"],
  ["co.zeit.hyper", "Hyper"],
  ["com.apple.systempreferences", "System Settings"],
  ["com.apple.keychainaccess", "Keychain Access"],
  ["com.apple.Passwords", "Passwords"],
  ["com.apple.SecurityAgent", "the macOS password prompt"],
  ["com.apple.loginwindow", "the login window"],
  ["com.apple.ScriptEditor2", "Script Editor"],
  ["com.1password.1password", "1Password"],
  ["com.agilebits.onepassword7", "1Password"],
  ["com.bitwarden.desktop", "Bitwarden"],
  ["org.keepassxc.keepassxc", "KeePassXC"],
  ["com.lastpass.LastPass", "LastPass"],
  ["com.dashlane.dashlanephonefinal", "Dashlane"],
  ["com.apple.finder", "Finder"],
  ["com.apple.Automator", "Automator"],
  ["com.apple.shortcuts", "Shortcuts"],
  ["com.apple.ScreenSharing", "Screen Sharing"],
  ["com.apple.dt.Xcode", "Xcode"],
  ["com.microsoft.VSCode", "Visual Studio Code"],
  ["com.microsoft.VSCodeInsiders", "Visual Studio Code"],
  ["com.vscodium", "VSCodium"],
  ["com.todesktop.230313mzl4w4u92", "Cursor"],
  ["com.exafunction.windsurf", "Windsurf"],
  ["com.google.android.studio", "Android Studio"],
  ["org.gnu.Emacs", "Emacs"],
  ["org.vim.MacVim", "MacVim"],
  ["com.markmcguill.strongbox.mac", "Strongbox"],
];
const NEVER_PREFIXES = [
  ["com.1password.", "1Password"],
  ["com.agilebits.", "1Password"],
  ["com.bitwarden.", "Bitwarden"],
  ["dev.warp.", "Warp"],
  ["dev.hivefleet.", "Hive"],
  ["com.apple.Passwords.", "Passwords"],
  ["com.jetbrains.", "a JetBrains IDE"],
  ["dev.zed.", "Zed"],
  ["com.dashlane.", "Dashlane"],
  ["com.lastpass.", "LastPass"],
  ["me.proton.pass", "Proton Pass"],
  ["in.sinew.Enpass", "Enpass"],
  ["com.keepersecurity.", "Keeper"],
  ["com.nordpass.", "NordPass"],
];

/** The name of the never-allowed app `id` is; "" when the owner may allow it. */
export function neverAllowed(id) {
  const k = String(id || "").trim().toLowerCase();
  const hit = NEVER.find(([app]) => app.toLowerCase() === k) || NEVER_PREFIXES.find(([prefix]) => k.startsWith(prefix.toLowerCase()));
  return hit ? hit[1] : "";
}

/** Whether `id` has the shape of a bundle id: reverse-DNS words of ASCII letters, digits, `-` and `_`, at least two, at most 155 characters. */
export function bundleIdShaped(id) {
  const parts = String(id ?? "").split(".");
  return parts.length >= 2 && String(id).length <= 155 && parts.every((p) => /^[A-Za-z0-9_-]+$/.test(p));
}

const projectShaped = (slug) => slug.length <= 128 && /^[a-z0-9][a-z0-9._-]*$/.test(slug);

/**
 * Why the store refuses `value` as owner.computer_use.allow, in its words
 * (parse_computer_use_allow); "" for a value it takes. A wildcard, a
 * never-allowed app and anything that is not a bundle id are refused,
 * naming the entry.
 */
export function checkAllow(value) {
  for (const entry of String(value || "").split(/[,\n]/).map((e) => e.trim()).filter(Boolean)) {
    const cut = entry.indexOf("=");
    if (cut < 0) return ALLOW + " takes project=bundle-id|bundle-id entries, such as my-project=com.apple.Safari; `" + entry + "` has no `=`";
    const project = entry.slice(0, cut).trim();
    if (!projectShaped(project)) return ALLOW + ": `" + project + "` is not a project slug (lower-case letters, digits, `.`, `_` and `-`); every project is named on its own, there is no entry for all of them";
    const apps = entry.slice(cut + 1).split("|").map((a) => a.trim()).filter(Boolean);
    for (const app of apps) {
      if (/[*?]/.test(app)) return ALLOW + ": `" + app + "` is a wildcard; name each app by its bundle id, such as com.apple.Safari";
      if (!bundleIdShaped(app)) return ALLOW + ": `" + app + "` is not a bundle id, such as com.apple.Safari (osascript -e 'id of app \"Safari\"' prints one)";
      const name = neverAllowed(app);
      if (name) return ALLOW + ": " + name + " (" + app + ") is never allowed: an agent working there would be outside every rule (a terminal runs what is typed, a password manager holds your credentials, and Hive's own windows are where its actions are approved)";
    }
    if (!apps.length) return ALLOW + ": `" + project + "` names no app; write " + project + "=com.apple.Safari, or leave the project out to give it no computer use";
  }
  return "";
}

/**
 * The picture GET computer/icon answers for an app in the mock: a rounded
 * square in a colour worked out from the bundle id, with the first letter of
 * the app's name. Drawn here; it is no app's own artwork.
 */
export function iconSvg(id, name) {
  let h = 0;
  for (const c of String(id).toLowerCase()) h = (h * 31 + c.charCodeAt(0)) >>> 0;
  const letter = (String(name || id).trim().charAt(0) || "?").toUpperCase().replace(/[&<>"']/g, "?");
  return (
    '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64" width="64" height="64">' +
    '<rect x="4" y="4" width="56" height="56" rx="13" fill="hsl(' + (h % 360) + ' 52% 44%)"/>' +
    '<text x="32" y="43" text-anchor="middle" font-family="-apple-system, Helvetica, Arial, sans-serif" font-size="30" font-weight="600" fill="#fff">' + letter + "</text>" +
    "</svg>"
  );
}

// The mock's projects are all named by their slug. One gets a name of its
// own on this card, so a name and a slug that differ can be looked at.
const NAMED = { "demo-lib": "Demo Library" };

/** `project=a|b, other=c` as { project: [a, b], other: [c] }, order kept. */
export function parseAllow(value) {
  // A map of its own keys only: a project may be called `constructor`.
  const out = Object.create(null);
  for (const entry of String(value || "").split(/[,\n]/)) {
    const cut = entry.indexOf("=");
    if (cut < 0) continue;
    const project = entry.slice(0, cut).trim();
    if (!project) continue;
    const list = (out[project] ??= []);
    for (const app of entry.slice(cut + 1).split("|")) {
      const id = app.trim();
      if (id && !list.some((x) => x.toLowerCase() === id.toLowerCase())) list.push(id);
    }
    if (!list.length) delete out[project];
  }
  return out;
}

export function createComputerMock({ settings, projects, names = () => ({}), preset = "", now = () => new Date().toISOString().replace(/\.\d{3}Z$/, "Z") }) {
  const row = (name) => settings.find((s) => s.name === name);
  const value = (name) => row(name)?.value ?? "";
  const helper = { state: "ready", detail: "", path: HELPER_PATH };
  // What macOS has granted the helper. The hub learns it only by asking.
  const grants = { screen: true, accessibility: false };
  // What macOS has granted `hive` itself: nothing, as it should be.
  const hive = { screen: false, accessibility: false };
  // A permission the owner is about to switch on (the helper's) or off (hive's): how many checks until it shows.
  const coming = { screen: 0, accessibility: 0 };
  const going = { screen: 0, accessibility: 0 };
  // The panes of System Settings computer/open and computer/request opened, in order.
  const opened = [];
  // What the last check saw and when; null until the hub asked the helper once.
  let seen = null;
  const mode = () => (["ask", "on"].includes(value(MODE)) ? value(MODE) : "off");
  // Hive starts the helper only while it is this build's. The mode does not matter: a check is the owner's press.
  const look = () => {
    if (helper.state !== "ready") return false;
    seen = { screen: grants.screen, accessibility: grants.accessibility, hive: { ...hive }, at: now() };
    return true;
  };
  // One check later: what the owner switched in System Settings meanwhile shows.
  const tick = () => {
    for (const what of KINDS) {
      if (coming[what] && --coming[what] === 0) grants[what] = true;
      if (going[what] && --going[what] === 0) hive[what] = false;
    }
  };
  if (preset === "missing") {
    helper.state = "missing";
    helper.path = "";
    if (row(MODE)) row(MODE).value = "off";
    if (row(ALLOW)) row(ALLOW).value = "";
  } else if (preset === "differs") {
    helper.state = "differs";
  } else if (preset === "no_toolchain") {
    helper.state = "no_toolchain";
    helper.path = "";
  } else if (preset === "failed") {
    helper.state = "failed";
    helper.path = "";
    helper.detail = "swiftc exited 1: error: no such module 'ScreenCaptureKit' (this macOS is older than 13)";
  } else if (preset === "waiting") {
    grants.screen = false;
  } else if (preset === "hive_holds") {
    grants.accessibility = true;
    hive.screen = true;
  }

  const byName = (a, b) => a.name.localeCompare(b.name, "en", { sensitivity: "base" }) || a.id.localeCompare(b.id, "en");
  // The object of 5.1, from memory: nothing is started to answer it.
  function view() {
    if (preset === "unsupported")
      return { supported: false, mode: "off", allow: {}, helper: { state: "missing", detail: "", path: "" }, grants: { screen: null, accessibility: null }, hive: { ...NO_HIVE }, checked_at: null, apps: [], projects: [], project_names: {} };
    // As a plain object, the way the hub's JSON arrives.
    const allow = { ...parseAllow(value(ALLOW)) };
    // What was seen counts while the helper is the one that was asked, whatever the mode.
    const s = helper.state === "ready" ? seen : null;
    // Every installed app, whatever the mode and the helper: the hub reads the Applications folders itself.
    // An id several apps carry is sent as its own name and without a picture.
    const apps = INSTALLED.map((a) => ({
      id: a.id,
      name: a.several ? a.id : a.name,
      running: !!s && OPEN.includes(a.id),
      installed: true,
      icon: !a.several,
      several: !!a.several,
      refused: a.refused || "",
    }));
    // Every app already allowed is listed too; one that is not installed is known by its bundle id alone.
    for (const id of Object.values(allow).flat())
      if (!apps.some((a) => a.id.toLowerCase() === id.toLowerCase())) apps.push({ id, name: id, running: false, installed: false, icon: false, several: false, refused: neverAllowed(id) });
    apps.sort(byName);
    const slugs = projects();
    const known = names() || {};
    return {
      supported: true,
      mode: mode(),
      allow,
      helper: { ...helper },
      grants: s ? { screen: s.screen, accessibility: s.accessibility } : { screen: null, accessibility: null },
      // What macOS grants `hive` itself, read at the same check; its name and path only once it was read.
      hive: s ? { screen: s.hive.screen, accessibility: s.hive.accessibility, name: HIVE_NAME, program: HIVE_PROGRAM } : { ...NO_HIVE },
      checked_at: s ? s.at : null,
      apps,
      projects: slugs,
      // Slug to name, for every project listed and every project in `allow`; a project named by its slug maps to it.
      project_names: Object.fromEntries([...new Set([...slugs, ...Object.keys(allow)])].map((slug) => [slug, (Object.hasOwn(NAMED, slug) && NAMED[slug]) || (Object.hasOwn(known, slug) && known[slug]) || slug])),
    };
  }
  const remote = preset === "remote";
  // Building the helper, as Set up and a request without one do. Another program from here on, so what was seen of the old one says nothing about it.
  const build = () => {
    seen = null;
    if (preset === "no_toolchain" || preset === "failed") return;
    // A new program: macOS gives its permissions to the exact program, so it holds none yet.
    if (helper.state !== "ready") grants.screen = grants.accessibility = false;
    helper.state = "ready";
    helper.detail = "";
    helper.path = HELPER_PATH;
    look();
  };

  return {
    view,
    /** GET computer: the object, or the team address's 403. */
    get() {
      return remote ? REMOTE_REFUSAL : { status: 200, body: view() };
    },
    /**
     * GET computer/icon?id=: the app's picture. `site` is the request's
     * Sec-Fetch-Site: a picture another website asks for is refused, as the
     * hub does. 400 for what is not a bundle id, 404 for an app with no
     * picture (not installed, or several apps carry the id).
     */
    icon(id, site = "") {
      if (remote) return REMOTE_REFUSAL;
      if (site && site !== "same-origin" && site !== "none")
        return { status: 403, body: { error: "Not from this console", why: "Another website asked for the picture.", fix: "Open the console itself." } };
      if (!bundleIdShaped(id)) return { status: 400, body: { error: "Invalid id", why: "id must be a bundle id, such as com.apple.Safari.", fix: "Send the id GET computer lists." } };
      const app = preset === "unsupported" ? null : INSTALLED.find((a) => a.id.toLowerCase() === String(id).toLowerCase());
      if (!app || app.several) return { status: 404, body: { error: "No picture for " + id, why: "Hive has no picture of an app with that id on this Mac.", fix: "Ask only for the apps GET computer lists with icon: true." } };
      return { status: 200, type: "image/svg+xml", body: iconSvg(app.id, app.name) };
    },
    /** POST computer/check: the helper is started and asked what macOS granted and which apps are open. In every mode; nothing while the helper is not ready. */
    check() {
      if (remote) return REMOTE_REFUSAL;
      // A check that could not be made says why in the helper's place, this once.
      if (preset === "silent" && helper.state === "ready") return { status: 200, body: { ...view(), helper: { ...helper, state: "failed", detail: SILENT } } };
      if (preset !== "unsupported" && helper.state === "ready") {
        tick();
        look();
      }
      return { status: 200, body: view() };
    },
    /** POST computer/setup: builds the helper, then checks; the two stuck presets stay stuck. */
    setup() {
      if (remote) return REMOTE_REFUSAL;
      if (preset === "unsupported") return UNSUPPORTED;
      build();
      return { status: 200, body: view() };
    },
    /**
     * POST computer/request {what}: the helper asks macOS and the pane of
     * System Settings opens. It answers at once, before the owner did
     * anything, so the grant is still false; a later check sees it. A
     * helper that is missing or differs is built first.
     */
    request(body) {
      if (remote) return REMOTE_REFUSAL;
      const what = body?.what;
      if (!KINDS.includes(what)) return BAD_WHAT;
      if (preset === "unsupported") return UNSUPPORTED;
      if (helper.state !== "ready") build();
      if (helper.state !== "ready")
        return { status: 502, body: { error: "macOS was not asked", why: helper.detail || "Hive could not build the helper: this Mac has no Swift compiler.", fix: "Run xcode-select --install in Terminal, wait for the install to finish, then set up again." } };
      if (preset === "silent" || preset === "not_asked")
        return {
          status: 502,
          body: {
            error: "macOS was not asked",
            why: preset === "silent" ? capital(SILENT) + "." : "The helper stopped before it could ask (exit 1).",
            fix: "Open System Settings, Privacy & Security, " + PANES[what] + ", and switch on Hive Computer Use there. Then press Continue.",
          },
        };
      // Held already: nothing is cleared and nothing is asked.
      if (grants[what] === true) {
        look();
        return { status: 200, body: { ...view(), asked: { what, cleared: true, why: "" } } };
      }
      // macOS's old entry for the helper is forgotten, then the helper asks: granted is what the owner does next.
      grants[what] = false;
      coming[what] = preset === "waiting" || preset === "uncleared" ? WAITING_CHECKS : 1;
      opened.push(what);
      // The helper was started to ask, so it was seen too.
      look();
      return { status: 200, body: { ...view(), asked: preset === "uncleared" ? { what, cleared: false, why: UNCLEARED } : { what, cleared: true, why: "" } } };
    },
    /** POST computer/open {what}: that pane of System Settings opens; macOS is asked nothing. */
    open(body) {
      if (remote) return REMOTE_REFUSAL;
      const what = body?.what;
      if (!KINDS.includes(what)) return BAD_WHAT;
      if (preset === "unsupported") return UNSUPPORTED;
      opened.push(what);
      // The owner went there to switch `hive` off: the next check sees it.
      if (hive[what]) going[what] = 1;
      return { status: 200, body: view() };
    },
    /** The panes of System Settings that were opened, oldest first (for the tests). */
    opened: () => [...opened],
  };
}
