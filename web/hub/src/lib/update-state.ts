// "A newer Hive is available" (TASK-087): the banner over every page when
// a look for a release found one newer than the running build. The runner
// and the console each look when they start and once an hour after that
// (setting update.latest_url, Hive's own releases unless it is off). The
// hub decides `newer` with the same semver comparison `hive version` uses
// (crates/hive-cli/src/update.rs); this module only turns the payload into
// what the banner says, and remembers in this browser which release the
// owner dismissed, so the notice comes back for the next release but not on
// every page load for this one.
// Pure: no DOM, no fetch; update-banner.tsx owns the hook and localStorage.
//
// "Update and restart" (TASK-093): on update.channel release the banner
// offers to install the release through the hub (POST update/apply), which
// runs what `hive update` runs in the background; `apply` in the payload
// follows it. Pressing it is the owner's yes to the restart too: once the
// release is in place the hub asks the runner to hold its runs and restart
// now, and the service's own console goes with it. The words of the
// dialog that says so before anything happens are here (updateConfirm).
//
// Where a package manager installed Hive (Homebrew, for one) there is no
// button: that manager replaces the program, and the banner names its
// upgrade command (`managed_by`, `install_command` in the payload).
import type { UpdatePayload } from "./api";

export const UPDATE_DISMISS_KEY = "hive.update.dismissed";

// The subset of Storage the banner uses, so tests can pass a Map-backed one.
export interface UpdateStorage {
  getItem(key: string): string | null;
  setItem(key: string, value: string): void;
}

export interface UpdateBanner {
  // The release, for the dismiss key and the heading.
  latest: string;
  title: string;
  detail: string;
  // The release page, only when it is an http(s) link.
  href: string | null;
}

export function webLink(url: string | null | undefined): string | null {
  const u = (url ?? "").trim();
  if (!/^https?:\/\/\S+$/i.test(u)) return null;
  try {
    const p = new URL(u);
    return p.protocol === "https:" || p.protocol === "http:" ? u : null;
  } catch {
    return null;
  }
}

// What the banner shows, or null when it should not show: the check is off,
// nothing newer is known, or the owner dismissed this very release.
export function updateBanner(p: UpdatePayload | null | undefined, dismissed: string | null = null): UpdateBanner | null {
  if (!p || !p.enabled || !p.newer) return null;
  const latest = (p.latest ?? "").trim();
  if (!latest) return null;
  if (dismissed && dismissed === latest) return null;
  const running = (p.running ?? "").trim();
  return {
    latest,
    title: `Hive ${latest} is available`,
    detail: running ? `This machine runs ${running}.` : "A newer release than this machine's is out.",
    href: webLink(p.url),
  };
}

export function readDismissed(storage: UpdateStorage | null): string | null {
  try {
    return storage?.getItem(UPDATE_DISMISS_KEY) || null;
  } catch {
    return null;
  }
}

export function writeDismissed(storage: UpdateStorage | null, latest: string): void {
  try {
    storage?.setItem(UPDATE_DISMISS_KEY, latest);
  } catch {
    // private mode or storage disabled: the banner simply hides until reload
  }
}

// How often the banner asks again while an install runs or Hive restarts
// on the release, and otherwise.
export const UPDATE_POLL_INSTALLING_MS = 2000;
export const UPDATE_POLL_IDLE_MS = 15 * 60_000;

export type UpdateApplyTone = "info" | "ok" | "bad";

export interface UpdateApplyView {
  // The banner's heading once it is no longer "is available" (the release
  // is in place), or null for the banner's own.
  headline: string | null;
  // Whether the "Update and restart" button shows, and what it says; on a
  // phone the banner has room for `buttonShort` only.
  button: string | null;
  buttonShort: string | null;
  // The button shows but cannot be pressed (an install is running).
  busy: boolean;
  // The tooltip that says what pressing it does.
  buttonTitle: string;
  // One line under the title about the install, or null.
  line: string | null;
  tone: UpdateApplyTone | null;
  // Poll fast while the hub installs.
  installing: boolean;
  // The release is in place and Hive is going onto it: ask again soon, so
  // the page says so the moment the new build answers.
  restarting: boolean;
}

