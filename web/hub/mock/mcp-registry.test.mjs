import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import test from "node:test";
import { REGISTRY_CAP, REGISTRY_DOWNLOAD_MS, REGISTRY_MIN, registryCopy, registryEntry, registryMatch, registryScore, registrySearch, registryStatus } from "./mcp-registry.mjs";

// The mock's MCP registry (GET mcp-registry, GET mcp-registry?q=,
// GET mcp-registry/entry?name=) answers in the hub's shape from saved real
// entries, standing for Hive's copy of the registry on this computer, so
// the Add a tool wizard has believable results to show. The fixture's
// `entries` and `picked` are what the hub's own code says of the 45 saved
// `servers`: a Rust test writes them (crates/hive-hub/src/mcp_registry.rs)
// and fails when they differ, so nothing here is by hand.
const here = dirname(fileURLToPath(import.meta.url));
const fixture = JSON.parse(readFileSync(join(here, "api", "mcp-registry.json"), "utf8"));

const ENTRY_KEYS = ["about", "docs", "listed", "name", "note", "publisher", "suggested", "title", "unfit", "updated", "version", "way"];
const WAY_KEYS = ["add", "after", "args", "auth", "auth_header", "command", "env", "kind", "needs", "secret", "secret_says", "transport", "url"];
const COPY_KEYS = ["built_at", "checked_at", "count", "note", "stale"];
const ERROR_KEYS = ["error", "fix", "why"];

