// The live feed's words for the store's events: what an event's action reads
// as after the actor's name ("daemon found pull request #41 conflicts with
// main"), and the second line some events carry. Pure: no React and no
// runtime imports, so node --test can load it (the -state.ts pattern);
// components/hive/live-feed.tsx renders it. The few sentences that need the
// setting labels or the status words stay there.
import type { StoreEvent } from "./api";

// What a post of each kind reads as in a sentence: "aurora picked up a thread".
export const POSTED: Record<string, string> = {
  claim: "picked up a thread",
  handoff: "handed work over",
  finding: "posted a finding",
  question: "asked a question",
  answer: "answered a question",
  suggestion: "made a suggestion",
  opinion: "gave an opinion",
  vote: "voted",
  amendment: "proposed a rule change",
  result: "posted a result",
  notice: "posted a notice",
  proposal: "made a proposal",
};

// A task's new status as what the agent did: "started on a task".
export const MOVED: Record<string, string> = {
  needs_owner: "asked you about a task",
  review: "asked you about a task",
  in_progress: "started on a task",
  planned: "planned a task",
  done: "finished a task",
  cancelled: "cancelled a task",
  open: "reopened a task",
};

// The rest of the store's actions, as verbs. Unknown actions read as their
// own words ("thing.happened" reads "thing happened"). For the landing and
// review events "a pull request" becomes "pull request #41" and "main" the
// branch it targets when the event names them (see eventVerb).
export const VERB: Record<string, string> = {
  // hive-hub computer.rs: the owner's two buttons on the Computer use card.
  "computer.helper.setup": "set up the helper for computer use",
  "computer.permission.asked": "asked macOS for a permission for computer use",
  "compute.requested": "asked for an extra machine",
  "compute.approved": "approved an extra machine",
  "compute.denied": "turned down an extra machine",
  "compute.released": "released an extra machine",
  "job.add": "queued a job",
  "job.done": "finished a job",
  "job.failed": "stopped a job that failed",
  "job.cancelled": "cancelled a job",
  // hive-board jobs.rs and the runner's recover.rs: a job that ended badly
  // was tried again; the outcome picks the sentence (RECOVERED).
  "job.recover": "picked up a job that ended badly",
  // yield_lane.rs: a fleet run held so your own queued job gets its place.
  "job.yield": "paused a job to make room for yours",
  "message.sent": "sent a message",
  "record.created": "added a record",
  "record.updated": "updated a record",
  "record.revised": "updated a record",
  "executor.add": "added a machine",
  "executor.remove": "removed a machine",
  "executor.removed": "removed a machine",
  // dial.rs (ADR-070 step 2): a machine that dials in - its join code, its
  // join, each connect (or a refused one) and its key revoked.
  "hand.join_code": "issued a join code for a machine",
  "hand.join": "joined as a machine",
  "hand.connect": "connected a machine",
  "hand.connect_refused": "refused a machine's connection",
  "hand.revoke": "revoked a machine",
  "task.created": "created a task",
  "task.amended": "changed a task",
  "task.cancelled": "cancelled a task",
  "land.landed": "merged finished work",
  "land.batch": "merged several finished branches, checked as one",
  "land.batch-failed": "could not merge several finished branches as one",
  "land.pushed": "pushed merged work",
  "land.held": "held back a merge",
  "land.reverted": "saw merged work reverted",
  // delivery.rs: the finished work's pull request was opened, or updated
  // (LAND_PR picks the sentence from the event's detail).
  "land.pr": "opened a pull request",
  "land.pr-checks": "saw the checks fail on a pull request",
  "land.pr-rerun": "reran checks no GitHub runner took on a pull request",
  // restart.rs: a check GitHub never reruns, on a main that stands still.
  "land.pr-restarted": "pushed an empty commit onto a pull request so that its checks run again",
  "land.pr-restart-limit": "stopped restarting the checks of a pull request, its empty commits are used up",
  "land.pr-closed": "saw a pull request closed without being merged",
  "land.pr-conflict": "found a pull request conflicts with main and cannot merge",
  "land.pr-held": "held back a pull request until the work changes",
  "land.pr-refreshed": "brought a pull request up to date with main",
  "land.pr-rebuilt": "rebuilt a pull request without the commits of the one it built on, which was closed",
  "land.pr-unstacked": "moved a pull request onto main, off one that waits for your decision",
  "land.pr-kept-stacked": "kept a pull request on the one it builds on, which waits for your decision",
  "land.merge-broken": "found a task's finished work does not compile once merged and asked a worker to fix it",
  "land.rebase": "asked a worker to redo finished work that no longer fits on main",
  "land.merged": "saw a pull request merged",
  "land.evidence": "read which files a merged pull request changed",
  "land.missing": "found a finished job's branch missing, so it never arrived",
  "land.measured": "measured how a merged change affected the work after it",
  // land.rs: the steps of one landing that do not end in a merge, or speed it.
  "land.conflict": "could not merge finished work because it conflicts with main",
  "land.deferred": "put off merging finished work until it can be checked",
  // repeat_hold.rs: the same failure on the same input, held once (TASK-256).
  "repeat.held": "stopped retrying something that kept failing the same way, until what it depends on changes",
  "land.failed-verify": "did not merge finished work because its checks failed",
  "land.refused": "refused to merge finished work and kept its commits aside",
  "land.release-age": "checked how long ago the updated dependencies were published",
  "land.stale-lock": "cleared a leftover lock that blocked merging",
  "land.upstream-red": "merged finished work whose only failing checks fail on the forge too",
  "land.verify-memo": "reused an earlier passing check of the same files",
  // experiment.rs: what became of a measured experiment's branch.
  "land.dropped": "set aside an experiment's branch without merging it",
  "land.kept-waiting": "kept a measured experiment waiting to be merged",
  "land.unmeasured": "could not measure an experiment, so its branch waits in review",
  // forge.rs: keeping main in step with the forge.
  "land.fast-forward": "brought main up to date with the forge",
  "land.realigned": "lined main up with the forge again after its history was rewritten",
  "land.sync-skipped": "left main behind the forge because the checkout has unsaved changes",
  // sweep.rs, delivery/stale.rs, ui_evidence.rs.
  "land.swept": "removed a finished branch that was no longer needed",
  "land.stale": "asked you whether to keep a finished task's branch that never reached main",
  "land.stale-answered": "acted on your answer about a finished task's leftover branch",
  "land.report-asked": "asked a chat for the before-and-after report its change needs",
  // review.rs: the pull request review loop.
  "review.queued": "asked an agent to review a pull request",
  "review.changes": "asked for changes on a pull request",
  "review.merged": "merged a pull request after its review",
  "review.failed": "could not finish a pull request's review",
  "review.owner": "asked you to decide on a pull request",
  "review.merge-wait": "kept an approved pull request's merge waiting",
  "review.proof": "checked a pull request's proof off",
  "review.check": "ran the check of a pull request's head",
  "hook.failed": "had a check fail",
  "project.add": "added the project",
  "project.removed": "removed the project",
  "project.restored": "restored the project",
  "settings.set": "changed a setting",
  "memory.remembered": "kept a memory for later runs",
  "memory.forgotten": "forgot a memory",
  // hive-hub work.rs: the projects Work sessions are kept in.
  "work_project.added": "made a Work project",
  "work_project.updated": "changed a Work project",
  "work_project.removed": "removed a Work project",
  "work_project.moved": "moved a Work session to another project",
  "agent.cleanup": "cleaned up after a run",
  "agent.retire": "retired a worker after its run",
  "daemon.sweep": "ran the runner's cleanup",
  // stage_budget.rs: one step of the runner's pass ran past its time.
  "daemon.slow-stage": "took longer than planned on one step of its pass",
  // awake.rs: the computer slept; runs in flight lost that time.
  "daemon.slept": "noticed the computer was asleep",
  // The self-improvement loop (hive-evolve): a fixture is one measurement
  // the loop scores every experiment with.
  "evolution.archived": "recorded the result of an improvement experiment",
  "evolution.feedback": "asked an agent to reflect on a finished improvement experiment",
  "evolution.fixture.added": "added a measurement to the improvement loop",
  "evolution.fixture.derived": "added or adjusted measurements the improvement loop read off the project",
  "evolution.fixture.derive_failed": "could not read new measurements off the project for the improvement loop",
  "evolution.fixture.enabled": "switched a measurement of the improvement loop on or off",
  "evolution.fixture.rearmed": "raised the bar of a measurement the project had outgrown",
  "evolution.fixture.retired": "switched off a measurement that kept disagreeing with itself",
  "evolution.fixture.seeded": "gave the improvement loop its starter measurements",
  "evolution.fixture.seed_failed": "could not give the improvement loop its starter measurements",
  "evolution.flat.resumed": "let the improvement loop carry on, as its stalled question no longer holds",
  "evolution.flat.self_reviewed": "let the improvement loop carry on after a question went unanswered",
  "evolution.healed": "added measurements so the stalled improvement loop can tell changes apart",
  "evolution.records.seeded": "wrote the improvement loop\u2019s rules and evaluators for the project",
  "evolution.records.seed_failed": "could not write the improvement loop\u2019s rules and evaluators",
  "evolution.fleet.prepared": "prepared workspaces for an improvement experiment",
  "evolution.fleet.cleaned": "cleared away an improvement experiment\u2019s workspaces",
  // Schedules (hive-tasks schedules.rs): a repeating job, check or watch.
  "schedule.added": "added a schedule",
  "schedule.updated": "changed a schedule",
  "schedule.ended": "finished a schedule after its last run",
  "schedule.fired": "queued a job for a schedule",
  "schedule.ran": "ran a scheduled check",
  "schedule.run": "asked a schedule to run now",
  "schedule.red": "saw a scheduled check start failing",
  // Leads (hive-tasks leads.rs, hive-runner lead.rs): the agent that plans
  // a project's tasks into jobs.
  "lead.run": "asked a lead to plan now",
  "lead.seated": "gave a project a lead",
  "lead.seated_default": "gave a project a lead that every project gets",
  "lead.renamed": "moved a lead to its role\u2019s new name",
  "task.followup": "followed up on a task whose job failed or that its lead held",
  "task.lead": "handed a task to its lead to plan",
  "task.nudged": "moved a task\u2019s jobs up the queue because you asked about it",
  // Suggested work (hive-tasks suggestions.rs): a task an agent proposes
  // and another agent reviews.
  "suggestion.new": "suggested a task",
  "suggestion.review": "reviewed a suggested task",
  "suggestion.reviewing": "started reviewing a suggested task",
  "suggestion.unreviewed": "put a suggested task back for another review",
  "suggestion.withdrawn": "withdrew a suggested task",
  // Tool connections (hive-store mcp_servers.rs, hive-hub mcp.rs): an MCP
  // server the agents call. The event's `name` replaces "a tool connection"
  // (TOOL_OR_SKILL).
  "mcp.added": "added a tool connection",
  "mcp.updated": "changed a tool connection",
  "mcp.enabled": "switched on a tool connection",
  "mcp.disabled": "switched off a tool connection",
  "mcp.checked": "checked a tool connection",
  "mcp.signed_in": "signed in to a tool connection",
  "mcp.signed_out": "signed out of a tool connection",
  // Skills (hive-store skills.rs): instructions every worker reads before
  // the work they cover.
  "skill.added": "added a skill",
  "skill.updated": "changed a skill",
  "skill.enabled": "switched on a skill",
  "skill.disabled": "switched off a skill",
  // Issue trackers (hive tracker): the open issues of a Jira, GitHub, GitLab
  // or Azure DevOps filter, filed as tasks. The event's `name` replaces "an
  // issue tracker" (TRACKER). "Paused" is the console's word for disabled.
  "tracker.added": "added an issue tracker",
  "tracker.updated": "changed an issue tracker",
  "tracker.enabled": "resumed an issue tracker",
  "tracker.disabled": "paused an issue tracker",
  "tracker.removed": "removed an issue tracker",
  "tracker.synced": "read an issue tracker",
  "tracker.checked": "tested an issue tracker",
  // Records (hive-store records.rs, hive-records drafts, the runner's
  // auto_adopt.rs, hive-board projects.rs).
  "record.status": "changed a record\u2019s status",
  "record.draft": "drafted a change to a record for you to adopt",
  "record.auto_adopted": "adopted a drafted record change while you were away",
  "record.imported": "imported a record from the project\u2019s files",
  // Projects (hive-board projects.rs, hive-store forget.rs, hive-hub
  // lifecycle.rs).
  "project.moved": "moved the project to a new folder",
  "project.renamed": "renamed the project",
  "project.forgotten": "forgot the project and everything kept about it",
  "project.hook_failed": "could not finish setting up the project",
  // The hub's new-project route (`hive new`): Hive made the folder, started
  // git and wrote the first commit, where project.add takes a checkout that
  // was there.
  "project.started": "started the project from nothing",
  // Agents (hive-board agents.rs): the actor is the agent itself, except
  // for a prune, whose subject is the agent let go.
  "agent.join": "joined as a new agent",
  "agent.resume": "came back for another session",
  "agent.prune": "let go of an agent that had done nothing useful for a while",
  // hive-cred-setup setup.rs: the push credential (push.credential).
  "cred.set": "saved the credential Hive pushes with",
  "cred.clear": "removed the credential Hive pushes with",
  // hive-store vault.rs and hive-runner secrets.rs: the team secret vault
  // (ADR-070 rule 4). Names only; a value is never in an event.
  "secret.key": "created the team's vault key",
  "secret.set": "saved a secret in the team vault",
  "secret.removed": "removed a secret from the team vault",
  "secret.granted": "gave a job the vault secrets its project declares",
  "secret.refused": "kept vault secrets from a job",
  "secret.read": "opened a vault secret for a job",
  // hive-harness conversation.rs WAKE_ACTION/FINISH_ACTION: a message for a
  // conversation (`hive chat wake`), its pull request merged.
  "chat.wake": "woke a conversation with a message",
  "chat.finish": "finished a conversation whose pull request was merged",
  // hive-goals review.rs AMEND_ACTION: a decided goal proposal applied.
  "goal.amend": "set the project\u2019s goal from an accepted proposal",
  // hive-tally amend.rs: a voted amendment written into the rules.
  "constitution.amended": "changed the project\u2019s rules after a vote",
  // hive-hooks hooks.rs: a script or web address run on an event.
  "hook.added": "added a hook that runs when something happens",
  // hive-store store.rs: a setting Hive dropped is removed on upgrade.
  "setting.retired": "removed a setting Hive no longer uses",
  // The project's own Hive files (.hive/automations, .hive/hive.yaml,
  // skill folders) read off the default branch: hive-tasks manifest.rs and
  // the runner's manifest.rs.
  "manifest.synced": "applied the project\u2019s Hive files from its default branch",
  "manifest.problems": "found problems in the project\u2019s Hive files",
  "manifest.problems_cleared": "saw the problems in the project\u2019s Hive files fixed",
  // Store upgrades and upkeep (hive-store store.rs, records.rs, chat.rs,
  // archive.rs): written by Hive itself when a new version opens the store.
  "schema.records": "made room in the store for records after an upgrade",
  "schema.superseded": "set aside an old store table that an upgrade replaced",
  "schema.widened": "rebuilt a store table to take new kinds of entries after an upgrade",
  "store.archived": "moved old history to the archive file to keep the store small",
  // Record seeding and migration (hive-records bundle.rs and import.rs,
  // hive-evolve starter.rs).
  "records.framework.seeded": "added Hive\u2019s built-in records",
  "records.framework.seed_failed": "could not add Hive\u2019s built-in records for the project",
  "records.migrated": "imported the project\u2019s records from its repository",
  // hive-board remove.rs and the runner's pair.rs: a machine's projects or
  // address changed; hive-tasks messages.rs: an agent read its messages;
  // hive-board remove.rs: repeated board posts cleared out.
  "executor.update": "changed the settings of a machine",
  "message.read": "read its messages",
  "post.remove.duplicates": "removed repeated posts from the board",
};

