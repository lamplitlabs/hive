//! Skills: folders holding a `SKILL.md` the model loads on demand through
//! the `skill` tool. The layout is the one Claude Code, Copilot and the
//! agents.md convention share, so a repository's existing skills work as
//! they are.

use hive_provider::Tool;
use serde_json::json;
use std::fs;
use std::path::{Component, Path, PathBuf};

/// Where a clone's skills live, relative to its root, in search order:
/// `.hive/skills`, the same folder under its name from before the rename,
/// then the layouts of the other harnesses.
pub const SKILL_DIRS: &[&str] = hive_store::REPO_SKILL_DIRS;

/// The name of the tool that loads a skill.
pub const SKILL_TOOL: &str = "skill";

/// Bytes of one SKILL.md the model gets before it is cut.
pub const SKILL_BODY_LIMIT: usize = 48 * 1024;

/// Bytes of a skill's support file the model gets before it is cut.
pub const SKILL_FILE_LIMIT: usize = 64 * 1024;

/// Skills named in the tool description; the rest are counted.
pub const SKILL_LIST_LIMIT: usize = 60;

/// Support files listed under a loaded skill; the rest are counted.
pub const SKILL_FILES_LIMIT: usize = 100;

const DESCRIPTION_LIMIT: usize = 240;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Skill {
    pub name: String,
    pub description: String,
    /// The folder holding SKILL.md and its support files; empty for a
    /// skill whose body is inline.
    pub dir: PathBuf,
    /// Where the skill came from: `.claude/skills`, `~/.hive/skills`,
    /// `hive skill`.
    pub source: String,
    /// The instructions of a skill that has no folder (one from the
    /// `hive skill` registry); None reads `<dir>/SKILL.md`.
    pub body: Option<String>,
    /// The other project whose repository keeps this skill; empty for one
    /// of this project. Such a skill is a method: it is loaded under a note
    /// that says whose paths and settings it names.
    pub from: String,
    /// Where the repository keeps an inline skill, for the files beside
    /// it; None when no repository does.
    pub home: Option<hive_store::SkillHome>,
}

impl Skill {
    /// A skill whose instructions are given inline, as the `hive skill`
    /// registry keeps them.
    pub fn inline(name: &str, description: &str, body: &str, source: &str) -> Self {
        Self {
            name: name.to_string(),
            description: description.to_string(),
            dir: PathBuf::new(),
            source: source.to_string(),
            body: Some(body.to_string()),
            from: String::new(),
            home: None,
        }
    }

    /// A skill of the `hive skill` registry as a run in `project` gets it:
    /// one another project's repository keeps says so, and the files
    /// beside a repository skill are read from `home`.
    pub fn from_registry(
        k: &hive_store::Skill,
        project: &str,
        home: Option<hive_store::SkillHome>,
    ) -> Self {
        let from = if k.borrowed_by(project) {
            k.project.clone()
        } else {
            String::new()
        };
        Self {
            source: if from.is_empty() {
                REGISTRY_SOURCE.to_string()
            } else {
                format!("{REGISTRY_SOURCE}, kept by {from}")
            },
            from,
            home,
            ..Self::inline(&k.name, &k.description, &k.body, REGISTRY_SOURCE)
        }
    }
}

/// The `source` of a skill the `hive skill` registry keeps.
pub const REGISTRY_SOURCE: &str = "hive skill";

