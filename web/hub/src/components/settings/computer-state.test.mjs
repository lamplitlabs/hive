import assert from "node:assert/strict";
import { test } from "node:test";
import {
  ASK_NOTE,
  CAUTION,
  GRANTS,
  INTRO,
  MODES,
  NOT_CHECKED,
  NOT_CHECKED_YET,
  OFF_NOTE,
  PERMISSIONS_NOTE,
  REMOTE,
  addApp,
  addProject,
  allowChanges,
  allowEntries,
  appChoices,
  appName,
  appsNote,
  askFailedLine,
  canAddApp,
  canCheck,
  checkFailedLine,
  checkFailure,
  checkedLine,
  grantRow,
  grantView,
  isRemote,
  needsFirstCheck,
  permissionsNote,
  helperView,
  modeLabel,
  modeNote,
  modeOf,
  parseAllow,
  projectsToAdd,
  refusedReason,
  removeApp,
  removeProject,
  renderAllow,
} from "./computer-state.ts";

const APPS = [
  { id: "com.apple.Safari", name: "Safari", running: true, refused: "" },
  { id: "com.apple.Notes", name: "Notes", running: true, refused: "" },
  { id: "com.apple.iWork.Pages", name: "Pages", running: false, refused: "" },
  { id: "com.apple.Terminal", name: "Terminal", running: true, refused: "Terminal" },
  { id: "com.1password.1password", name: "1Password", running: true, refused: "1Password" },
];

test("the allow value round-trips, in the order it was written", () => {
  const value = "zeta=com.apple.Notes|com.apple.Safari, alpha=com.apple.Safari";
  const entries = parseAllow(value);
  assert.deepEqual(entries, [
    { project: "zeta", apps: ["com.apple.Notes", "com.apple.Safari"] },
    { project: "alpha", apps: ["com.apple.Safari"] },
  ]);
  assert.equal(renderAllow(entries), value);
  assert.equal(renderAllow(parseAllow(renderAllow(entries))), value);
});

test("the value is read leniently: new lines, spaces, repeats and empty parts", () => {
  assert.deepEqual(parseAllow("a = com.apple.Safari | com.apple.Notes \n b=com.apple.Safari,, ,a=com.apple.Notes|com.apple.Mail"), [
    { project: "a", apps: ["com.apple.Safari", "com.apple.Notes", "com.apple.Mail"] },
    { project: "b", apps: ["com.apple.Safari"] },
  ]);
  // The same app in another case is one app, as the store compares them.
  assert.deepEqual(parseAllow("a=com.apple.Safari|COM.APPLE.SAFARI"), [{ project: "a", apps: ["com.apple.Safari"] }]);
  assert.deepEqual(parseAllow(""), []);
  assert.deepEqual(parseAllow(null), []);
  assert.deepEqual(parseAllow("no-equals-sign, =com.apple.Safari"), []);
});

test("a project with no apps is left out of the value", () => {
  assert.deepEqual(parseAllow("a=, b=com.apple.Safari"), [{ project: "b", apps: ["com.apple.Safari"] }]);
  assert.equal(renderAllow([{ project: "a", apps: [] }, { project: "b", apps: ["com.apple.Safari"] }]), "b=com.apple.Safari");
  assert.equal(renderAllow([{ project: "a", apps: [] }]), "");
});

test("the hub's allow object reads as the same entries", () => {
  assert.deepEqual(allowEntries({ "demo-app": ["com.apple.Safari", "com.apple.Notes"], blog: [] }), [{ project: "demo-app", apps: ["com.apple.Safari", "com.apple.Notes"] }]);
  assert.deepEqual(allowEntries(null), []);
  assert.deepEqual(allowEntries(undefined), []);
});

test("adding an app keeps the order and never repeats one", () => {
  let e = parseAllow("a=com.apple.Safari");
  e = addApp(e, APPS, "a", "com.apple.Notes");
  assert.deepEqual(e, [{ project: "a", apps: ["com.apple.Safari", "com.apple.Notes"] }]);
  assert.deepEqual(addApp(e, APPS, "a", "com.apple.Safari"), e);
  assert.deepEqual(addApp(e, APPS, "a", "COM.apple.safari"), e);
  assert.equal(canAddApp(e, APPS, "a", "com.apple.Notes"), false);
  assert.equal(canAddApp(e, APPS, "a", "com.apple.iWork.Pages"), true);
  // An app on a project that has no entry yet starts one, at the end.
  assert.deepEqual(addApp(e, APPS, "b", "com.apple.Safari"), [...e, { project: "b", apps: ["com.apple.Safari"] }]);
  assert.equal(canAddApp(e, APPS, "", "com.apple.Safari"), false);
  assert.equal(canAddApp(e, APPS, "a", "  "), false);
});

