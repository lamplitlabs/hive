#![allow(
    dead_code,
    clippy::box_collection,
    clippy::too_many_arguments,
    clippy::unused_unit
)]

use anyhow::Result;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::sync::LazyLock;

fn query_rows_dyn(
    q: &dyn crate::util::Querier,
    query: &str,
    args: &[&dyn rusqlite::ToSql],
) -> Result<Vec<crate::util::Row>> {
    let mut stmt = q.conn().prepare(query)?;
    let names = stmt
        .column_names()
        .map(ToOwned::to_owned)
        .collect::<Vec<_>>();
    let mut rows = stmt.query(args)?;
    let mut out = Vec::new();
    while let Some(rr) = rows.next()? {
        let mut r = crate::util::Row::new();
        for (i, c) in names.iter().enumerate() {
            use rusqlite::types::ValueRef::*;
            let v = match rr.get_ref(i)? {
                Null => Value::Null,
                Integer(i) => serde_json::json!(i),
                Real(f) => serde_json::json!(f),
                Text(t) => Value::String(String::from_utf8_lossy(t).to_string()),
                Blob(b) => Value::String(String::from_utf8_lossy(b).to_string()),
            };
            r.insert(c.clone(), v);
        }
        out.push(r);
    }
    Ok(out)
}

/// The rows a read returned, or none when the store refused it: the failure
/// is printed to stderr with the query, so a locked or broken store is said
/// plainly instead of a panic that ends the caller's whole pass.
fn rows_or_warn(
    q: &dyn crate::util::Querier,
    query: &str,
    args: &[&dyn rusqlite::ToSql],
) -> Vec<crate::util::Row> {
    match query_rows_dyn(q, query, args) {
        Ok(rows) => rows,
        Err(e) => {
            eprintln!("{}", read_failure_message(query, &format!("{e:#}")));
            Vec::new()
        }
    }
}

/// The warning [`rows_or_warn`] prints when a board read fails.
fn read_failure_message(query: &str, error: &str) -> String {
    format!("warning: board read failed, treating it as no rows ({query}): {error}")
}

fn one_dyn(
    q: &dyn crate::util::Querier,
    query: &str,
    args: &[&dyn rusqlite::ToSql],
) -> crate::util::Row {
    rows_or_warn(q, query, args)
        .into_iter()
        .next()
        .unwrap_or_default()
}

pub(crate) static VALID_NAME_RE: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r"^[a-z][a-z0-9-]{1,39}$").unwrap());

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(crate) struct PostOpts {
    pub kind: String,
    pub project: String,
    pub area: String,
    pub thread: String,
    pub summary: String,
    pub body: String,
    pub agent: Option<Box<hive_store::Agent>>,
    pub session: String,
    pub on: String,
    pub vote: String,
    pub text_hash: String,
    pub expires: String,
    pub resolution: String,
    pub links: String,
    pub files: String,
    pub origin: String,
    /// The project a commons post came from.
    pub origin_project: String,
    pub date: String,
    pub extra: BTreeMap<String, serde_json::Value>,
    pub branch: Option<Box<String>>,
    pub for_owner: bool,
}

pub(crate) fn project_rows(
    q: &dyn crate::util::Querier,
    include_inactive: bool,
) -> Vec<crate::util::Row> {
    let mut sql = "SELECT * FROM projects".to_string();
    if !include_inactive {
        sql.push_str(" WHERE status = 'active'");
    }
    sql.push_str(" ORDER BY slug");
    rows_or_warn(q, &sql, &[])
}

pub(crate) fn project_by_slug(q: &dyn crate::util::Querier, slug: String) -> crate::util::Row {
    one_dyn(q, "SELECT * FROM projects WHERE slug = ?", &[&slug])
}

pub(crate) fn brain_project(q: &dyn crate::util::Querier) -> crate::util::Row {
    one_dyn(
        q,
        "SELECT * FROM projects WHERE brain = 1 AND status = 'active' LIMIT 1",
        &[],
    )
}

pub(crate) fn project_for_path(q: &dyn crate::util::Querier, path: String) -> crate::util::Row {
    let target = std::fs::canonicalize(&path).unwrap_or_else(|_| {
        let p = std::path::PathBuf::from(&path);
        if p.is_absolute() {
            p
        } else {
            std::env::current_dir().unwrap_or_default().join(p)
        }
    });
    let mut best = crate::util::Row::new();
    for r in rows_or_warn(q, "SELECT * FROM projects", &[]) {
        let root = r.str("path");
        let rp = std::path::PathBuf::from(&root);
        if (target == rp || crate::util::is_inside(&target.to_string_lossy(), &root))
            && (best.0.is_empty() || root.len() > best.str("path").len())
        {
            best = r;
        }
    }
    best
}

