//! The one HTTP client every connector reads through: one place for the
//! sign-in header, the limits, the sentences an answer's status becomes, and
//! the redaction that keeps the secret out of everything Hive says.

use std::io::Read;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Result, anyhow, bail};
use base64::Engine;
use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD, URL_SAFE, URL_SAFE_NO_PAD};
use reqwest::header::{ACCEPT, AUTHORIZATION, CONTENT_TYPE, HeaderMap, HeaderValue};
use serde_json::Value;
use url::Url;

use crate::connector::Target;

pub(crate) const REDACTED: &str = "[redacted]";

const TIMEOUT: Duration = Duration::from_secs(30);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// The most Hive reads of one answer.
const BODY_LIMIT: u64 = 8 * 1024 * 1024;

/// Takes a tracker's secret out of any text: the secret itself, its base64
/// forms (alone and as the `user:secret` pair of a Basic sign-in), its
/// percent-encoded form, and the value of any Authorization header.
#[derive(Clone, Default)]
pub(crate) struct Redactor {
    needles: Vec<String>,
}

impl Redactor {
    pub(crate) fn of(t: &Target) -> Redactor {
        let mut needles = Vec::new();
        let secret = t.secret.as_str();
        if !secret.is_empty() {
            let pair = format!("{}:{}", t.auth_user, secret);
            needles.push(format!("Bearer {secret}"));
            needles.push(format!("Basic {}", STANDARD.encode(&pair)));
            for plain in [secret.to_string(), pair, format!(":{secret}")] {
                for engine in [STANDARD, STANDARD_NO_PAD, URL_SAFE, URL_SAFE_NO_PAD] {
                    needles.push(engine.encode(&plain));
                }
            }
            needles.push(seg(secret));
            needles.push(secret.to_string());
            // The longest first: a short form is often part of a long one.
            needles.sort_by(|a, b| b.len().cmp(&a.len()).then_with(|| a.cmp(b)));
            needles.dedup();
        }
        Redactor { needles }
    }

    pub(crate) fn clean(&self, text: &str) -> String {
        let mut out = text.to_string();
        for needle in &self.needles {
            if out.contains(needle.as_str()) {
                out = out.replace(needle.as_str(), REDACTED);
            }
        }
        without_authorization(&out)
    }

    /// The error as one sentence with the secret taken out.
    pub(crate) fn error(&self, e: anyhow::Error) -> anyhow::Error {
        anyhow!("{}", self.clean(&format!("{e:#}")))
    }
}

/// Whatever follows `Authorization:` or `Authorization=` up to the end of
/// that value is replaced: a header echoed back by a proxy never shows.
fn without_authorization(text: &str) -> String {
    const NAME: &str = "authorization";
    let lower = text.to_ascii_lowercase();
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    while let Some(found) = lower[at..].find(NAME) {
        let name_end = at + found + NAME.len();
        out.push_str(&text[at..name_end]);
        at = name_end;
        let rest = &text[at..];
        let after = rest.trim_start_matches(['"', '\'', ' ']);
        if !after.starts_with([':', '=']) {
            continue;
        }
        let sep_end = at + (rest.len() - after.len()) + 1;
        let value = &text[sep_end..];
        let lead = value.len() - value.trim_start_matches([' ', '"', '\'']).len();
        let body = &value[lead..];
        let len = body
            .find(['\n', '\r', '"', '\'', ',', ';', '}'])
            .unwrap_or(body.len());
        out.push_str(&text[at..sep_end + lead]);
        if !body[..len].trim().is_empty() && !body[..len].starts_with(REDACTED) {
            out.push_str(REDACTED);
        } else {
            out.push_str(&body[..len]);
        }
        at = sep_end + lead + len;
    }
    out.push_str(&text[at..]);
    out
}

/// What a 404 means for the call that got it.
#[derive(Clone, Copy)]
pub(crate) enum Missing<'a> {
    /// Every tracker of this kind has this address: a 404 means the address
    /// is not such a tracker's.
    Address,
    /// A thing and its name, as in ("repository", "acme/shop").
    Thing(&'a str, &'a str),
}

/// One answer, read whole (up to the limit).
pub(crate) struct Answer {
    pub(crate) status: u16,
    headers: HeaderMap,
    body: Vec<u8>,
}

