import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { register } from "node:module";
import { test } from "node:test";

// trackers-state.ts imports lib/format extensionless, the way Next resolves
// it; the hub's test loader resolves it here.
register("../project/tsx-test-loader.mjs", import.meta.url);

const {
  SECRET_REF,
  authOf,
  canTry,
  chipState,
  emptyTrackerForm,
  everyWords,
  externalChip,
  formFromTracker,
  formReady,
  helpParts,
  inSentence,
  issueStateWords,
  issueStatusText,
  trackerPlace,
  kindOf,
  nextReadText,
  openTasksText,
  readsText,
  removeWords,
  removedText,
  sampleHeading,
  suggestedName,
  syncLine,
  syncToast,
  testToast,
  trackerInput,
  trackerLogo,
  trackerPatch,
  trackerState,
  trackersNote,
  validateTrackerForm,
  withKind,
} = await import("./trackers-state.ts");

// The kinds as the hub describes them: the mock's copy of GET trackers/options.
const options = JSON.parse(await readFile(new URL("../../../mock/api/trackers/options.json", import.meta.url), "utf8"));
const fixture = JSON.parse(await readFile(new URL("../../../mock/api/trackers.json", import.meta.url), "utf8"));
const NOW = Date.parse("2026-09-07T08:49:00Z");
const tracker = (more = {}) => ({ ...fixture.trackers[0], ...more });

test("the options name the five kinds in the contract's order, each with what the form draws", () => {
  assert.deepEqual(options.kinds.map((k) => k.kind), ["jira-cloud", "jira-dc", "github", "gitlab", "azure-devops"]);
  for (const k of options.kinds) {
    for (const field of ["url", "scope", "filter"]) {
      assert.ok(k[field].label, k.kind + " " + field + " has a label");
      assert.equal(typeof k[field].placeholder, "string");
      assert.equal(typeof k[field].help, "string");
    }
    assert.equal(typeof k.scope.required, "boolean");
    assert.ok(k.auths.length, k.kind + " has a way to sign in");
    for (const a of k.auths) for (const field of ["help", "label", "name", "secret_label", "user_label", "user_placeholder"]) assert.equal(typeof a[field], "string", k.kind + " " + a.name + " has " + field);
  }
  assert.deepEqual(options.defaults, { every_minutes: 15, max_open: 10, priority: 10 });
  assert.deepEqual(options.limits, { every_minutes: [5, 1440], max_open: [1, 100] });
});

test("trackerState: On, Paused, Could not read, Not read yet", () => {
  assert.deepEqual(trackerState(tracker()), { kind: "on", status: "connected", label: "On" });
  assert.deepEqual(trackerState(tracker({ status: "disabled" })), { kind: "paused", status: "paused", label: "Paused" });
  assert.deepEqual(trackerState(tracker({ last_sync_ok: false })), { kind: "failed", status: "failed", label: "Could not read" });
  assert.deepEqual(trackerState(tracker({ last_sync_at: "", last_sync_ok: null })), { kind: "unread", status: "pending", label: "Not read yet" });
  // Paused wins over a failed read: the tracker is not being read at all.
  assert.equal(trackerState(tracker({ status: "disabled", last_sync_ok: false })).label, "Paused");
});

