//! The tool connections hive knows how to suggest: well-known MCP servers,
//! each with the signal in a checkout that calls for it. A pick with no
//! signal is in the catalog for the hub's "more tools" list but is never
//! suggested on its own.
//!
//! A pick is for one kind of work (`mode`): `code` for a project's agents,
//! `work` for desk work on the owner's files in work sessions. The work
//! picks have no signal - a checkout says nothing about spreadsheets - and
//! the console offers them on its Tools page in Work. Each was run on a Mac
//! through `hive mcp connect|tools|call` before it was listed (a workbook
//! made, written, charted and read back; a PDF, a .docx and a .pptx read;
//! totals over a CSV), so a pick here starts.
//!
//! The twenty-nine code picks from `mslearn` on were added on 2026-12-09,
//! each tried the same way first: one with no sign-in connected and listed
//! its tools, one that signs in found its authorization server, registered
//! hive there and printed the sign-in address (the sign-in itself is the
//! owner's), one that takes a secret started and listed its tools with a
//! made-up one. A server that registers no clients, wants an argument only
//! the owner knows, is deprecated by its maker, or does what agents already
//! do under hive's own rules (a shell, a fetch of any page) was left out.
//! Where the maker offers a read-only start (`azure`, `angular`, `neon`),
//! the pick uses it. Eight of them have a signal, and only where a
//! dependency names the product itself: an away owner gets a no-secret or
//! sign-in pick with a signal added unasked.
//!
//! `prisma` is the hosted server since the same day (the Prisma CLI's own
//! server went with Prisma 8); it works a Prisma workspace as its admin, so
//! no checkout asks for it.

use super::shape::Shape;
use serde::Serialize;

/// One MCP server hive can suggest, as `hive mcp add` would register it.
#[derive(Debug, Clone, Copy, Serialize)]
pub struct ToolPick {
    pub name: &'static str,
    pub title: &'static str,
    /// What agents get from it, in one line.
    pub about: &'static str,
    /// Where the server is documented.
    pub docs: &'static str,
    pub transport: &'static str,
    pub command: &'static str,
    pub args: &'static [&'static str],
    pub url: &'static str,
    pub auth: &'static str,
    /// The env variable or header the secret goes in, for `env` and `header`.
    pub auth_header: &'static str,
    /// What the secret is, for the owner; empty when the server needs none.
    pub secret: &'static str,
    /// For every project (the signal is about the owner's setup) or the one
    /// project the signal came from.
    pub shared: bool,
    /// Which kind of work it is for: `code`, `work` or `both`
    /// (`hive_store::MCP_MODES`).
    pub mode: &'static str,
    /// What a checkout shows when this server would help, in one sentence.
    #[serde(skip)]
    pub signal: fn(&Shape) -> Option<String>,
}

fn none(_: &Shape) -> Option<String> {
    None
}