impl Answer {
    pub(crate) fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .get(name)
            .and_then(|v| v.to_str().ok())
            .map(str::trim)
    }

    /// The body as JSON, when it is JSON.
    pub(crate) fn value(&self) -> Option<Value> {
        serde_json::from_slice(&self.body).ok()
    }

    pub(crate) fn ok(&self) -> bool {
        (200..300).contains(&self.status)
    }

    /// Whether the tracker itself says the thing is not there: a 404 (or a
    /// 410) in JSON, as all five answer. A "not found" page in HTML is some
    /// other server speaking, and says nothing about the thing asked for.
    pub(crate) fn gone(&self) -> bool {
        matches!(self.status, 404 | 410) && self.value().is_some()
    }

    /// What the tracker itself says is wrong, when it says so in one of the
    /// shapes the five trackers use.
    fn message(&self) -> Option<String> {
        let v = self.value()?;
        v["errorMessages"][0]
            .as_str()
            .or_else(|| v["message"].as_str())
            .or_else(|| v["error_description"].as_str())
            .or_else(|| v["error"].as_str())
            .map(str::to_string)
            .or_else(|| {
                let errors = v["errors"].as_object()?;
                let (field, said) = errors.iter().next()?;
                Some(format!("{field}: {}", said.as_str()?))
            })
            .or_else(|| {
                // GitLab: {"message": {"labels": ["is invalid"]}}
                let fields = v["message"].as_object()?;
                let (field, said) = fields.iter().next()?;
                Some(format!("{field} {}", said[0].as_str()?))
            })
    }
}

fn clip(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let mut cut: String = text.chars().take(max).collect();
    cut.push('…');
    cut
}

pub(crate) struct Http {
    client: reqwest::blocking::Client,
    /// The tracker's name in a sentence: "Jira", "GitHub".
    name: &'static str,
    /// The Target's address without a trailing slash.
    base: String,
    origin: Url,
    auth: Option<HeaderValue>,
    headers: Vec<(&'static str, &'static str)>,
    /// What a 401 means for this kind's sign-in: "the token is wrong or has expired".
    wrong_sign_in: String,
    /// What the owner gave Hive to sign in with: "token" or "sign-in".
    credential: &'static str,
    timeout: Duration,
    redactor: Redactor,
}

impl Http {
    pub(crate) fn new(
        t: &Target,
        name: &'static str,
        headers: &[(&'static str, &'static str)],
        wrong_sign_in: &str,
    ) -> Result<Http> {
        Http::with_timeout(t, name, headers, wrong_sign_in, TIMEOUT)
    }

