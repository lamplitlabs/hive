//! The connector interface: what Hive asks of an issue tracker, whichever
//! product it is. Hive only reads; no connector ever writes to a tracker.

use std::fmt;

use anyhow::{Result, bail};

use crate::http::Redactor;

/// The longest issue text Hive keeps, in characters, the cut note included.
pub const BODY_CAP: usize = 20_000;

const CUT_NOTE: &str = "\n[cut: the issue's text is longer]";

/// Where and how to read. The caller builds it from a stored tracker.
#[derive(Clone, Default)]
pub struct Target {
    /// `jira-cloud`, `jira-dc`, `github`, `gitlab` or `azure-devops`.
    pub kind: String,
    /// No trailing slash. Jira: the site address (Data Center may have a path,
    /// `https://issues.apache.org/jira`); GitHub: the API root
    /// (`https://api.github.com` or `https://ghe.example/api/v3`); GitLab: the
    /// site (`https://gitlab.com`); Azure DevOps: the organization or
    /// collection (`https://dev.azure.com/org`).
    pub url: String,
    /// Jira: a project key or `""`; GitHub: `owner/repo`; GitLab:
    /// `group/project` or a numeric id; Azure DevOps: the project name.
    pub scope: String,
    /// Jira: a JQL condition or `""`; the others: labels or tags, separated by
    /// commas, or `""`.
    pub filter: String,
    /// `none`, `basic` or `bearer`.
    pub auth: String,
    /// Basic only; `""` is allowed (an Azure DevOps token is sent as
    /// `base64(":" + secret)`).
    pub auth_user: String,
    /// The resolved secret; `""` with auth none. It never appears in an error,
    /// a log line or the `Debug` output.
    pub secret: String,
}

impl fmt::Debug for Target {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let secret = if self.secret.is_empty() {
            ""
        } else {
            crate::http::REDACTED
        };
        f.debug_struct("Target")
            .field("kind", &self.kind)
            .field("url", &self.url)
            .field("scope", &self.scope)
            .field("filter", &self.filter)
            .field("auth", &self.auth)
            .field("auth_user", &self.auth_user)
            .field("secret", &secret)
            .finish()
    }
}

/// One issue as Hive keeps it, whichever tracker it came from.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize)]
pub struct Issue {
    /// The stable id used to read it again: the Jira issue id (`115716`), the
    /// GitHub issue number (`331`), the GitLab iid (`259`), the Azure DevOps
    /// work item id (`301`).
    pub external_id: String,
    /// What people call it: `SHOP-42`, `cargo#331`, `gitlab-runner#259`,
    /// `AB#301`.
    pub key: String,
    /// The page for a person.
    pub url: String,
    /// One line, whitespace collapsed.
    pub title: String,
    /// The description as plain text or the tracker's own markup, at most
    /// [`BODY_CAP`] characters.
    pub body: String,
    /// The tracker's own word: `In Progress`, `open`, `opened`, `Doing`.
    pub status: String,
    /// False once the tracker counts it done, closed or removed.
    pub open: bool,
    /// `Bug`, `Story`, `issue`, `Task`...; `""` when unknown.
    pub kind: String,
    /// The tracker's word (`Major`, `2`); `""` when it has none.
    pub priority: String,
    pub labels: Vec<String>,
    /// The display name of who reported it; `""` when unknown.
    pub author: String,
    /// As the tracker gives it.
    pub updated_at: String,
}

/// The open issues a filter matches.
#[derive(Debug, Clone, Default)]
pub struct Listing {
    /// Oldest first (by creation), at most the limit asked for.
    pub issues: Vec<Issue>,
    /// How many match in all, when the tracker says.
    pub total: Option<u64>,
    /// More match than were returned.
    pub truncated: bool,
}

pub trait Connector: Send {
    /// Checks the address, the sign-in and the scope without listing issues,
    /// and says what it found in one sentence for the owner: "Jira Cloud at
    /// acme.atlassian.net (Acme Jira), signed in as Dana Owner."
    fn probe(&self) -> Result<String>;
    /// The open issues the filter matches, oldest first.
    fn open_issues(&self, limit: usize) -> Result<Listing>;
    /// One issue by its `external_id`, whatever its state. `Ok(None)` = it no
    /// longer exists or this sign-in cannot see it.
    fn issue(&self, external_id: &str) -> Result<Option<Issue>>;
}

/// The connector of `t.kind`. Errors on an unknown kind.
pub fn connect(t: &Target) -> Result<Box<dyn Connector>> {
    let redactor = Redactor::of(t);
    match build(t) {
        Ok(inner) => Ok(Box::new(Guarded { inner, redactor })),
        Err(e) => Err(redactor.error(e)),
    }
}

