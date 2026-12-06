//! GitHub, and GitHub Enterprise Server under its `/api/v3` root.

use anyhow::{Result, bail};
use serde_json::Value;

use crate::connector::{Connector, Issue, Listing, Target, cap_body, listed, one_line};
use crate::http::{Answer, Http, Missing, query, seg};

const HEADERS: &[(&str, &str)] = &[
    ("Accept", "application/vnd.github+json"),
    ("X-GitHub-Api-Version", "2022-11-28"),
];
/// The most pages one listing reads. The list mixes pull requests in, so a
/// repository with thousands of them open costs pages that hold no issue.
const MAX_PAGES: usize = 100;

pub(crate) struct GitHub {
    http: Http,
    owner: String,
    repo: String,
    labels: Vec<String>,
}

impl GitHub {
    pub(crate) fn new(t: &Target) -> Result<GitHub> {
        let scope = t.scope.trim().trim_matches('/');
        let scope = scope.strip_suffix(".git").unwrap_or(scope);
        let (owner, repo) = match scope.split_once('/') {
            Some((o, r)) if !o.is_empty() && !r.is_empty() && !r.contains('/') => (o, r),
            _ => bail!(
                "GitHub needs the repository as owner/name, like rust-lang/cargo; \"{}\" is not that",
                t.scope.trim()
            ),
        };
        Ok(GitHub {
            http: Http::new(t, "GitHub", HEADERS, "the token is wrong or has expired")?,
            owner: owner.to_string(),
            repo: repo.to_string(),
            labels: listed(&t.filter),
        })
    }

    fn name(&self) -> String {
        format!("{}/{}", self.owner, self.repo)
    }

    fn repo_url(&self) -> String {
        format!(
            "{}/repos/{}/{}",
            self.http.base(),
            seg(&self.owner),
            seg(&self.repo)
        )
    }

    fn json(&self, a: &Answer) -> Result<Value> {
        let name = self.name();
        self.http.json(a, Missing::Thing("repository", &name))
    }

