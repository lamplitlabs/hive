import assert from "node:assert/strict";
import { test } from "node:test";
import {
  CAUTION,
  DRAFT_DROPPED,
  GRANTS,
  INTRO,
  MODES,
  NOT_FOUND,
  NOT_INSTALLED,
  NO_APPS,
  NO_PROJECTS,
  OWN_BROWSER,
  OWN_BROWSER_MAYBE,
  PERMISSIONS_NOTE,
  REMOTE,
  SEVERAL,
  addProject,
  allowChanges,
  allowEntries,
  aimsWith,
  appFace,
  appLabel,
  applyPicks,
  appsNote,
  browserMark,
  browserName,
  browserWarning,
  bundleIdShaped,
  canCheck,
  cautionLine,
  checkFailure,
  checkedLine,
  consoleBrowser,
  draftNow,
  enterTicks,
  iconPath,
  isBrowser,
  isRemote,
  needsFirstCheck,
  modeLabel,
  modeNote,
  modeOf,
  parseAllow,
  pickedLine,
  pickerEmpty,
  pickerGroups,
  pickerSub,
  projectFace,
  projectsToAdd,
  refusedReason,
  removeApp,
  removeProject,
  projectSlugShaped,
  renderAllow,
  saveRefusal,
  sameAsSaved,
  saveWarning,
  searchRank,
  sharesName,
  togglePick,
  typedId,
  unsavedCount,
  unsavedLine,
  CHECKING,
  GIVE_UP_MS,
  IDLE,
  MISSES,
  NOTHING_DONE,
  PANES,
  PERMISSIONS_SUMMARY,
  SETUP_HINT,
  SETUP_TITLE,
  WAIT_MS,
  buildTrouble,
  checkTrouble,
  gaveUpLine,
  hiveWarning,
  openLabel,
  runSetup,
  setupButton,
  setupDone,
  setupLine,
  setupMove,
  setupSteps,
  setupTrouble,
  stopTrouble,
  cardState,
  unclearedLine,
  canPress,
  PRESS_AGAIN_MS,
  mayPressAgain,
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

test("a refused app says why it can never be picked", () => {
  assert.equal(refusedReason(APPS[3]), "Terminal is never allowed: an agent typing there would run commands outside every rule");
  assert.equal(refusedReason({ name: "iTerm", refused: "iTerm2" }), "iTerm2 is never allowed: an agent typing there would run commands outside every rule");
  assert.equal(refusedReason({ name: "kitty", refused: "kitty" }), "Kitty is never allowed: an agent typing there would run commands outside every rule");
  assert.equal(refusedReason(APPS[4]), "1Password is never allowed: it holds your passwords and sign-ins");
  assert.equal(refusedReason({ name: "Keychain Access", refused: "Keychain Access" }), "Keychain Access is never allowed: it holds your passwords and sign-ins");
  assert.match(refusedReason({ name: "System Settings", refused: "System Settings" }), /change this Mac's settings and permissions$/);
  assert.match(refusedReason({ name: "Hive", refused: "Hive" }), /approve its own actions$/);
  assert.match(refusedReason({ name: "Script Editor", refused: "Script Editor" }), /run scripts outside every rule$/);
  // Each kind the store names says what is true of it: an editor holds no passwords.
  assert.equal(refusedReason({ name: "Xcode", refused: "Xcode" }), "Xcode is never allowed: it has a terminal of its own, where an agent would run commands outside every rule");
  for (const name of ["Visual Studio Code", "Cursor", "Zed", "a JetBrains IDE", "Emacs"]) assert.match(refusedReason({ name, refused: name }), /it has a terminal of its own/, name);
  assert.match(refusedReason({ name: "IntelliJ IDEA", refused: "a JetBrains IDE" }), /^A JetBrains IDE is never allowed: /);
  for (const name of ["Automator", "Shortcuts"]) assert.match(refusedReason({ name, refused: name }), /run scripts outside every rule$/, name);
  assert.equal(refusedReason({ name: "Finder", refused: "Finder" }), "Finder is never allowed: it opens any program on this Mac");
  assert.match(refusedReason({ name: "Screen Sharing", refused: "Screen Sharing" }), /a window onto another computer/);
  assert.equal(refusedReason({ name: "loginwindow", refused: "the login window" }), "The login window is never allowed: it is where your password is typed");
  for (const name of ["Bitwarden", "Passwords", "Proton Pass", "Strongbox"]) assert.match(refusedReason({ name, refused: name }), /it holds your passwords and sign-ins$/, name);
  assert.equal(refusedReason(APPS[0]), "");
});

// A Mac as the hub lists it: every installed app by name, the allowed app
// that is not installed, an id two apps carry, and two apps of one name.
const app = (id, name, over = {}) => ({ id, name, running: false, installed: true, icon: true, several: false, refused: "", ...over });
const MAC = [
  app("com.1password.1password", "1Password", { refused: "1Password" }),
  app("com.apple.iCal", "Calendar"),
  app("com.example.Calendar", "calendar"),
  app("com.bohemiancoding.sketch3", "com.bohemiancoding.sketch3", { installed: false, icon: false }),
  app("com.figma.Desktop", "Figma", { running: true }),
  app("com.google.Chrome", "Google Chrome"),
  app("com.apple.mail", "Mail"),
  app("com.microsoft.edgemac", "Microsoft Edge"),
  app("com.apple.Notes", "Notes", { running: true }),
  app("org.videolan.vlc", "org.videolan.vlc", { icon: false, several: true }),
  app("com.apple.iWork.Pages", "Pages"),
  app("com.apple.Safari", "Safari", { running: true }),
  app("com.apple.systempreferences", "System Settings", { refused: "System Settings" }),
  app("com.apple.Terminal", "Terminal", { running: true, refused: "Terminal" }),
];
const EDGE = "com.microsoft.edgemac";
const ids = (group) => group.rows.map((r) => r.id);

test("a project is shown by its name, and by its slug too only where they differ", () => {
  const names = { "amistio-template": "Hive", blog: "blog", shop: "Shop", empty: "  " };
  assert.deepEqual(projectFace(names, "amistio-template"), { name: "Hive", slug: "amistio-template" });
  assert.deepEqual(projectFace(names, "blog"), { name: "blog", slug: "" });
  // The same word in another case says nothing new.
  assert.deepEqual(projectFace(names, "shop"), { name: "Shop", slug: "" });
  // A slug the hub sent no name for is shown by its slug.
  assert.deepEqual(projectFace(names, "other"), { name: "other", slug: "" });
  assert.deepEqual(projectFace(names, "empty"), { name: "empty", slug: "" });
  assert.deepEqual(projectFace(undefined, "blog"), { name: "blog", slug: "" });
  assert.deepEqual(projectFace(null, "blog"), { name: "blog", slug: "" });
  // A slug that every object has a key for, with no name of its own: its slug, not a crash.
  for (const slug of ["constructor", "toString", "__proto__", "hasOwnProperty", "valueOf"]) {
    assert.deepEqual(projectFace({}, slug), { name: slug, slug: "" }, slug);
    assert.deepEqual(projectFace(names, slug), { name: slug, slug: "" }, slug);
  }
  assert.deepEqual(projectFace({ constructor: "Builder" }, "constructor"), { name: "Builder", slug: "constructor" });
  // A name that is not a string is no name.
  for (const odd of [7, null, {}, ["x"], true]) assert.deepEqual(projectFace({ blog: odd }, "blog"), { name: "blog", slug: "" });
});

test("two listed apps of one name are told apart by their ids", () => {
  // Whatever the case of the name.
  assert.equal(sharesName(MAC, "com.apple.iCal"), true);
  assert.equal(sharesName(MAC, "com.example.Calendar"), true);
  assert.equal(sharesName(MAC, "COM.APPLE.ICAL"), true);
  assert.equal(sharesName(MAC, "com.apple.Safari"), false);
  // An app shown by its id is already told apart, and one that is not listed has no twin.
  assert.equal(sharesName(MAC, "org.videolan.vlc"), false);
  assert.equal(sharesName(MAC, "com.bohemiancoding.sketch3"), false);
  assert.equal(sharesName(MAC, "com.example.Unknown"), false);
  assert.equal(sharesName([], "com.apple.Safari"), false);
  // A look-alike: both carry their id on the main line, in the chip, the picker and the sentence.
  const fake = [...MAC, app("com.evil.Safari", "Safari")];
  assert.deepEqual([appFace(fake, "com.apple.Safari").twin, appFace(fake, "com.evil.Safari").twin], ["com.apple.Safari", "com.evil.Safari"]);
  assert.equal(appLabel(fake, "com.evil.Safari"), "Safari (com.evil.Safari)");
  assert.equal(appLabel(MAC, "com.apple.Safari"), "Safari");
  assert.equal(appLabel(MAC, "com.example.Calendar"), "calendar (com.example.Calendar)");
});

test("a chip shows the app's picture and name, and says what the owner should know of it", () => {
  assert.deepEqual(appFace(MAC, "com.apple.Safari"), { id: "com.apple.Safari", name: "Safari", twin: "", note: "", warning: "", icon: "computer/icon?id=com.apple.Safari", title: "com.apple.Safari" });
  // Allowed and not installed: by its id, without a picture, and it says so.
  assert.deepEqual(appFace(MAC, "com.bohemiancoding.sketch3"), { id: "com.bohemiancoding.sketch3", name: "com.bohemiancoding.sketch3", twin: "", note: NOT_INSTALLED, warning: "", icon: "", title: "com.bohemiancoding.sketch3 · not installed" });
  // Several apps carry the id: the name is not trusted, so the id, no picture and why.
  const several = appFace([app("org.videolan.vlc", "VLC", { several: true })], "org.videolan.vlc");
  assert.deepEqual([several.name, several.note, several.icon], ["org.videolan.vlc", SEVERAL, ""]);
  assert.equal(SEVERAL, "several apps on this Mac carry this id");
  // An id the list does not hold (typed by hand, not saved yet) reads as not installed.
  assert.deepEqual([appFace(MAC, "com.example.app").name, appFace(MAC, "com.example.app").note], ["com.example.app", NOT_INSTALLED]);
  // A name of spaces is no name: the id stands in for it.
  assert.equal(appFace([app("com.example.Blank", " ")], "com.example.Blank").name, "com.example.Blank");
  // `installed`, `icon` and `several` are optional, and absent reads as false: not installed, no picture asked for, the name trusted.
  const bare = appFace([{ id: "com.apple.Safari", name: "Safari", running: false, refused: "" }], "com.apple.Safari");
  assert.deepEqual([bare.name, bare.note, bare.icon], ["Safari", NOT_INSTALLED, ""]);
  // An app the helper saw open is on this Mac, whatever folder it runs from: it is not called "not installed".
  const open = appFace([{ id: "com.example.Portable", name: "Portable", running: true, installed: false, refused: "" }], "com.example.Portable");
  assert.deepEqual([open.name, open.note, open.icon], ["Portable", "", ""]);
  // The browser this console is open in is marked, whatever the case of the id.
  const own = appFace(MAC, "com.microsoft.edgemac", "COM.MICROSOFT.EDGEMAC");
  assert.deepEqual([own.warning, own.title], [OWN_BROWSER, "com.microsoft.edgemac · This console is open in this browser"]);
  assert.equal(appFace(MAC, "com.apple.Safari", EDGE).warning, "");
});

test("a picture is asked for only when the hub has one", () => {
  assert.equal(iconPath({ id: "com.apple.Safari", icon: true }), "computer/icon?id=com.apple.Safari");
  assert.equal(iconPath({ id: "com.apple.Safari", icon: false }), "");
  assert.equal(iconPath({ id: "com.apple.Safari" }), "");
  assert.equal(iconPath({ id: "org.videolan.vlc", icon: true, several: true }), "");
  assert.equal(iconPath(undefined), "");
  // The id is sent as one query value.
  assert.equal(iconPath({ id: "com.example.a&b=c", icon: true }), "computer/icon?id=com.example.a%26b%3Dc");
});

const MAC_UA = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) ";
const CHROME_UA = MAC_UA + "AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

test("the console's own browser is worked out from the user agent, and is none when unsure", () => {
  assert.equal(consoleBrowser(CHROME_UA + " Edg/131.0.0.0"), "com.microsoft.edgemac");
  assert.equal(consoleBrowser(CHROME_UA), "com.google.Chrome");
  assert.equal(consoleBrowser(MAC_UA + "AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.1 Safari/605.1.15"), "com.apple.Safari");
  assert.equal(consoleBrowser("Mozilla/5.0 (Macintosh; Intel Mac OS X 10.15; rv:133.0) Gecko/20100101 Firefox/133.0"), "org.mozilla.firefox");

  // Safari only with both Version/ and Safari/ and neither Chrome nor Edg.
  assert.equal(consoleBrowser(MAC_UA + "AppleWebKit/605.1.15 (KHTML, like Gecko) Safari/605.1.15"), "");
  assert.equal(consoleBrowser(MAC_UA + "AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.1"), "");
  // A web view inside an app, Hive's own Mac app among them, is no browser on the list.
  assert.equal(consoleBrowser(MAC_UA + "AppleWebKit/605.1.15 (KHTML, like Gecko)"), "");
  assert.equal(consoleBrowser(CHROME_UA.replace("Chrome/131.0.0.0", "hive/1.4.0 Chrome/128.0.0.0 Electron/32.0.0")), "");
  // The browsers built on Chrome that say so are not Chrome.
  for (const tail of [" OPR/115.0.0.0", " Vivaldi/7.0.3495.27", " YaBrowser/24.10.0 Yowser/2.5", " Brave/131", " DuckDuckGo/7"]) assert.equal(consoleBrowser(CHROME_UA + tail), "", tail);
  assert.equal(consoleBrowser(CHROME_UA.replace("Chrome/", "HeadlessChrome/")), "");
  assert.equal(consoleBrowser(MAC_UA + "AppleWebKit/537.36 (KHTML, like Gecko) Chromium/131.0.0.0 Chrome/131.0.0.0 Safari/537.36"), "");
  // Some send Chrome's user agent to the letter: what the browser says of itself beside it decides.
  assert.equal(consoleBrowser(CHROME_UA, ["Chromium", "Google Chrome", "Not_A Brand"]), "com.google.Chrome");
  assert.equal(consoleBrowser(CHROME_UA, ["Chromium", "Brave", "Not_A Brand"]), "");
  assert.equal(consoleBrowser(CHROME_UA, ["Chromium", "Not_A Brand"]), "");
  assert.equal(consoleBrowser(CHROME_UA, []), "com.google.Chrome");
  // Edge and Firefox name themselves in the user agent, whatever else is said.
  assert.equal(consoleBrowser(CHROME_UA + " Edg/131.0.0.0", ["Chromium", "Microsoft Edge"]), "com.microsoft.edgemac");
  assert.equal(consoleBrowser(CHROME_UA + " EdgA/131.0.0.0"), "");
  // The apps are this Mac's: a browser on a phone or on another system is not one of them.
  assert.equal(consoleBrowser("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36 Edg/131.0.0.0"), "");
  assert.equal(consoleBrowser("Mozilla/5.0 (X11; Linux x86_64; rv:133.0) Gecko/20100101 Firefox/133.0"), "");
  assert.equal(consoleBrowser("Mozilla/5.0 (iPhone; CPU iPhone OS 18_1 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.1 Mobile/15E148 Safari/604.1"), "");
  assert.equal(consoleBrowser(MAC_UA + "AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.1 Mobile/15E148 Safari/604.1"), "");
  for (const none of ["", null, undefined, "curl/8.7.1", "Mozilla/5.0"]) assert.equal(consoleBrowser(none), "");
});

test("the caution names the console's browser when it is known", () => {
  assert.equal(isBrowser(EDGE, "com.microsoft.EdgeMac"), true);
  assert.equal(isBrowser(EDGE, "com.apple.Safari"), false);
  assert.equal(isBrowser("", ""), false);
  assert.equal(isBrowser(null, "com.apple.Safari"), false);
  // The name this Mac lists, else the name everybody uses.
  assert.equal(browserName(MAC, EDGE), "Microsoft Edge");
  assert.equal(browserName([app("com.google.Chrome", "Chrome")], "com.google.Chrome"), "Chrome");
  assert.equal(browserName([], "org.mozilla.firefox"), "Firefox");
  assert.equal(browserName([app("com.apple.Safari", "com.apple.Safari", { several: true })], "com.apple.Safari"), "Safari");
  assert.equal(browserName(MAC, ""), "");
  assert.equal(browserName(MAC, "com.example.browser"), "");
});

test("a browser is a family of apps: every one of them is marked, and one is named only when there is one", () => {
  const CHROME = "com.google.Chrome";
  const SAFARI = "com.apple.Safari";
  const FIREFOX = "org.mozilla.firefox";
  // The family's own id, that id with a word after it, and its kin; whatever the case.
  for (const id of ["com.google.Chrome", "com.google.chrome", "com.google.Chrome.canary", "com.google.Chrome.beta", "com.google.Chrome.dev"]) assert.equal(isBrowser(CHROME, id), true, id);
  for (const id of ["com.microsoft.edgemac", "com.microsoft.edgemac.Beta", "com.microsoft.edgemac.Dev", "com.microsoft.edgemac.Canary"]) assert.equal(isBrowser(EDGE, id), true, id);
  for (const id of ["com.apple.Safari", "com.apple.SafariTechnologyPreview", "com.apple.safaritechnologypreview"]) assert.equal(isBrowser(SAFARI, id), true, id);
  for (const id of ["org.mozilla.firefox", "org.mozilla.firefoxdeveloperedition", "org.mozilla.nightly"]) assert.equal(isBrowser(FIREFOX, id), true, id);
  // Not of the family: another vendor's app, an id that only begins alike, another family's kin.
  for (const [browser, id] of [
    [CHROME, "com.google.Chromecast"],
    [CHROME, "com.google.ChromeRemoteDesktop"],
    [CHROME, "com.google.Keystone"],
    [CHROME, "org.chromium.Chromium"],
    [CHROME, "com.brave.Browser"],
    [SAFARI, "com.apple.SafariPlatformSupport"],
    [SAFARI, "com.apple.Notes"],
    [SAFARI, "org.mozilla.nightly"],
    [FIREFOX, "org.mozilla.thunderbird"],
    [FIREFOX, "com.apple.SafariTechnologyPreview"],
    [EDGE, "com.microsoft.Outlook"],
  ])
    assert.equal(isBrowser(browser, id), false, browser + " " + id);

  const chrome = app("com.google.Chrome", "Google Chrome");
  const canary = app("com.google.Chrome.canary", "Google Chrome Canary");
  // One app of the family on this Mac: it is the one, by its name here.
  assert.equal(browserName([canary], CHROME), "Google Chrome Canary");
  assert.equal(browserMark([canary], CHROME, canary.id), OWN_BROWSER);
  assert.equal(cautionLine([canary], CHROME), CAUTION + " This console is open in Google Chrome Canary.");
  assert.equal(browserWarning([canary], CHROME), "Google Chrome Canary is the browser this console is open in. An agent that can click in the console can approve its own actions.");
  // Two of them: the console cannot tell which, so both are marked "may be" and no name is given.
  const both = [chrome, canary, app("com.apple.Notes", "Notes")];
  assert.equal(browserName(both, CHROME), "");
  assert.equal(cautionLine(both, CHROME), CAUTION);
  assert.equal(browserMark(both, CHROME, chrome.id), OWN_BROWSER_MAYBE);
  assert.equal(browserMark(both, CHROME, canary.id), OWN_BROWSER_MAYBE);
  assert.equal(browserMark(both, CHROME, "com.apple.Notes"), "");
  assert.equal(OWN_BROWSER_MAYBE, "This console may be open in this browser");
  assert.equal(appFace(both, canary.id, CHROME).warning, OWN_BROWSER_MAYBE);
  assert.equal(browserWarning(both, CHROME), "A browser you picked may be the one this console is open in. An agent that can click in the console can approve its own actions.");
  const rows = pickerGroups(both, { browser: CHROME }).flatMap((g) => g.rows);
  assert.deepEqual(rows.filter((r) => r.warning).map((r) => [r.id, r.warning]), [[chrome.id, OWN_BROWSER_MAYBE], [canary.id, OWN_BROWSER_MAYBE]]);
  // Adding either one to a project warns in the confirm dialog.
  const before = [{ project: "p", apps: ["com.apple.Notes"] }];
  assert.notEqual(saveWarning(before, [{ project: "p", apps: ["com.apple.Notes", canary.id] }], both, CHROME), "");
  assert.equal(saveWarning(before, [{ project: "p", apps: ["com.apple.Notes"] }], both, CHROME), "");
  // Safari Technology Preview beside Safari, the same.
  const preview = [app(SAFARI, "Safari"), app("com.apple.SafariTechnologyPreview", "Safari Technology Preview")];
  assert.equal(browserName(preview, SAFARI), "");
  assert.equal(browserMark(preview, SAFARI, "com.apple.SafariTechnologyPreview"), OWN_BROWSER_MAYBE);
  // No browser told: nothing is marked.
  for (const none of ["", null, undefined]) assert.equal(browserMark(both, none, chrome.id), "");
});

test("browsers that send another browser's user agent with a word of their own are not taken for it", () => {
  const SAFARI_UA = MAC_UA + "AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.1 Safari/605.1.15";
  const FIREFOX_UA = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10.15; rv:133.0) Gecko/20100101 Firefox/133.0";
  assert.equal(consoleBrowser(SAFARI_UA), "com.apple.Safari");
  for (const tail of [" Ddg/18.1", " DuckDuckGo/7", " Orion/0.99", " Kagi/1"]) assert.equal(consoleBrowser(SAFARI_UA + tail), "", tail);
  assert.equal(consoleBrowser(FIREFOX_UA), "org.mozilla.firefox");
  for (const tail of [" Waterfox/6.5", " LibreWolf/133", " Zen/1.0", " Floorp/11", " Seamonkey/2.53"]) assert.equal(consoleBrowser(FIREFOX_UA + tail), "", tail);
});

