//! GitLab, gitlab.com or a site of one's own.

use anyhow::{Result, bail};
use serde_json::Value;

use crate::connector::{Connector, Issue, Listing, Target, cap_body, listed, one_line, text_of};
use crate::http::{Answer, Http, Missing, query, seg};

/// The most pages one listing reads.
const MAX_PAGES: usize = 1000;

pub(crate) struct GitLab {
    http: Http,
    /// `group/project`, or the project's numeric id.
    scope: String,
    labels: Vec<String>,
}

impl GitLab {
    pub(crate) fn new(t: &Target) -> Result<GitLab> {
        let scope = t.scope.trim().trim_matches('/');
        let scope = scope.strip_suffix(".git").unwrap_or(scope);
        let numeric = !scope.is_empty() && scope.bytes().all(|b| b.is_ascii_digit());
        if scope.is_empty() || (!numeric && !scope.contains('/')) {
            bail!(
                "GitLab needs the project as group/name, like gitlab-org/gitlab-runner, or its numeric id; \"{}\" is neither",
                t.scope.trim()
            );
        }
        Ok(GitLab {
            http: Http::new(t, "GitLab", &[], "the token is wrong or has expired")?,
            scope: scope.to_string(),
            labels: listed(&t.filter),
        })
    }

    /// The project's address: its whole path is ONE segment for GitLab.
    fn project_url(&self) -> String {
        format!("{}/api/v4/projects/{}", self.http.base(), seg(&self.scope))
    }

    fn json(&self, a: &Answer) -> Result<Value> {
        self.http.json(a, Missing::Thing("project", &self.scope))
    }

    /// The name people put before `#`: the last part of the project's path.
    fn short_name(&self, v: &Value) -> String {
        let numeric = self.scope.bytes().all(|b| b.is_ascii_digit());
        let path = if !numeric {
            Some(self.scope.clone())
        } else {
            // "gitlab-org/gitlab-runner#259"
            v["references"]["full"]
                .as_str()
                .and_then(|full| full.rsplit_once('#'))
                .map(|(path, _)| path.to_string())
                .filter(|p| !p.is_empty())
                .or_else(|| {
                    // "https://gitlab.com/gitlab-org/gitlab-runner/-/issues/259"
                    let web = url::Url::parse(v["web_url"].as_str()?).ok()?;
                    let (path, _) = web.path().split_once("/-/")?;
                    Some(path.trim_matches('/').to_string())
                })
        };
        path.as_deref()
            .and_then(|p| p.rsplit('/').next())
            .filter(|last| !last.is_empty())
            .unwrap_or(&self.scope)
            .to_string()
    }

    fn read(&self, v: &Value) -> Option<Issue> {
        let iid = v["iid"].as_u64()?;
        let state = v["state"].as_str().unwrap_or("");
        Some(Issue {
            external_id: iid.to_string(),
            key: format!("{}#{iid}", self.short_name(v)),
            url: v["web_url"].as_str().unwrap_or("").to_string(),
            title: one_line(v["title"].as_str().unwrap_or("")),
            body: cap_body(v["description"].as_str().unwrap_or("")),
            status: state.to_string(),
            open: state == "opened",
            kind: v["issue_type"].as_str().unwrap_or("issue").to_string(),
            priority: String::new(),
            labels: v["labels"]
                .as_array()
                .map(|all| {
                    all.iter()
                        .map(|l| match l["name"].as_str() {
                            Some(name) => name.to_string(),
                            None => text_of(l),
                        })
                        .filter(|l| !l.is_empty())
                        .collect()
                })
                .unwrap_or_default(),
            author: v["author"]["name"]
                .as_str()
                .or_else(|| v["author"]["username"].as_str())
                .unwrap_or("")
                .to_string(),
            updated_at: v["updated_at"].as_str().unwrap_or("").to_string(),
        })
    }
}

