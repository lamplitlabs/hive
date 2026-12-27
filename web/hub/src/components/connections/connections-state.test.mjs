import assert from "node:assert/strict";
import { test } from "node:test";
import { skillRepoPath } from "../../lib/api.ts";
import {
  connectionState,
  dedupeSuggestions,
  servesProjects,
  signInExpired,
  skillAudience,
  skillFile,
  skillFileNote,
  skillFrom,
  skillKeptBy,
  skillKeptByTitle,
  skillReach,
  skillServesTitle,
  skillUpdatedLead,
  skillUseText,
  skillsInView,
  skillsViewNote,
  toolCount,
  toolCountText,
  unconnectedSuggestions,
} from "./connections-state.ts";

test("connectionState: Connected = done, Needs sign-in = waits, Off = paused, Failed, unchecked", () => {
  assert.deepEqual(connectionState({ status: "enabled", auth: "none", last_check_at: "2026-11-01T00:00:00Z", last_check_ok: true, last_check_note: "github 1.2: 3 tools: a, b, c" }), { kind: "connected", status: "connected", label: "Connected", detail: "github 1.2: 3 tools: a, b, c" });
  assert.equal(connectionState({ status: "disabled", auth: "none", last_check_ok: true }).label, "Off");
  assert.equal(connectionState({ status: "disabled", auth: "none", last_check_ok: true }).status, "neutral");
  assert.equal(connectionState({ status: "enabled", auth: "oauth", sign_in: { signed_in: false, note: "run hive mcp login" } }).label, "Needs sign-in");
  assert.equal(connectionState({ status: "enabled", auth: "oauth", sign_in: { signed_in: false } }).status, "waiting");
  assert.equal(connectionState({ status: "enabled", auth: "oauth", last_check_at: "x", last_check_ok: false, last_check_note: "401 unauthorized: run `hive mcp login`" }).kind, "sign_in");
  assert.equal(connectionState({ status: "enabled", auth: "bearer", last_check_at: "x", last_check_ok: false, last_check_note: "connection refused\nmore" }).label, "Failed");
  assert.equal(connectionState({ status: "enabled", auth: "bearer", last_check_at: "x", last_check_ok: false, last_check_note: "connection refused\nmore" }).detail, "connection refused");
  assert.equal(connectionState({ status: "enabled", auth: "none" }).label, "Not checked yet");
  assert.equal(connectionState({ status: "enabled", auth: "none" }).status, "pending");
});

const expiredSignIn = { signed_in: false, note: "sign-in expired", state: "expired", expired_at: "2026-11-02T04:00:00Z", why: "The provider did not renew the sign-in." };

test("an expired sign-in beats an old check that passed", () => {
  const s = { status: "enabled", auth: "oauth", last_check_at: "2026-11-01T00:00:00Z", last_check_ok: true, last_check_note: "stripe 1.0: 4 tools: a, b, c, d", sign_in: expiredSignIn };
  assert.deepEqual(connectionState(s), { kind: "sign_in", status: "waiting", label: "Sign-in expired", detail: "The provider did not renew the sign-in." });
  assert.equal(signInExpired(s), true);
  // The state decides, whatever signed_in says, and a hub that gives no reason shows none.
  assert.deepEqual(connectionState({ ...s, sign_in: { signed_in: true, state: "expired" } }), { kind: "sign_in", status: "waiting", label: "Sign-in expired", detail: "" });
  assert.equal(connectionState({ ...s, last_check_ok: false, last_check_note: "401 unauthorized" }).label, "Sign-in expired");
});

test("Off beats an expired sign-in, and only a tool one signs in to can expire", () => {
  assert.equal(connectionState({ status: "disabled", auth: "oauth", last_check_ok: true, sign_in: expiredSignIn }).label, "Off");
  assert.equal(signInExpired({ auth: "bearer", sign_in: expiredSignIn }), false);
  assert.equal(signInExpired({ auth: "oauth" }), false);
  assert.equal(signInExpired({ auth: "oauth", sign_in: null }), false);
});

test("an older hub's sign-in without a state reads as it always did", () => {
  const s = { status: "enabled", auth: "oauth", last_check_at: "x", last_check_ok: true, last_check_note: "x: 2 tools: a, b" };
  assert.equal(connectionState({ ...s, sign_in: { signed_in: true, note: "signed in" } }).label, "Connected");
  assert.equal(connectionState({ ...s, sign_in: { signed_in: false, note: "not signed in" } }).label, "Needs sign-in");
  assert.equal(signInExpired({ ...s, sign_in: { signed_in: false, note: "not signed in" } }), false);
});