// The tool connections and skills an event names: "added the skill
// pnpm-v11-overrides" rather than "added a skill".
const TOOL_OR_SKILL = /\ba (tool connection|skill)$/;
// The issue tracker an event names: "paused the issue tracker shop-jira".
const TRACKER = /\ban issue tracker$/;

// A count an event carries as a number or as the list it counted.
const count = (v: unknown): number => (typeof v === "number" && v > 0 ? Math.floor(v) : Array.isArray(v) ? v.length : 0);

// What one read of an issue tracker did (tracker.synced): "3 open issues
// match; 1 filed, 1 updated, 4 wait for room", or "" when the event carries
// no counts.
function trackerSyncDetail(o: Record<string, unknown>): string {
  if (o.ok === false) return str(o.note);
  const did: string[] = [];
  const say = (n: number, words: string) => {
    if (n) did.push(n + " " + words);
  };
  say(count(o.filed), "filed");
  say(count(o.updated), "updated");
  say(count(o.cancelled), "cancelled");
  say(count(o.noted), "noted on the task");
  const waiting = count(o.waiting);
  if (waiting) did.push(waiting + (waiting === 1 ? " waits for room" : " wait for room"));
  const hasMatches = typeof o.matches === "number";
  if (!hasMatches && !did.length) return "";
  const matches = hasMatches ? (o.matches as number) + (o.matches === 1 ? " open issue matches" : " open issues match") : "";
  return [matches, did.length ? did.join(", ") : matches ? "nothing new" : ""].filter(Boolean).join("; ");
}

