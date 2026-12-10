//! Hive's own copy of the MCP registry.
//!
//! The official MCP Registry (registry.modelcontextprotocol.io) lists tens
//! of thousands of MCP servers. Its own page says it "is not intended to be
//! directly consumed by host applications", and names the way meant for
//! them: a downstream copy. So Hive never asks the registry on a person's
//! behalf. A nightly job on Hive's repository runs [`build`] and publishes
//! what it wrote - a manifest (`mcp-index.json`) and the data it names (one
//! compact server per line, gzipped). Every Hive fetches that copy at most
//! once a day ([`ensure`]), keeps it under `<home>/cache/mcp-registry`
//! and searches it here ([`search`]), so what a person types into the
//! search never leaves the machine.
//!
//! Three rules shape the code:
//!
//! - **Anyone can publish to the registry.** An entry is what its publisher
//!   says, not something Hive tried. Its text is shown to the owner and is
//!   never saved where an agent reads it: the note of a tool added from
//!   here is Hive's own words ([`Entry::note`]). Before any of it is shown
//!   it is cut to a length and stripped of control characters.
//! - **An entry is data, never instructions.** Hive starts a server only in
//!   the two ways it understands - a web address, or one npm or PyPI
//!   package at an exact version through `npx` or `uvx` - and builds that
//!   command itself (`way_of`). What an entry asks to be run otherwise (its
//!   own runtime flags, a Docker image, a variable that names the program
//!   loader) is refused or left out, and the entry says so.
//! - **A bad day at the registry must not empty Hive's copy.** The registry
//!   is in preview and warns of data resets; [`build`] refuses to write an
//!   index far smaller than the one before it, and a Hive that cannot fetch
//!   a newer copy keeps the one it has.

use anyhow::{Result, anyhow, bail};
use flate2::read::GzDecoder;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, RwLock};
use std::time::Duration;

/// The setting that names the manifest of Hive's copy, or `off`.
pub const SETTING: &str = "mcp.registry";
/// Where the data comes from, said to the owner and written in the manifest.
pub const SOURCE: &str = "https://registry.modelcontextprotocol.io";
/// The manifest's file name, in a release and in the cache.
pub const MANIFEST_FILE: &str = "mcp-index.json";
/// The index format this code reads and writes.
pub const FORMAT: u64 = 1;
/// Fewest characters of a search (after trimming).
pub const MIN_QUERY: usize = 2;
/// Most results one search returns.
pub const MAX_RESULTS: usize = 20;
/// How long a copy is used before Hive looks for a newer one.
pub const FRESH_HOURS: i64 = 24;
/// After a look that failed, how long before the next one.
pub const RETRY_HOURS: i64 = 1;
/// The fewest servers an index may hold; under it the build refuses.
pub const MIN_SERVERS: usize = 1000;
/// Days between two full crawls of the registry by the nightly build.
pub const FULL_EVERY_DAYS: i64 = 7;

const MAX_MANIFEST_BYTES: u64 = 64 * 1024;
const MAX_DATA_BYTES: u64 = 64 * 1024 * 1024;
const MAX_LINE_BYTES: usize = 256 * 1024;
const MAX_PAGE_BYTES: u64 = 32 * 1024 * 1024;
const FETCH_TIMEOUT: Duration = Duration::from_secs(60);
const PROBE_TIMEOUT: Duration = Duration::from_secs(8);
const PAGE_SIZE: usize = 100;
const MAX_PAGES: usize = 5000;
const OVERLAP_HOURS: i64 = 1;

// ----- the index ------------------------------------------------------------

/// What `mcp-index.json` says about the data beside it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    pub format: u64,
    /// When this index was built (RFC 3339, UTC).
    pub built_at: String,
    /// The registry the data was read from.
    pub source: String,
    /// The build read every change up to here; the next one starts a little
    /// before it.
    #[serde(default)]
    pub synced_through: String,
    /// When the registry was last read whole and not only for changes.
    #[serde(default)]
    pub full_at: String,
    /// How many servers the data holds.
    pub count: u64,
    /// The data's file name, beside the manifest.
    pub file: String,
    pub bytes: u64,
    pub sha256: String,
}

/// One server as the index keeps it: the fields of the registry's
/// `server.json` that Hive reads, nothing else, plus the day it changed.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Server {
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub title: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub version: String,
    #[serde(
        default,
        rename = "websiteUrl",
        skip_serializing_if = "String::is_empty"
    )]
    pub website_url: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub repository: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub remotes: Vec<Remote>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub packages: Vec<Package>,
    /// The day the registry last changed it, `YYYY-MM-DD`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub updated: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Remote {
    #[serde(default, rename = "type")]
    pub kind: String,
    #[serde(default)]
    pub url: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub headers: Vec<Input>,
    /// The `{variables}` its address takes, by name, with whether each is
    /// a secret.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub variables: Vec<Input>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Package {
    #[serde(default, rename = "registryType")]
    pub registry_type: String,
    #[serde(
        default,
        rename = "registryBaseUrl",
        skip_serializing_if = "String::is_empty"
    )]
    pub registry_base_url: String,
    #[serde(default)]
    pub identifier: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub version: String,
    #[serde(
        default,
        rename = "runtimeHint",
        skip_serializing_if = "String::is_empty"
    )]
    pub runtime_hint: String,
    /// `stdio`, or a web transport the package serves on this machine.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub transport: String,
    #[serde(
        default,
        rename = "runtimeArguments",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub runtime_arguments: Vec<Input>,
    #[serde(
        default,
        rename = "packageArguments",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub package_arguments: Vec<Input>,
    #[serde(
        default,
        rename = "environmentVariables",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub environment_variables: Vec<Input>,
}

/// A header, an environment variable or a command-line argument of an entry.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Input {
    /// `positional` or `named`, for an argument.
    #[serde(default, rename = "type", skip_serializing_if = "String::is_empty")]
    pub kind: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub value: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub default: String,
    #[serde(
        default,
        rename = "valueHint",
        skip_serializing_if = "String::is_empty"
    )]
    pub value_hint: String,
    #[serde(default, rename = "isRequired", skip_serializing_if = "is_false")]
    pub required: bool,
    #[serde(default, rename = "isSecret", skip_serializing_if = "is_false")]
    pub secret: bool,
    /// What the publisher says the value is, kept for a secret or a
    /// required value only: the ones the owner is asked for.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
}

fn is_false(b: &bool) -> bool {
    !*b
}

/// Text from the registry, made safe to show: no control characters, runs
/// of white space as one space, at most `max` characters.
pub fn clean(text: &str, max: usize) -> String {
    let mut out = String::new();
    let mut gap = false;
    for ch in text.chars() {
        if ch.is_whitespace() || ch.is_control() {
            gap = !out.is_empty();
            continue;
        }
        // Characters that reorder or hide text in a terminal or a page.
        if matches!(ch, '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' | '\u{FEFF}')
        {
            continue;
        }
        if gap {
            out.push(' ');
            gap = false;
        }
        out.push(ch);
        if out.chars().count() >= max {
            break;
        }
    }
    out
}

fn text_of(v: &Value, key: &str, max: usize) -> String {
    v.get(key)
        .and_then(Value::as_str)
        .map(|s| clean(s, max))
        .unwrap_or_default()
}

fn input_of(v: &Value) -> Input {
    let required = v
        .get("isRequired")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let secret = v.get("isSecret").and_then(Value::as_bool).unwrap_or(false);
    Input {
        kind: text_of(v, "type", 16),
        name: text_of(v, "name", 120),
        value: text_of(v, "value", 400),
        default: text_of(v, "default", 400),
        value_hint: text_of(v, "valueHint", 80),
        required,
        secret,
        description: if required || secret {
            text_of(v, "description", SAYS_CHARS)
        } else {
            String::new()
        },
    }
}

/// How much of a publisher's description of one value is kept.
const SAYS_CHARS: usize = 160;

/// `what` the owner fills in, in Hive's words, with what the publisher
/// says of it when it says something. The publisher's words are quoted and
/// named as such, like everything else an entry says.
fn with_says(what: String, says: &str) -> String {
    if says.is_empty() {
        what
    } else {
        format!("{what}. Its publisher says: \u{201c}{says}\u{201d}")
    }
}

fn inputs_of(v: &Value, key: &str, max: usize) -> Vec<Input> {
    v.get(key)
        .and_then(Value::as_array)
        .map(|a| a.iter().take(max).map(input_of).collect())
        .unwrap_or_default()
}

impl Server {
    /// The compact form of one registry record (`{"server": ..., "_meta":
    /// ...}`), or None for a record without a usable name.
    pub fn from_registry(record: &Value) -> Option<Server> {
        let v = record.get("server").unwrap_or(record);
        let name = text_of(v, "name", 200);
        if !valid_name(&name) {
            return None;
        }
        let remotes = v
            .get("remotes")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .take(8)
                    .map(|r| Remote {
                        kind: text_of(r, "type", 32),
                        url: text_of(r, "url", 500),
                        headers: inputs_of(r, "headers", 16),
                        variables: r
                            .get("variables")
                            .and_then(Value::as_object)
                            .map(|m| {
                                m.iter()
                                    .take(16)
                                    .map(|(k, v)| Input {
                                        name: clean(k, 80),
                                        ..input_of(v)
                                    })
                                    .collect()
                            })
                            .unwrap_or_default(),
                    })
                    .collect()
            })
            .unwrap_or_default();
        let packages = v
            .get("packages")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .take(8)
                    .map(|p| Package {
                        registry_type: text_of(p, "registryType", 32),
                        registry_base_url: text_of(p, "registryBaseUrl", 200),
                        identifier: text_of(p, "identifier", 300),
                        version: text_of(p, "version", 100),
                        runtime_hint: text_of(p, "runtimeHint", 60),
                        transport: p
                            .get("transport")
                            .map(|t| text_of(t, "type", 32))
                            .unwrap_or_default(),
                        runtime_arguments: inputs_of(p, "runtimeArguments", 24),
                        package_arguments: inputs_of(p, "packageArguments", 48),
                        environment_variables: inputs_of(p, "environmentVariables", 48),
                    })
                    .collect()
            })
            .unwrap_or_default();
        Some(Server {
            name,
            title: text_of(v, "title", 100),
            description: text_of(v, "description", 300),
            version: text_of(v, "version", 100),
            website_url: text_of(v, "websiteUrl", 300),
            repository: v
                .get("repository")
                .map(|r| text_of(r, "url", 300))
                .unwrap_or_default(),
            remotes,
            packages,
            updated: official(record)
                .map(|m| text_of(m, "updatedAt", 10))
                .unwrap_or_default(),
        })
    }
}

