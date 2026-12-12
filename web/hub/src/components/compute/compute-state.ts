// Pure helpers for the Machines page (spec "Machines"): the meters on the
// hero card, the request row's title, what a machine's card shows. No React
// and no "@/" imports so node --test can load it straight.

export type MeterTone = "ok" | "warning" | "failed";

// A meter's tint by how full it is: green until 70 %, marigold until 90 %,
// red past that. Anything not a finite number is "ok" (the bar is empty).
export function meterTone(pct: number | null | undefined): MeterTone {
  if (pct === null || pct === undefined || !Number.isFinite(pct)) return "ok";
  if (pct >= 90) return "failed";
  if (pct >= 70) return "warning";
  return "ok";
}

// A used-of-total pair as a 0-100 percentage; null when the total is nothing.
export function meterPercent(used: number | null | undefined, total: number | null | undefined): number | null {
  if (used === null || used === undefined || total === null || total === undefined) return null;
  if (!Number.isFinite(used) || !Number.isFinite(total) || total <= 0) return null;
  return Math.max(0, Math.min(100, Math.round((used / total) * 100)));
}

// A request for a machine every project can use names the shared board
// (hive_tasks::ANY_PROJECT): the brain pairs its machine for `*`. The
// console never shows that slug for a request; it says "Any project".
export const ANY_PROJECT = "commons";
export const ANY_PROJECT_WORD = "Any project";

// Whose work a request's machine takes, as the console words it: the
// project's name (its slug when no name is known), "Any project" for a
// machine every project can use, "" when the request names none.
export function requestProject(project: string | null | undefined, nameOf?: (slug: string) => string | null | undefined): string {
  const slug = (project || "").trim();
  if (!slug) return "";
  if (slug === ANY_PROJECT) return ANY_PROJECT_WORD;
  return (nameOf?.(slug) || "").trim() || slug;
}

// The line under the form's project list: what the choice means for the
// machine. `name` is the chosen project's name; "" while nothing is chosen.
export function requestProjectHint(project: string, name?: string): string {
  if (!project) return "Whose work it runs. Any project lets every project use it.";
  if (project === ANY_PROJECT) return "Every project's work can run on it.";
  return "Only " + ((name || "").trim() || project) + "'s work runs on it.";
}

// The request row's title: "Extra machine for 8 h · demo-lib", or
// "… · Any project" for a machine every project can use. Hours are
// whole when they are; a half hour keeps one decimal.
export function requestTitle(req: { hours: number; project: string }): string {
  const h = Number.isFinite(req.hours) ? req.hours : 0;
  const hours = Number.isInteger(h) ? String(h) : String(Math.round(h * 10) / 10);
  const project = requestProject(req.project);
  return "Extra machine for " + hours + " h" + (project ? " · " + project : "");
}

// The runner's one-word state for the hero badge, from the heartbeat's
// state and the owner's pause (`runner.allowed` false means the stop
// switch is on). "stopped" is a daemon that never ran, died or is unknown.
export type RunnerState = "running" | "paused" | "stopped";

export function runnerState(r: { daemon?: { state?: string } | null; runner?: { allowed: boolean } | null } | null | undefined): RunnerState {
  if (!r) return "stopped";
  if (r.runner && !r.runner.allowed) return "paused";
  const s = (r.daemon?.state || "").toLowerCase();
  if (s === "running" || s === "alive") return "running";
  return "stopped";
}

export const RUNNER_STATE_WORD: Record<RunnerState, string> = { running: "Running", paused: "Paused", stopped: "Stopped" };

// The system a machine runs, from its `offers` line ("macos arm64 xcode"),
// its probe note or kind. Null when nothing says.
export type MachineOs = "macos" | "linux" | "windows" | null;

