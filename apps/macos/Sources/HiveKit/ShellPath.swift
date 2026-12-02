import Foundation

/// Putting `~/.hive/bin` on the PATH of the owner's terminal, on their yes
/// (docs/mac-app.md, "First launch"). The app runs hive by its full path, so
/// this only matters for typing `hive` in a terminal; scripts/install.sh says
/// the same line. One line is added to the login profile of the shell the
/// owner uses, and nothing is added when the folder is on the PATH already
/// or the profile names it.
public enum ShellPath {
    /// The profile a login shell of that kind reads, under `home`.
    public static func profile(shell: String?, home: URL) -> URL {
        switch URL(fileURLWithPath: shell ?? "/bin/zsh").lastPathComponent {
        case "bash": return home.appendingPathComponent(".bash_profile")
        case "fish": return home.appendingPathComponent(".config/fish/config.fish")
        case "sh", "dash", "ksh": return home.appendingPathComponent(".profile")
        default: return home.appendingPathComponent(".zprofile")
        }
    }

    /// The line for that shell; `bin` is written relative to `$HOME` when it
    /// lies under `home`.
    public static func line(shell: String?, bin: URL, home: URL) -> String {
        let path = bin.standardizedFileURL.path
        let homePath = home.standardizedFileURL.path
        let relative = path.hasPrefix(homePath + "/") ? "$HOME" + path.dropFirst(homePath.count) : path
        if URL(fileURLWithPath: shell ?? "").lastPathComponent == "fish" {
            return "fish_add_path \"\(relative)\""
        }
        return "export PATH=\"\(relative):$PATH\""
    }

    /// Whether a terminal already finds programs in `bin`: it is on the
    /// login PATH, or the profile already mentions it.
    public static func present(bin: URL, loginPath: String?, profile: URL, home: URL) -> Bool {
        let path = bin.standardizedFileURL.path
        if (loginPath ?? "").split(separator: ":").contains(where: { String($0) == path }) { return true }
        guard let text = try? String(contentsOf: profile, encoding: .utf8) else { return false }
        let homePath = home.standardizedFileURL.path
        let forms = [path, path.hasPrefix(homePath + "/") ? "$HOME" + path.dropFirst(homePath.count) : path,
                     path.hasPrefix(homePath + "/") ? "~" + path.dropFirst(homePath.count) : path]
        return forms.contains { text.contains($0) }
    }

    /// Adds the line to the end of the profile (made when missing), with a
    /// comment that says who added it. Answers why not, or nil.
    @discardableResult
    public static func add(shell: String?, bin: URL, home: URL) -> String? {
        let profile = profile(shell: shell, home: home)
        let line = line(shell: shell, bin: bin, home: home)
        do {
            try FileManager.default.createDirectory(at: profile.deletingLastPathComponent(), withIntermediateDirectories: true)
            var text = (try? String(contentsOf: profile, encoding: .utf8)) ?? ""
            if !text.isEmpty && !text.hasSuffix("\n") { text += "\n" }
            text += "\n# Added by Hive.app: hive on the PATH\n\(line)\n"
            try Data(text.utf8).write(to: profile, options: .atomic)
            return nil
        } catch {
            return "Could not write \(profile.path): \(error.localizedDescription)"
        }
    }
}
