//! `/api/v1/mcp-registry`: the MCP registry (registry.modelcontextprotocol.io)
//! for the console's Add a tool search. The hub never asks the registry: it
//! searches Hive's own copy on this machine (`hive_mcp::registry`), so the
//! words the owner types go no further than this process.
//!
//! - `GET mcp-registry`: what copy is here, from local files; no network.
//! - `GET mcp-registry?q=WORDS`: the matches. The first search on a machine
//!   fetches the copy (a few seconds, once); after that a newer one is looked
//!   for at most once a day.
//! - `GET mcp-registry/entry?name=NAME`: one entry again and, for a web
//!   address, what that server itself says about signing in.
//!
//! All three are reads: nothing in the store changes. The route sits beside
//! `mcp`, not under it, because a saved tool may itself be named `registry`.

use crate::additions::{addition_method, addition_not_found};
use crate::httpx::{Request, ResponseWriter};
use crate::server::{Handler, write_error, write_json};
use hive_mcp::registry;
use serde_json::json;

/// The words of a search as they are matched: trimmed, runs of white space
/// as one space.
fn words(q: &str) -> String {
    q.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Why a copy could not be had, from the error `registry::ensure` returns.
fn why_of(err: &anyhow::Error) -> String {
    let why = match err.downcast_ref::<hive_cli::Error>() {
        Some(e) if !e.why.is_empty() => e.why.clone(),
        _ => err.to_string(),
    };
    registry::clean(&hive_cred::redact(&why, &[]), 300)
}

impl Handler {
    pub(crate) fn addition_mcp_registry(
        &self,
        w: &mut ResponseWriter,
        r: &Request,
        parts: Vec<String>,
    ) {
        let entry = match parts.as_slice() {
            [_] => false,
            [_, sub] if sub == "entry" => true,
            _ => {
                addition_not_found(w);
                return;
            }
        };
        if !addition_method(w, r, vec!["GET".to_string()]) || !self.addition_available(w, r, vec![])
        {
            return;
        }
        let Some(store) = self.store.as_deref() else {
            return;
        };
        // A registry entry that is one of Hive's ready-made tools says so.
        hive_runner::toolkit::share_catalog();
        let from = store.mcp_registry();
        let home = store.home.clone();
        if entry {
            let name = r.query("name").trim().to_string();
            self.mcp_registry_entry(w, &home, from.as_deref(), &store.now(), &name);
            return;
        }
        if r.query_all("q").is_empty() {
            write_json(
                w,
                200,
                json!({
                    "off": from.is_none(),
                    "registry": registry::SOURCE,
                    "copy": registry::status(&home),
                }),
            );
            return;
        }
        let query = words(&r.query("q"));
        if !registry::query_ok(&query) {
            write_error(
                w,
                400,
                "Search words too short".to_string(),
                format!("q has {} characters", query.chars().count()),
                format!("Type {} characters or more.", registry::MIN_QUERY),
            );
            return;
        }
        let Some(address) = from else {
            write_json(
                w,
                200,
                json!({
                    "query": query,
                    "registry": registry::SOURCE,
                    "off": true,
                    "copy": null,
                    "results": [],
                    "more": false,
                }),
            );
            return;
        };
        let Some(copy) = self.mcp_registry_copy(w, &home, &address, &store.now()) else {
            return;
        };
        match registry::search(&home, &query, registry::MAX_RESULTS) {
            Ok(found) => write_json(
                w,
                200,
                json!({
                    "query": query,
                    "registry": registry::SOURCE,
                    "off": false,
                    "copy": copy,
                    "results": found.results,
                    "more": found.more,
                }),
            ),
            Err(e) => unreadable(w, &e),
        }
    }

    /// The copy to search, fetched when this machine holds none or its last
    /// look is a day old. None: the answer (502) is written.
    fn mcp_registry_copy(
        &self,
        w: &mut ResponseWriter,
        home: &str,
        address: &str,
        now: &str,
    ) -> Option<registry::CopyInfo> {
        match registry::ensure(home, address, now, false) {
            Ok(copy) => Some(copy),
            Err(e) => {
                write_error(
                    w,
                    502,
                    "Hive's copy of the MCP registry could not be downloaded".to_string(),
                    format!(
                        "{}. There is no earlier copy on this computer.",
                        why_of(&e).trim_end_matches('.')
                    ),
                    "Try again in a moment, or start blank and fill the tool in by hand."
                        .to_string(),
                );
                None
            }
        }
    }

    fn mcp_registry_entry(
        &self,
        w: &mut ResponseWriter,
        home: &str,
        from: Option<&str>,
        now: &str,
        name: &str,
    ) {
        let Some(address) = from else {
            write_error(
                w,
                400,
                "The registry lookup is off".to_string(),
                format!("{} is off", registry::SETTING),
                format!(
                    "hive settings set {} on, or start blank.",
                    registry::SETTING
                ),
            );
            return;
        };
        if self.mcp_registry_copy(w, home, address, now).is_none() {
            return;
        }
        match registry::pick(home, name, true) {
            Ok(Some((entry, probe))) => write_json(w, 200, json!({"entry": entry, "probe": probe})),
            Ok(None) => write_error(
                w,
                404,
                format!("No registry entry {}", registry::clean(name, 120)),
                "Hive's copy of registry.modelcontextprotocol.io lists no server under that name."
                    .to_string(),
                "Search again and pick one of the results.".to_string(),
            ),
            Err(e) => unreadable(w, &e),
        }
    }
}

/// The copy is here and could not be read.
fn unreadable(w: &mut ResponseWriter, err: &anyhow::Error) {
    write_error(
        w,
        500,
        "Hive's copy of the MCP registry could not be read".to_string(),
        why_of(err),
        "Search again; hive mcp registry update fetches the copy anew.".to_string(),
    );
}

#[cfg(test)]
mod tests {
    use crate::test_helpers_http as http;
    use hive_mcp::registry::{self, Server};
    use hive_testutil::httptest::{Request, Response, Server as Stub};
    use serde_json::{Value, json};
    use std::sync::{Arc, Mutex};

    const BUILT: &str = "2026-09-06T05:00:00Z";

    fn record(name: &str, about: &str, rest: Value) -> Server {
        let mut server = json!({"name": name, "description": about, "version": "1.2.3"});
        for (k, v) in rest.as_object().unwrap() {
            server[k] = v.clone();
        }
        Server::from_registry(&json!({
            "server": server,
            "_meta": {"io.modelcontextprotocol.registry/official": {
                "status": "active", "updatedAt": "2026-08-01T10:00:00Z", "isLatest": true,
            }},
        }))
        .unwrap_or_else(|| panic!("{name} is not a record Hive reads"))
    }

    /// Three servers: one that is in Hive's own list (same web address), a
    /// program from npm, and a Docker image Hive does not start.
    fn servers() -> Vec<Server> {
        vec![
            record(
                "com.stripe/mcp",
                "Stripe: customers, products, payments.",
                json!({"remotes": [{"type": "streamable-http", "url": "https://mcp.stripe.com"}]}),
            ),
            record(
                "io.github.acme/stripe-reports",
                "Reports over Stripe data.",
                json!({"packages": [{
                    "registryType": "npm", "registryBaseUrl": "https://registry.npmjs.org",
                    "identifier": "@acme/stripe-reports", "version": "1.2.3",
                    "transport": {"type": "stdio"},
                    "environmentVariables": [{"name": "STRIPE_KEY", "description": "A restricted key.", "isRequired": true, "isSecret": true}],
                }]}),
            ),
            record(
                "io.github.acme/stripe-box",
                "Stripe in a container.",
                json!({"packages": [{
                    "registryType": "oci", "identifier": "ghcr.io/acme/stripe-box:1.2.3",
                    "transport": {"type": "stdio"},
                }]}),
            ),
        ]
    }

    /// Serves an index folder as a release would, and counts what was asked.
    fn shelf(dir: &std::path::Path) -> (Stub, Arc<Mutex<Vec<String>>>) {
        let asked = Arc::new(Mutex::new(Vec::new()));
        let (dir, log) = (dir.to_path_buf(), asked.clone());
        let stub = Stub::new(move |req: &Request| {
            log.lock().unwrap().push(req.path().to_string());
            match std::fs::read(dir.join(req.path().trim_start_matches('/'))) {
                Ok(bytes) => Response::new(200).body(bytes),
                Err(_) => Response::text(404, "no"),
            }
        });
        (stub, asked)
    }

    fn names(v: &serde_json::Map<String, Value>) -> Vec<String> {
        v["results"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e["name"].as_str().unwrap().to_string())
            .collect()
    }

    #[test]
    fn the_registry_is_searched_in_the_copy_on_this_machine() {
        let s = http::additions_store(false);
        let index = tempfile::tempdir().unwrap();
        let manifest = registry::write_index(index.path(), &servers(), BUILT).unwrap();
        let (stub, asked) = shelf(index.path());
        let call =
            |method: &str, path: &str| http::additions_request(http::handler(&s), method, path, "");

        // What copy is here is read from this machine's files: nobody is asked.
        s.set_setting(
            hive_store::HUMAN_AGENT,
            registry::SETTING,
            &format!("{}/{}", stub.url(), registry::MANIFEST_FILE),
        )
        .unwrap();
        let (code, v) = call("GET", "/api/v1/mcp-registry");
        assert_eq!(code, 200, "{v:?}");
        assert_eq!(
            Value::Object(v),
            json!({"off": false, "registry": registry::SOURCE, "copy": null})
        );
        // Too short to search for: refused before any copy is fetched.
        let (code, v) = call("GET", "/api/v1/mcp-registry?q=%20s%20");
        assert_eq!(code, 400, "{v:?}");
        assert_eq!(v["error"], "Search words too short");
        assert_eq!(v["why"], "q has 1 characters");
        assert_eq!(v["fix"], "Type 2 characters or more.");
        assert!(asked.lock().unwrap().is_empty(), "{asked:?}");

        // The first search fetches the copy: the manifest, then its data.
        let (code, v) = call("GET", "/api/v1/mcp-registry?q=%20Stripe%20%20");
        assert_eq!(code, 200, "{v:?}");
        assert_eq!(v["query"], "Stripe");
        assert_eq!(v["registry"], registry::SOURCE);
        assert_eq!(v["off"], false);
        assert_eq!(v["more"], false);
        assert_eq!(
            v["copy"],
            json!({"count": 3, "built_at": BUILT, "checked_at": s.now(), "stale": false, "note": ""})
        );
        // The publisher of that name first, what Hive cannot start last.
        assert_eq!(
            names(&v),
            [
                "com.stripe/mcp",
                "io.github.acme/stripe-reports",
                "io.github.acme/stripe-box"
            ]
        );
        let first = &v["results"][0];
        assert_eq!(first["publisher"], "stripe.com");
        // The same server as a ready-made tool of Hive's own list.
        assert_eq!(first["listed"], "stripe");
        assert_eq!(first["way"]["kind"], "remote");
        assert_eq!(first["way"]["url"], "https://mcp.stripe.com");
        let npm = &v["results"][1];
        assert_eq!(npm["listed"], "");
        assert_eq!(npm["way"]["kind"], "npm");
        assert_eq!(npm["way"]["command"], "npx");
        assert_eq!(
            npm["way"]["args"],
            json!(["-y", "@acme/stripe-reports@1.2.3"])
        );
        assert_eq!(npm["way"]["auth"], "env");
        assert_eq!(npm["way"]["auth_header"], "STRIPE_KEY");
        // Hive's own words go into the saved tool's note, never the entry's.
        assert_eq!(
            npm["note"],
            "From the MCP registry: io.github.acme/stripe-reports, published by github.com/acme."
        );
        let oci = &v["results"][2];
        assert_eq!(oci["way"], Value::Null);
        assert!(
            oci["unfit"].as_str().unwrap().contains("Docker"),
            "{}",
            oci["unfit"]
        );
        assert_eq!(
            *asked.lock().unwrap(),
            [
                format!("/{}", registry::MANIFEST_FILE),
                format!("/{}", manifest.file)
            ]
        );

        // A second search, every word of it matching, asks nobody.
        let (code, v) = call("GET", "/api/v1/mcp-registry?q=stripe+reports");
        assert_eq!(code, 200, "{v:?}");
        assert_eq!(names(&v), ["io.github.acme/stripe-reports"]);
        let (code, v) = call("GET", "/api/v1/mcp-registry?q=nothing-like-it");
        assert_eq!(code, 200, "{v:?}");
        assert_eq!(v["results"], json!([]));
        let (code, v) = call("GET", "/api/v1/mcp-registry");
        assert_eq!(code, 200, "{v:?}");
        assert_eq!(v["copy"]["count"], 3);
        assert_eq!(asked.lock().unwrap().len(), 2, "{asked:?}");

        // One entry again. A program is not asked how it signs in, nor is a
        // server Hive lists itself; neither needs the network.
        let (code, v) = call(
            "GET",
            "/api/v1/mcp-registry/entry?name=io.github.acme%2Fstripe-reports",
        );
        assert_eq!(code, 200, "{v:?}");
        assert_eq!(v["probe"], "");
        assert_eq!(v["entry"]["name"], "io.github.acme/stripe-reports");
        assert_eq!(v["entry"]["way"]["kind"], "npm");
        let add = v["entry"]["way"]["add"].as_str().unwrap();
        assert!(
            add.starts_with("hive mcp add --name stripe-reports --transport stdio --command npx"),
            "{add}"
        );
        let (code, v) = call("GET", "/api/v1/mcp-registry/entry?name=com.stripe%2Fmcp");
        assert_eq!(code, 200, "{v:?}");
        assert_eq!(
            (&v["probe"], &v["entry"]["listed"]),
            (&json!(""), &json!("stripe"))
        );
        for missing in ["io.github.acme%2Fnone", "", "..%2F..%2Fetc%2Fpasswd"] {
            let (code, v) = call("GET", &format!("/api/v1/mcp-registry/entry?name={missing}"));
            assert_eq!(code, 404, "{missing}: {v:?}");
            assert_eq!(v["fix"], "Search again and pick one of the results.");
        }
        assert_eq!(asked.lock().unwrap().len(), 2, "{asked:?}");

        // Reads only, and no other route under the name.
        let (code, v) = call("POST", "/api/v1/mcp-registry?q=stripe");
        assert_eq!(code, 405, "{v:?}");
        let (code, _) = call("GET", "/api/v1/mcp-registry/entry/com.stripe");
        assert_eq!(code, 404);
        let (code, _) = call("GET", "/api/v1/mcp-registry/refresh");
        assert_eq!(code, 404);

        // Switched off: the copy is still named, nothing is searched.
        s.set_setting(hive_store::HUMAN_AGENT, registry::SETTING, "off")
            .unwrap();
        let (code, v) = call("GET", "/api/v1/mcp-registry");
        assert_eq!(code, 200, "{v:?}");
        assert_eq!((&v["off"], &v["copy"]["count"]), (&json!(true), &json!(3)));
        let (code, v) = call("GET", "/api/v1/mcp-registry?q=stripe");
        assert_eq!(code, 200, "{v:?}");
        assert_eq!(
            Value::Object(v),
            json!({"query": "stripe", "registry": registry::SOURCE, "off": true, "copy": null, "results": [], "more": false})
        );
        let (code, v) = call("GET", "/api/v1/mcp-registry/entry?name=com.stripe%2Fmcp");
        assert_eq!(code, 400, "{v:?}");
        assert_eq!(v["error"], "The registry lookup is off");
        assert_eq!(
            v["fix"],
            "hive settings set mcp.registry on, or start blank."
        );
        assert_eq!(asked.lock().unwrap().len(), 2, "{asked:?}");
    }

    /// The console is built against a mock (web/hub/mock), and the mock's
    /// registry answers are not written by hand: `servers` in
    /// web/hub/mock/api/mcp-registry.json are real records of the registry
    /// as the index keeps them, and `entries` and `picked` are what this
    /// code says of them - with Hive's own list at hand, as in the hub. So
    /// the console cannot be drawn against an answer the hub never gives.
    /// `HIVE_MCP_REGISTRY_FIXTURE=write` writes the two anew.
    #[test]
    fn the_consoles_mock_answers_are_what_this_code_says_of_the_same_servers() {
        let path = hive_testutil::manifest_dir(env!("CARGO_MANIFEST_DIR"))
            .join("../../web/hub/mock/api/mcp-registry.json");
        let mut doc: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap())
            .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        hive_runner::toolkit::share_catalog();
        let catalog = registry::catalog();
        assert!(catalog.len() >= 50, "Hive's own list is at hand");
        let servers: Vec<Server> = serde_json::from_value(doc["servers"].clone()).unwrap();
        assert!(servers.len() >= 40, "{} servers", servers.len());
        let entries: Vec<Value> = servers
            .iter()
            .map(|s| serde_json::to_value(registry::entry_of(s, &catalog)).unwrap())
            .collect();
        // What a picked entry's server answered, for the ones that are asked.
        let mut picked = serde_json::Map::new();
        for (name, probe) in doc["probes"].as_object().unwrap() {
            let probe = probe.as_str().unwrap();
            let server = servers
                .iter()
                .find(|s| &s.name == name)
                .unwrap_or_else(|| panic!("probes names {name}, which is not among the servers"));
            assert!(
                registry::asks_its_server(&registry::entry_of(server, &catalog)),
                "{name} is not asked how it signs in (a program, one of Hive's own tools, or an entry that requires a secret)"
            );
            picked.insert(
                name.clone(),
                json!({"entry": registry::settled(server, &catalog, probe), "probe": probe}),
            );
        }
        let picked = Value::Object(picked);
        if std::env::var("HIVE_MCP_REGISTRY_FIXTURE").as_deref() == Ok("write") {
            doc["entries"] = Value::Array(entries);
            doc["picked"] = picked;
            let mut text = serde_json::to_string_pretty(&doc).unwrap();
            text.push('\n');
            std::fs::write(&path, text).unwrap();
            return;
        }
        let hint = "run this test with HIVE_MCP_REGISTRY_FIXTURE=write, then look at the console's own tests";
        for (said, real) in doc["entries"].as_array().unwrap().iter().zip(&entries) {
            assert_eq!(said, real, "{}: {hint}", real["name"]);
        }
        assert_eq!(
            doc["entries"].as_array().unwrap().len(),
            entries.len(),
            "{hint}"
        );
        assert_eq!(doc["picked"], picked, "{hint}");
    }

    #[test]
    fn a_machine_with_no_copy_and_no_way_to_one_says_so() {
        let s = http::additions_store(false);
        // A local address nothing listens on.
        let dead = {
            let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            format!("http://{}/mcp-index.json", l.local_addr().unwrap())
        };
        s.set_setting(hive_store::HUMAN_AGENT, registry::SETTING, &dead)
            .unwrap();
        for path in [
            "/api/v1/mcp-registry?q=stripe",
            "/api/v1/mcp-registry/entry?name=com.stripe%2Fmcp",
        ] {
            let (code, v) = http::additions_request(http::handler(&s), "GET", path, "");
            assert_eq!(code, 502, "{path}: {v:?}");
            assert_eq!(
                v["error"],
                "Hive's copy of the MCP registry could not be downloaded"
            );
            let why = v["why"].as_str().unwrap();
            assert!(
                why.ends_with(". There is no earlier copy on this computer."),
                "{why}"
            );
            assert_eq!(
                v["fix"],
                "Try again in a moment, or start blank and fill the tool in by hand."
            );
        }
        let (code, v) =
            http::additions_request(http::handler(&s), "GET", "/api/v1/mcp-registry", "");
        assert_eq!(code, 200, "{v:?}");
        assert_eq!(v["copy"], Value::Null);
    }
}
