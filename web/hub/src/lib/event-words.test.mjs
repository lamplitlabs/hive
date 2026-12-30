import assert from "node:assert/strict";
import { test } from "node:test";
import { VERB, computerStopped, durationWords, eventDetailText, eventVerb, proofSaid, refusalWords } from "./event-words.ts";

// The landing, review and runner events the Rust crates write (delivery.rs,
// land.rs, landing_outcome.rs, review.rs, stage_budget.rs, awake.rs,
// hive-board jobs.rs, yield_lane.rs). Each must read as a sentence, not as
// its raw words.
const ADDED = [
  "land.pr",
  "land.pr-checks",
  "land.pr-rerun",
  "land.pr-restarted",
  "land.pr-restart-limit",
  "land.pr-closed",
  "land.pr-conflict",
  "land.pr-held",
  "land.pr-refreshed",
  "land.pr-rebuilt",
  "land.pr-unstacked",
  "land.pr-kept-stacked",
  "land.rebase",
  "land.merge-broken",
  "land.merged",
  "land.evidence",
  "land.missing",
  "land.measured",
  "land.conflict",
  "land.deferred",
  "land.dropped",
  "land.failed-verify",
  "land.fast-forward",
  "land.kept-waiting",
  "land.realigned",
  "land.refused",
  "land.release-age",
  "land.report-asked",
  "land.stale",
  "land.stale-answered",
  "land.stale-lock",
  "land.swept",
  "land.sync-skipped",
  "land.unmeasured",
  "land.upstream-red",
  "land.verify-memo",
  "review.queued",
  "review.changes",
  "review.merged",
  "review.failed",
  "review.owner",
  "review.check",
  "review.proof",
  "daemon.slow-stage",
  "daemon.slept",
  "job.recover",
  "job.yield",
  "repeat.held",
];

const raw = (a) => a.replace(/[._-]+/g, " ").replace(/\bdaemon\b/g, "runner").trim();

test("every landing, review and runner event has a plain-words sentence", () => {
  for (const action of ADDED) {
    assert.ok(VERB[action], action + " has a VERB entry");
    for (const detail of [null, {}, { project: "demo-app", number: 41, base: "main" }]) {
      const said = eventVerb({ action, subject: "demo-app", detail });
      assert.ok(said.length > 0, action + " says something");
      assert.notEqual(said, raw(action), action + " is not its raw words");
      assert.doesNotMatch(said, /\b(lease|tier|executor|daemon|pr)\b/i, action + " uses no jargon: " + said);
    }
  }
});

test("keeping main in step with the forge names the branch and says when it could not", () => {
  assert.equal(eventVerb({ action: "land.fast-forward", subject: "demo-app", detail: { branch: "main", ok: true } }), "brought main up to date with the forge");
  assert.equal(eventVerb({ action: "land.fast-forward", subject: "demo-app", detail: { branch: "develop", ok: false, why: "diverged" } }), "could not bring develop up to date with the forge");
  assert.equal(eventVerb({ action: "land.sync-skipped", subject: "demo-app", detail: { branch: "trunk" } }), "left trunk behind the forge because the checkout has unsaved changes");
  assert.equal(eventVerb({ action: "land.realigned", subject: "demo-app", detail: null }), VERB["land.realigned"]);
  assert.equal(eventDetailText({ action: "land.fast-forward", detail: { ok: false, why: "diverged" } }), "diverged");
});

test("a refused or failed landing says why in its detail line", () => {
  assert.equal(eventDetailText({ action: "land.failed-verify", detail: { failures: ["a", "b"], tail: "long" } }), "Failing: a, b");
  assert.equal(eventDetailText({ action: "land.upstream-red", detail: { failures: ["c"] } }), "Failing: c");
  assert.equal(eventDetailText({ action: "land.refused", detail: { why: "touches a hard-stop path" } }), "touches a hard-stop path");
  assert.equal(eventDetailText({ action: "land.swept", detail: { why: "every commit is on main" } }), "every commit is on main");
  assert.equal(
    eventDetailText({ action: "land.stale-answered", detail: { outcome: "deleted", why: "its commits are saved in /h/patches/p/b.patch" } }),
    "Deleted: its commits are saved in /h/patches/p/b.patch",
  );
  assert.equal(eventDetailText({ action: "land.stale-answered", detail: { outcome: "refused", why: "it moved" } }), "Not deleted: it moved");
});

