//! The one rule every push of Hive's follows on an https url when the
//! credential it holds is an ssh key: git offers a key over ssh only, so an
//! upstream cloned over https (`https://github.com/OWNER/REPO`) never sees
//! the key and the push fails with `could not read Username for
//! 'https://github.com': terminal prompts disabled`, however good the key
//! is. When that is all git says, the command is made once more against
//! the url's ssh form, where the key counts.
//!
//! The daemon's own pushes and fetches (`hive-runner`'s `forge`), the push
//! a paired machine makes with the key the brain leased it (`hive-hand`)
//! and the probe `hive cred set` runs before it saves a key all read the
//! url, git's answer and the repository's config through these functions
//! ([`ssh_form`], [`credential_asked`], [`asks_as_given`]), so the three
//! cannot drift apart. They read strictly, because a push must never go
//! anywhere but where the url points.

/// GitHub's web address: the forge whose ssh form is known, and the one a
/// caller names unless a test points it at its own server.
pub const GITHUB_WEB: &str = "https://github.com";

/// The ssh form of an https url on the forge whose web address is `web`
/// ([`GITHUB_WEB`] outside tests): `https://github.com/OWNER/REPO`, with
/// `.git` or without, is `git@github.com:OWNER/REPO.git`. None for anything
/// else. Git ends the host at the first `/`, `?` or `#`, so
/// `https://HOST?@github.com/OWNER/REPO` goes to HOST while a reader that
/// looks past the `@` sees GitHub. So the url must be the forge's own
/// address, one `/` and the two names, with nothing else in it - no user, no
/// port, no query, no fragment, no further path - and the names hold
/// letters, digits, `.`, `_` and `-` alone.
pub fn ssh_form(web: &str, url: &str) -> Option<String> {
    let path = url
        .strip_prefix(web.trim_end_matches('/'))?
        .strip_prefix('/')?;
    let (owner, repo) = path.strip_suffix(".git").unwrap_or(path).split_once('/')?;
    let plain = |name: &str| {
        !name.is_empty()
            && !name.starts_with('-')
            && name.bytes().any(|b| b != b'.')
            && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
    };
    let host = git_host(web)?;
    (plain(owner) && plain(repo)).then(|| format!("git@{host}:{owner}/{repo}.git"))
}

/// The host of `web`, without a user or a port: where its ssh lives.
fn git_host(web: &str) -> Option<String> {
    let rest = web
        .strip_prefix("https://")
        .or_else(|| web.strip_prefix("http://"))?;
    let authority = rest.split('/').next().unwrap_or_default();
    let host = authority.rsplit('@').next().unwrap_or(authority);
    let host = host.split(':').next().unwrap_or(host);
    (!host.is_empty()
        && host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".-".contains(&b)))
    .then(|| host.to_string())
}

/// Whether all git said (`said`, its stderr) is that the forge at `web`
/// asked for a credential git had none to give: its last line is `fatal:
/// could not read Username for 'https://github.com': terminal prompts
/// disabled`, and before it stands at most its notice that the forge sent
/// it to another address of the forge's (`warning: redirecting to
/// https://github.com/...`).
///
/// One such line among others proves nothing, because the host git
/// reached writes part of what git prints: a server's error comes out as
/// `fatal: remote error:` and the server's own words, line breaks
/// included, so a host can end git's answer with this very line. And the
/// host is not always the url's: the repository's own config may send the
/// url elsewhere (`url.*.insteadOf`), and a server may redirect it. An
/// answer of nothing but these lines is git's own, about the forge. Words
/// that name no address, another address, or the address with the
/// repository's path (`credential.useHttpPath`) are not that answer.
pub fn credential_asked(web: &str, said: &str) -> bool {
    let web = web.trim_end_matches('/');
    let asked = format!("fatal: could not read Username for '{web}': terminal prompts disabled");
    let redirected = format!("warning: redirecting to {web}/");
    let mut lines = said.lines().filter(|line| !line.trim().is_empty());
    lines.next_back().is_some_and(|last| last == asked)
        && lines.all(|line| line.starts_with(&redirected))
}

