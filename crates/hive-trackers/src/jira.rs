//! Jira, both editions. They share the issue shape and the JQL; they differ in
//! how a search is paged (Cloud: `/search/jql` with a page token; Data Center:
//! `/search` with a start index) and in how a filter is checked.

use anyhow::{Result, anyhow, bail};
use serde_json::{Value, json};

use crate::connector::{Connector, Issue, Listing, Target, cap_body, one_line, text_of};
use crate::http::{Answer, Http, Missing, query, seg};

const FIELDS: &str =
    "summary,description,status,priority,labels,issuetype,reporter,created,updated";
/// The most issues Jira is asked for in one page.
const PAGE: usize = 100;

pub(crate) struct Jira {
    http: Http,
    cloud: bool,
    scope: String,
    filter: String,
}

impl Jira {
    pub(crate) fn new(t: &Target) -> Result<Jira> {
        let cloud = t.kind == "jira-cloud";
        let wrong = match (cloud, t.auth.as_str()) {
            (true, "basic") => "the email or the API token is wrong",
            (false, "basic") => "the user name or the password is wrong",
            (false, _) => "the personal access token is wrong or has expired",
            (true, _) => "the token is wrong or has expired",
        };
        Ok(Jira {
            http: Http::new(t, "Jira", &[], wrong)?,
            cloud,
            scope: t.scope.trim().to_string(),
            filter: t.filter.trim().to_string(),
        })
    }

    fn api(&self, path: &str) -> String {
        format!("{}/rest/api/{path}", self.http.base())
    }

    fn jql(&self) -> String {
        jql(&self.scope, &self.filter)
    }

    /// The sentence for a query Jira turns down.
    fn refused(&self, said: Option<String>) -> anyhow::Error {
        let said = said.unwrap_or_else(|| "it gave no reason".to_string());
        if self.filter.is_empty() {
            anyhow!("Jira does not accept Hive's query: {said}")
        } else {
            anyhow!("Jira does not accept the filter: {said}")
        }
    }

    /// A search answer as JSON. A 400 is Jira turning the query down.
    fn searched(&self, a: &Answer) -> Result<Value> {
        if a.status == 400 {
            return Err(self.refused(self.http.said(a)));
        }
        self.http.json(a, Missing::Address)
    }

    /// Cloud says nothing about a filter it cannot run: the search answers
    /// 200 with no issues. Its parser is asked instead.
    fn check_cloud(&self) -> Result<()> {
        let url = format!("{}?validation=strict", self.api("3/jql/parse"));
        let a = self.http.post(&url, &json!({"queries": [self.jql()]}))?;
        let v = self.searched(&a)?;
        match v["queries"][0]["errors"][0].as_str() {
            Some(first) => Err(self.refused(Some(one_line(first)))),
            None => Ok(()),
        }
    }

    /// Data Center answers 400 to a search it cannot run; none is listed.
    fn check_dc(&self) -> Result<()> {
        let jql = self.jql();
        let q = query(&[("jql", jql.as_str()), ("maxResults", "0")]);
        let a = self.http.get(&format!("{}?{q}", self.api("2/search")))?;
        self.searched(&a).map(|_| ())
    }

    fn cloud_issues(&self, limit: usize) -> Result<Listing> {
        let jql = self.jql();
        let mut issues = Vec::new();
        let mut taken = 0;
        let mut token = String::new();
        let mut truncated = false;
        loop {
            let room = limit - taken;
            let size = room.min(PAGE).to_string();
            let mut pairs = vec![
                ("jql", jql.as_str()),
                ("maxResults", size.as_str()),
                ("fields", FIELDS),
            ];
            if !token.is_empty() {
                pairs.push(("nextPageToken", token.as_str()));
            }
            let a = self
                .http
                .get(&format!("{}?{}", self.api("2/search/jql"), query(&pairs)))?;
            let v = self.searched(&a)?;
            let page = v["issues"].as_array().ok_or_else(|| self.http.stranger())?;
            let next = v["nextPageToken"].as_str().unwrap_or("").to_string();
            let last = next.is_empty() || v["isLast"].as_bool() == Some(true);
            issues.extend(page.iter().take(room).filter_map(|i| self.read(i)));
            taken += page.len().min(room);
            if page.len() > room {
                truncated = true;
                break;
            }
            if last || page.is_empty() {
                break;
            }
            if taken >= limit {
                truncated = true;
                break;
            }
            token = next;
        }
        let total = if truncated {
            self.count(&jql).filter(|n| *n > taken as u64)
        } else {
            Some(taken as u64)
        };
        Ok(Listing {
            issues,
            total,
            truncated,
        })
    }