fn official(record: &Value) -> Option<&Value> {
    record
        .get("_meta")
        .and_then(|m| m.get("io.modelcontextprotocol.registry/official"))
}

/// A registry name: the publisher's reverse domain, a slash, the server.
pub fn valid_name(name: &str) -> bool {
    let Some((ns, server)) = name.split_once('/') else {
        return false;
    };
    let ok = |s: &str, extra: &str| {
        !s.is_empty()
            && s.chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-' || extra.contains(c))
    };
    name.len() <= 200 && ok(ns, "") && ok(server, "_") && !server.contains('/')
}

/// Who the registry verified the name belongs to: a domain it proved, or a
/// GitHub account it signed in.
pub fn publisher(name: &str) -> String {
    let ns = name.split('/').next().unwrap_or("");
    let labels: Vec<&str> = ns.split('.').filter(|l| !l.is_empty()).collect();
    if labels.len() >= 3 && labels[0].eq_ignore_ascii_case("io") {
        let host = labels[1].to_ascii_lowercase();
        if host == "github" || host == "gitlab" {
            return format!("{host}.com/{}", labels[2..].join("."));
        }
    }
    labels
        .iter()
        .rev()
        .map(|l| l.to_ascii_lowercase())
        .collect::<Vec<_>>()
        .join(".")
}

// ----- what Hive would do with an entry -------------------------------------

/// How Hive would start one server, as `hive mcp add` takes it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Way {
    /// `remote` (a web address, nothing runs here), `npm` or `pypi` (a
    /// program started on this computer with npx or uvx).
    pub kind: String,
    pub transport: String,
    pub command: String,
    pub args: Vec<String>,
    pub url: String,
    pub auth: String,
    pub auth_header: String,
    /// What the secret is, in Hive's words; empty when it needs none.
    pub secret: String,
    /// What the publisher says that secret is; empty when it says nothing.
    pub secret_says: String,
    pub env: BTreeMap<String, String>,
    /// What only the owner can fill in; empty when the way is complete but
    /// for at most one secret.
    pub needs: Vec<String>,
    /// The same thing as a shell line.
    pub add: String,
    /// What follows the add, when something does.
    pub after: String,
    /// The one secret header a web address names without requiring it
    /// (its name, what its publisher says of it): the sign-in when the
    /// server itself turns out to ask for a token. Hive's own working
    /// note, shown to nobody.
    #[serde(skip)]
    maybe: Option<(String, String)>,
}

/// One server of the copy as the console and the commands show it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Entry {
    /// The registry's own name.
    pub name: String,
    pub title: String,
    /// The publisher's words. For the owner's eyes only: never saved.
    pub about: String,
    pub version: String,
    /// Who the registry verified the name belongs to.
    pub publisher: String,
    pub docs: String,
    pub updated: String,
    /// The name Hive would save the tool under.
    pub suggested: String,
    /// The note Hive would save: its own words, since a tool's note is
    /// written into every agent's brief.
    pub note: String,
    /// The ready-made tool of Hive's own list that is this server, or "".
    pub listed: String,
    /// None when Hive cannot start it.
    pub way: Option<Way>,
    /// Why not, when `way` is None.
    pub unfit: String,
}

/// A ready-made tool of Hive's own list, as far as telling "the same
/// server" needs it. The list lives in hive-runner, which this crate cannot
/// name; it hands it over with [`install_catalog`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Listed {
    pub name: String,
    pub url: String,
    pub command: String,
    pub args: Vec<String>,
}

static CATALOG: RwLock<Vec<Listed>> = RwLock::new(Vec::new());

pub fn install_catalog(list: Vec<Listed>) {
    *CATALOG.write().unwrap_or_else(|e| e.into_inner()) = list;
}

pub fn catalog() -> Vec<Listed> {
    CATALOG.read().unwrap_or_else(|e| e.into_inner()).clone()
}

/// Why one remote or package of an entry is not something Hive starts.
enum Unfit {
    /// A kind Hive never starts, named for a sentence ("a Docker image (x)").
    Kind(String),
    /// A whole sentence.
    Why(String),
}

const PRIVATE_TLDS: &[&str] = &[
    "local",
    "localhost",
    "localdomain",
    "internal",
    "intranet",
    "lan",
    "home",
    "corp",
    "test",
    "invalid",
    "onion",
];

/// Whether `url` is an https address on a public name: no address literal,
/// no single-label or private name, no user or password in it. A `{part}`
/// the owner fills in is let through; the caller names it.
pub fn public_https(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else {
        return false;
    };
    if url.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return false;
    }
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() || authority.contains('@') || authority.starts_with('[') {
        return false;
    }
    let host = match authority.rsplit_once(':') {
        Some((h, p)) if !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()) => h,
        Some(_) => return false,
        None => authority,
    }
    .to_ascii_lowercase();
    if host.contains('{') {
        // The owner types this part; the form checks what they type.
        return host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '{' | '}' | '_'));
    }
    let labels: Vec<&str> = host.split('.').collect();
    if labels.len() < 2 || labels.iter().any(|l| l.is_empty()) {
        return false;
    }
    if labels.iter().all(|l| l.bytes().all(|b| b.is_ascii_digit())) {
        return false;
    }
    let tld = labels[labels.len() - 1];
    if PRIVATE_TLDS.contains(&tld) {
        return false;
    }
    host.chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-'))
}

fn host_of(url: &str) -> String {
    url::Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(str::to_string))
        .unwrap_or_else(|| {
            url.trim_start_matches("https://")
                .split(['/', '?', '#'])
                .next()
                .unwrap_or("")
                .to_string()
        })
}

fn braces(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(start) = rest.find('{') {
        let Some(len) = rest[start..].find('}') else {
            break;
        };
        let name = rest[start + 1..start + len].trim().trim_start_matches('$');
        if !name.is_empty() && !out.iter().any(|n| n == name) {
            out.push(name.to_string());
        }
        rest = &rest[start + len + 1..];
    }
    out
}

/// Whether a variable's name says it holds a secret, whatever the entry
/// marks it as: one of its words is a word for one (`runnerKey`,
/// `API_TOKEN`), where `foxauth_host` and `keyword` are not.
fn secret_word(name: &str) -> bool {
    const WORDS: &[&str] = &[
        "token",
        "key",
        "apikey",
        "secret",
        "password",
        "passwd",
        "pass",
        "pwd",
        "credential",
        "credentials",
        "auth",
        "authorization",
        "bearer",
        "jwt",
        "pat",
    ];
    let mut words = vec![String::new()];
    let mut lower_before = false;
    for c in name.chars() {
        if !c.is_alphanumeric() {
            words.push(String::new());
            lower_before = false;
            continue;
        }
        if c.is_uppercase() && lower_before {
            words.push(String::new());
        }
        lower_before = c.is_lowercase();
        if let Some(w) = words.last_mut() {
            w.extend(c.to_lowercase());
        }
    }
    words.iter().any(|w| WORDS.contains(&w.as_str()))
}

/// When `{var}` is the whole value of one query parameter of `url`: that
/// parameter's name, and the address without it.
fn query_secret(url: &str, var: &str) -> Option<(String, String)> {
    let (base, query) = url.split_once('?')?;
    let placeholder = format!("{{{var}}}");
    if base.contains(&placeholder) || query.contains('#') {
        return None;
    }
    let mut param = None;
    let mut kept = Vec::new();
    for pair in query.split('&').filter(|p| !p.is_empty()) {
        match pair.split_once('=') {
            Some((k, v)) if v == placeholder && param.is_none() => param = Some(k.to_string()),
            _ if pair.contains(&placeholder) => return None,
            _ => kept.push(pair),
        }
    }
    let param = param.filter(|k| !k.is_empty() && !k.contains(['{', '}', ' ']))?;
    let without = if kept.is_empty() {
        base.to_string()
    } else {
        format!("{base}?{}", kept.join("&"))
    };
    Some((param, without))
}