test("a pull request event names the pull request and its branch", () => {
  assert.equal(eventVerb({ action: "land.pr-conflict", subject: "demo-app", detail: {} }), "found a pull request conflicts with main and cannot merge");
  assert.equal(
    eventVerb({ action: "land.pr-conflict", subject: "demo-app", detail: { number: 41, base: "main" } }),
    "found pull request #41 conflicts with main and cannot merge",
  );
  assert.equal(
    eventVerb({ action: "land.pr-refreshed", subject: "demo-app", detail: { number: 7, base: "develop" } }),
    "brought pull request #7 up to date with develop",
  );
  assert.equal(
    eventVerb({ action: "land.pr-restarted", subject: "demo-app", detail: { number: 41, base: "main" } }),
    "pushed an empty commit onto pull request #41 so that its checks run again",
  );
  assert.equal(eventVerb({ action: "review.owner", subject: "demo-app", detail: { number: 9 } }), "asked you to decide on pull request #9");
  assert.equal(eventVerb({ action: "review.changes", subject: "demo-app", detail: { number: 9 } }), "asked for changes on pull request #9");
});

test("land.pr says whether it opened, refreshed or moved the pull request", () => {
  const at = (d) => eventVerb({ action: "land.pr", subject: "demo-app", detail: { number: 5, base: "main", ...d } });
  assert.equal(at({ opened: true }), "opened pull request #5");
  assert.equal(at({ opened: false, refreshed: true }), "brought pull request #5 up to date with main");
  assert.equal(at({ opened: false, refreshed: false, to: "b2", restarted: "b2" }), "started the checks again on pull request #5");
  // A later push copies the field; it names another commit then.
  assert.equal(at({ opened: false, to: "c3", restarted: "b2" }), "updated pull request #5 with new work");
  assert.equal(at({ opened: false, retargeted_from: "hive/task/TASK-1" }), "moved pull request #5 onto main");
  assert.equal(at({ opened: false }), "updated pull request #5 with new work");
});

test("a join of a task's clashing branches reads apart from a redo", () => {
  assert.equal(eventVerb({ action: "land.rebase", subject: "demo-app", detail: { files: ["a.rs"] } }), VERB["land.rebase"]);
  assert.equal(
    eventVerb({ action: "land.rebase", subject: "demo-app", detail: { files: ["a.rs"], join: true } }),
    "asked a worker to merge a task\u2019s finished pieces that clash with each other",
  );
  assert.equal(eventDetailText({ action: "land.rebase", detail: { files: ["a.rs"], join: true } }), "Both changed a.rs");
});

test("job.recover reads by its outcome; the runner's sleep says how long", () => {
  const recover = (outcome) => eventVerb({ action: "job.recover", subject: "job-1", detail: { outcome } });
  assert.equal(recover("retried"), "tried a job again");
  assert.equal(recover("replanned"), "planned a job again from the start");
  assert.equal(recover("requeued"), "put a job back in the queue");
  assert.equal(recover("held"), "held a job back for you to look at");
  assert.equal(recover("something-new"), VERB["job.recover"]);
  assert.equal(eventVerb({ action: "daemon.slept", subject: "", detail: { seconds: 2700 } }), "noticed the computer was asleep for about 45 minutes");
});

test("a slow stage shows its stage and how long it took on the second line", () => {
  const line = eventDetailText({ action: "daemon.slow-stage", detail: { stage: "delivery", ms: 184000, budget_ms: 120000, ran: 2, skipped: ["demo-lib"] } });
  assert.equal(line, "Delivery took 3 minutes, over its budget of 2 minutes; demo-lib waits for the next pass");
  assert.equal(eventDetailText({ action: "daemon.slow-stage", detail: { stage: "sweep", ms: 45000 } }), "Sweep took 45 seconds");
  assert.equal(eventDetailText({ action: "daemon.slow-stage", detail: {} }), "");
});

test("other events keep their own second lines", () => {
  assert.equal(eventDetailText({ action: "land.base-red", detail: { note: "main is red", failures: ["a", "b"] } }), "main is red: a, b");
  assert.equal(eventDetailText({ action: "land.pr-checks", detail: { checks: ["test (ubuntu)", "lint"] } }), "Failing: test (ubuntu), lint");
  assert.equal(eventDetailText({ action: "land.pr-rerun", detail: { checks: ["Analyze (swift)"], runs: [49758062916] } }), "Rerun: Analyze (swift)");
  assert.equal(
    eventDetailText({ action: "land.pr-rerun", detail: { checks: ["Analyze (swift)"], runs: [], refused: [{ run: 1, why: "HTTP 403" }] } }),
    "GitHub refused the rerun: HTTP 403",
  );
  assert.equal(
    eventDetailText({ action: "land.pr-restarted", detail: { checks: ["Analyze (swift)"], nth: 1, limit: 2 } }),
    "No GitHub runner took Analyze (swift); 1 of 2 empty commits",
  );
  assert.equal(
    eventDetailText({ action: "land.pr-restart-limit", detail: { checks: ["Analyze (swift)"], pushed: 2, limit: 2 } }),
    "No GitHub runner took Analyze (swift); 2 of 2 empty commits",
  );
  assert.equal(eventDetailText({ action: "land.pr-conflict", detail: { files: ["src/a.ts"] } }), "Both changed src/a.ts");
  assert.equal(eventDetailText({ action: "review.failed", detail: { error: "gh: not found" } }), "gh: not found");
  assert.equal(eventDetailText({ action: "job.done", detail: { summary: "x" } }), "");
});

