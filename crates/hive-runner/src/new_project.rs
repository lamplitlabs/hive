//! A project started from nothing: `hive new NAME` and the console's
//! **Start a new one**. `hive init` takes a checkout that exists; this makes
//! one. In order: the folder, git with a first commit (a README and a
//! `.gitignore`), a private GitHub repository with that commit pushed when
//! the owner asks for one, the project's row, and - from the owner's own
//! words about it - the goal and a first task.
//!
//! What is refused is refused before anything is made: a name with no letter
//! or digit, a place that is no folder, that lies inside a repository, a
//! project or HIVE_HOME, a folder that is already there, words a goal may not
//! hold. A step that fails after the folder exists does not undo the project:
//! it is one line in `notes`, with the command that finishes it by hand, and
//! the project works on this machine meanwhile. Only a failure before the
//! first commit removes the folder again, and only the folder this call made.
//!
//! Such a project gets no onboarding job: there is nothing to read and no
//! check to run. Its first task carries the setup instead, and the jobs of
//! that one task may choose the stack and add the first dependencies, which
//! is otherwise the owner's decision (the worker's rule 3, the lead's and
//! the reviewer's briefs). The owner took that decision by making the
//! project; [`first_task`] is what the three briefs ask.

use serde::Serialize;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// The branch a new project starts on.
const BRANCH: &str = "main";
/// The event that records the making, on the project's slug; its detail
/// names the folder, the repository and the first task.
pub const STARTED_EVENT: &str = "project.started";
const NAME_MAX: usize = 120;
const GH_TIMEOUT: Duration = Duration::from_secs(90);
const PUSH_TIMEOUT: Duration = Duration::from_secs(120);

const GITIGNORE: &str = "\
# Files of this machine, never of the project.
.DS_Store
Thumbs.db
*.swp
.idea/
.vscode/

# Secrets stay out of the repository.
.env
.env.*
!.env.example
";

#[derive(Debug, Clone, Default)]
pub struct NewProjectInput {
    /// What the owner calls the project; the folder is named after it.
    pub name: String,
    /// The folder the project's folder is made in.
    pub place: String,
    /// What the project should be, in the owner's words; empty sets no goal
    /// and files no task.
    pub about: String,
    /// Make a private GitHub repository and push the first commit.
    pub github: bool,
    /// `OWNER/NAME`; empty takes the active gh login and the folder's name.
    pub repo: String,
    /// The project's check command, when the owner already knows it.
    pub verify: String,
    pub actor: String,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct GithubOption {
    pub available: bool,
    /// The account `gh` creates repositories as.
    pub login: String,
    /// Why not, as a sentence, when `available` is false.
    pub why: String,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct NewProjectOptions {
    /// The folder the form starts in.
    #[serde(rename = "where")]
    pub place: String,
    pub home: String,
    pub github: GithubOption,
}

#[derive(Debug, Clone, Serialize)]
pub struct GithubMade {
    pub repo: String,
    pub url: String,
    pub pushed: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct TaskRef {
    pub id: String,
    pub title: String,
}

/// What was made. The first seven fields are `hive init`'s answer, so the
/// console reads both with one type; `job` is always null here.
#[derive(Debug, Clone, Serialize)]
pub struct NewProjectResult {
    pub project: hive_store::Project,
    pub created: bool,
    pub job: Option<hive_board::Job>,
    pub job_queued: bool,
    pub environment: String,
    pub environment_record: String,
    pub store: String,
    pub folder: String,
    /// The first commit, short.
    pub commit: String,
    pub github: Option<GithubMade>,
    pub goal: bool,
    pub task: Option<TaskRef>,
    /// One sentence per step that did not go through, each with what
    /// finishes it; empty when every step did.
    pub notes: Vec<String>,
}

fn refuse(what: impl Into<String>, why: &str, fix: impl Into<String>) -> anyhow::Error {
    hive_cli::errorf(2, &what.into(), why, &fix.into()).into()
}

fn real(p: &Path) -> PathBuf {
    std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf())
}

/// The folder's name for a project called `name`: the slug a project of
/// that name gets, so the folder, the slug and the repository agree. None
/// when the name holds no letter or digit to make one from.
pub fn folder_name(name: &str) -> Option<String> {
    name.bytes()
        .any(|b| b.is_ascii_alphanumeric())
        .then(|| hive_board::slugify(name))
}

/// `OWNER/NAME` as GitHub takes it; the words say what is wrong otherwise.
fn repo_problem(repo: &str) -> Option<&'static str> {
    let Some((owner, name)) = repo.split_once('/') else {
        return Some("write it as OWNER/NAME, the account or organisation and the repository");
    };
    let plain = |s: &str, extra: &[u8]| {
        !s.is_empty()
            && !s.starts_with('-')
            && !s.starts_with('.')
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || extra.contains(&b))
    };
    if !plain(owner, b"-") {
        return Some("the owner holds letters, digits and - alone");
    }
    if !plain(name, b"-_.") || name.len() > 100 {
        return Some("the name holds letters, digits, -, _ and . alone, at most 100 of them");
    }
    None
}

/// Whether this machine can make a GitHub repository, and as whom.
pub fn github_option() -> GithubOption {
    if which::which("gh").is_err() {
        return GithubOption {
            why: "gh, GitHub's command line, is not installed on this machine.".into(),
            ..Default::default()
        };
    }
    let logins = crate::gh_auth::logins();
    let login = if logins.active.is_empty() {
        logins.accounts.first().cloned().unwrap_or_default()
    } else {
        logins.active
    };
    if login.is_empty() {
        return GithubOption {
            why: "gh is not signed in to GitHub. Run gh auth login in a terminal.".into(),
            ..Default::default()
        };
    }
    GithubOption {
        available: true,
        login,
        why: String::new(),
    }
}