/// The forge's web address a hand and `hive cred set` read urls against:
/// [`GITHUB_WEB`], unless `HIVE_FORGE_WEB` names another (a test's git
/// server). The daemon reads its own from the GitHub App endpoint. Another
/// address changes only which urls have an ssh form; that form keeps the
/// url's host, so no push is sent anywhere the url does not point.
pub fn web() -> String {
    std::env::var("HIVE_FORGE_WEB")
        .ok()
        .map(|w| w.trim().trim_end_matches('/').to_string())
        .filter(|w| !w.is_empty())
        .unwrap_or_else(|| GITHUB_WEB.to_string())
}

/// How long [`asks_as_given`] waits for git: it reads the config and calls
/// nobody, so ten seconds are only a bound for a git that hangs.
pub const ASKS_AS_GIVEN_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

/// Whether git in `repo` asks `url` as it is given, and not another the
/// repository's own config puts in its place (`url.*.insteadOf`): what `git
/// ls-remote --get-url` answers, which reads the config and calls nobody.
/// It runs with the environment the command it guards ran with
/// ([`crate::env`] and then `env`, the push's own variables), so it reads
/// the config that command read, and it is given up after
/// [`ASKS_AS_GIVEN_TIMEOUT`]: no answer is no. A host such a url is sent to
/// could send git on to the forge, and the forge's question would then be
/// git's whole answer although the command went elsewhere first. The
/// daemon's pushes, a hand's push and the probe of `hive cred set` all ask
/// this one function.
pub fn asks_as_given(repo: &str, env: &[String], url: &str) -> bool {
    use std::io::Read;
    let mut vars = crate::env();
    vars.extend(env.iter().filter(|kv| !crate::hook_var(kv)).cloned());
    let mut cmd = std::process::Command::new(crate::git_program());
    cmd.args([
        "-c",
        "core.fsmonitor=false",
        "-C",
        repo,
        "ls-remote",
        "--get-url",
        url,
    ])
    .env_clear()
    .envs(vars.into_iter().filter_map(|kv| {
        kv.split_once('=')
            .map(|(k, v)| (k.to_string(), v.to_string()))
    }))
    .stdin(std::process::Stdio::null())
    .stdout(std::process::Stdio::piped())
    .stderr(std::process::Stdio::null());
    let Ok(mut child) = cmd.spawn() else {
        return false;
    };
    let start = std::time::Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if start.elapsed() < ASKS_AS_GIVEN_TIMEOUT => {
                std::thread::sleep(std::time::Duration::from_millis(10))
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return false;
            }
        }
    };
    let mut out = String::new();
    if let Some(mut stdout) = child.stdout.take() {
        let _ = stdout.read_to_string(&mut out);
    }
    status.success() && out.trim() == url
}