impl Connector for GitLab {
    fn probe(&self) -> Result<String> {
        let a = self.http.get(&self.project_url())?;
        let project = self.json(&a)?;
        let Some(path) = project["path_with_namespace"].as_str() else {
            return Err(self.http.stranger());
        };
        let mut who = None;
        if self.http.signed_in() {
            // Best effort: a project or group token reads the project and
            // may still not be allowed to say whose it is.
            who = self
                .http
                .get(&format!("{}/api/v4/user", self.http.base()))
                .ok()
                .filter(Answer::ok)
                .and_then(|a| a.value())
                .and_then(|u| u["name"].as_str().or(u["username"].as_str()).map(one_line));
        }
        let mut found = format!("GitLab at {}, project {path}", self.http.place());
        let name = one_line(project["name_with_namespace"].as_str().unwrap_or(""));
        if !name.is_empty() && name != path {
            found.push_str(&format!(" ({name})"));
        }
        found.push_str(&self.http.reader(who.as_deref()));
        Ok(found)
    }

    fn open_issues(&self, limit: usize) -> Result<Listing> {
        if limit == 0 {
            return Ok(Listing::default());
        }
        let labels = self.labels.join(",");
        let mut issues = Vec::new();
        let mut total = None;
        let mut more = false;
        let mut page = "1".to_string();
        for asked in 1.. {
            let mut pairs = vec![
                ("state", "opened"),
                ("order_by", "created_at"),
                ("sort", "asc"),
                ("per_page", "100"),
                ("page", page.as_str()),
            ];
            if !labels.is_empty() {
                pairs.push(("labels", labels.as_str()));
            }
            let a = self
                .http
                .get(&format!("{}/issues?{}", self.project_url(), query(&pairs)))?;
            let v = self.json(&a)?;
            let items = v.as_array().ok_or_else(|| self.http.stranger())?;
            // GitLab leaves the total out once more than 10,000 match.
            if let Some(n) = a.header("x-total").and_then(|t| t.parse::<u64>().ok()) {
                total = Some(n);
            }
            let read: Vec<Issue> = items.iter().filter_map(|i| self.read(i)).collect();
            let room = limit - issues.len();
            let next = a.header("x-next-page").unwrap_or("").to_string();
            more = read.len() > room || !next.is_empty();
            issues.extend(read.into_iter().take(room));
            if issues.len() >= limit || next.is_empty() || next == page || asked >= MAX_PAGES {
                break;
            }
            page = next;
        }
        let truncated = match total {
            Some(n) => n > issues.len() as u64,
            None => more,
        };
        Ok(Listing {
            issues,
            total,
            truncated,
        })
    }

    fn issue(&self, external_id: &str) -> Result<Option<Issue>> {
        let iid = external_id.trim();
        if iid.is_empty() || !iid.bytes().all(|b| b.is_ascii_digit()) {
            return Ok(None);
        }
        let a = self
            .http
            .get(&format!("{}/issues/{iid}", self.project_url()))?;
        if a.gone() {
            return Ok(None);
        }
        let v = self.json(&a)?;
        match self.read(&v) {
            Some(issue) => Ok(Some(issue)),
            None => Err(self.http.stranger()),
        }
    }
}

#[cfg(test)]
mod tests {
    use hive_testutil::httptest::{Response, Server};
    use serde_json::{Value, json};

    use super::*;
    use crate::connector::connect;
    use crate::http::testing::*;

    const PROJECT: &str = "/api/v4/projects/acme%2Ftools%2Frunner";

