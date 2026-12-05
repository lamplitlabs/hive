import Foundation

/// Putting `~/.hive/bin` on the PATH of the owner's terminal: a first set-up
/// does it, as its screen says, and Hive > Add hive to the Terminal… does it
/// on a yes (docs/mac-app.md, "First launch"). The app runs hive by its full
/// path, so this only matters for typing `hive` in a terminal;
/// scripts/install.sh says the same line. One line is added to the login
/// profile of the shell the owner uses, and nothing is added when the folder
/// is on the PATH already or the profile names it.
public enum ShellPath {
    /// How putting hive on the terminal's PATH ended.
    public enum Outcome: Equatable, Sendable {
        /// The line was added to this profile.
        case added(URL)
        /// A terminal finds hive already: nothing was written.
        case present
        /// The profile could not be written, and why.
        case failed(String)
    }

    /// One line for the owner when a first set-up could not add the line;
    /// the app puts the way to do it beside the line (`addButton`).
    public static let notAddedLine = "Terminal does not find hive yet."
    public static let addButton = "Add hive to the Terminal…"

    /// The profile a login shell of that kind reads, under `home`.
    public static func profile(shell: String?, home: URL) -> URL {
        switch URL(fileURLWithPath: shell ?? "/bin/zsh").lastPathComponent {
        case "bash":
            // A login bash reads the first of these that is there and no
            // other: a new ~/.bash_profile would take the place of a
            // ~/.profile the owner keeps, and what that sets would be gone.
            let read = [".bash_profile", ".bash_login", ".profile"].map { home.appendingPathComponent($0) }
            return read.first(where: { FileManager.default.fileExists(atPath: $0.path) }) ?? read[0]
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

    /// Adds the line unless a terminal finds programs in `bin` already.
    public static func ensure(shell: String?, bin: URL, home: URL, loginPath: String?) -> Outcome {
        let profile = profile(shell: shell, home: home)
        if present(bin: bin, loginPath: loginPath, profile: profile, home: home) { return .present }
        if let why = add(shell: shell, bin: bin, home: home) { return .failed(why) }
        return .added(profile)
    }

    /// Adds the line to the end of the profile (made when missing), with a
    /// comment that says who added it. Answers why not, or nil.
    ///
    /// The line is appended to the file as it is: what the profile holds is
    /// never read back and written again, so a profile that is a link into a
    /// folder of dotfiles stays that link, one whose bytes are not UTF-8
    /// keeps them, and its mode and owner stay.
    @discardableResult
    public static func add(shell: String?, bin: URL, home: URL) -> String? {
        let profile = profile(shell: shell, home: home)
        let line = line(shell: shell, bin: bin, home: home)
        let manager = FileManager.default
        func refused(_ why: String) -> String { "Could not write \(profile.path): \(why)" }
        do {
            try manager.createDirectory(at: profile.deletingLastPathComponent(), withIntermediateDirectories: true)
        } catch {
            return refused(error.localizedDescription)
        }
        if !manager.fileExists(atPath: profile.path), !manager.createFile(atPath: profile.path, contents: nil) {
            return refused(String(cString: strerror(errno)))
        }
        do {
            let handle = try FileHandle(forUpdating: profile)
            defer { try? handle.close() }
            let size = try handle.seekToEnd()
            var text = "\n# Added by Hive.app: hive on the PATH\n\(line)\n"
            if size > 0 {
                try handle.seek(toOffset: size - 1)
                if try handle.read(upToCount: 1) != Data("\n".utf8) { text = "\n" + text }
                try handle.seekToEnd()
            }
            try handle.write(contentsOf: Data(text.utf8))
            return nil
        } catch {
            return refused(error.localizedDescription)
        }
    }

    /// The shell the owner's terminal starts: `SHELL`, else the one of their
    /// account. An app opened from Finder may not carry `SHELL`.
    public static func userShell(environment: [String: String]) -> String? {
        if let shell = environment["SHELL"], !shell.isEmpty { return shell }
        guard let entry = getpwuid(getuid()), let shell = entry.pointee.pw_shell else { return nil }
        let path = String(cString: shell)
        return path.isEmpty ? nil : path
    }
}