pub(crate) fn unique_slug(
    q: &dyn crate::util::Querier,
    base: String,
    table: String,
    column: String,
) -> String {
    let mut slug = base.clone();
    let mut n = 2;
    while !one_dyn(
        q,
        &format!("SELECT 1 FROM {table} WHERE {column} = ?"),
        &[&slug],
    )
    .0
    .is_empty()
    {
        slug = format!("{base}-{n}");
        n += 1;
    }
    slug
}

pub(crate) fn add_project(
    s: &hive_store::Store,
    path: String,
    name: String,
    remote: String,
    brain: bool,
    verify_cmd: String,
    actor: String,
    slug: String,
) -> anyhow::Result<(crate::util::Row, bool)> {
    let (p, created) =
        hive_board::register_project(s, &path, &name, &remote, brain, &verify_cmd, &actor, &slug)?;
    let conn = s.conn()?;
    Ok((project_by_slug(&conn, p.slug), created))
}

pub(crate) fn expand_user(p: String) -> String {
    if p == "~" || p.starts_with("~/") {
        std::path::Path::new(&crate::util::home_dir())
            .join(p.trim_start_matches("~/"))
            .display()
            .to_string()
    } else {
        p
    }
}

pub(crate) fn agent_row(q: &dyn crate::util::Querier, name: String) -> crate::util::Row {
    one_dyn(q, "SELECT * FROM agents WHERE name = ?", &[&name])
}

pub(crate) fn agent_session(a: crate::util::Row) -> String {
    if let Ok(v) = std::env::var("HIVE_SESSION")
        && !v.is_empty()
    {
        return v;
    }
    if a.0.is_empty() {
        return String::new();
    }
    crate::util::json_list(&a.str("sessions"))
        .last()
        .cloned()
        .unwrap_or_default()
}

pub(crate) fn resolve_agent(
    s: &hive_store::Store,
    name: String,
    required: bool,
) -> anyhow::Result<Option<Box<hive_store::Agent>>> {
    Ok(hive_board::resolve_agent(s, &name, required)?.map(Box::new))
}

pub(crate) fn py_repr(s: String) -> String {
    hive_board::py_repr(&s)
}

pub(crate) fn join_agent(
    s: &hive_store::Store,
    name: String,
    runner: String,
    model: String,
    session: String,
    display: String,
    kind: String,
    legacy_id: String,
) -> anyhow::Result<(crate::util::Row, bool)> {
    let (a, created) = hive_board::join_agent(
        s,
        hive_board::JoinInput {
            name,
            runner,
            model,
            session,
            display,
            kind,
            legacy_id,
        },
    )?;
    let conn = s.conn()?;
    Ok((agent_row(&conn, a.name), created))
}

pub(crate) fn spawn_agent(
    s: &hive_store::Store,
    runner: String,
    model: String,
    kind: String,
) -> anyhow::Result<crate::util::Row> {
    let a = hive_board::spawn_agent(s, &runner, &model, &kind)?;
    let conn = s.conn()?;
    Ok(agent_row(&conn, a.name))
}

pub(crate) fn touch_agent(s: &hive_store::Store, name: String, useful: bool, when: String) -> () {
    let _ = hive_board::touch_agent(s, &name, useful, &when);
}

pub(crate) fn prune_agents(
    s: &hive_store::Store,
    now: String,
    days: i32,
    actor: String,
    dry_run: bool,
) -> anyhow::Result<Vec<hive_board::Pruned>> {
    hive_board::prune_agents(s, &now, days as i64, &actor, dry_run)
}

/// Retires the workers whose work is over (`hive_board::retire_idle_workers`):
/// a worker is not kept idle once its run ends. `keep` names the workers the
/// daemon still supervises or is about to dispatch.
pub(crate) fn retire_idle_workers(
    s: &hive_store::Store,
    now: &str,
    actor: &str,
    keep: &[String],
) -> anyhow::Result<Vec<String>> {
    hive_board::retire_idle_workers(s, now, actor, keep)
}

