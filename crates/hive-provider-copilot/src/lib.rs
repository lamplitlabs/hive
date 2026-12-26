//! Hive: GitHub Copilot model provider.

use anyhow::{Result, anyhow};
use chrono::{DateTime, Duration as ChronoDuration, TimeZone, Utc};
use hive_provider::decision::{self, Decider, Decision, DecisionModel, DecisionRequest, Dialect};
use hive_provider::responses;
use hive_provider::sse::{StreamMode, stream_chat_completion, stream_mode_after};
use hive_provider::{
    BodyReadError, CancelToken, CatalogModel, DEVICE_COMPLETE, DEVICE_DENIED, DEVICE_EXPIRED,
    DEVICE_PENDING, DEVICE_SLOW_DOWN, DeviceFlow, DeviceLogin, ERROR_BODY_LIMIT_BYTES,
    ImageContent, Login, LoginExporter, Logouter, Message, Model, Options, Provider, ProviderError,
    Request, Response, Role, TokenLogin, Usage, default_http_client, err_not_logged_in,
    is_not_logged_in, is_retryable, private_provider_path, provider_error, provider_max_body_bytes,
    provider_retry_after_cap, read_body_capped, read_body_up_to, read_private_json,
    redact as provider_redact, register as register_provider, remember_secret, retry_after_hint,
    retry_wait, squeeze, write_private_json,
};
use rand::RngExt;
use regex::Regex;
use reqwest::blocking::Client;
use reqwest::header::{ACCEPT, AUTHORIZATION, CONTENT_TYPE, HeaderMap, HeaderName, HeaderValue};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs;
use std::path::PathBuf;
use std::sync::{LazyLock, Mutex, Once, RwLock};
use std::thread;
use std::time::Duration;

#[cfg(test)]
static TEST_TEMP_DIRS: std::sync::OnceLock<std::sync::Mutex<Vec<tempfile::TempDir>>> =
    std::sync::OnceLock::new();

#[cfg(test)]
fn temp_path() -> PathBuf {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().to_path_buf();
    TEST_TEMP_DIRS
        .get_or_init(|| std::sync::Mutex::new(Vec::new()))
        .lock()
        .unwrap()
        .push(dir);
    path
}

const NAME: &str = "copilot";
const LABEL: &str = "GitHub Copilot";

const CLIENT_ID: &str = "Iv1.b507a08c87ecfe98";
const EDITOR_VERSION: &str = "vscode/1.99.0";
const EDITOR_PLUGIN_VERSION: &str = "copilot-chat/0.26.7";
const USER_AGENT: &str = "GitHubCopilotChat/0.26.7";
const INTEGRATION_ID: &str = "vscode-chat";
const INTENT_CONVERSATION: &str = "conversation-panel";
const HEADER_COPILOT_INTEGRATION_ID: &str = "Copilot-Integration-Id";
const HEADER_OPENAI_INTENT: &str = "Openai-Intent";
const HEADER_X_REQUEST_ID: &str = "X-Request-Id";

const STATUS_CACHE_TTL: ChronoDuration = ChronoDuration::minutes(10);
const MODELS_CACHE_TTL: ChronoDuration = ChronoDuration::minutes(10);
const TOKEN_SKEW: ChronoDuration = ChronoDuration::seconds(60);

/// The error code Copilot answers a call with when the model is served on
/// the other chat API (`model "gpt-6.3-astra" is not accessible via the
/// /chat/completions endpoint`, `model kimi-k3 does not support Responses
/// API.`).
const UNSUPPORTED_API: &str = "unsupported_api_for_model";

/// The most questions one decision request carries on Copilot; more go
/// out as several requests over the same context.
const MAX_DECISION_QUESTIONS: usize = 32;

/// The chat API a model is served on.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum ChatApi {
    /// `POST /chat/completions`: Anthropic's, Google's and the older
    /// models.
    #[default]
    Completions,
    /// `POST /responses`: the newer OpenAI models, and xAI's and
    /// Microsoft's coding models, which Copilot serves nowhere else.
    Responses,
}

impl ChatApi {
    fn path(self) -> &'static str {
        match self {
            ChatApi::Completions => "/chat/completions",
            ChatApi::Responses => "/responses",
        }
    }

    fn other(self) -> ChatApi {
        match self {
            ChatApi::Completions => ChatApi::Responses,
            ChatApi::Responses => ChatApi::Completions,
        }
    }

    /// The API of a model whose list entry names `endpoints`: chat
    /// completions wherever it is offered (a list that names no endpoint
    /// is an older one, from before the split), else Responses.
    fn of_endpoints(endpoints: &[String]) -> Option<ChatApi> {
        if endpoints.is_empty() || endpoints.iter().any(|e| e == ChatApi::Completions.path()) {
            Some(ChatApi::Completions)
        } else if endpoints.iter().any(|e| e == ChatApi::Responses.path()) {
            Some(ChatApi::Responses)
        } else {
            None
        }
    }
}

/// One chat request ready to send: the API it goes to and its JSON body.
struct ChatCall {
    api: ChatApi,
    body: Vec<u8>,
}

/// How a call streams: the mode in force and where the text goes.
type Streaming<'a> = (StreamMode, &'a mut dyn FnMut(&str));

static GITHUB_BASE: LazyLock<RwLock<String>> =
    LazyLock::new(|| RwLock::new("https://api.github.com".to_string()));
static OAUTH_BASE: LazyLock<RwLock<String>> =
    LazyLock::new(|| RwLock::new("https://github.com".to_string()));
static API_BASE: LazyLock<RwLock<String>> =
    LazyLock::new(|| RwLock::new("https://api.githubcopilot.com".to_string()));
static CHAT_RETRY_BACKOFFS: LazyLock<RwLock<Vec<Duration>>> = LazyLock::new(|| {
    RwLock::new(vec![
        Duration::from_secs(1),
        Duration::from_secs(3),
        Duration::from_secs(9),
        Duration::from_secs(27),
    ])
});

static TOKEN_PATTERNS: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    vec![
        Regex::new(r"gh[opusr]_[A-Za-z0-9]{20,}").expect("valid GitHub token regex"),
        Regex::new(r"github_pat_[A-Za-z0-9_]{20,}").expect("valid GitHub PAT regex"),
        Regex::new(r"Bearer [A-Za-z0-9._-]{16,}").expect("valid bearer token regex"),
        Regex::new(r"[A-Za-z0-9_-]{16,}\.[A-Za-z0-9_-]{16,}\.[A-Za-z0-9_-]{16,}")
            .expect("valid JWT regex"),
        Regex::new(r"tid=[A-Za-z0-9]+(?:;[A-Za-z0-9_=:.+-]+)*").expect("valid tid regex"),
    ]
});
static LEGACY_TOKEN_PATTERN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[A-Fa-f0-9]{40}$").expect("valid legacy token regex"));
static KNOWN_SECRETS: LazyLock<Mutex<Vec<String>>> = LazyLock::new(|| Mutex::new(Vec::new()));

/// Register adds the Copilot provider to the global registry once.
pub fn register() {
    static REGISTER_ONCE: Once = Once::new();
    REGISTER_ONCE.call_once(|| {
        register_provider(NAME, LABEL, |options| Ok(Box::new(Copilot::new(options)?)));
    });
}

pub struct Copilot {
    home: String,
    http: Client,
    options: Options,
    max_body_bytes: usize,
    retry_after_cap: Duration,
    inner: Mutex<Inner>,
}

#[derive(Debug, Default)]
struct Inner {
    github_token: String,
    copilot_token: String,
    copilot_base: String,
    copilot_expires: Option<DateTime<Utc>>,
    copilot_plan: String,
    user_token: String,
    user_name: String,
    user_at: Option<DateTime<Utc>>,
    models: Vec<Model>,
    /// Everything the last model list held, picked or not, with why not.
    catalog: Vec<CatalogModel>,
    models_at: Option<DateTime<Utc>>,
    logged_out: bool,
    denied_token: String,
    denied_msg: String,
    denied_at: Option<DateTime<Utc>>,
    /// Steps down as the API complains about streamed calls.
    stream_mode: StreamMode,
    /// The effort a model took in place of the one asked for, by
    /// `model\nasked`, once the API refused the asked one.
    reasoning: BTreeMap<String, String>,
    /// The chat API each model is served on, as the model list names it.
    apis: BTreeMap<String, ChatApi>,
    /// The chat API a model turned out to be served on when Copilot
    /// refused the other one for it; wins over the list, which can lag
    /// behind a new model.
    learned_apis: BTreeMap<String, ChatApi>,
    /// The models that refused a temperature.
    no_temperature: BTreeSet<String>,
    /// The decision models of the last model list, with their dialect.
    decisions: Vec<(DecisionModel, Dialect)>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
struct StoredLogin {
    #[serde(rename = "github_token")]
    github_token: String,
    #[serde(rename = "user")]
    user: String,
    #[serde(rename = "source")]
    source: String,
    #[serde(rename = "saved_at")]
    saved_at: String,
}

#[derive(Clone, Debug, Default)]
struct TokenSource {
    token: String,
    source: String,
}

impl Copilot {
    fn new(mut options: Options) -> Result<Self> {
        let http = match options.http.take() {
            Some(http) => http,
            None => default_http_client()?,
        };
        let home = hive_provider::resolve_provider_home(&options)?;
        let max_body_bytes = provider_max_body_bytes(&options.settings);
        let retry_after_cap = provider_retry_after_cap(&options.settings);
        Ok(Self {
            home,
            http,
            options,
            max_body_bytes,
            retry_after_cap,
            inner: Mutex::new(Inner::default()),
        })
    }

    fn begin_device_login_impl(&self, cancel: &CancelToken) -> Result<DeviceFlow> {
        cancel.check()?;
        let form = format!("client_id={CLIENT_ID}&scope=read:user");
        let out: DeviceCodeResponse = self.do_json(
            cancel,
            "POST",
            &format!("{}/login/device/code", oauth_base()),
            Some(form.into_bytes()),
            &[
                ("Accept", "application/json"),
                ("Content-Type", "application/x-www-form-urlencoded"),
            ],
        )?;
        if !out.error.is_empty() {
            return Err(provider_error_new(0, &out.error, &out.error_description, false).into());
        }
        Ok(DeviceFlow {
            device_code: out.device_code,
            user_code: out.user_code,
            verification_uri: out.verification_uri,
            interval: out.interval,
            expires_in: out.expires_in,
        })
    }

    fn poll_device_login_impl(
        &self,
        cancel: &CancelToken,
        device_code: &str,
    ) -> Result<(String, Login)> {
        cancel.check()?;
        let form = format!(
            "client_id={CLIENT_ID}&device_code={device_code}&grant_type=urn:ietf:params:oauth:grant-type:device_code"
        );
        let out: AccessTokenResponse = self.do_json(
            cancel,
            "POST",
            &format!("{}/login/oauth/access_token", oauth_base()),
            Some(form.into_bytes()),
            &[
                ("Accept", "application/json"),
                ("Content-Type", "application/x-www-form-urlencoded"),
            ],
        )?;
        match out.error.as_str() {
            "" => {}
            "authorization_pending" => return Ok((DEVICE_PENDING.to_string(), Login::default())),
            "slow_down" => return Ok((DEVICE_SLOW_DOWN.to_string(), Login::default())),
            "expired_token" => return Ok((DEVICE_EXPIRED.to_string(), Login::default())),
            "access_denied" => return Ok((DEVICE_DENIED.to_string(), Login::default())),
            _ => {
                return Err(
                    provider_error_new(0, &out.error, &out.error_description, false).into(),
                );
            }
        }
        if out.access_token.trim().is_empty() {
            return Err(provider_error_new(
                0,
                "device_login",
                "GitHub did not return an access token",
                false,
            )
            .into());
        }
        let user = self.github_user(cancel, &out.access_token)?;
        self.session_token(cancel, &out.access_token, true)?;
        self.write_stored(&StoredLogin {
            github_token: out.access_token,
            user: user.clone(),
            source: "device login".to_string(),
            saved_at: Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
        })?;
        Ok((
            DEVICE_COMPLETE.to_string(),
            Login {
                logged_in: true,
                user,
                source: "device login".to_string(),
                ..Login::default()
            },
        ))
    }

    fn login_with_token_impl(&self, cancel: &CancelToken, token: &str) -> Result<Login> {
        cancel.check()?;
        let token = token.trim();
        if !looks_like_github_token(token) {
            return Err(provider_error_new(
                0,
                "invalid_token",
                "GitHub token is not a supported OAuth, PAT, or legacy token shape",
                false,
            )
            .into());
        }
        let user = self.github_user(cancel, token)?;
        self.session_token(cancel, token, true)?;
        self.write_stored(&StoredLogin {
            github_token: token.to_string(),
            user: user.clone(),
            source: "token login".to_string(),
            saved_at: Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
        })?;
        self.inner
            .lock()
            .expect("copilot provider poisoned")
            .logged_out = false;
        Ok(Login {
            logged_in: true,
            user,
            source: "token login".to_string(),
            ..Login::default()
        })
    }

    fn logout_impl(&self) -> Result<()> {
        match fs::remove_file(self.login_path()) {
            Ok(()) => {}
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => return Err(err.into()),
        }
        let mut inner = self.inner.lock().expect("copilot provider poisoned");
        inner.github_token.clear();
        inner.copilot_token.clear();
        inner.copilot_base.clear();
        inner.copilot_plan.clear();
        inner.copilot_expires = None;
        inner.denied_token.clear();
        inner.denied_msg.clear();
        inner.denied_at = None;
        inner.models.clear();
        inner.catalog.clear();
        inner.models_at = None;
        inner.logged_out = true;
        Ok(())
    }

    fn status_impl(&self, cancel: &CancelToken) -> Result<Login> {
        cancel.check()?;
        if let Some(s) = self.read_stored()? {
            return Ok(self.stored_status(&s));
        }
        let src = self.source_no_file();
        if src.token.is_empty() {
            return Ok(Login {
                logged_in: false,
                detail: "Sign in with GitHub (Settings -> Harness) or run hive harness login"
                    .to_string(),
                ..Login::default()
            });
        }
        let user = match self.cached_user(cancel, &src.token) {
            Ok(user) => user,
            Err(err) => {
                if provider_error(&err).is_some_and(|perr| perr.status == 401) {
                    return Ok(Login {
                        logged_in: false,
                        source: src.source.clone(),
                        detail: format!(
                            "the {} token on this machine is stale (GitHub rejected it): sign in with GitHub (Settings -> Harness) or run hive harness login",
                            src.source
                        ),
                        ..Login::default()
                    });
                }
                return Err(err);
            }
        };
        let mut login = Login {
            logged_in: true,
            user: user.clone(),
            source: src.source.clone(),
            ..Login::default()
        };
        match self.copilot_access(cancel, &src.token) {
            Ok((plan, expires)) => {
                login.plan = plan;
                if let Some(expires) = expires {
                    login.expires_at = expires.to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
                }
            }
            Err(err) if is_not_logged_in(&err) => {
                login.logged_in = false;
                let mut reason = not_logged_in_reason(&err);
                if reason.is_empty() {
                    reason = "Copilot refused the token".to_string();
                }
                login.detail = format!(
                    "{} (via {}): {} - sign in with GitHub (Settings -> Harness) or run hive harness login",
                    user, src.source, reason
                );
                return Ok(login);
            }
            Err(err) => {
                login.detail = format!(
                    "Copilot access check failed: {}",
                    squeeze(&redact(&err.to_string()), 200)
                );
            }
        }
        if self
            .inner
            .lock()
            .expect("copilot provider poisoned")
            .logged_out
            && src.source == "environment"
        {
            login.detail =
                "Stored Copilot login removed; still using the environment token.".to_string();
        }
        Ok(login)
    }

    fn export_login_impl(&self) -> Result<(String, Login)> {
        let Some(s) = self.read_stored()? else {
            return Err(no_stored_login_error().into());
        };
        if s.github_token.trim().is_empty() {
            return Err(no_stored_login_error().into());
        }
        let token = s.github_token.trim().to_string();
        remember_secret(&token);
        Ok((
            token,
            Login {
                logged_in: true,
                user: s.user,
                source: "stored".to_string(),
                ..Login::default()
            },
        ))
    }

    /// One chat call with the retry loop; `stream` carries the mode and
    /// the text sink of a streamed call. The call goes to the API that
    /// serves the model: the one its model-list entry names, or the other
    /// one once Copilot refused this one for it.
    fn chat_impl(
        &self,
        cancel: &CancelToken,
        req: &Request,
        mut stream: Option<Streaming<'_>>,
    ) -> Result<Response> {
        cancel.check()?;
        let src = self.token_source()?;
        if src.token.is_empty() {
            return Err(err_not_logged_in().into());
        }
        let mode = stream.as_ref().map(|(mode, _)| *mode);
        let reasoning_key = format!("{}\n{}", req.model, req.reasoning);
        let (mut api, mut effort, mut temperature) = {
            let inner = self.inner.lock().expect("copilot provider poisoned");
            (
                inner
                    .learned_apis
                    .get(&req.model)
                    .or_else(|| inner.apis.get(&req.model))
                    .copied()
                    .unwrap_or_default(),
                inner
                    .reasoning
                    .get(&reasoning_key)
                    .cloned()
                    .unwrap_or_else(|| req.reasoning.clone()),
                req.temperature
                    .filter(|_| !inner.no_temperature.contains(&req.model)),
            )
        };
        let mut call = ChatCall {
            api,
            body: chat_body(req, api, &effort, temperature, mode)?,
        };
        let mut switched_api = false;
        let mut stepped_reasoning = false;
        let mut refreshed_for_401 = false;
        let mut attempt = 0usize;
        loop {
            cancel.check()?;
            let (token, base) = match self.session_token(cancel, &src.token, false) {
                Ok(v) => v,
                Err(err) => {
                    let backoffs = chat_retry_backoffs();
                    if is_not_logged_in(&err) || !is_retryable(&err) || attempt == backoffs.len() {
                        return Err(err);
                    }
                    let wait = retry_wait(&err, backoffs[attempt]);
                    if wait.from_header {
                        self.log_redacted(&format!(
                            "rate limited by copilot; waiting {} (header)",
                            format_duration(wait.duration)
                        ));
                    } else {
                        self.log_redacted(&format!(
                            "copilot session token retry in {} after {}",
                            format_duration(wait.duration),
                            err
                        ));
                    }
                    sleep(cancel, wait.duration)?;
                    attempt += 1;
                    continue;
                }
            };
            let on_text: Option<&mut dyn FnMut(&str)> = match stream.as_mut() {
                Some((_, f)) => Some(*f),
                None => None,
            };
            match self.chat_once(cancel, &base, &token, &call, req, on_text) {
                Ok(resp) => return Ok(resp),
                Err(err) => {
                    // A model served on the other API is asked there, once,
                    // and that is kept for the model: the model list names
                    // each model's API, but a call can come before the list
                    // was read, and the list can lag behind a new model.
                    if !switched_api && provider_error(&err).is_some_and(refuses_api) {
                        let other = api.other();
                        self.log_redacted(&format!(
                            "copilot: {} is not served on {}; using {}",
                            req.model,
                            api.path(),
                            other.path()
                        ));
                        self.inner
                            .lock()
                            .expect("copilot provider poisoned")
                            .learned_apis
                            .insert(req.model.clone(), other);
                        api = other;
                        call = ChatCall {
                            api,
                            body: chat_body(req, api, &effort, temperature, mode)?,
                        };
                        switched_api = true;
                        continue;
                    }
                    // A model that does not take the asked effort gets the
                    // nearest it offers, once, and that choice is kept for
                    // the model so later calls do not pay the refusal.
                    if !stepped_reasoning
                        && !effort.is_empty()
                        && let Some(perr) = provider_error(&err).filter(|perr| perr.status == 400)
                        && let Some(offered) = hive_provider::refused_reasoning(perr, &effort)
                        && let Some(next) = hive_provider::nearest_reasoning(&effort, &offered)
                    {
                        self.log_redacted(&format!(
                            "copilot: {} does not take reasoning_effort {}; using {} (it offers {})",
                            req.model,
                            effort,
                            next,
                            offered.join(", ")
                        ));
                        self.inner
                            .lock()
                            .expect("copilot provider poisoned")
                            .reasoning
                            .insert(reasoning_key.clone(), next.clone());
                        effort = next;
                        call.body = chat_body(req, api, &effort, temperature, mode)?;
                        stepped_reasoning = true;
                        continue;
                    }
                    // A model that takes no temperature is asked without
                    // one, and that is kept for the model too.
                    if temperature.is_some()
                        && provider_error(&err)
                            .is_some_and(|perr| responses::refused_parameter(perr, "temperature"))
                    {
                        self.log_redacted(&format!(
                            "copilot: {} does not take a temperature; asking without one",
                            req.model
                        ));
                        self.inner
                            .lock()
                            .expect("copilot provider poisoned")
                            .no_temperature
                            .insert(req.model.clone());
                        temperature = None;
                        call.body = chat_body(req, api, &effort, temperature, mode)?;
                        continue;
                    }
                    if provider_error(&err).is_some_and(|perr| perr.status == 401)
                        && !refreshed_for_401
                    {
                        refreshed_for_401 = true;
                        self.log_redacted("copilot token was refused; refreshing once");
                        self.session_token(cancel, &src.token, true)?;
                        attempt = attempt.saturating_sub(1);
                        continue;
                    }
                    let backoffs = chat_retry_backoffs();
                    if !is_retryable(&err) || attempt == backoffs.len() {
                        return Err(err);
                    }
                    let wait = retry_wait(&err, backoffs[attempt]);
                    if wait.from_header {
                        self.log_redacted(&format!(
                            "rate limited by copilot; waiting {} (header)",
                            format_duration(wait.duration)
                        ));
                    } else {
                        self.log_redacted(&format!(
                            "copilot chat retry in {} after {}",
                            format_duration(wait.duration),
                            err
                        ));
                    }
                    sleep(cancel, wait.duration)?;
                    attempt += 1;
                }
            }
        }
    }