export interface UpdateApplyInput {
  // The POST is in flight.
  posting?: boolean;
  // The POST was refused (a 409 on source, a 403...): its words.
  postError?: string;
  // The runner's own wait phrase once the release is in place ("A new
  // version waits for ..."), or "" when it announced none.
  waitText?: string;
  // Whether a runner is alive on this machine (its heartbeat is fresh):
  // without one there is nothing to restart but the console.
  runner?: boolean;
  // The page is shown inside Hive.app. A console the app started is not
  // the service's, but the app starts it again on a new program within
  // seconds (HubSupervisor), so it restarts by itself all the same.
  app?: boolean;
  // Whether something starts the runner again once it exits for the
  // restart: its service does, and so does whatever keeps the service's
  // console running (the hosted brain's entrypoint). A runner started by
  // hand in a terminal is the owner's to start again, and its runs wait on
  // hold until then. Not known reads as true.
  runnerBack?: boolean;
  // The runner's last word is that it restarts (`runnerLeft`): it stopped,
  // or is stopping, for a restart and no new runner has spoken since. Its
  // heartbeat still reads as alive for a minute after it is gone, so this,
  // and not `runner`, tells a runner that left from one that never ran.
  runnerLeft?: boolean;
}

// Whether the runner's last heartbeat says it restarts (its note, as GET
// /runner gives it): true from the moment it is asked until a new runner
// beats, so for good where nothing starts one.
export function runnerLeft(note: string | null | undefined): boolean {
  return (note ?? "").trim().startsWith("restarting");
}

// What the owner is told where nothing starts the runner again: what Hive
// knows (no service keeps it) and what to do. `after` drops "after the
// update" for the banner that shows once the release is in place.
function noService(both: boolean, after = false): string {
  const when = after ? "" : " after the update";
  return both
    ? `Neither the runner nor this console is a service on this machine: if you started them in a terminal, start them again there${when} (hive daemon, hive hub), and the work on hold carries on.`
    : `The runner is not a service on this machine: if you started it in a terminal, start it again there${when} (hive daemon), and the work on hold carries on.`;
}

// Whether this console comes back on the new program without the owner:
// the service's own does, and so does one Hive.app started.
function consoleRestarts(p: UpdatePayload, app: boolean | undefined): boolean {
  return p.service !== false || !!app;
}

// What the banner says and offers about installing `p.latest`. An apply
// state about another release than the one on the banner is old news and
// reads as idle.
export function updateApplyView(p: UpdatePayload | null | undefined, input: UpdateApplyInput = {}): UpdateApplyView {
  const none: UpdateApplyView = { headline: null, button: null, buttonShort: null, busy: false, buttonTitle: "", line: null, tone: null, installing: false, restarting: false };
  if (!p) return none;
  const latest = (p.latest ?? "").trim();
  const apply = p.apply;
  const applyLatest = (apply?.latest ?? "").trim();
  const ours = !!apply && (!applyLatest || applyLatest === latest);
  const state = ours ? apply.state : "idle";
  const release = p.channel === "release";
  // A package manager's program is that manager's to replace: the hub
  // refuses to install over it, so the banner offers no button and names
  // the manager's own command, whatever the channel.
  const managedBy = (p.managed_by ?? "").trim();
  if (managedBy) {
    const command = (p.install_command ?? "").trim();
    return {
      ...none,
      line: command
        ? `${managedBy} installed Hive on this machine. Upgrade it in a terminal: ${command}`
        : `${managedBy} installed Hive on this machine and upgrades it.`,
      tone: "info",
    };
  }
  const buttonTitle = `Download ${latest || "the release"}, check it against the release's SHA256SUMS, install it and restart Hive on it at once. Work in progress is put on hold and carries on after the restart.`;
  if (input.posting || state === "installing") {
    return { ...none, button: "Installing…", buttonShort: "Installing…", busy: true, buttonTitle, line: `Downloading and checking ${applyLatest || latest || "the release"}…`, tone: "info", installing: true };
  }
  if (state === "installed") {
    return { ...none, headline: `Hive ${applyLatest || latest} is installed`, line: installedLine(p, input), tone: "ok", restarting: apply?.restart === "asked" && consoleRestarts(p, input.app) };
  }
  if (input.postError) {
    return { ...none, button: release ? "Try again" : null, buttonShort: release ? "Try again" : null, buttonTitle, line: `Not started: ${input.postError}`, tone: "bad" };
  }
  if (state === "failed") {
    const why = (apply?.error ?? "").trim() || "it stopped without saying why";
    return { ...none, button: release ? "Try again" : null, buttonShort: release ? "Try again" : null, buttonTitle, line: `The update did not install: ${why}`, tone: "bad" };
  }
  if (state === "current") {
    return { ...none, line: `Nothing to install: the release source names ${applyLatest || latest}, which this build already runs.`, tone: "info" };
  }
  if (p.channel === "source") {
    return { ...none, line: "This machine builds Hive from source (update.channel), so the runner updates itself after each landing.", tone: null };
  }
  if (release && latest) return { ...none, button: "Update and restart", buttonShort: "Update", buttonTitle };
  return none;
}