pub(crate) fn actor_agent(s: &hive_store::Store, name: String) -> Option<Box<hive_store::Agent>> {
    if let Ok(Some(a)) = s.agent(&name) {
        return Some(Box::new(a));
    }
    Some(Box::new(hive_store::Agent {
        name: name.clone(),
        display: name,
        sessions: vec![],
        ..Default::default()
    }))
}

pub(crate) fn post_row(q: &dyn crate::util::Querier, id: String) -> crate::util::Row {
    parse_post_row(one_dyn(q, "SELECT * FROM posts WHERE id = ?", &[&id]))
}

pub(crate) fn parse_post_row(p: crate::util::Row) -> crate::util::Row {
    if p.0.is_empty() {
        return p;
    }
    let mut p = p;
    match hive_store::post_for_owner(&p.str("extra")) {
        Ok(true) => p.insert("for_owner", Value::Bool(true)),
        Ok(false) => {}
        Err(e) => panic!("post {}: {e}", p.str("id")),
    }
    p
}

/// Warning text written to stderr when a finding post about `subject` (an
/// executor retired or healed, a machine deleted, a token placed) cannot be
/// saved, so owners learn that the board holds no record of it and why.
pub(crate) fn finding_post_failure_message(subject: &str, err: &str) -> String {
    format!("warning: {subject}: finding post failed, owners will not see this on the board: {err}")
}

/// Save a finding post, or print [`finding_post_failure_message`] to stderr
/// when the store refuses it; the caller's own work is already done, so the
/// dropped post is reported rather than fatal.
pub(crate) fn create_finding_or_warn(
    s: &hive_store::Store,
    now: String,
    subject: &str,
    o: PostOpts,
) {
    if let Err(e) = create_post(s, now, o) {
        eprintln!(
            "{}",
            finding_post_failure_message(subject, &crate::run::err_message(&e))
        );
    }
}

pub(crate) fn create_post(
    s: &hive_store::Store,
    now: String,
    o: PostOpts,
) -> anyhow::Result<crate::util::Row> {
    let date = if o.date.is_empty() { now } else { o.date };
    let agent = o
        .agent
        .map(|a| *a)
        .or_else(|| actor_agent(s, String::new()).map(|a| *a));
    let extra: Map<String, Value> = o.extra.into_iter().collect();
    let p = hive_board::create_post(
        s,
        hive_board::PostInput {
            kind: o.kind,
            project: o.project,
            area: o.area,
            thread: o.thread,
            summary: o.summary,
            body: o.body,
            agent_row: agent,
            session: o.session,
            branch: o.branch.map(|b| *b),
            on: o.on,
            vote: o.vote,
            text_hash: o.text_hash,
            expires: o.expires,
            resolution: o.resolution,
            links: o.links,
            files: o.files,
            date,
            extra,
            origin: o.origin,
            origin_project: o.origin_project,
            for_owner: o.for_owner,
            ..Default::default()
        },
    )?;
    let conn = s.conn()?;
    let mut row = post_row(&conn, p.id);
    // An owner question the board folded onto an open one with the same
    // summary is that one, not a new post.
    if p.deduped {
        row.insert("deduped", Value::Bool(true));
    }
    Ok(row)
}

#[cfg(test)]
mod tests {
    use super::finding_post_failure_message;

    /// A store that cannot answer a board read gives empty rows and a
    /// worded warning, not a panic that ends the daemon's pass.
    #[test]
    fn a_failed_board_read_is_no_rows_not_a_panic() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        assert!(super::project_rows(&conn, true).is_empty());
        assert!(super::project_by_slug(&conn, "x".into()).0.is_empty());
        assert!(super::project_for_path(&conn, "/tmp".into()).0.is_empty());
        let msg = super::read_failure_message("SELECT 1", "no such table: projects");
        assert!(msg.starts_with("warning: board read failed"), "{msg}");
        assert!(msg.contains("(SELECT 1)"), "{msg}");
        assert!(msg.ends_with(": no such table: projects"), "{msg}");
    }

    #[test]
    fn finding_post_failure_message_names_subject_and_error() {
        let msg = finding_post_failure_message("executor mac-2 retired", "database is locked");
        assert!(
            msg.starts_with("warning: executor mac-2 retired: "),
            "{msg}"
        );
        assert!(msg.contains("finding post failed"), "{msg}");
        assert!(
            msg.contains("owners will not see this on the board"),
            "{msg}"
        );
        assert!(msg.ends_with(": database is locked"), "{msg}");
    }
}