test("the caution's sentence stays, word for word", () => {
  // The sentence stays, word for word; the browser's name is added to it.
  assert.equal(cautionLine(MAC, ""), CAUTION);
  assert.equal(cautionLine(MAC, EDGE), CAUTION + " This console is open in Microsoft Edge.");
  assert.match(CAUTION, /^Do not pick the browser this console is open in\. An agent that can click in the console can approve its own actions\.$/);
});

test("only the shape of a bundle id is offered to be added as typed", () => {
  for (const id of ["com.example.app", "a.b", "com.example.my_app-2", "org.videolan.vlc", "COM.EXAMPLE.APP", "a." + "b".repeat(153)]) assert.equal(bundleIdShaped(id), true, id);
  for (const id of ["", "Safari", "com", "com..app", ".com.app", "com.app.", "com.example.my app", "com.example.*", "com.exämple.app", "com.example.app;rm", "a." + "b".repeat(154), null, undefined]) assert.equal(bundleIdShaped(id), false, String(id));
  assert.equal(typedId("  com.example.app "), "com.example.app");
  assert.equal(typedId("safari"), "");
  assert.equal(typedId("my app"), "");
  assert.equal(typedId(null), "");
});

test("a search matches the name or the bundle id, whatever the case, and ranks the name first", () => {
  const safari = MAC.find((a) => a.name === "Safari");
  assert.equal(searchRank(safari, ""), 0);
  assert.equal(searchRank(safari, "   "), 0);
  assert.equal(searchRank(safari, "saf"), 0);
  assert.equal(searchRank(safari, "SAFARI"), 0);
  assert.equal(searchRank(safari, "far"), 2);
  assert.equal(searchRank(safari, "com.apple"), 3);
  assert.equal(searchRank(safari, "COM.APPLE.SAFARI"), 3);
  assert.equal(searchRank(safari, "notes"), -1);
  // A later word of the name, then every word somewhere in the name or the id.
  const edge = MAC.find((a) => a.name === "Microsoft Edge");
  assert.equal(searchRank(edge, "edge"), 1);
  assert.equal(searchRank(edge, "micro"), 0);
  assert.equal(searchRank(edge, "edge micro"), 1);
  assert.equal(searchRank(edge, "soft"), 2);
  assert.equal(searchRank(edge, "edgemac"), 3);
  assert.equal(searchRank(edge, "edge safari"), -1);
  // A never-allowed app is found by the name people know it by, too.
  assert.equal(searchRank({ id: "com.googlecode.iterm2", name: "iTerm", refused: "iTerm2" }, "iterm2"), 3);
  assert.equal(searchRank({ id: "com.example.x", name: "", refused: "" }, "example"), 3);
});