/// Reads the skills of the clone at `cwd` (every [`SKILL_DIRS`] entry) and
/// the owner's own under `<home>/skills`. The first skill of a name wins,
/// so a repository's skill shadows the owner's.
pub fn load_skills(cwd: &str, home: &str) -> Vec<Skill> {
    let root = if cwd.is_empty() {
        Path::new(".")
    } else {
        Path::new(cwd)
    };
    let mut roots: Vec<(PathBuf, String)> = SKILL_DIRS
        .iter()
        .map(|d| (root.join(d), (*d).to_string()))
        .collect();
    if !home.is_empty() {
        roots.push((Path::new(home).join("skills"), "~/.hive/skills".to_string()));
    }
    let mut out: Vec<Skill> = Vec::new();
    for (dir, source) in roots {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        let mut folders: Vec<PathBuf> = entries
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.is_dir())
            .collect();
        folders.sort();
        for folder in folders {
            let Some(skill) = read_skill(&folder, &source) else {
                continue;
            };
            if out.iter().any(|s| s.name == skill.name) {
                continue;
            }
            out.push(skill);
        }
    }
    out
}

fn read_skill(folder: &Path, source: &str) -> Option<Skill> {
    let raw = fs::read_to_string(folder.join("SKILL.md")).ok()?;
    let (front, body) = split_front_matter(&raw);
    let folder_name = folder.file_name()?.to_string_lossy().to_string();
    let mut name = front_value(front, "name").unwrap_or_default();
    if name.is_empty() {
        name = folder_name;
    }
    let mut description = front_value(front, "description").unwrap_or_default();
    if description.is_empty() {
        description = body
            .lines()
            .map(str::trim)
            .find(|l| !l.is_empty() && !l.starts_with('#'))
            .unwrap_or("")
            .to_string();
    }
    if description.chars().count() > DESCRIPTION_LIMIT {
        description = format!(
            "{}...",
            description
                .chars()
                .take(DESCRIPTION_LIMIT - 3)
                .collect::<String>()
                .trim_end()
        );
    }
    Some(Skill {
        name,
        description,
        dir: folder.to_path_buf(),
        source: source.to_string(),
        body: None,
        from: String::new(),
        home: None,
    })
}

/// Splits a leading `---` front-matter block off a Markdown file; returns
/// (front matter without the fences, body).
pub fn split_front_matter(raw: &str) -> (&str, &str) {
    let text = raw.strip_prefix('\u{feff}').unwrap_or(raw);
    let Some(rest) = text.strip_prefix("---") else {
        return ("", text);
    };
    let Some(rest) = rest
        .strip_prefix('\n')
        .or_else(|| rest.strip_prefix("\r\n"))
    else {
        return ("", text);
    };
    let mut offset = 0;
    for line in rest.split_inclusive('\n') {
        if line.trim_end() == "---" {
            let front = &rest[..offset];
            let body = &rest[offset + line.len()..];
            return (front, body);
        }
        offset += line.len();
    }
    ("", text)
}