    fn models_impl(&self, cancel: &CancelToken) -> Result<Vec<Model>> {
        cancel.check()?;
        {
            let inner = self.inner.lock().expect("copilot provider poisoned");
            if !inner.models.is_empty()
                && inner
                    .models_at
                    .is_some_and(|at| Utc::now().signed_duration_since(at) < MODELS_CACHE_TTL)
            {
                return Ok(inner.models.clone());
            }
        }
        let src = self.token_source()?;
        if src.token.is_empty() {
            return Err(err_not_logged_in().into());
        }
        let (token, base) = self.session_token(cancel, &src.token, false)?;
        let url = format!("{}/models", base.trim_end_matches('/'));
        let mut get = self.http.get(url).headers(self.copilot_headers(&token));
        if let Some(left) = request_timeout(cancel) {
            get = get.timeout(left);
        }
        let res = get.send().map_err(|err| send_error(cancel, &err))?;
        if !res.status().is_success() {
            return Err(self.http_provider_error(res, true).into());
        }
        let data = self.read_success_body(res)?;
        let body: ModelsResponse = serde_json::from_slice(&data)
            .map_err(|err| provider_error_new(0, "decode", &err.to_string(), false))?;
        let listed = map_models(body);
        let mut inner = self.inner.lock().expect("copilot provider poisoned");
        inner.models = listed.models.clone();
        inner.models_at = Some(Utc::now());
        inner.apis.extend(listed.apis);
        inner.decisions = listed.decisions;
        inner.catalog = listed.catalog;
        Ok(listed.models)
    }

    /// The headers of a model call: the login, the integration, a fresh
    /// request id and who started the call.
    fn call_headers(&self, token: &str, initiator: &str) -> HeaderMap {
        let mut headers = self.copilot_headers(token);
        headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
        headers.insert(
            HeaderName::from_bytes(HEADER_COPILOT_INTEGRATION_ID.as_bytes())
                .expect("copilot integration header name"),
            HeaderValue::from_static(INTEGRATION_ID),
        );
        headers.insert(
            HeaderName::from_bytes(HEADER_X_REQUEST_ID.as_bytes()).expect("request id header name"),
            HeaderValue::from_str(&request_id()).expect("hex request id is a valid header"),
        );
        headers.insert(
            HeaderName::from_static("x-initiator"),
            HeaderValue::from_str(initiator).expect("initiator is a valid header"),
        );
        headers
    }

    fn chat_once(
        &self,
        cancel: &CancelToken,
        base: &str,
        token: &str,
        call: &ChatCall,
        req: &Request,
        on_text: Option<&mut dyn FnMut(&str)>,
    ) -> Result<Response> {
        cancel.check()?;
        let url = format!("{}{}", base.trim_end_matches('/'), call.api.path());
        let mut headers = self.call_headers(token, &initiator(req));
        if on_text.is_some() {
            headers.insert(ACCEPT, HeaderValue::from_static("text/event-stream"));
        }
        headers.insert(
            HeaderName::from_bytes(HEADER_OPENAI_INTENT.as_bytes())
                .expect("openai intent header name"),
            HeaderValue::from_static(INTENT_CONVERSATION),
        );
        // The caller's deadline bounds the call itself, as it does the
        // model-list and token requests: a stalled answer is cut when the
        // caller stops waiting, not at the client's own (longer) timeout.
        let mut post = self.http.post(url).headers(headers).body(call.body.clone());
        if let Some(left) = request_timeout(cancel) {
            post = post.timeout(left);
        }
        let res = post.send().map_err(|err| send_error(cancel, &err))?;
        if !res.status().is_success() {
            return Err(self.http_provider_error(res, false).into());
        }
        let streamed = res
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|ct| ct.contains("event-stream"));
        let Some(on_text) = on_text else {
            return self.whole_reply(call.api, res);
        };
        if streamed {
            return match call.api {
                ChatApi::Completions => {
                    stream_chat_completion(NAME, cancel, res, self.max_body_bytes, on_text)
                }
                ChatApi::Responses => {
                    responses::stream_response(NAME, cancel, res, self.max_body_bytes, on_text)
                }
            };
        }
        // Asked to stream, answered whole: the text is shown in one piece.
        let resp = self.whole_reply(call.api, res)?;
        if let Some(text) = resp.message.as_ref().map(|m| m.content.as_str())
            && !text.is_empty()
        {
            on_text(text);
        }
        Ok(resp)
    }

    /// A reply that arrived as one JSON body, read in the API's shape.
    fn whole_reply(&self, api: ChatApi, res: reqwest::blocking::Response) -> Result<Response> {
        let data = self.read_success_body(res)?;
        let decode =
            |err: serde_json::Error| provider_error_new(0, "decode", &err.to_string(), false);
        match api {
            ChatApi::Completions => {
                let out: ChatResponse = serde_json::from_slice(&data).map_err(decode)?;
                Ok(out.provider_response())
            }
            ChatApi::Responses => {
                let out: Value = serde_json::from_slice(&data).map_err(decode)?;
                responses::response_from_value(NAME, &out)
            }
        }
    }

    /// The decision models of this login with the dialect each speaks,
    /// from the model list (read again when the kept one is stale).
    fn decision_list(&self, cancel: &CancelToken) -> Result<Vec<(DecisionModel, Dialect)>> {
        self.models_impl(cancel)?;
        Ok(self
            .inner
            .lock()
            .expect("copilot provider poisoned")
            .decisions
            .clone())
    }

    /// Asks a decision model the questions of `req` and returns the
    /// answers in the order asked. With no model named, the first of the
    /// list that can take the request answers: one that reads pictures
    /// when the request carries some. More questions than one request
    /// takes go out as several requests over the same context.
    fn decide_impl(&self, cancel: &CancelToken, req: &DecisionRequest) -> Result<Decision> {
        cancel.check()?;
        decision::check(NAME, req)?;
        let src = self.token_source()?;
        if src.token.is_empty() {
            return Err(err_not_logged_in().into());
        }
        let offered = self.decision_list(cancel)?;
        let names = || {
            offered
                .iter()
                .map(|(m, _)| m.id.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        };
        let wanted = req.model.trim();
        let picked = if wanted.is_empty() {
            offered
                .iter()
                .find(|(m, _)| req.images.is_empty() || m.pictures)
        } else {
            offered.iter().find(|(m, _)| m.id == wanted)
        };
        let Some((model, dialect)) = picked else {
            let why = if offered.is_empty() {
                "this Copilot login lists no decision model".to_string()
            } else if wanted.is_empty() {
                format!(
                    "no decision model of this login reads pictures; it lists {}",
                    names()
                )
            } else {
                format!("no decision model {wanted:?}; this login lists {}", names())
            };
            return Err(provider_error_new(0, "no_decision_model", &why, false).into());
        };
        let mut out = Decision {
            model: model.id.clone(),
            ..Decision::default()
        };
        for questions in req.questions.chunks(MAX_DECISION_QUESTIONS) {
            let part = DecisionRequest {
                model: model.id.clone(),
                context: req.context.clone(),
                images: req.images.clone(),
                questions: questions.to_vec(),
            };
            let body = hive_store::gojson::to_vec(&dialect.request_body(NAME, &model.id, &part)?)?;
            let answered = self.decision_call(cancel, &src.token, dialect.path(), &body)?;
            let decided = dialect.decision(NAME, &part, &answered)?;
            if !decided.model.is_empty() {
                out.model = decided.model;
            }
            out.answers.extend(decided.answers);
            out.usage.add(decided.usage);
        }
        Ok(out)
    }

    /// One decision request with a chat call's retries: a refused session
    /// token is refreshed once, a rate limit or a server failure waits and
    /// asks again.
    fn decision_call(
        &self,
        cancel: &CancelToken,
        github_token: &str,
        path: &str,
        body: &[u8],
    ) -> Result<Value> {
        let backoffs = chat_retry_backoffs();
        let mut refreshed = false;
        let mut attempt = 0usize;
        loop {
            cancel.check()?;
            let asked = self
                .session_token(cancel, github_token, false)
                .and_then(|(token, base)| self.decision_once(cancel, &base, &token, path, body));
            let err = match asked {
                Ok(answered) => return Ok(answered),
                Err(err) => err,
            };
            if !refreshed && provider_error(&err).is_some_and(|perr| perr.status == 401) {
                refreshed = true;
                self.log_redacted("copilot token was refused; refreshing once");
                self.session_token(cancel, github_token, true)?;
                continue;
            }
            if is_not_logged_in(&err) || !is_retryable(&err) || attempt == backoffs.len() {
                return Err(err);
            }
            let wait = retry_wait(&err, backoffs[attempt]);
            self.log_redacted(&format!(
                "copilot decision retry in {} after {}",
                format_duration(wait.duration),
                err
            ));
            sleep(cancel, wait.duration)?;
            attempt += 1;
        }
    }

    fn decision_once(
        &self,
        cancel: &CancelToken,
        base: &str,
        token: &str,
        path: &str,
        body: &[u8],
    ) -> Result<Value> {
        cancel.check()?;
        let url = format!("{}{}", base.trim_end_matches('/'), path);
        // A decision is a call Hive makes for itself, never the owner's
        // own turn.
        let headers = self.call_headers(token, "agent");
        let mut post = self.http.post(url).headers(headers).body(body.to_vec());
        if let Some(left) = request_timeout(cancel) {
            post = post.timeout(left);
        }
        let res = post.send().map_err(|err| send_error(cancel, &err))?;
        if !res.status().is_success() {
            return Err(self.http_provider_error(res, false).into());
        }
        let data = self.read_success_body(res)?;
        serde_json::from_slice(&data)
            .map_err(|err| provider_error_new(0, "decode", &err.to_string(), false).into())
    }

    fn session_token(
        &self,
        cancel: &CancelToken,
        github_token: &str,
        force: bool,
    ) -> Result<(String, String)> {
        cancel.check()?;
        remember_secret(github_token);
        {
            let inner = self.inner.lock().expect("copilot provider poisoned");
            if !force
                && inner.github_token == github_token
                && !inner.copilot_token.is_empty()
                && inner
                    .copilot_expires
                    .is_some_and(|expires| Utc::now() < expires - TOKEN_SKEW)
            {
                let base = if inner.copilot_base.is_empty() {
                    api_base()
                } else {
                    inner.copilot_base.clone()
                };
                return Ok((inner.copilot_token.clone(), base));
            }
        }

        let url = format!(
            "{}/copilot_internal/v2/token",
            github_base().trim_end_matches('/')
        );
        let mut get = self
            .http
            .get(url)
            .header(AUTHORIZATION, format!("token {github_token}"))
            .header(ACCEPT, "application/json")
            .header("Editor-Version", EDITOR_VERSION)
            .header("Editor-Plugin-Version", EDITOR_PLUGIN_VERSION)
            .header("User-Agent", USER_AGENT);
        if let Some(left) = request_timeout(cancel) {
            get = get.timeout(left);
        }
        let res = get.send().map_err(|err| send_error(cancel, &err))?;
        let status = res.status().as_u16();
        if status == 401 || status == 403 || status == 404 {
            let msg = copilot_access_message(status);
            let mut inner = self.inner.lock().expect("copilot provider poisoned");
            inner.denied_token = github_token.to_string();
            inner.denied_msg = msg.to_string();
            inner.denied_at = Some(Utc::now());
            return Err(NotLoggedInDetail::new(msg).into());
        }
        if !res.status().is_success() {
            return Err(self.http_provider_error(res, true).into());
        }
        let data = self.read_success_body(res)?;
        let out: SessionTokenResponse = serde_json::from_slice(&data)
            .map_err(|err| provider_error_new(0, "decode", &err.to_string(), false))?;
        let base = out
            .endpoints
            .as_ref()
            .and_then(|m| m.get("api"))
            .filter(|s| !s.is_empty())
            .cloned()
            .unwrap_or_else(api_base);
        let expires = if out.expires_at != 0 {
            Utc.timestamp_opt(out.expires_at, 0).single()
        } else if out.refresh_in > 0 {
            Some(Utc::now() + ChronoDuration::seconds(out.refresh_in as i64))
        } else {
            None
        };
        let mut inner = self.inner.lock().expect("copilot provider poisoned");
        inner.github_token = github_token.to_string();
        inner.copilot_token = out.token.clone();
        inner.copilot_base = base.clone();
        inner.copilot_expires = expires;
        inner.copilot_plan = out.sku;
        if inner.denied_token == github_token {
            inner.denied_token.clear();
            inner.denied_msg.clear();
            inner.denied_at = None;
        }
        drop(inner);
        remember_secret(&out.token);
        self.log_redacted("copilot session token refreshed");
        Ok((out.token, base))
    }

    fn copilot_access(
        &self,
        cancel: &CancelToken,
        github_token: &str,
    ) -> Result<(String, Option<DateTime<Utc>>)> {
        {
            let inner = self.inner.lock().expect("copilot provider poisoned");
            if inner.denied_token == github_token
                && inner
                    .denied_at
                    .is_some_and(|at| Utc::now().signed_duration_since(at) < STATUS_CACHE_TTL)
            {
                return Err(NotLoggedInDetail::new(&inner.denied_msg).into());
            }
        }
        self.session_token(cancel, github_token, false)?;
        let inner = self.inner.lock().expect("copilot provider poisoned");
        Ok((inner.copilot_plan.clone(), inner.copilot_expires))
    }

    fn token_source(&self) -> Result<TokenSource> {
        if let Some(s) = self.read_stored()?
            && !s.github_token.trim().is_empty()
        {
            let token = s.github_token.trim().to_string();
            remember_secret(&token);
            return Ok(TokenSource {
                token,
                source: s.source,
            });
        }
        Ok(self.source_no_file())
    }

    fn source_no_file(&self) -> TokenSource {
        for key in ["COPILOT_GITHUB_TOKEN", "GH_TOKEN", "GITHUB_TOKEN"] {
            let tok = self.options.env(key);
            if !tok.trim().is_empty() {
                let token = tok.trim().to_string();
                remember_secret(&token);
                return TokenSource {
                    token,
                    source: "environment".to_string(),
                };
            }
        }
        let src = self.editor_login();
        if !src.token.is_empty() {
            return src;
        }
        let src = self.copilot_cli_config();
        if !src.token.is_empty() {
            return src;
        }
        TokenSource::default()
    }

    fn editor_login(&self) -> TokenSource {
        let mut dir = self.options.env("XDG_CONFIG_HOME").trim().to_string();
        if dir.is_empty() {
            let Some(home) = std::env::var_os("HOME") else {
                return TokenSource::default();
            };
            dir = PathBuf::from(home)
                .join(".config")
                .to_string_lossy()
                .into_owned();
        }
        for file in ["apps.json", "hosts.json"] {
            let path = PathBuf::from(&dir).join("github-copilot").join(file);
            let Ok(data) = fs::read(path) else {
                continue;
            };
            let Ok(hosts) = serde_json::from_slice::<BTreeMap<String, EditorHost>>(&data) else {
                continue;
            };
            for (key, host) in hosts {
                if key == "github.com" || key.starts_with("github.com:") {
                    let tok = host.oauth_token.trim();
                    if looks_like_github_token(tok) {
                        remember_secret(tok);
                        return TokenSource {
                            token: tok.to_string(),
                            source: "editor login".to_string(),
                        };
                    }
                }
            }
        }
        TokenSource::default()
    }

    fn copilot_cli_config(&self) -> TokenSource {
        let home = self.options.env("COPILOT_HOME");
        let path = if !home.trim().is_empty() {
            PathBuf::from(home.trim()).join("config.json")
        } else if let Some(home) = std::env::var_os("HOME") {
            PathBuf::from(home).join(".copilot").join("config.json")
        } else {
            return TokenSource::default();
        };
        let Ok(data) = fs::read(path) else {
            return TokenSource::default();
        };
        let Ok(v) = serde_json::from_slice::<Value>(&data) else {
            return TokenSource::default();
        };
        if let Some(tok) = find_oauth_token(&v) {
            return TokenSource {
                token: tok,
                source: "copilot cli".to_string(),
            };
        }
        TokenSource::default()
    }

    fn cached_user(&self, cancel: &CancelToken, token: &str) -> Result<String> {
        {
            let inner = self.inner.lock().expect("copilot provider poisoned");
            if inner.user_token == token
                && !inner.user_name.is_empty()
                && inner
                    .user_at
                    .is_some_and(|at| Utc::now().signed_duration_since(at) < STATUS_CACHE_TTL)
            {
                return Ok(inner.user_name.clone());
            }
        }
        let user = self.github_user(cancel, token)?;
        let mut inner = self.inner.lock().expect("copilot provider poisoned");
        inner.user_token = token.to_string();
        inner.user_name = user.clone();
        inner.user_at = Some(Utc::now());
        Ok(user)
    }

    fn github_user(&self, cancel: &CancelToken, token: &str) -> Result<String> {
        cancel.check()?;
        remember_secret(token);
        let url = format!("{}/user", github_base().trim_end_matches('/'));
        let mut get = self
            .http
            .get(url)
            .header(AUTHORIZATION, format!("token {token}"))
            .header(ACCEPT, "application/json");
        if let Some(left) = request_timeout(cancel) {
            get = get.timeout(left);
        }
        let res = get.send().map_err(|err| send_error(cancel, &err))?;
        if !res.status().is_success() {
            return Err(self.http_provider_error(res, false).into());
        }
        let data = self.read_success_body(res)?;
        let out: GitHubUserResponse = serde_json::from_slice(&data)
            .map_err(|err| provider_error_new(0, "decode", &err.to_string(), false))?;
        Ok(out.login)
    }

    fn stored_status(&self, s: &StoredLogin) -> Login {
        let inner = self.inner.lock().expect("copilot provider poisoned");
        Login {
            logged_in: true,
            user: s.user.clone(),
            source: s.source.clone(),
            plan: inner.copilot_plan.clone(),
            expires_at: inner
                .copilot_expires
                .map(|e| e.to_rfc3339_opts(chrono::SecondsFormat::Secs, true))
                .unwrap_or_default(),
            ..Login::default()
        }
    }

    fn login_path(&self) -> PathBuf {
        private_provider_path(&self.home, NAME)
    }

    fn read_stored(&self) -> Result<Option<StoredLogin>> {
        read_private_json(&self.home, NAME)
    }

    fn write_stored(&self, s: &StoredLogin) -> Result<()> {
        remember_secret(&s.github_token);
        write_private_json(&self.home, NAME, s)
    }

    fn copilot_headers(&self, token: &str) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(
            AUTHORIZATION,
            HeaderValue::from_str(&format!("Bearer {token}")).expect("token header value"),
        );
        headers.insert(ACCEPT, HeaderValue::from_static("application/json"));
        headers.insert(
            HeaderName::from_static("editor-version"),
            HeaderValue::from_static(EDITOR_VERSION),
        );
        headers.insert(
            HeaderName::from_static("editor-plugin-version"),
            HeaderValue::from_static(EDITOR_PLUGIN_VERSION),
        );
        headers.insert(
            HeaderName::from_static("user-agent"),
            HeaderValue::from_static(USER_AGENT),
        );
        headers
    }