    fn item(iid: u64, state: &str) -> Value {
        json!({
            "id": 1000 + iid,
            "iid": iid,
            "project_id": 250_833,
            "title": format!("Runner {iid}\tstops  on a long job"),
            "description": "## What happens\r\n\r\nIt stops.",
            "state": state,
            "created_at": "2015-12-04T12:01:17.000Z",
            "updated_at": "2025-10-28T06:56:16.830Z",
            "labels": ["type::bug", "runner::core"],
            "author": {"id": 21_311, "username": "riley", "name": "Riley Reporter"},
            "type": "ISSUE",
            "issue_type": "incident",
            "severity": "UNKNOWN",
            "weight": null,
            "web_url": format!("https://gitlab.example/acme/tools/runner/-/work_items/{iid}"),
            "references": {"short": format!("#{iid}"), "relative": format!("#{iid}"), "full": format!("acme/tools/runner#{iid}")}
        })
    }

    /// A GitLab with the project acme/tools/runner (id 250833): five open
    /// issues, two to a page.
    fn lab(with_total: bool) -> (Server, Seen) {
        let seen = Seen::default();
        let s = seen.clone();
        let srv = Server::new(move |req| {
            s.note(req);
            if req
                .header("authorization")
                .is_some_and(|a| !a.ends_with(SECRET))
            {
                return Response::json(
                    401,
                    &json!({"error": "invalid_token", "error_description": "Token was revoked. You have to re-authorize from the user."}),
                );
            }
            let path = req
                .path()
                .replace("/projects/250833", "/projects/acme%2Ftools%2Frunner");
            let Some(rest) = path.strip_prefix(PROJECT) else {
                return match path.as_str() {
                    "/api/v4/user" => Response::json(
                        200,
                        &json!({"id": 5, "username": "dana", "name": "Dana Owner"}),
                    ),
                    p if p.starts_with("/api/v4/projects/") => {
                        Response::json(404, &json!({"message": "404 Project Not Found"}))
                    }
                    _ => Response::text(404, "<html>Not Found</html>"),
                };
            };
            match rest {
                "" => Response::json(
                    200,
                    &json!({
                        "id": 250_833,
                        "path_with_namespace": "acme/tools/runner",
                        "name_with_namespace": "Acme / Tools / Runner",
                        "issues_enabled": true
                    }),
                ),
                "/issues" => {
                    let page: usize = param(req, "page").expect("page").parse().expect("n");
                    let all: Vec<Value> = (1..=5).map(|n| item(n, "opened")).collect();
                    let from = (page - 1) * 2;
                    let to = (from + 2).min(all.len());
                    let next = if to < all.len() {
                        (page + 1).to_string()
                    } else {
                        String::new()
                    };
                    let mut answer = Response::json(200, &json!(all[from..to]))
                        .header("x-page", &page.to_string())
                        .header("x-per-page", "2")
                        .header("x-next-page", &next);
                    if with_total {
                        answer = answer.header("x-total", "5").header("x-total-pages", "3");
                    }
                    answer
                }
                "/issues/1" => Response::json(200, &item(1, "opened")),
                "/issues/9" => Response::json(200, &item(9, "closed")),
                _ => Response::json(404, &json!({"message": "404 Not found"})),
            }
        });
        (srv, seen)
    }

    fn runner(url: &str) -> Target {
        let mut t = bearer(target("gitlab", url, "acme/tools/runner"));
        t.filter = "type::bug, runner::core".into();
        t
    }

    #[test]
    fn probe_names_the_project_and_who_signed_in() {
        let (srv, seen) = lab(true);
        let host = srv.url().replace("http://", "");
        let t = runner(&srv.url());
        let found = connect(&t).expect("connector").probe().expect("probe");
        assert_eq!(
            found,
            format!(
                "GitLab at {host}, project acme/tools/runner (Acme / Tools / Runner), signed in as Dana Owner."
            )
        );
        // The whole project path travels as one segment.
        assert_eq!(seen.paths(), vec![PROJECT, "/api/v4/user"]);
        assert_eq!(
            seen.all()[0].header("authorization"),
            Some(format!("Bearer {SECRET}").as_str())
        );

        let (srv, seen) = lab(true);
        let host = srv.url().replace("http://", "");
        let by_id = target("gitlab", &format!("{}/", srv.url()), "250833");
        let found = connect(&by_id).expect("connector").probe().expect("probe");
        assert_eq!(
            found,
            format!(
                "GitLab at {host}, project acme/tools/runner (Acme / Tools / Runner), read without a sign-in."
            )
        );
        assert_eq!(seen.paths(), vec!["/api/v4/projects/250833"]);
    }