    fn with_timeout(
        t: &Target,
        name: &'static str,
        headers: &[(&'static str, &'static str)],
        wrong_sign_in: &str,
        timeout: Duration,
    ) -> Result<Http> {
        let base = t.url.trim().trim_end_matches('/').to_string();
        let origin = match Url::parse(&base) {
            Ok(u) if matches!(u.scheme(), "http" | "https") && u.host_str().is_some() => u,
            _ => bail!(
                "\"{}\" is not a web address: it should look like https://tracker.example.com",
                t.url.trim()
            ),
        };
        if !origin.username().is_empty() || origin.password().is_some() {
            bail!(
                "The address carries a user name or a password: write the address alone and give the sign-in apart"
            );
        }
        let auth = match t.auth.as_str() {
            "" | "none" => None,
            "bearer" | "basic" => {
                if t.secret.is_empty() {
                    bail!(
                        "The sign-in has no secret: {name} cannot be read with a {} sign-in without one",
                        t.auth
                    );
                }
                let value = if t.auth == "bearer" {
                    format!("Bearer {}", t.secret)
                } else {
                    let pair = format!("{}:{}", t.auth_user, t.secret);
                    format!("Basic {}", STANDARD.encode(pair))
                };
                let mut value = HeaderValue::from_str(&value).map_err(|_| {
                    anyhow!(
                        "The sign-in's secret has a character that cannot be sent (a line break at its end?)"
                    )
                })?;
                value.set_sensitive(true);
                Some(value)
            }
            other => bail!("Hive knows no sign-in of the kind \"{other}\" (none, basic or bearer)"),
        };
        let client = reqwest::blocking::Client::builder()
            .user_agent(format!("hive-trackers/{}", env!("CARGO_PKG_VERSION")))
            .timeout(timeout)
            .connect_timeout(CONNECT_TIMEOUT.min(timeout))
            // A redirect to a sign-in page must be seen as one, and the
            // sign-in must never travel to wherever a redirect points.
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|e| anyhow!("Hive could not start its web client: {}", cause_of(&e)))?;
        Ok(Http {
            client,
            name,
            base,
            origin,
            auth,
            headers: headers.to_vec(),
            wrong_sign_in: wrong_sign_in.to_string(),
            credential: if t.auth == "bearer" || t.kind == "azure-devops" {
                "token"
            } else {
                "sign-in"
            },
            timeout,
            redactor: Redactor::of(t),
        })
    }

    /// The Target's address, no trailing slash.
    pub(crate) fn base(&self) -> &str {
        &self.base
    }

    /// The address as a person reads it: no scheme.
    pub(crate) fn place(&self) -> String {
        let path = self.origin.path().trim_end_matches('/');
        format!("{}{path}", host_of(&self.origin))
    }

    pub(crate) fn signed_in(&self) -> bool {
        self.auth.is_some()
    }

    pub(crate) fn get(&self, url: &str) -> Result<Answer> {
        self.send(reqwest::Method::GET, url, None)
    }

    pub(crate) fn post(&self, url: &str, body: &Value) -> Result<Answer> {
        self.send(reqwest::Method::POST, url, Some(body))
    }

    fn send(&self, method: reqwest::Method, url: &str, body: Option<&Value>) -> Result<Answer> {
        let parsed = Url::parse(url)
            .map_err(|_| anyhow!("Hive cannot ask {}: its address is not one", self.name))?;
        if !same_origin(&parsed, &self.origin) {
            bail!(
                "{} pointed Hive at another site ({}://{}); Hive asks only {}://{}",
                self.name,
                parsed.scheme(),
                host_of(&parsed),
                self.origin.scheme(),
                host_of(&self.origin)
            );
        }
        let host = host_of(&parsed);
        let mut req = self.client.request(method, parsed);
        if !self
            .headers
            .iter()
            .any(|(k, _)| k.eq_ignore_ascii_case("accept"))
        {
            req = req.header(ACCEPT, "application/json");
        }
        for (k, v) in &self.headers {
            req = req.header(*k, *v);
        }
        if let Some(auth) = &self.auth {
            req = req.header(AUTHORIZATION, auth.clone());
        }
        if let Some(body) = body {
            req = req
                .header(CONTENT_TYPE, "application/json")
                .body(serde_json::to_vec(body)?);
        }
        let resp = req.send().map_err(|e| self.unreached(&e, &host))?;
        let status = resp.status().as_u16();
        let headers = resp.headers().clone();
        let mut bytes = Vec::new();
        resp.take(BODY_LIMIT + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| {
                let timed_out = e.kind() == std::io::ErrorKind::TimedOut
                    || e.get_ref()
                        .and_then(|inner| inner.downcast_ref::<reqwest::Error>())
                        .is_some_and(reqwest::Error::is_timeout);
                if timed_out {
                    self.slow(&host)
                } else {
                    anyhow!("{host} broke off in the middle of its answer: {e}")
                }
            })?;
        if bytes.len() as u64 > BODY_LIMIT {
            bail!("{host} sent more than 8 MB in one answer; Hive stops reading there");
        }
        Ok(Answer {
            status,
            headers,
            body: bytes,
        })
    }

    fn slow(&self, host: &str) -> anyhow::Error {
        let secs = self.timeout.as_secs();
        let unit = if secs == 1 { "second" } else { "seconds" };
        anyhow!("{host} did not answer within {secs} {unit}")
    }

    fn unreached(&self, e: &reqwest::Error, host: &str) -> anyhow::Error {
        if e.is_timeout() && !e.is_connect() {
            return self.slow(host);
        }
        if e.is_timeout() {
            let secs = CONNECT_TIMEOUT.min(self.timeout).as_secs();
            return anyhow!("Could not reach {host}: no connection within {secs} seconds");
        }
        if e.is_connect() {
            return anyhow!("Could not reach {host}: {}", cause_of(e));
        }
        anyhow!("Could not read from {host}: {}", cause_of(e))
    }

    /// What the tracker itself says is wrong, on one line. The secret is
    /// taken out before the line is shortened, so no cut-off half of it stays.
    pub(crate) fn said(&self, a: &Answer) -> Option<String> {
        let line = crate::connector::one_line(&self.redactor.clean(&a.message()?));
        if line.is_empty() {
            return None;
        }
        Some(clip(&line, 300))
    }

    /// The answer's JSON when the tracker answered with success; the sentence
    /// for its status otherwise.
    pub(crate) fn json(&self, a: &Answer, missing: Missing<'_>) -> Result<Value> {
        if !a.ok() {
            return Err(self.failure(a, missing));
        }
        match a.value() {
            Some(v) => Ok(v),
            // Azure DevOps answers 203 with its sign-in page in HTML.
            None if a.status == 203 => Err(self.sign_in_page()),
            None => Err(self.stranger()),
        }
    }

    /// The sentence for an answer that is not a success.
    pub(crate) fn failure(&self, a: &Answer, missing: Missing<'_>) -> anyhow::Error {
        let name = self.name;
        let status = a.status;
        let what = match missing {
            Missing::Thing(thing, scope) => format!("{thing} {scope}"),
            Missing::Address => "this tracker".to_string(),
        };
        match status {
            // Hive follows no redirect. A permanent one says the thing
            // lives elsewhere now (a renamed repository, http:// where the
            // server wants https://); any other is the way to a sign-in page.
            301 | 308 => anyhow!(
                "{name} answered {status}: {what} has moved (it was renamed, or the address changed, such as http:// to https://); check the address and the name"
            ),
            300..=399 => self.sign_in_page(),
            401 if self.signed_in() => anyhow!("{name} answered 401: {}", self.wrong_sign_in),
            401 => anyhow!(
                "{name} answered 401: it wants a sign-in, and Hive has none for this tracker"
            ),
            403 | 429 if limited(a) => anyhow!("{}", self.limit(a)),
            403 => {
                let said = self
                    .said(a)
                    .map(|m| format!(" ({name} says: {m})"))
                    .unwrap_or_default();
                if self.signed_in() {
                    anyhow!(
                        "{name} answered 403: this {} has no permission to read {what}{said}",
                        self.credential
                    )
                } else {
                    anyhow!(
                        "{name} answered 403: {what} is not open to everyone, and Hive has no sign-in for this tracker{said}"
                    )
                }
            }
            // "Not found" from something that is no tracker: a web server's
            // own page, a proxy.
            404 | 410 if a.value().is_none() => self.stranger(),
            404 | 410 => match missing {
                Missing::Thing(thing, scope) => self.absent(thing, scope),
                Missing::Address => self.stranger(),
            },
            500..=599 => anyhow!(
                "{name} answered {status}: it has trouble of its own right now; try again later"
            ),
            _ => match self.said(a) {
                Some(m) => anyhow!("{name} answered {status}: {m}"),
                None => anyhow!("{name} answered {status}"),
            },
        }
    }

    /// "<Name> has no <thing> <scope>, or this sign-in cannot see it".
    pub(crate) fn absent(&self, thing: &str, scope: &str) -> anyhow::Error {
        let name = self.name;
        if self.signed_in() {
            anyhow!(
                "{name} has no {thing} {scope}, or this {} cannot see it",
                self.credential
            )
        } else {
            anyhow!(
                "{name} has no {thing} {scope}, or it is not public and Hive has no sign-in for this tracker"
            )
        }
    }

    /// "<address> did not answer like <Name> (is the address right?)".
    pub(crate) fn stranger(&self) -> anyhow::Error {
        anyhow!(
            "{} did not answer like {} (is the address right?)",
            self.base,
            self.name
        )
    }

    pub(crate) fn sign_in_page(&self) -> anyhow::Error {
        anyhow!(
            "{} sent Hive to a sign-in page: the token is wrong or has expired, or these issues are not public",
            self.name
        )
    }

    /// The end of a probe's sentence: who reads.
    pub(crate) fn reader(&self, who: Option<&str>) -> String {
        match who.map(str::trim).filter(|w| !w.is_empty()) {
            Some(name) => format!(", signed in as {name}."),
            None if self.signed_in() => ", signed in.".to_string(),
            None => ", read without a sign-in.".to_string(),
        }
    }

    /// "GitHub's request limit is used up; it resets at 14:05 UTC".
    fn limit(&self, a: &Answer) -> String {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let number = |name: &str| a.header(name).and_then(|v| v.parse::<u64>().ok());
        let at = number("retry-after")
            .map(|wait| now + wait)
            .or_else(|| number("x-ratelimit-reset"))
            .or_else(|| number("ratelimit-reset"));
        let whose = if self.name.ends_with('s') {
            format!("{}'", self.name)
        } else {
            format!("{}'s", self.name)
        };
        match at {
            Some(at) => format!(
                "{whose} request limit is used up; it resets at {}",
                clock(at)
            ),
            None => format!("{whose} request limit is used up; try again later"),
        }
    }
}