test("an unknown action still reads as its own words", () => {
  assert.equal(eventVerb({ action: "thing.happened", subject: "", detail: null }), "thing happened");
  assert.equal(eventVerb({ action: "daemon.new-stage", subject: "", detail: {} }), "runner new stage");
  assert.equal(eventVerb({ action: "executor.rebooted", subject: "", detail: {} }), "machine rebooted");
});

test("the earlier sentences still read the same", () => {
  assert.equal(eventVerb({ action: "post.claim", subject: "", detail: {} }), "picked up a thread");
  assert.equal(eventVerb({ action: "decide", subject: "20260901T203300Z-cinder", detail: { answer: "yes" } }), "said yes to cinder\u2019s proposal");
  assert.equal(eventVerb({ action: "executor.add", subject: "mac-mini", detail: {} }), "added the machine mac-mini");
  assert.equal(eventVerb({ action: "hand.revoke", subject: "studio-mac", detail: {} }), "revoked the machine studio-mac");
  assert.equal(eventVerb({ action: "hand.connect", subject: "studio-mac", detail: {} }), "connected the machine studio-mac");
  assert.equal(eventVerb({ action: "hand.join_code", subject: "", detail: {} }), "issued a join code for a machine");
  assert.equal(eventVerb({ action: "agent.retire", subject: "cinder", detail: {} }), "retired the worker cinder after its run");
  assert.equal(eventVerb({ action: "land.landed", subject: "", detail: {} }), "merged finished work");
});

test("durations read in words", () => {
  assert.equal(durationWords(400), "under a second");
  assert.equal(durationWords(1000), "1 second");
  assert.equal(durationWords(90 * 60 * 1000), "1 hour 30 minutes");
  assert.equal(durationWords(2 * 3600 * 1000), "2 hours");
});

// The self-improvement loop, schedule, lead and suggested-work events
// (hive-evolve archive.rs, feedback.rs, fixtures.rs, derive.rs, starter.rs,
// heal.rs, fleet.rs; hive-records seed.rs; hive-tasks schedules.rs,
// leads.rs, tasks.rs, suggestions.rs; hive-runner lead.rs, recover.rs).
const LOOP = [
  "evolution.archived",
  "evolution.feedback",
  "evolution.fixture.added",
  "evolution.fixture.derived",
  "evolution.fixture.derive_failed",
  "evolution.fixture.enabled",
  "evolution.fixture.rearmed",
  "evolution.fixture.retired",
  "evolution.fixture.seeded",
  "evolution.fixture.seed_failed",
  "evolution.flat.resumed",
  "evolution.flat.self_reviewed",
  "evolution.healed",
  "evolution.records.seeded",
  "evolution.records.seed_failed",
  "evolution.fleet.prepared",
  "evolution.fleet.cleaned",
  "schedule.added",
  "schedule.updated",
  "schedule.ended",
  "schedule.fired",
  "schedule.ran",
  "schedule.run",
  "schedule.red",
  "lead.run",
  "lead.seated",
  "lead.seated_default",
  "lead.renamed",
  "task.followup",
  "task.lead",
  "task.nudged",
  "suggestion.new",
  "suggestion.review",
  "suggestion.reviewing",
  "suggestion.unreviewed",
  "suggestion.withdrawn",
];

test("every loop, schedule, lead and suggestion event has a plain-words sentence", () => {
  for (const action of LOOP) {
    assert.ok(VERB[action], action + " has a VERB entry");
    for (const detail of [null, {}, { project: "demo-app", state: "red", status: "accepted", outcome: "improved", enabled: true }]) {
      const said = eventVerb({ action, subject: "demo-app", detail });
      assert.ok(said.length > 0, action + " says something");
      assert.notEqual(said, raw(action), action + " is not its raw words");
      assert.doesNotMatch(said, /\b(fixture|evolution|evolve|archive|seed|derive|rearm|flat|lease|tier|executor|daemon|pr)\b/i, action + " uses no jargon: " + said);
    }
  }
});

test("loop events read their outcome", () => {
  assert.equal(eventVerb({ action: "evolution.fixture.added", subject: "x", detail: {} }), "added a measurement to the improvement loop");
  assert.equal(
    eventVerb({ action: "evolution.archived", subject: "a", detail: { outcome: "discarded" } }),
    "discarded an improvement experiment that made things worse",
  );
  assert.equal(eventVerb({ action: "evolution.archived", subject: "a", detail: { outcome: "new" } }), VERB["evolution.archived"]);
  assert.equal(eventVerb({ action: "evolution.fixture.enabled", subject: "x", detail: { enabled: false } }), "switched off a measurement of the improvement loop");
  assert.equal(eventVerb({ action: "evolution.fixture.enabled", subject: "x", detail: { enabled: true } }), "switched on a measurement of the improvement loop");
});

