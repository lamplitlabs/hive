//! Local artifacts. Keep a small summary next to the private draft so listing
//! never has to read or decode every app and its HTML. No draft goes on the bus.
use crate::Store;
use anyhow::Result;
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const APP_SOURCE_BYTES: usize = 100_000_000;

pub(crate) const ARTIFACTS_DDL: &[&str] = &["CREATE TABLE IF NOT EXISTS artifacts (
    position INTEGER PRIMARY KEY,
    id TEXT NOT NULL UNIQUE DEFAULT (lower(hex(randomblob(16)))),
    revision INTEGER NOT NULL CHECK(revision > 0),
    updated_at TEXT NOT NULL,
    title TEXT NOT NULL,
    kind TEXT NOT NULL CHECK(kind IN ('tracker', 'checklist', 'app')),
    total INTEGER NOT NULL,
    count INTEGER NOT NULL,
    draft TEXT NOT NULL
)"];

#[derive(Debug, thiserror::Error)]
#[error("This artifact was changed or deleted. Reload before saving again.")]
pub struct Conflict;

#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct Invalid(&'static str);

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Item {
    pub title: String,
    #[serde(default)]
    pub detail: String,
    #[serde(default)]
    pub url: String,
    #[serde(default = "new_status")]
    pub status: String,
    #[serde(default)]
    pub done: bool,
}

fn new_status() -> String {
    "new".into()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Draft {
    pub title: String,
    pub kind: String,
    #[serde(default)]
    pub items: Vec<Item>,
    #[serde(default)]
    pub html: String,
    // Omission in an older editor means keep the current files, not delete them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub files: Option<BTreeMap<String, String>>,
}

#[derive(Debug, Serialize)]
pub struct Artifact {
    pub id: String,
    pub revision: i64,
    pub updated_at: String,
    pub title: String,
    pub kind: String,
    pub items: Vec<Item>,
    pub html: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub files: Option<BTreeMap<String, String>>,
}

#[derive(Debug, Serialize)]
pub struct Summary {
    pub id: String,
    pub revision: i64,
    pub updated_at: String,
    pub title: String,
    pub kind: String,
    pub total: i64,
    pub count: i64,
}

fn web_url(url: &str) -> bool {
    let Some((scheme, rest)) = url.split_once("://") else {
        return false;
    };
    let server = rest.split(['/', '?', '#']).next().unwrap_or_default();
    (scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("http"))
        && !server.is_empty()
        && !server.starts_with(':')
        && !server.contains('@')
        && !url.contains('\\')
        && !url.chars().any(|c| c.is_whitespace() || c.is_control())
}

// Count an image without allocating a second (decoded) copy.
fn source_bytes(content: &str) -> Result<usize> {
    let Some(image) = content.strip_prefix("data:image/") else {
        return Ok(content.len());
    };
    let invalid = || Invalid("Use a base64 data URL for an image.");
    let (mime, data) = image.split_once(";base64,").ok_or_else(invalid)?;
    let unpadded = data.trim_end_matches('=');
    let padding = data.len() - unpadded.len();
    if mime.is_empty()
        || mime.len() > 64
        || !mime
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".+-".contains(&b))
        || !data.len().is_multiple_of(4)
        || padding > 2
        || !unpadded
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"+/".contains(&b))
    {
        return Err(invalid().into());
    }
    Ok(data.len() / 4 * 3 - padding)
}

fn validate_files(files: &BTreeMap<String, String>, mut bytes: usize) -> Result<()> {
    if files.len() > 499 {
        return Err(Invalid("Keep the app to 500 files including index.html.").into());
    }
    for (path, content) in files {
        if path.len() > 1024
            || path.eq_ignore_ascii_case("index.html")
            || path.contains(['\\', ':', '%', '?', '#'])
            || path.chars().any(char::is_control)
            || path.split('/').any(|s| matches!(s, "" | "." | ".."))
        {
            return Err(Invalid("Use relative paths, with index.html in the HTML field.").into());
        }
        bytes += source_bytes(content)?;
    }
    if bytes > APP_SOURCE_BYTES {
        return Err(Invalid("Keep the app to 100 MB.").into());
    }
    Ok(())
}

