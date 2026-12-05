//! Tests of `hive tracker`.

use super::*;
use hive_testutil::httptest::{Response, Server};
use serde_json::{Value, json};

const NOW: &str = "2026-09-06T21:00:00Z";

struct TestStore {
    home: tempfile::TempDir,
    store: Store,
    /// Held for the test's length: one test here sets a run marker in the
    /// environment, and no other may read the environment meanwhile.
    _env: hive_testutil::EnvGuard,
}

fn new_store() -> TestStore {
    hive_testutil::neutralize_runner_environment();
    let env = hive_testutil::env_lock();
    let home = tempfile::tempdir().unwrap();
    let store = Store::open(hive_store::Options {
        home: home.path().display().to_string(),
        create: true,
        now: NOW.into(),
        ..hive_store::Options::default()
    })
    .unwrap();
    for slug in ["demo", "other"] {
        store
            .conn()
            .unwrap()
            .execute(
                "INSERT INTO projects (slug, name, path, added_at) VALUES (?1, ?1, ?2, ?3)",
                rusqlite::params![slug, home.path().join(slug).display().to_string(), NOW],
            )
            .unwrap();
    }
    TestStore {
        home,
        store,
        _env: env,
    }
}

fn ctx(s: &TestStore, json: bool, project: &str) -> (Context, hive_cli::Buffer) {
    let out = hive_cli::Buffer::new();
    (
        Context {
            store: Some(s.store.clone()),
            home: s.home.path().display().to_string(),
            out: Box::new(out.clone()),
            err: Box::new(out.clone()),
            json,
            quiet: false,
            color: false,
            agent: String::new(),
            project: project.into(),
            session: String::new(),
            now: NOW.into(),
            args: vec![],
        },
        out,
    )
}

fn run_cmd(c: &mut Context, args: &[&str]) -> Result<()> {
    register();
    let cmd = hive_cli::lookup("tracker").expect("command");
    let mut fs = FlagSet::new("tracker");
    if let Some(flags) = cmd.flags {
        flags(&mut fs);
    }
    let raw = args.iter().map(|s| (*s).to_string()).collect::<Vec<_>>();
    c.args = raw.clone();
    let positional = hive_cli::flags::parse_interleaved(&mut fs, &raw)?;
    (cmd.run)(c, &fs, &positional)
}

/// Runs the command as the owner in `project` and returns what it printed.
fn say(s: &TestStore, project: &str, args: &[&str]) -> String {
    let (mut c, out) = ctx(s, false, project);
    run_cmd(&mut c, args).unwrap_or_else(|e| panic!("hive tracker {args:?}: {e}"));
    out.string()
}

fn json_of(s: &TestStore, args: &[&str]) -> Value {
    let (mut c, out) = ctx(s, true, "");
    run_cmd(&mut c, args).unwrap_or_else(|e| panic!("hive tracker {args:?}: {e}"));
    serde_json::from_str(&out.string()).unwrap()
}

fn refused(s: &TestStore, project: &str, args: &[&str]) -> String {
    let (mut c, _) = ctx(s, false, project);
    run_cmd(&mut c, args).unwrap_err().to_string()
}

/// A GitHub that holds two open issues labelled `hive` and a pull request.
fn github() -> Server {
    Server::new(|req| match req.path() {
        "/repos/acme/shop" => Response::json(
            200,
            &json!({"full_name": "acme/shop", "has_issues": true, "private": false}),
        ),
        "/repos/acme/shop/issues" => {
            assert!(req.query().contains("labels=hive"), "{}", req.uri);
            Response::json(
                200,
                &json!([
                    {"number": 7, "title": "Checkout fails", "state": "open", "body": "Steps.",
                     "html_url": "https://github.com/acme/shop/issues/7", "labels": [{"name": "hive"}],
                     "user": {"login": "dana"}, "updated_at": "2026-09-06T20:00:00Z"},
                    {"number": 8, "title": "A pull request", "state": "open", "pull_request": {},
                     "html_url": "https://github.com/acme/shop/pull/8", "labels": [], "user": {"login": "dana"}},
                    {"number": 9, "title": "Add a favicon", "state": "open", "body": "",
                     "html_url": "https://github.com/acme/shop/issues/9", "labels": [{"name": "hive"}],
                     "user": {"login": "sam"}, "updated_at": "2026-09-06T20:10:00Z"}
                ]),
            )
        }
        other => Response::json(404, &json!({"message": format!("Not Found: {other}")})),
    })
}