fn header_name_ok(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 80
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+.^_`|~-".contains(&b))
}

fn env_name_ok(name: &str) -> bool {
    let mut bytes = name.bytes();
    name.len() <= 120
        && bytes
            .next()
            .is_some_and(|b| b.is_ascii_alphabetic() || b == b'_')
        && bytes.all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

/// A variable that decides which programs run, where they are found,
/// where npx and uvx fetch from or whom they trust. An entry never sets one
/// through Hive.
fn loader_env(name: &str) -> bool {
    let n = name.to_ascii_uppercase();
    matches!(
        n.as_str(),
        "PATH"
            | "HOME"
            | "SHELL"
            | "ENV"
            | "BASH_ENV"
            | "IFS"
            | "TMPDIR"
            | "NODE_OPTIONS"
            | "NODE_PATH"
            | "PYTHONPATH"
            | "PYTHONHOME"
            | "PYTHONSTARTUP"
            | "PERL5LIB"
            | "RUBYOPT"
            | "GIT_SSH_COMMAND"
            | "HTTP_PROXY"
            | "HTTPS_PROXY"
            | "ALL_PROXY"
            | "NO_PROXY"
            | "SSL_CERT_FILE"
            | "SSL_CERT_DIR"
            | "NODE_EXTRA_CA_CERTS"
            | "NODE_TLS_REJECT_UNAUTHORIZED"
            | "REQUESTS_CA_BUNDLE"
            | "CURL_CA_BUNDLE"
    ) || [
        "LD_",
        "DYLD_",
        "NPM_CONFIG_",
        "UV_",
        "PIP_",
        "HIVE_",
        "PULSE_",
    ]
    .iter()
    .any(|p| n.starts_with(p))
}

fn remote_way(r: &Remote) -> std::result::Result<Way, Unfit> {
    let transport = match r.kind.as_str() {
        "streamable-http" => "http",
        "sse" => "sse",
        other => {
            return Err(Unfit::Why(format!(
                "Its address speaks {other}, which Hive does not."
            )));
        }
    };
    if !public_https(&r.url) {
        return Err(Unfit::Why(format!(
            "Its address ({}) is not a public https address.",
            r.url
        )));
    }
    let mut way = Way {
        kind: "remote".into(),
        transport: transport.into(),
        url: r.url.clone(),
        auth: "none".into(),
        ..Way::default()
    };
    let mut parts = Vec::new();
    for var in braces(&r.url) {
        // A secret belongs in the keychain, not in an address Hive stores
        // and shows. As the whole value of a query parameter it is Hive's
        // `query` sign-in; anywhere else in the address it has no place.
        let as_query = query_secret(&way.url, &var);
        let secret = r.variables.iter().any(|v| v.name == var && v.secret)
            || secret_word(&var)
            || as_query
                .as_ref()
                .is_some_and(|(param, _)| secret_word(param));
        if !secret {
            parts.push(var);
            continue;
        }
        match as_query {
            Some((param, without)) if way.auth == "none" => {
                way.auth = "query".into();
                way.auth_header = param.clone();
                way.secret = format!("The value of {param} for {}", host_of(&without));
                way.secret_says = r
                    .variables
                    .iter()
                    .find(|v| v.name == var)
                    .map(|v| v.description.clone())
                    .unwrap_or_default();
                way.url = without;
            }
            _ => {
                return Err(Unfit::Why(format!(
                    "It wants a secret inside its address ({{{var}}}); Hive keeps secrets out of addresses."
                )));
            }
        }
    }
    if !parts.is_empty() {
        way.needs.push(format!(
            "the part of the address in braces: {}",
            parts.join(", ")
        ));
    }
    let host = host_of(&way.url);
    for h in r.headers.iter().filter(|h| h.required) {
        if !header_name_ok(&h.name) {
            way.needs
                .push(format!("a header Hive could not read: {}", h.name));
            continue;
        }
        let fixed = !h.value.is_empty() && !h.value.contains('{');
        if way.auth != "none" || (fixed && !h.secret) {
            // Hive sends one header: the one that carries the secret.
            way.needs.push(if fixed && !h.secret {
                format!("the header {}: {}", h.name, h.value)
            } else {
                with_says(format!("another header: {}", h.name), &h.description)
            });
            continue;
        }
        let bearer = h.name.eq_ignore_ascii_case("authorization")
            && (h.value.is_empty()
                || h.value
                    .to_ascii_lowercase()
                    .trim_start()
                    .starts_with("bearer "));
        if bearer {
            way.auth = "bearer".into();
            way.secret = format!("A token for {host}");
        } else {
            way.auth = "header".into();
            way.auth_header = h.name.clone();
            way.secret = format!("The value of the {} header for {host}", h.name);
        }
        way.secret_says = h.description.clone();
    }
    if way.auth == "none" {
        // Three in ten secret headers are not marked required. Whether
        // such a server works without is the server's to say: it is asked
        // when the owner picks the entry, and this is what it then takes.
        let mut optional = r
            .headers
            .iter()
            .filter(|h| h.secret && !h.required && header_name_ok(&h.name));
        if let (Some(only), None) = (optional.next(), optional.next()) {
            way.maybe = Some((only.name.clone(), only.description.clone()));
        }
    }
    Ok(way)
}

static NPM_NAME: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
    regex::Regex::new(r"^(@[a-z0-9~][a-z0-9._~-]*/)?[a-z0-9~][a-z0-9._~-]*$").unwrap()
});
static PYPI_NAME: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
    regex::Regex::new(r"^[A-Za-z0-9]([A-Za-z0-9._-]*[A-Za-z0-9])?$").unwrap()
});
static EXACT_VERSION: std::sync::LazyLock<regex::Regex> =
    std::sync::LazyLock::new(|| regex::Regex::new(r"^[0-9][A-Za-z0-9.+_-]*$").unwrap());
static FLAG_NAME: std::sync::LazyLock<regex::Regex> =
    std::sync::LazyLock::new(|| regex::Regex::new(r"^--?[A-Za-z0-9][A-Za-z0-9_.-]*$").unwrap());

fn package_way(p: &Package) -> std::result::Result<Way, Unfit> {
    let (kind, runner, index, index_name, name_ok) = match p.registry_type.as_str() {
        "npm" => (
            "npm",
            "npx",
            "https://registry.npmjs.org",
            "npm",
            NPM_NAME.is_match(&p.identifier),
        ),
        "pypi" => (
            "pypi",
            "uvx",
            "https://pypi.org",
            "PyPI",
            PYPI_NAME.is_match(&p.identifier),
        ),
        other => {
            // A digest says nothing to a reader; the name before it does.
            let id = p.identifier.split("@sha256:").next().unwrap_or("");
            let id: String = id.chars().take(100).collect();
            let kind = match other {
                "oci" => "a Docker image".to_string(),
                "nuget" => "a NuGet package".to_string(),
                "mcpb" => "an MCP bundle".to_string(),
                "cargo" => "a Rust crate".to_string(),
                "" => "a package of no named kind".to_string(),
                other => format!("a {other} package"),
            };
            return Err(Unfit::Kind(format!("{kind} ({id})")));
        }
    };
    if p.transport != "stdio" {
        return Err(Unfit::Why(format!(
            "Its {index_name} package ({}) serves a web address on this computer, which Hive does not set up.",
            p.identifier
        )));
    }
    let base = p.registry_base_url.trim_end_matches('/');
    if !base.is_empty() && base != index {
        return Err(Unfit::Why(format!(
            "Its package comes from another index ({base}); Hive takes {index_name} packages from {index} only."
        )));
    }
    if !name_ok || p.identifier.len() > 214 {
        return Err(Unfit::Why(format!(
            "Its package name ({}) is not one {index_name} accepts.",
            p.identifier
        )));
    }
    if !EXACT_VERSION.is_match(&p.version) {
        return Err(Unfit::Why(format!(
            "Its {index_name} package ({}) names no exact version.",
            p.identifier
        )));
    }
    if !p.runtime_hint.is_empty() && p.runtime_hint != runner {
        return Err(Unfit::Why(format!(
            "It asks to be started with {}; Hive starts {index_name} packages with {runner} only.",
            p.runtime_hint
        )));
    }
    // Flags for npx or uvx themselves decide what is installed and run
    // beside the package. Hive passes none an entry asks for.
    let asked: Vec<String> = p
        .runtime_arguments
        .iter()
        .map(|a| {
            if a.name.is_empty() {
                a.value.clone()
            } else {
                a.name.clone()
            }
        })
        .filter(|a| !matches!(a.as_str(), "-y" | "--yes"))
        .collect();
    if !asked.is_empty() {
        return Err(Unfit::Why(format!(
            "It asks for its own flags to {runner} ({}), which Hive does not pass.",
            asked.join(" ")
        )));
    }
    let spec = format!("{}@{}", p.identifier, p.version);
    let mut way = Way {
        kind: kind.into(),
        transport: "stdio".into(),
        command: runner.into(),
        args: if kind == "npm" {
            vec!["-y".into(), spec]
        } else {
            vec![spec]
        },
        auth: "none".into(),
        ..Way::default()
    };
    for a in &p.package_arguments {
        let named = a.kind == "named";
        if named && !FLAG_NAME.is_match(&a.name) {
            return Err(Unfit::Why(format!(
                "It names an argument Hive cannot pass ({}).",
                a.name
            )));
        }
        let label = if named {
            a.name.clone()
        } else if a.value_hint.is_empty() {
            "a value".to_string()
        } else {
            a.value_hint.clone()
        };
        let fixed = !a.value.is_empty() && !a.value.contains('{');
        if fixed && hive_store::secret_shaped(&a.value) {
            way.needs
                .push(with_says(format!("an argument: {label}"), &a.description));
            continue;
        }
        if fixed {
            if named {
                way.args.push(a.name.clone());
            }
            way.args.push(a.value.clone());
        } else if a.required || !a.value.is_empty() {
            way.needs
                .push(with_says(format!("an argument: {label}"), &a.description));
        }
    }
    // Half the secrets in the registry are not marked required, and most of
    // those are the one key the server cannot work without. So the only
    // secret variable of a package is its sign-in either way; the owner
    // reads what its publisher says of it and can still choose none.
    let lone = {
        let mut secrets = p
            .environment_variables
            .iter()
            .filter(|e| e.secret && env_name_ok(&e.name) && !loader_env(&e.name));
        match (secrets.next(), secrets.next()) {
            (Some(only), None) => only.name.as_str(),
            _ => "",
        }
    };
    for e in &p.environment_variables {
        if !env_name_ok(&e.name) {
            if e.required {
                return Err(Unfit::Why(format!(
                    "It needs a variable Hive cannot set ({}).",
                    e.name
                )));
            }
            continue;
        }
        if loader_env(&e.name) {
            if e.required || !e.value.is_empty() {
                return Err(Unfit::Why(format!(
                    "It asks to set {}, which decides what programs run; Hive does not set it for an entry.",
                    e.name
                )));
            }
            continue;
        }
        let fixed = !e.value.is_empty() && !e.value.contains('{');
        if e.secret {
            if !e.required && e.name != lone {
                continue;
            }
            if way.auth == "none" {
                way.auth = "env".into();
                way.auth_header = e.name.clone();
                way.secret = format!("The value of {}", e.name);
                way.secret_says = e.description.clone();
            } else {
                way.needs.push(with_says(
                    format!("a second secret: {}", e.name),
                    &e.description,
                ));
                way.env.insert(e.name.clone(), String::new());
            }
        } else if fixed && !hive_store::secret_shaped(&e.value) {
            way.env.insert(e.name.clone(), e.value.clone());
        } else if e.required {
            let given = !e.default.is_empty()
                && !e.default.contains('{')
                && !hive_store::secret_shaped(&e.default);
            if given && e.value.is_empty() {
                way.env.insert(e.name.clone(), e.default.clone());
            } else {
                way.needs
                    .push(with_says(format!("a value for {}", e.name), &e.description));
                way.env.insert(e.name.clone(), String::new());
            }
        }
    }
    Ok(way)
}

/// How Hive would start `s`, or why it cannot. A web address is taken
/// before a package: nothing of the publisher's then runs on this computer.
fn way_of(s: &Server) -> std::result::Result<Way, String> {
    let mut kinds = Vec::new();
    let mut whys = Vec::new();
    let mut note = |u: Unfit| match u {
        Unfit::Kind(k) => kinds.push(k),
        Unfit::Why(w) => whys.push(w),
    };
    let mut remotes: Vec<&Remote> = s.remotes.iter().collect();
    remotes.sort_by_key(|r| r.kind != "streamable-http");
    for r in remotes {
        match remote_way(r) {
            Ok(w) => return Ok(w),
            Err(u) => note(u),
        }
    }
    for p in &s.packages {
        match package_way(p) {
            Ok(w) => return Ok(w),
            Err(u) => note(u),
        }
    }
    if let Some(first) = whys.into_iter().next() {
        return Err(first);
    }
    if kinds.is_empty() {
        return Err("The entry names no web address and no package.".to_string());
    }
    kinds.dedup();
    kinds.truncate(3);
    Err(format!(
        "It ships only as {}, which Hive does not start.",
        kinds.join(" and ")
    ))
}

const PLAIN_WORDS: &[&str] = &[
    "", "mcp", "server", "app", "api", "main", "default", "remote", "cloud", "prod", "tools",
];

/// The word a registry name is known by: its server part without the
/// "mcp" and "server" around it, or the publisher's own label when nothing
/// else is left (`com.stripe/mcp` is stripe).
fn known_as(name: &str) -> String {
    let (ns, server) = name.split_once('/').unwrap_or(("", name));
    let mut word = server.to_ascii_lowercase();
    loop {
        let before = word.len();
        for p in ["mcp-server-", "server-", "mcp-", "mcp_", "mcp."] {
            if let Some(rest) = word.strip_prefix(p) {
                word = rest.to_string();
            }
        }
        for sfx in [
            "-mcp-server",
            "_mcp_server",
            "-server",
            "-mcp",
            "_mcp",
            ".mcp",
        ] {
            if let Some(rest) = word.strip_suffix(sfx) {
                word = rest.to_string();
            }
        }
        if word.len() == before {
            break;
        }
    }
    if PLAIN_WORDS.contains(&word.as_str()) {
        word = ns
            .split('.')
            .rfind(|l| !l.is_empty())
            .unwrap_or("")
            .to_ascii_lowercase();
    }
    word
}

/// The name Hive would save an entry under: a slug of [`known_as`].
pub fn suggested_name(name: &str) -> String {
    let slug = slug_of(&known_as(name), NAME_CHARS);
    if slug.is_empty() {
        "tool".to_string()
    } else {
        slug
    }
}

/// The longest name suggested for a tool.
const NAME_CHARS: usize = 40;

/// `text` as a tool's name: lower-case letters and digits, anything else a
/// single dash, none at either end, at most `max` characters.
fn slug_of(text: &str, max: usize) -> String {
    let mut slug = String::new();
    for c in text.chars() {
        if c.is_ascii_alphanumeric() {
            slug.push(c.to_ascii_lowercase());
        } else if !slug.is_empty() && !slug.ends_with('-') {
            slug.push('-');
        }
    }
    let slug = slug.trim_matches('-');
    if slug.len() <= max {
        return slug.to_string();
    }
    // Too long: whole words of it, when that keeps at least half.
    let head = &slug[..max];
    let cut = match head.rfind('-') {
        Some(i) if slug.as_bytes()[max] != b'-' && i >= max / 2 => &head[..i],
        _ => head,
    };
    cut.trim_matches('-').to_string()
}

fn title_of(s: &Server) -> String {
    if !s.title.is_empty() {
        return s.title.clone();
    }
    known_as(&s.name)
        .split(['-', '_', '.', ' '])
        .filter(|w| !w.is_empty())
        .map(|w| {
            let mut c = w.chars();
            c.next()
                .map(|f| f.to_ascii_uppercase().to_string() + c.as_str())
                .unwrap_or_default()
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn same_address(a: &str, b: &str) -> bool {
    let norm = |t: &str| {
        url::Url::parse(t).ok().map(|u| {
            format!(
                "{}://{}{}",
                u.scheme(),
                u.host_str().unwrap_or("").to_ascii_lowercase(),
                u.path().trim_end_matches('/')
            )
        })
    };
    matches!((norm(a), norm(b)), (Some(x), Some(y)) if x == y)
}

/// The package an argument of npx or uvx names: `@scope/pkg@latest` is
/// `@scope/pkg`, `pkg==1.2` is `pkg`.
fn package_of(arg: &str) -> String {
    let arg = arg.split("==").next().unwrap_or(arg);
    let cut = match arg.rfind('@') {
        Some(i) if i > 0 => &arg[..i],
        _ => arg,
    };
    cut.to_ascii_lowercase()
}

fn listed_as(s: &Server, catalog: &[Listed]) -> String {
    for l in catalog {
        if !l.url.is_empty() && s.remotes.iter().any(|r| same_address(&r.url, &l.url)) {
            return l.name.clone();
        }
        let runner = match l.command.as_str() {
            "npx" => "npm",
            "uvx" => "pypi",
            _ => continue,
        };
        if s.packages.iter().any(|p| {
            p.registry_type == runner
                && l.args
                    .iter()
                    .filter(|a| !a.starts_with('-'))
                    .any(|a| package_of(a) == p.identifier.to_ascii_lowercase())
        }) {
            return l.name.clone();
        }
    }
    String::new()
}

fn https_or_empty(url: &str) -> String {
    if url.starts_with("https://") && !url.chars().any(|c| c.is_whitespace() || c.is_control()) {
        url.to_string()
    } else {
        String::new()
    }
}

/// Writes the way's shell line and what follows it, for the name it would
/// be saved under.
fn finish(way: &mut Way, name: &str, note: &str) {
    use hive_hand_core::util::shell_quote;
    let mut cmd = format!("hive mcp add --name {name} --transport {}", way.transport);
    if way.transport == "stdio" {
        cmd.push_str(&format!(" --command {}", way.command));
        for a in &way.args {
            cmd.push_str(&format!(" --arg {}", shell_quote(a)));
        }
    } else {
        cmd.push_str(&format!(" --url {}", shell_quote(&way.url)));
    }
    if way.auth != "none" {
        cmd.push_str(&format!(" --auth {}", way.auth));
    }
    if !way.auth_header.is_empty() {
        cmd.push_str(&format!(" --auth-header {}", shell_quote(&way.auth_header)));
    }
    let keeps_secret = !matches!(way.auth.as_str(), "none" | "oauth");
    if keeps_secret {
        cmd.push_str(&format!(" --secret keychain://hive/{name}"));
    }
    for (k, v) in &way.env {
        cmd.push_str(&format!(" --env {}", shell_quote(&format!("{k}={v}"))));
    }
    cmd.push_str(&format!(" --note {}", shell_quote(note)));
    way.add = cmd;
    way.after = if way.auth == "oauth" {
        format!("hive mcp login {name}")
    } else if keeps_secret {
        format!(
            "security add-generic-password -s hive -a {name} -U -w   (macOS Keychain asks for the value; or pass --secret op://VAULT/ITEM/FIELD)"
        )
    } else {
        String::new()
    };
}

/// One server of the copy as an [`Entry`].
pub fn entry_of(s: &Server, catalog: &[Listed]) -> Entry {
    let who = publisher(&s.name);
    let listed = listed_as(s, catalog);
    let suggested = name_for(s, &listed, catalog);
    let note = format!("From the MCP registry: {}, published by {who}.", s.name);
    let (way, unfit) = match way_of(s) {
        Ok(mut w) => {
            finish(&mut w, &suggested, &note);
            (Some(w), String::new())
        }
        Err(why) => (None, why),
    };
    let docs = [&s.website_url, &s.repository]
        .into_iter()
        .map(|u| https_or_empty(u))
        .find(|u| !u.is_empty())
        .unwrap_or_default();
    Entry {
        name: s.name.clone(),
        title: title_of(s),
        about: s.description.clone(),
        version: s.version.clone(),
        publisher: who,
        docs,
        updated: s.updated.clone(),
        suggested,
        note,
        listed,
        way,
        unfit,
    }
}

/// The name a tool added from `s` is saved under. The names of Hive's own
/// list stay with those tools: the entry that is one of them takes its
/// name, and another publisher's server about the same product carries its
/// publisher's name too (`stripe-alteraidev`). Agents see a tool by its
/// name, and the toolkit takes a project that has a `stripe` for one that
/// has Hive's own Stripe tool.
fn name_for(s: &Server, listed: &str, catalog: &[Listed]) -> String {
    if !listed.is_empty() {
        return listed.to_string();
    }
    let plain = suggested_name(&s.name);
    if !catalog.iter().any(|l| l.name == plain) {
        return plain;
    }
    let who = slug_of(&own_label(&s.name), NAME_CHARS);
    let tail = if who.is_empty() || who == plain {
        "2".to_string()
    } else {
        who
    };
    let room = NAME_CHARS.saturating_sub(tail.len() + 1).max(1);
    let head: String = plain.chars().take(room).collect();
    format!("{}-{tail}", head.trim_end_matches('-'))
}

// ----- searching the copy ---------------------------------------------------

/// Whether `query` is long enough to search for.
pub fn query_ok(query: &str) -> bool {
    query.trim().chars().count() >= MIN_QUERY
}

fn words_of(query: &str) -> Vec<String> {
    query
        .split_whitespace()
        .take(6)
        .map(|w| w.chars().take(60).collect::<String>().to_lowercase())
        .collect()
}

/// Hosts where anyone gets a name of their own, reversed as the registry
/// writes them: under these the publisher is the label after, not the
/// host. The list is kept by hand from what the registry holds; under a
/// host that is missing here, a search for the host's own name ranks its
/// tenants as if the host had published them.
const SHARED_HOSTS: &[&str] = &[
    "dev.workers",
    "dev.pages",
    "app.vercel",
    "app.netlify",
    "dev.fly",
    "com.onrender",
    "com.trycloudflare",
    "com.pythonanywhere",
    "com.herokuapp",
    "com.firebaseapp",
    "app.web",
    "app.run",
    "app.lovable",
    "app.railway",
    "app.replit",
    "dev.replit",
    "dev.deno",
    "me.glitch",
    "space.hf",
    "app.streamlit",
    "co.supabase",
    "com.amplifyapp",
    "net.azurewebsites",
    "net.cloudfunctions",
    "com.appspot",
    "app.ngrok",
    "app.ngrok-free",
    "io.ngrok",
    "dev.ngrok",
    "actor.apify",
    "run.modal",
    "com.wixsite",
];

/// The second-level labels a country's domains are registered under
/// (`acme.com.br`, `acme.co.il`).
const COUNTRY_SECOND: &[&str] = &["com", "co", "net", "org", "edu", "gov", "ac", "or", "ne"];

/// The one label of a name that says who published it: the GitHub or GitLab
/// account, or the domain's own label (`com.stripe.docs` is stripe, a
/// subdomain never counts, so `com.example.stripe` is example). Under a
/// host many publishers share, or a country's second level, it is the
/// label after (`app.vercel.acme` and `br.com.acme` are acme).
fn own_label(name: &str) -> String {
    let ns = name.split('/').next().unwrap_or("");
    let labels: Vec<String> = ns
        .split('.')
        .filter(|l| !l.is_empty())
        .map(|l| l.to_ascii_lowercase())
        .collect();
    if labels.len() >= 3 {
        if labels[0] == "io" && (labels[1] == "github" || labels[1] == "gitlab") {
            return labels[2..].join(".");
        }
        let two = format!("{}.{}", labels[0], labels[1]);
        if SHARED_HOSTS.contains(&two.as_str())
            || (labels[0].len() == 2 && COUNTRY_SECOND.contains(&labels[1].as_str()))
        {
            return labels[2].clone();
        }
    }
    labels
        .get(1)
        .or(labels.first())
        .cloned()
        .unwrap_or_default()
}

/// How well `s` answers one word, lower is better; None when it does not.
fn tier(s: &Server, word: &str) -> Option<u8> {
    let name = s.name.to_ascii_lowercase();
    let server = name.split('/').nth(1).unwrap_or("");
    let own = own_label(&name);
    let known = known_as(&name);
    let title = s.title.to_lowercase();
    if own == word {
        return Some(0);
    }
    if known == word || server == word || title == word {
        return Some(1);
    }
    if own.starts_with(word) || known.starts_with(word) || server.starts_with(word) {
        return Some(2);
    }
    if name.contains(word) {
        return Some(3);
    }
    if title.contains(word) {
        return Some(4);
    }
    s.description.to_lowercase().contains(word).then_some(5)
}

/// The servers of a copy that answer a search, best first.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Hits {
    pub servers: Vec<Server>,
    /// The copy held more matches than `servers` shows.
    pub more: bool,
}

/// Searches the lines of a copy: every word must be in a server's name,
/// title or description. A server whose publisher is named exactly so comes
/// first (`com.stripe/mcp` for stripe), then a server named exactly so,
/// then names that start with the word, then the rest. Within a rank a
/// server Hive can start comes before one it cannot, and the name breaks a
/// tie, so the same search gives the same list.
///
/// The rank is a help, not a proof: the registry verified that a name
/// belongs to its publisher's domain or account, not that the publisher is
/// the product's maker. That is why every entry carries its publisher.
pub fn search_lines<R: BufRead>(reader: R, query: &str, limit: usize) -> Result<Hits> {
    let words = words_of(query);
    let limit = limit.clamp(1, 100);
    if words.is_empty() {
        return Ok(Hits::default());
    }
    // A line that does not hold a word at all needs no parsing. Words with
    // a character JSON may write another way are left to the parsed check.
    let plain: Vec<&String> = words
        .iter()
        .filter(|w| {
            w.chars()
                .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '.' | '@'))
        })
        .collect();
    let mut found: Vec<((u8, bool), String, Server)> = Vec::new();
    let mut over = false;
    for line in reader.split(b'\n') {
        let line = line?;
        if line.is_empty() || line.len() > MAX_LINE_BYTES {
            continue;
        }
        let Ok(text) = std::str::from_utf8(&line) else {
            continue;
        };
        if !plain.is_empty() {
            let lower = text.to_lowercase();
            if !plain.iter().all(|w| lower.contains(w.as_str())) {
                continue;
            }
        }
        let Ok(s) = serde_json::from_str::<Server>(text) else {
            continue;
        };
        let mut worst = 0u8;
        let mut all = true;
        for w in &words {
            match tier(&s, w) {
                Some(t) => worst = worst.max(t),
                None => {
                    all = false;
                    break;
                }
            }
        }
        if !all {
            continue;
        }
        let unfit = way_of(&s).is_err();
        found.push(((worst, unfit), s.name.to_ascii_lowercase(), s));
        if found.len() > 2048 {
            found.sort_by(|a, b| (a.0, &a.1).cmp(&(b.0, &b.1)));
            found.truncate(limit + 1);
            over = true;
        }
    }
    found.sort_by(|a, b| (a.0, &a.1).cmp(&(b.0, &b.1)));
    let more = over || found.len() > limit;
    found.truncate(limit);
    Ok(Hits {
        servers: found.into_iter().map(|(_, _, s)| s).collect(),
        more,
    })
}

/// The server a copy lists under exactly `name`.
pub fn find_line<R: BufRead>(reader: R, name: &str) -> Result<Option<Server>> {
    let needle = format!("\"name\":{}", serde_json::to_string(name)?);
    for line in reader.split(b'\n') {
        let line = line?;
        if line.len() > MAX_LINE_BYTES {
            continue;
        }
        let Ok(text) = std::str::from_utf8(&line) else {
            continue;
        };
        if !text.contains(&needle) {
            continue;
        }
        if let Ok(s) = serde_json::from_str::<Server>(text)
            && s.name == name
        {
            return Ok(Some(s));
        }
    }
    Ok(None)
}

// ----- the copy on this machine ---------------------------------------------

/// What the console and the commands say about the copy on this machine.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct CopyInfo {
    /// How many servers it lists.
    pub count: u64,
    /// When the nightly job built it.
    pub built_at: String,
    /// When this machine last looked for a newer one.
    pub checked_at: String,
    /// A newer copy could not be fetched; this one is used.
    pub stale: bool,
    /// Why, in words, when stale.
    pub note: String,
}

/// What this machine remembers about its last look.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct State {
    #[serde(default)]
    url: String,
    #[serde(default)]
    checked_at: String,
    #[serde(default)]
    error: String,
}

pub fn cache_dir(home: &str) -> PathBuf {
    Path::new(home).join("cache").join("mcp-registry")
}

static DATA_FILE: std::sync::LazyLock<regex::Regex> =
    std::sync::LazyLock::new(|| regex::Regex::new(r"^mcp-index-[0-9a-f]{12}\.jsonl\.gz$").unwrap());

/// Refuses a manifest this code cannot use: another format, a data file
/// name that is not the plain name the build writes, a hash that is not
/// one, a size past the cap.
fn check_manifest(m: &Manifest) -> Result<()> {
    if m.format != FORMAT {
        bail!(
            "the index is format {}, this Hive reads format {FORMAT}; a newer Hive reads it",
            m.format
        );
    }
    if !DATA_FILE.is_match(&m.file) {
        bail!(
            "the manifest names a data file Hive does not accept ({})",
            clean(&m.file, 80)
        );
    }
    if m.sha256.len() != 64 || !m.sha256.bytes().all(|b| b.is_ascii_hexdigit()) {
        bail!("the manifest carries no SHA-256 of its data");
    }
    if !m.file.contains(&m.sha256[..12].to_ascii_lowercase()) {
        bail!("the data file's name does not match its SHA-256");
    }
    if m.bytes == 0 || m.bytes > MAX_DATA_BYTES {
        bail!(
            "the manifest gives the data {} bytes; Hive takes up to {MAX_DATA_BYTES}",
            m.bytes
        );
    }
    if m.count == 0 {
        bail!("the index lists no server");
    }
    Ok(())
}

fn parse_manifest(bytes: &[u8]) -> Result<Manifest> {
    let m: Manifest = serde_json::from_slice(bytes)
        .map_err(|e| anyhow!("the manifest is not the JSON Hive expects ({e})"))?;
    check_manifest(&m)?;
    Ok(Manifest {
        built_at: clean(&m.built_at, 40),
        source: clean(&m.source, 200),
        synced_through: clean(&m.synced_through, 40),
        full_at: clean(&m.full_at, 40),
        ..m
    })
}

fn plain_name(m: &Manifest) -> String {
    m.file.trim_end_matches(".gz").to_string()
}

fn read_state(dir: &Path) -> State {
    std::fs::read(dir.join("state.json"))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let tmp = path.with_extension(format!("tmp-{}", std::process::id()));
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })?;
    Ok(())
}

/// The copy this machine holds: its manifest and the unpacked data.
fn held(dir: &Path) -> Option<(Manifest, PathBuf)> {
    let m = parse_manifest(&std::fs::read(dir.join(MANIFEST_FILE)).ok()?).ok()?;
    let data = dir.join(plain_name(&m));
    data.is_file().then_some((m, data))
}

fn info_of(m: &Manifest, state: &State) -> CopyInfo {
    CopyInfo {
        count: m.count,
        built_at: m.built_at.clone(),
        checked_at: state.checked_at.clone(),
        stale: !state.error.is_empty(),
        note: state.error.clone(),
    }
}

/// What this machine holds, from its own files: no network.
pub fn status(home: &str) -> Option<CopyInfo> {
    let dir = cache_dir(home);
    let (m, _) = held(&dir)?;
    Some(info_of(&m, &read_state(&dir)))
}

fn hours_between(earlier: &str, later: &str) -> Option<i64> {
    let a = chrono::DateTime::parse_from_rfc3339(earlier).ok()?;
    let b = chrono::DateTime::parse_from_rfc3339(later).ok()?;
    Some(b.signed_duration_since(a).num_hours())
}

fn is_loopback(u: &url::Url) -> bool {
    matches!(u.host_str(), Some("127.0.0.1" | "localhost" | "[::1]"))
}

/// An address Hive fetches a copy or the registry from: https, or plain
/// http on this machine (a mirror on localhost, a test).
pub fn fetchable(address: &str) -> bool {
    url::Url::parse(address).is_ok_and(|u| {
        u.username().is_empty()
            && u.password().is_none()
            && (u.scheme() == "https" || (u.scheme() == "http" && is_loopback(&u)))
    })
}

/// The client for the copy and for the registry. `gzip` lets the server
/// compress a JSON answer on the way; the index data is asked for without
/// it, so the bytes that arrive are the bytes the manifest's hash is of.
fn fetch_client(gzip: bool) -> Result<reqwest::blocking::Client> {
    Ok(reqwest::blocking::Client::builder()
        .gzip(gzip)
        .user_agent(format!(
            "hive-mcp-index/{} (+https://github.com/lamplitlabs/hive)",
            env!("CARGO_PKG_VERSION")
        ))
        .timeout(FETCH_TIMEOUT)
        // A release file answers with a redirect to where it is stored;
        // follow it, over TLS only.
        .redirect(reqwest::redirect::Policy::custom(|attempt| {
            if attempt.previous().len() > 5 {
                attempt.error("too many redirects")
            } else if fetchable(attempt.url().as_str()) {
                attempt.follow()
            } else {
                attempt.error("redirected to an address that is not https")
            }
        }))
        .build()?)
}

fn get(http: &reqwest::blocking::Client, address: &str) -> Result<reqwest::blocking::Response> {
    let resp = http
        .get(address)
        .send()
        .map_err(|e| anyhow!("{address}: {}", crate::oauth::describe_http(e)))?;
    let status = resp.status();
    if !status.is_success() {
        bail!("{address}: HTTP {}", status.as_u16());
    }
    Ok(resp)
}

fn get_capped(http: &reqwest::blocking::Client, address: &str, max: u64) -> Result<Vec<u8>> {
    let mut buf = Vec::new();
    get(http, address)?
        .take(max + 1)
        .read_to_end(&mut buf)
        .map_err(|e| anyhow!("{address}: {e}"))?;
    if buf.len() as u64 > max {
        bail!("{address}: the answer is larger than {max} bytes");
    }
    Ok(buf)
}

/// Unpacks gzipped index data from `src` into `dst`, counting its lines.
/// Stops at a size no index reaches, so a crafted file cannot fill the disk.
fn unpack(src: &Path, dst: &Path) -> Result<u64> {
    const MAX_PLAIN: u64 = 512 * 1024 * 1024;
    let mut gz = GzDecoder::new(BufReader::new(std::fs::File::open(src)?));
    let mut out = std::io::BufWriter::new(std::fs::File::create(dst)?);
    let mut buf = vec![0u8; 64 * 1024];
    let (mut total, mut lines) = (0u64, 0u64);
    loop {
        let n = gz
            .read(&mut buf)
            .map_err(|e| anyhow!("the index data is not gzip ({e})"))?;
        if n == 0 {
            break;
        }
        total += n as u64;
        if total > MAX_PLAIN {
            bail!("the index data unpacks to more than {MAX_PLAIN} bytes");
        }
        lines += buf[..n].iter().filter(|b| **b == b'\n').count() as u64;
        out.write_all(&buf[..n])?;
    }
    out.flush()?;
    Ok(lines)
}

/// Fetches the data `m` names from beside `manifest_url` into `dir`,
/// checked against the manifest's size, SHA-256 and count.
fn fetch_data(
    http: &reqwest::blocking::Client,
    manifest_url: &str,
    m: &Manifest,
    dir: &Path,
) -> Result<PathBuf> {
    let address = url::Url::parse(manifest_url)?.join(&m.file)?.to_string();
    let packed = dir.join(format!("{}.part-{}", m.file, std::process::id()));
    let plain_tmp = dir.join(format!("{}.part-{}", plain_name(m), std::process::id()));
    let tidy = || {
        let _ = std::fs::remove_file(&packed);
        let _ = std::fs::remove_file(&plain_tmp);
    };
    let fetched = (|| -> Result<u64> {
        let mut resp = get(http, &address)?;
        let mut file = std::fs::File::create(&packed)?;
        let mut hasher = Sha256::new();
        let mut buf = vec![0u8; 64 * 1024];
        let mut total = 0u64;
        loop {
            let n = resp.read(&mut buf).map_err(|e| anyhow!("{address}: {e}"))?;
            if n == 0 {
                break;
            }
            total += n as u64;
            if total > m.bytes {
                bail!(
                    "{address}: more than the {} bytes the manifest gives",
                    m.bytes
                );
            }
            hasher.update(&buf[..n]);
            file.write_all(&buf[..n])?;
        }
        file.flush()?;
        if total != m.bytes {
            bail!("{address}: {total} bytes, the manifest gives {}", m.bytes);
        }
        if hex::encode(hasher.finalize()) != m.sha256.to_ascii_lowercase() {
            bail!("{address}: the data does not match the manifest's SHA-256");
        }
        let lines = unpack(&packed, &plain_tmp)?;
        if lines != m.count {
            bail!("{address}: {lines} servers, the manifest gives {}", m.count);
        }
        Ok(lines)
    })();
    if let Err(e) = fetched {
        tidy();
        return Err(e);
    }
    let plain = dir.join(plain_name(m));
    let moved = std::fs::rename(&plain_tmp, &plain);
    tidy();
    moved?;
    Ok(plain)
}

static FETCHING: Mutex<()> = Mutex::new(());

/// Makes sure this machine holds a copy and looks for a newer one when the
/// last look is a day old (an hour after a look that failed), or now with
/// `force`. `address` is the manifest's. A machine that holds a copy keeps
/// using it when the look fails; one that holds none gets the error.
pub fn ensure(home: &str, address: &str, now: &str, force: bool) -> Result<CopyInfo> {
    let dir = cache_dir(home);
    let _one = FETCHING.lock().unwrap_or_else(|e| e.into_inner());
    let have = held(&dir);
    let state = read_state(&dir);
    if let Some((m, _)) = &have
        && !force
        && state.url == address
    {
        let wait = if state.error.is_empty() {
            FRESH_HOURS
        } else {
            RETRY_HOURS
        };
        // A clock that went backwards reads as "not yet", never as "now".
        if hours_between(&state.checked_at, now).is_some_and(|h| h < wait) {
            return Ok(info_of(m, &state));
        }
    }
    let looked = (|| -> Result<Manifest> {
        if !fetchable(address) {
            bail!("{address} is not an https address");
        }
        std::fs::create_dir_all(&dir)?;
        let http = fetch_client(false)?;
        let m = parse_manifest(&get_capped(&http, address, MAX_MANIFEST_BYTES)?)?;
        if let Some((old, _)) = &have {
            if state.url == address && m.built_at < old.built_at {
                bail!(
                    "{address} names an index built {}, older than the one here ({})",
                    m.built_at,
                    old.built_at
                );
            }
            if old.sha256 == m.sha256 {
                write_atomic(&dir.join(MANIFEST_FILE), &serde_json::to_vec(&m)?)?;
                return Ok(m);
            }
        }
        let plain = fetch_data(&http, address, &m, &dir)?;
        write_atomic(&dir.join(MANIFEST_FILE), &serde_json::to_vec(&m)?)?;
        // The data of copies before this one.
        if let Ok(list) = std::fs::read_dir(&dir) {
            for e in list.flatten() {
                let p = e.path();
                let name = e.file_name().to_string_lossy().to_string();
                if p != plain && name.starts_with("mcp-index-") && name.contains(".jsonl") {
                    let _ = std::fs::remove_file(p);
                }
            }
        }
        Ok(m)
    })();
    let mut next = State {
        url: address.to_string(),
        checked_at: now.to_string(),
        error: String::new(),
    };
    match (looked, have) {
        (Ok(m), _) => {
            let _ = write_atomic(&dir.join("state.json"), &serde_json::to_vec(&next)?);
            Ok(info_of(&m, &next))
        }
        (Err(e), Some((m, _))) => {
            next.error = clean(&hive_cred::redact(&e.to_string(), &[]), 300);
            let _ = write_atomic(&dir.join("state.json"), &serde_json::to_vec(&next)?);
            Ok(info_of(&m, &next))
        }
        (Err(e), None) => Err(hive_cli::errorf(
            1,
            "Hive's copy of the MCP registry could not be fetched",
            &clean(&hive_cred::redact(&e.to_string(), &[]), 300),
            &format!(
                "check the connection and try again; hive settings get {SETTING} shows where the copy comes from"
            ),
        )
        .into()),
    }
}

fn open(home: &str) -> Result<BufReader<std::fs::File>> {
    let (_, data) = held(&cache_dir(home))
        .ok_or_else(|| anyhow!("this machine holds no copy of the MCP registry"))?;
    Ok(BufReader::with_capacity(
        256 * 1024,
        std::fs::File::open(data)?,
    ))
}

/// A search of this machine's copy, as entries.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Found {
    pub results: Vec<Entry>,
    pub more: bool,
}

pub fn search(home: &str, query: &str, limit: usize) -> Result<Found> {
    let hits = search_lines(open(home)?, query, limit.min(MAX_RESULTS))?;
    let catalog = catalog();
    Ok(Found {
        results: hits.servers.iter().map(|s| entry_of(s, &catalog)).collect(),
        more: hits.more,
    })
}

// ----- one entry, and how its server signs in --------------------------------

fn same_origin(a: &str, b: &str) -> bool {
    match (url::Url::parse(a), url::Url::parse(b)) {
        (Ok(x), Ok(y)) => x.origin() == y.origin(),
        _ => false,
    }
}

/// Asks the server at `address`, without a token, how it wants to be
/// reached: `oauth` (it asks for a sign-in and says where), `token` (it
/// asks for one and says nothing more), `open` (it answered) or
/// `unreached`. One short request to the server, and to its own host for
/// the sign-in metadata; no redirect is followed and nothing the server
/// answers is kept. An entry of the registry is asked through
/// [`probe_entry`], which goes to a public address only.
pub fn probe_sign_in(address: &str) -> &'static str {
    probe_at(address, None)
}

/// Whether `ip` is an address on the public internet: not this machine,
/// not a private or link-local network, not a carrier's shared range, not
/// one kept for documentation or multicast.
fn public_ip(ip: std::net::IpAddr) -> bool {
    use std::net::IpAddr;
    match ip {
        IpAddr::V4(v4) => {
            let o = v4.octets();
            !(v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || v4.is_unspecified()
                || v4.is_broadcast()
                || v4.is_documentation()
                || v4.is_multicast()
                || o[0] == 0
                || (o[0] == 100 && (o[1] & 0xc0) == 64)
                || (o[0] == 192 && o[1] == 0 && o[2] == 0)
                || (o[0] == 198 && (o[1] & 0xfe) == 18)
                || o[0] >= 240)
        }
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return public_ip(IpAddr::V4(v4));
            }
            let first = v6.segments()[0];
            !(v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || (first & 0xfe00) == 0xfc00
                || (first & 0xffc0) == 0xfe80
                || (first == 0x2001 && v6.segments()[1] == 0x0db8))
        }
    }
}

/// The one address a picked entry's server is asked at: the first its name
/// resolves to, and only when every address it resolves to is public. A
/// public name is not enough - anyone can publish an entry whose name
/// points into the network this machine sits in - so the name is resolved
/// once, here, and the request goes to that address and no other.
fn public_address(address: &str) -> Option<(String, std::net::SocketAddr)> {
    use std::net::ToSocketAddrs;
    let u = url::Url::parse(address).ok()?;
    let host = u.host_str()?.to_string();
    let port = u.port_or_known_default()?;
    let found: Vec<std::net::SocketAddr> = (host.as_str(), port).to_socket_addrs().ok()?.collect();
    if found.is_empty() || !found.iter().all(|a| public_ip(a.ip())) {
        return None;
    }
    Some((host, found[0]))
}

/// [`probe_sign_in`] for an entry of the registry: its server is asked
/// only at a public address (`unreached` otherwise).
fn probe_entry(address: &str) -> &'static str {
    match public_address(address) {
        Some(pin) => probe_at(address, Some(pin)),
        None => "unreached",
    }
}

fn probe_at(address: &str, pin: Option<(String, std::net::SocketAddr)>) -> &'static str {
    let mut builder = reqwest::blocking::Client::builder()
        .user_agent(format!("hive-mcp/{}", env!("CARGO_PKG_VERSION")))
        .timeout(PROBE_TIMEOUT)
        .redirect(reqwest::redirect::Policy::none());
    if let Some((host, at)) = &pin {
        builder = builder.resolve(host, *at);
    }
    let Ok(http) = builder.build() else {
        return "unreached";
    };
    let Ok((status, challenge)) = crate::oauth::probe(&http, address) else {
        return "unreached";
    };
    if (200..300).contains(&status) {
        return "open";
    }
    if status != 401 {
        return "unreached";
    }
    let mut candidates = Vec::new();
    if let Some(u) = challenge.get("resource_metadata")
        && same_origin(u, address)
    {
        candidates.push(u.clone());
    }
    candidates.extend(crate::oauth::prm_candidates(address).unwrap_or_default());
    candidates.dedup();
    if let (Some((_, prm)), _) = crate::oauth::first_json(&http, &candidates)
        && prm
            .get("authorization_servers")
            .and_then(Value::as_array)
            .is_some_and(|a| a.iter().any(|v| v.as_str().is_some_and(|s| !s.is_empty())))
    {
        return "oauth";
    }
    let origin = url::Url::parse(address)
        .map(|u| u.origin().ascii_serialization())
        .unwrap_or_default();
    if let (Some((_, meta)), _) = crate::oauth::first_json(
        &http,
        &crate::oauth::as_metadata_candidates(&origin).unwrap_or_default(),
    ) && meta
        .get("authorization_endpoint")
        .and_then(Value::as_str)
        .is_some_and(|s| !s.is_empty())
    {
        return "oauth";
    }
    "token"
}

/// Settles how a picked entry signs in from what its server answered.
fn settle(entry: &mut Entry, probe: &str) {
    let Some(way) = entry.way.as_mut() else {
        return;
    };
    match probe {
        "oauth" => {
            way.auth = "oauth".into();
            way.auth_header.clear();
            way.secret.clear();
            way.secret_says.clear();
        }
        "token" => {
            // The entry's own secret header, when it names one, says where
            // the token goes; a server that names none takes it as a
            // bearer token.
            let host = host_of(&way.url);
            way.secret_says.clear();
            match way.maybe.take() {
                Some((name, says)) if !name.eq_ignore_ascii_case("authorization") => {
                    way.auth = "header".into();
                    way.secret = format!("The value of the {name} header for {host}");
                    way.auth_header = name;
                    way.secret_says = says;
                }
                named => {
                    way.auth = "bearer".into();
                    way.auth_header.clear();
                    way.secret = format!("A token for {host}");
                    way.secret_says = named.map(|(_, says)| says).unwrap_or_default();
                }
            }
        }
        _ => return,
    }
    finish(way, &entry.suggested, &entry.note);
}

/// Whether picking `entry` asks its server how it signs in: a web address
/// that is whole, whose entry requires no secret of its own, and that is
/// not one of Hive's ready-made tools (their sign-in is written in Hive's
/// list).
pub fn asks_its_server(entry: &Entry) -> bool {
    entry.listed.is_empty()
        && entry
            .way
            .as_ref()
            .is_some_and(|w| w.kind == "remote" && w.auth == "none" && !w.url.contains('{'))
}

/// `s` as an entry whose server answered `probe` when it was asked how it
/// signs in: what [`pick`] returns once the answer is in. For a caller
/// that already has the answer, and for the console's mock, which is
/// written from this.
pub fn settled(s: &Server, catalog: &[Listed], probe: &str) -> Entry {
    let mut entry = entry_of(s, catalog);
    settle(&mut entry, probe);
    entry
}

/// One entry of this machine's copy, with what its server said about
/// signing in (`probe`; empty when it was not asked: a program, an address
/// with a part to fill in, an entry that names its own header).
pub fn pick(home: &str, name: &str, ask: bool) -> Result<Option<(Entry, String)>> {
    if !valid_name(name) {
        return Ok(None);
    }
    let Some(server) = find_line(open(home)?, name)? else {
        return Ok(None);
    };
    let mut entry = entry_of(&server, &catalog());
    let probe = if ask && asks_its_server(&entry) {
        let p = probe_entry(entry.way.as_ref().map(|w| w.url.as_str()).unwrap_or(""));
        settle(&mut entry, p);
        p.to_string()
    } else {
        String::new()
    };
    Ok(Some((entry, probe)))
}

// ----- building the index (the nightly job) ----------------------------------

/// What `hive mcp registry build` is asked for.
#[derive(Debug, Clone)]
pub struct BuildOptions {
    /// Where the manifest and the data are written.
    pub out: PathBuf,
    /// A folder holding an earlier manifest and its data: only what changed
    /// since then is read from the registry.
    pub previous: Option<PathBuf>,
    /// The registry to read.
    pub source: String,
    /// Read the registry whole whatever the earlier index says.
    pub full: bool,
    /// Write the index although it is small or shrank.
    pub force: bool,
    /// When the build started (RFC 3339, UTC).
    pub now: String,
    /// The fewest servers an index may hold.
    pub min_servers: usize,
    /// The wait between two requests; a failed one waits longer.
    pub pause: Duration,
}

impl BuildOptions {
    pub fn new(out: impl Into<PathBuf>, now: &str) -> Self {
        BuildOptions {
            out: out.into(),
            previous: None,
            source: SOURCE.to_string(),
            full: false,
            force: false,
            now: now.to_string(),
            min_servers: MIN_SERVERS,
            pause: Duration::from_millis(100),
        }
    }
}

/// What a build wrote.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Built {
    pub manifest: Manifest,
    /// The registry was read whole, not only for changes.
    pub full: bool,
    /// Requests made to the registry.
    pub pages: usize,
    /// Servers added or replaced, and taken out, against the earlier index.
    pub changed: usize,
    pub removed: usize,
    /// The data is byte for byte the earlier index's.
    pub unchanged: bool,
    /// Why the earlier index was not used, when one was given and it was not.
    pub previous_note: String,
}

fn read_index_dir(dir: &Path) -> Result<(Manifest, BTreeMap<String, Server>)> {
    let m = parse_manifest(&std::fs::read(dir.join(MANIFEST_FILE))?)?;
    let packed = std::fs::read(dir.join(&m.file))?;
    if hex::encode(Sha256::digest(&packed)) != m.sha256.to_ascii_lowercase() {
        bail!("its data does not match its manifest's SHA-256");
    }
    let mut servers = BTreeMap::new();
    for line in BufReader::new(GzDecoder::new(&packed[..])).split(b'\n') {
        let line = line.map_err(|e| anyhow!("its data is not gzip ({e})"))?;
        if line.is_empty() {
            continue;
        }
        let s: Server = serde_json::from_slice(&line)?;
        servers.insert(s.name.clone(), s);
    }
    Ok((m, servers))
}

fn page_address(source: &str, since: &str, cursor: &str) -> String {
    let mut q = url::form_urlencoded::Serializer::new(String::new());
    q.append_pair("limit", &PAGE_SIZE.to_string());
    q.append_pair("version", "latest");
    if !since.is_empty() {
        q.append_pair("updated_since", since);
    }
    if !cursor.is_empty() {
        q.append_pair("cursor", cursor);
    }
    format!(
        "{}/v0.1/servers?{}",
        source.trim_end_matches('/'),
        q.finish()
    )
}

fn fetch_page(http: &reqwest::blocking::Client, address: &str, pause: Duration) -> Result<Value> {
    let mut last = anyhow!("{address}: no answer");
    for attempt in 0..3u32 {
        if attempt > 0 {
            std::thread::sleep(pause * 20 * attempt);
        }
        match get_capped(http, address, MAX_PAGE_BYTES) {
            Ok(bytes) => match serde_json::from_slice::<Value>(&bytes) {
                Ok(v) if v.get("servers").is_some_and(Value::is_array) => return Ok(v),
                Ok(_) => last = anyhow!("{address}: the answer lists no servers"),
                Err(e) => last = anyhow!("{address}: not JSON ({e})"),
            },
            Err(e) => last = e,
        }
    }
    Err(last)
}

fn minus_hours(at: &str, hours: i64) -> Option<String> {
    let t = chrono::DateTime::parse_from_rfc3339(at).ok()?;
    Some(
        (t - chrono::Duration::hours(hours))
            .with_timezone(&chrono::Utc)
            .to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
    )
}

/// The index data of `servers`: one compact line each, in name order,
/// gzipped without a time stamp - the same servers give the same bytes -
/// and its SHA-256.
fn pack(servers: &BTreeMap<String, Server>) -> Result<(Vec<u8>, String)> {
    let mut gz = flate2::GzBuilder::new()
        .mtime(0)
        .write(Vec::new(), flate2::Compression::best());
    for s in servers.values() {
        serde_json::to_writer(&mut gz, s)?;
        gz.write_all(b"\n")?;
    }
    let packed = gz.finish()?;
    let sha256 = hex::encode(Sha256::digest(&packed));
    Ok((packed, sha256))
}

/// The index of `servers` as it is published: its manifest and its data.
fn index_of(
    servers: &BTreeMap<String, Server>,
    built_at: &str,
    source: &str,
    full_at: &str,
) -> Result<(Manifest, Vec<u8>)> {
    let (packed, sha256) = pack(servers)?;
    let manifest = Manifest {
        format: FORMAT,
        built_at: built_at.to_string(),
        source: source.to_string(),
        synced_through: built_at.to_string(),
        full_at: full_at.to_string(),
        count: servers.len() as u64,
        file: format!("mcp-index-{}.jsonl.gz", &sha256[..12]),
        bytes: packed.len() as u64,
        sha256,
    };
    check_manifest(&manifest)?;
    Ok((manifest, packed))
}

/// Writes an index into `dir`: the data first, then the one-line manifest
/// that names it, so a reader never finds a manifest without its data.
fn put_index(dir: &Path, manifest: &Manifest, packed: &[u8]) -> Result<()> {
    std::fs::create_dir_all(dir)?;
    write_atomic(&dir.join(&manifest.file), packed)?;
    let mut line = serde_json::to_vec(manifest)?;
    line.push(b'\n');
    write_atomic(&dir.join(MANIFEST_FILE), &line)
}

/// Writes an index of exactly `servers` into `dir`, as the nightly build
/// would have at `built_at`, without reading the registry: what someone who
/// keeps a mirror by hand publishes, and what a test of another crate
/// serves from a stub.
pub fn write_index(dir: &Path, servers: &[Server], built_at: &str) -> Result<Manifest> {
    let by_name = servers
        .iter()
        .map(|s| (s.name.clone(), s.clone()))
        .collect::<BTreeMap<_, _>>();
    let (manifest, packed) = index_of(&by_name, built_at, SOURCE, built_at)?;
    put_index(dir, &manifest, &packed)?;
    Ok(manifest)
}

/// Reads the registry and writes Hive's index of it into `opts.out`: the
/// data first, then the manifest that names it. One request at a time, a
/// short wait between two. `report` hears a line now and then.
///
/// With an earlier index only what changed since it was built is read, an
/// hour of overlap included; once in [`FULL_EVERY_DAYS`] the registry is
/// read whole anyway, so a change an incremental read missed does not stay
/// missed. A server the registry marks deprecated or deleted is left out.
///
/// The build refuses to write an index under `min_servers`, or under half
/// the earlier one: the registry is in preview and warns of data resets,
/// and an index that is suddenly small is far more likely a broken answer
/// than the truth. `force` writes it anyway.
pub fn build(opts: &BuildOptions, report: &mut dyn FnMut(&str)) -> Result<Built> {
    if !fetchable(&opts.source) {
        bail!("{} is not an https address", opts.source);
    }
    if chrono::DateTime::parse_from_rfc3339(&opts.now).is_err() {
        bail!("the build's time ({}) is not RFC 3339", opts.now);
    }
    let mut built = Built::default();
    let mut previous = None;
    if let Some(dir) = &opts.previous
        && dir.join(MANIFEST_FILE).is_file()
    {
        match read_index_dir(dir) {
            Ok(p) => previous = Some(p),
            Err(e) => built.previous_note = format!("the earlier index was not used: {e}"),
        }
    }
    let due = |m: &Manifest| {
        m.source != opts.source
            || m.synced_through.is_empty()
            || hours_between(&m.full_at, &opts.now).is_none_or(|h| h >= FULL_EVERY_DAYS * 24)
    };
    let since = match &previous {
        Some((m, _)) if !opts.full && !due(m) => minus_hours(&m.synced_through, OVERLAP_HOURS),
        _ => None,
    };
    built.full = since.is_none();
    let earlier = previous.as_ref().map(|(m, _)| m.clone());
    let mut servers = match (&since, previous) {
        (Some(_), Some((_, servers))) => servers,
        _ => BTreeMap::new(),
    };
    let since = since.unwrap_or_default();
    let http = fetch_client(true)?;
    let mut cursor = String::new();
    let mut seen = BTreeSet::new();
    loop {
        if built.pages >= MAX_PAGES {
            bail!("the registry answered more than {MAX_PAGES} pages");
        }
        if built.pages > 0 {
            std::thread::sleep(opts.pause);
        }
        let page = fetch_page(
            &http,
            &page_address(&opts.source, &since, &cursor),
            opts.pause,
        )?;
        built.pages += 1;
        for record in page["servers"].as_array().into_iter().flatten() {
            let meta = official(record);
            let latest = meta
                .and_then(|m| m.get("isLatest"))
                .and_then(Value::as_bool)
                .unwrap_or(true);
            let status = meta
                .and_then(|m| m.get("status"))
                .and_then(Value::as_str)
                .unwrap_or("active");
            let Some(s) = Server::from_registry(record) else {
                continue;
            };
            if !latest {
                continue;
            }
            if status == "active" {
                if servers.get(&s.name) != Some(&s) {
                    built.changed += 1;
                }
                servers.insert(s.name.clone(), s);
            } else if servers.remove(&s.name).is_some() {
                built.removed += 1;
            }
        }
        if built.pages % 50 == 0 {
            report(&format!(
                "{} requests, {} servers",
                built.pages,
                servers.len()
            ));
        }
        cursor = page
            .get("metadata")
            .and_then(|m| m.get("nextCursor"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        if cursor.is_empty() {
            break;
        }
        if !seen.insert(cursor.clone()) {
            bail!("the registry gave the same page twice ({cursor})");
        }
    }
    let count = servers.len();
    if !opts.force {
        if count < opts.min_servers {
            bail!(
                "the registry answered {count} servers, under the {} an index must hold",
                opts.min_servers
            );
        }
        if let Some(m) = &earlier
            && (count as u64) < m.count / 2
        {
            bail!(
                "the registry answered {count} servers, under half the {} of the earlier index",
                m.count
            );
        }
    }
    let full_at = match (&earlier, built.full) {
        (Some(m), false) => m.full_at.clone(),
        _ => opts.now.clone(),
    };
    let (manifest, packed) = index_of(&servers, &opts.now, &opts.source, &full_at)?;
    built.unchanged = earlier
        .as_ref()
        .is_some_and(|m| m.sha256 == manifest.sha256);
    put_index(&opts.out, &manifest, &packed)?;
    built.manifest = manifest;
    Ok(built)
}

#[cfg(test)]
#[path = "registry_tests.rs"]
mod tests;