test("schedule and suggestion events say how they went", () => {
  assert.equal(eventVerb({ action: "schedule.ran", subject: "S", detail: { state: "red" } }), "ran a scheduled check, which failed");
  assert.equal(eventVerb({ action: "schedule.ran", subject: "S", detail: { state: "ok" } }), "ran a scheduled check, which passed");
  assert.equal(eventVerb({ action: "schedule.ran", subject: "S", detail: {} }), "ran a scheduled check");
  assert.equal(eventVerb({ action: "schedule.red", subject: "S", detail: { kind: "watch" } }), "saw a watched script stop working");
  assert.equal(eventVerb({ action: "schedule.red", subject: "S", detail: { kind: "check" } }), "saw a scheduled check start failing");
  assert.equal(eventVerb({ action: "suggestion.review", subject: "SUG-1", detail: { status: "declined" } }), "declined a suggested task");
  assert.equal(eventVerb({ action: "suggestion.review", subject: "SUG-1", detail: { status: "owner" } }), "asked you to decide on a suggested task");
  assert.equal(eventVerb({ action: "suggestion.review", subject: "SUG-1", detail: {} }), "reviewed a suggested task");
});

// The tool connection, skill, record, project and agent events the Rust
// crates write (hive-store mcp_servers.rs, skills.rs, records.rs, forget.rs;
// hive-hub mcp.rs, lifecycle.rs; hive-board projects.rs, agents.rs; the
// runner's auto_adopt.rs; hive-records drafts).
const SETUP = [
  "mcp.added",
  "mcp.updated",
  "mcp.enabled",
  "mcp.disabled",
  "mcp.checked",
  "mcp.signed_in",
  "mcp.signed_out",
  "skill.added",
  "skill.updated",
  "skill.enabled",
  "skill.disabled",
  "record.status",
  "record.draft",
  "record.auto_adopted",
  "record.imported",
  "project.moved",
  "project.renamed",
  "project.forgotten",
  "project.hook_failed",
  "project.started",
  "agent.join",
  "agent.resume",
  "agent.prune",
];

test("every tool connection, skill, record, project and agent event has a plain-words sentence", () => {
  for (const action of SETUP) {
    assert.ok(VERB[action], action + " has a VERB entry");
    for (const detail of [null, {}, "Accepted", { project: "demo-app", name: "github", ok: false, from: "a", to: "b", changed: ["body"] }]) {
      const said = eventVerb({ action, subject: "MCP-001", detail });
      assert.ok(said.length > 0, action + " says something");
      assert.notEqual(said, raw(action), action + " is not its raw words");
      assert.doesNotMatch(said, /\b(mcp|hook|prune|auto_adopted|signed_in|signed_out)\b/i, action + " uses no jargon: " + said);
      }
    }
  });

// Credential, conversation, goal, rules, hook, setting and Hive-file events
// (hive-cred-setup setup.rs, hive-harness conversation.rs, hive-goals
// review.rs, hive-tally amend.rs, hive-hooks hooks.rs, hive-store store.rs,
// hive-tasks and hive-runner manifest.rs).
const OWNER = [
  "cred.set",
  "cred.clear",
  "secret.key",
  "secret.set",
  "secret.removed",
  "secret.granted",
  "secret.refused",
  "secret.read",
  "chat.wake",
  "chat.finish",
  "goal.amend",
  "constitution.amended",
  "hook.added",
  "setting.retired",
  "manifest.synced",
  "manifest.problems",
  "manifest.problems_cleared",
];

test("every credential, goal, rules and Hive-file event has a plain-words sentence", () => {
  for (const action of OWNER) {
    assert.ok(VERB[action], action + " has a VERB entry");
    for (const detail of [null, {}, { project: "demo-app", applied: true, problems: [] }]) {
      const said = eventVerb({ action, subject: "demo-app", detail });
      assert.ok(said.length > 0, action + " says something");
      assert.notEqual(said, raw(action), action + " is not its raw words");
      assert.doesNotMatch(said, /\b(cred|manifest|constitution|amend(ed)?|retired|synced|problems_cleared)\b/i, action + " uses no jargon: " + said);
    }
  }
});

test("tool connection and skill events name what they changed", () => {
  assert.equal(eventVerb({ action: "mcp.added", subject: "MCP-003", detail: { name: "github" } }), "added the tool connection github");
  assert.equal(eventVerb({ action: "mcp.added", subject: "MCP-003", detail: {} }), "added a tool connection");
  assert.equal(eventVerb({ action: "mcp.signed_out", subject: "MCP-003", detail: { name: "clerk" } }), "signed out of the tool connection clerk");
  assert.equal(eventVerb({ action: "mcp.checked", subject: "MCP-003", detail: { name: "github", ok: true } }), "checked the tool connection github, which answered");
  assert.equal(eventVerb({ action: "mcp.checked", subject: "MCP-003", detail: { name: "github", ok: false } }), "checked the tool connection github, which did not answer");
  assert.equal(eventVerb({ action: "skill.disabled", subject: "SKILL-2", detail: { name: "flake-triager" } }), "switched off the skill flake-triager");
  assert.equal(eventDetailText({ action: "skill.updated", detail: { name: "x", changed: ["description", "body"] } }), "Changed: description, body");
  assert.equal(eventDetailText({ action: "mcp.updated", detail: { name: "x", changed: [] } }), "");
});