export function machineOs(e: { offers?: string | null; kind?: string | null; probe_note?: string | null; name?: string | null }, hostHint?: string | null): MachineOs {
  const words = (e.offers || "").toLowerCase().split(/\s+/);
  if (words.includes("macos")) return "macos";
  if (words.includes("linux")) return "linux";
  if (words.includes("windows")) return "windows";
  const text = ((e.probe_note || "") + " " + (hostHint || "")).toLowerCase();
  if (/\bmac(os|book)?\b|darwin/.test(text)) return "macos";
  if (/\b(linux|ubuntu|debian)\b/.test(text)) return "linux";
  if (/\bwindows\b/.test(text)) return "windows";
  // Over ssh the runner assumes Linux (executor.rs machine_caps does the same).
  if ((e.kind || "").toLowerCase() === "ssh") return "linux";
  return null;
}

// This machine's system: what its own row or the host's name says, else what
// the browser runs on (the console is mostly opened on the machine itself).
// The "This machine" card and the local machine's card in "All machines"
// share it, so the one machine wears one mark.
export function thisMachineOs(local: { offers?: string | null; kind?: string | null; probe_note?: string | null; name?: string | null } | null | undefined, host?: string | null, userAgent?: string | null): MachineOs {
  return machineOs(local ?? { offers: "", kind: "local", probe_note: "this machine" }, host) ?? (/mac/i.test(userAgent || "") ? "macos" : null);
}

// The brand mark for a machine card: the system for a local/ssh machine,
// the cloud provider for one that was requested. Returns a logoFor() key
// (a word logos.ts matches by substring) or null for the Server icon.
export function machineLogoKey(e: { kind?: string | null; offers?: string | null; probe_note?: string | null; name?: string | null }, provider?: string | null): string | null {
  const kind = (e.kind || "").toLowerCase();
  if (/cloud|azure|aws|gcp|hetzner|vm|request/.test(kind)) {
    const p = (provider || "").toLowerCase().trim();
    if (p === "gcp" || p === "google") return "google cloud";
    if (p) return p;
    return kind;
  }
  const os = machineOs(e);
  if (os === "macos") return "macos";
  if (os === "linux") {
    const words = (e.offers || "").toLowerCase();
    if (/\bubuntu\b/.test(words)) return "ubuntu";
    if (/\bdebian\b/.test(words)) return "debian";
    return "linux";
  }
  return null;
}

// The labels a machine offers, without its system and chip words (those
// are the logo) and the "(reserved)" marker (that is its own chip).
const SYSTEM_WORDS = new Set(["macos", "linux", "windows", "arm64", "amd64", "-"]);

export function machineLabels(offers: string | null | undefined): string[] {
  return (offers || "")
    .replace("(reserved)", "")
    .split(/\s+/)
    .map((w) => w.trim())
    .filter((w) => w && !SYSTEM_WORDS.has(w.toLowerCase()));
}

// The projects a machine serves: [] means every project ("*" or empty).
export function machineProjects(projects: string | null | undefined): string[] {
  const p = (projects || "").trim();
  if (!p || p === "*") return [];
  return p
    .split(",")
    .map((s) => s.trim())
    .filter(Boolean);
}

// The slots meter: how many of the machine's agent slots are in use, and the
// words "1 of 4 in use". Used slots fill the bar, so the words count the same
// thing the bar shows (TASK-173: it said "4 of 4 free" beside an empty bar).
export function slotsMeter(e: { workers: number; running?: number; free?: number }): { used: number; total: number; pct: number | null; text: string } {
  const total = Math.max(0, e.workers || 0);
  const free = e.free === undefined || e.free === null ? Math.max(0, total - (e.running ?? 0)) : Math.max(0, Math.min(total, e.free));
  const used = Math.max(0, total - free);
  return { used, total, pct: meterPercent(used, total), text: total ? used + " of " + total + " in use" : "No slots" };
}

// The daemon's "disk: 252 MB free, needs 1024; 6 projects waiting" line as
// a meter: how much of the floor is gone. The runner reports disk only while
// headroom is short, so an absent line is "—" (no data), not full.
export function diskMeter(line: string | null | undefined): { pct: number | null; text: string } {
  const m = /disk:\s*(\d+)\s*MB free,\s*needs\s*(\d+)/i.exec(line || "");
  if (!m) return { pct: null, text: "—" };
  const free = Number(m[1]);
  const floor = Number(m[2]);
  if (!Number.isFinite(free) || !Number.isFinite(floor) || floor <= 0) return { pct: null, text: "—" };
  const pct = Math.max(0, Math.min(100, Math.round((1 - free / floor) * 100)));
  return { pct, text: free + " MB free" };
}