    fn do_json<T: for<'de> Deserialize<'de>>(
        &self,
        cancel: &CancelToken,
        method: &str,
        url: &str,
        body: Option<Vec<u8>>,
        headers: &[(&str, &str)],
    ) -> Result<T> {
        cancel.check()?;
        let mut req = match method {
            "POST" => self.http.post(url),
            "GET" => self.http.get(url),
            _ => return Err(anyhow!("unsupported method {method}")),
        };
        for (key, value) in headers {
            req = req.header(*key, *value);
        }
        if let Some(body) = body {
            req = req.body(body);
        }
        let res = req
            .send()
            .map_err(|err| provider_error_new(0, "network", &err.to_string(), true))?;
        if !res.status().is_success() {
            return Err(self.http_provider_error(res, false).into());
        }
        let data = self.read_success_body(res)?;
        serde_json::from_slice(&data)
            .map_err(|err| provider_error_new(0, "decode", &err.to_string(), false).into())
    }

    fn log_redacted(&self, line: &str) {
        self.options.log(&redact(line));
    }

    fn read_success_body(&self, res: reqwest::blocking::Response) -> Result<Vec<u8>> {
        read_body_capped(res, self.max_body_bytes)
            .map_err(|err| match err {
                BodyReadError::TooLarge { .. } => provider_error_new(
                    0,
                    "body_too_large",
                    &format!(
                        "response exceeded {} MiB",
                        self.max_body_bytes / (1024 * 1024)
                    ),
                    false,
                ),
                BodyReadError::Io(err) => provider_error_new(0, "network", &err.to_string(), true),
            })
            .map_err(Into::into)
    }

    fn http_provider_error(
        &self,
        res: reqwest::blocking::Response,
        default_retryable: bool,
    ) -> ProviderError {
        http_provider_error(res, default_retryable, self.retry_after_cap)
    }
}

impl Provider for Copilot {
    fn name(&self) -> &str {
        NAME
    }

    fn label(&self) -> &str {
        LABEL
    }

    fn chat(&self, cancel: &CancelToken, req: Request) -> Result<Response> {
        self.chat_impl(cancel, &req, None)
    }

    fn chat_stream(
        &self,
        cancel: &CancelToken,
        req: Request,
        on_text: &mut dyn FnMut(&str),
    ) -> Result<Response> {
        let mut mode = self
            .inner
            .lock()
            .expect("copilot provider poisoned")
            .stream_mode;
        loop {
            if mode == StreamMode::Off {
                let resp = self.chat_impl(cancel, &req, None)?;
                if let Some(text) = resp.message.as_ref().map(|m| m.content.as_str())
                    && !text.is_empty()
                {
                    on_text(text);
                }
                return Ok(resp);
            }
            let mut shown = false;
            let result = self.chat_impl(
                cancel,
                &req,
                Some((mode, &mut |t: &str| {
                    shown = true;
                    on_text(t);
                })),
            );
            match result {
                Ok(resp) => return Ok(resp),
                Err(err) => {
                    if !shown && let Some(next) = stream_mode_after(&err, mode) {
                        self.log_redacted(&format!(
                            "copilot refused a streamed call ({err}); trying {next:?}"
                        ));
                        mode = next;
                        self.inner
                            .lock()
                            .expect("copilot provider poisoned")
                            .stream_mode = next;
                        continue;
                    }
                    return Err(err);
                }
            }
        }
    }

    fn models(&self, cancel: &CancelToken) -> Result<Vec<Model>> {
        self.models_impl(cancel)
    }

    fn model_catalog(&self, cancel: &CancelToken) -> Result<Vec<CatalogModel>> {
        self.models_impl(cancel)?;
        Ok(self
            .inner
            .lock()
            .expect("copilot provider poisoned")
            .catalog
            .clone())
    }

    fn status(&self, cancel: &CancelToken) -> Result<Login> {
        self.status_impl(cancel)
    }

    fn as_device_login(&self) -> Option<&dyn DeviceLogin> {
        Some(self)
    }

    fn as_token_login(&self) -> Option<&dyn TokenLogin> {
        Some(self)
    }

    fn as_login_exporter(&self) -> Option<&dyn LoginExporter> {
        Some(self)
    }

    fn as_logouter(&self) -> Option<&dyn Logouter> {
        Some(self)
    }

    fn as_decider(&self) -> Option<&dyn Decider> {
        Some(self)
    }
}

impl DeviceLogin for Copilot {
    fn begin_device_login(&self, cancel: &CancelToken) -> Result<DeviceFlow> {
        self.begin_device_login_impl(cancel)
    }

    fn poll_device_login(
        &self,
        cancel: &CancelToken,
        device_code: &str,
    ) -> Result<(String, Login)> {
        self.poll_device_login_impl(cancel, device_code)
    }
}

impl TokenLogin for Copilot {
    fn login_with_token(&self, cancel: &CancelToken, token: &str) -> Result<Login> {
        self.login_with_token_impl(cancel, token)
    }
}

impl LoginExporter for Copilot {
    fn export_login(&self) -> Result<(String, Login)> {
        self.export_login_impl()
    }
}

impl Logouter for Copilot {
    fn logout(&self) -> Result<()> {
        self.logout_impl()
    }
}

impl Decider for Copilot {
    fn decision_models(&self, cancel: &CancelToken) -> Result<Vec<DecisionModel>> {
        Ok(self
            .decision_list(cancel)?
            .into_iter()
            .map(|(model, _)| model)
            .collect())
    }

    fn decide(&self, cancel: &CancelToken, req: DecisionRequest) -> Result<Decision> {
        self.decide_impl(cancel, &req)
    }
}

#[derive(Deserialize)]
struct DeviceCodeResponse {
    #[serde(default)]
    device_code: String,
    #[serde(default)]
    user_code: String,
    #[serde(default)]
    verification_uri: String,
    #[serde(default)]
    interval: i32,
    #[serde(default)]
    expires_in: i32,
    #[serde(default)]
    error: String,
    #[serde(default)]
    error_description: String,
}

#[derive(Deserialize)]
struct AccessTokenResponse {
    #[serde(default)]
    access_token: String,
    #[serde(default)]
    error: String,
    #[serde(default)]
    error_description: String,
}

#[derive(Deserialize)]
struct SessionTokenResponse {
    #[serde(default)]
    token: String,
    #[serde(default)]
    expires_at: i64,
    #[serde(default)]
    refresh_in: i32,
    endpoints: Option<BTreeMap<String, String>>,
    #[serde(default)]
    sku: String,
}

#[derive(Deserialize)]
struct GitHubUserResponse {
    #[serde(default)]
    login: String,
}

#[derive(Deserialize)]
struct EditorHost {
    #[allow(dead_code)]
    #[serde(default)]
    user: String,
    #[serde(default)]
    oauth_token: String,
}

#[derive(Serialize)]
struct OpenAIMessage {
    #[serde(rename = "role")]
    role: Role,
    /// Plain string content, or text + image_url content parts when the
    /// message carries images.
    #[serde(rename = "content", skip_serializing_if = "Option::is_none")]
    content: Option<Value>,
    #[serde(rename = "tool_calls", default, skip_serializing_if = "Vec::is_empty")]
    tool_calls: Vec<OpenAIToolCall>,
    #[serde(
        rename = "tool_call_id",
        default,
        skip_serializing_if = "String::is_empty"
    )]
    tool_call_id: String,
    #[serde(rename = "name", default, skip_serializing_if = "String::is_empty")]
    name: String,
}

#[derive(Clone, Debug, Deserialize)]
struct OpenAIMessageIn {
    #[serde(default = "assistant_role")]
    role: Role,
    content: Option<Value>,
    #[serde(default)]
    tool_calls: Vec<OpenAIToolCallIn>,
    #[serde(default)]
    tool_call_id: String,
    #[serde(default)]
    name: String,
}

impl Default for OpenAIMessageIn {
    fn default() -> Self {
        Self {
            role: Role::Assistant,
            content: None,
            tool_calls: Vec::new(),
            tool_call_id: String::new(),
            name: String::new(),
        }
    }
}

fn assistant_role() -> Role {
    Role::Assistant
}

#[derive(Serialize)]
struct OpenAIToolCall {
    #[serde(rename = "id")]
    id: String,
    #[serde(rename = "type")]
    typ: String,
    #[serde(rename = "function")]
    function: OpenAIFunction,
}

#[derive(Clone, Debug, Default, Deserialize)]
struct OpenAIToolCallIn {
    #[serde(default)]
    id: String,
    #[serde(default)]
    function: OpenAIFunctionIn,
}

#[derive(Serialize)]
struct OpenAIFunction {
    #[serde(rename = "name", default, skip_serializing_if = "String::is_empty")]
    name: String,
    #[serde(
        rename = "arguments",
        default,
        skip_serializing_if = "String::is_empty"
    )]
    arguments: String,
    #[serde(
        rename = "description",
        default,
        skip_serializing_if = "String::is_empty"
    )]
    desc: String,
    #[serde(rename = "parameters", skip_serializing_if = "Option::is_none")]
    params: Option<Value>,
}

#[derive(Clone, Debug, Default, Deserialize)]
struct OpenAIFunctionIn {
    #[serde(default)]
    name: String,
    #[serde(default)]
    arguments: String,
}

#[derive(Serialize)]
struct OpenAITool {
    #[serde(rename = "type")]
    typ: String,
    #[serde(rename = "function")]
    function: OpenAIFunction,
}

#[derive(Serialize)]
struct OpenAIChatRequest {
    #[serde(rename = "model")]
    model: String,
    #[serde(rename = "messages")]
    messages: Vec<OpenAIMessage>,
    #[serde(rename = "tools", default, skip_serializing_if = "Vec::is_empty")]
    tools: Vec<OpenAITool>,
    #[serde(
        rename = "tool_choice",
        default,
        skip_serializing_if = "String::is_empty"
    )]
    tool_choice: String,
    #[serde(rename = "max_tokens", default, skip_serializing_if = "is_zero_i32")]
    max_tokens: i32,
    #[serde(rename = "temperature", skip_serializing_if = "Option::is_none")]
    temperature: Option<f64>,
    /// Only when the run asks for it: a model without the knob would
    /// refuse the parameter.
    #[serde(
        rename = "reasoning_effort",
        default,
        skip_serializing_if = "String::is_empty"
    )]
    reasoning_effort: String,
    #[serde(rename = "stream")]
    stream: bool,
    /// Only on streamed calls: asks for the usage chunk at the end.
    #[serde(rename = "stream_options", skip_serializing_if = "Option::is_none")]
    stream_options: Option<StreamOptions>,
}

#[derive(Serialize)]
struct StreamOptions {
    #[serde(rename = "include_usage")]
    include_usage: bool,
}

fn is_zero_i32(v: &i32) -> bool {
    *v == 0
}

/// Whether Copilot refused a call because the model is served on the
/// other chat API.
fn refuses_api(err: &ProviderError) -> bool {
    err.status == 400
        && (err.code.contains(UNSUPPORTED_API) || err.message.contains("not accessible via the"))
}

/// The JSON body of a chat call in the shape `api` takes, with the effort
/// and temperature that go on the wire (what the request asks for, less
/// what the model refused) and, for a streamed call, the stream mode.
fn chat_body(
    req: &Request,
    api: ChatApi,
    effort: &str,
    temperature: Option<f64>,
    stream: Option<StreamMode>,
) -> Result<Vec<u8>> {
    Ok(match api {
        ChatApi::Completions => {
            let mut wire = open_ai_request(req);
            wire.reasoning_effort = effort.to_string();
            wire.temperature = temperature;
            if let Some(mode) = stream {
                wire.stream = true;
                wire.stream_options = (mode == StreamMode::WithUsage).then_some(StreamOptions {
                    include_usage: true,
                });
            }
            hive_store::gojson::to_vec(&wire)?
        }
        ChatApi::Responses => hive_store::gojson::to_vec(&responses::request_body(
            req,
            &responses::Wire {
                stream: stream.is_some(),
                effort,
                temperature,
            },
        ))?,
    })
}

fn open_ai_request(req: &Request) -> OpenAIChatRequest {
    let mut out = OpenAIChatRequest {
        model: req.model.clone(),
        messages: Vec::new(),
        tools: Vec::new(),
        tool_choice: String::new(),
        max_tokens: req.max_tokens,
        temperature: req.temperature,
        reasoning_effort: req.reasoning.clone(),
        stream: false,
        stream_options: None,
    };
    for m in &req.messages {
        let mut om = OpenAIMessage {
            role: m.role.clone(),
            content: open_ai_content(&m.content, &m.images),
            tool_calls: Vec::new(),
            tool_call_id: m.tool_call_id.clone(),
            name: m.name.clone(),
        };
        for tc in &m.tool_calls {
            om.tool_calls.push(OpenAIToolCall {
                id: tc.id.clone(),
                typ: "function".to_string(),
                function: OpenAIFunction {
                    name: tc.name.clone(),
                    arguments: tc.arguments.clone(),
                    desc: String::new(),
                    params: None,
                },
            });
        }
        out.messages.push(om);
    }
    for t in &req.tools {
        out.tools.push(OpenAITool {
            typ: "function".to_string(),
            function: OpenAIFunction {
                name: t.name.clone(),
                arguments: String::new(),
                desc: t.description.clone(),
                params: Some(t.parameters.clone()),
            },
        });
    }
    if !out.tools.is_empty() {
        out.tool_choice = "auto".to_string();
    }
    out
}

/// Content in the shape Copilot's OpenAI-compatible endpoint accepts: a
/// plain string while the message is text-only, or an array of content
/// parts (text + image_url data: URLs) once images ride along.
fn open_ai_content(text: &str, images: &[ImageContent]) -> Option<Value> {
    if images.is_empty() {
        return if text.is_empty() {
            None
        } else {
            Some(Value::String(text.to_string()))
        };
    }
    let mut parts: Vec<Value> = Vec::with_capacity(images.len() + 1);
    if !text.is_empty() {
        parts.push(json!({ "type": "text", "text": text }));
    }
    for img in images {
        parts.push(json!({
            "type": "image_url",
            "image_url": { "url": format!("data:{};base64,{}", img.media_type, img.data) },
        }));
    }
    Some(Value::Array(parts))
}

#[derive(Deserialize)]
struct ChatResponse {
    #[serde(default)]
    id: String,
    #[serde(default)]
    model: String,
    #[serde(default)]
    choices: Vec<ChatChoice>,
    #[serde(default)]
    usage: ChatUsage,
}

#[derive(Deserialize)]
struct ChatChoice {
    #[serde(default)]
    finish_reason: String,
    #[serde(default)]
    message: OpenAIMessageIn,
}

#[derive(Default, Deserialize)]
struct ChatUsage {
    #[serde(default)]
    prompt_tokens: i32,
    #[serde(default)]
    completion_tokens: i32,
    #[serde(default)]
    cost: f64,
}

impl ChatResponse {
    fn provider_response(self) -> Response {
        // Copilot can spread one turn over several choices (text in one, the
        // tool call in another); merge them so neither half is lost.
        let choices: Vec<hive_provider::Choice> = self
            .choices
            .into_iter()
            .map(|c| {
                let mut msg = Message::new(c.message.role);
                if let Some(Value::String(s)) = c.message.content {
                    msg.content = s;
                }
                msg.tool_call_id = c.message.tool_call_id;
                msg.name = c.message.name;
                for tc in c.message.tool_calls {
                    msg.tool_calls.push(hive_provider::ToolCall {
                        id: tc.id,
                        name: tc.function.name,
                        arguments: tc.function.arguments,
                    });
                }
                hive_provider::Choice {
                    finish_reason: c.finish_reason,
                    message: msg,
                }
            })
            .collect();
        let n_choices = choices.len() as u32;
        let (msg, finish) = hive_provider::merge_choices(choices);
        Response {
            message: Some(msg),
            finish_reason: finish,
            choices: n_choices,
            usage: Usage {
                prompt_tokens: self.usage.prompt_tokens,
                completion_tokens: self.usage.completion_tokens,
                cost: self.usage.cost,
            },
            model: self.model,
            request_id: self.id,
        }
    }
}

/// Whether the organisation or the account has a model switched on.
#[derive(Default, Deserialize)]
struct ModelPolicy {
    #[serde(default)]
    state: String,
}

#[derive(Deserialize)]
struct ModelsResponse {
    #[serde(default)]
    data: Vec<ModelEntry>,
}

#[derive(Deserialize)]
struct ModelEntry {
    #[serde(default)]
    id: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    vendor: String,
    model_picker_enabled: Option<bool>,
    #[serde(default)]
    policy: Option<ModelPolicy>,
    #[serde(default)]
    preview: bool,
    #[serde(default)]
    is_chat_default: bool,
    #[serde(default)]
    capabilities: ModelCapabilities,
    #[serde(default)]
    billing: ModelBilling,
    /// The paths the model is served on (`/chat/completions`,
    /// `/responses`, `/v1/decisions`, ...); absent in older lists.
    #[serde(default)]
    supported_endpoints: Option<Vec<String>>,
}

#[derive(Default, Deserialize)]
struct ModelCapabilities {
    #[serde(default)]
    #[allow(dead_code)]
    family: String,
    #[serde(default, rename = "type")]
    typ: String,
    #[serde(default)]
    supports: ModelSupports,
    #[serde(default)]
    limits: ModelLimits,
}

#[derive(Default, Deserialize)]
struct ModelSupports {
    #[serde(default)]
    tool_calls: bool,
    #[serde(default)]
    vision: bool,
}

#[derive(Default, Deserialize)]
struct ModelLimits {
    #[serde(default)]
    max_context_window_tokens: i32,
    #[serde(default)]
    max_output_tokens: i32,
}