// The issue tracker events (hive tracker): the detail carries name, project,
// kind; tracker.synced also ok, matches, filed, updated, cancelled, noted, waiting.
const TRACKER_EVENTS = ["tracker.added", "tracker.updated", "tracker.enabled", "tracker.disabled", "tracker.removed", "tracker.synced", "tracker.checked"];

test("every issue tracker event has a plain-words sentence that names the tracker", () => {
  for (const action of TRACKER_EVENTS) {
    assert.ok(VERB[action], action + " has a VERB entry");
    for (const detail of [null, {}, { name: "shop-jira", project: "demo-app", kind: "jira-cloud", ok: true, matches: 3, filed: 1 }]) {
      const said = eventVerb({ action, subject: "TRK-001", detail });
      assert.notEqual(said, raw(action), action + " is not its raw words");
      assert.doesNotMatch(said, /\b(sync|synced|enabled|disabled|connector|integration)\b/i, action + " uses the console's words: " + said);
      if (detail?.name) assert.match(said, /the issue tracker shop-jira/, action + " names the tracker: " + said);
      else assert.match(said, /an issue tracker/, action + " without a name: " + said);
    }
  }
  assert.equal(eventVerb({ action: "tracker.added", subject: "TRK-001", detail: { name: "shop-jira", project: "demo-app", kind: "jira-cloud" } }), "added the issue tracker shop-jira");
  assert.equal(eventVerb({ action: "tracker.disabled", subject: "TRK-001", detail: { name: "shop-jira" } }), "paused the issue tracker shop-jira");
  assert.equal(eventVerb({ action: "tracker.enabled", subject: "TRK-001", detail: { name: "shop-jira" } }), "resumed the issue tracker shop-jira");
  assert.equal(eventVerb({ action: "tracker.checked", subject: "TRK-001", detail: { name: "shop-jira", ok: true } }), "tested the issue tracker shop-jira, which answered");
  assert.equal(eventVerb({ action: "tracker.checked", subject: "TRK-001", detail: { name: "shop-jira", ok: false } }), "tested the issue tracker shop-jira, which did not answer");
  assert.equal(eventVerb({ action: "tracker.synced", subject: "TRK-001", detail: { name: "shop-jira", ok: true } }), "read the issue tracker shop-jira");
  assert.equal(eventVerb({ action: "tracker.synced", subject: "TRK-003", detail: { name: "ops-jira", ok: false } }), "read the issue tracker ops-jira, which did not answer");
});

test("a read of an issue tracker says what it found and what it did", () => {
  const synced = (detail) => eventDetailText({ action: "tracker.synced", detail: { name: "shop-jira", project: "demo-app", kind: "jira-cloud", ...detail } });
  assert.equal(synced({ ok: true, matches: 12, filed: 2, updated: 1, cancelled: 0, noted: 0, waiting: 4 }), "12 open issues match; 2 filed, 1 updated, 4 wait for room");
  assert.equal(synced({ ok: true, matches: 1, filed: 0, updated: 0, cancelled: 1, noted: 1, waiting: 1 }), "1 open issue matches; 1 cancelled, 1 noted on the task, 1 waits for room");
  assert.equal(synced({ ok: true, matches: 3, filed: 0, updated: 0, cancelled: 0, noted: 0, waiting: 0 }), "3 open issues match; nothing new");
  // The counts may travel as the lists they count.
  assert.equal(synced({ ok: true, matches: 2, filed: [{ task_id: "TASK-031" }], updated: ["TASK-014"], cancelled: [], noted: [], waiting: 0 }), "2 open issues match; 1 filed, 1 updated");
  assert.equal(synced({ ok: false, note: "Jira answered 401: the API token is wrong" }), "Jira answered 401: the API token is wrong");
  assert.equal(synced({ ok: false }), "");
  assert.equal(synced({}), "", "no counts, nothing said");
  assert.equal(eventDetailText({ action: "tracker.added", detail: { name: "shop-jira" } }), "");
});

