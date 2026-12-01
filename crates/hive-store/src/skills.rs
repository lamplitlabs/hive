use crate::mcp_servers::{is_slug, next_id};
use crate::store::{Store, input_err};
use anyhow::Result;
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::json;

/// A recipe one worker wrote for the next: a setup, a debugging path, a
/// check. Shared with every agent of the project (or of every project), so
/// it never holds a credential.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
pub struct Skill {
    pub id: String,
    pub name: String,
    pub project: String,
    pub description: String,
    pub body: String,
    pub status: String,
    pub created_by: String,
    pub created_at: String,
    pub updated_at: String,
    pub uses: i64,
    /// Empty for a skill added by hand or by an agent; `repo:<path>` for one
    /// a `SKILL.md` of the project keeps (the daemon loads it from the
    /// default branch and re-applies the file whenever it changes).
    #[serde(default)]
    pub origin: String,
}

impl Skill {
    pub fn enabled(&self) -> bool {
        self.status == "enabled"
    }
    /// Whether a file of the project's repository keeps this skill.
    pub fn from_repo(&self) -> bool {
        self.origin.starts_with(REPO_ORIGIN)
    }
    /// The `SKILL.md` path the repository keeps this skill in; empty for a
    /// skill added here.
    pub fn repo_path(&self) -> &str {
        self.origin.strip_prefix(REPO_ORIGIN).unwrap_or("")
    }
    /// The folder of that `SKILL.md` in the repository, where its support
    /// files sit; empty for a skill added here.
    pub fn repo_folder(&self) -> &str {
        self.repo_path()
            .rsplit_once('/')
            .map(|(folder, _)| folder)
            .unwrap_or("")
    }
    /// Whether the text lists files beside its `SKILL.md`: the footer the
    /// file sync appends ([`SUPPORT_FILES_LEAD`]).
    pub fn names_support_files(&self) -> bool {
        self.body.contains(SUPPORT_FILES_LEAD)
    }
    /// Whether `project` reads this skill from another project's
    /// repository: a method there, applied with `project`'s own paths,
    /// commands and settings ([`borrowed_skill_note`]).
    pub fn borrowed_by(&self, project: &str) -> bool {
        let project = project.trim();
        self.from_repo()
            && !project.is_empty()
            && !self.project.is_empty()
            && self.project != project
    }
}

/// The prefix of an `origin` a repository file keeps: `repo:<path>`.
pub const REPO_ORIGIN: &str = "repo:";

/// How the footer begins that the file sync appends to a repository
/// skill's text when files sit beside its `SKILL.md`.
pub const SUPPORT_FILES_LEAD: &str = "Support files beside this SKILL.md in the repository";

/// What an agent reads above a skill the repository of another project,
/// `home`, keeps: the skill travels, the context does not. `read_file`
/// says how this reader gets one of the files beside it ("passing file to
/// the skill tool"); empty when the skill lists none.
pub fn borrowed_skill_note(home: &str, read_file: &str) -> String {
    let mut note = format!(
        "This skill is kept by another project, {home}. Use it as a method: the paths, commands, names, accounts and settings it gives are {home}'s. Apply the steps with this project's own context - its files, its checks and its context records (`hive record list context`); where this project has no counterpart, say so instead of acting on {home}'s."
    );
    if !read_file.is_empty() {
        note.push_str(&format!(
            " The files it lists beside its SKILL.md are in {home}'s repository, not in this clone: read one by {read_file}."
        ));
    }
    note
}

/// The test, on a `skills` row aliased `k`, for a skill project `?1` is
/// offered from another project's repository: enabled, kept by the
/// repository of an active project, and of a name that neither `?1`'s own
/// view has (its own skill or a shared one, enabled or not) nor the
/// repository of a project that sorts before this one - so each name
/// reaches a project once.
const OFFERED: &str = "(?1 <> '' AND k.status = 'enabled' AND k.origin LIKE 'repo:%' \
     AND k.project NOT IN ('', ?1) \
     AND EXISTS (SELECT 1 FROM projects p WHERE p.slug = k.project AND p.status = 'active') \
     AND NOT EXISTS (SELECT 1 FROM skills m WHERE m.name = k.name AND (m.project IN ('', ?1) \
     OR (m.status = 'enabled' AND m.origin LIKE 'repo:%' AND m.project < k.project \
     AND EXISTS (SELECT 1 FROM projects q WHERE q.slug = m.project AND q.status = 'active')))))";

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
pub struct SkillInput {
    pub name: String,
    pub project: String,
    pub description: String,
    pub body: String,
    /// `repo:<path>` when a file of the project keeps the skill; empty
    /// otherwise.
    #[serde(default)]
    pub origin: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
pub struct SkillPatch {
    pub name: Option<String>,
    pub project: Option<String>,
    pub description: Option<String>,
    pub body: Option<String>,
    /// The daemon sets `repo:<path>` when a file of the project keeps the
    /// skill; `hive skill update` leaves it alone.
    #[serde(default)]
    pub origin: Option<String>,
}

const COLS: &str = "id, name, project, description, body, status, created_by, created_at, updated_at, uses, origin";
/// The order of what one project (`?1`) sees, on rows aliased `k`.
const SEEN_ORDER: &str =
    "CASE WHEN k.project = '' THEN 0 WHEN k.project = ?1 THEN 1 ELSE 2 END, k.project, k.name";
const MAX_BODY: usize = 64 * 1024;

fn scan(r: &rusqlite::Row<'_>) -> rusqlite::Result<Skill> {
    Ok(Skill {
        id: r.get(0)?,
        name: r.get(1)?,
        project: r.get(2)?,
        description: r.get(3)?,
        body: r.get(4)?,
        status: r.get(5)?,
        created_by: r.get(6)?,
        created_at: r.get(7)?,
        updated_at: r.get(8)?,
        uses: r.get(9)?,
        origin: r.get(10)?,
    })
}

fn validate(s: &Store, k: &Skill) -> Result<()> {
    if !is_slug(&k.name) {
        return Err(input_err(format!(
            "Invalid name {:?}: lowercase letters, digits and dashes, starting with a letter or digit",
            k.name
        )));
    }
    if k.description.is_empty() {
        return Err(input_err(
            "Invalid description: one line saying what the skill covers is needed",
        ));
    }
    if k.description.contains('\n') || k.description.chars().count() > 200 {
        return Err(input_err(
            "Invalid description: one line of at most 200 characters (the body holds the rest)",
        ));
    }
    if k.body.trim().is_empty() {
        return Err(input_err(
            "Invalid body: the skill text is needed (--file, --body or stdin)",
        ));
    }
    if k.body.len() > MAX_BODY {
        return Err(input_err(format!(
            "Invalid body: {} bytes; keep a skill under {} KB and link to the rest",
            k.body.len(),
            MAX_BODY / 1024
        )));
    }
    for (what, text) in [("description", &k.description), ("body", &k.body)] {
        if hive_cred::is_private_key(text.as_bytes())
            || text.split_whitespace().any(crate::secret_shaped)
        {
            return Err(input_err(format!(
                "Invalid {what}: that looks like a credential; skills are shared with every agent, so name where a secret lives (a hive_cred reference, an env var) instead of pasting it"
            )));
        }
    }
    if !k.project.is_empty()
        && k.project != crate::store::COMMONS_SLUG
        && s.project(&k.project)?.is_none()
    {
        return Err(input_err(format!(
            "No project {}; pass an existing slug (see hive projects) or none for every project",
            k.project
        )));
    }
    Ok(())
}

/// The id of another skill that would share `name` with one in `project`:
/// a skill shared with every project collides with any row of that name, a
/// project's own with the shared one and its own. `except` is the row being
/// changed.
fn name_taken(
    conn: &rusqlite::Connection,
    name: &str,
    project: &str,
    except: &str,
) -> Result<Option<String>> {
    Ok(conn
        .query_row(
            "SELECT id FROM skills WHERE name = ?1 AND id <> ?3 AND (?2 = '' OR project IN ('', ?2)) ORDER BY project <> '', project LIMIT 1",
            params![name, project, except],
            |r| r.get(0),
        )
        .optional()?)
}

/// Where a repository keeps a skill: the project, its checkout on this
/// machine, the branch the daemon loads the skill from, and the skill's
/// folder there. The files beside a `SKILL.md` are read from that branch,
/// so an agent of any project gets what the registry's text speaks of.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SkillHome {
    pub project: String,
    pub repo: String,
    pub branch: String,
    pub folder: String,
}