test("a never-allowed app cannot be added", () => {
  const e = parseAllow("a=com.apple.Safari");
  assert.equal(canAddApp(e, APPS, "a", "com.apple.Terminal"), false);
  assert.equal(canAddApp(e, APPS, "a", "com.1password.1password"), false);
  assert.deepEqual(addApp(e, APPS, "a", "com.apple.Terminal"), e);
  assert.deepEqual(addApp(e, APPS, "b", "com.1password.1password"), e);
  assert.equal(renderAllow(addApp(e, APPS, "a", "com.apple.Terminal")), "a=com.apple.Safari");
});

test("removing an app keeps the project on the card until saved, and saving drops it", () => {
  const e = removeApp(parseAllow("a=com.apple.Safari, b=com.apple.Notes|com.apple.Safari"), "a", "com.apple.Safari");
  assert.deepEqual(e, [
    { project: "a", apps: [] },
    { project: "b", apps: ["com.apple.Notes", "com.apple.Safari"] },
  ]);
  assert.equal(renderAllow(e), "b=com.apple.Notes|com.apple.Safari");
  assert.deepEqual(removeApp(e, "b", "com.apple.notes")[1].apps, ["com.apple.Safari"]);
});

test("projects are added once, at the end, and removed whole", () => {
  const e = parseAllow("a=com.apple.Safari");
  const more = addProject(e, "b");
  assert.deepEqual(more, [...e, { project: "b", apps: [] }]);
  assert.deepEqual(addProject(more, "b"), more);
  assert.deepEqual(addProject(more, ""), more);
  assert.deepEqual(removeProject(more, "a"), [{ project: "b", apps: [] }]);
  assert.deepEqual(projectsToAdd(["a", "b", "c"], more), ["c"]);
  assert.deepEqual(projectsToAdd(["a", "b"], more), []);
});

test("an app shows its name, or its bundle id when the list does not hold it", () => {
  assert.equal(appName(APPS, "com.apple.Safari"), "Safari");
  assert.equal(appName(APPS, "com.example.Unknown"), "com.example.Unknown");
  assert.equal(appName([{ id: "com.example.Blank", name: " ", running: false, refused: "" }], "com.example.Blank"), "com.example.Blank");
});