/// The value of a top-level `key: value` line of a front-matter block,
/// quotes stripped; a `key: >` or `key: |` block folds its indented lines.
pub fn front_value(front: &str, key: &str) -> Option<String> {
    let mut lines = front.lines().peekable();
    while let Some(line) = lines.next() {
        if line.starts_with(' ') || line.starts_with('\t') {
            continue;
        }
        let Some((k, v)) = line.split_once(':') else {
            continue;
        };
        if k.trim() != key {
            continue;
        }
        let v = v.trim();
        if v == ">" || v == "|" || v == ">-" || v == "|-" {
            let mut parts = Vec::new();
            while let Some(next) = lines.peek() {
                if next.starts_with(' ') || next.starts_with('\t') {
                    parts.push(next.trim().to_string());
                    lines.next();
                } else {
                    break;
                }
            }
            return Some(parts.join(" "));
        }
        let unquoted = v
            .strip_prefix('"')
            .and_then(|s| s.strip_suffix('"'))
            .or_else(|| v.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')))
            .unwrap_or(v);
        return Some(unquoted.to_string());
    }
    None
}

/// The `skill` tool, its description naming every skill the run offers; one
/// another project's repository keeps is marked `(from <project>)`.
pub fn skill_tool(skills: &[Skill]) -> Tool {
    let mut listing: Vec<String> = skills
        .iter()
        .take(SKILL_LIST_LIMIT)
        .map(|s| {
            let name = if s.from.is_empty() {
                s.name.clone()
            } else {
                format!("{} (from {})", s.name, s.from)
            };
            if s.description.is_empty() {
                name
            } else {
                format!("{name}: {}", s.description)
            }
        })
        .collect();
    if skills.len() > SKILL_LIST_LIMIT {
        listing.push(format!(
            "... and {} more (call skill with any name to try it)",
            skills.len() - SKILL_LIST_LIMIT
        ));
    }
    Tool {
        name: SKILL_TOOL.to_string(),
        description: format!(
            "Load a skill before doing work it covers: its SKILL.md instructions come back with the list of files beside it; pass file to read one of those files.{} Skills: {}",
            if skills.iter().any(|s| !s.from.is_empty()) {
                " A skill marked (from <project>) is kept by another project: use it as a method, with this project's own paths, commands and settings."
            } else {
                ""
            },
            listing.join("; ")
        ),
        parameters: json!({"type":"object","properties":{
            "name":{"type":"string","description":"The skill to load."},
            "file":{"type":"string","description":"A support file of the skill to read instead, relative to the skill folder."}
        },"required":["name"]}),
    }
}

/// What the model gets for `skill` with `name` (and `file`): the SKILL.md
/// body and the files beside it, or one support file. `Err` carries the
/// text of a semantic failure (unknown skill, file outside the folder).
pub fn load_skill(skills: &[Skill], name: &str, file: &str) -> Result<String, String> {
    let wanted = name.trim();
    let find = |w: &str| {
        skills
            .iter()
            .find(|s| s.name == w)
            .or_else(|| skills.iter().find(|s| s.name.eq_ignore_ascii_case(w)))
    };
    // The listing marks a borrowed skill `name (from project)`; a model
    // that copies the mark still means the name. The name as given is
    // tried first: a folder's skill may be called anything.
    let unmarked = wanted
        .split_once(" (from ")
        .map(|(name, _)| name.trim_end());
    let Some(skill) = find(wanted).or_else(|| unmarked.and_then(find)) else {
        let names: Vec<&str> = skills.iter().map(|s| s.name.as_str()).collect();
        return Err(format!(
            "unknown skill {wanted:?}; available: {}",
            names.join(", ")
        ));
    };
    if let Some(body) = &skill.body {
        if !file.trim().is_empty() {
            return match &skill.home {
                Some(home) => home_file(skill, home, file.trim()),
                None => Err(format!(
                    "skill {}: a {} skill has no files beside it",
                    skill.name, skill.source
                )),
            };
        }
        let mut out = format!("skill {} ({})\n", skill.name, skill.source);
        if !skill.from.is_empty() {
            let read_file = if body.contains(hive_store::SUPPORT_FILES_LEAD) {
                "passing file to the skill tool"
            } else {
                ""
            };
            out.push_str(&hive_store::borrowed_skill_note(&skill.from, read_file));
            out.push_str("\n\n");
        }
        out.push_str(&cut(body.trim(), SKILL_BODY_LIMIT, "the skill"));
        out.push('\n');
        return Ok(out);
    }
    if !file.trim().is_empty() {
        return skill_file(skill, file.trim());
    }
    let raw = fs::read_to_string(skill.dir.join("SKILL.md"))
        .map_err(|e| format!("skill {}: read SKILL.md: {e}", skill.name))?;
    let (_, body) = split_front_matter(&raw);
    let mut out = format!(
        "skill {} ({}/{})\n{}\n",
        skill.name,
        skill.source,
        skill
            .dir
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default(),
        cut(body.trim(), SKILL_BODY_LIMIT, "SKILL.md")
    );
    let files = support_files(&skill.dir);
    if !files.is_empty() {
        out.push_str("\nFiles in this skill (pass file to read one): ");
        out.push_str(&files.join(", "));
        out.push('\n');
    }
    Ok(out)
}

fn skill_file(skill: &Skill, file: &str) -> Result<String, String> {
    let rel = Path::new(file);
    if rel.is_absolute()
        || rel
            .components()
            .any(|c| !matches!(c, Component::Normal(_) | Component::CurDir))
    {
        return Err(format!(
            "skill {}: file must be a path inside the skill folder, not {file:?}",
            skill.name
        ));
    }
    let path = skill.dir.join(rel);
    let root = fs::canonicalize(&skill.dir).unwrap_or_else(|_| skill.dir.clone());
    let real = fs::canonicalize(&path).map_err(|e| format!("skill {}: {file}: {e}", skill.name))?;
    if !real.starts_with(&root) {
        return Err(format!(
            "skill {}: {file} points outside the skill folder",
            skill.name
        ));
    }
    if real.is_dir() {
        let mut names: Vec<String> = fs::read_dir(&real)
            .map_err(|e| e.to_string())?
            .filter_map(|e| e.ok().map(|e| e.file_name().to_string_lossy().to_string()))
            .collect();
        names.sort();
        return Ok(format!("{file}/ holds: {}", names.join(", ")));
    }
    let bytes = fs::read(&real).map_err(|e| format!("skill {}: {file}: {e}", skill.name))?;
    Ok(file_text(skill, file, bytes))
}

/// One support file of an inline skill, read from the repository that
/// keeps it: the branch the registry's text was loaded from.
fn home_file(skill: &Skill, home: &hive_store::SkillHome, file: &str) -> Result<String, String> {
    match home
        .read(file)
        .map_err(|e| format!("skill {}: {e}", skill.name))?
    {
        hive_store::SkillFile::Folder(names) => Ok(format!(
            "{}/ holds: {}",
            file.trim_end_matches('/'),
            names.join(", ")
        )),
        hive_store::SkillFile::Text(bytes) => Ok(file_text(skill, file, bytes)),
    }
}

/// A support file's bytes as the model gets them: the text, cut, or a
/// line saying it is binary.
fn file_text(skill: &Skill, file: &str, bytes: Vec<u8>) -> String {
    match String::from_utf8(bytes) {
        Ok(text) if !text.contains('\0') => format!(
            "{} of skill {}\n{}",
            file,
            skill.name,
            cut(&text, SKILL_FILE_LIMIT, file)
        ),
        Ok(text) => format!("{file}: binary file, {} bytes", text.len()),
        Err(e) => format!("{file}: binary file, {} bytes", e.into_bytes().len()),
    }
}

/// Every file under a skill folder except SKILL.md, relative to the folder.
fn support_files(dir: &Path) -> Vec<String> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(entries) = fs::read_dir(&d) else {
            continue;
        };
        let mut paths: Vec<PathBuf> = entries.filter_map(|e| e.ok().map(|e| e.path())).collect();
        paths.sort();
        for p in paths {
            if p.is_dir() {
                stack.push(p);
            } else if p.file_name().is_some_and(|n| n != "SKILL.md")
                && let Ok(rel) = p.strip_prefix(dir)
            {
                out.push(rel.display().to_string());
            }
        }
    }
    out.sort();
    if out.len() > SKILL_FILES_LIMIT {
        let more = out.len() - SKILL_FILES_LIMIT;
        out.truncate(SKILL_FILES_LIMIT);
        out.push(format!("... and {more} more"));
    }
    out
}