/// Why `place` cannot hold a new project's folder; None when it can.
fn place_problem(s: &hive_store::Store, place: &Path) -> Option<(String, &'static str)> {
    let shown = place.display();
    if place.starts_with(real(Path::new(&s.home))) {
        return Some((
            format!("{shown} is inside Hive's own folder"),
            "HIVE_HOME holds the store and the runner's clones; a project lives outside it",
        ));
    }
    for p in s.projects(false).unwrap_or_default() {
        if !p.path.is_empty() && place.starts_with(real(Path::new(&p.path))) {
            return Some((
                format!("{shown} belongs to the project {}", p.slug),
                "a project is a repository of its own, not a folder inside another project",
            ));
        }
    }
    // `--git-dir` answers wherever git finds a repository: in a work tree,
    // inside its `.git` folder and in a bare one, where `--show-toplevel`
    // says "this operation must be run in a work tree".
    let git = |args: &[&str]| {
        crate::util::git_timeout(&place.display().to_string(), Duration::from_secs(10), args)
    };
    if git(&["rev-parse", "--git-dir"]).ok() {
        let top = git(&["rev-parse", "--show-toplevel"]);
        let dir = git(&["rev-parse", "--absolute-git-dir"]);
        let named = [top, dir]
            .into_iter()
            .find(|r| r.ok() && !r.stdout.trim().is_empty())
            .map(|r| r.stdout.trim().to_string())
            .unwrap_or_else(|| shown.to_string());
        return Some((
            format!("{shown} is inside the repository {named}"),
            "a project is a repository of its own, and git does not keep one repository inside another",
        ));
    }
    None
}

/// What a program said, fit for a note the owner reads: tokens and keys
/// taken out first, so a cut never leaves half of one, then one short line.
fn said(text: &str, limit: usize) -> String {
    let clean = crate::executor::redact_tokens(&hive_cred::redact(text, &[]));
    crate::run::squeeze(&clean, limit)
}

/// Where the form starts: beside the project added last whose parent folder
/// can hold a new one, else `home`.
fn start_place(s: &hive_store::Store, home: &str) -> String {
    let mut projects = s.projects(true).unwrap_or_default();
    projects.sort_by(|a, b| b.added_at.cmp(&a.added_at));
    projects
        .iter()
        .filter(|p| !p.path.is_empty() && p.slug != hive_store::COMMONS_SLUG)
        .filter_map(|p| Path::new(&p.path).parent().map(real))
        .find(|dir| dir.is_dir() && dir.parent().is_some() && place_problem(s, dir).is_none())
        .map(|dir| dir.display().to_string())
        .unwrap_or_else(|| home.to_string())
}

/// What the console's form starts from.
pub fn options(s: &hive_store::Store) -> NewProjectOptions {
    let home = crate::util::home_dir();
    NewProjectOptions {
        place: start_place(s, &home),
        home,
        github: github_option(),
    }
}

/// The owner's git identity, when git on this machine knows one: the first
/// commit of the owner's project is the owner's. Read from the global
/// config, which Hive's own git commands leave out.
fn owner_identity() -> Option<(String, String)> {
    let get = |key: &str| {
        let out = std::process::Command::new(hive_gitenv::git_program())
            .args(["config", "--global", "--get", key])
            .output()
            .ok()?;
        let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
        (out.status.success() && !text.is_empty()).then_some(text)
    };
    Some((get("user.name")?, get("user.email")?))
}

/// git init, the two files and the first commit in `folder`, which exists
/// and is empty. Returns the commit, short.
fn first_commit(folder: &str, name: &str, about: &str) -> Result<String, String> {
    let git = |step: &str, args: &[&str]| -> Result<String, String> {
        let r = crate::util::git_timeout(folder, Duration::from_secs(60), args);
        if r.ok() {
            Ok(r.stdout.trim().to_string())
        } else {
            Err(format!(
                "git {step}: {}",
                crate::run::squeeze(&format!("{} {}", r.stderr, r.err.unwrap_or_default()), 200)
            ))
        }
    };
    git("init", &["init", "-q", "-b", BRANCH])?;
    let readme = if about.is_empty() {
        format!("# {name}\n")
    } else {
        format!("# {name}\n\n{about}\n")
    };
    for (file, text) in [("README.md", readme.as_str()), (".gitignore", GITIGNORE)] {
        std::fs::write(Path::new(folder).join(file), text).map_err(|e| format!("{file}: {e}"))?;
    }
    git("add", &["add", "-A"])?;
    let (who, mail) = owner_identity().unwrap_or_else(|| ("hive".into(), "hive@hive.local".into()));
    // Never signed: a signing key that asks (a password manager, a hardware
    // key) would stop the console's request on a prompt nobody sees.
    git(
        "commit",
        &[
            "-c",
            &format!("user.name={who}"),
            "-c",
            &format!("user.email={mail}"),
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-q",
            "-m",
            &format!("Start {name}"),
        ],
    )?;
    git("rev-parse", &["rev-parse", "--short", "HEAD"])
}

/// `gh repo create` for `repo` from the checkout at `folder`, which gets the
/// remote `origin`. Nothing is pushed here: the push is git's, with the
/// credential every later push of the daemon uses.
fn create_repository(folder: &str, repo: &str) -> Result<(), String> {
    let argv: Vec<String> = [
        "gh",
        "repo",
        "create",
        repo,
        "--private",
        "--source",
        folder,
        "--remote",
        "origin",
    ]
    .iter()
    .map(|a| a.to_string())
    .collect();
    let mut env = crate::proc::environ();
    env.push("GH_PROMPT_DISABLED=1".into());
    match crate::proc::run_group(
        &hive_bus::CancellationToken::new(),
        &argv,
        folder,
        &env,
        &[],
        GH_TIMEOUT,
    ) {
        Err(e) => Err(said(&e.to_string(), 240)),
        Ok(out) if out.timeout => Err(format!(
            "gh did not answer within {}s",
            GH_TIMEOUT.as_secs()
        )),
        Ok(out) if out.exit_code != 0 => Err(said(&format!("{} {}", out.stderr, out.stdout), 240)),
        Ok(_) => Ok(()),
    }
}

