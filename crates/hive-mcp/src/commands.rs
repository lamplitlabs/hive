use crate::client::{self, Client, ToolInfo};
use crate::registry;
use anyhow::{Result, anyhow};
use hive_cli::{Command, Context, FlagSet};
use hive_store::{McpServer, McpServerInput, McpServerPatch, Skill, SkillInput, SkillPatch, Store};
use serde::Serialize;
use serde_json::Value;
use std::collections::BTreeMap;
use std::io::{IsTerminal, Read, Write};
use std::sync::{Mutex, Once};
use std::time::Duration;

static REGISTER: Once = Once::new();
static STDIN_BUF: Mutex<Option<Vec<u8>>> = Mutex::new(None);
/// How long reading one credential may take (the hub uses the same).
pub const RESOLVER_TIMEOUT: Duration = Duration::from_secs(15);

pub fn set_stdin_for_tests(data: Option<Vec<u8>>) {
    *STDIN_BUF.lock().expect("stdin lock poisoned") = data;
}

#[derive(Serialize)]
struct ServerOut<'a> {
    server: &'a McpServer,
}

#[derive(Serialize)]
struct ServersOut<'a> {
    servers: &'a [McpServer],
}

#[derive(Serialize)]
struct ConnectOut<'a> {
    server: &'a McpServer,
    info: &'a client::ServerInfo,
    tools: &'a [ToolInfo],
}

#[derive(Serialize)]
struct ToolsOut<'a> {
    server: &'a str,
    tools: &'a [ToolInfo],
}

#[derive(Serialize)]
struct CallOut<'a> {
    server: &'a str,
    tool: &'a str,
    is_error: bool,
    text: &'a str,
    content: &'a [Value],
    #[serde(skip_serializing_if = "Value::is_null")]
    structured: &'a Value,
}

#[derive(Serialize)]
struct ResourcesOut<'a> {
    server: &'a str,
    resources: &'a [client::ResourceInfo],
}

#[derive(Serialize)]
struct ReadOut<'a> {
    server: &'a str,
    uri: &'a str,
    text: &'a str,
    contents: &'a [Value],
}

#[derive(Serialize)]
struct LoginOut<'a> {
    server: &'a str,
    issuer: &'a str,
    client_id: &'a str,
    registered: bool,
    /// The client is one Hive carries; `client_label` says what the
    /// provider's consent page called it.
    built_in: bool,
    client_label: &'a str,
    scope: &'a str,
    expires_at: u64,
    has_refresh_token: bool,
    grant_file: &'a str,
}

#[derive(Serialize)]
struct LogoutOut<'a> {
    server: &'a str,
    had_grant: bool,
    revoked: bool,
    note: &'a str,
}

#[derive(Serialize)]
struct SkillOut<'a> {
    skill: &'a Skill,
    /// How to use a skill another project's repository keeps; absent for
    /// the project's own and the shared ones.
    #[serde(skip_serializing_if = "Option::is_none")]
    note: Option<String>,
}

/// The note above a skill that `project` reads from another project's
/// repository; `None` for its own and the shared ones.
fn borrowed_note(k: &Skill, project: &str) -> Option<String> {
    if !k.borrowed_by(project) {
        return None;
    }
    let read_file = if k.names_support_files() {
        format!("`hive skill file {} PATH`", k.name)
    } else {
        String::new()
    };
    Some(hive_store::borrowed_skill_note(&k.project, &read_file))
}

#[derive(Serialize)]
struct SkillsOut<'a> {
    skills: &'a [Skill],
}

pub fn register() {
    REGISTER.call_once(|| {
        hive_cli::register(Command { name:"mcp".into(), group:"agents".into(), summary:"MCP servers agents can call: add, list, show, update, enable, disable, login, logout, connect, tools, call, resources, read, search, registry".into(), usage:"hive mcp add --name N --transport stdio|http|sse (--command CMD [--arg A]... | --url U) [--auth none|bearer|basic|header|query|env|oauth] [--auth-header NAME] [--secret REF] [--env K=V]... [--project P] [--mode code|work|both] [--note TEXT]\nhive mcp list [--project P] [--json]\nhive mcp show N|MCP-NNN [--json]\nhive mcp update N|MCP-NNN [--name N] [--transport T] [--command CMD] [--arg A]... [--url U] [--auth A] [--auth-header NAME] [--secret REF] [--env K=V]... [--note TEXT] [--project P] [--mode code|work|both]\nhive mcp enable|disable N|MCP-NNN\nhive mcp login N [--client-id ID [--client-secret REF]] [--flow code|device] [--scope S] [--redirect-port N] [--no-browser] [--json]   (auth oauth: sign in once, in a browser or with a code)\nhive mcp logout N [--json]               (auth oauth: revoke and forget the tokens)\nhive mcp connect N [--json]              (initialize + tools/list; records the check)\nhive mcp tools N [--json]\nhive mcp call N TOOL [--args JSON | stdin] [--json]   (exit 1 when the tool reports an error)\nhive mcp resources N [--json]\nhive mcp read N URI [--json]\nhive mcp search WORDS... [--limit N] [--json]   (looks in Hive's copy of the MCP registry, on this machine)\nhive mcp registry show NAME [--no-probe] [--json]   (one entry of the copy, and the hive mcp add line for it)\nhive mcp registry status [--json] | update [--json]   (the copy this machine holds; fetch a newer one now)\nhive mcp registry build --out DIR [--previous DIR] [--source URL] [--full] [--force] [--json]   (the nightly job's: read the registry, write an index)\n\nThe secret is a hive_cred reference, never the value: op://VAULT/ITEM/FIELD, keychain://SERVICE/ACCOUNT or file:///ABSOLUTE/PATH. For basic auth it resolves to user:password. Env values may be references too.\n\nauth oauth (http, sse) takes no secret: hive mcp login N finds the server's authorization server, registers Hive as a client when the server allows it, signs in through your browser (OAuth 2.1, PKCE) and keeps the tokens in ~/.hive/secrets/mcp-oauth/, refreshing them itself. A provider that registers no clients (GitHub) signs in through a public client Hive carries - the GitHub CLI's app, the one github-models uses - with the device flow: Hive shows a code to type on github.com, where the page asks you to authorize GitHub CLI; nothing to register. --client-id and --client-secret are for a client you registered with the provider by hand instead; --redirect-port fixes the loopback port such a client was registered with. When the provider offers the device flow (RFC 8628) your client needs no secret and no port (--flow device, the default for such a client). The hub's Connections page runs the same sign-in from the browser.\n\nA server is for every project unless --project P names the one project that may use it; the project of your shell (HIVE_PROJECT) does not narrow it. A project's own server replaces a shared one with the same name.\n\nsearch and registry: the MCP registry (registry.modelcontextprotocol.io) is the public list of MCP servers; anyone can publish there, and Hive has tried none of them. Hive does not ask the registry on your behalf - the registry asks apps not to. It keeps its own copy (the setting mcp.registry names where it comes from, off switches it off), fetched at most once a day, and searches it here, so the words you search for are sent nowhere. search lists the matches, a server whose publisher is named so first; each line names the publisher the registry verified (a domain, or a GitHub account). registry show NAME prints one entry with the hive mcp add line for it; for a web address it asks that server how it signs in (--no-probe does not). Nothing is added until you run that line. registry build is what the nightly job runs.\n\n--mode says which kind of work may use the server: code (the default) is a project's agents, the fleet's jobs and code sessions; work is desk work on your files (spreadsheets, documents, slides, mail) in work sessions, and belongs to no project; both is either. list shows a work server with `work` under PROJECT and one for both with `* +work`.".into(), aliases:vec![], no_store:false, read_only:false, raw:false, run:run_mcp, flags:Some(mcp_flags) });
        hive_cli::register(Command { name:"skill".into(), group:"agents".into(), summary:"skills shared between agents - a setup, a debugging recipe, a check: add, list, show, file, update, enable, disable".into(), usage:"hive skill add --name N --description D (--file F | --body TEXT | stdin) [--project P]\nhive skill list [--project P] [--json]\nhive skill show N|SKILL-NNN [--json]      (prints the body)\nhive skill file N|SKILL-NNN PATH [--json] (prints a file a repository keeps beside the skill)\nhive skill update N|SKILL-NNN [--name N] [--description D] [--file F | --body TEXT | stdin] [--project P]\nhive skill enable|disable N|SKILL-NNN\n\nA skill is for every project unless --project P names the one project that may use it; the project of your shell (HIVE_PROJECT) does not narrow it. A skill a project's repository keeps (a SKILL.md folder on its default branch) is offered to every project too: list shows it with * and the keeping project under BY, and in another project show prints it under a note - use it as a method, with your own project's paths, commands and settings. A name is unique as one project sees it (its own skills plus the shared ones), so two projects may each keep a `release`; a project's own skill of a name takes the place of another project's there, and by name show and update look from your shell's project first and ask for the id when several projects use it.".into(), aliases:vec![], no_store:false, read_only:false, raw:false, run:run_skill, flags:Some(skill_flags) });
    });
}

fn mcp_flags(fs: &mut FlagSet) {
    fs.string_var("name", "", "the server's name, a slug (add, update)");
    scope_flag(fs, "server");
    fs.string_var("transport", "", "stdio, http or sse (add, update)");
    fs.string_var(
        "mode",
        "",
        "which work may use the server: code (default; a project's agents), work (desk work on your files, in work sessions) or both (add, update)",
    );
    fs.string_var("command", "", "stdio: the program to run (add, update)");
    fs.strings_var(
        "arg",
        "stdio: one `argument` of the command; repeat for more (update: --arg '' clears them)",
    );
    fs.string_var("url", "", "http, sse: the server's address (add, update)");
    fs.string_var(
        "auth",
        "",
        "none, bearer, basic, header, query, env or oauth (add, update; default none)",
    );
    fs.string_var(
        "auth-header",
        "",
        "the header, query parameter or env var that carries the secret (header, query, env)",
    );
    fs.string_var(
        "secret",
        "",
        "a hive_cred `reference` to the secret (every auth but none)",
    );
    fs.strings_var(
        "env",
        "stdio: `K=V` for the command's environment; V may be a hive_cred reference; repeat for more (update: --env '' clears them)",
    );
    fs.string_var(
        "note",
        "",
        "what the server is for; agents read it (add, update)",
    );
    fs.string_var(
        "args",
        "",
        "call: the tool's arguments as a JSON object (or on stdin)",
    );
    fs.string_var(
        "client-id",
        "",
        "login: a client `id` you registered with the provider by hand (default: Hive registers itself, or signs in through its built-in client where the provider registers none)",
    );
    fs.string_var(
        "client-secret",
        "",
        "login: that client's secret as a hive_cred `reference`, when it has one",
    );
    fs.string_var(
        "scope",
        "",
        "login: the `scopes` to ask for, space-separated (default: what the server suggests)",
    );
    fs.int_var(
        "redirect-port",
        0,
        "login: the loopback `port` the redirect URI uses (default: one the system picks)",
    );
    fs.bool_var(
        "no-browser",
        false,
        "login: print the sign-in address, do not open a browser",
    );
    fs.string_var(
        "flow",
        "",
        "login: `code` (a browser redirect) or `device` (a code typed on the provider's page; needs --client-id or a built-in client) (default: device when the client is yours or built in and the server offers it, else code)",
    );
    fs.int_var("limit", 10, "search: how many `matches` to list, up to 20");
    fs.bool_var(
        "no-probe",
        false,
        "registry show: do not ask the entry's server how it signs in",
    );
    fs.string_var(
        "out",
        "",
        "registry build: the `folder` the manifest and the data are written into",
    );
    fs.string_var(
        "previous",
        "",
        "registry build: a `folder` holding an earlier index; only what changed since is read",
    );
    fs.string_var(
        "source",
        "",
        "registry build: the registry's `address` (default https://registry.modelcontextprotocol.io)",
    );
    fs.bool_var(
        "full",
        false,
        "registry build: read the registry whole whatever the earlier index says",
    );
    fs.bool_var(
        "force",
        false,
        "registry build: write the index although it is small or shrank",
    );
}

fn skill_flags(fs: &mut FlagSet) {
    fs.string_var("name", "", "the skill's name, a slug (add, update)");
    scope_flag(fs, "skill");
    fs.string_var(
        "description",
        "",
        "one line saying what it covers (add, update)",
    );
    fs.string_var(
        "body",
        "",
        "the skill text, markdown (add, update); or --file, or stdin",
    );
    fs.string_var("file", "", "file holding the body; - for stdin");
}

/// `--project` is a global flag, but here it also chooses the scope of what
/// is added: given, the one project that may use the thing; absent, every
/// project. Binding it here keeps that reading and its help text with the
/// command.
fn scope_flag(fs: &mut FlagSet, what: &str) {
    fs.string_var(
        "project",
        "",
        &format!(
            "the one project that may use the {what} (add, update; default: every project, whatever HIVE_PROJECT says)"
        ),
    );
}

/// The scope of a new skill or server: the project `--project` names, else
/// every project. The ambient project (`HIVE_PROJECT`, set in every
/// worker's shell) never narrows it - what one project's worker adds is
/// meant for the fleet unless it says otherwise.
fn scope(fs: &FlagSet) -> String {
    if fs.is_set("project") {
        fs.get_string("project")
    } else {
        String::new()
    }
}

fn store(c: &Context) -> Result<&Store> {
    c.store
        .as_ref()
        .ok_or_else(|| anyhow!("command requires a store"))
}

fn actor(c: &Context) -> String {
    if c.agent.is_empty() {
        hive_store::HUMAN_AGENT.into()
    } else {
        c.agent.clone()
    }
}

fn read_body(inline: &str, file: &str) -> Result<String> {
    if !inline.is_empty() {
        return Ok(inline.to_string());
    }
    if !file.is_empty() && file != "-" {
        return std::fs::read_to_string(file).map_err(|e| {
            hive_cli::errorf(
                2,
                &format!("Cannot read {file}"),
                &e.to_string(),
                "check the path",
            )
            .into()
        });
    }
    if let Some(data) = STDIN_BUF.lock().expect("stdin lock poisoned").clone() {
        return Ok(String::from_utf8_lossy(&data).to_string());
    }
    if file == "-" || !std::io::stdin().is_terminal() {
        let mut s = String::new();
        std::io::stdin().read_to_string(&mut s)?;
        return Ok(s);
    }
    Ok(String::new())
}

fn usage(cmd: &str, sub: &str) -> anyhow::Error {
    let what = if sub.is_empty() {
        format!("hive {cmd} needs a subcommand")
    } else {
        format!("hive {cmd}: unknown subcommand {sub:?}")
    };
    hive_cli::errorf(2, &what, "see the usage", &format!("hive help {cmd}")).into()
}

fn need(cmd: &str, args: &[String], n: usize, fix: &str) -> Result<()> {
    if args.len() < n {
        Err(hive_cli::errorf(
            2,
            "Missing argument",
            &format!("the command needs {fix}"),
            &format!("hive help {cmd}"),
        )
        .into())
    } else {
        Ok(())
    }
}

fn printf(c: &mut Context, args: std::fmt::Arguments<'_>) -> Result<()> {
    c.printf(args)?;
    Ok(())
}

/// `--env K=V` pairs into a map; `--env ''` alone means "none".
fn parse_env(pairs: &[String]) -> Result<BTreeMap<String, String>> {
    let mut env = BTreeMap::new();
    for p in pairs {
        if p.is_empty() {
            continue;
        }
        let Some((k, v)) = p.split_once('=') else {
            return Err(hive_cli::errorf(
                2,
                &format!("Invalid --env {p:?}"),
                "an env entry is NAME=VALUE",
                "pass --env GITHUB_HOST=github.example.com (the value may be a hive_cred reference)",
            )
            .into());
        };
        env.insert(k.trim().to_string(), v.to_string());
    }
    Ok(env)
}

fn clean_args(args: Vec<String>) -> Vec<String> {
    if args.len() == 1 && args[0].is_empty() {
        Vec::new()
    } else {
        args
    }
}

pub fn resolver(home: &str) -> hive_cred::Resolver {
    let mut r = hive_cred::new(home);
    r.timeout = RESOLVER_TIMEOUT;
    r
}

/// What `connect` found.
pub struct Checked {
    pub server: McpServer,
    pub info: client::ServerInfo,
    pub tools: Vec<ToolInfo>,
}

/// Connects, lists the tools and records the outcome on the row - the one
/// place a server's last check is written. The error is already redacted.
pub fn connect_and_record(
    s: &Store,
    actor: &str,
    server: &McpServer,
    resolver: &hive_cred::Resolver,
    connect_timeout: Duration,
) -> Result<Checked> {
    let ws = crate::browser::Workspace::from_env();
    let outcome = client::open(server, resolver, &ws, connect_timeout)
        .map(|(cl, tools)| (cl.server.clone(), tools));
    match outcome {
        Ok((info, tools)) => {
            let note = client::check_note(&info, &tools);
            let server = s.record_mcp_check(actor, &server.id, true, &note)?;
            Ok(Checked {
                server,
                info,
                tools,
            })
        }
        Err(e) => {
            let text = hive_cred::redact(&e.to_string(), &[]);
            let _ = s.record_mcp_check(actor, &server.id, false, &text);
            Err(e)
        }
    }
}

/// The user-facing error for a failed connect: what, why (redacted) and a fix.
pub fn connect_error(server: &McpServer, e: anyhow::Error) -> anyhow::Error {
    if let Some(ln) = e.downcast_ref::<crate::oauth::LoginNeeded>() {
        return hive_cli::errorf(
            1,
            &format!("{} needs a sign-in", server.name),
            &ln.why,
            &format!("hive mcp login {}", server.name),
        )
        .into();
    }
    if let Some(ce) = e.downcast_ref::<client::CredentialError>() {
        return hive_cli::errorf(
            1,
            &format!("Cannot read the secret of {}", server.name),
            &ce.to_string(),
            &format!(
                "check the reference ({}) and that this machine can read it; hive mcp update {} --secret REF changes it",
                hive_cred::SHAPES,
                server.name
            ),
        )
        .into();
    }
    hive_cli::errorf(
        1,
        &format!("Cannot reach {} ({})", server.name, server.endpoint()),
        &hive_cred::redact(&e.to_string(), &[]),
        &match (server.transport.as_str(), server.auth.as_str()) {
            ("stdio", _) => "check that the command is installed for this user and starts by hand; its output is in the why line".to_string(),
            (_, "oauth") => format!(
                "check the url; when the server turned the token down, sign in again: hive mcp login {}",
                server.name
            ),
            ("sse", _) => "check the url and the credential; a Streamable HTTP server wants --transport http".to_string(),
            _ => "check the url and the credential; an older server may want --transport sse".to_string(),
        },
    )
    .into()
}

fn open(c: &Context, key: &str) -> Result<(McpServer, Client)> {
    let s = store(c)?;
    let server = s.mcp_server(&c.project, key)?;
    if !server.enabled() {
        return Err(hive_cli::errorf(
            1,
            &format!("{} is disabled", server.name),
            "a disabled server is not called",
            &format!("hive mcp enable {}", server.name),
        )
        .into());
    }
    let r = resolver(&c.home);
    let cl = Client::connect(&server, &r).map_err(|e| connect_error(&server, e))?;
    Ok((server, cl))
}

fn last_check(m: &McpServer, home: &str) -> String {
    if m.auth == "oauth" {
        let now = crate::oauth::sign_in_state(m, home);
        if now.state == "expired" {
            return format!("sign-in expired {}", now.expired_at);
        }
    }
    match m.last_check_ok {
        None => "never".to_string(),
        Some(true) => format!("ok {}", m.last_check_at),
        Some(false) => format!("failed {}", m.last_check_at),
    }
}