test("a refused app says why it can never be picked", () => {
  assert.equal(refusedReason(APPS[3]), "Terminal is never allowed: an agent typing there would run commands outside every rule");
  assert.equal(refusedReason({ name: "iTerm", refused: "iTerm2" }), "ITerm2 is never allowed: an agent typing there would run commands outside every rule");
  assert.equal(refusedReason(APPS[4]), "1Password is never allowed: it holds your passwords and sign-ins");
  assert.equal(refusedReason({ name: "Keychain Access", refused: "Keychain Access" }), "Keychain Access is never allowed: it holds your passwords and sign-ins");
  assert.match(refusedReason({ name: "System Settings", refused: "System Settings" }), /change this Mac's settings and permissions$/);
  assert.match(refusedReason({ name: "Hive", refused: "Hive" }), /approve its own actions$/);
  assert.match(refusedReason({ name: "Script Editor", refused: "Script Editor" }), /run scripts outside every rule$/);
  assert.equal(refusedReason(APPS[0]), "");
});

test("the picker lists what is not picked yet, with refused apps disabled", () => {
  const choices = appChoices(parseAllow("a=com.apple.Safari"), APPS, "a");
  assert.deepEqual(
    choices.map((c) => c.id),
    ["com.apple.Notes", "com.apple.iWork.Pages", "com.apple.Terminal", "com.1password.1password"],
  );
  assert.deepEqual(choices[0], { id: "com.apple.Notes", name: "Notes", note: "com.apple.Notes", disabled: false, running: true });
  assert.equal(choices[1].note, "com.apple.iWork.Pages · not running");
  assert.equal(choices[2].disabled, true);
  assert.equal(choices[2].note, "Terminal is never allowed: an agent typing there would run commands outside every rule");
  assert.equal(choices[3].disabled, true);
  // A project with no entry yet is offered everything.
  assert.equal(appChoices([], APPS, "b").length, APPS.length);
});

test("the confirm dialog says what saving changes, per project", () => {
  const before = parseAllow("a=com.apple.Safari, b=com.apple.Notes");
  assert.deepEqual(allowChanges(before, addApp(before, APPS, "a", "com.apple.Notes"), APPS), ["a: add Notes."]);
  assert.deepEqual(allowChanges(before, removeApp(before, "b", "com.apple.Notes"), APPS), ["b: no computer use any more."]);
  assert.deepEqual(allowChanges(before, addApp(addProject(before, "c"), APPS, "c", "com.apple.Safari"), APPS), ["c: agents may use Safari."]);
  assert.deepEqual(allowChanges(before, removeProject(before, "a"), APPS), ["a: no computer use any more."]);
  const swapped = addApp(removeApp(before, "a", "com.apple.Safari"), APPS, "a", "com.example.Unknown");
  assert.deepEqual(allowChanges(before, swapped, APPS), ["a: add com.example.Unknown; remove Safari."]);
  assert.deepEqual(allowChanges(before, before, APPS), []);
});

test("each mode has a label and says what it does", () => {
  assert.deepEqual(
    MODES.map((m) => [m.value, m.label]),
    [
      ["off", "Off"],
      ["ask", "Ask every time"],
      ["on", "On"],
    ],
  );
  assert.equal(modeOf("ask"), "ask");
  assert.equal(modeOf("on"), "on");
  assert.equal(modeOf("anything"), "off");
  assert.equal(modeOf(undefined), "off");
  assert.equal(modeLabel("ask"), "Ask every time");
  assert.equal(modeNote("ask"), "Every action waits for your OK, also in a session set to Auto.");
  assert.equal(modeNote("on"), "Actions inside the apps you picked run without asking.");
  assert.equal(modeNote("off"), "Agents cannot see or control anything on this Mac.");
});

test("each helper state gets its words and its button", () => {
  const missing = helperView({ state: "missing", detail: "" });
  assert.equal(missing.status, "Not set up");
  assert.equal(missing.action, "Set up");
  assert.match(missing.detail, /holds the two macOS permissions/);

  const ready = helperView({ state: "ready", detail: "" });
  assert.equal(ready.status, "Ready");
  assert.equal(ready.action, "");
  assert.equal(ready.tone, "ok");

  const differs = helperView({ state: "differs", detail: "" });
  assert.equal(differs.status, "Not the helper this Hive builds");
  // One sentence for every cause the hub reports as `differs`, and what Hive does about it.
  assert.match(differs.detail, /another version of Hive or of Xcode built it, or the program was changed/);
  assert.match(differs.detail, /Hive does not start it/);
  assert.equal(differs.action, "Set up again");

  const tools = helperView({ state: "no_toolchain", detail: "" });
  assert.match(tools.status, /Xcode's command line tools/);
  assert.equal(tools.command, "xcode-select --install");
  assert.equal(tools.action, "");

  const failed = helperView({ state: "failed", detail: "swiftc exited 1" });
  assert.equal(failed.detail, "swiftc exited 1");
  assert.equal(failed.tone, "bad");
  assert.equal(failed.action, "Set up again");
  assert.equal(helperView({ state: "failed", detail: " " }).detail, "Hive could not build the helper.");

  // A state this console does not know, or none at all, reads as not set up.
  assert.equal(helperView({ state: "later" }).action, "Set up");
  assert.equal(helperView(null).status, "Not set up");
});

test("each grant state gets its words", () => {
  assert.deepEqual(grantView(true), { tone: "ok", status: "Granted", note: "", canAsk: false });
  assert.deepEqual(grantView(false), { tone: "warn", status: "Not granted", note: "", canAsk: true });
  assert.deepEqual(grantView(null), { tone: "neutral", status: "Not checked", note: NOT_CHECKED, canAsk: false });
  assert.equal(grantView(undefined).status, "Not checked");
  assert.equal(NOT_CHECKED, "Checked once the helper is set up and the mode is not Off.");
  assert.deepEqual(
    GRANTS.map((g) => [g.what, g.title, g.purpose]),
    [
      ["screen", "Screen Recording", "to see"],
      ["accessibility", "Accessibility", "to click and type"],
    ],
  );
});

test("the card's standing words name the helper and the risk", () => {
  assert.match(INTRO, /see and control the apps you pick/);
  assert.match(INTRO, /asks you once per session/);
  assert.match(ASK_NOTE, /Hive Computer Use/);
  assert.match(ASK_NOTE, /Check again/);
  assert.match(CAUTION, /approve its own actions/);
});

const state = (over = {}) => ({
  supported: true,
  mode: "ask",
  allow: {},
  helper: { state: "ready", detail: "", path: "" },
  grants: { screen: null, accessibility: null },
  checked_at: null,
  apps: [],
  projects: [],
  ...over,
});
const helperIn = (s) => ({ state: s, detail: "", path: "" });

test("the card checks once on its own only when nothing was checked and a check can see something", () => {
  assert.equal(needsFirstCheck(state()), true);
  assert.equal(needsFirstCheck(state({ mode: "on" })), true);
  // Already checked: reading the card again starts nothing.
  assert.equal(needsFirstCheck(state({ checked_at: "2026-10-18T10:00:00Z", grants: { screen: true, accessibility: false } })), false);
  // Off, no helper, another build's helper, not a Mac, nothing loaded: Hive would not start the helper.
  assert.equal(needsFirstCheck(state({ mode: "off" })), false);
  for (const s of ["missing", "differs", "no_toolchain", "failed"]) assert.equal(needsFirstCheck(state({ helper: helperIn(s) })), false, s);
  assert.equal(needsFirstCheck(state({ supported: false })), false);
  assert.equal(needsFirstCheck(null), false);
  assert.equal(canCheck(state()), true);
  assert.equal(canCheck(state({ mode: "off" })), false);
  // A hub that sends no checked_at at all reads as never checked.
  const older = state();
  delete older.checked_at;
  assert.equal(needsFirstCheck(older), true);
});

test("a permission row says what the last check saw, and why when there was none", () => {
  const seen = state({ checked_at: "2026-10-18T10:00:00Z", grants: { screen: true, accessibility: false } });
  assert.deepEqual(grantRow(seen, "screen"), { tone: "ok", status: "Granted", note: "", canAsk: false });
  assert.deepEqual(grantRow(seen, "accessibility"), { tone: "warn", status: "Not granted", note: "", canAsk: true });
  // Never checked, and a check could see it: say so and point at the button.
  assert.deepEqual(grantRow(state(), "screen"), { tone: "neutral", status: "Not checked", note: NOT_CHECKED_YET, canAsk: false });
  // While the check runs the row says that, and what was seen before stays.
  assert.deepEqual(grantRow(state(), "screen", true), { tone: "neutral", status: "Checking…", note: "", canAsk: false });
  assert.equal(grantRow(seen, "screen", true).status, "Granted");
  // A check that just failed is told once under the rows, so the row only says Not checked.
  assert.deepEqual(grantRow(state(), "screen", false, true), { tone: "neutral", status: "Not checked", note: "", canAsk: false });
  assert.equal(grantRow(state({ mode: "off" }), "screen", false, true).note, NOT_CHECKED);
  // Never checked and Hive would not start the helper: the standing reason.
  assert.equal(grantRow(state({ mode: "off" }), "screen").note, NOT_CHECKED);
  assert.equal(grantRow(state({ helper: helperIn("missing") }), "accessibility").note, NOT_CHECKED);
  // The hub sends no grant under Off; should one come all the same, it is shown without Ask macOS: Hive asks for nothing while Off.
  const off = { ...seen, mode: "off" };
  assert.deepEqual(grantRow(off, "screen"), { tone: "ok", status: "Granted", note: "", canAsk: false });
  assert.deepEqual(grantRow(off, "accessibility"), { tone: "warn", status: "Not granted", note: "", canAsk: false });
  assert.equal(grantRow(null, "screen").status, "Not checked");
});

test("the card says when it last checked, and why no app is listed", () => {
  assert.equal(checkedLine("2026-10-18T10:00:00Z", "5 minutes ago"), "Last checked 5 minutes ago");
  assert.equal(checkedLine("2026-10-18T10:00:00Z", "just now"), "Last checked just now");
  assert.equal(checkedLine(null, ""), "");
  assert.equal(checkedLine(undefined, "just now"), "");
  assert.equal(appsNote(state({ apps: APPS })), "");
  assert.equal(appsNote(state({ checked_at: "2026-10-18T10:00:00Z" })), "");
  assert.equal(appsNote(state()), "The apps open on this Mac are listed after a check. Press Check again.");
  // The apps already allowed are listed before any check, by their bundle id: that is not this Mac seen.
  assert.equal(appsNote(state({ apps: [{ id: "com.apple.Safari", name: "com.apple.Safari", running: false, refused: "" }] })), "The apps open on this Mac are listed after a check. Press Check again.");
  assert.equal(appsNote(state(), true), "Looking for the apps open on this Mac…");
  assert.equal(appsNote(state({ mode: "off" })), "The apps open on this Mac are listed once the helper is set up and the mode is not Off.");
  assert.equal(appsNote(state({ helper: helperIn("missing") })), "The apps open on this Mac are listed once the helper is set up and the mode is not Off.");
});

test("the permissions caution shows once there is a helper, also while Off", () => {
  const words =
    "macOS gives these two permissions to the helper on this Mac, not to one session. Hive's rules stop an agent's mistakes. They do not stop an agent that sets out to break the helper from its own shell. To take the permissions away, remove Hive Computer Use from Screen Recording and from Accessibility in System Settings, Privacy & Security.";
  const off = "Off stops Hive from using the helper; the two macOS permissions stay granted until you remove them.";
  assert.equal(PERMISSIONS_NOTE, words);
  assert.equal(OFF_NOTE, off);
  assert.equal(permissionsNote(state()), words);
  assert.equal(permissionsNote(state({ mode: "on" })), words);
  assert.equal(permissionsNote(state({ mode: "off" })), off + " " + words);
  // Every helper state but missing: a helper that was built once may still hold the permissions.
  for (const s of ["ready", "differs", "no_toolchain", "failed"]) {
    assert.equal(permissionsNote(state({ helper: helperIn(s) })), words, s);
    assert.equal(permissionsNote(state({ helper: helperIn(s), mode: "off" })), off + " " + words, s);
  }
  // No helper yet, or not a Mac: nothing holds a permission.
  assert.equal(permissionsNote(state({ helper: helperIn("missing") })), "");
  assert.equal(permissionsNote(state({ helper: helperIn("missing"), mode: "off" })), "");
  assert.equal(permissionsNote(state({ supported: false })), "");
  assert.equal(permissionsNote(null), "");
});

test("a 403 on the card's read is the console at the team's address, not Hive out of reach", () => {
  assert.equal(isRemote(403), true);
  for (const s of [0, 401, 404, 500, 503, undefined, null]) assert.equal(isRemote(s), false, String(s));
  assert.equal(REMOTE.title, "Computer use is set up on the Mac that runs Hive");
  assert.match(REMOTE.body, /your team's address/);
  assert.match(REMOTE.body, /Open the console on the Mac itself/);
});

test("a check that could not start the helper says why, in the permissions block", () => {
  const ready = state();
  const failed = state({ helper: { state: "failed", detail: "the helper did not answer within 20 seconds", path: "" } });
  assert.equal(checkFailure(ready, failed), "the helper did not answer within 20 seconds");
  assert.equal(checkFailure(ready, state({ helper: { state: "failed", detail: "  ", path: "" } })), "The helper did not start.");
  // The check went through.
  assert.equal(checkFailure(ready, state({ checked_at: "2026-10-18T10:00:00Z" })), "");
  // The helper was not ready before: failed is its own state, told in its block.
  assert.equal(checkFailure(failed, failed), "");
  assert.equal(checkFailure(state({ helper: helperIn("missing") }), failed), "");
  assert.equal(checkFailure(null, failed), "");
  assert.equal(checkFailure(ready, null), "");
  // Said as one sentence, whether or not the reason ends in a full stop.
  assert.equal(checkFailedLine("the helper did not answer within 20 seconds"), "Hive couldn't check the permissions: the helper did not answer within 20 seconds. Press Check again.");
  assert.equal(checkFailedLine("Hive is not reachable."), "Hive couldn't check the permissions: Hive is not reachable. Press Check again.");
  assert.equal(checkFailedLine("  "), "");
  assert.equal(checkFailedLine(null), "");
  assert.equal(askFailedLine("the helper did not start"), "Hive couldn't ask macOS: the helper did not start. Press Ask macOS again.");
  assert.equal(askFailedLine(""), "");
});