// suggestion.review's statuses (suggestions.rs).
const REVIEWED: Record<string, string> = {
  accepted: "accepted a suggested task",
  declined: "declined a suggested task",
  owner: "asked you to decide on a suggested task",
};

// evolution.archived's outcomes (archive.rs ArchiveOutcome).
const ARCHIVED: Record<string, string> = {
  improved: "kept an improvement experiment that made things better",
  neutral: "recorded an improvement experiment that changed nothing measurable",
  discarded: "discarded an improvement experiment that made things worse",
};

// A schedule's state after a run: the bad and good states of a check
// (red/green) and of a watch (broken/ok).
const FAILING = new Set(["red", "broken"]);
const PASSING = new Set(["green", "ok"]);

// job.recover's outcomes (recover.rs, hive-board jobs.rs).
const RECOVERED: Record<string, string> = {
  retried: "tried a job again",
  replanned: "planned a job again from the start",
  requeued: "put a job back in the queue",
  held: "held a job back for you to look at",
};

// land.pr: one event for a new pull request and for each update of it.
function landPr(d: Record<string, unknown>): string {
  if (d.opened !== false) return VERB["land.pr"];
  if (str(d.restarted) && d.restarted === d.to) return "started the checks again on a pull request";
  if (d.refreshed === true) return "brought a pull request up to date with main";
  if (str(d.retargeted_from)) return "moved a pull request onto main";
  return "updated a pull request with new work";
}

