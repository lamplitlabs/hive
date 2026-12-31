//! The timed check of the tools that need a sign-in. Without it the console
//! repeats what the last press of Check found, for months, while the server
//! refuses every run. The daemon calls [`Watch::tend`] on its chores thread;
//! servers without a sign-in are left alone, since nothing of theirs expires.

use crate::{client, oauth};
use hive_store::Store;
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Duration;

/// Minutes between two checks of one server; 0 switches the check off.
pub const SETTING: &str = "mcp.check_minutes";
/// Failures in a row before a server that cannot be reached is written down
/// as failed: one slow answer on a busy machine is no news.
const UNREACHABLE_AFTER: u32 = 3;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(20);

#[derive(Default)]
struct Seen {
    /// Unix seconds of the last try.
    tried: i64,
    failures: u32,
}

#[derive(Default)]
pub struct Watch {
    seen: Mutex<HashMap<String, Seen>>,
}

fn unix(at: &str) -> i64 {
    chrono::DateTime::parse_from_rfc3339(at).map_or(0, |t| t.timestamp())
}

impl Watch {
    /// Checks every enabled server with a sign-in that is due at `now` and
    /// returns a line for each one whose state changed.
    pub fn tend(&self, s: &Store, actor: &str, now: &str) -> Vec<String> {
        let every = s.setting_int(SETTING).saturating_mul(60);
        if every <= 0 {
            return Vec::new();
        }
        let servers = match s.mcp_servers("") {
            Ok(v) => v,
            Err(e) => return vec![format!("tool check: {e}")],
        };
        let now = unix(now);
        let resolver = crate::resolver(&s.home);
        let ws = crate::Workspace::default();
        let mut lines = Vec::new();
        for m in servers.iter().filter(|m| m.enabled() && m.auth == "oauth") {
            // Never signed in, or known to be over: only a person helps.
            if oauth::sign_in_state(m, &s.home).state != "ok" {
                continue;
            }
            {
                let mut seen = self.seen.lock().unwrap_or_else(|e| e.into_inner());
                let e = seen.entry(m.id.clone()).or_default();
                if now - e.tried.max(unix(&m.last_check_at)) < every {
                    continue;
                }
                e.tried = now;
            }
            let outcome = client::open(m, &resolver, &ws, CONNECT_TIMEOUT);
            let failures = {
                let mut seen = self.seen.lock().unwrap_or_else(|e| e.into_inner());
                let e = seen.entry(m.id.clone()).or_default();
                e.failures = if outcome.is_ok() { 0 } else { e.failures + 1 };
                e.failures
            };
            let (ok, note) = match outcome {
                Ok((cl, tools)) => (true, client::check_note(&cl.server, &tools)),
                Err(e) => {
                    if !e.is::<oauth::LoginNeeded>() && failures < UNREACHABLE_AFTER {
                        continue;
                    }
                    (false, hive_cred::redact(&e.to_string(), &[]))
                }
            };
            if let Err(e) = s.record_mcp_timed_check(actor, &m.id, ok, &note) {
                lines.push(format!("tool check of {}: {e}", m.name));
            } else if m.last_check_ok != Some(ok) {
                lines.push(if ok {
                    format!("tool {} answers again", m.name)
                } else {
                    format!("tool {}: {}", m.name, note.lines().next().unwrap_or(""))
                });
            }
        }
        lines
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::oauth::{Grant, load_grant, save_grant, sign_in_state};
    use hive_store::{McpServer, McpServerInput, Options};
    use hive_testutil::httptest::{Response, Server};
    use serde_json::{Value, json};
    use std::sync::Arc;

    /// A tool server and its sign-in in one. Every renewal gives a new
    /// refresh token, and an old one that comes back ends the sign-in, as
    /// Clerk, Stripe and Hostinger do.
    #[derive(Default)]
    struct Provider {
        token: String,
        refresh: String,
        renewals: u32,
        calls: u32,
        /// The token endpoint answers 503.
        busy: bool,
    }

    fn provider(token: &str, refresh: &str) -> (Arc<Mutex<Provider>>, Server) {
        let p = Arc::new(Mutex::new(Provider {
            token: token.into(),
            refresh: refresh.into(),
            ..Provider::default()
        }));
        let state = p.clone();
        let srv = Server::new(move |req| {
            let mut p = state.lock().unwrap();
            if req.path() == "/token" {
                if p.busy {
                    return Response::text(503, "try later");
                }
                p.renewals += 1;
                let sent = url::form_urlencoded::parse(req.body_str().as_bytes())
                    .find(|(k, _)| k == "refresh_token")
                    .map(|(_, v)| v.to_string())
                    .unwrap_or_default();
                if p.refresh.is_empty() || sent != p.refresh {
                    p.token.clear();
                    p.refresh.clear();
                    return Response::json(400, &json!({"error": "invalid_grant"}));
                }
                p.token = format!("at-new-{}", p.renewals);
                p.refresh = format!("rt-new-{}", p.renewals);
                return Response::json(
                    200,
                    &json!({"access_token": p.token, "refresh_token": p.refresh, "expires_in": 3600}),
                );
            }
            p.calls += 1;
            if p.token.is_empty()
                || req.header("authorization") != Some(format!("Bearer {}", p.token).as_str())
            {
                return Response::text(401, "sign in first");
            }
            let body: Value = req.json().unwrap_or(Value::Null);
            let result = match body["method"].as_str().unwrap_or("") {
                "initialize" => json!({
                    "protocolVersion": "2025-06-18",
                    "capabilities": {"tools": {}},
                    "serverInfo": {"name": "docs", "version": "1"},
                }),
                "tools/list" => {
                    json!({"tools": [{"name": "ping", "inputSchema": {"type": "object"}}]})
                }
                _ => return Response::new(202),
            };
            Response::json(
                200,
                &json!({"jsonrpc": "2.0", "id": body["id"], "result": result}),
            )
        });
        (p, srv)
    }

    struct Fixture {
        s: Store,
        m: McpServer,
        _home: tempfile::TempDir,
    }

    fn fixture(url: &str, token: &str, refresh: &str, expires_at: u64) -> Fixture {
        let home = tempfile::tempdir().unwrap();
        let s = Store::open(Options {
            home: home.path().display().to_string(),
            create: true,
            ..Options::default()
        })
        .unwrap();
        let m = s
            .add_mcp_server(
                hive_store::HUMAN_AGENT,
                McpServerInput {
                    name: "docs".into(),
                    transport: "http".into(),
                    url: format!("{url}/mcp"),
                    auth: "oauth".into(),
                    ..McpServerInput::default()
                },
            )
            .unwrap();
        let grant = Grant {
            token_endpoint: format!("{url}/token"),
            client_id: "c".into(),
            access_token: token.into(),
            refresh_token: refresh.into(),
            expires_at,
            ..Grant::default()
        };
        save_grant(&s.home, &m.id, &grant).unwrap();
        s.record_mcp_check(hive_store::HUMAN_AGENT, &m.id, true, "connected")
            .unwrap();
        Fixture { s, m, _home: home }
    }

    impl Fixture {
        fn row(&self) -> McpServer {
            self.s.mcp_server_by_id(&self.m.id).unwrap()
        }
        fn state(&self) -> &'static str {
            sign_in_state(&self.m, &self.s.home).state
        }
        fn open(&self) -> anyhow::Result<()> {
            client::open(
                &self.m,
                &crate::resolver(&self.s.home),
                &crate::Workspace::default(),
                Duration::from_secs(20),
            )
            .map(|_| ())
        }
    }