    /// How many issues match, as Cloud estimates it; `None` when it does not say.
    fn count(&self, jql: &str) -> Option<u64> {
        let url = self.api("3/search/approximate-count");
        let a = self.http.post(&url, &json!({"jql": jql})).ok()?;
        if !a.ok() {
            return None;
        }
        a.value()?["count"].as_u64()
    }

    fn dc_issues(&self, limit: usize) -> Result<Listing> {
        let jql = self.jql();
        let mut issues = Vec::new();
        let mut taken = 0;
        let mut start = 0;
        let mut total = None;
        let mut more = false;
        while taken < limit {
            let room = limit - taken;
            let size = room.min(PAGE);
            let (at, max) = (start.to_string(), size.to_string());
            let q = query(&[
                ("jql", jql.as_str()),
                ("startAt", at.as_str()),
                ("maxResults", max.as_str()),
                ("fields", FIELDS),
            ]);
            let a = self.http.get(&format!("{}?{q}", self.api("2/search")))?;
            let v = self.searched(&a)?;
            let page = v["issues"].as_array().ok_or_else(|| self.http.stranger())?;
            total = v["total"].as_u64();
            issues.extend(page.iter().take(room).filter_map(|i| self.read(i)));
            taken += page.len().min(room);
            start += page.len();
            // Without a total, a full page is the only sign that more follow.
            more = page.len() >= size;
            if page.is_empty() || total.is_some_and(|t| start as u64 >= t) {
                more = false;
                break;
            }
            if total.is_none() && !more {
                break;
            }
        }
        let truncated = match total {
            Some(t) => t > taken as u64,
            None => more,
        };
        Ok(Listing {
            issues,
            total,
            truncated,
        })
    }

    /// One issue of a search or of `/issue/{id}`; `None` when it is not one.
    fn read(&self, v: &Value) -> Option<Issue> {
        let id = text_of(&v["id"]);
        let key = v["key"].as_str().unwrap_or("");
        if id.is_empty() || key.is_empty() {
            return None;
        }
        let f = &v["fields"];
        let name = |field: &str| f[field]["name"].as_str().unwrap_or("").to_string();
        Some(Issue {
            external_id: id,
            key: key.to_string(),
            url: format!("{}/browse/{key}", self.http.base()),
            title: one_line(f["summary"].as_str().unwrap_or("")),
            body: cap_body(&description(&f["description"])),
            status: name("status"),
            // A status Jira puts in no category is not known to be done.
            open: f["status"]["statusCategory"]["key"].as_str() != Some("done"),
            kind: name("issuetype"),
            priority: name("priority"),
            labels: f["labels"]
                .as_array()
                .map(|l| l.iter().map(text_of).filter(|s| !s.is_empty()).collect())
                .unwrap_or_default(),
            author: f["reporter"]["displayName"]
                .as_str()
                .or_else(|| f["reporter"]["name"].as_str())
                .unwrap_or("")
                .to_string(),
            updated_at: f["updated"].as_str().unwrap_or("").to_string(),
        })
    }
}

impl Connector for Jira {
    fn probe(&self) -> Result<String> {
        let a = self.http.get(&self.api("2/serverInfo"))?;
        let info = self.http.json(&a, Missing::Address)?;
        let deployment = info["deploymentType"].as_str().unwrap_or("");
        if deployment.is_empty() && info.get("version").is_none() && info.get("baseUrl").is_none() {
            return Err(self.http.stranger());
        }
        // Old Data Center versions name no deployment type; Cloud always does.
        match (self.cloud, deployment.eq_ignore_ascii_case("cloud")) {
            (true, false) => {
                bail!("This Jira is a Data Center site; choose Jira Data Center for it")
            }
            (false, true) => bail!("This Jira is a Cloud site; choose Jira Cloud for it"),
            _ => {}
        }
        let edition = if self.cloud {
            "Jira Cloud"
        } else {
            "Jira Data Center"
        };
        let mut found = format!("{edition} at {}", self.http.place());
        let title = one_line(info["serverTitle"].as_str().unwrap_or(""));
        if !title.is_empty() {
            found.push_str(&format!(" ({title})"));
        }

        // A public site answers a search made with a wrong sign-in as if
        // nobody had signed in: only /myself says whether the sign-in holds.
        let mut who = None;
        if self.http.signed_in() {
            let a = self.http.get(&self.api("2/myself"))?;
            let me = self.http.json(&a, Missing::Address)?;
            who = ["displayName", "name", "emailAddress"]
                .iter()
                .find_map(|k| me[*k].as_str())
                .map(one_line)
                .filter(|n| !n.is_empty());
        }

        if !self.scope.is_empty() {
            let url = format!("{}/{}", self.api("2/project"), seg(&self.scope));
            let a = self.http.get(&url)?;
            let p = self.http.json(&a, Missing::Thing("project", &self.scope))?;
            let key = p["key"].as_str().unwrap_or(&self.scope);
            found.push_str(&format!(", project {key}"));
            let name = one_line(p["name"].as_str().unwrap_or(""));
            if !name.is_empty() {
                found.push_str(&format!(" ({name})"));
            }
        }

        if self.cloud {
            self.check_cloud()?;
        } else {
            self.check_dc()?;
        }

        found.push_str(&self.http.reader(who.as_deref()));
        Ok(found)
    }

