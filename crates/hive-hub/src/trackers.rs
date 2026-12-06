//! `/api/v1/trackers`: the issue trackers whose open issues become tasks.
//! The console's Connections page works through these routes; they call the
//! same functions `hive tracker` does.

use crate::additions::{
    ADDITION_WRITES, JsonMap, addition_failure, addition_method, addition_not_found,
    addition_string,
};
use crate::cred::{cred_resolver, go_value};
use crate::httpx::{Request, ResponseWriter};
use crate::server::{Handler, write_error, write_json};
use hive_store::{
    TRACKER_EVERY_DEFAULT, TRACKER_EVERY_RANGE, TRACKER_KINDS, TRACKER_MAX_OPEN_DEFAULT,
    TRACKER_MAX_OPEN_RANGE, TRACKER_PRIORITY_DEFAULT, TrackerPatch,
};
use serde_json::{Value, json};

/// How many of a tracker's issues its page shows.
const LINKS_SHOWN: usize = 50;

impl Handler {
    pub(crate) fn addition_trackers(
        &self,
        w: &mut ResponseWriter,
        r: &Request,
        parts: Vec<String>,
    ) {
        if parts.len() > 3 {
            addition_not_found(w);
            return;
        }
        if !self.addition_available(w, r, vec!["trackers".to_string()]) {
            return;
        }
        match parts.as_slice() {
            [_] => {
                if !addition_method(w, r, vec!["GET".to_string(), "POST".to_string()]) {
                    return;
                }
                if r.method == "POST" {
                    self.tracker_add(w, r);
                } else {
                    self.tracker_list(w, r);
                }
            }
            [_, sub] if sub == "options" => {
                if addition_method(w, r, vec!["GET".to_string()]) {
                    write_json(w, 200, tracker_options());
                }
            }
            [_, sub] if sub == "try" => {
                if addition_method(w, r, vec!["POST".to_string()]) {
                    self.tracker_try(w, r);
                }
            }
            [_, id] => {
                if !addition_method(
                    w,
                    r,
                    vec!["GET".to_string(), "PATCH".to_string(), "DELETE".to_string()],
                ) {
                    return;
                }
                match r.method.as_str() {
                    "PATCH" => self.tracker_update(w, r, id),
                    "DELETE" => self.tracker_remove(w, r, id),
                    _ => self.tracker_show(w, id),
                }
            }
            [_, id, action] if action == "status" => {
                if addition_method(w, r, vec!["POST".to_string()]) {
                    self.tracker_status(w, r, id);
                }
            }
            [_, id, action] if action == "test" => {
                if addition_method(w, r, vec!["POST".to_string()]) {
                    self.tracker_test(w, r, id);
                }
            }
            [_, id, action] if action == "sync" => {
                if addition_method(w, r, vec!["POST".to_string()]) {
                    self.tracker_sync(w, r, id);
                }
            }
            _ => addition_not_found(w),
        }
    }

    fn tracker_list(&self, w: &mut ResponseWriter, r: &Request) {
        let Some(store) = self.store.as_deref() else {
            return;
        };
        match store.trackers(&self.addition_project(r)) {
            Ok(list) => write_json(w, 200, json!({"trackers": go_value(&list)})),
            Err(e) => addition_failure(w, e),
        }
    }

    fn tracker_show(&self, w: &mut ResponseWriter, id: &str) {
        let Some(store) = self.store.as_deref() else {
            return;
        };
        let found = store
            .tracker_by_id(id)
            .and_then(|t| Ok((store.tracker_links(&t.id, LINKS_SHOWN)?, t)));
        match found {
            Ok((links, t)) => write_json(
                w,
                200,
                json!({"tracker": go_value(&t), "links": go_value(&links)}),
            ),
            Err(e) => addition_failure(w, e),
        }
    }

    fn tracker_add(&self, w: &mut ResponseWriter, r: &Request) {
        let (payload, ok) = crate::server::read_payload(w, r);
        if !ok {
            return;
        }
        let Some(mut patch) = patch_of(w, &payload) else {
            return;
        };
        let _lock = ADDITION_WRITES.lock().unwrap_or_else(|e| e.into_inner());
        let Some(store) = self.store.as_deref() else {
            return;
        };
        if patch.project.as_deref().unwrap_or_default().is_empty() && !self.project.is_empty() {
            patch.project = Some(self.project.clone());
        }
        match store.add_tracker(hive_store::HUMAN_AGENT, &patch) {
            Ok(t) => write_json(w, 201, json!({"tracker": go_value(&t)})),
            Err(e) => addition_failure(w, e),
        }
    }