export const rec = (d: unknown): Record<string, unknown> | null => (d && typeof d === "object" && !Array.isArray(d) ? (d as Record<string, unknown>) : null);
export const str = (v: unknown) => (typeof v === "string" ? v : "");
export const scalar = (v: unknown) => (typeof v === "string" || typeof v === "number" || typeof v === "boolean" ? String(v) : "");

// The author a post id ends with: "20260901T203300Z-cinder" -> "cinder".
const postAuthor = (id: string) => id.replace(/^\d{8}T\d{6}Z-?/, "");
const isMachine = (a: string) => a.startsWith("executor.") || a === "hand.join" || a === "hand.connect" || a === "hand.revoke";

// A duration in words, from milliseconds: "40 seconds", "3 minutes",
// "1 hour 5 minutes".
export function durationWords(ms: number): string {
  const unit = (n: number, word: string) => n + " " + word + (n === 1 ? "" : "s");
  const sec = Math.round(ms / 1000);
  if (sec < 1) return "under a second";
  if (sec < 60) return unit(sec, "second");
  const min = Math.round(sec / 60);
  if (min < 60) return unit(min, "minute");
  const h = Math.floor(min / 60);
  return unit(h, "hour") + (min % 60 ? " " + unit(min % 60, "minute") : "");
}