/// What [`SkillHome::read`] found at a path of the skill's folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SkillFile {
    /// A file's bytes.
    Text(Vec<u8>),
    /// The names in a folder, folders ending in `/`.
    Folder(Vec<String>),
}

/// Bytes of one support file read from a repository; a bigger one is
/// named, not read.
pub const SKILL_HOME_FILE_LIMIT: usize = 1024 * 1024;

impl SkillHome {
    /// One support file of the skill as the branch has it, or the names in
    /// one of its folders. `file` is a path inside the skill's folder.
    pub fn read(&self, file: &str) -> Result<SkillFile, String> {
        use std::path::{Component, Path};
        let rel = Path::new(file.trim());
        let parts: Vec<String> = rel
            .components()
            .filter_map(|c| match c {
                Component::Normal(p) => Some(p.to_string_lossy().to_string()),
                _ => None,
            })
            .collect();
        if parts.is_empty()
            || rel
                .components()
                .any(|c| !matches!(c, Component::Normal(_) | Component::CurDir))
        {
            return Err(format!(
                "file must be a path inside the skill folder, not {file:?}"
            ));
        }
        if self.repo.is_empty() || !Path::new(&self.repo).is_dir() {
            return Err(format!(
                "{}'s checkout is not on this machine, so the files beside its skills cannot be read here",
                self.project
            ));
        }
        let spec = format!("{}:{}/{}", self.branch, self.folder, parts.join("/"));
        let missing = || {
            format!(
                "{}: no such file under {}/ in {}'s repository",
                file.trim(),
                self.folder,
                self.project
            )
        };
        let text = |args: &[&str]| {
            home_git(&self.repo, args)
                .filter(|(ok, _)| *ok)
                .map(|(_, out)| String::from_utf8_lossy(&out).trim().to_string())
        };
        match text(&["cat-file", "-t", &spec]).as_deref() {
            Some("tree") => {
                let listing = text(&["ls-tree", &spec]).ok_or_else(missing)?;
                // `<mode> <type> <sha>\t<name>`
                Ok(SkillFile::Folder(
                    listing
                        .lines()
                        .filter_map(|l| {
                            let (meta, name) = l.split_once('\t')?;
                            Some(if meta.contains(" tree ") {
                                format!("{name}/")
                            } else {
                                name.to_string()
                            })
                        })
                        .collect(),
                ))
            }
            Some("blob") => {
                let size: usize = text(&["cat-file", "-s", &spec])
                    .and_then(|n| n.parse().ok())
                    .unwrap_or(0);
                if size > SKILL_HOME_FILE_LIMIT {
                    return Err(format!(
                        "{}: the file is {} KB; at most {} KB is read from another repository",
                        file.trim(),
                        size / 1024,
                        SKILL_HOME_FILE_LIMIT / 1024
                    ));
                }
                match home_git(&self.repo, &["cat-file", "blob", &spec]) {
                    Some((true, out)) => Ok(SkillFile::Text(out)),
                    _ => Err(missing()),
                }
            }
            _ => Err(missing()),
        }
    }
}

/// A read-only git command in `repo`, with Hive's clean environment.
fn home_git(repo: &str, args: &[&str]) -> Option<(bool, Vec<u8>)> {
    let out = std::process::Command::new(hive_gitenv::git_program())
        .arg("-C")
        .arg(repo)
        .args(args)
        .env_clear()
        .envs(hive_gitenv::env().into_iter().filter_map(|kv| {
            kv.split_once('=')
                .map(|(k, v)| (k.to_string(), v.to_string()))
        }))
        .output()
        .ok()?;
    Some((out.status.success(), out.stdout))
}