    fn tracker_update(&self, w: &mut ResponseWriter, r: &Request, id: &str) {
        let (payload, ok) = crate::server::read_payload(w, r);
        if !ok {
            return;
        }
        let Some(patch) = patch_of(w, &payload) else {
            return;
        };
        if patch == TrackerPatch::default() {
            write_error(
                w,
                400,
                "Nothing to update".to_string(),
                "The request names no field to change.".to_string(),
                "Send the fields to change.".to_string(),
            );
            return;
        }
        let _lock = ADDITION_WRITES.lock().unwrap_or_else(|e| e.into_inner());
        let Some(store) = self.store.as_deref() else {
            return;
        };
        match store.update_tracker(hive_store::HUMAN_AGENT, id, &patch) {
            Ok(t) => write_json(w, 200, json!({"tracker": go_value(&t)})),
            Err(e) => addition_failure(w, e),
        }
    }

    fn tracker_status(&self, w: &mut ResponseWriter, r: &Request, id: &str) {
        let (payload, ok) = crate::server::read_payload(w, r);
        if !ok {
            return;
        }
        let (status, ok) = addition_string(w, &payload, "status", true);
        if !ok {
            return;
        }
        let _lock = ADDITION_WRITES.lock().unwrap_or_else(|e| e.into_inner());
        let Some(store) = self.store.as_deref() else {
            return;
        };
        match store.set_tracker_status(hive_store::HUMAN_AGENT, id, &status) {
            Ok(t) => write_json(w, 200, json!({"tracker": go_value(&t)})),
            Err(e) => addition_failure(w, e),
        }
    }

    fn tracker_remove(&self, w: &mut ResponseWriter, r: &Request, id: &str) {
        if !crate::server::same_origin_write(w, r) {
            return;
        }
        let _lock = ADDITION_WRITES.lock().unwrap_or_else(|e| e.into_inner());
        let Some(store) = self.store.as_deref() else {
            return;
        };
        match store.remove_tracker(hive_store::HUMAN_AGENT, id) {
            Ok((t, kept)) => write_json(w, 200, json!({"removed": t.id, "tasks_kept": kept})),
            Err(e) => addition_failure(w, e),
        }
    }

    /// Signs in and shows the first matching issues of a tracker that is not
    /// saved: nothing is written and nothing is filed. With `id` in the body
    /// the fields sit on top of that saved tracker (the Edit form's try).
    fn tracker_try(&self, w: &mut ResponseWriter, r: &Request) {
        let (payload, ok) = crate::server::read_payload(w, r);
        if !ok {
            return;
        }
        let Some(mut patch) = patch_of(w, &payload) else {
            return;
        };
        let Some(store) = self.store.as_deref() else {
            return;
        };
        let base = match payload.get("id").and_then(Value::as_str) {
            Some(id) if !id.trim().is_empty() => match store.tracker_by_id(id) {
                Ok(t) => Some(t),
                Err(e) => {
                    addition_failure(w, e);
                    return;
                }
            },
            _ => None,
        };
        // A try needs no name yet: the owner may try before naming it.
        if base.is_none() && patch.name.as_deref().unwrap_or_default().trim().is_empty() {
            patch.name = Some("try".to_string());
        }
        if patch.project.as_deref().unwrap_or_default().is_empty()
            && base.is_none()
            && !self.project.is_empty()
        {
            patch.project = Some(self.project.clone());
        }
        let draft = match store.tracker_draft(base.as_ref(), &patch) {
            Ok(t) => t,
            Err(e) => {
                addition_failure(w, e);
                return;
            }
        };
        let tried = hive_trackers::try_tracker(&draft, &cred_resolver(&store.home));
        write_json(w, 200, go_value(&tried));
    }

    /// The saved tracker's sign-in and filter, checked; files nothing.
    fn tracker_test(&self, w: &mut ResponseWriter, r: &Request, id: &str) {
        let (_, ok) = crate::server::read_payload(w, r);
        if !ok {
            return;
        }
        let Some(store) = self.store.as_deref() else {
            return;
        };
        let t = match store.tracker_by_id(id) {
            Ok(t) => t,
            Err(e) => {
                addition_failure(w, e);
                return;
            }
        };
        let tried = hive_trackers::try_tracker(&t, &cred_resolver(&store.home));
        if let Err(e) =
            store.record_tracker_check(hive_store::HUMAN_AGENT, &t.id, tried.ok, &tried.note)
        {
            addition_failure(w, e);
            return;
        }
        let mut out = go_value(&tried);
        out["tracker"] = go_value(&t);
        write_json(w, 200, out);
    }

