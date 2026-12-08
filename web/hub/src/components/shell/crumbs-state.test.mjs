import assert from "node:assert/strict";
import { register } from "node:module";
import { test } from "node:test";

// crumbs-state.ts reads its tab and sub-page names from lib/nav.ts,
// extensionless the way Next resolves it; the hub's test loader resolves it.
register("../project/tsx-test-loader.mjs", import.meta.url);

const { backHref, defaultCrumbs: derive, documentTitle, normalizePath, phoneTitle, titleToRestore } = await import("./crumbs-state.ts");
const { NAV_ITEMS, pagesFor } = await import("./nav-items.ts");

// The pages crumbs.tsx hands in (its PAGES): the console's mode names them.
const pagesOf = (mode) => pagesFor(mode).map((i) => ({ href: i.href, label: i.label }));
const defaultCrumbs = (path, search, projects = []) => derive(path, search, projects, pagesOf("code"));
const workCrumbs = (path, search) => derive(path, search, [], pagesOf("work"));

const q = (s = "") => new URLSearchParams(s);
const projects = [{ slug: "demo-app", name: "Demo App" }, { slug: "plain" }];

test("home and plain pages name themselves", () => {
  assert.deepEqual(defaultCrumbs("/", q()), [{ label: "Sessions", href: "/chat/" }], "the console opens on Sessions");
  assert.deepEqual(defaultCrumbs("/records/", q()), [{ label: "Records", href: "/records/" }]);
  assert.deepEqual(defaultCrumbs("/records", q()), [{ label: "Records", href: "/records/" }], "a missing trailing slash is the same page");
  assert.deepEqual(defaultCrumbs("/for-you/", q()), [{ label: "Sessions", href: "/chat/" }], "For you is gone: its address forwards to Sessions");
  assert.deepEqual(defaultCrumbs("/insights/", q()), [{ label: "Insights", href: "/insights/" }]);
  assert.deepEqual(defaultCrumbs("/settings/", q()), [{ label: "Settings", href: "/settings/" }]);
  assert.deepEqual(defaultCrumbs("/harness/", q()).map((c) => c.label), ["Runs"]);
  assert.deepEqual(defaultCrumbs("/get-started/", q()), [{ label: "Get started", href: "/get-started/" }], "the page outside the groups names itself too");
});

test("a project page reads project › Tab, with the project's name when it has one", () => {
  assert.deepEqual(defaultCrumbs("/project/", q("slug=demo-app&tab=board"), projects), [
    { label: "Demo App", href: "/project/?slug=demo-app" },
    { label: "Board", href: "/project/?slug=demo-app&tab=board" },
  ]);
  assert.deepEqual(defaultCrumbs("/project/", q("slug=plain"), projects), [{ label: "plain", href: "/project/?slug=plain" }]);
  assert.deepEqual(
    defaultCrumbs("/project/", q("slug=demo-app&tab=board&sub=threads&thread=abc"), projects).map((c) => c.label),
    ["Demo App", "Board", "Threads", "Thread"],
  );
  assert.deepEqual(defaultCrumbs("/project/", q("slug=unknown"), projects)[0].label, "unknown", "an unregistered slug still shows");
  assert.deepEqual(defaultCrumbs("/project/", q(""), projects), [{ label: "Projects", href: "/" }]);
});

test("a project tab and sub-page read in the bar as their strip and picker name them (TASK-176)", async () => {
  const { PROJECT_TABS, PROJECT_SUBS } = await import("../../lib/nav.ts");
  for (const t of PROJECT_TABS) {
    if (t.id === "overview") continue;
    const labels = defaultCrumbs("/project/", q("slug=demo-app&tab=" + t.id), projects).map((c) => c.label);
    assert.deepEqual(labels, ["Demo App", t.label], t.id);
  }
  for (const [tab, subs] of Object.entries(PROJECT_SUBS)) {
    const tabLabel = PROJECT_TABS.find((t) => t.id === tab).label;
    for (const s of subs) {
      const labels = defaultCrumbs("/project/", q("slug=demo-app&tab=" + tab + "&sub=" + s.id), projects).map((c) => c.label);
      assert.deepEqual(labels, ["Demo App", tabLabel, s.label], tab + "/" + s.id);
    }
  }
  // An old alias reads as the tab it opens.
  assert.deepEqual(defaultCrumbs("/project/", q("slug=demo-app&tab=tasks"), projects).map((c) => c.label), ["Demo App", "Work"]);
  // So does the old sub-page of Team & tools, which is a page of its own now.
  assert.deepEqual(defaultCrumbs("/project/", q("slug=demo-app&tab=team&sub=env"), projects).map((c) => c.label), ["Demo App", "Rules and records"]);
  assert.deepEqual(defaultCrumbs("/project/", q("slug=demo-app&tab=env"), projects).map((c) => c.label), ["Demo App", "Rules and records"]);
});

