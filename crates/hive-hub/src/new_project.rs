//! `GET` and `POST /api/v1/new-project`: a project started from nothing,
//! the console's **Add project > Start a new one**. `GET` says where the
//! form starts and whether this machine can make a GitHub repository; `POST`
//! makes the folder, git with a first commit, the repository when asked
//! for, the project, and from the owner's words its goal and first task
//! (`hive_runner::new_project`, the same function `hive new` runs).
//!
//! Both answer on loopback only, like the folder browser: they name folders
//! of this machine. The write also states its intent in a header, since it
//! makes a folder and may publish a repository under the owner's account.
//!
//! The write is recorded as the owner's, as every console write is: the hub
//! knows no caller, only that the request came from this machine with the
//! header set. That keeps a page of another origin and a mistaken request
//! out. It is no wall against a program of this machine that sets the header
//! itself, which is the console's standing model and not this route's alone;
//! `hive new` refuses in a shell Hive started, for the agents that go
//! through Hive's commands.

use crate::httpx::{Request, ResponseWriter};
use crate::server::Handler;
use serde_json::Value;
use std::sync::Mutex;

pub(crate) const NEW_PROJECT_HEADER: &str = "X-Hive-New-Project";

/// One project is made at a time. The other console writes are not held up
/// meanwhile: a repository made and pushed takes as long as GitHub takes.
static MAKING: Mutex<()> = Mutex::new(());