test("chipState: a tracker as one chip on the Tasks page", () => {
  const t = tracker({ name: "shop-jira", kind_title: "Jira Cloud", open_tasks: 3 });
  assert.deepEqual(chipState(t), { words: "3 open", tone: "ok", label: "shop-jira, Jira Cloud: 3 open" });
  assert.equal(chipState({ ...t, open_tasks: 0 }).words, "0 open");
  assert.equal(chipState({ ...t, open_tasks: 1 }).words, "1 open");
  assert.deepEqual(chipState({ ...t, status: "disabled" }), { words: "Paused", tone: "paused", label: "shop-jira, Jira Cloud: Paused" });
  assert.deepEqual(chipState({ ...t, last_sync_ok: false }), { words: "Could not read", tone: "bad", label: "shop-jira, Jira Cloud: Could not read" });
  assert.deepEqual(chipState({ ...t, last_sync_at: "", last_sync_ok: null }), { words: "Not read yet", tone: "neutral", label: "shop-jira, Jira Cloud: Not read yet" });
  // Paused wins over a failed read, as on the tracker's card; the count is said only for one that is read.
  assert.equal(chipState({ ...t, status: "disabled", last_sync_ok: false }).tone, "paused");
  // Every tracker of the demo has a chip, and none says a state the card does not.
  for (const row of fixture.trackers) {
    const chip = chipState(row);
    assert.ok(chip.label.startsWith(row.name + ", " + row.kind_title + ": "), row.id);
    assert.equal(chip.tone === "ok", trackerState(row).kind === "on", row.id);
  }
});

test("syncLine says when it was read and what the read found", () => {
  assert.deepEqual(syncLine(tracker(), NOW), { text: "Read 4 minutes ago: 3 open issues match; 1 filed (TASK-009)", tone: "ok" });
  assert.deepEqual(syncLine(tracker({ last_sync_note: "" }), NOW), { text: "Read 4 minutes ago.", tone: "ok" });
  assert.deepEqual(syncLine(fixture.trackers[2], NOW), { text: "Could not read 2 hours ago: Jira answered 401: the personal access token is wrong or has expired", tone: "bad" });
  assert.deepEqual(syncLine(tracker({ last_sync_at: "", last_sync_ok: null, last_sync_note: "" }), NOW), { text: "Not read yet.", tone: "neutral" });
  assert.deepEqual(syncLine(fixture.trackers[1], NOW), { text: "Paused. Last read 3 days ago.", tone: "neutral" });
  assert.deepEqual(syncLine(tracker({ status: "disabled", last_sync_at: "", last_sync_ok: null }), NOW), { text: "Paused. Not read yet.", tone: "neutral" });
  assert.equal(syncLine(tracker({ status: "disabled", last_sync_ok: false, last_sync_note: "Jira answered 401: no\nstack" }), NOW).text, "Paused. Could not read 4 minutes ago: Jira answered 401: no");
});

test("nextReadText and everyWords", () => {
  assert.equal(nextReadText(tracker(), NOW), "Reads again in 11 minutes");
  assert.equal(nextReadText(tracker({ next_sync_at: "2026-09-07T08:49:20Z" }), NOW), "Reads again in a moment");
  assert.equal(nextReadText(tracker({ next_sync_at: "2026-09-07T08:00:00Z" }), NOW), "Reads again in a moment", "an overdue read is about to happen");
  assert.equal(nextReadText(tracker({ status: "disabled" }), NOW), "");
  assert.equal(nextReadText(tracker({ next_sync_at: "" }), NOW), "");
  assert.equal(everyWords(15), "every 15 minutes");
  assert.equal(everyWords(60), "every hour");
  assert.equal(everyWords(120), "every 2 hours");
  assert.equal(everyWords(1440), "every day");
  assert.equal(everyWords(90), "every 90 minutes");
});

test("readsText says the scope and the filter in plain words, by the kind's own word for its filter", () => {
  const k = (kind) => kindOf(options, kind);
  assert.equal(readsText({ kind: "jira-cloud", scope: "SHOP", filter: "labels = hive" }, k("jira-cloud")), "Open issues of SHOP that match labels = hive");
  assert.equal(readsText({ kind: "jira-cloud", scope: "", filter: "labels = hive" }, k("jira-cloud")), "Open issues that match labels = hive");
  assert.equal(readsText({ kind: "github", scope: "acme/client", filter: "hive" }, k("github")), "Open issues of acme/client labelled hive");
  assert.equal(readsText({ kind: "gitlab", scope: "acme/shop", filter: "hive, bug" }, k("gitlab")), "Open issues of acme/shop labelled hive and bug");
  assert.equal(readsText({ kind: "azure-devops", scope: "Shop", filter: "hive,urgent , ui" }, k("azure-devops")), "Open issues of Shop tagged hive, urgent and ui");
  assert.equal(readsText({ kind: "github", scope: "acme/client", filter: "" }, k("github")), "Every open issue of acme/client");
  // Without the options (still loading) the filter is quoted as it is.
  assert.equal(readsText({ kind: "github", scope: "acme/client", filter: "hive" }, undefined), "Open issues of acme/client that match hive");
});