pub const TOOLS: &[ToolPick] = &[
    ToolPick {
        name: "github",
        title: "GitHub",
        about: "Issues, pull requests, reviews, Actions runs and code search on GitHub, read and written as you.",
        docs: "https://github.com/github/github-mcp-server",
        transport: "http",
        command: "",
        args: &[],
        url: "https://api.githubcopilot.com/mcp/",
        auth: "oauth",
        auth_header: "",
        secret: "",
        shared: true,
        mode: "code",
        signal: |s| {
            (s.remote_host == "github.com")
                .then(|| "The remote is on github.com and no tool reaches it yet".to_string())
        },
    },
    ToolPick {
        name: "gitlab",
        title: "GitLab",
        about: "Issues, merge requests and pipelines on GitLab (18.3 or later), as you.",
        docs: "https://docs.gitlab.com/user/gitlab_duo/model_context_protocol/mcp_server/",
        transport: "http",
        command: "",
        args: &[],
        url: "https://gitlab.com/api/v4/mcp",
        auth: "oauth",
        auth_header: "",
        secret: "",
        shared: true,
        mode: "code",
        signal: |s| {
            (s.remote_host == "gitlab.com")
                .then(|| "The remote is on gitlab.com and no tool reaches it yet".to_string())
        },
    },
    ToolPick {
        name: "playwright",
        title: "Playwright browser",
        about: "A real browser: open the app, click through it, read the page and take screenshots, so UI work is seen before it is called done.",
        docs: "https://github.com/microsoft/playwright-mcp",
        transport: "stdio",
        command: "npx",
        args: &["-y", "@playwright/mcp@latest"],
        url: "",
        auth: "none",
        auth_header: "",
        secret: "",
        shared: true,
        mode: "code",
        signal: |s| {
            if s.dep_any(&["@playwright/test", "playwright"])
                || s.has_any(&[
                    "playwright.config.ts",
                    "playwright.config.js",
                    "playwright.config.mjs",
                ])
            {
                return Some(
                    "Playwright is already a dependency, and no tool gives agents a browser".into(),
                );
            }
            s.ui.as_ref().map(|ui| format!("It ships a user interface ({ui}) and no tool gives agents a browser to look at it"))
        },
    },
    ToolPick {
        name: "context7",
        title: "Context7 docs",
        about: "Current documentation and code examples for the libraries this project depends on, so agents stop guessing at APIs. Works without a key; one raises the rate limit.",
        docs: "https://github.com/upstash/context7",
        transport: "http",
        command: "",
        args: &[],
        url: "https://mcp.context7.com/mcp",
        auth: "none",
        auth_header: "",
        secret: "",
        shared: true,
        mode: "code",
        signal: |s| {
            (s.deps.len() >= 3).then(|| format!("It depends on {} packages and no tool gives agents their current documentation", s.deps.len()))
        },
    },
    ToolPick {
        name: "postgres",
        title: "Postgres",
        about: "Reads the schema, explains query plans and runs read-only SQL against the project's database.",
        docs: "https://github.com/crystaldba/postgres-mcp",
        transport: "stdio",
        command: "uvx",
        args: &["postgres-mcp", "--access-mode=restricted"],
        url: "",
        auth: "env",
        auth_header: "DATABASE_URI",
        secret: "the database URL, postgresql://user:password@host/db",
        shared: false,
        mode: "code",
        signal: |s| {
            const DEPS: &[&str] = &[
                "pg",
                "postgres",
                "tokio-postgres",
                "sqlx",
                "diesel",
                "sea-orm",
                "psycopg",
                "psycopg2",
                "psycopg2-binary",
                "asyncpg",
                "github.com/jackc/pgx/v5",
                "github.com/jackc/pgx/v4",
                "github.com/lib/pq",
            ];
            if let Some(d) = DEPS.iter().find(|d| s.dep(d)) {
                return Some(format!(
                    "It talks to Postgres ({d}) and no tool lets agents read the schema or a query plan"
                ));
            }
            s.compose_postgres.then(|| {
                format!(
                    "{} runs a postgres service and no tool lets agents read its schema",
                    s.compose_file().unwrap_or("compose")
                )
            })
        },
    },
    ToolPick {
        name: "prisma",
        title: "Prisma",
        about: "Prisma Postgres databases, Prisma Compute apps and Object Storage in the Prisma workspace you sign into, as its admin: agents can run SQL, restore backups and delete databases.",
        docs: "https://www.prisma.io/docs/ai/tools/mcp-server",
        transport: "http",
        command: "",
        args: &[],
        url: "https://mcp.prisma.io/mcp",
        auth: "oauth",
        auth_header: "",
        secret: "",
        shared: false,
        mode: "code",
        // No signal: a checkout that uses the Prisma ORM says nothing about a
        // Prisma workspace, and this server works that workspace as its admin.
        signal: none,
    },
    ToolPick {
        name: "supabase",
        title: "Supabase",
        about: "Tables, SQL, migrations, edge functions and logs of the project's Supabase project, as you.",
        docs: "https://github.com/supabase-community/supabase-mcp",
        transport: "http",
        command: "",
        args: &[],
        url: "https://mcp.supabase.com/mcp",
        auth: "oauth",
        auth_header: "",
        secret: "",
        shared: false,
        mode: "code",
        signal: |s| {
            (s.has("supabase")
                || s.dep_any(&["@supabase/supabase-js", "@supabase/ssr", "supabase"]))
            .then(|| "It is built on Supabase and no tool reaches that project".to_string())
        },
    },
    ToolPick {
        name: "firebase",
        title: "Firebase",
        about: "Firestore, Auth, Hosting and the rest of a Firebase project, as the account the Firebase CLI is signed into on this computer: agents can deploy and create projects.",
        docs: "https://firebase.google.com/docs/cli/mcp-server",
        transport: "stdio",
        command: "npx",
        args: &["-y", "firebase-tools@latest", "mcp"],
        url: "",
        auth: "none",
        auth_header: "",
        secret: "",
        shared: false,
        mode: "code",
        signal: |s| {
            (s.has("firebase.json") || s.dep_any(&["firebase", "firebase-admin", "firebase_core"]))
                .then(|| "It is built on Firebase and no tool reaches that project".to_string())
        },
    },
    ToolPick {
        name: "stripe",
        title: "Stripe",
        about: "Customers, payments, subscriptions and the Stripe docs, from the account you sign into (test mode first).",
        docs: "https://docs.stripe.com/mcp",
        transport: "http",
        command: "",
        args: &[],
        url: "https://mcp.stripe.com",
        auth: "oauth",
        auth_header: "",
        secret: "",
        shared: false,
        mode: "code",
        signal: |s| {
            s.dep_any(&[
                "stripe",
                "@stripe/stripe-js",
                "@stripe/react-stripe-js",
                "async-stripe",
                "stripe/stripe-php",
                "github.com/stripe/stripe-go",
            ])
            .then(|| "It takes payments with Stripe and no tool reaches that account".to_string())
        },
    },
    ToolPick {
        name: "sentry",
        title: "Sentry",
        about: "Issues, stack traces and releases from Sentry, so a fix starts from the real error.",
        docs: "https://docs.sentry.io/product/sentry-mcp/",
        transport: "http",
        command: "",
        args: &[],
        url: "https://mcp.sentry.dev/mcp",
        auth: "oauth",
        auth_header: "",
        secret: "",
        shared: false,
        mode: "code",
        signal: |s| {
            (s.dep_prefix("@sentry/")
                || s.dep_any(&[
                    "sentry-sdk",
                    "sentry",
                    "sentry-ruby",
                    "sentry-rails",
                    "sentry/sentry",
                    "github.com/getsentry/sentry-go",
                ]))
            .then(|| "It reports errors to Sentry and no tool lets agents read them".to_string())
        },
    },
    ToolPick {
        name: "vercel",
        title: "Vercel",
        about: "Deployments, build logs and project settings on Vercel, as you.",
        docs: "https://vercel.com/docs/mcp/vercel-mcp",
        transport: "http",
        command: "",
        args: &[],
        url: "https://mcp.vercel.com",
        auth: "oauth",
        auth_header: "",
        secret: "",
        shared: false,
        mode: "code",
        signal: |s| {
            (s.has("vercel.json")
                || s.dep_any(&[
                    "vercel",
                    "@vercel/analytics",
                    "@vercel/blob",
                    "@vercel/kv",
                    "@vercel/postgres",
                ]))
            .then(|| {
                "It deploys to Vercel and no tool lets agents read its deployments".to_string()
            })
        },
    },
    ToolPick {
        name: "cloudflare",
        title: "Cloudflare",
        about: "Workers, KV, D1, R2, logs and the Cloudflare docs, as you.",
        docs: "https://github.com/cloudflare/mcp-server-cloudflare",
        transport: "http",
        command: "",
        args: &[],
        url: "https://mcp.cloudflare.com/mcp",
        auth: "oauth",
        auth_header: "",
        secret: "",
        shared: false,
        mode: "code",
        signal: |s| {
            (s.has_any(&["wrangler.toml", "wrangler.json", "wrangler.jsonc"])
                || s.dep_any(&["wrangler", "@cloudflare/workers-types"]))
            .then(|| "It runs on Cloudflare Workers and no tool reaches that account".to_string())
        },
    },
    ToolPick {
        name: "aws-knowledge",
        title: "AWS knowledge",
        about: "AWS documentation, API references and architecture guidance from AWS's own server; it never touches your account.",
        docs: "https://github.com/awslabs/mcp",
        transport: "http",
        command: "",
        args: &[],
        url: "https://knowledge-mcp.global.api.aws",
        auth: "none",
        auth_header: "",
        secret: "",
        shared: true,
        mode: "code",
        signal: |s| {
            let by_file = s.first_of(&["cdk.json", "serverless.yml", "samconfig.toml"]);
            let by_dep = s.dep_prefix("@aws-sdk/")
                || s.dep_prefix("github.com/aws/")
                || s.dep_any(&[
                    "aws-cdk-lib",
                    "boto3",
                    "aws-sdk",
                    "aws-config",
                    "aws-sdk-s3",
                ]);
            match (by_file, by_dep) {
                (Some(f), _) => Some(format!(
                    "{f} says it runs on AWS and no tool gives agents the AWS docs"
                )),
                (None, true) => {
                    Some("It uses the AWS SDK and no tool gives agents the AWS docs".into())
                }
                _ => None,
            }
        },
    },
    ToolPick {
        name: "terraform",
        title: "Terraform registry",
        about: "Provider and module documentation from the Terraform registry while writing HCL. Needs Docker on this machine.",
        docs: "https://github.com/hashicorp/terraform-mcp-server",
        transport: "stdio",
        command: "docker",
        args: &["run", "-i", "--rm", "hashicorp/terraform-mcp-server"],
        url: "",
        auth: "none",
        auth_header: "",
        secret: "",
        shared: false,
        mode: "code",
        signal: |s| {
            s.has_any(&["*.tf", "terraform"]).then(|| {
                "It has Terraform files and no tool gives agents the provider docs".to_string()
            })
        },
    },
    ToolPick {
        name: "kubernetes",
        title: "Kubernetes",
        about: "Acts on the cluster kubectl already points at, with kubectl's own access: agents can apply, delete and run commands in pods, and read logs and events.",
        docs: "https://github.com/Flux159/mcp-server-kubernetes",
        transport: "stdio",
        command: "npx",
        args: &["-y", "mcp-server-kubernetes"],
        url: "",
        auth: "none",
        auth_header: "",
        secret: "",
        shared: false,
        mode: "code",
        signal: |s| {
            s.first_of(&["k8s", "kubernetes", "Chart.yaml", "charts", "helm"]).map(|f| format!("{f} describes a Kubernetes deployment and no tool lets agents read the cluster"))
        },
    },
    ToolPick {
        name: "huggingface",
        title: "Hugging Face",
        about: "Models, datasets, Spaces and papers on the Hugging Face Hub.",
        docs: "https://huggingface.co/settings/mcp",
        transport: "http",
        command: "",
        args: &[],
        url: "https://huggingface.co/mcp",
        auth: "none",
        auth_header: "",
        secret: "",
        shared: true,
        mode: "code",
        signal: |s| {
            (s.dep_prefix("@huggingface/")
                || s.dep_any(&[
                    "transformers",
                    "datasets",
                    "huggingface-hub",
                    "tokenizers",
                    "candle-core",
                    "sentence-transformers",
                ]))
            .then(|| "It works with Hugging Face models and no tool reaches the Hub".to_string())
        },
    },
    ToolPick {
        name: "shopify",
        title: "Shopify dev",
        about: "Shopify's API docs, GraphQL schemas and Polaris guidance while building the app or theme.",
        docs: "https://github.com/Shopify/dev-mcp",
        transport: "stdio",
        command: "npx",
        args: &["-y", "@shopify/dev-mcp@latest"],
        url: "",
        auth: "none",
        auth_header: "",
        secret: "",
        shared: false,
        mode: "code",
        signal: |s| {
            (s.has("shopify.app.toml") || s.dep_prefix("@shopify/")).then(|| {
                "It is a Shopify app and no tool gives agents Shopify's docs and schemas"
                    .to_string()
            })
        },
    },
    ToolPick {
        name: "chrome-devtools",
        title: "Chrome DevTools",
        about: "Chrome with DevTools open: performance traces, network and console, and the page itself.",
        docs: "https://github.com/ChromeDevTools/chrome-devtools-mcp",
        transport: "stdio",
        command: "npx",
        args: &["-y", "chrome-devtools-mcp@latest", "--headless"],
        url: "",
        auth: "none",
        auth_header: "",
        secret: "",
        shared: true,
        mode: "code",
        signal: none,
    },
    ToolPick {
        name: "linear",
        title: "Linear",
        about: "Issues, projects and cycles in Linear, as you.",
        docs: "https://linear.app/docs/mcp",
        transport: "http",
        command: "",
        args: &[],
        url: "https://mcp.linear.app/mcp",
        auth: "oauth",
        auth_header: "",
        secret: "",
        shared: true,
        mode: "code",
        signal: none,
    },
    ToolPick {
        name: "notion",
        title: "Notion",
        about: "Pages and databases in the Notion workspace you sign into.",
        docs: "https://developers.notion.com/docs/mcp",
        transport: "http",
        command: "",
        args: &[],
        url: "https://mcp.notion.com/mcp",
        auth: "oauth",
        auth_header: "",
        secret: "",
        shared: true,
        mode: "code",
        signal: none,
    },
    ToolPick {
        name: "figma",
        title: "Figma",
        about: "Design files and components from Figma, for building what was designed.",
        docs: "https://help.figma.com/hc/en-us/articles/32132100833559",
        transport: "http",
        command: "",
        args: &[],
        url: "https://mcp.figma.com/mcp",
        auth: "oauth",
        auth_header: "",
        secret: "",
        shared: true,
        mode: "code",
        signal: none,
    },
    ToolPick {
        name: "atlassian",
        title: "Jira and Confluence",
        about: "Jira issues and Confluence pages, as you.",
        docs: "https://www.atlassian.com/platform/remote-mcp-server",
        transport: "sse",
        command: "",
        args: &[],
        url: "https://mcp.atlassian.com/v1/sse",
        auth: "oauth",
        auth_header: "",
        secret: "",
        shared: true,
        mode: "code",
        signal: none,
    },
    // ----- added on 2026-12-09, each tried first (see the module comment) ---
    ToolPick {
        name: "mslearn",
        title: "Microsoft Learn docs",
        about: "Microsoft's own documentation and code samples for Azure, .NET, Microsoft 365 and the rest, searched and read as pages; it needs no account.",
        docs: "https://learn.microsoft.com/en-us/training/support/mcp",
        transport: "http",
        command: "",
        args: &[],
        url: "https://learn.microsoft.com/api/mcp",
        auth: "none",
        auth_header: "",
        secret: "",
        shared: true,
        mode: "code",
        signal: none,
    },
    ToolPick {
        name: "openai-docs",
        title: "OpenAI docs",
        about: "OpenAI's developer documentation and API reference, searched and read as pages; it never touches your account.",
        docs: "https://developers.openai.com/learn/docs-mcp",
        transport: "http",
        command: "",
        args: &[],
        url: "https://developers.openai.com/mcp",
        auth: "none",
        auth_header: "",
        secret: "",
        shared: true,
        mode: "code",
        signal: none,
    },
    ToolPick {
        name: "deepwiki",
        title: "DeepWiki",
        about: "Generated documentation of any public GitHub repository, and answers to questions about its code.",
        docs: "https://docs.devin.ai/work-with-devin/deepwiki-mcp",
        transport: "http",
        command: "",
        args: &[],
        url: "https://mcp.deepwiki.com/mcp",
        auth: "none",
        auth_header: "",
        secret: "",
        shared: true,
        mode: "code",
        signal: none,
    },
    ToolPick {
        name: "drawio",
        title: "draw.io diagrams",
        about: "Turns Mermaid, PlantUML or CSV into an editable draw.io diagram with a link to open it, and finds shapes in the draw.io library.",
        docs: "https://github.com/jgraph/drawio-mcp",
        transport: "http",
        command: "",
        args: &[],
        url: "https://mcp.draw.io/mcp",
        auth: "none",
        auth_header: "",
        secret: "",
        shared: true,
        mode: "code",
        signal: none,
    },
    ToolPick {
        name: "svelte",
        title: "Svelte docs",
        about: "The Svelte 5 and SvelteKit documentation, and a checker that names what to fix in a component; the component an agent checks is sent to svelte.dev.",
        docs: "https://svelte.dev/docs/ai/remote-setup",
        transport: "http",
        command: "",
        args: &[],
        url: "https://mcp.svelte.dev/mcp",
        auth: "none",
        auth_header: "",
        secret: "",
        shared: false,
        mode: "code",
        signal: |s| {
            (s.has("package.json") && s.dep_any(&["svelte", "@sveltejs/kit"])).then(|| {
                "It is built with Svelte and no tool gives agents the Svelte docs".to_string()
            })
        },
    },
    ToolPick {
        name: "astro-docs",
        title: "Astro docs",
        about: "Search over the official Astro documentation.",
        docs: "https://docs.astro.build/en/guides/build-with-ai/",
        transport: "http",
        command: "",
        args: &[],
        url: "https://mcp.docs.astro.build/mcp",
        auth: "none",
        auth_header: "",
        secret: "",
        shared: false,
        mode: "code",
        signal: |s| {
            (s.has("package.json") && s.dep("astro"))
                .then(|| "It is an Astro site and no tool gives agents the Astro docs".to_string())
        },
    },
    ToolPick {
        name: "nuxt",
        title: "Nuxt docs",
        about: "The Nuxt documentation, deployment guides, modules directory and release notes from nuxt.com; it can also turn code an agent sends it into a play.nuxt.com share link.",
        docs: "https://nuxt.com/docs/4.x/guide/ai/mcp",
        transport: "http",
        command: "",
        args: &[],
        url: "https://nuxt.com/mcp",
        auth: "none",
        auth_header: "",
        secret: "",
        shared: false,
        mode: "code",
        signal: |s| {
            (s.has("package.json") && s.dep("nuxt"))
                .then(|| "It is a Nuxt app and no tool gives agents the Nuxt docs".to_string())
        },
    },
    ToolPick {
        name: "angular",
        title: "Angular CLI",
        about: "Angular's documentation, examples and best practices, through the Angular CLI's own server.",
        docs: "https://angular.dev/ai/mcp",
        transport: "stdio",
        command: "npx",
        args: &["-y", "@angular/cli", "mcp", "--read-only"],
        url: "",
        auth: "none",
        auth_header: "",
        secret: "",
        shared: false,
        mode: "code",
        signal: |s| {
            s.dep("@angular/core").then(|| {
                "It is an Angular app and no tool gives agents Angular's docs and examples"
                    .to_string()
            })
        },
    },
    ToolPick {
        name: "next-devtools",
        title: "Next.js DevTools",
        about: "Runtime errors, routes and logs of any Next.js dev server (16 or later) running on this computer, the Next.js docs, and a browser it can drive.",
        docs: "https://github.com/vercel/next-devtools-mcp",
        transport: "stdio",
        command: "npx",
        args: &["-y", "next-devtools-mcp@latest"],
        url: "",
        auth: "none",
        auth_header: "",
        secret: "",
        shared: false,
        mode: "code",
        signal: none,
    },
    ToolPick {
        name: "shadcn",
        title: "shadcn/ui",
        about: "Components, blocks and examples from shadcn/ui and other registries, with the command that adds each to the project.",
        docs: "https://ui.shadcn.com/docs/mcp",
        transport: "stdio",
        command: "npx",
        args: &["-y", "shadcn@latest", "mcp"],
        url: "",
        auth: "none",
        auth_header: "",
        secret: "",
        shared: false,
        mode: "code",
        signal: none,
    },
    ToolPick {
        name: "xcodebuild",
        title: "Xcode builds (MobileBuildMCP)",
        about: "Builds, runs and tests an Xcode project on this Mac's simulators (it starts them and opens Simulator), and reads build settings, screenshots and test coverage; needs Xcode here.",
        docs: "https://github.com/getsentry/MobileBuildMCP",
        transport: "stdio",
        command: "npx",
        args: &["-y", "mobilebuildmcp@latest", "mcp"],
        url: "",
        auth: "none",
        auth_header: "",
        secret: "",
        shared: false,
        mode: "code",
        signal: none,
    },
    ToolPick {
        name: "expo",
        title: "Expo",
        about: "Your Expo account, as you: agents can start EAS builds and billed cloud simulators, submit builds to the app stores and answer store reviews in public (Expo wants a paid plan); also the Expo docs.",
        docs: "https://docs.expo.dev/mcp/",
        transport: "http",
        command: "",
        args: &[],
        url: "https://mcp.expo.dev/mcp",
        auth: "oauth",
        auth_header: "",
        secret: "",
        shared: false,
        mode: "code",
        signal: none,
    },
    ToolPick {
        name: "azure",
        title: "Azure",
        about: "Reads Azure as the account az login is signed into on this computer: resource groups, storage, databases, logs and Key Vault secrets.",
        docs: "https://github.com/microsoft/mcp/tree/main/servers/Azure.Mcp.Server",
        transport: "stdio",
        command: "npx",
        args: &["-y", "@azure/mcp@latest", "server", "start", "--read-only"],
        url: "",
        auth: "none",
        auth_header: "",
        secret: "",
        shared: false,
        mode: "code",
        signal: none,
    },
    ToolPick {
        name: "netlify",
        title: "Netlify",
        about: "Projects and deploys on Netlify, as you.",
        docs: "https://docs.netlify.com/build/build-with-ai/agent-setup-guides/agent-setup-overview/#mcp-server-support",
        transport: "http",
        command: "",
        args: &[],
        url: "https://mcp.netlify.com/mcp",
        auth: "oauth",
        auth_header: "",
        secret: "",
        shared: false,
        mode: "code",
        signal: none,
    },
    ToolPick {
        name: "neon",
        title: "Neon",
        about: "Reads Neon Postgres as you, at Neon's read-only address: projects, branches, schemas and SELECT queries; Neon says it refuses writes there.",
        docs: "https://neon.com/docs/ai/neon-mcp-server",
        transport: "http",
        command: "",
        args: &[],
        url: "https://mcp.neon.tech/mcp?readonly=true",
        auth: "oauth",
        auth_header: "",
        secret: "",
        shared: false,
        mode: "code",
        signal: |s| {
            s.dep("@neondatabase/serverless")
                .then(|| "It talks to Neon (@neondatabase/serverless) and no tool reaches the Neon project".to_string())
        },
    },
    ToolPick {
        name: "planetscale",
        title: "PlanetScale",
        about: "Databases, branches, schema and query insights on PlanetScale, with the access you grant at sign-in.",
        docs: "https://planetscale.com/docs/mcp-server",
        transport: "http",
        command: "",
        args: &[],
        url: "https://mcp.pscale.dev/mcp/planetscale",
        auth: "oauth",
        auth_header: "",
        secret: "",
        shared: false,
        mode: "code",
        signal: none,
    },
    ToolPick {
        name: "mongodb",
        title: "MongoDB",
        about: "Reads the databases, collections, schemas and indexes of a MongoDB deployment and runs read-only queries and aggregations.",
        docs: "https://www.mongodb.com/docs/mcp-server/get-started/",
        transport: "stdio",
        command: "npx",
        args: &["-y", "mongodb-mcp-server@latest", "--readOnly"],
        url: "",
        auth: "env",
        auth_header: "MDB_MCP_CONNECTION_STRING",
        secret: "the connection string, mongodb://user:password@host/db",
        shared: false,
        mode: "code",
        signal: |s| {
            const DEPS: &[&str] = &[
                "mongodb",
                "pymongo",
                "go.mongodb.org/mongo-driver",
                "go.mongodb.org/mongo-driver/v2",
            ];
            DEPS.iter()
                .copied()
                .find(|d| s.dep(d))
                .or_else(|| (s.has("package.json") && s.dep("mongoose")).then_some("mongoose"))
                .map(|d| {
                    format!(
                        "It talks to MongoDB ({d}) and no tool lets agents read its collections"
                    )
                })
        },
    },
    ToolPick {
        name: "pinecone",
        title: "Pinecone",
        about: "Indexes in Pinecone: create, list and describe them, search and upsert records, and search the Pinecone docs.",
        docs: "https://docs.pinecone.io/guides/agents/mcp-server",
        transport: "stdio",
        command: "npx",
        args: &["-y", "@pinecone-database/mcp"],
        url: "",
        auth: "env",
        auth_header: "PINECONE_API_KEY",
        secret: "a Pinecone API key",
        shared: false,
        mode: "code",
        signal: none,
    },
    ToolPick {
        name: "clerk",
        title: "Clerk",
        about: "Every Clerk application in the workspace you sign into, as you: agents can manage users, change instance settings and domains, and create production instances; also Clerk SDK snippets.",
        docs: "https://clerk.com/docs/guides/ai/mcp/clerk-mcp-server",
        transport: "http",
        command: "",
        args: &[],
        url: "https://mcp.clerk.com/mcp",
        auth: "oauth",
        auth_header: "",
        secret: "",
        shared: false,
        mode: "code",
        signal: |s| {
            s.dep_prefix("@clerk/").then(|| {
                "It signs people in with Clerk and no tool reaches the Clerk application"
                    .to_string()
            })
        },
    },
    ToolPick {
        name: "posthog",
        title: "PostHog",
        about: "Insights, feature flags and experiments in PostHog, as you: agents can change them, and a changed flag reaches real users.",
        docs: "https://posthog.com/docs/model-context-protocol",
        transport: "http",
        command: "",
        args: &[],
        url: "https://mcp.posthog.com/mcp",
        auth: "oauth",
        auth_header: "",
        secret: "",
        shared: false,
        mode: "code",
        signal: |s| {
            s.dep_any(&["posthog-js", "posthog-node"]).then(|| {
                "It reports to PostHog and no tool lets agents read its insights and flags"
                    .to_string()
            })
        },
    },
    ToolPick {
        name: "buildkite",
        title: "Buildkite",
        about: "Pipelines, builds, jobs and their logs on Buildkite, as you.",
        docs: "https://buildkite.com/docs/apis/mcp-server",
        transport: "http",
        command: "",
        args: &[],
        url: "https://mcp.buildkite.com/mcp",
        auth: "oauth",
        auth_header: "",
        secret: "",
        shared: false,
        mode: "code",
        signal: none,
    },
    ToolPick {
        name: "resend",
        title: "Resend",
        about: "Sends email and broadcasts from your Resend account and manages its contacts, domains, templates, webhooks and API keys, through well over a hundred tools; a sending-access key keeps it to sending.",
        docs: "https://resend.com/docs/mcp-server",
        transport: "stdio",
        command: "npx",
        args: &["-y", "resend-mcp"],
        url: "",
        auth: "env",
        auth_header: "RESEND_API_KEY",
        secret: "a Resend API key (full access for every tool, or sending access to only send)",
        shared: false,
        mode: "code",
        signal: none,
    },
    ToolPick {
        name: "sanity",
        title: "Sanity",
        about: "Content, schemas and releases of a Sanity project: GROQ queries and document changes, as you.",
        docs: "https://www.sanity.io/docs/ai/mcp-server",
        transport: "http",
        command: "",
        args: &[],
        url: "https://mcp.sanity.io",
        auth: "oauth",
        auth_header: "",
        secret: "",
        shared: false,
        mode: "code",
        signal: none,
    },
    ToolPick {
        name: "webflow",
        title: "Webflow",
        about: "Sites, pages and CMS content in Webflow, on the sites you authorize at sign-in; the canvas tools need Webflow's Designer open with its Bridge App.",
        docs: "https://developers.webflow.com/mcp/reference/getting-started",
        transport: "http",
        command: "",
        args: &[],
        url: "https://mcp.webflow.com/mcp",
        auth: "oauth",
        auth_header: "",
        secret: "",
        shared: false,
        mode: "code",
        signal: none,
    },
    ToolPick {
        name: "wix",
        title: "Wix",
        about: "The Wix documentation, and API calls on the sites of the Wix account you sign into.",
        docs: "https://dev.wix.com/docs/sdk/articles/use-the-wix-mcp/about-the-wix-mcp",
        transport: "http",
        command: "",
        args: &[],
        url: "https://mcp.wix.com/mcp",
        auth: "oauth",
        auth_header: "",
        secret: "",
        shared: false,
        mode: "code",
        signal: none,
    },
    ToolPick {
        name: "clickup",
        title: "ClickUp",
        about: "Tasks, lists and docs in ClickUp, as you.",
        docs: "https://developer.clickup.com/docs/connect-an-ai-assistant-to-clickups-mcp-server",
        transport: "http",
        command: "",
        args: &[],
        url: "https://mcp.clickup.com/mcp",
        auth: "oauth",
        auth_header: "",
        secret: "",
        shared: true,
        mode: "code",
        signal: none,
    },
    ToolPick {
        name: "airtable",
        title: "Airtable",
        about: "Bases, tables and records in Airtable, as you.",
        docs: "https://support.airtable.com/articles/9897799762-using-the-airtable-mcp-server",
        transport: "http",
        command: "",
        args: &[],
        url: "https://mcp.airtable.com/mcp",
        auth: "oauth",
        auth_header: "",
        secret: "",
        shared: true,
        mode: "code",
        signal: none,
    },
    ToolPick {
        name: "todoist",
        title: "Todoist",
        about: "Tasks and projects in Todoist, as you.",
        docs: "https://developer.todoist.com/api/v1/#tag/Todoist-MCP",
        transport: "http",
        command: "",
        args: &[],
        url: "https://ai.todoist.net/mcp",
        auth: "oauth",
        auth_header: "",
        secret: "",
        shared: true,
        mode: "code",
        signal: none,
    },
    ToolPick {
        name: "shortcut",
        title: "Shortcut",
        about: "Stories and the rest of the work in the Shortcut workspace you sign into, as you; the sign-in asks for write and admin access.",
        docs: "https://mcp.shortcut.com/mcp",
        transport: "http",
        command: "",
        args: &[],
        url: "https://mcp.shortcut.com/mcp",
        auth: "oauth",
        auth_header: "",
        secret: "",
        shared: true,
        mode: "code",
        signal: none,
    },
    // ----- desk work (work sessions) -----------------------------------
    ToolPick {
        name: "excel",
        title: "Excel",
        about: "Excel workbooks on this computer: create them, read and write cells and formulas, format, add charts and pivot tables. Excel itself is not needed.",
        docs: "https://github.com/haris-musa/excel-mcp-server",
        transport: "stdio",
        command: "uvx",
        args: &["excel-mcp-server", "stdio"],
        url: "",
        auth: "none",
        auth_header: "",
        secret: "",
        shared: true,
        mode: "work",
        signal: none,
    },
    ToolPick {
        name: "markitdown",
        title: "Read documents (MarkItDown)",
        about: "Reads PDF, Word, Excel and PowerPoint files as text, so an agent can work with what they say. It only reads. The first start downloads about 700 MB.",
        docs: "https://github.com/microsoft/markitdown",
        transport: "stdio",
        command: "uvx",
        args: &["markitdown-mcp"],
        url: "",
        auth: "none",
        auth_header: "",
        secret: "",
        shared: true,
        mode: "work",
        signal: none,
    },
    ToolPick {
        name: "duckdb",
        title: "Data files (DuckDB)",
        about: "Totals, joins and filters over CSV, Excel and Parquet files with SQL, for data too big to read by eye.",
        docs: "https://github.com/motherduckdb/mcp-server-motherduck",
        transport: "stdio",
        command: "uvx",
        args: &[
            "mcp-server-motherduck",
            "--db-path",
            ":memory:",
            "--read-write",
        ],
        url: "",
        auth: "none",
        auth_header: "",
        secret: "",
        shared: true,
        mode: "work",
        signal: none,
    },
];