// ----- computer use (ADR-048, hive-harness computer.rs) ------------------------
//
// One `computer.action` event per screenshot, click, keystroke or refusal.
// detail: { action, app, app_name, x, y, button, key, text, text_len,
// allowed_by: approval | rule | on, outcome: ok | denied | refused, code,
// shot: { file, sha256, width, height } }, absent fields left out.

// Why the helper refused, by its code (docs/design/computer-use.md 3.1).
const REFUSED: Record<string, string> = {
  bad_request: "the request made no sense",
  unsupported: "this machine cannot do that",
  no_gui: "nobody is signed in at the screen",
  locked: "the screen is locked",
  not_granted_screen: "macOS has not granted Screen Recording",
  not_granted_accessibility: "macOS has not granted Accessibility",
  not_consented: "you have not allowed this session yet",
  consent_denied: "you did not allow this session",
  never_allowed: "that app is never allowed",
  app_not_allowed: "that app is not one you picked for the project",
  not_running: "the app is not open",
  no_screenshot: "it has to take a screenshot first",
  outside: "the spot is outside the windows of the apps you picked",
  covered: "another app\u2019s window is in the way",
  console: "that window is the Hive console",
  secure_input: "a password field has the keyboard",
  owner_active: "you were using the mouse or keyboard",
  failed: "the action failed",
  // Hive's own (hive-computer desktop.rs, hive-harness computer.rs).
  no_helper: "the helper is not set up",
  helper_gone: "the helper stopped answering",
  cancelled: "the turn was stopped",
  stopped: "Hive is stopped",
  switched_off: "you switched computer use off",
  denied_by_rule: "a deny rule of yours forbids it",
  blocked_by_hook: "one of your hooks blocked it",
};

/** A refusal code in words; an unknown code reads as itself, spaced out. */
export function refusalWords(code: string): string {
  const k = code.trim();
  return REFUSED[k] ?? (k ? k.replace(/_/g, " ") : "no reason was given");
}

// The app (or, for a screenshot, the apps) an action was about: its name,
// else its bundle id.
function computerApp(d: Record<string, unknown>): string {
  const many = Array.isArray(d.app_names) ? d.app_names.filter((n): n is string => typeof n === "string" && !!n.trim()) : [];
  return str(d.app_name).trim() || many.join(", ") || str(d.app).trim();
}

const chars = (n: number) => n + (n === 1 ? " character" : " characters");

// What an action reads as: done ("clicked in Safari") or to do ("click in Safari").
function computerDeed(d: Record<string, unknown>, done: boolean): string {
  const app = computerApp(d);
  const at = app ? " in " + app : "";
  switch (str(d.action)) {
    case "screenshot":
      return (done ? "took" : "take") + " a screenshot" + (app ? " of " + app : "");
    case "click":
      return (done ? "clicked" : "click") + at;
    case "scroll":
      return (done ? "scrolled" : "scroll") + at;
    case "type": {
      const n = typeof d.text_len === "number" ? d.text_len : str(d.text).length;
      return (done ? "typed" : "type") + (n > 0 ? " " + chars(n) : "") + (app ? " into " + app : "");
    }
    case "key":
      return (done ? "pressed" : "press") + " " + (str(d.key).trim() || "a key") + at;
    case "focus":
      return (done ? "brought " : "bring ") + (app || "an app") + " to the front";
    default:
      return (done ? "used" : "use") + " the computer" + at;
  }
}