test("a page's sidebar label is its breadcrumb (TASK-176)", () => {
  for (const item of NAV_ITEMS) {
    const crumbs = defaultCrumbs(item.href, q());
    if (item.href === "/") continue;
    assert.equal(crumbs[0].label, item.label, item.href);
  }
});

test("a filter or an open detail adds a crumb", () => {
  assert.deepEqual(defaultCrumbs("/tasks/", q("project=demo-app"), projects).map((c) => c.label), ["Tasks", "Demo App"]);
  assert.deepEqual(defaultCrumbs("/records/", q("id=ADR-0042"), projects).map((c) => c.label), ["Records", "ADR-0042"]);
  assert.deepEqual(defaultCrumbs("/chat/", q("task=TASK-007")).map((c) => c.label), ["Sessions", "TASK-007"]);
  assert.deepEqual(defaultCrumbs("/chat/", q("id=conv-1")).map((c) => c.label), ["Sessions", "Session"]);
  // A background session names what it is; the job's id stays in the address.
  const bg = defaultCrumbs("/chat/", q("job=job-20261203T034503Z-21d763"));
  assert.deepEqual(bg.map((c) => c.label), ["Sessions", "Background session"]);
  assert.equal(backHref(bg), "/chat/", "the phone's back arrow returns to the list");
  assert.equal(documentTitle(bg), "Background session · Hive");
  // An open conversation or task wins over a stray job in the address.
  assert.deepEqual(defaultCrumbs("/chat/", q("id=conv-1&job=job-1")).map((c) => c.label), ["Sessions", "Session"]);
  assert.deepEqual(defaultCrumbs("/chat/", q("task=TASK-001&job=job-1")).map((c) => c.label), ["Sessions", "TASK-001"]);
  assert.deepEqual(defaultCrumbs("/code-deliveries/", q()).map((c) => c.label), ["Insights", "Merged work"]);
  assert.deepEqual(defaultCrumbs("/reports/", q("project=demo-app")).map((c) => c.label), ["Reports", "demo-app"]);
});

test("the passkey pages outside the nav name themselves, not the 404 page", () => {
  // The same crumbs the pages set through useCrumbs (app/passkey/**/page.tsx).
  assert.deepEqual(defaultCrumbs("/passkey/", q()), [{ label: "Passkey" }]);
  assert.deepEqual(defaultCrumbs("/passkey", q()), [{ label: "Passkey" }], "a missing trailing slash is the same page");
  assert.deepEqual(defaultCrumbs("/passkey/register/", q()), [{ label: "Passkey", href: "/passkey/" }, { label: "Register" }]);
  assert.equal(backHref(defaultCrumbs("/passkey/register/", q())), "/passkey/", "the phone's back arrow returns to Passkey");
  assert.deepEqual(defaultCrumbs("/passkey/other/", q()), [{ label: "Page not found" }], "only the two passkey pages exist");
});

test("every page the console exports has crumbs other than the 404 page", async () => {
  const { readdir } = await import("node:fs/promises");
  const { fileURLToPath } = await import("node:url");
  const app = fileURLToPath(new URL("../../app/", import.meta.url));
  const routes = [];
  const walk = async (dir, route) => {
    for (const e of await readdir(dir, { withFileTypes: true })) {
      if (e.isDirectory()) await walk(dir + e.name + "/", route + e.name + "/");
      else if (e.name === "page.tsx") routes.push(route);
    }
  };
  await walk(app, "/");
  assert.ok(routes.includes("/passkey/register/"), "found the app routes: " + routes.join(" "));
  for (const route of routes) {
    const search = route === "/project/" ? q("slug=demo-app") : q();
    assert.notDeepEqual(defaultCrumbs(route, search, projects), [{ label: "Page not found" }], route + " has no default crumbs");
  }
});