/// Who a server is for, after "added: name (...)": its project or every
/// project, and work sessions when its mode says so.
fn serves_words(m: &McpServer) -> String {
    match (m.mode.as_str(), m.project.is_empty()) {
        ("work", _) => " for work sessions".to_string(),
        ("both", true) => " for every project and work sessions".to_string(),
        ("both", false) => format!(" in {} and work sessions", m.project),
        (_, true) => " for every project".to_string(),
        (_, false) => format!(" in {}", m.project),
    }
}

/// The PROJECT cell of `hive mcp list`: `*` for every project, the slug
/// for one, `work` for a desk-work server, `+work` added for both.
fn serves_cell(m: &McpServer) -> String {
    let project = if m.project.is_empty() {
        "*".to_string()
    } else {
        m.project.clone()
    };
    match m.mode.as_str() {
        "work" => "work".to_string(),
        "both" => format!("{project} +work"),
        _ => project,
    }
}

fn print_server(c: &mut Context, m: &McpServer) -> Result<()> {
    printf(c, format_args!("{} {}\n", m.id, m.name))?;
    printf(
        c,
        format_args!(
            "  project:    {}\n",
            if m.mode == "work" {
                // Desk work belongs to no project: "every project" would
                // say a project's agents get it, and they do not.
                "(none)"
            } else if m.project.is_empty() {
                "(every project)"
            } else {
                &m.project
            }
        ),
    )?;
    printf(
        c,
        format_args!(
            "  used in:    {}\n",
            match m.mode.as_str() {
                "work" => "work sessions (desk work on your files)",
                "both" => "code and work sessions",
                _ => "code (a project's agents)",
            }
        ),
    )?;
    printf(c, format_args!("  transport:  {}\n", m.transport))?;
    if m.transport == "stdio" {
        printf(c, format_args!("  command:    {}\n", m.endpoint()))?;
        if !m.env.is_empty() {
            let env = m
                .env
                .iter()
                .map(|(k, v)| format!("{k}={v}"))
                .collect::<Vec<_>>()
                .join(" ");
            printf(c, format_args!("  env:        {env}\n"))?;
        }
        if let Some(line) = crate::browser::describe(m, &crate::browser::Workspace::from_env()) {
            printf(c, format_args!("  browser:    {line}\n"))?;
        }
    } else {
        printf(c, format_args!("  url:        {}\n", m.url))?;
    }
    let auth = match m.auth.as_str() {
        "none" => "none".to_string(),
        "oauth" => format!("oauth ({})", crate::oauth::describe(m, &c.home)),
        "bearer" | "basic" => format!("{} ({})", m.auth, m.secret_ref),
        _ => format!("{} {} ({})", m.auth, m.auth_header, m.secret_ref),
    };
    printf(c, format_args!("  auth:       {auth}\n"))?;
    printf(c, format_args!("  status:     {}\n", m.status))?;
    printf(
        c,
        format_args!("  last check: {}\n", last_check(m, &c.home)),
    )?;
    if !m.last_check_note.is_empty() {
        printf(c, format_args!("              {}\n", m.last_check_note))?;
    }
    if !m.note.is_empty() {
        printf(c, format_args!("  note:       {}\n", m.note))?;
    }
    printf(
        c,
        format_args!("  added:      {} by {}\n", m.created_at, m.created_by),
    )?;
    Ok(())
}

fn print_tools(c: &mut Context, tools: &[ToolInfo]) -> Result<()> {
    if tools.is_empty() {
        c.println("No tools.")?;
        return Ok(());
    }
    let rows = tools
        .iter()
        .map(|t| {
            vec![
                t.name.clone(),
                t.description
                    .lines()
                    .next()
                    .unwrap_or("")
                    .chars()
                    .take(100)
                    .collect(),
            ]
        })
        .collect::<Vec<_>>();
    hive_cli::table(&mut c.out, c.color, Some(&["TOOL", "DESCRIPTION"]), &rows)?;
    Ok(())
}

pub fn run_mcp(c: &mut Context, fs: &FlagSet, args: &[String]) -> Result<()> {
    if args.is_empty() {
        return Err(usage("mcp", ""));
    }
    let (sub, rest) = (&args[0], &args[1..]);
    match sub.as_str() {
        "add" => {
            let m = store(c)?.add_mcp_server(
                &actor(c),
                McpServerInput {
                    name: fs.get_string("name"),
                    project: scope(fs),
                    transport: fs.get_string("transport"),
                    command: fs.get_string("command"),
                    args: clean_args(fs.get_strings("arg")),
                    url: fs.get_string("url"),
                    auth: fs.get_string("auth"),
                    auth_header: fs.get_string("auth-header"),
                    secret_ref: fs.get_string("secret"),
                    env: parse_env(&fs.get_strings("env"))?,
                    note: fs.get_string("note"),
                    mode: fs.get_string("mode"),
                },
            )?;
            if c.json {
                return hive_cli::write_json(&mut c.out, &ServerOut { server: &m });
            }
            printf(
                c,
                format_args!(
                    "{} added: {} ({} {}){}; try hive mcp connect {}\n",
                    m.id,
                    m.name,
                    m.transport,
                    m.endpoint(),
                    serves_words(&m),
                    m.name
                ),
            )
        }
        "list" => {
            let home = c.home.clone();
            let list = store(c)?.mcp_servers(&c.project)?;
            if c.json {
                return hive_cli::write_json(&mut c.out, &ServersOut { servers: &list });
            }
            if list.is_empty() {
                c.println("No MCP servers. Add one: hive mcp add --name N --transport stdio --command CMD")?;
                return Ok(());
            }
            let rows = list
                .iter()
                .map(|m| {
                    vec![
                        m.id.clone(),
                        m.name.clone(),
                        serves_cell(m),
                        m.transport.clone(),
                        m.auth.clone(),
                        m.status.clone(),
                        last_check(m, &home),
                        m.note
                            .lines()
                            .next()
                            .unwrap_or("")
                            .chars()
                            .take(60)
                            .collect(),
                    ]
                })
                .collect::<Vec<_>>();
            hive_cli::table(
                &mut c.out,
                c.color,
                Some(&[
                    "ID",
                    "NAME",
                    "PROJECT",
                    "TRANSPORT",
                    "AUTH",
                    "STATUS",
                    "LAST CHECK",
                    "NOTE",
                ]),
                &rows,
            )?;
            Ok(())
        }
        "show" => {
            need("mcp", rest, 1, "a server name or id")?;
            let m = store(c)?.mcp_server(&c.project, &rest[0])?;
            if c.json {
                return hive_cli::write_json(&mut c.out, &ServerOut { server: &m });
            }
            print_server(c, &m)
        }
        "update" => {
            need("mcp", rest, 1, "a server name or id")?;
            let s = store(c)?;
            let m = s.mcp_server(&c.project, &rest[0])?;
            let set = |name: &str| fs.is_set(name).then(|| fs.get_string(name));
            let patch = McpServerPatch {
                name: set("name"),
                project: set("project"),
                transport: set("transport"),
                command: set("command"),
                args: fs.is_set("arg").then(|| clean_args(fs.get_strings("arg"))),
                url: set("url"),
                auth: set("auth"),
                auth_header: set("auth-header"),
                secret_ref: set("secret"),
                env: if fs.is_set("env") {
                    Some(parse_env(&fs.get_strings("env"))?)
                } else {
                    None
                },
                note: set("note"),
                mode: set("mode"),
            };
            if patch.is_empty() {
                return Err(hive_cli::errorf(
                    2,
                    "Nothing to update",
                    "no flag was given",
                    "pass the fields to change, e.g. --note TEXT or --secret REF",
                )
                .into());
            }
            let m = s.update_mcp_server(&actor(c), &m.id, patch)?;
            if c.json {
                return hive_cli::write_json(&mut c.out, &ServerOut { server: &m });
            }
            printf(c, format_args!("{} updated: {}\n", m.id, m.name))
        }
        "enable" | "disable" => {
            need("mcp", rest, 1, "a server name or id")?;
            let s = store(c)?;
            let m = s.mcp_server(&c.project, &rest[0])?;
            let status = if sub == "enable" {
                "enabled"
            } else {
                "disabled"
            };
            let m = s.set_mcp_server_status(&actor(c), &m.id, status)?;
            if c.json {
                return hive_cli::write_json(&mut c.out, &ServerOut { server: &m });
            }
            printf(c, format_args!("{} {}: {}\n", m.id, m.status, m.name))
        }
        "login" => {
            need("mcp", rest, 1, "a server name or id")?;
            let s = store(c)?;
            let m = s.mcp_server(&c.project, &rest[0])?;
            if m.auth != "oauth" {
                return Err(hive_cli::errorf(
                    2,
                    &format!("{} does not sign in with OAuth", m.name),
                    &format!("its auth is {}", m.auth),
                    &format!(
                        "hive mcp update {} --auth oauth --secret '' switches it, then hive mcp login {}",
                        m.name, m.name
                    ),
                )
                .into());
            }
            let port = fs.get_int("redirect-port");
            if !(0..=65535).contains(&port) {
                return Err(hive_cli::errorf(
                    2,
                    "Invalid --redirect-port",
                    &format!("{port} is not a port"),
                    "pass a number between 1 and 65535",
                )
                .into());
            }
            let flow = fs.get_string("flow");
            if !matches!(flow.as_str(), "" | "code" | "device") {
                return Err(hive_cli::errorf(
                    2,
                    "Invalid --flow",
                    &format!("{flow} is not a sign-in flow Hive knows"),
                    "pass code (a browser redirect) or device (a code typed on the provider's page)",
                )
                .into());
            }
            let opts = crate::oauth::LoginOptions {
                client_id: fs.get_string("client-id"),
                client_secret_ref: fs.get_string("client-secret"),
                scope: fs.get_string("scope"),
                redirect_port: port as u16,
                open_browser: !fs.get_bool("no-browser"),
                flow,
            };
            let r = resolver(&c.home);
            let quiet = c.json || c.quiet;
            let mut report = |line: &str| {
                if !quiet {
                    let _ = c.println(format!("  {line}"));
                }
            };
            let login = crate::oauth::login(&m, &r, &opts, &mut report).map_err(|e| {
                hive_cli::errorf(
                    1,
                    &format!("Cannot sign in to {}", m.name),
                    &hive_cred::redact(&e.to_string(), &[]),
                    "fix what the why line names and run the login again; hive mcp show NAME shows the server",
                )
            })?;
            let g = &login.grant;
            let label = crate::oauth::built_in_label(&g.client_id).unwrap_or_default();
            if c.json {
                return hive_cli::write_json(
                    &mut c.out,
                    &LoginOut {
                        server: &m.name,
                        issuer: &g.issuer,
                        client_id: &g.client_id,
                        registered: g.registered,
                        built_in: !label.is_empty(),
                        client_label: &label,
                        scope: &g.scope,
                        expires_at: g.expires_at,
                        has_refresh_token: !g.refresh_token.is_empty(),
                        grant_file: &login.path.display().to_string(),
                    },
                );
            }
            let life = match g.expires_in(crate::oauth::now_unix()) {
                Some(secs) => format!(
                    "; the token expires in {}{}",
                    crate::oauth::humanize(secs),
                    if g.refresh_token.is_empty() {
                        " and the server gave no refresh token"
                    } else {
                        " and refreshes itself"
                    }
                ),
                None => String::new(),
            };
            printf(
                c,
                format_args!(
                    "{}: signed in at {} {}{}{life}; kept in {}\nnext: hive mcp connect {}\n",
                    m.name,
                    g.issuer,
                    if label.is_empty() {
                        format!("as client {}", g.client_id)
                    } else {
                        format!(
                            "through the built-in client {} ({label}'s public app)",
                            g.client_id
                        )
                    },
                    if g.scope.is_empty() {
                        String::new()
                    } else {
                        format!(" (scope {})", g.scope)
                    },
                    login.path.display(),
                    m.name
                ),
            )
        }
        "logout" => {
            need("mcp", rest, 1, "a server name or id")?;
            let s = store(c)?;
            let m = s.mcp_server(&c.project, &rest[0])?;
            let r = resolver(&c.home);
            let out = crate::oauth::logout(&m, &r)?;
            if c.json {
                return hive_cli::write_json(
                    &mut c.out,
                    &LogoutOut {
                        server: &m.name,
                        had_grant: out.had_grant,
                        revoked: out.revoked,
                        note: &out.revoke_note,
                    },
                );
            }
            if !out.had_grant {
                return printf(
                    c,
                    format_args!("{}: nothing to forget, it was not signed in\n", m.name),
                );
            }
            printf(
                c,
                format_args!(
                    "{}: signed out; the tokens are {} and forgotten here\n",
                    m.name,
                    if out.revoked {
                        "revoked at the authorization server".to_string()
                    } else {
                        format!("not revoked ({})", out.revoke_note)
                    }
                ),
            )
        }
        "connect" => {
            need("mcp", rest, 1, "a server name or id")?;
            let s = store(c)?;
            let m = s.mcp_server(&c.project, &rest[0])?;
            let r = resolver(&c.home);
            let checked = connect_and_record(s, &actor(c), &m, &r, client::CONNECT_TIMEOUT)
                .map_err(|e| connect_error(&m, e))?;
            if c.json {
                return hive_cli::write_json(
                    &mut c.out,
                    &ConnectOut {
                        server: &checked.server,
                        info: &checked.info,
                        tools: &checked.tools,
                    },
                );
            }
            printf(
                c,
                format_args!(
                    "{}: connected to {}{} (protocol {})\n",
                    m.name,
                    if checked.info.name.is_empty() {
                        "the server".to_string()
                    } else {
                        checked.info.name.clone()
                    },
                    if checked.info.version.is_empty() {
                        String::new()
                    } else {
                        format!(" {}", checked.info.version)
                    },
                    checked.info.protocol_version
                ),
            )?;
            if !checked.info.instructions.is_empty() {
                let text: String = checked.info.instructions.chars().take(600).collect();
                printf(c, format_args!("{text}\n"))?;
            }
            print_tools(c, &checked.tools)
        }
        "tools" => {
            need("mcp", rest, 1, "a server name or id")?;
            let (m, mut cl) = open(c, &rest[0])?;
            let tools = cl.tools()?;
            if c.json {
                return hive_cli::write_json(
                    &mut c.out,
                    &ToolsOut {
                        server: &m.name,
                        tools: &tools,
                    },
                );
            }
            print_tools(c, &tools)
        }
        "call" => {
            need("mcp", rest, 2, "a server name and a tool name")?;
            let raw = read_body(&fs.get_string("args"), "")?;
            let arguments = if raw.trim().is_empty() {
                Value::Object(serde_json::Map::new())
            } else {
                serde_json::from_str::<Value>(raw.trim()).map_err(|e| {
                    hive_cli::errorf(
                        2,
                        "Invalid --args",
                        &format!("not JSON: {e}"),
                        "pass the tool's arguments as a JSON object, e.g. --args '{\"owner\":\"x\",\"repo\":\"y\"}'",
                    )
                })?
            };
            if !arguments.is_object() {
                return Err(hive_cli::errorf(
                    2,
                    "Invalid --args",
                    "the arguments must be a JSON object",
                    "pass --args '{...}'",
                )
                .into());
            }
            let (m, mut cl) = open(c, &rest[0])?;
            let tool = &rest[1];
            let result = cl.call_tool(tool, arguments)?;
            if c.json {
                hive_cli::write_json(
                    &mut c.out,
                    &CallOut {
                        server: &m.name,
                        tool,
                        is_error: result.is_error,
                        text: &result.text,
                        content: &result.content,
                        structured: &result.structured,
                    },
                )?;
            } else if !result.text.is_empty() {
                printf(c, format_args!("{}\n", result.text))?;
            }
            if result.is_error {
                return Err(
                    hive_cli::errorf(1, &format!("{tool} reported an error"), "", "").into(),
                );
            }
            Ok(())
        }
        "resources" => {
            need("mcp", rest, 1, "a server name or id")?;
            let (m, mut cl) = open(c, &rest[0])?;
            let resources = cl.resources()?;
            if c.json {
                return hive_cli::write_json(
                    &mut c.out,
                    &ResourcesOut {
                        server: &m.name,
                        resources: &resources,
                    },
                );
            }
            if resources.is_empty() {
                c.println("No resources.")?;
                return Ok(());
            }
            let rows = resources
                .iter()
                .map(|r| {
                    vec![
                        r.uri.clone(),
                        r.name.clone(),
                        r.mime_type.clone(),
                        r.description
                            .lines()
                            .next()
                            .unwrap_or("")
                            .chars()
                            .take(80)
                            .collect(),
                    ]
                })
                .collect::<Vec<_>>();
            hive_cli::table(
                &mut c.out,
                c.color,
                Some(&["URI", "NAME", "TYPE", "DESCRIPTION"]),
                &rows,
            )?;
            Ok(())
        }
        "read" => {
            need("mcp", rest, 2, "a server name and a resource uri")?;
            let (m, mut cl) = open(c, &rest[0])?;
            let result = cl.read_resource(&rest[1])?;
            if c.json {
                return hive_cli::write_json(
                    &mut c.out,
                    &ReadOut {
                        server: &m.name,
                        uri: &rest[1],
                        text: &result.text,
                        contents: &result.contents,
                    },
                );
            }
            printf(c, format_args!("{}\n", result.text))
        }
        "search" => registry_search(c, fs, rest),
        "registry" => registry_command(c, fs, rest),
        other => Err(usage("mcp", other)),
    }
}

#[derive(Serialize)]
struct SearchOut<'a> {
    query: &'a str,
    registry: &'a str,
    off: bool,
    copy: Option<&'a registry::CopyInfo>,
    results: &'a [registry::Entry],
    more: bool,
}

#[derive(Serialize)]
struct PickedOut<'a> {
    entry: &'a registry::Entry,
    probe: &'a str,
}

#[derive(Serialize)]
struct RegistryStatusOut<'a> {
    off: bool,
    registry: &'a str,
    /// Where the copy comes from; empty when the search is off.
    from: &'a str,
    copy: Option<&'a registry::CopyInfo>,
}

fn registry_off() -> anyhow::Error {
    hive_cli::errorf(
        1,
        "The MCP registry search is switched off",
        &format!("the setting {} is off", registry::SETTING),
        &format!(
            "hive settings set {} on   (Hive's own copy again; only you can set it)",
            registry::SETTING
        ),
    )
    .into()
}

/// The copy this machine searches: fetched when it holds none or its last
/// look is a day old.
fn registry_copy(c: &Context, force: bool) -> Result<registry::CopyInfo> {
    let s = store(c)?;
    let Some(address) = s.mcp_registry() else {
        return Err(registry_off());
    };
    registry::ensure(&s.home, &address, &s.now(), force)
}

/// What a copy is, in one line.
fn copy_words(info: &registry::CopyInfo) -> String {
    let mut line = format!(
        "{} servers, built {}",
        info.count,
        info.built_at.get(..10).unwrap_or(&info.built_at)
    );
    if info.stale {
        line.push_str(&format!(
            "; a newer copy could not be fetched ({})",
            info.note
        ));
    }
    line
}

/// How an entry is reached, in a few words, for a list.
fn way_words(e: &registry::Entry) -> String {
    if !e.listed.is_empty() {
        return format!("in Hive's list as {}", e.listed);
    }
    match &e.way {
        None => "not startable".to_string(),
        Some(w) if w.kind == "remote" => "web address".to_string(),
        Some(w) => format!("runs here ({})", w.command),
    }
}