impl Draft {
    fn prepare(&mut self) -> Result<(String, i64)> {
        if self.title.trim().is_empty() || self.title.chars().count() > 160 {
            return Err(Invalid("Give the artifact a title of 1 to 160 characters.").into());
        }
        self.title = self.title.trim().to_owned();
        match self.kind.as_str() {
            "app" => {
                if self.html.trim().is_empty() || !self.items.is_empty() {
                    return Err(Invalid("An app needs HTML and no items.").into());
                }
                if let Some(files) = &self.files {
                    validate_files(files, self.html.len())?;
                } else if self.html.len() > 400_000 {
                    return Err(Invalid("Keep HTML to 400000 bytes.").into());
                }
            }
            "tracker" | "checklist" => {
                if self.files.is_some() || !self.html.is_empty() || self.items.len() > 500 {
                    return Err(Invalid("A list takes up to 500 items and no HTML.").into());
                }
            }
            _ => return Err(Invalid("Choose a tracker, checklist or app.").into()),
        }
        let mut count = 0;
        for item in &mut self.items {
            if item.title.trim().is_empty() || item.title.chars().count() > 200 {
                return Err(Invalid("Give each item a title of 1 to 200 characters.").into());
            }
            item.title = item.title.trim().to_owned();
            if item.detail.chars().count() > 500 {
                return Err(Invalid("Keep item details to 500 characters.").into());
            }
            if item.url.chars().count() > 2048 || (!item.url.is_empty() && !web_url(&item.url)) {
                return Err(Invalid("Use an HTTP or HTTPS link of up to 2048 characters.").into());
            }
            if !matches!(
                item.status.as_str(),
                "new" | "applied" | "interview" | "offer" | "closed"
            ) {
                return Err(Invalid("Choose new, applied, interview, offer or closed.").into());
            }
            if (self.kind == "checklist" && item.done)
                || (self.kind == "tracker" && item.status == "new")
            {
                count += 1;
            }
        }
        let body = serde_json::to_string(self)?;
        if self.files.is_none() && body.len() > 500 * 1024 {
            return Err(Invalid("Keep the artifact to 500 KiB.").into());
        }
        Ok((body, count))
    }

    fn artifact(self, id: String, revision: i64, updated_at: String) -> Artifact {
        Artifact {
            id,
            revision,
            updated_at,
            title: self.title,
            kind: self.kind,
            items: self.items,
            html: self.html,
            files: self.files,
        }
    }
}

impl Store {
    pub fn artifact_create(&self, mut draft: Draft) -> Result<Artifact> {
        let (body, count) = draft.prepare()?;
        let now = self.now();
        let id = self.conn()?.query_row(
            "INSERT INTO artifacts (revision, updated_at, title, kind, total, count, draft)
             VALUES (1, ?, ?, ?, ?, ?, ?) RETURNING id",
            params![
                now,
                draft.title,
                draft.kind,
                draft.items.len() as i64,
                count,
                body
            ],
            |r| r.get(0),
        )?;
        Ok(draft.artifact(id, 1, now))
    }

    pub fn artifact_update(&self, id: &str, revision: i64, mut draft: Draft) -> Result<Artifact> {
        if draft.kind == "app" && draft.files.is_none() {
            draft.files = self
                .artifact_get(id)?
                .filter(|a| a.revision == revision)
                .ok_or(Conflict)?
                .files;
        }
        let (body, count) = draft.prepare()?;
        let tx = self.begin()?;
        let kind: String = tx
            .query_row(
                "SELECT kind FROM artifacts WHERE id = ? AND revision = ?",
                params![id, revision],
                |r| r.get(0),
            )
            .optional()?
            .ok_or(Conflict)?;
        if kind != draft.kind {
            return Err(Invalid("An artifact's kind cannot change.").into());
        }
        let now = self.now();
        // position breaks ties even when several edits share one store second.
        let next = tx.query_row(
            "UPDATE artifacts SET position = (SELECT max(position) + 1 FROM artifacts),
             revision = revision + 1, updated_at = ?, title = ?, total = ?, count = ?, draft = ?
             WHERE id = ? AND revision = ? RETURNING revision",
            params![
                now,
                draft.title,
                draft.items.len() as i64,
                count,
                body,
                id,
                revision
            ],
            |r| r.get(0),
        )?;
        tx.commit()?;
        Ok(draft.artifact(id.into(), next, now))
    }