function computerVerb(d: Record<string, unknown>): string {
  const outcome = str(d.outcome);
  if (outcome === "denied") return "was not allowed to " + computerDeed(d, false);
  if (outcome === "refused") return "was refused: " + refusalWords(str(d.code));
  return computerDeed(d, true);
}

const ALLOWED_BY: Record<string, string> = {
  approval: "You approved it",
  rule: "Allowed by your Always choice for the session",
  on: "Not asked: computer use is On",
};

// The second line of a computer.action: what was tried when it was refused,
// what was typed, the screenshot's file, and how the action was allowed.
function computerDetail(d: Record<string, unknown>): string {
  const outcome = str(d.outcome);
  if (outcome === "refused") return "It tried to " + computerDeed(d, false);
  if (outcome === "denied") {
    const code = str(d.code);
    if (code === "denied_by_rule") return "A deny rule of yours forbids it";
    return code === "blocked_by_hook" ? "One of your hooks blocked it" : "You said no";
  }
  const shot = rec(d.shot);
  const what = str(d.action) === "type" && str(d.text) ? "\u201c" + str(d.text) + "\u201d" : str(shot?.file);
  return [what, ALLOWED_BY[str(d.allowed_by)] ?? ""].filter(Boolean).join(" \u00b7 ");
}

/** Whether a computer.action was not done (denied by the owner or refused by the helper): the feed marks it. */
export function computerStopped(e: Pick<StoreEvent, "action" | "detail">): boolean {
  if (e.action !== "computer.action") return false;
  const outcome = str(rec(e.detail)?.outcome);
  return outcome === "denied" || outcome === "refused";
}

// Names a pull request and its target branch when the event carries them.
function namePr(sentence: string, d: Record<string, unknown> | null): string {
  let s = sentence;
  const n = d?.number;
  if (typeof n === "number" && n > 0) s = s.replace("a pull request", "pull request #" + n);
  const base = str(d?.base).trim();
  if (base && base !== "main") s = s.replace(/\bmain\b/, base);
  return s;
}

