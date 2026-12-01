//! Computer use (ADR-048): the two owner settings that decide whether an
//! agent may look at and work the owner's screen, and in which apps.
//!
//! `owner.computer_use` is `off` (the default), `ask` or `on`.
//! `owner.computer_use.allow` names, per project, the apps the tool may
//! touch: `project=bundle-id|bundle-id`, entries separated by commas or
//! new lines. A project that is not listed gets no tool. Both count only
//! when the last write is recorded as the owner's ([`Store::computer_use`]).
//!
//! These settings are the owner's switch, not the wall. `hive settings set
//! owner.*` is refused from a shell Hive started ([`crate::run_marker`]),
//! which stops every agent that goes through Hive's commands; but an agent
//! runs as the owner and the store is a file it can write. What holds
//! against that is outside Hive: macOS grants the two permissions to the
//! helper program alone, and the helper asks the owner in its own window
//! before it shows or touches anything (`docs/design/computer-use.md`).

use crate::settings::human_actor;
use crate::store::{Store, input_err};
use anyhow::Result;
use std::collections::BTreeMap;

/// The setting that turns computer use on: `off`, `ask` or `on`.
pub const COMPUTER_USE_SETTING: &str = "owner.computer_use";
/// The setting that names the apps of each project.
pub const COMPUTER_USE_ALLOW_SETTING: &str = "owner.computer_use.allow";

/// How far the owner opened computer use.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ComputerUse {
    /// The tool is not offered and nothing asks macOS about the screen.
    #[default]
    Off,
    /// Every action waits for the owner's approval.
    Ask,
    /// Actions inside an allowlisted app run without a prompt.
    On,
}

impl ComputerUse {
    /// The setting's word for this mode.
    pub fn as_str(self) -> &'static str {
        match self {
            ComputerUse::Off => "off",
            ComputerUse::Ask => "ask",
            ComputerUse::On => "on",
        }
    }

    /// The mode a stored value means; anything unknown is `Off`.
    pub fn parse(value: &str) -> Self {
        match value.trim() {
            "ask" => ComputerUse::Ask,
            "on" => ComputerUse::On,
            _ => ComputerUse::Off,
        }
    }
}

/// Apps no allowlist may name, whatever the owner writes (ADR-048): a
/// keystroke in a terminal is a shell command no deny rule sees - and so
/// it is in an editor with a terminal of its own, in Automator, Shortcuts
/// and Script Editor, in Finder (which opens any program) and in a window
/// onto another machine - and the others hold the owner's credentials or
/// the machine's settings. Bundle id (compared without case) and the name
/// the refusal uses.
///
/// The list is a floor, not a fence: it names the apps Hive knows of. The
/// owner's own list is what decides, and an app that can run a command or
/// that holds secrets does not belong on it, listed here or not.
pub const NEVER_ALLOWED_APPS: &[(&str, &str)] = &[
    ("com.apple.Terminal", "Terminal"),
    ("com.googlecode.iterm2", "iTerm2"),
    ("dev.warp.Warp-Stable", "Warp"),
    ("dev.warp.Warp", "Warp"),
    ("com.mitchellh.ghostty", "Ghostty"),
    ("net.kovidgoyal.kitty", "kitty"),
    ("org.alacritty", "Alacritty"),
    ("com.github.wez.wezterm", "WezTerm"),
    ("co.zeit.hyper", "Hyper"),
    ("com.apple.systempreferences", "System Settings"),
    ("com.apple.keychainaccess", "Keychain Access"),
    ("com.apple.Passwords", "Passwords"),
    ("com.apple.SecurityAgent", "the macOS password prompt"),
    ("com.apple.loginwindow", "the login window"),
    ("com.apple.ScriptEditor2", "Script Editor"),
    ("com.1password.1password", "1Password"),
    ("com.agilebits.onepassword7", "1Password"),
    ("com.bitwarden.desktop", "Bitwarden"),
    ("org.keepassxc.keepassxc", "KeePassXC"),
    ("com.lastpass.LastPass", "LastPass"),
    ("com.dashlane.dashlanephonefinal", "Dashlane"),
    ("com.apple.finder", "Finder"),
    ("com.apple.Automator", "Automator"),
    ("com.apple.shortcuts", "Shortcuts"),
    ("com.apple.ScreenSharing", "Screen Sharing"),
    ("com.apple.dt.Xcode", "Xcode"),
    ("com.microsoft.VSCode", "Visual Studio Code"),
    ("com.microsoft.VSCodeInsiders", "Visual Studio Code"),
    ("com.vscodium", "VSCodium"),
    ("com.todesktop.230313mzl4w4u92", "Cursor"),
    ("com.exafunction.windsurf", "Windsurf"),
    ("com.google.android.studio", "Android Studio"),
    ("org.gnu.Emacs", "Emacs"),
    ("org.vim.MacVim", "MacVim"),
    ("com.markmcguill.strongbox.mac", "Strongbox"),
];