impl Store {
    /// Where the repository keeps `k`, for reading the files beside it;
    /// `None` for a skill added here.
    pub fn skill_home(&self, k: &Skill) -> Result<Option<SkillHome>> {
        if !k.from_repo() || k.project.is_empty() {
            return Ok(None);
        }
        let project = self.project(&k.project)?;
        let (repo, branch) = project
            .map(|p| {
                (
                    p.path.trim().to_string(),
                    p.default_branch.trim().to_string(),
                )
            })
            .unwrap_or_default();
        Ok(Some(SkillHome {
            project: k.project.clone(),
            repo,
            branch: if branch.is_empty() {
                "main".to_string()
            } else {
                branch
            },
            folder: k.repo_folder().to_string(),
        }))
    }

    pub fn add_skill(&self, actor: &str, input: SkillInput) -> Result<Skill> {
        let now = self.now();
        let k = Skill {
            id: String::new(),
            name: input.name.trim().to_string(),
            project: input.project.trim().to_string(),
            description: input.description.trim().to_string(),
            body: input.body.trim_end().to_string(),
            status: "enabled".to_string(),
            created_by: actor.to_string(),
            created_at: now.clone(),
            updated_at: now,
            uses: 0,
            origin: input.origin.trim().to_string(),
        };
        validate(self, &k)?;
        let tx = self.begin()?;
        if let Some(id) = name_taken(&tx, &k.name, &k.project, "")? {
            return Err(input_err(format!(
                "Invalid name {}: {id} already uses it{}; pick another or update that one (hive skill update {id})",
                k.name,
                if k.project.is_empty() {
                    String::new()
                } else {
                    format!(" where {} looks", k.project)
                }
            )));
        }
        let id = next_id(&tx, "skills", "SKILL-")?;
        tx.execute(
            "INSERT INTO skills (id, name, project, description, body, status, created_by, created_at, updated_at, origin) VALUES (?, ?, ?, ?, ?, 'enabled', ?, ?, ?, ?)",
            params![
                id,
                k.name,
                k.project,
                k.description,
                k.body,
                k.created_by,
                k.created_at,
                k.updated_at,
                k.origin
            ],
        )?;
        tx.event(
            actor,
            "skill.added",
            &id,
            crate::store::Detail::json(json!({
                "name": k.name,
                "project": k.project,
                "description": k.description,
                "origin": k.origin,
            }))?,
        )?;
        tx.commit()?;
        Ok(Skill { id, ..k })
    }

    pub fn update_skill(&self, actor: &str, id: &str, patch: SkillPatch) -> Result<Skill> {
        let old = self.skill_by_id(id)?;
        if old.from_repo()
            && (patch.name.is_some()
                || patch.project.is_some()
                || patch.description.is_some()
                || patch.body.is_some())
        {
            return Err(input_err(format!(
                "{} is kept by {}'s repository: edit {} on its default branch and commit; the daemon loads that file and would write over a change made here",
                old.id,
                old.project,
                old.repo_path()
            )));
        }
        self.update_skill_inner(actor, old, patch)
    }

    /// The file sync's update: the one writer that changes a skill the
    /// repository keeps.
    pub fn update_skill_from_repo(
        &self,
        actor: &str,
        id: &str,
        patch: SkillPatch,
    ) -> Result<Skill> {
        let old = self.skill_by_id(id)?;
        self.update_skill_inner(actor, old, patch)
    }

    fn update_skill_inner(&self, actor: &str, old: Skill, patch: SkillPatch) -> Result<Skill> {
        let mut k = old.clone();
        if let Some(v) = patch.name {
            k.name = v.trim().to_string();
        }
        if let Some(v) = patch.project {
            k.project = v.trim().to_string();
        }
        if let Some(v) = patch.description {
            k.description = v.trim().to_string();
        }
        if let Some(v) = patch.body {
            k.body = v.trim_end().to_string();
        }
        if let Some(v) = patch.origin {
            k.origin = v.trim().to_string();
        }
        validate(self, &k)?;
        let mut changed = Vec::new();
        for (field, differs) in [
            ("name", k.name != old.name),
            ("project", k.project != old.project),
            ("description", k.description != old.description),
            ("body", k.body != old.body),
            ("origin", k.origin != old.origin),
        ] {
            if differs {
                changed.push(field);
            }
        }
        if changed.is_empty() {
            return Ok(old);
        }
        k.updated_at = self.now();
        let tx = self.begin()?;
        if let Some(other) = name_taken(&tx, &k.name, &k.project, &k.id)? {
            return Err(input_err(format!(
                "Invalid name {}: {other} already uses it{}; pick another",
                k.name,
                if k.project.is_empty() {
                    String::new()
                } else {
                    format!(" where {} looks", k.project)
                }
            )));
        }
        tx.execute(
            "UPDATE skills SET name = ?, project = ?, description = ?, body = ?, origin = ?, updated_at = ? WHERE id = ?",
            params![k.name, k.project, k.description, k.body, k.origin, k.updated_at, k.id],
        )?;
        tx.event(
            actor,
            "skill.updated",
            &k.id,
            crate::store::Detail::json(json!({
                "name": k.name,
                "project": k.project,
                "changed": changed,
            }))?,
        )?;
        tx.commit()?;
        Ok(k)
    }

    /// Every skill when `project` is empty; otherwise what that project
    /// sees: the skills shared with every project and its own, enabled or
    /// not, then the enabled ones other projects' repositories keep
    /// ([`Skill::borrowed_by`]). Shared first, then its own, then the
    /// others by project; by name within each.
    pub fn skills(&self, project: &str) -> Result<Vec<Skill>> {
        let conn = self.conn()?;
        let project = project.trim();
        let (sql, params): (String, Vec<&str>) = if project.is_empty() {
            (
                format!("SELECT {COLS} FROM skills ORDER BY project <> '', project, name"),
                vec![],
            )
        } else {
            (
                format!(
                    "SELECT {COLS} FROM skills k WHERE k.project IN ('', ?1) OR {OFFERED} ORDER BY {SEEN_ORDER}"
                ),
                vec![project],
            )
        };
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt
            .query_map(rusqlite::params_from_iter(params), scan)?
            .collect::<rusqlite::Result<_>>()?;
        Ok(rows)
    }

