import assert from "node:assert/strict";
import { test } from "node:test";
import { hrefs, PROJECT_PAGES, PROJECT_TABS, projectPlace, resolveProjectTab } from "./nav.ts";

test("code delivery drill-down links preserve global and project scope", () => {
  assert.equal(hrefs.codeDeliveries(), "/code-deliveries/");
  assert.equal(
    hrefs.codeDeliveries({ project: "demo-app" }),
    "/code-deliveries/?project=demo-app",
  );
});

test("harness links do not advertise an unsupported job filter", () => {
  assert.equal(
    hrefs.harness({ project: "demo-app", agent: "cinder" }),
    "/harness/?project=demo-app&agent=cinder",
  );
  assert.equal(
    hrefs.harness({
      project: "demo-app",
      agent: "cinder",
      job: "job-price-cache",
    }),
    "/harness/?project=demo-app&agent=cinder",
  );
});

test("the runner's controls and its pause are sections of Settings", () => {
  assert.equal(hrefs.runnerControls(), "/settings/#daemon");
  assert.equal(hrefs.runnerControls(), hrefs.settings("daemon"));
  assert.equal(hrefs.settings("stop"), "/settings/#stop");
});

test("connections links carry the project filter and the skills tab", () => {
  assert.equal(hrefs.connections(), "/connections/");
  assert.equal(
    hrefs.connections({ project: "demo-app" }),
    "/connections/?project=demo-app",
  );
  assert.equal(
    hrefs.connections({ tab: "skills" }),
    "/connections/?tab=skills",
  );
  assert.equal(hrefs.connections({ tab: "mcp" }), "/connections/");
  assert.equal(hrefs.connections({ signIn: "MCP-006" }), "/connections/?sign_in=MCP-006");
});

test("automations links carry only the project filter", () => {
  assert.equal(hrefs.automations(), "/automations/");
  assert.equal(
    hrefs.automations({ project: "demo-app" }),
    "/automations/?project=demo-app",
  );
});

test("project tab links resolve old ids to human tabs", () => {
  assert.deepEqual(resolveProjectTab(null), { tab: "overview" });
  assert.deepEqual(resolveProjectTab("proposals"), { tab: "for-you" });
  assert.deepEqual(resolveProjectTab("tasks"), { tab: "work" });
  assert.deepEqual(resolveProjectTab("chat"), { tab: "work" });
  assert.deepEqual(resolveProjectTab("suggestions"), {
    tab: "board",
    sub: "suggestions",
  });
  // The build notes and the records were "Team & tools › Setup and records";
  // they are the Rules and records page now, and both old addresses open it.
  assert.deepEqual(resolveProjectTab("env"), { tab: "rules" });
  assert.deepEqual(resolveProjectTab("team", "env"), { tab: "rules" });
  assert.deepEqual(resolveProjectTab("rules"), { tab: "rules" });
  assert.deepEqual(resolveProjectTab("team"), { tab: "team" });
  assert.deepEqual(resolveProjectTab("team", "team"), { tab: "team" });
  assert.deepEqual(resolveProjectTab("history"), { tab: "history" });
  assert.deepEqual(resolveProjectTab("timeline"), { tab: "history", sub: "timeline" });
  assert.deepEqual(resolveProjectTab("notices"), { tab: "board", sub: "notices" });
  assert.equal(hrefs.project("demo-app", "team"), "/project/?slug=demo-app&tab=team");
  assert.equal(hrefs.project("demo-app", "env"), "/project/?slug=demo-app&tab=rules");
  assert.equal(hrefs.project("demo-app", "rules"), "/project/?slug=demo-app&tab=rules");
  assert.equal(
    hrefs.project("demo-app", "tasks"),
    "/project/?slug=demo-app&tab=work",
  );
  assert.equal(
    hrefs.project("demo-app", "suggestions"),
    "/project/?slug=demo-app&tab=board&sub=suggestions",
  );
  // Opening a task is its conversation on the Chat page, the one feed of
  // everything that happened to it; nothing else opens a task.
  assert.equal(hrefs.task("TASK-001"), "/chat/?task=TASK-001");
  // A background session opens on Sessions too, named by its job.
  assert.equal(hrefs.backgroundSession("job-20261203T034503Z-21d763"), "/chat/?job=job-20261203T034503Z-21d763");
  assert.equal("taskActivity" in hrefs, false);
});

test("a project is its Overview and the six pages it lists, each named once", () => {
  assert.deepEqual(
    PROJECT_PAGES.map((p) => p.label),
    ["Work", "Board", "Leads and tools", "Self-improvement", "Rules and records", "History"],
  );
  for (const p of PROJECT_PAGES) {
    assert.equal(PROJECT_TABS.find((t) => t.id === p.id)?.label, p.label, p.id + " is called the same in the list and on its page");
    assert.deepEqual(resolveProjectTab(p.id), { tab: p.id }, p.id + " opens itself");
    assert.ok(p.note && !/[.!]$/.test(p.note), p.id + " says what is behind it in a few words");
  }
  // The Overview and "For you" (opened from the Needs you list) are pages too, but not rows of the list.
  assert.deepEqual(
    PROJECT_TABS.map((t) => t.id).filter((id) => !PROJECT_PAGES.some((p) => p.id === id)),
    ["overview", "for-you"],
  );
  // The old sub-page of Team & tools reads in the top bar as the page it is now.
  assert.deepEqual(projectPlace("team", "env"), { tab: "rules", label: "Rules and records" });
  assert.deepEqual(projectPlace("team", null), { tab: "team", label: "Leads and tools" });
});

test("record evidence links agree with the board hrefs", async () => {
  const { recordEvidence } = await import("./record-evidence.ts");
  const [job, post] = recordEvidence(
    "demo-app",
    "job-20261004T221802Z-28402f 20261004T221729Z-cinder-3",
  );
  assert.equal(
    job.href,
    hrefs.thread("demo-app", "evolution/job-20261004t221802z-28402f"),
  );
  assert.equal(post.href, hrefs.post("demo-app", "20261004T221729Z-cinder-3"));
});