#[derive(Default, Deserialize)]
struct ModelBilling {
    #[serde(default)]
    #[allow(dead_code)]
    is_premium: bool,
    #[serde(default)]
    multiplier: f64,
}

/// What a model list holds for Hive: the chat models a person may pick,
/// the chat API each is served on, and the decision models.
#[derive(Default)]
struct Listed {
    models: Vec<Model>,
    apis: BTreeMap<String, ChatApi>,
    decisions: Vec<(DecisionModel, Dialect)>,
    catalog: Vec<CatalogModel>,
}

/// Why agents cannot use a listed chat model, or None when they can.
fn unavailable_reason(m: &ModelEntry, endpoints: &[String]) -> Option<String> {
    if m.capabilities.typ != "chat" {
        let kind = if m.capabilities.typ.is_empty() {
            "other"
        } else {
            m.capabilities.typ.as_str()
        };
        return Some(format!("Not a chat model ({kind})"));
    }
    if m.model_picker_enabled.is_some_and(|enabled| !enabled) {
        // The policy only explains a hidden model; it never hides one here.
        return Some(match m.policy.as_ref().map(|p| p.state.as_str()) {
            Some("disabled") => "Switched off in GitHub's Copilot settings".into(),
            Some("unconfigured") => "Not switched on yet in GitHub's Copilot settings".into(),
            _ => "Not in Copilot's model picker".into(),
        });
    }
    if ChatApi::of_endpoints(endpoints).is_none() {
        return Some("Served on no API Hive speaks".into());
    }
    None
}

fn map_models(body: ModelsResponse) -> Listed {
    let mut listed = Listed::default();
    let mut out = Vec::new();
    for m in body.data {
        let endpoints = m.supported_endpoints.clone().unwrap_or_default();
        if m.capabilities.typ != "decisions" {
            let reason = unavailable_reason(&m, &endpoints);
            listed.catalog.push(CatalogModel {
                id: m.id.clone(),
                name: m.name.clone(),
                vendor: m.vendor.clone(),
                available: reason.is_none(),
                reason: reason.unwrap_or_default(),
            });
        }
        // Decision models are not in the picker, so they are read before
        // the picker's filter.
        if m.capabilities.typ == "decisions" {
            if let Some(dialect) = Dialect::of_endpoints(&endpoints) {
                listed.decisions.push((
                    DecisionModel {
                        id: m.id,
                        name: m.name,
                        vendor: m.vendor,
                        // The System One models take no picture here.
                        pictures: dialect == Dialect::Decisions,
                    },
                    dialect,
                ));
            }
            continue;
        }
        if m.model_picker_enabled.is_some_and(|enabled| !enabled) {
            continue;
        }
        if m.capabilities.typ != "chat" {
            continue;
        }
        // A chat model served on neither API cannot be asked by Hive.
        let Some(api) = ChatApi::of_endpoints(&endpoints) else {
            continue;
        };
        listed.apis.insert(m.id.clone(), api);
        out.push(Model {
            id: m.id,
            name: m.name,
            vendor: m.vendor,
            chat: true,
            tool_calls: m.capabilities.supports.tool_calls,
            vision: m.capabilities.supports.vision,
            premium: m.billing.multiplier,
            preview: m.preview,
            context_window: m.capabilities.limits.max_context_window_tokens,
            max_output: m.capabilities.limits.max_output_tokens,
            default: m.is_chat_default,
        });
    }
    out.sort_by(|a, b| a.id.cmp(&b.id));
    listed.models = out;
    listed.decisions.sort_by(|a, b| a.0.id.cmp(&b.0.id));
    listed
        .catalog
        .sort_by(|a, b| b.available.cmp(&a.available).then_with(|| a.id.cmp(&b.id)));
    listed
}

fn http_provider_error(
    res: reqwest::blocking::Response,
    default_retryable: bool,
    retry_after_cap: Duration,
) -> ProviderError {
    let status = res.status().as_u16() as i32;
    let status_text = res
        .status()
        .canonical_reason()
        .map(|reason| format!("{status} {reason}"))
        .unwrap_or_else(|| status.to_string());
    let retry_after = retry_after_hint(res.headers(), retry_after_cap);
    let data = read_body_up_to(res, ERROR_BODY_LIMIT_BYTES);
    let (mut code, mut msg) = parse_error_body(&data);
    if msg.is_empty() {
        msg = String::from_utf8_lossy(&data).trim().to_string();
    }
    if msg.is_empty() {
        msg = status_text;
    }
    let retryable = default_retryable || matches!(status, 429 | 500 | 502 | 503 | 504);
    if let Some(ra) = retry_after {
        code = [code.trim(), &format!("retry_after_s={}", ra.as_secs())]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
    }
    provider_error_new(status, &code, &msg, retryable)
}

fn parse_error_body(data: &[u8]) -> (String, String) {
    let Ok(body) = serde_json::from_slice::<Value>(data) else {
        return (String::new(), String::new());
    };
    let mut code = body
        .get("code")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let mut msg = body
        .get("message")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    match body.get("error") {
        Some(Value::String(s)) if msg.is_empty() => msg = s.clone(),
        Some(Value::Object(obj)) => {
            if code.is_empty() {
                code = obj
                    .get("code")
                    .or_else(|| obj.get("type"))
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
            }
            if msg.is_empty() {
                msg = obj
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
            }
        }
        _ => {}
    }
    if code.is_empty() {
        code = body
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
    }
    (code, msg)
}

fn provider_error_new(status: i32, code: &str, message: &str, retryable: bool) -> ProviderError {
    ProviderError::new(
        NAME,
        status,
        squeeze(&redact(code), 80),
        squeeze(&redact(message), 300),
        retryable,
    )
}

fn no_stored_login_error() -> ProviderError {
    provider_error_new(
        0,
        "no_stored_login",
        "no stored GitHub Copilot login; sign in with GitHub in Settings -> Harness or run hive harness login",
        false,
    )
}

fn initiator(req: &Request) -> String {
    if req.initiator == "user" || req.initiator == "agent" {
        return req.initiator.clone();
    }
    // A side call Hive makes for itself (naming a conversation, asking
    // what a Work session's exchange taught) is the agent's doing even
    // though its last message is a user turn.
    if req.initiator == hive_provider::TITLE_INITIATOR
        || req.initiator == hive_provider::LEARN_INITIATOR
    {
        return "agent".to_string();
    }
    if req
        .messages
        .last()
        .is_some_and(|m| matches!(m.role, Role::User))
    {
        "user".to_string()
    } else {
        "agent".to_string()
    }
}

fn request_id() -> String {
    let mut bytes = [0u8; 16];
    rand::rng().fill(&mut bytes);
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn looks_like_github_token(token: &str) -> bool {
    token.starts_with("gho_")
        || token.starts_with("ghu_")
        || token.starts_with("ghp_")
        || token.starts_with("github_pat_")
        || LEGACY_TOKEN_PATTERN.is_match(token)
}

fn find_oauth_token(v: &Value) -> Option<String> {
    match v {
        Value::String(s) if looks_like_github_token(s) => Some(s.clone()),
        Value::Array(items) => items.iter().find_map(find_oauth_token),
        Value::Object(map) => ["authTokens", "loggedInUsers"]
            .iter()
            .find_map(|key| map.get(*key).and_then(find_oauth_token)),
        _ => None,
    }
}

fn redact(s: &str) -> String {
    let mut out = s.to_string();
    for re in TOKEN_PATTERNS.iter() {
        out = re.replace_all(&out, "[redacted]").into_owned();
    }
    for secret in KNOWN_SECRETS.lock().expect("known secrets poisoned").iter() {
        if !secret.is_empty() {
            out = out.replace(secret, "[redacted]");
        }
    }
    provider_redact(&out)
}

#[cfg(test)]
fn remember_local_secret(secret: &str) {
    let secret = secret.trim();
    if secret.len() < 16 {
        return;
    }
    remember_secret(secret);
    let mut known = KNOWN_SECRETS.lock().expect("known secrets poisoned");
    if !known.iter().any(|existing| existing == secret) {
        known.push(secret.to_string());
    }
}

fn copilot_access_message(status: u16) -> &'static str {
    match status {
        401 => "GitHub rejected the token (expired or revoked): sign in again",
        404 => {
            "this GitHub account has no Copilot access (no seat or plan): sign in with a GitHub account that has Copilot"
        }
        _ => {
            "this token is not Copilot-enabled (tokens from gh auth login and ordinary personal access tokens never are): sign in with GitHub so Hive holds a Copilot-enabled login"
        }
    }
}

fn sleep(cancel: &CancelToken, d: Duration) -> Result<()> {
    if d.is_zero() {
        cancel.check()
    } else {
        thread::sleep(d);
        cancel.check()
    }
}

#[derive(Debug)]
struct NotLoggedInDetail {
    msg: String,
    source: hive_provider::NotLoggedInError,
}

impl NotLoggedInDetail {
    fn new(msg: &str) -> Self {
        Self {
            msg: msg.to_string(),
            source: err_not_logged_in(),
        }
    }
}

impl fmt::Display for NotLoggedInDetail {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "not logged in: {}", self.msg)
    }
}

impl std::error::Error for NotLoggedInDetail {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.source)
    }
}

fn not_logged_in_reason(err: &anyhow::Error) -> String {
    if let Some(detail) = err
        .chain()
        .find_map(|e| e.downcast_ref::<NotLoggedInDetail>())
    {
        return detail.msg.trim().to_string();
    }
    let rendered = err.to_string();
    rendered
        .trim()
        .strip_prefix("not logged in")
        .unwrap_or_else(|| rendered.trim())
        .trim_start_matches(':')
        .trim()
        .to_string()
}

fn github_base() -> String {
    GITHUB_BASE.read().expect("github base poisoned").clone()
}

fn oauth_base() -> String {
    OAUTH_BASE.read().expect("oauth base poisoned").clone()
}

fn api_base() -> String {
    API_BASE.read().expect("api base poisoned").clone()
}

fn chat_retry_backoffs() -> Vec<Duration> {
    CHAT_RETRY_BACKOFFS
        .read()
        .expect("chat retry backoffs poisoned")
        .clone()
}

/// What is left of the caller's deadline, so one HTTP request stops when the
/// caller stops waiting instead of at the client's own (longer) timeout.
/// `None` when the caller set no deadline; never zero, so reqwest still
/// fails the request rather than waiting without a bound.
fn request_timeout(cancel: &CancelToken) -> Option<Duration> {
    cancel.deadline().map(|at| {
        at.saturating_duration_since(std::time::Instant::now())
            .max(Duration::from_millis(1))
    })
}

/// The error for a request that failed to send: a stall past the caller's
/// deadline is the caller's cancel, not a network fault worth retrying.
fn send_error(cancel: &CancelToken, err: &reqwest::Error) -> anyhow::Error {
    if cancel.is_cancelled() {
        return anyhow::Error::from(hive_provider::CancelledError);
    }
    provider_error_new(0, "network", &err.to_string(), true).into()
}