    fn read(&self, v: &Value) -> Option<Issue> {
        let number = v["number"].as_u64()?;
        let state = v["state"].as_str().unwrap_or("");
        let reason = v["state_reason"].as_str().unwrap_or("");
        let status = if state == "closed" && !reason.is_empty() {
            format!("closed ({})", reason.replace('_', " "))
        } else {
            state.to_string()
        };
        let labels = v["labels"]
            .as_array()
            .map(|all| {
                all.iter()
                    .filter_map(|l| l["name"].as_str().or_else(|| l.as_str()))
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        Some(Issue {
            external_id: number.to_string(),
            key: format!("{}#{number}", self.repo),
            url: v["html_url"].as_str().unwrap_or("").to_string(),
            title: one_line(v["title"].as_str().unwrap_or("")),
            body: cap_body(v["body"].as_str().unwrap_or("")),
            status,
            open: state == "open",
            kind: "issue".to_string(),
            priority: String::new(),
            labels,
            author: v["user"]["login"].as_str().unwrap_or("").to_string(),
            updated_at: v["updated_at"].as_str().unwrap_or("").to_string(),
        })
    }
}

impl Connector for GitHub {
    fn probe(&self) -> Result<String> {
        let a = self.http.get(&self.repo_url())?;
        let repo = self.json(&a)?;
        let Some(full) = repo["full_name"].as_str() else {
            return Err(self.http.stranger());
        };
        if repo["has_issues"].as_bool() == Some(false) {
            bail!("GitHub says issues are switched off for {full}");
        }
        let mut who = None;
        if self.http.signed_in() {
            // Best effort: a token of an app or with narrow rights reads the
            // repository and still may not say whose it is.
            who = self
                .http
                .get(&format!("{}/user", self.http.base()))
                .ok()
                .filter(Answer::ok)
                .and_then(|a| a.value())
                .and_then(|u| u["login"].as_str().map(one_line));
        }
        let what = if repo["private"].as_bool() == Some(true) {
            "private repository"
        } else {
            "repository"
        };
        Ok(format!(
            "GitHub at {}, {what} {full}{}",
            self.http.place(),
            self.http.reader(who.as_deref())
        ))
    }

    fn open_issues(&self, limit: usize) -> Result<Listing> {
        if limit == 0 {
            return Ok(Listing::default());
        }
        let labels = self.labels.join(",");
        let mut pairs = vec![
            ("state", "open"),
            ("sort", "created"),
            ("direction", "asc"),
            ("per_page", "100"),
        ];
        if !labels.is_empty() {
            pairs.push(("labels", labels.as_str()));
        }
        let mut url = format!("{}/issues?{}", self.repo_url(), query(&pairs));
        let mut issues = Vec::new();
        let mut truncated = false;
        let mut pages = 0;
        loop {
            pages += 1;
            let a = self.http.get(&url)?;
            let v = self.json(&a)?;
            let page = v.as_array().ok_or_else(|| self.http.stranger())?;
            for item in page {
                // The list mixes pull requests in; each carries this key.
                if item.get("pull_request").is_some() {
                    continue;
                }
                let Some(issue) = self.read(item) else {
                    continue;
                };
                if issues.len() == limit {
                    truncated = true;
                    break;
                }
                issues.push(issue);
            }
            if truncated {
                break;
            }
            match next_link(a.header("link")) {
                Some(next) if next != url => {
                    if issues.len() >= limit || pages >= MAX_PAGES {
                        truncated = true;
                        break;
                    }
                    url = next;
                }
                _ => break,
            }
        }
        Ok(Listing {
            issues,
            total: None,
            truncated,
        })
    }

    fn issue(&self, external_id: &str) -> Result<Option<Issue>> {
        let id = external_id.trim();
        if id.is_empty() || !id.bytes().all(|b| b.is_ascii_digit()) {
            return Ok(None);
        }
        let a = self.http.get(&format!("{}/issues/{id}", self.repo_url()))?;
        // 404: no such issue; 410: it was deleted.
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

/// The address marked `rel="next"` in a Link header.
fn next_link(header: Option<&str>) -> Option<String> {
    let mut rest = header?;
    while let Some(open) = rest.find('<') {
        let after = &rest[open + 1..];
        let close = after.find('>')?;
        let url = &after[..close];
        let tail = &after[close + 1..];
        let params = &tail[..tail.find('<').unwrap_or(tail.len())];
        let is_next = params.split(';').any(|p| {
            let p = p.trim().trim_end_matches(',').trim();
            p.strip_prefix("rel=").is_some_and(|rel| {
                rel.trim_matches('"')
                    .split_whitespace()
                    .any(|word| word.eq_ignore_ascii_case("next"))
            })
        });
        if is_next {
            return Some(url.to_string());
        }
        rest = tail;
    }
    None
}

#[cfg(test)]
mod tests {
    use hive_testutil::httptest::{Request, Response, Server};
    use serde_json::{Value, json};

    use super::*;
    use crate::connector::connect;
    use crate::http::testing::*;

    fn item(n: u64, state: &str, reason: Option<&str>) -> Value {
        json!({
            "url": format!("https://api.github.com/repos/acme/shop/issues/{n}"),
            "repository_url": "https://api.github.com/repos/acme/shop",
            "html_url": format!("https://github.com/acme/shop/issues/{n}"),
            "id": 39_594_193 + n,
            "number": n,
            "title": format!("Basket {n}\n loses its items"),
            "user": {"login": "riley", "id": 291_359},
            "labels": [{"id": 1, "name": "bug", "color": "5319e7"}, {"id": 2, "name": "needs triage"}],
            "state": state,
            "state_reason": reason,
            "type": null,
            "body": "It happens\r\nevery time.",
            "created_at": "2014-08-05T22:31:57Z",
            "updated_at": "2024-11-22T16:49:56Z"
        })
    }

    fn pull(n: u64) -> Value {
        let mut v = item(n, "open", None);
        v["pull_request"] =
            json!({"url": format!("https://api.github.com/repos/acme/shop/pulls/{n}")});
        v
    }

    fn here(req: &Request) -> String {
        format!("http://{}", req.header("host").expect("host header"))
    }

    /// A GitHub under `prefix` with the repository acme/shop: issues 1, 3, 4
    /// and 5 open with pull requests 2 and 6 between them, two pages.
    fn hub(prefix: &'static str) -> (Server, Seen) {
        let seen = Seen::default();
        let s = seen.clone();
        let srv = Server::new(move |req| {
            s.note(req);
            let missing = Response::json(
                404,
                &json!({"message": "Not Found", "documentation_url": "https://docs.github.com/rest", "status": "404"}),
            );
            if req
                .header("authorization")
                .is_some_and(|a| !a.ends_with(SECRET))
            {
                return Response::json(
                    401,
                    &json!({"message": "Bad credentials", "status": "401"}),
                );
            }
            let Some(path) = req.path().strip_prefix(prefix) else {
                return missing;
            };
            match path {
                "/repos/acme/shop" => Response::json(
                    200,
                    &json!({
                        "id": 17,
                        "full_name": "acme/shop",
                        "private": req.header("authorization").is_some(),
                        "has_issues": true,
                        "url": "https://api.github.com/repos/acme/shop"
                    }),
                ),
                "/repos/acme/wiki-only" => Response::json(
                    200,
                    &json!({"id": 18, "full_name": "acme/wiki-only", "private": false, "has_issues": false}),
                ),
                "/user" => Response::json(200, &json!({"login": "dana", "id": 5})),
                "/repos/acme/shop/issues" => {
                    let next = format!(
                        "{}{prefix}/repositories/17/issues?state=open&labels=bug,needs%20triage&after=Y3Vyc29yOnYy&page=2",
                        here(req)
                    );
                    let last = format!("{}{prefix}/repositories/17/issues?page=9", here(req));
                    Response::json(
                        200,
                        &json!([item(1, "open", None), pull(2), item(3, "open", None)]),
                    )
                    .header(
                        "Link",
                        &format!("<{next}>; rel=\"next\", <{last}>; rel=\"last\""),
                    )
                }
                "/repositories/17/issues" => Response::json(
                    200,
                    &json!([item(4, "open", None), item(5, "open", None), pull(6)]),
                ),
                "/repos/acme/shop/issues/1" => Response::json(200, &item(1, "open", None)),
                "/repos/acme/shop/issues/7" => {
                    Response::json(200, &item(7, "closed", Some("not_planned")))
                }
                "/repos/acme/shop/issues/8" => Response::json(200, &item(8, "closed", None)),
                "/repos/acme/shop/issues/9" => Response::json(
                    410,
                    &json!({"message": "This issue was deleted", "status": "410"}),
                ),
                _ => missing,
            }
        });
        (srv, seen)
    }

    fn shop(url: &str) -> Target {
        let mut t = bearer(target("github", url, "acme/shop"));
        t.filter = "bug, needs triage".into();
        t
    }

    #[test]
    fn probe_names_the_repository_and_who_signed_in() {
        let (srv, seen) = hub("");
        let host = srv.url().replace("http://", "");
        let t = shop(&srv.url());
        let found = connect(&t).expect("connector").probe().expect("probe");
        assert_eq!(
            found,
            format!("GitHub at {host}, private repository acme/shop, signed in as dana.")
        );
        assert_eq!(seen.calls(), vec!["GET /repos/acme/shop", "GET /user"]);
        let first = &seen.all()[0];
        assert_eq!(first.header("accept"), Some("application/vnd.github+json"));
        assert_eq!(first.header("x-github-api-version"), Some("2022-11-28"));
        assert_eq!(
            first.header("authorization"),
            Some(format!("Bearer {SECRET}").as_str())
        );

        // GitHub Enterprise Server: the same under /api/v3, here without a sign-in.
        let (ghe, seen) = hub("/api/v3");
        let host = ghe.url().replace("http://", "");
        let t = target(
            "github",
            &format!("{}/api/v3/", ghe.url()),
            "/acme/shop.git",
        );
        let found = connect(&t).expect("connector").probe().expect("probe");
        assert_eq!(
            found,
            format!("GitHub at {host}/api/v3, repository acme/shop, read without a sign-in.")
        );
        assert_eq!(seen.calls(), vec!["GET /api/v3/repos/acme/shop"]);
    }

    #[test]
    fn probe_says_what_is_wrong() {
        let (srv, _) = hub("");
        let mut t = shop(&srv.url());
        t.secret = "an-old-token".into();
        let e = connect(&t)
            .expect("connector")
            .probe()
            .expect_err("wrong token");
        assert_eq!(
            e.to_string(),
            "GitHub answered 401: the token is wrong or has expired"
        );
        assert_no_secret(&e.to_string(), &t);
        assert_no_secret(&format!("{t:?}"), &t);

        let mut t = shop(&srv.url());
        t.scope = "acme/nope".into();
        let e = connect(&t)
            .expect("connector")
            .probe()
            .expect_err("no repository");
        assert_eq!(
            e.to_string(),
            "GitHub has no repository acme/nope, or this token cannot see it"
        );
        let e = connect(&target("github", &srv.url(), "acme/nope"))
            .expect("connector")
            .probe()
            .expect_err("no repository");
        assert_eq!(
            e.to_string(),
            "GitHub has no repository acme/nope, or it is not public and Hive has no sign-in for this tracker"
        );

        let e = connect(&target("github", &srv.url(), "acme/wiki-only"))
            .expect("connector")
            .probe()
            .expect_err("no issues");
        assert_eq!(
            e.to_string(),
            "GitHub says issues are switched off for acme/wiki-only"
        );

        for scope in ["shop", "", "acme/shop/issues", "acme/"] {
            let e = connect(&target("github", &srv.url(), scope))
                .err()
                .expect("a scope that is no repository");
            assert!(e.to_string().contains("owner/name"), "{e}");
        }

        let web = Server::new(|_| Response::text(404, "<html>Page not found</html>"));
        let e = connect(&target("github", &web.url(), "acme/shop"))
            .expect("connector")
            .probe()
            .expect_err("not an api root");
        assert_eq!(
            e.to_string(),
            format!(
                "{} did not answer like GitHub (is the address right?)",
                web.url()
            )
        );
    }

    #[test]
    fn open_issues_skip_pull_requests_and_follow_the_link_header() {
        let (srv, seen) = hub("");
        let t = shop(&srv.url());
        let c = connect(&t).expect("connector");
        let got = c.open_issues(10).expect("issues");
        let keys: Vec<&str> = got.issues.iter().map(|i| i.key.as_str()).collect();
        assert_eq!(keys, vec!["shop#1", "shop#3", "shop#4", "shop#5"]);
        assert!(!got.truncated);
        assert_eq!(got.total, None);
        assert_eq!(
            seen.calls(),
            vec!["GET /repos/acme/shop/issues", "GET /repositories/17/issues"]
        );
        let all = seen.all();
        assert_eq!(
            all[0].query(),
            "state=open&sort=created&direction=asc&per_page=100&labels=bug%2Cneeds%20triage"
        );
        assert_eq!(
            param(&all[0], "labels").as_deref(),
            Some("bug,needs triage")
        );
        // The next page is asked for exactly as GitHub wrote it, signed in.
        assert_eq!(
            all[1].query(),
            "state=open&labels=bug,needs%20triage&after=Y3Vyc29yOnYy&page=2"
        );
        assert_eq!(
            all[1].header("authorization"),
            Some(format!("Bearer {SECRET}").as_str())
        );

        let first = &got.issues[0];
        assert_eq!(first.external_id, "1");
        assert_eq!(first.url, "https://github.com/acme/shop/issues/1");
        assert_eq!(first.title, "Basket 1 loses its items");
        assert_eq!(first.body, "It happens\nevery time.");
        assert_eq!(first.status, "open");
        assert!(first.open);
        assert_eq!(first.kind, "issue");
        assert_eq!(first.priority, "");
        assert_eq!(first.labels, vec!["bug", "needs triage"]);
        assert_eq!(first.author, "riley");
        assert_eq!(first.updated_at, "2024-11-22T16:49:56Z");
    }

    #[test]
    fn the_limit_is_kept_and_truncated_says_whether_more_remain() {
        let (srv, seen) = hub("");
        let c = connect(&target("github", &srv.url(), "acme/shop")).expect("connector");
        // Cut inside the second page.
        let got = c.open_issues(3).expect("issues");
        let ids: Vec<&str> = got.issues.iter().map(|i| i.external_id.as_str()).collect();
        assert_eq!(ids, vec!["1", "3", "4"]);
        assert!(got.truncated);
        assert_eq!(param(&seen.all()[0], "labels"), None);
        // The limit falls on the end of the first page and a next page remains.
        let before = seen.all().len();
        let got = c.open_issues(2).expect("issues");
        assert_eq!(got.issues.len(), 2);
        assert!(got.truncated);
        assert_eq!(seen.all().len(), before + 1, "the second page is not read");
        // Only a pull request is left after the last issue: nothing was cut.
        let got = c.open_issues(4).expect("issues");
        assert_eq!(got.issues.len(), 4);
        assert!(!got.truncated);
        assert!(c.open_issues(0).expect("nothing asked").issues.is_empty());
    }

    #[test]
    fn one_issue_is_read_open_closed_or_gone() {
        let (srv, seen) = hub("");
        let c = connect(&shop(&srv.url())).expect("connector");
        let open = c.issue("1").expect("read").expect("found");
        assert_eq!(
            (open.key.as_str(), open.status.as_str(), open.open),
            ("shop#1", "open", true)
        );
        let closed = c.issue("7").expect("read").expect("found");
        assert_eq!(closed.status, "closed (not planned)");
        assert!(!closed.open);
        let plain = c.issue("8").expect("read").expect("found");
        assert_eq!((plain.status.as_str(), plain.open), ("closed", false));
        assert_eq!(c.issue("404").expect("read"), None, "404");
        assert_eq!(c.issue("9").expect("read"), None, "410, deleted");
        let asked = seen.all().len();
        assert_eq!(c.issue("").expect("read"), None);
        assert_eq!(c.issue("../pulls/1").expect("read"), None);
        assert_eq!(
            seen.all().len(),
            asked,
            "nothing is asked for an id that is no number"
        );
        assert_eq!(seen.paths()[0], "/repos/acme/shop/issues/1");
    }

    #[test]
    fn the_request_limit_is_said_with_the_time_it_resets() {
        let srv = Server::new(|_| {
            Response::json(
                403,
                &json!({"message": "API rate limit exceeded for 203.0.113.9.", "documentation_url": "https://docs.github.com"}),
            )
            .header("x-ratelimit-limit", "60")
            .header("x-ratelimit-remaining", "0")
            .header("x-ratelimit-reset", "1796450700")
        });
        let c = connect(&shop(&srv.url())).expect("connector");
        let said = "GitHub's request limit is used up; it resets at 06:05 UTC";
        assert_eq!(c.open_issues(5).expect_err("limit").to_string(), said);
        assert_eq!(c.probe().expect_err("limit").to_string(), said);
        assert_eq!(c.issue("1").expect_err("limit").to_string(), said);

        // The second kind of limit: 403 or 429 with Retry-After.
        let busy = Server::new(|_| {
            Response::json(
                429,
                &json!({"message": "You have exceeded a secondary rate limit."}),
            )
            .header("retry-after", "60")
        });
        let e = connect(&shop(&busy.url()))
            .expect("connector")
            .open_issues(5)
            .expect_err("limit")
            .to_string();
        assert!(
            e.starts_with("GitHub's request limit is used up; it resets at "),
            "{e}"
        );
        assert!(e.ends_with(" UTC"), "{e}");

        // A 403 that is no limit names the permission.
        let closed = Server::new(|_| {
            Response::json(
                403,
                &json!({"message": "Resource not accessible by personal access token"}),
            )
            .header("x-ratelimit-remaining", "4999")
        });
        let e = connect(&shop(&closed.url()))
            .expect("connector")
            .open_issues(5)
            .expect_err("no permission");
        assert_eq!(
            e.to_string(),
            "GitHub answered 403: this token has no permission to read repository acme/shop (GitHub says: Resource not accessible by personal access token)"
        );
    }

    #[test]
    fn a_redirect_is_said_and_never_followed() {
        let seen = Seen::default();
        let s = seen.clone();
        let srv = Server::new(move |req| {
            s.note(req);
            match req.path() {
                // A 301 to another address of the same site.
                "/repos/acme/shop" => {
                    Response::new(301).header("Location", &format!("{}/repositories/17", here(req)))
                }
                _ => Response::json(
                    200,
                    &json!({"id": 17, "full_name": "acme/store", "has_issues": true}),
                ),
            }
        });
        let t = shop(&srv.url());
        let e = connect(&t)
            .expect("connector")
            .probe()
            .expect_err("a redirect is not an answer");
        assert_eq!(
            e.to_string(),
            "GitHub answered 301: repository acme/shop has moved (it was renamed, or the address changed, such as http:// to https://); check the address and the name"
        );
        assert_no_secret(&e.to_string(), &t);
        assert_eq!(
            seen.paths(),
            vec!["/repos/acme/shop"],
            "nothing was followed"
        );
    }

    #[test]
    fn a_next_page_on_another_site_is_never_asked_with_the_token() {
        let other = Seen::default();
        let o = other.clone();
        let elsewhere = Server::new(move |req| {
            o.note(req);
            Response::json(200, &json!([]))
        });
        let next = format!("{}/repos/acme/shop/issues?page=2", elsewhere.url());
        let srv = Server::new(move |_| {
            Response::json(200, &json!([item(1, "open", None)]))
                .header("Link", &format!("<{next}>; rel=\"next\""))
        });
        let t = shop(&srv.url());
        let e = connect(&t)
            .expect("connector")
            .open_issues(5)
            .expect_err("a listing that cannot be read whole");
        assert!(
            e.to_string().contains("pointed Hive at another site"),
            "{e}"
        );
        assert_no_secret(&e.to_string(), &t);
        assert!(other.all().is_empty(), "the other site was asked");
    }

    #[test]
    fn the_next_link_is_found_whatever_surrounds_it() {
        assert_eq!(next_link(None), None);
        assert_eq!(next_link(Some("")), None);
        assert_eq!(
            next_link(Some(
                "<https://x/a?page=1>; rel=\"prev\", <https://x/a?labels=a,b&page=3>; rel=\"next\", <https://x/a?page=9>; rel=\"last\""
            )),
            Some("https://x/a?labels=a,b&page=3".to_string())
        );
        assert_eq!(
            next_link(Some("<https://x/a?page=2>;rel=next")),
            Some("https://x/a?page=2".to_string())
        );
        assert_eq!(next_link(Some("<https://x/a?page=9>; rel=\"last\"")), None);
        assert_eq!(
            next_link(Some("<https://x/a?page=1>; rel=\"first prev\"")),
            None
        );
    }
}
