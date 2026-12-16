//! Where a session's browser may go.
//!
//! Every request the browser makes - a page, a picture on it, a script's
//! fetch, a worker's - is paused and shown to [`Policy::request`] before it
//! leaves, so the rules hold for a link the page follows by itself as much
//! as for an address somebody typed:
//!
//! - **The console is closed to it.** The browser runs on the machine the
//!   console is served from, so a page in it that reached the console's
//!   port would be the console itself, with the owner's rights: it could
//!   press the agent's own approval cards. Those ports ([`close_port`]) are
//!   refused on every host name. A socket a page opens is not a request
//!   DevTools shows, so the browser is also started unable to find any
//!   host on them (`chrome::arguments`).
//! - **Files** are shown from the folders the session was given (its
//!   worktree, its artifacts) and from nowhere else.
//! - **A lockdown session** reaches pages on this machine only.
//! - **A web site** (a host that is not this machine) opens as a page only
//!   once it is allowed for the session: the owner said yes to the agent's
//!   `open`, or went there themself. What an allowed page loads from other
//!   hosts (fonts, pictures, an API) is not asked about.

use std::collections::BTreeSet;
use std::net::IpAddr;
use std::path::{Component, Path, PathBuf};
use std::sync::Mutex;
use url::Url;

static CLOSED_PORTS: Mutex<BTreeSet<u16>> = Mutex::new(BTreeSet::new());

/// Names a port of this machine no session's browser may reach: the one
/// this process serves the console on. Call it before a browser starts:
/// one that runs already refuses the requests it is shown, and is closed
/// to a socket (which it is not shown) only when it started after.
pub fn close_port(port: u16) {
    CLOSED_PORTS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(port);
}

pub(crate) fn closed_ports() -> BTreeSet<u16> {
    CLOSED_PORTS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
}

/// Who touched the page last: a move by the page itself (a link followed,
/// a redirect, a timer) is theirs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Actor {
    Agent,
    Owner,
}

/// What kind of request is asked about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// The page itself: an address opened, a link followed, a redirect.
    Page,
    /// Anything a page loads: a frame in it, a picture, a script, a fetch.
    Part,
}

/// Why a request was refused, in words for the agent and the owner.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// The console's own address.
    Console,
    /// A file outside the session's folders.
    File,
    /// Not on this machine, in a lockdown session.
    Lockdown(String),
    /// A web site the session has not been allowed to open; the host.
    NotAllowed(String),
    /// Not an address a page lives at (`chrome:`, `javascript:`, …).
    Scheme(String),
}

impl Refusal {
    pub fn words(&self) -> String {
        match self {
            Refusal::Console => "that is Hive's own console, which a session's browser does not open".to_string(),
            Refusal::File => "that file is outside this session's folders; the browser shows files from the session's working folder and its artifacts only".to_string(),
            Refusal::Lockdown(host) => format!("{host} is not on this machine, and this session is in lockdown: its browser opens pages on this machine only"),
            Refusal::NotAllowed(host) => format!("{host} is a web site this session has not been allowed to open"),
            Refusal::Scheme(scheme) => format!("a {scheme}: address is not a page the browser opens; give an http, https or file address"),
        }
    }
}

/// The rules of one session's browser.
#[derive(Clone, Debug, Default)]
pub struct Policy {
    /// Only pages on this machine (a lockdown session).
    pub local_only: bool,
    /// Whether a web site must be allowed before it opens as a page.
    /// False where nobody can be asked.
    pub ask_sites: bool,
    /// Folders whose files a `file:` address may show.
    pub file_roots: Vec<PathBuf>,
    /// Hosts allowed as pages: an exact name, `*.suffix`, or `*`.
    pub allowed: BTreeSet<String>,
}

impl Policy {
    /// Allows `host` as a page for the rest of the session, with the
    /// names a site answers under: its subdomains, and for `www.x` the
    /// bare `x` too.
    pub fn allow_host(&mut self, host: &str) {
        let host = host.trim().trim_end_matches('.').to_ascii_lowercase();
        if host.is_empty() || is_local_host(&host) {
            return;
        }
        let bare = host.strip_prefix("www.").unwrap_or(&host).to_string();
        self.allowed.insert(format!("*.{bare}"));
        self.allowed.insert(bare);
    }

