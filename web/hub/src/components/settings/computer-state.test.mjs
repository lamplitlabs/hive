import assert from "node:assert/strict";
import { test } from "node:test";
import {
  ASK_NOTE,
  CAUTION,
  DRAFT_DROPPED,
  GRANTS,
  INTRO,
  MODES,
  NOT_CHECKED,
  NOT_CHECKED_YET,
  NOT_FOUND,
  NOT_INSTALLED,
  NO_APPS,
  NO_PROJECTS,
  OFF_NOTE,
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
  askFailedLine,
  browserMark,
  browserName,
  browserWarning,
  bundleIdShaped,
  canCheck,
  cautionLine,
  checkFailedLine,
  checkFailure,
  checkedLine,
  consoleBrowser,
  draftNow,
  enterTicks,
  grantRow,
  grantView,
  iconPath,
  isBrowser,
  isRemote,
  needsFirstCheck,
  permissionsNote,
  helperView,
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
  assert.equal(appsNote(state({ apps: [{ id: "com.example.gone", name: "com.example.gone", running: false, installed: false, icon: false, several: false, refused: "" }] })), "The apps open on this Mac are listed after a check. Press Check again.");
  // The hub lists the installed apps whatever the mode and the helper: there is something to pick from, and nothing to explain.
  const installed = [{ id: "com.apple.Safari", name: "Safari", running: false, installed: true, icon: true, several: false, refused: "" }];
  assert.equal(appsNote(state({ apps: installed })), "");
  assert.equal(appsNote(state({ apps: installed, mode: "off" })), "");
  assert.equal(appsNote(state({ apps: installed, helper: helperIn("missing"), mode: "off" })), "");
  assert.equal(appsNote(state({ apps: installed }), true), "");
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