test("project and record events say what happened to them", () => {
  assert.equal(eventVerb({ action: "project.renamed", subject: "demo-app", detail: { from: "Demo", to: "Demo App" } }), "renamed the project from \u201cDemo\u201d to \u201cDemo App\u201d");
  assert.equal(eventVerb({ action: "project.renamed", subject: "demo-app", detail: {} }), "renamed the project");
  assert.equal(eventDetailText({ action: "project.moved", detail: { from: "/old", to: "/new" } }), "Now in /new");
  assert.equal(eventDetailText({ action: "project.hook_failed", detail: { error: "no starter records" } }), "no starter records");
  assert.equal(eventDetailText({ action: "project.forgotten", detail: { total: 1 } }), "1 stored row removed");
  assert.equal(eventDetailText({ action: "project.forgotten", detail: { total: 42 } }), "42 stored rows removed");
  assert.equal(eventVerb({ action: "record.auto_adopted", subject: "ADR-001", detail: {} }), "adopted a drafted record change while you were away");
  assert.equal(eventVerb({ action: "agent.join", subject: "cinder", detail: {} }), "joined as a new agent");
});

test("goal and Hive-file events say how they went", () => {
  assert.equal(eventVerb({ action: "goal.amend", subject: "demo-app", detail: { applied: true } }), "set the project\u2019s goal from an accepted proposal");
  assert.equal(eventVerb({ action: "goal.amend", subject: "demo-app", detail: { applied: false, why: "too long" } }), "could not set the project\u2019s goal from an accepted proposal");
  assert.equal(eventDetailText({ action: "goal.amend", detail: { applied: false, why: "too long" } }), "too long");
  assert.equal(eventDetailText({ action: "goal.amend", detail: { applied: true } }), "");
  assert.equal(eventVerb({ action: "manifest.synced", subject: "demo-app", detail: { problems: [] } }), "applied the project\u2019s Hive files from its default branch");
  assert.equal(
    eventVerb({ action: "manifest.synced", subject: "demo-app", detail: { problems: ["nightly: unknown kind"] } }),
    "applied the project\u2019s Hive files from its default branch, some with problems",
  );
  assert.equal(eventDetailText({ action: "manifest.problems", detail: { problems: ["a: bad", "b: bad"] } }), "a: bad, b: bad");
  assert.equal(eventDetailText({ action: "manifest.problems_cleared", detail: { problems: [] } }), "");
});

// Store upgrade, record seeding, archive, machine, message and board-cleanup
// events (hive-store store.rs, records.rs, chat.rs, archive.rs,
// hive-records bundle.rs and import.rs, hive-evolve starter.rs,
// hive-board remove.rs, hive-runner pair.rs, hive-tasks messages.rs).
const UPKEEP = [
  "schema.records",
  "schema.superseded",
  "schema.widened",
  "store.archived",
  "records.framework.seeded",
  "records.framework.seed_failed",
  "records.migrated",
  "executor.update",
  "message.read",
  "post.remove.duplicates",
];

test("every store upgrade, record seeding and upkeep event has a plain-words sentence", () => {
  for (const action of UPKEEP) {
    assert.ok(VERB[action], action + " has a VERB entry");
    for (const detail of [null, {}, { project: "demo-app", rows: 3, written: 2, count: 1 }]) {
      const said = eventVerb({ action, subject: "demo-app", detail });
      assert.ok(said.length > 0, action + " says something");
      assert.notEqual(said, raw(action), action + " is not its raw words");
      assert.doesNotMatch(
        said,
        /\b(schema|framework|seeded|seed_failed|migrated|superseded|widened|archived|executor|duplicates)\b/i,
        action + " uses no jargon: " + said,
      );
    }
  }
});

test("a machine update names the machine", () => {
  assert.equal(eventVerb({ action: "executor.update", subject: "studio", detail: {} }), "changed the settings of the machine studio");
  assert.equal(eventVerb({ action: "store.archived", subject: "archive", detail: {} }), "moved old history to the archive file to keep the store small");
});

test("clearing repeated posts is not read as a new post", () => {
  assert.equal(eventVerb({ action: "post.remove.duplicates", subject: "x", detail: {} }), "removed repeated posts from the board");
  assert.equal(eventVerb({ action: "post.remove.duplicates", subject: "x", detail: { removed: 1 } }), "removed 1 repeated post from the board");
  assert.equal(eventVerb({ action: "post.remove.duplicates", subject: "x", detail: { removed: 3 } }), "removed 3 repeated posts from the board");
});

// computer.action (ADR-048, docs/design/computer-use.md 5.2): one event per
// screenshot, click, keystroke or refusal of the computer tool.
const computer = (detail) => ({ action: "computer.action", subject: "chat-20261018T095000-c0de42", detail: { project: "demo-app", conversation: "chat-20261018T095000-c0de42", ...detail } });