fn format_duration(d: Duration) -> String {
    if d.as_secs() > 0 && d.subsec_nanos() == 0 {
        format!("{}s", d.as_secs())
    } else {
        format!("{}ms", d.as_millis())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hive_provider::{Tool, ToolCall, is_not_logged_in, provider_error};
    use hive_testutil::httptest::{Request as HttpRequest, Response as HttpResponse, Server};
    use serde_json::json;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicI32, Ordering};

    fn cancel() -> CancelToken {
        CancelToken::new()
    }

    static TEST_MUTEX: LazyLock<Mutex<()>> = LazyLock::new(|| Mutex::new(()));

    fn test_serial() -> std::sync::MutexGuard<'static, ()> {
        TEST_MUTEX.lock().unwrap()
    }

    #[test]
    fn device_flow_begin_pending_slow_down_complete() {
        let _serial = test_serial();
        let poll = Arc::new(AtomicI32::new(0));
        let poll2 = poll.clone();
        let srv = Server::new(move |req| match req.path() {
            "/login/device/code" => {
                assert_eq!(req.header("accept"), Some("application/json"));
                HttpResponse::json(
                    200,
                    &json!({
                        "device_code": "dev-1",
                        "user_code": "ABCD-EFGH",
                        "verification_uri": "https://example.test/device",
                        "interval": 2,
                        "expires_in": 900
                    }),
                )
            }
            "/login/oauth/access_token" => match poll2.fetch_add(1, Ordering::SeqCst) + 1 {
                1 => HttpResponse::json(200, &json!({"error": "authorization_pending"})),
                2 => HttpResponse::json(200, &json!({"error": "slow_down"})),
                _ => HttpResponse::json(
                    200,
                    &json!({"access_token": "gho_abcdefghijklmnopqrstuvwxyz"}),
                ),
            },
            "/user" => {
                assert_eq!(
                    req.header("authorization"),
                    Some("token gho_abcdefghijklmnopqrstuvwxyz")
                );
                HttpResponse::json(200, &json!({"login": "octocat"}))
            }
            "/copilot_internal/v2/token" => HttpResponse::json(
                200,
                &json!({
                    "token": "tid=device;exp=9999999999;",
                    "expires_at": (Utc::now() + ChronoDuration::hours(1)).timestamp(),
                    "endpoints": {"api": srv_url(req)},
                    "sku": "pro"
                }),
            ),
            path => panic!("unexpected path {path}"),
        });
        let cleanup = reset_globals(&srv.url(), &srv.url(), &srv.url());

        let home = tempfile::tempdir().unwrap();
        let p = new_test_provider(home.path().to_string_lossy().as_ref(), None);
        let flow = p
            .as_device_login()
            .unwrap()
            .begin_device_login(&cancel())
            .unwrap();
        assert_eq!(flow.device_code, "dev-1");
        assert_eq!(flow.user_code, "ABCD-EFGH");
        assert_eq!(flow.interval, 2);
        assert_eq!(flow.expires_in, 900);
        let (state, _) = p
            .as_device_login()
            .unwrap()
            .poll_device_login(&cancel(), &flow.device_code)
            .unwrap();
        assert_eq!(state, DEVICE_PENDING);
        let (state, _) = p
            .as_device_login()
            .unwrap()
            .poll_device_login(&cancel(), &flow.device_code)
            .unwrap();
        assert_eq!(state, DEVICE_SLOW_DOWN);
        let (state, login) = p
            .as_device_login()
            .unwrap()
            .poll_device_login(&cancel(), &flow.device_code)
            .unwrap();
        assert_eq!(state, DEVICE_COMPLETE);
        assert!(login.logged_in);
        assert_eq!(login.user, "octocat");
        assert_eq!(login.source, "device login");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let info = fs::metadata(home.path().join("private/providers/copilot.json")).unwrap();
            assert_eq!(info.permissions().mode() & 0o777, 0o600);
            let dir = fs::metadata(home.path().join("private/providers")).unwrap();
            assert_eq!(dir.permissions().mode() & 0o777, 0o700);
        }
        cleanup();
    }

    #[test]
    fn token_exchange_cache_and_chat_refresh_on401() {
        let _serial = test_serial();
        let exchanges = Arc::new(AtomicI32::new(0));
        let chats = Arc::new(AtomicI32::new(0));
        let e2 = exchanges.clone();
        let c2 = chats.clone();
        let srv = Server::new(move |req| match req.path() {
            "/copilot_internal/v2/token" => {
                let n = e2.fetch_add(1, Ordering::SeqCst) + 1;
                HttpResponse::json(
                    200,
                    &json!({
                        "token": if n == 1 { "tid=one;exp=999;" } else { "tid=two;exp=999;" },
                        "expires_at": (Utc::now() + ChronoDuration::hours(1)).timestamp(),
                        "endpoints": {"api": srv_url(req)}
                    }),
                )
            }
            "/chat/completions" => {
                let n = c2.fetch_add(1, Ordering::SeqCst) + 1;
                if n == 1 {
                    assert_eq!(req.header("authorization"), Some("Bearer tid=one;exp=999;"));
                    return HttpResponse::json(
                        401,
                        &json!({"error": {"code": "bad_token", "message": "no"}}),
                    );
                }
                assert_eq!(req.header("authorization"), Some("Bearer tid=two;exp=999;"));
                HttpResponse::json(200, &chat_content("chatcmpl-1", "gpt-4.1", "ok"))
            }
            path => panic!("unexpected path {path}"),
        });
        let cleanup = reset_globals(&srv.url(), &srv.url(), &srv.url());
        let p = new_test_provider(
            temp_path().to_string_lossy().as_ref(),
            Some(BTreeMap::from([(
                "COPILOT_GITHUB_TOKEN".to_string(),
                "gho_abcdefghijklmnopqrstuvwxyz".to_string(),
            )])),
        );
        let resp = p
            .chat(
                &cancel(),
                Request {
                    model: "gpt-4.1".to_string(),
                    messages: vec![Message {
                        role: Role::User,
                        content: "hi".to_string(),
                        tool_calls: Vec::new(),
                        tool_call_id: String::new(),
                        name: String::new(),
                        images: Vec::new(),
                    }],
                    ..Request::default()
                },
            )
            .unwrap();
        assert_eq!(resp.message.unwrap().content, "ok");
        assert_eq!(exchanges.load(Ordering::SeqCst), 2);
        assert_eq!(chats.load(Ordering::SeqCst), 2);
        p.session_token(&cancel(), "gho_abcdefghijklmnopqrstuvwxyz", false)
            .unwrap();
        assert_eq!(exchanges.load(Ordering::SeqCst), 2);
        cleanup();
    }

    #[test]
    fn chat_request_mapping_response_tool_calls_and_initiator() {
        let _serial = test_serial();
        let seen = Arc::new(Mutex::new((String::new(), Value::Null)));
        let seen2 = seen.clone();
        let srv = copilot_test_server(move |req| {
            let mut guard = seen2.lock().unwrap();
            guard.0 = req.header("x-initiator").unwrap_or_default().to_string();
            guard.1 = req.json().unwrap();
            HttpResponse::json(
                200,
                &json!({
                    "id": "req-1",
                    "model": "gpt-4.1",
                    "choices": [{"finish_reason": "tool_calls", "message": {
                        "role": "assistant",
                        "content": null,
                        "tool_calls": [{"id": "call-2", "type": "function", "function": {"name": "lookup", "arguments": "{\"id\":2}"}}]
                    }}],
                    "usage": {"prompt_tokens": 11, "completion_tokens": 7}
                }),
            )
        });
        let p = new_test_provider(
            tempfile::tempdir()
                .unwrap()
                .path()
                .to_string_lossy()
                .as_ref(),
            Some(env_token()),
        );
        let resp = p
            .chat(
                &cancel(),
                Request {
                    model: "gpt-4.1".to_string(),
                    messages: vec![
                        msg(Role::User, "use a tool"),
                        Message {
                            role: Role::Assistant,
                            tool_calls: vec![ToolCall {
                                id: "call-1".to_string(),
                                name: "lookup".to_string(),
                                arguments: "{\"id\":1}".to_string(),
                            }],
                            ..Message::new(Role::Assistant)
                        },
                        Message {
                            role: Role::Tool,
                            content: "{\"ok\":true}".to_string(),
                            tool_call_id: "call-1".to_string(),
                            name: "lookup".to_string(),
                            tool_calls: Vec::new(),
                            images: Vec::new(),
                        },
                    ],
                    tools: vec![Tool {
                        name: "lookup".to_string(),
                        description: "Looks up an item.".to_string(),
                        parameters: json!({"type": "object"}),
                    }],
                    max_tokens: 42,
                    temperature: Some(0.2),
                    ..Request::default()
                },
            )
            .unwrap();
        let guard = seen.lock().unwrap();
        assert_eq!(guard.0, "agent");
        assert_eq!(guard.1["tool_choice"], "auto");
        assert_eq!(guard.1["stream"], false);
        assert_eq!(guard.1["max_tokens"], 42);
        assert_eq!(guard.1["tools"][0]["type"], "function");
        assert!(
            guard.1.get("reasoning_effort").is_none(),
            "no effort asked, none sent"
        );
        let call = &guard.1["messages"][1]["tool_calls"][0];
        assert_eq!(call["id"], "call-1");
        assert_eq!(call["function"]["name"], "lookup");
        assert_eq!(call["function"]["arguments"], "{\"id\":1}");
        assert_eq!(guard.1["messages"][2]["tool_call_id"], "call-1");
        assert_eq!(guard.1["messages"][2]["name"], "lookup");
        drop(guard);
        assert_eq!(resp.finish_reason, "tool_calls");
        assert_eq!(resp.request_id, "req-1");
        assert_eq!(resp.model, "gpt-4.1");
        let calls = resp.message.unwrap().tool_calls;
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].name, "lookup");
        assert_eq!(calls[0].arguments, "{\"id\":2}");
        assert_eq!(resp.usage.prompt_tokens, 11);
        assert_eq!(resp.usage.completion_tokens, 7);
        drop(srv);
    }

    #[test]
    fn a_refused_reasoning_effort_is_stepped_down_once_and_remembered_for_the_model() {
        let _serial = test_serial();
        let efforts = Arc::new(Mutex::new(Vec::<String>::new()));
        let seen = efforts.clone();
        let srv = copilot_test_server(move |req| {
            let body: Value = req.json().unwrap();
            let effort = body["reasoning_effort"]
                .as_str()
                .unwrap_or_default()
                .to_string();
            seen.lock().unwrap().push(effort.clone());
            if effort == "xhigh" && body["model"] == "kimi-k3" {
                return HttpResponse::json(
                    400,
                    &json!({"error": {"code": "invalid_request_error", "message": "reasoning_effort \"xhigh\" is not supported by model kimi-k3; supported values: [low high max]"}}),
                );
            }
            HttpResponse::json(200, &chat_content("chatcmpl-1", "kimi-k3", "ok"))
        });
        let p = new_test_provider(
            tempfile::tempdir()
                .unwrap()
                .path()
                .to_string_lossy()
                .as_ref(),
            Some(env_token()),
        );
        let ask = || Request {
            model: "kimi-k3".to_string(),
            messages: vec![msg(Role::User, "hi")],
            reasoning: "xhigh".to_string(),
            ..Request::default()
        };
        let resp = p.chat(&cancel(), ask()).unwrap();
        assert_eq!(resp.message.unwrap().content, "ok");
        assert_eq!(*efforts.lock().unwrap(), ["xhigh", "high"]);
        // The next call for the model sends the stepped-down effort at once.
        p.chat(&cancel(), ask()).unwrap();
        assert_eq!(*efforts.lock().unwrap(), ["xhigh", "high", "high"]);
        // Another model still asks for what the owner chose.
        p.chat(
            &cancel(),
            Request {
                model: "gpt-5".to_string(),
                ..ask()
            },
        )
        .unwrap();
        assert_eq!(
            efforts.lock().unwrap().last().map(String::as_str),
            Some("xhigh")
        );
        drop(srv);
    }

    #[test]
    fn request_json_carries_reasoning_effort_only_when_asked() {
        let quiet = open_ai_request(&Request {
            model: "gpt-4.1".to_string(),
            ..Request::default()
        });
        let got = serde_json::to_value(quiet).unwrap();
        assert!(got.get("reasoning_effort").is_none(), "{got}");
        let thinking = open_ai_request(&Request {
            model: "o4-mini".to_string(),
            reasoning: "medium".to_string(),
            ..Request::default()
        });
        let got = serde_json::to_value(thinking).unwrap();
        assert_eq!(got["reasoning_effort"], "medium");
    }

    #[test]
    fn request_serializes_images_as_content_parts() {
        // Text plus image becomes text + image_url content parts.
        let req = open_ai_request(&Request {
            model: "gpt-4o".to_string(),
            messages: vec![Message {
                role: Role::User,
                content: "what is in this image?".to_string(),
                images: vec![ImageContent {
                    media_type: "image/png".to_string(),
                    data: "aGVsbG8=".to_string(),
                }],
                ..Default::default()
            }],
            ..Default::default()
        });
        let v = serde_json::to_value(&req).expect("request serializes");
        assert_eq!(
            v["messages"][0]["content"],
            json!([
                { "type": "text", "text": "what is in this image?" },
                { "type": "image_url", "image_url": { "url": "data:image/png;base64,aGVsbG8=" } }
            ])
        );
        // An image-only message keeps content as just the image parts.
        let req = open_ai_request(&Request {
            model: "gpt-4o".to_string(),
            messages: vec![Message {
                role: Role::User,
                images: vec![ImageContent {
                    media_type: "image/jpeg".to_string(),
                    data: "AAEC".to_string(),
                }],
                ..Default::default()
            }],
            ..Default::default()
        });
        let v = serde_json::to_value(&req).expect("request serializes");
        assert_eq!(
            v["messages"][0]["content"],
            json!([
                { "type": "image_url", "image_url": { "url": "data:image/jpeg;base64,AAEC" } }
            ])
        );
        // Text-only messages keep the plain string content.
        let req = open_ai_request(&Request {
            model: "gpt-4o".to_string(),
            messages: vec![Message {
                role: Role::User,
                content: "hi".to_string(),
                ..Default::default()
            }],
            ..Default::default()
        });
        let v = serde_json::to_value(&req).expect("request serializes");
        assert_eq!(v["messages"][0]["content"], json!("hi"));
    }

    #[test]
    fn chat_plain_content_and_user_initiator() {
        let _serial = test_serial();
        let saw = Arc::new(Mutex::new(String::new()));
        let saw2 = saw.clone();
        let srv = copilot_test_server(move |req| {
            *saw2.lock().unwrap() = req.header("X-Initiator").unwrap_or_default().to_string();
            HttpResponse::json(200, &chat_content("req-2", "gpt-4.1", "plain"))
        });
        let env = BTreeMap::from([(
            "COPILOT_GITHUB_TOKEN".to_string(),
            "gho_abcdefghijklmnopqrstuvwxyz".to_string(),
        )]);
        let p = new_test_provider(
            tempfile::tempdir()
                .unwrap()
                .path()
                .to_string_lossy()
                .as_ref(),
            Some(env),
        );
        let resp = p
            .chat(
                &cancel(),
                Request {
                    model: "gpt-4.1".to_string(),
                    messages: vec![msg(Role::User, "hello")],
                    ..Request::default()
                },
            )
            .unwrap();
        assert_eq!(*saw.lock().unwrap(), "user");
        assert_eq!(resp.message.unwrap().content, "plain");
        assert_eq!(resp.finish_reason, "stop");
        // A conversation-title side call ends on a user message too, but
        // it is Hive's own doing, not the person's.
        p.chat(
            &cancel(),
            Request {
                model: "gpt-4.1".to_string(),
                messages: vec![msg(Role::User, "name this")],
                initiator: hive_provider::TITLE_INITIATOR.to_string(),
                ..Request::default()
            },
        )
        .unwrap();
        assert_eq!(*saw.lock().unwrap(), "agent");
        // So is the call that asks what a Work session's exchange taught.
        *saw.lock().unwrap() = String::new();
        p.chat(
            &cancel(),
            Request {
                model: "gpt-4.1".to_string(),
                messages: vec![msg(Role::User, "what did this teach")],
                initiator: hive_provider::LEARN_INITIATOR.to_string(),
                ..Request::default()
            },
        )
        .unwrap();
        assert_eq!(*saw.lock().unwrap(), "agent");
        drop(srv);
    }

    #[test]
    fn chat_stream_streams_text_then_steps_down_when_the_api_complains() {
        let _serial = test_serial();
        let bodies = Arc::new(Mutex::new(Vec::<Value>::new()));
        let bodies2 = bodies.clone();
        let srv = copilot_test_server(move |req| {
            let body = req.json().unwrap();
            let with_options = body.get("stream_options").is_some();
            let streamed = body["stream"] == true;
            let n = {
                let mut b = bodies2.lock().unwrap();
                b.push(body);
                b.len()
            };
            match (n, with_options, streamed) {
                // First call: streams with usage, as asked.
                (1, true, true) => {
                    assert_eq!(req.header("Accept"), Some("text/event-stream"));
                    let chunks = [
                        json!({"id":"c1","model":"gpt-4.1","choices":[{"index":0,"delta":{"role":"assistant","content":"Hi "}}]}),
                        json!({"choices":[{"index":0,"delta":{"content":"there"},"finish_reason":"stop"}]}),
                        json!({"choices":[],"usage":{"prompt_tokens":3,"completion_tokens":2}}),
                    ];
                    let mut text = String::new();
                    for c in chunks {
                        text.push_str(&format!("data: {c}\n\n"));
                    }
                    text.push_str("data: [DONE]\n\n");
                    HttpResponse::new(200)
                        .header("Content-Type", "text/event-stream")
                        .body(text.into_bytes())
                }
                // Later: the API has stopped liking stream_options.
                (_, true, true) => HttpResponse::json(
                    400,
                    &json!({"error": {"message": "unknown field stream_options", "code": "invalid_request"}}),
                ),
                (_, false, true) => {
                    let text = format!(
                        "data: {}\n\ndata: [DONE]\n\n",
                        json!({"id":"c2","model":"gpt-4.1","choices":[{"index":0,"delta":{"content":"plain stream"},"finish_reason":"stop"}]})
                    );
                    HttpResponse::new(200)
                        .header("Content-Type", "text/event-stream")
                        .body(text.into_bytes())
                }
                _ => HttpResponse::json(200, &chat_content("c3", "gpt-4.1", "whole")),
            }
        });
        let env = BTreeMap::from([(
            "COPILOT_GITHUB_TOKEN".to_string(),
            "gho_abcdefghijklmnopqrstuvwxyz".to_string(),
        )]);
        let p = new_test_provider(
            tempfile::tempdir()
                .unwrap()
                .path()
                .to_string_lossy()
                .as_ref(),
            Some(env),
        );
        let req = Request {
            model: "gpt-4.1".to_string(),
            messages: vec![msg(Role::User, "hello")],
            ..Request::default()
        };
        let mut shown: Vec<String> = Vec::new();
        let resp = p
            .chat_stream(&cancel(), req.clone(), &mut |t| shown.push(t.to_string()))
            .unwrap();
        assert_eq!(shown, vec!["Hi ", "there"]);
        assert_eq!(resp.message.unwrap().content, "Hi there");
        assert_eq!(resp.usage.completion_tokens, 2);
        assert_eq!(resp.finish_reason, "stop");

        let mut shown = String::new();
        let resp = p
            .chat_stream(&cancel(), req.clone(), &mut |t| shown.push_str(t))
            .unwrap();
        assert_eq!(shown, "plain stream");
        assert_eq!(resp.message.unwrap().content, "plain stream");
        assert_eq!(
            p.inner.lock().unwrap().stream_mode,
            StreamMode::Plain,
            "stream_options was dropped, streaming kept"
        );
        let shape: Vec<(bool, bool)> = bodies
            .lock()
            .unwrap()
            .iter()
            .map(|b| (b["stream"] == true, b.get("stream_options").is_some()))
            .collect();
        assert_eq!(shape, vec![(true, true), (true, true), (true, false)]);
        // A plain chat call never streams.
        let resp = p.chat(&cancel(), req).unwrap();
        assert_eq!(resp.message.unwrap().content, "whole");
        assert_eq!(bodies.lock().unwrap().last().unwrap()["stream"], false);
        drop(srv);
    }

    #[test]
    fn a_streamed_reply_cut_before_its_finish_reason_is_asked_for_again() {
        let _serial = test_serial();
        let restore = shorten_chat_retry_backoffs(vec![Duration::ZERO, Duration::ZERO]);
        // The gateway closes the first body between two chunks of a tool
        // call: no finish reason, no [DONE], arguments cut mid-object (the
        // shape of a real conversation's last message). The second body is
        // whole. The caller sees one request fail and nothing of the
        // partial message; the whole reply comes back.
        let calls = Arc::new(AtomicI32::new(0));
        let calls2 = calls.clone();
        let logs = Arc::new(Mutex::new(Vec::<String>::new()));
        let srv = copilot_test_server(move |req| {
            assert_eq!(req.header("Accept"), Some("text/event-stream"));
            let n = calls2.fetch_add(1, Ordering::SeqCst);
            let head = json!({"id":"c1","model":"claude-fable-5.1","choices":[{"index":0,"delta":{"role":"assistant","tool_calls":[{"index":0,"id":"toolu_01D9XWUQtuVBTWixzvum3zYd","type":"function","function":{"name":"edit","arguments":""}}]},"finish_reason":null}]});
            let mut text = format!("data: {head}\n\n");
            if n == 0 {
                let cut = json!({"choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"function":{"arguments":"{\"path\": \"AGENTS.md\", \"replace\": \"  with the GitHub noreply address.\\n\\n## Rollback Planning\""}}]},"finish_reason":null}]});
                text.push_str(&format!("data: {cut}\n\n"));
            } else {
                let whole = json!({"choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"function":{"arguments":"{\"path\": \"AGENTS.md\", \"replace\": \"old\", \"with\": \"new\"}"}}]},"finish_reason":"tool_calls"}]});
                text.push_str(&format!("data: {whole}\n\ndata: [DONE]\n\n"));
            }
            HttpResponse::new(200)
                .header("Content-Type", "text/event-stream")
                .body(text.into_bytes())
        });
        let logs2 = logs.clone();
        let env = Arc::new(env_token());
        let p = Copilot::new(Options {
            home: tempfile::tempdir()
                .unwrap()
                .path()
                .to_string_lossy()
                .into_owned(),
            http: Some(
                reqwest::blocking::Client::builder()
                    .timeout(Duration::from_secs(5))
                    .build()
                    .unwrap(),
            ),
            env: Some(Arc::new(move |key| {
                env.get(key).cloned().unwrap_or_default()
            })),
            log: Some(Arc::new(move |line| {
                logs2.lock().unwrap().push(line.to_string())
            })),
            ..Options::default()
        })
        .unwrap();
        let mut shown = String::new();
        let resp = p
            .chat_stream(
                &cancel(),
                Request {
                    model: "claude-fable-5.1".to_string(),
                    messages: vec![msg(Role::User, "fix AGENTS.md")],
                    ..Request::default()
                },
                &mut |t| shown.push_str(t),
            )
            .unwrap();
        assert!(shown.is_empty());
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        assert_eq!(resp.finish_reason, "tool_calls");
        let msg = resp.message.unwrap();
        assert_eq!(msg.tool_calls.len(), 1);
        assert_eq!(msg.tool_calls[0].name, "edit");
        assert_eq!(
            msg.tool_calls[0].arguments,
            "{\"path\": \"AGENTS.md\", \"replace\": \"old\", \"with\": \"new\"}"
        );
        assert_eq!(
            p.inner.lock().unwrap().stream_mode,
            StreamMode::WithUsage,
            "a cut stream is not a refusal to stream"
        );
        let logs = logs.lock().unwrap();
        assert!(
            logs.iter().any(|l| l.contains("copilot chat retry in")
                && l.contains("the reply ended before it was whole: no finish reason arrived")),
            "{logs:?}"
        );
        drop(srv);
        restore();
    }

    #[test]
    fn chat_retries_session_token_network_error_then_succeeds() {
        let _serial = test_serial();
        let restore = shorten_chat_retry_backoffs(vec![Duration::ZERO, Duration::ZERO]);
        let token_calls = Arc::new(AtomicI32::new(0));
        let calls2 = token_calls.clone();
        let srv = Server::new(move |req| match req.path() {
            "/copilot_internal/v2/token" => {
                if calls2.fetch_add(1, Ordering::SeqCst) == 0 {
                    panic!("temporary dns failure");
                }
                HttpResponse::json(
                    200,
                    &json!({
                        "token": "tid=tokenretry;exp=999;",
                        "expires_at": (Utc::now() + ChronoDuration::hours(1)).timestamp(),
                        "endpoints": {"api": srv_url(req)}
                    }),
                )
            }
            "/chat/completions" => {
                HttpResponse::json(200, &chat_content("req-token-retry", "gpt-4.1", "ok"))
            }
            path => panic!("unexpected path {path}"),
        });
        let cleanup = reset_globals(&srv.url(), &srv.url(), &srv.url());
        let logs = Arc::new(Mutex::new(Vec::<String>::new()));
        let logs2 = logs.clone();
        let env = Arc::new(env_token());
        let p = Copilot::new(Options {
            home: tempfile::tempdir()
                .unwrap()
                .path()
                .to_string_lossy()
                .into_owned(),
            http: Some(
                reqwest::blocking::Client::builder()
                    .timeout(Duration::from_secs(5))
                    .build()
                    .unwrap(),
            ),
            env: Some(Arc::new(move |key| {
                env.get(key).cloned().unwrap_or_default()
            })),
            log: Some(Arc::new(move |line| {
                logs2.lock().unwrap().push(line.to_string())
            })),
            ..Options::default()
        })
        .unwrap();
        let resp = p
            .chat(
                &cancel(),
                Request {
                    model: "gpt-4.1".to_string(),
                    messages: vec![msg(Role::User, "hi")],
                    ..Request::default()
                },
            )
            .unwrap();
        assert_eq!(resp.message.unwrap().content, "ok");
        assert_eq!(token_calls.load(Ordering::SeqCst), 2);
        assert!(
            logs.lock()
                .unwrap()
                .iter()
                .any(|line| line.contains("copilot session token retry in")),
            "missing retry log: {:?}",
            logs.lock().unwrap()
        );
        cleanup();
        restore();
    }

    #[test]
    fn chat_token_unauthorized_returns_not_logged_in_without_retry() {
        let _serial = test_serial();
        let token_calls = Arc::new(AtomicI32::new(0));
        let calls2 = token_calls.clone();
        let srv = Server::new(move |req| {
            assert_eq!(req.path(), "/copilot_internal/v2/token");
            calls2.fetch_add(1, Ordering::SeqCst);
            HttpResponse::json(401, &json!({"message": "Bad credentials", "status": "401"}))
        });
        let cleanup = reset_globals(&srv.url(), &srv.url(), &srv.url());
        let p = new_test_provider(
            tempfile::tempdir()
                .unwrap()
                .path()
                .to_string_lossy()
                .as_ref(),
            Some(env_token()),
        );
        let err = p
            .chat(
                &cancel(),
                Request {
                    model: "gpt-4.1".to_string(),
                    messages: vec![msg(Role::User, "hi")],
                    ..Request::default()
                },
            )
            .unwrap_err();
        assert!(is_not_logged_in(&err));
        assert_eq!(token_calls.load(Ordering::SeqCst), 1);
        cleanup();
    }

    #[test]
    fn chat_network_error_retries_through_backoff_limit() {
        let _serial = test_serial();
        let backoffs = vec![
            Duration::ZERO,
            Duration::ZERO,
            Duration::ZERO,
            Duration::ZERO,
        ];
        let restore = shorten_chat_retry_backoffs(backoffs.clone());
        let chat_calls = Arc::new(AtomicI32::new(0));
        let cc2 = chat_calls.clone();
        let srv = Server::new(move |req| match req.path() {
            "/copilot_internal/v2/token" => HttpResponse::json(
                200,
                &json!({
                    "token": "tid=chatretry;exp=999;",
                    "expires_at": (Utc::now() + ChronoDuration::hours(1)).timestamp(),
                    "endpoints": {"api": srv_url(req)}
                }),
            ),
            "/chat/completions" => {
                cc2.fetch_add(1, Ordering::SeqCst);
                panic!("temporary chat dns failure");
            }
            path => panic!("unexpected path {path}"),
        });
        let cleanup = reset_globals(&srv.url(), &srv.url(), &srv.url());
        let p = new_test_provider(
            tempfile::tempdir()
                .unwrap()
                .path()
                .to_string_lossy()
                .as_ref(),
            Some(env_token()),
        );
        let err = p
            .chat(
                &cancel(),
                Request {
                    model: "gpt-4.1".to_string(),
                    messages: vec![msg(Role::User, "hi")],
                    ..Request::default()
                },
            )
            .unwrap_err();
        let perr = provider_error(&err).unwrap();
        assert!(perr.retryable);
        assert_eq!(perr.code, "network");
        assert_eq!(chat_calls.load(Ordering::SeqCst), backoffs.len() as i32 + 1);
        cleanup();
        restore();
    }

    #[test]
    fn chat429_retry_after_and400_model_error() {
        let _serial = test_serial();
        let restore = shorten_chat_retry_backoffs(vec![Duration::ZERO]);
        let rate_calls = Arc::new(AtomicI32::new(0));
        let rc2 = rate_calls.clone();
        let srv = copilot_test_server(move |_req| {
            if rc2.fetch_add(1, Ordering::SeqCst) == 0 {
                return HttpResponse::json(
                    429,
                    &json!({"error": {"type": "rate_limit", "message": "slow down"}}),
                )
                .header("Retry-After", "0");
            }
            HttpResponse::json(200, &chat_content("req-3", "gpt-4.1", "retried"))
        });
        let p = new_test_provider(
            tempfile::tempdir()
                .unwrap()
                .path()
                .to_string_lossy()
                .as_ref(),
            Some(env_token()),
        );
        let resp = p
            .chat(
                &cancel(),
                Request {
                    model: "gpt-4.1".to_string(),
                    messages: vec![msg(Role::User, "hi")],
                    ..Request::default()
                },
            )
            .unwrap();
        assert_eq!(resp.message.unwrap().content, "retried");
        assert_eq!(rate_calls.load(Ordering::SeqCst), 2);
        drop(srv);

        let model_calls = Arc::new(AtomicI32::new(0));
        let mc2 = model_calls.clone();
        let srv2 = copilot_test_server(move |_req| {
            mc2.fetch_add(1, Ordering::SeqCst);
            HttpResponse::json(
                400,
                &json!({"error": {"code": "bad_model", "message": "model no-such-model is not available"}}),
            )
        });
        let p2 = new_test_provider(
            tempfile::tempdir()
                .unwrap()
                .path()
                .to_string_lossy()
                .as_ref(),
            Some(env_token()),
        );
        let err = p2
            .chat(
                &cancel(),
                Request {
                    model: "no-such-model".to_string(),
                    messages: vec![msg(Role::User, "hi")],
                    ..Request::default()
                },
            )
            .unwrap_err();
        let perr = provider_error(&err).unwrap();
        assert!(!perr.retryable);
        assert!(perr.message.contains("no-such-model"));
        assert_eq!(model_calls.load(Ordering::SeqCst), 1);
        drop(srv2);
        restore();
    }

    #[test]
    fn models_filtering_mapping_sorting_and_cache() {
        let _serial = test_serial();
        let calls = Arc::new(AtomicI32::new(0));
        let c2 = calls.clone();
        let srv = Server::new(move |req| match req.path() {
            "/copilot_internal/v2/token" => HttpResponse::json(
                200,
                &json!({
                    "token": "tid=models;exp=999;",
                    "expires_at": (Utc::now() + ChronoDuration::hours(1)).timestamp(),
                    "endpoints": {"api": srv_url(req)}
                }),
            ),
            "/models" => {
                c2.fetch_add(1, Ordering::SeqCst);
                HttpResponse::json(
                    200,
                    &json!({"data": [
                        model_json("zeta", "Zeta", "Vendor", true, true, true, 2.0, 100, 10, None),
                        model_json("alpha", "Alpha", "Vendor", true, false, false, 0.0, 200, 20, Some(true)),
                        model_json("hidden", "Hidden", "Vendor", true, false, false, 0.0, 1, 1, Some(false)),
                        model_json("embed", "Embed", "Vendor", false, false, false, 0.0, 1, 1, None)
                    ]}),
                )
            }
            path => panic!("unexpected path {path}"),
        });
        let cleanup = reset_globals(&srv.url(), &srv.url(), &srv.url());
        let p = new_test_provider(
            tempfile::tempdir()
                .unwrap()
                .path()
                .to_string_lossy()
                .as_ref(),
            Some(env_token()),
        );
        let models = p.models(&cancel()).unwrap();
        assert_eq!(
            models,
            vec![
                Model {
                    id: "alpha".to_string(),
                    name: "Alpha".to_string(),
                    vendor: "Vendor".to_string(),
                    chat: true,
                    tool_calls: false,
                    vision: false,
                    premium: 0.0,
                    preview: false,
                    context_window: 200,
                    max_output: 20,
                    default: false,
                },
                Model {
                    id: "zeta".to_string(),
                    name: "Zeta".to_string(),
                    vendor: "Vendor".to_string(),
                    chat: true,
                    tool_calls: true,
                    vision: false,
                    premium: 2.0,
                    preview: true,
                    context_window: 100,
                    max_output: 10,
                    default: true,
                },
            ]
        );
        p.models(&cancel()).unwrap();
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        let catalog = p.model_catalog(&cancel()).unwrap();
        let rows: Vec<(&str, bool, &str)> = catalog
            .iter()
            .map(|m| (m.id.as_str(), m.available, m.reason.as_str()))
            .collect();
        assert_eq!(
            rows,
            vec![
                ("alpha", true, ""),
                ("zeta", true, ""),
                ("embed", false, "Not a chat model (embedding)"),
                ("hidden", false, "Not in Copilot's model picker"),
            ]
        );
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        cleanup();
    }

    #[test]
    fn the_catalog_names_why_a_listed_model_cannot_be_used() {
        let body: ModelsResponse = serde_json::from_value(json!({"data": [
            {"id": "on", "capabilities": {"type": "chat"}, "model_picker_enabled": true,
             "supported_endpoints": ["/chat/completions"], "policy": {"state": "enabled"}},
            {"id": "off", "capabilities": {"type": "chat"}, "model_picker_enabled": false,
             "supported_endpoints": ["/chat/completions"], "policy": {"state": "disabled"}},
            {"id": "new", "capabilities": {"type": "chat"}, "model_picker_enabled": false,
             "supported_endpoints": ["/chat/completions"], "policy": {"state": "unconfigured"}},
            {"id": "noapi", "capabilities": {"type": "chat"}, "model_picker_enabled": true,
             "supported_endpoints": ["/v1/somethingelse"]},
            {"id": "decide", "capabilities": {"type": "decisions"},
             "supported_endpoints": ["/v1/decisions"]}
        ]}))
        .unwrap();
        let listed = map_models(body);
        let picked: Vec<&str> = listed.models.iter().map(|m| m.id.as_str()).collect();
        let usable: Vec<&str> = listed
            .catalog
            .iter()
            .filter(|m| m.available)
            .map(|m| m.id.as_str())
            .collect();
        // Available in the catalog is exactly what agents may pick.
        assert_eq!(picked, usable);
        let why = |id: &str| {
            listed
                .catalog
                .iter()
                .find(|m| m.id == id)
                .map(|m| m.reason.clone())
        };
        assert_eq!(
            why("off").unwrap(),
            "Switched off in GitHub's Copilot settings"
        );
        assert_eq!(
            why("new").unwrap(),
            "Not switched on yet in GitHub's Copilot settings"
        );
        assert_eq!(why("noapi").unwrap(), "Served on no API Hive speaks");
        assert_eq!(why("decide"), None, "decision models are not chat picks");
    }

    #[test]
    fn models_stop_at_the_callers_deadline_when_the_api_stalls() {
        let _serial = test_serial();
        // The API accepts the connection and then never answers.
        let stalled = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let stalled_url = format!("http://{}", stalled.local_addr().unwrap());
        let (release, released) = std::sync::mpsc::channel::<()>();
        let hold = thread::spawn(move || {
            let held: Vec<_> = stalled.incoming().take(1).collect();
            let _ = released.recv_timeout(Duration::from_secs(10));
            drop(held);
        });
        let api = stalled_url.clone();
        let srv = Server::new(move |req| match req.path() {
            "/copilot_internal/v2/token" => HttpResponse::json(
                200,
                &json!({
                    "token": "tid=stall;exp=999;",
                    "expires_at": (Utc::now() + ChronoDuration::hours(1)).timestamp(),
                    "endpoints": {"api": api}
                }),
            ),
            path => panic!("unexpected path {path}"),
        });
        let cleanup = reset_globals(&srv.url(), &srv.url(), &srv.url());
        let p = new_test_provider(
            tempfile::tempdir()
                .unwrap()
                .path()
                .to_string_lossy()
                .as_ref(),
            Some(env_token()),
        );
        let started = std::time::Instant::now();
        let err = p
            .models(&cancel().with_timeout(Duration::from_secs(3)))
            .expect_err("a stalled /models must not produce a list");
        let took = started.elapsed();
        assert!(
            took < Duration::from_millis(4500),
            "models waited {took:?} past a 3s deadline: {err:#}"
        );
        assert!(
            err.downcast_ref::<hive_provider::CancelledError>()
                .is_some(),
            "a missed deadline reads as cancelled, not a network fault: {err:#}"
        );
        cleanup();
        drop(srv);
        release.send(()).unwrap();
        hold.join().unwrap();
    }

    /// TASK-148 item 6: the chat call itself takes the caller's deadline,
    /// as the model-list and token requests do. Before, a stalled
    /// /chat/completions waited for the client's own timeout (5s here) and
    /// the decide role's pass could only walk away from the thread.
    #[test]
    fn chat_stops_at_the_callers_deadline_when_the_api_stalls() {
        let _serial = test_serial();
        let (stalled_url, release, hold) = stalled_listener();
        let api = stalled_url.clone();
        let srv = Server::new(move |req| match req.path() {
            "/copilot_internal/v2/token" => HttpResponse::json(
                200,
                &json!({
                    "token": "tid=stall;exp=999;",
                    "expires_at": (Utc::now() + ChronoDuration::hours(1)).timestamp(),
                    "endpoints": {"api": api}
                }),
            ),
            path => panic!("unexpected path {path}"),
        });
        let cleanup = reset_globals(&srv.url(), &srv.url(), &srv.url());
        let p = new_test_provider(
            tempfile::tempdir()
                .unwrap()
                .path()
                .to_string_lossy()
                .as_ref(),
            Some(env_token()),
        );
        let started = std::time::Instant::now();
        let err = p
            .chat(
                &cancel().with_timeout(Duration::from_secs(2)),
                Request {
                    model: "gpt-4.1".to_string(),
                    messages: vec![Message {
                        role: Role::User,
                        content: "hi".to_string(),
                        ..Message::default()
                    }],
                    ..Request::default()
                },
            )
            .expect_err("a stalled chat must not produce an answer");
        let took = started.elapsed();
        cleanup();
        drop(srv);
        release.send(()).unwrap();
        hold.join().unwrap();
        assert!(
            took < Duration::from_millis(4000),
            "chat waited {took:?} past a 2s deadline: {err:#}"
        );
        assert!(
            err.downcast_ref::<hive_provider::CancelledError>()
                .is_some(),
            "a missed deadline reads as cancelled, not a network fault: {err:#}"
        );
    }

    /// A listener that accepts connections and never answers, held until
    /// the returned sender fires (or 10s pass).
    fn stalled_listener() -> (String, std::sync::mpsc::Sender<()>, thread::JoinHandle<()>) {
        let stalled = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", stalled.local_addr().unwrap());
        let (release, released) = std::sync::mpsc::channel::<()>();
        let hold = thread::spawn(move || {
            let held: Vec<_> = stalled.incoming().take(1).collect();
            let _ = released.recv_timeout(Duration::from_secs(10));
            drop(held);
        });
        (url, release, hold)
    }

    #[test]
    fn session_token_stops_at_the_callers_deadline() {
        let _serial = test_serial();
        // The token endpoint accepts the connection and never answers.
        let (stalled_url, release, hold) = stalled_listener();
        let cleanup = reset_globals(&stalled_url, &stalled_url, &stalled_url);
        let p = new_test_provider(
            tempfile::tempdir()
                .unwrap()
                .path()
                .to_string_lossy()
                .as_ref(),
            Some(env_token()),
        );
        let started = std::time::Instant::now();
        let err = p
            .session_token(
                &cancel().with_timeout(Duration::from_secs(3)),
                "gho_abcdefghijklmnopqrstuvwxyz",
                true,
            )
            .expect_err("a stalled token endpoint must not produce a token");
        let took = started.elapsed();
        cleanup();
        release.send(()).unwrap();
        hold.join().unwrap();
        assert!(
            took < Duration::from_millis(4500),
            "session_token waited {took:?} past a 3s deadline: {err:#}"
        );
        assert!(
            err.downcast_ref::<hive_provider::CancelledError>()
                .is_some(),
            "a missed deadline reads as cancelled, not a network fault: {err:#}"
        );
    }

    #[test]
    fn status_stops_at_the_callers_deadline_when_github_stalls() {
        let _serial = test_serial();
        // api.github.com accepts the connection and never answers.
        let (stalled_url, release, hold) = stalled_listener();
        let cleanup = reset_globals(&stalled_url, &stalled_url, &stalled_url);
        let p = new_test_provider(
            tempfile::tempdir()
                .unwrap()
                .path()
                .to_string_lossy()
                .as_ref(),
            Some(env_token()),
        );
        let started = std::time::Instant::now();
        let err = p
            .status(&cancel().with_timeout(Duration::from_secs(3)))
            .expect_err("a stalled /user must not produce a status");
        let took = started.elapsed();
        cleanup();
        release.send(()).unwrap();
        hold.join().unwrap();
        assert!(
            took < Duration::from_millis(4500),
            "status waited {took:?} past a 3s deadline: {err:#}"
        );
        assert!(
            err.downcast_ref::<hive_provider::CancelledError>()
                .is_some(),
            "a missed deadline reads as cancelled, not a network fault: {err:#}"
        );
    }

    #[test]
    fn redact_patterns_and_known_secrets() {
        let _serial = test_serial();
        let cleanup = reset_globals(
            "http://example.test",
            "http://example.test",
            "http://example.test",
        );
        remember_local_secret("0123456789abcdef0123456789abcdef01234567");
        let input = "gho_abcdefghijklmnopqrstuvwxyz github_pat_ABCDEFGHIJKLMNOPQRSTUVWXYZ_0123456789 aaaabbbbccccdddd.eeeeffffgggghhhh.iiiijjjjkkkkllll tid=abc123;exp=456; 0123456789abcdef0123456789abcdef01234567";
        let out = redact(input);
        assert!(!out.contains("gho_"));
        assert!(!out.contains("github_pat_"));
        assert!(!out.contains("aaaabbbb"));
        assert!(!out.contains("tid=abc123"));
        assert!(!out.contains("0123456789abcdef"));
        assert_eq!(out.matches("[redacted]").count(), 5);
        cleanup();
    }

    #[test]
    fn status_precedence_file_env_editor_none() {
        let _serial = test_serial();
        let user_calls = Arc::new(AtomicI32::new(0));
        let token_calls = Arc::new(AtomicI32::new(0));
        let exchange = Arc::new(Mutex::new(BTreeMap::<String, u16>::new()));
        let uc = user_calls.clone();
        let tc = token_calls.clone();
        let ex = exchange.clone();
        let srv = Server::new(move |req| {
            let token = req
                .header("authorization")
                .unwrap_or_default()
                .trim_start_matches("token ")
                .to_string();
            match req.path() {
                "/user" => {
                    uc.fetch_add(1, Ordering::SeqCst);
                    if token.contains("stale") {
                        return HttpResponse::json(
                            401,
                            &json!({"message": "Bad credentials", "status": "401"}),
                        );
                    }
                    HttpResponse::json(200, &json!({"login": "from-network"}))
                }
                "/copilot_internal/v2/token" => {
                    tc.fetch_add(1, Ordering::SeqCst);
                    let status = *ex.lock().unwrap().get(&token).unwrap_or(&200);
                    if status == 404 {
                        return HttpResponse::json(
                            status,
                            &json!({"message": "Not Found", "status": "404"}),
                        );
                    }
                    if status == 403 {
                        return HttpResponse::text(
                            status,
                            "403 Forbidden. For more on scraping GitHub ...",
                        );
                    }
                    HttpResponse::json(
                        200,
                        &json!({
                            "token": "tid=status;exp=999;",
                            "expires_at": (Utc::now() + ChronoDuration::hours(1)).timestamp(),
                            "sku": "copilot_for_business_seat"
                        }),
                    )
                }
                path => panic!("unexpected path {path}"),
            }
        });
        let cleanup = reset_globals(&srv.url(), &srv.url(), &srv.url());
        let home = tempfile::tempdir().unwrap();
        let p = new_test_provider(
            home.path().to_string_lossy().as_ref(),
            Some(BTreeMap::from([(
                "COPILOT_GITHUB_TOKEN".to_string(),
                "gho_envabcdefghijklmnopqrstuvwxyz".to_string(),
            )])),
        );
        p.write_stored(&StoredLogin {
            github_token: "gho_fileabcdefghijklmnopqrstuvwxyz".to_string(),
            user: "from-file".to_string(),
            source: "device login".to_string(),
            saved_at: Utc::now().to_rfc3339(),
        })
        .unwrap();
        let login = p.status(&cancel()).unwrap();
        assert_eq!(login.user, "from-file");
        assert_eq!(login.source, "device login");
        assert_eq!(user_calls.load(Ordering::SeqCst), 0);
        assert_eq!(token_calls.load(Ordering::SeqCst), 0);

        let env_provider = new_test_provider(
            tempfile::tempdir()
                .unwrap()
                .path()
                .to_string_lossy()
                .as_ref(),
            Some(BTreeMap::from([(
                "GH_TOKEN".to_string(),
                "gho_envabcdefghijklmnopqrstuvwxyz".to_string(),
            )])),
        );
        let login = env_provider.status(&cancel()).unwrap();
        assert!(login.logged_in);
        assert_eq!(login.user, "from-network");
        assert_eq!(login.source, "environment");
        assert_eq!(login.plan, "copilot_for_business_seat");
        assert!(!login.expires_at.is_empty());
        env_provider.status(&cancel()).unwrap();
        assert_eq!(token_calls.load(Ordering::SeqCst), 1);

        let editor_dir = write_editor_login(
            "apps.json",
            json!({
                "ghe.example:Iv1.x": {"user": "elsewhere", "oauth_token": "gho_elsewhereabcdefghijklmnopqrstuv"},
                "github.com:Iv1.b507a08c87ecfe98": {"user": "editor-user", "oauth_token": "gho_editorabcdefghijklmnopqrstuvwxyz"}
            }),
        );
        let editor_provider = new_test_provider(
            tempfile::tempdir()
                .unwrap()
                .path()
                .to_string_lossy()
                .as_ref(),
            Some(BTreeMap::from([(
                "XDG_CONFIG_HOME".to_string(),
                editor_dir,
            )])),
        );
        let login = editor_provider.status(&cancel()).unwrap();
        assert!(login.logged_in);
        assert_eq!(login.user, "from-network");
        assert_eq!(login.source, "editor login");

        let stale_dir = write_editor_login(
            "hosts.json",
            json!({"github.com": {"user": "old", "oauth_token": "gho_staleabcdefghijklmnopqrstuvwxyz"}}),
        );
        let stale_provider = new_test_provider(
            tempfile::tempdir()
                .unwrap()
                .path()
                .to_string_lossy()
                .as_ref(),
            Some(BTreeMap::from([("XDG_CONFIG_HOME".to_string(), stale_dir)])),
        );
        let login = stale_provider.status(&cancel()).unwrap();
        assert!(!login.logged_in);
        assert_eq!(login.source, "editor login");
        assert!(login.detail.contains("stale"));
        assert!(login.detail.contains("hive harness login"));

        exchange
            .lock()
            .unwrap()
            .insert("gho_noseatabcdefghijklmnopqrstuvwxyz".to_string(), 404);
        exchange
            .lock()
            .unwrap()
            .insert("gho_ghclitokenabcdefghijklmnopqrstuv".to_string(), 403);
        let seatless_provider = new_test_provider(
            tempfile::tempdir()
                .unwrap()
                .path()
                .to_string_lossy()
                .as_ref(),
            Some(BTreeMap::from([(
                "COPILOT_GITHUB_TOKEN".to_string(),
                "gho_noseatabcdefghijklmnopqrstuvwxyz".to_string(),
            )])),
        );
        let before = token_calls.load(Ordering::SeqCst);
        let login = seatless_provider.status(&cancel()).unwrap();
        assert!(!login.logged_in);
        assert_eq!(login.user, "from-network");
        assert_eq!(login.source, "environment");
        assert!(login.detail.contains("no Copilot access"));
        seatless_provider.status(&cancel()).unwrap();
        assert_eq!(token_calls.load(Ordering::SeqCst), before + 1);
        let err = seatless_provider.models(&cancel()).unwrap_err();
        assert!(is_not_logged_in(&err));
        assert!(err.to_string().contains("no Copilot access"));

        let gh_provider = new_test_provider(
            tempfile::tempdir()
                .unwrap()
                .path()
                .to_string_lossy()
                .as_ref(),
            Some(BTreeMap::from([(
                "GITHUB_TOKEN".to_string(),
                "gho_ghclitokenabcdefghijklmnopqrstuv".to_string(),
            )])),
        );
        let login = gh_provider.status(&cancel()).unwrap();
        assert!(!login.logged_in);
        assert!(login.detail.contains("not Copilot-enabled"));

        let none_provider = new_test_provider(
            tempfile::tempdir()
                .unwrap()
                .path()
                .to_string_lossy()
                .as_ref(),
            None,
        );
        let login = none_provider.status(&cancel()).unwrap();
        assert!(!login.logged_in);
        assert!(login.detail.contains("hive harness login"));
        cleanup();
    }

    #[test]
    fn login_with_token_rejects_bad_shape() {
        let _serial = test_serial();
        let p = new_test_provider(
            tempfile::tempdir()
                .unwrap()
                .path()
                .to_string_lossy()
                .as_ref(),
            None,
        );
        let err = p
            .as_token_login()
            .unwrap()
            .login_with_token(&cancel(), "not-a-token")
            .unwrap_err();
        assert_eq!(provider_error(&err).unwrap().code, "invalid_token");
    }

    #[test]
    fn export_login_only_returns_stored_hive_login() {
        let _serial = test_serial();
        let p = new_test_provider(
            tempfile::tempdir()
                .unwrap()
                .path()
                .to_string_lossy()
                .as_ref(),
            Some(BTreeMap::from([(
                "COPILOT_GITHUB_TOKEN".to_string(),
                "gho_borrowed0000000000000000000000".to_string(),
            )])),
        );
        let err = p.as_login_exporter().unwrap().export_login().unwrap_err();
        assert_eq!(provider_error(&err).unwrap().code, "no_stored_login");
        p.write_stored(&StoredLogin {
            github_token: "gho_stored00000000000000000000000000".to_string(),
            user: "octocat".to_string(),
            source: "device login".to_string(),
            saved_at: Utc::now().to_rfc3339(),
        })
        .unwrap();
        let (tok, login) = p.as_login_exporter().unwrap().export_login().unwrap();
        assert_eq!(tok, "gho_stored00000000000000000000000000");
        assert!(login.logged_in);
        assert_eq!(login.user, "octocat");
        assert_eq!(login.source, "stored");
    }

    fn new_test_provider(home: &str, env: Option<BTreeMap<String, String>>) -> Copilot {
        let mut env = env.unwrap_or_default();
        env.entry("COPILOT_HOME".to_string())
            .or_insert_with(|| temp_path().to_string_lossy().into_owned());
        env.entry("XDG_CONFIG_HOME".to_string())
            .or_insert_with(|| temp_path().to_string_lossy().into_owned());
        let env = Arc::new(env);
        Copilot::new(Options {
            home: home.to_string(),
            http: Some(
                reqwest::blocking::Client::builder()
                    .timeout(Duration::from_secs(5))
                    .build()
                    .unwrap(),
            ),
            env: Some(Arc::new(move |key| {
                env.get(key).cloned().unwrap_or_default()
            })),
            ..Options::default()
        })
        .unwrap()
    }

    fn write_editor_login(file: &str, hosts: Value) -> String {
        let dir = temp_path();
        fs::create_dir_all(dir.join("github-copilot")).unwrap();
        fs::write(dir.join("github-copilot").join(file), hosts.to_string()).unwrap();
        dir.to_string_lossy().into_owned()
    }

    fn reset_globals(github: &str, oauth: &str, api: &str) -> impl FnOnce() + use<> {
        let _guard = hive_testutil::env_lock();
        let old_github = github_base();
        let old_oauth = oauth_base();
        let old_api = api_base();
        *GITHUB_BASE.write().unwrap() = github.to_string();
        *OAUTH_BASE.write().unwrap() = oauth.to_string();
        *API_BASE.write().unwrap() = api.to_string();
        KNOWN_SECRETS.lock().unwrap().clear();
        move || {
            *GITHUB_BASE.write().unwrap() = old_github;
            *OAUTH_BASE.write().unwrap() = old_oauth;
            *API_BASE.write().unwrap() = old_api;
            KNOWN_SECRETS.lock().unwrap().clear();
        }
    }

    fn copilot_test_server<F>(chat: F) -> Server
    where
        F: Fn(&HttpRequest) -> HttpResponse + Send + Sync + 'static,
    {
        let holder = Arc::new(Mutex::new(String::new()));
        let holder2 = holder.clone();
        let srv = Server::new(move |req| match req.path() {
            "/copilot_internal/v2/token" => HttpResponse::json(
                200,
                &json!({
                    "token": "tid=test;exp=999;",
                    "expires_at": (Utc::now() + ChronoDuration::hours(1)).timestamp(),
                    "endpoints": {"api": holder2.lock().unwrap().clone()}
                }),
            ),
            "/chat/completions" => chat(req),
            path => panic!("unexpected path {path}"),
        });
        *holder.lock().unwrap() = srv.url();
        *GITHUB_BASE.write().unwrap() = srv.url();
        *OAUTH_BASE.write().unwrap() = srv.url();
        *API_BASE.write().unwrap() = srv.url();
        srv
    }

    fn chat_content(id: &str, model: &str, content: &str) -> Value {
        json!({
            "id": id,
            "model": model,
            "choices": [{"finish_reason": "stop", "message": {"role": "assistant", "content": content}}],
            "usage": {"prompt_tokens": 3, "completion_tokens": 4}
        })
    }

    #[test]
    fn split_choices_merge_into_one_message() {
        // Copilot can answer with the narration in one choice and the tool
        // call in another; both halves must reach the harness, whatever the
        // order.
        let text = json!({"finish_reason": "stop", "message": {"role": "assistant", "content": "Lint passes. Running tests."}});
        let call = json!({"finish_reason": "tool_calls", "message": {"role": "assistant", "content": null,
            "tool_calls": [{"id": "call-9", "type": "function", "function": {"name": "bash", "arguments": "{\"command\":\"cargo test\"}"}}]}});
        for choices in [vec![text.clone(), call.clone()], vec![call, text]] {
            let out: ChatResponse = serde_json::from_value(json!({
                "id": "req-split",
                "model": "claude-sonnet-5",
                "choices": choices,
                "usage": {"prompt_tokens": 11, "completion_tokens": 7}
            }))
            .unwrap();
            let resp = out.provider_response();
            assert_eq!(resp.finish_reason, "tool_calls");
            assert_eq!(resp.request_id, "req-split");
            let msg = resp.message.unwrap();
            assert_eq!(msg.content, "Lint passes. Running tests.");
            assert_eq!(
                msg.tool_calls,
                vec![ToolCall {
                    id: "call-9".to_string(),
                    name: "bash".to_string(),
                    arguments: "{\"command\":\"cargo test\"}".to_string(),
                }]
            );
        }
    }

    #[test]
    fn models_report_vision_only_when_the_list_says_so() {
        // A /models fixture shaped like Copilot's: one chat model that can
        // see, one that cannot say so (no `vision` key), one that says no.
        let body: ModelsResponse = serde_json::from_value(json!({"data": [
            {
                "id": "seer",
                "name": "Seer",
                "vendor": "Vendor",
                "capabilities": {"type": "chat", "supports": {"tool_calls": true, "vision": true}}
            },
            {
                "id": "blind",
                "name": "Blind",
                "vendor": "Vendor",
                "capabilities": {"type": "chat", "supports": {"tool_calls": true}}
            },
            {
                "id": "no-eyes",
                "name": "No Eyes",
                "vendor": "Vendor",
                "capabilities": {"type": "chat", "supports": {"tool_calls": false, "vision": false}}
            }
        ]}))
        .unwrap();
        let models = map_models(body).models;
        let vision: Vec<(&str, bool)> = models.iter().map(|m| (m.id.as_str(), m.vision)).collect();
        assert_eq!(
            vision,
            vec![("blind", false), ("no-eyes", false), ("seer", true)]
        );
        let seer = models.iter().find(|m| m.id == "seer").unwrap();
        assert!(seer.tool_calls, "vision leaves tool_calls as it was");

        // The flag survives the hub's JSON round trip, and a list cached
        // before the field existed reads back as unable to see.
        let wire = serde_json::to_value(seer).unwrap();
        assert_eq!(wire["vision"], json!(true));
        let mut old = wire.clone();
        old.as_object_mut().unwrap().remove("vision");
        let back: Model = serde_json::from_value(old).unwrap();
        assert!(!back.vision);
    }

    #[allow(clippy::too_many_arguments)]
    fn model_json(
        id: &str,
        name: &str,
        vendor: &str,
        chat: bool,
        tools: bool,
        preview: bool,
        premium: f64,
        context_window: i32,
        max_output: i32,
        enabled: Option<bool>,
    ) -> Value {
        let typ = if chat { "chat" } else { "embedding" };
        let mut m = json!({
            "id": id,
            "name": name,
            "vendor": vendor,
            "preview": preview,
            "is_chat_default": id == "zeta",
            "capabilities": {"type": typ, "supports": {"tool_calls": tools}, "limits": {"max_context_window_tokens": context_window, "max_output_tokens": max_output}},
            "billing": {"multiplier": premium}
        });
        if let Some(enabled) = enabled {
            m.as_object_mut()
                .unwrap()
                .insert("model_picker_enabled".to_string(), json!(enabled));
        }
        m
    }

    fn srv_url(req: &HttpRequest) -> String {
        format!("http://{}", req.header("host").unwrap())
    }

    fn shorten_chat_retry_backoffs(backoffs: Vec<Duration>) -> impl FnOnce() {
        let old = chat_retry_backoffs();
        *CHAT_RETRY_BACKOFFS.write().unwrap() = backoffs;
        move || {
            *CHAT_RETRY_BACKOFFS.write().unwrap() = old;
        }
    }

    /// Every request a test API saw: its path and its JSON body.
    type Seen = Arc<Mutex<Vec<(String, Value)>>>;

    /// A Copilot API that answers the token exchange itself and hands
    /// every other request to `api`, keeping each one's path and JSON body.
    fn api_test_server<F>(api: F) -> (Server, Seen)
    where
        F: Fn(&HttpRequest) -> HttpResponse + Send + Sync + 'static,
    {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let seen2 = seen.clone();
        let holder = Arc::new(Mutex::new(String::new()));
        let holder2 = holder.clone();
        let srv = Server::new(move |req| {
            if req.path() == "/copilot_internal/v2/token" {
                return HttpResponse::json(
                    200,
                    &json!({
                        "token": "tid=test;exp=999;",
                        "expires_at": (Utc::now() + ChronoDuration::hours(1)).timestamp(),
                        "endpoints": {"api": holder2.lock().unwrap().clone()}
                    }),
                );
            }
            seen2
                .lock()
                .unwrap()
                .push((req.path().to_string(), req.json().unwrap_or(Value::Null)));
            api(req)
        });
        *holder.lock().unwrap() = srv.url();
        *GITHUB_BASE.write().unwrap() = srv.url();
        *OAUTH_BASE.write().unwrap() = srv.url();
        *API_BASE.write().unwrap() = srv.url();
        (srv, seen)
    }

    fn signed_in_provider() -> Copilot {
        new_test_provider(
            tempfile::tempdir()
                .unwrap()
                .path()
                .to_string_lossy()
                .as_ref(),
            Some(env_token()),
        )
    }

    fn paths(seen: &Seen) -> Vec<String> {
        seen.lock()
            .unwrap()
            .iter()
            .map(|(p, _)| p.clone())
            .collect()
    }

    /// A model-list entry as Copilot sends it since the endpoints split.
    fn listed(id: &str, typ: &str, picker: bool, endpoints: Option<&[&str]>) -> Value {
        let mut entry = json!({
            "id": id,
            "name": id.to_uppercase(),
            "vendor": "Vendor",
            "model_picker_enabled": picker,
            "capabilities": {"type": typ, "supports": {"tool_calls": true}},
        });
        if let Some(endpoints) = endpoints {
            entry["supported_endpoints"] = json!(endpoints);
        }
        entry
    }

    /// The model list of 2026-12-15, cut to one model of each kind.
    fn split_model_list() -> Value {
        json!({"data": [
            listed("gpt-6.3-astra", "chat", true, Some(&["/responses", "ws:/responses"])),
            listed("claude-opus-5.5", "chat", true, Some(&["/v1/messages", "/chat/completions"])),
            listed("kimi-k3", "chat", true, Some(&["/chat/completions"])),
            listed("old-list-model", "chat", true, None),
            listed("messages-only", "chat", true, Some(&["/v1/messages"])),
            listed("gpt-image-2", "image", false, Some(&["/v1/images/generations"])),
            listed("microsoft-decision-1-1", "decisions", false, Some(&["/v1/systemone"])),
            listed("gpt-6-luna-decisions", "decisions", false, Some(&["/v1/decisions"])),
            listed("decision-elsewhere", "decisions", false, Some(&["/v2/other"])),
        ]})
    }

    /// A whole reply of the Responses API with one line of text.
    fn responses_content(model: &str, text: &str) -> Value {
        json!({
            "id": "resp_1",
            "model": model,
            "status": "completed",
            "incomplete_details": null,
            "output": [{"type": "message", "role": "assistant", "status": "completed",
                "content": [{"type": "output_text", "text": text, "annotations": []}]}],
            "usage": {"input_tokens": 9, "output_tokens": 5, "total_tokens": 14},
        })
    }

    /// Copilot's refusal of a model on the other chat API, as it arrives:
    /// JSON under a text/plain content type.
    fn unsupported_api(message: &str) -> HttpResponse {
        HttpResponse::text(
            400,
            json!({"error": {"message": message, "code": "unsupported_api_for_model"}}).to_string(),
        )
    }

    #[test]
    fn a_model_the_list_serves_on_responses_alone_is_asked_there() {
        let _serial = test_serial();
        let (srv, seen) = api_test_server(|req| match req.path() {
            "/models" => HttpResponse::json(200, &split_model_list()),
            "/responses" => HttpResponse::json(200, &responses_content("gpt-6.3-astra", "ok")),
            "/chat/completions" => {
                HttpResponse::json(200, &chat_content("chatcmpl-1", "claude-opus-5.5", "fine"))
            }
            path => panic!("unexpected path {path}"),
        });
        let p = signed_in_provider();
        let ids: Vec<String> = p
            .models(&cancel())
            .unwrap()
            .into_iter()
            .map(|m| m.id)
            .collect();
        assert_eq!(
            ids,
            [
                "claude-opus-5.5",
                "gpt-6.3-astra",
                "kimi-k3",
                "old-list-model"
            ],
            "decision and image models, and a chat model Hive cannot ask, stay out of the picker"
        );

        let ask = |model: &str| Request {
            model: model.to_string(),
            messages: vec![msg(Role::System, "Be terse."), msg(Role::User, "hi")],
            tools: vec![Tool {
                name: "bash".to_string(),
                description: "Run a command.".to_string(),
                parameters: json!({"type": "object"}),
            }],
            max_tokens: 64,
            reasoning: "high".to_string(),
            ..Request::default()
        };
        let resp = p.chat(&cancel(), ask("gpt-6.3-astra")).unwrap();
        assert_eq!(resp.message.unwrap().content, "ok");
        assert_eq!(resp.finish_reason, "stop");
        assert_eq!(
            (resp.usage.prompt_tokens, resp.usage.completion_tokens),
            (9, 5)
        );
        assert_eq!(resp.model, "gpt-6.3-astra");

        let resp = p.chat(&cancel(), ask("claude-opus-5.5")).unwrap();
        assert_eq!(resp.message.unwrap().content, "fine");
        p.chat(&cancel(), ask("old-list-model")).unwrap();

        let seen = seen.lock().unwrap();
        assert_eq!(
            seen.iter().map(|(p, _)| p.as_str()).collect::<Vec<_>>(),
            [
                "/models",
                "/responses",
                "/chat/completions",
                "/chat/completions"
            ],
            "no call is spent on an API the list rules out"
        );
        let body = &seen[1].1;
        assert_eq!(body["model"], "gpt-6.3-astra");
        assert_eq!(body["instructions"], "Be terse.");
        assert_eq!(
            body["input"],
            json!([{"role": "user", "content": [{"type": "input_text", "text": "hi"}]}])
        );
        assert_eq!(body["tools"][0]["name"], "bash");
        assert_eq!(body["max_output_tokens"], 64);
        assert_eq!(body["reasoning"], json!({"effort": "high"}));
        assert_eq!(body["stream"], false);
        assert!(body.get("messages").is_none(), "{body}");
        assert_eq!(seen[2].1["messages"][0]["role"], "system");
        assert_eq!(seen[2].1["reasoning_effort"], "high");
        drop(srv);
    }

    #[test]
    fn a_model_refused_on_chat_completions_is_asked_on_responses_and_remembered() {
        let _serial = test_serial();
        // The owner's case: the turn starts before the model list was read,
        // so the call goes to chat completions, which refuses the model.
        let (srv, seen) = api_test_server(|req| match req.path() {
            "/chat/completions" => unsupported_api(
                "model \"gpt-6.3-astra\" is not accessible via the /chat/completions endpoint",
            ),
            "/responses" => HttpResponse::json(200, &responses_content("gpt-6.3-astra", "ok")),
            "/models" => HttpResponse::json(
                200,
                &json!({"data": [
                    // A list that lags behind: it still names the old API.
                    listed("gpt-6.3-astra", "chat", true, Some(&["/chat/completions"])),
                ]}),
            ),
            path => panic!("unexpected path {path}"),
        });
        let logs = Arc::new(Mutex::new(Vec::<String>::new()));
        let logs2 = logs.clone();
        let mut p = signed_in_provider();
        p.options.log = Some(Arc::new(move |line| {
            logs2.lock().unwrap().push(line.to_string())
        }));
        let ask = || Request {
            model: "gpt-6.3-astra".to_string(),
            messages: vec![msg(Role::User, "hi")],
            ..Request::default()
        };
        let resp = p.chat(&cancel(), ask()).unwrap();
        assert_eq!(resp.message.unwrap().content, "ok");
        assert_eq!(paths(&seen), ["/chat/completions", "/responses"]);
        assert!(
            logs.lock().unwrap().iter().any(|l| l
                == "copilot: gpt-6.3-astra is not served on /chat/completions; using /responses"),
            "{:?}",
            logs.lock().unwrap()
        );
        // The next call goes to the right API at once, also after a model
        // list that still names the other one was read.
        p.chat(&cancel(), ask()).unwrap();
        p.models(&cancel()).unwrap();
        p.chat(&cancel(), ask()).unwrap();
        assert_eq!(
            paths(&seen),
            [
                "/chat/completions",
                "/responses",
                "/responses",
                "/models",
                "/responses"
            ]
        );
        drop(srv);
    }

    #[test]
    fn a_model_refused_on_both_chat_apis_reports_the_refusal_after_one_switch() {
        let _serial = test_serial();
        let (srv, seen) = api_test_server(|req| match req.path() {
            "/chat/completions" => unsupported_api(
                "model \"gone\" is not accessible via the /chat/completions endpoint",
            ),
            "/responses" => unsupported_api("model gone does not support Responses API."),
            path => panic!("unexpected path {path}"),
        });
        let p = signed_in_provider();
        let err = p
            .chat(
                &cancel(),
                Request {
                    model: "gone".to_string(),
                    messages: vec![msg(Role::User, "hi")],
                    ..Request::default()
                },
            )
            .unwrap_err();
        let perr = provider_error(&err).unwrap();
        assert_eq!(perr.status, 400);
        assert_eq!(perr.message, "model gone does not support Responses API.");
        assert_eq!(paths(&seen), ["/chat/completions", "/responses"]);
        drop(srv);
    }

    #[test]
    fn a_streamed_responses_call_shows_text_and_returns_the_tool_call() {
        let _serial = test_serial();
        let event = |v: Value| format!("event: {}\ndata: {}\n\n", v["type"].as_str().unwrap(), v);
        let stream = [
            event(json!({"type": "response.created", "sequence_number": 0, "response": {"status": "in_progress", "output": []}})),
            event(json!({"type": "response.output_text.delta", "sequence_number": 1, "delta": "Listing", "content_index": 0, "output_index": 0})),
            event(json!({"type": "response.output_text.delta", "sequence_number": 2, "delta": " now.", "content_index": 0, "output_index": 0})),
            event(json!({"type": "response.function_call_arguments.delta", "sequence_number": 3, "delta": "{\"command\"", "output_index": 1})),
            event(json!({"type": "response.completed", "sequence_number": 4, "response": {
                "id": "resp_2", "model": "gpt-6.3-astra", "status": "completed",
                "output": [
                    {"type": "message", "role": "assistant", "content": [{"type": "output_text", "text": "Listing now."}]},
                    {"type": "function_call", "call_id": "call_3f7b", "name": "bash", "arguments": "{\"command\":\"ls -A\"}", "status": "completed"},
                ],
                "usage": {"input_tokens": 65, "output_tokens": 20},
            }})),
        ]
        .concat();
        let (srv, seen) = api_test_server(move |req| match req.path() {
            "/models" => HttpResponse::json(200, &split_model_list()),
            "/responses" => {
                assert_eq!(req.header("accept"), Some("text/event-stream"));
                HttpResponse::new(200)
                    .header("Content-Type", "text/event-stream")
                    .body(stream.clone().into_bytes())
            }
            path => panic!("unexpected path {path}"),
        });
        let p = signed_in_provider();
        p.models(&cancel()).unwrap();
        let mut shown = String::new();
        let resp = p
            .chat_stream(
                &cancel(),
                Request {
                    model: "gpt-6.3-astra".to_string(),
                    messages: vec![msg(Role::User, "List the files.")],
                    ..Request::default()
                },
                &mut |t| shown.push_str(t),
            )
            .unwrap();
        assert_eq!(shown, "Listing now.");
        let message = resp.message.unwrap();
        assert_eq!(message.content, "Listing now.");
        assert_eq!(
            message.tool_calls,
            vec![ToolCall {
                id: "call_3f7b".to_string(),
                name: "bash".to_string(),
                arguments: "{\"command\":\"ls -A\"}".to_string(),
            }]
        );
        assert_eq!(resp.finish_reason, "tool_calls");
        assert_eq!(
            (resp.usage.prompt_tokens, resp.usage.completion_tokens),
            (65, 20)
        );
        let seen = seen.lock().unwrap();
        assert_eq!(seen[1].1["stream"], true);
        assert!(seen[1].1.get("stream_options").is_none(), "{}", seen[1].1);
        drop(srv);
    }

    #[test]
    fn a_refused_temperature_and_effort_on_responses_are_dropped_and_stepped_once() {
        let _serial = test_serial();
        // The live wording of both refusals (gpt-6.3-astra, 2026-12-15).
        let (srv, seen) = api_test_server(|req| match req.path() {
            "/models" => HttpResponse::json(200, &split_model_list()),
            "/responses" => {
                let body: Value = req.json().unwrap();
                if body.get("temperature").is_some() {
                    return HttpResponse::text(
                        400,
                        r#"{"error":{"message":"Unsupported parameter: 'temperature' is not supported with this model.","code":"invalid_request_body"}}"#,
                    );
                }
                if body["reasoning"]["effort"] == "minimal" {
                    return HttpResponse::text(
                        400,
                        r#"{"error":{"message":"Unsupported value: 'minimal' is not supported with the 'gpt-6.3-astra' model. Supported values are: 'low', 'medium', 'high', 'xhigh', and 'max'.","code":"invalid_request_body"}}"#,
                    );
                }
                HttpResponse::json(200, &responses_content("gpt-6.3-astra", "ok"))
            }
            path => panic!("unexpected path {path}"),
        });
        let p = signed_in_provider();
        p.models(&cancel()).unwrap();
        let ask = || Request {
            model: "gpt-6.3-astra".to_string(),
            messages: vec![msg(Role::User, "hi")],
            temperature: Some(0.2),
            reasoning: "minimal".to_string(),
            ..Request::default()
        };
        assert_eq!(
            p.chat(&cancel(), ask()).unwrap().message.unwrap().content,
            "ok"
        );
        let sent = |seen: &Seen| -> Vec<(bool, String)> {
            seen.lock()
                .unwrap()
                .iter()
                .filter(|(path, _)| path == "/responses")
                .map(|(_, b)| {
                    (
                        b.get("temperature").is_some(),
                        b["reasoning"]["effort"]
                            .as_str()
                            .unwrap_or_default()
                            .to_string(),
                    )
                })
                .collect()
        };
        assert_eq!(
            sent(&seen),
            [
                (true, "minimal".to_string()),
                (false, "minimal".to_string()),
                (false, "low".to_string()),
            ]
        );
        // Both are kept for the model: the next call pays no refusal.
        p.chat(&cancel(), ask()).unwrap();
        assert_eq!(sent(&seen).len(), 4);
        assert_eq!(sent(&seen)[3], (false, "low".to_string()));
        drop(srv);
    }

    #[test]
    fn decision_models_come_from_the_list_with_their_dialect() {
        let _serial = test_serial();
        let (srv, _seen) = api_test_server(|req| match req.path() {
            "/models" => HttpResponse::json(200, &split_model_list()),
            path => panic!("unexpected path {path}"),
        });
        let p = signed_in_provider();
        let decider = p.as_decider().expect("copilot serves decision models");
        assert_eq!(
            decider.decision_models(&cancel()).unwrap(),
            vec![
                DecisionModel {
                    id: "gpt-6-luna-decisions".to_string(),
                    name: "GPT-6-LUNA-DECISIONS".to_string(),
                    vendor: "Vendor".to_string(),
                    pictures: true,
                },
                DecisionModel {
                    id: "microsoft-decision-1-1".to_string(),
                    name: "MICROSOFT-DECISION-1-1".to_string(),
                    vendor: "Vendor".to_string(),
                    pictures: false,
                },
            ],
            "a decision model on an endpoint Hive does not speak is left out"
        );
        drop(srv);
    }

    fn three_questions() -> Vec<decision::Question> {
        use decision::{DecisionOption, Question};
        vec![
            Question::yes_no("is_flake", "Is this failure a flaky test?"),
            Question::choice(
                "next",
                "What should happen next?",
                vec![
                    DecisionOption::new("retry", "Run the same job again unchanged."),
                    DecisionOption::new("fix", "The change has a defect."),
                ],
            ),
            Question::score(
                "severity",
                "How severe is this failure?",
                vec![
                    DecisionOption::new("cosmetic", ""),
                    DecisionOption::new("blocking", ""),
                ],
            ),
        ]
    }

    #[test]
    fn a_decision_is_asked_on_the_models_endpoint_in_its_dialect() {
        let _serial = test_serial();
        let (srv, seen) = api_test_server(|req| match req.path() {
            "/models" => HttpResponse::json(200, &split_model_list()),
            "/v1/decisions" => {
                assert_eq!(req.header("x-initiator"), Some("agent"));
                assert_eq!(req.header("copilot-integration-id"), Some(INTEGRATION_ID));
                assert_eq!(
                    req.header("authorization"),
                    Some("Bearer tid=test;exp=999;")
                );
                HttpResponse::json(
                    200,
                    &json!({"model": "gpt-6-luna", "answers": [
                    {"type": "predicate", "name": "is_flake", "probability": 0.09},
                    {"type": "choice", "name": "next", "choice": "fix", "confidence": 0.97,
                     "probabilities": [{"value": "retry", "probability": 0.02}, {"value": "fix", "probability": 0.98}]},
                    {"type": "score", "name": "severity", "score": 0.9, "confidence": 0.8,
                     "probabilities": [{"value": 0, "label": "cosmetic", "probability": 0.1}, {"value": 1, "label": "blocking", "probability": 0.9}]},
                ], "usage": {"input_tokens": 445, "output_tokens": 0}}),
                )
            }
            "/v1/systemone" => HttpResponse::json(
                200,
                &json!({"model": "microsoft-decision-1.1", "answers": {
                "is_flake": {"type": "noul", "noul": 0.0066},
                "next": {"type": "choice", "choice": "fix", "confidence": 0.98, "probabilities": {"fix": 0.99, "retry": 0.01}},
                "severity": {"type": "score", "score": 1.0, "confidence": 0.6, "legend": {"0": "cosmetic", "1": "blocking"}, "probabilities": {"0": 0.05, "1": 0.95}},
            }, "usage": {"input_tokens": 145, "output_tokens": 3}}),
            ),
            path => panic!("unexpected path {path}"),
        });
        let p = signed_in_provider();
        let decider = p.as_decider().unwrap();
        let ask = |model: &str| DecisionRequest {
            model: model.to_string(),
            context: "cargo test failed".to_string(),
            images: Vec::new(),
            questions: three_questions(),
        };

        // No model named: the first of the list answers.
        let d = decider.decide(&cancel(), ask("")).unwrap();
        assert_eq!(d.model, "gpt-6-luna");
        assert_eq!(
            d.answers.iter().map(|a| a.word()).collect::<Vec<_>>(),
            ["no", "fix", "blocking"]
        );
        assert_eq!(d.answer("next").unwrap().probability(), Some(0.98));
        assert_eq!((d.usage.prompt_tokens, d.usage.completion_tokens), (445, 0));

        let d = decider
            .decide(&cancel(), ask("microsoft-decision-1-1"))
            .unwrap();
        assert_eq!(d.model, "microsoft-decision-1.1");
        assert_eq!(
            d.answers.iter().map(|a| a.word()).collect::<Vec<_>>(),
            ["no", "fix", "blocking"]
        );
        assert_eq!(d.usage.completion_tokens, 3);

        let seen = seen.lock().unwrap();
        assert_eq!(
            seen.iter().map(|(p, _)| p.as_str()).collect::<Vec<_>>(),
            ["/models", "/v1/decisions", "/v1/systemone"]
        );
        assert_eq!(seen[1].1["model"], "gpt-6-luna-decisions");
        assert_eq!(seen[1].1["input"], "cargo test failed");
        assert_eq!(seen[1].1["questions"][0]["type"], "predicate");
        assert_eq!(seen[2].1["model"], "microsoft-decision-1-1");
        assert_eq!(seen[2].1["state"], "cargo test failed");
        assert_eq!(seen[2].1["questions"]["is_flake"]["type"], "noul");
        drop(srv);
    }

    #[test]
    fn more_questions_than_one_request_takes_go_out_in_parts_over_the_same_context() {
        let _serial = test_serial();
        let (srv, seen) = api_test_server(|req| match req.path() {
            "/models" => HttpResponse::json(200, &split_model_list()),
            "/v1/decisions" => {
                let body: Value = req.json().unwrap();
                let answers: Vec<Value> = body["questions"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|q| json!({"type": "predicate", "name": q["name"], "probability": 1.0}))
                    .collect();
                HttpResponse::json(
                    200,
                    &json!({"model": "gpt-6-luna", "answers": answers, "usage": {"input_tokens": 100}}),
                )
            }
            path => panic!("unexpected path {path}"),
        });
        let p = signed_in_provider();
        let questions: Vec<decision::Question> = (0..40)
            .map(|i| decision::Question::yes_no(format!("q{i}"), "Is it about bees?"))
            .collect();
        let d = p
            .as_decider()
            .unwrap()
            .decide(
                &cancel(),
                DecisionRequest {
                    context: "Bees make honey.".to_string(),
                    questions,
                    ..DecisionRequest::default()
                },
            )
            .unwrap();
        assert_eq!(d.answers.len(), 40);
        assert_eq!(d.answers[0].name, "q0");
        assert_eq!(d.answers[39].name, "q39");
        assert_eq!(d.usage.prompt_tokens, 200);
        let seen = seen.lock().unwrap();
        let sizes: Vec<usize> = seen
            .iter()
            .filter(|(path, _)| path == "/v1/decisions")
            .map(|(_, b)| b["questions"].as_array().unwrap().len())
            .collect();
        assert_eq!(sizes, [32, 8]);
        assert!(
            seen.iter()
                .filter(|(path, _)| path == "/v1/decisions")
                .all(|(_, b)| b["input"] == "Bees make honey.")
        );
        drop(srv);
    }

    #[test]
    fn a_decision_that_cannot_be_asked_says_why_before_anything_is_sent() {
        let _serial = test_serial();
        let (srv, seen) = api_test_server(|req| match req.path() {
            "/models" => HttpResponse::json(200, &split_model_list()),
            path => panic!("unexpected path {path}"),
        });
        let p = signed_in_provider();
        let decider = p.as_decider().unwrap();
        let ask = |model: &str, images: Vec<ImageContent>| DecisionRequest {
            model: model.to_string(),
            context: "x".to_string(),
            images,
            questions: three_questions(),
        };
        let picture = || {
            vec![ImageContent {
                media_type: "image/png".to_string(),
                data: "QUJD".to_string(),
            }]
        };
        let refused = |req: DecisionRequest| {
            let err = decider.decide(&cancel(), req).unwrap_err();
            let perr = provider_error(&err).unwrap();
            (perr.code.clone(), perr.message.clone())
        };

        let (code, message) = refused(ask("gpt-7-decisions", Vec::new()));
        assert_eq!(code, "no_decision_model");
        assert_eq!(
            message,
            "no decision model \"gpt-7-decisions\"; this login lists gpt-6-luna-decisions, microsoft-decision-1-1"
        );
        let (code, _) = refused(ask("microsoft-decision-1-1", picture()));
        assert_eq!(code, "no_pictures");
        let (code, _) = refused(DecisionRequest {
            questions: Vec::new(),
            ..ask("", Vec::new())
        });
        assert_eq!(code, "invalid_decision");
        assert!(
            paths(&seen).iter().all(|path| path == "/models"),
            "nothing but the model list was asked: {:?}",
            paths(&seen)
        );
        drop(srv);

        // A login whose list has no decision model.
        let (srv, _seen) = api_test_server(|req| match req.path() {
            "/models" => HttpResponse::json(
                200,
                &json!({"data": [
                    listed("kimi-k3", "chat", true, Some(&["/chat/completions"])),
                ]}),
            ),
            path => panic!("unexpected path {path}"),
        });
        let p = signed_in_provider();
        let err = p
            .as_decider()
            .unwrap()
            .decide(&cancel(), ask("", Vec::new()))
            .unwrap_err();
        assert_eq!(
            provider_error(&err).unwrap().message,
            "this Copilot login lists no decision model"
        );
        drop(srv);
    }

    #[test]
    fn a_rate_limited_decision_is_asked_again_and_a_refused_one_is_not() {
        let _serial = test_serial();
        let restore = shorten_chat_retry_backoffs(vec![Duration::from_millis(1); 2]);
        let calls = Arc::new(AtomicI32::new(0));
        let calls2 = calls.clone();
        let (srv, seen) = api_test_server(move |req| match req.path() {
            "/models" => HttpResponse::json(200, &split_model_list()),
            "/v1/decisions" => {
                if calls2.fetch_add(1, Ordering::SeqCst) == 0 {
                    return HttpResponse::json(
                        429,
                        &json!({"error": {"message": "slow down", "code": "rate_limited"}}),
                    );
                }
                HttpResponse::json(
                    200,
                    &json!({"model": "gpt-6-luna", "answers": [
                        {"type": "predicate", "name": "ok", "probability": 0.75},
                    ]}),
                )
            }
            // What the Microsoft model answers a question it will not take.
            "/v1/systemone" => HttpResponse::text(
                400,
                r#"{"error":{"message":"The model provider rejected the request.","code":"upstream_request_rejected"}}"#,
            ),
            path => panic!("unexpected path {path}"),
        });
        let p = signed_in_provider();
        let ask = |model: &str| DecisionRequest {
            model: model.to_string(),
            context: "x".to_string(),
            questions: vec![decision::Question::yes_no("ok", "Is it fine?")],
            ..DecisionRequest::default()
        };
        let d = p.as_decider().unwrap().decide(&cancel(), ask("")).unwrap();
        assert_eq!(d.answers[0].word(), "yes");
        assert_eq!(calls.load(Ordering::SeqCst), 2);

        let err = p
            .as_decider()
            .unwrap()
            .decide(&cancel(), ask("microsoft-decision-1-1"))
            .unwrap_err();
        let perr = provider_error(&err).unwrap();
        assert_eq!(perr.code, "upstream_request_rejected");
        assert_eq!(
            paths(&seen)
                .iter()
                .filter(|path| *path == "/v1/systemone")
                .count(),
            1
        );
        restore();
        drop(srv);
    }

    fn env_token() -> BTreeMap<String, String> {
        BTreeMap::from([(
            "COPILOT_GITHUB_TOKEN".to_string(),
            "gho_abcdefghijklmnopqrstuvwxyz".to_string(),
        )])
    }

    fn msg(role: Role, content: &str) -> Message {
        Message {
            role,
            content: content.to_string(),
            tool_calls: Vec::new(),
            tool_call_id: String::new(),
            name: String::new(),
            images: Vec::new(),
        }
    }
}