/// Families of never-allowed apps: every bundle id that starts with one of
/// these (compared without case) is refused, so a new edition of a password
/// manager or a terminal's beta channel is covered before it is listed.
pub const NEVER_ALLOWED_PREFIXES: &[(&str, &str)] = &[
    ("com.1password.", "1Password"),
    ("com.agilebits.", "1Password"),
    ("com.bitwarden.", "Bitwarden"),
    ("dev.warp.", "Warp"),
    // Hive's own windows: the Mac app shows the console, where an agent
    // that can click could approve its own actions, and the helper's
    // window is where the owner consents.
    ("dev.hivefleet.", "Hive"),
    ("com.apple.Passwords.", "Passwords"),
    ("com.jetbrains.", "a JetBrains IDE"),
    ("dev.zed.", "Zed"),
    ("com.dashlane.", "Dashlane"),
    ("com.lastpass.", "LastPass"),
    ("me.proton.pass", "Proton Pass"),
    ("in.sinew.Enpass", "Enpass"),
    ("com.keepersecurity.", "Keeper"),
    ("com.nordpass.", "NordPass"),
];

/// The name of the never-allowed app `bundle_id` is, None when the owner
/// may allow it.
pub fn never_allowed(bundle_id: &str) -> Option<&'static str> {
    let id = bundle_id.trim().to_ascii_lowercase();
    NEVER_ALLOWED_APPS
        .iter()
        .find(|(app, _)| app.to_ascii_lowercase() == id)
        .or_else(|| {
            NEVER_ALLOWED_PREFIXES
                .iter()
                .find(|(prefix, _)| id.starts_with(&prefix.to_ascii_lowercase()))
        })
        .map(|(_, name)| *name)
}

/// Whether `id` has the shape of a bundle id: reverse-DNS words of letters,
/// digits, `-` and `_`, at least two of them. Only such an id can be on the
/// allow list, so only such an app is offered to the owner to pick.
pub fn bundle_id_shaped(id: &str) -> bool {
    let parts: Vec<&str> = id.split('.').collect();
    parts.len() >= 2
        && id.len() <= 155
        && parts.iter().all(|p| {
            !p.is_empty()
                && p.chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        })
}

/// Whether `slug` has the shape of a project slug.
fn project_shaped(slug: &str) -> bool {
    !slug.is_empty()
        && slug.len() <= 128
        && slug.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit())
        && slug
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '_' | '-'))
}