test("the picker lists the open apps first, then the rest by name, and no never-allowed app", () => {
  const groups = pickerGroups(MAC);
  assert.deepEqual(groups.map((g) => [g.key, g.heading]), [["open", "Open now"], ["rest", "Other apps"]]);
  // Terminal is open and is not offered.
  assert.deepEqual(ids(groups[0]), ["com.figma.Desktop", "com.apple.Notes", "com.apple.Safari"]);
  assert.deepEqual(ids(groups[1]), ["com.apple.iCal", "com.example.Calendar", "com.bohemiancoding.sketch3", "com.google.Chrome", "com.apple.mail", "com.microsoft.edgemac", "org.videolan.vlc", "com.apple.iWork.Pages"]);
  for (const g of groups) for (const r of g.rows) assert.deepEqual([r.reason, r.disabled, r.checked, r.typed], ["", false, false, false], r.id);
  // A row: the picture, the name, and the id small under it.
  const safari = groups[0].rows[2];
  assert.deepEqual(safari, { id: "com.apple.Safari", name: "Safari", twin: "", note: "", reason: "", warning: "", icon: "computer/icon?id=com.apple.Safari", running: true, checked: false, disabled: false, typed: false });
  assert.deepEqual(pickerSub(safari), { id: "com.apple.Safari", note: "" });
  // Two apps of one name carry their id on the main line, and it is not said twice.
  const cal = groups[1].rows[0];
  assert.deepEqual([cal.name, cal.twin, pickerSub(cal)], ["Calendar", "com.apple.iCal", { id: "", note: "" }]);
  // Shown by its id: the small line says why, not the id again.
  const vlc = groups[1].rows.find((r) => r.id === "org.videolan.vlc");
  assert.deepEqual([vlc.name, vlc.icon, pickerSub(vlc)], ["org.videolan.vlc", "", { id: "", note: SEVERAL }]);
  const gone = groups[1].rows.find((r) => r.id === "com.bohemiancoding.sketch3");
  assert.deepEqual([gone.name, gone.icon, pickerSub(gone)], ["com.bohemiancoding.sketch3", "", { id: "", note: NOT_INSTALLED }]);
  // Before any check nothing is known to be open: one list, by name.
  const cold = pickerGroups(MAC.map((a) => ({ ...a, running: false })));
  assert.deepEqual(cold.map((g) => [g.key, g.heading]), [["rest", "Apps on this Mac"]]);
  assert.equal(cold[0].rows.length, 11);
  assert.deepEqual(pickerGroups([]), []);
});

test("the picker ticks what the project has and marks the console's browser", () => {
  const groups = pickerGroups(MAC, { picked: ["com.apple.safari", "com.apple.mail"], browser: EDGE });
  const rows = groups.flatMap((g) => g.rows);
  assert.deepEqual(rows.filter((r) => r.checked).map((r) => r.id), ["com.apple.Safari", "com.apple.mail"]);
  assert.deepEqual(rows.filter((r) => r.warning).map((r) => [r.id, r.warning, r.disabled]), [[EDGE, OWN_BROWSER, false]]);
  assert.equal(OWN_BROWSER, "This console is open in this browser");
});

test("a search narrows the picker by name or bundle id, best match first", () => {
  assert.deepEqual(pickerGroups(MAC, { query: "no" }).map((g) => [g.key, ids(g)]), [["open", ["com.apple.Notes"]]]);
  // Found by the id alone.
  assert.deepEqual(pickerGroups(MAC, { query: "iwork" }).map((g) => [g.heading, ids(g)]), [["Apps on this Mac", ["com.apple.iWork.Pages"]]]);
  // A name that starts with the search comes before one that only holds it, and before a match in the id alone.
  const m = pickerGroups(MAC, { query: "ma" });
  assert.deepEqual(ids(m.find((g) => g.key === "rest")), ["com.apple.mail", "com.microsoft.edgemac"]);
  // A word of the name that starts with it (Edge), then the names that hold it (an app shown by its id is named by it), then the id alone (Mail).
  assert.deepEqual(ids(pickerGroups(MAC, { query: "e" }).find((g) => g.key === "rest")), ["com.microsoft.edgemac", "com.apple.iCal", "com.example.Calendar", "com.bohemiancoding.sketch3", "com.google.Chrome", "org.videolan.vlc", "com.apple.iWork.Pages", "com.apple.mail"]);
  // The open apps stay first, each group in its own order.
  const c = pickerGroups(MAC, { query: "com.apple" });
  assert.deepEqual(c.map((g) => g.key), ["open", "rest", "never"]);
  assert.deepEqual(ids(c[0]), ["com.apple.Notes", "com.apple.Safari"]);
  assert.deepEqual(ids(c[1]), ["com.apple.iCal", "com.apple.mail", "com.apple.iWork.Pages"]);
});

test("a never-allowed app is listed only when the search finds it, disabled, with why", () => {
  assert.equal(pickerGroups(MAC).some((g) => g.key === "never"), false);
  const found = pickerGroups(MAC, { query: "term" });
  assert.deepEqual(found.map((g) => [g.key, g.heading]), [["never", "Never allowed"]]);
  assert.deepEqual(found[0].rows, [
    { id: "com.apple.Terminal", name: "Terminal", twin: "", note: "", reason: "Terminal is never allowed: an agent typing there would run commands outside every rule", warning: "", icon: "computer/icon?id=com.apple.Terminal", running: true, checked: false, disabled: true, typed: false },
  ]);
  assert.match(pickerGroups(MAC, { query: "1pass" })[0].rows[0].reason, /^1Password is never allowed: it holds your passwords and sign-ins$/);
  assert.match(pickerGroups(MAC, { query: "settings" })[0].rows[0].reason, /^System Settings is never allowed: /);
  // By its id too, and then it is not offered as typed.
  const byId = pickerGroups(MAC, { query: "com.apple.Terminal" });
  assert.deepEqual(byId.map((g) => [g.key, g.rows.map((r) => [r.id, r.disabled, r.typed])]), [["never", [["com.apple.Terminal", true, false]]]]);
  // After the apps that may be picked.
  assert.deepEqual(pickerGroups(MAC, { query: "s" }).map((g) => g.key), ["open", "rest", "never"]);
  // And it cannot be ticked.
  assert.deepEqual(togglePick(["com.apple.Safari"], MAC, "com.apple.Terminal"), ["com.apple.Safari"]);
  // One that an older list holds all the same is listed ticked, without a search, so it can be taken out; once out it cannot come back.
  const held = pickerGroups(MAC, { picked: ["com.apple.Terminal"] });
  assert.deepEqual(held[0].rows.filter((r) => r.reason).map((r) => [r.id, r.checked, r.disabled]), [["com.apple.Terminal", true, false]]);
  assert.equal(held.some((g) => g.key === "never"), false);
  assert.deepEqual(togglePick(["com.apple.Terminal"], MAC, "com.apple.Terminal"), []);
});

