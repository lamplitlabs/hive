//! A session's own task as the hub answers it. Every Code session of a
//! project has one row in `tasks` (`hive_store::session_tasks`): the Tasks
//! page lists it beside the tasks the owner gave the project's team. Its
//! JSON carries the session it is the work of, and its writes are the
//! session's - the hub refuses to amend, cancel, finish or answer it here
//! and says where to do it.
use crate::additions::{JsonMap, addition_row_string};
use crate::httpx::ResponseWriter;
use crate::server::{Handler, write_error};
use serde_json::{Value, json};
use std::collections::BTreeMap;

impl Handler {
    /// Adds `session` - the session a task is the work of, and that
    /// session's status now - to the rows whose origin is `session:<id>`.
    /// The console opens the session from it and words the card by its
    /// status (working, open, asked you).
    pub(crate) fn addition_task_sessions(&self, rows: &mut [JsonMap]) -> anyhow::Result<()> {
        let Some(store) = self.store.as_deref() else {
            return Ok(());
        };
        let ids: Vec<String> = rows
            .iter()
            .filter_map(|row| {
                hive_store::origin_session(&addition_row_string(row, "origin")).map(str::to_string)
            })
            .collect();
        if ids.is_empty() {
            return Ok(());
        }
        let marks = vec!["?"; ids.len()].join(",");
        let conn = store.conn()?;
        let mut stmt = conn.prepare(&format!(
            "SELECT id, status FROM conversations WHERE id IN ({marks})"
        ))?;
        let statuses: BTreeMap<String, String> = stmt
            .query_map(rusqlite::params_from_iter(ids.iter()), |r| {
                Ok((r.get(0)?, r.get(1)?))
            })?
            .collect::<rusqlite::Result<_>>()?;
        for row in rows.iter_mut() {
            let origin = addition_row_string(&*row, "origin");
            let Some(id) = hive_store::origin_session(&origin) else {
                continue;
            };
            // A session that was removed leaves its task behind: the id
            // stays, with no status to word it by.
            let status = statuses.get(id).cloned().unwrap_or_default();
            row.insert("session".to_string(), json!({"id": id, "status": status}));
        }
        Ok(())
    }
}

/// Refuses a write on a session's task and says where it is done instead;
/// true when it refused (the answer is written). `what` is the write as the
/// owner would name it ("amended", "cancelled", "finished").
pub(crate) fn refuse_session_task(
    w: &mut ResponseWriter,
    store: &hive_store::Store,
    id: &str,
    what: &str,
) -> bool {
    let Ok((task, _)) = hive_tasks::get(store, id) else {
        // No such task: the route's own answer says so.
        return false;
    };
    let Some(session) = hive_tasks::session_task(&task) else {
        return false;
    };
    write_error(
        w,
        409,
        format!("{id} is a session's work and is not {what} here"),
        "It follows its session: in progress while the session is open, done when the session is finished, cancelled when it is archived unfinished.".to_string(),
        format!("Open the session ({session}) and write, finish or archive it there."),
    );
    true
}

/// The word for the write a task route asks for, for the refusal above.
pub(crate) fn write_word(action: &str, payload: &JsonMap) -> &'static str {
    match action {
        "amend" => "amended",
        "cancel" => "cancelled",
        "status" => match payload.get("status").and_then(Value::as_str) {
            Some("done") => "finished",
            Some("cancelled") => "cancelled",
            _ => "moved",
        },
        _ => "changed",
    }
}

#[cfg(test)]
mod tests {
    use crate::test_helpers_http as http;
    use serde_json::Value;

    fn session(s: &hive_store::Store, id: &str, title: &str) -> String {
        s.chat_create(&hive_store::Conversation {
            id: id.into(),
            title: title.into(),
            project: "one".into(),
            status: "idle".into(),
            created_by: "human".into(),
            ..hive_store::Conversation::default()
        })
        .unwrap();
        s.chat_add_message(id, "user", "Find out why checkout flakes.", &Value::Null)
            .unwrap();
        s.chat_get(id).unwrap().unwrap().task_id
    }

    /// One request to a hub over this store; the answer as JSON.
    fn ask(s: &hive_store::Store, method: &str, path: &str, body: &str) -> (u16, Value) {
        let (status, body) = http::additions_request(http::handler(s), method, path, body);
        (status, Value::Object(body))
    }

    fn get(s: &hive_store::Store, path: &str) -> Value {
        let (status, body) = ask(s, "GET", path, "");
        assert_eq!(status, 200, "{path}: {body}");
        body
    }