fn build(t: &Target) -> Result<Box<dyn Connector>> {
    Ok(match t.kind.as_str() {
        "jira-cloud" | "jira-dc" => Box::new(crate::jira::Jira::new(t)?),
        "github" => Box::new(crate::github::GitHub::new(t)?),
        "gitlab" => Box::new(crate::gitlab::GitLab::new(t)?),
        "azure-devops" => Box::new(crate::azure::Azure::new(t)?),
        other => bail!(
            "Hive reads no issue tracker of the kind \"{other}\" (it reads jira-cloud, jira-dc, github, gitlab and azure-devops)"
        ),
    })
}

/// Every connector is handed out inside this: whatever a tracker, a proxy or
/// the HTTP library puts into an error, the secret is taken out of it here.
struct Guarded {
    inner: Box<dyn Connector>,
    redactor: Redactor,
}

impl Connector for Guarded {
    fn probe(&self) -> Result<String> {
        match self.inner.probe() {
            Ok(found) => Ok(self.redactor.clean(&found)),
            Err(e) => Err(self.redactor.error(e)),
        }
    }

    fn open_issues(&self, limit: usize) -> Result<Listing> {
        self.inner
            .open_issues(limit)
            .map_err(|e| self.redactor.error(e))
    }

    fn issue(&self, external_id: &str) -> Result<Option<Issue>> {
        self.inner
            .issue(external_id)
            .map_err(|e| self.redactor.error(e))
    }
}

/// A title on one line: every run of whitespace becomes one space.
pub(crate) fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// An issue's text as Hive keeps it: line ends made `\n`, the ends trimmed,
/// and at most [`BODY_CAP`] characters with the cut said in its last line.
pub(crate) fn cap_body(text: &str) -> String {
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    let text = text.trim();
    if text.chars().count() <= BODY_CAP {
        return text.to_string();
    }
    let keep = BODY_CAP - CUT_NOTE.chars().count();
    let mut cut: String = text.chars().take(keep).collect();
    cut.truncate(cut.trim_end().len());
    cut.push_str(CUT_NOTE);
    cut
}

/// Labels or tags as the owner typed them, separated by commas.
pub(crate) fn listed(filter: &str) -> Vec<String> {
    filter
        .split(',')
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(str::to_string)
        .collect()
}

/// A JSON value as the text a person would read: a string as it is, a number
/// in digits, anything else empty.
pub(crate) fn text_of(v: &serde_json::Value) -> String {
    match v {
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_never_prints_the_secret() {
        let t = Target {
            kind: "github".into(),
            url: "https://api.github.com".into(),
            scope: "acme/shop".into(),
            auth: "bearer".into(),
            secret: "s3cr3t-token-value".into(),
            ..Target::default()
        };
        let shown = format!("{t:?} {t:#?}");
        assert!(!shown.contains("s3cr3t-token-value"), "{shown}");
        assert!(shown.contains("[redacted]"), "{shown}");
        assert!(shown.contains("acme/shop"), "{shown}");
        let none = format!("{:?}", Target::default());
        assert!(!none.contains("[redacted]"), "{none}");
    }

    #[test]
    fn an_unknown_kind_is_named() {
        let t = Target {
            kind: "trello".into(),
            url: "https://example.invalid".into(),
            ..Target::default()
        };
        let e = connect(&t).err().expect("no connector").to_string();
        assert!(e.contains("\"trello\""), "{e}");
        assert!(e.contains("azure-devops"), "{e}");
    }

    #[test]
    fn a_long_body_is_cut_inside_the_cap_and_says_so() {
        let short = cap_body("  line one\r\nline two \r\n");
        assert_eq!(short, "line one\nline two");
        let long = "é".repeat(BODY_CAP + 50);
        let cut = cap_body(&long);
        assert_eq!(cut.chars().count(), BODY_CAP);
        assert!(cut.ends_with("\n[cut: the issue's text is longer]"), "tail");
        let exact = "x".repeat(BODY_CAP);
        assert_eq!(cap_body(&exact), exact);
    }

    #[test]
    fn titles_and_label_lists_are_tidied() {
        assert_eq!(one_line("  a\n b\t\tc  "), "a b c");
        assert_eq!(listed(" bug, ,needs triage,"), vec!["bug", "needs triage"]);
        assert!(listed("").is_empty());
        assert_eq!(text_of(&serde_json::json!(2)), "2");
        assert_eq!(text_of(&serde_json::json!("Major")), "Major");
        assert_eq!(text_of(&serde_json::Value::Null), "");
    }
}