    /// `minutes` from now, as the daemon hands its clock over.
    fn later(minutes: i64) -> String {
        (chrono::Utc::now() + chrono::Duration::minutes(minutes))
            .to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
    }

    #[test]
    fn many_runs_at_once_renew_a_sign_in_once() {
        let (p, srv) = provider("at-0", "rt-0");
        let f = fixture(&srv.url(), "at-0", "rt-0", 1);
        std::thread::scope(|scope| {
            let runs: Vec<_> = (0..8).map(|_| scope.spawn(|| f.open())).collect();
            for r in runs {
                r.join().unwrap().unwrap();
            }
        });
        assert_eq!(p.lock().unwrap().renewals, 1);
        assert_eq!(f.state(), "ok");
    }

    #[test]
    fn a_refused_renewal_is_expired_for_everyone_without_a_check() {
        let (p, srv) = provider("", "");
        let f = fixture(&srv.url(), "at-0", "rt-0", 1);
        let e = f.open().unwrap_err();
        assert!(e.is::<oauth::LoginNeeded>(), "{e}");
        assert!(!e.to_string().contains("rt-0"), "{e}");
        // The last check still says ok; the sign-in says expired.
        assert_eq!(f.row().last_check_ok, Some(true));
        let now = sign_in_state(&f.m, &f.s.home);
        assert_eq!(now.state, "expired");
        assert!(!now.expired_at.is_empty() && now.said.contains("invalid_grant"));
        assert_eq!(now.why, "The provider did not renew the sign-in.");
        // The next run does not ask the provider again.
        assert!(f.open().is_err());
        assert_eq!(p.lock().unwrap().renewals, 1);
    }