test("openTasksText counts the open tasks against the limit", () => {
  assert.deepEqual(openTasksText({ open_tasks: 3, max_open: 10 }), { text: "3 of 10 tasks open", full: false });
  assert.deepEqual(openTasksText({ open_tasks: 10, max_open: 10 }), { text: "10 of 10 tasks open, so new issues wait", full: true });
});

test("trackersNote names the paused and the ones that could not be read", () => {
  assert.equal(trackersNote([]), "");
  assert.equal(trackersNote(fixture.trackers), "1 could not be read. 1 paused.");
  assert.equal(trackersNote([tracker()]), "Hive reads it and files its issues as tasks.");
  assert.equal(trackersNote([tracker(), tracker()]), "Hive reads them and files their issues as tasks.");
  assert.equal(trackersNote([tracker({ status: "disabled" })]), "It is paused.");
  assert.equal(trackersNote([tracker({ status: "disabled" }), tracker({ status: "disabled" })]), "All paused.");
});

test("trackerLogo: the marks the console has", () => {
  assert.equal(trackerLogo("jira-cloud"), "jira");
  assert.equal(trackerLogo("jira-dc"), "jira");
  assert.equal(trackerLogo("github"), "github");
  assert.equal(trackerLogo("gitlab"), "");
  assert.equal(trackerLogo("azure-devops"), "");
});

test("an issue that is closed or gone says so in words", () => {
  assert.equal(issueStateWords("open", "Jira Cloud"), "");
  assert.equal(issueStateWords("closed", "Jira Cloud"), "closed in Jira Cloud");
  assert.equal(issueStateWords("gone", "GitHub"), "no longer in the filter");
  assert.equal(issueStateWords("closed", ""), "closed in the tracker");
  assert.equal(issueStateWords("closed", "GitHub Issues"), "closed in GitHub");
  assert.deepEqual(["Jira Cloud", "Jira Data Center", "GitHub Issues", "GitLab Issues", "Azure DevOps", ""].map(trackerPlace), ["Jira Cloud", "Jira Data Center", "GitHub", "GitLab", "Azure DevOps", "the tracker"]);
  assert.equal(issueStatusText({ status: "In Progress", state: "open" }, "Jira Cloud"), "In Progress");
  assert.equal(issueStatusText({ status: "Done", state: "closed" }, "Jira Cloud"), "Done, closed in Jira Cloud");
  assert.equal(issueStatusText({ status: "closed", state: "closed" }, "GitHub"), "Closed in GitHub");
  assert.equal(issueStatusText({ status: "open", state: "gone" }, "GitHub"), "open, no longer in the filter");
  assert.equal(issueStatusText({ status: "", state: "gone" }, "GitHub"), "No longer in the filter");
});

test("externalChip: the key and the tracker, the link, and the state in words", () => {
  const x = { tracker_id: "TRK-001", tracker_name: "shop-jira", kind: "jira-cloud", kind_title: "Jira Cloud", key: "SHOP-42", url: "https://acme.atlassian.net/browse/SHOP-42", status: "In Progress", state: "open" };
  assert.deepEqual(externalChip(x), {
    label: "SHOP-42 \u00b7 Jira Cloud",
    place: "Jira Cloud",
    href: "https://acme.atlassian.net/browse/SHOP-42",
    state: "",
    title: "Open SHOP-42 in Jira Cloud. Its status there: In Progress. Filed by the tracker shop-jira.",
  });
  assert.equal(externalChip({ ...x, state: "closed", status: "Done" }).state, "closed in Jira Cloud");
  assert.equal(externalChip({ ...x, state: "gone" }).state, "no longer in the filter");
  assert.equal(externalChip({ ...x, status: "" }).title, "Open SHOP-42 in Jira Cloud. Filed by the tracker shop-jira.");
  // The hub's titles for GitHub and GitLab end in "Issues"; the chip names the place alone, so it fits a narrow card.
  const gl = externalChip({ ...x, kind: "gitlab", kind_title: "GitLab Issues", key: "gitlab-runner#1611", state: "closed", status: "closed" });
  assert.equal(gl.label, "gitlab-runner#1611 \u00b7 GitLab");
  assert.equal(gl.state, "closed in GitLab");
  assert.equal(externalChip({ ...x, kind_title: "" }).label, "SHOP-42 \u00b7 the tracker");
});