// What the banner says under "is installed", while Hive goes onto the
// release. The hub asked the runner to hold its runs and restart now
// (`apply.restart` is "asked"); a hub older than that, or one whose ask
// failed, leaves the restart to the runner's own wait, in its own words.
function installedLine(p: UpdatePayload, input: UpdateApplyInput): string {
  const wait = (input.waitText ?? "").trim().replace(/\.$/, "");
  const restart = p.apply?.restart ?? "";
  if (restart !== "asked") {
    return wait ? `${wait}.` : "The runner and this console restart on it once their runs in flight finish.";
  }
  // The service's console restarts itself and Hive.app restarts the one it
  // started; one started by hand in a terminal is the owner's to start again.
  const back = consoleRestarts(p, input.app);
  const byHand = "This console was started by hand: start it again to use the new version.";
  // No runner had a part in this restart: none is alive and none left for it.
  if (input.runner === false && !input.runnerLeft) {
    return back ? "Hive is restarting on it. This page reloads by itself." : byHand;
  }
  // The runner stops for the update and nothing starts it again.
  if (input.runnerBack === false) {
    return back ? `Hive is restarting on it. ${noService(false, true)} This page reloads by itself.` : noService(true, true);
  }
  return back
    ? "Hive is restarting on it. Work in progress is on hold and carries on afterwards. This page reloads by itself."
    : `The runner is restarting on it; work in progress is on hold and carries on afterwards. ${byHand}`;
}

export interface UpdateConfirm {
  title: string;
  // The sentences of the dialog, in order.
  lines: string[];
  action: string;
  dismiss: string;
  // The toast once the hub took the ask.
  success: string;
}

// What the owner reads before the update starts: what is put on hold, that
// it carries on afterwards (and what starts over when it cannot hold), and
// what this console does. `runs` is how many runs the
// runner has going and `sessions` how many of the console's sessions have
// an agent working, as the page last read them (0 when it could not).
export function updateConfirm(
  p: UpdatePayload | null | undefined,
  counts: { runs?: number; sessions?: number; app?: boolean; runner?: boolean; runnerBack?: boolean } = {},
): UpdateConfirm {
  const latest = (p?.latest ?? "").trim() || "the release";
  const runs = Math.max(0, Math.floor(counts.runs ?? 0));
  const sessions = Math.max(0, Math.floor(counts.sessions ?? 0));
  const n = (count: number, one: string) => `${count} ${one}${count === 1 ? "" : "s"}`;
  const working = [runs ? n(runs, "run") : "", sessions ? n(sessions, "session") : ""].filter(Boolean).join(" and ");
  // The console comes back by itself (the service's, Hive.app's) or is the
  // owner's to start again; the same for the runner (`runnerBack`). With no
  // runner alive there is none to start.
  const back = !p || consoleRestarts(p, counts.app);
  const runnerAlive = counts.runner !== false;
  const auto = !runnerAlive || counts.runnerBack !== false;
  // A session carries on under the next console whoever starts the runner;
  // a run needs the runner.
  const carry =
    auto || !runs
      ? "each is put on hold and carries on by itself afterwards"
      : sessions
        ? "each is put on hold; the sessions carry on by themselves afterwards, the runs once the runner is started again"
        : "each is put on hold and carries on once the runner is started again";
  const last = !auto
    ? back
      ? `${noService(false)} This page reloads by itself when the console is back.`
      : noService(true)
    : back
      ? "This page reloads by itself when the console is back."
      : runnerAlive
        ? "The runner restarts by itself. This console was started by hand: start it again to use the new version."
        : "This console was started by hand: start it again to use the new version.";
  const lines = [
    `First Hive downloads ${latest} and checks it. Everything keeps running meanwhile.`,
    working
      ? `Then Hive restarts on it. ${working} ${runs + sessions === 1 ? "is" : "are"} in progress: ${carry}. A run that cannot hold within two minutes is stopped and starts over from the queue.`
      : `Then Hive restarts on it. Nothing is in progress right now; work that starts meanwhile is put on hold and carries on ${auto ? "by itself afterwards" : "once the runner is started again"}.`,
    last,
  ];
  return { title: `Update Hive to ${latest} and restart?`, lines, action: "Update and restart", dismiss: "Not now", success: `Installing ${latest}. Hive restarts when it is in place.` };
}