/// Pushes the first commit to the upstream `gh` set, the way the daemon
/// pushes every later branch, and points the branch at it. A push that
/// works here is a delivery that will work; one that fails says what the
/// daemon's pushes will need too.
fn first_push(s: &hive_store::Store, folder: &str) -> Result<(), String> {
    let Some(up) = crate::forge::upstream_of(folder, BRANCH) else {
        return Err("gh made the repository and set no remote named origin".into());
    };
    let (env, cleanup, why) = crate::forge::remote_credential_env(s, folder.to_string(), &up.url);
    if !why.is_empty() {
        cleanup("", &[]);
        return Err(format!("the push credential could not be read: {why}"));
    }
    let spec = format!("refs/heads/{BRANCH}:refs/heads/{BRANCH}");
    let (pushed, https) = crate::forge::git_upstream_said(
        folder,
        PUSH_TIMEOUT,
        &env,
        &up.url,
        &["push", &up.url, &spec],
    );
    cleanup("", &[]);
    if !pushed.ok() {
        let words = format!("{} {}", pushed.stderr, pushed.stdout);
        return Err(format!(
            "the push {}: {}{}",
            crate::forge::failed_after(https.as_deref()),
            said(&words, 200),
            crate::forge::auth_fix(&up, &env, &words)
        ));
    }
    // A push to a url moves no tracking ref; set what `git push -u` would.
    let git = |args: &[&str]| crate::util::git_timeout(folder, Duration::from_secs(10), args);
    let head = git(&["rev-parse", "HEAD"]).stdout.trim().to_string();
    git(&["update-ref", &up.upstream_ref, &head]);
    git(&["config", &format!("branch.{BRANCH}.remote"), &up.remote]);
    git(&[
        "config",
        &format!("branch.{BRANCH}.merge"),
        &format!("refs/heads/{BRANCH}"),
    ]);
    Ok(())
}

/// The first task's title and brief: the owner's words, what a project with
/// no code needs before anything else, and the proof a reviewer checks.
fn first_task_text(name: &str, slug: &str, about: &str) -> (String, String) {
    let mut title = format!("Build the first version of {name}");
    // A task's title is at most 200 bytes; a long name in another script
    // is cut, never the task refused.
    while title.len() > 200 {
        title.pop();
    }
    let brief = format!(
        "{about}\n\n\
This project was started from nothing: its checkout holds a README and a .gitignore and no code yet. This task builds the first working version of what the owner describes above.\n\n\
What the first version needs:\n\
- The stack. Use the one the description names. When it names none, choose a common, well supported one that fits, and say in the README which one and why, in two sentences. The owner decided, when making the project, that the jobs of this one task may choose the stack and add the project's first dependencies with its own package manager, lockfile included. That is not a decision to send back. Every later dependency change is the owner's decision as usual. Take versions that have been out for some days (most package managers can resolve as of a date): the owner's release-age rule (`hive settings get dependencies.min_release_age_days`) holds a branch whose lockfile adds a younger one until it is old enough.\n\
- A check: one command that builds the project and runs its tests, with at least one real test of the first feature.\n\
- The environment recipe, so that later jobs get the tools and the dependencies: `hive env set --project {slug} --file recipe.md` with the tool pins, the setup lines and `suggested_check:` naming that command. The recipe lives in the store, never in the checkout.\n\
- A README that says how to run the project and how to check it.\n\n\
Proof:\n\
- a fresh clone builds and passes the check after the recipe's setup lines and nothing else\n\
- `hive env show --project {slug}` names the tools, the setup lines and the suggested check\n\
- the README says how to run the project and how to run its check\n"
    );
    (title, brief)
}

