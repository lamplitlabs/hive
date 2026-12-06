//! Tests of the /api/v1/trackers routes.

use crate::test_helpers_http as http;
use hive_testutil::httptest::{Response, Server};
use serde_json::{Map, Value, json};

const JSON: &[(&str, &str)] = &[("Content-Type", "application/json")];

fn call(s: &hive_store::Store, method: &str, path: &str, body: Value) -> (u16, Map<String, Value>) {
    let body = if body.is_null() {
        String::new()
    } else {
        body.to_string()
    };
    let headers = if body.is_empty() { &[][..] } else { JSON };
    let (code, v, _) = http::request(http::handler(s), method, path, &body, headers);
    (code, v.into_iter().collect())
}

fn store() -> http::TestStore {
    let s = http::additions_store(false);
    http::additions_project(&s, "demo");
    http::additions_project(&s, "other");
    s
}

/// A GitHub with two open issues labelled `hive`, one of them closable.
fn github(closed: std::sync::Arc<std::sync::atomic::AtomicBool>) -> Server {
    use std::sync::atomic::Ordering;
    let issue = |n: u64, title: &str, state: &str| {
        json!({"number": n, "title": title, "state": state, "body": "Steps.",
               "html_url": format!("https://github.com/acme/shop/issues/{n}"),
               "labels": [{"name": "hive"}], "user": {"login": "dana"},
               "updated_at": "2026-09-06T11:00:00Z"})
    };
    Server::new(move |req| {
        let shut = closed.load(Ordering::SeqCst);
        match req.path() {
            "/repos/acme/shop" => {
                Response::json(200, &json!({"full_name": "acme/shop", "has_issues": true}))
            }
            "/repos/acme/shop/issues" => {
                let mut list = vec![issue(7, "Checkout fails", "open")];
                if !shut {
                    list.push(issue(9, "Add a favicon", "open"));
                }
                Response::json(200, &json!(list))
            }
            "/repos/acme/shop/issues/9" => Response::json(
                200,
                &issue(9, "Add a favicon", if shut { "closed" } else { "open" }),
            ),
            _ => Response::json(404, &json!({"message": "Not Found"})),
        }
    })
}

fn add_github(s: &hive_store::Store, url: &str) -> Map<String, Value> {
    let (code, v) = call(
        s,
        "POST",
        "/api/v1/trackers",
        json!({"name": "issues", "kind": "github", "project": "demo", "url": url,
               "scope": "acme/shop", "auth": "none"}),
    );
    assert_eq!(code, 201, "{v:?}");
    v
}