    /// A project's own registry: the skills shared with every project and
    /// the ones it keeps itself, enabled or not, shared first, by name.
    /// What other projects' repositories offer it is not in it
    /// ([`Store::skills`] has those too).
    pub fn skills_own(&self, project: &str) -> Result<Vec<Skill>> {
        let conn = self.conn()?;
        let mut stmt = conn.prepare(&format!(
            "SELECT {COLS} FROM skills WHERE project IN ('', ?1) ORDER BY project <> '', name"
        ))?;
        let rows = stmt
            .query_map([project.trim()], scan)?
            .collect::<rusqlite::Result<_>>()?;
        Ok(rows)
    }

    /// [`Store::skills`] without the bodies: every field but `body`, which is
    /// left empty and never read. The console's list shows names and
    /// descriptions and reads a body only when a skill is opened
    /// (TASK-207: the bodies were 380 KB of a 461 KB list).
    pub fn skill_list(&self, project: &str) -> Result<Vec<Skill>> {
        let conn = self.conn()?;
        let project = project.trim();
        let cols = COLS.replace("body,", "'' AS body,");
        let sql = if project.is_empty() {
            format!("SELECT {cols} FROM skills ORDER BY project <> '', project, name")
        } else {
            format!(
                "SELECT {cols} FROM skills k WHERE k.project IN ('', ?1) OR {OFFERED} ORDER BY {SEEN_ORDER}"
            )
        };
        let mut stmt = conn.prepare(&sql)?;
        let rows = if project.is_empty() {
            stmt.query_map([], scan)?.collect::<rusqlite::Result<_>>()?
        } else {
            stmt.query_map([project], scan)?
                .collect::<rusqlite::Result<_>>()?
        };
        Ok(rows)
    }

    /// The enabled skills a worker in `project` reads: the shared ones and
    /// the project's own in name order, then the ones other projects'
    /// repositories keep ([`Skill::borrowed_by`]) in name order. A name
    /// comes once: the project's own skill, or a shared one, takes the
    /// place of another project's.
    pub fn skills_for(&self, project: &str) -> Result<Vec<Skill>> {
        let conn = self.conn()?;
        let mut stmt = conn.prepare(&format!(
            "SELECT {COLS} FROM skills k WHERE k.status = 'enabled' AND (k.project IN ('', ?1) OR {OFFERED}) ORDER BY k.project NOT IN ('', ?1), k.name"
        ))?;
        let rows = stmt
            .query_map([project.trim()], scan)?
            .collect::<rusqlite::Result<_>>()?;
        Ok(rows)
    }

    pub fn skill_by_id(&self, id: &str) -> Result<Skill> {
        let conn = self.conn()?;
        conn.query_row(
            &format!("SELECT {COLS} FROM skills WHERE id = ?"),
            [id],
            scan,
        )
        .optional()?
        .ok_or_else(|| input_err(format!("No skill {id}")))
    }

    /// Finds a skill by id or name. A name is unique in a project's view,
    /// not machine-wide: two projects may each keep a `release`. Without a
    /// project to look from, a name several projects use is an error that
    /// lists their ids.
    pub fn skill(&self, key: &str) -> Result<Skill> {
        self.skill_for("", key)
    }

    /// Finds a skill by id, or by name as `project` sees it: its own skill
    /// of that name first, then the one shared with every project, then
    /// the one another project's repository keeps and offers it, then -
    /// when `project` is empty or is offered none - the only other
    /// project's.
    pub fn skill_for(&self, project: &str, key: &str) -> Result<Skill> {
        self.skill_lookup(project, key, true)
    }

    /// The skill a write names - update, enable, disable: by id, or by
    /// name the project's own, then the shared one, then the only other
    /// project's. A name several other projects use asks for the id even
    /// when one of them is offered here, so a change made from one project
    /// never lands on a skill picked for it.
    pub fn skill_to_change(&self, project: &str, key: &str) -> Result<Skill> {
        self.skill_lookup(project, key, false)
    }

    fn skill_lookup(&self, project: &str, key: &str, offered: bool) -> Result<Skill> {
        let key = key.trim();
        if key.starts_with("SKILL-") {
            return self.skill_by_id(key);
        }
        let project = project.trim();
        let rows = self.skills_named(key)?;
        if let Some(k) = rows
            .iter()
            .find(|k| !project.is_empty() && k.project == project)
            .or_else(|| rows.iter().find(|k| k.project.is_empty()))
        {
            return Ok(k.clone());
        }
        if offered && let Some(k) = self.skill_offered(project, key)? {
            return Ok(k);
        }
        match rows.len() {
            0 => Err(input_err(format!(
                "No skill named {key}; see hive skill list"
            ))),
            1 => Ok(rows.into_iter().next().expect("one row")),
            _ => Err(input_err(format!(
                "{key} names {}; pass the id, or HIVE_PROJECT=slug to look from one project",
                rows.iter()
                    .map(|k| format!("{} ({})", k.id, k.project))
                    .collect::<Vec<_>>()
                    .join(", ")
            ))),
        }
    }

    /// Every skill of that name, whatever its project or status: the one
    /// shared with every project first, then by project.
    pub fn skills_named(&self, name: &str) -> Result<Vec<Skill>> {
        let conn = self.conn()?;
        let mut stmt = conn.prepare(&format!(
            "SELECT {COLS} FROM skills WHERE name = ? ORDER BY project <> '', project"
        ))?;
        let rows = stmt
            .query_map([name.trim()], scan)?
            .collect::<rusqlite::Result<_>>()?;
        Ok(rows)
    }

    /// The first skill of that name, whatever its project or status;
    /// `None` when no row has it. For hints: `skill_in` answers for a
    /// project, `skill_for` resolves a key.
    pub fn skill_named(&self, name: &str) -> Result<Option<Skill>> {
        Ok(self.skills_named(name)?.into_iter().next())
    }