// Megabytes as a person reads them: "18.0 GB", "640 MB".
function mbText(mb: number): string {
  return mb >= 1024 ? (mb / 1024).toFixed(1) + " GB" : Math.round(mb) + " MB";
}

// The last `capacity.swap` reading as one line for the machine card:
// "Last swap reading at 2026-12-12 06:10 UTC: 18.0 GB of swap, 60.0 GB
// free; most memory: fseventsd 20.4 GB, Xcode 4.0 GB; running then: 2 runs
// (amistio-template 2), 4 programs left by finished runs, 2 simulators."
// Empty without a reading. It says only what the row holds.
type SwapRow = { at?: string; swap_mb?: number; free_mb?: number; programs?: { name: string; bytes: number }[] | null; jobs?: Record<string, number> | null; left_running?: number; simulators?: number };
export function swapRecordLine(row: SwapRow | null | undefined): string {
  if (!row || !row.swap_mb) return "";
  const when = (row.at || "").replace("T", " ").replace(/:\d\d(\.\d+)?Z$/, " UTC");
  let line = "Last swap reading" + (when ? " at " + when : "") + ": " + mbText(row.swap_mb) + " of swap, " + mbText(Math.max(0, row.free_mb || 0)) + " free";
  const programs = (row.programs || []).filter((p) => p && p.name);
  if (programs.length) line += "; most memory: " + programs.map((p) => p.name + " " + mbText((p.bytes || 0) / (1024 * 1024))).join(", ");
  const ran: string[] = [];
  const jobs = Object.entries(row.jobs || {}).filter(([, n]) => n > 0);
  const runs = jobs.reduce((t, [, n]) => t + n, 0);
  if (runs) ran.push(runs + (runs === 1 ? " run" : " runs") + " (" + jobs.map(([p, n]) => p + " " + n).join(", ") + ")");
  const left = row.left_running || 0;
  if (left) ran.push(left + (left === 1 ? " program" : " programs") + " left by finished runs");
  const sims = row.simulators || 0;
  if (sims) ran.push(sims + (sims === 1 ? " simulator" : " simulators"));
  line += "; running then: " + (ran.length ? ran.join(", ") : "no runs") + ".";
  return line;
}

// The keep-awake switch position from the daemon.keep_awake setting: "on"
// and "always" are on, "off" (or unset) is off.
export function keepAwakeOn(mode: string | null | undefined): boolean {
  const m = (mode || "").trim().toLowerCase();
  return m === "on" || m === "always";
}

// A short reason for a request row: the first sentence, clipped to one line.
export function requestReason(reason: string | null | undefined, max = 120): string {
  const r = (reason || "").trim().replace(/\s+/g, " ");
  if (!r) return "";
  const first = r.split(/(?<=[.!?])\s/)[0] || r;
  return first.length > max ? first.slice(0, max - 1).trimEnd() + "…" : first;
}

// The line under "Waiting for you" on the Machines page. Two things can wait
// there: an agent's request for an extra machine, and Hive's own question
// about cleaning up after the other agent programs. The line says which, so
// it does not name a request when only the question waits.
export function waitingNote(requests: number, cleanupQuestion: boolean): string {
  if (requests > 0) return "An agent asked for an extra machine. It starts only if you approve.";
  return cleanupQuestion ? "Hive asks before it cleans up after other agent programs on this machine." : "";
}

// ---- TASK-165: the owner's own rental is never refused by a limit ----

// The limit a request passes, as the brain counts it (hive_tasks::LimitHit).
export type LimitHit = { setting: string; limit: number; used: number; asks: number; raise_to: number };

