//! Azure DevOps: Services (dev.azure.com) and Server 2020 or later.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use anyhow::{Result, bail};
use serde_json::{Value, json};

use crate::connector::{Connector, Issue, Listing, Target, cap_body, listed, one_line, text_of};
use crate::http::{Answer, Http, Missing, query, seg};

/// The version every call names: Services and Server 2020 both speak it.
const API: (&str, &str) = ("api-version", "6.0");
/// The most work items one batch call reads.
const BATCH: usize = 200;
/// The most ids one query returns.
const MOST: usize = 20_000;

/// The fields Hive reads of a work item.
const FIELDS: &[&str] = &[
    "System.Id",
    "System.Title",
    "System.State",
    "System.WorkItemType",
    "System.Description",
    "System.Tags",
    "System.ChangedDate",
    "System.CreatedBy",
    PRIORITY,
];
const PRIORITY: &str = "Microsoft.VSTS.Common.Priority";

pub(crate) struct Azure {
    http: Http,
    project: String,
    tags: Vec<String>,
    /// The project's work item types, read once.
    kinds: Mutex<Option<Arc<Kinds>>>,
}

/// What the project's work item types say about which state counts as done.
#[derive(Debug, Default)]
struct Kinds {
    /// (type, state), lower-cased -> closed.
    by_type: HashMap<(String, String), bool>,
    /// State names closed in every type that has them, as first seen.
    closed: Vec<String>,
    /// State names closed in some types and open in others, with the types
    /// where they are closed.
    mixed: Vec<(String, Vec<String>)>,
}

impl Kinds {
    fn of(v: &Value) -> Option<Kinds> {
        let types = v["value"].as_array()?;
        let mut kinds = Kinds::default();
        // name -> (the types where it is closed, whether it is open somewhere)
        let mut names: Vec<(String, Vec<String>, bool)> = Vec::new();
        for t in types {
            let kind = t["name"].as_str().unwrap_or("");
            for s in t["states"].as_array().map(Vec::as_slice).unwrap_or(&[]) {
                let Some(state) = s["name"].as_str() else {
                    continue;
                };
                // Proposed and InProgress are open; a category Hive does
                // not know counts as open too.
                let category = s["category"].as_str().unwrap_or("").to_ascii_lowercase();
                let closed = ["resolved", "completed", "removed"].contains(&category.as_str());
                kinds
                    .by_type
                    .insert((kind.to_lowercase(), state.to_lowercase()), closed);
                let at = match names
                    .iter()
                    .position(|(n, _, _)| n.eq_ignore_ascii_case(state))
                {
                    Some(at) => at,
                    None => {
                        names.push((state.to_string(), Vec::new(), false));
                        names.len() - 1
                    }
                };
                if closed {
                    names[at].1.push(kind.to_string());
                } else {
                    names[at].2 = true;
                }
            }
        }
        for (state, closed_in, open_somewhere) in names {
            match (closed_in.is_empty(), open_somewhere) {
                (true, _) => {}
                (false, false) => kinds.closed.push(state),
                (false, true) => kinds.mixed.push((state, closed_in)),
            }
        }
        Some(kinds)
    }

    /// Whether a work item of this type in this state is open. A state Hive
    /// has not heard of counts as open.
    fn open(&self, kind: &str, state: &str) -> bool {
        if let Some(closed) = self
            .by_type
            .get(&(kind.to_lowercase(), state.to_lowercase()))
        {
            return !closed;
        }
        !self.closed.iter().any(|c| c.eq_ignore_ascii_case(state))
    }
}

/// A text as a WIQL string: in single quotes, each one inside doubled.
fn quoted(text: &str) -> String {
    format!("'{}'", text.replace('\'', "''"))
}