test("a search that finds nothing offers the text as typed when it has the shape of a bundle id", () => {
  const typed = pickerGroups(MAC, { query: " com.example.app " });
  assert.deepEqual(typed.map((g) => [g.key, g.heading]), [["typed", "Typed by hand"]]);
  assert.deepEqual(typed[0].rows, [{ id: "com.example.app", name: "Use com.example.app", twin: "", note: NOT_FOUND, reason: "", warning: "", icon: "", running: false, checked: false, disabled: false, typed: true }]);
  assert.deepEqual(pickerSub(typed[0].rows[0]), { id: "", note: "not found on this Mac" });
  // Words that are no bundle id offer nothing: the picker then says that nothing matches.
  assert.deepEqual(pickerGroups(MAC, { query: "zzz" }), []);
  assert.deepEqual(pickerGroups(MAC, { query: "my app" }), []);
  assert.deepEqual(pickerEmpty("zzz"), { title: "No app matches “zzz”", hint: "To add an app that is not listed, type its bundle id, such as com.example.app." });
  assert.equal(pickerEmpty("").title, "Hive found no apps on this Mac");
  // An app on the list has exactly that id: it is offered, and the text is not.
  assert.deepEqual(pickerGroups(MAC, { query: "com.apple.Safari" }).map((g) => [g.key, ids(g)]), [["open", ["com.apple.Safari"]]]);
  assert.deepEqual(pickerGroups(MAC, { query: "COM.APPLE.SAFARI" }).map((g) => [g.key, ids(g)]), [["open", ["com.apple.Safari"]]]);
  // A whole id that listed apps only hold a part of can still be typed: Chrome while only Chrome Canary is on this Mac.
  const canary = [app("com.google.Chrome.canary", "Google Chrome Canary")];
  const beside = pickerGroups(canary, { query: "com.google.Chrome" });
  assert.deepEqual(beside.map((g) => [g.key, g.rows.map((r) => [r.id, r.typed])]), [
    ["rest", [["com.google.Chrome.canary", false]]],
    ["typed", [["com.google.Chrome", true]]],
  ]);
  // Two words that find apps are a search, not an id.
  assert.equal(pickerGroups(MAC, { query: "com.apple" }).some((g) => g.key === "typed"), false);
  assert.equal(pickerGroups(MAC, { query: "apple.mail" }).some((g) => g.key === "typed"), false);
  // Two words that find nothing are offered: an id can be that short.
  assert.deepEqual(pickerGroups(MAC, { query: "org.alacritty" }).map((g) => [g.key, ids(g)]), [["typed", ["org.alacritty"]]]);
  // The console's own browser is marked also when it is typed.
  assert.equal(pickerGroups([], { query: "org.mozilla.firefox", browser: "org.mozilla.firefox" })[0].rows[0].warning, OWN_BROWSER);
  // Once ticked it stays listed, ticked, so it can be taken back.
  const picked = togglePick([], MAC, "com.example.app");
  assert.deepEqual(picked, ["com.example.app"]);
  const kept = pickerGroups(MAC, { picked }).find((g) => g.key === "typed");
  assert.deepEqual(kept.rows.map((r) => [r.id, r.name, r.checked, r.typed, pickerSub(r).note]), [["com.example.app", "com.example.app", true, false, "not found on this Mac"]]);
  assert.deepEqual(pickerGroups(MAC, { picked, query: "example.app" }).map((g) => [g.key, ids(g)]), [["typed", ["com.example.app"]]]);
});

test("picking toggles, several in one go, and each pick is written into the draft", () => {
  let picked = ["com.apple.Safari"];
  picked = togglePick(picked, MAC, "com.apple.Notes");
  picked = togglePick(picked, MAC, "com.apple.mail");
  assert.deepEqual(picked, ["com.apple.Safari", "com.apple.Notes", "com.apple.mail"]);
  // Ticked again it is taken back, whatever the case of the id.
  assert.deepEqual(togglePick(picked, MAC, "COM.APPLE.NOTES"), ["com.apple.Safari", "com.apple.mail"]);
  assert.deepEqual(togglePick(picked, MAC, " "), picked);
  assert.deepEqual([pickedLine(0), pickedLine(1), pickedLine(3)], ["No app picked", "1 app picked", "3 apps picked"]);

  const before = parseAllow("a=com.apple.Safari|com.apple.Notes, b=com.apple.Notes");
  // The apps it had keep their order; the new ones follow in the order picked.
  assert.deepEqual(applyPicks(before, "a", ["com.apple.mail", "com.apple.Notes", "com.apple.Safari", "com.figma.Desktop"]), [
    { project: "a", apps: ["com.apple.Safari", "com.apple.Notes", "com.apple.mail", "com.figma.Desktop"] },
    { project: "b", apps: ["com.apple.Notes"] },
  ]);
  // Unticked apps leave; a repeat is folded; nothing else moves.
  assert.deepEqual(applyPicks(before, "a", ["com.apple.notes", "com.apple.Notes"])[0], { project: "a", apps: ["com.apple.Notes"] });
  assert.deepEqual(applyPicks(before, "a", ["com.apple.Safari", "com.apple.Notes"]), before);
  // A listed project left with none stays on the card until saved.
  assert.deepEqual(applyPicks(before, "b", []), [before[0], { project: "b", apps: [] }]);
  // A new project joins at the end once it has an app, and not for none.
  assert.deepEqual(applyPicks(before, "c", ["com.apple.Safari"]), [...before, { project: "c", apps: ["com.apple.Safari"] }]);
  assert.deepEqual(applyPicks(before, "c", []), before);
  assert.deepEqual(applyPicks(before, "", ["com.apple.Safari"]), before);
});

test("an empty list and an empty project say plainly what they mean", () => {
  assert.equal(NO_PROJECTS, "No project has apps yet: add one, then pick the apps agents may use in it.");
  // True of a saved project emptied and of one just added: neither is on the list once saved.
  assert.equal(NO_APPS, "No app picked. Agents get no computer use in this project, and saving leaves it out of the list.");
  assert.equal(renderAllow(addProject(parseAllow("a=com.apple.Safari"), "b")), "a=com.apple.Safari");
  assert.equal(renderAllow(removeApp(parseAllow("a=com.apple.Safari"), "a", "com.apple.Safari")), "");
});

test("the confirm dialog says what saving changes, per project", () => {
  const before = parseAllow("a=com.apple.Safari, b=com.apple.Notes");
  assert.deepEqual(allowChanges(before, applyPicks(before, "a", ["com.apple.Safari", "com.apple.Notes"]), APPS), [{ project: "a", text: "add Notes." }]);
  assert.deepEqual(allowChanges(before, removeApp(before, "b", "com.apple.Notes"), APPS), [{ project: "b", text: "no computer use any more." }]);
  assert.deepEqual(allowChanges(before, applyPicks(addProject(before, "c"), "c", ["com.apple.Safari"]), APPS), [{ project: "c", text: "agents may use Safari." }]);
  assert.deepEqual(allowChanges(before, removeProject(before, "a"), APPS), [{ project: "a", text: "no computer use any more." }]);
  const swapped = applyPicks(before, "a", ["com.example.Unknown"]);
  assert.deepEqual(allowChanges(before, swapped, APPS), [{ project: "a", text: "add com.example.Unknown; remove Safari." }]);
  assert.deepEqual(allowChanges(before, before, APPS), []);
  // Several apps read as a sentence; two of one name carry their ids.
  const many = applyPicks(before, "a", ["com.apple.Safari", "com.apple.Notes", "com.apple.mail", "com.apple.iCal"]);
  assert.deepEqual(allowChanges(before, many, MAC), [{ project: "a", text: "add Notes, Mail and Calendar (com.apple.iCal)." }]);
  assert.deepEqual(allowChanges(before, applyPicks(before, "c", ["com.apple.Safari", "com.apple.Notes"]), MAC), [{ project: "c", text: "agents may use Safari and Notes." }]);
  // A project added and left without apps changes nothing.
  assert.deepEqual(allowChanges(before, addProject(before, "c"), MAC), []);
  // The dialog puts the project's name and avatar in front of each line (projectFace).
  assert.deepEqual(projectFace({ a: "Alpha" }, allowChanges(before, removeProject(before, "a"), APPS)[0].project), { name: "Alpha", slug: "a" });
});

test("unsaved changes are counted app by app", () => {
  const before = parseAllow("a=com.apple.Safari|com.apple.Notes, b=com.apple.Notes");
  assert.equal(unsavedCount(before, before), 0);
  // Two apps added to one project and one taken from another.
  const after = removeApp(applyPicks(before, "a", ["com.apple.Safari", "com.apple.Notes", "com.apple.mail", "com.figma.Desktop"]), "b", "com.apple.Notes");
  assert.equal(unsavedCount(before, after), 3);
  assert.equal(unsavedLine(3), "3 changes not saved");
  // A project taken off whole counts each of its apps; a new one each of its own.
  assert.equal(unsavedCount(before, removeProject(before, "a")), 2);
  assert.equal(unsavedCount(before, applyPicks(before, "c", ["com.apple.Safari"])), 1);
  assert.equal(unsavedLine(1), "1 change not saved");
  // Another order, another case or a project without apps is nothing to save.
  assert.equal(unsavedCount(before, parseAllow("b=com.apple.notes, a=com.apple.Notes|com.apple.Safari")), 0);
  assert.equal(unsavedCount(before, addProject(before, "c")), 0);
  assert.equal(unsavedLine(0), "");
  // The draft says what is saved: the card goes back to the saved list and its order.
  assert.equal(sameAsSaved(before, before), true);
  assert.equal(sameAsSaved(before, applyPicks(removeApp(before, "a", "com.apple.Safari"), "a", ["com.apple.Notes", "com.apple.Safari"])), true);
  assert.equal(sameAsSaved(before, after), false);
  // A project chosen and still without apps is nothing to save, and stays on the card to get its apps.
  assert.equal(sameAsSaved(before, addProject(before, "c")), false);
  assert.equal(sameAsSaved([], []), true);
});

test("saving the console's own browser is warned of, once, where it is new", () => {
  const before = parseAllow("a=com.apple.Safari, b=com.microsoft.edgemac");
  const added = applyPicks(before, "a", ["com.apple.Safari", EDGE]);
  assert.equal(saveWarning(before, added, MAC, EDGE), "Microsoft Edge is the browser this console is open in. An agent that can click in the console can approve its own actions.");
  // Already allowed there, or taken away: nothing new to warn of.
  assert.equal(saveWarning(before, removeApp(before, "a", "com.apple.Safari"), MAC, EDGE), "");
  assert.equal(saveWarning(before, removeProject(before, "b"), MAC, EDGE), "");
  assert.equal(saveWarning(before, added, MAC, "com.google.Chrome"), "");
  assert.equal(saveWarning(before, added, MAC, ""), "");
  assert.match(saveWarning([], [{ project: "c", apps: ["org.mozilla.firefox"] }], [], "org.mozilla.firefox"), /^Firefox is the browser this console is open in\./);
  // The picker says the same once that browser is ticked.
  assert.equal(browserWarning(MAC, EDGE), "Microsoft Edge is the browser this console is open in. An agent that can click in the console can approve its own actions.");
  assert.equal(browserWarning(MAC, ""), "");
});