/// Reads an `owner.computer_use.allow` value: project slug to the bundle
/// ids the tool may touch there, in the order written and without repeats.
/// Refuses a wildcard, a never-allowed app and anything that is not a
/// bundle id, naming the entry, so a typo never widens the list.
pub fn parse_computer_use_allow(value: &str) -> Result<BTreeMap<String, Vec<String>>> {
    let mut out: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for entry in value
        .split([',', '\n'])
        .map(str::trim)
        .filter(|e| !e.is_empty())
    {
        let Some((project, apps)) = entry.split_once('=') else {
            return Err(input_err(format!(
                "{COMPUTER_USE_ALLOW_SETTING} takes project=bundle-id|bundle-id entries, such as my-project=com.apple.Safari; `{entry}` has no `=`"
            )));
        };
        let project = project.trim();
        if !project_shaped(project) {
            return Err(input_err(format!(
                "{COMPUTER_USE_ALLOW_SETTING}: `{project}` is not a project slug (lower-case letters, digits, `.`, `_` and `-`); every project is named on its own, there is no entry for all of them"
            )));
        }
        let list = out.entry(project.to_string()).or_default();
        for app in apps.split('|').map(str::trim).filter(|a| !a.is_empty()) {
            if app.contains('*') || app.contains('?') {
                return Err(input_err(format!(
                    "{COMPUTER_USE_ALLOW_SETTING}: `{app}` is a wildcard; name each app by its bundle id, such as com.apple.Safari"
                )));
            }
            if !bundle_id_shaped(app) {
                return Err(input_err(format!(
                    "{COMPUTER_USE_ALLOW_SETTING}: `{app}` is not a bundle id, such as com.apple.Safari (osascript -e 'id of app \"Safari\"' prints one)"
                )));
            }
            if let Some(name) = never_allowed(app) {
                return Err(input_err(format!(
                    "{COMPUTER_USE_ALLOW_SETTING}: {name} ({app}) is never allowed: an agent working there would be outside every rule (a terminal runs what is typed, a password manager holds your credentials, and Hive's own windows are where its actions are approved)"
                )));
            }
            if !list.iter().any(|a| a.eq_ignore_ascii_case(app)) {
                list.push(app.to_string());
            }
        }
        if list.is_empty() {
            return Err(input_err(format!(
                "{COMPUTER_USE_ALLOW_SETTING}: `{project}` names no app; write {project}=com.apple.Safari, or leave the project out to give it no computer use"
            )));
        }
    }
    Ok(out)
}