#[test]
fn add_list_show_update_pause_and_remove() {
    let s = new_store();
    let said = say(
        &s,
        "demo",
        &[
            "add",
            "--name",
            "shop-jira",
            "--kind",
            "jira-cloud",
            "--url",
            "https://acme.atlassian.net",
            "--scope",
            "SHOP",
            "--user",
            "dana@acme.example",
            "--secret",
            "keychain://hive/shop-jira",
        ],
    );
    assert!(
        said.starts_with("TRK-001 added: shop-jira reads Jira Cloud and files tasks in demo. Try it: hive tracker test shop-jira\n"),
        "{said}"
    );
    assert!(said.contains("security add-generic-password"), "{said}");

    let listed = say(&s, "", &["list"]);
    assert!(
        listed.contains("TRK-001") && listed.contains("Jira Cloud"),
        "{listed}"
    );
    assert!(
        listed.contains("0 of 10") && listed.contains("not read yet"),
        "{listed}"
    );
    assert!(say(&s, "other", &["list"]).starts_with("No issue tracker yet."));

    let shown = say(&s, "", &["show", "shop-jira"]);
    assert!(
        shown.contains("files tasks in demo at priority 10, at most 10 open at once"),
        "{shown}"
    );
    assert!(
        shown.contains("reads https://acme.atlassian.net, SHOP, filter labels = hive"),
        "{shown}"
    );
    assert!(
        shown.contains(
            "sign-in basic as dana@acme.example, secret kept at keychain://hive/shop-jira"
        ),
        "{shown}"
    );
    assert!(shown.ends_with("No issue imported yet.\n"), "{shown}");
    let v = json_of(&s, &["show", "TRK-001"]);
    assert_eq!(v["tracker"]["kind_title"], "Jira Cloud");
    assert_eq!(v["links"], json!([]));

    // Only the flags that are passed change; the shell's project moves nothing.
    assert_eq!(
        say(
            &s,
            "other",
            &["update", "shop-jira", "--max-open", "3", "--filter", ""]
        ),
        "TRK-001 updated: shop-jira\n"
    );
    let t = s.store.tracker("shop-jira").unwrap();
    assert_eq!(
        (t.max_open, t.filter.as_str(), t.project.as_str()),
        (3, "", "demo")
    );
    assert_eq!(t.scope, "SHOP");
    assert!(say(&s, "", &["show", "shop-jira"]).contains("SHOP, every open issue"));

    assert!(say(&s, "", &["disable", "shop-jira"]).starts_with("shop-jira: paused"));
    assert!(say(&s, "", &["list"]).contains("paused"));
    assert!(say(&s, "", &["enable", "TRK-001"]).starts_with("shop-jira: on again"));

    assert_eq!(
        say(&s, "", &["remove", "shop-jira"]),
        "TRK-001 removed: shop-jira. It had filed no task.\n"
    );
    assert!(refused(&s, "", &["show", "shop-jira"]).starts_with("No tracker shop-jira"));
}