    /// Whether `host` may open as a page without asking.
    pub fn host_allowed(&self, host: &str) -> bool {
        let host = host.trim_end_matches('.').to_ascii_lowercase();
        if is_local_host(&host) {
            return true;
        }
        if self.local_only {
            return false;
        }
        if !self.ask_sites {
            return true;
        }
        self.allowed.iter().any(|p| {
            if p == "*" {
                true
            } else if let Some(suffix) = p.strip_prefix("*.") {
                host == suffix || host.ends_with(&format!(".{suffix}"))
            } else {
                *p == host
            }
        })
    }

    /// Whether the request for `url` may leave. `actor` is who touched
    /// the page last; a site the owner goes to themself is allowed by
    /// that, and the caller remembers it ([`Policy::allow_host`]).
    pub fn request(&self, url: &str, kind: Kind, actor: Actor) -> Result<(), Refusal> {
        let Ok(u) = Url::parse(url) else {
            return Err(Refusal::Scheme("malformed".to_string()));
        };
        match u.scheme() {
            "http" | "https" | "ws" | "wss" => {
                let host = u.host_str().unwrap_or_default().to_ascii_lowercase();
                if let Some(port) = u.port_or_known_default()
                    && closed_ports().contains(&port)
                {
                    return Err(Refusal::Console);
                }
                if is_local_host(&host) {
                    return Ok(());
                }
                if self.local_only {
                    return Err(Refusal::Lockdown(host));
                }
                if kind == Kind::Page && actor == Actor::Agent && !self.host_allowed(&host) {
                    return Err(Refusal::NotAllowed(host));
                }
                Ok(())
            }
            "file" => {
                let Ok(path) = u.to_file_path() else {
                    return Err(Refusal::File);
                };
                if self.file_allowed(&path) {
                    Ok(())
                } else {
                    Err(Refusal::File)
                }
            }
            "data" | "blob" | "about" => Ok(()),
            other => Err(Refusal::Scheme(other.to_string())),
        }
    }

    fn file_allowed(&self, path: &Path) -> bool {
        // No `..` survives in a file URL's path, but a link inside a root
        // may point out of it: the real path decides when there is one.
        if path.components().any(|c| matches!(c, Component::ParentDir)) {
            return false;
        }
        let real = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        self.file_roots.iter().any(|root| {
            let root = std::fs::canonicalize(root).unwrap_or_else(|_| root.clone());
            real.starts_with(&root)
        })
    }
}

/// Whether `host` is this machine: `localhost` and names under it, a
/// loopback address, or the address that means "every interface".
pub fn is_local_host(host: &str) -> bool {
    let host = host
        .trim_end_matches('.')
        .trim_start_matches('[')
        .trim_end_matches(']')
        .to_ascii_lowercase();
    if host == "localhost" || host.ends_with(".localhost") {
        return true;
    }
    match host.parse::<IpAddr>() {
        Ok(IpAddr::V4(ip)) => ip.is_loopback() || ip.is_unspecified(),
        Ok(IpAddr::V6(ip)) => {
            ip.is_loopback()
                || ip.is_unspecified()
                || ip
                    .to_ipv4_mapped()
                    .is_some_and(|v4| v4.is_loopback() || v4.is_unspecified())
        }
        Err(_) => false,
    }
}