// The release an update of this page's own doing is putting in place, kept
// across the reload so the new console can say it worked: "<release>|<when
// it was asked, ms>".
export const UPDATE_DONE_KEY = "hive.update.installed";
// How long after the ask the new console still says so. An install and a
// restart take minutes; past this the line would be old news on every page.
export const UPDATE_DONE_SHOWN_MS = 30 * 60_000;

export function askedNote(latest: string, now: number): string {
  const release = latest.trim();
  return release ? `${release}|${Math.floor(now)}` : "";
}

function readAsked(note: string | null): { release: string; at: number } | null {
  const [release, at] = (note ?? "").split("|");
  if (!release?.trim()) return null;
  return { release: release.trim(), at: Number(at) || 0 };
}

// The one line the new console shows after such an update, or null: the
// build now running is the release this browser asked for, not long ago.
export function updatedLine(p: UpdatePayload | null | undefined, asked: string | null, now: number): string | null {
  const want = readAsked(asked);
  const running = (p?.running ?? "").trim();
  if (!want || !running) return null;
  if (now - want.at > UPDATE_DONE_SHOWN_MS) return null;
  const bare = (v: string) => v.replace(/^v/i, "");
  return bare(running) === bare(want.release) ? `Hive is now on ${running}.` : null;
}

// The sentence beside "Hive is now on vX". Where the runner stopped for the
// update and nothing starts it again, the work on hold needs the owner.
export function updatedDetail(input: { runnerLeft?: boolean; runnerBack?: boolean } = {}): { line: string; short: string } {
  return input.runnerLeft && input.runnerBack === false
    ? { line: "The runner is not a service on this machine: if you started it in a terminal, start it again there (hive daemon), and the work that was on hold carries on.", short: "Start the runner again: hive daemon" }
    : { line: "Work that was on hold carries on by itself.", short: "Work on hold carries on" };
}

// Whether the note of an update asked for here can be dropped: the install
// failed or found nothing newer, or the note is too old to be said.
export function updateSettled(p: UpdatePayload | null | undefined, asked: string | null, now: number): boolean {
  const want = readAsked(asked);
  if (!want || !p) return false;
  if (now - want.at > UPDATE_DONE_SHOWN_MS) return true;
  if (updatedLine(p, asked, now)) return false;
  const state = p.apply?.state ?? "idle";
  return state === "failed" || state === "current";
}

// The same news at the foot of the sidebar, for the pages that carry no
// banner (Sessions fills the window) and for the phone's More sheet: two
// short lines, and whether a click opens the update dialog or leads to the
// page whose banner says what to do instead (a source build, a package
// manager's program).
export interface UpdateNotice {
  label: string;
  sub: string;
  action: "confirm" | "page" | "none";
}

export function updateNotice(p: UpdatePayload | null | undefined, dismissed: string | null, view: UpdateApplyView): UpdateNotice | null {
  const b = updateBanner(p, dismissed);
  if (!b) return null;
  // The banner's own words, so the two never disagree.
  const label = view.headline ?? b.title;
  if (view.installing) return { label, sub: "Installing…", action: "none" };
  if (view.restarting) return { label, sub: "Restarting on it…", action: "none" };
  if (view.button) return { label, sub: view.tone === "bad" ? "It did not install. Try again" : view.button, action: "confirm" };
  return { label, sub: view.tone === "ok" ? "Start the console again" : "How to update", action: "page" };
}

// The running build at the foot of the sidebar and the phone's More sheet:
// a release reads as itself (v0.1.19); a build between releases, whose Go-style
// pseudo-version is v0.1.20-0.<UTC stamp>-<commit>, reads as the release it
// leads to, "dev", and its short commit. The whole string is the tooltip.
export function versionLabel(running: string | null | undefined): string {
  const v = (running || "").trim();
  if (!v) return "";
  const m = /^(v\d+\.\d+\.\d+)-(?:[0-9A-Za-z.]+\.)?\d{14}-([0-9a-f]{12})(\+dirty)?$/.exec(v);
  if (!m) return v;
  return `${m[1]} dev · ${m[2].slice(0, 7)}${m[3] ? "+" : ""}`;
}