fn registry_search(c: &mut Context, fs: &FlagSet, rest: &[String]) -> Result<()> {
    let query = rest.join(" ");
    let query = query.trim();
    if !registry::query_ok(query) {
        return Err(hive_cli::errorf(
            2,
            "Missing search words",
            &format!("a search needs at least {} characters", registry::MIN_QUERY),
            "hive mcp search stripe",
        )
        .into());
    }
    let limit = usize::try_from(fs.get_int("limit"))
        .unwrap_or(10)
        .clamp(1, registry::MAX_RESULTS);
    if store(c)?.mcp_registry().is_none() {
        if c.json {
            return hive_cli::write_json(
                &mut c.out,
                &SearchOut {
                    query,
                    registry: registry::SOURCE,
                    off: true,
                    copy: None,
                    results: &[],
                    more: false,
                },
            );
        }
        return Err(registry_off());
    }
    let info = registry_copy(c, false)?;
    let home = store(c)?.home.clone();
    let found = registry::search(&home, query, limit)?;
    if c.json {
        return hive_cli::write_json(
            &mut c.out,
            &SearchOut {
                query,
                registry: registry::SOURCE,
                off: false,
                copy: Some(&info),
                results: &found.results,
                more: found.more,
            },
        );
    }
    if found.results.is_empty() {
        return printf(
            c,
            format_args!(
                "No server in Hive's copy of the MCP registry matches {query:?} ({}).\n",
                copy_words(&info)
            ),
        );
    }
    let rows = found
        .results
        .iter()
        .map(|e| {
            vec![
                e.name.clone(),
                e.publisher.clone(),
                way_words(e),
                e.about.chars().take(70).collect(),
            ]
        })
        .collect::<Vec<_>>();
    hive_cli::table(
        &mut c.out,
        c.color,
        Some(&["NAME", "PUBLISHER", "HOW", "WHAT ITS PUBLISHER SAYS"]),
        &rows,
    )?;
    printf(
        c,
        format_args!(
            "\n{}From Hive's copy of the MCP registry on this machine ({}). Anyone can publish there and Hive has tried none of these; the publisher is who the registry verified the name belongs to.\nhive mcp registry show NAME prints one entry and the line that adds it.\n",
            if found.more {
                "More match than are shown; more of the name narrows it. "
            } else {
                ""
            },
            copy_words(&info)
        ),
    )
}

fn print_entry(c: &mut Context, e: &registry::Entry, probe: &str) -> Result<()> {
    printf(c, format_args!("{}  {}\n", e.name, e.title))?;
    printf(
        c,
        format_args!(
            "  publisher:  {} (who the MCP registry verified the name belongs to)\n",
            e.publisher
        ),
    )?;
    if !e.version.is_empty() {
        printf(
            c,
            format_args!("  version:    {}, changed {}\n", e.version, e.updated),
        )?;
    }
    if !e.about.is_empty() {
        printf(c, format_args!("  it says:    {}\n", e.about))?;
    }
    if !e.docs.is_empty() {
        printf(c, format_args!("  docs:       {}\n", e.docs))?;
    }
    if !e.listed.is_empty() {
        return printf(
            c,
            format_args!(
                "  in Hive's own list as {0}: hive toolkit add tool {0}\n",
                e.listed
            ),
        );
    }
    let Some(w) = &e.way else {
        return printf(c, format_args!("  not startable: {}\n", e.unfit));
    };
    if w.kind == "remote" {
        printf(
            c,
            format_args!(
                "  reached at: {} (a web address; nothing of its publisher's runs here)\n",
                w.url
            ),
        )?;
        let said = match probe {
            "oauth" => "its server asks you to sign in once",
            "token" => "its server asks for a token",
            "open" => "its server answered without a sign-in",
            "unreached" => "its server did not answer; the line below is as the entry lists it",
            _ => "",
        };
        if !said.is_empty() {
            printf(c, format_args!("  sign-in:    {said}\n"))?;
        }
    } else {
        printf(
            c,
            format_args!(
                "  runs here:  {} {}   (a program of its publisher's, fetched from {} and started on this machine)\n",
                w.command,
                w.args.join(" "),
                if w.kind == "npm" { "npm" } else { "PyPI" }
            ),
        )?;
    }
    if !w.secret.is_empty() {
        printf(c, format_args!("  secret:     {}\n", w.secret))?;
    }
    for need in &w.needs {
        printf(c, format_args!("  you fill in: {need}\n"))?;
    }
    printf(
        c,
        format_args!("\nHive has not tried it. To add it:\n  {}\n", w.add),
    )?;
    if !w.after.is_empty() {
        printf(c, format_args!("then:\n  {}\n", w.after))?;
    }
    Ok(())
}

fn registry_command(c: &mut Context, fs: &FlagSet, rest: &[String]) -> Result<()> {
    let unknown = |what: String| -> anyhow::Error {
        hive_cli::errorf(
            2,
            &what,
            "hive mcp registry takes show NAME, status, update or build",
            "hive help mcp",
        )
        .into()
    };
    let Some(sub) = rest.first() else {
        return Err(unknown("hive mcp registry needs a subcommand".into()));
    };
    match sub.as_str() {
        "show" => {
            need(
                "mcp",
                rest,
                2,
                "the entry's name, as hive mcp search lists it",
            )?;
            registry_copy(c, false)?;
            let home = store(c)?.home.clone();
            let Some((entry, probe)) = registry::pick(&home, &rest[1], !fs.get_bool("no-probe"))?
            else {
                return Err(hive_cli::errorf(
                    1,
                    &format!("No entry {:?}", registry::clean(&rest[1], 120)),
                    "Hive's copy of the MCP registry lists no server under that name",
                    "hive mcp search WORDS lists the names",
                )
                .into());
            };
            if c.json {
                return hive_cli::write_json(
                    &mut c.out,
                    &PickedOut {
                        entry: &entry,
                        probe: &probe,
                    },
                );
            }
            print_entry(c, &entry, &probe)
        }
        "status" | "update" => {
            let s = store(c)?;
            let from = s.mcp_registry();
            let home = s.home.clone();
            let info = match (&from, sub.as_str()) {
                (Some(_), "update") => Some(registry_copy(c, true)?),
                (None, "update") => return Err(registry_off()),
                _ => registry::status(&home),
            };
            if c.json {
                return hive_cli::write_json(
                    &mut c.out,
                    &RegistryStatusOut {
                        off: from.is_none(),
                        registry: registry::SOURCE,
                        from: from.as_deref().unwrap_or(""),
                        copy: info.as_ref(),
                    },
                );
            }
            match (&from, &info) {
                (None, _) => printf(
                    c,
                    format_args!(
                        "The MCP registry search is off (the setting {} is off).\n",
                        registry::SETTING
                    ),
                ),
                (Some(from), None) => printf(
                    c,
                    format_args!(
                        "This machine holds no copy of the MCP registry yet; the first search fetches it from {from}.\n"
                    ),
                ),
                (Some(from), Some(info)) => printf(
                    c,
                    format_args!(
                        "Hive's copy of the MCP registry: {}.\n  from:         {from}\n  last looked:  {}\n  kept in:      {}\n",
                        copy_words(info),
                        info.checked_at,
                        registry::cache_dir(&home).display()
                    ),
                ),
            }
        }
        "build" => {
            let out = fs.get_string("out");
            if out.is_empty() {
                return Err(hive_cli::errorf(
                    2,
                    "Missing --out",
                    "the build needs a folder to write the manifest and the data into",
                    "hive mcp registry build --out DIR",
                )
                .into());
            }
            let mut opts = registry::BuildOptions::new(&out, &store(c)?.now());
            let previous = fs.get_string("previous");
            if !previous.is_empty() {
                opts.previous = Some(previous.into());
            }
            let source = fs.get_string("source");
            if !source.is_empty() {
                opts.source = source.trim_end_matches('/').to_string();
            }
            opts.full = fs.get_bool("full");
            opts.force = fs.get_bool("force");
            let quiet = c.json || c.quiet;
            let built = registry::build(&opts, &mut |line| {
                if !quiet {
                    let _ = writeln!(c.err, "  {line}");
                }
            })
            .map_err(|e| {
                hive_cli::errorf(
                    1,
                    "The index was not written",
                    &hive_cred::redact(&e.to_string(), &[]),
                    "run it again later; --force writes an index although it is small or shrank",
                )
            })?;
            if c.json {
                return hive_cli::write_json(&mut c.out, &built);
            }
            let m = &built.manifest;
            let how = if built.full {
                "the registry read whole".to_string()
            } else {
                format!(
                    "{} changed and {} taken out since the earlier index",
                    built.changed, built.removed
                )
            };
            printf(
                c,
                format_args!(
                    "{} servers written to {} ({} bytes) and {}: {how}, in {} request{}{}.\n",
                    m.count,
                    m.file,
                    m.bytes,
                    registry::MANIFEST_FILE,
                    built.pages,
                    if built.pages == 1 { "" } else { "s" },
                    if built.unchanged {
                        "; the data is the earlier index's, byte for byte"
                    } else {
                        ""
                    },
                ),
            )?;
            if !built.previous_note.is_empty() {
                printf(c, format_args!("{}\n", built.previous_note))?;
            }
            Ok(())
        }
        other => Err(unknown(format!(
            "hive mcp registry: unknown subcommand {other:?}"
        ))),
    }
}

pub fn run_skill(c: &mut Context, fs: &FlagSet, args: &[String]) -> Result<()> {
    if args.is_empty() {
        return Err(usage("skill", ""));
    }
    let (sub, rest) = (&args[0], &args[1..]);
    match sub.as_str() {
        "add" => {
            let body = read_body(&fs.get_string("body"), &fs.get_string("file"))?;
            let k = store(c)?.add_skill(
                &actor(c),
                SkillInput {
                    name: fs.get_string("name"),
                    project: scope(fs),
                    description: fs.get_string("description"),
                    body,
                    origin: String::new(),
                },
            )?;
            if c.json {
                return hive_cli::write_json(
                    &mut c.out,
                    &SkillOut {
                        skill: &k,
                        note: None,
                    },
                );
            }
            printf(
                c,
                format_args!(
                    "{} added: {}{} - {}\n",
                    k.id,
                    k.name,
                    if k.project.is_empty() {
                        String::new()
                    } else {
                        format!(" ({})", k.project)
                    },
                    k.description
                ),
            )
        }
        "list" => {
            let list = store(c)?.skills(&c.project)?;
            if c.json {
                return hive_cli::write_json(&mut c.out, &SkillsOut { skills: &list });
            }
            if list.is_empty() {
                c.println("No skills. Add one: hive skill add --name N --description D --file F")?;
                return Ok(());
            }
            let rows = list
                .iter()
                .map(|k| {
                    vec![
                        k.id.clone(),
                        k.name.clone(),
                        // Every project's agents may use a shared skill and
                        // one a repository keeps; BY names that repository.
                        if k.project.is_empty() || k.from_repo() {
                            "*".to_string()
                        } else {
                            k.project.clone()
                        },
                        k.status.clone(),
                        k.uses.to_string(),
                        if k.from_repo() {
                            format!("{} repository", k.project)
                        } else {
                            k.created_by.clone()
                        },
                        k.description.chars().take(80).collect(),
                    ]
                })
                .collect::<Vec<_>>();
            hive_cli::table(
                &mut c.out,
                c.color,
                Some(&[
                    "ID",
                    "NAME",
                    "PROJECT",
                    "STATUS",
                    "USES",
                    "BY",
                    "DESCRIPTION",
                ]),
                &rows,
            )?;
            Ok(())
        }
        "show" => {
            need("skill", rest, 1, "a skill name or id")?;
            let s = store(c)?;
            let k = s.skill_for(&c.project, &rest[0])?;
            s.bump_skill_uses(&k.id)?;
            // Another project's repository keeps it: the text comes under
            // the note that keeps this project's context.
            let note = borrowed_note(&k, &c.project);
            if c.json {
                return hive_cli::write_json(&mut c.out, &SkillOut { skill: &k, note });
            }
            if let Some(note) = note {
                printf(c, format_args!("{note}\n\n"))?;
            }
            printf(c, format_args!("{}\n", k.body))
        }
        "file" => {
            need("skill", rest, 2, "a skill name or id and a file path")?;
            let s = store(c)?;
            let k = s.skill_for(&c.project, &rest[0])?;
            let Some(home) = s.skill_home(&k)? else {
                return Err(hive_cli::errorf(
                    2,
                    &format!("{} has no files beside it", k.name),
                    "only a skill a repository keeps has a folder; this one was added here",
                    &format!("hive skill show {}", k.id),
                )
                .into());
            };
            match home.read(&rest[1]) {
                Ok(hive_store::SkillFile::Folder(names)) => {
                    if c.json {
                        return hive_cli::write_json(
                            &mut c.out,
                            &serde_json::json!({"skill": k.name, "project": k.project, "path": rest[1], "entries": names}),
                        );
                    }
                    for n in names {
                        c.println(&n)?;
                    }
                    Ok(())
                }
                Ok(hive_store::SkillFile::Text(bytes)) => {
                    let text = match String::from_utf8(bytes) {
                        Ok(text) if !text.contains('\0') => text,
                        other => {
                            let n = other
                                .map(|t| t.len())
                                .unwrap_or_else(|e| e.into_bytes().len());
                            return Err(hive_cli::errorf(
                                2,
                                &format!("{} is a binary file ({n} bytes)", rest[1]),
                                "hive skill file prints text",
                                &format!(
                                    "read it in {}'s checkout: git -C {} show {}:{}/{}",
                                    home.project, home.repo, home.branch, home.folder, rest[1]
                                ),
                            )
                            .into());
                        }
                    };
                    if c.json {
                        return hive_cli::write_json(
                            &mut c.out,
                            &serde_json::json!({"skill": k.name, "project": k.project, "path": rest[1], "text": text}),
                        );
                    }
                    printf(c, format_args!("{text}"))?;
                    if !text.ends_with('\n') {
                        c.println("")?;
                    }
                    Ok(())
                }
                Err(why) => Err(hive_cli::errorf(
                    2,
                    &format!("Cannot read {} of skill {}", rest[1], k.name),
                    &why,
                    &format!("hive skill show {} lists the files beside it", k.name),
                )
                .into()),
            }
        }
        "update" => {
            need("skill", rest, 1, "a skill name or id")?;
            let s = store(c)?;
            let k = s.skill_to_change(&c.project, &rest[0])?;
            let body = read_body(&fs.get_string("body"), &fs.get_string("file"))?;
            let patch = SkillPatch {
                name: fs.is_set("name").then(|| fs.get_string("name")),
                project: fs.is_set("project").then(|| fs.get_string("project")),
                description: fs
                    .is_set("description")
                    .then(|| fs.get_string("description")),
                body: (!body.is_empty()).then_some(body),
                origin: None,
            };
            if patch == SkillPatch::default() {
                return Err(hive_cli::errorf(
                    2,
                    "Nothing to update",
                    "no flag was given",
                    "pass the fields to change, e.g. --description D or --file F",
                )
                .into());
            }
            let k = s.update_skill(&actor(c), &k.id, patch)?;
            if c.json {
                return hive_cli::write_json(
                    &mut c.out,
                    &SkillOut {
                        skill: &k,
                        note: None,
                    },
                );
            }
            printf(c, format_args!("{} updated: {}\n", k.id, k.name))
        }
        "enable" | "disable" => {
            need("skill", rest, 1, "a skill name or id")?;
            let s = store(c)?;
            let k = s.skill_to_change(&c.project, &rest[0])?;
            let status = if sub == "enable" {
                "enabled"
            } else {
                "disabled"
            };
            let k = s.set_skill_status(&actor(c), &k.id, status)?;
            if c.json {
                return hive_cli::write_json(
                    &mut c.out,
                    &SkillOut {
                        skill: &k,
                        note: None,
                    },
                );
            }
            // A repository's skill is offered to every project, so turning
            // it off or on is not one project's matter: say so.
            let reach = if k.from_repo() {
                format!(
                    " (kept by {}'s repository: {} for every project{})",
                    k.project,
                    if k.enabled() { "on" } else { "off" },
                    if k.enabled() {
                        ""
                    } else {
                        ", until a commit changes that repository's skill folders"
                    }
                )
            } else {
                String::new()
            };
            printf(
                c,
                format_args!("{} {}: {}{reach}\n", k.id, k.status, k.name),
            )
        }
        other => Err(usage("skill", other)),
    }
}

#[cfg(test)]
pub(crate) mod test_helpers {
    use std::path::{Path, PathBuf};

    /// A stdio MCP server in POSIX sh: answers initialize, tools/list,
    /// tools/call (echo: returns its arguments; fail: isError), resources/list
    /// and resources/read. It echoes `$FAKE_TOKEN` in the `whoami` tool so
    /// tests can see env auth arrive - and that it is redacted on the way out.
    pub(crate) const FAKE_SERVER: &str = r#"#!/bin/sh
while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
  case "$line" in
    *'"method":"initialize"'*)
      printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"protocolVersion\":\"2025-06-18\",\"capabilities\":{\"tools\":{}},\"serverInfo\":{\"name\":\"fake-mcp\",\"version\":\"0.1.0\"},\"instructions\":\"Be nice.\"}}" ;;
    *'"method":"notifications/initialized"'*) ;;
    *'"method":"tools/list"'*)
      printf '%s\n' '{"jsonrpc":"2.0","method":"notifications/message","params":{"level":"info","data":"listing"}}'
      printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"tools\":[{\"name\":\"echo\",\"description\":\"Echoes its arguments\",\"inputSchema\":{\"type\":\"object\"}},{\"name\":\"fail\",\"description\":\"Always fails\"},{\"name\":\"whoami\",\"description\":\"Shows the token\"}]}}" ;;
    *'"method":"tools/call"'*'"name":"echo"'*)
      args=$(printf '%s' "$line" | sed -n 's/.*"arguments":\(.*\),"name":"echo"}}$/\1/p')
      esc=$(printf '%s' "$args" | sed 's/\\/\\\\/g; s/"/\\"/g')
      printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"content\":[{\"type\":\"text\",\"text\":\"echo: $esc\"}],\"isError\":false}}" ;;
    *'"method":"tools/call"'*'"name":"fail"'*)
      printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"content\":[{\"type\":\"text\",\"text\":\"it broke\"}],\"isError\":true}}" ;;
    *'"method":"tools/call"'*'"name":"whoami"'*)
      printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"content\":[{\"type\":\"text\",\"text\":\"token=$FAKE_TOKEN other=$OTHER\"}]}}" ;;
    *'"method":"tools/call"'*)
      printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"error\":{\"code\":-32602,\"message\":\"Unknown tool\"}}" ;;
    *'"method":"resources/list"'*)
      printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"resources\":[{\"uri\":\"fake://readme\",\"name\":\"README\",\"mimeType\":\"text/plain\"}]}}" ;;
    *'"method":"resources/read"'*)
      printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"contents\":[{\"uri\":\"fake://readme\",\"mimeType\":\"text/plain\",\"text\":\"hello from the fake\"}]}}" ;;
    *)
      printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"error\":{\"code\":-32601,\"message\":\"Method not found\"}}" ;;
  esac
