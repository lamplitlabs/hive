// Well-known tools (MCP servers) the Add a tool wizard offers as a start,
// with everything but the secret filled in. The list mirrors the toolkit's
// catalogue in crates/hive-runner/src/toolkit/tools.rs (the hub's GET
// toolkit lists only the names and words of that catalogue, so the details
// that start a server live here too); a project's own suggestions from GET
// toolkit come first and win over a preset of the same name. A test holds
// the two lists together - same servers, same order, same words, started
// the same way - and names the one pick of the catalogue that is not
// offered here. No React and no `@/` imports, so `node --test` can load it.

import type { McpAuth, McpMode, McpTransport, ToolSuggestion } from "./api";
import type { McpForm } from "./mcp";

export interface McpPreset {
  name: string;
  title: string;
  about: string;
  docs: string;
  transport: McpTransport;
  command: string;
  args: string[];
  url: string;
  auth: McpAuth;
  auth_header: string;
  // What the secret is, in words; "" when the server needs none.
  secret: string;
  // For every project, or for one.
  shared: boolean;
  // Which kind of work it is for: a Code preset is offered in Code, a Work
  // preset in Work.
  mode: McpMode;
  // Why it is offered (a project's suggestion), or "".
  why?: string;
  project?: string;
}

export const MCP_PRESETS: McpPreset[] = [
  { name: "github", title: "GitHub", about: "Issues, pull requests, reviews, Actions runs and code search on GitHub, read and written as you.", docs: "https://github.com/github/github-mcp-server", transport: "http", command: "", args: [], url: "https://api.githubcopilot.com/mcp/", auth: "oauth", auth_header: "", secret: "", shared: true, mode: "code" },
  { name: "gitlab", title: "GitLab", about: "Issues, merge requests and pipelines on GitLab (18.3 or later), as you.", docs: "https://docs.gitlab.com/user/gitlab_duo/model_context_protocol/mcp_server/", transport: "http", command: "", args: [], url: "https://gitlab.com/api/v4/mcp", auth: "oauth", auth_header: "", secret: "", shared: true, mode: "code" },
  { name: "playwright", title: "Playwright browser", about: "A real browser: open the app, click through it, read the page and take screenshots, so UI work is seen before it is called done.", docs: "https://github.com/microsoft/playwright-mcp", transport: "stdio", command: "npx", args: ["-y", "@playwright/mcp@latest"], url: "", auth: "none", auth_header: "", secret: "", shared: true, mode: "code" },
  { name: "context7", title: "Context7 docs", about: "Current documentation and code examples for the libraries this project depends on, so agents stop guessing at APIs. Works without a key; one raises the rate limit.", docs: "https://github.com/upstash/context7", transport: "http", command: "", args: [], url: "https://mcp.context7.com/mcp", auth: "none", auth_header: "", secret: "", shared: true, mode: "code" },
  { name: "postgres", title: "Postgres", about: "Reads the schema, explains query plans and runs read-only SQL against the project's database.", docs: "https://github.com/crystaldba/postgres-mcp", transport: "stdio", command: "uvx", args: ["postgres-mcp", "--access-mode=restricted"], url: "", auth: "env", auth_header: "DATABASE_URI", secret: "the database URL, postgresql://user:password@host/db", shared: false, mode: "code" },
  { name: "prisma", title: "Prisma", about: "Prisma Postgres databases, Prisma Compute apps and Object Storage in the Prisma workspace you sign into, as its admin: agents can run SQL, restore backups and delete databases.", docs: "https://www.prisma.io/docs/ai/tools/mcp-server", transport: "http", command: "", args: [], url: "https://mcp.prisma.io/mcp", auth: "oauth", auth_header: "", secret: "", shared: false, mode: "code" },
  { name: "supabase", title: "Supabase", about: "Tables, SQL, migrations, edge functions and logs of the project's Supabase project, as you.", docs: "https://github.com/supabase-community/supabase-mcp", transport: "http", command: "", args: [], url: "https://mcp.supabase.com/mcp", auth: "oauth", auth_header: "", secret: "", shared: false, mode: "code" },
  { name: "firebase", title: "Firebase", about: "Firestore, Auth, Hosting and the rest of a Firebase project, as the account the Firebase CLI is signed into on this computer: agents can deploy and create projects.", docs: "https://firebase.google.com/docs/cli/mcp-server", transport: "stdio", command: "npx", args: ["-y", "firebase-tools@latest", "mcp"], url: "", auth: "none", auth_header: "", secret: "", shared: false, mode: "code" },
  { name: "stripe", title: "Stripe", about: "Customers, payments, subscriptions and the Stripe docs, from the account you sign into (test mode first).", docs: "https://docs.stripe.com/mcp", transport: "http", command: "", args: [], url: "https://mcp.stripe.com", auth: "oauth", auth_header: "", secret: "", shared: false, mode: "code" },
  { name: "sentry", title: "Sentry", about: "Issues, stack traces and releases from Sentry, so a fix starts from the real error.", docs: "https://docs.sentry.io/product/sentry-mcp/", transport: "http", command: "", args: [], url: "https://mcp.sentry.dev/mcp", auth: "oauth", auth_header: "", secret: "", shared: false, mode: "code" },
  { name: "vercel", title: "Vercel", about: "Deployments, build logs and project settings on Vercel, as you.", docs: "https://vercel.com/docs/mcp/vercel-mcp", transport: "http", command: "", args: [], url: "https://mcp.vercel.com", auth: "oauth", auth_header: "", secret: "", shared: false, mode: "code" },
  { name: "cloudflare", title: "Cloudflare", about: "Workers, KV, D1, R2, logs and the Cloudflare docs, as you.", docs: "https://github.com/cloudflare/mcp-server-cloudflare", transport: "http", command: "", args: [], url: "https://mcp.cloudflare.com/mcp", auth: "oauth", auth_header: "", secret: "", shared: false, mode: "code" },
  { name: "aws-knowledge", title: "AWS knowledge", about: "AWS documentation, API references and architecture guidance from AWS's own server; it never touches your account.", docs: "https://github.com/awslabs/mcp", transport: "http", command: "", args: [], url: "https://knowledge-mcp.global.api.aws", auth: "none", auth_header: "", secret: "", shared: true, mode: "code" },
  { name: "kubernetes", title: "Kubernetes", about: "Acts on the cluster kubectl already points at, with kubectl's own access: agents can apply, delete and run commands in pods, and read logs and events.", docs: "https://github.com/Flux159/mcp-server-kubernetes", transport: "stdio", command: "npx", args: ["-y", "mcp-server-kubernetes"], url: "", auth: "none", auth_header: "", secret: "", shared: false, mode: "code" },
  { name: "huggingface", title: "Hugging Face", about: "Models, datasets, Spaces and papers on the Hugging Face Hub.", docs: "https://huggingface.co/settings/mcp", transport: "http", command: "", args: [], url: "https://huggingface.co/mcp", auth: "none", auth_header: "", secret: "", shared: true, mode: "code" },
  { name: "shopify", title: "Shopify dev", about: "Shopify's API docs, GraphQL schemas and Polaris guidance while building the app or theme.", docs: "https://github.com/Shopify/dev-mcp", transport: "stdio", command: "npx", args: ["-y", "@shopify/dev-mcp@latest"], url: "", auth: "none", auth_header: "", secret: "", shared: false, mode: "code" },
  { name: "chrome-devtools", title: "Chrome DevTools", about: "Chrome with DevTools open: performance traces, network and console, and the page itself.", docs: "https://github.com/ChromeDevTools/chrome-devtools-mcp", transport: "stdio", command: "npx", args: ["-y", "chrome-devtools-mcp@latest", "--headless"], url: "", auth: "none", auth_header: "", secret: "", shared: true, mode: "code" },
  { name: "linear", title: "Linear", about: "Issues, projects and cycles in Linear, as you.", docs: "https://linear.app/docs/mcp", transport: "http", command: "", args: [], url: "https://mcp.linear.app/mcp", auth: "oauth", auth_header: "", secret: "", shared: true, mode: "code" },
  { name: "notion", title: "Notion", about: "Pages and databases in the Notion workspace you sign into.", docs: "https://developers.notion.com/docs/mcp", transport: "http", command: "", args: [], url: "https://mcp.notion.com/mcp", auth: "oauth", auth_header: "", secret: "", shared: true, mode: "code" },
  { name: "figma", title: "Figma", about: "Design files and components from Figma, for building what was designed.", docs: "https://help.figma.com/hc/en-us/articles/32132100833559", transport: "http", command: "", args: [], url: "https://mcp.figma.com/mcp", auth: "oauth", auth_header: "", secret: "", shared: true, mode: "code" },
  { name: "atlassian", title: "Jira and Confluence", about: "Jira issues and Confluence pages, as you.", docs: "https://www.atlassian.com/platform/remote-mcp-server", transport: "sse", command: "", args: [], url: "https://mcp.atlassian.com/v1/sse", auth: "oauth", auth_header: "", secret: "", shared: true, mode: "code" },
  // Added on 2026-12-09, each tried on a Mac through Hive's own MCP client
  // first: one with no sign-in connected and listed its tools, one that signs
  // in found its authorization server, registered Hive there and printed the
  // sign-in address (the sign-in itself is the owner's), one that takes a
  // secret started and listed its tools with a made-up one.
  { name: "mslearn", title: "Microsoft Learn docs", about: "Microsoft's own documentation and code samples for Azure, .NET, Microsoft 365 and the rest, searched and read as pages; it needs no account.", docs: "https://learn.microsoft.com/en-us/training/support/mcp", transport: "http", command: "", args: [], url: "https://learn.microsoft.com/api/mcp", auth: "none", auth_header: "", secret: "", shared: true, mode: "code" },
  { name: "openai-docs", title: "OpenAI docs", about: "OpenAI's developer documentation and API reference, searched and read as pages; it never touches your account.", docs: "https://developers.openai.com/learn/docs-mcp", transport: "http", command: "", args: [], url: "https://developers.openai.com/mcp", auth: "none", auth_header: "", secret: "", shared: true, mode: "code" },
  { name: "deepwiki", title: "DeepWiki", about: "Generated documentation of any public GitHub repository, and answers to questions about its code.", docs: "https://docs.devin.ai/work-with-devin/deepwiki-mcp", transport: "http", command: "", args: [], url: "https://mcp.deepwiki.com/mcp", auth: "none", auth_header: "", secret: "", shared: true, mode: "code" },
  { name: "drawio", title: "draw.io diagrams", about: "Turns Mermaid, PlantUML or CSV into an editable draw.io diagram with a link to open it, and finds shapes in the draw.io library.", docs: "https://github.com/jgraph/drawio-mcp", transport: "http", command: "", args: [], url: "https://mcp.draw.io/mcp", auth: "none", auth_header: "", secret: "", shared: true, mode: "code" },
  { name: "svelte", title: "Svelte docs", about: "The Svelte 5 and SvelteKit documentation, and a checker that names what to fix in a component; the component an agent checks is sent to svelte.dev.", docs: "https://svelte.dev/docs/ai/remote-setup", transport: "http", command: "", args: [], url: "https://mcp.svelte.dev/mcp", auth: "none", auth_header: "", secret: "", shared: false, mode: "code" },
  { name: "astro-docs", title: "Astro docs", about: "Search over the official Astro documentation.", docs: "https://docs.astro.build/en/guides/build-with-ai/", transport: "http", command: "", args: [], url: "https://mcp.docs.astro.build/mcp", auth: "none", auth_header: "", secret: "", shared: false, mode: "code" },
  { name: "nuxt", title: "Nuxt docs", about: "The Nuxt documentation, deployment guides, modules directory and release notes from nuxt.com; it can also turn code an agent sends it into a play.nuxt.com share link.", docs: "https://nuxt.com/docs/4.x/guide/ai/mcp", transport: "http", command: "", args: [], url: "https://nuxt.com/mcp", auth: "none", auth_header: "", secret: "", shared: false, mode: "code" },
  { name: "angular", title: "Angular CLI", about: "Angular's documentation, examples and best practices, through the Angular CLI's own server.", docs: "https://angular.dev/ai/mcp", transport: "stdio", command: "npx", args: ["-y", "@angular/cli", "mcp", "--read-only"], url: "", auth: "none", auth_header: "", secret: "", shared: false, mode: "code" },
  { name: "next-devtools", title: "Next.js DevTools", about: "Runtime errors, routes and logs of any Next.js dev server (16 or later) running on this computer, the Next.js docs, and a browser it can drive.", docs: "https://github.com/vercel/next-devtools-mcp", transport: "stdio", command: "npx", args: ["-y", "next-devtools-mcp@latest"], url: "", auth: "none", auth_header: "", secret: "", shared: false, mode: "code" },
  { name: "shadcn", title: "shadcn/ui", about: "Components, blocks and examples from shadcn/ui and other registries, with the command that adds each to the project.", docs: "https://ui.shadcn.com/docs/mcp", transport: "stdio", command: "npx", args: ["-y", "shadcn@latest", "mcp"], url: "", auth: "none", auth_header: "", secret: "", shared: false, mode: "code" },
  { name: "xcodebuild", title: "Xcode builds (MobileBuildMCP)", about: "Builds, runs and tests an Xcode project on this Mac's simulators (it starts them and opens Simulator), and reads build settings, screenshots and test coverage; needs Xcode here.", docs: "https://github.com/getsentry/MobileBuildMCP", transport: "stdio", command: "npx", args: ["-y", "mobilebuildmcp@latest", "mcp"], url: "", auth: "none", auth_header: "", secret: "", shared: false, mode: "code" },
  { name: "expo", title: "Expo", about: "Your Expo account, as you: agents can start EAS builds and billed cloud simulators, submit builds to the app stores and answer store reviews in public (Expo wants a paid plan); also the Expo docs.", docs: "https://docs.expo.dev/mcp/", transport: "http", command: "", args: [], url: "https://mcp.expo.dev/mcp", auth: "oauth", auth_header: "", secret: "", shared: false, mode: "code" },
  { name: "azure", title: "Azure", about: "Reads Azure as the account az login is signed into on this computer: resource groups, storage, databases, logs and Key Vault secrets.", docs: "https://github.com/microsoft/mcp/tree/main/servers/Azure.Mcp.Server", transport: "stdio", command: "npx", args: ["-y", "@azure/mcp@latest", "server", "start", "--read-only"], url: "", auth: "none", auth_header: "", secret: "", shared: false, mode: "code" },
  { name: "netlify", title: "Netlify", about: "Projects and deploys on Netlify, as you.", docs: "https://docs.netlify.com/build/build-with-ai/agent-setup-guides/agent-setup-overview/#mcp-server-support", transport: "http", command: "", args: [], url: "https://mcp.netlify.com/mcp", auth: "oauth", auth_header: "", secret: "", shared: false, mode: "code" },
  { name: "neon", title: "Neon", about: "Reads Neon Postgres as you, at Neon's read-only address: projects, branches, schemas and SELECT queries; Neon says it refuses writes there.", docs: "https://neon.com/docs/ai/neon-mcp-server", transport: "http", command: "", args: [], url: "https://mcp.neon.tech/mcp?readonly=true", auth: "oauth", auth_header: "", secret: "", shared: false, mode: "code" },
  { name: "planetscale", title: "PlanetScale", about: "Databases, branches, schema and query insights on PlanetScale, with the access you grant at sign-in.", docs: "https://planetscale.com/docs/mcp-server", transport: "http", command: "", args: [], url: "https://mcp.pscale.dev/mcp/planetscale", auth: "oauth", auth_header: "", secret: "", shared: false, mode: "code" },
  { name: "mongodb", title: "MongoDB", about: "Reads the databases, collections, schemas and indexes of a MongoDB deployment and runs read-only queries and aggregations.", docs: "https://www.mongodb.com/docs/mcp-server/get-started/", transport: "stdio", command: "npx", args: ["-y", "mongodb-mcp-server@latest", "--readOnly"], url: "", auth: "env", auth_header: "MDB_MCP_CONNECTION_STRING", secret: "the connection string, mongodb://user:password@host/db", shared: false, mode: "code" },
  { name: "pinecone", title: "Pinecone", about: "Indexes in Pinecone: create, list and describe them, search and upsert records, and search the Pinecone docs.", docs: "https://docs.pinecone.io/guides/agents/mcp-server", transport: "stdio", command: "npx", args: ["-y", "@pinecone-database/mcp"], url: "", auth: "env", auth_header: "PINECONE_API_KEY", secret: "a Pinecone API key", shared: false, mode: "code" },
  { name: "clerk", title: "Clerk", about: "Every Clerk application in the workspace you sign into, as you: agents can manage users, change instance settings and domains, and create production instances; also Clerk SDK snippets.", docs: "https://clerk.com/docs/guides/ai/mcp/clerk-mcp-server", transport: "http", command: "", args: [], url: "https://mcp.clerk.com/mcp", auth: "oauth", auth_header: "", secret: "", shared: false, mode: "code" },
  { name: "posthog", title: "PostHog", about: "Insights, feature flags and experiments in PostHog, as you: agents can change them, and a changed flag reaches real users.", docs: "https://posthog.com/docs/model-context-protocol", transport: "http", command: "", args: [], url: "https://mcp.posthog.com/mcp", auth: "oauth", auth_header: "", secret: "", shared: false, mode: "code" },
  { name: "buildkite", title: "Buildkite", about: "Pipelines, builds, jobs and their logs on Buildkite, as you.", docs: "https://buildkite.com/docs/apis/mcp-server", transport: "http", command: "", args: [], url: "https://mcp.buildkite.com/mcp", auth: "oauth", auth_header: "", secret: "", shared: false, mode: "code" },
  { name: "resend", title: "Resend", about: "Sends email and broadcasts from your Resend account and manages its contacts, domains, templates, webhooks and API keys, through well over a hundred tools; a sending-access key keeps it to sending.", docs: "https://resend.com/docs/mcp-server", transport: "stdio", command: "npx", args: ["-y", "resend-mcp"], url: "", auth: "env", auth_header: "RESEND_API_KEY", secret: "a Resend API key (full access for every tool, or sending access to only send)", shared: false, mode: "code" },
  { name: "sanity", title: "Sanity", about: "Content, schemas and releases of a Sanity project: GROQ queries and document changes, as you.", docs: "https://www.sanity.io/docs/ai/mcp-server", transport: "http", command: "", args: [], url: "https://mcp.sanity.io", auth: "oauth", auth_header: "", secret: "", shared: false, mode: "code" },
  { name: "webflow", title: "Webflow", about: "Sites, pages and CMS content in Webflow, on the sites you authorize at sign-in; the canvas tools need Webflow's Designer open with its Bridge App.", docs: "https://developers.webflow.com/mcp/reference/getting-started", transport: "http", command: "", args: [], url: "https://mcp.webflow.com/mcp", auth: "oauth", auth_header: "", secret: "", shared: false, mode: "code" },
  { name: "wix", title: "Wix", about: "The Wix documentation, and API calls on the sites of the Wix account you sign into.", docs: "https://dev.wix.com/docs/sdk/articles/use-the-wix-mcp/about-the-wix-mcp", transport: "http", command: "", args: [], url: "https://mcp.wix.com/mcp", auth: "oauth", auth_header: "", secret: "", shared: false, mode: "code" },
  { name: "clickup", title: "ClickUp", about: "Tasks, lists and docs in ClickUp, as you.", docs: "https://developer.clickup.com/docs/connect-an-ai-assistant-to-clickups-mcp-server", transport: "http", command: "", args: [], url: "https://mcp.clickup.com/mcp", auth: "oauth", auth_header: "", secret: "", shared: true, mode: "code" },
  { name: "airtable", title: "Airtable", about: "Bases, tables and records in Airtable, as you.", docs: "https://support.airtable.com/articles/9897799762-using-the-airtable-mcp-server", transport: "http", command: "", args: [], url: "https://mcp.airtable.com/mcp", auth: "oauth", auth_header: "", secret: "", shared: true, mode: "code" },
  { name: "todoist", title: "Todoist", about: "Tasks and projects in Todoist, as you.", docs: "https://developer.todoist.com/api/v1/#tag/Todoist-MCP", transport: "http", command: "", args: [], url: "https://ai.todoist.net/mcp", auth: "oauth", auth_header: "", secret: "", shared: true, mode: "code" },
  { name: "shortcut", title: "Shortcut", about: "Stories and the rest of the work in the Shortcut workspace you sign into, as you; the sign-in asks for write and admin access.", docs: "https://mcp.shortcut.com/mcp", transport: "http", command: "", args: [], url: "https://mcp.shortcut.com/mcp", auth: "oauth", auth_header: "", secret: "", shared: true, mode: "code" },
  // Work mode: tools for a person's files. Each was started and called on a
  // Mac through Hive's own MCP client before it was listed here; all three
  // are started with uvx (WORK_PRESETS_NEED).
  { name: "excel", title: "Excel", about: "Excel workbooks on this computer: create them, read and write cells and formulas, format, add charts and pivot tables. Excel itself is not needed.", docs: "https://github.com/haris-musa/excel-mcp-server", transport: "stdio", command: "uvx", args: ["excel-mcp-server", "stdio"], url: "", auth: "none", auth_header: "", secret: "", shared: true, mode: "work" },
  { name: "markitdown", title: "Read documents (MarkItDown)", about: "Reads PDF, Word, Excel and PowerPoint files as text, so an agent can work with what they say. It only reads. The first start downloads about 700 MB.", docs: "https://github.com/microsoft/markitdown", transport: "stdio", command: "uvx", args: ["markitdown-mcp"], url: "", auth: "none", auth_header: "", secret: "", shared: true, mode: "work" },
  { name: "duckdb", title: "Data files (DuckDB)", about: "Totals, joins and filters over CSV, Excel and Parquet files with SQL, for data too big to read by eye.", docs: "https://github.com/motherduckdb/mcp-server-motherduck", transport: "stdio", command: "uvx", args: ["mcp-server-motherduck", "--db-path", ":memory:", "--read-write"], url: "", auth: "none", auth_header: "", secret: "", shared: true, mode: "work" },
];