test("emptyTrackerForm starts from the kind's defaults and its first sign-in", () => {
  const first = options.kinds[0];
  const f = emptyTrackerForm(options, "demo-app");
  assert.deepEqual(f, { name: "", kind: first.kind, project: "demo-app", url: first.url.default, scope: "", filter: first.filter.default, auth: first.auths[0].name, auth_user: "", secret_ref: "", every_minutes: String(options.defaults.every_minutes), max_open: String(options.defaults.max_open), priority: String(options.defaults.priority) });
  assert.equal(emptyTrackerForm(options, "", "github").kind, "github");
  assert.equal(emptyTrackerForm(options, "", "nope").kind, first.kind, "an unknown kind starts from the first");
  // Every kind's defaults come from its options.
  for (const k of options.kinds) {
    const e = emptyTrackerForm(options, "", k.kind);
    assert.equal(e.url, k.url.default);
    assert.equal(e.filter, k.filter.default);
    assert.equal(e.auth, k.auths[0].name);
  }
});

test("withKind follows the new kind's defaults but keeps what the person wrote", () => {
  const start = emptyTrackerForm(options, "demo-app");
  const gh = withKind({ ...start, scope: "SHOP", auth_user: "me@acme.example" }, "github", options);
  assert.equal(gh.kind, "github");
  assert.equal(gh.url, kindOf(options, "github").url.default, "an empty address takes the new default");
  assert.equal(gh.filter, kindOf(options, "github").filter.default, "an untouched filter takes the new default");
  assert.equal(gh.scope, "", "a Jira project key is not a repository");
  assert.equal(gh.auth, kindOf(options, "github").auths[0].name);
  assert.equal(gh.project, "demo-app");
  const own = withKind({ ...start, url: "https://acme.atlassian.net", filter: "labels = shop" }, "jira-dc", options);
  assert.equal(own.url, "https://acme.atlassian.net", "an address of the person's own stays");
  assert.equal(own.filter, "labels = shop");
  assert.equal(own.auth, kindOf(options, "jira-dc").auths[0].name, "Data Center's first sign-in");
  // On from GitHub to GitLab: GitHub's default address is replaced, not kept.
  assert.equal(withKind(gh, "gitlab", options).url, kindOf(options, "gitlab").url.default);
  assert.equal(withKind(start, "jira-cloud", options), start, "the same kind changes nothing");
  assert.equal(withKind(start, "nope", options), start);
});

test("suggestedName: what is read, then the tracker's family; a number when taken", () => {
  assert.equal(suggestedName("jira-cloud", "SHOP"), "shop-jira");
  assert.equal(suggestedName("jira-dc", ""), "jira");
  assert.equal(suggestedName("github", "acme/client"), "client-github");
  assert.equal(suggestedName("gitlab", "acme/web/Shop App"), "shop-app-gitlab");
  assert.equal(suggestedName("azure-devops", "Shop"), "shop-azure");
  assert.equal(suggestedName("jira-cloud", "SHOP", ["shop-jira"]), "shop-jira-2");
  assert.equal(suggestedName("jira-cloud", "SHOP", ["shop-jira", "shop-jira-2"]), "shop-jira-3");
  assert.equal(suggestedName("github", "acme/github"), "github");
});

