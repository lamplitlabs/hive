import assert from "node:assert/strict";
import { test } from "node:test";
import { healthLines, openTaskRows, pageLines, parseRemote, projectHealth, recentFailures, repoChip, topThreads } from "./project-state.ts";

test("parseRemote reads ssh and https remotes into a host and a path", () => {
  assert.deepEqual(parseRemote("git@github.com:owner/demo-app.git"), { host: "github", path: "owner/demo-app", web: "https://github.com/owner/demo-app" });
  assert.deepEqual(parseRemote("https://github.com/owner/demo-app"), { host: "github", path: "owner/demo-app", web: "https://github.com/owner/demo-app" });
  assert.deepEqual(parseRemote("https://gitlab.com/group/sub/app.git"), { host: "gitlab", path: "group/sub/app", web: "https://gitlab.com/group/sub/app" });
  assert.equal(parseRemote("ssh://git@git.example.com/team/app.git").host, "git");
  assert.equal(parseRemote("https://git.example.com/team/app.git").web, "https://git.example.com/team/app");
  assert.deepEqual(parseRemote(""), { host: "local", path: "", web: "" });
  assert.deepEqual(parseRemote(undefined), { host: "local", path: "", web: "" });
});

test("a forge is its own host or a name under it, never a host that only ends in the same letters", () => {
  assert.equal(parseRemote("https://www.github.com/owner/app").host, "github");
  assert.equal(parseRemote("git@ssh.gitlab.com:group/app.git").host, "gitlab");
  assert.deepEqual(parseRemote("git@bitbucket.org:team/app.git"), { host: "bitbucket", path: "team/app", web: "https://bitbucket.org/team/app" });
  assert.equal(parseRemote("https://GitHub.com/owner/app").host, "github", "host names are case-blind");
  // Somebody else's host: a plain git remote, with no link built as if it were the forge.
  assert.deepEqual(parseRemote("git@notgithub.com:owner/app.git"), { host: "git", path: "owner/app", web: "" });
  assert.deepEqual(parseRemote("https://evilgitlab.com/owner/app.git"), { host: "git", path: "owner/app", web: "https://evilgitlab.com/owner/app" });
  assert.equal(parseRemote("https://mybitbucket.org/team/app").host, "git");
  assert.equal(parseRemote("https://github.com.example.net/owner/app").host, "git");
});

test("repoChip prefers the remote and falls back to the folder", () => {
  assert.deepEqual(repoChip({ remote: "git@github.com:owner/demo-app.git", repo: "/home/owner/src/demo-app", branch: "main" }), { host: "github", name: "owner/demo-app", branch: "main", href: "https://github.com/owner/demo-app" });
  assert.deepEqual(repoChip({ remote: "", repo: "/home/owner/src/demo-app/", repo_name: "", branch: "main" }), { host: "local", name: "demo-app", branch: "main", href: "" });
  // Before the project info arrives the org card still names the branch.
  assert.deepEqual(repoChip(undefined, { path: "/home/owner/src/demo-app", branch: "feature/x" }), { host: "local", name: "demo-app", branch: "feature/x", href: "" });
  assert.equal(repoChip(null, null), null);
  assert.equal(repoChip({ remote: "", repo: "", branch: "" }), null);
});

test("projectHealth folds the project's state into one badge, worst first", () => {
  const ok = { present: true, missing: false, error: "", stop_present: false, board_present: true, claims_active: 0 };
  assert.equal(projectHealth({ ...ok, present: false }).kind, "missing");
  assert.equal(projectHealth({ ...ok, error: "boom" }).status, "lost");
  assert.equal(projectHealth({ ...ok, board_present: false }).kind, "no-board");
  assert.equal(projectHealth({ ...ok, stop_present: true }).kind, "stopped");
  assert.deepEqual(projectHealth(ok, { failed: 2, forYou: 3 }), { kind: "failing", status: "failed", label: "2 jobs failed today" });
  assert.equal(projectHealth(ok, { failed: 1 }).label, "1 job failed today");
  assert.equal(projectHealth(ok, { failed: 20 }).label, "20+ jobs failed today", "a full page means there may be more");
  assert.deepEqual(projectHealth(ok, { forYou: 1 }), { kind: "waits", status: "waiting", label: "1 thing waits for you" });
  assert.equal(projectHealth(ok, { forYou: 3 }).label, "3 things wait for you");
  assert.deepEqual(projectHealth({ ...ok, claims_active: 2 }), { kind: "working", status: "running", label: "Agents are working" });
  assert.equal(projectHealth(ok, { step: "add test cases" }).label, "Next step: add test cases");
  assert.deepEqual(projectHealth(ok), { kind: "quiet", status: "ok", label: "All quiet" });
});