    /// The skill of that name `project` is offered from another project's
    /// repository; `None` when it has its own, a shared one, or none.
    pub fn skill_offered(&self, project: &str, name: &str) -> Result<Option<Skill>> {
        let conn = self.conn()?;
        Ok(conn
            .query_row(
                &format!("SELECT {COLS} FROM skills k WHERE k.name = ?2 AND {OFFERED} LIMIT 1"),
                [project.trim(), name.trim()],
                scan,
            )
            .optional()?)
    }

    /// The skill of that name in `project`'s own registry - its own or the
    /// shared one, enabled or not; `None` when neither has it. Another
    /// project's repository skill is not one of them ([`Store::skill_for`]
    /// finds that): a name is taken only where the project keeps it.
    pub fn skill_in(&self, project: &str, name: &str) -> Result<Option<Skill>> {
        let conn = self.conn()?;
        Ok(conn
            .query_row(
                &format!(
                    "SELECT {COLS} FROM skills WHERE name = ?1 AND project IN ('', ?2) ORDER BY project = '' LIMIT 1"
                ),
                [name.trim(), project.trim()],
                scan,
            )
            .optional()?)
    }

    pub fn set_skill_status(&self, actor: &str, id: &str, status: &str) -> Result<Skill> {
        if status != "enabled" && status != "disabled" {
            return Err(input_err(format!(
                "Invalid status {status:?}: enabled or disabled"
            )));
        }
        let mut k = self.skill_by_id(id)?;
        if k.status == status {
            return Ok(k);
        }
        k.status = status.to_string();
        k.updated_at = self.now();
        let tx = self.begin()?;
        tx.execute(
            "UPDATE skills SET status = ?, updated_at = ? WHERE id = ?",
            params![k.status, k.updated_at, k.id],
        )?;
        tx.event(
            actor,
            if status == "enabled" {
                "skill.enabled"
            } else {
                "skill.disabled"
            },
            &k.id,
            crate::store::Detail::json(json!({"name": k.name, "project": k.project}))?,
        )?;
        tx.commit()?;
        Ok(k)
    }

    /// Counts a read; no event, a brief's worth of reads a day is noise.
    pub fn bump_skill_uses(&self, id: &str) -> Result<()> {
        let conn = self.conn()?;
        conn.execute("UPDATE skills SET uses = uses + 1 WHERE id = ?", [id])?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Options;

    fn new_store() -> (tempfile::TempDir, Store) {
        let _guard = crate::test_helpers::serial();
        unsafe { std::env::set_var("HIVE_JOB", "") };
        let home = tempfile::tempdir().unwrap();
        let s = Store::open(Options {
            home: home.path().display().to_string(),
            create: true,
            now: "2026-09-06T21:00:00Z".into(),
            ..Options::default()
        })
        .unwrap();
        s.conn()
            .unwrap()
            .execute(
                "INSERT INTO projects (slug, name, path, added_at) VALUES ('demo', 'Demo', ?, ?)",
                params![home.path().join("demo").display().to_string(), s.now()],
            )
            .unwrap();
        (home, s)
    }

    fn input(name: &str, project: &str) -> SkillInput {
        SkillInput {
            name: name.into(),
            project: project.into(),
            description: format!("How to {name}"),
            body: format!("# {name}\n\n1. Run the thing.\n2. Check the output.\n"),
            origin: String::new(),
        }
    }

    fn actions(s: &Store, action: &str) -> Vec<(String, String)> {
        let conn = s.conn().unwrap();
        let mut stmt = conn
            .prepare("SELECT subject, detail FROM events WHERE action = ? ORDER BY seq")
            .unwrap();
        stmt.query_map([action], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap()
    }

    /// The console's list is `skills` without the bodies, in the same order
    /// and scope; the body stays readable one skill at a time.
    #[test]
    fn skill_list_leaves_the_bodies_out() {
        let (_h, s) = new_store();
        s.add_skill("human", input("zeta", "")).unwrap();
        s.add_skill("human", input("alpha", "demo")).unwrap();
        for project in ["", "demo"] {
            let full = s.skills(project).unwrap();
            let slim = s.skill_list(project).unwrap();
            assert_eq!(
                slim.iter().map(|k| &k.name).collect::<Vec<_>>(),
                full.iter().map(|k| &k.name).collect::<Vec<_>>(),
                "same rows, same order for {project:?}"
            );
            for (k, f) in slim.iter().zip(&full) {
                assert!(k.body.is_empty(), "{k:?}");
                assert!(!f.body.is_empty());
                assert_eq!(
                    Skill {
                        body: f.body.clone(),
                        ..k.clone()
                    },
                    *f
                );
            }
        }
        assert!(!s.skill_by_id("SKILL-001").unwrap().body.is_empty());
    }

    #[test]
    fn add_lookup_and_events() {
        let (_h, s) = new_store();
        let a = s
            .add_skill("cinder", input("release-checklist", ""))
            .unwrap();
        assert_eq!(a.id, "SKILL-001");
        assert_eq!(a.status, "enabled");
        assert_eq!(a.uses, 0);
        assert_eq!(a.created_by, "cinder");
        assert!(a.body.ends_with("Check the output."));
        let b = s
            .add_skill("human", input("debug-flaky-tests", "demo"))
            .unwrap();
        assert_eq!(b.id, "SKILL-002");
        assert_eq!(s.skill("release-checklist").unwrap(), a);
        assert_eq!(s.skill("SKILL-002").unwrap(), b);
        let err = s.skill("nothing").unwrap_err().to_string();
        assert!(err.starts_with("No skill named nothing"), "{err}");
        assert_eq!(
            s.skill_by_id("SKILL-009").unwrap_err().to_string(),
            "No skill SKILL-009"
        );
        let added = actions(&s, "skill.added");
        assert_eq!(added.len(), 2);
        assert!(added[1].1.contains("debug-flaky-tests"), "{}", added[1].1);
        let err = s
            .add_skill("human", input("release-checklist", "demo"))
            .unwrap_err()
            .to_string();
        assert!(err.contains("SKILL-001 already uses it"), "{err}");
    }

    #[test]
    fn two_projects_may_each_keep_a_skill_of_one_name() {
        // Repositories copy skill folders from each other, so the first live
        // sync met `office-hours` in two of them; a name is unique as one
        // project sees it, not across the machine.
        let (_h, s) = new_store();
        s.conn()
            .unwrap()
            .execute(
                "INSERT INTO projects (slug, name, path, added_at) VALUES ('other', 'Other', '/tmp/other', ?)",
                [s.now()],
            )
            .unwrap();
        let demo = s.add_skill("human", input("office-hours", "demo")).unwrap();
        let other = s
            .add_skill("human", input("office-hours", "other"))
            .unwrap();
        assert_ne!(demo.id, other.id);
        // The same project twice, or a shared one over them, still collides.
        let err = s
            .add_skill("human", input("office-hours", "demo"))
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("SKILL-001 already uses it where demo looks"),
            "{err}"
        );
        let err = s
            .add_skill("human", input("office-hours", ""))
            .unwrap_err()
            .to_string();
        assert!(err.contains("SKILL-001 already uses it;"), "{err}");
        // A shared skill blocks a project's own of that name, and a rename
        // onto it.
        s.add_skill("human", input("release", "")).unwrap();
        let err = s
            .add_skill("human", input("release", "other"))
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("SKILL-003 already uses it where other looks"),
            "{err}"
        );
        let err = s
            .update_skill(
                "human",
                &other.id,
                SkillPatch {
                    name: Some("release".into()),
                    ..Default::default()
                },
            )
            .unwrap_err()
            .to_string();
        assert!(err.contains("SKILL-003 already uses it"), "{err}");
        // By name: each project finds its own; without a project the name
        // is ambiguous and the error lists the ids; a shared name resolves.
        assert_eq!(s.skill_for("demo", "office-hours").unwrap(), demo);
        assert_eq!(s.skill_for("other", "office-hours").unwrap(), other);
        assert_eq!(s.skill_for("third", "release").unwrap().id, "SKILL-003");
        let err = s.skill("office-hours").unwrap_err().to_string();
        assert!(
            err.contains("office-hours names SKILL-001 (demo), SKILL-002 (other); pass the id"),
            "{err}"
        );
        assert_eq!(
            s.skill_for("third", "office-hours")
                .unwrap_err()
                .to_string(),
            err
        );
        assert_eq!(
            s.skill_in("demo", "office-hours").unwrap(),
            Some(demo.clone())
        );
        assert_eq!(s.skill_in("third", "office-hours").unwrap(), None);
        assert_eq!(
            s.skill_in("third", "release").unwrap().map(|k| k.id),
            Some("SKILL-003".into())
        );
        assert_eq!(s.skills_named("office-hours").unwrap().len(), 2);
        // The worker's view of each project carries exactly one.
        assert_eq!(
            s.skills_for("demo")
                .unwrap()
                .iter()
                .filter(|k| k.name == "office-hours")
                .count(),
            1
        );
    }