test("trackerInput sends the user and the secret only when the sign-in asks for them", () => {
  const f = { ...emptyTrackerForm(options, "demo-app"), name: " shop-jira ", url: "https://acme.atlassian.net/ ", scope: " SHOP ", auth_user: " owner@acme.example ", secret_ref: " keychain://hive/shop-jira " };
  assert.deepEqual(trackerInput(f, options), {
    name: "shop-jira",
    kind: "jira-cloud",
    project: "demo-app",
    url: "https://acme.atlassian.net",
    scope: "SHOP",
    filter: kindOf(options, "jira-cloud").filter.default,
    auth: "basic",
    auth_user: "owner@acme.example",
    secret_ref: "keychain://hive/shop-jira",
    every_minutes: options.defaults.every_minutes,
    max_open: options.defaults.max_open,
    priority: options.defaults.priority,
  });
  const none = trackerInput({ ...f, auth: "none" }, options);
  assert.equal(none.auth_user, "");
  assert.equal(none.secret_ref, "");
  // Azure DevOps signs in with a token alone: no user travels.
  const azure = trackerInput({ ...emptyTrackerForm(options, "demo-app", "azure-devops"), name: "shop-azure", url: "https://dev.azure.com/acme", scope: "Shop", auth_user: "left over", secret_ref: "op://Hive/azure/pat" }, options);
  assert.equal(azure.auth, "basic");
  assert.equal(azure.auth_user, "");
  assert.equal(azure.secret_ref, "op://Hive/azure/pat");
});

test("trackerPatch names only what changed", () => {
  const t = fixture.trackers[0];
  const f = formFromTracker(t);
  assert.deepEqual(trackerPatch(t, f, options), {});
  assert.deepEqual(trackerPatch(t, { ...f, filter: "labels = shop", max_open: "4" }, options), { filter: "labels = shop", max_open: 4 });
  assert.deepEqual(trackerPatch(t, { ...f, auth: "none" }, options), { auth: "none", auth_user: "", secret_ref: "" });
});

test("validateTrackerForm refuses what the hub would refuse, in sentences", () => {
  // The sentences name a field by the kind's own label for it, with its placeholder as the example.
  const jira = kindOf(options, "jira-cloud");
  const github = kindOf(options, "github");
  const secretOf = (k) => inSentence(k.auths[0].secret_label);
  const [minEvery, maxEvery] = options.limits.every_minutes;
  const [minOpen, maxOpen] = options.limits.max_open;
  const good = { ...emptyTrackerForm(options, "demo-app"), name: "shop-jira", url: "https://acme.atlassian.net", auth_user: "owner@acme.example", secret_ref: "keychain://hive/shop-jira" };
  assert.deepEqual(validateTrackerForm(good, options, { saving: true, taken: [] }), []);
  assert.equal(formReady(good, options), true);
  assert.equal(canTry(good, options), true);
  const says = (f, o = { saving: true }) => validateTrackerForm(f, options, o);
  assert.deepEqual(says({ ...good, name: "" }), ["Give the tracker a name."]);
  assert.deepEqual(says({ ...good, name: "Shop Jira" }), ["The name is lowercase letters, digits and dashes, 64 at most, such as shop-jira."]);
  assert.deepEqual(says(good, { saving: true, taken: ["shop-jira"] }), ["Another tracker is named shop-jira already."]);
  assert.equal(formReady(good, options, ["shop-jira"]), false);
  assert.deepEqual(says({ ...good, project: "" }), ["Pick the Hive project its tasks go to."]);
  assert.deepEqual(says({ ...good, url: "" }), [jira.url.label + " is missing, for example " + jira.url.placeholder + "."]);
  assert.deepEqual(says({ ...good, url: "acme.atlassian.net" }), [jira.url.label + " starts with https:// (or http://)."]);
  assert.deepEqual(says({ ...good, secret_ref: "" }), ["Say where the " + secretOf(jira) + " is kept."]);
  assert.deepEqual(says({ ...good, secret_ref: "ATATT3xFfGF0-the-token-itself" }), ["Give a reference to where the " + secretOf(jira) + " is kept (op://, keychain:// or file://), never the secret itself."]);
  const often = "How often is a whole number of minutes from " + minEvery + " to " + maxEvery + ".";
  assert.deepEqual(says({ ...good, every_minutes: String(minEvery - 1) }), [often]);
  assert.deepEqual(says({ ...good, every_minutes: "7.5" }), [often]);
  assert.deepEqual(says({ ...good, every_minutes: String(minEvery) }), []);
  const most = "The most open tasks at once is a whole number from " + minOpen + " to " + maxOpen + ".";
  assert.deepEqual(says({ ...good, max_open: "" }), [most]);
  assert.deepEqual(says({ ...good, max_open: String(maxOpen + 1) }), [most]);
  assert.deepEqual(says({ ...good, max_open: String(maxOpen) }), []);
  assert.deepEqual(says({ ...good, kind: "trello" }), ["Pick the kind of tracker."]);
  assert.deepEqual(says({ ...good, auth: "oauth" }), ["Pick how Hive signs in."]);
  // No sign-in needs no secret; a Jira project key is optional.
  assert.deepEqual(says({ ...good, auth: "none", secret_ref: "", scope: "" }), []);
  // GitHub needs a repository; its token label reads in a sentence.
  const gh = { ...emptyTrackerForm(options, "demo-lib", "github"), name: "client-github" };
  assert.deepEqual(says(gh), [github.scope.label + " is missing, for example " + github.scope.placeholder + ".", "Say where the " + secretOf(github) + " is kept."]);
});

