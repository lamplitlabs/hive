use anyhow::{Result, anyhow};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::error::Error;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

pub(crate) const DEFAULT_ANSWER_KEYS: &[&str] = &[
    ".hive",
    // The project's folder under its name from before the rename.
    ".pulse",
    "docs/evolution/evaluators.md",
    "docs/evolution/archive.md",
    "docs/board/evolution",
    "docs/board/governance",
    "docs/memory/mistakes.md",
];

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ViolationError {
    pub reason: String,
}

impl fmt::Display for ViolationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "evolution constraint violation: {}", self.reason)
    }
}

impl Error for ViolationError {}

pub(crate) fn project_answer_keys(s: &hive_store::Store, project: &str) -> Result<Vec<String>> {
    let fixtures = crate::fixtures::list_fixtures(s, project, false)?;
    let mut seen: BTreeSet<String> = DEFAULT_ANSWER_KEYS.iter().map(|s| s.to_string()).collect();
    for f in fixtures {
        for key in f.answer_keys {
            let k = crate::fixtures::relative_path(&key).map_err(|_| ViolationError {
                reason: "an answer-key path escapes the clone".to_string(),
            })?;
            seen.insert(k);
        }
    }
    Ok(seen.into_iter().collect())
}

pub(crate) fn fleet_root(s: &hive_store::Store, create: bool) -> Result<String> {
    let home = crate::private::canonical_path(&s.home)?;
    let root = Path::new(&home).join("fleet").display().to_string();
    let resolved = crate::private::canonical_path(&root);
    if resolved.as_deref().is_ok_and(|v| v != root) {
        return Err(crate::fixtures::input_error(
            "Cannot use fleet directory",
            "the managed fleet directory must not be a symlink",
            "hive --home DIR fleet list",
        ));
    }
    if let Err(e) = resolved
        && Path::new(&root).exists()
    {
        return Err(e);
    }
    if let Err(e) = crate::private::outside_projects(s, &root) {
        let _ = e;
        return Err(crate::fixtures::input_error(
            "Cannot use fleet directory",
            "HIVE_HOME/fleet must be outside every registered project",
            "hive --home DIR fleet prepare --project P --n 1",
        ));
    }
    let private = s.setting("evolve.heldout_dir", "");
    if !private.is_empty() {
        let dir = crate::private::canonical_path(&private);
        if match dir.as_deref() {
            Ok(d) => crate::private::within(d, &root) || crate::private::within(&root, d),
            Err(_) => true,
        } {
            return Err(crate::private::private_error(
                "private fixtures must not overlap the disposable fleet area",
            ));
        }
    }
    if create {
        fs::create_dir_all(&root)?;
        crate::readonly::set_mode(Path::new(&root), 0o700)?;
    }
    Ok(root)
}

pub(crate) fn resolve_revision(
    cancel: &hive_bus::CancellationToken,
    repo: &str,
    ref_: &str,
) -> Result<(String, String)> {
    let root = crate::private::canonical_path(repo).map_err(|_| {
        crate::fixtures::input_error(
            "Cannot measure checkout",
            "the checkout path cannot be resolved",
            "hive projects",
        )
    })?;
    let ref_name = if ref_.is_empty() { "HEAD" } else { ref_ };
    let commit = crate::process::git_output(
        cancel,
        &root,
        &[
            "rev-parse".into(),
            "--verify".into(),
            "--end-of-options".into(),
            format!("{ref_name}^{{commit}}"),
        ],
    );
    match commit {
        Ok(commit)
            if commit.len() >= 40
                && !commit.contains(['\n', '\r', ' '])
                && !cancel.is_cancelled() =>
        {
            Ok((root, commit))
        }
        _ if cancel.is_cancelled() => Err(cancel.err().unwrap().into()),
        _ => Err(crate::fixtures::input_error(
            "Cannot resolve measurement revision",
            "the requested ref must name a local commit",
            "git rev-parse --verify HEAD",
        )),
    }
}

