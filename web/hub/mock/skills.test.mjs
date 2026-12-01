import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import test from "node:test";
import { keptByRepository, skillsFor } from "./skills.mjs";

// The mock's skills list follows the hub's: a project's list holds its own
// skills, the shared ones, and the enabled skills other projects'
// repositories keep; a skill added by hand for another project stays out.
const here = dirname(fileURLToPath(import.meta.url));

const row = (name, project, origin = "", status = "enabled") => ({ id: project + "/" + name, name, project, origin, status });
const repo = (name) => "repo:.hive/skills/" + name + "/SKILL.md";
const names = (rows) => rows.map((k) => (k.project || "*") + "/" + k.name);

const ROWS = [
  row("release", "demo-app", repo("release")),
  row("local-setup", "demo-app"),
  row("release-check", ""),
  row("changelog", "demo-lib", repo("changelog")),
  row("flaky", "", "", "disabled"),
  row("notes", "demo-lib"),
];
const ACTIVE = ["demo-app", "demo-lib", "hive"];

test("keptByRepository reads the origin", () => {
  assert.equal(keptByRepository({ origin: "repo:x/SKILL.md" }), true);
  assert.equal(keptByRepository({ origin: "" }), false);
  assert.equal(keptByRepository({}), false);
});

test("without a project the list is every row: shared, then by project and name", () => {
  assert.deepEqual(names(skillsFor(ROWS, "", ACTIVE)), ["*/flaky", "*/release-check", "demo-app/local-setup", "demo-app/release", "demo-lib/changelog", "demo-lib/notes"]);
  assert.equal(ROWS[0].name, "release", "the rows given are left as they were");
});

test("a project's list: shared, its own, then other projects' repository skills", () => {
  assert.deepEqual(names(skillsFor(ROWS, "demo-lib", ACTIVE)), ["*/flaky", "*/release-check", "demo-lib/changelog", "demo-lib/notes", "demo-app/release"]);
  assert.deepEqual(names(skillsFor(ROWS, "demo-app", ACTIVE)), ["*/flaky", "*/release-check", "demo-app/local-setup", "demo-app/release", "demo-lib/changelog"]);
  // A project with nothing of its own still gets the shared ones and both repositories' skills, by project.
  assert.deepEqual(names(skillsFor(ROWS, "hive", ACTIVE)), ["*/flaky", "*/release-check", "demo-app/release", "demo-lib/changelog"]);
});

test("another project's skill added by hand is never listed", () => {
  for (const p of ["demo-lib", "hive"]) assert.ok(!names(skillsFor(ROWS, p, ACTIVE)).includes("demo-app/local-setup"), p);
});

test("another project's repository skill is listed only while it is on and its project is active", () => {
  const off = [...ROWS, row("deploy", "demo-app", repo("deploy"), "disabled")];
  assert.ok(!names(skillsFor(off, "demo-lib", ACTIVE)).includes("demo-app/deploy"));
  assert.ok(names(skillsFor(off, "demo-app", ACTIVE)).includes("demo-app/deploy"), "its own project still lists it, turned off");
  const gone = [...ROWS, row("old-deploy", "old-site", repo("old-deploy"))];
  assert.ok(!names(skillsFor(gone, "demo-lib", ACTIVE)).includes("old-site/old-deploy"));
  assert.ok(names(skillsFor(gone, "demo-lib", [...ACTIVE, "old-site"])).includes("old-site/old-deploy"));
});

test("a name comes once: the project's own or a shared one wins, then the first project by slug", () => {
  // demo-lib keeps its own `release`: demo-app's is not offered there.
  const own = [...ROWS, row("release", "demo-lib")];
  assert.deepEqual(
    names(skillsFor(own, "demo-lib", ACTIVE)).filter((n) => n.endsWith("/release")),
    ["demo-lib/release"],
  );
  // A shared `release`, even turned off, takes the place of both.
  const shared = [...ROWS, row("release", "", "", "disabled")];
  assert.deepEqual(
    names(skillsFor(shared, "demo-lib", ACTIVE)).filter((n) => n.endsWith("/release")),
    ["*/release"],
  );
  // Two other projects keep `release`: the first by slug is listed.
  const two = [...ROWS, row("release", "hive", repo("release")), row("release", "blog", repo("release"))];
  assert.deepEqual(
    names(skillsFor(two, "demo-lib", [...ACTIVE, "blog"])).filter((n) => n.endsWith("/release")),
    ["blog/release"],
  );
});

async function withMock(fn) {
  const port = 20000 + Math.floor(Math.random() * 20000);
  const child = spawn(process.execPath, [join(here, "server.mjs")], {
    env: { ...process.env, HIVE_HUB_PORT: String(port), MOCK_DELAY_MS: "0", MOCK_JOIN: "off" },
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

test("GET skills?project= serves another project's repository skill and keeps its by-hand skill out", async () => {
  await withMock(async (api) => {
    const list = async (project) => (await (await fetch(api + "skills" + (project ? "?project=" + project : ""))).json()).skills;

    const all = await list("");
    assert.deepEqual(names(all), ["*/flaky-test-triage", "*/release-check", "demo-app/demo-app-local-setup", "demo-app/release", "demo-lib/changelog-entry"]);
    assert.ok(all.every((k) => !("body" in k)), "the list leaves the bodies out");

    // demo-lib: demo-app's repository skill is there, named with its own project and file.
    const lib = await list("demo-lib");
    assert.deepEqual(names(lib), ["*/flaky-test-triage", "*/release-check", "demo-lib/changelog-entry", "demo-app/release"]);
    const release = lib.find((k) => k.name === "release");
    assert.equal(release.project, "demo-app");
    assert.equal(release.origin, "repo:.hive/skills/release/SKILL.md");
    assert.ok(!lib.some((k) => k.name === "demo-app-local-setup"), "demo-app's by-hand skill is not demo-lib's");

    // demo-app sees demo-lib's repository skill after its own.
    assert.deepEqual(names(await list("demo-app")), ["*/flaky-test-triage", "*/release-check", "demo-app/demo-app-local-setup", "demo-app/release", "demo-lib/changelog-entry"]);

    // Turned off, the repository skill leaves the other project's list and stays in its own.
    const off = await fetch(api + "skills/" + release.id + "/status", { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ status: "disabled" }) });
    assert.equal(off.status, 200);
    assert.ok(!(await list("demo-lib")).some((k) => k.name === "release"));
    assert.ok((await list("demo-app")).some((k) => k.name === "release"));

    // The tools list keeps the plain rule: a project's own and the shared ones.
    const tools = (await (await fetch(api + "mcp?project=demo-lib")).json()).servers;
    assert.ok(tools.length > 0 && tools.every((s) => s.project === "" || s.project === "demo-lib"));
  });
});