test("a check that failed on the network is Failed, never expired", () => {
  const s = { status: "enabled", auth: "oauth", last_check_at: "x", last_check_ok: false, last_check_note: "connection refused" };
  assert.equal(connectionState({ ...s, sign_in: { signed_in: true, note: "", state: "ok", expired_at: "", why: "" } }).label, "Failed");
  assert.equal(connectionState({ ...s, sign_in: { signed_in: false, note: "", state: "none", expired_at: "", why: "" } }).label, "Needs sign-in");
});

test("toolCount reads the check note", () => {
  assert.equal(toolCount("github 1.2: 12 tools: a, b"), 12);
  assert.equal(toolCount("x: 1 tool: a"), 1);
  assert.equal(toolCount("tools: a, b, c"), 3);
  assert.equal(toolCount(""), null);
  assert.equal(toolCount("connection refused"), null);
  assert.equal(toolCountText("x: 1 tool: a"), "1 tool");
  assert.equal(toolCountText("github 1.2: 12 tools: a, b"), "12 tools");
  assert.equal(toolCountText(null), "");
});

test("servesProjects: empty or * is every project", () => {
  assert.deepEqual(servesProjects(""), []);
  assert.deepEqual(servesProjects("*"), []);
  assert.deepEqual(servesProjects("demo-app"), ["demo-app"]);
  assert.deepEqual(servesProjects("a, b ,,c"), ["a", "b", "c"]);
});

test("skillUseText counts uses", () => {
  assert.equal(skillUseText({ uses: 0 }), "Not used yet");
  assert.equal(skillUseText({}), "Not used yet");
  assert.equal(skillUseText({ uses: 1 }), "Used once");
  assert.equal(skillUseText({ uses: 4 }), "Used 4 times");
});

test("dedupeSuggestions keeps one card per tool and counts the other projects", () => {
  const rows = dedupeSuggestions([
    { name: "github", project: "a", why: "issues" },
    { name: "GitHub", project: "b", why: "prs" },
    { name: "linear", project: "a", why: "tickets" },
    { name: "github", project: "a", why: "dup" },
  ]);
  assert.equal(rows.length, 2);
  assert.equal(rows[0].name, "github");
  assert.equal(rows[0].why, "issues");
  assert.deepEqual(rows[0].also, ["b"]);
  assert.deepEqual(rows[1].also, []);
});

test("unconnectedSuggestions drops tools already connected for the project or shared", () => {
  const rows = [
    { name: "github", project: "a" },
    { name: "linear", project: "a" },
    { name: "notion", project: "b" },
  ];
  const left = unconnectedSuggestions(rows, [
    { name: "GitHub", project: "" },
    { name: "linear", project: "b" },
    { name: "notion", project: "b" },
  ]);
  assert.deepEqual(
    left.map((r) => r.name),
    ["linear"],
  );
});

// The three kinds of skill the page tells apart.
const KEPT = { name: "release", project: "demo-app", origin: "repo:.hive/skills/release/SKILL.md", created_by: "daemon" };
const BY_HAND = { name: "demo-app-local-setup", project: "demo-app", origin: "", created_by: "demo-app-w1" };
const SHARED = { name: "release-check", project: "", origin: "", created_by: "human" };

test("skillFile reads the path the way lib/api's skillRepoPath does", () => {
  for (const origin of ["repo:.hive/skills/release/SKILL.md", "repo:", "", "manual", undefined, null]) assert.equal(skillFile({ origin }), skillRepoPath({ origin }), String(origin));
  assert.equal(skillFile(KEPT), ".hive/skills/release/SKILL.md");
  assert.equal(skillFile(BY_HAND), "");
});

test("skillReach: a skill a repository keeps serves every project and names its home", () => {
  assert.deepEqual(skillReach(KEPT), { serves: "", home: "demo-app", path: ".hive/skills/release/SKILL.md" });
  assert.deepEqual(skillReach(BY_HAND), { serves: "demo-app", home: "", path: "" });
  assert.deepEqual(skillReach(SHARED), { serves: "", home: "", path: "" });
  // `origin` missing from an older hub's answer reads as added by hand.
  assert.deepEqual(skillReach({ project: "demo-app" }), { serves: "demo-app", home: "", path: "" });
});