/// The query for the project's open work items with every tag, oldest first.
fn wiql(kinds: &Kinds, tags: &[String]) -> String {
    let list = |names: &[String]| {
        names
            .iter()
            .map(|n| quoted(n))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let mut q =
        String::from("SELECT [System.Id] FROM WorkItems WHERE [System.TeamProject] = @project");
    if !kinds.closed.is_empty() {
        q.push_str(&format!(
            " AND [System.State] NOT IN ({})",
            list(&kinds.closed)
        ));
    }
    for (state, types) in &kinds.mixed {
        q.push_str(&format!(
            " AND ([System.State] <> {} OR [System.WorkItemType] NOT IN ({}))",
            quoted(state),
            list(types)
        ));
    }
    for tag in tags {
        q.push_str(&format!(" AND [System.Tags] CONTAINS {}", quoted(tag)));
    }
    q.push_str(" ORDER BY [System.CreatedDate] ASC");
    q
}

impl Azure {
    pub(crate) fn new(t: &Target) -> Result<Azure> {
        let project = t.scope.trim().trim_matches('/');
        if project.is_empty() || project.contains('/') {
            bail!(
                "Azure DevOps needs the project's name, like Web Shop; \"{}\" is not one",
                t.scope.trim()
            );
        }
        let wrong = if t.auth == "basic" {
            "the personal access token is wrong or has expired"
        } else {
            "the token is wrong or has expired"
        };
        Ok(Azure {
            http: Http::new(t, "Azure DevOps", &[], wrong)?,
            project: project.to_string(),
            tags: listed(&t.filter),
            kinds: Mutex::new(None),
        })
    }

    /// `{organization}/{project}`: the root of everything about work items.
    fn project_url(&self) -> String {
        format!("{}/{}", self.http.base(), seg(&self.project))
    }

    fn wit(&self, what: &str, more: &[(&str, &str)]) -> String {
        let mut pairs = vec![API];
        pairs.extend_from_slice(more);
        format!("{}/_apis/wit/{what}?{}", self.project_url(), query(&pairs))
    }

    fn json(&self, a: &Answer) -> Result<Value> {
        self.http.json(a, Missing::Thing("project", &self.project))
    }

    fn kinds(&self) -> Result<Arc<Kinds>> {
        let mut kept = self.kinds.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(kinds) = kept.as_ref() {
            return Ok(kinds.clone());
        }
        let a = self.http.get(&self.wit("workitemtypes", &[]))?;
        let v = self.json(&a)?;
        let kinds = Arc::new(Kinds::of(&v).ok_or_else(|| self.http.stranger())?);
        *kept = Some(kinds.clone());
        Ok(kinds)
    }

    fn read(&self, v: &Value, kinds: &Kinds) -> Option<Issue> {
        let id = v["id"].as_u64()?;
        let f = &v["fields"];
        let text = |field: &str| f[field].as_str().unwrap_or("").to_string();
        let state = text("System.State");
        let kind = text("System.WorkItemType");
        // The description is HTML.
        let body = html_text(f["System.Description"].as_str().unwrap_or(""));
        let author = match &f["System.CreatedBy"] {
            Value::Object(who) => who
                .get("displayName")
                .or_else(|| who.get("uniqueName"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            // Older servers: "Riley Reporter <riley@acme.example>".
            Value::String(who) => who.split(" <").next().unwrap_or("").trim().to_string(),
            _ => String::new(),
        };
        Some(Issue {
            external_id: id.to_string(),
            key: format!("AB#{id}"),
            url: format!("{}/_workitems/edit/{id}", self.project_url()),
            title: one_line(&text("System.Title")),
            body: cap_body(&body),
            open: kinds.open(&kind, &state),
            status: state,
            kind,
            priority: text_of(&f[PRIORITY]),
            labels: text("System.Tags")
                .split(';')
                .map(str::trim)
                .filter(|t| !t.is_empty())
                .map(str::to_string)
                .collect(),
            author,
            updated_at: text("System.ChangedDate"),
        })
    }
}

impl Connector for Azure {
    fn probe(&self) -> Result<String> {
        let url = format!(
            "{}/_apis/projects/{}?{}",
            self.http.base(),
            seg(&self.project),
            query(&[API])
        );
        let a = self.http.get(&url)?;
        let project = self.json(&a)?;
        let Some(name) = project["name"].as_str() else {
            return Err(self.http.stranger());
        };
        // The types prove that this sign-in may read work items at all.
        self.kinds()?;
        Ok(format!(
            "Azure DevOps at {}, project {}{}",
            self.http.place(),
            one_line(name),
            self.http.reader(None)
        ))
    }

    fn open_issues(&self, limit: usize) -> Result<Listing> {
        if limit == 0 {
            return Ok(Listing::default());
        }
        let kinds = self.kinds()?;
        // One more than wanted: the only way to learn that more match.
        let top = limit.saturating_add(1).min(MOST).to_string();
        let a = self.http.post(
            &self.wit("wiql", &[("$top", top.as_str())]),
            &json!({"query": wiql(&kinds, &self.tags)}),
        )?;
        let v = self.json(&a)?;
        let mut ids: Vec<u64> = v["workItems"]
            .as_array()
            .ok_or_else(|| self.http.stranger())?
            .iter()
            .filter_map(|w| w["id"].as_u64())
            .collect();
        let truncated = ids.len() > limit;
        ids.truncate(limit);

        let mut read: HashMap<u64, Issue> = HashMap::new();
        for chunk in ids.chunks(BATCH) {
            let a = self.http.post(
                &self.wit("workitemsbatch", &[]),
                &json!({"ids": chunk, "fields": FIELDS, "errorPolicy": "Omit"}),
            )?;
            let v = self.json(&a)?;
            let items = v["value"].as_array().ok_or_else(|| self.http.stranger())?;
            // A work item removed since the query, or one this sign-in may
            // not read, comes back as null.
            for issue in items.iter().filter_map(|i| self.read(i, &kinds)) {
                read.insert(issue.external_id.parse().unwrap_or(0), issue);
            }
        }
        Ok(Listing {
            issues: ids.iter().filter_map(|id| read.remove(id)).collect(),
            total: None,
            truncated,
        })
    }

    fn issue(&self, external_id: &str) -> Result<Option<Issue>> {
        let id = external_id.trim();
        if id.is_empty() || !id.bytes().all(|b| b.is_ascii_digit()) {
            return Ok(None);
        }
        let kinds = self.kinds()?;
        let a = self.http.get(&self.wit(&format!("workitems/{id}"), &[]))?;
        if a.gone() {
            return Ok(None);
        }
        let v = self.json(&a)?;
        match self.read(&v, &kinds) {
            Some(issue) => Ok(Some(issue)),
            None => Err(self.http.stranger()),
        }
    }
}

/// HTML as plain text: tags dropped, a line break where `<br>` stands and
/// where a paragraph, a list item or another block starts or ends, entities
/// decoded.
fn html_text(html: &str) -> String {
    let mut out = String::new();
    let mut pre = false;
    let mut rest = html;
    while !rest.is_empty() {
        let Some(lt) = rest.find('<') else {
            push_text(&mut out, rest, pre);
            break;
        };
        push_text(&mut out, &rest[..lt], pre);
        let after = &rest[lt + 1..];
        if let Some(comment) = after.strip_prefix("!--") {
            rest = comment.find("-->").map_or("", |end| &comment[end + 3..]);
            continue;
        }
        // "a < b" is text; a tag starts with a letter or a slash.
        let tag_like = after.starts_with(|c: char| c.is_ascii_alphabetic() || c == '/');
        let Some(gt) = after.find('>').filter(|_| tag_like) else {
            out.push('<');
            rest = after;
            continue;
        };
        let tag = &after[..gt];
        rest = &after[gt + 1..];
        let closing = tag.starts_with('/');
        let name = tag
            .trim_start_matches('/')
            .chars()
            .take_while(char::is_ascii_alphanumeric)
            .collect::<String>()
            .to_ascii_lowercase();
        let line_end = |out: &mut String| {
            if !out.is_empty() && !out.ends_with('\n') {
                out.push('\n');
            }
        };
        match name.as_str() {
            // What a script or a style sheet holds is no text of the issue.
            "script" | "style" if !closing => {
                let end = rest.to_ascii_lowercase().find(&format!("</{name}"));
                rest = end
                    .and_then(|e| rest[e..].find('>').map(|g| &rest[e + g + 1..]))
                    .unwrap_or("");
            }
            "br" => out.push('\n'),
            "pre" => {
                pre = !closing;
                line_end(&mut out);
            }
            "p" | "div" | "li" | "ul" | "ol" | "tr" | "table" | "blockquote" | "hr" | "h1"
            | "h2" | "h3" | "h4" | "h5" | "h6" => line_end(&mut out),
            "td" | "th" if closing => push_text(&mut out, " ", false),
            _ => {}
        }
    }
    // No spaces at a line's end, no more than one empty line in a row.
    let mut tidy = String::with_capacity(out.len());
    let mut empty = 0;
    for line in out.lines() {
        let line = line.trim_end();
        empty = if line.is_empty() { empty + 1 } else { 0 };
        if empty <= 1 {
            tidy.push_str(line);
            tidy.push('\n');
        }
    }
    tidy.trim().to_string()
}

/// Text between tags: entities decoded and, outside `<pre>`, whitespace
/// collapsed as a browser does.
fn push_text(out: &mut String, raw: &str, pre: bool) {
    let text = decoded(raw);
    if pre {
        out.push_str(&text);
        return;
    }
    for c in text.chars() {
        if !c.is_whitespace() {
            out.push(c);
        } else if !out.is_empty() && !out.ends_with([' ', '\n']) {
            out.push(' ');
        }
    }
}

/// `&amp;`, `&lt;`, `&gt;`, `&quot;`, `&#39;`, `&apos;`, `&nbsp;` and the
/// numbered ones as the characters they stand for.
fn decoded(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after = &rest[amp + 1..];
        let end = after
            .char_indices()
            .take(10)
            .find(|(_, c)| *c == ';')
            .map(|(i, _)| i);
        let known = end.and_then(|end| {
            let name = &after[..end];
            let c = match name {
                "amp" => '&',
                "lt" => '<',
                "gt" => '>',
                "quot" => '"',
                "apos" => '\'',
                "nbsp" => '\u{a0}',
                _ => {
                    let number = name.strip_prefix('#')?;
                    let code = match number.strip_prefix(['x', 'X']) {
                        Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                        None => number.parse().ok()?,
                    };
                    char::from_u32(code)?
                }
            };
            Some((c, end))
        });
        match known {
            Some((c, end)) => {
                out.push(c);
                rest = &after[end + 1..];
            }
            None => {
                out.push('&');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use base64::Engine;
    use base64::engine::general_purpose::STANDARD;
    use hive_testutil::httptest::{Request, Response, Server};
    use serde_json::{Value, json};

    use super::*;
    use crate::connector::connect;
    use crate::http::testing::*;

    const ROOT: &str = "/acme/Web%20Shop/_apis/wit";
    const SIGN_IN: &str =
        "https://spsprodcus4.vssps.visualstudio.example/_signin?realm=dev.azure.com&reply_to=x";

    fn types() -> Value {
        let field =
            |name: &str| json!({"referenceName": name, "name": name, "alwaysRequired": false});
        json!({"count": 2, "value": [
            {"name": "Bug", "referenceName": "Microsoft.VSTS.WorkItemTypes.Bug",
             "fields": [field("System.Title"), field(PRIORITY)],
             "states": [
                {"name": "New", "color": "b2b2b2", "category": "Proposed"},
                {"name": "Active", "color": "007acc", "category": "InProgress"},
                {"name": "Resolved", "color": "ff9d00", "category": "Resolved"},
                {"name": "Closed", "color": "339933", "category": "Completed"}
             ]},
            {"name": "Task", "referenceName": "Microsoft.VSTS.WorkItemTypes.Task",
             "fields": [field("System.Title"), field(PRIORITY)],
             "states": [
                {"name": "To Do", "category": "Proposed"},
                {"name": "Doing", "category": "InProgress"},
                {"name": "Done", "category": "Completed"},
                {"name": "Closed", "category": "Completed"},
                {"name": "Won't fix", "category": "Removed"}
             ]}
        ]})
    }

    fn item(id: u64, kind: &str, state: &str) -> Value {
        json!({
            "id": id,
            "rev": 3,
            "fields": {
                "System.Id": id,
                "System.Title": format!("Basket {id}\n  loses its items"),
                "System.State": state,
                "System.WorkItemType": kind,
                "System.Description": "<div>It <b>stops</b>&nbsp;here.</div><div><br></div><ul><li>once &amp; again</li><li>see <a href=\"https://acme.example/log?a=1&amp;b=2\">the log</a></li></ul>",
                "System.Tags": "checkout; payments",
                "System.ChangedDate": "2026-12-01T09:30:00.12Z",
                "System.CreatedBy": {"displayName": "Riley Reporter", "uniqueName": "riley@acme.example", "id": "7"},
                "Microsoft.VSTS.Common.Priority": 2
            },
            "url": format!("https://dev.azure.com/acme/_apis/wit/workItems/{id}")
        })
    }

    fn signed(req: &Request) -> bool {
        let pat = STANDARD.encode(format!(":{SECRET}"));
        req.header("authorization") == Some(format!("Basic {pat}").as_str())
    }

    /// An organization "acme" with the project "Web Shop" and `count` open
    /// work items. The oldest has the highest id, so creation order is not
    /// id order; the batch answers in id order, and with a null for item 302.
    fn devops(count: u64) -> (Server, Seen) {
        let seen = Seen::default();
        let s = seen.clone();
        let srv = Server::new(move |req| {
            s.note(req);
            if !signed(req) {
                // What Azure DevOps does to a wrong or a missing token.
                return if req.header("authorization").is_some() {
                    Response::new(302).header("Location", SIGN_IN)
                } else {
                    Response::text(
                        203,
                        "<html><head><title>Azure DevOps Services | Sign In</title></head></html>",
                    )
                };
            }
            assert_eq!(
                param(req, "api-version").as_deref(),
                Some("6.0"),
                "{}",
                req.uri
            );
            let created: Vec<u64> = (0..count).map(|i| 300 + count - i).collect();
            match (req.method.as_str(), req.path()) {
                ("GET", "/acme/_apis/projects/Web%20Shop") => Response::json(
                    200,
                    &json!({"id": "cbb18261", "name": "Web Shop", "state": "wellFormed", "visibility": "private"}),
                ),
                ("GET", p) if p.starts_with("/acme/_apis/projects/") => Response::json(
                    404,
                    &json!({"$id": "1", "message": "TF200016: The following project does not exist: Nope. Verify that the name of the project is correct and that the project exists on the specified Azure DevOps Server.", "typeKey": "ProjectDoesNotExistWithNameException"}),
                ),
                ("GET", "/acme/Web%20Shop/_apis/wit/workitemtypes") => {
                    Response::json(200, &types())
                }
                ("POST", "/acme/Web%20Shop/_apis/wit/wiql") => {
                    let top: usize = param(req, "$top").expect("$top").parse().expect("n");
                    let ids: Vec<Value> = created
                        .iter()
                        .take(top)
                        .map(|id| json!({"id": id, "url": "u"}))
                        .collect();
                    Response::json(200, &json!({"queryType": "flat", "workItems": ids}))
                }
                ("POST", "/acme/Web%20Shop/_apis/wit/workitemsbatch") => {
                    let asked = req.json().expect("json body");
                    let mut ids: Vec<u64> = asked["ids"]
                        .as_array()
                        .expect("ids")
                        .iter()
                        .map(|i| i.as_u64().expect("id"))
                        .collect();
                    ids.sort_unstable();
                    let value: Vec<Value> = ids
                        .iter()
                        .map(|id| {
                            if *id == 302 {
                                Value::Null
                            } else {
                                item(*id, "Bug", "Active")
                            }
                        })
                        .collect();
                    Response::json(200, &json!({"count": value.len(), "value": value}))
                }
                ("GET", "/acme/Web%20Shop/_apis/wit/workitems/301") => {
                    Response::json(200, &item(301, "Bug", "Active"))
                }
                ("GET", "/acme/Web%20Shop/_apis/wit/workitems/900") => {
                    Response::json(200, &item(900, "Task", "Done"))
                }
                ("GET", "/acme/Web%20Shop/_apis/wit/workitems/901") => {
                    let mut old = item(901, "Bug", "Resolved");
                    old["fields"]["System.CreatedBy"] =
                        json!("Riley Reporter <riley@acme.example>");
                    old["fields"]
                        .as_object_mut()
                        .expect("fields")
                        .remove(PRIORITY);
                    Response::json(200, &old)
                }
                ("GET", "/acme/Web%20Shop/_apis/wit/workitems/902") => {
                    Response::json(200, &item(902, "Task", "Reopened by QA"))
                }
                ("GET", p) if p.starts_with("/acme/Web%20Shop/_apis/wit/workitems/") => {
                    Response::json(
                        404,
                        &json!({"$id": "1", "innerException": null, "message": "TF401232: Work item 5000 does not exist, or you do not have permissions to read it.", "typeKey": "WorkItemUnauthorizedAccessException", "errorCode": 0, "eventId": 3200}),
                    )
                }
                _ => Response::text(404, "<html>Page not found</html>"),
            }
        });
        (srv, seen)
    }

    fn shop(srv: &Server) -> Target {
        let mut t = basic(
            target("azure-devops", &format!("{}/acme", srv.url()), "Web Shop"),
            "",
        );
        t.filter = "checkout, it's urgent".into();
        t
    }

    const WIQL: &str = "SELECT [System.Id] FROM WorkItems WHERE [System.TeamProject] = @project AND [System.State] NOT IN ('Resolved', 'Closed', 'Done', 'Won''t fix') AND [System.Tags] CONTAINS 'checkout' AND [System.Tags] CONTAINS 'it''s urgent' ORDER BY [System.CreatedDate] ASC";

    #[test]
    fn probe_names_the_project_after_reading_its_types() {
        let (srv, seen) = devops(3);
        let host = srv.url().replace("http://", "");
        let t = shop(&srv);
        let found = connect(&t).expect("connector").probe().expect("probe");
        assert_eq!(
            found,
            format!("Azure DevOps at {host}/acme, project Web Shop, signed in.")
        );
        assert_eq!(
            seen.calls(),
            vec![
                "GET /acme/_apis/projects/Web%20Shop".to_string(),
                format!("GET {ROOT}/workitemtypes"),
            ]
        );
        assert_eq!(seen.all()[0].query(), "api-version=6.0");
    }

    #[test]
    fn a_wrong_or_missing_token_is_a_sign_in_page_said_plainly() {
        let (srv, _) = devops(3);
        let mut t = shop(&srv);
        t.secret = "an-old-token".into();
        let c = connect(&t).expect("connector");
        let said = "Azure DevOps sent Hive to a sign-in page: the token is wrong or has expired, or these issues are not public";
        assert_eq!(c.probe().expect_err("302").to_string(), said);
        assert_eq!(c.open_issues(5).expect_err("302").to_string(), said);
        assert_eq!(c.issue("301").expect_err("302").to_string(), said);

        // Without a sign-in the page itself comes back, with 203.
        let anonymous = target("azure-devops", &format!("{}/acme", srv.url()), "Web Shop");
        let e = connect(&anonymous)
            .expect("connector")
            .probe()
            .expect_err("203");
        assert_eq!(
            e.to_string(),
            "Azure DevOps sent Hive to a sign-in page: the token is wrong or has expired, or these issues are not public"
        );

        // A server that answers a wrong token with a plain 401.
        let plain = Server::new(|_| Response::text(401, ""));
        let t = basic(target("azure-devops", &plain.url(), "Web Shop"), "");
        let e = connect(&t)
            .expect("connector")
            .probe()
            .expect_err("401")
            .to_string();
        assert_eq!(
            e,
            "Azure DevOps answered 401: the personal access token is wrong or has expired"
        );
        assert_no_secret(&e, &t);
        assert_no_secret(&format!("{t:?}"), &t);
    }

    #[test]
    fn probe_says_what_is_wrong() {
        let (srv, _) = devops(3);
        let mut t = shop(&srv);
        t.scope = "Nope".into();
        let e = connect(&t)
            .expect("connector")
            .probe()
            .expect_err("no project");
        assert_eq!(
            e.to_string(),
            "Azure DevOps has no project Nope, or this token cannot see it"
        );
        // The organization's name is wrong: nothing there speaks JSON.
        let t = basic(
            target("azure-devops", &format!("{}/nobody", srv.url()), "Web Shop"),
            "",
        );
        let e = connect(&t)
            .expect("connector")
            .probe()
            .expect_err("no organization");
        assert_eq!(
            e.to_string(),
            format!(
                "{}/nobody did not answer like Azure DevOps (is the address right?)",
                srv.url()
            )
        );
        for scope in ["", " / ", "Web Shop/Team A"] {
            let e = connect(&target("azure-devops", &srv.url(), scope))
                .err()
                .expect("a scope that is no project");
            assert!(e.to_string().contains("needs the project's name"), "{e}");
        }
    }

    #[test]
    fn open_issues_ask_for_what_is_not_done_and_keep_the_order_of_creation() {
        let (srv, seen) = devops(5);
        let t = shop(&srv);
        let c = connect(&t).expect("connector");
        let got = c.open_issues(3).expect("issues");
        let ids: Vec<&str> = got.issues.iter().map(|i| i.external_id.as_str()).collect();
        assert_eq!(ids, vec!["305", "304", "303"], "oldest first, not by id");
        assert!(got.truncated);
        assert_eq!(got.total, None);
        assert_eq!(
            seen.calls(),
            vec![
                format!("GET {ROOT}/workitemtypes"),
                format!("POST {ROOT}/wiql"),
                format!("POST {ROOT}/workitemsbatch"),
            ]
        );
        let all = seen.all();
        assert_eq!(all[1].query(), "api-version=6.0&$top=4");
        assert_eq!(all[1].json().expect("body"), json!({"query": WIQL}));
        assert_eq!(
            all[2].json().expect("body"),
            json!({
                "ids": [305, 304, 303],
                "fields": ["System.Id", "System.Title", "System.State", "System.WorkItemType",
                           "System.Description", "System.Tags", "System.ChangedDate", "System.CreatedBy",
                           "Microsoft.VSTS.Common.Priority"],
                "errorPolicy": "Omit"
            })
        );
        let pat = STANDARD.encode(format!(":{SECRET}"));
        assert_eq!(
            all[2].header("authorization"),
            Some(format!("Basic {pat}").as_str())
        );

        let first = &got.issues[0];
        assert_eq!(first.key, "AB#305");
        assert_eq!(
            first.url,
            format!("{}/acme/Web%20Shop/_workitems/edit/305", srv.url())
        );
        assert_eq!(first.title, "Basket 305 loses its items");
        assert_eq!(first.body, "It stops here.\n\nonce & again\nsee the log");
        assert_eq!(first.status, "Active");
        assert!(first.open);
        assert_eq!(first.kind, "Bug");
        assert_eq!(first.priority, "2");
        assert_eq!(first.labels, vec!["checkout", "payments"]);
        assert_eq!(first.author, "Riley Reporter");
        assert_eq!(first.updated_at, "2026-12-01T09:30:00.12Z");

        // All five fit: nothing cut; the null in the batch (302) is skipped.
        let got = c.open_issues(5).expect("issues");
        let ids: Vec<&str> = got.issues.iter().map(|i| i.external_id.as_str()).collect();
        assert_eq!(ids, vec!["305", "304", "303", "301"]);
        assert!(!got.truncated);
        assert!(c.open_issues(0).expect("nothing asked").issues.is_empty());
        let types = seen
            .calls()
            .iter()
            .filter(|c| c.ends_with("/workitemtypes"))
            .count();
        assert_eq!(types, 1, "the types are read once per connector");
    }

    #[test]
    fn work_items_are_read_two_hundred_at_a_time() {
        let (srv, seen) = devops(450);
        let c = connect(&shop(&srv)).expect("connector");
        let got = c.open_issues(420).expect("issues");
        assert_eq!(got.issues.len(), 420);
        assert!(got.truncated);
        assert_eq!(got.issues[0].external_id, "750");
        assert_eq!(got.issues[419].external_id, "331");
        let numbers: Vec<u64> = got
            .issues
            .iter()
            .map(|i| i.external_id.parse().expect("n"))
            .collect();
        assert!(
            numbers.windows(2).all(|w| w[0] > w[1]),
            "the query's order is kept"
        );
        let all = seen.all();
        assert_eq!(all[1].query(), "api-version=6.0&$top=421");
        let sizes: Vec<usize> = all
            .iter()
            .filter(|r| r.path().ends_with("/workitemsbatch"))
            .map(|r| {
                r.json().expect("body")["ids"]
                    .as_array()
                    .expect("ids")
                    .len()
            })
            .collect();
        assert_eq!(sizes, vec![200, 200, 20]);
    }

    #[test]
    fn one_work_item_is_read_open_closed_or_gone() {
        let (srv, seen) = devops(3);
        let c = connect(&shop(&srv)).expect("connector");
        let open = c.issue("301").expect("read").expect("found");
        assert_eq!(
            (open.key.as_str(), open.status.as_str(), open.open),
            ("AB#301", "Active", true)
        );
        let done = c.issue("900").expect("read").expect("found");
        assert_eq!(
            (done.kind.as_str(), done.status.as_str(), done.open),
            ("Task", "Done", false)
        );
        // An older server: the author as text, no priority.
        let old = c.issue("901").expect("read").expect("found");
        assert_eq!(old.author, "Riley Reporter");
        assert_eq!(old.priority, "");
        assert!(!old.open, "Resolved counts as done");
        // A state no type names counts as open.
        let odd = c.issue("902").expect("read").expect("found");
        assert!(odd.open);
        assert_eq!(c.issue("5000").expect("read"), None);
        let asked = seen.all().len();
        assert_eq!(c.issue("").expect("read"), None);
        assert_eq!(c.issue("301?x=1").expect("read"), None);
        assert_eq!(seen.all().len(), asked);
        assert_eq!(
            seen.calls()[..2],
            [
                format!("GET {ROOT}/workitemtypes"),
                format!("GET {ROOT}/workitems/301")
            ]
        );
        assert_eq!(seen.all()[1].query(), "api-version=6.0");
    }

    #[test]
    fn the_query_leaves_out_every_state_that_counts_as_done() {
        let kinds = Kinds::of(&types()).expect("types");
        assert_eq!(
            kinds.closed,
            vec!["Resolved", "Closed", "Done", "Won't fix"]
        );
        assert!(kinds.mixed.is_empty());
        assert_eq!(
            wiql(&kinds, &[]),
            "SELECT [System.Id] FROM WorkItems WHERE [System.TeamProject] = @project AND [System.State] NOT IN ('Resolved', 'Closed', 'Done', 'Won''t fix') ORDER BY [System.CreatedDate] ASC"
        );
        assert!(kinds.open("bug", "ACTIVE"));
        assert!(!kinds.open("Bug", "Closed"));
        assert!(
            !kinds.open("Epic", "Done"),
            "a type Hive has not seen, a state it has"
        );
        assert!(kinds.open("Epic", "Waiting"));

        // A state done in one type and still open in another.
        let mixed = Kinds::of(&json!({"value": [
            {"name": "Bug", "states": [{"name": "Ready", "category": "Completed"}, {"name": "New", "category": "Proposed"}]},
            {"name": "Story", "states": [{"name": "Ready", "category": "InProgress"}, {"name": "Parked", "category": "Odd"}]}
        ]}))
        .expect("types");
        assert_eq!(
            wiql(&mixed, &["a".to_string()]),
            "SELECT [System.Id] FROM WorkItems WHERE [System.TeamProject] = @project AND ([System.State] <> 'Ready' OR [System.WorkItemType] NOT IN ('Bug')) AND [System.Tags] CONTAINS 'a' ORDER BY [System.CreatedDate] ASC"
        );
        assert!(!mixed.open("Bug", "Ready"));
        assert!(mixed.open("Story", "Ready"));
        assert!(
            mixed.open("Story", "Parked"),
            "an unknown category counts as open"
        );
        assert!(Kinds::of(&json!({"message": "no"})).is_none());
    }

    #[test]
    fn html_becomes_the_text_a_person_reads() {
        assert_eq!(html_text(""), "");
        assert_eq!(html_text("plain &amp; simple"), "plain & simple");
        assert_eq!(
            html_text("<p>One</p><p>Two<br/>Three</p><DIV>Four</DIV>"),
            "One\nTwo\nThree\nFour"
        );
        assert_eq!(
            html_text(
                "<div>a   b\n c</div><div><br></div><div><br></div><div><br></div><div>d&nbsp;&nbsp;e</div>"
            ),
            "a b c\n\nd e"
        );
        assert_eq!(
            html_text("&lt;b&gt; is &quot;bold&quot;, it&#39;s &#x41;&#66; &unknown; &"),
            "<b> is \"bold\", it's AB &unknown; &"
        );
        assert_eq!(html_text("if a < b and b > c"), "if a < b and b > c");
        assert_eq!(
            html_text("<div>if a < b and b > c</div>"),
            "if a < b and b > c"
        );
        assert_eq!(
            html_text(
                "<style>p{color:red}</style>Seen<script>alert('<p>')</script><!-- note --> here"
            ),
            "Seen here"
        );
        assert_eq!(
            html_text("<pre>line 1\n  line 2</pre>after"),
            "line 1\n  line 2\nafter"
        );
        assert_eq!(
            html_text(
                "<a href='https://acme.example'>https://acme.example</a> <a href=\"#top\">top</a> <a>bare</a>"
            ),
            "https://acme.example top bare"
        );
        assert_eq!(
            html_text(
                "<table><tr><td>a</td><td>b</td></tr><tr><td>c</td></tr></table><img src=\"x.png\" alt=\"The basket\"><img src=x.png>"
            ),
            "a b\nc"
        );
        assert_eq!(html_text("<h2>Steps</h2><ol><li>é</li></ol>"), "Steps\né");
    }

    #[test]
    fn what_the_server_echoes_back_never_shows_the_secret() {
        let srv = Server::new(|req| {
            let sent = req.header("authorization").unwrap_or("").to_string();
            Response::json(
                400,
                &json!({"$id": "1", "message": format!("VS402337: bad request with {sent}")}),
            )
        });
        let t = basic(target("azure-devops", &srv.url(), "Web Shop"), "");
        let c = connect(&t).expect("connector");
        for e in [
            c.probe().expect_err("probe").to_string(),
            c.open_issues(5).expect_err("list").to_string(),
            c.issue("301").expect_err("one").to_string(),
        ] {
            assert_no_secret(&e, &t);
            assert!(e.starts_with("Azure DevOps answered 400: VS402337"), "{e}");
            assert!(e.contains("[redacted]"), "{e}");
        }
    }
}
