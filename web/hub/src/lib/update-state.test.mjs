import assert from "node:assert/strict";
import { test } from "node:test";
import { UPDATE_DISMISS_KEY, UPDATE_DONE_SHOWN_MS, askedNote, readDismissed, runnerLeft, updateApplyView, updateBanner, updateConfirm, updateNotice, updateSettled, updatedDetail, updatedLine, webLink, writeDismissed } from "./update-state.ts";

const base = {
  enabled: true,
  running: "v0.1.0",
  latest: "v0.2.0",
  url: "https://github.com/o/r/releases/tag/v0.2.0",
  checked_at: "2026-11-09T02:00:00Z",
  error: "",
  newer: true,
  notice: "A newer Hive is available: v0.2.0 (running v0.1.0) - https://github.com/o/r/releases/tag/v0.2.0",
};

test("a newer release shows a banner with its link", () => {
  assert.deepEqual(updateBanner(base), {
    latest: "v0.2.0",
    title: "Hive v0.2.0 is available",
    detail: "This machine runs v0.1.0.",
    href: "https://github.com/o/r/releases/tag/v0.2.0",
  });
});

test("no banner while the check is off, nothing is newer, or nothing is loaded", () => {
  assert.equal(updateBanner(null), null);
  assert.equal(updateBanner(undefined), null);
  assert.equal(updateBanner({ ...base, enabled: false }), null);
  assert.equal(updateBanner({ ...base, newer: false }), null);
  assert.equal(updateBanner({ ...base, latest: " " }), null);
});

test("a dismissed release stays hidden; the next one shows again", () => {
  assert.equal(updateBanner(base, "v0.2.0"), null);
  assert.equal(updateBanner({ ...base, latest: "v0.3.0" }, "v0.2.0")?.title, "Hive v0.3.0 is available");
});

test("only http(s) links are offered", () => {
  assert.equal(updateBanner({ ...base, url: "" }).href, null);
  assert.equal(updateBanner({ ...base, url: "javascript:alert(1)" }).href, null);
  assert.equal(webLink("http://127.0.0.1:8080/r"), "http://127.0.0.1:8080/r");
  assert.equal(webLink("https://x.test/a b"), null);
  assert.equal(webLink(null), null);
});

test("the dismissed release lives in this browser's storage", () => {
  const m = new Map();
  const storage = { getItem: (k) => (m.has(k) ? m.get(k) : null), setItem: (k, v) => m.set(k, v) };
  assert.equal(readDismissed(storage), null);
  writeDismissed(storage, "v0.2.0");
  assert.equal(m.get(UPDATE_DISMISS_KEY), "v0.2.0");
  assert.equal(readDismissed(storage), "v0.2.0");
  const broken = {
    getItem() {
      throw new Error("denied");
    },
    setItem() {
      throw new Error("denied");
    },
  };
  assert.equal(readDismissed(broken), null);
  writeDismissed(broken, "v0.2.0");
  assert.equal(readDismissed(null), null);
});

const idle = { state: "idle", at: "", actor: "", from: "", latest: "", error: "" };
const onRelease = { ...base, channel: "release", apply: idle };

test("on the release channel the banner offers Update and restart", () => {
  const v = updateApplyView(onRelease);
  assert.equal(v.button, "Update and restart");
  // A phone's banner has room for one word; the dialog says the rest.
  assert.equal(v.buttonShort, "Update");
  assert.equal(v.busy, false);
  assert.equal(v.line, null);
  assert.equal(v.installing, false);
  assert.match(v.buttonTitle, /SHA256SUMS/);
  assert.match(v.buttonTitle, /v0\.2\.0/);
});

test("no button on the source channel, from an older hub, or with nothing loaded", () => {
  const source = updateApplyView({ ...onRelease, channel: "source" });
  assert.equal(source.button, null);
  assert.match(source.line, /builds Hive from source/);
  assert.equal(updateApplyView({ ...base }).button, null);
  assert.equal(updateApplyView(null).button, null);
  assert.equal(updateApplyView(undefined).line, null);
});

test("while the POST is out or the hub installs, the button waits and polling speeds up", () => {
  const posting = updateApplyView(onRelease, { posting: true });
  assert.deepEqual([posting.button, posting.busy, posting.installing, posting.tone], ["Installing…", true, true, "info"]);
  const installing = updateApplyView({ ...onRelease, apply: { ...idle, state: "installing", latest: "v0.2.0", from: "v0.1.0" } });
  assert.equal(installing.busy, true);
  assert.equal(installing.line, "Downloading and checking v0.2.0…");
});