// What the event's action reads as after the actor's name, or "" when the
// sentence needs words this module does not hold (a setting's label, a
// task's status) - live-feed.tsx says those.
export function eventVerb(e: Pick<StoreEvent, "action" | "subject" | "detail">): string {
  const d = rec(e.detail);
  const a = e.action;
  if (a === "mention") return "was mentioned" + (str(d?.by) ? " by " + str(d?.by) : "");
  if (a === "computer.action") return d ? computerVerb(d) : "used the computer";
  // hive-board remove.rs: repeated posts cleared out, not a new post.
  if (a === "post.remove.duplicates") {
    const n = typeof d?.removed === "number" ? d.removed : 0;
    return n > 0 ? "removed " + n + " repeated post" + (n === 1 ? "" : "s") + " from the board" : VERB[a];
  }
  if (a === "post" || a.startsWith("post.")) {
    const kind = a.startsWith("post.") ? a.slice(5) : str(d?.kind);
    // A board-maintenance action (post.remove.*) that is not a post kind
    // reads from its own VERB entry, so a new cleanup event needs no case here.
    return POSTED[kind] ?? VERB[a] ?? "posted on the board";
  }
  if (a === "decide") {
    const answer = str(d?.answer);
    const who = postAuthor(e.subject || "");
    const what = who ? " to " + who + "\u2019s proposal" : "";
    return answer === "yes" ? "said yes" + what : answer === "no" ? "said no" + what : "answered" + (who ? " " + who + "\u2019s proposal" : "");
  }
  if (a === "message.sent") return "sent a message" + (str(d?.task_id) ? " about " + str(d?.task_id) : "");
  if (isMachine(a) && VERB[a] && e.subject) return VERB[a].replace(/a machine$/, "the machine " + e.subject);
  // The subject is the worker's name: "retired the worker cinder after its run".
  if (a === "agent.retire" && e.subject) return VERB[a].replace(/a worker/, "the worker " + e.subject);
  // hive-hub work.rs: a Work project is named; a session's move says which way it went.
  if (a === "work_project.added" || a === "work_project.updated" || a === "work_project.removed") {
    const name = str(d?.name).trim();
    return name ? VERB[a].replace(/a Work project$/, "the Work project \u201c" + name + "\u201d") : VERB[a];
  }
  if (a === "work_project.moved" && d) {
    if (!str(d.work_project)) return "took a Work session out of its project";
    if (!str(d.was)) return "put a Work session in a project";
  }
  // conversation.rs: a line a Work session kept by itself, not one somebody wrote down.
  if (a === "memory.remembered" && str(d?.from) === "learn") return "kept what a Work session learned";
  if (a === "project.renamed" && str(d?.from) && str(d?.to)) return "renamed the project from \u201c" + str(d?.from) + "\u201d to \u201c" + str(d?.to) + "\u201d";
  if ((a.startsWith("mcp.") || a.startsWith("skill.")) && VERB[a]) {
    const name = str(d?.name).trim();
    let said = name ? VERB[a].replace(TOOL_OR_SKILL, "the $1 " + name) : VERB[a];
    if (a === "mcp.checked" && typeof d?.ok === "boolean") said += d.ok ? ", which answered" : ", which did not answer";
    return said;
  }
  if (a.startsWith("tracker.") && VERB[a]) {
    const name = str(d?.name).trim();
    let said = name ? VERB[a].replace(TRACKER, "the issue tracker " + name) : VERB[a];
    if ((a === "tracker.checked" || a === "tracker.synced") && d?.ok === false) said += ", which did not answer";
    else if (a === "tracker.checked" && d?.ok === true) said += ", which answered";
    return said;
  }
  if (a === "job.recover") return RECOVERED[str(d?.outcome)] ?? VERB[a];
  if (a === "daemon.slept" && typeof d?.seconds === "number" && d.seconds > 0) return "noticed the computer was asleep for about " + durationWords(d.seconds * 1000);
  if (a === "land.pr") return namePr(d ? landPr(d) : VERB[a], d);
  // delivery.rs: a task's own branches conflict with each other, so one
  // worker merges them all (`join` true) instead of redoing the last one.
  if (a === "land.rebase" && d?.join === true) return "asked a worker to merge a task\u2019s finished pieces that clash with each other";
  if (a === "land.measured" && d?.regressed === true) return "measured a merged change and found the work after it got slower";
  // forge.rs: {"branch": the default branch, "ok": false with a "why"}.
  if (a === "land.fast-forward" || a === "land.sync-skipped" || a === "land.realigned") {
    const said = d?.ok === false && a === "land.fast-forward" ? "could not bring main up to date with the forge" : VERB[a];
    const branch = str(d?.branch).trim();
    return branch && branch !== "main" ? said.replace(/\bmain\b/, branch) : said;
  }
  if (a === "suggestion.review") return REVIEWED[str(d?.status)] ?? VERB[a];
  if (a === "evolution.archived") return ARCHIVED[str(d?.outcome)] ?? VERB[a];
  if (a === "evolution.fixture.enabled" && typeof d?.enabled === "boolean") return (d.enabled ? "switched on" : "switched off") + " a measurement of the improvement loop";
  if (a === "schedule.ran" && FAILING.has(str(d?.state))) return "ran a scheduled check, which failed";
  if (a === "schedule.ran" && PASSING.has(str(d?.state))) return "ran a scheduled check, which passed";
  if (a === "schedule.red" && str(d?.kind) === "watch") return "saw a watched script stop working";
  if (a === "goal.amend" && d?.applied === false) return "could not set the project\u2019s goal from an accepted proposal";
  if (a === "manifest.synced" && names(d?.problems).length) return VERB[a] + ", some with problems";
  if (VERB[a]) return a.startsWith("land.") || a.startsWith("review.") ? namePr(VERB[a], d) : VERB[a];
  return a
    .replace(/[._-]+/g, " ")
    .replace(/\bdaemon\b/g, "runner")
    .replace(/\bexecutor\b/g, "machine")
    .trim();
}

// What a review said of the checks of a brief's proof, as the verdict
// command prints it (hive-runner review_proof.rs `said`): "2 of 3 checks
// met, 1 to see after the merge". "" when the event carries no checks.
export function proofSaid(v: unknown): string {
  const states = (Array.isArray(v) ? v : []).map((i) => (i && typeof i === "object" ? String((i as { state?: unknown }).state ?? "open") : "open"));
  if (!states.length) return "";
  const count = (s: string) => states.filter((x) => x === s).length;
  const parts = [count("met") + " of " + states.length + (states.length === 1 ? " check" : " checks") + " met"];
  for (const [state, words] of [
    ["not_met", "not met"],
    ["later", "to see after the merge"],
    ["open", "not named"],
  ] as const) {
    if (count(state)) parts.push(count(state) + " " + words);
  }
  return parts.join(", ");
}

const names = (v: unknown): string[] => (Array.isArray(v) ? v.filter((f): f is string => typeof f === "string" && f.trim() !== "") : []);
const firstFive = (items: string[]) => items.slice(0, 5).join(", ") + (items.length > 5 ? " +" + (items.length - 5) + " more" : "");