test("a computer action reads as what the agent did, and where", () => {
  const verb = (detail) => eventVerb(computer({ outcome: "ok", allowed_by: "approval", ...detail }));
  assert.equal(verb({ action: "screenshot", app_name: "Safari, Notes" }), "took a screenshot of Safari, Notes");
  assert.equal(verb({ action: "screenshot", app_names: ["Safari", "Notes"] }), "took a screenshot of Safari, Notes");
  assert.equal(verb({ action: "screenshot" }), "took a screenshot");
  assert.equal(verb({ action: "click", app: "com.apple.Safari", app_name: "Safari", x: 412, y: 233, button: "left" }), "clicked in Safari");
  assert.equal(verb({ action: "type", app: "com.apple.Safari", app_name: "Safari", text: "robin@example.test", text_len: 18 }), "typed 18 characters into Safari");
  assert.equal(verb({ action: "type", app_name: "Safari", text_len: 1 }), "typed 1 character into Safari");
  // Without a length the (cut, redacted) text's own length stands in.
  assert.equal(verb({ action: "type", app_name: "Safari", text: "hello" }), "typed 5 characters into Safari");
  assert.equal(verb({ action: "key", app_name: "Safari", key: "cmd+l" }), "pressed cmd+l in Safari");
  assert.equal(verb({ action: "scroll", app_name: "Safari", x: 412, y: 233 }), "scrolled in Safari");
  assert.equal(verb({ action: "focus", app_name: "Safari" }), "brought Safari to the front");
  // The bundle id stands in for a name the event does not carry.
  assert.equal(verb({ action: "click", app: "com.apple.Safari" }), "clicked in com.apple.Safari");
  assert.equal(verb({ action: "drag", app_name: "Safari" }), "used the computer in Safari");
  assert.equal(eventVerb({ action: "computer.action", subject: "", detail: null }), "used the computer");
});

test("a denied or refused computer action says so", () => {
  const verb = (detail) => eventVerb(computer(detail));
  assert.equal(verb({ action: "click", app_name: "Safari", outcome: "denied" }), "was not allowed to click in Safari");
  assert.equal(verb({ action: "type", app_name: "Safari", text_len: 18, outcome: "denied" }), "was not allowed to type 18 characters into Safari");
  assert.equal(verb({ action: "screenshot", app_name: "Safari", outcome: "denied" }), "was not allowed to take a screenshot of Safari");
  assert.equal(verb({ action: "key", app_name: "Safari", key: "cmd+l", outcome: "denied" }), "was not allowed to press cmd+l in Safari");
  assert.equal(verb({ action: "click", app_name: "Safari", outcome: "refused", code: "outside" }), "was refused: the spot is outside the windows of the apps you picked");
  assert.equal(verb({ action: "type", app_name: "Safari", outcome: "refused", code: "secure_input" }), "was refused: a password field has the keyboard");
  assert.equal(verb({ action: "click", app_name: "Safari", outcome: "refused", code: "covered" }), "was refused: another app\u2019s window is in the way");
  assert.equal(verb({ action: "click", outcome: "refused", code: "some_new_code" }), "was refused: some new code");
  assert.equal(verb({ action: "click", outcome: "refused" }), "was refused: no reason was given");
  assert.equal(computerStopped(computer({ action: "click", outcome: "refused", code: "outside" })), true);
  assert.equal(computerStopped(computer({ action: "click", outcome: "denied" })), true);
  assert.equal(computerStopped(computer({ action: "click", outcome: "ok" })), false);
  assert.equal(computerStopped({ action: "job.done", detail: { outcome: "refused" } }), false);
});

test("every refusal code of the helper has words", () => {
  const codes = ["bad_request", "unsupported", "no_gui", "locked", "not_granted_screen", "not_granted_accessibility", "not_consented", "consent_denied", "never_allowed", "app_not_allowed", "not_running", "no_screenshot", "outside", "covered", "console", "secure_input", "owner_active", "failed",
    // The ones Hive adds beside the helper's.
    "no_helper", "helper_gone", "cancelled", "stopped", "switched_off", "denied_by_rule", "blocked_by_hook"];
  for (const code of codes) {
    const words = refusalWords(code);
    assert.ok(words.length > 8 && !words.includes("_"), code + ": " + words);
    assert.notEqual(words, code.replace(/_/g, " "), code + " has no words of its own");
  }
});

test("the owner's two buttons on the card read as sentences", () => {
  assert.equal(eventVerb({ action: "computer.helper.setup", subject: "", detail: { ok: true } }), "set up the helper for computer use");
  assert.equal(eventVerb({ action: "computer.permission.asked", subject: "screen", detail: { what: "screen", ok: true } }), "asked macOS for a permission for computer use");
});