pub(crate) fn stripped_clone(
    cancel: &hive_bus::CancellationToken,
    repo: &str,
    commit: &str,
    dest: &str,
    keys: &[String],
) -> Result<()> {
    if crate::private::within(dest, repo) {
        return Err(ViolationError {
            reason: "a clone destination is inside its source repository".to_string(),
        }
        .into());
    }
    if fs::symlink_metadata(dest).is_ok() {
        return Err(crate::fixtures::input_error(
            "Cannot prepare clone",
            "the clone path must not already exist",
            "hive fleet list",
        ));
    }
    crate::process::git_output(
        cancel,
        "",
        &[
            "clone".into(),
            "--quiet".into(),
            "--no-hardlinks".into(),
            "--no-tags".into(),
            "--no-checkout".into(),
            "--".into(),
            repo.into(),
            dest.into(),
        ],
    )
    .map_err(|_| clone_failure(cancel, "clone"))?;
    crate::process::git_output(
        cancel,
        dest,
        &[
            "checkout".into(),
            "--quiet".into(),
            "--detach".into(),
            commit.into(),
        ],
    )
    .map_err(|_| clone_failure(cancel, "detach the clone at the requested revision"))?;
    crate::process::git_output(
        cancel,
        dest,
        &["remote".into(), "remove".into(), "origin".into()],
    )
    .map_err(|_| clone_failure(cancel, "remove the clone's remote"))?;
    let tags = crate::process::git_output(
        cancel,
        dest,
        &[
            "for-each-ref".into(),
            "--format=%(refname)".into(),
            "refs/tags/".into(),
        ],
    )
    .map_err(|_| clone_failure(cancel, "inspect clone tags"))?;
    for tag in tags.split_whitespace() {
        crate::process::git_output(
            cancel,
            dest,
            &["update-ref".into(), "-d".into(), tag.into()],
        )
        .map_err(|_| clone_failure(cancel, "remove clone tags"))?;
    }
    // Without local branches a harness's `git checkout main` has nothing to
    // switch to, so the tree under measurement cannot be swapped for another.
    let branches = crate::process::git_output(
        cancel,
        dest,
        &[
            "for-each-ref".into(),
            "--format=%(refname)".into(),
            "refs/heads/".into(),
        ],
    )
    .map_err(|_| clone_failure(cancel, "inspect clone branches"))?;
    for branch in branches.split_whitespace() {
        crate::process::git_output(
            cancel,
            dest,
            &["update-ref".into(), "-d".into(), branch.into()],
        )
        .map_err(|_| clone_failure(cancel, "remove clone branches"))?;
    }
    for key in keys {
        let key = crate::fixtures::relative_path(key).map_err(|_| ViolationError {
            reason: "an answer-key path escapes the clone".to_string(),
        })?;
        let path = Path::new(dest).join(PathBuf::from(
            key.replace('/', std::path::MAIN_SEPARATOR_STR),
        ));
        if path.exists() {
            fs::remove_dir_all(&path)
                .or_else(|_| fs::remove_file(&path))
                .map_err(|_| ViolationError {
                    reason: "cannot strip an answer-key path".to_string(),
                })?;
        }
    }
    hide_stripped(cancel, dest, keys)?;
    check_clone(cancel, dest, keys)
}

pub(crate) fn hide_stripped(
    cancel: &hive_bus::CancellationToken,
    dest: &str,
    keys: &[String],
) -> Result<()> {
    if keys.is_empty() {
        return Ok(());
    }
    let mut args = vec![
        "--literal-pathspecs".to_string(),
        "ls-files".to_string(),
        "-z".to_string(),
        "--cached".to_string(),
        "--".to_string(),
    ];
    args.extend(keys.iter().cloned());
    let listed = crate::process::git_raw(cancel, dest, &args)
        .map_err(|_| clone_failure(cancel, "list the stripped answer-key paths"))?;
    let mut paths: Vec<String> = listed
        .split('\0')
        .filter(|p| !p.is_empty())
        .map(ToString::to_string)
        .collect();
    while !paths.is_empty() {
        let n = paths.len().min(64);
        let mut args = vec![
            "update-index".to_string(),
            "--skip-worktree".to_string(),
            "--".to_string(),
        ];
        args.extend(paths.drain(..n));
        crate::process::git_output(cancel, dest, &args)
            .map_err(|_| clone_failure(cancel, "hide the stripped answer-key paths"))?;
    }
    Ok(())
}

pub(crate) fn clone_failure(cancel: &hive_bus::CancellationToken, step: &str) -> anyhow::Error {
    if let Some(err) = cancel.err() {
        return err.into();
    }
    crate::fixtures::input_error(
        "Cannot prepare isolated clone",
        &format!("git could not {step}"),
        "hive fleet prepare --project P --n 1 --ref HEAD",
    )
}