    #[test]
    fn validation() {
        let (_h, s) = new_store();
        let err = |i: SkillInput| {
            let e = s.add_skill("human", i).unwrap_err();
            assert!(e.is::<crate::store::InputError>(), "{e}");
            e.to_string()
        };
        assert!(err(input("Bad Name", "")).contains("Invalid name"));
        assert!(err(input("x", "nope")).contains("No project nope"));
        let mut i = input("x", "");
        i.description = String::new();
        assert!(err(i).contains("Invalid description"));
        let mut i = input("x", "");
        i.description = "two\nlines".into();
        assert!(err(i).contains("one line"));
        let mut i = input("x", "");
        i.body = "  \n".into();
        assert!(err(i).contains("Invalid body"));
        let mut i = input("x", "");
        i.body = "x".repeat(MAX_BODY + 1);
        assert!(err(i).contains("KB"));
        let mut i = input("x", "");
        i.body = "export TOKEN=ghp_abcdefghijklmnopq and go".into();
        assert!(err(i).contains("looks like a credential"));
        let mut i = input("x", "");
        i.description = "-----BEGIN OPENSSH PRIVATE KEY-----".into();
        assert!(err(i).contains("looks like a credential"));
    }

    #[test]
    fn a_repository_kept_skill_changes_only_through_the_file() {
        let (_h, s) = new_store();
        let mut i = input("release", "demo");
        i.origin = format!("{REPO_ORIGIN}.hive/skills/release/SKILL.md");
        let k = s.add_skill("daemon", i).unwrap();
        assert!(k.from_repo());
        assert_eq!(k.repo_path(), ".hive/skills/release/SKILL.md");
        let err = s
            .update_skill(
                "human",
                &k.id,
                SkillPatch {
                    body: Some("# Mine\n".into()),
                    ..Default::default()
                },
            )
            .unwrap_err();
        assert!(err.is::<crate::store::InputError>(), "{err}");
        assert!(
            err.to_string().starts_with(
                "SKILL-001 is kept by demo's repository: edit .hive/skills/release/SKILL.md on its default branch"
            ),
            "{err}"
        );
        let same = s
            .update_skill_from_repo(
                "daemon",
                &k.id,
                SkillPatch {
                    body: Some("# Release v2\n".into()),
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(same.body, "# Release v2");
        // A skill added here says so and stays editable.
        let mine = s.add_skill("human", input("mine", "")).unwrap();
        assert!(!mine.from_repo() && mine.repo_path().is_empty());
        s.update_skill(
            "human",
            &mine.id,
            SkillPatch {
                description: Some("How to do mine".into()),
                ..Default::default()
            },
        )
        .unwrap();
    }

    fn repo_input(name: &str, project: &str) -> SkillInput {
        SkillInput {
            origin: format!("{REPO_ORIGIN}.github/skills/{name}/SKILL.md"),
            ..input(name, project)
        }
    }

    fn add_project(s: &Store, slug: &str, status: &str) {
        s.conn()
            .unwrap()
            .execute(
                "INSERT INTO projects (slug, name, path, status, added_at) VALUES (?1, ?1, ?2, ?3, ?4)",
                params![slug, format!("/x/{slug}"), status, s.now()],
            )
            .unwrap();
    }

    /// The owner's rule: a skill one project's repository keeps is offered
    /// to every project, and what a project keeps itself wins there.
    #[test]
    fn a_repository_skill_of_one_project_is_offered_to_every_project() {
        let (_h, s) = new_store();
        add_project(&s, "other", "active");
        add_project(&s, "third", "active");
        add_project(&s, "asleep", "inactive");
        let pentest = s
            .add_skill("daemon", repo_input("pentest", "other"))
            .unwrap();
        // Added by hand for one project: that project's alone, as before.
        s.add_skill("human", input("notes", "other")).unwrap();
        let shared = s.add_skill("human", input("triage", "")).unwrap();
        let names = |rows: Vec<Skill>| rows.into_iter().map(|k| k.name).collect::<Vec<_>>();

        // The worker's list: its own and the shared ones, then the others'.
        assert_eq!(names(s.skills_for("demo").unwrap()), ["triage", "pentest"]);
        assert_eq!(
            names(s.skills_for("other").unwrap()),
            ["notes", "pentest", "triage"]
        );
        assert_eq!(names(s.skills("demo").unwrap()), ["triage", "pentest"]);
        assert_eq!(names(s.skill_list("demo").unwrap()), ["triage", "pentest"]);
        // By name it is found from any project, and says whose it is.
        let seen = s.skill_for("demo", "pentest").unwrap();
        assert_eq!(seen, pentest);
        assert!(seen.borrowed_by("demo") && !seen.borrowed_by("other"));
        assert!(
            !seen.borrowed_by(""),
            "no project looking: nothing borrowed"
        );
        assert!(!shared.borrowed_by("demo"));
        assert_eq!(seen.repo_folder(), ".github/skills/pentest");
        assert_eq!(
            s.skill_offered("demo", "pentest").unwrap(),
            Some(pentest.clone())
        );
        assert_eq!(s.skill_offered("other", "pentest").unwrap(), None);
        assert_eq!(s.skill_offered("demo", "notes").unwrap(), None);
        // The name stays free in the borrowing project: it is not its own.
        assert_eq!(s.skill_in("demo", "pentest").unwrap(), None);
        assert_eq!(names(s.skills_own("demo").unwrap()), ["triage"]);
        let note = borrowed_skill_note("other", "");
        assert!(
            note.starts_with("This skill is kept by another project, other.")
                && note.contains("this project's own")
                && !note.contains("SKILL.md"),
            "{note}"
        );
        assert!(
            borrowed_skill_note("other", "passing file to the skill tool").ends_with(
                "The files it lists beside its SKILL.md are in other's repository, not in this clone: read one by passing file to the skill tool."
            )
        );
        assert!(!seen.names_support_files());

        // A project's own skill of that name takes its place there, enabled
        // or turned off; the other projects still get the repository's.
        let mine = s.add_skill("human", input("pentest", "demo")).unwrap();
        assert_eq!(s.skill_for("demo", "pentest").unwrap(), mine);
        assert_eq!(names(s.skills_for("demo").unwrap()), ["pentest", "triage"]);
        assert_eq!(
            s.skills_for("demo")
                .unwrap()
                .iter()
                .filter(|k| k.name == "pentest")
                .map(|k| k.project.as_str())
                .collect::<Vec<_>>(),
            ["demo"]
        );
        s.set_skill_status("human", &mine.id, "disabled").unwrap();
        assert_eq!(names(s.skills_for("demo").unwrap()), ["triage"]);
        assert_eq!(s.skill_offered("demo", "pentest").unwrap(), None);
        assert_eq!(names(s.skills_for("third").unwrap()), ["triage", "pentest"]);

        // Two repositories keeping one name: each project gets one of them,
        // the first project's by slug, and each keeper its own.
        let later = s
            .add_skill("daemon", repo_input("pentest", "third"))
            .unwrap();
        assert_eq!(s.skill_for("third", "pentest").unwrap(), later);
        assert_eq!(s.skill_for("other", "pentest").unwrap(), pentest);
        add_project(&s, "zulu", "active");
        assert_eq!(s.skill_for("zulu", "pentest").unwrap(), pentest);
        // A write by name does not pick one of the two: it asks for the id.
        let err = s
            .skill_to_change("zulu", "pentest")
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("pentest names") && err.contains("pass the id"),
            "{err}"
        );
        assert_eq!(s.skill_to_change("third", "pentest").unwrap(), later);
        assert_eq!(s.skill_to_change("zulu", &pentest.id).unwrap(), pentest);
        assert_eq!(names(s.skills_for("zulu").unwrap()), ["triage", "pentest"]);

        // Turned off at its home it is off everywhere, and the next keeper's
        // is the one offered.
        s.set_skill_status("daemon", &pentest.id, "disabled")
            .unwrap();
        assert_eq!(s.skill_for("zulu", "pentest").unwrap(), later);
        s.set_skill_status("daemon", &later.id, "disabled").unwrap();
        assert_eq!(names(s.skills_for("zulu").unwrap()), ["triage"]);
        assert_eq!(names(s.skills("zulu").unwrap()), ["triage"]);

        // A project that is not active offers nothing.
        s.add_skill("daemon", repo_input("dream", "asleep"))
            .unwrap();
        assert_eq!(names(s.skills_for("zulu").unwrap()), ["triage"]);
        assert_eq!(names(s.skills_for("asleep").unwrap()), ["dream", "triage"]);
        // Every row, whoever looks, when no project is named.
        assert_eq!(s.skills("").unwrap().len(), 6);
    }

    /// The files beside a repository skill are read from the branch of the
    /// project that keeps it, wherever the reader works.
    #[test]
    fn a_repository_skills_files_are_read_from_its_own_repository() {
        let (h, s) = new_store();
        let repo = h.path().join("other-repo");
        std::fs::create_dir_all(repo.join(".github/skills/pentest/references")).unwrap();
        std::fs::write(repo.join(".github/skills/pentest/SKILL.md"), "# Pentest\n").unwrap();
        std::fs::write(
            repo.join(".github/skills/pentest/references/checklist.md"),
            "1. Scope first.\n",
        )
        .unwrap();
        std::fs::write(repo.join("secret.txt"), "not a skill file\n").unwrap();
        let dir = repo.display().to_string();
        for args in [
            vec!["init", "-q", "-b", "trunk"],
            vec!["config", "user.email", "t@example.com"],
            vec!["config", "user.name", "t"],
            vec!["add", "-A", "."],
            vec!["commit", "-q", "-m", "skills"],
        ] {
            let mut full = vec!["-C", dir.as_str()];
            full.extend_from_slice(&args);
            hive_testutil::git(&full).unwrap();
        }
        // The working copy moves on; the branch is what is read.
        std::fs::write(
            repo.join(".github/skills/pentest/references/checklist.md"),
            "uncommitted\n",
        )
        .unwrap();
        s.conn()
            .unwrap()
            .execute(
                "INSERT INTO projects (slug, name, path, default_branch, added_at) VALUES ('other', 'Other', ?, 'trunk', ?)",
                params![dir, s.now()],
            )
            .unwrap();
        let k = s
            .add_skill("daemon", repo_input("pentest", "other"))
            .unwrap();
        let home = s.skill_home(&k).unwrap().unwrap();
        assert_eq!(
            (
                home.project.as_str(),
                home.branch.as_str(),
                home.folder.as_str()
            ),
            ("other", "trunk", ".github/skills/pentest")
        );
        assert_eq!(
            home.read("references/checklist.md").unwrap(),
            SkillFile::Text(b"1. Scope first.\n".to_vec())
        );
        assert_eq!(
            home.read("references").unwrap(),
            SkillFile::Folder(vec!["checklist.md".into()])
        );
        for outside in [
            "../../../secret.txt",
            "/etc/passwd",
            "",
            "references/../../x",
        ] {
            let err = home.read(outside).unwrap_err();
            assert!(err.contains("inside the skill folder"), "{outside}: {err}");
        }
        let err = home.read("missing.md").unwrap_err();
        assert_eq!(
            err,
            "missing.md: no such file under .github/skills/pentest/ in other's repository"
        );
        // A skill added here has no folder; a project without a checkout
        // says so.
        let mine = s.add_skill("human", input("mine", "")).unwrap();
        assert_eq!(s.skill_home(&mine).unwrap(), None);
        let gone = s
            .add_skill("daemon", repo_input("release", "demo"))
            .unwrap();
        let err = s
            .skill_home(&gone)
            .unwrap()
            .unwrap()
            .read("notes.md")
            .unwrap_err();
        assert_eq!(
            err,
            "demo's checkout is not on this machine, so the files beside its skills cannot be read here"
        );
    }

    #[test]
    fn scopes_status_uses_and_update() {
        let (_h, s) = new_store();
        s.conn()
            .unwrap()
            .execute(
                "INSERT INTO projects (slug, name, path, added_at) VALUES ('other', 'Other', '/x', ?)",
                [s.now()],
            )
            .unwrap();
        let g = s.add_skill("human", input("zeta", "")).unwrap();
        let d = s.add_skill("human", input("alpha", "demo")).unwrap();
        s.add_skill("human", input("gamma", "other")).unwrap();
        let names = |rows: Vec<Skill>| rows.into_iter().map(|k| k.name).collect::<Vec<_>>();
        assert_eq!(names(s.skills("").unwrap()), vec!["zeta", "alpha", "gamma"]);
        assert_eq!(names(s.skills("demo").unwrap()), vec!["zeta", "alpha"]);
        assert_eq!(names(s.skills_for("demo").unwrap()), vec!["alpha", "zeta"]);
        assert_eq!(names(s.skills_for("none").unwrap()), vec!["zeta"]);
        let off = s.set_skill_status("human", &g.id, "disabled").unwrap();
        assert_eq!(off.status, "disabled");
        assert_eq!(names(s.skills_for("demo").unwrap()), vec!["alpha"]);
        assert_eq!(names(s.skills("demo").unwrap()), vec!["zeta", "alpha"]);
        s.set_skill_status("human", &g.id, "disabled").unwrap();
        assert_eq!(actions(&s, "skill.disabled").len(), 1);
        s.set_skill_status("human", &g.id, "enabled").unwrap();
        assert_eq!(actions(&s, "skill.enabled").len(), 1);
        assert!(s.set_skill_status("human", &g.id, "gone").is_err());

        s.bump_skill_uses(&d.id).unwrap();
        s.bump_skill_uses(&d.id).unwrap();
        assert_eq!(s.skill_by_id(&d.id).unwrap().uses, 2);

        let same = s
            .update_skill("human", &d.id, SkillPatch::default())
            .unwrap();
        assert_eq!(same.uses, 2);
        assert!(actions(&s, "skill.updated").is_empty());
        let up = s
            .update_skill(
                "cinder",
                &d.id,
                SkillPatch {
                    description: Some("How to find a flaky test".into()),
                    body: Some("# alpha\n\nRun it ten times.\n".into()),
                    project: Some(String::new()),
                    ..SkillPatch::default()
                },
            )
            .unwrap();
        assert_eq!(up.description, "How to find a flaky test");
        assert_eq!(up.project, "");
        assert_eq!(up.uses, 2);
        let updated = actions(&s, "skill.updated");
        assert_eq!(updated.len(), 1);
        assert!(updated[0].1.contains("body"), "{}", updated[0].1);
        let err = s
            .update_skill(
                "human",
                &d.id,
                SkillPatch {
                    name: Some("zeta".into()),
                    ..SkillPatch::default()
                },
            )
            .unwrap_err()
            .to_string();
        assert!(err.contains("SKILL-001 already uses it"), "{err}");
    }
}