// What the brain says before the owner rents (GET compute/preview).
export type RentalPreview = {
  fit: { fits: number; waiting: number; blocked: { project: string; jobs: number; missing: string[]; red_on?: string }[] };
  fit_words: string;
  limit: LimitHit | null;
  limit_words: string;
  os_needs: string[];
  linux_risk: string;
  // The project's list file when its `needs:` sets the needs (TASK-184 item d): Let project
  // jobs run on Linux is not offered then, since the next read of the file would undo it.
  needs_file?: string;
};

// One request is one machine for at most this many hours (hive_tasks, compute.rs): the form
// takes no more, so nothing is raised or changed for a request the brain then refuses.
export const MAX_REQUEST_HOURS = 24;

export function requestHoursOk(hours: number): boolean {
  return Number.isInteger(hours) && hours >= 1 && hours <= MAX_REQUEST_HOURS;
}

// The rent dialog's file button (TASK-184 item b): off until the preview has arrived - its
// questions are asked before anything is filed - and until each question it asks is answered.
export function rentReady(p: { loaded: boolean; failed: boolean; unanswered: boolean }): boolean {
  return p.loaded && !p.failed && !p.unanswered;
}

// What the owner's answers in the rent dialog do, in order (TASK-184 item c): the request is
// filed first - a refused one changes nothing - and only then the limit is raised (by the
// brain, with the request) and the project's needs changed. Keep-off files nothing.
export function rentSteps(answer: { fit: string; limit: string }): ("file" | "linux")[] {
  if (answer.fit === "keep-off" || answer.limit === "keep-off") return [];
  return answer.fit === "linux" ? ["file", "linux"] : ["file"];
}

// A limit as a sentence reads it: -1 (hive_tasks::NO_LIMIT) is "no limit", never "-1".
export function limitCount(n: number, unit: string): string {
  if (n < 0) return "no limit";
  return n + " " + unit + (n === 1 ? "" : "s");
}

// The use line of an approve dialog (TASK-184 item f): how much is in use beside each limit,
// with "no limit" for a lifted one.
export function capsUseLine(c: { vms_now: number; max_vms: number; hours_today: number; max_hours_per_day: number }): string {
  const vms = c.max_vms < 0 ? c.vms_now + " extra machine" + (c.vms_now === 1 ? "" : "s") + " in use (no limit)" : c.vms_now + " of " + limitCount(c.max_vms, "extra machine") + " in use";
  const hours = c.max_hours_per_day < 0 ? c.hours_today + " hour" + (c.hours_today === 1 ? "" : "s") + " used today (no limit)" : c.hours_today + " of " + limitCount(c.max_hours_per_day, "hour") + " used today";
  return vms + ", " + hours + ".";
}

// What Approve does (TASK-184 item f): approving is the owner's call, so it rents past a
// limit - the dialog says so when the request passes one, never "within the limits".
export function approveWords(hit: LimitHit | null | undefined): string {
  if (hit) {
    const used = hit.setting === "compute.max_vms" ? hit.used + (hit.used === 1 ? " is up" : " are up") : hit.used + (hit.used === 1 ? " hour is used" : " hours are used");
    return "Approving rents it past the limit: " + limitName(hit.setting) + " is " + hit.limit + ", and " + used + ". The limit stays as it is for agents and the daemon. Hive removes the machine when the time is up.";
  }
  return "Approving makes it your own request, which no limit refuses. Hive starts it and removes it when the time is up.";
}

// The limit a pending request would pass if it were rented now, as hive_tasks::Caps::limit_hit
// counts it: null under both limits, or when one is -1 (no limit) and the other fits.
export function limitHitOf(c: { vms_now: number; max_vms: number; hours_today: number; max_hours_per_day: number }, hours: number): LimitHit | null {
  if (c.max_vms >= 0 && c.vms_now + 1 > c.max_vms) return { setting: "compute.max_vms", limit: c.max_vms, used: c.vms_now, asks: 1, raise_to: c.vms_now + 1 };
  if (c.max_hours_per_day >= 0 && c.hours_today + hours > c.max_hours_per_day) return { setting: "compute.max_hours_per_day", limit: c.max_hours_per_day, used: c.hours_today, asks: hours, raise_to: c.hours_today + hours };
  return null;
}