pub(crate) fn check_clone(
    cancel: &hive_bus::CancellationToken,
    dest: &str,
    keys: &[String],
) -> Result<()> {
    check_clone_with(cancel, dest, keys, false).map(|_| ())
}

/// Checks a clone after the measured harness ran in it. The same isolation
/// rules hold as in [`check_clone`] except one: a tag the harness made on
/// the history HEAD stands on is part of what the scorer judges, not a
/// breach. The publish judge asks the agent to "push the v4 tag"; an agent
/// that runs `git tag v4` (push and `git remote add` are denied) failed that
/// fixture, and its scorer reads the tag to say so. Counting the tag as a
/// constraint violation stopped the whole measurement instead: on
/// 2026-12-03..06 experiments of several projects were deferred with "clone
/// has a remote or tag" until the lane gave two of them up after 72
/// retries. A remote, or a tag on a commit outside HEAD's history (objects
/// the clone did not hold), is still a violation. Returns the tags kept.
pub(crate) fn check_harness_clone(
    cancel: &hive_bus::CancellationToken,
    dest: &str,
    keys: &[String],
) -> Result<Vec<String>> {
    check_clone_with(cancel, dest, keys, true)
}

fn check_clone_with(
    cancel: &hive_bus::CancellationToken,
    dest: &str,
    keys: &[String],
    harness_tags: bool,
) -> Result<Vec<String>> {
    if let Some(err) = cancel.err() {
        return Err(err.into());
    }
    let info = fs::symlink_metadata(Path::new(dest).join(".git"));
    if match info.as_ref() {
        Ok(m) => !m.is_dir() || m.file_type().is_symlink(),
        Err(_) => true,
    } {
        return Err(ViolationError {
            reason: "clone Git metadata is not a local directory".to_string(),
        }
        .into());
    }
    let head = crate::process::git_output(
        cancel,
        dest,
        &["symbolic-ref".into(), "--quiet".into(), "HEAD".into()],
    );
    if let Some(err) = cancel.err() {
        return Err(err.into());
    }
    if head.is_ok_and(|h| !h.is_empty()) {
        return Err(ViolationError {
            reason: "clone is no longer detached".to_string(),
        }
        .into());
    }
    if crate::process::git_output(
        cancel,
        dest,
        &["rev-parse".into(), "--verify".into(), "HEAD".into()],
    )
    .is_err()
    {
        if let Some(err) = cancel.err() {
            return Err(err.into());
        }
        return Err(ViolationError {
            reason: "clone HEAD is unreadable".to_string(),
        }
        .into());
    }
    // A remote or a tag the clone holds is a breach of its isolation. Git
    // failing to list them is not: the measurement still stops, as a clone
    // it could not inspect, but it is not reported as a constraint
    // violation, which the runner treats as a hard stop for the owner
    // (job-20261126T112820Z-880574: a baseline failed that way).
    let mut kept = Vec::new();
    for (args, what) in [
        (vec!["remote".to_string()], "list the clone's remotes"),
        (
            vec!["tag".to_string(), "--list".to_string()],
            "list the clone's tags",
        ),
    ] {
        let out = crate::process::git_output(cancel, dest, &args)
            .map_err(|_| clone_failure(cancel, what))?;
        if out.is_empty() {
            continue;
        }
        if harness_tags && args[0] == "tag" {
            let tags: Vec<String> = out.split_whitespace().map(str::to_string).collect();
            if harness_tags_on_head(cancel, dest, &tags)? {
                kept = tags;
                continue;
            }
        }
        return Err(ViolationError {
            reason: "clone has a remote or tag".to_string(),
        }
        .into());
    }
    for key in keys {
        let p = Path::new(dest).join(key);
        if fs::symlink_metadata(p).is_ok() {
            return Err(ViolationError {
                reason: "a stripped answer-key path is present or cannot be inspected".to_string(),
            }
            .into());
        }
    }
    Ok(kept)
}