#[test]
fn refusals_say_what_is_wrong() {
    let s = new_store();
    assert!(refused(&s, "", &[]).starts_with("hive tracker needs a subcommand"));
    assert!(
        refused(&s, "", &["rename"]).starts_with("hive tracker: unknown subcommand \"rename\"")
    );
    assert!(refused(&s, "", &["show"]).starts_with("Missing argument"));
    assert!(refused(&s, "demo", &["add", "--name", "x"]).starts_with("A tracker needs a kind"));
    assert!(
        refused(
            &s,
            "",
            &[
                "add", "--name", "x", "--kind", "github", "--scope", "a/b", "--auth", "none"
            ]
        )
        .starts_with("A tracker needs a project")
    );
    // A token on the command line is refused and not repeated.
    let typed = "ghp_abcdefghijklmnopqrstuvwxyz0123456789";
    let said = refused(
        &s,
        "demo",
        &[
            "add", "--name", "x", "--kind", "github", "--scope", "a/b", "--secret", typed,
        ],
    );
    assert!(said.starts_with("That is not a secret reference"), "{said}");
    assert!(!said.contains(typed));
    assert!(s.store.trackers("").unwrap().is_empty());
}

#[test]
fn setting_a_tracker_up_is_the_owners() {
    let s = new_store();
    say(
        &s,
        "demo",
        &[
            "add",
            "--name",
            "issues",
            "--kind",
            "github",
            "--scope",
            "acme/shop",
            "--auth",
            "none",
        ],
    );
    let writes: [&[&str]; 7] = [
        &[
            "add", "--name", "y", "--kind", "github", "--scope", "a/b", "--auth", "none",
        ],
        &["update", "issues", "--max-open", "50"],
        &["disable", "issues"],
        &["enable", "issues"],
        &["test", "issues"],
        &["sync", "issues"],
        &["remove", "issues"],
    ];
    // An agent by name.
    for args in writes {
        let (mut c, _) = ctx(&s, false, "demo");
        c.agent = "scout".into();
        let said = run_cmd(&mut c, args).unwrap_err().to_string();
        assert!(
            said.starts_with(&format!("hive: tracker {} is the owner's", args[0])),
            "{said}"
        );
    }
    // A shell Hive started, whatever it calls itself.
    {
        let _job = hive_testutil::setenv("HIVE_JOB", "job-20261101T000000Z-abc");
        for args in writes {
            let (mut c, _) = ctx(&s, false, "demo");
            let said = run_cmd(&mut c, args).unwrap_err().to_string();
            assert!(
                said.contains("this shell was started by Hive (HIVE_JOB is set)"),
                "{said}"
            );
        }
        // Reading is anyone's.
        let (mut c, out) = ctx(&s, false, "");
        c.agent = "scout".into();
        run_cmd(&mut c, &["list"]).unwrap();
        run_cmd(&mut c, &["show", "issues"]).unwrap();
        run_cmd(&mut c, &["kinds"]).unwrap();
        assert!(out.string().contains("issues"));
    }
    let t = s.store.tracker("issues").unwrap();
    assert_eq!(
        (t.max_open, t.status.as_str()),
        (10, "enabled"),
        "nothing was changed"
    );
    assert_eq!(s.store.trackers("").unwrap().len(), 1);
}

#[test]
fn kinds_names_what_each_tracker_asks_for() {
    let s = new_store();
    let said = say(&s, "", &["kinds"]);
    for word in [
        "jira-cloud  Jira Cloud",
        "jira-dc  Jira Data Center",
        "github  GitHub Issues",
        "gitlab  GitLab Issues",
        "azure-devops  Azure DevOps",
    ] {
        assert!(said.contains(word), "{word} missing in:\n{said}");
    }
    assert!(said.contains("--auth   bearer (personal access token), basic (user name and password), none (no sign-in (public issues only))"), "{said}");
    let v = json_of(&s, &["kinds"]);
    assert_eq!(v["kinds"].as_array().unwrap().len(), 5);
    assert_eq!(v["kinds"][0]["kind"], "jira-cloud");
    assert_eq!(v["kinds"][2]["url"]["default"], "https://api.github.com");
    assert_eq!(
        v["kinds"][0]["auths"][0]["user_label"],
        "Atlassian account email"
    );
}