/// Whether a 403 or a 429 is the tracker's request limit.
fn limited(a: &Answer) -> bool {
    a.status == 429
        || a.header("retry-after").is_some()
        || a.header("x-ratelimit-remaining") == Some("0")
        || a.header("ratelimit-remaining") == Some("0")
}

/// Seconds since 1970 as "HH:MM UTC".
fn clock(epoch: u64) -> String {
    let day = epoch % 86_400;
    format!("{:02}:{:02} UTC", day / 3600, (day % 3600) / 60)
}

fn same_origin(a: &Url, b: &Url) -> bool {
    a.scheme() == b.scheme()
        && a.host_str() == b.host_str()
        && a.port_or_known_default() == b.port_or_known_default()
}

/// The host as a person writes it, with the port when it is not the usual one.
pub(crate) fn host_of(u: &Url) -> String {
    let host = u.host_str().unwrap_or("the address");
    match u.port() {
        Some(port) => format!("{host}:{port}"),
        None => host.to_string(),
    }
}

/// The innermost cause of a reqwest error: "Connection refused (os error 61)"
/// says more than the layers around it, and none of it repeats the address.
fn cause_of(e: &reqwest::Error) -> String {
    let mut last: Option<String> = None;
    let mut cause: Option<&dyn std::error::Error> = std::error::Error::source(e);
    while let Some(c) = cause {
        last = Some(c.to_string());
        cause = c.source();
    }
    last.unwrap_or_else(|| "the connection failed".to_string())
}