    fn open_issues(&self, limit: usize) -> Result<Listing> {
        if limit == 0 {
            return Ok(Listing::default());
        }
        if self.cloud {
            self.cloud_issues(limit)
        } else {
            self.dc_issues(limit)
        }
    }

    fn issue(&self, external_id: &str) -> Result<Option<Issue>> {
        let id = external_id.trim();
        if id.is_empty() {
            return Ok(None);
        }
        let q = query(&[("fields", FIELDS)]);
        let a = self
            .http
            .get(&format!("{}/{}?{q}", self.api("2/issue"), seg(id)))?;
        if a.gone() {
            return Ok(None);
        }
        // Data Center answers "Login Required" (401) when a reader without a
        // sign-in asks for an issue that is gone or not public.
        if matches!(a.status, 401 | 403) && !self.http.signed_in() {
            return Ok(None);
        }
        let v = self.http.json(&a, Missing::Address)?;
        match self.read(&v) {
            Some(issue) => Ok(Some(issue)),
            None => Err(self.http.stranger()),
        }
    }
}

/// The JQL Hive sends: the project, nothing that is done, the owner's own
/// condition, oldest first.
fn jql(scope: &str, filter: &str) -> String {
    let mut q = String::new();
    if !scope.is_empty() {
        let key = scope.replace('\\', "\\\\").replace('"', "\\\"");
        q.push_str(&format!("project = \"{key}\" AND "));
    }
    q.push_str("statusCategory != Done");
    let filter = filter.trim();
    if !filter.is_empty() {
        q.push_str(&format!(" AND ({filter})"));
    }
    q.push_str(" ORDER BY created ASC");
    q
}

/// The description as text. With `/rest/api/2` it is wiki markup in a string
/// on both editions; a document object (ADF) is flattened to its text.
fn description(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Object(_) => {
            let mut out = String::new();
            flatten(v, &mut out);
            out
        }
        _ => String::new(),
    }
}

