import assert from "node:assert/strict";
import { register } from "node:module";
import { test } from "node:test";

// get-started-state.ts imports the setup card's steps and lib/site.ts
// extensionless, the way Next resolves them; the hub's test loader resolves them.
register("../project/tsx-test-loader.mjs", import.meta.url);

const { MAC_APP_URL, frontOrigin, getStarted, otherMachines, placeOf, sessionCount, setupOpen, setupPlace, taskCount } = await import("./get-started-state.ts");
const { setupSteps } = await import("../sessions/sessions-state.ts");

const alive = { label: "alive", pause: "off", canResume: true, setup: null };
const signedIn = { label: "GitHub Copilot", loggedIn: true, expired: false };
const fresh = {
  setup: { provider: { label: "GitHub Copilot", loggedIn: false, expired: false }, projects: 0, daemon: { label: "stopped", pause: "off", canResume: false, setup: "install" } },
  sessions: 0,
  tasks: 0,
  machines: 0,
  front: "",
  place: "mac",
};
const settled = { setup: { provider: signedIn, projects: 2, daemon: alive }, sessions: 5, tasks: 12, machines: 2, front: "https://team.example.com", place: "mac" };

test("a new machine: nothing done, the first setup step is next, the page counts four steps", () => {
  const g = getStarted(fresh);
  assert.deepEqual(g.setup, setupSteps(fresh.setup), "the setup steps are the setup card's own");
  assert.equal(g.done, 0);
  assert.equal(g.total, 4);
  assert.equal(g.next, "provider");
  assert.equal(g.complete, false);
  assert.equal(g.lead, "0 of 4 steps done. Do them in order: each one makes the next possible.");
  assert.equal(g.work.state, "todo");
  assert.deepEqual(g.work.actions.map((a) => a.label + " " + a.href), ["Start a session /chat/?new=1", "Give a task /tasks/?new=1"]);
  assert.deepEqual(g.optional.map((x) => x.id + ":" + x.state), ["machine:open", "anywhere:open", "mac-app:open"]);
});

test("months later: every step done, and the page is a map", () => {
  const g = getStarted(settled);
  assert.equal(g.done, 4);
  assert.equal(g.next, null);
  assert.equal(g.complete, true);
  assert.equal(g.lead, "Hive is set up. This page stays here as a map of what it can do next.");
  assert.equal(g.work.state, "done");
  assert.equal(g.work.note, "Hive holds 12 tasks and 5 sessions");
  const [machine, anywhere] = g.optional;
  assert.equal(machine.state, "done");
  assert.equal(machine.note, "2 other machines listed on Machines");
  assert.equal(anywhere.state, "done");
  assert.equal(anywhere.note, "Open through https://team.example.com");
  // A done step keeps its button: the page still says where the thing lives.
  assert.deepEqual(machine.actions, [{ label: "Machines", href: "/compute/" }]);
  assert.deepEqual(anywhere.actions, [{ label: "Settings", href: "/settings/#remote" }], "Settings opens at the part that holds the setting");
  assert.deepEqual(g.daily.map((x) => x.state), ["place", "place"]);
});

test("the first work is next once the machine is set up, and one session or one task is enough", () => {
  const ready = { ...fresh, setup: settled.setup };
  assert.equal(getStarted(ready).next, "work");
  assert.equal(getStarted(ready).done, 3);
  const one = getStarted({ ...ready, sessions: 1 });
  assert.equal(one.work.state, "done");
  assert.equal(one.work.note, "Hive holds 1 session");
  assert.equal(one.complete, true);
  assert.equal(getStarted({ ...ready, tasks: 1 }).work.note, "Hive holds 1 task");
  // The setup comes first: work done on a machine that lost its sign-in does not hide the open step.
  const lapsed = getStarted({ ...settled, setup: { ...settled.setup, provider: { ...signedIn, expired: true } } });
  assert.equal(lapsed.next, "provider");
  assert.equal(lapsed.complete, false);
});

test("what is not read yet is neither done nor asked for", () => {
  const ready = { ...fresh, setup: settled.setup };
  const loading = getStarted({ ...ready, sessions: undefined, tasks: 0, machines: undefined, front: undefined });
  assert.equal(loading.work.state, "checking");
  assert.equal(loading.work.note, "Checking your sessions and tasks…");
  assert.equal(loading.next, null, "nothing is marked next while the answer is on its way");
  assert.deepEqual(loading.optional.map((x) => x.state).slice(0, 2), ["checking", "checking"]);
  const failed = getStarted({ ...ready, sessions: null, tasks: null });
  assert.equal(failed.work.state, "checking");
  assert.equal(failed.work.note, "Hive could not read your sessions and tasks");
  // One answer is enough to know work exists.
  assert.equal(getStarted({ ...ready, sessions: undefined, tasks: 3 }).work.state, "done");
});