/// The url to make a failed git command again against with an ssh key, or
/// None to leave it where it failed: when all git said (`said`) is that
/// the forge ([`web`]) asked for a credential git had none to give
/// ([`credential_asked`]), `url` has an ssh form ([`ssh_form`]) and git in
/// `repo`, with the command's `env`, asks `url` as it is given
/// ([`asks_as_given`]).
pub fn ssh_retry_url(repo: &str, env: &[String], url: &str, said: &str) -> Option<String> {
    let web = web();
    if !credential_asked(&web, said) {
        return None;
    }
    let ssh = ssh_form(&web, url)?;
    asks_as_given(repo, env, url).then_some(ssh)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ssh_form_keeps_to_the_forge_the_url_names() {
        assert_eq!(
            ssh_form(GITHUB_WEB, "https://github.com/owner/repo").as_deref(),
            Some("git@github.com:owner/repo.git")
        );
        assert_eq!(
            ssh_form("http://127.0.0.1:8080/", "http://127.0.0.1:8080/o/r.git").as_deref(),
            Some("git@127.0.0.1:o/r.git")
        );
        for url in [
            "https://github.com//repo",
            "https://github.com/owner/",
            "https://example.org?@github.com/owner/repo",
            "https://github.com.example.org/owner/repo",
        ] {
            assert_eq!(ssh_form(GITHUB_WEB, url), None, "{url}");
        }
    }

    /// A url the repository's config puts another in place of is not asked
    /// as given; one it leaves alone is. The push's own variables are read:
    /// a config they name decides too. The test's own git runs with a clean
    /// environment ([`hive_testutil::git_env`]), not the inherited one: an
    /// absolute `GIT_DIR` from the caller (or one another test of this crate
    /// left set) would send `git init` and the insteadOf line to that
    /// repository instead of the temp one.
    #[test]
    fn asks_as_given_reads_the_config_the_command_reads() {
        // another test of this crate points PATH elsewhere while it holds this lock
        let _guard = hive_testutil::env_lock();
        let dir = tempfile::tempdir().expect("temp dir");
        let repo = dir.path().join("repo");
        std::fs::create_dir_all(&repo).expect("repo dir");
        let repo = repo.to_str().expect("utf-8 path");
        // The caller's repository, named by an absolute GIT_DIR it exported
        // (a hook's, say); put back when the test ends, pass or fail.
        let callers = dir.path().join("callers.git");
        struct Restore(Option<std::ffi::OsString>);
        impl Drop for Restore {
            fn drop(&mut self) {
                match self.0.take() {
                    Some(v) => unsafe { std::env::set_var("GIT_DIR", v) },
                    None => unsafe { std::env::remove_var("GIT_DIR") },
                }
            }
        }
        let _restore = Restore(std::env::var_os("GIT_DIR"));
        unsafe { std::env::set_var("GIT_DIR", &callers) };
        let env = hive_testutil::git_env();
        let git = |args: &[&str]| {
            let ok = std::process::Command::new(crate::git_program())
                .args(["-C", repo])
                .args(args)
                .env_clear()
                .envs(env.iter().filter_map(|kv| kv.split_once('=')))
                .status()
                .expect("git")
                .success();
            assert!(ok, "git {args:?}");
        };
        git(&["init", "-q"]);
        assert!(!callers.exists(), "git init wrote to the caller's GIT_DIR");
        let url = "https://github.com/owner/repo";
        assert!(asks_as_given(repo, &[], url));
        let other = dir.path().join("other.config");
        std::fs::write(
            &other,
            "[url \"https://example.org/\"]\n\tinsteadOf = https://github.com/\n",
        )
        .expect("config");
        let env = [
            "GIT_CONFIG_COUNT=1".to_string(),
            "GIT_CONFIG_KEY_0=include.path".to_string(),
            format!("GIT_CONFIG_VALUE_0={}", other.display()),
        ];
        assert!(
            !asks_as_given(repo, &env, url),
            "the push's env names a config"
        );
        git(&[
            "config",
            "url.https://example.org/.insteadOf",
            "https://github.com/",
        ]);
        assert!(!asks_as_given(repo, &[], url));
        assert!(!asks_as_given(&format!("{repo}/missing"), &[], url));
        assert!(
            !callers.exists(),
            "the insteadOf line went to the caller's GIT_DIR"
        );
    }

    #[test]
    fn only_the_forges_own_request_counts() {
        let asked =
            "fatal: could not read Username for 'https://github.com': terminal prompts disabled";
        assert!(credential_asked(GITHUB_WEB, asked));
        assert!(credential_asked(
            "https://github.com/",
            &format!("{asked}\n")
        ));
        assert!(!credential_asked("https://example.org", asked));
        assert!(!credential_asked(
            GITHUB_WEB,
            &format!("fatal: remote error: no\n{asked}")
        ));
    }
}