test("who can use a skill: every project for a repository's, only its project for one added by hand", () => {
  assert.equal(skillServesTitle(KEPT), "All projects");
  assert.equal(skillServesTitle(BY_HAND), "Only demo-app");
  assert.equal(skillServesTitle(SHARED), "All projects");
  assert.equal(skillAudience(KEPT), "all projects");
  assert.equal(skillAudience(BY_HAND), "demo-app");
  assert.equal(skillAudience(SHARED), "all projects");
});

test("skillFrom names the project whose repository keeps the skill, and the file in its tooltip", () => {
  assert.deepEqual(skillFrom(KEPT), { lead: "from", project: "demo-app", title: "Kept by demo-app's repository: .hive/skills/release/SKILL.md" });
  assert.equal(skillFrom(BY_HAND), null);
  assert.equal(skillFrom(SHARED), null);
  // A repository skill with no project has no home to name.
  assert.equal(skillFrom({ project: "", origin: "repo:x/SKILL.md" }), null);
});

test("who keeps a skill: the project's repository, or whoever added it", () => {
  assert.equal(skillKeptBy(KEPT), "Kept by demo-app's repository");
  assert.equal(skillKeptBy({ project: "", origin: "repo:x/SKILL.md" }), "Kept by the repository");
  assert.equal(skillKeptBy(BY_HAND), "Added by demo-app-w1");
  assert.equal(skillKeptBy(SHARED), "Added by you");
  assert.equal(skillKeptBy({ project: "", origin: "", created_by: "owner" }), "Added by you");
  assert.equal(skillKeptBy({ project: "" }), "");
  assert.equal(skillKeptByTitle(KEPT), "Kept by demo-app's repository: .hive/skills/release/SKILL.md");
  assert.equal(skillKeptByTitle(BY_HAND), "Added by demo-app-w1");
  assert.equal(skillKeptByTitle({ project: "" }), "");
  assert.equal(skillUpdatedLead(KEPT), "Kept by demo-app's repository, updated ");
  assert.equal(skillUpdatedLead(SHARED), "Added by you, updated ");
  assert.equal(skillUpdatedLead({ project: "" }), "Updated ");
});

test("skillFileNote names the file and the project, and says every project's agents can use it", () => {
  const note = skillFileNote(KEPT);
  assert.equal(note.before, " The text lives in ");
  assert.equal(note.path, ".hive/skills/release/SKILL.md");
  assert.equal(
    note.after,
    " on demo-app's default branch: edit it there and commit; Hive loads the new text by itself. Agents of every project can use it; in another project they apply it with that project's own paths, commands and settings. Turning it off here turns it off for every project, until the next commit that changes demo-app's skill folders or Hive file; to drop it, delete the folder.",
  );
  assert.match(skillFileNote({ project: "", origin: "repo:x/SKILL.md" }).after, /^ on the project's default branch: .* changes the project's skill folders/);
  assert.equal(skillFileNote(BY_HAND), null);
  assert.equal(skillFileNote(SHARED), null);
});

test("skillsInView: with no project picked, shared first, then by project and name", () => {
  const rows = [
    { project: "demo-app", name: "b" },
    { project: "", name: "z" },
    { project: "demo-app", name: "a" },
    { project: "", name: "c" },
    { project: "blog", name: "q" },
  ];
  assert.deepEqual(
    skillsInView(rows, "").map((r) => r.project + "/" + r.name),
    ["/c", "/z", "blog/q", "demo-app/a", "demo-app/b"],
  );
  assert.equal(rows[0].name, "b", "the rows given are left as they were");
});

test("skillsInView: with a project picked, shared, then its own, then other projects' by project and name", () => {
  const rows = [
    { project: "blog", name: "release" },
    { project: "zeta", name: "a" },
    { project: "demo-lib", name: "setup" },
    { project: "", name: "z" },
    { project: "blog", name: "deploy" },
    { project: "demo-lib", name: "changelog" },
    { project: "", name: "c" },
  ];
  assert.deepEqual(
    skillsInView(rows, "demo-lib").map((r) => r.project + "/" + r.name),
    ["/c", "/z", "demo-lib/changelog", "demo-lib/setup", "blog/deploy", "blog/release", "zeta/a"],
  );
});

test("skillsViewNote: what agents do with a skill, or what a picked project's list holds", () => {
  assert.equal(skillsViewNote(""), " Agents read one before work it covers.");
  assert.equal(skillsViewNote("demo-lib"), " Showing demo-lib's own and the ones every project can use.");
});