pub fn pick(name: &str) -> Option<&'static ToolPick> {
    TOOLS.iter().find(|t| t.name == name)
}

/// What the owner runs to register a pick for `project` (empty: every
/// project), and what follows it.
pub fn add_command(t: &ToolPick, project: &str) -> (String, String) {
    let mut cmd = format!("hive mcp add --name {} --transport {}", t.name, t.transport);
    if t.transport == "stdio" {
        cmd.push_str(&format!(" --command {}", t.command));
        for a in t.args {
            cmd.push_str(&format!(" --arg {}", crate::util::shell_quote(a)));
        }
    } else {
        // Quoted like an argument: an address with a query (`?readonly=true`)
        // is a pattern to zsh, which refuses the line when nothing matches.
        cmd.push_str(&format!(" --url {}", crate::util::shell_quote(t.url)));
    }
    if t.auth != "none" {
        cmd.push_str(&format!(" --auth {}", t.auth));
    }
    if !t.auth_header.is_empty() {
        cmd.push_str(&format!(" --auth-header {}", t.auth_header));
    }
    if !t.secret.is_empty() {
        cmd.push_str(" --secret keychain://hive/");
        cmd.push_str(t.name);
    }
    if t.mode != "code" {
        cmd.push_str(&format!(" --mode {}", t.mode));
    }
    if !t.shared && !project.is_empty() {
        cmd.push_str(&format!(" --project {project}"));
    }
    // The secret itself never goes through hive: it rests in the login
    // Keychain (or 1Password, with an op:// reference instead) and the
    // server reads it from there at call time.
    let after = match t.auth {
        "oauth" => format!("hive mcp login {}", t.name),
        _ if !t.secret.is_empty() => format!(
            "security add-generic-password -s hive -a {} -U -w '<{}>'   (macOS Keychain; or pass --secret op://VAULT/ITEM/FIELD instead)",
            t.name, t.secret
        ),
        _ => String::new(),
    };
    (cmd, after)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_names_are_slugs_and_unique() {
        let mut seen = std::collections::BTreeSet::new();
        for t in TOOLS {
            assert!(hive_store::is_slug(t.name), "{}", t.name);
            assert!(seen.insert(t.name), "duplicate {}", t.name);
            assert!(
                hive_store::MCP_TRANSPORTS.contains(&t.transport),
                "{}",
                t.name
            );
            let auth = hive_store::mcp_auth(t.auth).unwrap_or_else(|| panic!("{} auth", t.name));
            assert!(
                auth.transports.contains(&t.transport),
                "{} auth {} on {}",
                t.name,
                t.auth,
                t.transport
            );
            if t.transport == "stdio" {
                assert!(!t.command.is_empty() && t.url.is_empty(), "{}", t.name);
            } else {
                assert!(
                    t.url.starts_with("https://") && t.command.is_empty(),
                    "{}",
                    t.name
                );
            }
            assert!(
                !t.about.is_empty() && t.docs.starts_with("https://"),
                "{}",
                t.name
            );
            assert!(
                hive_store::MCP_MODES.iter().any(|m| m.name == t.mode),
                "{} mode {}",
                t.name,
                t.mode
            );
            if t.mode == "work" {
                // Desk work has no project and no checkout to read a
                // signal from, and a one-click add carries no secret.
                assert!(t.shared, "{} is for no single project", t.name);
                assert!(
                    (t.signal)(&Shape::default()).is_none(),
                    "{} is never suggested from a checkout",
                    t.name
                );
                assert_eq!(t.auth, "none", "{}", t.name);
            }
        }
    }

    #[test]
    fn the_work_picks_are_the_ones_proven_to_start() {
        let work: Vec<&str> = TOOLS
            .iter()
            .filter(|t| t.mode == "work")
            .map(|t| t.name)
            .collect();
        assert_eq!(work, ["excel", "markitdown", "duckdb"]);
        let (cmd, after) = add_command(pick("excel").unwrap(), "blog");
        assert_eq!(
            cmd,
            "hive mcp add --name excel --transport stdio --command uvx --arg excel-mcp-server --arg stdio --mode work"
        );
        assert!(after.is_empty());
        let (cmd, _) = add_command(pick("duckdb").unwrap(), "");
        assert_eq!(
            cmd,
            "hive mcp add --name duckdb --transport stdio --command uvx --arg mcp-server-motherduck --arg --db-path --arg :memory: --arg --read-write --mode work"
        );
        // markitdown is not pinned on purpose: its pinned pre-release
        // cannot be installed, the bare name can.
        assert_eq!(pick("markitdown").unwrap().args, ["markitdown-mcp"]);
        assert!(
            TOOLS
                .iter()
                .filter(|t| t.mode != "work")
                .all(|t| t.mode == "code"),
            "every other pick is a code tool"
        );
    }

    #[test]
    fn add_commands_follow_the_cli_usage() {
        let (cmd, after) = add_command(pick("github").unwrap(), "blog");
        assert_eq!(
            cmd,
            "hive mcp add --name github --transport http --url https://api.githubcopilot.com/mcp/ --auth oauth"
        );
        assert_eq!(after, "hive mcp login github");
        let (cmd, after) = add_command(pick("postgres").unwrap(), "blog");
        assert_eq!(
            cmd,
            "hive mcp add --name postgres --transport stdio --command uvx --arg postgres-mcp --arg --access-mode=restricted --auth env --auth-header DATABASE_URI --secret keychain://hive/postgres --project blog"
        );
        assert!(after.starts_with("security add-generic-password -s hive -a postgres"));
        let (cmd, after) = add_command(pick("playwright").unwrap(), "blog");
        assert_eq!(
            cmd,
            "hive mcp add --name playwright --transport stdio --command npx --arg -y --arg @playwright/mcp@latest"
        );
        assert!(after.is_empty());
        let (cmd, after) = add_command(pick("mongodb").unwrap(), "blog");
        assert_eq!(
            cmd,
            "hive mcp add --name mongodb --transport stdio --command npx --arg -y --arg mongodb-mcp-server@latest --arg --readOnly --auth env --auth-header MDB_MCP_CONNECTION_STRING --secret keychain://hive/mongodb --project blog"
        );
        assert!(after.starts_with("security add-generic-password -s hive -a mongodb"));
        let (cmd, after) = add_command(pick("neon").unwrap(), "blog");
        assert_eq!(
            cmd,
            "hive mcp add --name neon --transport http --url 'https://mcp.neon.tech/mcp?readonly=true' --auth oauth --project blog"
        );
        assert_eq!(after, "hive mcp login neon");
        let (cmd, after) = add_command(pick("mslearn").unwrap(), "blog");
        assert_eq!(
            cmd,
            "hive mcp add --name mslearn --transport http --url https://learn.microsoft.com/api/mcp"
        );
        assert!(after.is_empty());
    }

    fn shape(files: &[&str], deps: &[&str]) -> Shape {
        Shape {
            files: files.iter().map(|f| f.to_string()).collect(),
            deps: deps.iter().map(|d| d.to_string()).collect(),
            ..Shape::default()
        }
    }

    fn why(name: &str, s: &Shape) -> Option<String> {
        (pick(name).unwrap().signal)(s)
    }

    /// The picks added on 2026-12-09 that a checkout can ask for.
    const SIGNALLED: &[&str] = &[
        "svelte",
        "astro-docs",
        "nuxt",
        "angular",
        "neon",
        "mongodb",
        "clerk",
        "posthog",
    ];

    #[test]
    fn a_new_pick_is_suggested_only_by_a_package_that_names_its_product() {
        for (name, dep, word) in [
            ("svelte", "svelte", "Svelte"),
            ("svelte", "@sveltejs/kit", "Svelte"),
            ("astro-docs", "astro", "Astro"),
            ("nuxt", "nuxt", "Nuxt"),
            ("angular", "@angular/core", "Angular"),
            ("neon", "@neondatabase/serverless", "Neon"),
            ("mongodb", "mongodb", "(mongodb)"),
            ("mongodb", "mongoose", "(mongoose)"),
            ("clerk", "@clerk/nextjs", "Clerk"),
            ("posthog", "posthog-js", "PostHog"),
            ("posthog", "posthog-node", "PostHog"),
        ] {
            let said = why(name, &shape(&["package.json"], &[dep]))
                .unwrap_or_else(|| panic!("{name} says nothing about {dep}"));
            assert!(said.contains(word), "{name}: {said}");
        }
        assert!(why("mongodb", &shape(&["pyproject.toml"], &["pymongo"])).is_some());
        // A short name is a crate or a Python package too: with no
        // package.json beside it, it does not name the framework.
        for (name, dep) in [
            ("svelte", "svelte"),
            ("astro-docs", "astro"),
            ("nuxt", "nuxt"),
            ("mongodb", "mongoose"),
        ] {
            assert!(
                why(name, &shape(&["Cargo.toml"], &[dep])).is_none(),
                "{name} from a bare {dep}"
            );
        }
        // A neighbour's package is not the product.
        let near = shape(
            &["package.json"],
            &["pg", "react", "next", "posthog", "@angular/cli", "mongo"],
        );
        for name in SIGNALLED {
            assert!(why(name, &near).is_none(), "{name}");
        }
    }

    #[test]
    fn the_other_new_picks_are_never_suggested() {
        // Everything a busy JavaScript project might depend on, the makers'
        // own SDKs among it: a pick with no signal still says nothing, so
        // hive never adds it by itself.
        let busy = shape(
            &[
                "package.json",
                "vercel.json",
                "Dockerfile",
                ".github/workflows",
            ],
            &[
                "next",
                "react",
                "openai",
                "expo",
                "@azure/identity",
                "netlify-cli",
                "@planetscale/database",
                "@pinecone-database/pinecone",
                "resend",
                "@sanity/client",
                "webflow-api",
                "@wix/sdk",
                "airtable",
                "shadcn",
            ],
        );
        let from = TOOLS.iter().position(|t| t.name == "mslearn").unwrap();
        let added: Vec<&ToolPick> = TOOLS[from..].iter().filter(|t| t.mode == "code").collect();
        assert!(added.len() >= 29, "{} picks from mslearn on", added.len());
        // A pick added later with a signal of its own is named in SIGNALLED
        // on purpose, or this fails for it.
        for t in added.iter().filter(|t| !SIGNALLED.contains(&t.name)) {
            assert!((t.signal)(&busy).is_none(), "{}", t.name);
            assert!((t.signal)(&Shape::default()).is_none(), "{}", t.name);
        }
        for name in SIGNALLED {
            assert!(why(name, &Shape::default()).is_none(), "{name}");
        }
    }

    #[test]
    fn prisma_is_the_hosted_server_and_no_checkout_asks_for_it() {
        let t = pick("prisma").unwrap();
        assert_eq!(
            (t.transport, t.url, t.auth),
            ("http", "https://mcp.prisma.io/mcp", "oauth")
        );
        assert!(t.command.is_empty() && t.args.is_empty() && !t.shared);
        // It works the owner's Prisma workspace as its admin: a schema file
        // or the ORM as a dependency is no reason to add it unasked.
        let uses_prisma = shape(
            &["package.json", "prisma/schema.prisma", "prisma/migrations"],
            &["prisma", "@prisma/client"],
        );
        assert!(why("prisma", &uses_prisma).is_none());
        let (cmd, after) = add_command(t, "blog");
        assert_eq!(
            cmd,
            "hive mcp add --name prisma --transport http --url https://mcp.prisma.io/mcp --auth oauth --project blog"
        );
        assert_eq!(after, "hive mcp login prisma");
    }

    #[test]
    fn the_picks_with_a_read_only_start_use_it() {
        assert_eq!(pick("azure").unwrap().args.last(), Some(&"--read-only"));
        assert_eq!(pick("angular").unwrap().args.last(), Some(&"--read-only"));
        assert!(pick("neon").unwrap().url.ends_with("?readonly=true"));
        assert!(pick("mongodb").unwrap().args.contains(&"--readOnly"));
        assert!(pick("circleci").is_none(), "deprecated by its maker");
    }
}
