//! The local library. Apps are data, never executable responses on the hub origin.
use crate::httpx::{Request, ResponseWriter};
use crate::server::{
    Handler, JSON_BODY_LIMIT, read_payload_up_to, write_error, write_json, write_json_etag,
};
use hive_store::artifacts::{APP_SOURCE_BYTES, Conflict, Draft, Invalid};

// A UTF-8 byte may become a six-byte JSON escape; allow space for names and metadata.
const APP_BODY_LIMIT: usize = APP_SOURCE_BYTES * 6 + 2 * 1024 * 1024;
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Update {
    revision: i64,
    draft: Draft,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Delete {
    revision: i64,
}

impl Handler {
    pub(crate) fn artifacts(&self, w: &mut ResponseWriter, r: &Request, parts: &[String]) {
        if !crate::folders::loopback_host(r) {
            write_error(
                w,
                403,
                "Artifacts are local".into(),
                "This library belongs to the local Hive.".into(),
                "Open Hive on this machine.".into(),
            );
            return;
        }
        let reports = parts[0] == "artifact-reports";
        let methods = match (reports, parts.len()) {
            (true, 1) => vec!["GET".into()],
            (false, 1) => vec!["GET".into(), "POST".into()],
            (false, 2) => vec!["GET".into(), "PATCH".into(), "DELETE".into()],
            _ => return crate::addition_not_found(w),
        };
        if !crate::addition_method(w, r, methods) {
            return;
        }
        if reports {
            return self.artifact_reports(w, r);
        }
        let Some(store) = &self.store else {
            return crate::addition_not_found(w);
        };
        let body = if r.method == "GET" {
            Value::Null
        } else {
            let limit = if r.method == "DELETE" {
                JSON_BODY_LIMIT
            } else {
                APP_BODY_LIMIT
            };
            let (body, ok) = read_payload_up_to(w, r, limit);
            if !ok {
                return;
            }
            Value::Object(body.into_iter().collect())
        };
        let id = parts.get(1);
        let result = (|| -> anyhow::Result<Option<Value>> {
            Ok(match (r.method.as_str(), id) {
                ("GET", None) => Some(json!({"artifacts":store.artifact_list()?})),
                ("GET", Some(id)) => store.artifact_get(id)?.map(|a| json!(a)),
                ("POST", None) => {
                    let draft: Draft = serde_json::from_value(body)?;
                    Some(json!(store.artifact_create(draft)?))
                }
                ("PATCH", Some(id)) => {
                    let update: Update = serde_json::from_value(body)?;
                    Some(json!(store.artifact_update(
                        id,
                        update.revision,
                        update.draft
                    )?))
                }
                ("DELETE", Some(id)) => {
                    let delete: Delete = serde_json::from_value(body)?;
                    store.artifact_delete(id, delete.revision)?;
                    Some(json!({"deleted":true}))
                }
                _ => None,
            })
        })();
        match result {
            Ok(Some(payload)) if r.method == "GET" => write_json_etag(w, r, payload),
            Ok(Some(payload)) => write_json(w, 200, payload),
            Ok(None) => write_error(
                w,
                404,
                "Artifact not found".into(),
                "It may have been deleted.".into(),
                "Choose another artifact.".into(),
            ),
            Err(e) if e.is::<Conflict>() => write_error(
                w,
                409,
                "This artifact has changed".into(),
                "Someone else edited or deleted it.".into(),
                "Review the latest version before saving again.".into(),
            ),
            Err(e) if e.is::<Invalid>() => write_error(
                w,
                400,
                e.to_string(),
                "The artifact was not saved.".into(),
                "Check the fields and try again.".into(),
            ),
            Err(e) if e.is::<serde_json::Error>() => write_error(
                w,
                400,
                "Invalid artifact".into(),
                "The submitted fields were not recognised.".into(),
                "Check the data and try again.".into(),
            ),
            Err(e) => crate::addition_failure(w, e.to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::test_helpers_http::{additions_store, handler, request};
    use serde_json::json;

    #[test]
    fn local_editors_share_one_revision() {
        let ts = additions_store(false);
        let call =
            |method, path: &str, body: &str| request(handler(&ts.store), method, path, body, &[]);
        let root = "/api/v1/artifact-library";
        let mut draft = json!({"kind":"app","title":"Demo","html":"<p>First</p>"});
        let files = json!({"src/data.txt":"x".repeat(super::JSON_BODY_LIMIT), "img/p.png":"data:image/png;base64,YQ=="});
        draft["files"] = files.clone();
        let (status, first, raw) = call("POST", root, &draft.to_string());
        assert_eq!(status, 200, "{raw}");
        let path = format!("{root}/{}", first["id"].as_str().unwrap());
        assert!(!call("GET", root, "").2.contains("<p>First"));
        assert_eq!(first["files"], files);
        draft.as_object_mut().unwrap().remove("files");
        draft["html"] = json!("<p>Second</p>");
        let revision = first["revision"].clone();
        let change = json!({"revision":revision,"draft":draft}).to_string();
        let (status, saved, raw) = call("PATCH", &path, &change);
        assert_eq!(status, 200, "{raw}");
        assert_eq!(saved["files"], files);
        assert_eq!(call("PATCH", &path, &change).0, 409);
        assert_eq!(
            call("DELETE", &path, &json!({"revision":revision}).to_string()).0,
            409
        );
        assert_eq!(call("GET", &path, "").1["html"], draft["html"]);
        assert_eq!(
            call(
                "DELETE",
                &path,
                &json!({"revision":saved["revision"]}).to_string()
            )
            .0,
            200
        );
        assert_eq!(call("GET", &path, "").0, 404);
        assert_eq!(call("POST", root, "{}").0, 400);
    }
}