    #[test]
    fn a_sessions_task_is_listed_with_its_session_and_opens_no_write() {
        let _serial = crate::test_helpers::serial();
        let s = http::additions_store(false);
        http::additions_project(&s, "one");
        let (status, filed) = ask(
            &s,
            "POST",
            "/api/v1/tasks",
            r#"{"project":"one","title":"Owner task","brief":"Build the thing","priority":3}"#,
        );
        assert!(status == 200 || status == 201, "{filed}");
        let owner_id = filed["task"]["id"].as_str().unwrap().to_string();
        let id = session(&s.store, "chat-1", "Fix the flaky checkout test");
        assert!(!id.is_empty(), "the session has a task");

        // The list names the origin of every task and the session of this one.
        let list = get(&s.store, "/api/v1/tasks?project=one");
        let tasks = list["tasks"].as_array().unwrap();
        assert_eq!(tasks.len(), 2, "{list}");
        let of = |want: &str| tasks.iter().find(|t| t["id"] == want).unwrap().clone();
        let mine = of(&id);
        assert_eq!(mine["origin"], "session:chat-1");
        assert_eq!(
            mine["session"],
            serde_json::json!({"id": "chat-1", "status": "idle"})
        );
        assert_eq!(mine["status"], "in_progress");
        assert_eq!(mine["title"], "Fix the flaky checkout test");
        assert_eq!(mine["brief"], "Find out why checkout flakes.");
        assert_eq!(
            (mine["lead"].as_str(), mine["job_id"].as_str()),
            (Some(""), Some(""))
        );
        assert_eq!(mine["jobs_total"], 0);
        let theirs = of(&owner_id);
        assert_eq!(theirs["origin"], "");
        assert!(theirs.get("session").is_none(), "{theirs}");
        assert_eq!(
            list["counts"]["in_progress"], 1,
            "it is counted with the tasks"
        );

        // The session asks: the task is in review, and says which session.
        s.store
            .chat_set_status("chat-1", "waiting", "a question waits")
            .unwrap();
        let one = get(&s.store, &format!("/api/v1/tasks/{id}"));
        assert_eq!(one["task"]["status"], "review");
        assert_eq!(one["task"]["session"]["status"], "waiting");

        // Nothing the board offers on a task moves it: each write is
        // refused with where to go, and the task stays as it was.
        for (path, body, what) in [
            (
                "amend",
                r#"{"title":"Another","brief":"Other words"}"#,
                "amended",
            ),
            ("cancel", r#"{"reason":"no longer needed"}"#, "cancelled"),
            ("status", r#"{"status":"done"}"#, "finished"),
            (
                "status",
                r#"{"status":"in_progress","words":"go on"}"#,
                "moved",
            ),
        ] {
            let (status, said) = ask(&s, "POST", &format!("/api/v1/tasks/{id}/{path}"), body);
            assert_eq!(status, 409, "{path}: {said}");
            assert_eq!(
                said["error"],
                format!("{id} is a session's work and is not {what} here"),
                "{said}"
            );
            assert!(said["fix"].as_str().unwrap().contains("chat-1"), "{said}");
        }
        let (status, said) = ask(
            &s,
            "POST",
            "/api/v1/messages",
            &format!(r#"{{"project":"one","task_id":"{id}","body":"and the header"}}"#),
        );
        assert_eq!(status, 400, "{said}");
        assert!(
            said["error"]
                .as_str()
                .unwrap()
                .contains("is the work of session chat-1"),
            "{said}"
        );
        let one = get(&s.store, &format!("/api/v1/tasks/{id}"));
        assert_eq!(one["task"]["status"], "review");
        assert_eq!(one["task"]["title"], "Fix the flaky checkout test");
        assert_eq!(one["messages"].as_array().unwrap().len(), 0);
        // The owner's own task still takes every write.
        let (status, _) = ask(
            &s,
            "POST",
            &format!("/api/v1/tasks/{owner_id}/cancel"),
            r#"{"reason":"no longer needed"}"#,
        );
        assert!(status == 200 || status == 201);

        // Finished in the session: done here, and counted as done.
        s.store
            .chat_set_status("chat-1", "closed", "finished")
            .unwrap();
        let done = get(&s.store, "/api/v1/tasks?project=one&status=done");
        assert_eq!(done["tasks"][0]["id"], id.as_str());
        assert_eq!(done["tasks"][0]["session"]["status"], "closed");
    }

    #[test]
    fn the_sessions_list_names_the_task_and_does_not_list_it_as_a_group() {
        let _serial = crate::test_helpers::serial();
        let s = http::additions_store(false);
        http::additions_project(&s, "one");
        let (status, filed) = ask(
            &s,
            "POST",
            "/api/v1/tasks",
            r#"{"project":"one","title":"Owner task","brief":"Build the thing","priority":3}"#,
        );
        assert!(status == 200 || status == 201, "{filed}");
        let owner_id = filed["task"]["id"].as_str().unwrap().to_string();
        let id = session(&s.store, "chat-1", "Fix the flaky checkout test");
        let ids = |groups: Vec<Value>| -> Vec<String> {
            groups
                .iter()
                .map(|g| g["id"].as_str().unwrap().to_string())
                .collect()
        };
        // The Sessions page groups conversations under the team's tasks;
        // the session's own task would list the session a second time.
        let open = ids(crate::chat_tasks::task_groups(&s.store, false).unwrap());
        assert_eq!(open, std::slice::from_ref(&owner_id));
        assert_eq!(
            ids(crate::chat_tasks::task_groups(&s.store, true).unwrap()),
            [owner_id]
        );
        s.store
            .chat_set_status("chat-1", "closed", "finished")
            .unwrap();
        assert!(
            crate::chat_tasks::finished_task_groups(&s.store, "", "")
                .unwrap()
                .is_empty(),
            "nor among the finished ones"
        );
        // The session's row names its task.
        let row = s.store.chat_get("chat-1").unwrap().unwrap();
        assert_eq!(serde_json::to_value(&row).unwrap()["task_id"], id.as_str());
    }
}
