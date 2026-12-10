import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { MCP_PRESETS, WORK_PRESETS_NEED, WORK_PRESETS_NEED_LINK, formFromPreset, presetAccess, presetFromSuggestion, presetsFor, toolChoices } from "./mcp-presets.ts";

const suggestion = (over = {}) => ({
  project: "demo-app",
  name: "sentry",
  title: "Sentry (demo-app)",
  about: "The errors demo-app reports.",
  docs: "https://docs.sentry.io/product/sentry-mcp/",
  why: "demo-app ships @sentry/node",
  transport: "http",
  command: "",
  args: [],
  url: "https://mcp.sentry.dev/mcp",
  auth: "oauth",
  auth_header: "",
  secret: "",
  scope: "project",
  add: "hive mcp add sentry",
  after: "",
  ...over,
});

test("the presets have unique names and everything a server needs to start", () => {
  const names = MCP_PRESETS.map((p) => p.name);
  assert.equal(new Set(names).size, names.length);
  for (const p of MCP_PRESETS) {
    assert.ok(p.title && p.about && p.docs.startsWith("https://"), p.name);
    if (p.transport === "stdio") assert.ok(p.command && !p.url, p.name);
    else assert.ok(p.url.startsWith("https://") && !p.command, p.name);
    // A secret is described exactly when the server signs in with one.
    assert.equal(p.secret !== "", p.auth !== "none" && p.auth !== "oauth", p.name);
  }
});

// The toolkit's catalogue as its Rust source states it: one object per
// `ToolPick { ... }` of `pub const TOOLS`, with every field a preset has.
// rustfmt may put a long value on the line after its field, so white space
// of any kind may follow the colon.
function toolkitCatalogue() {
  const source = readFileSync(new URL("../../../../crates/hive-runner/src/toolkit/tools.rs", import.meta.url), "utf8");
  const from = source.indexOf("pub const TOOLS: &[ToolPick] = &[");
  assert.ok(from > 0, "tools.rs still declares TOOLS");
  const list = source.slice(from, source.indexOf("\n];", from));
  const text = (entry, field) => {
    const m = entry.match(new RegExp(`\\n        ${field}:\\s*"((?:[^"\\\\]|\\\\.)*)",`));
    assert.ok(m, `a pick states its ${field}: ${entry.slice(0, 60)}`);
    return JSON.parse(`"${m[1]}"`);
  };
  return list.split("ToolPick {").slice(1).map((entry) => {
    const args = entry.match(/\n        args:\s*&\[([\s\S]*?)\],/);
    const shared = entry.match(/\n        shared:\s*(true|false),/);
    assert.ok(args && shared, `a pick states its args and shared: ${entry.slice(0, 60)}`);
    return {
      name: text(entry, "name"),
      title: text(entry, "title"),
      about: text(entry, "about"),
      docs: text(entry, "docs"),
      transport: text(entry, "transport"),
      command: text(entry, "command"),
      args: [...args[1].matchAll(/"((?:[^"\\]|\\.)*)"/g)].map((m) => JSON.parse(`"${m[1]}"`)),
      url: text(entry, "url"),
      auth: text(entry, "auth"),
      auth_header: text(entry, "auth_header"),
      secret: text(entry, "secret"),
      shared: shared[1] === "true",
      mode: text(entry, "mode"),
    };
  });
}

// In the toolkit's catalogue and not offered here, each for a reason; a pick
// that leaves this list goes into MCP_PRESETS at its place in the catalogue.
const TOOLKIT_ONLY = {
  // It is started with Docker, which the Mac of the 2026-12-09 trials lacks.
  terraform: "not tried: it needs Docker",
};

test("the presets say and start what the toolkit's catalogue does, in its order", () => {
  const catalogue = toolkitCatalogue();
  assert.ok(catalogue.length >= 54, `the catalogue was read whole: ${catalogue.length} picks`);
  for (const name of Object.keys(TOOLKIT_ONLY)) {
    assert.ok(catalogue.some((t) => t.name === name), `${name} is still in the catalogue`);
    assert.ok(!MCP_PRESETS.some((p) => p.name === name), `${name} is left out here: ${TOOLKIT_ONLY[name]}`);
  }
  const offered = catalogue.filter((t) => !(t.name in TOOLKIT_ONLY));
  assert.deepEqual(MCP_PRESETS.map((p) => p.name), offered.map((t) => t.name));
  // Every field of a preset: the words the owner reads (title, about, docs,
  // secret) as much as what starts the server.
  const stated = ({ name, title, about, docs, transport, command, args, url, auth, auth_header, secret, shared, mode }) => ({ name, title, about, docs, transport, command, args, url, auth, auth_header, secret, shared, mode });
  for (const [i, t] of offered.entries()) assert.deepEqual(stated(MCP_PRESETS[i]), t, t.name);
});