/// The stored form of an allowlist: one `project=a|b` entry per project,
/// projects in order, joined by `, `.
pub fn render_computer_use_allow(list: &BTreeMap<String, Vec<String>>) -> String {
    list.iter()
        .map(|(project, apps)| format!("{project}={}", apps.join("|")))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Validates and normalizes an `owner.computer_use.allow` value.
pub(crate) fn validate_computer_use_allow(value: &str) -> Result<String> {
    Ok(render_computer_use_allow(&parse_computer_use_allow(value)?))
}

impl Store {
    /// A setting's value when the owner was the last to write it; None when
    /// it was never set or an agent wrote it last.
    fn owner_written(&self, name: &str) -> Option<String> {
        let conn = self.conn().ok()?;
        let (value, by): (String, String) = conn
            .query_row(
                "SELECT value, updated_by FROM settings WHERE name = ?",
                [name],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .ok()?;
        human_actor(&by).then_some(value)
    }

    /// How far the owner opened computer use. `Off` unless the last write
    /// to `owner.computer_use` is recorded as the owner's; a value written
    /// under an agent's name counts as off. Read it before every action,
    /// not once per session.
    pub fn computer_use(&self) -> ComputerUse {
        self.owner_written(COMPUTER_USE_SETTING)
            .map(|v| ComputerUse::parse(&v))
            .unwrap_or_default()
    }

    /// The bundle ids the owner allowed for `project`; empty when the
    /// project is not listed, when an agent was the last to write the list,
    /// or when the stored value no longer parses. A never-allowed app is
    /// dropped even if an older store holds it.
    pub fn computer_use_apps(&self, project: &str) -> Vec<String> {
        self.computer_use_allow()
            .remove(project.trim())
            .unwrap_or_default()
    }

    /// Every project's allowed apps, by the rules of
    /// [`Store::computer_use_apps`]; a project left without an app is not
    /// in it.
    pub fn computer_use_allow(&self) -> BTreeMap<String, Vec<String>> {
        let Some(value) = self.owner_written(COMPUTER_USE_ALLOW_SETTING) else {
            return BTreeMap::new();
        };
        parse_computer_use_allow(&value)
            .unwrap_or_default()
            .into_iter()
            .map(|(project, apps)| {
                let apps: Vec<String> = apps
                    .into_iter()
                    .filter(|app| never_allowed(app).is_none())
                    .collect();
                (project, apps)
            })
            .filter(|(_, apps)| !apps.is_empty())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Options, validate_setting};

    fn store() -> (tempfile::TempDir, Store) {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(Options {
            home: dir.path().display().to_string(),
            create: true,
            now: "2026-11-26T08:00:00Z".into(),
            ..Options::default()
        })
        .unwrap();
        (dir, store)
    }

    #[test]
    fn computer_use_counts_only_a_write_recorded_as_the_owners() {
        let _serial = crate::test_helpers::serial();
        let (_dir, s) = store();
        assert_eq!(s.setting(COMPUTER_USE_SETTING, ""), "off");
        assert_eq!(s.computer_use(), ComputerUse::Off);
        assert!(s.computer_use_apps("proj").is_empty());

        // A write under an agent's name lands in the table and counts as off.
        s.set_setting("aurora", COMPUTER_USE_SETTING, "on").unwrap();
        s.set_setting(
            "aurora",
            COMPUTER_USE_ALLOW_SETTING,
            "proj=com.apple.Safari",
        )
        .unwrap();
        assert_eq!(s.setting(COMPUTER_USE_SETTING, ""), "on");
        assert_eq!(s.computer_use(), ComputerUse::Off);
        assert!(s.computer_use_apps("proj").is_empty());

        for (actor, value, want) in [
            ("human", "ask", ComputerUse::Ask),
            ("human:dashboard", "on", ComputerUse::On),
            ("human:cli", "off", ComputerUse::Off),
        ] {
            s.set_setting(actor, COMPUTER_USE_SETTING, value).unwrap();
            assert_eq!(s.computer_use(), want, "{actor} {value}");
        }
        let err = validate_setting(COMPUTER_USE_SETTING, "always")
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("owner.computer_use takes one of off, ask, on"),
            "{err}"
        );
    }

    #[test]
    fn the_allowlist_names_apps_per_project_and_nothing_else() {
        let _serial = crate::test_helpers::serial();
        let (_dir, s) = store();
        s.set_setting(
            "human",
            COMPUTER_USE_ALLOW_SETTING,
            " web = com.apple.Safari | com.apple.Safari |com.google.Chrome\napp=com.example.my-app ,, ",
        )
        .unwrap();
        assert_eq!(
            s.setting(COMPUTER_USE_ALLOW_SETTING, ""),
            "app=com.example.my-app, web=com.apple.Safari|com.google.Chrome"
        );
        assert_eq!(
            s.computer_use_apps("web"),
            ["com.apple.Safari", "com.google.Chrome"]
        );
        assert_eq!(s.computer_use_apps(" app "), ["com.example.my-app"]);
        assert!(
            s.computer_use_apps("other").is_empty(),
            "a project not listed gets nothing"
        );

        // The same project twice adds up; empty clears the list.
        assert_eq!(
            validate_setting(
                COMPUTER_USE_ALLOW_SETTING,
                "web=com.apple.Safari, web=org.mozilla.firefox"
            )
            .unwrap(),
            "web=com.apple.Safari|org.mozilla.firefox"
        );
        s.set_setting("human", COMPUTER_USE_ALLOW_SETTING, "")
            .unwrap();
        assert!(s.computer_use_apps("web").is_empty());
    }

    #[test]
    fn the_allowlist_refuses_wildcards_and_never_allowed_apps() {
        for (value, want) in [
            ("web=*", "is a wildcard"),
            ("web=com.apple.*", "is a wildcard"),
            ("*=com.apple.Safari", "is not a project slug"),
            ("Web=com.apple.Safari", "is not a project slug"),
            ("com.apple.Safari", "has no `=`"),
            ("web=Safari", "is not a bundle id"),
            ("web=com.apple.Safari;rm -rf", "is not a bundle id"),
            ("web=", "names no app"),
            (
                "web=com.apple.Terminal",
                "Terminal (com.apple.Terminal) is never allowed",
            ),
            ("web=com.apple.terminal", "Terminal"),
            ("web=com.googlecode.iterm2", "iTerm2"),
            ("web=dev.warp.Warp-Preview", "Warp"),
            ("web=com.mitchellh.ghostty", "Ghostty"),
            ("web=com.apple.systempreferences", "System Settings"),
            ("web=com.apple.keychainaccess", "Keychain Access"),
            ("web=com.1password.1password", "1Password"),
            ("web=com.1password.safari", "1Password"),
            ("web=com.bitwarden.desktop", "Bitwarden"),
            ("web=com.apple.Passwords", "Passwords"),
            ("web=com.apple.loginwindow", "the login window"),
            // Hive's own windows: the console approves actions, and the
            // helper's window is where the owner consents.
            (
                "web=dev.hivefleet.hive",
                "Hive (dev.hivefleet.hive) is never allowed",
            ),
            ("web=dev.hivefleet.hive.computer-use", "Hive"),
            ("web=com.apple.Safari|com.apple.Terminal", "never allowed"),
        ] {
            let err = validate_setting(COMPUTER_USE_ALLOW_SETTING, value)
                .expect_err(value)
                .to_string();
            assert!(err.contains(want), "{value}: {err}");
        }
        assert_eq!(never_allowed("com.apple.Safari"), None);
        // Where a keystroke is a command, or a click opens any program.
        assert_eq!(
            never_allowed("com.microsoft.vscode"),
            Some("Visual Studio Code")
        );
        assert_eq!(
            never_allowed("com.jetbrains.intellij.ce"),
            Some("a JetBrains IDE")
        );
        assert_eq!(never_allowed("dev.zed.Zed-Preview"), Some("Zed"));
        assert_eq!(never_allowed("com.apple.finder"), Some("Finder"));
        assert_eq!(never_allowed("com.apple.shortcuts"), Some("Shortcuts"));
        assert_eq!(
            never_allowed("com.apple.Passwords.MenuBarExtra"),
            Some("Passwords")
        );
        assert_eq!(never_allowed("com.apple.dt.Xcode"), Some("Xcode"));
        // The simulator Xcode starts is an app of its own, and allowed.
        assert_eq!(never_allowed("com.apple.iphonesimulator"), None);
        assert_eq!(never_allowed("com.apple.TextEdit"), None);
        assert_eq!(never_allowed(" COM.APPLE.TERMINAL "), Some("Terminal"));
    }

    #[test]
    fn a_never_allowed_app_in_an_old_store_is_dropped_on_read() {
        let _serial = crate::test_helpers::serial();
        let (_dir, s) = store();
        s.set_setting("human", COMPUTER_USE_ALLOW_SETTING, "web=com.apple.Safari")
            .unwrap();
        // A value written before the app joined the never-allowed list (or
        // straight into the table) never reaches the tool.
        s.conn()
            .unwrap()
            .execute(
                "UPDATE settings SET value = 'web=com.apple.Safari|com.apple.Terminal' WHERE name = ?",
                [COMPUTER_USE_ALLOW_SETTING],
            )
            .unwrap();
        assert!(
            s.computer_use_apps("web").is_empty(),
            "a list that no longer validates gives nothing"
        );
        assert!(s.computer_use_allow().is_empty());
    }

    #[test]
    fn every_projects_apps_read_by_the_same_rules() {
        let _serial = crate::test_helpers::serial();
        let (_dir, s) = store();
        assert!(s.computer_use_allow().is_empty());
        s.set_setting(
            "human",
            COMPUTER_USE_ALLOW_SETTING,
            "web=com.apple.Safari|com.apple.Notes, app=com.example.my-app",
        )
        .unwrap();
        let all = s.computer_use_allow();
        assert_eq!(all.keys().collect::<Vec<_>>(), ["app", "web"]);
        assert_eq!(all["web"], ["com.apple.Safari", "com.apple.Notes"]);
        assert_eq!(all["web"], s.computer_use_apps("web"));
        // An agent's write empties it for every project.
        s.set_setting("aurora", COMPUTER_USE_ALLOW_SETTING, "web=com.apple.Safari")
            .unwrap();
        assert!(s.computer_use_allow().is_empty());
    }
}