/// Makes the project. See the module's words for the order and for what a
/// failure leaves behind.
pub fn create(s: &hive_store::Store, input: &NewProjectInput) -> anyhow::Result<NewProjectResult> {
    if !hive_store::human_actor(&input.actor) {
        return Err(refuse(
            "Only the owner starts a new project",
            "it makes a folder on this machine and may publish a repository under the owner's GitHub account",
            "ask the owner: Add project > Start a new one in the console, or hive new in a terminal of their own",
        ));
    }
    let name = input.name.trim();
    if name.is_empty() || name.chars().count() > NAME_MAX || name.chars().any(char::is_control) {
        return Err(refuse(
            "A new project needs a name",
            "the name is one line of at most 120 characters; the folder and the project's id are made from it",
            "hive new \"Recipe box\" --in ~/src",
        ));
    }
    let Some(folder_name) = folder_name(name) else {
        return Err(refuse(
            format!("{name:?} gives no folder name"),
            "Hive names the folder after the project, from its letters and digits (a-z, 0-9)",
            "use at least one letter or digit in the name",
        ));
    };
    let place = crate::board::expand_user(input.place.trim().to_string());
    let place = real(Path::new(&hive_store::filepath::abs(&place)?));
    if !place.is_dir() {
        return Err(refuse(
            format!("Not a directory: {}", place.display()),
            "the new project's folder is made inside a folder that exists",
            "pick a folder that exists, such as the one your other projects are in",
        ));
    }
    if let Some((what, why)) = place_problem(s, &place) {
        return Err(refuse(
            what,
            why,
            "pick a folder that is not inside a repository",
        ));
    }
    let folder = place.join(&folder_name);
    let folder_text = folder.display().to_string();
    if std::fs::symlink_metadata(&folder).is_ok() {
        return Err(refuse(
            format!("{folder_text} is already there"),
            "a new project starts in a folder of its own, and Hive writes into nothing that exists",
            format!(
                "pick another name or place; to add what is there as a project, use hive init {folder_text}"
            ),
        ));
    }
    let about = if input.about.trim().is_empty() {
        String::new()
    } else {
        // The words become the goal, which every agent reads: what a goal
        // may not hold is said before anything is made.
        hive_goals::normalize(&input.about)?
    };
    let mut repo = input.repo.trim().to_string();
    if !input.github && !repo.is_empty() {
        return Err(refuse(
            format!("The repository {repo} was named without asking for one"),
            "a repository is made only when you say so",
            "add --github, or leave the repository out",
        ));
    }
    if input.github {
        if which::which("gh").is_err() {
            return Err(refuse(
                "gh, GitHub's command line, is not installed on this machine",
                "Hive makes the repository with gh, as the account you signed in with",
                "install gh and run gh auth login, or make the project without a GitHub repository",
            ));
        }
        if repo.is_empty() {
            let gh = github_option();
            if !gh.available {
                return Err(refuse(
                    gh.why.trim_end_matches('.'),
                    "Hive makes the repository with gh, as the account you signed in with",
                    "run gh auth login, or make the project without a GitHub repository",
                ));
            }
            repo = format!("{}/{folder_name}", gh.login);
        }
        if let Some(problem) = repo_problem(&repo) {
            return Err(refuse(
                format!("{repo:?} is not a repository name"),
                problem,
                "name it like you/recipe-box",
            ));
        }
    }

    // The last thing asked before anything is made: a store that takes no
    // write now (another process holds it, the home is read-only) would
    // otherwise be found out with the folder and the repository there.
    hive_board::store_writable(s, "hive new")?;

    // From here on things exist. `create_dir` fails on a folder that
    // appeared meanwhile, so what a failure below removes is this call's.
    std::fs::create_dir(&folder).map_err(|e| {
        refuse(
            format!("Could not make {folder_text}: {e}"),
            "Hive makes the folder as the user it runs as",
            "pick a place you can write to",
        )
    })?;
    let commit = match first_commit(&folder_text, name, &about) {
        Ok(sha) => sha,
        Err(why) => {
            let _ = std::fs::remove_dir_all(&folder);
            return Err(refuse(
                format!("Could not start git in {folder_text}: {why}"),
                "the folder was removed again; nothing else was made",
                "check that git runs on this machine: git --version",
            ));
        }
    };
    // The folder as a command takes it: a place such as `My Projects` is
    // quoted, so every line below can be pasted as it stands.
    let quoted = crate::util::shell_quote(&folder_text);
    let mut notes = Vec::new();
    let mut github = None;
    if input.github {
        let url = format!("{}/{repo}", crate::gitapp::endpoint().web);
        match create_repository(&folder_text, &repo) {
            Err(why) => notes.push(format!(
                "The GitHub repository {repo} was not made: {why}. The project works on this machine meanwhile. To add it later, run: gh repo create {repo} --private --source {quoted} --remote origin --push"
            )),
            Ok(()) => {
                let pushed = first_push(s, &folder_text);
                if let Err(why) = &pushed {
                    notes.push(format!(
                        "The repository {repo} was made, but the first commit was not pushed: {why}. Until it is there, no pull request can open. Push it yourself: git -C {quoted} push -u origin {BRANCH}"
                    ));
                }
                github = Some(GithubMade {
                    repo: repo.clone(),
                    url,
                    pushed: pushed.is_ok(),
                });
            }
        }
    }
    let (project, created) = hive_board::register_project(
        s,
        &folder_text,
        name,
        "",
        false,
        input.verify.trim(),
        &input.actor,
        "",
    )
    .map_err(|e| {
        // Everything made so far is named: the owner decides what stays.
        let there = match &github {
            Some(g) if g.pushed => format!(
                "the folder, its first commit and the private repository {} with that commit are there",
                g.repo
            ),
            Some(g) => format!(
                "the folder, its first commit and the private repository {} are there",
                g.repo
            ),
            None => "the folder and its first commit are there".to_string(),
        };
        refuse(
            format!(
                "{folder_text} was made, but not added as a project: {}",
                first_line(&e.to_string())
            ),
            &format!("{there}, and are yours to keep or remove"),
            format!(
                "to add the folder as it is, run hive init {quoted}; then give the project its goal and a task"
            ),
        )
    })?;
    let slug = project.slug.clone();
    let mut goal = false;
    let mut task = None;
    if !about.is_empty() {
        match hive_goals::set(s, &slug, &about, &input.actor) {
            Ok(_) => goal = true,
            Err(e) => notes.push(format!(
                "The goal was not set from your words: {}. Set it on the project's Overview, or with hive goal set --project {slug}",
                first_line(&e.to_string())
            )),
        }
        let (title, brief) = first_task_text(name, &slug, &about);
        match hive_tasks::new(s, &slug, &title, &brief, 0, &input.actor) {
            Ok(t) => {
                task = Some(TaskRef {
                    id: t.id,
                    title: t.title,
                })
            }
            Err(e) => notes.push(format!(
                "The first task was not filed: {}. Give the project a task yourself when you are ready",
                first_line(&e.to_string())
            )),
        }
    }
    // Straight after the task, and never an error: everything is made by
    // now, and the three briefs read the first task from this event
    // ([`first_task`]). Without it the task works under the usual rule.
    if let Err(e) = s.event(
        &input.actor,
        STARTED_EVENT,
        &slug,
        serde_json::json!({
            "path": folder_text,
            "commit": commit,
            "github": github.as_ref().map(|g| g.repo.clone()).unwrap_or_default(),
            "pushed": github.as_ref().is_some_and(|g| g.pushed),
            "goal": goal,
            "task": task.as_ref().map(|t| t.id.clone()).unwrap_or_default(),
        }),
    ) {
        notes.push(format!(
            "Hive could not record how the project was started: {}. Its first task then works under the usual rule: choosing the stack and adding a dependency are decisions its jobs bring to you",
            first_line(&e.to_string())
        ));
    }
    // The row as it stands now: registration read the remote before the
    // push set the branch's upstream, and the goal came after it.
    let project = s.project(&slug).ok().flatten().unwrap_or(project);
    Ok(NewProjectResult {
        project,
        created,
        job: None,
        job_queued: false,
        environment: String::new(),
        environment_record: String::new(),
        store: s.path.clone(),
        folder: folder_text,
        commit,
        github,
        goal,
        task,
        notes,
    })
}

fn first_line(text: &str) -> String {
    text.lines().next().unwrap_or_default().trim().to_string()
}

/// The first task of `slug`, when the project was started from nothing and
/// that task is still open: the one task whose jobs may choose the stack
/// and add the first dependencies. None for every other project, and once
/// the task is done or cancelled.
pub fn first_task(s: &hive_store::Store, slug: &str) -> Option<String> {
    let conn = s.conn().ok()?;
    let started = crate::util::must_one(
        &conn,
        "SELECT detail FROM events WHERE subject = ? AND action = ? ORDER BY seq DESC LIMIT 1",
        &[&slug, &STARTED_EVENT],
    );
    if started.0.is_empty() {
        return None;
    }
    let detail: serde_json::Value = serde_json::from_str(&started.str("detail")).ok()?;
    let id = detail.get("task")?.as_str()?.to_string();
    if id.is_empty() {
        return None;
    }
    let task = crate::util::must_one(
        &conn,
        "SELECT status FROM tasks WHERE id = ? AND project = ?",
        &[&id, &slug],
    );
    let open = !task.0.is_empty() && !matches!(task.str("status").as_str(), "done" | "cancelled");
    open.then_some(id)
}