// The second line an event's own fields make, or "" to let the feed fall
// back to the detail's summary, title, note or text.
export function eventDetailText(e: Pick<StoreEvent, "action" | "detail">): string {
  const o = rec(e.detail);
  if (!o) return "";
  const a = e.action;
  if (a === "computer.action") return computerDetail(o);
  // A red base names the checks main itself fails (the runner's `failures`),
  // not its 1500-char verify tail.
  if (a === "land.base-red") {
    const failures = names(o.failures);
    if (failures.length) return (str(o.note) ? str(o.note) + ": " : "") + firstFive(failures);
  }
  // stage_budget.rs: {"stage", "ms", "budget_ms", "ran", "skipped"}.
  if (a === "daemon.slow-stage" && (str(o.stage) || typeof o.ms === "number")) {
    const stage = str(o.stage) || "A step";
    let line = stage.charAt(0).toUpperCase() + stage.slice(1);
    if (typeof o.ms === "number") line += " took " + durationWords(o.ms);
    if (typeof o.budget_ms === "number" && o.budget_ms > 0) line += (typeof o.ms === "number" ? ", over its budget of " : " ran over its budget of ") + durationWords(o.budget_ms);
    const skipped = names(o.skipped);
    if (skipped.length) line += "; " + firstFive(skipped) + " wait" + (skipped.length === 1 ? "s" : "") + " for the next pass";
    return line;
  }
  if (a === "land.pr-checks") {
    const checks = names(o.checks);
    if (checks.length) return "Failing: " + firstFive(checks);
  }
  if (a === "land.pr-rerun") {
    const refused = Array.isArray(o.refused) ? o.refused : [];
    const first = refused[0] && typeof refused[0] === "object" ? str((refused[0] as Record<string, unknown>).why) : "";
    if (first) return "GitHub refused the rerun: " + first;
    const checks = names(o.checks);
    if (checks.length) return "Rerun: " + firstFive(checks);
  }
  if (a === "land.pr-restarted" || a === "land.pr-restart-limit") {
    const checks = names(o.checks);
    const nth = a === "land.pr-restarted" ? o.nth : o.pushed;
    const count = typeof nth === "number" && typeof o.limit === "number" ? nth + " of " + o.limit + " empty commits" : "";
    const said = [checks.length ? "No GitHub runner took " + firstFive(checks) : "", count].filter(Boolean).join("; ");
    if (said) return said;
  }
  if (a === "land.pr-conflict" || a === "land.rebase") {
    const files = names(o.files);
    if (files.length) return "Both changed " + firstFive(files);
  }
  if (a === "land.merge-broken") {
    const errors = names(o.errors);
    if (errors.length) return "First error: " + errors[0];
  }
  // land.rs: the checks a refused merge failed, not its verify tail.
  if (a === "land.failed-verify" || a === "land.upstream-red") {
    const failures = names(o.failures);
    if (failures.length) return "Failing: " + firstFive(failures);
  }
  // The pick on a leftover branch: what became of it, with the saved files.
  if (a === "land.stale-answered" && str(o.why)) {
    const said: Record<string, string> = { deleted: "Deleted", gone: "Already gone", refused: "Not deleted", kept: "Kept" };
    const outcome = said[str(o.outcome)];
    return outcome ? outcome + ": " + str(o.why) : str(o.why);
  }
  if ((a === "land.refused" || a === "land.swept" || a === "land.fast-forward" || a === "land.sync-skipped") && str(o.why)) return str(o.why);
  if (a === "review.failed" && str(o.error)) return str(o.error);
  if (a === "review.merge-wait" && str(o.note)) return str(o.note);
  if (a === "review.proof") return proofSaid(o.proof);
  if (a === "review.check" && str(o.note)) return str(o.note);
  if (a === "project.hook_failed" && str(o.error)) return str(o.error);
  if (a === "project.moved" && str(o.to)) return "Now in " + str(o.to);
  // One read of an issue tracker says what it found and what it did.
  if (a === "tracker.synced") return trackerSyncDetail(o);
  // A changed tool connection or skill names what changed.
  if ((a === "mcp.updated" || a === "skill.updated") && names(o.changed).length) return "Changed: " + firstFive(names(o.changed));
  if (a === "work_project.updated" && names(o.changed).length) return "Changed: " + firstFive(names(o.changed).map((c) => (c === "note" ? "what it is about" : c)));
  // Removing a Work project never removes a session: say where they went, and what went with it.
  if (a === "work_project.removed") {
    const sessions = typeof o.sessions === "number" ? o.sessions : 0;
    const memories = typeof o.memories === "number" ? o.memories : 0;
    const parts = [];
    if (sessions > 0) parts.push((sessions === 1 ? "Its session stays" : "Its " + sessions + " sessions stay") + ", in no project");
    if (memories > 0) parts.push(memories + (memories === 1 ? " memory" : " memories") + " of the project removed");
    return parts.join("; ");
  }
  if (a === "project.forgotten" && typeof o.total === "number") return o.total + " stored row" + (o.total === 1 ? "" : "s") + " removed";
  if (a === "goal.amend" && o.applied === false && str(o.why)) return str(o.why);
  if (a === "manifest.synced" || a === "manifest.problems") {
    const problems = names(o.problems);
    if (problems.length) return firstFive(problems);
  }
  return "";
}