    #[test]
    fn probe_says_what_is_wrong() {
        let (srv, _) = lab(true);
        let mut t = runner(&srv.url());
        t.secret = "an-old-token".into();
        let e = connect(&t)
            .expect("connector")
            .probe()
            .expect_err("wrong token");
        assert_eq!(
            e.to_string(),
            "GitLab answered 401: the token is wrong or has expired"
        );
        assert_no_secret(&e.to_string(), &t);
        assert_no_secret(&format!("{t:?}"), &t);

        let mut t = runner(&srv.url());
        t.scope = "acme/nope".into();
        let e = connect(&t)
            .expect("connector")
            .probe()
            .expect_err("no project");
        assert_eq!(
            e.to_string(),
            "GitLab has no project acme/nope, or this token cannot see it"
        );
        for scope in ["runner", "", " / "] {
            let e = connect(&target("gitlab", &srv.url(), scope))
                .err()
                .expect("a scope that is no project");
            assert!(e.to_string().contains("group/name"), "{e}");
        }

        let web = Server::new(|_| Response::text(200, "<html>Welcome</html>"));
        let e = connect(&target("gitlab", &web.url(), "acme/tools/runner"))
            .expect("connector")
            .probe()
            .expect_err("not a gitlab");
        assert_eq!(
            e.to_string(),
            format!(
                "{} did not answer like GitLab (is the address right?)",
                web.url()
            )
        );
        let sso = Server::new(|_| Response::new(302).header("Location", "/users/sign_in"));
        let e = connect(&runner(&sso.url()))
            .expect("connector")
            .probe()
            .expect_err("sign-in page");
        assert_eq!(
            e.to_string(),
            "GitLab sent Hive to a sign-in page: the token is wrong or has expired, or these issues are not public"
        );
    }

    #[test]
    fn open_issues_follow_x_next_page_in_creation_order_up_to_the_limit() {
        let (srv, seen) = lab(true);
        let t = runner(&srv.url());
        let c = connect(&t).expect("connector");
        let got = c.open_issues(3).expect("issues");
        let keys: Vec<&str> = got.issues.iter().map(|i| i.key.as_str()).collect();
        assert_eq!(keys, vec!["runner#1", "runner#2", "runner#3"]);
        assert!(got.truncated);
        assert_eq!(got.total, Some(5));
        assert_eq!(seen.paths(), vec![format!("{PROJECT}/issues"); 2]);
        let all = seen.all();
        assert_eq!(
            all[0].query(),
            "state=opened&order_by=created_at&sort=asc&per_page=100&page=1&labels=type%3A%3Abug%2Crunner%3A%3Acore"
        );
        assert_eq!(
            param(&all[0], "labels").as_deref(),
            Some("type::bug,runner::core")
        );
        assert_eq!(param(&all[1], "page").as_deref(), Some("2"));

        let first = &got.issues[0];
        assert_eq!(first.external_id, "1");
        assert_eq!(
            first.url,
            "https://gitlab.example/acme/tools/runner/-/work_items/1"
        );
        assert_eq!(first.title, "Runner 1 stops on a long job");
        assert_eq!(first.body, "## What happens\n\nIt stops.");
        assert_eq!(first.status, "opened");
        assert!(first.open);
        assert_eq!(first.kind, "incident");
        assert_eq!(first.priority, "");
        assert_eq!(first.labels, vec!["type::bug", "runner::core"]);
        assert_eq!(first.author, "Riley Reporter");
        assert_eq!(first.updated_at, "2025-10-28T06:56:16.830Z");

        let got = c.open_issues(50).expect("issues");
        assert_eq!(got.issues.len(), 5);
        assert!(!got.truncated);
        assert_eq!(got.total, Some(5));
        assert_eq!(seen.all().len(), 5, "three pages for all five");
        assert!(c.open_issues(0).expect("nothing asked").issues.is_empty());
    }