test("the catalogue reader takes a value rustfmt moved to the next line", () => {
  // Not a line of tools.rs today; the pattern must not depend on that.
  const moved = '\n        about:\n            "A long sentence.",\n';
  const m = moved.match(new RegExp(`\\n        about:\\s*"((?:[^"\\\\]|\\\\.)*)",`));
  assert.equal(m && m[1], "A long sentence.");
});

test("prisma is the hosted server that signs in, and circleci is gone", () => {
  const prisma = MCP_PRESETS.find((p) => p.name === "prisma");
  assert.deepEqual([prisma.transport, prisma.url, prisma.auth, prisma.command, prisma.args, prisma.shared], ["http", "https://mcp.prisma.io/mcp", "oauth", "", [], false]);
  assert.equal(presetAccess(prisma), "Signs in once");
  assert.ok(!MCP_PRESETS.some((p) => p.name === "circleci"), "deprecated by its maker");
});

test("a pick whose maker offers a read-only start uses it", () => {
  const by = (name) => MCP_PRESETS.find((p) => p.name === name);
  assert.equal(by("azure").args.at(-1), "--read-only");
  assert.equal(by("angular").args.at(-1), "--read-only");
  assert.equal(by("neon").url, "https://mcp.neon.tech/mcp?readonly=true");
  assert.ok(by("mongodb").args.includes("--readOnly"));
  // The form keeps the address whole, query and all.
  assert.equal(formFromPreset(by("neon"), "demo-app").url, "https://mcp.neon.tech/mcp?readonly=true");
});