#[test]
fn options_describe_every_kind_for_the_form() {
    let s = store();
    let (code, v) = call(&s, "GET", "/api/v1/trackers/options", Value::Null);
    assert_eq!(code, 200, "{v:?}");
    let kinds = v["kinds"].as_array().unwrap();
    assert_eq!(
        kinds
            .iter()
            .map(|k| k["kind"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["jira-cloud", "jira-dc", "github", "gitlab", "azure-devops"]
    );
    let cloud = &kinds[0];
    assert_eq!(cloud["title"], "Jira Cloud");
    assert_eq!(cloud["url"]["label"], "Site address");
    assert_eq!(
        cloud["url"]["placeholder"],
        "https://yourcompany.atlassian.net"
    );
    assert_eq!(cloud["scope"]["required"], false);
    assert_eq!(cloud["filter"]["default"], "labels = hive");
    assert_eq!(cloud["auths"][0]["name"], "basic");
    assert_eq!(cloud["auths"][0]["user_label"], "Atlassian account email");
    assert_eq!(cloud["auths"][0]["secret_label"], "API token");
    assert_eq!(cloud["auths"][1]["name"], "none");
    assert_eq!(cloud["auths"][1]["secret_label"], "");
    assert_eq!(
        kinds[1]["auths"][0]["name"], "bearer",
        "Data Center signs in with a token first"
    );
    assert_eq!(kinds[2]["url"]["default"], "https://api.github.com");
    assert_eq!(kinds[2]["scope"]["required"], true);
    assert_eq!(
        v["defaults"],
        json!({"every_minutes": 15, "max_open": 10, "priority": 10})
    );
    assert_eq!(
        v["limits"],
        json!({"every_minutes": [5, 1440], "max_open": [1, 100]})
    );
    let (code, _) = call(&s, "POST", "/api/v1/trackers/options", json!({}));
    assert_eq!(code, 405);
}

#[test]
fn add_list_show_change_pause_and_remove() {
    let s = store();
    let (code, v) = call(&s, "GET", "/api/v1/trackers", Value::Null);
    assert_eq!((code, v["trackers"].clone()), (200, json!([])));

    let (code, v) = call(
        &s,
        "POST",
        "/api/v1/trackers",
        json!({"name": "shop-jira", "kind": "jira-cloud", "project": "demo",
               "url": "https://acme.atlassian.net/", "scope": "SHOP",
               "auth_user": "dana@acme.example", "secret_ref": "keychain://hive/shop-jira",
               "max_open": 4}),
    );
    assert_eq!(code, 201, "{v:?}");
    let t = &v["tracker"];
    assert_eq!(t["id"], "TRK-001");
    assert_eq!(t["kind_title"], "Jira Cloud");
    assert_eq!(t["url"], "https://acme.atlassian.net");
    assert_eq!(t["filter"], "labels = hive");
    assert_eq!(t["auth"], "basic");
    assert_eq!(t["status"], "enabled");
    assert_eq!(t["every_minutes"], 15);
    assert_eq!(t["max_open"], 4);
    assert_eq!(t["last_sync_at"], "");
    assert_eq!(t["last_sync_ok"], Value::Null, "never read");
    assert_eq!(t["created_by"], hive_store::HUMAN_AGENT);
    assert_eq!(
        (t["linked"].clone(), t["open_tasks"].clone()),
        (json!(0), json!(0))
    );
    assert!(
        t.get("failures").is_none(),
        "the backoff count is not the console's"
    );

    let (_, v) = call(&s, "GET", "/api/v1/trackers?project=demo", Value::Null);
    assert_eq!(v["trackers"].as_array().unwrap().len(), 1);
    let (_, v) = call(&s, "GET", "/api/v1/trackers?project=other", Value::Null);
    assert_eq!(v["trackers"], json!([]));

    let (code, v) = call(&s, "GET", "/api/v1/trackers/TRK-001", Value::Null);
    assert_eq!(code, 200, "{v:?}");
    assert_eq!(v["tracker"]["name"], "shop-jira");
    assert_eq!(v["links"], json!([]));

    let (code, v) = call(
        &s,
        "PATCH",
        "/api/v1/trackers/TRK-001",
        json!({"filter": "labels = fleet", "every_minutes": 30}),
    );
    assert_eq!(code, 200, "{v:?}");
    assert_eq!(v["tracker"]["filter"], "labels = fleet");
    assert_eq!(v["tracker"]["every_minutes"], 30);
    assert_eq!(
        v["tracker"]["scope"], "SHOP",
        "what the body leaves out stays"
    );
    let (code, v) = call(&s, "PATCH", "/api/v1/trackers/TRK-001", json!({}));
    assert_eq!(code, 400, "{v:?}");
    assert_eq!(v["error"], "Nothing to update");

    let (code, v) = call(
        &s,
        "POST",
        "/api/v1/trackers/TRK-001/status",
        json!({"status": "disabled"}),
    );
    assert_eq!(
        (code, v["tracker"]["status"].clone()),
        (200, json!("disabled"))
    );
    let (code, v) = call(
        &s,
        "POST",
        "/api/v1/trackers/TRK-001/status",
        json!({"status": "paused"}),
    );
    assert_eq!(code, 400, "{v:?}");

    let (code, v) = call(&s, "DELETE", "/api/v1/trackers/TRK-001", Value::Null);
    assert_eq!(code, 200, "{v:?}");
    assert_eq!(
        v,
        json!({"removed": "TRK-001", "tasks_kept": 0})
            .as_object()
            .unwrap()
            .clone()
    );
    let (code, v) = call(&s, "GET", "/api/v1/trackers/TRK-001", Value::Null);
    assert_eq!(code, 404, "{v:?}");
    assert_eq!(v["error"], "No tracker TRK-001");
    for (method, path) in [
        ("DELETE", "/api/v1/trackers/TRK-001"),
        ("POST", "/api/v1/trackers/TRK-001/sync"),
        ("POST", "/api/v1/trackers/TRK-001/test"),
    ] {
        let body = if method == "POST" {
            json!({})
        } else {
            Value::Null
        };
        assert_eq!(call(&s, method, path, body).0, 404, "{method} {path}");
    }
    assert_eq!(
        call(&s, "GET", "/api/v1/trackers/TRK-001/nope", Value::Null).0,
        404
    );
    assert_eq!(call(&s, "PUT", "/api/v1/trackers", json!({})).0, 405);
}

#[test]
fn a_refused_write_says_what_why_and_how_to_fix_it() {
    let s = store();
    let add = |body: Value| call(&s, "POST", "/api/v1/trackers", body);
    let (code, v) = add(json!({"name": "Shop Jira", "kind": "jira-cloud", "project": "demo"}));
    assert_eq!(code, 400, "{v:?}");
    assert_eq!(v["error"], "Invalid name \"Shop Jira\"");
    assert!(
        v["why"].as_str().unwrap().contains("lowercase letters"),
        "{v:?}"
    );
    assert!(v["fix"].as_str().unwrap().contains("shop-jira"), "{v:?}");

    let (code, v) = add(json!({"name": "x", "kind": "trello", "project": "demo"}));
    assert_eq!(
        (code, v["error"].clone()),
        (400, json!("Invalid kind \"trello\""))
    );
    let (code, v) = add(
        json!({"name": "x", "kind": "github", "project": "nope", "scope": "a/b", "auth": "none"}),
    );
    assert_eq!((code, v["error"].clone()), (404, json!("No project nope")));
    let (code, v) = add(
        json!({"name": "x", "kind": "github", "project": "demo", "scope": "a/b", "max_open": "many"}),
    );
    assert_eq!((code, v["error"].clone()), (400, json!("Invalid max_open")));
    let (code, v) = add(json!({"name": "x", "kind": "github", "project": "demo", "scope": 7}));
    assert_eq!(code, 400, "{v:?}");

    // A token typed where the reference goes is refused and never repeated.
    let typed = "ghp_abcdefghijklmnopqrstuvwxyz0123456789";
    let (code, v) = add(
        json!({"name": "x", "kind": "github", "project": "demo", "scope": "a/b", "secret_ref": typed}),
    );
    assert_eq!(code, 400, "{v:?}");
    assert_eq!(v["error"], "That is not a secret reference");
    assert!(!Value::Object(v).to_string().contains(typed));
    let (_, v) = call(&s, "GET", "/api/v1/trackers", Value::Null);
    assert_eq!(v["trackers"], json!([]), "nothing was saved");
    let ledger: Vec<String> = {
        let conn = s.conn().unwrap();
        let mut stmt = conn.prepare("SELECT detail FROM events").unwrap();
        stmt.query_map([], |r| r.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap()
    };
    assert!(
        ledger.iter().all(|d| !d.contains(typed)),
        "nor written to the ledger"
    );
}

#[test]
fn try_reads_without_saving_test_and_sync_work_a_saved_one() {
    let s = store();
    let closed = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let srv = github(closed.clone());

    // A try needs no name and saves nothing.
    let (code, v) = call(
        &s,
        "POST",
        "/api/v1/trackers/try",
        json!({"kind": "github", "project": "demo", "url": srv.url(), "scope": "acme/shop", "auth": "none"}),
    );
    assert_eq!(code, 200, "{v:?}");
    assert_eq!(v["ok"], true, "{v:?}");
    assert_eq!(v["matches"], 2);
    assert!(
        v["note"]
            .as_str()
            .unwrap()
            .ends_with("2 open issues match."),
        "{v:?}"
    );
    assert_eq!(
        v["sample"][0],
        json!({"key": "shop#7", "title": "Checkout fails", "url": "https://github.com/acme/shop/issues/7", "status": "open"})
    );
    let (_, list) = call(&s, "GET", "/api/v1/trackers", Value::Null);
    assert_eq!(list["trackers"], json!([]));

    // A try of something that cannot be read answers 200 with ok false.
    let (code, v) = call(
        &s,
        "POST",
        "/api/v1/trackers/try",
        json!({"kind": "github", "project": "demo", "url": srv.url(), "scope": "acme/nope", "auth": "none"}),
    );
    assert_eq!(code, 200, "{v:?}");
    assert_eq!(
        (v["ok"].clone(), v["matches"].clone(), v["sample"].clone()),
        (json!(false), Value::Null, json!([]))
    );
    assert!(v["note"].as_str().unwrap().contains("acme/nope"), "{v:?}");
    // A try the form itself gets wrong is a refusal, as on save.
    let (code, v) = call(
        &s,
        "POST",
        "/api/v1/trackers/try",
        json!({"kind": "github", "project": "demo", "auth": "none"}),
    );
    assert_eq!(code, 400, "{v:?}");
    assert_eq!(v["error"], "A GitHub Issues tracker needs its repository");

    add_github(&s, &srv.url());
    let (code, v) = call(&s, "POST", "/api/v1/trackers/TRK-001/test", json!({}));
    assert_eq!(code, 200, "{v:?}");
    assert_eq!(
        (v["ok"].clone(), v["matches"].clone()),
        (json!(true), json!(2))
    );
    assert_eq!(v["tracker"]["name"], "issues");
    assert_eq!(
        v["tracker"]["last_sync_ok"],
        Value::Null,
        "a test is not a read"
    );
    assert!(
        hive_tasks::list(&s, "demo", "").unwrap().is_empty(),
        "a test files nothing"
    );

    // The Edit form tries its changes on top of the saved tracker.
    let (code, v) = call(
        &s,
        "POST",
        "/api/v1/trackers/try",
        json!({"id": "TRK-001", "filter": "hive"}),
    );
    assert_eq!((code, v["ok"].clone()), (200, json!(true)), "{v:?}");

    let (code, v) = call(&s, "POST", "/api/v1/trackers/TRK-001/sync", json!({}));
    assert_eq!(code, 200, "{v:?}");
    assert_eq!(v["ok"], true);
    assert_eq!(
        v["note"],
        "2 open issues match; 2 filed (TASK-001, TASK-002)"
    );
    assert_eq!(v["matches"], 2);
    assert_eq!(
        v["filed"],
        json!([
            {"task_id": "TASK-001", "key": "shop#7", "title": "Checkout fails"},
            {"task_id": "TASK-002", "key": "shop#9", "title": "Add a favicon"}
        ])
    );
    assert_eq!(
        (
            v["updated"].clone(),
            v["cancelled"].clone(),
            v["noted"].clone(),
            v["waiting"].clone()
        ),
        (json!([]), json!([]), json!([]), json!(0))
    );
    assert_eq!(v["tracker"]["last_sync_ok"], true);
    assert_eq!(
        (
            v["tracker"]["linked"].clone(),
            v["tracker"]["open_tasks"].clone()
        ),
        (json!(2), json!(2))
    );

    // The tracker's page lists its issues with their tasks.
    let (_, v) = call(&s, "GET", "/api/v1/trackers/TRK-001", Value::Null);
    let links = v["links"].as_array().unwrap();
    assert_eq!(links.len(), 2);
    let nine = links.iter().find(|l| l["key"] == "shop#9").unwrap();
    assert_eq!(nine["tracker_id"], "TRK-001");
    assert_eq!(nine["external_id"], "9");
    assert_eq!(nine["url"], "https://github.com/acme/shop/issues/9");
    assert_eq!(nine["task_id"], "TASK-002");
    assert_eq!(nine["task_status"], "open");
    assert_eq!(nine["title"], "Add a favicon");
    assert_eq!(
        (nine["status"].clone(), nine["state"].clone()),
        (json!("open"), json!("open"))
    );
    assert!(nine.get("digest").is_none() && nine.get("project").is_none());

    // Every task the hub returns names the issue it came from.
    let (code, v) = call(&s, "GET", "/api/v1/tasks?project=demo", Value::Null);
    assert_eq!(code, 200, "{v:?}");
    let tasks = v["tasks"].as_array().unwrap();
    assert_eq!(tasks.len(), 2);
    let task = tasks.iter().find(|t| t["id"] == "TASK-002").unwrap();
    assert_eq!(task["title"], "shop#9: Add a favicon");
    assert_eq!(task["created_by"], "tracker-issues");
    assert_eq!(
        task["external"],
        json!({"tracker_id": "TRK-001", "tracker_name": "issues", "kind": "github",
               "kind_title": "GitHub Issues", "key": "shop#9",
               "url": "https://github.com/acme/shop/issues/9", "status": "open", "state": "open"})
    );
    let (code, v) = call(&s, "GET", "/api/v1/tasks/TASK-002", Value::Null);
    assert_eq!(code, 200, "{v:?}");
    assert_eq!(v["task"]["external"]["key"], "shop#9");
    // A task nobody imported carries no issue.
    hive_tasks::new(&s, "demo", "By hand", "", 10, hive_store::HUMAN_AGENT).unwrap();
    let (_, v) = call(&s, "GET", "/api/v1/tasks/TASK-003", Value::Null);
    assert!(v["task"].get("external").is_none(), "{v:?}");

    // Closed in GitHub: the task nobody started is cancelled, and says so.
    closed.store(true, std::sync::atomic::Ordering::SeqCst);
    let (code, v) = call(&s, "POST", "/api/v1/trackers/TRK-001/sync", json!({}));
    assert_eq!(code, 200, "{v:?}");
    assert_eq!(v["cancelled"], json!(["TASK-002"]));
    assert_eq!(v["note"], "1 open issue matches; 1 cancelled");
    let (_, v) = call(&s, "GET", "/api/v1/tasks/TASK-002", Value::Null);
    assert_eq!(v["task"]["status"], "cancelled");
    assert_eq!(
        (
            v["task"]["external"]["state"].clone(),
            v["task"]["external"]["status"].clone()
        ),
        (json!("closed"), json!("closed"))
    );

    // Removing the tracker keeps the tasks and drops their chips.
    let (code, v) = call(&s, "DELETE", "/api/v1/trackers/TRK-001", Value::Null);
    assert_eq!((code, v["tasks_kept"].clone()), (200, json!(2)), "{v:?}");
    let (_, v) = call(&s, "GET", "/api/v1/tasks?project=demo", Value::Null);
    assert_eq!(v["tasks"].as_array().unwrap().len(), 3);
    assert!(
        v["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .all(|t| t.get("external").is_none())
    );
}

#[test]
fn a_read_that_fails_answers_ok_false_and_one_read_runs_at_a_time() {
    let s = store();
    let srv = Server::new(|_| Response::json(404, &json!({"message": "Not Found"})));
    add_github(&s, &srv.url());
    let (code, v) = call(&s, "POST", "/api/v1/trackers/TRK-001/sync", json!({}));
    assert_eq!(code, 200, "{v:?}");
    assert_eq!(v["ok"], false);
    assert!(v["note"].as_str().unwrap().contains("acme/shop"), "{v:?}");
    assert_eq!(
        (v["filed"].clone(), v["matches"].clone()),
        (json!([]), Value::Null)
    );
    assert_eq!(v["tracker"]["last_sync_ok"], false);
    assert_eq!(v["tracker"]["last_sync_note"], v["note"]);
    let (code, v) = call(&s, "POST", "/api/v1/trackers/TRK-001/test", json!({}));
    assert_eq!((code, v["ok"].clone()), (200, json!(false)), "{v:?}");

    // While the daemon reads it, the console's read is turned away.
    assert!(s.claim_tracker_sync("TRK-001", 10).unwrap());
    let (code, v) = call(&s, "POST", "/api/v1/trackers/TRK-001/sync", json!({}));
    assert_eq!(code, 409, "{v:?}");
    assert_eq!(v["error"], "issues is being read right now");
}

#[test]
fn a_write_from_another_site_is_refused() {
    let s = store();
    add_github(&s, "https://api.github.com");
    let foreign = &[
        ("Origin", "https://evil.example"),
        ("Content-Type", "application/json"),
    ];
    for (method, path, body) in [
        (
            "POST",
            "/api/v1/trackers",
            r#"{"name":"x","kind":"github","project":"demo","scope":"a/b","auth":"none"}"#,
        ),
        (
            "POST",
            "/api/v1/trackers/try",
            r#"{"kind":"github","project":"demo","scope":"a/b","auth":"none"}"#,
        ),
        ("PATCH", "/api/v1/trackers/TRK-001", r#"{"max_open":99}"#),
        (
            "POST",
            "/api/v1/trackers/TRK-001/status",
            r#"{"status":"disabled"}"#,
        ),
        ("POST", "/api/v1/trackers/TRK-001/test", "{}"),
        ("POST", "/api/v1/trackers/TRK-001/sync", "{}"),
        ("DELETE", "/api/v1/trackers/TRK-001", ""),
    ] {
        let (code, v, _) = http::request(http::handler(&s), method, path, body, foreign);
        assert_eq!(code, 403, "{method} {path}: {v:?}");
    }
    let t = s.tracker("issues").unwrap();
    assert_eq!(
        (t.max_open, t.status.as_str(), t.last_sync_ok),
        (10, "enabled", None)
    );
    assert_eq!(s.trackers("").unwrap().len(), 1);
}