fn flatten(node: &Value, out: &mut String) {
    let kind = node["type"].as_str().unwrap_or("");
    match kind {
        "text" => out.push_str(node["text"].as_str().unwrap_or("")),
        "hardBreak" => out.push('\n'),
        _ => {}
    }
    if let Some(children) = node["content"].as_array() {
        for child in children {
            flatten(child, out);
        }
    }
    match kind {
        "paragraph" | "heading" | "codeBlock" | "listItem" | "blockquote" | "tableRow"
        | "panel" | "rule"
            if !out.is_empty() && !out.ends_with('\n') =>
        {
            out.push('\n');
        }
        "tableCell" | "tableHeader" if !out.ends_with([' ', '\n']) => out.push(' '),
        _ => {}
    }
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

    const EMAIL: &str = "dana@acme.example";

    fn issue_json(n: u64, category: &str, status: &str) -> Value {
        json!({
            "expand": "renderedFields,names",
            "id": (10_000 + n).to_string(),
            "self": format!("https://acme.example/rest/api/2/issue/{}", 10_000 + n),
            "key": format!("SHOP-{n}"),
            "fields": {
                "summary": format!("Checkout fails\n  for basket {n}"),
                "description": "h2. Steps\r\n# open the basket\r\n# pay",
                "status": {"name": status, "statusCategory": {"id": 4, "key": category}},
                "priority": {"name": "Major", "id": "3"},
                "labels": ["checkout", "payments"],
                "issuetype": {"name": "Bug", "subtask": false},
                "reporter": {"displayName": "Riley Reporter"},
                "created": "2026-11-01T10:00:00.000+0000",
                "updated": "2026-12-04T21:06:25.457-0800"
            }
        })
    }

    fn signed(req: &Request) -> Option<bool> {
        let pair = STANDARD.encode(format!("{EMAIL}:{SECRET}"));
        req.header("authorization")
            .map(|a| a == format!("Basic {pair}") || a == format!("Bearer {SECRET}"))
    }

    /// A Jira of one edition under `prefix`, with `count` open issues in the
    /// project SHOP, two to a page, and a closed issue 10099. Like a public
    /// site, it answers searches whoever asks; only /myself tells a wrong
    /// sign-in.
    fn site(cloud: bool, prefix: &'static str, count: u64) -> (Server, Seen) {
        let seen = Seen::default();
        let s = seen.clone();
        let srv = Server::new(move |req| {
            s.note(req);
            let Some(path) = req.path().strip_prefix(prefix) else {
                return Response::text(404, "<html>Not here</html>");
            };
            let jql = param(req, "jql").unwrap_or_default();
            let all: Vec<Value> = (1..=count)
                .map(|n| issue_json(n, "indeterminate", "In Progress"))
                .collect();
            let bad = |q: &str| q.contains("nosuchfield");
            let refusal = json!({
                "errorMessages": ["Field 'nosuchfield' does not exist or you do not have permission to view it."],
                "errors": {}
            });
            match (req.method.as_str(), path) {
                ("GET", "/rest/api/2/serverInfo") => Response::json(
                    200,
                    &json!({
                        "baseUrl": "https://acme.example",
                        "version": "10.3.1",
                        "deploymentType": if cloud { "Cloud" } else { "Server" },
                        "serverTitle": "Acme Jira"
                    }),
                ),
                ("GET", "/rest/api/2/myself") => match signed(req) {
                    Some(true) => Response::json(200, &json!({"displayName": "Dana Owner"})),
                    _ => Response::json(401, &json!({"errorMessages": ["Login Required"]})),
                },
                ("GET", "/rest/api/2/project/SHOP") => {
                    Response::json(200, &json!({"id": "10", "key": "SHOP", "name": "Web Shop"}))
                }
                ("GET", p) if p.starts_with("/rest/api/2/project/") => Response::json(
                    404,
                    &json!({"errorMessages": ["No project could be found with key 'NOPE'."], "errors": {}}),
                ),
                ("POST", "/rest/api/3/jql/parse") if cloud => {
                    let asked = req.json().expect("json body");
                    let q = asked["queries"][0].as_str().unwrap_or("").to_string();
                    let errors = if bad(&q) {
                        json!([
                            "Field 'nosuchfield' does not exist or you do not have permission to view it."
                        ])
                    } else {
                        json!([])
                    };
                    Response::json(200, &json!({"queries": [{"query": q, "errors": errors}]}))
                }
                ("GET", "/rest/api/2/search/jql") if cloud => {
                    if bad(&jql) {
                        // Cloud really does this: 200 and nothing.
                        return Response::json(200, &json!({"issues": [], "isLast": true}));
                    }
                    let from: usize = param(req, "nextPageToken")
                        .map(|t| t.trim_start_matches("page-").parse().expect("token"))
                        .unwrap_or(0);
                    let max: usize = param(req, "maxResults")
                        .expect("maxResults")
                        .parse()
                        .expect("n");
                    let to = (from + max.min(2)).min(all.len());
                    let mut answer = json!({"issues": all[from..to], "isLast": to == all.len()});
                    if to < all.len() {
                        answer["nextPageToken"] = json!(format!("page-{to}"));
                    }
                    Response::json(200, &answer)
                }
                ("POST", "/rest/api/3/search/approximate-count") if cloud => {
                    Response::json(200, &json!({"count": count}))
                }
                ("GET", "/rest/api/2/search") if cloud => Response::json(
                    410,
                    &json!({"errorMessages": ["The requested API has been removed."]}),
                ),
                ("GET", "/rest/api/2/search") => {
                    if bad(&jql) {
                        return Response::json(400, &refusal);
                    }
                    let from: usize = param(req, "startAt").map_or(0, |s| s.parse().expect("n"));
                    let max: usize = param(req, "maxResults")
                        .expect("maxResults")
                        .parse()
                        .expect("n");
                    let to = (from + max.min(2)).min(all.len());
                    Response::json(
                        200,
                        &json!({"startAt": from, "maxResults": max.min(2), "total": count, "issues": all[from.min(to)..to]}),
                    )
                }
                ("GET", "/rest/api/2/issue/10001") => {
                    Response::json(200, &issue_json(1, "indeterminate", "In Progress"))
                }
                ("GET", "/rest/api/2/issue/10099") => {
                    Response::json(200, &issue_json(99, "done", "Closed"))
                }
                ("GET", p) if p.starts_with("/rest/api/2/issue/") => match (cloud, signed(req)) {
                    (false, None) => Response::json(
                        401,
                        &json!({"errorMessages": ["Login Required"], "errors": {}}),
                    ),
                    (false, Some(false)) => Response::text(401, "Unauthorized (401)"),
                    _ => Response::json(
                        404,
                        &json!({"errorMessages": ["Issue Does Not Exist"], "errors": {}}),
                    ),
                },
                _ => Response::text(404, "<html>dead link</html>"),
            }
        });
        (srv, seen)
    }

    fn cloud_target(url: &str) -> Target {
        let mut t = basic(target("jira-cloud", url, "SHOP"), EMAIL);
        t.filter = "labels = checkout".into();
        t
    }

    const JQL: &str = "project = \"SHOP\" AND statusCategory != Done AND (labels = checkout) ORDER BY created ASC";

    #[test]
    fn the_query_names_the_project_leaves_out_what_is_done_and_reads_oldest_first() {
        assert_eq!(jql("", ""), "statusCategory != Done ORDER BY created ASC");
        assert_eq!(jql("SHOP", "labels = checkout"), JQL);
        assert_eq!(
            jql("A\"B\\C", ""),
            "project = \"A\\\"B\\\\C\" AND statusCategory != Done ORDER BY created ASC"
        );
        assert_eq!(
            jql("", "priority = High OR labels = urgent"),
            "statusCategory != Done AND (priority = High OR labels = urgent) ORDER BY created ASC"
        );
    }

    #[test]
    fn cloud_probe_names_the_site_the_project_and_who_signed_in() {
        let (srv, seen) = site(true, "", 3);
        let t = cloud_target(&srv.url());
        let found = connect(&t).expect("connector").probe().expect("probe");
        let host = srv.url().replace("http://", "");
        assert_eq!(
            found,
            format!(
                "Jira Cloud at {host} (Acme Jira), project SHOP (Web Shop), signed in as Dana Owner."
            )
        );
        assert_eq!(
            seen.calls(),
            vec![
                "GET /rest/api/2/serverInfo",
                "GET /rest/api/2/myself",
                "GET /rest/api/2/project/SHOP",
                "POST /rest/api/3/jql/parse",
            ]
        );
        let parse = &seen.all()[3];
        assert_eq!(parse.query(), "validation=strict");
        assert_eq!(parse.json().expect("body"), json!({"queries": [JQL]}));
        let pair = STANDARD.encode(format!("{EMAIL}:{SECRET}"));
        assert_eq!(
            parse.header("authorization"),
            Some(format!("Basic {pair}").as_str())
        );
    }

    #[test]
    fn data_center_probe_reads_a_site_under_a_path_without_a_sign_in() {
        let (srv, seen) = site(false, "/jira", 3);
        let t = target("jira-dc", &format!("{}/jira/", srv.url()), "");
        let found = connect(&t).expect("connector").probe().expect("probe");
        let host = srv.url().replace("http://", "");
        assert_eq!(
            found,
            format!("Jira Data Center at {host}/jira (Acme Jira), read without a sign-in.")
        );
        assert_eq!(
            seen.calls(),
            vec![
                "GET /jira/rest/api/2/serverInfo",
                "GET /jira/rest/api/2/search"
            ]
        );
        let check = &seen.all()[1];
        assert_eq!(
            param(check, "jql").as_deref(),
            Some("statusCategory != Done ORDER BY created ASC")
        );
        assert_eq!(param(check, "maxResults").as_deref(), Some("0"));
        assert_eq!(check.header("authorization"), None);
    }

    #[test]
    fn the_wrong_edition_is_said_both_ways() {
        let (dc, _) = site(false, "", 0);
        let e = connect(&cloud_target(&dc.url()))
            .expect("connector")
            .probe()
            .expect_err("mismatch");
        assert_eq!(
            e.to_string(),
            "This Jira is a Data Center site; choose Jira Data Center for it"
        );
        let (cloud, seen) = site(true, "", 0);
        let e = connect(&target("jira-dc", &cloud.url(), ""))
            .expect("connector")
            .probe()
            .expect_err("mismatch");
        assert_eq!(
            e.to_string(),
            "This Jira is a Cloud site; choose Jira Cloud for it"
        );
        assert_eq!(seen.calls(), vec!["GET /rest/api/2/serverInfo"]);
    }

    #[test]
    fn a_wrong_sign_in_is_caught_by_myself_and_never_shows_the_secret() {
        let (srv, seen) = site(true, "", 3);
        let mut t = cloud_target(&srv.url());
        t.auth_user = "someone.else@acme.example".into();
        let c = connect(&t).expect("connector");
        let e = c.probe().expect_err("wrong sign-in").to_string();
        assert_eq!(e, "Jira answered 401: the email or the API token is wrong");
        assert_no_secret(&e, &t);
        assert_no_secret(&format!("{t:?}"), &t);
        assert_eq!(
            seen.calls(),
            vec!["GET /rest/api/2/serverInfo", "GET /rest/api/2/myself"]
        );

        let (dc, _) = site(false, "", 3);
        let mut t = bearer(target("jira-dc", &dc.url(), "SHOP"));
        t.secret = "an-old-token".into();
        let e = connect(&t)
            .expect("connector")
            .probe()
            .expect_err("wrong token");
        assert_eq!(
            e.to_string(),
            "Jira answered 401: the personal access token is wrong or has expired"
        );
        let t = basic(target("jira-dc", &dc.url(), "SHOP"), "someone");
        let e = connect(&t)
            .expect("connector")
            .probe()
            .expect_err("wrong password");
        assert_eq!(
            e.to_string(),
            "Jira answered 401: the user name or the password is wrong"
        );
    }

    #[test]
    fn a_project_jira_does_not_have_is_named() {
        let (srv, _) = site(true, "", 3);
        let mut t = cloud_target(&srv.url());
        t.scope = "NOPE".into();
        let e = connect(&t)
            .expect("connector")
            .probe()
            .expect_err("no project");
        assert_eq!(
            e.to_string(),
            "Jira has no project NOPE, or this sign-in cannot see it"
        );
        let anonymous = target("jira-cloud", &srv.url(), "NOPE");
        let e = connect(&anonymous)
            .expect("connector")
            .probe()
            .expect_err("no project");
        assert_eq!(
            e.to_string(),
            "Jira has no project NOPE, or it is not public and Hive has no sign-in for this tracker"
        );
    }

    #[test]
    fn a_filter_jira_cannot_run_is_refused_on_both_editions() {
        let said = "Jira does not accept the filter: Field 'nosuchfield' does not exist or you do not have permission to view it.";
        let (cloud, _) = site(true, "", 3);
        let mut t = cloud_target(&cloud.url());
        t.filter = "nosuchfield = 1".into();
        let c = connect(&t).expect("connector");
        assert_eq!(c.probe().expect_err("bad filter").to_string(), said);
        // Cloud's search answers such a filter with 200 and no issue, so
        // the listing is empty: only the probe tells a bad filter there.
        let got = c.open_issues(10).expect("an empty listing");
        assert!(got.issues.is_empty());
        assert!(!got.truncated);

        let (dc, _) = site(false, "", 3);
        let mut t = target("jira-dc", &dc.url(), "SHOP");
        t.filter = "nosuchfield = 1".into();
        let c = connect(&t).expect("connector");
        assert_eq!(c.probe().expect_err("bad filter").to_string(), said);
        // Data Center says the same when the issues are read.
        assert_eq!(c.open_issues(10).expect_err("bad filter").to_string(), said);
    }

    #[test]
    fn nothing_open_is_an_empty_listing() {
        let (cloud, seen) = site(true, "", 0);
        let got = connect(&cloud_target(&cloud.url()))
            .expect("connector")
            .open_issues(10)
            .expect("an empty listing");
        assert!(got.issues.is_empty());
        assert!(!got.truncated);
        assert_eq!(got.total, Some(0));
        assert_eq!(seen.calls(), vec!["GET /rest/api/2/search/jql"]);

        let (dc, seen) = site(false, "", 0);
        let got = connect(&target("jira-dc", &dc.url(), "SHOP"))
            .expect("connector")
            .open_issues(10)
            .expect("an empty listing");
        assert!(got.issues.is_empty());
        assert!(!got.truncated);
        assert_eq!(got.total, Some(0));
        assert_eq!(seen.calls(), vec!["GET /rest/api/2/search"]);
    }

    #[test]
    fn an_address_that_is_not_a_jira_is_said_so() {
        let srv = Server::new(|_| Response::text(200, "<html>It works!</html>"));
        let t = target("jira-cloud", &srv.url(), "");
        let e = connect(&t)
            .expect("connector")
            .probe()
            .expect_err("not jira");
        assert_eq!(
            e.to_string(),
            format!(
                "{} did not answer like Jira (is the address right?)",
                srv.url()
            )
        );
        let (real, _) = site(true, "/jira", 0);
        let e = connect(&target("jira-cloud", &real.url(), ""))
            .expect("connector")
            .probe()
            .expect_err("wrong path");
        assert!(
            e.to_string()
                .ends_with("did not answer like Jira (is the address right?)"),
            "{e}"
        );
        let sso = Server::new(|_| {
            Response::new(302).header("Location", "https://sso.acme.example/login?next=/jira")
        });
        let e = connect(&target("jira-dc", &sso.url(), ""))
            .expect("connector")
            .probe()
            .expect_err("sign-in page");
        assert!(
            e.to_string()
                .starts_with("Jira sent Hive to a sign-in page"),
            "{e}"
        );
    }

    #[test]
    fn cloud_reads_pages_by_token_in_creation_order_up_to_the_limit() {
        let (srv, seen) = site(true, "", 5);
        let t = cloud_target(&srv.url());
        let c = connect(&t).expect("connector");
        let got = c.open_issues(3).expect("issues");
        let keys: Vec<&str> = got.issues.iter().map(|i| i.key.as_str()).collect();
        assert_eq!(keys, vec!["SHOP-1", "SHOP-2", "SHOP-3"]);
        assert!(got.truncated);
        assert_eq!(got.total, Some(5));
        assert_eq!(
            seen.calls(),
            vec![
                "GET /rest/api/2/search/jql",
                "GET /rest/api/2/search/jql",
                "POST /rest/api/3/search/approximate-count",
            ]
        );
        let all = seen.all();
        assert_eq!(param(&all[0], "jql").as_deref(), Some(JQL));
        assert_eq!(param(&all[0], "maxResults").as_deref(), Some("3"));
        assert_eq!(param(&all[0], "fields").as_deref(), Some(FIELDS));
        assert_eq!(param(&all[0], "nextPageToken"), None);
        assert_eq!(param(&all[1], "nextPageToken").as_deref(), Some("page-2"));
        assert_eq!(param(&all[1], "maxResults").as_deref(), Some("1"));
        assert_eq!(all[2].json().expect("body"), json!({"jql": JQL}));

        let first = &got.issues[0];
        assert_eq!(first.external_id, "10001");
        assert_eq!(first.url, format!("{}/browse/SHOP-1", srv.url()));
        assert_eq!(first.title, "Checkout fails for basket 1");
        assert_eq!(first.body, "h2. Steps\n# open the basket\n# pay");
        assert_eq!(first.status, "In Progress");
        assert!(first.open);
        assert_eq!(first.kind, "Bug");
        assert_eq!(first.priority, "Major");
        assert_eq!(first.labels, vec!["checkout", "payments"]);
        assert_eq!(first.author, "Riley Reporter");
        assert_eq!(first.updated_at, "2026-12-04T21:06:25.457-0800");

        // Everything fits: no count is asked for, nothing is cut.
        let (srv, seen) = site(true, "", 5);
        let got = connect(&cloud_target(&srv.url()))
            .expect("connector")
            .open_issues(50)
            .expect("issues");
        assert_eq!(got.issues.len(), 5);
        assert!(!got.truncated);
        assert_eq!(got.total, Some(5));
        assert_eq!(seen.calls().len(), 3);
        assert!(seen.paths().iter().all(|p| p == "/rest/api/2/search/jql"));
    }

    #[test]
    fn data_center_reads_pages_by_start_index_and_never_asks_the_cloud_search() {
        let (srv, seen) = site(false, "/jira", 5);
        let t = bearer(target("jira-dc", &format!("{}/jira", srv.url()), "SHOP"));
        let c = connect(&t).expect("connector");
        let got = c.open_issues(3).expect("issues");
        let keys: Vec<&str> = got.issues.iter().map(|i| i.key.as_str()).collect();
        assert_eq!(keys, vec!["SHOP-1", "SHOP-2", "SHOP-3"]);
        assert!(got.truncated);
        assert_eq!(got.total, Some(5));
        assert_eq!(
            got.issues[0].url,
            format!("{}/jira/browse/SHOP-1", srv.url())
        );
        let all = seen.all();
        assert_eq!(seen.paths(), vec!["/jira/rest/api/2/search"; 2]);
        assert_eq!(
            param(&all[0], "jql").as_deref(),
            Some("project = \"SHOP\" AND statusCategory != Done ORDER BY created ASC")
        );
        assert_eq!(param(&all[0], "startAt").as_deref(), Some("0"));
        assert_eq!(param(&all[0], "maxResults").as_deref(), Some("3"));
        assert_eq!(param(&all[1], "startAt").as_deref(), Some("2"));
        assert_eq!(param(&all[1], "maxResults").as_deref(), Some("1"));
        assert_eq!(
            all[0].header("authorization"),
            Some(format!("Bearer {SECRET}").as_str())
        );

        let got = c.open_issues(5).expect("issues");
        assert_eq!(got.issues.len(), 5);
        assert!(!got.truncated);
        assert_eq!(got.total, Some(5));
        assert!(seen.paths().iter().all(|p| !p.ends_with("/search/jql")));
        assert_eq!(c.open_issues(0).expect("nothing asked").issues.len(), 0);
    }

    #[test]
    fn one_issue_is_read_open_closed_or_gone() {
        let (srv, seen) = site(true, "", 1);
        let t = cloud_target(&srv.url());
        let c = connect(&t).expect("connector");
        let open = c.issue("10001").expect("read").expect("found");
        assert_eq!((open.key.as_str(), open.open), ("SHOP-1", true));
        let closed = c.issue("10099").expect("read").expect("found");
        assert_eq!(closed.status, "Closed");
        assert!(!closed.open);
        assert_eq!(c.issue("10404").expect("read"), None);
        assert_eq!(c.issue("  ").expect("read"), None);
        let all = seen.all();
        assert_eq!(all[0].path(), "/rest/api/2/issue/10001");
        assert_eq!(param(&all[0], "fields").as_deref(), Some(FIELDS));
        assert_eq!(all.len(), 3);
    }

    #[test]
    fn data_center_login_required_means_gone_only_without_a_sign_in() {
        let (srv, _) = site(false, "", 1);
        let anonymous = connect(&target("jira-dc", &srv.url(), "")).expect("connector");
        assert_eq!(anonymous.issue("10404").expect("read"), None);
        assert!(anonymous.issue("10001").expect("read").is_some());

        let mut t = bearer(target("jira-dc", &srv.url(), ""));
        assert_eq!(
            connect(&t)
                .expect("connector")
                .issue("10404")
                .expect("read"),
            None
        );
        t.secret = "an-old-token".into();
        let e = connect(&t)
            .expect("connector")
            .issue("10404")
            .expect_err("a wrong sign-in is not a missing issue");
        assert_eq!(
            e.to_string(),
            "Jira answered 401: the personal access token is wrong or has expired"
        );
    }

    #[test]
    fn a_dead_address_does_not_read_as_a_missing_issue() {
        let srv = Server::new(|_| Response::text(404, "<html>No such site</html>"));
        let c = connect(&target("jira-cloud", &srv.url(), "")).expect("connector");
        let e = c.issue("10001").expect_err("not an answer about the issue");
        assert!(
            e.to_string()
                .ends_with("did not answer like Jira (is the address right?)"),
            "{e}"
        );
    }

    #[test]
    fn what_a_site_echoes_back_never_shows_the_secret() {
        let srv = Server::new(|req| {
            let sent = req.header("authorization").unwrap_or("").to_string();
            Response::json(
                400,
                &json!({"errorMessages": [format!("Bad request, headers were Authorization: {sent} and more")]}),
            )
        });
        let t = cloud_target(&srv.url());
        let c = connect(&t).expect("connector");
        for e in [
            c.probe().expect_err("probe").to_string(),
            c.open_issues(5).expect_err("list").to_string(),
            c.issue("10001").expect_err("one").to_string(),
        ] {
            assert_no_secret(&e, &t);
            assert!(e.contains("[redacted]"), "{e}");
        }
    }

    #[test]
    fn a_document_description_is_flattened_to_its_text() {
        let doc = json!({
            "type": "doc", "version": 1,
            "content": [
                {"type": "heading", "content": [{"type": "text", "text": "Steps"}]},
                {"type": "paragraph", "content": [
                    {"type": "text", "text": "Open the "},
                    {"type": "text", "text": "basket", "marks": [{"type": "strong"}]},
                    {"type": "hardBreak"},
                    {"type": "text", "text": "then ask Dana"}
                ]},
                {"type": "bulletList", "content": [
                    {"type": "listItem", "content": [{"type": "paragraph", "content": [{"type": "text", "text": "pay"}]}]},
                    {"type": "listItem", "content": [{"type": "paragraph", "content": [{"type": "text", "text": "leave"}]}]}
                ]}
            ]
        });
        assert_eq!(
            cap_body(&description(&doc)),
            "Steps\nOpen the basket\nthen ask Dana\npay\nleave"
        );
        assert_eq!(description(&Value::Null), "");
        assert_eq!(description(&json!("plain {{wiki}}")), "plain {{wiki}}");
    }
}