/// Whether a job with this `source` is one of the first task's jobs.
pub fn first_task_job(s: &hive_store::Store, slug: &str, source: &str) -> bool {
    match (hive_store::task_source_id(source), first_task(s, slug)) {
        (Some(id), Some(first)) => id == first,
        _ => false,
    }
}

/// The section of the lead's brief about the first task; empty when the
/// project has none open.
pub(crate) fn lead_note(s: &hive_store::Store, slug: &str) -> String {
    let Some(id) = first_task(s, slug) else {
        return String::new();
    };
    format!(
        "## A project started from nothing\n\n\
{id} is the first task of a project the owner had Hive make from an empty folder: the checkout holds a README and no code. The owner decided then that the jobs of this one task may choose the stack (the one the task names, else a common one that fits) and add the first dependencies. Do not send that decision back and do not ask for a decision record for it: queue the task's jobs at Tier 1 under `--source task:{id}` (`task:{id}:<label>` for a second one), and have the first job set up the stack, the check and the environment recipe before anything is built on them. Every other real decision, and every dependency change after this task, is the owner's as usual.\n\n"
    )
}

/// The lines a review of one of the first task's pull requests reads below
/// its brief; None for every other pull request.
pub(crate) fn review_note(
    s: &hive_store::Store,
    slug: &str,
    task: &str,
    job: &str,
) -> Option<String> {
    let first = first_task(s, slug)?;
    let of_first = if !task.is_empty() {
        task == first
    } else {
        let conn = s.conn().ok()?;
        let row = crate::util::must_one(&conn, "SELECT source FROM jobs WHERE id = ?", &[&job]);
        !row.0.is_empty() && hive_store::task_source_id(&row.str("source")) == Some(first.as_str())
    };
    of_first.then(|| {
        format!(
            "This pull request belongs to {first}, the first task of a project the owner had Hive make from an empty folder. The owner decided then that this task's jobs may choose the stack and add the project's first dependencies, with their lockfile: that choice alone is no reason to hand the pull request to the owner. Read what it adds as you read any change - the packages are the well known ones their names say, nothing is fetched from an address in the code, no script runs on install that the task does not need - and hand it over when one of them is not."
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_helpers::{new_store, run, serial};

    const ABOUT: &str = "A web app where a family keeps its recipes and prints a shopping list.";

    fn input(place: &Path, name: &str) -> NewProjectInput {
        NewProjectInput {
            name: name.into(),
            place: place.display().to_string(),
            about: ABOUT.into(),
            actor: hive_store::HUMAN_AGENT.into(),
            ..Default::default()
        }
    }

    fn count(s: &hive_store::Store, sql: &str) -> i64 {
        s.conn().unwrap().query_row(sql, [], |r| r.get(0)).unwrap()
    }

    /// A `gh` on PATH that writes its arguments down and, for `repo
    /// create`, does what gh does to the checkout: adds the remote `origin`,
    /// here a bare repository beside it. `fail` makes it refuse instead.
    fn fake_gh(fail: &str) -> (tempfile::TempDir, hive_testutil::SetenvGuard, PathBuf) {
        let bin = tempfile::tempdir().unwrap();
        let bare = bin.path().join("remote.git");
        run(
            bin.path(),
            &["git", "init", "-q", "--bare", "-b", BRANCH, "remote.git"],
        );
        let script = format!(
            "#!/bin/sh\necho \"$@\" >> '{log}'\nif [ -n '{fail}' ]; then echo '{fail}' >&2; exit 1; fi\nsrc=''; prev=''\nfor a in \"$@\"; do [ \"$prev\" = --source ] && src=\"$a\"; prev=\"$a\"; done\ngit -C \"$src\" remote add origin '{bare}'\n",
            log = bin.path().join("gh.log").display(),
            bare = bare.display(),
        );
        let gh = bin.path().join("gh");
        std::fs::write(&gh, script).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&gh, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let path = hive_testutil::setenv(
            "PATH",
            format!(
                "{}:{}",
                bin.path().display(),
                std::env::var("PATH").unwrap_or_default()
            ),
        );
        (bin, path, bare)
    }

    #[test]
    fn a_new_project_gets_a_folder_a_first_commit_a_goal_and_a_first_task() {
        let _serial = serial();
        let s = new_store();
        let top = tempfile::tempdir().unwrap();
        let place = real(top.path());
        let made = create(&s, &input(&place, "Recipe box")).unwrap();

        let folder = place.join("recipe-box");
        assert_eq!(made.folder, folder.display().to_string());
        assert_eq!(
            run(&folder, &["git", "rev-list", "--count", "HEAD"]).trim(),
            "1"
        );
        assert_eq!(
            run(&folder, &["git", "branch", "--show-current"]).trim(),
            BRANCH
        );
        assert_eq!(run(&folder, &["git", "status", "--porcelain"]).trim(), "");
        let readme = std::fs::read_to_string(folder.join("README.md")).unwrap();
        assert_eq!(readme, format!("# Recipe box\n\n{ABOUT}\n"));
        assert!(folder.join(".gitignore").is_file());

        assert!(made.created);
        assert_eq!(made.project.slug, "recipe-box");
        assert_eq!(made.project.name, "Recipe box");
        assert_eq!(made.project.default_branch, BRANCH);
        assert!(made.github.is_none());
        assert_eq!(made.notes, Vec::<String>::new());
        // No onboarding job: there is nothing to read in an empty checkout.
        assert!(made.job.is_none());
        assert_eq!(
            count(
                &s,
                "SELECT count(*) FROM jobs WHERE project = 'recipe-box' AND kind = 'onboard'"
            ),
            0
        );

        assert!(made.goal);
        let goal = hive_goals::get(&s, "recipe-box").unwrap();
        assert_eq!((goal.text.as_str(), goal.source.as_str()), (ABOUT, "owner"));
        let task = made.task.expect("the first task");
        assert_eq!(task.title, "Build the first version of Recipe box");
        let (filed, revisions) = hive_tasks::get(&s, &task.id).unwrap();
        assert_eq!(filed.created_by, hive_store::HUMAN_AGENT);
        let brief = &revisions[0].brief;
        assert!(brief.starts_with(ABOUT), "{brief}");
        assert!(brief.contains("may choose the stack"), "{brief}");
        assert_eq!(
            hive_tasks::proof::items_of_briefs([brief.as_str()]).len(),
            3
        );

        assert_eq!(first_task(&s, "recipe-box"), Some(task.id.clone()));
        assert!(first_task_job(
            &s,
            "recipe-box",
            &format!("task:{}:setup", task.id)
        ));
        assert!(!first_task_job(&s, "recipe-box", "task:TASK-999"));
        assert!(lead_note(&s, "recipe-box").contains(&task.id));
        assert!(review_note(&s, "recipe-box", &task.id, "").is_some());
        assert!(review_note(&s, "recipe-box", "TASK-999", "").is_none());
        // Once the task is done the allowance is gone.
        hive_tasks::cancel(&s, &task.id, "not now", hive_store::HUMAN_AGENT).unwrap();
        assert_eq!(first_task(&s, "recipe-box"), None);
        assert_eq!(lead_note(&s, "recipe-box"), "");
    }

    #[test]
    fn without_words_the_project_has_no_task_and_keeps_the_generated_goal() {
        let _serial = serial();
        let s = new_store();
        let top = tempfile::tempdir().unwrap();
        let mut i = input(&real(top.path()), "Scratch pad");
        i.about = "  ".into();
        let made = create(&s, &i).unwrap();
        assert!(!made.goal);
        assert!(made.task.is_none());
        assert_eq!(made.notes, Vec::<String>::new());
        assert_eq!(
            hive_goals::get(&s, "scratch-pad").unwrap().source,
            "generated"
        );
        assert_eq!(first_task(&s, "scratch-pad"), None);
        let readme = std::fs::read_to_string(top.path().join("scratch-pad/README.md")).unwrap();
        assert_eq!(readme, "# Scratch pad\n");
    }

    #[test]
    fn what_is_refused_is_refused_before_anything_is_made() {
        let _serial = serial();
        let s = new_store();
        let top = tempfile::tempdir().unwrap();
        let place = real(top.path());
        let entries = |dir: &Path| std::fs::read_dir(dir).unwrap().count();
        let refused = |i: NewProjectInput| create(&s, &i).unwrap_err().to_string();

        assert!(refused(input(&place, "  ")).starts_with("A new project needs a name"));
        assert!(refused(input(&place, "\u{98df}\u{8c31}")).contains("gives no folder name"));
        assert!(refused(input(&place.join("nowhere"), "A")).starts_with("Not a directory"));
        let mut agent = input(&place, "A");
        agent.actor = "aurora".into();
        assert!(refused(agent).starts_with("Only the owner"));
        let mut private = input(&place, "A");
        private.about = "Reads the keys in ~/.ssh/id_rsa".into();
        assert!(refused(private).starts_with("Invalid project goal"));
        let mut unasked = input(&place, "A");
        unasked.repo = "acme/a".into();
        assert!(refused(unasked).contains("without asking for one"));
        assert_eq!(entries(&place), 0, "nothing was made");

        // A folder that is there, a repository and a project are left alone.
        std::fs::create_dir(place.join("taken")).unwrap();
        assert!(refused(input(&place, "Taken")).contains("is already there"));
        let repo = place.join("repo");
        std::fs::create_dir(&repo).unwrap();
        run(&repo, &["git", "init", "-q", "-b", BRANCH]);
        let inside = refused(input(&repo, "Inner"));
        assert!(inside.contains("is inside the repository"), "{inside}");
        // Also where git finds a repository and no work tree: its `.git`
        // folder, and a bare one.
        let in_git = refused(input(&repo.join(".git"), "Inner"));
        assert!(in_git.contains("is inside the repository"), "{in_git}");
        run(
            &place,
            &["git", "init", "-q", "--bare", "-b", BRANCH, "bare.git"],
        );
        let in_bare = refused(input(&place.join("bare.git"), "Inner"));
        assert!(in_bare.contains("is inside the repository"), "{in_bare}");
        let made = create(&s, &input(&place, "First")).unwrap();
        let again = refused(input(Path::new(&made.folder), "Second"));
        assert!(again.contains("belongs to the project first"), "{again}");
        let home = refused(input(Path::new(&s.home), "Third"));
        assert!(home.contains("inside Hive's own folder"), "{home}");
        assert_eq!(count(&s, "SELECT count(*) FROM projects"), 1);
    }

    #[test]
    fn with_github_the_repository_is_made_and_the_first_commit_pushed() {
        let _serial = serial();
        let _env = hive_testutil::env_lock();
        let s = new_store();
        let (bin, _path, bare) = fake_gh("");
        let top = tempfile::tempdir().unwrap();
        let place = real(top.path());
        let mut i = input(&place, "Recipe box");
        i.github = true;
        i.repo = "acme/recipe-box".into();
        let made = create(&s, &i).unwrap();
        assert_eq!(made.notes, Vec::<String>::new());

        let folder = place.join("recipe-box");
        let calls = std::fs::read_to_string(bin.path().join("gh.log")).unwrap();
        assert_eq!(
            calls.trim(),
            format!(
                "repo create acme/recipe-box --private --source {} --remote origin",
                folder.display()
            )
        );
        let github = made.github.expect("the repository");
        assert_eq!(github.repo, "acme/recipe-box");
        assert_eq!(github.url, "https://github.com/acme/recipe-box");
        assert!(github.pushed);
        let head = run(&folder, &["git", "rev-parse", "HEAD"]);
        assert_eq!(
            run(
                &bare,
                &["git", "rev-parse", &format!("refs/heads/{BRANCH}")]
            ),
            head
        );
        // The branch follows the repository, as after `git push -u`.
        assert_eq!(run(&folder, &["git", "rev-parse", "@{upstream}"]), head);
        assert_eq!(made.project.remote, bare.display().to_string());
    }

    #[test]
    fn a_github_step_that_fails_leaves_a_working_project_and_says_what_to_run() {
        let _serial = serial();
        let _env = hive_testutil::env_lock();
        let s = new_store();
        let (_bin, _path, _bare) = fake_gh("GraphQL: Name already exists on this account");
        let top = tempfile::tempdir().unwrap();
        let place = real(top.path());
        let mut i = input(&place, "Recipe box");
        i.github = true;
        i.repo = "acme/recipe-box".into();
        let made = create(&s, &i).unwrap();

        assert!(made.github.is_none());
        assert_eq!(made.notes.len(), 1, "{:?}", made.notes);
        let note = &made.notes[0];
        assert!(
            note.contains("Name already exists on this account"),
            "{note}"
        );
        assert!(
            note.contains(&format!(
                "gh repo create acme/recipe-box --private --source {} --remote origin --push",
                crate::util::shell_quote(&made.folder)
            )),
            "{note}"
        );
        // The project is whole without it.
        assert_eq!(made.project.remote, "");
        assert!(made.goal && made.task.is_some());
        assert!(s.project("recipe-box").unwrap().is_some());
    }

    #[test]
    fn a_store_that_takes_no_write_is_refused_before_anything_is_made() {
        let _serial = serial();
        let s = new_store();
        let top = tempfile::tempdir().unwrap();
        let place = real(top.path());
        // Another process holds the store's write lock.
        let other = rusqlite::Connection::open(&s.path).unwrap();
        other.execute_batch("BEGIN IMMEDIATE").unwrap();
        let refused = create(&s, &input(&place, "Recipe box"))
            .unwrap_err()
            .to_string();
        other.execute_batch("ROLLBACK").unwrap();
        assert!(
            refused.contains("locked by another hive process"),
            "{refused}"
        );
        assert!(refused.contains("then run hive new again"), "{refused}");
        assert_eq!(
            std::fs::read_dir(&place).unwrap().count(),
            0,
            "nothing was made"
        );
        // Once the store is free the same request goes through.
        create(&s, &input(&place, "Recipe box")).unwrap();
    }

    #[test]
    fn a_note_gives_a_command_that_can_be_pasted_and_holds_no_token() {
        let _serial = serial();
        let _env = hive_testutil::env_lock();
        let s = new_store();
        let token = "ghp_abcdefghijklmnopqrstuvwxyz0123456789";
        let (_bin, _path, _bare) = fake_gh(&format!("HTTP 401: Bad credentials for {token}"));
        let top = tempfile::tempdir().unwrap();
        let place = real(top.path()).join("My Projects");
        std::fs::create_dir(&place).unwrap();
        let mut i = input(&place, "Recipe box");
        i.github = true;
        i.repo = "acme/recipe-box".into();
        let made = create(&s, &i).unwrap();

        assert_eq!(made.notes.len(), 1, "{:?}", made.notes);
        let note = &made.notes[0];
        // The folder's name holds a space: quoted, the line runs as it is.
        assert!(
            note.contains(&format!(
                "--source '{}' --remote origin --push",
                made.folder
            )),
            "{note}"
        );
        assert!(note.contains("Bad credentials for [redacted]"), "{note}");
        assert!(!note.contains("ghp_"), "{note}");
    }

    #[test]
    fn a_push_that_fails_keeps_the_repository_and_says_how_to_push() {
        let _serial = serial();
        let _env = hive_testutil::env_lock();
        let s = new_store();
        let (_bin, _path, bare) = fake_gh("");
        // gh made the repository; by the time git pushes it does not answer.
        std::fs::remove_dir_all(&bare).unwrap();
        let top = tempfile::tempdir().unwrap();
        let mut i = input(&real(top.path()), "Recipe box");
        i.github = true;
        i.repo = "acme/recipe-box".into();
        let made = create(&s, &i).unwrap();

        let github = made.github.as_ref().expect("the repository was made");
        assert_eq!(
            (github.repo.as_str(), github.pushed),
            ("acme/recipe-box", false)
        );
        assert_eq!(made.notes.len(), 1, "{:?}", made.notes);
        let note = &made.notes[0];
        assert!(
            note.starts_with(
                "The repository acme/recipe-box was made, but the first commit was not pushed: the push "
            ),
            "{note}"
        );
        assert!(
            note.ends_with(&format!(
                "Push it yourself: git -C {} push -u origin {BRANCH}",
                crate::util::shell_quote(&made.folder)
            )),
            "{note}"
        );
        // The project, its goal and its first task are there all the same.
        assert!(made.goal && made.task.is_some());
        assert!(s.project("recipe-box").unwrap().is_some());
    }

    /// The owner's decision reaches the worker, the lead and the reviewer of
    /// the first task's work, and the work of no other task.
    #[test]
    fn the_three_briefs_carry_the_decision_for_the_first_tasks_work_alone() {
        use crate::test_helpers::TEST_NOW;
        let _serial = serial();
        let _env = hive_testutil::env_lock();
        let s = new_store();
        let top = tempfile::tempdir().unwrap();
        let made = create(&s, &input(&real(top.path()), "Recipe box")).unwrap();
        let first = made.task.expect("the first task").id;
        let other = hive_tasks::new(
            &s,
            "recipe-box",
            "Add a search box",
            "search by ingredient",
            0,
            hive_store::HUMAN_AGENT,
        )
        .unwrap()
        .id;
        let project = crate::board::project_by_slug(&s.conn().unwrap(), "recipe-box".into());

        // The worker's rule 3.
        let worker = |task: &str| {
            let mut job = crate::util::Row::new();
            job.insert("id", serde_json::json!("job-first"));
            job.insert("kind", serde_json::json!("task"));
            job.insert("tier", serde_json::json!(1));
            job.insert("title", serde_json::json!("Build it"));
            job.insert("brief", serde_json::json!("do it"));
            job.insert("source", serde_json::json!(format!("task:{task}")));
            crate::test_helpers_completion::must_write_brief(crate::brief::BriefOpts {
                job,
                project: project.clone(),
                agent: "aurora".into(),
                clone: "/clone".into(),
                minutes: 30,
                store: Some((*s).clone()),
                now: TEST_NOW.into(),
                ..Default::default()
            })
        };
        let allowed = "this task's jobs may choose the stack";
        let usual = "never touch credentials, never install packages.";
        let brief = worker(&first);
        assert!(brief.contains(allowed) && !brief.contains(usual), "{brief}");
        let brief = worker(&other);
        assert!(brief.contains(usual) && !brief.contains(allowed), "{brief}");

        // The lead's sitting.
        let lines =
            crate::lead::tend_lead(&s, "recipe-box".into(), TEST_NOW.into(), "daemon".into());
        let sittings = crate::util::must_rows(
            &s.conn().unwrap(),
            "SELECT brief FROM jobs WHERE kind = ?",
            &[&crate::lead::LEAD_KIND],
        );
        assert_eq!(sittings.len(), 1, "{lines:?}");
        assert!(
            sittings[0].str("brief").contains(&format!(
                "## A project started from nothing\n\n{first} is the first task"
            )),
            "{}",
            sittings[0].str("brief")
        );

        // The review of a pull request: named by its task, or by its job.
        let (job, _) = crate::jobs::add_job(
            &s,
            "recipe-box".into(),
            "task".into(),
            "Build it".into(),
            "do it".into(),
            1,
            0,
            format!("task:{first}"),
            hive_store::HUMAN_AGENT.into(),
            true,
        )
        .unwrap();
        let review = |number: i64, task: &str, job: &str| {
            let pr = crate::review::OpenPr {
                number,
                title: "Add the app".into(),
                task: task.into(),
                job: job.into(),
                ..Default::default()
            };
            crate::review::queue_review(
                &s,
                &project,
                &pr,
                &crate::review::PrView::default(),
                &[],
                TEST_NOW,
            )
            .unwrap()
            .str("brief")
        };
        let said = format!("This pull request belongs to {first}, the first task of a project");
        assert!(review(7, &first, "").contains(&said));
        assert!(review(8, "", &job.str("id")).contains(&said));
        assert!(!review(9, &other, "").contains("the first task of a project"));

        // A first task that is done ends it, as a cancelled one does.
        hive_tasks::set_status(&s, &first, "done", hive_store::HUMAN_AGENT).unwrap();
        assert_eq!(first_task(&s, "recipe-box"), None);
        let brief = worker(&first);
        assert!(brief.contains(usual) && !brief.contains(allowed), "{brief}");
        assert!(!review(10, &first, "").contains("the first task of a project"));
    }

    #[test]
    fn hive_new_is_the_owners_and_a_named_repository_asks_for_github() {
        use crate::test_helpers_provider::invoke;
        let _serial = serial();
        let _env = hive_testutil::env_lock();
        let s = new_store();
        // The tests run inside a session or a job as often as not: this
        // test is the owner's terminal.
        let _markers: Vec<_> = hive_store::RUN_MARKERS
            .iter()
            .map(|key| hive_testutil::setenv(key, ""))
            .collect();
        let (bin, _path, _bare) = fake_gh("");
        let top = tempfile::tempdir().unwrap();
        let place = real(top.path());
        let at = place.display().to_string();

        {
            let _job = hive_testutil::setenv("HIVE_JOB", "job-1");
            let (out, err, code) = invoke(&s, "new", "", &["Recipe box", "--in", &at]);
            assert_eq!((code, out.as_str()), (2, ""), "{err}");
            assert!(err.starts_with("hive: new is the owner's"), "{err}");
            assert!(err.contains("HIVE_JOB is set"), "{err}");
        }
        let (_, err, code) = invoke(&s, "new", "", &["Recipe", "box", "--in", &at]);
        assert_eq!(code, 2, "{err}");
        assert!(err.starts_with("hive new takes one NAME"), "{err}");
        assert_eq!(
            std::fs::read_dir(&place).unwrap().count(),
            0,
            "nothing was made"
        );

        // --repo alone asks for the repository.
        let (out, err, code) = invoke(
            &s,
            "new",
            "",
            &[
                "Recipe box",
                "--in",
                &at,
                "--about",
                ABOUT,
                "--repo",
                "acme/recipe-box",
            ],
        );
        assert_eq!(code, 0, "{err}");
        let calls = std::fs::read_to_string(bin.path().join("gh.log")).unwrap();
        assert!(
            calls.starts_with("repo create acme/recipe-box --private "),
            "{calls}"
        );
        for want in [
            format!(
                "made {} (branch {BRANCH}, first commit ",
                place.join("recipe-box").display()
            ),
            "made the private repository acme/recipe-box and pushed the first commit: https://github.com/acme/recipe-box".to_string(),
            "registered project recipe-box".to_string(),
            "set the goal from your words".to_string(),
            "filed TASK-".to_string(),
        ] {
            assert!(out.contains(&want), "missing {want:?} in:\n{out}");
        }
    }

    #[test]
    fn the_form_starts_beside_the_newest_project_or_at_home() {
        let _serial = serial();
        let s = new_store();
        assert_eq!(start_place(&s, "/home/owner"), "/home/owner");
        let top = tempfile::tempdir().unwrap();
        let place = real(top.path());
        create(&s, &input(&place, "First")).unwrap();
        assert_eq!(start_place(&s, "/home/owner"), place.display().to_string());
        // A project whose parent folder is itself a repository offers no
        // place for a new one: the form falls back to the home folder.
        let s = new_store();
        let outer = tempfile::tempdir().unwrap();
        run(outer.path(), &["git", "init", "-q", "-b", BRANCH]);
        let inner = outer.path().join("inner");
        std::fs::create_dir(&inner).unwrap();
        run(&inner, &["git", "init", "-q", "-b", BRANCH]);
        hive_board::register_project(
            &s,
            &inner.display().to_string(),
            "",
            "",
            false,
            "",
            hive_store::HUMAN_AGENT,
            "",
        )
        .unwrap();
        assert_eq!(start_place(&s, "/home/owner"), "/home/owner");
    }

    #[test]
    fn a_repository_name_is_owner_and_name() {
        assert_eq!(repo_problem("acme/recipe-box"), None);
        assert_eq!(repo_problem("a-b/c.d_e"), None);
        for bad in [
            "recipe-box",
            "/x",
            "acme/",
            "ac me/x",
            "acme/x y",
            "-a/x",
            "acme/.x",
            "a/b/c",
        ] {
            assert!(repo_problem(bad).is_some(), "{bad}");
        }
        assert_eq!(folder_name("Recipe box!").as_deref(), Some("recipe-box"));
        assert_eq!(folder_name("?!"), None);
    }
}