/// One path segment, percent-encoded: `gitlab-org/gitlab-runner` becomes
/// `gitlab-org%2Fgitlab-runner`.
pub(crate) fn seg(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// A query string: names as written (`$top` stays `$top`), values encoded.
pub(crate) fn query(pairs: &[(&str, &str)]) -> String {
    pairs
        .iter()
        .map(|(k, v)| format!("{k}={}", seg(v)))
        .collect::<Vec<_>>()
        .join("&")
}

#[cfg(test)]
pub(crate) mod testing {
    use std::sync::{Arc, Mutex};

    use hive_testutil::httptest::Request;

    use crate::connector::Target;

    pub(crate) const SECRET: &str = "s3cr3t-token-value";

    /// One query value, decoded.
    pub(crate) fn param(req: &Request, name: &str) -> Option<String> {
        url::form_urlencoded::parse(req.query().as_bytes())
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.into_owned())
    }

    /// The requests a fake tracker received, in order.
    #[derive(Clone, Default)]
    pub(crate) struct Seen(Arc<Mutex<Vec<Request>>>);

    impl Seen {
        pub(crate) fn note(&self, req: &Request) {
            self.0.lock().expect("seen").push(req.clone());
        }

        pub(crate) fn all(&self) -> Vec<Request> {
            self.0.lock().expect("seen").clone()
        }

        /// "GET /path" of every request, in order.
        pub(crate) fn calls(&self) -> Vec<String> {
            self.all()
                .iter()
                .map(|r| format!("{} {}", r.method, r.path()))
                .collect()
        }

        pub(crate) fn paths(&self) -> Vec<String> {
            self.all().iter().map(|r| r.path().to_string()).collect()
        }
    }

    pub(crate) fn target(kind: &str, url: &str, scope: &str) -> Target {
        Target {
            kind: kind.into(),
            url: url.into(),
            scope: scope.into(),
            ..Target::default()
        }
    }

    pub(crate) fn bearer(mut t: Target) -> Target {
        t.auth = "bearer".into();
        t.secret = SECRET.into();
        t
    }

    pub(crate) fn basic(mut t: Target, user: &str) -> Target {
        t.auth = "basic".into();
        t.auth_user = user.into();
        t.secret = SECRET.into();
        t
    }

    /// Fails when `text` shows the secret in any form a sign-in travels in.
    pub(crate) fn assert_no_secret(text: &str, t: &Target) {
        use base64::Engine;
        use base64::engine::general_purpose::STANDARD;
        let pair = format!("{}:{}", t.auth_user, t.secret);
        for form in [
            t.secret.clone(),
            STANDARD.encode(&t.secret),
            STANDARD.encode(&pair),
        ] {
            assert!(!text.contains(&form), "the secret shows in: {text}");
        }
    }
}