    /// One read now: files, updates and cancels tasks as the daemon would.
    fn tracker_sync(&self, w: &mut ResponseWriter, r: &Request, id: &str) {
        let (_, ok) = crate::server::read_payload(w, r);
        if !ok {
            return;
        }
        let Some(store) = self.store.as_deref() else {
            return;
        };
        let t = match store.tracker_by_id(id) {
            Ok(t) => t,
            Err(e) => {
                addition_failure(w, e);
                return;
            }
        };
        match hive_trackers::sync_tracker(
            store,
            hive_store::HUMAN_AGENT,
            &t,
            &cred_resolver(&store.home),
            true,
        ) {
            Ok(done) => write_json(w, 200, go_value(&done)),
            Err(e) => match e.downcast_ref::<hive_cli::Error>() {
                // Another read of it is running right now.
                Some(busy) => write_error(
                    w,
                    409,
                    busy.what.clone(),
                    busy.why.clone(),
                    busy.fix.clone(),
                ),
                None => addition_failure(w, e),
            },
        }
    }

    /// Adds `external` - the issue a task was imported from - to the task
    /// rows that have one.
    pub(crate) fn addition_task_externals(&self, tasks: &mut [JsonMap]) -> anyhow::Result<()> {
        let Some(store) = self.store.as_deref() else {
            return Ok(());
        };
        let ids = tasks
            .iter()
            .filter_map(|t| t.get("id").and_then(Value::as_str).map(str::to_string))
            .collect::<Vec<_>>();
        if ids.is_empty() {
            return Ok(());
        }
        let found = store.task_externals(&ids)?;
        if found.is_empty() {
            return Ok(());
        }
        for task in tasks {
            let Some(id) = task.get("id").and_then(Value::as_str) else {
                continue;
            };
            if let Some(ext) = found.get(id) {
                task.insert("external".to_string(), go_value(ext));
            }
        }
        Ok(())
    }
}

/// What the console's form is drawn from: every kind with its fields and
/// sign-ins, the defaults and the limits.
fn tracker_options() -> Value {
    json!({
        "kinds": go_value(&TRACKER_KINDS),
        "defaults": {
            "every_minutes": TRACKER_EVERY_DEFAULT,
            "max_open": TRACKER_MAX_OPEN_DEFAULT,
            "priority": TRACKER_PRIORITY_DEFAULT,
        },
        "limits": {
            "every_minutes": [TRACKER_EVERY_RANGE.0, TRACKER_EVERY_RANGE.1],
            "max_open": [TRACKER_MAX_OPEN_RANGE.0, TRACKER_MAX_OPEN_RANGE.1],
        },
    })
}

/// The fields a body names. A field that is absent changes nothing; one of
/// the wrong type is refused.
fn patch_of(w: &mut ResponseWriter, payload: &JsonMap) -> Option<TrackerPatch> {
    let mut patch = TrackerPatch::default();
    for (key, slot) in [
        ("name", &mut patch.name),
        ("kind", &mut patch.kind),
        ("project", &mut patch.project),
        ("url", &mut patch.url),
        ("scope", &mut patch.scope),
        ("filter", &mut patch.filter),
        ("auth", &mut patch.auth),
        ("auth_user", &mut patch.auth_user),
        ("secret_ref", &mut patch.secret_ref),
    ] {
        if !payload.contains_key(key) {
            continue;
        }
        let (value, ok) = addition_string(w, payload, key, false);
        if !ok {
            return None;
        }
        *slot = Some(value);
    }
    for (key, slot) in [
        ("every_minutes", &mut patch.every_minutes),
        ("max_open", &mut patch.max_open),
        ("priority", &mut patch.priority),
    ] {
        match payload.get(key) {
            None | Some(Value::Null) => {}
            Some(v) => match v.as_i64() {
                Some(n) => *slot = Some(n),
                None => {
                    write_error(
                        w,
                        400,
                        format!("Invalid {key}"),
                        "It is a whole number.".to_string(),
                        "Send a number without quotes.".to_string(),
                    );
                    return None;
                }
            },
        }
    }
    Some(patch)
}

#[cfg(test)]
#[path = "trackers_tests.rs"]
mod tests;
