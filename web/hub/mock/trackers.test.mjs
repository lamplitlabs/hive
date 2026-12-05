import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { readFile } from "node:fs/promises";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import test from "node:test";
import { createTrackersMock, issueKey, issueUrl, trackerFamily } from "./trackers.mjs";

const here = dirname(fileURLToPath(import.meta.url));
const load = async (rel) => JSON.parse(await readFile(join(here, "api", rel), "utf8"));
const fixture = await load("trackers.json");
const options = await load("trackers/options.json");

// The mock answers the shapes the hub serializes (the issue trackers
// contract) and the owner console (web/hub/src/lib/api.ts) reads.
const TRACKER_KEYS = ["auth", "auth_user", "created_at", "created_by", "every_minutes", "filter", "id", "kind", "kind_title", "last_sync_at", "last_sync_note", "last_sync_ok", "linked", "max_open", "name", "next_sync_at", "open_tasks", "priority", "project", "scope", "secret_ref", "status", "updated_at", "url"];
const LINK_KEYS = ["external_id", "first_seen_at", "key", "last_seen_at", "state", "status", "task_id", "task_status", "title", "tracker_id", "url"];
const TRY_KEYS = ["matches", "note", "ok", "sample"];
const SYNC_KEYS = ["cancelled", "filed", "matches", "note", "noted", "ok", "tracker", "updated", "waiting"];
const EXTERNAL_KEYS = ["key", "kind", "kind_title", "state", "status", "tracker_id", "tracker_name", "url"];

const NOW = "2026-09-07T08:49:00Z";
const keys = (o) => Object.keys(o).sort();
// The options may carry more than the contract names; what it names must be there.
const has = (o, names, what) => {
  for (const n of names) assert.ok(n in o, what + " has " + n);
};
const kindOf = (name) => options.kinds.find((k) => k.kind === name);
const q = (s = "") => new URLSearchParams(s);
// The task fixtures the mock starts from (api/tasks.json): six tasks, none filed by a tracker.
const seedTasks = () => [
  { id: "TASK-001", project: "demo-app", status: "planned", title: "Add passwordless sign-in" },
  { id: "TASK-002", project: "demo-app", status: "in_progress", title: "Fix the flaky checkout test" },
  { id: "TASK-003", project: "demo-lib", status: "review", title: "Publish v2 of the client" },
  { id: "TASK-004", project: "demo-app", status: "cancelled", title: "Retire the legacy export" },
  { id: "TASK-005", project: "demo-app", status: "done", title: "Show the delivery estimate at checkout" },
  { id: "TASK-006", project: "demo-lib", status: "in_progress", title: "Add a timeout option to the upload call" },
];

function mock(more = {}) {
  const tasks = seedTasks();
  const events = [];
  const m = createTrackersMock({
    data: structuredClone(fixture),
    options,
    projects: () => ["demo-app", "demo-lib"],
    tasks: () => tasks,
    fileTask: (row) => {
      const t = { id: row.id ?? "TASK-" + String(tasks.length + 1).padStart(3, "0"), ...row };
      tasks.push(t);
      return t;
    },
    now: () => NOW,
    emit: (actor, action, subject, detail) => events.push({ actor, action, subject, detail }),
    ...more,
  });
  return { m, tasks, events };
}
const input = (more = {}) => ({ name: "web-gitlab", kind: "gitlab", project: "demo-app", scope: "acme/web", secret_ref: "op://Hive/gitlab/token", ...more });