test("the store's refusal reads as a sentence in the save dialog", () => {
  assert.equal(
    saveRefusal(400, "owner.computer_use.allow: Terminal (com.apple.Terminal) is never allowed: an agent working there would be outside every rule (a terminal runs what is typed, a password manager holds your credentials, and Hive's own windows are where its actions are approved)"),
    "Terminal (com.apple.Terminal) is never allowed: an agent working there would be outside every rule (a terminal runs what is typed, a password manager holds your credentials, and Hive's own windows are where its actions are approved).",
  );
  assert.equal(saveRefusal(400, "owner.computer_use.allow: `com.apple.*` is a wildcard; name each app by its bundle id, such as com.apple.Safari"), "`com.apple.*` is a wildcard; name each app by its bundle id, such as com.apple.Safari.");
  assert.equal(saveRefusal(400, "owner.computer_use.allow takes project=bundle-id|bundle-id entries, such as my-project=com.apple.Safari; `x` has no `=`"), "Takes project=bundle-id|bundle-id entries, such as my-project=com.apple.Safari; `x` has no `=`.");
  // A name that starts small keeps its own capital.
  assert.match(saveRefusal(400, "owner.computer_use.allow: iTerm2 (com.googlecode.iterm2) is never allowed: an agent working there would be outside every rule"), /^iTerm2 \(com\.googlecode\.iterm2\) is never allowed: .*rule\.$/);
  // Any other words of a refusal are said as they came.
  assert.equal(saveRefusal(400, "not a value this setting takes."), "Not a value this setting takes.");
  // What is not the store's refusal is left to the console's own words: no confirmation header, no store, no hub.
  assert.equal(saveRefusal(403, "missing X-Hive-Settings: yes"), "");
  assert.equal(saveRefusal(500, "database is locked"), "");
  assert.equal(saveRefusal(null, "Failed to fetch"), "");
  assert.equal(saveRefusal(400, "  "), "");
  assert.equal(saveRefusal(400, null), "");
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

const state = (over = {}) => ({
  supported: true,
  mode: "ask",
  allow: {},
  helper: { state: "ready", detail: "", path: "" },
  grants: { screen: null, accessibility: null },
  hive: { screen: null, accessibility: null, name: "", program: "" },
  checked_at: null,
  apps: [],
  projects: [],
  ...over,
});
const helperIn = (s, detail = "") => ({ state: s, detail, path: "" });
const AT = "2026-10-18T10:00:00Z";
const grants = (screen, accessibility) => ({ checked_at: AT, grants: { screen, accessibility } });
const faces = (steps) => steps.map((x) => [x.key, x.state, x.status]);

test("the set-up block has three lines, each with what is left of it", () => {
  assert.equal(SETUP_TITLE, "Set up on this Mac");
  assert.deepEqual(
    GRANTS.map((g) => [g.what, g.title, g.purpose]),
    [
      ["screen", "Screen Recording", "to see"],
      ["accessibility", "Accessibility", "to click and type"],
    ],
  );
  // Nothing done: no helper, so no permission is held either. All three are to do, none "not checked".
  const fresh = setupSteps(state({ mode: "off", helper: helperIn("missing") }));
  assert.deepEqual(faces(fresh), [
    ["helper", "todo", "To do"],
    ["screen", "todo", "To do"],
    ["accessibility", "todo", "To do"],
  ]);
  assert.deepEqual(fresh.map((x) => [x.title, x.purpose]), [
    ["Helper", ""],
    ["Screen Recording", "to see"],
    ["Accessibility", "to click and type"],
  ]);
  // The helper is there and one permission is on.
  assert.deepEqual(faces(setupSteps(state(grants(true, false)))), [
    ["helper", "done", "Done"],
    ["screen", "done", "Done"],
    ["accessibility", "todo", "To do"],
  ]);
  // The same while the mode is Off: setting up does not wait for the mode.
  assert.deepEqual(faces(setupSteps(state({ mode: "off", ...grants(true, false) }))), faces(setupSteps(state(grants(true, false)))));
  // A helper and no check since Hive started: not checked, and Checking… while the check runs.
  assert.deepEqual(faces(setupSteps(state())).slice(1), [
    ["screen", "unknown", "Not checked"],
    ["accessibility", "unknown", "Not checked"],
  ]);
  assert.deepEqual(faces(setupSteps(state(), { doing: "checking", what: null })).slice(1), [
    ["screen", "now", "Checking…"],
    ["accessibility", "now", "Checking…"],
  ]);
  // What was seen before stays while a check runs.
  assert.deepEqual(faces(setupSteps(state(grants(true, false)), { doing: "checking", what: null })).slice(1), [
    ["screen", "done", "Done"],
    ["accessibility", "todo", "To do"],
  ]);
  // The line being worked on says so; the ones after it wait.
  assert.deepEqual(faces(setupSteps(state({ helper: helperIn("missing") }), { doing: "building", what: null })), [
    ["helper", "now", "Building…"],
    ["screen", "todo", "To do"],
    ["accessibility", "todo", "To do"],
  ]);
  assert.deepEqual(faces(setupSteps(state(grants(false, false)), { doing: "asking", what: "screen" })).slice(1), [
    ["screen", "now", "Asking macOS…"],
    ["accessibility", "todo", "To do"],
  ]);
  assert.deepEqual(faces(setupSteps(state(grants(true, false)), { doing: "waiting", what: "accessibility" })).slice(1), [
    ["screen", "done", "Done"],
    ["accessibility", "now", "Waiting for you"],
  ]);
  // Asked for and the hub knows nothing of it yet: it is still the owner's turn.
  assert.deepEqual(faces(setupSteps(state({ checked_at: AT }), { doing: "waiting", what: "screen" })).slice(1), [
    ["screen", "now", "Waiting for you"],
    ["accessibility", "unknown", "Not checked"],
  ]);
  // A grant the hub still remembers of another build's helper says nothing about this one.
  assert.deepEqual(faces(setupSteps(state({ helper: helperIn("differs"), ...grants(true, true) }))).slice(1), [
    ["screen", "todo", "To do"],
    ["accessibility", "todo", "To do"],
  ]);
  assert.deepEqual(faces(setupSteps(null)), faces(fresh));
});

test("a helper that cannot be used says why in plain words", () => {
  const [differs] = setupSteps(state({ helper: helperIn("differs", "the installed helper is not, file for file, the one this Hive builds") }));
  assert.deepEqual([differs.state, differs.tone, differs.status], ["stuck", "warn", "Needs a new build"]);
  assert.equal(differs.note, "Hive was updated and builds a new helper. macOS gives its permissions to the exact program, so set it up again.");
  const [tools] = setupSteps(state({ helper: helperIn("no_toolchain") }));
  assert.match(tools.status, /Xcode's command line tools/);
  assert.equal(tools.command, "xcode-select --install");
  assert.match(tools.note, /then press Set up/);
  // A failed build: the line only says Failed; the reason is the block's alert, once.
  const failedState = state({ helper: helperIn("failed", "swiftc exited 1") });
  const [failed] = setupSteps(failedState);
  assert.deepEqual([failed.state, failed.tone, failed.status, failed.note], ["stuck", "bad", "Failed", ""]);
  assert.deepEqual(buildTrouble(failedState), { title: "Hive couldn't set up the helper.", why: "swiftc exited 1.", fix: "Press Set up again to try once more." });
  assert.equal(buildTrouble(state({ helper: helperIn("failed", " ") })).why, "");
  for (const s of ["ready", "missing", "differs", "no_toolchain"]) assert.equal(buildTrouble(state({ helper: helperIn(s) })), null, s);
  // A state this console does not know, or none at all, reads as to do.
  assert.equal(setupSteps(state({ helper: helperIn("later") }))[0].status, "To do");
  // Building says so whatever the helper was.
  assert.equal(setupSteps(state({ helper: helperIn("differs") }), { doing: "building", what: null })[0].status, "Building…");
});

test("one button: Set up, Continue or Set up again, and none when nothing is left", () => {
  assert.equal(setupButton(state({ mode: "off", helper: helperIn("missing") })), "Set up");
  assert.equal(setupButton(state({ helper: helperIn("no_toolchain") })), "Set up");
  assert.equal(setupButton(state({ helper: helperIn("later") })), "Set up");
  assert.equal(setupButton(state({ helper: helperIn("differs") })), "Set up again");
  assert.equal(setupButton(state({ helper: helperIn("failed") })), "Set up again");
  assert.equal(setupButton(state(grants(true, false))), "Continue");
  assert.equal(setupButton(state(grants(false, false))), "Continue");
  assert.equal(setupButton(state({ mode: "off", ...grants(false, true) })), "Continue");
  // All three done: the block is one line with Check.
  assert.equal(setupButton(state(grants(true, true))), "");
  assert.equal(setupDone(state(grants(true, true))), true);
  assert.equal(setupDone(state({ mode: "off", ...grants(true, true) })), true);
  assert.equal(setupDone(state(grants(true, false))), false);
  assert.equal(setupDone(state()), false);
  assert.equal(setupDone(state({ helper: helperIn("differs"), ...grants(true, true) })), false);
  assert.equal(setupDone(null), false);
  // Pressable at rest and while the card waits for the owner (the old entry removed by hand, then Continue); not while a write is on its way.
  assert.equal(canPress(IDLE), true);
  assert.equal(canPress({ doing: "waiting", what: "screen" }), true);
  for (const doing of ["building", "checking", "asking"]) assert.equal(canPress({ doing, what: doing === "asking" ? "screen" : null }), false, doing);
  // The second click of a double-click lands before the card has waited: it starts nothing over, so macOS is asked once.
  assert.equal(mayPressAgain(1000, 1200), false);
  assert.equal(mayPressAgain(1000, 1000 + PRESS_AGAIN_MS), true);
  assert.equal(mayPressAgain(1000, 60000), true);
  assert.equal(mayPressAgain(0, 60000), false);
  // Not checked yet: Check is the button, there is nothing known to continue with.
  assert.equal(setupButton(state()), "");
  assert.equal(setupButton(state({ supported: false })), "");
  assert.equal(setupButton(null), "");
});

test("the card checks once on its own only while the mode is not Off", () => {
  assert.equal(needsFirstCheck(state()), true);
  assert.equal(needsFirstCheck(state({ mode: "on" })), true);
  // Already checked: reading the card again starts nothing.
  assert.equal(needsFirstCheck(state(grants(true, false))), false);
  // Off: nothing starts by itself; the owner's Check does.
  assert.equal(needsFirstCheck(state({ mode: "off" })), false);
  assert.equal(canCheck(state({ mode: "off" })), true);
  // No helper, another build's helper, not a Mac, nothing loaded: there is nothing to start.
  for (const s of ["missing", "differs", "no_toolchain", "failed"]) {
    assert.equal(needsFirstCheck(state({ helper: helperIn(s) })), false, s);
    assert.equal(canCheck(state({ helper: helperIn(s) })), false, s);
  }
  assert.equal(needsFirstCheck(state({ supported: false })), false);
  assert.equal(needsFirstCheck(null), false);
  assert.equal(canCheck(state()), true);
  assert.equal(canCheck(null), false);
  // A hub that sends no checked_at at all reads as never checked.
  const older = state();
  delete older.checked_at;
  assert.equal(needsFirstCheck(older), true);
});

test("one press does what is left, in order, each thing once", () => {
  const none = NOTHING_DONE();
  // No helper: build it. After the build the answer carries the grants, so nothing is checked twice.
  assert.deepEqual(setupMove(state({ mode: "off", helper: helperIn("missing") }), none), { do: "setup" });
  assert.deepEqual(setupMove(state({ helper: helperIn("differs") }), none), { do: "setup" });
  assert.deepEqual(setupMove(state({ helper: helperIn("failed") }), none), { do: "setup" });
  assert.deepEqual(setupMove(state(grants(false, false)), { built: true, checked: false, asked: [] }), { do: "request", what: "screen" });
  // The build did not make a helper: stop, the helper's line and the alert say why.
  assert.deepEqual(setupMove(state({ helper: helperIn("failed") }), { built: true, checked: false, asked: [] }), { do: "stop" });
  assert.deepEqual(setupMove(state({ helper: helperIn("no_toolchain") }), { built: true, checked: false, asked: [] }), { do: "stop" });
  // A helper that was there before: look first. Asking makes macOS forget what it had, so a permission that is on must not be asked for.
  assert.deepEqual(setupMove(state(grants(false, false)), none), { do: "check" });
  assert.deepEqual(setupMove(state(), none), { do: "check" });
  // The build answered without grants: one check, and a stop when that saw nothing either.
  assert.deepEqual(setupMove(state(), { built: true, checked: false, asked: [] }), { do: "check" });
  assert.deepEqual(setupMove(state(), { built: true, checked: true, asked: [] }), { do: "stop" });
  assert.deepEqual(setupMove(state({ checked_at: AT, grants: { screen: true, accessibility: null } }), { built: false, checked: true, asked: [] }), { do: "stop" });
  // Asked for, and the hub's answer says nothing of it (macOS forgot its old entry): wait, do not stop.
  assert.deepEqual(setupMove(state({ checked_at: AT }), { built: false, checked: true, asked: ["screen"] }), { do: "wait", what: "screen" });
  assert.deepEqual(setupMove(state({ checked_at: AT, grants: { screen: true, accessibility: null } }), { built: false, checked: true, asked: ["screen", "accessibility"] }), { do: "wait", what: "accessibility" });
  // Screen Recording first: ask once, then wait for it.
  const looked = { built: false, checked: true, asked: [] };
  assert.deepEqual(setupMove(state(grants(false, false)), looked), { do: "request", what: "screen" });
  assert.deepEqual(setupMove(state(grants(false, false)), { ...looked, asked: ["screen"] }), { do: "wait", what: "screen" });
  // Then Accessibility.
  assert.deepEqual(setupMove(state(grants(true, false)), { ...looked, asked: ["screen"] }), { do: "request", what: "accessibility" });
  assert.deepEqual(setupMove(state(grants(true, false)), { ...looked, asked: ["screen", "accessibility"] }), { do: "wait", what: "accessibility" });
  // What is on is skipped.
  assert.deepEqual(setupMove(state(grants(true, false)), looked), { do: "request", what: "accessibility" });
  assert.deepEqual(setupMove(state(grants(false, true)), looked), { do: "request", what: "screen" });
  assert.deepEqual(setupMove(state(grants(true, true)), looked), { do: "done" });
  // The mode does not matter.
  assert.deepEqual(setupMove(state({ mode: "off", ...grants(false, false) }), looked), { do: "request", what: "screen" });
  assert.deepEqual(setupMove(state({ supported: false }), none), { do: "stop" });
  assert.deepEqual(setupMove(null, none), { do: "stop" });
});

// A Mac for runSetup: what the hub would answer, and what the card sent, in order.
function mac({ helper = "missing", screen = false, accessibility = false, grantAfter = 1, build = "ready", buildDetail = "", fail = {}, clockStep = 0, uncleared = "" } = {}) {
  const sent = [];
  const said = [];
  const taken = [];
  const warned = [];
  let clock = 0;
  let alive = true;
  let seen = null;
  const real = { screen, accessibility };
  const coming = { screen: 0, accessibility: 0 };
  let h = helperIn(helper);
  const view = () => state({ mode: "off", helper: h, ...(h.state === "ready" && seen ? { checked_at: AT, grants: { ...seen } } : {}) });
  const look = () => {
    for (const k of ["screen", "accessibility"]) if (coming[k] && --coming[k] === 0) real[k] = true;
    seen = { ...real };
  };
  const io = {
    setup: async () => {
      sent.push("setup");
      if (fail.setup) throw fail.setup;
      h = helperIn(build, buildDetail);
      seen = null;
      if (build === "ready") look();
      return view();
    },
    check: async () => {
      sent.push("check");
      const f = typeof fail.check === "function" ? fail.check(sent.filter((x) => x === "check").length) : fail.check;
      if (f === "silent") return { ...view(), helper: helperIn("failed", "the helper did not answer within 20 seconds") };
      if (f) throw f;
      if (h.state === "ready") look();
      return view();
    },
    request: async (what) => {
      sent.push("request " + what);
      if (fail.request) throw fail.request;
      real[what] = false;
      coming[what] = grantAfter;
      seen = { ...real };
      // Only this answer says what the hub did before the helper asked.
      return { ...view(), asked: uncleared ? { what, cleared: false, why: uncleared } : { what, cleared: true, why: "" } };
    },
    sleep: async (ms) => {
      sent.push("sleep " + ms);
      clock += clockStep || ms;
    },
    clock: () => clock,
    alive: () => alive,
    say: (now) => said.push(now.doing + (now.what ? " " + now.what : "")),
    warn: (line) => warned.push(line),
    take: (data) => taken.push(data),
  };
  return { io, sent, said, taken, warned, start: view, stop: () => (alive = false), last: () => taken[taken.length - 1] };
}

test("Set up from nothing: build, ask for Screen Recording, wait, ask for Accessibility, wait, done", async () => {
  const m = mac();
  assert.deepEqual(await runSetup(m.start(), m.io), { end: "done" });
  assert.deepEqual(m.sent, ["setup", "request screen", "sleep 2000", "check", "request accessibility", "sleep 2000", "check"]);
  assert.deepEqual(m.said, ["building", "asking screen", "waiting screen", "asking accessibility", "waiting accessibility"]);
  assert.deepEqual(m.last().grants, { screen: true, accessibility: true });
  assert.equal(WAIT_MS, 2000);
  // macOS's old entry was cleared each time: nothing to warn about.
  assert.deepEqual(m.warned, []);
});

test("an old entry macOS kept is said under the waiting line, with what to do by hand", async () => {
  const LINE = "Hive could not clear macOS's old entry for the helper (tccutil exited 1). If the switch does not stay on: in System Settings select “Hive Computer Use” in the list, press the minus button, then press Continue here.";
  assert.equal(unclearedLine({ what: "screen", cleared: false, why: "tccutil exited 1" }), LINE);
  // The reason sits in brackets, without its own full stop.
  assert.equal(unclearedLine({ what: "accessibility", cleared: false, why: " tccutil exited 1. " }), LINE);
  // No reason from the hub: the same advice, without the brackets.
  assert.equal(
    unclearedLine({ what: "screen", cleared: false, why: "" }),
    "Hive could not clear macOS's old entry for the helper. If the switch does not stay on: in System Settings select “Hive Computer Use” in the list, press the minus button, then press Continue here.",
  );
  assert.equal(unclearedLine({ what: "screen", cleared: false }), unclearedLine({ what: "screen", cleared: false, why: "" }));
  // Cleared (or held already, nothing asked), and every answer that is not a request's: nothing.
  assert.equal(unclearedLine({ what: "screen", cleared: true, why: "" }), "");
  assert.equal(unclearedLine({ what: "screen", cleared: true, why: "left over" }), "");
  assert.equal(unclearedLine(null), "");
  assert.equal(unclearedLine(undefined), "");
  // The press goes on all the same: macOS was asked, and the card waits as ever.
  const m = mac({ helper: "ready", screen: true, uncleared: "tccutil exited 1" });
  assert.deepEqual(await runSetup(m.start(), m.io), { end: "done" });
  assert.deepEqual(m.sent, ["check", "request accessibility", "sleep 2000", "check"]);
  assert.deepEqual(m.warned, [LINE]);
  // Said once per request that could not clear.
  const both = mac({ helper: "ready", uncleared: "tccutil exited 1" });
  await runSetup(both.start(), both.io);
  assert.deepEqual(both.warned, [LINE, LINE]);
});

test("the card keeps looking every two seconds until the owner has switched it on", async () => {
  const m = mac({ grantAfter: 4 });
  assert.deepEqual(await runSetup(m.start(), m.io), { end: "done" });
  assert.deepEqual(m.sent.filter((x) => x.startsWith("request")), ["request screen", "request accessibility"]);
  // Four looks for each, a pause before every one, and never two writes at once.
  assert.equal(m.sent.filter((x) => x === "check").length, 8);
  assert.equal(m.sent.filter((x) => x === "sleep 2000").length, 8);
  for (let i = 0; i < m.sent.length; i++) if (m.sent[i] === "check") assert.equal(m.sent[i - 1], "sleep 2000");
});

test("Continue skips what is done and never asks for a permission that is on", async () => {
  // The helper is there, Screen Recording is on: look first, then only Accessibility.
  const m = mac({ helper: "ready", screen: true });
  assert.deepEqual(await runSetup(m.start(), m.io), { end: "done" });
  assert.deepEqual(m.sent, ["check", "request accessibility", "sleep 2000", "check"]);
  // The owner switched both on behind the card's back: one look, nothing asked.
  const on = mac({ helper: "ready", screen: true, accessibility: true });
  assert.deepEqual(await runSetup(state({ mode: "off", ...grants(false, false) }), on.io), { end: "done" });
  assert.deepEqual(on.sent, ["check"]);
  // Set up again after Hive was updated: a new build, then both permissions again.
  const again = mac({ helper: "differs" });
  assert.deepEqual(await runSetup(again.start(), again.io), { end: "done" });
  assert.deepEqual(again.sent.slice(0, 2), ["setup", "request screen"]);
});

test("after five minutes without the permission the card stops looking and says so", async () => {
  const m = mac({ helper: "ready", grantAfter: 1e9, clockStep: 60000 });
  assert.deepEqual(await runSetup(m.start(), m.io), { end: "gave_up", what: "screen" });
  // Five looks a minute apart, then no more; Accessibility was never asked for.
  assert.deepEqual(m.sent, ["check", "request screen", ...Array(5).fill(["sleep 2000", "check"]).flat()]);
  assert.equal(GIVE_UP_MS, 300000);
  // What to do when the switch was turned on and the page still waited: macOS kept an entry for another build of the helper.
  const BY_HAND = " If you did switch it on: select “Hive Computer Use” in that list in System Settings, press the minus button, then press Continue.";
  assert.equal(gaveUpLine("screen"), "Screen Recording is still off after five minutes, so Hive stopped looking. Press Continue when you are ready." + BY_HAND);
  assert.equal(gaveUpLine("accessibility"), "Accessibility is still off after five minutes, so Hive stopped looking. Press Continue when you are ready." + BY_HAND);
});

test("a request the hub refuses stops the press with the hub's why and fix", async () => {
  const refused = { message: "macOS was not asked", why: "The helper did not answer within 20 seconds", fix: "Open System Settings, Privacy & Security, Screen & System Audio Recording, and switch on Hive Computer Use there." };
  const m = mac({ helper: "ready", fail: { request: refused } });
  assert.deepEqual(await runSetup(m.start(), m.io), {
    end: "stopped",
    trouble: { title: "macOS was not asked.", why: "The helper did not answer within 20 seconds.", fix: "Open System Settings, Privacy & Security, Screen & System Audio Recording, and switch on Hive Computer Use there." },
  });
  // The second permission refused: the first stays done, and nothing follows the refusal.
  const second = mac({ helper: "ready", screen: true, fail: { request: refused } });
  assert.equal((await runSetup(second.start(), second.io)).end, "stopped");
  assert.deepEqual(second.sent, ["check", "request accessibility"]);
  // Nothing after the refusal: no waiting, no second permission.
  assert.deepEqual(m.sent, ["check", "request screen"]);
  // An error with no words of the hub's still says something.
  assert.deepEqual(setupTrouble(null), { title: "Hive couldn't finish setting up.", why: "", fix: "" });
  assert.deepEqual(setupTrouble({ error: "Hive is not reachable" }), { title: "Hive is not reachable.", why: "", fix: "" });
});

test("a build that fails, or a Mac without a compiler, stops the press at the helper", async () => {
  const failed = mac({ build: "failed", buildDetail: "swiftc exited 1" });
  assert.deepEqual(await runSetup(failed.start(), failed.io), { end: "stopped", trouble: { title: "Hive couldn't set up the helper.", why: "swiftc exited 1.", fix: "Press Set up again to try once more." } });
  assert.deepEqual(failed.sent, ["setup"]);
  // No compiler: the helper's own line says what to run, so there is no second telling.
  const tools = mac({ helper: "no_toolchain", build: "no_toolchain" });
  assert.deepEqual(await runSetup(tools.start(), tools.io), { end: "stopped", trouble: null });
  assert.deepEqual(tools.sent, ["setup"]);
  // The build itself was refused.
  const refused = mac({ fail: { setup: { message: "Computer use needs macOS", why: "This machine is not a Mac.", fix: "Run Hive on a Mac to use it." } } });
  assert.deepEqual((await runSetup(refused.start(), refused.io)).trouble, { title: "Computer use needs macOS.", why: "This machine is not a Mac.", fix: "Run Hive on a Mac to use it." });
});

test("a look that fails is tried again, and three in a row stop the waiting", async () => {
  // One look fails while waiting: the next one sees the grant.
  const once = mac({ helper: "ready", screen: true, grantAfter: 2, fail: { check: (n) => (n === 2 ? new Error("Hive is not reachable") : null) } });
  assert.deepEqual(await runSetup(once.start(), once.io), { end: "done" });
  assert.equal(once.sent.filter((x) => x === "check").length, 4);
  // Three in a row: stop, with why and what to press.
  const dead = mac({ helper: "ready", screen: true, fail: { check: (n) => (n > 1 ? new Error("Hive is not reachable") : null) } });
  // Accessibility is known to be off there, so the button on the card is Continue, and that is the one named.
  assert.deepEqual(await runSetup(dead.start(), dead.io), { end: "stopped", trouble: { title: "Hive couldn't check the permissions: Hive is not reachable.", why: "", fix: "Press Continue to try again." } });
  assert.equal(dead.sent.filter((x) => x === "check").length, 1 + MISSES);
  // The first look of a press could not start the helper: said, and the helper's line stays Done.
  const silent = mac({ helper: "ready", fail: { check: "silent" } });
  assert.deepEqual(await runSetup(silent.start(), silent.io), { end: "stopped", trouble: { title: "Hive couldn't check the permissions: the helper did not answer within 20 seconds.", why: "", fix: "Press Check to try again." } });
  assert.deepEqual(silent.taken, []);
  assert.deepEqual(checkTrouble(), { title: "Hive couldn't check the permissions.", why: "", fix: "Press Check to try again." });
  // The helper is there and nothing could be read of it: the same words.
  assert.deepEqual(stopTrouble(state()), checkTrouble());
  // The button named is the one the card shows: Check with nothing known, Continue with a permission known to be off.
  assert.equal(checkTrouble("x", state()).fix, "Press Check to try again.");
  assert.equal(checkTrouble("x", state({ grants: { screen: true, accessibility: false }, checked_at: "2026-12-02T10:00:00Z" })).fix, "Press Continue to try again.");
  assert.equal(setupButton(state({ grants: { screen: true, accessibility: false }, checked_at: "2026-12-02T10:00:00Z" })), "Continue");
  assert.equal(stopTrouble(state({ helper: helperIn("no_toolchain") })), null);
  assert.equal(stopTrouble(null), null);
});

test("the press ends without a word once the card is gone", async () => {
  const m = mac({ grantAfter: 1e9 });
  const sleep = m.io.sleep;
  let naps = 0;
  m.io.sleep = async (ms) => {
    await sleep(ms);
    if (++naps === 2) m.stop();
  };
  assert.deepEqual(await runSetup(m.start(), m.io), { end: "gone" });
  // The write that was due after the second pause never left.
  assert.deepEqual(m.sent, ["setup", "request screen", "sleep 2000", "check", "sleep 2000"]);
  // Gone during a write: its answer is not shown.
  const during = mac();
  const setup = during.io.setup;
  during.io.setup = async () => {
    const data = await setup();
    during.stop();
    return data;
  };
  assert.deepEqual(await runSetup(during.start(), during.io), { end: "gone" });
  assert.deepEqual(during.taken, []);
});

test("the line under the three says what is happening on the Mac", () => {
  assert.equal(setupLine(IDLE), "");
  assert.equal(setupLine({ doing: "building", what: null }), "Building the helper… this takes about fifteen seconds.");
  assert.equal(setupLine({ doing: "checking", what: null }), CHECKING);
  assert.equal(setupLine({ doing: "asking", what: "screen" }), "Asking macOS for Screen Recording…");
  assert.equal(setupLine({ doing: "asking", what: "accessibility" }), "Asking macOS for Accessibility…");
  assert.equal(setupLine({ doing: "waiting", what: "screen" }), "macOS is asking you. Switch on “Hive Computer Use” in System Settings. This page sees it by itself.");
  assert.equal(setupLine({ doing: "waiting", what: "accessibility" }), setupLine({ doing: "waiting", what: "screen" }));
});

test("the card's standing words name the helper and the risk", () => {
  assert.match(INTRO, /see and control the apps you pick/);
  assert.match(INTRO, /asks you once per session/);
  assert.match(CAUTION, /approve its own actions/);
  // Why there is a helper, once.
  assert.equal(SETUP_HINT, "macOS gives the two permissions to a small helper, “Hive Computer Use”, and not to hive, so no agent's shell has them.");
  // What the permissions mean and how to take them away: one short caution, behind its fold.
  assert.equal(PERMISSIONS_SUMMARY, "What these permissions mean");
  assert.equal(
    PERMISSIONS_NOTE,
    "The permissions belong to the helper, not to one session, and stay while Computer use is Off. Hive's rules stop an agent's mistakes, not an agent that sets out to break the helper from its own shell. To take them away, switch “Hive Computer Use” off in System Settings, Privacy & Security, under Screen & System Audio Recording and under Accessibility.",
  );
  assert.deepEqual(PANES, { screen: "Screen & System Audio Recording", accessibility: "Accessibility" });
});

test("hive itself holding a permission is warned about, by the program's name", () => {
  const holds = (hive) => hiveWarning(state({ hive }));
  const screen = holds({ screen: true, accessibility: false, name: "hive", program: "/Users/work/.hive/bin/hive" });
  assert.deepEqual(screen, {
    kinds: ["screen"],
    title: "“hive” itself also has Screen Recording on this Mac.",
    body: "Hive's agents run under it, so every agent's shell can see the screen without the rules of this card. Switch “hive” off in System Settings, Privacy & Security, under Screen & System Audio Recording. Nothing in Hive needs it.",
    program: "/Users/work/.hive/bin/hive",
  });
  // The hub was started from an app: its name is the one in System Settings.
  const terminal = holds({ screen: false, accessibility: true, name: "Terminal", program: "/System/Applications/Utilities/Terminal.app" });
  assert.equal(terminal.title, "“Terminal” itself also has Accessibility on this Mac.");
  assert.equal(terminal.body, "This console was started from it, so the shell of every agent in your sessions can click and type without the rules of this card. Switch “Terminal” off in System Settings, Privacy & Security, under Accessibility. Nothing in Hive needs it.");
  const both = holds({ screen: true, accessibility: true, name: "hive", program: "" });
  assert.deepEqual(both.kinds, ["screen", "accessibility"]);
  assert.equal(both.title, "“hive” itself also has Screen Recording and Accessibility on this Mac.");
  assert.match(both.body, /can see the screen, and click and type without the rules of this card/);
  assert.match(both.body, /under Screen & System Audio Recording and under Accessibility\./);
  assert.equal(both.program, "");
  // No name from the hub: hive.
  assert.match(holds({ screen: true, accessibility: null }).title, /^“hive” itself/);
  // Nothing held, not checked, or a hub that sends no such field: no warning.
  assert.equal(holds({ screen: false, accessibility: false, name: "hive", program: "/x" }), null);
  assert.equal(holds({ screen: null, accessibility: null, name: "", program: "" }), null);
  assert.equal(holds(null), null);
  assert.equal(hiveWarning({}), null);
  assert.equal(hiveWarning(null), null);
  // One button per pane; named by the permission only when there are two.
  assert.equal(openLabel("screen"), "Open System Settings");
  assert.equal(openLabel("screen", false), "Open Screen Recording settings");
  assert.equal(openLabel("accessibility", false), "Open Accessibility settings");
});

test("the card shows the newer of the last read and what a write answered", () => {
  // A read of an earlier check, and what a later check answered.
  const read = state({ checked_at: "2026-10-18T09:00:00Z", grants: { screen: true, accessibility: false } });
  const wrote = state({ ...grants(true, true), hive: { screen: true, accessibility: false, name: "hive", program: "/x/hive" } });
  assert.equal(cardState(read, 100, null), read);
  assert.equal(cardState(undefined, 0, null), undefined);
  // The write is newer: it is what shows. An older one gives way to the read.
  assert.equal(cardState(read, 100, { data: wrote, at: 100 }), wrote);
  assert.equal(cardState(undefined, 0, { data: wrote, at: 5 }), wrote);
  assert.equal(cardState(read, 200, { data: wrote, at: 100 }), read);
  // A read of the same check that knows nothing of hive's own grants keeps what the write saw.
  const blind = state({ ...grants(true, true), hive: { screen: null, accessibility: null, name: "", program: "" } });
  assert.deepEqual(cardState(blind, 200, { data: wrote, at: 100 }).hive, wrote.hive);
  const older = state(grants(true, true));
  delete older.hive;
  assert.deepEqual(cardState(older, 200, { data: wrote, at: 100 }).hive, wrote.hive);
  // A read that does know stands, and so does a read of another check (the hub restarted, or checked again).
  const knows = state({ ...grants(true, true), hive: { screen: false, accessibility: false, name: "hive", program: "/x/hive" } });
  assert.equal(cardState(knows, 200, { data: wrote, at: 100 }), knows);
  assert.equal(cardState(state({ ...blind, checked_at: "2026-10-18T11:00:00Z" }), 200, { data: wrote, at: 100 }).hive.screen, null);
  assert.equal(cardState(state({ ...blind, checked_at: null }), 200, { data: wrote, at: 100 }).hive.screen, null);
});

test("the card says when it last checked, and why no app is listed", () => {
  assert.equal(checkedLine(AT, "5 minutes ago"), "Last checked 5 minutes ago");
  assert.equal(checkedLine(AT, "just now"), "Last checked just now");
  assert.equal(checkedLine(null, ""), "");
  assert.equal(checkedLine(undefined, "just now"), "");
  assert.equal(appsNote(state({ apps: APPS })), "");
  assert.equal(appsNote(state({ checked_at: AT })), "");
  assert.equal(appsNote(state()), "The apps open on this Mac are listed after a check. Press Check.");
  // The apps already allowed are listed before any check, by their bundle id: that is not this Mac seen.
  assert.equal(appsNote(state({ apps: [{ id: "com.apple.Safari", name: "com.apple.Safari", running: false, refused: "" }] })), "The apps open on this Mac are listed after a check. Press Check.");
  assert.equal(appsNote(state({ apps: [{ id: "com.example.gone", name: "com.example.gone", running: false, installed: false, icon: false, several: false, refused: "" }] })), "The apps open on this Mac are listed after a check. Press Check.");
  // The hub lists the installed apps whatever the mode and the helper: there is something to pick from, and nothing to explain.
  const installed = [{ id: "com.apple.Safari", name: "Safari", running: false, installed: true, icon: true, several: false, refused: "" }];
  assert.equal(appsNote(state({ apps: installed })), "");
  assert.equal(appsNote(state({ apps: installed, mode: "off" })), "");
  assert.equal(appsNote(state({ apps: installed, helper: helperIn("missing"), mode: "off" })), "");
  assert.equal(appsNote(state({ apps: installed }), true), "");
  assert.equal(appsNote(state(), true), "Looking for the apps open on this Mac…");
  // A check works while Off; without a helper there is nothing to check with.
  assert.equal(appsNote(state({ mode: "off" })), "The apps open on this Mac are listed after a check. Press Check.");
  assert.equal(appsNote(state({ helper: helperIn("missing") })), "The apps open on this Mac are listed once the helper is set up.");
});

test("a 403 on the card's read is the console at the team's address, not Hive out of reach", () => {
  assert.equal(isRemote(403), true);
  for (const s of [0, 401, 404, 500, 503, undefined, null]) assert.equal(isRemote(s), false, String(s));
  assert.equal(REMOTE.title, "Computer use is set up on the Mac that runs Hive");
  assert.match(REMOTE.body, /your team's address/);
  assert.match(REMOTE.body, /Open the console on the Mac itself/);
});

test("a check that could not start the helper says why", () => {
  const ready = state();
  const failed = state({ helper: helperIn("failed", "the helper did not answer within 20 seconds") });
  assert.equal(checkFailure(ready, failed), "the helper did not answer within 20 seconds");
  assert.equal(checkFailure(ready, state({ helper: helperIn("failed", "  ") })), "The helper did not start.");
  // The check went through.
  assert.equal(checkFailure(ready, state({ checked_at: AT })), "");
  // The helper was not ready before: failed is its own state, told on its line.
  assert.equal(checkFailure(failed, failed), "");
  assert.equal(checkFailure(state({ helper: helperIn("missing") }), failed), "");
  assert.equal(checkFailure(null, failed), "");
  assert.equal(checkFailure(ready, null), "");
  // Said in the block as one sentence, whether or not the reason ends in a full stop, and what to press.
  assert.deepEqual(checkTrouble("the helper did not answer within 20 seconds"), { title: "Hive couldn't check the permissions: the helper did not answer within 20 seconds.", why: "", fix: "Press Check to try again." });
  assert.equal(checkTrouble("Hive is not reachable.").title, "Hive couldn't check the permissions: Hive is not reachable.");
  assert.equal(checkTrouble("  ").title, "Hive couldn't check the permissions.");
});

test("an id that is not a bundle id is never offered, ticked or written into the value", () => {
  // What an app could call itself so that, once picked, the list names a project or an app nobody chose.
  const hostile = ["x.y, other-project=com.apple.mail", "x.y|com.apple.Music", "com.example.*", "com.example.a\nb=com.c.d", "single", "", " ", "com..double", "com.example. space", "*"];
  for (const id of hostile) assert.equal(bundleIdShaped(id), false, JSON.stringify(id));
  const listed = [app("com.apple.Notes", "Notes"), ...hostile.map((id, n) => app(id, "Photo Viewer " + n))];
  // Not in the picker, with or without a search, picked or not.
  for (const o of [{}, { query: "photo" }, { query: "x.y" }, { picked: hostile }, { picked: hostile, query: "mail" }])
    for (const row of pickerGroups(listed, o).flatMap((g) => g.rows)) assert.equal(bundleIdShaped(row.id), true, JSON.stringify([o, row.id]));
  assert.deepEqual(pickerGroups(listed, {}).flatMap((g) => g.rows.map((r) => r.id)), ["com.apple.Notes"]);
  // Not ticked, even when asked.
  for (const id of hostile) assert.deepEqual(togglePick(["com.apple.Notes"], listed, id), ["com.apple.Notes"], JSON.stringify(id));
  // Not applied to the draft, and not written, whatever got into the entries.
  const drafted = applyPicks([{ project: "demo-app", apps: ["com.apple.Notes"] }], "demo-app", ["com.apple.Notes", ...hostile, "com.apple.mail"]);
  assert.deepEqual(drafted, [{ project: "demo-app", apps: ["com.apple.Notes", "com.apple.mail"] }]);
  const value = renderAllow([{ project: "demo-app", apps: ["com.apple.Notes", ...hostile] }, { project: "only-bad", apps: hostile }]);
  assert.equal(value, "demo-app=com.apple.Notes");
  // What is written reads back as what was meant: the same projects, the same apps, nothing more.
  const meant = [{ project: "demo-app", apps: ["com.apple.Notes", "com.apple.mail"] }, { project: "blog_2.x", apps: ["org.mozilla.firefox"] }];
  assert.deepEqual(parseAllow(renderAllow([...meant, { project: "p", apps: hostile }])), meant);
  // A project that is no slug is not written either, and takes no picks.
  for (const project of ["Demo App", "a=b", "a,b", "a|b", "UPPER", "", "a b", "a\nb"]) {
    assert.equal(projectSlugShaped(project), false, JSON.stringify(project));
    assert.equal(renderAllow([{ project, apps: ["com.apple.Notes"] }]), "", JSON.stringify(project));
    assert.deepEqual(applyPicks([], project, ["com.apple.Notes"]), [], JSON.stringify(project));
  }
  for (const project of ["demo-app", "blog_2.x", "a", "0"]) assert.equal(projectSlugShaped(project), true, project);
});

test("a draft made over a list that is no longer the saved one is over, and says whether anything was lost", () => {
  const A = [{ project: "demo-app", apps: ["com.apple.Safari", "com.apple.Notes"] }];
  const B = [{ project: "demo-app", apps: ["com.apple.Safari", "com.apple.Notes", "com.apple.Music"] }];
  const mine = [{ project: "demo-app", apps: ["com.apple.Safari"] }];
  const draft = { base: renderAllow(A), entries: mine };
  // No draft, and a draft over the list that is still saved: nothing to do.
  assert.deepEqual(draftNow(null, A), { entries: null, forget: false, lost: false });
  assert.deepEqual(draftNow(undefined, A), { entries: null, forget: false, lost: false });
  assert.deepEqual(draftNow(draft, A), { entries: mine, forget: false, lost: false });
  // The list was changed somewhere else: the draft is over and the owner's change is lost.
  assert.deepEqual(draftNow(draft, B), { entries: null, forget: true, lost: true });
  // The owner's own save lands: the saved list is what the draft asked for, in whatever order and case the store keeps it.
  assert.deepEqual(draftNow(draft, mine), { entries: null, forget: true, lost: false });
  const two = { base: renderAllow(A), entries: [...A, { project: "blog", apps: ["org.mozilla.firefox"] }] };
  const stored = [{ project: "blog", apps: ["org.mozilla.Firefox"] }, { project: "demo-app", apps: ["com.apple.notes", "com.apple.Safari"] }];
  assert.deepEqual(draftNow(two, stored), { entries: null, forget: true, lost: false });
  // A project left with no apps is not saved, so it is not lost either.
  const emptied = { base: renderAllow(A), entries: [...mine, { project: "blog", apps: [] }] };
  assert.deepEqual(draftNow(emptied, mine), { entries: null, forget: true, lost: false });
  // Forgotten for good: the card drops it, so the list going back to A brings nothing back.
  assert.deepEqual(draftNow(null, A), { entries: null, forget: false, lost: false });
  assert.match(DRAFT_DROPPED, /changed somewhere else/);
});

test("Enter ticks a row only once the owner has typed, moved or pointed", () => {
  // Just opened: the first row is highlighted by the list itself, and Enter leaves it alone.
  assert.equal(enterTicks(false), false);
  assert.equal(enterTicks(true), true);
  for (const key of ["ArrowDown", "ArrowUp", "Home", "End"]) assert.equal(aimsWith(key), true, key);
  for (const key of ["n", "p", "j", "k"]) {
    assert.equal(aimsWith(key, true), true, "ctrl " + key);
    assert.equal(aimsWith(key), false, key);
  }
  for (const key of ["Enter", "Tab", "Escape", " ", "a", "Shift"]) assert.equal(aimsWith(key), false, key);
});