test("recentFailures counts only the jobs that failed in the last day", () => {
  const now = Date.parse("2026-11-07T12:00:00Z");
  const jobs = [{ finished_at: "2026-11-07T09:00:00Z" }, { finished_at: "2026-11-06T13:00:00Z" }, { finished_at: "2026-11-06T11:00:00Z" }, { finished_at: "2026-09-01T00:00:00Z" }, { finished_at: "" }, {}];
  assert.equal(recentFailures(jobs, now), 2, "old failures (hundreds on a long-lived project) don't turn the badge red");
  assert.equal(recentFailures(null, now), 0);
});

test("topThreads puts threads with open asks first, then the latest, capped", () => {
  const rows = [
    { key: "a", last: "2026-09-07T01:00:00Z", open_questions: 0 },
    { key: "b", last: "2026-09-07T03:00:00Z", open_questions: 0 },
    { key: "c", last: "2026-09-06T01:00:00Z", open_questions: 1 },
    { key: "d", last: "2026-09-07T02:00:00Z", open_handoffs: 1 },
  ];
  assert.deepEqual(topThreads(rows).map((r) => r.key), ["d", "c", "b", "a"]);
  assert.deepEqual(topThreads(rows, 2).map((r) => r.key), ["d", "c"]);
});

test("healthLines say the three things in plain words", () => {
  assert.deepEqual(healthLines({ branch: "main", lastLanded: "2 days ago", machines: 2, delivered: 14 }), { repository: "On main, last merge 2 days ago", machines: "Runs on 2 machines", delivered: "14 merges with code" });
  assert.deepEqual(healthLines({ branch: "", lastLanded: null, machines: 0, needsWords: true, delivered: 0 }), { repository: "Branch unknown, nothing merged yet", machines: "No machine fits its needs", delivered: "No work merged yet" });
  assert.deepEqual(healthLines({ branch: "main", machines: null, delivered: "…" }), { repository: "On main, nothing merged yet", machines: "Machines: checking", delivered: "Merged work: counting" });
  assert.equal(healthLines({ machines: 1, delivered: 1 }).machines, "Runs on 1 machine");
  assert.equal(healthLines({ machines: 0, delivered: 1 }).machines, "No machine runs it");
  assert.equal(healthLines({ delivered: 1 }).delivered, "1 merge with code");
  assert.equal(healthLines({ delivered: "—" }).delivered, "Merged work: not counted yet");
});

test("openTaskRows lists what is being worked on first, newest first, without finished tasks", () => {
  const tasks = [
    { id: "T1", status: "planned", updated_at: "2026-12-01T10:00:00Z" },
    { id: "T2", status: "done", updated_at: "2026-12-07T10:00:00Z" },
    { id: "T3", status: "in_progress", updated_at: "2026-11-20T10:00:00Z" },
    { id: "T4", status: "open", updated_at: "2026-12-05T10:00:00Z" },
    { id: "T5", status: "review", updated_at: "2026-11-01T10:00:00Z" },
    { id: "T6", status: "cancelled", updated_at: "2026-12-06T10:00:00Z" },
    { id: "T7", status: "in_progress", updated_at: "2026-12-02T10:00:00Z" },
  ];
  assert.deepEqual(openTaskRows(tasks).map((t) => t.id), ["T7", "T3", "T5", "T4", "T1"]);
  assert.deepEqual(openTaskRows(tasks, 2).map((t) => t.id), ["T7", "T3"]);
  assert.deepEqual(openTaskRows([]), []);
  assert.equal(tasks[0].id, "T1", "the list it was given keeps its order");
});

test("pageLines say what changes on each page of a project", () => {
  const quiet = pageLines({});
  assert.deepEqual(quiet, { work: {}, board: {}, team: {}, evolution: {}, rules: {}, history: {} }, "nothing known: every row keeps its fixed line");
  const busy = pageLines({ openTasks: 4, openThreads: 2, machines: 3, lastMerge: "2 hours ago", loop: "on", evolution: true });
  assert.deepEqual(busy.work, { count: 4 });
  assert.deepEqual(busy.board, { count: 2 });
  assert.deepEqual(busy.team, {}, "machines that fit are not news");
  assert.deepEqual(busy.evolution, { state: "On" });
  assert.deepEqual(busy.history, { note: "Last merge 2 hours ago" });
  assert.deepEqual(pageLines({ openTasks: 0, openThreads: 0 }).work, {}, "no chip for a zero");
  assert.deepEqual(pageLines({ loop: "off", evolution: true }).evolution, { state: "Off" });
  assert.deepEqual(pageLines({ loop: "on", evolution: false }).evolution, { state: "Not set up" });
  assert.deepEqual(pageLines({ loop: "on", evolution: true, stopped: true }).evolution, { state: "Stopped", warn: true }, "a stop wins over on");
  assert.deepEqual(pageLines({ machines: 0 }).team, { note: "No machine runs it", warn: true });
  assert.deepEqual(pageLines({ machines: 0, needsWords: true }).team, { note: "No machine fits its needs", warn: true });
  assert.deepEqual(pageLines({ machines: null }).team, {}, "unknown is not a warning");
});