export type RentChoice = { id: "rent" | "raise" | "keep-off" | "linux"; label: string; recommended: boolean; detail?: string };

// The answers on a request over a limit, the same in the rent dialog and on a
// refused request's row: Rent it anyway (Recommended), Rent it and raise the
// limit to N, Do not rent. No free text.
export function limitChoices(hit: LimitHit): RentChoice[] {
  return [
    { id: "rent", label: "Rent it anyway", recommended: true, detail: "Your own request; the limit stays as it is for agents and the daemon." },
    { id: "raise", label: "Rent it and raise the limit to " + hit.raise_to, recommended: false, detail: limitName(hit.setting) + " becomes " + hit.raise_to + "." },
    { id: "keep-off", label: "Do not rent", recommended: false },
  ];
}

// The choices before an owner's rental (item 3) when no waiting job could run
// on the machine: Do not rent (Recommended), Rent it anyway, and - when the
// project's needs name an OS a rented Linux machine lacks - Let project jobs
// run on Linux, with its risk. Null when a waiting job fits, or none waits.
export function fitChoices(p: Pick<RentalPreview, "fit" | "os_needs" | "linux_risk">): RentChoice[] | null {
  if (p.fit.fits > 0 || p.fit.blocked.length === 0) return null;
  const out: RentChoice[] = [
    { id: "keep-off", label: "Do not rent", recommended: true },
    { id: "rent", label: "Rent it anyway", recommended: false, detail: "It sits idle and is released after 30 minutes unless a job it can run arrives." },
  ];
  if (p.os_needs.length) out.push({ id: "linux", label: "Let project jobs run on Linux", recommended: false, detail: "Risk: " + p.linux_risk + "." });
  return out;
}

// Why Let project jobs run on Linux is not offered (TASK-184 item d): the project's list file
// sets its needs, and the next read of that file would undo a change made here. "" otherwise.
export function needsFileNote(p: Pick<RentalPreview, "needs_file">, project: string): string {
  const file = (p.needs_file ?? "").trim();
  if (!file) return "";
  return project + "'s needs come from " + file + ". To let its jobs run on Linux, change needs: there.";
}

export function choiceLabel(c: RentChoice): string {
  return c.label + (c.recommended ? " (Recommended)" : "");
}

export function limitName(setting: string): string {
  return setting === "compute.max_vms" ? "Machines at once" : setting === "compute.max_hours_per_day" ? "Machine hours per day" : setting;
}

const NONE = /^(none|off|unlimited)$/i;

// The line beside a rental limit's field (item 2): 0 is explained, none is its own choice.
export function limitFieldHelp(value: string | null | undefined): string {
  const v = (value ?? "").trim();
  if (NONE.test(v)) return "No limit - agents and the daemon rent as they need.";
  if (v === "0") return "0 - Hive rents nothing. Your own requests still go through.";
  return "Agents and the daemon rent up to this; your own requests are never refused by it. 0 - Hive rents nothing.";
}

// The line under the Hours field: the range the hub takes, then the day's limit for agents as
// the caps say it (-1 none, 0 nothing) and the hours used today. The owner's own request passes
// the limit, so it is said, not enforced.
export function requestHoursHint(caps: { max_hours_per_day: number; hours_today: number } | null | undefined): string {
  const range = "1 to " + MAX_REQUEST_HOURS + " hours, then it stops.";
  if (!caps) return range;
  const max = caps.max_hours_per_day;
  const used = Math.max(0, caps.hours_today);
  if (max < 0) return range + " No daily limit for agents.";
  if (max === 0) return range + " Agents' daily limit is 0 - Hive rents nothing by itself; yours still goes through.";
  return range + " Agents' daily limit: " + max + (max === 1 ? " hour" : " hours") + ", " + used + " used today; yours may pass it.";
}