test("a preset names a variable exactly when its secret goes into one", () => {
  for (const p of MCP_PRESETS) assert.equal(p.auth_header !== "", p.auth === "env" || p.auth === "header", p.name);
  const mongodb = MCP_PRESETS.find((p) => p.name === "mongodb");
  assert.equal(mongodb.auth_header, "MDB_MCP_CONNECTION_STRING");
  assert.match(mongodb.secret, /^the connection string, mongodb:\/\//);
  assert.deepEqual(mongodb.args, ["-y", "mongodb-mcp-server@latest", "--readOnly"]);
  assert.equal(presetAccess(mongodb), "Needs a secret");
  assert.equal(presetAccess(MCP_PRESETS.find((p) => p.name === "neon")), "Signs in once");
  assert.equal(presetAccess(MCP_PRESETS.find((p) => p.name === "mslearn")), "No sign-in");
  assert.equal(presetAccess(MCP_PRESETS.find((p) => p.name === "shadcn")), "Runs here, no sign-in");
});

test("presetFromSuggestion keeps the suggestion's details, why and project", () => {
  const p = presetFromSuggestion(suggestion());
  assert.deepEqual(p, {
    name: "sentry",
    title: "Sentry (demo-app)",
    about: "The errors demo-app reports.",
    docs: "https://docs.sentry.io/product/sentry-mcp/",
    transport: "http",
    command: "",
    args: [],
    url: "https://mcp.sentry.dev/mcp",
    auth: "oauth",
    auth_header: "",
    secret: "",
    shared: false,
    mode: "code",
    why: "demo-app ships @sentry/node",
    project: "demo-app",
  });
  assert.equal(presetFromSuggestion(suggestion({ scope: "shared" })).shared, true);
});

test("toolChoices puts suggestions first, once per name, and drops what they override", () => {
  const { suggested, popular } = toolChoices(
    [suggestion(), suggestion({ project: "other", title: "Sentry again" }), suggestion({ name: "custom-db", title: "Custom DB" })],
    [],
  );
  assert.deepEqual(suggested.map((p) => [p.name, p.title]), [
    ["sentry", "Sentry (demo-app)"],
    ["custom-db", "Custom DB"],
  ]);
  assert.ok(!popular.some((p) => p.name === "sentry"), "the suggestion wins over the sentry preset");
  const code = presetsFor("code");
  assert.equal(popular.length, code.length - 1);
  assert.deepEqual(popular.map((p) => p.name), code.filter((p) => p.name !== "sentry").map((p) => p.name));
});

test("toolChoices leaves out every name already connected", () => {
  const { suggested, popular } = toolChoices([suggestion(), suggestion({ name: "custom-db" })], ["sentry", "github", "playwright"]);
  assert.deepEqual(suggested.map((p) => p.name), ["custom-db"]);
  const names = popular.map((p) => p.name);
  for (const gone of ["sentry", "github", "playwright"]) assert.ok(!names.includes(gone), gone);
  assert.equal(names.length, presetsFor("code").length - 3);
});

test("toolChoices with nothing suggested or taken offers every preset of the mode", () => {
  const { suggested, popular } = toolChoices([], []);
  assert.deepEqual(suggested, []);
  assert.deepEqual(popular, presetsFor("code"));
  assert.ok(popular.length > 10 && popular.every((p) => p.mode === "code"));
});

test("every preset is for Code or for Work, and each mode is offered its own", () => {
  for (const p of MCP_PRESETS) assert.ok(["code", "work", "both"].includes(p.mode), p.name);
  assert.equal(presetsFor("code").length + presetsFor("work").length, MCP_PRESETS.length);
  assert.ok(presetsFor("code").some((p) => p.name === "github"));
  assert.ok(!presetsFor("code").some((p) => p.mode === "work"));
  assert.ok(!presetsFor("work").some((p) => p.mode === "code"));
});

test("the Work presets are the ones proved on a Mac, each started with uvx and needing no sign-in", () => {
  const work = presetsFor("work");
  assert.deepEqual(work.map((p) => p.name), ["excel", "markitdown", "duckdb"]);
  for (const p of work) {
    assert.equal(p.transport, "stdio", p.name);
    assert.equal(p.command, "uvx", p.name);
    assert.equal(p.auth, "none", p.name);
    assert.equal(p.secret, "", p.name);
    assert.equal(p.shared, true, p.name);
    assert.equal(presetAccess(p), "Runs here, no sign-in");
  }
  assert.deepEqual(work[0].args, ["excel-mcp-server", "stdio"]);
  assert.deepEqual(work[1].args, ["markitdown-mcp"]);
  assert.deepEqual(work[2].args, ["mcp-server-motherduck", "--db-path", ":memory:", "--read-write"]);
  assert.match(WORK_PRESETS_NEED, /uvx/);
  assert.equal(WORK_PRESETS_NEED_LINK, "https://docs.astral.sh/uv/");
});

test("in Work nothing is suggested by a project and a connected tool drops out", () => {
  const { suggested, popular } = toolChoices([suggestion()], ["excel"], "work");
  assert.deepEqual(suggested, []);
  assert.deepEqual(popular.map((p) => p.name), ["markitdown", "duckdb"]);
});

test("a Work preset starts a form for Work with no project", () => {
  const excel = presetsFor("work")[0];
  const f = formFromPreset(excel, "demo-app");
  assert.equal(f.mode, "work");
  assert.equal(f.project, "");
  assert.equal(f.command, "uvx");
  assert.equal(f.args, "excel-mcp-server\nstdio");
});

test("presetAccess says how a preset signs in", () => {
  assert.equal(presetAccess({ auth: "oauth", transport: "http" }), "Signs in once");
  assert.equal(presetAccess({ auth: "none", transport: "stdio" }), "Runs here, no sign-in");
  assert.equal(presetAccess({ auth: "none", transport: "http" }), "No sign-in");
  assert.equal(presetAccess({ auth: "env", transport: "stdio" }), "Needs a secret");
  assert.equal(presetAccess({ auth: "bearer", transport: "http" }), "Needs a secret");
});

test("formFromPreset starts the details step with the preset's server", () => {
  const playwright = MCP_PRESETS.find((p) => p.name === "playwright");
  assert.deepEqual(formFromPreset(playwright, "demo-app"), {
    name: "playwright",
    project: "",
    mode: "code",
    transport: "stdio",
    command: "npx",
    args: "-y\n@playwright/mcp@latest",
    url: "",
    auth: "none",
    auth_header: "",
    note: playwright.about,
  });
});

test("formFromPreset scopes a per-project preset to its own project, else the one given", () => {
  const postgres = MCP_PRESETS.find((p) => p.name === "postgres");
  assert.equal(postgres.shared, false);
  assert.equal(formFromPreset(postgres, "demo-app").project, "demo-app");
  assert.equal(formFromPreset(postgres).project, "");
  assert.equal(formFromPreset(postgres, "demo-app").auth_header, "DATABASE_URI");
  const suggested = presetFromSuggestion(suggestion());
  assert.equal(formFromPreset(suggested, "elsewhere").project, "demo-app");
  assert.equal(formFromPreset({ ...suggested, project: "" }, "elsewhere").project, "elsewhere");
});