test("the Mac app is offered in a browser on a Mac and nowhere else", () => {
  const ids = (place) => getStarted({ ...fresh, place }).optional.map((x) => x.id);
  assert.deepEqual(ids("mac"), ["machine", "anywhere", "mac-app"]);
  assert.deepEqual(ids("app"), ["machine", "anywhere"], "inside Hive.app there is nothing to download");
  assert.deepEqual(ids("other"), ["machine", "anywhere"]);
  const app = getStarted(fresh).optional[2];
  assert.equal(app.title, "Hive for Mac");
  assert.deepEqual(app.actions, [{ label: "Download", href: MAC_APP_URL, external: true, download: true }]);
  assert.equal(MAC_APP_URL, "https://github.com/lamplitlabs/hive/releases/latest/download/Hive.dmg");

  const mac = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.0 Safari/605.1.15";
  assert.equal(placeOf({ userAgent: mac, touchPoints: 0 }), "mac");
  assert.equal(placeOf({ userAgent: mac, touchPoints: 0, app: true }), "app");
  assert.equal(placeOf({ userAgent: mac, touchPoints: 5 }), "other", "an iPad that asks for desktop pages");
  assert.equal(placeOf({ userAgent: "Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X)" }), "other");
  assert.equal(placeOf({ userAgent: "Mozilla/5.0 (X11; Linux x86_64)" }), "other");
  assert.equal(placeOf({}), "other");
});

test("every guide link is a page of the website and every console link ends with a slash or a query", () => {
  const g = getStarted(settled);
  const steps = [g.work, ...g.optional, ...g.daily];
  for (const s of steps) {
    assert.ok(s.guide.href.startsWith("https://hivefleet.dev/docs/"), s.id + " " + s.guide.href);
    assert.equal(s.guide.external, true);
    for (const a of s.actions) if (!a.external) assert.match(a.href, /^\/[a-z-]+\/(\?[a-z]+=1|#[a-z]+)?$/, s.id + " " + a.href);
  }
  assert.equal(g.updates.href, "https://hivefleet.dev/docs/release/#hive-update");
  assert.deepEqual(g.read.map((r) => r.label + " " + r.href), [
    "The guide https://hivefleet.dev/docs/",
    "Set up your first project https://hivefleet.dev/docs/how-to/first-project/",
    "A tour of the console https://hivefleet.dev/docs/how-to/console-tour/",
  ]);
});

test("the counts are read from the answers the console already fetches", () => {
  assert.equal(sessionCount(undefined), undefined);
  assert.equal(sessionCount({ conversations: [], done_total: 0 }), 0);
  // The list carries last week's closed sessions too; done_total counts every closed one once.
  assert.equal(sessionCount({ conversations: [{ status: "idle" }, { status: "closed" }], done_total: 7 }), 8);
  assert.equal(sessionCount({ conversations: [{ status: "idle" }, { status: "closed" }] }), 2, "a hub without done_total");
  assert.equal(taskCount(undefined), undefined);
  assert.equal(taskCount({ counts: { open: 0, planned: 0, in_progress: 0, review: 0, done: 0, cancelled: 0 } }), 0);
  assert.equal(taskCount({ counts: { open: 3, planned: 0, in_progress: 2, review: 1, done: 181, cancelled: 15 } }), 202);
  assert.equal(otherMachines(undefined), undefined);
  assert.equal(otherMachines({ executors: [] }), 0);
  assert.equal(otherMachines({ executors: [{ name: "local", kind: "local", status: "active" }, { name: "vm-1", kind: "ssh", status: "drained" }, { name: "old", kind: "ssh", status: "removed" }] }), 1);
});

test("the front counts only when the owner set it", () => {
  const set = (value, by) => ({ available: true, settings: [{ name: "hub.allow_remote", value, updated_by: by }] });
  assert.equal(frontOrigin(undefined), undefined);
  assert.equal(frontOrigin({ available: false, settings: [] }), undefined);
  assert.equal(frontOrigin(set("", "init")), "");
  assert.equal(frontOrigin(set("https://team.example.com", "human")), "https://team.example.com");
  assert.equal(frontOrigin(set("https://team.example.com", "human:passkey")), "https://team.example.com");
  assert.equal(frontOrigin(set("https://evil.example.com", "ember-12")), "", "a value an agent wrote opens nothing");
  assert.equal(frontOrigin({ available: true, settings: [] }), "");
});

test("the sidebar's entry follows the setup steps and waits for them to be read", () => {
  assert.equal(setupOpen(fresh.setup, false), undefined);
  assert.equal(setupOpen(fresh.setup, true), true);
  assert.equal(setupOpen(settled.setup, true), false);
  // A runner in a terminal, no background service: the third step is still open.
  assert.equal(setupOpen({ ...settled.setup, daemon: { ...alive, setup: "install" } }, true), true);
  // A paused or busy runner on a machine that is set up does not bring the entry back.
  assert.equal(setupOpen({ ...settled.setup, daemon: { ...alive, pause: "on" } }, true), false);
  assert.equal(setupOpen({ ...settled.setup, daemon: { ...alive, label: "silent" } }, true), false);
  // A sign-in that expired is the attention strip's to say, as for the setup card.
  assert.equal(setupOpen({ ...settled.setup, provider: { ...signedIn, expired: true } }, true), false);
  assert.equal(setupOpen({ ...settled.setup, projects: 0 }, true), true);
  assert.deepEqual(setupPlace("provider"), { label: "Settings", href: "/settings/#harness" });
  assert.deepEqual(setupPlace("running"), { label: "Settings", href: "/settings/#daemon" });
  assert.equal(setupPlace("project"), null);
});