impl Handler {
    pub(crate) fn addition_new_project(
        &self,
        w: &mut ResponseWriter,
        r: &Request,
        parts: Vec<String>,
    ) {
        if parts.len() != 1 {
            crate::addition_not_found(w);
            return;
        }
        if !crate::addition_method(w, r, vec!["GET".to_string(), "POST".to_string()])
            || !self.addition_available(w, r, vec!["projects".to_string()])
        {
            return;
        }
        if !crate::loopback_host(r) {
            crate::write_error(
                w,
                403,
                "A project is started only on loopback".to_string(),
                "The request named a host other than this machine.".to_string(),
                "Open the hub on 127.0.0.1.".to_string(),
            );
            return;
        }
        let Some(store) = self.store.as_deref() else {
            return;
        };
        if r.method == "GET" {
            let options = hive_runner::new_project::options(store);
            crate::write_json(w, 200, crate::cred::go_value(&options));
            return;
        }
        if r.header(NEW_PROJECT_HEADER) != "yes" {
            crate::write_error(
                w,
                403,
                format!("missing {NEW_PROJECT_HEADER}: yes"),
                "An explicit confirmation header is required.".to_string(),
                "Confirm the change in the hub.".to_string(),
            );
            return;
        }
        let (payload, ok) = crate::read_payload(w, r);
        if !ok {
            return;
        }
        let mut text =
            |key: &str, required: bool| crate::addition_string(w, &payload, key, required);
        let (name, ok) = text("name", true);
        if !ok {
            return;
        }
        let (place, ok) = text("where", true);
        if !ok {
            return;
        }
        let (about, ok) = text("about", false);
        if !ok {
            return;
        }
        let (repo, ok) = text("repo", false);
        if !ok {
            return;
        }
        let (verify, ok) = text("verify", false);
        if !ok {
            return;
        }
        let github = match payload.get("github") {
            None | Some(Value::Null) => false,
            Some(Value::Bool(on)) => *on,
            Some(_) => {
                crate::write_error(
                    w,
                    400,
                    "Invalid github".to_string(),
                    "github must be true or false.".to_string(),
                    "Send a JSON object with github as a boolean.".to_string(),
                );
                return;
            }
        };
        let _making = MAKING.lock().unwrap_or_else(|e| e.into_inner());
        let input = hive_runner::new_project::NewProjectInput {
            name,
            place,
            about,
            github,
            repo,
            verify,
            actor: hive_store::HUMAN_AGENT.to_string(),
        };
        match hive_runner::new_project::create(store, &input) {
            Ok(made) => crate::write_json(w, 200, crate::cred::go_value(&made)),
            Err(err) => crate::addition_failure(w, err.to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::NEW_PROJECT_HEADER;
    use crate::test_helpers_http as http;
    use serde_json::json;

    fn ask(
        h: crate::server::Handler,
        method: &str,
        body: &str,
        host: &str,
        confirmed: bool,
    ) -> (u16, serde_json::Value) {
        let mut headers = vec![("Host", host)];
        if confirmed {
            headers.push((NEW_PROJECT_HEADER, "yes"));
        }
        let (status, _, raw) = http::request(h, method, "/api/v1/new-project", body, &headers);
        (status, serde_json::from_str(raw.trim()).unwrap_or_default())
    }

    /// A `gh` first on PATH that is signed in to nothing, so that no test
    /// here asks GitHub who this machine is.
    fn signed_out_gh() -> (tempfile::TempDir, hive_testutil::SetenvGuard) {
        let bin = tempfile::tempdir().unwrap();
        let gh = bin.path().join("gh");
        std::fs::write(&gh, "#!/bin/sh\nexit 1\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&gh, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let path = hive_testutil::setenv(
            "PATH",
            format!(
                "{}:{}",
                bin.path().display(),
                std::env::var("PATH").unwrap_or_default()
            ),
        );
        (bin, path)
    }

    #[test]
    fn the_console_starts_a_project_from_nothing() {
        let _serial = crate::test_helpers::serial();
        let _env = hive_testutil::env_lock();
        let _gh = signed_out_gh();
        // With the records and task tables: the first task is filed here.
        let s = http::additions_store(false);
        let h = || http::handler(&s);
        let top = tempfile::tempdir().unwrap();
        let place = std::fs::canonicalize(top.path()).unwrap();

        let (status, options) = ask(h(), "GET", "", "127.0.0.1", false);
        assert_eq!(status, 200, "{options}");
        assert!(options["where"].is_string() && options["home"].is_string());
        assert!(options["github"]["available"].is_boolean(), "{options}");

        let body = json!({
            "name": "Recipe box",
            "where": place,
            "about": "A web app where a family keeps its recipes.",
        })
        .to_string();
        let (status, made) = ask(h(), "POST", &body, "127.0.0.1", true);
        assert_eq!(status, 200, "{made}");
        let folder = place.join("recipe-box");
        assert_eq!(made["folder"], folder.display().to_string());
        assert_eq!(made["project"]["slug"], "recipe-box");
        assert_eq!(made["project"]["name"], "Recipe box");
        assert_eq!(made["created"], true);
        // No setup job: the first task carries the setup.
        assert!(made["job"].is_null(), "{made}");
        assert_eq!(made["job_queued"], false);
        assert!(made["github"].is_null(), "{made}");
        assert_eq!(made["goal"], true);
        assert_eq!(made["notes"], json!([]), "{made}");
        assert_eq!(
            made["task"]["title"],
            "Build the first version of Recipe box"
        );
        assert!(folder.join(".git").is_dir() && folder.join("README.md").is_file());

        // The same name again finds the folder there and makes nothing.
        let (status, again) = ask(h(), "POST", &body, "127.0.0.1", true);
        assert_eq!(status, 400, "{again}");
        assert!(
            again["error"]
                .as_str()
                .unwrap()
                .ends_with("is already there"),
            "{again}"
        );
        assert!(
            again["fix"].as_str().unwrap().contains("hive init"),
            "{again}"
        );
        assert_eq!(s.projects(false).unwrap().len(), 1);
    }

    #[test]
    fn a_project_is_started_only_from_this_machine_and_on_purpose() {
        let _serial = crate::test_helpers::serial();
        let s = http::additions_store(true);
        let h = || http::handler(&s);
        let top = tempfile::tempdir().unwrap();
        let body = json!({"name": "Recipe box", "where": top.path()}).to_string();
        let made = || std::fs::read_dir(top.path()).unwrap().count();

        // An address of this network gets past the console's name check
        // and stops here: the folders are this machine's.
        let elsewhere = "192.168.1.5:8787";
        let (status, said) = ask(h(), "POST", &body, elsewhere, true);
        assert_eq!(status, 403, "{said}");
        assert_eq!(said["error"], "A project is started only on loopback");
        let (status, said) = ask(h(), "GET", "", elsewhere, false);
        assert_eq!(status, 403, "{said}");
        let (status, said) = ask(h(), "POST", &body, "127.0.0.1", false);
        assert_eq!(status, 403, "{said}");
        assert_eq!(said["error"], "missing X-Hive-New-Project: yes");
        let (status, said) = ask(h(), "POST", r#"{"name":"A"}"#, "127.0.0.1", true);
        assert_eq!(status, 400, "{said}");
        let bad = json!({"name": "A", "where": top.path(), "github": "yes"}).to_string();
        let (status, said) = ask(h(), "POST", &bad, "127.0.0.1", true);
        assert_eq!(
            (status, said["error"].as_str()),
            (400, Some("Invalid github"))
        );
        let (status, said) = ask(h(), "DELETE", "", "127.0.0.1", true);
        assert_eq!(status, 405, "{said}");
        assert_eq!(made(), 0, "nothing was made");
        assert!(s.projects(false).unwrap().is_empty());
    }
}