// A project's suggestion as a preset (it carries everything a preset does).
export function presetFromSuggestion(t: ToolSuggestion): McpPreset {
  return {
    name: t.name,
    title: t.title,
    about: t.about,
    docs: t.docs,
    transport: t.transport as McpTransport,
    command: t.command,
    args: t.args,
    url: t.url,
    auth: t.auth as McpAuth,
    auth_header: t.auth_header,
    secret: t.secret,
    shared: t.scope === "shared",
    // A project's suggestion is for work on that project.
    mode: "code",
    why: t.why,
    project: t.project,
  };
}

// The presets of one mode: Work's are offered in Work, the rest in Code. A
// preset for both would be offered in each.
export function presetsFor(mode: "code" | "work"): McpPreset[] {
  return MCP_PRESETS.filter((p) => p.mode === "both" || p.mode === mode);
}

// What the Work presets need on the machine, said once near them.
export const WORK_PRESETS_NEED = "These tools are started with uvx, a small program that comes with uv. If it is not on this computer yet, install uv first.";
export const WORK_PRESETS_NEED_LINK = "https://docs.astral.sh/uv/";

// The picker's list: the projects' suggestions first (one per name), then
// the presets they don't already cover; a name already connected drops out.
// In Work there are no projects, so nothing is suggested and only the Work
// presets are offered.
export function toolChoices(suggestions: ToolSuggestion[], taken: string[], mode: "code" | "work" = "code"): { suggested: McpPreset[]; popular: McpPreset[] } {
  const have = new Set(taken);
  const seen = new Set<string>();
  const suggested: McpPreset[] = [];
  for (const s of mode === "work" ? [] : suggestions) {
    if (have.has(s.name) || seen.has(s.name)) continue;
    seen.add(s.name);
    suggested.push(presetFromSuggestion(s));
  }
  const popular = presetsFor(mode).filter((p) => !have.has(p.name) && !seen.has(p.name));
  return { suggested, popular };
}

// How a preset signs in, in a couple of words, for its card.
export function presetAccess(p: Pick<McpPreset, "auth" | "transport">): string {
  if (p.auth === "oauth") return "Signs in once";
  if (p.auth === "none") return p.transport === "stdio" ? "Runs here, no sign-in" : "No sign-in";
  return "Needs a secret";
}

// The form a preset starts the details step with.
export function formFromPreset(p: McpPreset, project = ""): Partial<McpForm> {
  return {
    name: p.name,
    // A Work tool is for no single project.
    project: p.shared || p.mode === "work" ? "" : p.project || project,
    mode: p.mode,
    transport: p.transport,
    command: p.command,
    args: p.args.join("\n"),
    url: p.url,
    auth: p.auth,
    auth_header: p.auth_header,
    note: p.about,
  };
}
