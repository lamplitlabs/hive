import Foundation
import Testing
@testable import HiveKit

/// A stand-in for hive: it writes down what it was asked and ends as told.
/// `fail` in its home makes `service install` end with 1 and two lines.
private let standInHive = #"""
#!/bin/sh
printf '%s\n' "$*" >> "$HIVE_HOME/asked"
case "$1 $2" in
  "service install")
    if [ -f "$HIVE_HOME/fail" ]; then
      echo "could not load the daemon service; the file is written" >&2
      echo "load it by hand" >&2
      exit 1
    fi
    echo "daemon launchd service file: $HOME/Library/LaunchAgents/hive.daemon.plist"
    ;;
  "service uninstall") echo "removed $HOME/Library/LaunchAgents/hive.daemon.plist" ;;
esac
"""#

/// The real world's side of a first set-up's last step (docs/mac-app.md
/// "First launch"): the command the app runs, what it does when hive says
/// no, and that a test run only asks for the preview.
@MainActor @Suite struct LiveWorldSetUpTests {
    let dir: URL
    let setup: HiveSetup
    var environment: [String: String] { ["HIVE_HOME": setup.home.path, "HOME": dir.path, "PATH": "/usr/bin:/bin"] }

    init() throws {
        dir = FileManager.default.temporaryDirectory.appendingPathComponent("hive-live-setup-\(UUID().uuidString)", isDirectory: true)
        let home = dir.appendingPathComponent(".hive", isDirectory: true)
        let binary = HiveSetup.installedBinary(home: home)
        try FileManager.default.createDirectory(at: binary.deletingLastPathComponent(), withIntermediateDirectories: true)
        try standInHive.write(to: binary, atomically: true, encoding: .utf8)
        chmod(binary.path, 0o755)
        setup = HiveSetup(home: home, binary: binary, port: 18765)
    }

    func asked() -> [String] {
        let text = (try? String(contentsOf: setup.home.appendingPathComponent("asked"), encoding: .utf8)) ?? ""
        return text.split(whereSeparator: \.isNewline).map(String.init)
    }

    func log() -> String {
        (try? String(contentsOf: setup.setUpLog, encoding: .utf8)) ?? ""
    }

    @Test func theServicesAreInstalledByHiveOnTheSetUpsPort() async {
        defer { try? FileManager.default.removeItem(at: dir) }
        let outcome = await LiveWorld().installServices(setup, environment: environment)
        #expect(outcome == .installed)
        #expect(asked() == ["service install --hub-port 18765"])
        // What hive said is kept, for whoever asks what the set-up did.
        #expect(log().contains("$ hive service install --hub-port 18765 -> exit 0\n"))
        #expect(log().contains("daemon launchd service file: \(dir.path)/Library/LaunchAgents/hive.daemon.plist"))
    }

    /// hive wrote a unit and could not load it: what it wrote is taken back,
    /// so the next launch does not wait for a service that never runs.
    @Test func aFailedInstallIsTakenBackAndSaidInHivesFirstLine() async {
        defer { try? FileManager.default.removeItem(at: dir) }
        FileManager.default.createFile(atPath: setup.home.appendingPathComponent("fail").path, contents: nil)
        let outcome = await LiveWorld().installServices(setup, environment: environment)
        #expect(outcome == .failed("could not load the daemon service; the file is written"))
        #expect(asked() == ["service install --hub-port 18765", "service uninstall"])
        #expect(log().contains("$ hive service install --hub-port 18765 -> exit 1\n"))
        #expect(log().contains("$ hive service uninstall -> exit 0\n"))
    }

    /// A test run (`-EphemeralRun YES`): hive is asked for the units only,
    /// and nothing is taken back, because nothing was installed.
    @Test func aTestRunAsksForThePreviewOnly() async {
        defer { try? FileManager.default.removeItem(at: dir) }
        #expect(await LiveWorld(testRun: true).installServices(setup, environment: environment) == .previewed)
        FileManager.default.createFile(atPath: setup.home.appendingPathComponent("fail").path, contents: nil)
        let refused = await LiveWorld(testRun: true).installServices(setup, environment: environment)
        #expect(refused == .failed("could not load the daemon service; the file is written"))
        #expect(asked() == ["service install --hub-port 18765 --dry-run", "service install --hub-port 18765 --dry-run"])
    }

    @Test func theSetUpsLogKeepsEachLineWithItsTime() {
        defer { try? FileManager.default.removeItem(at: dir) }
        let world = LiveWorld()
        world.recordSetUp("made the store in \(setup.home.path)", setup: setup)
        world.recordSetUp("a terminal finds hive already; no profile was changed", setup: setup)
        let lines = log().split(whereSeparator: \.isNewline).map(String.init)
        #expect(lines.count == 2)
        #expect(lines.first?.hasSuffix(" made the store in \(setup.home.path)") == true)
        #expect(lines.first?.hasPrefix("20") == true)
    }
}
