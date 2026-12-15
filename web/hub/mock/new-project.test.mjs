import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import test from "node:test";
import { folderName, githubOf, githubResult, newProjectOptions, readNewProject } from "./new-project.mjs";

// The mock starts a project from nothing the way the hub's POST
// /api/v1/new-project does, so `npm run dev:mock` can take the owner from
// "Start a new one" to the project's page: the options say where it starts
// and whether GitHub is there, the write refuses what the hub refuses, and
// the answer names the folder, the repository, the goal and the first task.
const here = dirname(fileURLToPath(import.meta.url));

async function withMock(fn, extra = {}) {
  const port = 20000 + Math.floor(Math.random() * 20000);
  const child = spawn(process.execPath, [join(here, "server.mjs")], {
    env: { ...process.env, HIVE_HUB_PORT: String(port), MOCK_DELAY_MS: "0", MOCK_JOIN: "off", ...extra },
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

const post = (api, body, headers = { "x-hive-new-project": "yes" }) => fetch(api + "new-project", { method: "POST", headers: { "content-type": "application/json", ...headers }, body: JSON.stringify(body) });

const DISK = {
  home: "/home/owner",
  tree: { "/": ["home", "tmp"], "/home": ["owner"], "/home/owner": ["src"], "/home/owner/src": ["demo-app", "experiments", "notes"], "/home/owner/src/demo-app": ["cmd"], "/home/owner/src/experiments": ["spike-a"], "/home/owner/src/notes": [], "/tmp": [] },
  checkouts: new Set(["/home/owner/src/demo-app", "/home/owner/src/experiments/spike-a"]),
};
const PROJECTS = [{ slug: "demo-app", path: "/home/owner/src/demo-app" }];
const read = (body, mode) => readNewProject(body, DISK, PROJECTS, mode);

test("the folder name is the hub's: lower case, one - per run, 40 characters", () => {
  assert.equal(folderName("Recipe box!"), "recipe-box");
  assert.equal(folderName("食谱"), "");
  assert.equal(folderName("a".repeat(39) + " tail"), "a".repeat(39));
});

test("the options say where the form starts and what gh is like", () => {
  assert.deepEqual(newProjectOptions("/home/owner"), { where: "/home/owner/src", home: "/home/owner", github: { available: true, login: "owner", why: "" } });
  assert.equal(githubOf("off").available, false);
  assert.match(githubOf("off").why, /not installed/);
  assert.match(githubOf("signed-out").why, /gh auth login/);
});

test("a good request is read into the folder, the place and the repository", () => {
  assert.deepEqual(read({ name: " Recipe box ", where: "~/src/", about: " A place for recipes. ", github: true }), {
    name: "Recipe box",
    folder: "recipe-box",
    where: "/home/owner/src",
    target: "/home/owner/src/recipe-box",
    about: "A place for recipes.",
    github: true,
    repo: "owner/recipe-box",
  });
  assert.equal(read({ name: "Recipe box", where: "/tmp" }).repo, "");
  assert.equal(read({ name: "Recipe box", where: "/", github: true, repo: "acme/recipes" }).target, "/recipe-box");
});

test("what the hub refuses is refused with an error, a why and a fix", () => {
  const cases = [
    [{ name: "  ", where: "/tmp" }, 400, /needs a name/],
    [{ name: "食谱", where: "/tmp" }, 400, /no folder name/],
    [{ name: "x".repeat(121), where: "/tmp" }, 400, /too long/],
    [{ name: "Recipe box", where: "src" }, 400, /Not a full path/],
    [{ name: "Recipe box", where: "/home/owner/nowhere" }, 400, /No folder/],
    [{ name: "Recipe box", where: "/home/owner/src/experiments/spike-a" }, 400, /is a git checkout/],
    [{ name: "Recipe box", where: "/home/owner/src/demo-app" }, 400, /is the project demo-app/],
    [{ name: "Recipe box", where: "/home/owner/src/demo-app/cmd" }, 400, /inside the project demo-app/],
    [{ name: "Notes", where: "/home/owner/src" }, 400, /is there already/],
    [{ name: "Recipe box", where: "/tmp", repo: "owner/recipe-box" }, 400, /GitHub is off/],
    [{ name: "Recipe box", where: "/tmp", github: true, repo: "recipes" }, 400, /Not a repository name/],
    [{ name: "Recipe box", where: "/tmp", about: "a".repeat(4001) }, 400, /description is too long/],
  ];
  for (const [body, status, error] of cases) {
    const { refusal } = read(body);
    assert.ok(refusal, JSON.stringify(body) + " should be refused");
    assert.equal(refusal[0], status, refusal[1]);
    assert.match(refusal[1], error);
    assert.ok(refusal[2] && refusal[3], "a why and a fix: " + refusal[1]);
  }
  assert.match(read({ name: "Recipe box", where: "/tmp", github: true }, "off").refusal[1], /GitHub is not available/);
});

test("a push that is refused leaves a note and says so", () => {
  assert.deepEqual(githubResult("", "/tmp/x"), { github: null, notes: [] });
  assert.deepEqual(githubResult("owner/recipe-box", "/tmp/recipe-box"), { github: { repo: "owner/recipe-box", url: "https://github.com/owner/recipe-box", pushed: true }, notes: [] });
  const failed = githubResult("owner/recipe-box", "/tmp/recipe-box", "push-fails");
  assert.equal(failed.github.pushed, false);
  assert.equal(failed.notes.length, 1);
  assert.match(failed.notes[0], /git -C \/tmp\/recipe-box push/);
});

test("GET new-project and POST new-project make a project the console can open", async () => {
  await withMock(async (api) => {
    const options = await (await fetch(api + "new-project")).json();
    assert.deepEqual(options, { where: "/home/owner/src", home: "/home/owner", github: { available: true, login: "owner", why: "" } });

    const bare = await post(api, { name: "Recipe box", where: options.where }, {});
    assert.equal(bare.status, 403, "the write states its intent in a header");
    assert.match((await bare.json()).error, /X-Hive-New-Project/);

    const inside = await post(api, { name: "Recipe box", where: "/home/owner/src/demo-app" });
    assert.equal(inside.status, 400);
    const refused = await inside.json();
    assert.ok(refused.error && refused.why && refused.fix);

    const r = await post(api, { name: "Recipe box", where: options.where, about: "A web app where a family keeps its recipes.", github: true, repo: "owner/recipe-box" });
    assert.equal(r.status, 200);
    const made = await r.json();
    assert.equal(made.project.slug, "recipe-box");
    assert.equal(made.project.name, "Recipe box");
    assert.equal(made.project.path, "/home/owner/src/recipe-box");
    assert.equal(made.created, true);
    assert.equal(made.job, null, "no setup job: the first task carries the setup");
    assert.equal(made.job_queued, false);
    assert.equal(made.folder, "/home/owner/src/recipe-box");
    assert.deepEqual(made.github, { repo: "owner/recipe-box", url: "https://github.com/owner/recipe-box", pushed: true });
    assert.equal(made.goal, true);
    assert.match(made.task.id, /^TASK-\d+$/);
    assert.equal(made.task.title, "Build the first version of Recipe box");
    assert.deepEqual(made.notes, []);

    // The project is registered, its goal is the owner's words, the task is there.
    const { projects } = await (await fetch(api + "projects")).json();
    const row = projects.find((p) => p.slug === "recipe-box");
    assert.ok(row, "GET projects lists it");
    assert.equal(row.goal_source, "owner");
    const goal = await (await fetch(api + "projects/recipe-box/goal")).json();
    assert.equal(goal.goal.text, "A web app where a family keeps its recipes.");
    const task = await (await fetch(api + "tasks/" + made.task.id)).json();
    assert.equal(task.task.project, "recipe-box");

    // The fake disk has the folder now, as a checkout the picker marks.
    const listing = await (await fetch(api + "folders?path=" + encodeURIComponent(options.where))).json();
    const entry = listing.entries.find((e) => e.name === "recipe-box");
    assert.deepEqual(entry, { name: "recipe-box", path: "/home/owner/src/recipe-box", checkout: true, registered: "recipe-box" });

    // The same name again: the folder is there already.
    const again = await post(api, { name: "Recipe box", where: options.where });
    assert.equal(again.status, 400);
    assert.match((await again.json()).error, /is there already/);

    // The event the hub writes.
    const { events } = await (await fetch(api + "events?limit=50")).json();
    assert.ok(events.some((e) => e.action === "project.started" && e.subject === "recipe-box"));
  });
});

test("without a description or GitHub the project has no goal, task or repository", async () => {
  await withMock(async (api) => {
    const r = await post(api, { name: "Scratch pad", where: "/tmp", github: false });
    assert.equal(r.status, 200);
    const made = await r.json();
    assert.equal(made.folder, "/tmp/scratch-pad");
    assert.equal(made.github, null);
    assert.equal(made.goal, false);
    assert.equal(made.task, null);
    assert.deepEqual(made.notes, []);
    assert.equal(made.project.remote, "");
  });
});

test("MOCK_GH=off says GitHub is not available and refuses a repository", async () => {
  await withMock(
    async (api) => {
      const options = await (await fetch(api + "new-project")).json();
      assert.equal(options.github.available, false);
      assert.equal(options.github.why, "gh, GitHub's command line, is not installed on this machine.");
      const r = await post(api, { name: "Recipe box", where: options.where, github: true });
      assert.equal(r.status, 400);
      const ok = await post(api, { name: "Recipe box", where: options.where });
      assert.equal(ok.status, 200);
    },
    { MOCK_GH: "off" },
  );
});

test("MOCK_GH=push-fails answers with a note for the owner", async () => {
  await withMock(
    async (api) => {
      const made = await (await post(api, { name: "Recipe box", where: "/home/owner/src", github: true })).json();
      assert.equal(made.github.pushed, false);
      assert.equal(made.notes.length, 1);
      assert.equal(made.project.slug, "recipe-box");
    },
    { MOCK_GH: "push-fails" },
  );
});