/// What somebody typed as an address, as the address the browser goes
/// to: a scheme is added (`http` for this machine, `https` for a site), a
/// path that names a file becomes a `file:` address.
pub fn address(typed: &str) -> Result<Url, String> {
    let typed = typed.trim();
    if typed.is_empty() {
        return Err("give an address".to_string());
    }
    if typed.chars().any(|c| c.is_control()) {
        return Err("the address holds a control character".to_string());
    }
    if typed.starts_with('/') || typed.starts_with("~/") {
        let path = match typed.strip_prefix("~/") {
            Some(rest) => match std::env::var_os("HOME") {
                Some(home) => PathBuf::from(home).join(rest),
                None => return Err("there is no home folder to read ~/ from".to_string()),
            },
            None => PathBuf::from(typed),
        };
        return Url::from_file_path(&path)
            .map_err(|()| format!("{} is not a path a page can be opened from", path.display()));
    }
    let lower = typed.to_ascii_lowercase();
    let has_scheme = lower.split_once(':').is_some_and(|(scheme, rest)| {
        !scheme.is_empty()
            && scheme.chars().all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c))
            && scheme.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
            // `localhost:3000` and `example.com:8080/x` are a host and a port.
            && !(rest.chars().next().is_some_and(|c| c.is_ascii_digit())
                && rest
                    .split(['/', '?', '#'])
                    .next()
                    .is_some_and(|port| port.chars().all(|c| c.is_ascii_digit())))
    });
    let full = if has_scheme {
        typed.to_string()
    } else {
        let host = typed
            .split(['/', '?', '#'])
            .next()
            .unwrap_or_default()
            .rsplit_once('@')
            .map_or(
                typed.split(['/', '?', '#']).next().unwrap_or_default(),
                |(_, h)| h,
            );
        let name = match host.rsplit_once(':') {
            Some((name, port)) if port.chars().all(|c| c.is_ascii_digit()) => name,
            _ => host,
        };
        if is_local_host(name) {
            format!("http://{typed}")
        } else {
            format!("https://{typed}")
        }
    };
    let url = Url::parse(&full).map_err(|e| format!("{typed:?} is not an address: {e}"))?;
    match url.scheme() {
        "http" | "https" => {
            if url.host_str().unwrap_or_default().is_empty() {
                return Err(format!("{typed:?} names no host"));
            }
            Ok(url)
        }
        "file" | "about" | "data" => Ok(url),
        other => Err(Refusal::Scheme(other.to_string()).words()),
    }
}

