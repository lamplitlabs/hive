// Computer use mock for `computer` (crates/hive-hub/src/computer.rs,
// docs/design/computer-use.md 5.1): whether an agent may see and work the
// owner's screen, the helper that holds the two macOS permissions, the
// grants, the apps allowed per project and the running apps to pick from.
// Pure functions over in-memory state, so the shape is testable without a
// server: createComputerMock({ settings, projects, preset }).
//
// GET computer answers { supported, mode, allow, helper, grants, checked_at,
// apps, projects } from memory and starts nothing: `grants` and `apps` are
// what the last check saw, `checked_at` when that was (null: this hub has
// not checked since it started). POST computer/check asks the helper and
// answers the same object; so do POST computer/setup (the helper becomes
// ready) and POST computer/request (the helper asks macOS; the mock grants
// at once), so Settings -> Computer use can be clicked through offline. The
// mode and the allowlist are the two settings owner.computer_use and
// owner.computer_use.allow, saved through POST settings like any other.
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
//                 nothing checked; the read after it says ready, not checked
export const COMPUTER_PRESETS = ["", "missing", "differs", "no_toolchain", "failed", "unsupported", "remote", "silent"];
const SILENT = "the helper did not answer within 20 seconds";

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

// The running apps the helper lists (its `apps` op): the ones with a Dock
// presence. `refused` names a never-allowed app, else "".
const RUNNING = [
  { id: "com.apple.Safari", name: "Safari", running: true, refused: "" },
  { id: "com.apple.Notes", name: "Notes", running: true, refused: "" },
  { id: "com.apple.mail", name: "Mail", running: true, refused: "" },
  { id: "com.figma.Desktop", name: "Figma", running: true, refused: "" },
  { id: "com.apple.Terminal", name: "Terminal", running: true, refused: "Terminal" },
  { id: "com.1password.1password", name: "1Password", running: true, refused: "1Password" },
];
// Names of apps that are allowed somewhere but not running now.

/** `project=a|b, other=c` as { project: [a, b], other: [c] }, order kept. */
export function parseAllow(value) {
  const out = {};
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

export function createComputerMock({ settings, projects, preset = "", now = () => new Date().toISOString().replace(/\.\d{3}Z$/, "Z") }) {
  const row = (name) => settings.find((s) => s.name === name);
  const value = (name) => row(name)?.value ?? "";
  const helper = { state: "ready", detail: "", path: HELPER_PATH };
  // What macOS has granted the helper. The hub learns it only by asking.
  const grants = { screen: true, accessibility: false };
  // What the last check saw and when; null until the hub asked the helper once.
  let seen = null;
  const mode = () => (["ask", "on"].includes(value(MODE)) ? value(MODE) : "off");
  // Hive starts the helper only while the mode is not off and the helper is this build's.
  const look = () => {
    if (mode() === "off" || helper.state !== "ready") return false;
    seen = { screen: grants.screen, accessibility: grants.accessibility, at: now() };
    return true;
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
  }

  // The object of 5.1, from memory: nothing is started to answer it.
  function view() {
    if (preset === "unsupported")
      return { supported: false, mode: "off", allow: {}, helper: { state: "missing", detail: "", path: "" }, grants: { screen: null, accessibility: null }, checked_at: null, apps: [], projects: [] };
    const allow = parseAllow(value(ALLOW));
    // What was seen counts while the feature is open and the helper is the one that was asked.
    const s = mode() !== "off" && helper.state === "ready" ? seen : null;
    const apps = s ? RUNNING.map((a) => ({ ...a })) : [];
    // Every app already allowed is listed too; one that is not open is known by its bundle id alone.
    for (const id of Object.values(allow).flat())
      if (!apps.some((a) => a.id.toLowerCase() === id.toLowerCase())) apps.push({ id, name: id, running: false, refused: "" });
    return {
      supported: true,
      mode: mode(),
      allow,
      helper: { ...helper },
      grants: s ? { screen: s.screen, accessibility: s.accessibility } : { screen: null, accessibility: null },
      checked_at: s ? s.at : null,
      apps,
      projects: projects(),
    };
  }
  const remote = preset === "remote";

  return {
    view,
    /** GET computer: the object, or the team address's 403. */
    get() {
      return remote ? REMOTE_REFUSAL : { status: 200, body: view() };
    },
    /** POST computer/check: the helper is started and asked what macOS granted and which apps are open. */
    check() {
      if (remote) return REMOTE_REFUSAL;
      // A check that could not be made says why in the helper's place, this once.
      if (preset === "silent" && mode() !== "off" && helper.state === "ready")
        return { status: 200, body: { ...view(), helper: { ...helper, state: "failed", detail: SILENT } } };
      if (preset !== "unsupported") look();
      return { status: 200, body: view() };
    },
    /** POST computer/setup: builds the helper; the two stuck presets stay stuck. */
    setup() {
      if (remote) return REMOTE_REFUSAL;
      if (preset === "unsupported") return { status: 409, body: { error: "Computer use needs macOS", why: "This machine is not a Mac.", fix: "Run Hive on a Mac to use it." } };
      // Another program from here on: what was seen of the old one says nothing about it.
      seen = null;
      if (preset !== "no_toolchain" && preset !== "failed") {
        helper.state = "ready";
        helper.detail = "";
        helper.path = HELPER_PATH;
        look();
      }
      return { status: 200, body: view() };
    },
    /** POST computer/request {what}: the helper asks macOS; the mock grants at once. */
    request(body) {
      if (remote) return REMOTE_REFUSAL;
      const what = String(body?.what ?? "");
      if (what !== "screen" && what !== "accessibility")
        return { status: 400, body: { error: "Invalid what", why: "what must be screen or accessibility.", fix: "Send {\"what\":\"screen\"} or {\"what\":\"accessibility\"}." } };
      if (helper.state !== "ready")
        return { status: 409, body: { error: "The helper is not set up", why: "Hive asks macOS through its helper, and there is none yet.", fix: "Set up the helper first." } };
      if (mode() === "off") return { status: 409, body: { error: "Computer use is off", why: "Nothing asks macOS about the screen while it is off.", fix: "Set Computer use to Ask first, then ask macOS." } };
      grants[what] = true;
      // The helper was started to ask, so it was seen too.
      look();
      return { status: 200, body: view() };
    },
  };
}