test("once installed Hive restarts on the release at once, and the banner says what happens to the work", () => {
  const installed = { ...onRelease, service: true, apply: { ...idle, state: "installed", latest: "v0.2.0", restart: "asked" } };
  const going = updateApplyView(installed, { waitText: "A new version waits for 2 runs in progress" });
  assert.equal(going.button, null);
  assert.equal(going.tone, "ok");
  assert.equal(going.restarting, true);
  // The heading no longer says "is available" over "installed".
  assert.equal(going.headline, "Hive v0.2.0 is installed");
  assert.equal(going.line, "Hive is restarting on it. Work in progress is on hold and carries on afterwards. This page reloads by itself.");
  // No runner on this machine: only the console restarts.
  assert.equal(updateApplyView(installed, { runner: false }).line, "Hive is restarting on it. This page reloads by itself.");
  // A console started by hand cannot restart itself, and says so.
  const byHand = updateApplyView({ ...installed, service: false });
  assert.equal(byHand.restarting, false);
  assert.equal(byHand.headline, "Hive v0.2.0 is installed");
  assert.equal(
    byHand.line,
    "The runner is restarting on it; work in progress is on hold and carries on afterwards. This console was started by hand: start it again to use the new version.",
  );
  assert.equal(updateApplyView({ ...installed, service: false }, { runner: false }).line, "This console was started by hand: start it again to use the new version.");
  // Before the install the heading is the banner's own.
  assert.equal(updateApplyView(onRelease).headline, null);
});

test("a console Hive.app started comes back by itself, like the service's", () => {
  const owned = { ...onRelease, service: false, apply: { ...idle, state: "installed", latest: "v0.2.0", restart: "asked" } };
  const inApp = updateApplyView(owned, { app: true });
  assert.equal(inApp.restarting, true);
  assert.match(inApp.line, /This page reloads by itself\.$/);
  assert.equal(updateConfirm({ ...onRelease, service: false }, { app: true }).lines[2], "This page reloads by itself when the console is back.");
});