/// The host of an address as a rule names it (`browser(example.com)`):
/// the name alone, lower case; empty for an address without one.
pub fn host_of(url: &Url) -> String {
    url.host_str()
        .unwrap_or_default()
        .trim_start_matches('[')
        .trim_end_matches(']')
        .to_ascii_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn policy() -> Policy {
        Policy {
            ask_sites: true,
            ..Policy::default()
        }
    }

    #[test]
    fn this_machine_is_recognised_by_every_spelling() {
        for host in [
            "localhost",
            "LOCALHOST.",
            "app.localhost",
            "127.0.0.1",
            "127.8.9.1",
            "[::1]",
            "::1",
            "0.0.0.0",
            "[::ffff:127.0.0.1]",
            "::ffff:7f00:1",
        ] {
            assert!(is_local_host(host), "{host}");
        }
        for host in [
            "example.com",
            "localhost.example.com",
            "10.0.0.5",
            "192.168.1.1",
            "local",
            "",
        ] {
            assert!(!is_local_host(host), "{host}");
        }
    }

    #[test]
    fn a_typed_address_gets_the_scheme_its_host_calls_for() {
        let cases = [
            ("localhost:3000", "http://localhost:3000/"),
            (
                "localhost:3000/settings?x=1",
                "http://localhost:3000/settings?x=1",
            ),
            ("127.0.0.1:8080", "http://127.0.0.1:8080/"),
            ("[::1]:8080/x", "http://[::1]:8080/x"),
            ("example.com", "https://example.com/"),
            ("example.com:8443/a", "https://example.com:8443/a"),
            ("  https://docs.rs/url  ", "https://docs.rs/url"),
            ("HTTP://Example.com/", "http://example.com/"),
            ("about:blank", "about:blank"),
        ];
        for (typed, want) in cases {
            assert_eq!(address(typed).unwrap().as_str(), want, "{typed}");
        }
        assert_eq!(
            address("/tmp/site/index.html").unwrap().as_str(),
            "file:///tmp/site/index.html"
        );
        for bad in [
            "",
            "   ",
            "javascript:alert(1)",
            "chrome://settings",
            "view-source:https://x.y",
            "a\nb",
            "http://",
        ] {
            assert!(address(bad).is_err(), "{bad:?} was taken");
        }
        assert!(
            address("chrome://settings")
                .unwrap_err()
                .contains("not a page the browser opens"),
        );
    }

    #[test]
    fn the_console_port_is_refused_on_every_host_and_for_every_kind() {
        close_port(48_765);
        let p = policy();
        for url in [
            "http://127.0.0.1:48765/",
            "http://localhost:48765/api/v1/chat",
            "http://[::1]:48765/",
            "http://my-mac.local:48765/",
            "ws://127.0.0.1:48765/x",
        ] {
            for kind in [Kind::Page, Kind::Part] {
                for actor in [Actor::Agent, Actor::Owner] {
                    assert_eq!(p.request(url, kind, actor), Err(Refusal::Console), "{url}");
                }
            }
        }
        assert_eq!(
            p.request("http://127.0.0.1:3000/", Kind::Page, Actor::Agent),
            Ok(())
        );
    }

    #[test]
    fn a_site_opens_as_a_page_once_allowed_and_its_parts_are_not_asked_about() {
        let mut p = policy();
        let page = |p: &Policy, url: &str| p.request(url, Kind::Page, Actor::Agent);
        assert_eq!(
            page(&p, "https://example.com/"),
            Err(Refusal::NotAllowed("example.com".into()))
        );
        // What a local page loads from the web is its own business.
        assert_eq!(
            p.request(
                "https://fonts.example.com/a.woff2",
                Kind::Part,
                Actor::Agent
            ),
            Ok(())
        );
        // The owner going there is the owner's yes.
        assert_eq!(
            p.request("https://example.com/", Kind::Page, Actor::Owner),
            Ok(())
        );
        p.allow_host("www.Example.com");
        for url in [
            "https://example.com/",
            "https://www.example.com/a",
            "http://docs.example.com/",
        ] {
            assert_eq!(page(&p, url), Ok(()), "{url}");
        }
        for url in [
            "https://example.org/",
            "https://notexample.com/",
            "https://example.com.evil.net/",
        ] {
            assert!(page(&p, url).is_err(), "{url}");
        }
        // Nobody to ask: sites are not held back.
        let free = Policy::default();
        assert_eq!(page(&free, "https://example.com/"), Ok(()));
    }

    #[test]
    fn lockdown_keeps_every_request_on_this_machine() {
        let mut p = policy();
        p.local_only = true;
        p.allow_host("example.com");
        for kind in [Kind::Page, Kind::Part] {
            for actor in [Actor::Agent, Actor::Owner] {
                assert_eq!(
                    p.request("https://example.com/x", kind, actor),
                    Err(Refusal::Lockdown("example.com".into()))
                );
                assert_eq!(p.request("http://localhost:5173/", kind, actor), Ok(()));
            }
        }
        assert!(
            Refusal::Lockdown("example.com".into())
                .words()
                .contains("lockdown")
        );
    }

    #[test]
    fn files_show_from_the_sessions_folders_only() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("work");
        std::fs::create_dir_all(root.join("site")).unwrap();
        std::fs::write(root.join("site/index.html"), "<h1>x</h1>").unwrap();
        std::fs::write(dir.path().join("secret.txt"), "s").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(dir.path().join("secret.txt"), root.join("site/link.txt"))
            .unwrap();
        let mut p = policy();
        p.file_roots = vec![root.clone()];
        let url = |path: &Path| Url::from_file_path(path).unwrap().to_string();
        assert_eq!(
            p.request(
                &url(&root.join("site/index.html")),
                Kind::Page,
                Actor::Agent
            ),
            Ok(())
        );
        // A file that is not there yet is still inside the folder.
        assert_eq!(
            p.request(&url(&root.join("site/new.png")), Kind::Part, Actor::Agent),
            Ok(())
        );
        for outside in [dir.path().join("secret.txt"), PathBuf::from("/etc/hosts")] {
            for actor in [Actor::Agent, Actor::Owner] {
                assert_eq!(
                    p.request(&url(&outside), Kind::Page, actor),
                    Err(Refusal::File),
                    "{outside:?}"
                );
            }
        }
        #[cfg(unix)]
        assert_eq!(
            p.request(&url(&root.join("site/link.txt")), Kind::Part, Actor::Agent),
            Err(Refusal::File),
            "a link out of the folder was followed"
        );
        assert_eq!(
            Policy::default().request("file:///etc/hosts", Kind::Page, Actor::Owner),
            Err(Refusal::File)
        );
    }

    #[test]
    fn other_schemes_are_not_pages() {
        let p = policy();
        for url in [
            "chrome://settings/",
            "javascript:alert(1)",
            "devtools://devtools/x",
            "ftp://example.com/",
        ] {
            assert!(
                matches!(
                    p.request(url, Kind::Page, Actor::Owner),
                    Err(Refusal::Scheme(_))
                ),
                "{url}"
            );
        }
        for url in [
            "about:blank",
            "data:text/html,<h1>x</h1>",
            "blob:http://localhost:3000/abc",
        ] {
            assert_eq!(p.request(url, Kind::Page, Actor::Agent), Ok(()), "{url}");
        }
    }
}
