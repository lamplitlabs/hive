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

    @Test func aFishConfigFolderIsMade() throws {
        defer { try? FileManager.default.removeItem(at: home) }
        #expect(ShellPath.add(shell: "/usr/local/bin/fish", bin: bin, home: home) == nil)
        let text = try String(contentsOf: home.appendingPathComponent(".config/fish/config.fish"), encoding: .utf8)
        #expect(text.contains("fish_add_path \"$HOME/.hive/bin\""))
    }
}