test("a runner no service keeps is the owner's to start again, and every line says so", () => {
  // The service's console is kept running, and its runner the same way: nothing to add.
  const kept = updateConfirm({ ...onRelease, service: true }, { runs: 2, runner: true });
  assert.match(kept.lines[1], /each is put on hold and carries on by itself afterwards\./);
  assert.equal(kept.lines[2], "This page reloads by itself when the console is back.");

  // Both started in a terminal: no promise that anything comes back by itself.
  const hand = { ...onRelease, service: false };
  const both = updateConfirm(hand, { runs: 2, runner: true, runnerBack: false });
  assert.equal(
    both.lines[1],
    "Then Hive restarts on it. 2 runs are in progress: each is put on hold and carries on once the runner is started again. A run that cannot hold within two minutes is stopped and starts over from the queue.",
  );
  assert.equal(
    both.lines[2],
    "Neither the runner nor this console is a service on this machine: if you started them in a terminal, start them again there after the update (hive daemon, hive hub), and the work on hold carries on.",
  );
  assert.doesNotMatch(both.lines.join(" "), /by itself/);
  // A session carries on under the next console; a run needs the runner.
  assert.match(
    updateConfirm(hand, { runs: 1, sessions: 2, runner: true, runnerBack: false }).lines[1],
    /1 run and 2 sessions are in progress: each is put on hold; the sessions carry on by themselves afterwards, the runs once the runner is started again\./,
  );
  assert.match(updateConfirm(hand, { sessions: 1, runner: true, runnerBack: false }).lines[1], /1 session is in progress: each is put on hold and carries on by itself afterwards\./);
  assert.match(updateConfirm(hand, { runner: true, runnerBack: false }).lines[1], /work that starts meanwhile is put on hold and carries on once the runner is started again\.$/);
  // Hive.app starts its console again; the runner it did not start stays the owner's.
  assert.equal(
    updateConfirm(hand, { runs: 1, app: true, runner: true, runnerBack: false }).lines[2],
    "The runner is not a service on this machine: if you started it in a terminal, start it again there after the update (hive daemon), and the work on hold carries on. This page reloads by itself when the console is back.",
  );
  // A console started by hand beside the runner's service: only the console is the owner's.
  assert.equal(
    updateConfirm(hand, { runs: 1, runner: true, runnerBack: true }).lines[2],
    "The runner restarts by itself. This console was started by hand: start it again to use the new version.",
  );
  // No runner alive: there is none to start, and nothing is said of one.
  assert.equal(updateConfirm(hand, { runner: false, runnerBack: false }).lines[2], "This console was started by hand: start it again to use the new version.");

  // The banner once the release is in place, the same way.
  const installed = { ...hand, apply: { ...idle, state: "installed", latest: "v0.2.0", restart: "asked" } };
  assert.equal(
    updateApplyView(installed, { runner: true, runnerBack: false }).line,
    "Neither the runner nor this console is a service on this machine: if you started them in a terminal, start them again there (hive daemon, hive hub), and the work on hold carries on.",
  );
  assert.equal(
    updateApplyView(installed, { runner: true, runnerBack: false, app: true }).line,
    "Hive is restarting on it. The runner is not a service on this machine: if you started it in a terminal, start it again there (hive daemon), and the work on hold carries on. This page reloads by itself.",
  );

  // A minute on the runner's heartbeat has gone quiet: it left for this restart, so the advice stays.
  assert.match(updateApplyView(installed, { runner: false, runnerLeft: true, runnerBack: false }).line, /^Neither the runner nor this console is a service/);
  // No runner had a part in it: nothing is said of one.
  assert.equal(updateApplyView(installed, { runner: false, runnerLeft: false, runnerBack: false }).line, "This console was started by hand: start it again to use the new version.");

  // The runner's last word, as its heartbeat's note gives it.
  assert.equal(runnerLeft("restarting"), true);
  assert.equal(runnerLeft("restarting: 2 in flight"), true);
  for (const note of ["", "exited", "idle: no queued job", null, undefined]) assert.equal(runnerLeft(note), false, String(note));

  // After the restart: by itself where something starts the runner, the owner's step where nothing does.
  assert.deepEqual(updatedDetail(), { line: "Work that was on hold carries on by itself.", short: "Work on hold carries on" });
  assert.equal(updatedDetail({ runnerLeft: true, runnerBack: true }).line, "Work that was on hold carries on by itself.");
  // A new runner has spoken since (or none ever left): nothing waits for the owner.
  assert.equal(updatedDetail({ runnerLeft: false, runnerBack: false }).line, "Work that was on hold carries on by itself.");
  assert.deepEqual(updatedDetail({ runnerLeft: true, runnerBack: false }), {
    line: "The runner is not a service on this machine: if you started it in a terminal, start it again there (hive daemon), and the work that was on hold carries on.",
    short: "Start the runner again: hive daemon",
  });
});

test("a hub that did not ask for the restart leaves it to the runner's own wait words", () => {
  const installed = { ...onRelease, apply: { ...idle, state: "installed", latest: "v0.2.0" } };
  const waiting = updateApplyView(installed, { waitText: "A new version waits for 2 runs in progress" });
  assert.equal(waiting.restarting, false);
  assert.equal(waiting.headline, "Hive v0.2.0 is installed");
  assert.equal(waiting.line, "A new version waits for 2 runs in progress.");
  assert.equal(updateApplyView(installed).line, "The runner and this console restart on it once their runs in flight finish.");
  // The ask could not be written: the same wait.
  assert.equal(
    updateApplyView({ ...installed, apply: { ...installed.apply, restart: "failed" } }).line,
    "The runner and this console restart on it once their runs in flight finish.",
  );
});

test("the dialog says what is paused, what carries on, and what this console does", () => {
  const idleNow = updateConfirm({ ...onRelease, service: true });
  assert.equal(idleNow.title, "Update Hive to v0.2.0 and restart?");
  assert.deepEqual([idleNow.action, idleNow.dismiss], ["Update and restart", "Not now"]);
  assert.deepEqual(idleNow.lines, [
    "First Hive downloads v0.2.0 and checks it. Everything keeps running meanwhile.",
    "Then Hive restarts on it. Nothing is in progress right now; work that starts meanwhile is put on hold and carries on by itself afterwards.",
    "This page reloads by itself when the console is back.",
  ]);
  assert.equal(idleNow.success, "Installing v0.2.0. Hive restarts when it is in place.");

  const busy = updateConfirm({ ...onRelease, service: true }, { runs: 2, sessions: 1 });
  assert.equal(
    busy.lines[1],
    "Then Hive restarts on it. 2 runs and 1 session are in progress: each is put on hold and carries on by itself afterwards. A run that cannot hold within two minutes is stopped and starts over from the queue.",
  );
  assert.match(updateConfirm(onRelease, { runs: 1 }).lines[1], /1 run is in progress/);
  assert.match(updateConfirm(onRelease, { sessions: 3 }).lines[1], /3 sessions are in progress/);
  // Counts the page could not read are no counts.
  assert.match(updateConfirm(onRelease, { runs: -1, sessions: Number.NaN }).lines[1], /Nothing is in progress/);
  // No promise of how long it takes: nobody measured it.
  assert.doesNotMatch(busy.lines.join(" "), /minute\b|seconds/);
  // One promise only: what holds carries on, what cannot starts over. Never "nothing is lost" beside it.
  assert.doesNotMatch(busy.lines.join(" "), /nothing is lost/i);

  assert.equal(
    updateConfirm({ ...onRelease, service: false }).lines[2],
    "The runner restarts by itself. This console was started by hand: start it again to use the new version.",
  );
  assert.equal(updateConfirm(null).title, "Update Hive to the release and restart?");
});

