import Foundation
import Testing
@testable import HiveKit

/// Putting ~/.hive/bin on the terminal's PATH, in a temporary home.
@Suite final class ShellPathTests {
    let home: URL
    var bin: URL { home.appendingPathComponent(".hive/bin") }

    init() throws {
        home = FileManager.default.temporaryDirectory.appendingPathComponent("hive-shell-path-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: home, withIntermediateDirectories: true)
    }

    deinit {
        try? FileManager.default.removeItem(at: home)
    }

    @Test func eachShellGetsItsProfileAndLine() {
        #expect(ShellPath.profile(shell: "/bin/zsh", home: home).lastPathComponent == ".zprofile")
        #expect(ShellPath.profile(shell: nil, home: home).lastPathComponent == ".zprofile")
        #expect(ShellPath.profile(shell: "/bin/bash", home: home).lastPathComponent == ".bash_profile")
        #expect(ShellPath.profile(shell: "/opt/homebrew/bin/fish", home: home).path.hasSuffix(".config/fish/config.fish"))
        #expect(ShellPath.line(shell: "/bin/zsh", bin: bin, home: home) == "export PATH=\"$HOME/.hive/bin:$PATH\"")
        #expect(ShellPath.line(shell: "/usr/local/bin/fish", bin: bin, home: home) == "fish_add_path \"$HOME/.hive/bin\"")
        #expect(ShellPath.line(shell: "/bin/zsh", bin: URL(fileURLWithPath: "/opt/hive/bin"), home: home) == "export PATH=\"/opt/hive/bin:$PATH\"")
    }

    /// A login bash reads one file: the first of ~/.bash_profile,
    /// ~/.bash_login and ~/.profile that is there. The line goes into that
    /// one, so a ~/.profile the owner keeps is still read afterwards.
    @Test func bashGetsTheFileALoginBashReads() throws {
        defer { try? FileManager.default.removeItem(at: home) }
        func profile() -> String { ShellPath.profile(shell: "/bin/bash", home: home).lastPathComponent }
        #expect(profile() == ".bash_profile")
        try Data("export EDITOR=vim\n".utf8).write(to: home.appendingPathComponent(".profile"))
        #expect(profile() == ".profile")

        #expect(ShellPath.ensure(shell: "/bin/bash", bin: bin, home: home, loginPath: "/usr/bin") == .added(home.appendingPathComponent(".profile")))
        #expect(!FileManager.default.fileExists(atPath: home.appendingPathComponent(".bash_profile").path))
        let text = try String(contentsOf: home.appendingPathComponent(".profile"), encoding: .utf8)
        #expect(text.hasPrefix("export EDITOR=vim\n"))
        #expect(text.hasSuffix("export PATH=\"$HOME/.hive/bin:$PATH\"\n"))

        try Data("# login\n".utf8).write(to: home.appendingPathComponent(".bash_login"))
        #expect(profile() == ".bash_login")
        try Data("# profile\n".utf8).write(to: home.appendingPathComponent(".bash_profile"))
        #expect(profile() == ".bash_profile")
        // zsh reads ~/.zprofile beside its other files, whatever else is there.
        #expect(ShellPath.profile(shell: "/bin/zsh", home: home).lastPathComponent == ".zprofile")
    }

    @Test func theLineIsAddedOnceAndKeepsWhatWasThere() throws {
        defer { try? FileManager.default.removeItem(at: home) }
        let profile = ShellPath.profile(shell: "/bin/zsh", home: home)
        try Data("eval \"$(/opt/homebrew/bin/brew shellenv)\"".utf8).write(to: profile)
        #expect(!ShellPath.present(bin: bin, loginPath: "/usr/bin:/bin", profile: profile, home: home))

        #expect(ShellPath.add(shell: "/bin/zsh", bin: bin, home: home) == nil)

        let text = try String(contentsOf: profile, encoding: .utf8)
        #expect(text.hasPrefix("eval \"$(/opt/homebrew/bin/brew shellenv)\"\n"))
        #expect(text.hasSuffix("export PATH=\"$HOME/.hive/bin:$PATH\"\n"))
        #expect(ShellPath.present(bin: bin, loginPath: "/usr/bin:/bin", profile: profile, home: home))
    }

    @Test func aFolderOnThePathOrInTheProfileIsPresent() throws {
        defer { try? FileManager.default.removeItem(at: home) }
        let profile = ShellPath.profile(shell: "/bin/bash", home: home)
        #expect(ShellPath.present(bin: bin, loginPath: "/usr/bin:\(bin.path):/bin", profile: profile, home: home))
        try Data("PATH=~/.hive/bin:$PATH\n".utf8).write(to: profile)
        #expect(ShellPath.present(bin: bin, loginPath: nil, profile: profile, home: home))
    }

    /// A first set-up's step: the line goes in once, and a terminal that
    /// finds hive already gets nothing written.
    @Test func ensureAddsTheLineOnceAndLeavesAProfileThatHasIt() throws {
        defer { try? FileManager.default.removeItem(at: home) }
        let profile = ShellPath.profile(shell: "/bin/zsh", home: home)
        #expect(ShellPath.ensure(shell: "/bin/zsh", bin: bin, home: home, loginPath: "/usr/bin:/bin") == .added(profile))
        let once = try Data(contentsOf: profile)
        #expect(String(decoding: once, as: UTF8.self) == "\n# Added by Hive.app: hive on the PATH\nexport PATH=\"$HOME/.hive/bin:$PATH\"\n")

        #expect(ShellPath.ensure(shell: "/bin/zsh", bin: bin, home: home, loginPath: "/usr/bin:/bin") == .present)
        #expect(try Data(contentsOf: profile) == once)
    }

    @Test func ensureWritesNothingWhenTheLoginPathHasTheFolder() {
        defer { try? FileManager.default.removeItem(at: home) }
        let profile = ShellPath.profile(shell: "/bin/zsh", home: home)
        #expect(ShellPath.ensure(shell: "/bin/zsh", bin: bin, home: home, loginPath: "\(bin.path):/usr/bin") == .present)
        #expect(!FileManager.default.fileExists(atPath: profile.path))
    }

    /// A profile kept in a folder of dotfiles and linked into the home stays
    /// that link: the line lands in the file the link names.
    @Test func aProfileThatIsALinkStaysALink() throws {
        defer { try? FileManager.default.removeItem(at: home) }
        let dotfiles = home.appendingPathComponent("dotfiles", isDirectory: true)
        try FileManager.default.createDirectory(at: dotfiles, withIntermediateDirectories: true)
        let real = dotfiles.appendingPathComponent("zprofile")
        try Data("export EDITOR=vim\n".utf8).write(to: real)
        let profile = ShellPath.profile(shell: "/bin/zsh", home: home)
        try FileManager.default.createSymbolicLink(at: profile, withDestinationURL: real)

        #expect(ShellPath.add(shell: "/bin/zsh", bin: bin, home: home) == nil)

        #expect(try FileManager.default.destinationOfSymbolicLink(atPath: profile.path) == real.path)
        let text = try String(contentsOf: real, encoding: .utf8)
        #expect(text == "export EDITOR=vim\n\n# Added by Hive.app: hive on the PATH\nexport PATH=\"$HOME/.hive/bin:$PATH\"\n")
    }

    /// What the profile holds is appended to, never read back and rewritten:
    /// bytes that are not UTF-8 stay, and so does the file's mode.
    @Test func aProfileKeepsItsBytesAndItsMode() throws {
        defer { try? FileManager.default.removeItem(at: home) }
        let profile = ShellPath.profile(shell: "/bin/zsh", home: home)
        let before = Data([0x23, 0x20, 0xE9, 0x74, 0xE9, 0x0A, 0x65, 0x78, 0x70, 0x6F, 0x72, 0x74, 0x20, 0x41, 0x3D, 0x31])
        try before.write(to: profile)
        try FileManager.default.setAttributes([.posixPermissions: 0o600], ofItemAtPath: profile.path)

        #expect(ShellPath.add(shell: "/bin/zsh", bin: bin, home: home) == nil)

        let after = try Data(contentsOf: profile)
        #expect(after.prefix(before.count) == before)
        let added = String(decoding: after.dropFirst(before.count), as: UTF8.self)
        // The last line had no newline of its own: it gets one before the comment.
        #expect(added == "\n\n# Added by Hive.app: hive on the PATH\nexport PATH=\"$HOME/.hive/bin:$PATH\"\n")
        let mode = try FileManager.default.attributesOfItem(atPath: profile.path)[.posixPermissions] as? NSNumber
        #expect(mode?.intValue == 0o600)
    }

    @Test func aProfileThatCannotBeWrittenSaysWhy() throws {
        defer {
            try? FileManager.default.setAttributes([.posixPermissions: 0o644], ofItemAtPath: ShellPath.profile(shell: "/bin/zsh", home: home).path)
            try? FileManager.default.removeItem(at: home)
        }
        let profile = ShellPath.profile(shell: "/bin/zsh", home: home)
        try Data("export A=1\n".utf8).write(to: profile)
        try FileManager.default.setAttributes([.posixPermissions: 0o444], ofItemAtPath: profile.path)

        let outcome = ShellPath.ensure(shell: "/bin/zsh", bin: bin, home: home, loginPath: nil)
        guard case .failed(let why) = outcome else {
            Issue.record("expected a refusal, got \(outcome)")
            return
        }
        #expect(why.hasPrefix("Could not write \(profile.path): "))
        #expect(try String(contentsOf: profile, encoding: .utf8) == "export A=1\n")
    }

    @Test func theShellIsTheEnvironmentsElseTheAccounts() {
        #expect(ShellPath.userShell(environment: ["SHELL": "/opt/homebrew/bin/fish"]) == "/opt/homebrew/bin/fish")
        // An app opened from Finder may carry no SHELL: the account names one.
        let account = ShellPath.userShell(environment: [:])
        #expect(account?.hasPrefix("/") == true)
        #expect(ShellPath.userShell(environment: ["SHELL": ""]) == account)
    }

    @Test func aFishConfigFolderIsMade() throws {
        defer { try? FileManager.default.removeItem(at: home) }
        #expect(ShellPath.add(shell: "/usr/local/bin/fish", bin: bin, home: home) == nil)
        let text = try String(contentsOf: home.appendingPathComponent(".config/fish/config.fish"), encoding: .utf8)
        #expect(text.contains("fish_add_path \"$HOME/.hive/bin\""))
    }
}
