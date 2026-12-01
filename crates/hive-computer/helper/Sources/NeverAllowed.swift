// The apps no consent may name, whatever the caller asks: a keystroke in a
// terminal is a shell command - and so it is in an editor with a terminal
// of its own, in Automator, Shortcuts and Script Editor, in Finder (which
// opens any program) and in a window onto another machine - and the others
// hold the owner's credentials, the machine's settings, or Hive's own
// windows.
//
// This is the helper's own copy of NEVER_ALLOWED_APPS and
// NEVER_ALLOWED_PREFIXES in crates/hive-store/src/computer_use.rs. The helper
// enforces it without asking Hive; a Rust test (hive-computer) compares the
// two, so change both together and keep one pair per line.

let neverAllowedApps: [(id: String, name: String)] = [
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
]

/// Families: every bundle id that starts with one of these is refused.
let neverAllowedPrefixes: [(prefix: String, name: String)] = [
    ("com.1password.", "1Password"),
    ("com.agilebits.", "1Password"),
    ("com.bitwarden.", "Bitwarden"),
    ("dev.warp.", "Warp"),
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
]

/// The name of the never-allowed app `bundleID` is, nil when it may be allowed.
/// Compared without case, as bundle ids are.
func neverAllowed(_ bundleID: String) -> String? {
    let id = bundleID.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
    if let hit = neverAllowedApps.first(where: { $0.id.lowercased() == id }) {
        return hit.name
    }
    return neverAllowedPrefixes.first(where: { id.hasPrefix($0.prefix.lowercased()) })?.name
}