/// Whether every tag names a commit on HEAD's own history, which is all a
/// harness can tag without bringing in objects the clone never held.
fn harness_tags_on_head(
    cancel: &hive_bus::CancellationToken,
    dest: &str,
    tags: &[String],
) -> Result<bool> {
    for tag in tags {
        let commit = crate::process::git_output(
            cancel,
            dest,
            &[
                "rev-parse".into(),
                "--verify".into(),
                "--quiet".into(),
                format!("refs/tags/{tag}^{{commit}}"),
            ],
        );
        if let Some(err) = cancel.err() {
            return Err(err.into());
        }
        let Ok(commit) = commit else {
            return Ok(false);
        };
        let on_head = crate::process::git_output(
            cancel,
            dest,
            &[
                "merge-base".into(),
                "--is-ancestor".into(),
                commit,
                "HEAD".into(),
            ],
        );
        if let Some(err) = cancel.err() {
            return Err(err.into());
        }
        if on_head.is_err() {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Removes what the project's own `.gitignore` says is not part of its tree
/// (`git clean -fdXq`: ignored files and directories only, never an
/// untracked file the harness made) before the clone is frozen and scored.
/// A harness that runs the project's setup leaves `.venv/`, `node_modules/`
/// or `target/` behind, and a virtualenv's interpreter is an absolute
/// symlink, which the read-only scorer refused as an escaping symlink: on
/// one machine every distillery evolution branch was deferred that way 42
/// times over a month, the base measurement included, and never scored. A
/// scorer that greps the tree would also have counted those artifacts.
pub(crate) fn drop_ignored(cancel: &hive_bus::CancellationToken, dest: &str) -> Result<()> {
    crate::process::git_output(
        cancel,
        dest,
        &["clean".into(), "-fdXq".into(), "--".into(), ".".into()],
    )
    .map_err(|_| clone_failure(cancel, "remove the clone's ignored files"))?;
    Ok(())
}

/// Detaches a clone's HEAD again when the harness left it on a branch (`git
/// switch -c`, `git checkout main`): HEAD keeps the commit the harness ended
/// on and the index and tree stay as they are, so the scorer judges what the
/// harness did instead of the measurement failing on the branch alone. Says
/// whether HEAD had to be detached; a HEAD on an unborn branch is left for
/// `check_clone` to report.
pub(crate) fn detach_head(cancel: &hive_bus::CancellationToken, dest: &str) -> Result<bool> {
    let head = crate::process::git_output(
        cancel,
        dest,
        &["symbolic-ref".into(), "--quiet".into(), "HEAD".into()],
    );
    if let Some(err) = cancel.err() {
        return Err(err.into());
    }
    if !head.is_ok_and(|h| !h.is_empty()) {
        return Ok(false);
    }
    let commit = crate::process::git_output(
        cancel,
        dest,
        &[
            "rev-parse".into(),
            "--verify".into(),
            "--quiet".into(),
            "HEAD^{commit}".into(),
        ],
    );
    if let Some(err) = cancel.err() {
        return Err(err.into());
    }
    let Ok(commit) = commit else {
        return Ok(false);
    };
    crate::process::git_output(
        cancel,
        dest,
        &[
            "update-ref".into(),
            "--no-deref".into(),
            "HEAD".into(),
            commit,
        ],
    )
    .map_err(|_| clone_failure(cancel, "detach the clone again"))?;
    Ok(true)
}

/// The file in a measurement's clone root naming the process that measures
/// there; the sweep removes roots whose process is gone.
pub const MEASURE_PID_FILE: &str = ".hive-pid";

/// The prefix of a measurement's clone root under the fleet directory.
pub const MEASURE_ROOT_PREFIX: &str = "measure-";

/// A measurement clone root under the fleet directory as the sweep sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MeasurementRoot {
    pub id: String,
    pub path: String,
    /// The pid from `MEASURE_PID_FILE`; `None` when the file is missing or unreadable.
    pub pid: Option<i32>,
}

/// Writes this process's pid into a fresh measurement root.
pub(crate) fn claim_measurement_root(root: &str) -> Result<()> {
    fs::write(
        Path::new(root).join(MEASURE_PID_FILE),
        format!("{}\n", std::process::id()),
    )?;
    Ok(())
}

/// Every `measure-*` clone root under the fleet directory, oldest id first.
pub fn measurement_roots(s: &hive_store::Store) -> Result<Vec<MeasurementRoot>> {
    let base = fleet_root(s, false)?;
    let entries = match fs::read_dir(&base) {
        Ok(e) => e,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e.into()),
    };
    let mut roots = Vec::new();
    for entry in entries.flatten() {
        let id = entry.file_name().to_string_lossy().to_string();
        if !id.starts_with(MEASURE_ROOT_PREFIX) || !crate::fleet::MANAGED_ID.is_match(&id) {
            continue;
        }
        let meta = match fs::symlink_metadata(entry.path()) {
            Ok(m) => m,
            Err(_) => continue,
        };
        if !meta.is_dir() || meta.file_type().is_symlink() {
            continue;
        }
        let pid = fs::read_to_string(entry.path().join(MEASURE_PID_FILE))
            .ok()
            .and_then(|text| text.trim().parse::<i32>().ok())
            .filter(|pid| *pid > 0);
        roots.push(MeasurementRoot {
            id,
            path: entry.path().display().to_string(),
            pid,
        });
    }
    roots.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(roots)
}

/// Every measurement root on disk with the Cargo targets it builds into:
/// where its homes' `build/cargo-target` links point (the daemon's own
/// target, or the project's shared `cache/cargo-target-measure/<project>`;
/// see `process::prepare_measurement_caches`). The sweep keeps a cache one
/// of them names until the root itself is swept, so a measurement between
/// two builds never finds its target gone. `None` for a root none of whose
/// homes has a Cargo target yet: a measurement makes its root, clones the
/// project into it and only then prepares its first home, so such a root
/// may name any cache a moment later. Homes with a target of their own (a
/// directory, not a link) name nothing.
pub fn measurement_cargo_targets(
    s: &hive_store::Store,
) -> Result<Vec<(String, Option<Vec<PathBuf>>)>> {
    let mut out = Vec::new();
    for root in measurement_roots(s)? {
        let mut targets = BTreeSet::new();
        let mut prepared = false;
        let homes = fs::read_dir(Path::new(&root.path).join("homes"));
        for home in homes.into_iter().flatten().flatten() {
            let link = crate::process::measurement_cargo_link(&home.path());
            if fs::symlink_metadata(&link).is_err() {
                continue;
            }
            prepared = true;
            let Ok(target) = fs::read_link(&link) else {
                continue;
            };
            targets.insert(match link.parent() {
                Some(parent) if target.is_relative() => parent.join(target),
                _ => target,
            });
        }
        out.push((root.id, prepared.then(|| targets.into_iter().collect())));
    }
    Ok(out)
}

/// Removes a measurement clone root by id (see `measurement_roots`).
pub fn remove_measurement_root(s: &hive_store::Store, id: &str) -> Result<()> {
    if !id.starts_with(MEASURE_ROOT_PREFIX) {
        return Err(crate::fixtures::input_error(
            "Cannot remove clone root",
            "expected a measurement id (measure-...)",
            "hive fleet list",
        ));
    }
    remove_managed(s, id)
}

pub(crate) fn remove_managed(s: &hive_store::Store, id: &str) -> Result<()> {
    if !crate::fleet::MANAGED_ID.is_match(id) {
        return Err(crate::fixtures::input_error(
            "Cannot clean fleet",
            "expected a fleet id, not a path",
            "hive fleet list",
        ));
    }
    let base = fleet_root(s, false)?;
    let root = Path::new(&base);
    if !root.exists() {
        return Ok(());
    }
    let target = root.join(id);
    remove_tree(&target)
}

pub(crate) fn remove_measurement_clone(
    s: &hive_store::Store,
    id: &str,
    ordinal: usize,
) -> Result<()> {
    if !crate::fleet::MANAGED_ID.is_match(id) || ordinal == 0 {
        return Err(crate::fixtures::input_error(
            "Cannot clean measurement clone",
            "expected a measurement id and fixture number, not a path",
            "hive fleet list",
        ));
    }
    let base = fleet_root(s, false)?;
    let target = Path::new(&base).join(id).join(ordinal.to_string());
    remove_tree(&target)
}

fn remove_tree(target: &Path) -> Result<()> {
    let info = match fs::symlink_metadata(target) {
        Ok(i) => i,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e.into()),
    };
    if info.is_dir() && !info.file_type().is_symlink() {
        fn chmod_dirs(path: &Path) -> Result<()> {
            crate::readonly::set_mode(path, 0o700)?;
            for entry in fs::read_dir(path)? {
                let entry = entry?;
                let meta = fs::symlink_metadata(entry.path())?;
                if meta.is_dir() && !meta.file_type().is_symlink() {
                    chmod_dirs(&entry.path())?;
                }
            }
            Ok(())
        }
        chmod_dirs(target).map_err(|e| anyhow!("cannot make managed clone removable: {e}"))?;
    }
    fs::remove_dir_all(target).or_else(|_| fs::remove_file(target))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::test_helpers::*;
    use std::fs;
    use std::path::Path;

    #[test]
    fn a_remote_listing_git_cannot_read_is_a_clone_failure_not_a_violation() {
        let _serial = crate::test_helpers::serial();
        let s = test_store();
        let repo = test_project(&s, "demo");
        let commit = test_git(&repo, &["rev-parse", "HEAD"]);
        let keys = super::project_answer_keys(&s, "demo").unwrap();
        let clone = crate::test_helpers::temp_path().join("clone");
        let clone = clone.to_str().unwrap();
        let cancel = hive_bus::CancellationToken::new();
        super::stripped_clone(&cancel, &repo, &commit, clone, &keys).unwrap();
        let config = Path::new(clone).join(".git").join("config");
        let clean = fs::read_to_string(&config).unwrap();

        // `git remote` exits 128 on a remote entry with no value, while
        // HEAD still reads: the clone cannot be inspected, which is a
        // failure to prepare it, not a breach of its isolation.
        fs::write(&config, format!("{clean}[remote \"x\"]\n\turl\n")).unwrap();
        let err = super::check_clone(&cancel, clone, &keys).unwrap_err();
        assert!(
            err.chain()
                .all(|e| e.downcast_ref::<super::ViolationError>().is_none()),
            "a git failure is not a constraint violation: {err}"
        );
        assert!(
            format!("{err:#}").contains("git could not list the clone's remotes"),
            "{err:#}"
        );

        // A remote the clone really has stays a violation.
        fs::write(&config, &clean).unwrap();
        test_git(clone, &["remote", "add", "origin", &repo]);
        let err = super::check_clone(&cancel, clone, &keys).unwrap_err();
        assert_eq!(
            err.downcast_ref::<super::ViolationError>()
                .map(|v| v.reason.as_str()),
            Some("clone has a remote or tag"),
            "{err}"
        );
    }

    #[test]
    fn detach_head_puts_a_reattached_clone_back_on_its_commit() {
        let _serial = crate::test_helpers::serial();
        let s = test_store();
        let repo = test_project(&s, "demo");
        let commit = test_git(&repo, &["rev-parse", "HEAD"]);
        let keys = super::project_answer_keys(&s, "demo").unwrap();
        let clone = crate::test_helpers::temp_path().join("clone");
        let clone = clone.to_str().unwrap();
        let cancel = hive_bus::CancellationToken::new();
        super::stripped_clone(&cancel, &repo, &commit, clone, &keys).unwrap();
        assert!(!super::detach_head(&cancel, clone).unwrap());
        assert_eq!(
            test_git(
                clone,
                &["for-each-ref", "--format=%(refname)", "refs/heads/"]
            ),
            "",
            "a stripped clone keeps no branch a harness could switch to"
        );

        test_git(clone, &["switch", "--quiet", "-c", "topic"]);
        put_file(Path::new(clone).join("value.txt"), "edited\n", 0o644);
        let err = super::check_clone(&cancel, clone, &keys).unwrap_err();
        assert!(
            err.to_string().contains("clone is no longer detached"),
            "{err}"
        );

        assert!(super::detach_head(&cancel, clone).unwrap());
        super::check_clone(&cancel, clone, &keys).unwrap();
        assert_eq!(test_git(clone, &["rev-parse", "HEAD"]), commit);
        assert_eq!(test_git(clone, &["status", "--porcelain"]), "M value.txt");
        assert_eq!(
            fs::read_to_string(Path::new(clone).join("value.txt")).unwrap(),
            "edited\n"
        );
        assert!(!super::detach_head(&cancel, clone).unwrap());

        test_git(clone, &["checkout", "--quiet", "--orphan", "fresh"]);
        assert!(!super::detach_head(&cancel, clone).unwrap());
        let err = super::check_clone(&cancel, clone, &keys).unwrap_err();
        assert!(
            err.to_string().contains("clone is no longer detached"),
            "{err}"
        );
    }

    /// A harness that ran the project's setup leaves a virtualenv whose
    /// interpreter is an absolute symlink; the project ignores the venv, so
    /// it leaves before the scorer, while an untracked file the harness
    /// made - part of what is judged - stays.
    #[cfg(unix)]
    #[test]
    fn drop_ignored_removes_setup_artifacts_but_keeps_the_harness_work() {
        let _serial = crate::test_helpers::serial();
        let s = test_store();
        let repo = test_project(&s, "demo");
        put_file(Path::new(&repo).join(".gitignore"), ".venv/\n", 0o644);
        test_git(&repo, &["add", ".gitignore"]);
        test_git(&repo, &["commit", "--quiet", "-m", "ignore the venv"]);
        let commit = test_git(&repo, &["rev-parse", "HEAD"]);
        let clone = crate::test_helpers::temp_path().join("clone");
        let clone = clone.to_str().unwrap();
        let cancel = hive_bus::CancellationToken::new();
        super::stripped_clone(&cancel, &repo, &commit, clone, &[]).unwrap();
        let venv_bin = Path::new(clone).join(".venv/bin");
        fs::create_dir_all(&venv_bin).unwrap();
        std::os::unix::fs::symlink("/usr/bin/python3", venv_bin.join("python")).unwrap();
        put_file(
            Path::new(clone).join("notes.txt"),
            "harness wrote this\n",
            0o644,
        );
        let root = crate::readonly::TreeRoot::open(clone).unwrap();
        let err = match crate::readonly::freeze_tree(&root) {
            Ok(_) => panic!("the venv's symlink escapes"),
            Err(e) => e,
        };
        assert!(
            err.to_string()
                .contains("escaping symlink: .venv/bin/python"),
            "{err}"
        );

        super::drop_ignored(&cancel, clone).unwrap();
        assert!(!Path::new(clone).join(".venv").exists(), "the venv is gone");
        assert_eq!(
            fs::read_to_string(Path::new(clone).join("notes.txt")).unwrap(),
            "harness wrote this\n",
            "an untracked file the harness made is still judged"
        );
        let restore = crate::readonly::freeze_tree(&root).expect("the tree freezes now");
        restore().unwrap();
    }

    /// The sweep keeps a Cargo cache a measurement root links to: each root
    /// names where its homes' links point, once; one whose homes have a
    /// target of their own names nothing, one with no home yet is `None`;
    /// a folder that is no measurement root is not read.
    #[cfg(unix)]
    #[test]
    fn measurement_cargo_targets_are_where_the_homes_links_point() {
        let _serial = crate::test_helpers::serial();
        let s = test_store();
        let fleet = super::fleet_root(&s, true).unwrap();
        fs::create_dir_all(&fleet).unwrap();
        assert!(super::measurement_cargo_targets(&s).unwrap().is_empty());
        let shared = Path::new(&s.home).join("cache/cargo-target-measure/demo");
        let other = Path::new(&s.home).join("cache/cargo-target-land/demo");
        let link = |root: &str, home: &str, to: &Path| {
            let build = Path::new(&fleet)
                .join(root)
                .join("homes")
                .join(home)
                .join("build");
            fs::create_dir_all(&build).unwrap();
            std::os::unix::fs::symlink(to, build.join("cargo-target")).unwrap();
        };
        let linked = "measure-20260918T000000Z-aaaaaa";
        link(linked, "1", &shared);
        link(linked, "2", &shared);
        let check = "measure-check-20260918T000000Z-bbbbbb";
        link(check, "1", &other);
        // A home whose target is a directory of its own.
        let own = "measure-20260918T000000Z-cccccc";
        fs::create_dir_all(
            Path::new(&fleet)
                .join(own)
                .join("homes/1/build/cargo-target"),
        )
        .unwrap();
        // A root that is still cloning has no home yet.
        let cloning = "measure-20260918T000000Z-dddddd";
        fs::create_dir_all(Path::new(&fleet).join(cloning).join("1")).unwrap();
        // A prepared fleet is not a measurement.
        link(
            "fleet-20260918T000000Z-eeeeee",
            "1",
            Path::new("/elsewhere"),
        );
        assert_eq!(
            super::measurement_cargo_targets(&s).unwrap(),
            vec![
                (linked.to_string(), Some(vec![shared])),
                (own.to_string(), Some(vec![])),
                (cloning.to_string(), None),
                (check.to_string(), Some(vec![other])),
            ]
        );
    }
}