test("Try it needs neither a name nor a project, Save does", () => {
  const typed = { ...emptyTrackerForm(options, ""), url: "https://acme.atlassian.net", secret_ref: "op://Hive/jira/token" };
  assert.equal(canTry(typed, options), true);
  assert.equal(formReady(typed, options), false);
  assert.deepEqual(validateTrackerForm(typed, options, { saving: true }), ["Give the tracker a name.", "Pick the Hive project its tasks go to."]);
  assert.equal(canTry({ ...typed, url: "" }, options), false);
});

test("SECRET_REF takes a reference and never a secret", () => {
  for (const ok of ["op://Hive/shop-jira/token", "keychain://hive/shop-jira", "file:///Users/dana/.secrets/jira"]) assert.match(ok, SECRET_REF);
  for (const no of ["ghp_abc123", "op://Hive/item", "keychain://hive", "file://relative/path", "https://example.com/token", ""]) assert.doesNotMatch(no, SECRET_REF);
});

test("inSentence lowers a label's capital and leaves an acronym", () => {
  assert.equal(inSentence("API token"), "API token");
  assert.equal(inSentence("Personal access token"), "personal access token");
  assert.equal(inSentence("Password"), "password");
  assert.equal(inSentence("PAT"), "PAT");
  // A product's name keeps its capital, wherever the real hub's labels put one.
  assert.equal(inSentence("GitHub token"), "GitHub token");
  assert.equal(inSentence("Atlassian API token"), "Atlassian API token");
  assert.equal(inSentence("Azure DevOps personal access token"), "Azure DevOps personal access token");
  assert.equal(inSentence("Access token"), "access token");
  assert.equal(inSentence("access token"), "access token");
  assert.equal(inSentence("TOKEN for Jira"), "TOKEN for Jira");
  assert.equal(inSentence(""), "");
  assert.ok(authOf(kindOf(options, "jira-dc"), "basic").user_label, "Data Center's name and password asks for a user");
  assert.equal(authOf(kindOf(options, "jira-dc"), "oauth"), undefined);
});