test("after the restart the new console says that the update worked, for half an hour", () => {
  const updated = { ...onRelease, running: "v0.2.0", newer: false, apply: { ...idle, state: "installed", latest: "v0.2.0", restart: "asked" } };
  const t0 = 1_800_000_000_000;
  const note = askedNote(" v0.2.0 ", t0);
  assert.equal(note, "v0.2.0|1800000000000");
  assert.equal(askedNote("", t0), "");
  assert.equal(updatedLine(updated, note, t0 + 90_000), "Hive is now on v0.2.0.");
  assert.equal(updatedLine({ ...updated, running: "0.2.0" }, note, t0 + 90_000), "Hive is now on 0.2.0.");
  // Nothing was asked for in this browser, or the old build still runs.
  assert.equal(updatedLine(updated, null, t0), null);
  assert.equal(updatedLine(updated, "", t0), null);
  assert.equal(updatedLine(onRelease, note, t0), null);
  assert.equal(updatedLine(null, note, t0), null);
  // Half an hour on it is old news, and the note can go.
  assert.equal(updatedLine(updated, note, t0 + UPDATE_DONE_SHOWN_MS), "Hive is now on v0.2.0.");
  assert.equal(updatedLine(updated, note, t0 + UPDATE_DONE_SHOWN_MS + 1), null);
  assert.equal(updateSettled(updated, note, t0 + UPDATE_DONE_SHOWN_MS + 1), true);
  // A note with no time (or a broken one) is old news too.
  assert.equal(updatedLine(updated, "v0.2.0", t0), null);
  // The note is dropped when the install failed or found nothing newer,
  // kept while it runs and while Hive restarts, and kept to be shown.
  assert.equal(updateSettled({ ...onRelease, apply: { ...idle, state: "failed", latest: "v0.2.0", error: "x" } }, note, t0), true);
  assert.equal(updateSettled({ ...onRelease, apply: { ...idle, state: "current", latest: "v0.2.0" } }, note, t0), true);
  assert.equal(updateSettled({ ...onRelease, apply: { ...idle, state: "installing", latest: "v0.2.0" } }, note, t0), false);
  assert.equal(updateSettled({ ...onRelease, apply: { ...idle, state: "installed", latest: "v0.2.0" } }, note, t0), false);
  assert.equal(updateSettled(updated, note, t0), false);
  assert.equal(updateSettled(onRelease, null, t0), false);
  assert.equal(updateSettled(null, note, t0), false);
});