test("every saved entry has the hub's Entry shape", () => {
  assert.ok(fixture.entries.length >= 40, "about 40 real entries");
  assert.equal(new Set(fixture.entries.map((e) => e.name)).size, fixture.entries.length, "no name twice");
  for (const e of fixture.entries) {
    assert.deepEqual(Object.keys(e).sort(), ENTRY_KEYS, e.name);
    assert.match(e.name, /^[A-Za-z0-9.-]+\/[A-Za-z0-9._-]+$/, e.name);
    assert.match(e.suggested, /^[a-z0-9][a-z0-9-]*$/, e.name);
    assert.ok(e.suggested.length <= 40, e.name + ": a name is 40 characters at most");
    assert.ok(e.title && e.publisher && e.note, e.name);
    assert.match(e.updated, /^\d{4}-\d{2}-\d{2}$/, e.name);
    if (!e.way) {
      assert.ok(e.unfit, e.name + " says why Hive cannot start it");
      continue;
    }
    assert.equal(e.unfit, "", e.name);
    const w = e.way;
    assert.deepEqual(Object.keys(w).sort(), WAY_KEYS, e.name);
    assert.ok(["remote", "npm", "pypi"].includes(w.kind), e.name);
    assert.ok(["none", "bearer", "header", "env", "oauth"].includes(w.auth), e.name);
    assert.ok(Array.isArray(w.args) && Array.isArray(w.needs), e.name);
    assert.match(w.add, /^hive mcp add /, e.name);
    // A secret is named in Hive's own words wherever one is needed; the publisher's words never stand alone.
    assert.equal(["bearer", "header", "env"].includes(w.auth), !!w.secret, e.name);
    if (w.secret_says) assert.ok(w.secret, e.name);
    if (w.kind === "remote") {
      assert.ok(["http", "sse"].includes(w.transport), e.name);
      assert.match(w.url, /^https:\/\//, e.name);
      assert.equal(w.command, "", e.name);
    } else {
      assert.equal(w.transport, "stdio", e.name);
      assert.equal(w.command, w.kind === "npm" ? "npx" : "uvx", e.name);
      assert.ok(w.args.length, e.name);
      assert.equal(w.url, "", e.name);
    }
  }
});

test("the fixture is the hub's own account of 45 saved servers", () => {
  for (const key of ["copy", "entries", "more", "picked", "probes", "registry", "servers"]) assert.ok(key in fixture, key);
  assert.equal(fixture.servers.length, 45);
  assert.deepEqual(
    fixture.entries.map((e) => e.name),
    fixture.servers.map((s) => s.name),
    "one entry per server, in the same order",
  );
  // Only a web address whose entry names no way to sign in is asked, and each one asked has its answer saved.
  assert.deepEqual(Object.keys(fixture.picked).sort(), Object.keys(fixture.probes).sort());
  for (const [name, picked] of Object.entries(fixture.picked)) {
    const listed = fixture.entries.find((e) => e.name === name);
    assert.ok(listed, name);
    assert.equal(listed.way.kind, "remote", name);
    assert.equal(listed.way.auth, "none", name);
    assert.deepEqual(Object.keys(picked).sort(), ["entry", "probe"], name);
    assert.equal(picked.probe, fixture.probes[name], name);
    assert.ok(["oauth", "token", "unreached"].includes(picked.probe), name);
    assert.deepEqual(Object.keys(picked.entry).sort(), ENTRY_KEYS, name);
    assert.deepEqual(Object.keys(picked.entry.way).sort(), WAY_KEYS, name);
    // Asking settles how it signs in and nothing else about the entry.
    const { way, ...rest } = picked.entry;
    const { way: listedWay, ...listedRest } = listed;
    assert.deepEqual(rest, listedRest, name);
    for (const key of WAY_KEYS.filter((k) => !["auth", "auth_header", "secret", "secret_says", "add", "after"].includes(k))) assert.deepEqual(way[key], listedWay[key], name + " " + key);
  }
});

test("the saved entries hold every kind the wizard has words for", () => {
  const ways = fixture.entries.filter((e) => e.way).map((e) => e.way);
  for (const kind of ["remote", "npm", "pypi"]) assert.ok(ways.some((w) => w.kind === kind), kind);
  const unfit = fixture.entries.filter((e) => !e.way).map((e) => e.unfit);
  assert.ok(unfit.some((u) => /a Docker image \(\S+:\S+\)/.test(u)), "one that ships only as a Docker image, named with its tag");
  assert.ok(unfit.some((u) => /a NuGet package \(\S+\)/.test(u)), "one that ships only as a NuGet package");
  assert.ok(ways.some((w) => w.needs.length), "one that leaves something to the owner");
  assert.ok(ways.some((w) => w.secret && w.secret_says), "one that needs a secret its publisher describes");
  assert.ok(ways.some((w) => w.secret && !w.secret_says) || Object.values(fixture.picked).some((p) => p.entry.way.secret && !p.entry.way.secret_says), "one that needs a secret its publisher says nothing of");
  assert.ok(ways.some((w) => Object.keys(w.env).length), "one with a variable to fill in");
  assert.ok(fixture.entries.some((e) => e.listed), "one that is a ready-made tool of Hive's");
  // A PyPI package runs as uvx pkg@version.
  for (const w of ways.filter((x) => x.kind === "pypi")) assert.match(w.args.at(-1), /^[a-z0-9][a-z0-9._-]*@\d[\w.]*$/);
  // What the entry leaves to the owner is said in Hive's words first, the publisher's after them and marked.
  for (const need of ways.flatMap((w) => w.needs)) assert.match(need, /^(an argument: \S+|a value for [A-Z0-9_]+|the part of the address in braces: \S+)(\. Its publisher says: “.+”)?$/, need);
});

test("a name Hive would save a tool under: the ready-made tool's own, or the publisher's added", () => {
  const suggested = (name) => fixture.entries.find((e) => e.name === name).suggested;
  // An entry that is one of Hive's ready-made tools takes that tool's name.
  for (const e of fixture.entries.filter((x) => x.listed)) assert.equal(e.suggested, e.listed, e.name);
  assert.deepEqual(
    fixture.entries.filter((e) => e.listed).map((e) => e.name + " = " + e.listed),
    ["com.stripe/mcp = stripe", "com.notion/mcp = notion", "io.github.github/github-mcp-server = github", "io.github.mongodb-js/mongodb-mcp-server = mongodb"],
  );
  // Another publisher's server whose plain name is a ready-made tool's gets its publisher added.
  assert.equal(suggested("io.github.AlterAIDev/stripe-mcp"), "stripe-alteraidev");
  assert.equal(suggested("com.mcparmory/github"), "github-mcparmory");
  assert.equal(suggested("com.insightfulpipe/stripe"), "stripe-insightfulpipe");
  const readyMade = new Set(fixture.entries.filter((e) => e.listed).map((e) => e.listed));
  for (const e of fixture.entries.filter((x) => !x.listed)) assert.ok(!readyMade.has(e.suggested), e.name + " would be saved as Hive's own " + e.suggested);
  // A name no ready-made tool has stays plain, also when several publishers share it.
  assert.equal(suggested("ai.waystation/slack"), "slack");
  assert.equal(suggested("com.pulsemcp/slack"), "slack");
});

test("the seven words the wizard is shown with find results, the maker's own first", () => {
  const first = {
    stripe: "com.stripe/mcp",
    notion: "com.notion/mcp",
    github: "io.github.github/github-mcp-server",
    grafana: "io.github.grafana/mcp-grafana",
    mongodb: "io.github.mongodb-js/mongodb-mcp-server",
  };
  for (const word of ["slack", "github", "stripe", "notion", "postgres", "mongodb", "grafana"]) {
    const r = registrySearch(fixture, word);
    assert.equal(r.status, 200, word);
    assert.equal(r.body.query, word);
    assert.equal(r.body.registry, "https://registry.modelcontextprotocol.io");
    assert.equal(r.body.off, false);
    assert.deepEqual(r.body.copy, fixture.copy, "the copy that was searched");
    assert.deepEqual(Object.keys(r.body).sort(), ["copy", "more", "off", "query", "registry", "results"]);
    assert.ok(r.body.results.length >= 3, word + " has " + r.body.results.length);
    assert.ok(r.body.results.length <= REGISTRY_CAP, word);
    if (first[word]) assert.equal(r.body.results[0].name, first[word], word);
  }
  const slack = registrySearch(fixture, "slack").body;
  assert.ok(slack.results.some((e) => e.way?.kind === "remote") && slack.results.some((e) => e.way && e.way.kind !== "remote"), "web addresses and programs");
  assert.ok(slack.results.some((e) => e.way?.needs.length), "one that leaves something to the owner");
  assert.equal(slack.more, false);
  assert.ok(registrySearch(fixture, "notion").body.results.some((e) => !e.way), "one that cannot be added is listed too");
  assert.equal(registrySearch(fixture, "github").body.more, true, "the copy had more for github");
});

test("a search matches the name or the title, whatever the case", () => {
  assert.deepEqual(registrySearch(fixture, "  SLACK ").body.results, registrySearch(fixture, "slack").body.results);
  assert.deepEqual(registrySearch(fixture, "no-such-server-anywhere").body.results, []);
  assert.equal(registrySearch(fixture, "no-such-server-anywhere").body.more, false);
  assert.equal(registryScore({ name: "io.github.someone/notes", title: "Notes" }, "github"), 0, "io.github. is the registry's prefix, not a match");
  assert.equal(registryScore({ name: "io.github.github/github-mcp-server", title: "GitHub" }, "github"), 2);
  assert.equal(registryScore({ name: "com.stripe/mcp", title: "Payments" }, "stripe"), 1, "the publisher's part of the name");
});

test("several words: every word must match", () => {
  const names = (q) => registrySearch(fixture, q).body.results.map((e) => e.name);
  assert.deepEqual(names("slack pulse"), ["com.pulsemcp/slack"]);
  assert.deepEqual(names("pulse   SLACK"), ["com.pulsemcp/slack"], "any order, any spacing, any case");
  assert.deepEqual(names("slack grafana"), [], "no entry has both");
  const both = names("slack mcp");
  assert.ok(both.length >= 3 && both.length < names("slack").length, "a second word narrows it");
  for (const name of both) assert.ok(names("slack").includes(name), name);
  assert.equal(registrySearch(fixture, " slack   mcp ").body.query, "slack mcp", "the query is said as it was searched");
  assert.equal(registryMatch({ name: "com.pulsemcp/slack", title: "Slack" }, ["slack", "pulse"]), 1, "the weakest word decides");
  assert.equal(registryMatch({ name: "com.pulsemcp/slack", title: "Slack" }, ["slack", "nothing"]), 0);
  assert.equal(registryMatch({ name: "com.pulsemcp/slack", title: "Slack" }, []), 0);
});

test("two characters are enough; fewer is refused in the hub's error shape", () => {
  assert.equal(REGISTRY_MIN, 2);
  for (const q of ["", "s", "  s  ", null, undefined]) {
    const r = registrySearch(fixture, q);
    assert.equal(r.status, 400, String(q));
    assert.deepEqual(Object.keys(r.body).sort(), ERROR_KEYS);
  }
  const two = registrySearch(fixture, "sl");
  assert.equal(two.status, 200);
  assert.deepEqual(two.body.results, registrySearch(fixture, "slack").body.results, "sl finds what slack finds here");
  assert.equal(registrySearch(fixture, "s3").status, 200, "a two-character name such as s3 is searched for");
  assert.equal(registrySearch(fixture, "db").body.results[0].name, "io.github.mongodb-js/mongodb-mcp-server");
});

test("without q the hub says what copy is here, and nothing else", () => {
  const here_ = registryStatus(fixture);
  assert.deepEqual(here_, { status: 200, body: { off: false, registry: "https://registry.modelcontextprotocol.io", copy: fixture.copy } });
  assert.deepEqual(Object.keys(fixture.copy).sort(), COPY_KEYS);
  assert.ok(Number.isInteger(fixture.copy.count) && fixture.copy.count > 10000, "tens of thousands of servers");
  assert.ok(!Number.isNaN(Date.parse(fixture.copy.built_at)) && !Number.isNaN(Date.parse(fixture.copy.checked_at)));
  assert.ok(Date.parse(fixture.copy.checked_at) >= Date.parse(fixture.copy.built_at), "looked for after it was built");
  assert.equal(fixture.copy.stale, false);
  assert.equal(fixture.copy.note, "");
  // No copy on this computer yet: the first search downloads it.
  assert.deepEqual(registryStatus(fixture, "", false).body, { off: false, registry: fixture.registry, copy: null });
  // The answer is its own: changing it does not change the fixture.
  here_.body.copy.count = 1;
  assert.equal(fixture.copy.count, 66412);
});

test("a copy that could not be renewed says so, and is still searched", () => {
  const stale = registryCopy(fixture, "stale");
  assert.equal(stale.stale, true);
  assert.equal(stale.note, "github.com could not be reached.");
  assert.equal(stale.count, fixture.copy.count);
  assert.deepEqual(registryStatus(fixture, "stale").body.copy, stale);
  const found = registrySearch(fixture, "slack", "stale");
  assert.equal(found.status, 200);
  assert.deepEqual(found.body.copy, stale);
  assert.deepEqual(found.body.results, registrySearch(fixture, "slack").body.results);
  assert.equal(fixture.copy.stale, false, "the fixture itself is not changed");
});

test("a lookup switched off answers off with no results", () => {
  assert.deepEqual(registrySearch(fixture, "slack", "off"), { status: 200, body: { query: "slack", registry: fixture.registry, off: true, copy: null, results: [], more: false } });
  assert.equal(registryStatus(fixture, "off").body.off, true);
  assert.equal(registryEntry(fixture, "com.stripe/mcp", "off").status, 400);
});

test("no copy here and none to be had answers 502, naming github.com and not the registry", () => {
  assert.equal(registryStatus(fixture, "down").body.copy, null, "there is no copy to describe");
  const down = registrySearch(fixture, "slack", "down");
  assert.equal(down.status, 502);
  assert.deepEqual(Object.keys(down.body).sort(), ERROR_KEYS);
  assert.match(down.body.error, /Hive's copy of the MCP registry could not be downloaded/);
  assert.match(down.body.why, /github\.com could not be reached/);
  assert.doesNotMatch(JSON.stringify(down.body), /registry\.modelcontextprotocol\.io/, "the registry itself is never asked");
  assert.equal(registryEntry(fixture, "com.stripe/mcp", "down").status, 502);
});

test("reading an entry answers what the hub answered when it asked that server", () => {
  const read = (name) => registryEntry(fixture, name);
  const listed = (name) => fixture.entries.find((e) => e.name === name);

  // It asks you to sign in once.
  const slack = read("ai.waystation/slack");
  assert.equal(slack.status, 200);
  assert.deepEqual(slack.body, fixture.picked["ai.waystation/slack"]);
  assert.equal(slack.body.probe, "oauth");
  assert.equal(slack.body.entry.way.auth, "oauth");
  assert.equal(slack.body.entry.way.secret, "", "a sign-in has no secret to keep");
  assert.match(slack.body.entry.way.add, / --auth oauth /);
  assert.equal(slack.body.entry.way.after, "hive mcp login slack");
  assert.equal(read("com.insightfulpipe/stripe").body.entry.way.after, "hive mcp login stripe-insightfulpipe");
  // The saved entry itself is not changed by a read, and an answer is its own.
  assert.equal(listed("ai.waystation/slack").way.auth, "none");
  slack.body.entry.way.auth = "changed";
  assert.equal(fixture.picked["ai.waystation/slack"].entry.way.auth, "oauth");

  // It wants a token: a bearer token, named in Hive's words.
  const token = read("ai.wakeshift/slackline").body;
  assert.equal(token.probe, "token");
  assert.equal(token.entry.way.auth, "bearer");
  assert.equal(token.entry.way.secret, "A token for slackline.wakeshift.ai");
  assert.equal(token.entry.way.secret_says, "", "its publisher says nothing of it");
  assert.match(token.entry.way.add, / --auth bearer --secret keychain:\/\/hive\/slackline /);

  // The same, with what the publisher says of the token beside Hive's words.
  const card = read("com.githubcard/mcp").body;
  assert.equal(card.probe, "token");
  assert.equal(card.entry.way.auth, "bearer");
  assert.equal(card.entry.way.secret, "A token for githubcard.com");
  assert.match(card.entry.way.secret_says, /an API key from https:\/\/githubcard\.com\/dashboard/);
  assert.equal(listed("com.githubcard/mcp").way.secret_says, "", "the listing does not say it: it shows once the entry is read");

  // It did not answer: filled in as listed.
  const unreached = read("co.opensay/slack-mcp").body;
  assert.equal(unreached.probe, "unreached");
  assert.deepEqual(unreached.entry, listed("co.opensay/slack-mcp"));
});

test("an entry that is not asked is answered as it is listed; an unknown name is a 404", () => {
  const program = registryEntry(fixture, "com.pulsemcp/slack");
  assert.deepEqual(program.body, { entry: fixture.entries.find((e) => e.name === "com.pulsemcp/slack"), probe: "" });
  program.body.entry.title = "changed";
  assert.equal(fixture.entries.find((e) => e.name === "com.pulsemcp/slack").title, "Slack", "the answer is its own");
  // One Hive cannot start.
  const unfit = fixture.entries.find((e) => !e.way);
  assert.deepEqual(registryEntry(fixture, unfit.name).body, { entry: unfit, probe: "" });
  // A web address whose entry names how it signs in.
  const named = fixture.entries.find((e) => e.way?.kind === "remote" && e.way.auth !== "none");
  assert.ok(!(named.name in fixture.picked), named.name);
  assert.deepEqual(registryEntry(fixture, named.name).body, { entry: named, probe: "" });
  // Every entry answers, and only those the hub asked say what it found.
  for (const e of fixture.entries) {
    const r = registryEntry(fixture, e.name);
    assert.equal(r.status, 200, e.name);
    assert.equal(r.body.entry.name, e.name);
    assert.equal(r.body.probe, fixture.probes[e.name] ?? "", e.name);
  }
  const none = registryEntry(fixture, "com.example/nothing");
  assert.equal(none.status, 404);
  assert.deepEqual(Object.keys(none.body).sort(), ERROR_KEYS);
});

async function withMock(env, fn) {
  const port = 20000 + Math.floor(Math.random() * 20000);
  const child = spawn(process.execPath, [join(here, "server.mjs")], {
    env: { ...process.env, HIVE_HUB_PORT: String(port), MOCK_DELAY_MS: "0", MOCK_JOIN: "off", ...env },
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

test("the mock hub serves the three routes as GET, beside mcp", async () => {
  await withMock({ MOCK_REGISTRY: "", MOCK_REGISTRY_COPY: "" }, async (api) => {
    const status = await fetch(api + "mcp-registry");
    assert.equal(status.status, 200);
    assert.deepEqual(await status.json(), { off: false, registry: "https://registry.modelcontextprotocol.io", copy: fixture.copy });

    const search = await fetch(api + "mcp-registry?q=stripe");
    assert.equal(search.status, 200);
    const found = await search.json();
    assert.equal(found.results[0].name, "com.stripe/mcp");
    assert.equal(found.more, true);
    assert.deepEqual(found.copy, fixture.copy);

    assert.equal((await fetch(api + "mcp-registry?q=s3")).status, 200, "two characters are searched for");
    const several = await (await fetch(api + "mcp-registry?q=" + encodeURIComponent("slack pulse"))).json();
    assert.deepEqual(several.results.map((e) => e.name), ["com.pulsemcp/slack"]);

    for (const q of ["?q=s", "?q=", "?q=%20%20"]) {
      const short = await fetch(api + "mcp-registry" + q);
      assert.equal(short.status, 400, q);
      assert.deepEqual(Object.keys(await short.json()).sort(), ERROR_KEYS);
    }

    const entry = await fetch(api + "mcp-registry/entry?name=" + encodeURIComponent("ai.waystation/slack"));
    assert.equal(entry.status, 200);
    assert.deepEqual(await entry.json(), fixture.picked["ai.waystation/slack"]);
    const program = await (await fetch(api + "mcp-registry/entry?name=" + encodeURIComponent("io.github.AlterAIDev/stripe-mcp"))).json();
    assert.equal(program.probe, "");
    assert.equal(program.entry.way.secret, "The value of ALTER_AGENT_API_KEY");
    assert.ok(program.entry.way.secret_says);

    assert.equal((await fetch(api + "mcp-registry/entry?name=nope")).status, 404);
    assert.equal((await fetch(api + "mcp-registry/other")).status, 404);
    // The saved tools' own route still answers.
    assert.equal((await fetch(api + "mcp")).status, 200);
  });
});

test("started with no copy, the first search downloads it once and later ones answer at once", async () => {
  assert.equal(REGISTRY_DOWNLOAD_MS, 1500, "long enough to be seen and pictured");
  await withMock({ MOCK_REGISTRY: "", MOCK_REGISTRY_COPY: "none", MOCK_REGISTRY_COPY_MS: "400" }, async (api) => {
    const before = await (await fetch(api + "mcp-registry")).json();
    assert.deepEqual(before, { off: false, registry: fixture.registry, copy: null });
    // Asking what copy is here downloads nothing.
    assert.equal((await (await fetch(api + "mcp-registry")).json()).copy, null);
    // Words too short are refused at once and download nothing either.
    assert.equal((await fetch(api + "mcp-registry?q=s")).status, 400);
    assert.equal((await (await fetch(api + "mcp-registry")).json()).copy, null);

    // Two searches at the same time wait for the one download.
    const t0 = Date.now();
    const [first, second] = await Promise.all([fetch(api + "mcp-registry?q=slack"), fetch(api + "mcp-registry?q=grafana")]);
    const took = Date.now() - t0;
    assert.ok(took >= 350, "the first search waits for the download: " + took + " ms");
    assert.ok(took < 1500, "both searches share it: " + took + " ms");
    const a = await first.json();
    assert.deepEqual(a.copy, fixture.copy, "the answer names the copy that is now here");
    assert.equal(a.results.length, 11);
    assert.equal((await second.json()).results[0].name, "io.github.grafana/mcp-grafana");

    assert.deepEqual((await (await fetch(api + "mcp-registry")).json()).copy, fixture.copy, "the copy is here now");
    const t1 = Date.now();
    assert.equal((await fetch(api + "mcp-registry?q=notion")).status, 200);
    assert.ok(Date.now() - t1 < 300, "a later search answers at once");
  });
});

test("the mock hub can stand for a lookup that is off, a stale copy, or no copy to be had", async () => {
  await withMock({ MOCK_REGISTRY: "off", MOCK_REGISTRY_COPY: "none", MOCK_REGISTRY_COPY_MS: "2000" }, async (api) => {
    assert.equal((await (await fetch(api + "mcp-registry")).json()).off, true);
    const t0 = Date.now();
    const r = await (await fetch(api + "mcp-registry?q=slack")).json();
    assert.equal(r.off, true);
    assert.deepEqual(r.results, []);
    assert.ok(Date.now() - t0 < 1000, "switched off, nothing is downloaded");
  });
  await withMock({ MOCK_REGISTRY: "stale", MOCK_REGISTRY_COPY: "" }, async (api) => {
    const copy = (await (await fetch(api + "mcp-registry")).json()).copy;
    assert.equal(copy.stale, true);
    assert.ok(copy.note);
    const r = await (await fetch(api + "mcp-registry?q=slack")).json();
    assert.equal(r.copy.stale, true);
    assert.equal(r.results.length, 11, "the old copy is still searched");
  });
  await withMock({ MOCK_REGISTRY: "down", MOCK_REGISTRY_COPY: "" }, async (api) => {
    assert.equal((await (await fetch(api + "mcp-registry")).json()).copy, null);
    const r = await fetch(api + "mcp-registry?q=slack");
    assert.equal(r.status, 502);
    const body = await r.json();
    assert.match(body.error, /could not be downloaded/);
    assert.ok(body.why);
  });
});