    #[test]
    fn the_timed_check_finds_a_sign_in_revoked_without_an_expiry_date() {
        let (p, srv) = provider("at-0", "");
        let f = fixture(&srv.url(), "at-0", "", 0);
        let w = Watch::default();
        assert!(w.tend(&f.s, "daemon", &later(1)).is_empty(), "not due yet");
        assert_eq!(p.lock().unwrap().calls, 0);
        assert!(w.tend(&f.s, "daemon", &later(20)).is_empty(), "still good");
        p.lock().unwrap().token = "revoked".into();
        assert_eq!(f.state(), "ok");
        let lines = w.tend(&f.s, "daemon", &later(40));
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert_eq!(f.state(), "expired");
        assert_eq!(f.row().last_check_ok, Some(false));
        // Known to be over: no further call, no further line.
        let calls = p.lock().unwrap().calls;
        assert!(w.tend(&f.s, "daemon", &later(60)).is_empty());
        assert_eq!(p.lock().unwrap().calls, calls);
    }

    #[test]
    fn a_refused_token_that_can_be_renewed_is_renewed() {
        let (p, srv) = provider("other", "rt-0");
        let f = fixture(&srv.url(), "at-0", "rt-0", 0);
        f.open().unwrap();
        assert_eq!(p.lock().unwrap().renewals, 1);
        assert_eq!(f.state(), "ok");
        let g = load_grant(&f.s.home, &f.m.id).unwrap().unwrap();
        assert_eq!(g.refresh_token, "rt-new-1");
    }

    #[test]
    fn a_provider_that_cannot_be_reached_is_not_an_expired_sign_in() {
        let (p, srv) = provider("at-0", "rt-0");
        p.lock().unwrap().busy = true;
        let f = fixture(&srv.url(), "at-0", "rt-0", 1);
        let w = Watch::default();
        assert!(w.tend(&f.s, "daemon", &later(20)).is_empty());
        assert!(w.tend(&f.s, "daemon", &later(40)).is_empty());
        assert_eq!(f.row().last_check_ok, Some(true), "two misses are no news");
        assert_eq!(w.tend(&f.s, "daemon", &later(60)).len(), 1);
        assert_eq!(f.row().last_check_ok, Some(false));
        assert_eq!(f.state(), "ok", "the sign-in itself is still good");
        p.lock().unwrap().busy = false;
        assert_eq!(w.tend(&f.s, "daemon", &later(80)).len(), 1);
        assert_eq!(f.row().last_check_ok, Some(true));
    }

    #[test]
    fn a_sign_in_past_its_time_that_nothing_renews_is_expired_by_the_clock() {
        let (_p, srv) = provider("at-0", "");
        let f = fixture(&srv.url(), "at-0", "", 800_000_000);
        let now = sign_in_state(&f.m, &f.s.home);
        assert_eq!(now.state, "expired");
        assert_eq!(now.expired_at, "1995-05-09T06:13:20Z");
    }

    #[test]
    fn zero_minutes_switches_the_timed_check_off() {
        let (p, srv) = provider("at-0", "");
        let f = fixture(&srv.url(), "at-0", "", 0);
        f.s.set_setting(hive_store::HUMAN_AGENT, SETTING, "0")
            .unwrap();
        assert!(
            Watch::default()
                .tend(&f.s, "daemon", &later(600))
                .is_empty()
        );
        assert_eq!(p.lock().unwrap().calls, 0);
    }

    /// The setting has no maximum: more minutes than seconds can count mean
    /// the check is never due.
    #[test]
    fn minutes_past_the_clock_never_come_due() {
        let (p, srv) = provider("at-0", "");
        let f = fixture(&srv.url(), "at-0", "", 0);
        f.s.set_setting(hive_store::HUMAN_AGENT, SETTING, &i64::MAX.to_string())
            .unwrap();
        assert!(
            Watch::default()
                .tend(&f.s, "daemon", &later(600))
                .is_empty()
        );
        assert_eq!(p.lock().unwrap().calls, 0);
    }
}