fn cut(text: &str, limit: usize, what: &str) -> String {
    if text.len() <= limit {
        return text.to_string();
    }
    let at = text.floor_char_boundary(limit);
    format!(
        "{}\n[... {what} continues for {} more bytes ...]",
        &text[..at],
        text.len() - at
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(dir: &Path, rel: &str, content: &str) {
        let path = dir.join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }

    #[test]
    fn front_matter_split_and_values() {
        let raw = "---\nname: deploy\ndescription: \"Ship a release\"\nnotes: >\n  folded\n  text\n---\n# Deploy\nBody\n";
        let (front, body) = split_front_matter(raw);
        assert_eq!(front_value(front, "name").as_deref(), Some("deploy"));
        assert_eq!(
            front_value(front, "description").as_deref(),
            Some("Ship a release")
        );
        assert_eq!(front_value(front, "notes").as_deref(), Some("folded text"));
        assert_eq!(front_value(front, "missing"), None);
        assert_eq!(body, "# Deploy\nBody\n");
        // No front matter: the whole file is the body.
        assert_eq!(split_front_matter("# Plain\n"), ("", "# Plain\n"));
        // An unterminated block is left alone.
        assert_eq!(split_front_matter("---\nname: x\n"), ("", "---\nname: x\n"));
    }

    #[test]
    fn loads_clone_skills_before_the_owners_and_dedupes_by_name() {
        let tmp = tempfile::tempdir().unwrap();
        let clone = tmp.path().join("clone");
        let home = tmp.path().join("home");
        write(
            &clone,
            ".claude/skills/release/SKILL.md",
            "---\nname: release\ndescription: Cut a release.\n---\nSteps here.\n",
        );
        write(
            &clone,
            ".hive/skills/review/SKILL.md",
            "# Review\n\nReview a change carefully.\n",
        );
        write(&clone, ".hive/skills/empty/README.md", "no SKILL.md here\n");
        write(
            &home,
            "skills/release/SKILL.md",
            "---\nname: release\ndescription: The owner's copy.\n---\n",
        );
        write(
            &home,
            "skills/notes/SKILL.md",
            "---\nname: notes\ndescription: Keep notes.\n---\nNote well.\n",
        );
        let skills = load_skills(clone.to_str().unwrap(), home.to_str().unwrap());
        let names: Vec<&str> = skills.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["review", "release", "notes"]);
        let release = skills.iter().find(|s| s.name == "release").unwrap();
        assert_eq!(release.description, "Cut a release.");
        assert_eq!(release.source, ".claude/skills");
        let review = skills.iter().find(|s| s.name == "review").unwrap();
        assert_eq!(review.description, "Review a change carefully.");
        let notes = skills.iter().find(|s| s.name == "notes").unwrap();
        assert_eq!(notes.source, "~/.hive/skills");
        let tool = skill_tool(&skills);
        assert_eq!(tool.name, "skill");
        assert!(
            tool.description
                .contains("review: Review a change carefully.")
        );
        assert!(tool.description.contains("release: Cut a release."));
    }

    #[test]
    fn load_skill_returns_body_files_and_support_files_inside_the_folder() {
        let tmp = tempfile::tempdir().unwrap();
        let clone = tmp.path().join("clone");
        write(
            &clone,
            ".hive/skills/release/SKILL.md",
            "---\nname: release\n---\n# Release\nRun scripts/ship.sh.\n",
        );
        write(
            &clone,
            ".hive/skills/release/scripts/ship.sh",
            "#!/bin/sh\necho ship\n",
        );
        write(&clone, ".hive/skills/release/ref/notes.md", "notes\n");
        write(&clone, "secret.txt", "top secret\n");
        let skills = load_skills(clone.to_str().unwrap(), "");
        let body = load_skill(&skills, "release", "").unwrap();
        assert!(body.starts_with(
            "skill release (.hive/skills/release)\n# Release\nRun scripts/ship.sh.\n"
        ));
        assert!(body.contains(
            "Files in this skill (pass file to read one): ref/notes.md, scripts/ship.sh"
        ));
        let file = load_skill(&skills, "Release", "scripts/ship.sh").unwrap();
        assert_eq!(
            file,
            "scripts/ship.sh of skill release\n#!/bin/sh\necho ship\n"
        );
        assert_eq!(
            load_skill(&skills, "release", "scripts").unwrap(),
            "scripts/ holds: ship.sh"
        );
        let err = load_skill(&skills, "release", "../../secret.txt").unwrap_err();
        assert!(err.contains("inside the skill folder"), "{err}");
        let err = load_skill(&skills, "release", "/etc/passwd").unwrap_err();
        assert!(err.contains("inside the skill folder"), "{err}");
        let err = load_skill(&skills, "nope", "").unwrap_err();
        assert_eq!(err, "unknown skill \"nope\"; available: release");
        let err = load_skill(&skills, "release", "missing.txt").unwrap_err();
        assert!(err.contains("missing.txt"), "{err}");
    }

    #[test]
    fn long_bodies_are_cut_with_a_marker() {
        let tmp = tempfile::tempdir().unwrap();
        let clone = tmp.path().join("clone");
        let big = "x".repeat(SKILL_BODY_LIMIT + 500);
        write(
            &clone,
            ".hive/skills/big/SKILL.md",
            &format!(
                "---\nname: big\ndescription: {}\n---\n{big}\n",
                "d".repeat(400)
            ),
        );
        let skills = load_skills(clone.to_str().unwrap(), "");
        assert_eq!(skills[0].description.chars().count(), DESCRIPTION_LIMIT);
        assert!(skills[0].description.ends_with("..."));
        let body = load_skill(&skills, "big", "").unwrap();
        assert!(body.contains("[... SKILL.md continues for 500 more bytes ...]"));
    }

    #[test]
    fn inline_skills_serve_their_body_and_have_no_files() {
        let tmp = tempfile::tempdir().unwrap();
        let clone = tmp.path().join("clone");
        write(
            &clone,
            ".hive/skills/release/SKILL.md",
            "---\nname: release\ndescription: folder one\n---\nfrom the folder\n",
        );
        let mut skills = load_skills(clone.to_str().unwrap(), "");
        for k in [
            Skill::inline("release", "registry copy", "shadowed", "hive skill"),
            Skill::inline(
                "triage",
                "sort the inbox",
                "  Read every FINDING first.\n",
                "hive skill",
            ),
        ] {
            if !skills.iter().any(|s| s.name == k.name) {
                skills.push(k);
            }
        }
        assert_eq!(skills.len(), 2);
        assert_eq!(
            load_skill(&skills, "triage", "").unwrap(),
            "skill triage (hive skill)\nRead every FINDING first.\n"
        );
        assert!(
            load_skill(&skills, "release", "")
                .unwrap()
                .contains("from the folder")
        );
        let err = load_skill(&skills, "triage", "notes.md").unwrap_err();
        assert_eq!(
            err,
            "skill triage: a hive skill skill has no files beside it"
        );
        let tool = skill_tool(&skills);
        assert!(
            tool.description.contains("triage: sort the inbox"),
            "{}",
            tool.description
        );
    }

    fn registry_skill(name: &str, project: &str, origin: &str, body: &str) -> hive_store::Skill {
        hive_store::Skill {
            id: "SKILL-001".into(),
            name: name.into(),
            project: project.into(),
            description: format!("How to {name}"),
            body: body.into(),
            status: "enabled".into(),
            origin: origin.into(),
            ..hive_store::Skill::default()
        }
    }

    /// A skill another project's repository keeps is offered here as a
    /// method: the listing says whose it is, the text comes under a note
    /// that keeps this project's context, and its files are read from the
    /// repository that keeps it.
    #[test]
    fn a_skill_another_project_keeps_loads_under_a_note_and_reads_its_files_from_there() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("other-repo");
        write(&repo, ".github/skills/pentest/SKILL.md", "# Pentest\n");
        write(
            &repo,
            ".github/skills/pentest/references/checklist.md",
            "1. Scope first.\n",
        );
        let dir = repo.display().to_string();
        for args in [
            vec!["init", "-q", "-b", "main"],
            vec!["config", "user.email", "t@example.com"],
            vec!["config", "user.name", "t"],
            vec!["add", "-A", "."],
            vec!["commit", "-q", "-m", "skills"],
        ] {
            let mut full = vec!["-C", dir.as_str()];
            full.extend_from_slice(&args);
            hive_testutil::git(&full).unwrap();
        }
        let home = hive_store::SkillHome {
            project: "other".into(),
            repo: dir,
            branch: "main".into(),
            folder: ".github/skills/pentest".into(),
        };
        let body = format!(
            "# Pentest\n\nRun `src/web/scan.sh`.\n\n---\n{} under `.github/skills/pentest/`: references/checklist.md",
            hive_store::SUPPORT_FILES_LEAD
        );
        let kept = registry_skill(
            "pentest",
            "other",
            "repo:.github/skills/pentest/SKILL.md",
            &body,
        );
        let skills = vec![
            // Seen from another project: borrowed.
            Skill::from_registry(&kept, "demo", Some(home.clone())),
            // A shared one and a project's own by hand: as before.
            Skill::from_registry(
                &registry_skill("triage", "", "", "Read the inbox."),
                "demo",
                None,
            ),
            // A repository skill without files beside it.
            Skill::from_registry(
                &registry_skill(
                    "plain",
                    "other",
                    "repo:.hive/skills/plain/SKILL.md",
                    "Just steps.",
                ),
                "demo",
                None,
            ),
        ];
        assert_eq!(
            (skills[0].from.as_str(), skills[0].source.as_str()),
            ("other", "hive skill, kept by other")
        );
        assert_eq!(
            (skills[1].from.as_str(), skills[1].source.as_str()),
            ("", "hive skill")
        );
        let tool = skill_tool(&skills);
        assert!(
            tool.description
                .contains("pentest (from other): How to pentest; triage: How to triage")
                && tool
                    .description
                    .contains("A skill marked (from <project>) is kept by another project"),
            "{}",
            tool.description
        );
        let text = load_skill(&skills, "pentest", "").unwrap();
        assert_eq!(
            text,
            format!(
                "skill pentest (hive skill, kept by other)\n{}\n\n{body}\n",
                hive_store::borrowed_skill_note("other", "passing file to the skill tool")
            )
        );
        // The name as the listing marks it loads the same skill.
        assert_eq!(
            load_skill(&skills, "pentest (from other)", "").unwrap(),
            text
        );
        let plain = load_skill(&skills, "plain", "").unwrap();
        assert!(
            plain.contains("Use it as a method") && !plain.contains("SKILL.md"),
            "{plain}"
        );
        assert_eq!(
            load_skill(&skills, "triage", "").unwrap(),
            "skill triage (hive skill)\nRead the inbox.\n"
        );
        assert_eq!(
            load_skill(&skills, "pentest", "references/checklist.md").unwrap(),
            "references/checklist.md of skill pentest\n1. Scope first.\n"
        );
        assert_eq!(
            load_skill(&skills, "pentest", "references").unwrap(),
            "references/ holds: checklist.md"
        );
        let err = load_skill(&skills, "pentest", "../../../README.md").unwrap_err();
        assert!(err.contains("inside the skill folder"), "{err}");
        // A skill that lists no files: the repository answers for a path.
        let no_folder = hive_store::SkillHome {
            folder: ".hive/skills/plain".into(),
            ..home.clone()
        };
        let plain_with_home = Skill::from_registry(
            &registry_skill(
                "plain",
                "other",
                "repo:.hive/skills/plain/SKILL.md",
                "Just steps.",
            ),
            "demo",
            Some(no_folder),
        );
        let err = load_skill(&[plain_with_home], "plain", "notes.md").unwrap_err();
        assert_eq!(
            err,
            "skill plain: notes.md: no such file under .hive/skills/plain/ in other's repository"
        );
        // In its own project the same skill is not a borrowed one.
        let own = Skill::from_registry(&kept, "other", Some(home));
        assert_eq!((own.from.as_str(), own.source.as_str()), ("", "hive skill"));
        assert_eq!(
            load_skill(&[own], "pentest", "").unwrap(),
            format!("skill pentest (hive skill)\n{body}\n")
        );
    }
}