test("a computer action's second line says how it was allowed", () => {
  const detail = (d) => eventDetailText(computer(d));
  assert.equal(detail({ action: "type", app_name: "Notes", outcome: "denied", code: "denied_by_rule" }), "A deny rule of yours forbids it");
  assert.equal(detail({ action: "key", app_name: "Safari", outcome: "denied", code: "blocked_by_hook" }), "One of your hooks blocked it");
  assert.equal(detail({ action: "click", app_name: "Safari", outcome: "denied" }), "You said no");
  assert.equal(detail({ action: "screenshot", app_name: "Safari", outcome: "ok", allowed_by: "approval", shot: { file: "shot-0003.jpg", sha256: "ab", width: 1280, height: 800 } }), "shot-0003.jpg \u00b7 You approved it");
  assert.equal(detail({ action: "type", app_name: "Safari", text: "robin@example.test", text_len: 18, outcome: "ok", allowed_by: "rule" }), "\u201crobin@example.test\u201d \u00b7 Allowed by your Always choice for the session");
  assert.equal(detail({ action: "click", app_name: "Safari", outcome: "ok", allowed_by: "on" }), "Not asked: computer use is On");
  assert.equal(detail({ action: "click", app_name: "Safari", outcome: "ok" }), "");
  assert.equal(detail({ action: "click", app_name: "Safari", outcome: "refused", code: "outside" }), "It tried to click in Safari");
  assert.equal(detail({ action: "click", app_name: "Safari", outcome: "denied" }), "You said no");
});

test("a review's proof reads as one line, as the verdict command prints it", () => {
  const item = (n, state) => ({ n, text: "check " + n, state });
  assert.equal(eventVerb({ action: "review.proof", subject: "proj", detail: {} }), "checked a pull request's proof off");
  assert.equal(proofSaid([item(1, "met"), item(2, "met"), item(3, "later")]), "2 of 3 checks met, 1 to see after the merge");
  assert.equal(proofSaid([item(1, "met"), item(2, "not_met"), item(3, "open")]), "1 of 3 checks met, 1 not met, 1 not named");
  assert.equal(proofSaid([item(1, "met")]), "1 of 1 check met");
  // An item without a state is one the verdict did not name.
  assert.equal(proofSaid([{ n: 1, text: "a test" }]), "0 of 1 check met, 1 not named");
  assert.equal(proofSaid([]), "");
  assert.equal(proofSaid(undefined), "");
  assert.equal(eventDetailText({ action: "review.proof", detail: { number: 7, verdict: "merge", proof: [item(1, "met"), item(2, "later")] } }), "1 of 2 checks met, 1 to see after the merge");
});

// hive-hub work.rs writes these four; conversation.rs writes memory.remembered
// with from: learn when a Work session keeps a line by itself.
test("a Work project's events name the project and say what became of its sessions", () => {
  const verb = (action, detail, subject = "WP-001") => eventVerb({ action, subject, detail });
  assert.equal(verb("work_project.added", { name: "Tax return 2026", folder: "", changed: ["name", "note"], from: "hub" }), "made the Work project \u201cTax return 2026\u201d");
  assert.equal(verb("work_project.updated", { name: "Tax return 2026", changed: ["note"] }), "changed the Work project \u201cTax return 2026\u201d");
  assert.equal(verb("work_project.removed", { name: "Tax return 2026", sessions: 3, memories: 4 }), "removed the Work project \u201cTax return 2026\u201d");
  for (const action of ["work_project.added", "work_project.updated", "work_project.removed", "work_project.moved"]) {
    for (const detail of [null, {}]) {
      const said = verb(action, detail);
      assert.ok(VERB[action], action + " has a VERB entry");
      assert.notEqual(said, action.replace(/[._-]+/g, " "), action + " is not its raw words");
      assert.doesNotMatch(said, /work_project|WP-/, action + " shows no id: " + said);
    }
  }
  assert.equal(verb("work_project.moved", { work_project: "WP-002", was: "WP-001", sessions: 1 }, "chat-1"), "moved a Work session to another project");
  assert.equal(verb("work_project.moved", { work_project: "WP-002", was: "", sessions: 1 }, "chat-1"), "put a Work session in a project");
  assert.equal(verb("work_project.moved", { work_project: "", was: "WP-001", sessions: 1 }, "chat-1"), "took a Work session out of its project");

  assert.equal(eventDetailText({ action: "work_project.updated", detail: { name: "x", changed: ["name", "note"] } }), "Changed: name, what it is about");
  assert.equal(eventDetailText({ action: "work_project.added", detail: { name: "x", changed: ["name"] } }), "");
  assert.equal(eventDetailText({ action: "work_project.removed", detail: { name: "x", sessions: 3, memories: 4 } }), "Its 3 sessions stay, in no project; 4 memories of the project removed");
  assert.equal(eventDetailText({ action: "work_project.removed", detail: { name: "x", sessions: 1, memories: 1 } }), "Its session stays, in no project; 1 memory of the project removed");
  assert.equal(eventDetailText({ action: "work_project.removed", detail: { name: "x", sessions: 0, memories: 0 } }), "");
});

test("a line a Work session kept by itself is told apart from one somebody wrote down", () => {
  assert.equal(eventVerb({ action: "memory.remembered", subject: "work", detail: { scope: "work", count: 1, from: "learn" } }), "kept what a Work session learned");
  assert.equal(eventVerb({ action: "memory.remembered", subject: "work", detail: { scope: "work", from: "hub" } }), "kept a memory for later runs");
});