test("the sidebar says the same news in two short lines", () => {
  const view = (p, input) => updateApplyView(p, input);
  // The banner's own heading, so the two never disagree.
  assert.deepEqual(updateNotice(onRelease, null, view(onRelease)), { label: "Hive v0.2.0 is available", sub: "Update and restart", action: "confirm" });
  // Dismissed in the banner is dismissed here; off or current shows nothing.
  assert.equal(updateNotice(onRelease, "v0.2.0", view(onRelease)), null);
  assert.equal(updateNotice({ ...onRelease, enabled: false }, null, view(onRelease)), null);
  assert.equal(updateNotice({ ...onRelease, newer: false }, null, view(onRelease)), null);
  const installing = { ...onRelease, apply: { ...idle, state: "installing", latest: "v0.2.0" } };
  assert.deepEqual(updateNotice(installing, null, view(installing)), { label: "Hive v0.2.0 is available", sub: "Installing…", action: "none" });
  const installed = { ...onRelease, service: true, apply: { ...idle, state: "installed", latest: "v0.2.0", restart: "asked" } };
  assert.deepEqual(updateNotice(installed, null, view(installed)), { label: "Hive v0.2.0 is installed", sub: "Restarting on it…", action: "none" });
  // A console started by hand: installed, and the page says what to do.
  const byHand = { ...installed, service: false };
  assert.deepEqual(updateNotice(byHand, null, view(byHand)), { label: "Hive v0.2.0 is installed", sub: "Start the console again", action: "page" });
  const failed = { ...onRelease, apply: { ...idle, state: "failed", latest: "v0.2.0", error: "x" } };
  assert.deepEqual(updateNotice(failed, null, view(failed)), { label: "Hive v0.2.0 is available", sub: "It did not install. Try again", action: "confirm" });
  // A source build and a package manager's program lead to the page that says what to do.
  const source = { ...onRelease, channel: "source" };
  assert.deepEqual(updateNotice(source, null, view(source)), { label: "Hive v0.2.0 is available", sub: "How to update", action: "page" });
  const brew = { ...onRelease, managed_by: "Homebrew", install_command: "brew upgrade hivefleet" };
  assert.equal(updateNotice(brew, null, view(brew)).action, "page");
});

test("a refusal or a failed install says why and offers to try again on release", () => {
  const refused = updateApplyView(onRelease, { postError: "update.channel resolves to source here" });
  assert.equal(refused.button, "Try again");
  assert.equal(refused.tone, "bad");
  assert.equal(refused.line, "Not started: update.channel resolves to source here");
  const failed = updateApplyView({ ...onRelease, apply: { ...idle, state: "failed", latest: "v0.2.0", error: "download SHA256SUMS: HTTP 404" } });
  assert.equal(failed.button, "Try again");
  assert.equal(failed.line, "The update did not install: download SHA256SUMS: HTTP 404");
  assert.match(updateApplyView({ ...onRelease, apply: { ...idle, state: "failed" } }).line, /without saying why/);
  assert.equal(updateApplyView({ ...onRelease, channel: "source", apply: { ...idle, state: "failed", error: "x" } }).button, null);
});

test("an apply about an older release reads as idle; current says nothing to install", () => {
  const old = updateApplyView({ ...onRelease, apply: { ...idle, state: "failed", latest: "v0.1.5", error: "old" } });
  assert.equal(old.button, "Update and restart");
  assert.equal(old.line, null);
  const current = updateApplyView({ ...onRelease, apply: { ...idle, state: "current", latest: "v0.2.0" } });
  assert.equal(current.button, null);
  assert.match(current.line, /already runs/);
});

test("where a package manager installed Hive the banner names its command and offers no button", () => {
  const brew = { ...onRelease, managed_by: "Homebrew", install_command: "brew upgrade hivefleet" };
  const line = "Homebrew installed Hive on this machine. Upgrade it in a terminal: brew upgrade hivefleet";
  const v = updateApplyView(brew);
  assert.deepEqual([v.button, v.busy, v.installing, v.tone, v.line], [null, false, false, "info", line]);
  // The banner itself is the one every machine shows.
  assert.equal(updateBanner(brew).title, "Hive v0.2.0 is available");
  // Whatever the channel, and whatever an older apply left behind.
  assert.equal(updateApplyView({ ...brew, channel: "source" }).line, line);
  assert.equal(updateApplyView({ ...brew, apply: { ...idle, state: "failed", latest: "v0.2.0", error: "x" } }).button, null);
  assert.equal(updateApplyView(brew, { postError: "refused" }).line, line);
  // A marker that names no command still says who upgrades it.
  assert.equal(updateApplyView({ ...brew, install_command: "" }).line, "Homebrew installed Hive on this machine and upgrades it.");
  // Not managed: the button is back, with hive update's own command in the payload.
  assert.equal(updateApplyView({ ...onRelease, managed_by: "", install_command: "hive update" }).button, "Update and restart");
});

test("the running version reads short", async () => {
  const { versionLabel } = await import("./update-state.ts");
  assert.equal(versionLabel("v0.1.19"), "v0.1.19");
  assert.equal(versionLabel("v0.1.20-0.20261206140616-fa63641f82e8"), "v0.1.20 dev · fa63641");
  assert.equal(versionLabel("v0.0.0-20260909100531-6a5be5c7240c+dirty"), "v0.0.0 dev · 6a5be5c+");
  assert.equal(versionLabel(""), "");
  assert.equal(versionLabel(undefined), "");
});