#[cfg(test)]
mod tests {
    use std::net::TcpListener;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use hive_testutil::httptest::{Response, Server};
    use serde_json::json;

    use super::testing::*;
    use super::*;

    fn http(t: &Target) -> Http {
        Http::new(t, "GitHub", &[], "the token is wrong or has expired").expect("client")
    }

    fn thing() -> Missing<'static> {
        Missing::Thing("repository", "acme/shop")
    }

    #[test]
    fn the_secret_and_its_forms_are_taken_out_of_any_text() {
        let t = basic(
            target("jira-cloud", "https://acme.atlassian.net", ""),
            "dana@acme.example",
        );
        let r = Redactor::of(&t);
        let pair = STANDARD.encode(format!("dana@acme.example:{SECRET}"));
        let alone = STANDARD.encode(SECRET);
        let text = format!(
            "sent Authorization: Basic {pair} then {SECRET} and {alone} and Bearer {SECRET}, ok"
        );
        let clean = r.clean(&text);
        assert_no_secret(&clean, &t);
        assert!(!clean.contains(&alone), "{clean}");
        assert!(!clean.contains("Basic "), "{clean}");
        assert!(clean.contains("Authorization: [redacted]"), "{clean}");
        assert!(clean.ends_with(", ok"), "{clean}");
        // A header some proxy echoes with a value Hive never sent is hidden too.
        let other =
            r.clean("upstream said {\"authorization\": \"Bearer other-value\"} and stopped");
        assert!(!other.contains("other-value"), "{other}");
        assert!(other.ends_with("and stopped"), "{other}");
        // Nothing to hide, nothing changed.
        let plain = Redactor::of(&target("github", "https://api.github.com", "a/b"));
        assert_eq!(plain.clean("GitHub answered 404"), "GitHub answered 404");
        let e = r.error(anyhow!("inner {SECRET}").context("outer"));
        assert_eq!(e.to_string(), "outer: inner [redacted]");
    }

    #[test]
    fn each_sign_in_sends_its_own_header_and_none_sends_nothing() {
        let seen = Seen::default();
        let s = seen.clone();
        let srv = Server::new(move |req| {
            s.note(req);
            Response::json(200, &json!({"ok": true}))
        });
        let none = target("github", &srv.url(), "acme/shop");
        http(&none).get(&format!("{}/x", srv.url())).expect("none");
        http(&bearer(none.clone()))
            .get(&format!("{}/x", srv.url()))
            .expect("bearer");
        http(&basic(none.clone(), "dana"))
            .get(&format!("{}/x", srv.url()))
            .expect("basic");
        http(&basic(none.clone(), ""))
            .post(&format!("{}/x", srv.url()), &json!({"q": 1}))
            .expect("basic, no user");
        let all = seen.all();
        assert_eq!(all[0].header("authorization"), None);
        assert_eq!(
            all[1].header("authorization"),
            Some(format!("Bearer {SECRET}").as_str())
        );
        assert_eq!(
            all[2].header("authorization"),
            Some(format!("Basic {}", STANDARD.encode(format!("dana:{SECRET}"))).as_str())
        );
        assert_eq!(
            all[3].header("authorization"),
            Some(format!("Basic {}", STANDARD.encode(format!(":{SECRET}"))).as_str())
        );
        assert_eq!(all[3].method, "POST");
        assert_eq!(all[3].header("content-type"), Some("application/json"));
        assert_eq!(all[3].json().expect("body"), json!({"q": 1}));
        let agent = all[0].header("user-agent").expect("user agent");
        assert_eq!(
            agent,
            format!("hive-trackers/{}", env!("CARGO_PKG_VERSION"))
        );
        assert_eq!(all[0].header("accept"), Some("application/json"));
    }

    #[test]
    fn a_sign_in_without_a_secret_or_of_an_unknown_kind_is_refused() {
        let mut t = target("github", "https://api.github.com", "acme/shop");
        t.auth = "bearer".into();
        let e = Http::new(&t, "GitHub", &[], "x").err().expect("refused");
        assert!(e.to_string().contains("has no secret"), "{e}");
        t.auth = "oauth".into();
        t.secret = SECRET.into();
        let e = Http::new(&t, "GitHub", &[], "x").err().expect("refused");
        assert!(e.to_string().contains("\"oauth\""), "{e}");
        assert_no_secret(&e.to_string(), &t);
        t.auth = "bearer".into();
        t.secret = format!("{SECRET}\n");
        let e = Http::new(&t, "GitHub", &[], "x").err().expect("refused");
        assert!(e.to_string().contains("cannot be sent"), "{e}");
        assert!(!e.to_string().contains(SECRET), "{e}");
        let bad = target("github", "api.github.com", "acme/shop");
        let e = Http::new(&bad, "GitHub", &[], "x").err().expect("refused");
        assert!(e.to_string().contains("is not a web address"), "{e}");
        let with_user = target("github", "https://dana:pw@ghe.example/api/v3", "a/b");
        let e = Http::new(&with_user, "GitHub", &[], "x")
            .err()
            .expect("refused");
        assert!(!e.to_string().contains("pw"), "{e}");
    }

    #[test]
    fn a_redirect_is_never_followed_and_says_a_sign_in_page_or_a_move() {
        let hits = Arc::new(AtomicUsize::new(0));
        let h = hits.clone();
        let srv = Server::new(move |req| {
            h.fetch_add(1, Ordering::SeqCst);
            match req.path() {
                "/private" => Response::new(302).header(
                    "Location",
                    "https://login.example.invalid/_signin?reply_to=x",
                ),
                "/renamed" => Response::new(301).header("Location", "/repositories/17"),
                _ => Response::json(200, &json!({"followed": true})),
            }
        });
        let t = bearer(target("github", &srv.url(), "acme/shop"));
        let c = http(&t);
        let a = c.get(&format!("{}/private", srv.url())).expect("answer");
        assert_eq!(a.status, 302);
        let e = c.json(&a, thing()).expect_err("an error").to_string();
        assert_eq!(
            e,
            "GitHub sent Hive to a sign-in page: the token is wrong or has expired, or these issues are not public"
        );
        // A permanent move is said as one, and is not followed either.
        let a = c.get(&format!("{}/renamed", srv.url())).expect("answer");
        assert_eq!(a.status, 301);
        let moved = c.json(&a, thing()).expect_err("an error").to_string();
        assert_eq!(
            moved,
            "GitHub answered 301: repository acme/shop has moved (it was renamed, or the address changed, such as http:// to https://); check the address and the name"
        );
        assert_eq!(hits.load(Ordering::SeqCst), 2, "no redirect was followed");
    }

    #[test]
    fn the_sign_in_goes_to_the_trackers_own_site_only() {
        let hits = Arc::new(AtomicUsize::new(0));
        let h = hits.clone();
        let other = Server::new(move |_| {
            h.fetch_add(1, Ordering::SeqCst);
            Response::json(200, &json!({}))
        });
        let home = Server::new(|_| Response::json(200, &json!({})));
        let c = http(&bearer(target("github", &home.url(), "acme/shop")));
        c.get(&format!("{}/next", home.url()))
            .expect("its own site");
        let e = c
            .get(&format!("{}/next", other.url()))
            .err()
            .expect("refused");
        assert!(
            e.to_string().contains("pointed Hive at another site"),
            "{e}"
        );
        assert_eq!(hits.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn statuses_become_sentences() {
        let srv = Server::new(|req| match req.path() {
            "/401" => Response::json(401, &json!({"message": "Bad credentials"})),
            "/403" => Response::json(403, &json!({"message": "Resource not accessible"})),
            "/404" => Response::json(404, &json!({"message": "Not Found"})),
            "/limit" => Response::json(403, &json!({"message": "API rate limit exceeded"}))
                .header("x-ratelimit-remaining", "0")
                .header("x-ratelimit-reset", "1796450700"),
            "/429" => Response::json(429, &json!({"message": "slow down"})),
            "/500" => Response::text(503, "<html>down</html>"),
            "/400" => Response::json(
                400,
                &json!({"errorMessages": ["The value 'x' does\nnot exist."]}),
            ),
            "/html" => Response::text(200, "<html>Welcome to nginx</html>"),
            "/203" => Response::text(203, "<html>Sign in to your account</html>"),
            _ => Response::json(200, &json!({"ok": true})),
        });
        let t = bearer(target("github", &srv.url(), "acme/shop"));
        let c = http(&t);
        let say = |path: &str, missing: Missing<'_>| -> String {
            let a = c.get(&format!("{}{path}", srv.url())).expect("answer");
            c.json(&a, missing).expect_err("an error").to_string()
        };
        assert_eq!(
            say("/401", thing()),
            "GitHub answered 401: the token is wrong or has expired"
        );
        assert_eq!(
            say("/403", thing()),
            "GitHub answered 403: this token has no permission to read repository acme/shop (GitHub says: Resource not accessible)"
        );
        assert_eq!(
            say("/404", thing()),
            "GitHub has no repository acme/shop, or this token cannot see it"
        );
        assert_eq!(
            say("/404", Missing::Address),
            format!(
                "{} did not answer like GitHub (is the address right?)",
                srv.url()
            )
        );
        assert_eq!(
            say("/limit", thing()),
            "GitHub's request limit is used up; it resets at 06:05 UTC"
        );
        assert_eq!(
            say("/429", thing()),
            "GitHub's request limit is used up; try again later"
        );
        assert_eq!(
            say("/500", thing()),
            "GitHub answered 503: it has trouble of its own right now; try again later"
        );
        assert_eq!(
            say("/400", thing()),
            "GitHub answered 400: The value 'x' does not exist."
        );
        assert_eq!(
            say("/html", thing()),
            format!(
                "{} did not answer like GitHub (is the address right?)",
                srv.url()
            )
        );
        assert!(say("/203", thing()).starts_with("GitHub sent Hive to a sign-in page"));
        let anonymous = http(&target("github", &srv.url(), "acme/shop"));
        let a = anonymous
            .get(&format!("{}/404", srv.url()))
            .expect("answer");
        let e = anonymous
            .json(&a, thing())
            .expect_err("an error")
            .to_string();
        assert!(
            e.starts_with("GitHub has no repository acme/shop, or it is not public"),
            "{e}"
        );
        let a = anonymous
            .get(&format!("{}/401", srv.url()))
            .expect("answer");
        let e = anonymous
            .json(&a, thing())
            .expect_err("an error")
            .to_string();
        assert!(e.contains("Hive has none for this tracker"), "{e}");
    }

    #[test]
    fn a_tracker_that_does_not_answer_is_named_with_the_time_waited() {
        let srv = Server::new(|_| {
            std::thread::sleep(Duration::from_millis(2500));
            Response::json(200, &json!({}))
        });
        let t = bearer(target("github", &srv.url(), "acme/shop"));
        let c = Http::with_timeout(&t, "GitHub", &[], "x", Duration::from_secs(1)).expect("client");
        let e = c
            .get(&format!("{}/slow", srv.url()))
            .err()
            .expect("timeout");
        let host = srv.url().replace("http://", "");
        assert_eq!(
            e.to_string(),
            format!("{host} did not answer within 1 second")
        );
    }

    #[test]
    fn a_host_that_cannot_be_reached_is_named_with_the_cause() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = listener.local_addr().expect("addr").port();
        drop(listener);
        let url = format!("http://127.0.0.1:{port}");
        let t = bearer(target("github", &url, "acme/shop"));
        let e = http(&t).get(&format!("{url}/x")).err().expect("refused");
        let text = e.to_string();
        assert!(
            text.starts_with(&format!("Could not reach 127.0.0.1:{port}: ")),
            "{text}"
        );
        assert_no_secret(&text, &t);
    }

    #[test]
    fn an_answer_over_eight_megabytes_is_not_read_whole() {
        let srv = Server::new(|_| Response::text(200, "x".repeat(BODY_LIMIT as usize + 4096)));
        let c = http(&target("github", &srv.url(), "acme/shop"));
        let e = c.get(&format!("{}/big", srv.url())).err().expect("too big");
        assert!(e.to_string().contains("more than 8 MB"), "{e}");
    }

    #[test]
    fn segments_and_queries_are_encoded() {
        assert_eq!(
            seg("gitlab-org/gitlab-runner"),
            "gitlab-org%2Fgitlab-runner"
        );
        assert_eq!(seg("Web Shop ä"), "Web%20Shop%20%C3%A4");
        assert_eq!(
            query(&[("$top", "5"), ("jql", "a = \"b\" AND c+d")]),
            "$top=5&jql=a%20%3D%20%22b%22%20AND%20c%2Bd"
        );
        assert_eq!(clock(1_796_450_700), "06:05 UTC");
        assert_eq!(clock(86_399), "23:59 UTC");
        let c = http(&target("jira-dc", "https://issues.apache.org/jira/", ""));
        assert_eq!(c.base(), "https://issues.apache.org/jira");
        assert_eq!(c.place(), "issues.apache.org/jira");
    }
}