test("helpParts sets the web addresses of a help text apart", () => {
  assert.deepEqual(helpParts("Create one at https://id.atlassian.com/manage-profile/security/api-tokens"), [{ text: "Create one at " }, { text: "https://id.atlassian.com/manage-profile/security/api-tokens", href: "https://id.atlassian.com/manage-profile/security/api-tokens" }]);
  assert.deepEqual(helpParts("See https://a.example/x. Then (https://b.example/y) too."), [{ text: "See " }, { text: "https://a.example/x", href: "https://a.example/x" }, { text: ". Then (" }, { text: "https://b.example/y", href: "https://b.example/y" }, { text: ") too." }]);
  assert.deepEqual(helpParts("No address here."), [{ text: "No address here." }]);
  assert.deepEqual(helpParts(""), []);
});

test("what a read answered: the sample's heading and the toasts", () => {
  const issue = (key) => ({ key, title: "t", url: "u", status: "To Do" });
  assert.equal(sampleHeading({ matches: 3, sample: [issue("A-1"), issue("A-2"), issue("A-3")] }), "The 3 issues Hive would file as tasks");
  assert.equal(sampleHeading({ matches: 12, sample: [issue("A-1"), issue("A-2")] }), "The first 2 of 12 issues Hive would file as tasks");
  assert.equal(sampleHeading({ matches: null, sample: [issue("A-1")] }), "The issue Hive would file as a task");
  assert.equal(sampleHeading({ matches: 0, sample: [] }), "No open issue matches yet. Hive files the first one that does.");
  assert.equal(sampleHeading({ matches: null, sample: [] }), "");
  assert.deepEqual(syncToast("shop-jira", { ok: true, note: "4 open issues match; 1 filed (TASK-008)", filed: [{ task_id: "TASK-008", key: "SHOP-52", title: "x" }] }), { ok: true, title: "shop-jira: 1 new task", description: "4 open issues match; 1 filed (TASK-008)" });
  assert.equal(syncToast("shop-jira", { ok: true, note: "3 open issues match; nothing new", filed: [] }).title, "shop-jira: nothing new");
  assert.equal(syncToast("shop-jira", { ok: true, note: "", filed: [{}, {}] }).title, "shop-jira: 2 new tasks");
  assert.deepEqual(syncToast("ops-jira", { ok: false, note: "Jira answered 401: the token is wrong", filed: [] }), { ok: false, title: "Hive could not read ops-jira", description: "Jira answered 401: the token is wrong" });
  assert.deepEqual(testToast("shop-jira", { ok: true, note: "Jira Cloud at acme.atlassian.net. 3 open issues match." }), { ok: true, title: "shop-jira answers", description: "Jira Cloud at acme.atlassian.net. 3 open issues match." });
  assert.equal(testToast("ops-jira", { ok: false, note: "Jira answered 401" }).title, "ops-jira did not answer");
});

test("removing a tracker says the tasks stay", () => {
  assert.equal(removeWords({ name: "shop-jira", linked: 5, kind_title: "Jira Cloud" }), "Hive stops reading shop-jira. The 5 tasks it filed stay as they are. Nothing changes in Jira Cloud.");
  assert.equal(removeWords({ name: "client-github", linked: 1, kind_title: "GitHub" }), "Hive stops reading client-github. The task it filed stays as it is. Nothing changes in GitHub.");
  assert.equal(removeWords({ name: "ops-jira", linked: 0, kind_title: "Jira Data Center" }), "Hive stops reading ops-jira. It has filed no task yet. Nothing changes in Jira Data Center.");
  assert.equal(removedText("shop-jira", 5), "Removed shop-jira. Its 5 tasks stay.");
  assert.equal(removedText("client-github", 1), "Removed client-github. Its task stays.");
  assert.equal(removedText("ops-jira", 0), "Removed ops-jira.");
});

test("the console's words: no jargon in what a card or the form says", () => {
  const said = [
    ...fixture.trackers.flatMap((t) => [trackerState(t).label, syncLine(t, NOW).text, readsText(t, kindOf(options, t.kind)), openTasksText(t).text, removeWords(t)]),
    trackersNote(fixture.trackers),
    ...validateTrackerForm(emptyTrackerForm(options, ""), options, { saving: true }),
  ].join("\n");
  assert.doesNotMatch(said, /\b(sync engine|connector|integration|disabled|enabled)\b/i);
});