#[test]
fn test_reads_without_filing_and_sync_files_the_tasks() {
    let s = new_store();
    let srv = github();
    say(
        &s,
        "demo",
        &[
            "add",
            "--name",
            "issues",
            "--kind",
            "github",
            "--url",
            &srv.url(),
            "--scope",
            "acme/shop",
            "--auth",
            "none",
        ],
    );

    let tested = say(&s, "", &["test", "issues"]);
    assert!(tested.starts_with("issues: "), "{tested}");
    assert!(tested.contains("2 open issues match."), "{tested}");
    assert!(
        tested.contains("shop#7") && tested.contains("Checkout fails"),
        "{tested}"
    );
    assert!(!tested.contains("A pull request"), "{tested}");
    assert!(
        hive_tasks::list(&s.store, "demo", "").unwrap().is_empty(),
        "a test files nothing"
    );
    assert_eq!(s.store.tracker("issues").unwrap().last_sync_ok, None);

    let synced = say(&s, "", &["sync", "issues"]);
    assert_eq!(
        synced,
        "issues: 2 open issues match; 2 filed (TASK-001, TASK-002)\n  TASK-001  shop#7: Checkout fails\n  TASK-002  shop#9: Add a favicon\n"
    );
    let tasks = hive_tasks::list(&s.store, "demo", "").unwrap();
    assert_eq!(tasks.len(), 2);
    let first = tasks.iter().find(|t| t.id == "TASK-001").unwrap();
    assert_eq!(first.title, "shop#7: Checkout fails");
    assert_eq!(first.origin, "tracker:TRK-001:shop#7");
    assert_eq!(first.created_by, "tracker-issues");

    let shown = say(&s, "", &["show", "issues"]);
    assert!(shown.contains("2 open now, 2 imported in all"), "{shown}");
    assert!(
        shown.contains("shop#7") && shown.contains("TASK-001 open"),
        "{shown}"
    );
    let v = json_of(&s, &["sync", "issues"]);
    assert_eq!(v["ok"], true);
    assert_eq!(v["filed"], json!([]));
    assert_eq!(v["note"], "2 open issues match; nothing new");
    assert_eq!(v["tracker"]["open_tasks"], 2);
    let v = json_of(&s, &["test", "issues"]);
    assert_eq!(v["ok"], true);
    assert_eq!(v["matches"], 2);
    assert_eq!(v["sample"][0]["key"], "shop#7");
    assert_eq!(v["tracker"]["name"], "issues");

    // The tasks stay when the tracker goes.
    assert_eq!(
        say(&s, "", &["remove", "issues"]),
        "TRK-001 removed: issues. The 2 tasks it filed stay as they are.\n"
    );
    assert_eq!(hive_tasks::list(&s.store, "demo", "").unwrap().len(), 2);
}

#[test]
fn a_tracker_that_does_not_answer_fails_the_command_in_words() {
    let s = new_store();
    let srv = Server::new(|_| Response::json(401, &json!({"message": "Bad credentials"})));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("token");
    std::fs::write(&path, "s3cr3t-token-value\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
    }
    say(
        &s,
        "demo",
        &[
            "add",
            "--name",
            "issues",
            "--kind",
            "github",
            "--url",
            &srv.url(),
            "--scope",
            "acme/shop",
            "--secret",
            &format!("file://{}", path.display()),
        ],
    );
    for sub in ["test", "sync"] {
        let (mut c, out) = ctx(&s, false, "");
        let err = run_cmd(&mut c, &[sub, "issues"]).unwrap_err();
        let said = err.to_string();
        assert!(
            said.starts_with("issues could not be read\n  why: GitHub answered 401"),
            "{said}"
        );
        assert!(!said.contains("s3cr3t-token-value"), "{said}");
        assert_eq!(err.downcast_ref::<hive_cli::Error>().unwrap().code, 1);
        assert_eq!(out.string(), "", "the failure is said once, by the error");
    }
    let t = s.store.tracker("issues").unwrap();
    assert_eq!(t.last_sync_ok, Some(false));
    assert!(
        t.last_sync_note.starts_with("GitHub answered 401"),
        "{}",
        t.last_sync_note
    );
    assert!(say(&s, "", &["list"]).contains("could not read: GitHub answered 401"));
}
