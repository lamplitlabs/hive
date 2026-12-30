use crate::records::{Frontmatter, apply_columns, input_error, text_value};
use anyhow::{Result, anyhow};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

pub const BUNDLE_JSON: &str = include_str!("../seed/bundle.json");
/// What the bundle shipped, version by version ([`ShippedLedger`]).
pub const LEDGER_JSON: &str = include_str!("../seed/shipped.json");
/// The kinds `hive seed export` bundles and `hive seed apply` seeds: the
/// framework's own records, and the agent-pack kinds (a role, an agent, a
/// brief, a kind) a pack ships through the same bundle.
pub const FRAMEWORK_KINDS: &[&str] = &[
    "instruction",
    "guide",
    "skill",
    "workflow",
    "prompt",
    "template",
    "architecture",
    "role",
    "agent",
    "brief",
    "kind",
];
/// The bundle's path inside the Hive checkout; the crate embeds it from
/// here, so `hive seed export` refreshes this file.
pub const BUNDLE_FILE: &str = "crates/hive-records/seed/bundle.json";
pub const BUNDLE_VERSION: i64 = 1;
/// The ledger's file name; it lies beside the bundle.
pub const LEDGER_NAME: &str = "shipped.json";
pub const LEDGER_VERSION: i64 = 1;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BundleRecord {
    pub id: String,
    pub kind: String,
    pub slug: String,
    pub frontmatter: Frontmatter,
    pub body: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Bundle {
    pub version: i64,
    pub records: Vec<BundleRecord>,
}

pub fn framework_bundle() -> Result<Bundle> {
    decode_bundle(BUNDLE_JSON.as_bytes())
}

pub fn decode_bundle(data: &[u8]) -> Result<Bundle> {
    let b: Bundle = serde_json::from_slice(data).map_err(|e| anyhow!("framework bundle: {e}"))?;
    if b.version != BUNDLE_VERSION {
        return Err(anyhow!(
            "framework bundle: version {}, this hive reads {}",
            b.version,
            BUNDLE_VERSION
        ));
    }
    for r in &b.records {
        if r.id.is_empty() || r.kind.is_empty() || r.slug.is_empty() {
            return Err(anyhow!("framework bundle: a record lacks id, kind or slug"));
        }
        if !framework_kind(&r.kind) {
            return Err(anyhow!(
                "framework bundle: {} has kind {:?}, not one of {}",
                r.id,
                r.kind,
                FRAMEWORK_KINDS.join(", ")
            ));
        }
    }
    Ok(b)
}

pub fn framework_kind(kind: &str) -> bool {
    FRAMEWORK_KINDS.contains(&kind)
}

pub fn seeded_from() -> String {
    let mut rev = hive_cli::revision();
    if rev.is_empty() {
        return "hive@dev".into();
    }
    if rev.len() > 12 {
        rev.truncate(12);
    }
    format!("hive@{rev}")
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct EnsureResult {
    pub written: Vec<String>,
    pub kept: i64,
    pub from: String,
    /// Records whose body or front matter was an earlier shipped one,
    /// revised to the bundle's ([`ShippedLedger`]).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub revised: Vec<String>,
}

/// Every body and every front matter the bundle shipped, by record id: the
/// hashes, oldest first, the current one last. A store that holds an earlier
/// one was not edited since, so it gets the bundle's current one as a new
/// revision; what was edited in the store matches no hash and is kept.
/// Without this a store keeps the first text it seeded, and a seed export
/// from it writes the old text back.
///
/// The file only grows: `hive seed export` appends to it, and no entry is
/// taken out, not even of a record the bundle no longer ships.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ShippedLedger {
    pub version: i64,
    pub records: BTreeMap<String, ShippedHashes>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ShippedHashes {
    pub body: Vec<String>,
    pub frontmatter: Vec<String>,
}

pub fn shipped_ledger() -> Result<ShippedLedger> {
    decode_ledger(LEDGER_JSON.as_bytes())
}

pub fn decode_ledger(data: &[u8]) -> Result<ShippedLedger> {
    let l: ShippedLedger =
        serde_json::from_slice(data).map_err(|e| anyhow!("shipped ledger: {e}"))?;
    if l.version != LEDGER_VERSION {
        return Err(anyhow!(
            "shipped ledger: version {}, this hive reads {}",
            l.version,
            LEDGER_VERSION
        ));
    }
    Ok(l)
}

pub fn encode_ledger(l: &ShippedLedger) -> Result<Vec<u8>> {
    let mut data = hive_store::gojson::to_vec_pretty_no_html(l)?;
    data.push(b'\n');
    Ok(data)
}

impl ShippedLedger {
    /// Appends what the bundle holds and the ledger does not hold last, and
    /// names each hash it appended (`WF-hive body 351fa2a69dfb2898`). A text
    /// that comes back after another is appended again, so the last entry is
    /// always the current one.
    pub fn append(&mut self, b: &Bundle) -> Result<Vec<String>> {
        let mut added = Vec::new();
        for r in &b.records {
            let entry = self.records.entry(r.id.clone()).or_default();
            for (part, list, hash) in [
                ("body", &mut entry.body, body_hash(&r.body)),
                (
                    "frontmatter",
                    &mut entry.frontmatter,
                    frontmatter_hash(&r.frontmatter)?,
                ),
            ] {
                if list.last() != Some(&hash) {
                    added.push(format!("{} {part} {hash}", r.id));
                    list.push(hash);
                }
            }
        }
        Ok(added)
    }
}

/// FNV-1a over the bytes, as 16 hex digits: stable across builds and
/// platforms, so a value shipped once can be named in the ledger.
fn shipped_hash(bytes: &[u8]) -> String {
    let hash = bytes.iter().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| {
        (h ^ u64::from(*b)).wrapping_mul(0x0000_0100_0000_01b3)
    });
    format!("{hash:016x}")
}

pub fn body_hash(body: &str) -> String {
    shipped_hash(body.as_bytes())
}

/// The hash of a front matter's canonical form: the JSON the store writes
/// (keys sorted), without the keys that say where a copy was seeded from.
pub fn frontmatter_hash(front: &Frontmatter) -> Result<String> {
    let front = shipped_frontmatter(front);
    Ok(shipped_hash(&hive_store::gojson::to_vec(&front)?))
}

/// A record's front matter as the bundle carries it: a seeded copy's origin
/// is the store's, not the record's.
fn shipped_frontmatter(front: &Frontmatter) -> Frontmatter {
    front
        .iter()
        .filter(|(k, _)| *k != "seeded_from" && *k != "seeded_by")
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect()
}

const REVISED_NOTE: &str =
    "revised from the framework bundle: the store held an earlier shipped version (ADR-038)";

pub fn ensure_framework(s: &hive_store::Store, actor: &str) -> Result<EnsureResult> {
    let mut result = EnsureResult {
        written: vec![],
        kept: 0,
        from: seeded_from(),
        revised: vec![],
    };
    let b = framework_bundle()?;
    let ledger = shipped_ledger()?;
    let actor = if actor.is_empty() {
        hive_store::HUMAN_AGENT
    } else {
        actor
    };
    let mut missing = Vec::new();
    let mut outdated = Vec::new();
    for r in b.records {
        match s.get_record(&r.id, 0) {
            Ok((_, rev)) => {
                if refreshed(&ledger, &r, rev.as_ref())?.is_some() {
                    outdated.push(r);
                } else {
                    result.kept += 1;
                }
            }
            Err(e) if e.downcast_ref::<hive_store::ErrNoRecord>().is_some() => missing.push(r),
            Err(e) => return Err(e),
        }
    }
    if missing.is_empty() && outdated.is_empty() {
        return Ok(result);
    }
    let _unlock = crate::lock::lock_writes(s)?;
    for r in outdated {
        // Read again under the lock: an edit in between keeps its text.
        let (mut rec, rev) = s.get_record(&r.id, 0)?;
        let Some((front, body)) = refreshed(&ledger, &r, rev.as_ref())? else {
            result.kept += 1;
            continue;
        };
        apply_columns(&mut rec, &front, &body).map_err(|e| anyhow!("{}: {e}", r.id))?;
        s.put_record(rec, front, &body, actor, REVISED_NOTE)?;
        result.kept += 1;
        result.revised.push(r.id);
    }
    if !result.revised.is_empty() {
        s.event(
            actor,
            "records.framework.revised",
            hive_store::COMMONS_SLUG,
            hive_store::Detail::json(
                serde_json::json!({"revised": result.revised, "from": result.from}),
            )?,
        )?;
    }
    for r in missing {
        match s.get_record(&r.id, 0) {
            Ok(_) => {
                result.kept += 1;
                continue;
            }
            Err(e) if e.downcast_ref::<hive_store::ErrNoRecord>().is_some() => {}
            Err(e) => return Err(e),
        }
        let mut rec = hive_store::Record {
            id: r.id.clone(),
            project: hive_store::COMMONS_SLUG.into(),
            kind: r.kind.clone(),
            slug: r.slug.clone(),
            origin: format!("seed:{}", result.from),
            ..hive_store::Record::default()
        };
        apply_columns(&mut rec, &r.frontmatter, &r.body).map_err(|e| anyhow!("{}: {e}", r.id))?;
        s.put_record(
            rec,
            r.frontmatter,
            &r.body,
            actor,
            "seeded from the framework bundle (ADR-038)",
        )?;
        result.written.push(r.id);
    }
    if !result.written.is_empty() {
        s.event(
            actor,
            "records.framework.seeded",
            hive_store::COMMONS_SLUG,
            hive_store::Detail::json(
                serde_json::json!({"written": result.written.len(), "from": result.from}),
            )?,
        )?;
    }
    Ok(result)
}

/// The front matter and body a store's copy of a bundle record should hold,
/// when that is not what it holds. Each part is judged by its own: one that
/// equals an earlier shipped value takes the bundle's, one that was edited
/// is kept (`hive record amend` writes the body alone, so a record can hold
/// the bundle's body and an old front matter).
fn refreshed(
    ledger: &ShippedLedger,
    r: &BundleRecord,
    current: Option<&hive_store::Revision>,
) -> Result<Option<(Frontmatter, String)>> {
    let (Some(current), Some(shipped)) = (current, ledger.records.get(&r.id)) else {
        return Ok(None);
    };
    let old_body = current.body != r.body && shipped.body.contains(&body_hash(&current.body));
    let front = frontmatter_hash(&current.frontmatter)?;
    let old_front =
        front != frontmatter_hash(&r.frontmatter)? && shipped.frontmatter.contains(&front);
    if !old_body && !old_front {
        return Ok(None);
    }
    Ok(Some((
        if old_front {
            r.frontmatter.clone()
        } else {
            current.frontmatter.clone()
        },
        if old_body {
            r.body.clone()
        } else {
            current.body.clone()
        },
    )))
}

pub fn secret_shaped(text: &str) -> String {
    let patterns = [
        r"\bgh[pousr]_[A-Za-z0-9]{20,}",
        r"\bgithub_pat_[A-Za-z0-9_]{20,}",
        r"\bsk-[A-Za-z0-9_-]{20,}",
        r"\bAKIA[0-9A-Z]{16}\b",
        r"\bxox[abprs]-[A-Za-z0-9-]{10,}",
        r"\bAIza[0-9A-Za-z_-]{35}",
        r"-----BEGIN [A-Z ]*PRIVATE KEY-----",
        r"\beyJ[A-Za-z0-9_-]{20,}\.[A-Za-z0-9_-]{20,}\.[A-Za-z0-9_-]{10,}",
    ];
    for pat in patterns {
        if let Some(m) = Regex::new(pat).unwrap().find(text) {
            let mut s = m.as_str().to_string();
            if s.len() > 12 {
                s.truncate(12);
                s.push('…');
            }
            return s;
        }
    }
    String::new()
}

pub fn retired_status(status: &str) -> bool {
    matches!(
        status.trim().to_ascii_lowercase().as_str(),
        "deprecated" | "retired" | "superseded"
    )
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct BundleSummary {
    pub path: String,
    /// The ledger of shipped versions beside the bundle, and how many
    /// hashes this export appended to it.
    pub ledger: String,
    pub ledger_added: usize,
    pub records: usize,
    pub added: Vec<String>,
    pub removed: Vec<String>,
    pub changed: Vec<String>,
    pub unchanged: usize,
    pub skipped: Vec<String>,
}

impl BundleSummary {
    pub fn same(&self) -> bool {
        self.added.is_empty() && self.removed.is_empty() && self.changed.is_empty()
    }
}

pub fn build_bundle(s: &hive_store::Store) -> Result<(Bundle, Vec<String>)> {
    let brain = s.brain()?.ok_or_else(|| {
        input_error(
            "Cannot build the seed bundle",
            "no active project is the brain; the framework's records are the brain's",
            "hive init PATH --brain, then hive seed export",
        )
    })?;
    let mut rows = s.list_records(hive_store::RecordFilter {
        project: brain.slug,
        ..hive_store::RecordFilter::default()
    })?;
    rows.extend(s.list_records(hive_store::RecordFilter {
        project: hive_store::COMMONS_SLUG.into(),
        ..hive_store::RecordFilter::default()
    })?);
    let mut b = Bundle {
        version: BUNDLE_VERSION,
        records: vec![],
    };
    let mut skipped = Vec::new();
    for row in rows {
        if !framework_kind(&row.kind) {
            continue;
        }
        if retired_status(&row.status) {
            skipped.push(format!("{} ({})", row.id, row.status));
            continue;
        }
        let (_, rev) = s.get_record(&row.id, 0)?;
        let rev = rev.expect("current revision exists");
        let front = shipped_frontmatter(&rev.frontmatter);
        let shape = secret_shaped(&rev.body);
        if !shape.is_empty() {
            return Err(input_error(
                &format!("Refusing to bundle {}", row.id),
                &format!("its body carries a secret-shaped value ({shape})"),
                &format!(
                    "remove the value with hive record amend {}, then hive seed export",
                    row.id
                ),
            ));
        }
        for (key, value) in &front {
            let shape = secret_shaped(&text_value(Some(value)));
            if !shape.is_empty() {
                return Err(input_error(
                    &format!("Refusing to bundle {}", row.id),
                    &format!("frontmatter {key} carries a secret-shaped value ({shape})"),
                    &format!(
                        "remove the value with hive record amend {}, then hive seed export",
                        row.id
                    ),
                ));
            }
        }
        b.records.push(BundleRecord {
            id: row.id,
            kind: row.kind,
            slug: row.slug,
            frontmatter: front,
            body: rev.body,
        });
    }
    sort_bundle(&mut b);
    Ok((b, skipped))
}

pub fn sort_bundle(b: &mut Bundle) {
    let order: BTreeMap<&str, usize> = FRAMEWORK_KINDS
        .iter()
        .enumerate()
        .map(|(i, k)| (*k, i))
        .collect();
    b.records.sort_by(|a, b| {
        order
            .get(a.kind.as_str())
            .cmp(&order.get(b.kind.as_str()))
            .then_with(|| a.id.cmp(&b.id))
    });
}

pub fn encode_bundle(b: &Bundle) -> Result<Vec<u8>> {
    let mut data = hive_store::gojson::to_vec_pretty_no_html(b)?;
    data.push(b'\n');
    Ok(data)
}

pub fn bundle_path(s: &hive_store::Store, out: &str) -> Result<PathBuf> {
    if !out.trim().is_empty() {
        return Ok(PathBuf::from(out));
    }
    let brain = s.brain()?;
    let Some(brain) = brain else {
        return Err(input_error(
            "Cannot place the seed bundle",
            "no brain checkout to write it into",
            "hive seed export --out PATH",
        ));
    };
    if brain.path.is_empty() {
        return Err(input_error(
            "Cannot place the seed bundle",
            "no brain checkout to write it into",
            "hive seed export --out PATH",
        ));
    }
    Ok(Path::new(&brain.path).join(BUNDLE_FILE))
}

pub fn export_bundle(s: &hive_store::Store, path: impl AsRef<Path>) -> Result<BundleSummary> {
    let path = path.as_ref();
    let ledger_path = path.with_file_name(LEDGER_NAME);
    let mut summary = BundleSummary {
        path: path.display().to_string(),
        ledger: ledger_path.display().to_string(),
        added: vec![],
        removed: vec![],
        changed: vec![],
        skipped: vec![],
        ..BundleSummary::default()
    };
    let (b, skipped) = build_bundle(s)?;
    summary.records = b.records.len();
    summary.skipped = skipped;
    let data = encode_bundle(&b)?;
    // Read before anything is written: a ledger that does not parse (a merge
    // left half done) stops the export, since writing it anew would lose
    // what shipped before.
    let mut ledger = match fs::read(&ledger_path) {
        Ok(old) => decode_ledger(&old).map_err(|e| anyhow!("{}: {e}", ledger_path.display()))?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => shipped_ledger()?,
        Err(e) => return Err(anyhow!("{}: {e}", ledger_path.display())),
    };
    summary.ledger_added = ledger.append(&b)?.len();
    match fs::read(path) {
        Ok(old) => match decode_bundle(&old) {
            Ok(prev) => diff_bundles(&prev, &b, &mut summary),
            Err(_) => summary.added.extend(b.records.iter().map(|r| r.id.clone())),
        },
        Err(_) => summary.added.extend(b.records.iter().map(|r| r.id.clone())),
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(&ledger_path, encode_ledger(&ledger)?)?;
    fs::write(path, data)?;
    Ok(summary)
}

pub fn diff_bundles(prev: &Bundle, next: &Bundle, summary: &mut BundleSummary) {
    let before: BTreeMap<_, _> = prev.records.iter().map(|r| (&r.id, r)).collect();
    let mut after = BTreeSet::new();
    for r in &next.records {
        after.insert(&r.id);
        match before.get(&r.id) {
            None => summary.added.push(r.id.clone()),
            Some(old) if same_bundle_record(old, r) => summary.unchanged += 1,
            Some(_) => summary.changed.push(r.id.clone()),
        }
    }
    for r in &prev.records {
        if !after.contains(&r.id) {
            summary.removed.push(r.id.clone());
        }
    }
    summary.removed.sort();
}

fn same_bundle_record(a: &BundleRecord, b: &BundleRecord) -> bool {
    a.kind == b.kind
        && a.slug == b.slug
        && a.body == b.body
        && hive_store::gojson::to_vec(&a.frontmatter).ok()
            == hive_store::gojson::to_vec(&b.frontmatter).ok()
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct BundleStatus {
    pub records: usize,
    pub present: usize,
    pub missing: Vec<String>,
    pub stale: Vec<String>,
    pub unshipped: Vec<String>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub brain: String,
}

pub fn framework_status(s: &hive_store::Store) -> Result<BundleStatus> {
    let mut status = BundleStatus {
        missing: vec![],
        stale: vec![],
        unshipped: vec![],
        ..BundleStatus::default()
    };
    let b = framework_bundle()?;
    status.records = b.records.len();
    let mut shipped = BTreeMap::new();
    for r in b.records {
        shipped.insert(r.id.clone(), r.clone());
        match s.get_record(&r.id, 0) {
            Ok(_) => status.present += 1,
            Err(e) if e.downcast_ref::<hive_store::ErrNoRecord>().is_some() => {
                status.missing.push(r.id)
            }
            Err(e) => return Err(e),
        }
    }
    let Some(brain) = s.brain()? else {
        return Ok(status);
    };
    status.brain = brain.slug;
    let (current, _) = build_bundle(s)?;
    for r in current.records {
        match shipped.get(&r.id) {
            None => status.unshipped.push(r.id),
            Some(old) if !same_bundle_record(old, &r) => status.stale.push(r.id),
            Some(_) => {}
        }
    }
    Ok(status)
}

pub use build_bundle as BuildBundle;
pub use bundle_path as BundlePath;
pub use encode_bundle as encodeBundle;
pub use ensure_framework as EnsureFramework;
pub use export_bundle as ExportBundle;
pub use framework_bundle as FrameworkBundle;
pub use framework_status as FrameworkStatus;

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    struct TestStore {
        _home: tempfile::TempDir,
        store: hive_store::Store,
    }
    impl std::ops::Deref for TestStore {
        type Target = hive_store::Store;
        fn deref(&self) -> &Self::Target {
            &self.store
        }
    }
    fn temp_store() -> TestStore {
        let home = tempfile::tempdir().unwrap();
        hive_testutil::neutralize_runner_environment();
        let store = hive_store::Store::open(hive_store::Options {
            home: home.path().display().to_string(),
            create: true,
            now: "2026-09-06T21:00:00Z".into(),
            ..hive_store::Options::default()
        })
        .unwrap();
        TestStore { _home: home, store }
    }

    fn add_project(s: &hive_store::Store, slug: &str, path: &std::path::Path, brain: bool) {
        s.conn()
            .unwrap()
            .execute(
                "INSERT INTO projects (slug,name,path,brain,added_at) VALUES (?,?,?,?,?)",
                rusqlite::params![slug, slug, path.display().to_string(), brain, s.now()],
            )
            .unwrap();
    }

    #[test]
    fn framework_bundle_carries_the_framework() {
        let _serial = crate::test_helpers::serial();
        let b = framework_bundle().unwrap();
        assert!(
            b.version == BUNDLE_VERSION && b.records.len() >= 60,
            "bundle version {} with {} records",
            b.version,
            b.records.len()
        );
        let mut kinds: BTreeMap<String, usize> = BTreeMap::new();
        let mut ids: BTreeMap<String, BundleRecord> = BTreeMap::new();
        for (i, r) in b.records.iter().enumerate() {
            *kinds.entry(r.kind.clone()).or_default() += 1;
            assert!(!ids.contains_key(&r.id), "{} occurs twice", r.id);
            ids.insert(r.id.clone(), r.clone());
            assert!(
                framework_kind(&r.kind) && !r.slug.is_empty() && !r.body.trim().is_empty(),
                "record {i} is not a framework record: {}",
                r.id
            );
            for key in ["seeded_from", "seeded_by"] {
                assert!(
                    !r.frontmatter.contains_key(key),
                    "{} carries {key}; the bundle is the source, not a copy",
                    r.id
                );
            }
            let shape = secret_shaped(&r.body);
            assert!(shape.is_empty(), "{} carries a {shape}", r.id);
            assert!(
                !retired_status(&crate::records::text_value(r.frontmatter.get("status"))),
                "{} is {:?} and still bundled",
                r.id,
                r.frontmatter.get("status")
            );
            assert!(
                !r.body.contains("/Users/") && !r.body.contains("/home/"),
                "{} names a home directory",
                r.id
            );
        }
        // The pack kinds (role, agent, brief, kind) ship empty until a pack
        // lands; the framework's own kinds are always there.
        for kind in [
            "instruction",
            "guide",
            "skill",
            "workflow",
            "prompt",
            "template",
            "architecture",
        ] {
            assert!(
                kinds.get(kind).copied().unwrap_or(0) > 0,
                "no {kind} record in the bundle"
            );
        }
        for id in [
            "INSTR-agents",
            "GUIDE-new-repo",
            "TPL-evolution-constitution",
            "TPL-evolution-evaluators",
            "TPL-adr",
            "TPL-plan",
            "WF-hive",
            "ARCH-overview",
        ] {
            assert!(ids.contains_key(id), "bundle lacks {id}");
        }
        let mut sorted = b.clone();
        sort_bundle(&mut sorted);
        for i in 0..b.records.len() {
            assert_eq!(
                b.records[i].id, sorted.records[i].id,
                "bundle is not in export order at {i}: {} vs {}",
                b.records[i].id, sorted.records[i].id
            );
        }
        // The file on disk is the bundle re-encoded: an export that changes nothing rewrites nothing.
        let encoded = encode_bundle(&b).unwrap();
        assert!(
            encoded == BUNDLE_JSON.as_bytes(),
            "seed/bundle.json is not in encodeBundle's form; run hive seed export"
        );
    }

    /// SKILL-hive-decision as the bundle shipped it from 64dd592b until
    /// 8d16a029 gave it the diagram and the owner's summary.
    const OLD_DECISION: &str = include_str!("testdata/skill-hive-decision-64dd592b.md");

    fn bundled(id: &str) -> BundleRecord {
        let b = framework_bundle().unwrap();
        b.records.into_iter().find(|r| r.id == id).unwrap()
    }

    /// Writes a revision of a seeded record, as an earlier build or an owner
    /// left it: columns and revision both.
    fn hold(s: &hive_store::Store, id: &str, front: &Frontmatter, body: &str) {
        let (mut rec, _) = s.get_record(id, 0).unwrap();
        apply_columns(&mut rec, front, body).unwrap();
        s.put_record(rec, front.clone(), body, "alice", "").unwrap();
    }

    fn held(s: &hive_store::Store, id: &str) -> (hive_store::Record, hive_store::Revision) {
        let (rec, rev) = s.get_record(id, 0).unwrap();
        (rec, rev.unwrap())
    }

    /// The ledger is what tells an unedited text from an edited one, so it
    /// must hold what the bundle ships. A hand edit of bundle.json fails here.
    #[test]
    fn the_ledger_holds_what_the_bundle_ships() {
        let b = framework_bundle().unwrap();
        let ledger = shipped_ledger().unwrap();
        let missing = ledger.clone().append(&b).unwrap();
        assert!(
            missing.is_empty(),
            "seed/bundle.json changed and seed/shipped.json does not hold it. \
             `hive seed export` appends by itself; after an edit by hand, append \
             each hash to the end of its list and take none out:\n{}",
            missing.join("\n")
        );
        assert!(
            encode_ledger(&ledger).unwrap() == LEDGER_JSON.as_bytes(),
            "seed/shipped.json is not in encode_ledger's form"
        );
        // Texts that shipped once stay in it.
        for (id, hash) in [
            ("WF-hive", "351fa2a69dfb2898"),
            ("WF-hive", "4f6fca26f0bbac62"),
            ("WF-hive", "75564032481c442c"),
            ("SKILL-hive-decision", &body_hash(OLD_DECISION)),
        ] {
            assert!(
                ledger.records[id].body.iter().any(|h| h == hash),
                "{id} {hash} was shipped and is not in the ledger"
            );
        }
    }

    #[test]
    fn a_changed_bundle_is_not_in_the_ledger_until_it_is_appended() {
        let mut b = framework_bundle().unwrap();
        let mut ledger = shipped_ledger().unwrap();
        let before = ledger.records["WF-hive"].clone();
        let r = b.records.iter_mut().find(|r| r.id == "WF-hive").unwrap();
        let first = r.clone();
        r.body.push_str("One more line.\n");
        r.frontmatter.insert("title".into(), json!("Another title"));
        let (body, front) = (
            body_hash(&r.body),
            frontmatter_hash(&r.frontmatter).unwrap(),
        );
        assert_eq!(
            ledger.append(&b).unwrap(),
            [
                format!("WF-hive body {body}"),
                format!("WF-hive frontmatter {front}")
            ]
        );
        assert!(ledger.append(&b).unwrap().is_empty(), "once");
        let after = &ledger.records["WF-hive"];
        assert_eq!(after.body[..before.body.len()], before.body);
        assert_eq!(after.body.last(), Some(&body));
        assert_eq!(after.frontmatter.last(), Some(&front));

        // Taken back: the old text is current again, so it is last again.
        *b.records.iter_mut().find(|r| r.id == "WF-hive").unwrap() = first;
        assert_eq!(ledger.append(&b).unwrap().len(), 2);
        assert_eq!(
            ledger.records["WF-hive"].body.last(),
            before.body.last(),
            "the last entry is the current text"
        );
    }

    /// A store that seeded a body before the bundle changed gets the new one
    /// as a revision, once; a body edited in the store is kept.
    #[test]
    fn ensure_framework_revises_an_earlier_shipped_body_and_keeps_an_edited_one() {
        let _serial = crate::test_helpers::serial();
        let id = "SKILL-hive-decision";
        let shipped = bundled(id);
        assert_ne!(shipped.body, OLD_DECISION);
        let s = temp_store();
        let total = ensure_framework(&s, "alice").unwrap().written.len();
        hold(&s, id, &shipped.frontmatter, OLD_DECISION);

        let result = ensure_framework(&s, "daemon").unwrap();
        assert_eq!(result.revised, [id]);
        assert!(result.written.is_empty());
        assert_eq!(result.kept as usize, total);
        let (rec, rev) = held(&s, id);
        assert_eq!(rev.body, shipped.body);
        assert_eq!(rev.author, "daemon");
        assert_eq!(rev.note, REVISED_NOTE);
        assert_eq!(rec.current_rev, 3);

        // Once: the store holds the bundle's text now.
        assert!(ensure_framework(&s, "daemon").unwrap().revised.is_empty());
        assert_eq!(s.revisions(id).unwrap().len(), 3);

        // An owner's edit is a text the bundle never shipped: kept.
        let mine = format!("{OLD_DECISION}\nMy own line.\n");
        hold(&s, id, &shipped.frontmatter, &mine);
        assert!(ensure_framework(&s, "daemon").unwrap().revised.is_empty());
        assert_eq!(held(&s, id).1.body, mine);
    }

    /// `hive record amend` writes the body alone, so a record can hold the
    /// bundle's body and the front matter of an earlier build.
    #[test]
    fn ensure_framework_revises_earlier_shipped_front_matter_and_keeps_edited_one() {
        let _serial = crate::test_helpers::serial();
        let id = "PROMPT-template-sync";
        let shipped = bundled(id);
        let mut old = shipped.frontmatter.clone();
        old.insert("title".into(), json!("PULSE Sync Entry Prompt"));
        let s = temp_store();
        ensure_framework(&s, "alice").unwrap();
        hold(&s, id, &old, &shipped.body);
        assert_eq!(held(&s, id).0.title, "PULSE Sync Entry Prompt");

        assert_eq!(ensure_framework(&s, "daemon").unwrap().revised, [id]);
        let (rec, rev) = held(&s, id);
        assert_eq!(rev.frontmatter, shipped.frontmatter);
        assert_eq!(rev.body, shipped.body);
        assert_eq!(rec.title, "Hive Sync Entry Prompt", "the column follows");
        assert!(ensure_framework(&s, "daemon").unwrap().revised.is_empty());
        assert_eq!(s.revisions(id).unwrap().len(), 3);

        // The stamp of a seeded copy is no edit.
        let mut stamped = old.clone();
        stamped.insert("seeded_from".into(), json!("hive@0123456789ab"));
        hold(&s, id, &stamped, &shipped.body);
        assert_eq!(ensure_framework(&s, "daemon").unwrap().revised, [id]);

        let mut mine = old.clone();
        mine.insert("title".into(), json!("My sync prompt"));
        hold(&s, id, &mine, &shipped.body);
        assert!(ensure_framework(&s, "daemon").unwrap().revised.is_empty());
        assert_eq!(held(&s, id).1.frontmatter, mine);
    }

    /// Body and front matter are judged each by its own.
    #[test]
    fn ensure_framework_keeps_the_edited_part_beside_the_one_it_revises() {
        let _serial = crate::test_helpers::serial();
        let s = temp_store();
        ensure_framework(&s, "alice").unwrap();

        let id = "SKILL-hive-decision";
        let mut mine = bundled(id).frontmatter;
        mine.insert("title".into(), json!("How we decide"));
        hold(&s, id, &mine, OLD_DECISION);
        assert_eq!(ensure_framework(&s, "daemon").unwrap().revised, [id]);
        let (rec, rev) = held(&s, id);
        assert_eq!(rev.body, bundled(id).body);
        assert_eq!(rev.frontmatter, mine);
        assert_eq!(rec.title, "How we decide");

        let id = "PROMPT-template-sync";
        let mut old = bundled(id).frontmatter;
        old.insert("title".into(), json!("PULSE Sync Entry Prompt"));
        hold(&s, id, &old, "# Mine\n");
        assert_eq!(ensure_framework(&s, "daemon").unwrap().revised, [id]);
        let rev = held(&s, id).1;
        assert_eq!(rev.body, "# Mine\n");
        assert_eq!(rev.frontmatter, bundled(id).frontmatter);
        assert!(ensure_framework(&s, "daemon").unwrap().revised.is_empty());
    }

    /// Every record comes back from the store with the hashes the ledger
    /// holds last: the comparison survives the round trip.
    #[test]
    fn a_seeded_record_reads_back_with_the_ledgers_hashes() {
        let _serial = crate::test_helpers::serial();
        let s = temp_store();
        ensure_framework(&s, "alice").unwrap();
        for (id, shipped) in shipped_ledger().unwrap().records {
            let Ok((_, Some(rev))) = s.get_record(&id, 0) else {
                continue; // no longer shipped
            };
            assert_eq!(shipped.body.last(), Some(&body_hash(&rev.body)), "{id}");
            assert_eq!(
                shipped.frontmatter.last(),
                Some(&frontmatter_hash(&rev.frontmatter).unwrap()),
                "{id}"
            );
        }
    }

    #[test]
    fn an_export_appends_to_the_ledger_beside_the_bundle() {
        let _serial = crate::test_helpers::serial();
        let s = temp_store();
        let brain_dir = tempfile::tempdir().unwrap();
        add_project(&s, "brain", brain_dir.path(), true);
        ensure_framework(&s, "alice").unwrap();
        let path = bundle_path(&s, "").unwrap();
        let ledger_path = path.with_file_name(LEDGER_NAME);
        let read = || decode_ledger(&fs::read(&ledger_path).unwrap()).unwrap();

        let summary = export_bundle(&s, &path).unwrap();
        assert_eq!(summary.ledger, ledger_path.display().to_string());
        assert_eq!(summary.ledger_added, 0, "the store holds the bundle");
        assert_eq!(read(), shipped_ledger().unwrap());

        let id = "WF-hive";
        let mut front = bundled(id).frontmatter;
        front.insert("title".into(), json!("The Hive workflow"));
        hold(&s, id, &front, "# Rewritten\n");
        assert_eq!(export_bundle(&s, &path).unwrap().ledger_added, 2);
        let (was, now) = (shipped_ledger().unwrap(), read());
        let (was, now) = (&was.records[id], &now.records[id]);
        assert_eq!(now.body[..was.body.len()], was.body);
        assert_eq!(now.body[was.body.len()..], [body_hash("# Rewritten\n")]);
        assert_eq!(
            now.frontmatter[was.frontmatter.len()..],
            [frontmatter_hash(&front).unwrap()]
        );
        assert_eq!(export_bundle(&s, &path).unwrap().ledger_added, 0);

        // A ledger that does not parse is not written anew: that would lose
        // what shipped before. The bundle stays as it was too.
        let bundle = fs::read(&path).unwrap();
        fs::write(&ledger_path, "<<<<<<< HEAD\n").unwrap();
        hold(&s, id, &front, "# Rewritten again\n");
        assert!(export_bundle(&s, &path).is_err());
        assert_eq!(fs::read(&ledger_path).unwrap(), b"<<<<<<< HEAD\n");
        assert_eq!(fs::read(&path).unwrap(), bundle);
    }

    #[test]
    fn ensure_framework_seeds_a_fresh_store_once_and_keeps_what_is_there() {
        let _serial = crate::test_helpers::serial();
        let b = framework_bundle().unwrap();
        let s = temp_store();
        let mine = hive_store::Record {
            id: "TPL-adr".into(),
            project: "app".into(),
            kind: "template".into(),
            slug: "adr".into(),
            title: "My ADR template".into(),
            origin: "store".into(),
            ..hive_store::Record::default()
        };
        s.put_record(
            mine,
            [
                ("id".into(), json!("TPL-adr")),
                ("title".into(), json!("My ADR template")),
            ]
            .into(),
            "# Mine\n",
            "alice",
            "",
        )
        .unwrap();
        let result = ensure_framework(&s, "alice").unwrap();
        assert_eq!(result.written.len(), b.records.len() - 1);
        assert_eq!(result.kept, 1);
        assert!(result.from.starts_with("hive@"));
        let (rec, rev) = crate::records::get(&s, "INSTR-agents", 0).unwrap();
        assert_eq!(rec.project, hive_store::COMMONS_SLUG);
        assert_eq!(rec.origin, format!("seed:{}", result.from));
        assert_eq!(rev.note, "seeded from the framework bundle (ADR-038)");
        let again = ensure_framework(&s, "").unwrap();
        assert!(again.written.is_empty());
        assert_eq!(again.kept as usize, b.records.len());
        let status = framework_status(&s).unwrap();
        assert_eq!(status.present, b.records.len());
        assert!(status.missing.is_empty());
    }

    #[test]
    fn framework_records_serve_the_loop_and_the_guide_without_a_brain() {
        let _serial = crate::test_helpers::serial();
        let s = temp_store();
        let project_dir = tempfile::tempdir().unwrap();
        add_project(&s, "lamplitlabs", project_dir.path(), false);
        s.conn()
            .unwrap()
            .execute(
                "UPDATE projects SET name = 'Lamplit Labs' WHERE slug = 'lamplitlabs'",
                [],
            )
            .unwrap();
        assert!(crate::seed::seed_loop_records(&s, "lamplitlabs", "alice").is_err());
        ensure_framework(&s, "alice").unwrap();
        let summary = crate::seed::seed_loop_records(&s, "lamplitlabs", "alice").unwrap();
        assert_eq!(summary.constitution.action, "copied");
        assert_eq!(summary.constitution.source, "TPL-evolution-constitution@r1");
        assert_eq!(summary.evaluators.action, "copied");
        assert_eq!(summary.evaluators.source, "TPL-evolution-evaluators@r1");
        let (_, rev) = crate::records::get(&s, "EVO-constitution-lamplitlabs", 0).unwrap();
        assert!(!rev.body.contains("<Project>"));
        assert!(rev.body.contains("Lamplit Labs"));
        assert_eq!(
            rev.frontmatter["seeded_from"],
            serde_json::json!("commons/TPL-evolution-constitution@r1")
        );
        let out = hive_cli::Buffer::new();
        let err = hive_cli::Buffer::new();
        let mut c = hive_cli::Context {
            store: Some(s.clone()),
            home: s.home.clone(),
            out: Box::new(out.clone()),
            err: Box::new(err),
            json: false,
            quiet: false,
            color: false,
            agent: String::new(),
            project: "lamplitlabs".into(),
            session: String::new(),
            now: String::new(),
            args: vec![],
        };
        crate::register::run_guide(&mut c, &hive_cli::FlagSet::new(""), &[]).unwrap();
        assert!(out.string().starts_with("# Hive"));
        assert!(!out.string().contains("No instruction records"));
    }

    #[test]
    fn export_bundle_writes_the_framework_records_and_refuses_secrets() {
        let _serial = crate::test_helpers::serial();
        let s = temp_store();
        let brain_dir = tempfile::tempdir().unwrap();
        add_project(&s, "brain", brain_dir.path(), true);
        let put = |id: &str, project: &str, kind: &str, slug: &str, status: &str, body: &str| {
            let front = [
                ("id".into(), json!(id)),
                ("title".into(), json!(slug.to_ascii_uppercase())),
                ("status".into(), json!(status)),
            ]
            .into();
            let rec = hive_store::Record {
                id: id.into(),
                project: project.into(),
                kind: kind.into(),
                slug: slug.into(),
                title: slug.to_ascii_uppercase(),
                status: status.into(),
                origin: "store".into(),
                ..hive_store::Record::default()
            };
            s.put_record(rec, front, body, "tester", "").unwrap();
        };
        put(
            "INSTR-agents",
            "brain",
            "instruction",
            "agents",
            "",
            "# Agents\n",
        );
        put("TPL-adr", "brain", "template", "adr", "Proposed", "# ADR\n");
        put(
            "PROMPT-old",
            "brain",
            "prompt",
            "old",
            "Deprecated",
            "# Old\n",
        );
        put(
            "ADR-001",
            "brain",
            "adr",
            "001-x",
            "Accepted",
            "# Not framework\n",
        );
        put(
            "WF-shared",
            hive_store::COMMONS_SLUG,
            "workflow",
            "shared",
            "",
            "# Seeded first\n",
        );
        let (b, skipped) = build_bundle(&s).unwrap();
        assert_eq!(
            b.records.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(),
            vec!["INSTR-agents", "WF-shared", "TPL-adr"]
        );
        assert!(skipped[0].starts_with("PROMPT-old"));
        let path = bundle_path(&s, "").unwrap();
        assert_eq!(path, brain_dir.path().join(BUNDLE_FILE));
        let summary = export_bundle(&s, &path).unwrap();
        assert_eq!(summary.records, 3);
        assert_eq!(summary.added.len(), 3);
        assert!(!summary.same());
        let again = export_bundle(&s, &path).unwrap();
        assert!(again.same());
        assert_eq!(again.unchanged, 3);
        put(
            "TPL-adr",
            "brain",
            "template",
            "adr",
            "Proposed",
            "# ADR\n\nToken: AKIAABCDEFGHIJKLMNOP\n",
        );
        assert!(
            build_bundle(&s)
                .unwrap_err()
                .to_string()
                .contains("secret-shaped")
        );
        assert!(retired_status("Deprecated"));
        assert!(!retired_status("Accepted"));
    }

    #[test]
    fn pack_kinds_travel_in_the_bundle() {
        let _serial = crate::test_helpers::serial();
        let s = temp_store();
        let brain_dir = tempfile::tempdir().unwrap();
        add_project(&s, "brain", brain_dir.path(), true);
        let role_body = "---\ntitle: Content lead\nevery: 1w\n---\n## Your concern: content\n";
        for (id, kind, slug, body) in [
            ("ROLE-content", "role", "content", role_body),
            (
                "AGENT-reviewer",
                "agent",
                "reviewer",
                "---\nname: reviewer\ndescription: reviews\n---\nRead the diff.\n",
            ),
            ("BRIEF-weekly", "brief", "weekly", "Once a week.\n"),
            ("KIND-bench", "kind", "bench", "A benchmark job.\n"),
            ("ARCH-overview", "architecture", "overview", "# Overview\n"),
        ] {
            let rec = hive_store::Record {
                id: id.into(),
                project: "brain".into(),
                kind: kind.into(),
                slug: slug.into(),
                title: slug.into(),
                origin: "store".into(),
                ..hive_store::Record::default()
            };
            s.put_record(rec, Frontmatter::new(), body, "tester", "")
                .unwrap();
        }
        let (b, skipped) = build_bundle(&s).unwrap();
        assert!(skipped.is_empty(), "{skipped:?}");
        assert_eq!(
            b.records.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(),
            vec![
                "ARCH-overview",
                "ROLE-content",
                "AGENT-reviewer",
                "BRIEF-weekly",
                "KIND-bench"
            ],
            "pack kinds follow the framework's, in FRAMEWORK_KINDS order"
        );
        let back = decode_bundle(&encode_bundle(&b).unwrap()).unwrap();
        assert_eq!(back, b);
        assert_eq!(back.records[1].body, role_body);
    }
}