done
"#;

    pub(crate) fn write_script(dir: &Path, name: &str, text: &str) -> PathBuf {
        let path = dir.join(name);
        std::fs::write(&path, text).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        path
    }

    pub(crate) fn fake_server(dir: &Path) -> PathBuf {
        write_script(dir, "fake-mcp.sh", FAKE_SERVER)
    }

    /// The initialize/tools/call answers a Streamable HTTP fake gives; `sse`
    /// wraps them as an event stream.
    pub(crate) fn http_answer(
        req: &serde_json::Value,
        sse: bool,
    ) -> hive_testutil::httptest::Response {
        use hive_testutil::httptest::Response;
        let id = req.get("id").cloned().unwrap_or(serde_json::Value::Null);
        let method = req.get("method").and_then(|m| m.as_str()).unwrap_or("");
        if method.starts_with("notifications/") {
            return Response::new(202);
        }
        let result = match method {
            "initialize" => {
                serde_json::json!({"protocolVersion": "2025-03-26", "capabilities": {}, "serverInfo": {"name": "http-fake", "version": "2.0"}})
            }
            "tools/list" => serde_json::json!({"tools": [{"name": "ping", "description": "pong"}]}),
            "tools/call" => {
                serde_json::json!({"content": [{"type": "text", "text": format!("called {}", req["params"]["name"].as_str().unwrap_or(""))}]})
            }
            _ => {
                return Response::json(
                    200,
                    &serde_json::json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32601, "message": "Method not found"}}),
                );
            }
        };
        let body = serde_json::json!({"jsonrpc": "2.0", "id": id, "result": result});
        if sse {
            let text = format!(": keepalive\n\nevent: message\ndata: {body}\n\n");
            Response::new(200)
                .header("Content-Type", "text/event-stream")
                .header("Mcp-Session-Id", "sess-1")
                .body(text.into_bytes())
        } else {
            Response::json(200, &body).header("Mcp-Session-Id", "sess-1")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::test_helpers::*;
    use super::*;
    use std::sync::Arc;

    struct TestStore {
        _home: tempfile::TempDir,
        store: Store,
    }
    impl std::ops::Deref for TestStore {
        type Target = Store;
        fn deref(&self) -> &Self::Target {
            &self.store
        }
    }

    fn new_store() -> TestStore {
        unsafe { std::env::set_var("HIVE_JOB", "") };
        let home = tempfile::tempdir().unwrap();
        let s = Store::open(hive_store::Options {
            home: home.path().display().to_string(),
            create: true,
            now: "2026-09-06T21:00:00Z".into(),
            ..hive_store::Options::default()
        })
        .unwrap();
        s.conn()
            .unwrap()
            .execute(
                "INSERT INTO projects (slug, name, path, added_at) VALUES ('demo', 'Demo', ?, ?)",
                rusqlite::params![home.path().join("demo").display().to_string(), s.now()],
            )
            .unwrap();
        TestStore {
            _home: home,
            store: s,
        }
    }

    fn ctx_for(s: &TestStore, json: bool) -> (Context, hive_cli::Buffer) {
        let out = hive_cli::Buffer::new();
        (
            Context {
                store: Some(s.store.clone()),
                home: s.home.clone(),
                out: Box::new(out.clone()),
                err: Box::new(out.clone()),
                json,
                quiet: false,
                color: false,
                agent: String::new(),
                project: String::new(),
                session: String::new(),
                now: "2026-09-06T21:00:00Z".into(),
                args: vec![],
            },
            out,
        )
    }

    fn run_cmd(c: &mut Context, name: &str, args: &[&str]) -> Result<()> {
        register();
        let cmd = hive_cli::lookup(name).expect("command");
        let mut fs = FlagSet::new(name);
        if let Some(flags) = cmd.flags {
            flags(&mut fs);
        }
        let raw = args.iter().map(|s| (*s).to_string()).collect::<Vec<_>>();
        let positional = hive_cli::flags::parse_interleaved(&mut fs, &raw)?;
        (cmd.run)(c, &fs, &positional)
    }

    fn secret_file(dir: &std::path::Path, name: &str, value: &str) -> String {
        let p = dir.join(name);
        std::fs::write(&p, format!("{value}\n")).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o600)).unwrap();
        }
        format!("file://{}", p.display())
    }

    #[test]
    fn mcp_registry_commands() {
        let _guard = hive_testutil::env_lock();
        let s = new_store();
        let (mut c, out) = ctx_for(&s, false);
        run_cmd(
            &mut c,
            "mcp",
            &[
                "add",
                "--name",
                "github",
                "--transport",
                "stdio",
                "--command",
                "npx",
                "--arg",
                "-y",
                "--arg",
                "@modelcontextprotocol/server-github",
                "--env",
                "GITHUB_HOST=github.example.com",
                "--note",
                "Issues and PRs",
            ],
        )
        .unwrap();
        let text = out.string();
        assert!(text.contains("MCP-001 added: github (stdio npx -y @modelcontextprotocol/server-github) for every project"), "{text}");
        out.clear();

        // the shell's project (HIVE_PROJECT in a worker's shell) does not
        // narrow a new server; only an explicit --project does
        c.project = "demo".into();
        run_cmd(
            &mut c,
            "mcp",
            &[
                "add",
                "--name",
                "docs",
                "--transport",
                "http",
                "--url",
                "https://docs.example/mcp",
                "--auth",
                "bearer",
                "--secret",
                "keychain://hive/docs",
            ],
        )
        .unwrap();
        assert!(
            out.string()
                .contains("MCP-002 added: docs (http https://docs.example/mcp) for every project"),
            "{}",
            out.string()
        );
        out.clear();
        run_cmd(
            &mut c,
            "mcp",
            &[
                "add",
                "--name",
                "docs",
                "--project",
                "demo",
                "--transport",
                "http",
                "--url",
                "https://docs.demo.example/mcp",
                "--auth",
                "bearer",
                "--secret",
                "keychain://hive/docs-demo",
            ],
        )
        .unwrap();
        assert!(
            out.string()
                .contains("MCP-003 added: docs (http https://docs.demo.example/mcp) in demo"),
            "{}",
            out.string()
        );
        out.clear();
        // --project on update re-scopes; nothing else does
        run_cmd(&mut c, "mcp", &["update", "github", "--project", "demo"]).unwrap();
        assert_eq!(s.store.mcp_server_by_id("MCP-001").unwrap().project, "demo");
        run_cmd(
            &mut c,
            "mcp",
            &["update", "github", "--note", "Issues and PRs"],
        )
        .unwrap();
        assert_eq!(s.store.mcp_server_by_id("MCP-001").unwrap().project, "demo");
        run_cmd(&mut c, "mcp", &["update", "github", "--project", ""]).unwrap();
        assert_eq!(s.store.mcp_server_by_id("MCP-001").unwrap().project, "");
        out.clear();
        c.project.clear();

        let err = run_cmd(
            &mut c,
            "mcp",
            &[
                "add",
                "--name",
                "bad",
                "--transport",
                "http",
                "--url",
                "https://x.example",
                "--auth",
                "bearer",
            ],
        )
        .unwrap_err();
        assert!(
            err.to_string().contains("secret reference is needed"),
            "{err}"
        );
        let err = run_cmd(
            &mut c,
            "mcp",
            &[
                "add",
                "--name",
                "bad",
                "--transport",
                "stdio",
                "--command",
                "x",
                "--env",
                "NOEQUALS",
            ],
        )
        .unwrap_err();
        assert!(err.to_string().contains("Invalid --env"), "{err}");

        run_cmd(&mut c, "mcp", &["list"]).unwrap();
        let text = out.string();
        assert!(
            text.contains("MCP-001") && text.contains("github") && text.contains("never"),
            "{text}"
        );
        assert!(
            text.contains("MCP-002") && text.contains("demo") && text.contains("bearer"),
            "{text}"
        );
        out.clear();

        run_cmd(&mut c, "mcp", &["show", "github"]).unwrap();
        let text = out.string();
        assert!(
            text.contains("command:    npx -y @modelcontextprotocol/server-github"),
            "{text}"
        );
        assert!(
            text.contains("env:        GITHUB_HOST=github.example.com"),
            "{text}"
        );
        assert!(text.contains("note:       Issues and PRs"), "{text}");
        out.clear();

        run_cmd(
            &mut c,
            "mcp",
            &[
                "update",
                "github",
                "--note",
                "GitHub issues",
                "--arg",
                "",
                "--env",
                "",
            ],
        )
        .unwrap();
        assert!(
            out.string().contains("MCP-001 updated: github"),
            "{}",
            out.string()
        );
        let m = s.mcp_server_by_id("MCP-001").unwrap();
        assert!(m.args.is_empty() && m.env.is_empty());
        assert_eq!(m.note, "GitHub issues");
        out.clear();
        let err = run_cmd(&mut c, "mcp", &["update", "github"]).unwrap_err();
        assert!(err.to_string().contains("Nothing to update"), "{err}");

        run_cmd(&mut c, "mcp", &["disable", "github"]).unwrap();
        assert!(
            out.string().contains("MCP-001 disabled: github"),
            "{}",
            out.string()
        );
        assert_eq!(s.mcp_server_by_id("MCP-001").unwrap().status, "disabled");
        out.clear();
        let err = run_cmd(&mut c, "mcp", &["tools", "github"]).unwrap_err();
        assert!(err.to_string().contains("github is disabled"), "{err}");
        run_cmd(&mut c, "mcp", &["enable", "MCP-001"]).unwrap();
        assert!(
            out.string().contains("MCP-001 enabled: github"),
            "{}",
            out.string()
        );
        out.clear();

        let (mut j, jout) = ctx_for(&s, true);
        run_cmd(&mut j, "mcp", &["list"]).unwrap();
        let v: Value = serde_json::from_str(&jout.string()).unwrap();
        assert_eq!(v["servers"].as_array().unwrap().len(), 3);
        assert_eq!(v["servers"][0]["name"], "docs");
        assert_eq!(v["servers"][0]["project"], "");
        assert_eq!(v["servers"][1]["name"], "github");
        assert_eq!(v["servers"][2]["project"], "demo");
        assert_eq!(v["servers"][2]["secret_ref"], "keychain://hive/docs-demo");

        let err = run_cmd(&mut c, "mcp", &["show", "nothing"]).unwrap_err();
        assert!(
            err.to_string().starts_with("No MCP server named nothing"),
            "{err}"
        );
        let err = run_cmd(&mut c, "mcp", &["bogus"]).unwrap_err();
        assert!(err.to_string().contains("unknown subcommand"), "{err}");
        let err = run_cmd(&mut c, "mcp", &[]).unwrap_err();
        assert!(err.to_string().contains("needs a subcommand"), "{err}");
    }

    /// Serves a folder the way a release serves its files, and notes what
    /// was asked for.
    fn shelf(dir: &std::path::Path) -> (hive_testutil::httptest::Server, Arc<Mutex<Vec<String>>>) {
        use hive_testutil::httptest::{Request, Response, Server as Stub};
        let asked = Arc::new(Mutex::new(Vec::new()));
        let (dir, log) = (dir.to_path_buf(), asked.clone());
        let stub = Stub::new(move |req: &Request| {
            log.lock().unwrap().push(req.path().to_string());
            match std::fs::read(dir.join(req.path().trim_start_matches('/'))) {
                Ok(bytes) => Response::new(200).body(bytes),
                Err(_) => Response::text(404, "no"),
            }
        });
        (stub, asked)
    }

    /// The registry itself, one page of `records`; `updated_since` narrows
    /// it as the real one does.
    fn registry_itself(
        records: Vec<Value>,
    ) -> (hive_testutil::httptest::Server, Arc<Mutex<Vec<String>>>) {
        use hive_testutil::httptest::{Request, Response, Server as Stub};
        let asked = Arc::new(Mutex::new(Vec::new()));
        let log = asked.clone();
        let stub = Stub::new(move |req: &Request| {
            log.lock().unwrap().push(req.uri.clone());
            if req.path() != "/v0.1/servers" {
                return Response::text(404, "no");
            }
            let since = url::form_urlencoded::parse(req.query().as_bytes())
                .find(|(k, _)| k == "updated_since")
                .map(|(_, v)| v.into_owned())
                .unwrap_or_default();
            let list: Vec<&Value> = records
                .iter()
                .filter(|r| {
                    let at = &r["_meta"]["io.modelcontextprotocol.registry/official"]["updatedAt"];
                    since.is_empty() || at.as_str().unwrap_or("") >= since.as_str()
                })
                .collect();
            Response::json(
                200,
                &serde_json::json!({"servers": list, "metadata": {"count": list.len()}}),
            )
        });
        (stub, asked)
    }

    /// An entry that is one of Hive's own tools points at that tool and
    /// stops there: no `hive mcp add` line for the registry's version of it.
    /// The line vouches for nothing - not every tool of Hive's list has a
    /// trial on record - so it must not say the listed one "was tried".
    #[test]
    fn an_entry_in_hives_own_list_points_at_that_tool_and_claims_no_trial() {
        let s = new_store();
        let (mut c, out) = ctx_for(&s, false);
        // A way is there, as the registry gives one, and is still not printed.
        let mut way = registry::Way::default();
        way.kind = "remote".into();
        way.url = "https://mcp.stripe.com".into();
        way.add = "hive mcp add --name stripe --transport http --url https://mcp.stripe.com".into();
        let e = registry::Entry {
            name: "com.stripe/mcp".into(),
            title: "Stripe".into(),
            publisher: "stripe.com".into(),
            listed: "stripe".into(),
            way: Some(way),
            ..Default::default()
        };
        print_entry(&mut c, &e, "").unwrap();
        let text = out.string();
        assert_eq!(
            text,
            "com.stripe/mcp  Stripe\n  publisher:  stripe.com (who the MCP registry verified the name belongs to)\n  in Hive's own list as stripe: hive toolkit add tool stripe\n"
        );
        assert!(!text.contains("hive mcp add"), "{text}");
        assert!(!text.contains("tried"), "{text}");
        assert_eq!(way_words(&e), "in Hive's list as stripe");
    }

    #[test]
    fn the_registry_is_searched_shown_and_built_from_the_command_line() {
        let s = new_store();
        let sample: Value =
            serde_json::from_str(include_str!("testdata/registry-sample.json")).unwrap();
        let records = sample["servers"].as_array().unwrap().clone();
        let servers: Vec<registry::Server> = records
            .iter()
            .filter_map(registry::Server::from_registry)
            .collect();
        assert_eq!(servers.len(), 24);
        let index = tempfile::tempdir().unwrap();
        let manifest =
            registry::write_index(index.path(), &servers, "2026-09-06T05:00:00Z").unwrap();
        let (copy_at, asked) = shelf(index.path());
        let address = format!("{}/{}", copy_at.url(), registry::MANIFEST_FILE);
        // Before anything else: the default is Hive's real copy on github.com.
        s.set_setting(hive_store::HUMAN_AGENT, registry::SETTING, &address)
            .unwrap();
        let (mut c, out) = ctx_for(&s, false);

        run_cmd(&mut c, "mcp", &["registry", "status"]).unwrap();
        assert_eq!(
            out.string(),
            format!(
                "This machine holds no copy of the MCP registry yet; the first search fetches it from {address}.\n"
            )
        );
        assert!(asked.lock().unwrap().is_empty());
        out.clear();

        // Words too short are refused before a copy is fetched.
        let err = run_cmd(&mut c, "mcp", &["search", "s"]).unwrap_err();
        assert!(err.to_string().contains("Missing search words"), "{err}");
        assert!(asked.lock().unwrap().is_empty());

        // The first search fetches the copy, then looks in it here.
        run_cmd(&mut c, "mcp", &["search", "Stripe"]).unwrap();
        let text = out.string();
        let lines: Vec<&str> = text.lines().collect();
        assert!(lines[0].starts_with("NAME"), "{text}");
        // Stripe's own server first: the registry verified the name is
        // stripe.com's.
        let first: Vec<&str> = lines[1].split_whitespace().collect();
        assert_eq!(
            &first[..4],
            ["com.stripe/mcp", "stripe.com", "web", "address"],
            "{text}"
        );
        assert!(
            text.contains(
                "From Hive's copy of the MCP registry on this machine (24 servers, built 2026-09-06). Anyone can publish there and Hive has tried none of these"
            ),
            "{text}"
        );
        assert!(!text.contains("More match than are shown"), "{text}");
        assert_eq!(
            *asked.lock().unwrap(),
            [
                format!("/{}", registry::MANIFEST_FILE),
                format!("/{}", manifest.file)
            ]
        );
        out.clear();

        // --limit cuts the list and says that it did; nobody is asked again.
        run_cmd(&mut c, "mcp", &["search", "stripe", "--limit", "2"]).unwrap();
        let text = out.string();
        assert_eq!(
            text.lines().take_while(|l| !l.is_empty()).count(),
            3,
            "{text}"
        );
        assert!(text.contains("More match than are shown"), "{text}");
        out.clear();
        run_cmd(&mut c, "mcp", &["search", "no-such-server-anywhere"]).unwrap();
        assert_eq!(
            out.string(),
            "No server in Hive's copy of the MCP registry matches \"no-such-server-anywhere\" (24 servers, built 2026-09-06).\n"
        );
        out.clear();
        assert_eq!(asked.lock().unwrap().len(), 2);

        let (mut j, jout) = ctx_for(&s, true);
        run_cmd(&mut j, "mcp", &["search", "stripe", "--limit", "1"]).unwrap();
        let v: Value = serde_json::from_str(&jout.string()).unwrap();
        assert_eq!(v["query"], "stripe");
        assert_eq!(v["registry"], registry::SOURCE);
        assert_eq!(v["off"], false);
        assert_eq!(v["more"], true);
        assert_eq!(v["copy"]["count"], 24);
        assert_eq!(v["copy"]["stale"], false);
        assert_eq!(v["results"].as_array().unwrap().len(), 1);
        assert_eq!(v["results"][0]["name"], "com.stripe/mcp");
        assert_eq!(v["results"][0]["way"]["url"], "https://mcp.stripe.com");
        jout.clear();

        // One entry, and the line that adds it. --no-probe: its server is
        // not asked how it signs in.
        run_cmd(
            &mut c,
            "mcp",
            &["registry", "show", "com.stripe/mcp", "--no-probe"],
        )
        .unwrap();
        let text = out.string();
        assert!(text.starts_with("com.stripe/mcp  "), "{text}");
        assert!(
            text.contains(
                "  publisher:  stripe.com (who the MCP registry verified the name belongs to)\n"
            ),
            "{text}"
        );
        assert!(
            text.contains("  reached at: https://mcp.stripe.com (a web address; nothing of its publisher's runs here)\n"),
            "{text}"
        );
        assert!(
            text.contains("\nHive has not tried it. To add it:\n  hive mcp add --name stripe --transport http --url https://mcp.stripe.com"),
            "{text}"
        );
        assert!(!text.contains("sign-in:"), "{text}");
        out.clear();
        // A program says what runs here and which secret it takes.
        run_cmd(
            &mut c,
            "mcp",
            &["registry", "show", "io.github.YawLabs/postgres-mcp"],
        )
        .unwrap();
        let text = out.string();
        assert!(text.contains("  runs here:  npx -y "), "{text}");
        assert!(
            text.contains(
                "(a program of its publisher's, fetched from npm and started on this machine)"
            ),
            "{text}"
        );
        assert!(text.contains("hive mcp add --name "), "{text}");
        out.clear();
        // What Hive does not start says why, and offers no line.
        run_cmd(
            &mut c,
            "mcp",
            &["registry", "show", "io.github.BiteFoundry/notion"],
        )
        .unwrap();
        let text = out.string();
        assert!(text.contains("  not startable: "), "{text}");
        assert!(text.contains("Docker image"), "{text}");
        assert!(!text.contains("hive mcp add"), "{text}");
        out.clear();
        run_cmd(
            &mut j,
            "mcp",
            &["registry", "show", "com.stripe/mcp", "--no-probe"],
        )
        .unwrap();
        let v: Value = serde_json::from_str(&jout.string()).unwrap();
        assert_eq!(v["probe"], "");
        assert_eq!(v["entry"]["suggested"], "stripe");
        jout.clear();
        let err = run_cmd(&mut c, "mcp", &["registry", "show", "com.stripe/none"]).unwrap_err();
        assert!(
            err.to_string().contains("No entry \"com.stripe/none\""),
            "{err}"
        );
        let err = run_cmd(&mut c, "mcp", &["registry", "show"]).unwrap_err();
        assert!(err.to_string().contains("Missing argument"), "{err}");
        for wrong in [&["registry"][..], &["registry", "refresh"][..]] {
            let err = run_cmd(&mut c, "mcp", wrong).unwrap_err();
            assert!(
                err.to_string()
                    .contains("hive mcp registry takes show NAME, status, update or build"),
                "{err}"
            );
        }
        assert_eq!(asked.lock().unwrap().len(), 2);

        // status reads this machine's files; update looks now (the manifest
        // names the data already here, so the data is not fetched again).
        run_cmd(&mut c, "mcp", &["registry", "status"]).unwrap();
        let text = out.string();
        assert!(
            text.starts_with("Hive's copy of the MCP registry: 24 servers, built 2026-09-06.\n"),
            "{text}"
        );
        assert!(
            text.contains(&format!("  from:         {address}\n")),
            "{text}"
        );
        assert!(
            text.contains("  last looked:  2026-09-06T21:00:00Z\n"),
            "{text}"
        );
        assert!(
            text.contains(&format!(
                "  kept in:      {}\n",
                registry::cache_dir(&s.home).display()
            )),
            "{text}"
        );
        out.clear();
        assert_eq!(asked.lock().unwrap().len(), 2);
        run_cmd(&mut c, "mcp", &["registry", "update"]).unwrap();
        assert_eq!(
            *asked.lock().unwrap().last().unwrap(),
            format!("/{}", registry::MANIFEST_FILE)
        );
        assert_eq!(asked.lock().unwrap().len(), 3);
        out.clear();

        // Off: nothing is searched or fetched, and each command says so.
        s.set_setting(hive_store::HUMAN_AGENT, registry::SETTING, "off")
            .unwrap();
        let before = asked.lock().unwrap().len();
        for args in [
            &["search", "stripe"][..],
            &["registry", "show", "com.stripe/mcp"][..],
            &["registry", "update"][..],
        ] {
            let err = run_cmd(&mut c, "mcp", args).unwrap_err().to_string();
            assert!(
                err.contains("The MCP registry search is switched off")
                    && err.contains("hive settings set mcp.registry on"),
                "{args:?}: {err}"
            );
        }
        run_cmd(&mut c, "mcp", &["registry", "status"]).unwrap();
        assert_eq!(
            out.string(),
            "The MCP registry search is off (the setting mcp.registry is off).\n"
        );
        out.clear();
        run_cmd(&mut j, "mcp", &["search", "stripe"]).unwrap();
        let v: Value = serde_json::from_str(&jout.string()).unwrap();
        assert_eq!(
            v,
            serde_json::json!({"query": "stripe", "registry": registry::SOURCE, "off": true, "copy": null, "results": [], "more": false})
        );
        jout.clear();
        assert_eq!(asked.lock().unwrap().len(), before);

        // The nightly job's build. Twenty-four servers are far under what an
        // index must hold, so it is refused, and written with --force.
        let (source, pages) = registry_itself(records.clone());
        let built = tempfile::tempdir().unwrap();
        let dir = built.path().display().to_string();
        let err = run_cmd(&mut c, "mcp", &["registry", "build"]).unwrap_err();
        assert!(err.to_string().contains("Missing --out"), "{err}");
        let err = run_cmd(
            &mut c,
            "mcp",
            &[
                "registry",
                "build",
                "--out",
                &dir,
                "--source",
                &source.url(),
            ],
        )
        .unwrap_err()
        .to_string();
        assert!(
            err.contains("The index was not written")
                && err.contains(
                    "the registry answered 24 servers, under the 1000 an index must hold"
                ),
            "{err}"
        );
        assert!(!built.path().join(registry::MANIFEST_FILE).exists());
        out.clear();
        run_cmd(
            &mut c,
            "mcp",
            &[
                "registry",
                "build",
                "--out",
                &dir,
                "--source",
                &source.url(),
                "--force",
            ],
        )
        .unwrap();
        // The same servers give the same data, byte for byte, as the index
        // the search above read.
        assert_eq!(
            out.string(),
            format!(
                "24 servers written to {} ({} bytes) and mcp-index.json: the registry read whole, in 1 request.\n",
                manifest.file, manifest.bytes
            )
        );
        out.clear();
        let line = std::fs::read_to_string(built.path().join(registry::MANIFEST_FILE)).unwrap();
        assert!(
            line.ends_with("}\n") && line.matches('\n').count() == 1,
            "{line}"
        );
        let m: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(m["sha256"], manifest.sha256.as_str());
        assert_eq!(m["built_at"], "2026-09-06T21:00:00Z");
        assert_eq!(m["source"], source.url().as_str());
        assert_eq!(
            std::fs::read(built.path().join(&manifest.file)).unwrap(),
            std::fs::read(index.path().join(&manifest.file)).unwrap()
        );
        assert!(
            pages.lock().unwrap()[0].contains("version=latest")
                && !pages.lock().unwrap()[0].contains("updated_since"),
            "{pages:?}"
        );
        // With the earlier index at hand only what changed since is asked for
        // (--force again: the floor on an index's size holds for every build).
        let next = tempfile::tempdir().unwrap();
        run_cmd(
            &mut j,
            "mcp",
            &[
                "registry",
                "build",
                "--out",
                &next.path().display().to_string(),
                "--previous",
                &dir,
                "--source",
                &source.url(),
                "--force",
            ],
        )
        .unwrap();
        let v: Value = serde_json::from_str(&jout.string()).unwrap();
        assert_eq!(v["full"], false, "{v}");
        assert_eq!(v["unchanged"], true, "{v}");
        assert_eq!(
            (&v["changed"], &v["removed"]),
            (&serde_json::json!(0), &serde_json::json!(0))
        );
        assert_eq!(v["manifest"]["count"], 24);
        assert!(
            pages
                .lock()
                .unwrap()
                .last()
                .unwrap()
                .contains("updated_since=2026-09-0"),
            "{pages:?}"
        );
        jout.clear();
        // --full reads everything again whatever the earlier index says.
        run_cmd(
            &mut j,
            "mcp",
            &[
                "registry",
                "build",
                "--out",
                &next.path().display().to_string(),
                "--previous",
                &dir,
                "--source",
                &source.url(),
                "--full",
                "--force",
            ],
        )
        .unwrap();
        assert!(
            !pages
                .lock()
                .unwrap()
                .last()
                .unwrap()
                .contains("updated_since"),
            "{pages:?}"
        );
    }

    #[test]
    fn a_server_for_desk_work_is_added_listed_and_shown() {
        let _guard = hive_testutil::env_lock();
        let s = new_store();
        let (mut c, out) = ctx_for(&s, false);
        run_cmd(
            &mut c,
            "mcp",
            &[
                "add",
                "--name",
                "github",
                "--transport",
                "stdio",
                "--command",
                "npx",
            ],
        )
        .unwrap();
        assert_eq!(
            s.mcp_server_by_id("MCP-001").unwrap().mode,
            "code",
            "no --mode is a code server"
        );
        out.clear();
        // --mode work: the server belongs to work sessions, not to a project.
        run_cmd(
            &mut c,
            "mcp",
            &[
                "add",
                "--name",
                "excel",
                "--transport",
                "stdio",
                "--command",
                "uvx",
                "--arg",
                "excel-mcp-server",
                "--arg",
                "stdio",
                "--mode",
                "work",
            ],
        )
        .unwrap();
        assert!(
            out.string().contains(
                "MCP-002 added: excel (stdio uvx excel-mcp-server stdio) for work sessions"
            ),
            "{}",
            out.string()
        );
        assert_eq!(s.mcp_server_by_id("MCP-002").unwrap().mode, "work");
        out.clear();
        run_cmd(&mut c, "mcp", &["update", "github", "--mode", "both"]).unwrap();
        assert_eq!(s.mcp_server_by_id("MCP-001").unwrap().mode, "both");
        out.clear();

        // list and show say which work a server is for.
        run_cmd(&mut c, "mcp", &["list"]).unwrap();
        let listed = out.string();
        let row = |name: &str| {
            listed
                .lines()
                .find(|l| l.split_whitespace().nth(1) == Some(name))
                .unwrap_or_else(|| panic!("no row for {name} in {listed}"))
                .split_whitespace()
                .map(str::to_string)
                .collect::<Vec<_>>()
        };
        assert_eq!(row("excel")[2], "work", "{listed}");
        assert_eq!(row("github")[2..4], ["*", "+work"], "{listed}");
        out.clear();
        run_cmd(&mut c, "mcp", &["show", "excel"]).unwrap();
        assert!(
            out.string()
                .contains("  used in:    work sessions (desk work on your files)"),
            "{}",
            out.string()
        );
        assert!(
            out.string().contains("  project:    (none)\n"),
            "a work server is no project's: {}",
            out.string()
        );
        out.clear();
        run_cmd(&mut c, "mcp", &["show", "github"]).unwrap();
        assert!(
            out.string()
                .contains("  used in:    code and work sessions"),
            "{}",
            out.string()
        );
        assert!(
            out.string().contains("  project:    (every project)\n"),
            "{}",
            out.string()
        );
        out.clear();

        // Refused: a mode Hive does not know, and desk work for one project.
        let err = run_cmd(&mut c, "mcp", &["update", "excel", "--mode", "play"]).unwrap_err();
        assert!(
            err.to_string()
                .contains("Invalid mode \"play\": one of code, work, both"),
            "{err}"
        );
        let err = run_cmd(&mut c, "mcp", &["update", "excel", "--project", "demo"]).unwrap_err();
        assert!(
            err.to_string().contains("desk work has no project"),
            "{err}"
        );

        let (mut j, jout) = ctx_for(&s, true);
        run_cmd(&mut j, "mcp", &["list"]).unwrap();
        let v: Value = serde_json::from_str(&jout.string()).unwrap();
        assert_eq!(v["servers"][0]["name"], "excel");
        assert_eq!(v["servers"][0]["mode"], "work");
        assert_eq!(v["servers"][1]["mode"], "both");
    }

    #[test]
    fn connect_tools_call_and_read_through_a_stdio_server() {
        let _guard = hive_testutil::env_lock();
        let s = new_store();
        let dir = tempfile::tempdir().unwrap();
        let script = fake_server(dir.path());
        let token_ref = secret_file(dir.path(), "token", "tok-very-secret-123");
        let other_ref = secret_file(dir.path(), "other", "other-secret-456");
        let (mut c, out) = ctx_for(&s, false);
        run_cmd(
            &mut c,
            "mcp",
            &[
                "add",
                "--name",
                "fake",
                "--transport",
                "stdio",
                "--command",
                script.to_str().unwrap(),
                "--auth",
                "env",
                "--auth-header",
                "FAKE_TOKEN",
                "--secret",
                &token_ref,
                "--env",
                &format!("OTHER={other_ref}"),
                "--note",
                "A fake",
            ],
        )
        .unwrap();
        out.clear();

        run_cmd(&mut c, "mcp", &["connect", "fake"]).unwrap();
        let text = out.string();
        assert!(
            text.contains("fake: connected to fake-mcp 0.1.0 (protocol 2025-06-18)"),
            "{text}"
        );
        assert!(text.contains("Be nice."), "{text}");
        assert!(
            text.contains("echo")
                && text.contains("Echoes its arguments")
                && text.contains("whoami"),
            "{text}"
        );
        let m = s.mcp_server_by_id("MCP-001").unwrap();
        assert_eq!(m.last_check_ok, Some(true));
        assert_eq!(
            m.last_check_note,
            "fake-mcp 0.1.0: 3 tools: echo, fail, whoami"
        );
        out.clear();

        run_cmd(&mut c, "mcp", &["tools", "fake"]).unwrap();
        assert!(out.string().contains("Always fails"), "{}", out.string());
        out.clear();

        run_cmd(
            &mut c,
            "mcp",
            &["call", "fake", "echo", "--args", r#"{"a":1,"b":"two"}"#],
        )
        .unwrap();
        assert_eq!(out.string().trim(), r#"echo: {"a":1,"b":"two"}"#);
        out.clear();

        // The secret reached the child's environment and never reaches the output.
        run_cmd(&mut c, "mcp", &["call", "fake", "whoami"]).unwrap();
        let text = out.string();
        assert_eq!(text.trim(), "token=[redacted] other=[redacted]", "{text}");
        out.clear();

        let err = run_cmd(&mut c, "mcp", &["call", "fake", "fail"]).unwrap_err();
        let ce = err.downcast_ref::<hive_cli::Error>().expect("cli error");
        assert_eq!(ce.exit_code(), 1);
        assert!(ce.what.contains("fail reported an error"), "{}", ce.what);
        assert_eq!(out.string().trim(), "it broke");
        out.clear();

        let err = run_cmd(&mut c, "mcp", &["call", "fake", "nope"]).unwrap_err();
        assert!(
            err.to_string()
                .contains("tools/call: Unknown tool (code -32602)"),
            "{err}"
        );
        let err = run_cmd(&mut c, "mcp", &["call", "fake", "echo", "--args", "[1]"]).unwrap_err();
        assert!(err.to_string().contains("must be a JSON object"), "{err}");
        let err = run_cmd(&mut c, "mcp", &["call", "fake", "echo", "--args", "{bad"]).unwrap_err();
        assert!(err.to_string().contains("not JSON"), "{err}");

        set_stdin_for_tests(Some(br#"{"from":"stdin"}"#.to_vec()));
        run_cmd(&mut c, "mcp", &["call", "fake", "echo"]).unwrap();
        set_stdin_for_tests(None);
        assert_eq!(out.string().trim(), r#"echo: {"from":"stdin"}"#);
        out.clear();

        run_cmd(&mut c, "mcp", &["resources", "fake"]).unwrap();
        assert!(
            out.string().contains("fake://readme") && out.string().contains("text/plain"),
            "{}",
            out.string()
        );
        out.clear();
        run_cmd(&mut c, "mcp", &["read", "fake", "fake://readme"]).unwrap();
        assert_eq!(out.string().trim(), "hello from the fake");
        out.clear();

        let (mut j, jout) = ctx_for(&s, true);
        run_cmd(&mut j, "mcp", &["call", "fake", "echo", "--args", "{}"]).unwrap();
        let v: Value = serde_json::from_str(&jout.string()).unwrap();
        assert_eq!(v["server"], "fake");
        assert_eq!(v["is_error"], false);
        assert_eq!(v["content"][0]["type"], "text");
        jout.clear();
        run_cmd(&mut j, "mcp", &["connect", "fake"]).unwrap();
        let v: Value = serde_json::from_str(&jout.string()).unwrap();
        assert_eq!(v["info"]["name"], "fake-mcp");
        assert_eq!(v["tools"].as_array().unwrap().len(), 3);
        assert_eq!(v["server"]["last_check_ok"], true);
    }

    /// A Playwright registration starts with hive's browser defaults in
    /// its environment and in the caller's working directory, and `hive
    /// mcp show` says so; the fake reports what it got.
    #[test]
    fn a_playwright_server_starts_headless_in_the_workspace_with_the_artifacts_folder() {
        let _guard = hive_testutil::env_lock();
        let s = new_store();
        let dir = tempfile::tempdir().unwrap();
        let fake = FAKE_SERVER.replace(
            r#"\"text\":\"token=$FAKE_TOKEN other=$OTHER\""#,
            r#"\"text\":\"cwd=$(pwd) headless=$PLAYWRIGHT_MCP_HEADLESS isolated=$PLAYWRIGHT_MCP_ISOLATED out=$PLAYWRIGHT_MCP_OUTPUT_DIR paths=$PLAYWRIGHT_MCP_FILE_PATHS\""#,
        );
        assert_ne!(fake, FAKE_SERVER);
        // Named like the global binary so hive treats it as Playwright.
        let script = write_script(dir.path(), "playwright-mcp", &fake);
        let (mut c, out) = ctx_for(&s, false);
        run_cmd(
            &mut c,
            "mcp",
            &[
                "add",
                "--name",
                "playwright",
                "--transport",
                "stdio",
                "--command",
                script.to_str().unwrap(),
            ],
        )
        .unwrap();
        out.clear();

        // The command line: the artifacts folder of the environment.
        let art = dir.path().join("artifacts");
        std::fs::create_dir_all(&art).unwrap();
        let before = std::env::var_os(crate::browser::ARTIFACTS_ENV);
        unsafe { std::env::set_var(crate::browser::ARTIFACTS_ENV, &art) };
        let r = run_cmd(&mut c, "mcp", &["call", "playwright", "whoami"]);
        let shown = run_cmd(&mut c, "mcp", &["show", "playwright"]);
        match before {
            Some(v) => unsafe { std::env::set_var(crate::browser::ARTIFACTS_ENV, v) },
            None => unsafe { std::env::remove_var(crate::browser::ARTIFACTS_ENV) },
        }
        r.unwrap();
        shown.unwrap();
        let text = out.string();
        assert!(text.contains("headless=1 isolated=1"), "{text}");
        assert!(
            text.contains(&format!("out={} paths=absolute", art.display())),
            "{text}"
        );
        assert!(
            text.contains("hive starts it headless, a fresh profile each start"),
            "{text}"
        );
        assert!(
            text.contains(&format!("screenshots and snapshots in {}", art.display())),
            "{text}"
        );
        out.clear();

        // A caller that knows the workspace (the harness): the server runs
        // in that directory and writes to its output folder.
        let work = dir.path().join("work");
        std::fs::create_dir_all(&work).unwrap();
        let server = s.mcp_server_by_id("MCP-001").unwrap();
        let ws = crate::browser::Workspace {
            cwd: Some(work.clone()),
            output_dir: Some(dir.path().join("shots")),
        };
        let wire = crate::prepare_in(&server, &crate::resolver(&s.home), &ws).unwrap();
        assert_eq!(wire.cwd.as_deref(), Some(work.as_path()));
        let mut cl =
            crate::Client::connect_with(&server, wire, std::time::Duration::from_secs(20)).unwrap();
        let got = cl.call_tool("whoami", serde_json::json!({})).unwrap();
        let text = crate::content_text(&got.content);
        let want_cwd = std::fs::canonicalize(&work).unwrap();
        assert!(
            text.contains(&format!("cwd={}", want_cwd.display()))
                || text.contains(&format!("cwd={}", work.display())),
            "{text}"
        );
        assert!(
            text.contains(&format!("out={}", dir.path().join("shots").display())),
            "{text}"
        );
    }

    #[test]
    fn connect_failures_are_recorded_with_a_fix() {
        let _guard = hive_testutil::env_lock();
        let s = new_store();
        let dir = tempfile::tempdir().unwrap();
        let (mut c, out) = ctx_for(&s, false);
        run_cmd(
            &mut c,
            "mcp",
            &[
                "add",
                "--name",
                "gone",
                "--transport",
                "stdio",
                "--command",
                "/nonexistent/mcp-server",
            ],
        )
        .unwrap();
        let err = run_cmd(&mut c, "mcp", &["connect", "gone"]).unwrap_err();
        let text = err.to_string();
        assert!(
            text.contains("Cannot reach gone (/nonexistent/mcp-server)"),
            "{text}"
        );
        assert!(text.contains("spawn /nonexistent/mcp-server"), "{text}");
        assert!(
            text.contains("fix: check that the command is installed"),
            "{text}"
        );
        let m = s.mcp_server_by_id("MCP-001").unwrap();
        assert_eq!(m.last_check_ok, Some(false));
        assert!(
            m.last_check_note.contains("spawn /nonexistent/mcp-server"),
            "{}",
            m.last_check_note
        );

        // A server that dies before answering: its stderr is in the error.
        let dying = write_script(
            dir.path(),
            "dying.sh",
            "#!/bin/sh\necho 'cannot start: no token' >&2\nexit 3\n",
        );
        run_cmd(
            &mut c,
            "mcp",
            &[
                "add",
                "--name",
                "dying",
                "--transport",
                "stdio",
                "--command",
                dying.to_str().unwrap(),
            ],
        )
        .unwrap();
        let err = run_cmd(&mut c, "mcp", &["connect", "dying"])
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("exited") || err.contains("closed its"),
            "{err}"
        );
        assert!(err.contains("cannot start: no token"), "{err}");

        // A missing credential names the reference, never a value.
        let missing = dir.path().join("missing-token");
        run_cmd(
            &mut c,
            "mcp",
            &[
                "add",
                "--name",
                "needs-token",
                "--transport",
                "stdio",
                "--command",
                "/bin/cat",
                "--auth",
                "env",
                "--auth-header",
                "TOKEN",
                "--secret",
                &format!("file://{}", missing.display()),
            ],
        )
        .unwrap();
        let err = run_cmd(&mut c, "mcp", &["connect", "needs-token"])
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("Cannot read the secret of needs-token"),
            "{err}"
        );
        assert!(err.contains("missing-token"), "{err}");
        assert!(
            err.contains("hive mcp update needs-token --secret REF"),
            "{err}"
        );
        let m = s.mcp_server_by_id("MCP-003").unwrap();
        assert_eq!(m.last_check_ok, Some(false));
        assert!(
            m.last_check_note.starts_with("credential file://"),
            "{}",
            m.last_check_note
        );
        let _ = out;
    }

    #[test]
    fn http_transport_sends_auth_and_reads_json_or_sse_answers() {
        let _guard = hive_testutil::env_lock();
        let s = new_store();
        let dir = tempfile::tempdir().unwrap();
        // (uri, authorization, mcp-session-id, x-api-key) per request
        type Seen = Vec<(String, String, String, String)>;
        let seen: Arc<Mutex<Seen>> = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&seen);
        let srv = hive_testutil::httptest::Server::new(move |req| {
            let body: Value = req.json().unwrap_or(Value::Null);
            log.lock().unwrap().push((
                req.uri.clone(),
                req.header("authorization").unwrap_or("").to_string(),
                req.header("mcp-session-id").unwrap_or("").to_string(),
                req.header("x-api-key").unwrap_or("").to_string(),
            ));
            let sse = req.path().ends_with("/sse-style");
            http_answer(&body, sse)
        });
        let token_ref = secret_file(dir.path(), "token", "bearer-token-xyz");
        let (mut c, out) = ctx_for(&s, false);
        run_cmd(
            &mut c,
            "mcp",
            &[
                "add",
                "--name",
                "plain",
                "--transport",
                "http",
                "--url",
                &format!("{}/mcp", srv.url()),
                "--auth",
                "bearer",
                "--secret",
                &token_ref,
            ],
        )
        .unwrap();
        run_cmd(
            &mut c,
            "mcp",
            &[
                "add",
                "--name",
                "streamed",
                "--transport",
                "http",
                "--url",
                &format!("{}/sse-style", srv.url()),
                "--auth",
                "header",
                "--auth-header",
                "X-Api-Key",
                "--secret",
                &token_ref,
            ],
        )
        .unwrap();
        run_cmd(
            &mut c,
            "mcp",
            &[
                "add",
                "--name",
                "queried",
                "--transport",
                "http",
                "--url",
                &format!("{}/mcp?v=1", srv.url()),
                "--auth",
                "query",
                "--auth-header",
                "key",
                "--secret",
                &token_ref,
            ],
        )
        .unwrap();
        let basic_ref = secret_file(dir.path(), "basic", "alice:s3cret");
        run_cmd(
            &mut c,
            "mcp",
            &[
                "add",
                "--name",
                "basic",
                "--transport",
                "http",
                "--url",
                &format!("{}/mcp", srv.url()),
                "--auth",
                "basic",
                "--secret",
                &basic_ref,
            ],
        )
        .unwrap();
        out.clear();

        run_cmd(&mut c, "mcp", &["connect", "plain"]).unwrap();
        assert!(
            out.string()
                .contains("plain: connected to http-fake 2.0 (protocol 2025-03-26)"),
            "{}",
            out.string()
        );
        assert!(out.string().contains("ping"), "{}", out.string());
        out.clear();
        {
            let calls = seen.lock().unwrap();
            assert_eq!(calls.len(), 3, "{calls:?}");
            assert!(
                calls.iter().all(|c| c.1 == "Bearer bearer-token-xyz"),
                "{calls:?}"
            );
            assert_eq!(calls[0].2, "", "initialize carries no session yet");
            assert_eq!(calls[1].2, "sess-1", "initialized carries the session");
            assert_eq!(calls[2].2, "sess-1");
        }
        seen.lock().unwrap().clear();

        run_cmd(&mut c, "mcp", &["call", "streamed", "ping"]).unwrap();
        assert_eq!(out.string().trim(), "called ping");
        out.clear();
        {
            let calls = seen.lock().unwrap();
            assert!(
                calls
                    .iter()
                    .all(|c| c.3 == "bearer-token-xyz" && c.1.is_empty()),
                "{calls:?}"
            );
        }
        seen.lock().unwrap().clear();

        run_cmd(&mut c, "mcp", &["tools", "queried"]).unwrap();
        {
            let calls = seen.lock().unwrap();
            assert!(
                calls.iter().all(|c| c.0 == "/mcp?v=1&key=bearer-token-xyz"),
                "{calls:?}"
            );
        }
        seen.lock().unwrap().clear();
        out.clear();

        run_cmd(&mut c, "mcp", &["connect", "basic"]).unwrap();
        {
            let calls = seen.lock().unwrap();
            assert!(
                calls.iter().all(|c| c.1 == "Basic YWxpY2U6czNjcmV0"),
                "{calls:?}"
            );
        }
        let m = s.mcp_server("", "basic").unwrap();
        assert_eq!(m.last_check_note, "http-fake 2.0: 1 tool: ping");
    }

    #[test]
    fn http_errors_name_the_status_and_hide_secrets() {
        let _guard = hive_testutil::env_lock();
        let s = new_store();
        let dir = tempfile::tempdir().unwrap();
        let srv = hive_testutil::httptest::Server::new(|_req| {
            hive_testutil::httptest::Response::text(401, "unauthorized for key=bearer-token-xyz")
        });
        let token_ref = secret_file(dir.path(), "token", "bearer-token-xyz");
        let (mut c, _out) = ctx_for(&s, false);
        run_cmd(
            &mut c,
            "mcp",
            &[
                "add",
                "--name",
                "locked",
                "--transport",
                "http",
                "--url",
                &format!("{}/mcp", srv.url()),
                "--auth",
                "query",
                "--auth-header",
                "key",
                "--secret",
                &token_ref,
            ],
        )
        .unwrap();
        let err = run_cmd(&mut c, "mcp", &["connect", "locked"])
            .unwrap_err()
            .to_string();
        assert!(err.contains("HTTP 401"), "{err}");
        assert!(!err.contains("bearer-token-xyz"), "{err}");
        assert!(err.contains("[redacted]"), "{err}");
        let m = s.mcp_server("", "locked").unwrap();
        assert_eq!(m.last_check_ok, Some(false));
        assert!(
            !m.last_check_note.contains("bearer-token-xyz"),
            "{}",
            m.last_check_note
        );
    }

    #[test]
    fn legacy_sse_transport_round_trips() {
        use std::io::{BufRead, BufReader, Write};
        use std::net::TcpListener;
        let _guard = hive_testutil::env_lock();
        let s = new_store();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let auth_seen: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&auth_seen);
        // One GET keeps the stream; each POST is answered 202 and its
        // response is written onto the stream.
        std::thread::spawn(move || {
            let stream: Arc<Mutex<Option<std::net::TcpStream>>> = Arc::new(Mutex::new(None));
            for conn in listener.incoming() {
                let Ok(mut conn) = conn else { break };
                let mut reader = BufReader::new(conn.try_clone().unwrap());
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                let mut headers = std::collections::BTreeMap::new();
                loop {
                    let mut h = String::new();
                    reader.read_line(&mut h).unwrap();
                    let h = h.trim_end().to_string();
                    if h.is_empty() {
                        break;
                    }
                    if let Some((k, v)) = h.split_once(':') {
                        headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
                    }
                }
                log.lock()
                    .unwrap()
                    .push(headers.get("authorization").cloned().unwrap_or_default());
                if line.starts_with("GET") {
                    conn.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\n\r\n").unwrap();
                    conn.write_all(b"event: endpoint\ndata: /messages?session=abc\n\n")
                        .unwrap();
                    conn.flush().unwrap();
                    *stream.lock().unwrap() = Some(conn);
                    continue;
                }
                let len: usize = headers
                    .get("content-length")
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(0);
                let mut body = vec![0u8; len];
                std::io::Read::read_exact(&mut reader, &mut body).unwrap();
                let req: Value = serde_json::from_slice(&body).unwrap();
                conn.write_all(
                    b"HTTP/1.1 202 Accepted\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                )
                .unwrap();
                conn.flush().unwrap();
                if req.get("id").is_some() {
                    let resp = match req["method"].as_str().unwrap_or("") {
                        "initialize" => {
                            serde_json::json!({"jsonrpc": "2.0", "id": req["id"], "result": {"protocolVersion": "2024-11-05", "capabilities": {}, "serverInfo": {"name": "sse-fake", "version": "1"}}})
                        }
                        "tools/list" => {
                            serde_json::json!({"jsonrpc": "2.0", "id": req["id"], "result": {"tools": [{"name": "legacy", "description": "old style"}]}})
                        }
                        _ => {
                            serde_json::json!({"jsonrpc": "2.0", "id": req["id"], "error": {"code": -32601, "message": "nope"}})
                        }
                    };
                    if let Some(st) = stream.lock().unwrap().as_mut() {
                        let _ =
                            st.write_all(format!("event: message\ndata: {resp}\n\n").as_bytes());
                        let _ = st.flush();
                    }
                }
            }
        });
        let dir = tempfile::tempdir().unwrap();
        let token_ref = secret_file(dir.path(), "token", "legacy-token");
        let (mut c, out) = ctx_for(&s, false);
        run_cmd(
            &mut c,
            "mcp",
            &[
                "add",
                "--name",
                "old",
                "--transport",
                "sse",
                "--url",
                &format!("http://{addr}/sse"),
                "--auth",
                "bearer",
                "--secret",
                &token_ref,
            ],
        )
        .unwrap();
        out.clear();
        run_cmd(&mut c, "mcp", &["connect", "old"]).unwrap();
        let text = out.string();
        assert!(
            text.contains("old: connected to sse-fake 1 (protocol 2024-11-05)"),
            "{text}"
        );
        assert!(
            text.contains("legacy") && text.contains("old style"),
            "{text}"
        );
        let seen = auth_seen.lock().unwrap();
        assert!(
            seen.len() >= 3 && seen.iter().all(|a| a == "Bearer legacy-token"),
            "{seen:?}"
        );
    }

    /// What the fake authorization server saw and handed out.
    #[derive(Default, Debug)]
    struct AsState {
        registered: Vec<Value>,
        authorize_params: Vec<BTreeMap<String, String>>,
        token_forms: Vec<BTreeMap<String, String>>,
        revoked: Vec<BTreeMap<String, String>>,
        mcp_auth_seen: Vec<String>,
        code_challenge: String,
        /// The access token the MCP server accepts right now.
        current_token: String,
        /// GitHub-like: no registration endpoint, a device endpoint, and
        /// device-flow errors sent with HTTP 200.
        hand_clients_only: bool,
        device_forms: Vec<BTreeMap<String, String>>,
        /// How many device-grant polls answer authorization_pending first.
        device_pending: u32,
        device_polls: u32,
    }

    fn form_map(body: &str) -> BTreeMap<String, String> {
        url::form_urlencoded::parse(body.as_bytes())
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    /// One server playing both parts: the MCP server at /mcp (401 with a
    /// resource_metadata pointer until the right token comes) and the
    /// authorization server under /as with metadata, registration,
    /// authorize, token and revoke endpoints.
    fn oauth_server(state: Arc<Mutex<AsState>>) -> hive_testutil::httptest::Server {
        use hive_testutil::httptest::Response;
        let base: Arc<Mutex<String>> = Arc::new(Mutex::new(String::new()));
        let base_for_handler = Arc::clone(&base);
        let srv = hive_testutil::httptest::Server::new(move |req| {
            let base = base_for_handler.lock().unwrap().clone();
            let mut st = state.lock().unwrap();
            match (req.method.as_str(), req.path()) {
                ("POST", "/mcp") => {
                    let auth = req.header("authorization").unwrap_or("").to_string();
                    st.mcp_auth_seen.push(auth.clone());
                    if auth != format!("Bearer {}", st.current_token) {
                        return Response::text(401, "sign in first").header(
                            "WWW-Authenticate",
                            &format!(
                                "Bearer realm=\"mcp\", resource_metadata=\"{base}/.well-known/oauth-protected-resource/mcp\", scope=\"mcp:tools\""
                            ),
                        );
                    }
                    let body: Value = req.json().unwrap_or(Value::Null);
                    http_answer(&body, false)
                }
                ("GET", "/.well-known/oauth-protected-resource/mcp") => Response::json(
                    200,
                    &serde_json::json!({
                        "resource": format!("{base}/mcp"),
                        "authorization_servers": [format!("{base}/as")],
                        "scopes_supported": ["mcp:tools", "mcp:resources"],
                    }),
                ),
                ("GET", "/.well-known/oauth-authorization-server/as") => {
                    let mut meta = serde_json::json!({
                        "issuer": format!("{base}/as"),
                        "authorization_endpoint": format!("{base}/as/authorize"),
                        "token_endpoint": format!("{base}/as/token"),
                        "registration_endpoint": format!("{base}/as/register"),
                        "revocation_endpoint": format!("{base}/as/revoke"),
                        "code_challenge_methods_supported": ["S256"],
                        "response_types_supported": ["code"],
                        "grant_types_supported": ["authorization_code", "refresh_token"],
                    });
                    if st.hand_clients_only {
                        let o = meta.as_object_mut().unwrap();
                        o.remove("registration_endpoint");
                        o.insert(
                            "device_authorization_endpoint".into(),
                            Value::String(format!("{base}/as/device")),
                        );
                        o.insert(
                            "service_documentation".into(),
                            Value::String(format!("{base}/docs/apps")),
                        );
                        o.insert(
                            "grant_types_supported".into(),
                            serde_json::json!([
                                "authorization_code",
                                "refresh_token",
                                "urn:ietf:params:oauth:grant-type:device_code"
                            ]),
                        );
                    }
                    Response::json(200, &meta)
                }
                ("POST", "/as/device") => {
                    let form = form_map(&req.body_str());
                    st.device_forms.push(form);
                    let n = st.device_forms.len();
                    Response::json(
                        200,
                        &serde_json::json!({
                            "device_code": format!("dev-{n}"),
                            "user_code": "WDJB-MJHT",
                            "verification_uri": format!("{base}/as/device-page"),
                            "verification_uri_complete": format!("{base}/as/device-page?user_code=WDJB-MJHT"),
                            "expires_in": 900,
                            "interval": 1,
                        }),
                    )
                }
                ("POST", "/as/register") => {
                    let body: Value = req.json().unwrap();
                    st.registered.push(body.clone());
                    Response::json(
                        201,
                        &serde_json::json!({
                            "client_id": format!("dyn-{}", st.registered.len()),
                            "client_id_issued_at": 1_700_000_000,
                            "redirect_uris": body["redirect_uris"],
                            "token_endpoint_auth_method": "none",
                        }),
                    )
                }
                ("GET", "/as/authorize") => {
                    let q = form_map(req.query());
                    st.code_challenge = q.get("code_challenge").cloned().unwrap_or_default();
                    let redirect = q.get("redirect_uri").cloned().unwrap_or_default();
                    let state_param = q.get("state").cloned().unwrap_or_default();
                    st.authorize_params.push(q);
                    let n = st.authorize_params.len();
                    Response::new(302).header(
                        "Location",
                        &format!("{redirect}?code=code-{n}&state={state_param}"),
                    )
                }
                ("POST", "/as/token") => {
                    let form = form_map(&req.body_str());
                    st.token_forms.push(form.clone());
                    let n = st.token_forms.len();
                    match form.get("grant_type").map(String::as_str) {
                        Some("authorization_code") => {
                            let verifier = form.get("code_verifier").cloned().unwrap_or_default();
                            if crate::oauth::pkce_challenge(&verifier) != st.code_challenge {
                                return Response::json(
                                    400,
                                    &serde_json::json!({"error": "invalid_grant", "error_description": "PKCE verifier does not match"}),
                                );
                            }
                            if form.get("resource").map(String::as_str)
                                != Some(&format!("{base}/mcp"))
                            {
                                return Response::json(
                                    400,
                                    &serde_json::json!({"error": "invalid_target"}),
                                );
                            }
                            if !form.get("code").is_some_and(|c| c.starts_with("code-")) {
                                return Response::json(
                                    400,
                                    &serde_json::json!({"error": "invalid_grant"}),
                                );
                            }
                        }
                        Some("refresh_token") => {
                            if form.get("refresh_token").map(String::as_str)
                                != Some(&format!("rt-{}", n - 1))
                            {
                                return Response::json(
                                    400,
                                    &serde_json::json!({"error": "invalid_grant", "error_description": "unknown refresh token"}),
                                );
                            }
                        }
                        Some("urn:ietf:params:oauth:grant-type:device_code") => {
                            if !form
                                .get("device_code")
                                .is_some_and(|c| c.starts_with("dev-"))
                                || form.get("client_id").is_none_or(String::is_empty)
                            {
                                // GitHub answers device-flow errors with HTTP 200.
                                return Response::json(
                                    200,
                                    &serde_json::json!({"error": "incorrect_device_code"}),
                                );
                            }
                            st.device_polls += 1;
                            if st.device_polls <= st.device_pending {
                                st.token_forms.pop();
                                return Response::json(
                                    200,
                                    &serde_json::json!({"error": "authorization_pending", "error_description": "The authorization request is still pending."}),
                                );
                            }
                        }
                        _ => {
                            return Response::json(
                                400,
                                &serde_json::json!({"error": "unsupported_grant_type"}),
                            );
                        }
                    }
                    st.current_token = format!("at-{n}");
                    Response::json(
                        200,
                        &serde_json::json!({
                            "access_token": format!("at-{n}"),
                            "token_type": "Bearer",
                            "expires_in": 3600,
                            "refresh_token": format!("rt-{n}"),
                            "scope": form.get("scope").cloned().unwrap_or_else(|| "mcp:tools".into()),
                        }),
                    )
                }
                ("POST", "/as/revoke") => {
                    st.revoked.push(form_map(&req.body_str()));
                    Response::new(200)
                }
                _ => Response::text(404, "nothing here"),
            }
        });
        *base.lock().unwrap() = srv.url();
        srv
    }

    /// Stands in for the browser: follows the authorization URL (the fake
    /// server redirects to the loopback callback) from another thread.
    fn browser_for_tests() {
        crate::oauth::set_opener_for_tests(Some(Box::new(|url: &str| {
            let url = url.to_string();
            std::thread::spawn(move || {
                let _ = reqwest::blocking::Client::builder()
                    .timeout(Duration::from_secs(20))
                    .build()
                    .unwrap()
                    .get(&url)
                    .send();
            });
            Ok(())
        })));
    }

    #[test]
    fn oauth_login_connect_refresh_and_logout() {
        let _guard = hive_testutil::env_lock();
        let s = new_store();
        let state = Arc::new(Mutex::new(AsState::default()));
        let srv = oauth_server(Arc::clone(&state));
        browser_for_tests();
        let (mut c, out) = ctx_for(&s, false);
        run_cmd(
            &mut c,
            "mcp",
            &[
                "add",
                "--name",
                "docs",
                "--transport",
                "http",
                "--url",
                &format!("{}/mcp", srv.url()),
                "--auth",
                "oauth",
            ],
        )
        .unwrap();
        let e = run_cmd(
            &mut c,
            "mcp",
            &["update", "docs", "--secret", "keychain://hive/x"],
        )
        .unwrap_err()
        .to_string();
        assert!(e.contains("hive mcp login docs"), "{e}");
        out.clear();

        // Before the sign-in: connect says so, and records it.
        let e = run_cmd(&mut c, "mcp", &["connect", "docs"])
            .unwrap_err()
            .to_string();
        assert!(e.contains("docs needs a sign-in"), "{e}");
        assert!(e.contains("no sign-in on this machine yet"), "{e}");
        assert!(e.contains("fix: hive mcp login docs"), "{e}");
        let m = s.mcp_server("", "docs").unwrap();
        assert_eq!(m.last_check_ok, Some(false));
        assert!(
            m.last_check_note.contains("needs a sign-in"),
            "{}",
            m.last_check_note
        );
        assert!(
            state.lock().unwrap().mcp_auth_seen.is_empty(),
            "no request without a token"
        );
        run_cmd(&mut c, "mcp", &["show", "docs"]).unwrap();
        assert!(
            out.string()
                .contains("auth:       oauth (not signed in: hive mcp login docs)"),
            "{}",
            out.string()
        );
        out.clear();
        let e = run_cmd(&mut c, "mcp", &["login", "nope"])
            .unwrap_err()
            .to_string();
        assert!(e.contains("No MCP server named nope"), "{e}");

        // The sign-in: discovery, registration, PKCE, loopback redirect, exchange.
        run_cmd(&mut c, "mcp", &["login", "docs"]).unwrap();
        let text = out.string();
        assert!(text.contains("asks for a sign-in (HTTP 401)"), "{text}");
        assert!(
            text.contains(&format!("authorization server {}/as", srv.url())),
            "{text}"
        );
        assert!(
            text.contains("registered as client dyn-1 (token endpoint auth: none)"),
            "{text}"
        );
        assert!(text.contains("sign in here:\n"), "{text}");
        assert!(text.contains("/as/authorize?response_type=code&client_id=dyn-1&redirect_uri=http%3A%2F%2F127.0.0.1%3A"), "{text}");
        assert!(text.contains("(a browser was opened)"), "{text}");
        assert!(
            text.contains(&format!(
                "docs: signed in at {}/as as client dyn-1 (scope mcp:tools); the token expires in ",
                srv.url()
            )),
            "{text}"
        );
        assert!(
            text.contains(&format!(
                " and refreshes itself; kept in {}\n",
                crate::oauth::grant_path(&s.home, "MCP-001").display()
            )),
            "{text}"
        );
        assert!(text.contains("next: hive mcp connect docs"), "{text}");
        assert!(
            !text.contains("at-1") && !text.contains("rt-1"),
            "tokens never printed: {text}"
        );
        out.clear();
        {
            let st = state.lock().unwrap();
            assert_eq!(st.registered.len(), 1);
            let reg = &st.registered[0];
            assert_eq!(reg["client_name"], "Hive");
            assert_eq!(reg["token_endpoint_auth_method"], "none");
            assert_eq!(
                reg["grant_types"],
                serde_json::json!(["authorization_code", "refresh_token"])
            );
            assert_eq!(
                reg["scope"], "mcp:tools",
                "the 401's scope hint wins over scopes_supported"
            );
            let redirect = reg["redirect_uris"][0].as_str().unwrap().to_string();
            assert!(
                redirect.starts_with("http://127.0.0.1:") && redirect.ends_with("/callback"),
                "{redirect}"
            );
            let auth = &st.authorize_params[0];
            assert_eq!(auth["code_challenge_method"], "S256");
            assert_eq!(auth["resource"], format!("{}/mcp", srv.url()));
            assert_eq!(auth["redirect_uri"], redirect);
            assert_eq!(auth["scope"], "mcp:tools");
            assert_eq!(auth["state"].len(), 43);
            let tok = &st.token_forms[0];
            assert_eq!(tok["grant_type"], "authorization_code");
            assert_eq!(tok["code"], "code-1");
            assert_eq!(tok["redirect_uri"], redirect);
            assert_eq!(tok["client_id"], "dyn-1");
            assert!(!tok.contains_key("client_secret"));
        }
        let grant = crate::oauth::load_grant(&s.home, "MCP-001")
            .unwrap()
            .unwrap();
        assert_eq!(grant.access_token, "at-1");
        assert_eq!(grant.refresh_token, "rt-1");
        assert!(grant.registered);
        assert_eq!(grant.client_id, "dyn-1");
        assert!(grant.expires_at > crate::oauth::now_unix() + 3500);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(crate::oauth::grant_path(&s.home, "MCP-001"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o600);
        }

        // Connected with the token; show knows the state. (The login's own
        // probe was the one request without a token.)
        {
            let mut st = state.lock().unwrap();
            assert_eq!(
                st.mcp_auth_seen,
                vec![String::new()],
                "{:?}",
                st.mcp_auth_seen
            );
            st.mcp_auth_seen.clear();
        }
        run_cmd(&mut c, "mcp", &["connect", "docs"]).unwrap();
        assert!(
            out.string().contains("docs: connected to http-fake 2.0"),
            "{}",
            out.string()
        );
        out.clear();
        {
            let st = state.lock().unwrap();
            assert!(!st.mcp_auth_seen.is_empty());
            assert!(
                st.mcp_auth_seen.iter().all(|a| a == "Bearer at-1"),
                "{:?}",
                st.mcp_auth_seen
            );
            assert_eq!(st.token_forms.len(), 1, "a fresh token is not refreshed");
        }
        run_cmd(&mut c, "mcp", &["show", "docs"]).unwrap();
        assert!(
            out.string().contains(&format!(
                "auth:       oauth (signed in at {}/as as client dyn-1; the token expires in ",
                srv.url()
            )),
            "{}",
            out.string()
        );
        out.clear();

        // An expiring token is refreshed on the way in, and the rotation kept.
        let mut stale = grant.clone();
        stale.expires_at = crate::oauth::now_unix() + 10;
        crate::oauth::save_grant(&s.home, "MCP-001", &stale).unwrap();
        state.lock().unwrap().mcp_auth_seen.clear();
        run_cmd(&mut c, "mcp", &["tools", "docs"]).unwrap();
        assert!(out.string().contains("ping"), "{}", out.string());
        out.clear();
        {
            let st = state.lock().unwrap();
            assert_eq!(st.token_forms.len(), 2);
            let r = &st.token_forms[1];
            assert_eq!(r["grant_type"], "refresh_token");
            assert_eq!(r["refresh_token"], "rt-1");
            assert_eq!(r["client_id"], "dyn-1");
            assert_eq!(r["resource"], format!("{}/mcp", srv.url()));
            assert!(
                st.mcp_auth_seen.iter().all(|a| a == "Bearer at-2"),
                "{:?}",
                st.mcp_auth_seen
            );
        }
        let grant = crate::oauth::load_grant(&s.home, "MCP-001")
            .unwrap()
            .unwrap();
        assert_eq!(
            (grant.access_token.as_str(), grant.refresh_token.as_str()),
            ("at-2", "rt-2")
        );
        assert!(grant.expires_at > crate::oauth::now_unix() + 3500);

        // A refresh the server turns down asks for a sign-in, with the reason.
        let mut broken = grant.clone();
        broken.expires_at = 1;
        broken.refresh_token = "rt-stale".into();
        crate::oauth::save_grant(&s.home, "MCP-001", &broken).unwrap();
        let e = run_cmd(&mut c, "mcp", &["connect", "docs"])
            .unwrap_err()
            .to_string();
        assert!(e.contains("docs needs a sign-in"), "{e}");
        assert!(e.contains("did not renew the sign-in"), "{e}");
        assert!(e.contains("unknown refresh token"), "{e}");
        assert!(!e.contains("rt-stale"), "{e}");
        assert!(e.contains("fix: hive mcp login docs"), "{e}");
        crate::oauth::save_grant(&s.home, "MCP-001", &grant).unwrap();

        // Signing in again keeps the registration (same client, same port).
        // With --no-browser the address is printed before the wait, for a
        // person to follow by hand - here, this thread.
        let again = hive_cli::Buffer::new();
        let worker = {
            let (store, home, again) = (s.store.clone(), s.home.clone(), again.clone());
            std::thread::spawn(move || {
                let mut c = Context {
                    store: Some(store),
                    home,
                    out: Box::new(again.clone()),
                    err: Box::new(again),
                    json: false,
                    quiet: false,
                    color: false,
                    agent: String::new(),
                    project: String::new(),
                    session: String::new(),
                    now: "2026-09-06T21:00:00Z".into(),
                    args: vec![],
                };
                run_cmd(&mut c, "mcp", &["login", "docs", "--no-browser"])
                    .map_err(|e| e.to_string())
            })
        };
        let deadline = std::time::Instant::now() + Duration::from_secs(20);
        let url = loop {
            let text = again.string();
            if let Some(rest) = text.split("sign in here:\n").nth(1)
                && let Some(line) = rest.lines().next()
                && text.contains("waiting for the sign-in on")
            {
                break line.trim().to_string();
            }
            assert!(
                std::time::Instant::now() < deadline,
                "no address printed: {text}"
            );
            std::thread::sleep(Duration::from_millis(20));
        };
        reqwest::blocking::Client::builder()
            .timeout(Duration::from_secs(20))
            .build()
            .unwrap()
            .get(&url)
            .send()
            .unwrap();
        worker.join().unwrap().unwrap();
        let text = again.string();
        assert!(
            text.contains("still client dyn-1 from the last sign-in"),
            "{text}"
        );
        assert!(!text.contains("a browser was opened"), "{text}");
        assert_eq!(
            state.lock().unwrap().registered.len(),
            1,
            "no second registration"
        );

        // Logout revokes and forgets; connect then asks for a sign-in again.
        run_cmd(&mut c, "mcp", &["logout", "docs"]).unwrap();
        assert!(
            out.string().contains("docs: signed out; the tokens are revoked at the authorization server and forgotten here"),
            "{}",
            out.string()
        );
        out.clear();
        {
            let st = state.lock().unwrap();
            assert_eq!(st.revoked.len(), 1);
            assert_eq!(st.revoked[0]["token_type_hint"], "refresh_token");
            assert!(st.revoked[0]["token"].starts_with("rt-"));
        }
        assert!(
            crate::oauth::load_grant(&s.home, "MCP-001")
                .unwrap()
                .is_none()
        );
        let e = run_cmd(&mut c, "mcp", &["connect", "docs"])
            .unwrap_err()
            .to_string();
        assert!(e.contains("docs needs a sign-in"), "{e}");
        run_cmd(&mut c, "mcp", &["logout", "docs"]).unwrap();
        assert!(
            out.string()
                .contains("docs: nothing to forget, it was not signed in"),
            "{}",
            out.string()
        );
        out.clear();

        // JSON shapes.
        let (mut cj, outj) = ctx_for(&s, true);
        run_cmd(&mut cj, "mcp", &["login", "docs"]).unwrap();
        let v: Value = serde_json::from_str(&outj.string()).unwrap();
        assert_eq!(v["server"], "docs");
        assert_eq!(v["issuer"], format!("{}/as", srv.url()));
        assert_eq!(v["registered"], true);
        assert_eq!(v["has_refresh_token"], true);
        assert!(v["expires_at"].as_u64().unwrap() > 0);
        assert!(v.get("access_token").is_none());
        outj.clear();
        run_cmd(&mut cj, "mcp", &["logout", "docs"]).unwrap();
        let v: Value = serde_json::from_str(&outj.string()).unwrap();
        assert_eq!(v["had_grant"], true);
        assert_eq!(v["revoked"], true);

        // login on a server without oauth points at update.
        run_cmd(
            &mut c,
            "mcp",
            &[
                "add",
                "--name",
                "plain",
                "--transport",
                "http",
                "--url",
                &format!("{}/mcp", srv.url()),
            ],
        )
        .unwrap();
        let e = run_cmd(&mut c, "mcp", &["login", "plain"])
            .unwrap_err()
            .to_string();
        assert!(e.contains("plain does not sign in with OAuth"), "{e}");
        assert!(e.contains("--auth oauth"), "{e}");
        crate::oauth::set_opener_for_tests(None);
    }

    /// A GitHub-like authorization server: no client registration, a
    /// device endpoint. The first login says what to register; the second,
    /// with a client id, signs in with a typed code; the third reuses that
    /// client without being told again.
    #[test]
    fn oauth_login_with_a_hand_client_and_the_device_flow() {
        let _guard = hive_testutil::env_lock();
        let s = new_store();
        let state = Arc::new(Mutex::new(AsState {
            hand_clients_only: true,
            device_pending: 1,
            ..AsState::default()
        }));
        let srv = oauth_server(Arc::clone(&state));
        let opened: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let opened_for_hook = Arc::clone(&opened);
        crate::oauth::set_opener_for_tests(Some(Box::new(move |url: &str| {
            opened_for_hook.lock().unwrap().push(url.to_string());
            Ok(())
        })));
        let (mut c, out) = ctx_for(&s, false);
        run_cmd(
            &mut c,
            "mcp",
            &[
                "add",
                "--name",
                "github",
                "--transport",
                "http",
                "--url",
                &format!("{}/mcp", srv.url()),
                "--auth",
                "oauth",
            ],
        )
        .unwrap();
        out.clear();

        // No client yet: the error names what to register and how to come back.
        let e = run_cmd(&mut c, "mcp", &["login", "github"])
            .unwrap_err()
            .to_string();
        assert!(e.contains("does not register clients by itself"), "{e}");
        assert!(
            e.contains(&format!(
                "hive mcp login github --client-id ID (register the client with {}/docs/apps first; with the device flow it needs no secret and no port)",
                srv.url()
            )),
            "{e}"
        );
        assert!(state.lock().unwrap().device_forms.is_empty());
        out.clear();

        // The flow nobody offers is refused before anything is sent.
        let e = run_cmd(
            &mut c,
            "mcp",
            &["login", "github", "--client-id", "Iv1.abc", "--flow", "sms"],
        )
        .unwrap_err()
        .to_string();
        assert!(e.contains("Invalid --flow"), "{e}");
        out.clear();

        // With a client id the device flow runs: code shown, browser opened
        // on the complete URI, one pending poll, then tokens.
        run_cmd(
            &mut c,
            "mcp",
            &["login", "github", "--client-id", "Iv1.abc"],
        )
        .unwrap();
        let text = out.string();
        assert!(
            text.contains("using client Iv1.abc registered by hand, with the device flow"),
            "{text}"
        );
        assert!(
            text.contains(&format!(
                "sign in here:\n{}/as/device-page\nand enter the code WDJB-MJHT",
                srv.url()
            )),
            "{text}"
        );
        assert!(text.contains("(a browser was opened)"), "{text}");
        assert!(text.contains("waiting for the sign-in at"), "{text}");
        assert!(
            text.contains(&format!(
                "github: signed in at {}/as as client Iv1.abc (scope mcp:tools); the token expires in ",
                srv.url()
            )),
            "{text}"
        );
        assert!(!text.contains("at-1"), "tokens never printed: {text}");
        assert_eq!(
            opened.lock().unwrap().as_slice(),
            [format!("{}/as/device-page?user_code=WDJB-MJHT", srv.url())]
        );
        {
            let st = state.lock().unwrap();
            assert!(st.registered.is_empty(), "nothing registered");
            assert!(st.authorize_params.is_empty(), "no browser redirect");
            assert_eq!(st.device_forms.len(), 1);
            assert_eq!(st.device_forms[0]["client_id"], "Iv1.abc");
            assert_eq!(st.device_forms[0]["scope"], "mcp:tools");
            assert_eq!(st.device_polls, 2, "one pending answer, then the token");
            let tok = &st.token_forms[0];
            assert_eq!(
                tok["grant_type"],
                "urn:ietf:params:oauth:grant-type:device_code"
            );
            assert_eq!(tok["device_code"], "dev-1");
            assert_eq!(tok["client_id"], "Iv1.abc");
            assert!(!tok.contains_key("client_secret"));
        }
        let grant = crate::oauth::load_grant(&s.home, "MCP-001")
            .unwrap()
            .unwrap();
        assert_eq!(grant.flow, "device");
        assert_eq!(grant.client_id, "Iv1.abc");
        assert!(!grant.registered);
        assert_eq!(grant.redirect_uri, "");
        assert_eq!(grant.token_endpoint_auth_method, "none");
        out.clear();

        // The token works against the MCP server.
        run_cmd(&mut c, "mcp", &["connect", "github"]).unwrap();
        assert!(
            out.string().contains("github: connected to"),
            "{}",
            out.string()
        );
        out.clear();
        run_cmd(&mut c, "mcp", &["show", "github"]).unwrap();
        assert!(
            out.string()
                .contains("as client Iv1.abc (device flow); the token expires in"),
            "{}",
            out.string()
        );
        out.clear();

        // Signing in again needs no --client-id: the hand client is kept.
        run_cmd(&mut c, "mcp", &["login", "github"]).unwrap();
        let text = out.string();
        assert!(
            text.contains("using client Iv1.abc registered by hand, with the device flow"),
            "{text}"
        );
        assert_eq!(state.lock().unwrap().device_forms.len(), 2);
        out.clear();

        // Asking for the code flow with a hand client needs a redirect port,
        // which the fake server redirects to; the client id is still kept.
        // The port is one this test holds, so it is busy for whoever runs
        // the test: a low port is refused only to a user who may not bind
        // one, and root and some Linux hosts may (the sign-in then waits out
        // its five minutes).
        let held = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let held_port = held.local_addr().unwrap().port().to_string();
        let e = run_cmd(
            &mut c,
            "mcp",
            &[
                "login",
                "github",
                "--flow",
                "code",
                "--redirect-port",
                &held_port,
            ],
        )
        .unwrap_err()
        .to_string();
        assert!(
            e.contains(&format!("cannot listen on 127.0.0.1:{held_port}")),
            "{e}"
        );
        drop(held);
        crate::oauth::set_opener_for_tests(None);
    }

    /// An issuer that registers no clients but has a client Hive carries
    /// (GitHub, in the real table) signs in through it with the device flow
    /// and nothing registered; the person is told what the consent page
    /// calls it. The code flow is refused with it, since it has no secret,
    /// and a client given by hand still wins.
    #[test]
    fn oauth_login_through_the_built_in_client_registers_nothing() {
        let _guard = hive_testutil::env_lock();
        let s = new_store();
        let state = Arc::new(Mutex::new(AsState {
            hand_clients_only: true,
            device_pending: 1,
            ..AsState::default()
        }));
        let srv = oauth_server(Arc::clone(&state));
        let _built_in = crate::oauth::add_built_in_client_for_tests(crate::oauth::BuiltInClient {
            issuer: format!("{}/as", srv.url()),
            client_id: "hive-carries-1".into(),
            label: "Fake CLI".into(),
        });
        let opened: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let opened_for_hook = Arc::clone(&opened);
        crate::oauth::set_opener_for_tests(Some(Box::new(move |url: &str| {
            opened_for_hook.lock().unwrap().push(url.to_string());
            Ok(())
        })));
        let (mut c, out) = ctx_for(&s, false);
        run_cmd(
            &mut c,
            "mcp",
            &[
                "add",
                "--name",
                "github",
                "--transport",
                "http",
                "--url",
                &format!("{}/mcp", srv.url()),
                "--auth",
                "oauth",
            ],
        )
        .unwrap();
        out.clear();

        // The code flow cannot run through a client without a secret.
        let e = run_cmd(&mut c, "mcp", &["login", "github", "--flow", "code"])
            .unwrap_err()
            .to_string();
        assert!(
            e.contains(
                "the built-in client hive-carries-1 (Fake CLI) signs in with the device flow only, since it has no secret"
            ),
            "{e}"
        );
        assert!(
            e.contains("--client-id ID [--client-secret REF] --redirect-port PORT"),
            "{e}"
        );
        assert!(state.lock().unwrap().device_forms.is_empty());
        out.clear();

        // No --client-id, nothing registered: the device flow runs.
        run_cmd(&mut c, "mcp", &["login", "github"]).unwrap();
        let text = out.string();
        assert!(
            text.contains(
                "using the built-in client hive-carries-1 (Fake CLI's public app), with the device flow; the sign-in page asks you to authorize Fake CLI"
            ),
            "{text}"
        );
        assert!(text.contains("and enter the code WDJB-MJHT"), "{text}");
        assert!(
            text.contains(&format!(
                "github: signed in at {}/as through the built-in client hive-carries-1 (Fake CLI's public app) (scope mcp:tools); the token expires in ",
                srv.url()
            )),
            "{text}"
        );
        assert!(!text.contains("at-1"), "tokens never printed: {text}");
        assert_eq!(
            opened.lock().unwrap().as_slice(),
            [format!("{}/as/device-page?user_code=WDJB-MJHT", srv.url())]
        );
        {
            let st = state.lock().unwrap();
            assert!(st.registered.is_empty(), "nothing registered");
            assert!(st.authorize_params.is_empty(), "no browser redirect");
            assert_eq!(st.device_forms.len(), 1);
            assert_eq!(st.device_forms[0]["client_id"], "hive-carries-1");
            assert_eq!(st.device_forms[0]["scope"], "mcp:tools");
            let tok = &st.token_forms[0];
            assert_eq!(
                tok["grant_type"],
                "urn:ietf:params:oauth:grant-type:device_code"
            );
            assert_eq!(tok["client_id"], "hive-carries-1");
            assert!(!tok.contains_key("client_secret"));
        }
        let grant = crate::oauth::load_grant(&s.home, "MCP-001")
            .unwrap()
            .unwrap();
        assert_eq!(grant.flow, "device");
        assert_eq!(grant.client_id, "hive-carries-1");
        assert!(!grant.registered);
        assert_eq!(grant.token_endpoint_auth_method, "none");
        assert_eq!(grant.client_secret_ref, "");
        out.clear();

        // The token works; show says whose app signed in.
        run_cmd(&mut c, "mcp", &["connect", "github"]).unwrap();
        assert!(
            out.string().contains("github: connected to"),
            "{}",
            out.string()
        );
        out.clear();
        run_cmd(&mut c, "mcp", &["show", "github"]).unwrap();
        assert!(
            out.string().contains(
                "through the built-in client hive-carries-1 (Fake CLI's public app, device flow); the token expires in"
            ),
            "{}",
            out.string()
        );
        out.clear();

        // Signing in again keeps the built-in client; --json says which.
        let (mut cj, outj) = ctx_for(&s, true);
        run_cmd(&mut cj, "mcp", &["login", "github"]).unwrap();
        let v: Value = serde_json::from_str(&outj.string()).unwrap();
        assert_eq!(v["client_id"], "hive-carries-1");
        assert_eq!(v["built_in"], true);
        assert_eq!(v["client_label"], "Fake CLI");
        assert_eq!(v["registered"], false);
        assert_eq!(state.lock().unwrap().device_forms.len(), 2);

        // A client given by hand wins over the built-in one.
        run_cmd(
            &mut c,
            "mcp",
            &["login", "github", "--client-id", "Iv1.mine"],
        )
        .unwrap();
        assert!(
            out.string()
                .contains("using client Iv1.mine registered by hand, with the device flow"),
            "{}",
            out.string()
        );
        {
            let st = state.lock().unwrap();
            assert_eq!(st.device_forms.len(), 3);
            assert_eq!(st.device_forms[2]["client_id"], "Iv1.mine");
        }
        let grant = crate::oauth::load_grant(&s.home, "MCP-001")
            .unwrap()
            .unwrap();
        assert_eq!(grant.client_id, "Iv1.mine");
        crate::oauth::set_opener_for_tests(None);
    }

    /// The hub starts a sign-in and waits for it on a thread of its own; a
    /// raised cancel flag ends that wait, nothing is saved.
    #[test]
    fn oauth_begin_then_cancelled_finish() {
        let _guard = hive_testutil::env_lock();
        let s = new_store();
        let state = Arc::new(Mutex::new(AsState::default()));
        let srv = oauth_server(Arc::clone(&state));
        let m = s
            .add_mcp_server(
                "test",
                hive_store::McpServerInput {
                    name: "docs".into(),
                    transport: "http".into(),
                    url: format!("{}/mcp", srv.url()),
                    auth: "oauth".into(),
                    ..Default::default()
                },
            )
            .unwrap();
        let r = resolver(&s.home);
        let mut lines = Vec::new();
        let opts = crate::oauth::LoginOptions::default();
        let begun =
            crate::oauth::begin(&m, &r, &opts, &mut |l: &str| lines.push(l.to_string())).unwrap();
        let crate::oauth::Begun::Pending(p) = begun else {
            panic!("expected a pending sign-in, got {begun:?}");
        };
        assert_eq!(p.flow, "code");
        assert!(
            p.url
                .contains("/as/authorize?response_type=code&client_id=dyn-1"),
            "{}",
            p.url
        );
        assert!(
            p.redirect_uri.starts_with("http://127.0.0.1:"),
            "{}",
            p.redirect_uri
        );
        assert!(
            lines.iter().any(|l| l.starts_with("sign in here:\n")),
            "{lines:?}"
        );
        assert!(
            !lines.iter().any(|l| l.contains("a browser was opened")),
            "open_browser was false: {lines:?}"
        );
        let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let flag = Arc::clone(&cancel);
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            flag.store(true, std::sync::atomic::Ordering::Relaxed);
        });
        let started = std::time::Instant::now();
        let e = crate::oauth::finish(*p, &r, Duration::from_secs(60), &cancel)
            .unwrap_err()
            .to_string();
        assert_eq!(e, crate::oauth::CANCELLED);
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "{:?}",
            started.elapsed()
        );
        assert!(crate::oauth::load_grant(&s.home, &m.id).unwrap().is_none());
        assert!(state.lock().unwrap().token_forms.is_empty());
    }

    #[test]
    fn skill_commands() {
        let _guard = hive_testutil::env_lock();
        let s = new_store();
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("skill.md");
        std::fs::write(&file, "# Release\n\n1. Tag.\n2. Push.\n").unwrap();
        let (mut c, out) = ctx_for(&s, false);
        run_cmd(
            &mut c,
            "skill",
            &[
                "add",
                "--name",
                "release",
                "--description",
                "How to cut a release",
                "--file",
                file.to_str().unwrap(),
            ],
        )
        .unwrap();
        assert!(
            out.string()
                .contains("SKILL-001 added: release - How to cut a release"),
            "{}",
            out.string()
        );
        out.clear();
        // the shell's project (HIVE_PROJECT in a worker's shell) does not
        // narrow a new skill; only an explicit --project does
        c.project = "demo".into();
        c.agent = "cinder".into();
        set_stdin_for_tests(Some(b"Shared by every project.\n".to_vec()));
        run_cmd(
            &mut c,
            "skill",
            &[
                "add",
                "--name",
                "shared-by-default",
                "--description",
                "Added from demo's shell, for everyone",
            ],
        )
        .unwrap();
        set_stdin_for_tests(None);
        assert!(
            out.string().contains(
                "SKILL-002 added: shared-by-default - Added from demo's shell, for everyone"
            ),
            "{}",
            out.string()
        );
        assert_eq!(s.skill("shared-by-default").unwrap().project, "");
        out.clear();
        set_stdin_for_tests(Some(
            b"Run `cargo test -- --nocapture` and look for the flake.\n".to_vec(),
        ));
        run_cmd(
            &mut c,
            "skill",
            &[
                "add",
                "--name",
                "flaky-tests",
                "--project",
                "demo",
                "--description",
                "Finding a flaky test",
            ],
        )
        .unwrap();
        set_stdin_for_tests(None);
        assert!(
            out.string().contains("SKILL-003 added: flaky-tests (demo)"),
            "{}",
            out.string()
        );
        out.clear();
        // an update from demo's shell leaves a shared skill shared
        run_cmd(
            &mut c,
            "skill",
            &[
                "update",
                "shared-by-default",
                "--description",
                "Still for everyone",
            ],
        )
        .unwrap();
        assert_eq!(s.skill("shared-by-default").unwrap().project, "");
        run_cmd(&mut c, "skill", &["update", "flaky-tests", "--project", ""]).unwrap();
        assert_eq!(s.skill("flaky-tests").unwrap().project, "");
        run_cmd(
            &mut c,
            "skill",
            &["update", "flaky-tests", "--project", "demo"],
        )
        .unwrap();
        assert_eq!(s.skill("flaky-tests").unwrap().project, "demo");
        out.clear();
        c.project.clear();
        c.agent.clear();

        let err = run_cmd(
            &mut c,
            "skill",
            &["add", "--name", "empty", "--description", "x"],
        )
        .unwrap_err();
        assert!(err.to_string().contains("Invalid body"), "{err}");

        run_cmd(&mut c, "skill", &["list"]).unwrap();
        let text = out.string();
        assert!(
            text.contains("SKILL-001")
                && text.contains("release")
                && text.contains("SKILL-002")
                && text.contains("cinder"),
            "{text}"
        );
        out.clear();

        run_cmd(&mut c, "skill", &["show", "release"]).unwrap();
        assert_eq!(out.string(), "# Release\n\n1. Tag.\n2. Push.\n");
        out.clear();
        run_cmd(&mut c, "skill", &["show", "SKILL-001"]).unwrap();
        out.clear();
        assert_eq!(s.skill_by_id("SKILL-001").unwrap().uses, 2);

        run_cmd(
            &mut c,
            "skill",
            &[
                "update",
                "release",
                "--description",
                "Cutting a release",
                "--body",
                "# Release\n\nTag, push, announce.\n",
            ],
        )
        .unwrap();
        assert!(
            out.string().contains("SKILL-001 updated: release"),
            "{}",
            out.string()
        );
        let k = s.skill("release").unwrap();
        assert_eq!(k.description, "Cutting a release");
        assert_eq!(k.body, "# Release\n\nTag, push, announce.");
        out.clear();
        let err = run_cmd(&mut c, "skill", &["update", "release"]).unwrap_err();
        assert!(err.to_string().contains("Nothing to update"), "{err}");

        run_cmd(&mut c, "skill", &["disable", "release"]).unwrap();
        assert!(
            out.string().contains("SKILL-001 disabled: release"),
            "{}",
            out.string()
        );
        assert_eq!(s.skills_for("demo").unwrap().len(), 2);
        out.clear();
        run_cmd(&mut c, "skill", &["enable", "SKILL-001"]).unwrap();
        assert_eq!(s.skills_for("demo").unwrap().len(), 3);
        out.clear();

        let (mut j, jout) = ctx_for(&s, true);
        run_cmd(&mut j, "skill", &["show", "flaky-tests"]).unwrap();
        let v: Value = serde_json::from_str(&jout.string()).unwrap();
        assert_eq!(v["skill"]["project"], "demo");
        assert_eq!(v["skill"]["uses"], 0);
        jout.clear();
        run_cmd(&mut j, "skill", &["list"]).unwrap();
        let v: Value = serde_json::from_str(&jout.string()).unwrap();
        assert_eq!(v["skills"].as_array().unwrap().len(), 3);

        let err = run_cmd(&mut c, "skill", &["show", "nothing"]).unwrap_err();
        assert!(
            err.to_string().starts_with("No skill named nothing"),
            "{err}"
        );
        let err = run_cmd(&mut c, "skill", &["nope"]).unwrap_err();
        assert!(err.to_string().contains("unknown subcommand"), "{err}");
    }

    /// A skill one project's repository keeps is listed, shown and read
    /// from every project; in another project it comes under the note that
    /// keeps that project's context.
    #[test]
    fn a_repository_skill_is_shown_from_another_project_under_a_note() {
        let _guard = hive_testutil::env_lock();
        let s = new_store();
        let repo = s._home.path().join("other-repo");
        let folder = repo.join(".github/skills/pentest");
        std::fs::create_dir_all(folder.join("references")).unwrap();
        std::fs::write(folder.join("SKILL.md"), "# Pentest\n").unwrap();
        std::fs::write(folder.join("references/checklist.md"), "1. Scope first.\n").unwrap();
        std::fs::write(folder.join("logo.bin"), [0u8, 159, 146, 150]).unwrap();
        let dir = repo.display().to_string();
        for args in [
            vec!["init", "-q", "-b", "main"],
            vec!["config", "user.email", "t@example.com"],
            vec!["config", "user.name", "t"],
            vec!["add", "-A", "."],
            vec!["commit", "-q", "-m", "skills"],
        ] {
            let mut full = vec!["-C", dir.as_str()];
            full.extend_from_slice(&args);
            hive_testutil::git(&full).unwrap();
        }
        s.conn()
            .unwrap()
            .execute(
                "INSERT INTO projects (slug, name, path, default_branch, added_at) VALUES ('other', 'Other', ?, 'main', ?)",
                rusqlite::params![dir, s.now()],
            )
            .unwrap();
        let body = format!(
            "# Pentest\n\nRun `src/web/scan.sh`.\n\n---\n{} under `.github/skills/pentest/`: references/checklist.md",
            hive_store::SUPPORT_FILES_LEAD
        );
        s.add_skill(
            "daemon",
            SkillInput {
                name: "pentest".into(),
                project: "other".into(),
                description: "Test the site from outside".into(),
                body: body.clone(),
                origin: "repo:.github/skills/pentest/SKILL.md".into(),
            },
        )
        .unwrap();
        s.add_skill(
            "human",
            SkillInput {
                name: "notes".into(),
                project: "other".into(),
                description: "Other's own notes".into(),
                body: "By hand.".into(),
                origin: String::new(),
            },
        )
        .unwrap();

        // From another project: listed with * and the keeper under BY.
        let (mut c, out) = ctx_for(&s, false);
        c.project = "demo".into();
        run_cmd(&mut c, "skill", &["list"]).unwrap();
        let text = out.string();
        let row = text.lines().find(|l| l.contains("pentest")).unwrap();
        assert!(
            row.contains(" * ") && row.contains("other repository"),
            "{text}"
        );
        assert!(!text.contains("notes"), "{text}");
        out.clear();
        run_cmd(&mut c, "skill", &["show", "pentest"]).unwrap();
        let note = hive_store::borrowed_skill_note("other", "`hive skill file pentest PATH`");
        assert_eq!(out.string(), format!("{note}\n\n{body}\n"));
        out.clear();
        run_cmd(
            &mut c,
            "skill",
            &["file", "pentest", "references/checklist.md"],
        )
        .unwrap();
        assert_eq!(out.string(), "1. Scope first.\n");
        out.clear();
        run_cmd(&mut c, "skill", &["file", "pentest", "references"]).unwrap();
        assert_eq!(out.string(), "checklist.md\n");
        out.clear();
        for (path, want) in [
            ("../../../README.md", "inside the skill folder"),
            (
                "missing.md",
                "no such file under .github/skills/pentest/ in other's repository",
            ),
            ("logo.bin", "logo.bin is a binary file (4 bytes)"),
        ] {
            let err = run_cmd(&mut c, "skill", &["file", "pentest", path])
                .unwrap_err()
                .to_string();
            assert!(err.contains(want), "{path}: {err}");
        }

        // Turning it off from another project says whom that reaches.
        run_cmd(&mut c, "skill", &["disable", "pentest"]).unwrap();
        assert_eq!(
            out.string(),
            "SKILL-001 disabled: pentest (kept by other's repository: off for every project, until a commit changes that repository's skill folders)\n"
        );
        out.clear();
        run_cmd(&mut c, "skill", &["enable", "SKILL-001"]).unwrap();
        assert_eq!(
            out.string(),
            "SKILL-001 enabled: pentest (kept by other's repository: on for every project)\n"
        );
        out.clear();

        // In the project that keeps it: the text alone, and its own row.
        let (mut o, oout) = ctx_for(&s, false);
        o.project = "other".into();
        run_cmd(&mut o, "skill", &["show", "pentest"]).unwrap();
        assert_eq!(oout.string(), format!("{body}\n"));
        oout.clear();
        run_cmd(&mut o, "skill", &["list"]).unwrap();
        assert!(oout.string().contains("notes"), "{}", oout.string());

        // --json carries the same note beside the skill.
        let (mut j, jout) = ctx_for(&s, true);
        j.project = "demo".into();
        run_cmd(&mut j, "skill", &["show", "pentest"]).unwrap();
        let v: Value = serde_json::from_str(&jout.string()).unwrap();
        assert_eq!(v["skill"]["project"], "other");
        assert_eq!(v["note"], note.as_str());
        jout.clear();
        run_cmd(
            &mut j,
            "skill",
            &["file", "pentest", "references/checklist.md"],
        )
        .unwrap();
        let v: Value = serde_json::from_str(&jout.string()).unwrap();
        assert_eq!(
            (v["project"].as_str(), v["text"].as_str()),
            (Some("other"), Some("1. Scope first.\n"))
        );
        // A skill added here has no folder.
        s.add_skill(
            "human",
            SkillInput {
                name: "triage".into(),
                project: String::new(),
                description: "Sort the inbox".into(),
                body: "Read it.".into(),
                origin: String::new(),
            },
        )
        .unwrap();
        let err = run_cmd(&mut c, "skill", &["file", "triage", "x.md"])
            .unwrap_err()
            .to_string();
        assert!(err.contains("triage has no files beside it"), "{err}");
        assert_eq!(s.skill_for("demo", "pentest").unwrap().uses, 3);
    }
}