// Said after a change of a limit that leaves no rental possible for agents and
// the daemon (item 2); "" otherwise.
export function noRentalWarning(maxVms: string | null | undefined, maxHours: string | null | undefined): string {
  const z = (v: string | null | undefined) => (v ?? "").trim() === "0";
  if (z(maxVms) && z(maxHours)) return "Both limits are 0: Hive rents no machine by itself. Your own requests still go through.";
  if (z(maxVms)) return "Machines at once is 0: Hive rents no machine by itself, whatever the hours say. Your own requests still go through.";
  if (z(maxHours)) return "Machine hours per day is 0: Hive rents no machine by itself, whatever the machine count says. Your own requests still go through.";
  return "";
}

// The offer after a limit change, when requests were refused today: "" when none.
export function refileOffer(refused: number): string {
  if (refused <= 0) return "";
  return refused === 1 ? "1 request was not rented today because of a limit. Rent it now?" : refused + " requests were not rented today because of a limit. Rent them now?";
}

// One line of the refile offer (TASK-184 item e): which machine, for how long, who asked and
// for which project, so Rent them now is not a click on a count.
export function refileLine(r: { id: string; size: string; hours: number; requested_by: string; project: string }, whoOf: (a: string) => string, projectOf: (p: string) => string): string {
  return r.id + ": " + r.size + " for " + r.hours + " hour" + (r.hours === 1 ? "" : "s") + ", asked by " + whoOf(r.requested_by) + " for " + projectOf(r.project);
}

// What Rent them now did (TASK-184 item e): the requests filed, and any that failed by name.
export function refileResult(r: { filed: string[]; failed?: { id: string; error: string }[] }): { ok: string; failed: string } {
  const n = r.filed.length;
  const ok = n === 0 ? "" : n === 1 ? "Rented again as " + r.filed[0] + "." : "Rented again as " + r.filed.join(", ") + ".";
  const failed = (r.failed ?? []).map((f) => f.id + ": " + f.error).join("; ");
  return { ok, failed: failed ? "Not filed - " + failed : "" };
}

// How a settled request reads on the Machines page (item 4): one a limit refused is "Not
// rented" - its note says which limit and how much was used - never "Failed".
export function requestState(r: { status: string; note?: string | null; limit_hit?: LimitHit | null }): { badge: string; label?: string; lead: string; bad: boolean } {
  const note = (r.note ?? "").trim();
  if (r.limit_hit || /^Not rented: /.test(note)) return { badge: "waits", label: "Not rented", lead: "", bad: false };
  if (r.status === "failed") return { badge: "failed", lead: "Why it failed: ", bad: true };
  return { badge: r.status, lead: "", bad: false };
}

// ----- Past requests (TASK-204) ------------------------------------------
// `GET compute` carries only the requests that still matter, with `past_total` and
// `past_failed`; the settled ones come a page at a time, newest first, when the owner opens
// the fold: `compute?past=1&limit=N&before=<next_before>`.

export const PAST_PAGE = 20;

export function pastPath(before?: string | null, limit = PAST_PAGE): string {
  return "compute?past=1&limit=" + limit + (before ? "&before=" + encodeURIComponent(before) : "");
}

// The fold's hint before it is opened: "11,126 requests, 11,100 failed", or "None yet".
export function pastHint(total: number | undefined, failed: number | undefined): string {
  const n = total ?? 0;
  if (!n) return "None yet";
  const words = n.toLocaleString("en-US") + " request" + (n === 1 ? "" : "s");
  return failed ? words + ", " + failed.toLocaleString("en-US") + " failed" : words;
}

// The pages fetched so far as one list: newest first, each request once (a page fetched
// again after new requests settled can repeat a row an older page already holds).
export function pastRows<T extends { id: string }>(pages: { requests: T[] }[]): T[] {
  const seen = new Set<string>();
  const out: T[] = [];
  for (const p of pages)
    for (const r of p.requests)
      if (!seen.has(r.id)) {
        seen.add(r.id);
        out.push(r);
      }
  return out;
}

// "20 of 11,126 shown" under the list while there are more; nothing once all are shown.
export function pastShownLine(shown: number, total: number): string {
  if (!total || shown >= total) return "";
  return shown.toLocaleString("en-US") + " of " + total.toLocaleString("en-US") + " shown";
}