    #[test]
    fn without_a_total_the_next_page_says_whether_more_remain() {
        let (srv, seen) = lab(false);
        let c = connect(&target("gitlab", &srv.url(), "250833")).expect("connector");
        let got = c.open_issues(4).expect("issues");
        assert_eq!(got.issues.len(), 4);
        assert_eq!(got.total, None);
        assert!(got.truncated, "a third page remained");
        assert_eq!(param(&seen.all()[0], "labels"), None);
        // Cut inside a page.
        let got = c.open_issues(1).expect("issues");
        assert_eq!(got.issues.len(), 1);
        assert!(got.truncated);
        let got = c.open_issues(5).expect("issues");
        assert_eq!(got.issues.len(), 5);
        assert!(!got.truncated);
        // A numeric scope learns the project's name from the issue itself.
        assert_eq!(got.issues[4].key, "runner#5");
    }

    #[test]
    fn one_issue_is_read_open_closed_or_gone() {
        let (srv, seen) = lab(true);
        let c = connect(&runner(&srv.url())).expect("connector");
        let open = c.issue("1").expect("read").expect("found");
        assert_eq!(
            (open.key.as_str(), open.status.as_str(), open.open),
            ("runner#1", "opened", true)
        );
        let closed = c.issue("9").expect("read").expect("found");
        assert_eq!((closed.status.as_str(), closed.open), ("closed", false));
        assert_eq!(c.issue("404").expect("read"), None);
        assert_eq!(seen.paths()[0], format!("{PROJECT}/issues/1"));
        let asked = seen.all().len();
        assert_eq!(c.issue("").expect("read"), None);
        assert_eq!(c.issue("1/notes").expect("read"), None);
        assert_eq!(seen.all().len(), asked);
    }

    #[test]
    fn a_project_that_is_gone_fails_the_listing_and_reads_as_a_missing_issue() {
        let (srv, _) = lab(true);
        let mut t = runner(&srv.url());
        t.scope = "acme/nope".into();
        let c = connect(&t).expect("connector");
        assert_eq!(
            c.open_issues(5).expect_err("no project").to_string(),
            "GitLab has no project acme/nope, or this token cannot see it"
        );
        // A 404 is all GitLab says, for the issue as for its project.
        assert_eq!(c.issue("1").expect("read"), None);
    }

    #[test]
    fn the_request_limit_is_said() {
        let srv = Server::new(|_| {
            Response::json(429, &json!({"message": {"error": "This endpoint has been requested too many times. Try again later."}}))
                .header("ratelimit-remaining", "0")
                .header("ratelimit-reset", "1796450700")
        });
        let e = connect(&runner(&srv.url()))
            .expect("connector")
            .open_issues(5)
            .expect_err("limit");
        assert_eq!(
            e.to_string(),
            "GitLab's request limit is used up; it resets at 06:05 UTC"
        );
    }

    #[test]
    fn the_short_name_comes_from_the_scope_or_from_the_issue() {
        let by_path = GitLab::new(&target(
            "gitlab",
            "https://gitlab.example",
            "acme/tools/runner.git",
        ))
        .expect("connector");
        assert_eq!(by_path.short_name(&json!({})), "runner");
        let by_id =
            GitLab::new(&target("gitlab", "https://gitlab.example", "250833")).expect("connector");
        assert_eq!(by_id.short_name(&item(3, "opened")), "runner");
        let only_web = json!({"web_url": "https://gitlab.example/sub/acme/shop/-/issues/3"});
        assert_eq!(by_id.short_name(&only_web), "shop");
        assert_eq!(by_id.short_name(&json!({})), "250833");
    }
}