    pub fn artifact_get(&self, id: &str) -> Result<Option<Artifact>> {
        let row = self
            .conn()?
            .query_row(
                "SELECT revision, updated_at, draft FROM artifacts WHERE id = ?",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get::<_, String>(2)?)),
            )
            .optional()?;
        let Some((revision, updated_at, body)) = row else {
            return Ok(None);
        };
        let draft: Draft = serde_json::from_str(&body)
            .map_err(|_| anyhow::anyhow!("Cannot read the saved artifact."))?;
        Ok(Some(draft.artifact(id.into(), revision, updated_at)))
    }

    pub fn artifact_list(&self) -> Result<Vec<Summary>> {
        let conn = self.conn()?;
        let mut stmt = conn.prepare(
            "SELECT id, revision, updated_at, title, kind, total, count FROM artifacts
             ORDER BY updated_at DESC, position DESC",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(Summary {
                id: r.get(0)?,
                revision: r.get(1)?,
                updated_at: r.get(2)?,
                title: r.get(3)?,
                kind: r.get(4)?,
                total: r.get(5)?,
                count: r.get(6)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn artifact_delete(&self, id: &str, revision: i64) -> Result<()> {
        if self.conn()?.execute(
            "DELETE FROM artifacts WHERE id = ? AND revision = ?",
            params![id, revision],
        )? == 0
        {
            return Err(Conflict.into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Options;
    use serde_json::{Value, from_value, json, to_value};

    fn open(home: &tempfile::TempDir) -> Result<Store> {
        let _guard = crate::test_helpers::serial();
        // See the worker guard in Store::open.
        unsafe { std::env::set_var("HIVE_JOB", "") };
        Store::open(Options {
            home: home.path().display().to_string(),
            create: true,
            now: "2026-12-17T12:00:00Z".into(),
            ..Options::default()
        })
    }

    fn tracker() -> Draft {
        from_value(json!({"kind":"tracker", "title":"Roles", "items":[
            {"title":"Developer"},
            {"title":"Writer", "url":"https://example.org/?id=1", "status":"applied"}
        ]}))
        .unwrap()
    }

    #[test]
    fn additive_upgrade_and_reopen_keep_flat_artifacts_and_only_list_summaries() -> Result<()> {
        let home = tempfile::tempdir()?;
        let old = open(&home)?;
        old.conn()?.execute("DROP TABLE artifacts", [])?;
        drop(old);
        let s = open(&home)?;
        let jobs = s.artifact_create(tracker())?;
        assert_eq!(
            to_value(&jobs)?,
            json!({
                "id": jobs.id, "revision": 1, "updated_at": s.now(), "title":"Roles", "kind":"tracker", "html":"",
                "items": [
                    {"title":"Developer", "url":"", "status":"new", "detail":"", "done":false},
                    {"title":"Writer", "url":"https://example.org/?id=1", "status":"applied", "detail":"", "done":false}
                ]
            })
        );
        let list = s.artifact_create(from_value(json!({"title":"Pack", "kind":"checklist"}))?)?;
        let app = s.artifact_create(from_value(
            json!({"title":"Clock", "kind":"app", "html":"<p>Private</p>"}),
        )?)?;
        drop(s);
        let s = open(&home)?;
        assert_eq!(to_value(s.artifact_get(&app.id)?)?, to_value(&app)?);
        assert_eq!(to_value(s.artifact_get(&jobs.id)?)?, to_value(&jobs)?);
        let rows = s.artifact_list()?;
        assert_eq!(
            to_value(&rows[0])?,
            json!({
                "id":app.id, "title":"Clock", "kind":"app", "revision":1, "updated_at":s.now(), "total":0, "count":0
            })
        );
        assert_eq!(rows[1].id, list.id);
        assert_eq!((rows[2].total, rows[2].count), (2, 1));
        let draft = from_value(
            json!({"title":"Trip", "kind":"checklist", "items":[{"title":"Bag", "done":true},{"title":"Shoes"}]}),
        )?;
        s.artifact_update(&list.id, 1, draft)?;
        let latest = s.artifact_list()?.remove(0);
        assert_eq!(latest.id, list.id);
        assert_eq!((latest.revision, latest.total, latest.count), (2, 2, 1));
        Ok(())
    }

    #[test]
    fn simultaneous_writers_cannot_overwrite_or_delete_the_winner() -> Result<()> {
        let home = tempfile::tempdir()?;
        let s = open(&home)?;
        let id = s.artifact_create(tracker())?.id;
        let mut changed = tracker();
        changed.kind = "checklist".into();
        assert!(
            s.artifact_update(&id, 1, changed)
                .unwrap_err()
                .is::<Invalid>()
        );
        let gate = std::sync::Barrier::new(2);
        let mut results = std::thread::scope(|scope| {
            let update = |title: &str| {
                let mut draft = tracker();
                draft.title = title.into();
                gate.wait();
                s.artifact_update(&id, 1, draft)
            };
            ["First", "Second"]
                .map(|title| scope.spawn(move || update(title)))
                .map(|thread| thread.join().unwrap())
        });
        results.sort_by_key(|r| r.is_err());
        let [winner, loser] = results;
        let saved = winner?;
        assert_eq!(saved.revision, 2);
        assert!(loser.unwrap_err().is::<Conflict>());
        assert!(s.artifact_delete(&id, 1).unwrap_err().is::<Conflict>());
        assert_eq!(to_value(s.artifact_get(&id)?)?, to_value(saved)?);
        s.artifact_delete(&id, 2)?;
        assert!(s.artifact_get(&id)?.is_none());
        assert!(s.artifact_list()?.is_empty());
        assert!(
            s.artifact_update(&id, 2, tracker())
                .unwrap_err()
                .is::<Conflict>()
        );
        assert_ne!(s.artifact_create(tracker())?.id, id);
        Ok(())
    }

    #[test]
    fn app_file_names_count_and_decoded_bytes_are_bounded() -> Result<()> {
        for path in [
            "",
            "index.html",
            "INDEX.HTML",
            "/a",
            "a/",
            "a/.",
            "a/../b",
            "x//y",
            "a\\b",
            "a:b",
            "x\n",
            "x%20",
            "x#",
            "x?",
        ] {
            let files = BTreeMap::from([(path.to_string(), String::new())]);
            assert!(validate_files(&files, 1).is_err(), "{path:?}");
        }
        let files = BTreeMap::from([
            ("img/p.png".into(), "data:image/png;base64,YQ==".into()),
            ("scripts/x.js".into(), "🟣".into()),
        ]);
        validate_files(&files, APP_SOURCE_BYTES - 5)?;
        assert!(validate_files(&files, APP_SOURCE_BYTES - 4).is_err());
        assert!(source_bytes("data:image/png;base64,%%%=").is_err());
        let mut many = (0..499).map(|n| (n.to_string(), String::new())).collect();
        validate_files(&many, 1)?;
        many.insert("last".into(), String::new());
        assert!(validate_files(&many, 1).is_err());
        Ok(())
    }

    #[test]
    fn rejects_malformed_drafts_and_items_without_echoing_the_body() -> Result<()> {
        for bad in [
            json!({"title":"T", "kind":"app", "id":"override"}),
            json!({"title":"T", "kind":"tracker", "items":[{"title":"I", "extra":1}]}),
            json!({"title":"T", "kind":"tracker", "items":[{"done":"yes"}]}),
        ] {
            assert!(from_value::<Draft>(bad).is_err());
        }
        let invalid = |bad: Value| {
            let error = from_value::<Draft>(bad).unwrap().prepare().unwrap_err();
            assert!(error.is::<Invalid>() && !error.to_string().contains("private"));
        };
        for bad in [
            json!({"title":"  ", "kind":"checklist"}),
            json!({"title":"X".repeat(161), "kind":"checklist"}),
            json!({"title":"T", "kind":"private"}),
            json!({"title":"T", "kind":"app", "html":" \n"}),
            json!({"title":"T", "kind":"app", "html":"é".repeat(200_001)}),
            json!({"title":"T", "kind":"app", "html":"A", "items":[{"title":"I"}]}),
            json!({"title":"T", "kind":"tracker", "html":"private"}),
            json!({"title":"T", "kind":"checklist", "items":vec![json!({"title":"I"});501]}),
            json!({"title":"T", "kind":"tracker", "items":vec![json!({"title":"I", "detail":"界".repeat(500)});500]}),
        ] {
            invalid(bad);
        }
        for item in [
            json!({"title":" "}),
            json!({"title":"T".repeat(201)}),
            json!({"title":"T", "detail":"X".repeat(501)}),
            json!({"title":"T", "status":"private"}),
            json!({"title":"T", "url":"javascript:private"}),
            json!({"title":"T", "url":"http:///private"}),
            json!({"title":"T", "url":"https://exam ple.org"}),
            json!({"title":"T", "url":format!("https://example.org/{}", "x".repeat(2048))}),
        ] {
            invalid(json!({"title":"private", "kind":"tracker", "items":[item]}));
        }
        let mut allowed = tracker();
        allowed.title = "界".repeat(160);
        allowed.items = vec![allowed.items[0].clone(); 500];
        assert_eq!(allowed.prepare()?.1, 500);
        Ok(())
    }
}