test("a page is named by the console's mode: Connections is Tools in Work", () => {
  assert.deepEqual(defaultCrumbs("/connections/", q()), [{ label: "Connections", href: "/connections/" }]);
  assert.deepEqual(workCrumbs("/connections/", q()), [{ label: "Tools", href: "/connections/" }]);
  assert.deepEqual(workCrumbs("/files/", q()), [{ label: "Files", href: "/files/" }]);
  assert.deepEqual(defaultCrumbs("/files/", q()), [{ label: "Files", href: "/files/" }], "Files names itself in Code too, where nothing links it");
  assert.deepEqual(workCrumbs("/chat/", q("id=chat-1")), [{ label: "Sessions", href: "/chat/" }, { label: "Session" }]);
  assert.deepEqual(workCrumbs("/tasks/", q()), [{ label: "Tasks", href: "/tasks/" }], "a Code page opened in Work keeps its name");
});

test("the old For you address shows Sessions, where it forwards", () => {
  assert.deepEqual(defaultCrumbs("/for-you/", q()), [{ label: "Sessions", href: "/chat/" }]);
});

test("a route the console doesn't have is the 404 page", () => {
  assert.deepEqual(defaultCrumbs("/nope/", q()), [{ label: "Page not found" }]);
  assert.deepEqual(defaultCrumbs("/some-thing/", q()), [{ label: "Page not found" }], "never a word made from the path");
  assert.equal(normalizePath("/x?y=1"), "/x/");
});

test("the phone title is the last crumb, else the document title without the suffix", () => {
  assert.equal(phoneTitle([{ label: "Records" }, { label: "ADR-1" }], "Records · Hive"), "ADR-1");
  assert.equal(phoneTitle([], "Tasks · Hive"), "Tasks");
  assert.equal(phoneTitle([], ""), "Hive");
});

test("back goes to the nearest earlier crumb with a link", () => {
  assert.equal(backHref([{ label: "Home", href: "/" }]), null);
  assert.equal(backHref([{ label: "Records", href: "/records/" }, { label: "ADR-1" }]), "/records/");
  assert.equal(backHref([{ label: "A", href: "/a/" }, { label: "B" }, { label: "C" }]), "/a/");
});

test("each page names the browser tab, the projects root says Hive alone", () => {
  for (const [path, title] of [["/tasks/", "Tasks · Hive"], ["/compute/", "Machines · Hive"], ["/settings/", "Settings · Hive"], ["/records/", "Records · Hive"]]) {
    assert.equal(documentTitle(defaultCrumbs(path, q())), title, path);
  }
  assert.equal(documentTitle(defaultCrumbs("/records/", q("id=ADR-1"))), "ADR-1 · Hive");
  assert.equal(documentTitle([{ label: "Projects", href: "/" }]), "Hive");
  assert.equal(documentTitle([]), "Hive");
});

test("the layout's bare title written after the page named itself is put back", () => {
  // TASK-175: a fresh /tasks/ read "Tasks · Hive" at 115 ms and "Hive" at 120 ms for good.
  assert.equal(titleToRestore("Hive", "Tasks · Hive"), "Tasks · Hive");
  assert.equal(titleToRestore("", "Tasks · Hive"), "Tasks · Hive");
  assert.equal(titleToRestore("Tasks · Hive", "Tasks · Hive"), null);
  // A page that speaks for itself keeps its words (Sessions adds a count).
  assert.equal(titleToRestore("(3) Sessions · Hive", "Sessions · Hive"), null);
  // Sessions adds its waiting count and keeps it when the shell or Next rewrites the plain name.
  assert.equal(titleToRestore("Sessions · Hive", "(3) Sessions · Hive", ["Sessions · Hive"]), "(3) Sessions · Hive");
  assert.equal(titleToRestore("Hive", "(3) Sessions · Hive", ["Sessions · Hive"]), "(3) Sessions · Hive");
  // Where the page is bare there is nothing to put back.
  assert.equal(titleToRestore("Hive", "Hive"), null);
});