test("the fixtures follow the contract: five kinds in order, three trackers on the mock's projects", () => {
  assert.deepEqual(options.kinds.map((k) => k.kind), ["jira-cloud", "jira-dc", "github", "gitlab", "azure-devops"]);
  has(options, ["defaults", "kinds", "limits"], "options");
  for (const k of options.kinds) {
    has(k, ["about", "auths", "filter", "kind", "scope", "title", "url"], k.kind);
    has(k.url, ["default", "help", "label", "placeholder"], k.kind + " url");
    has(k.scope, ["help", "label", "placeholder", "required"], k.kind + " scope");
    has(k.filter, ["default", "help", "label", "placeholder"], k.kind + " filter");
    for (const a of k.auths) has(a, ["help", "label", "name", "secret_label", "user_label", "user_placeholder"], k.kind + " sign-in " + a.name);
  }
  const kind = (name) => options.kinds.find((k) => k.kind === name);
  assert.deepEqual(kind("jira-cloud").auths.map((a) => a.name), ["basic", "none"]);
  assert.deepEqual(kind("jira-dc").auths.map((a) => a.name), ["bearer", "basic", "none"]);
  assert.deepEqual(kind("github").auths.map((a) => a.name), ["bearer", "none"]);
  assert.deepEqual(kind("gitlab").auths.map((a) => a.name), ["bearer", "none"]);
  assert.deepEqual(kind("azure-devops").auths.map((a) => a.name), ["basic", "bearer"]);
  assert.equal(kind("azure-devops").auths[0].user_label, "", "a personal access token alone: no user field");
  assert.equal(kind("github").url.default, "https://api.github.com");
  assert.equal(kind("gitlab").url.default, "https://gitlab.com");
  assert.deepEqual(options.kinds.map((k) => k.scope.required), [false, false, true, true, true]);
  assert.equal(kind("jira-cloud").filter.default, "labels = hive");
  for (const name of ["github", "gitlab", "azure-devops"]) assert.equal(kind(name).filter.default, "hive", name + " reads the label or tag hive by default");

  assert.deepEqual(fixture.trackers.map((t) => [t.kind, t.status, t.last_sync_ok]), [["jira-cloud", "enabled", true], ["github", "disabled", true], ["jira-dc", "enabled", false]]);
  assert.match(fixture.trackers[2].last_sync_note, /^Jira answered 401: /);
  for (const t of fixture.trackers) assert.match(t.secret_ref, /^(op|keychain|file):\/\//, "a reference, never the secret");
});

test("GET trackers lists them with their counts; ?project= narrows", () => {
  const { m } = mock();
  const r = m.route("GET", [], q());
  assert.equal(r.status, 200);
  assert.deepEqual(keys(r.body), ["trackers"]);
  assert.deepEqual(r.body.trackers.map((t) => t.id), ["TRK-001", "TRK-002", "TRK-003"]);
  for (const t of r.body.trackers) assert.deepEqual(keys(t), TRACKER_KEYS);
  // The counts are the links' and their tasks' as they stand.
  assert.deepEqual(r.body.trackers.map((t) => [t.linked, t.open_tasks]), [[5, 3], [1, 1], [0, 0]]);
  assert.deepEqual(m.route("GET", [], q("project=demo-lib")).body.trackers.map((t) => t.name), ["client-github", "ops-jira"]);
  assert.deepEqual(m.route("GET", [], q("project=hive")).body.trackers, []);
  assert.deepEqual(m.route("GET", ["options"], q()).body, options);
});

test("the fixture's times move with the clock: the first tracker was read four minutes ago", () => {
  const later = "2026-12-05T10:00:00Z";
  const { m } = mock({ now: () => later });
  const [first, , failed] = m.route("GET", [], q()).body.trackers;
  assert.equal(first.last_sync_at, "2026-12-05T09:56:00Z");
  assert.equal(first.next_sync_at, "2026-12-05T10:11:00Z");
  assert.equal(failed.last_sync_at, "2026-12-05T08:00:00Z");
});

test("GET trackers/<id> answers the tracker and its issues, newest first, with each task's status now", () => {
  const { m, tasks } = mock();
  const r = m.route("GET", ["TRK-001"], q());
  assert.equal(r.status, 200);
  assert.deepEqual(keys(r.body), ["links", "tracker"]);
  assert.deepEqual(r.body.links.map((l) => l.key), ["SHOP-51", "SHOP-47", "SHOP-42", "SHOP-39", "SHOP-33"]);
  for (const l of r.body.links) assert.deepEqual(keys(l), LINK_KEYS);
  assert.deepEqual(r.body.links.map((l) => [l.state, l.task_status]), [["open", "open"], ["open", "planned"], ["open", "in_progress"], ["closed", "done"], ["closed", "cancelled"]]);
  assert.ok(r.body.links.every((l) => l.url.startsWith("https://acme.atlassian.net/browse/")));
  // A task that moved shows its new status, and the open count follows.
  tasks.find((t) => t.id === "TASK-002").status = "done";
  const again = m.route("GET", ["shop-jira"], q()).body;
  assert.equal(again.links[2].task_status, "done");
  assert.equal(again.tracker.open_tasks, 2);
  assert.equal(m.route("GET", ["TRK-002"], q()).body.links[0].state, "gone");
  assert.deepEqual(m.route("GET", ["TRK-003"], q()).body.links, []);
  const missing = m.route("GET", ["TRK-999"], q());
  assert.equal(missing.status, 404);
  assert.deepEqual(keys(missing.body), ["error", "fix", "why"]);
});

test("the issues whose task the fixtures do not hold are filed at start, the way a tracker files one", () => {
  const { tasks, events } = mock();
  assert.deepEqual(tasks.map((t) => t.id), ["TASK-001", "TASK-002", "TASK-003", "TASK-004", "TASK-005", "TASK-006", "TASK-009", "TASK-008", "TASK-007"]);
  const filed = tasks.find((t) => t.id === "TASK-009");
  assert.equal(filed.title, "SHOP-51: Checkout button does nothing on Safari", "the title starts with the key");
  assert.equal(filed.created_by, "tracker-shop-jira");
  assert.equal(filed.origin, "tracker:TRK-001:SHOP-51");
  assert.equal(filed.project, "demo-app");
  assert.equal(filed.status, "open");
  assert.match(filed.brief, /^Imported from Jira Cloud by the issue tracker shop-jira: SHOP-51, https:\/\/acme\.atlassian\.net\/browse\/SHOP-51\n/, "the brief the hub writes");
  assert.match(filed.brief, /written in Jira Cloud by people outside Hive/);
  assert.match(filed.brief, /\n> On Safari 17 the Pay button/, "the issue's text, quoted");
  assert.match(filed.brief, /\nProof:\n- What SHOP-51 describes/);
  assert.equal(tasks.find((t) => t.id === "TASK-007").status, "done");
  assert.deepEqual(events, [], "seeding announces nothing");
});

test("every task object carries `external` when a tracker filed it, and none otherwise", () => {
  const { m } = mock();
  const x = m.externalOf("TASK-002");
  assert.deepEqual(keys(x), EXTERNAL_KEYS);
  assert.deepEqual(x, { tracker_id: "TRK-001", tracker_name: "shop-jira", kind: "jira-cloud", kind_title: "Jira Cloud", key: "SHOP-42", url: "https://acme.atlassian.net/browse/SHOP-42", status: "In Progress", state: "open" });
  assert.equal(m.externalOf("TASK-004").state, "closed");
  assert.equal(m.externalOf("TASK-003").state, "gone");
  assert.equal(m.externalOf("TASK-003").kind_title, "GitHub Issues", "the hub's own title for the kind");
  assert.equal(m.externalOf("TASK-001"), undefined);
  const plain = { id: "TASK-001", title: "x" };
  assert.equal(m.decorate(plain), plain, "a task no tracker filed is served as it is");
  assert.deepEqual(keys(m.decorate({ id: "TASK-002", title: "x" })), ["external", "id", "title"]);
});

test("POST trackers saves one with the kind's defaults for what is left out", () => {
  const { m, events } = mock();
  const r = m.route("POST", [], q(), input());
  assert.equal(r.status, 201);
  assert.deepEqual(keys(r.body), ["tracker"]);
  const t = r.body.tracker;
  assert.deepEqual(keys(t), TRACKER_KEYS);
  assert.equal(t.id, "TRK-004");
  assert.equal(t.kind_title, kindOf("gitlab").title);
  assert.equal(t.url, kindOf("gitlab").url.default, "the kind's default address");
  assert.equal(t.filter, kindOf("gitlab").filter.default, "the kind's default filter");
  assert.equal(t.auth, kindOf("gitlab").auths[0].name, "the kind's first sign-in");
  assert.deepEqual([t.every_minutes, t.max_open, t.priority], [15, 10, 10]);
  assert.deepEqual([t.status, t.last_sync_at, t.last_sync_ok, t.linked, t.open_tasks], ["enabled", "", null, 0, 0]);
  assert.deepEqual(events, [{ actor: "human", action: "tracker.added", subject: "TRK-004", detail: { name: "web-gitlab", project: "demo-app", kind: "gitlab" } }]);
  assert.equal(m.route("GET", [], q()).body.trackers.length, 4);
});

test("a write the hub would refuse is refused with error, why and fix", () => {
  const { m } = mock();
  const refused = (body, status = 400) => {
    const r = m.route("POST", [], q(), body);
    assert.equal(r.status, status, JSON.stringify(r.body));
    assert.deepEqual(keys(r.body), ["error", "fix", "why"]);
    for (const k of ["error", "why", "fix"]) assert.ok(r.body[k], k + " says something");
    return r.body.error;
  };
  assert.match(refused(input({ kind: "trello" })), /Unknown kind/);
  assert.match(refused(input({ name: "Web GitLab" })), /short slug/);
  assert.match(refused(input({ name: "shop-jira" }), 409), /exists already/);
  assert.match(refused(input({ project: "" })), /Which Hive project/);
  assert.match(refused(input({ project: "nope" })), /No project nope/);
  // The refusals name the field by the kind's own label for it.
  assert.equal(refused(input({ kind: "jira-cloud", scope: "" })), kindOf("jira-cloud").url.label + " is missing");
  assert.equal(refused(input({ url: "gitlab.com" })), kindOf("gitlab").url.label + " is missing");
  assert.equal(refused(input({ scope: "" })), kindOf("gitlab").scope.label + " is missing");
  assert.match(refused(input({ auth: "basic" })), /no sign-in "basic"/);
  assert.match(refused(input({ secret_ref: "" })), /^Where is the .+ kept\?$/);
  assert.match(refused(input({ secret_ref: "glpat-the-token-itself" })), /not a secret reference/);
  assert.match(refused(input({ every_minutes: 2 })), /How often/);
  assert.match(refused(input({ max_open: 0 })), /limit of open tasks/);
  assert.match(refused(input({ priority: 500 })), /priority/);
  assert.equal(m.route("GET", [], q()).body.trackers.length, 3, "nothing was saved");
});

test("POST trackers/try reads without saving: three sample issues, or a 401 when the address has `fail` in it", () => {
  const { m, tasks, events } = mock();
  const before = tasks.length;
  const r = m.route("POST", ["try"], q(), { kind: "jira-cloud", url: "https://acme.atlassian.net", scope: "SHOP", auth_user: "owner@acme.example", secret_ref: "keychain://hive/shop-jira" });
  assert.equal(r.status, 200);
  assert.deepEqual(keys(r.body), TRY_KEYS);
  assert.equal(r.body.ok, true);
  assert.equal(r.body.matches, 3);
  assert.equal(r.body.note, "Jira Cloud at acme.atlassian.net, project SHOP, signed in as Dana Owner. 3 open issues match.", "the hub's own sentence");
  assert.deepEqual(r.body.sample.map((s) => s.key), ["SHOP-51", "SHOP-47", "SHOP-43"]);
  for (const s of r.body.sample) assert.deepEqual(keys(s), ["key", "status", "title", "url"]);
  assert.equal(r.body.sample[0].url, "https://acme.atlassian.net/browse/SHOP-51");
  // No name and no project: a try needs neither.
  const failed = m.route("POST", ["try"], q(), { kind: "jira-dc", url: "https://jira-fail.example.com", secret_ref: "op://Hive/jira/token" });
  assert.equal(failed.status, 200);
  assert.deepEqual({ ...failed.body, note: "" }, { ok: false, note: "", matches: null, sample: [] });
  assert.match(failed.body.note, /^Jira answered 401: the .+ is wrong/, "a plain note, with the kind's own word for the secret");
  // GitHub's issues are numbers on github.com, not on the API's host.
  const gh = m.route("POST", ["try"], q(), { kind: "github", scope: "acme/client", auth: "none" });
  assert.deepEqual(gh.body.sample.map((s) => [s.key, s.status]), [["client#51", "open"], ["client#47", "open"], ["client#43", "open"]]);
  assert.equal(gh.body.sample[0].url, "https://github.com/acme/client/issues/51");
  assert.equal(gh.body.note, "GitHub at api.github.com, repository acme/client, read without a sign-in. 3 open issues match.");
  // What cannot be read at all is refused like a write.
  assert.equal(m.route("POST", ["try"], q(), { kind: "github", auth: "none" }).status, 400);
  assert.equal(tasks.length, before, "nothing filed");
  assert.equal(m.route("GET", [], q()).body.trackers.length, 3, "nothing saved");
  assert.deepEqual(events, []);
});

test("PATCH changes what is sent and keeps the rest", () => {
  const { m, events } = mock();
  const r = m.route("PATCH", ["TRK-001"], q(), { filter: "labels = shop", max_open: 4 });
  assert.equal(r.status, 200);
  assert.deepEqual(keys(r.body), ["tracker"]);
  assert.deepEqual([r.body.tracker.filter, r.body.tracker.max_open, r.body.tracker.scope, r.body.tracker.secret_ref], ["labels = shop", 4, "SHOP", "keychain://hive/shop-jira"]);
  assert.equal(r.body.tracker.updated_at, NOW);
  assert.equal(events.at(-1).action, "tracker.updated");
  // No sign-in drops the user and the reference.
  const none = m.route("PATCH", ["TRK-001"], q(), { auth: "none" }).body.tracker;
  assert.deepEqual([none.auth, none.auth_user, none.secret_ref], ["none", "", ""]);
  // Its own name is not "taken"; another tracker's is.
  assert.equal(m.route("PATCH", ["TRK-001"], q(), { name: "shop-jira" }).status, 200);
  assert.equal(m.route("PATCH", ["TRK-001"], q(), { name: "ops-jira" }).status, 409);
  assert.equal(m.route("PATCH", ["TRK-001"], q(), { every_minutes: 1 }).status, 400);
  assert.equal(m.route("PATCH", ["TRK-999"], q(), {}).status, 404);
});

test("POST trackers/<id>/status pauses and resumes", () => {
  const { m, events } = mock();
  const paused = m.route("POST", ["TRK-001", "status"], q(), { status: "disabled" });
  assert.equal(paused.status, 200);
  assert.deepEqual([paused.body.tracker.status, paused.body.tracker.next_sync_at], ["disabled", ""]);
  const on = m.route("POST", ["TRK-001", "status"], q(), { status: "enabled" });
  assert.deepEqual([on.body.tracker.status, on.body.tracker.next_sync_at], ["enabled", NOW]);
  assert.deepEqual(events.map((e) => e.action), ["tracker.disabled", "tracker.enabled"]);
  assert.equal(m.route("POST", ["TRK-001", "status"], q(), { status: "paused" }).status, 400);
});

test("POST trackers/<id>/test reads and files nothing", () => {
  const { m, tasks, events } = mock();
  const before = tasks.length;
  const ok = m.route("POST", ["TRK-001", "test"], q());
  assert.equal(ok.status, 200);
  assert.deepEqual(keys(ok.body), [...TRY_KEYS, "tracker"].sort());
  assert.equal(ok.body.ok, true);
  assert.equal(ok.body.tracker.last_sync_at, "2026-09-07T08:45:00Z", "a test is not a sync");
  const failed = m.route("POST", ["TRK-003", "test"], q());
  assert.equal(failed.body.ok, false);
  assert.match(failed.body.note, /^Jira answered 401: /);
  assert.equal(tasks.length, before);
  assert.deepEqual(events.map((e) => [e.action, e.detail.ok]), [["tracker.checked", true], ["tracker.checked", false]]);
});

test("POST trackers/<id>/sync files one new task and says what it did", () => {
  const { m, tasks, events } = mock();
  const r = m.route("POST", ["TRK-001", "sync"], q());
  assert.equal(r.status, 200);
  assert.deepEqual(keys(r.body), SYNC_KEYS);
  assert.equal(r.body.ok, true);
  assert.deepEqual(r.body.filed, [{ task_id: "TASK-010", key: "SHOP-52", title: "Invoice PDF cuts off long addresses" }]);
  assert.deepEqual([r.body.updated, r.body.cancelled, r.body.noted, r.body.waiting], [[], [], [], 0]);
  assert.equal(r.body.matches, 4);
  assert.equal(r.body.note, "4 open issues match; 1 filed (TASK-010)");
  const t = r.body.tracker;
  assert.deepEqual([t.last_sync_at, t.last_sync_ok, t.last_sync_note, t.next_sync_at], [NOW, true, r.body.note, "2026-09-07T09:04:00Z"]);
  assert.deepEqual([t.linked, t.open_tasks], [6, 4]);
  const task = tasks.at(-1);
  assert.deepEqual([task.id, task.title, task.project, task.status, task.created_by, task.origin, task.priority], ["TASK-010", "SHOP-52: Invoice PDF cuts off long addresses", "demo-app", "open", "tracker-shop-jira", "tracker:TRK-001:SHOP-52", 10]);
  assert.equal(m.externalOf("TASK-010").url, "https://acme.atlassian.net/browse/SHOP-52");
  assert.equal(m.route("GET", ["TRK-001"], q()).body.links[0].key, "SHOP-52", "newest first");
  assert.deepEqual(events.at(-1), { actor: "human", action: "tracker.synced", subject: "TRK-001", detail: { name: "shop-jira", project: "demo-app", kind: "jira-cloud", ok: true, matches: 4, filed: 1, updated: 0, cancelled: 0, noted: 0, waiting: 0 } });
});

test("a sync that cannot read the tracker fails with a plain note and files nothing", () => {
  const { m, tasks } = mock();
  const before = tasks.length;
  const r = m.route("POST", ["TRK-003", "sync"], q());
  assert.equal(r.status, 200);
  assert.deepEqual(keys(r.body), SYNC_KEYS);
  assert.deepEqual([r.body.ok, r.body.matches, r.body.filed, r.body.waiting], [false, null, [], 0]);
  assert.match(r.body.note, /^Jira answered 401: /);
  assert.deepEqual([r.body.tracker.last_sync_ok, r.body.tracker.last_sync_at], [false, NOW]);
  assert.equal(tasks.length, before);
});

test("a tracker at its limit of open tasks files nothing: the issue waits for room", () => {
  const { m, tasks } = mock();
  m.route("PATCH", ["TRK-001"], q(), { max_open: 3 });
  const before = tasks.length;
  const r = m.route("POST", ["TRK-001", "sync"], q());
  assert.deepEqual([r.body.ok, r.body.filed, r.body.waiting], [true, [], 1]);
  assert.equal(r.body.note, "4 open issues match; 1 waits for room (limit 3)");
  assert.equal(tasks.length, before);
});

test("DELETE removes the tracker and keeps its tasks, which no longer name an issue", () => {
  const { m, tasks, events } = mock();
  const before = tasks.length;
  const r = m.route("DELETE", ["TRK-001"], q());
  assert.equal(r.status, 200);
  assert.deepEqual(r.body, { removed: "TRK-001", tasks_kept: 5 });
  assert.equal(tasks.length, before, "the tasks stay");
  assert.equal(m.externalOf("TASK-002"), undefined);
  assert.deepEqual(m.route("GET", [], q()).body.trackers.map((t) => t.id), ["TRK-002", "TRK-003"]);
  assert.equal(m.route("GET", ["TRK-001"], q()).status, 404);
  assert.equal(events.at(-1).action, "tracker.removed");
  assert.equal(m.route("DELETE", ["TRK-001"], q()).status, 404);
});

test("unknown routes and methods are refused", () => {
  const { m } = mock();
  assert.equal(m.route("DELETE", [], q()).status, 405);
  assert.equal(m.route("POST", ["options"], q()).status, 405);
  assert.equal(m.route("GET", ["try"], q()).status, 405);
  assert.equal(m.route("GET", ["TRK-001", "sync"], q()).status, 405);
  assert.equal(m.route("POST", ["TRK-001", "nope"], q()).status, 404);
  assert.equal(m.route("GET", ["TRK-001", "a", "b"], q()).status, 404);
});

test("an issue's key and page, by kind", () => {
  assert.equal(issueKey("jira-cloud", "shop", 7), "SHOP-7");
  assert.equal(issueKey("github", "acme/client", 7), "client#7");
  assert.equal(issueKey("gitlab", "acme/tools/runner", 7), "runner#7", "the project's last name");
  assert.equal(issueKey("azure-devops", "Shop", 7), "AB#7");
  assert.equal(issueUrl("jira-dc", "https://jira.example.com/", "OPS", "OPS-7"), "https://jira.example.com/browse/OPS-7");
  assert.equal(issueUrl("github", "https://ghe.example.com/api/v3", "acme/client", "client#7"), "https://ghe.example.com/acme/client/issues/7");
  assert.equal(issueUrl("gitlab", "https://gitlab.com", "acme/web", "web#7"), "https://gitlab.com/acme/web/-/issues/7");
  assert.equal(issueUrl("azure-devops", "https://dev.azure.com/acme", "Shop App", "7"), "https://dev.azure.com/acme/Shop%20App/_workitems/edit/7");
  assert.deepEqual(["jira-cloud", "jira-dc", "github", "gitlab", "azure-devops", "x"].map(trackerFamily), ["Jira", "Jira", "GitHub", "GitLab", "Azure DevOps", "The tracker"]);
});

// ----- over HTTP: the routes as mock/server.mjs wires them ---------------------

async function withMock(fn, extra = {}) {
  const port = 20000 + Math.floor(Math.random() * 20000);
  const child = spawn(process.execPath, [join(here, "server.mjs")], {
    env: { ...process.env, HIVE_HUB_PORT: String(port), MOCK_DELAY_MS: "0", MOCK_JOIN: "off", ...extra },
    stdio: ["ignore", "pipe", "pipe"],
  });
  try {
    await new Promise((ok, no) => {
      const t = setTimeout(() => no(new Error("the mock did not start")), 10000);
      child.stdout.on("data", (b) => {
        if (String(b).includes("mock hub on")) {
          clearTimeout(t);
          ok();
        }
      });
      child.on("exit", (code) => no(new Error("the mock exited " + code)));
    });
    await fn("http://127.0.0.1:" + port + "/api/v1/");
  } finally {
    child.kill();
  }
}
const send = (url, method, body) => fetch(url, { method, headers: { "content-type": "application/json" }, body: body === undefined ? undefined : JSON.stringify(body) });

test("the mock server serves the tracker routes and attaches `external` to the tasks it serves", async () => {
  await withMock(async (api) => {
    const list = await (await fetch(api + "trackers")).json();
    assert.deepEqual(list.trackers.map((t) => t.name), ["shop-jira", "client-github", "ops-jira"]);
    assert.deepEqual((await (await fetch(api + "trackers?project=demo-app")).json()).trackers.map((t) => t.name), ["shop-jira"]);
    assert.equal((await (await fetch(api + "trackers/options")).json()).kinds.length, 5);
    const one = await (await fetch(api + "trackers/TRK-001")).json();
    assert.equal(one.links.length, 5);

    // The task list and the task detail carry the issue; the fixtures' own files do not.
    const tasks = (await (await fetch(api + "tasks")).json()).tasks;
    const byId = Object.fromEntries(tasks.map((t) => [t.id, t]));
    assert.deepEqual(keys(byId["TASK-002"].external), EXTERNAL_KEYS);
    assert.equal(byId["TASK-002"].external.key, "SHOP-42");
    assert.equal(byId["TASK-004"].external.state, "closed");
    assert.equal(byId["TASK-003"].external.state, "gone");
    assert.equal(byId["TASK-001"].external, undefined);
    assert.equal(byId["TASK-009"].title, "SHOP-51: Checkout button does nothing on Safari");
    assert.equal(byId["TASK-009"].created_by, "tracker-shop-jira");
    assert.ok(tasks.every((t) => !Object.keys(t).some((k) => k.startsWith("_"))), "no mock-only field is served");
    const detail = await (await fetch(api + "tasks/TASK-002")).json();
    assert.equal(detail.task.external.url, "https://acme.atlassian.net/browse/SHOP-42");
    assert.equal((await (await fetch(api + "tasks/TASK-009")).json()).task.external.key, "SHOP-51");
    assert.equal((await load("tasks.json")).tasks.some((t) => t.external), false, "the generated fixtures are untouched");

    // The writes.
    const tried = await (await send(api + "trackers/try", "POST", { kind: "jira-cloud", url: "https://acme.atlassian.net", scope: "SHOP", secret_ref: "keychain://hive/x" })).json();
    assert.equal(tried.sample.length, 3);
    const refused = await send(api + "trackers", "POST", input({ secret_ref: "the-token" }));
    assert.equal(refused.status, 400);
    assert.deepEqual(keys(await refused.json()), ["error", "fix", "why"]);
    const added = await send(api + "trackers", "POST", input());
    assert.equal(added.status, 201);
    const id = (await added.json()).tracker.id;
    assert.equal((await (await send(api + "trackers/" + id, "PATCH", { max_open: 2 })).json()).tracker.max_open, 2);
    assert.equal((await (await send(api + "trackers/" + id + "/status", "POST", { status: "disabled" })).json()).tracker.status, "disabled");
    assert.equal((await (await send(api + "trackers/" + id + "/test", "POST", {})).json()).ok, true);
    const synced = await (await send(api + "trackers/" + id + "/sync", "POST", {})).json();
    assert.equal(synced.filed.length, 1);
    const filed = await (await fetch(api + "tasks/" + synced.filed[0].task_id)).json();
    assert.equal(filed.task.external.tracker_name, "web-gitlab");
    assert.equal(filed.task.title, synced.filed[0].key + ": " + synced.filed[0].title);
    assert.deepEqual(await (await send(api + "trackers/" + id, "DELETE")).json(), { removed: id, tasks_kept: 1 });
    assert.equal((await (await fetch(api + "tasks/" + synced.filed[0].task_id)).json()).task.external, undefined, "the task stays, without its issue");
    const bad = await fetch(api + "trackers", { method: "POST", headers: { "content-type": "application/json" }, body: "{" });
    assert.equal(bad.status, 400);

    // The activity feed heard about them.
    const events = (await (await fetch(api + "events?limit=50")).json()).events ?? [];
    const actions = events.map((e) => e.action).filter((a) => a.startsWith("tracker."));
    for (const a of ["tracker.added", "tracker.updated", "tracker.disabled", "tracker.checked", "tracker.synced", "tracker.removed"]) assert.ok(actions.includes(a), a + " is in the feed");
  });
});

test("a brand-new machine (MOCK_FRESH) has no tracker and no imported task", async () => {
  await withMock(
    async (api) => {
      assert.deepEqual(await (await fetch(api + "trackers")).json(), { trackers: [] });
      assert.equal((await (await fetch(api + "trackers/options")).json()).kinds.length, 5, "the kinds are there to pick from");
      assert.equal((await (await fetch(api + "tasks")).json()).tasks.length, 0);
    },
    { MOCK_FRESH: "1" },
  );
});
