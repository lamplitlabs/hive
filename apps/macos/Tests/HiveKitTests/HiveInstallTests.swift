import Darwin
import Foundation
import Testing
@testable import HiveKit

/// The copy of hive the app puts on a Mac that has none, in temporary
/// folders: nothing here touches a real home.
@Suite struct HiveInstallTests {
    let root: URL

    init() throws {
        root = FileManager.default.temporaryDirectory.appendingPathComponent("hive-install-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
    }

    /// A stand-in for the hive inside Hive.app: a script that answers `version`.
    func bundle(holding text: String? = "#!/bin/sh\necho v9.9.9\n") throws -> URL {
        let app = root.appendingPathComponent("Hive.app")
        let helpers = app.appendingPathComponent("Contents/Helpers")
        try FileManager.default.createDirectory(at: helpers, withIntermediateDirectories: true)
        if let text {
            let hive = helpers.appendingPathComponent("hive")
            try Data(text.utf8).write(to: hive)
            chmod(hive.path, 0o755)
        }
        return app
    }

    func mode(_ url: URL) throws -> Int {
        let value = try FileManager.default.attributesOfItem(atPath: url.path)[.posixPermissions] as? NSNumber
        return value?.intValue ?? 0
    }

    func names(in folder: URL) -> [String] {
        ((try? FileManager.default.contentsOfDirectory(atPath: folder.path)) ?? []).sorted()
    }

    let signed: HiveInstall.Signer = { _ in nil }
    let starts: HiveInstall.Trial = { _ in nil }

    @Test func aMissingHiveIsInstalledAndCanRun() throws {
        let app = try bundle()
        let home = root.appendingPathComponent("home with a space")
        let destination = HiveSetup.installedBinary(home: home)
        #expect(!FileManager.default.fileExists(atPath: home.path))

        let outcome = HiveInstall.run(from: HiveInstall.bundled(in: app), to: destination, sign: signed, trial: starts)

        #expect(outcome == .success(HiveInstall.Done(binary: destination)))
        #expect(destination.path == home.path + "/bin/hive")
        #expect(FileManager.default.isExecutableFile(atPath: destination.path))
        #expect(try mode(destination) == 0o755)
        #expect(try Data(contentsOf: destination) == Data(contentsOf: app.appendingPathComponent("Contents/Helpers/hive")))
        // The staged copy is gone: the folder holds hive and nothing else.
        #expect(names(in: destination.deletingLastPathComponent()) == ["hive"])
        let ran = Command.runBlocking(destination.path, ["version"], environment: nil, currentDirectory: nil, timeout: 20)
        #expect(ran.stdout == "v9.9.9\n")
    }

    @Test func aHiveThatIsThereIsNeverReplaced() throws {
        let app = try bundle()
        let destination = HiveSetup.installedBinary(home: root.appendingPathComponent("home"))
        try FileManager.default.createDirectory(at: destination.deletingLastPathComponent(), withIntermediateDirectories: true)
        try Data("the owner's hive".utf8).write(to: destination)

        let outcome = HiveInstall.run(from: HiveInstall.bundled(in: app), to: destination, sign: signed, trial: starts)

        #expect(outcome == .failure(.alreadyThere(destination)))
        #expect(try String(contentsOf: destination, encoding: .utf8) == "the owner's hive")
        #expect(try mode(destination) & 0o111 == 0, "the file that was there keeps its mode")
        #expect(names(in: destination.deletingLastPathComponent()) == ["hive"])
        if case .failure(let failure) = outcome {
            #expect(failure.words.contains("does not replace it"))
        }
    }

    /// A link to nowhere and a folder also hold the name: neither is written over.
    @Test func anythingUnderTheNameCounts() throws {
        let app = try bundle()
        let bin = root.appendingPathComponent("home/bin")
        try FileManager.default.createDirectory(at: bin, withIntermediateDirectories: true)
        let destination = bin.appendingPathComponent("hive")
        try FileManager.default.createSymbolicLink(atPath: destination.path, withDestinationPath: "/nowhere/hive")
        #expect(HiveInstall.run(from: HiveInstall.bundled(in: app), to: destination, sign: signed, trial: starts)
            == .failure(.alreadyThere(destination)))
        #expect(try FileManager.default.destinationOfSymbolicLink(atPath: destination.path) == "/nowhere/hive")

        try FileManager.default.removeItem(at: destination)
        try FileManager.default.createDirectory(at: destination, withIntermediateDirectories: false)
        #expect(HiveInstall.run(from: HiveInstall.bundled(in: app), to: destination, sign: signed, trial: starts)
            == .failure(.alreadyThere(destination)))
    }

    /// One that got there between the check and the rename stays too.
    @Test func aHiveThatArrivesWhileTheCopyIsMadeStays() throws {
        let app = try bundle()
        let destination = HiveSetup.installedBinary(home: root.appendingPathComponent("home"))
        let arrives: HiveInstall.Signer = { _ in
            try? Data("installed meanwhile".utf8).write(to: destination)
            return nil
        }

        let outcome = HiveInstall.run(from: HiveInstall.bundled(in: app), to: destination, sign: arrives, trial: starts)

        #expect(outcome == .failure(.alreadyThere(destination)))
        #expect(try String(contentsOf: destination, encoding: .utf8) == "installed meanwhile")
        #expect(names(in: destination.deletingLastPathComponent()) == ["hive"])
    }

    @Test func anAppWithNoHiveSaysSoAndNamesTheInstallLine() throws {
        let app = try bundle(holding: nil)
        let home = root.appendingPathComponent("home")
        #expect(HiveInstall.bundled(in: app) == nil)
        #expect(HiveInstall.bundled(in: nil) == nil)

        let outcome = HiveInstall.run(from: HiveInstall.bundled(in: app), to: HiveSetup.installedBinary(home: home), sign: signed, trial: starts)

        #expect(outcome == .failure(.noBundledHive))
        #expect(!FileManager.default.fileExists(atPath: home.path), "nothing is made for a copy that cannot be")
        #expect(HiveInstall.Failure.noBundledHive.words.contains("curl -fsSL https://hivefleet.dev/install.sh | sh"))
        #expect(!HiveInstall.Failure.noBundledHive.words.contains("cargo"))
    }

    /// A file in the bundle that is not a program is not offered.
    @Test func aBundledFileThatCannotRunIsNotAHive() throws {
        let app = try bundle()
        let hive = app.appendingPathComponent("Contents/Helpers/hive")
        chmod(hive.path, 0o644)
        #expect(HiveInstall.bundled(in: app) == nil)
        chmod(hive.path, 0o755)
        #expect(HiveInstall.bundled(in: app) == hive)
    }

    @Test func aFolderThatCannotBeWrittenIsNamedWithTheReason() throws {
        let app = try bundle()
        let locked = root.appendingPathComponent("locked")
        try FileManager.default.createDirectory(at: locked, withIntermediateDirectories: true)
        chmod(locked.path, 0o555)
        defer { chmod(locked.path, 0o755) }

        // The home cannot be made inside a folder that takes no new names.
        let unmade = HiveSetup.installedBinary(home: locked.appendingPathComponent("home"))
        let first = HiveInstall.run(from: HiveInstall.bundled(in: app), to: unmade, sign: signed, trial: starts)
        guard case .failure(.folder(let folder, let why)) = first else {
            Issue.record("expected the folder to be refused, got \(first)")
            return
        }
        #expect(folder.path == locked.path + "/home/bin")
        #expect(why == "Permission denied")
        #expect(HiveInstall.Failure.folder(folder, why).words.contains("could not be made: Permission denied."))

        // The bin folder is there and takes no new file.
        let second = HiveInstall.run(from: HiveInstall.bundled(in: app), to: locked.appendingPathComponent("hive"), sign: signed, trial: starts)
        guard case .failure(.write(let into, let reason)) = second else {
            Issue.record("expected the write to be refused, got \(second)")
            return
        }
        #expect(into.path == locked.path)
        #expect(reason == "Permission denied")
        #expect(HiveInstall.Failure.write(into, reason).words.hasSuffix("/locked`: Permission denied."))
        #expect(names(in: locked).isEmpty)
    }

    /// macOS marks every file of a downloaded app; the copy is a file of its
    /// own and carries no mark, or a terminal and launchd would refuse it.
    @Test func theCopyCarriesNoDownloadMark() throws {
        let app = try bundle()
        let source = app.appendingPathComponent("Contents/Helpers/hive")
        let mark = "0081;00000000;Safari;"
        #expect(setxattr(source.path, HiveInstall.downloadMark, mark, mark.utf8.count, 0, 0) == 0)
        #expect(setxattr(source.path, "dev.hivefleet.test", "x", 1, 0, 0) == 0)
        #expect(getxattr(source.path, HiveInstall.downloadMark, nil, 0, 0, 0) == mark.utf8.count)
        let destination = HiveSetup.installedBinary(home: root.appendingPathComponent("home"))

        // The real signer, so what codesign leaves is what is checked.
        let outcome = HiveInstall.run(from: HiveInstall.bundled(in: app), to: destination, trial: starts)

        guard case .success = outcome else {
            Issue.record("expected an install, got \(outcome)")
            return
        }
        errno = 0
        #expect(getxattr(destination.path, HiveInstall.downloadMark, nil, 0, 0, 0) == -1)
        #expect(errno == ENOATTR)
        #expect(getxattr(destination.path, "dev.hivefleet.test", nil, 0, 0, 0) == -1, "no attribute of the bundle's file comes along")
        // The bundle's own file is left as it was: the app never writes inside itself.
        #expect(getxattr(source.path, HiveInstall.downloadMark, nil, 0, 0, 0) == mark.utf8.count)
    }

    /// A mark put on the staged copy (a quarantining app writes one on every
    /// file it makes) is taken off before the copy is moved into place.
    @Test func aMarkOnTheStagedCopyIsTakenOff() throws {
        let app = try bundle()
        let destination = HiveSetup.installedBinary(home: root.appendingPathComponent("home"))
        let marks: HiveInstall.Signer = { staged in
            _ = setxattr(staged.path, HiveInstall.downloadMark, "0081;0;x;", 9, 0, 0)
            chmod(staged.path, 0o600)
            return nil
        }
        #expect(HiveInstall.run(from: HiveInstall.bundled(in: app), to: destination, sign: marks, trial: starts)
            == .success(HiveInstall.Done(binary: destination)))
        #expect(getxattr(destination.path, HiveInstall.downloadMark, nil, 0, 0, 0) == -1)
        #expect(try mode(destination) == 0o755)
    }

    /// ADR-035: the requirement install.sh's sign_for_macos gives hive, which
    /// crates/hive-cli/src/signed.rs reads back as `designated => identifier hive`.
    @Test func theCopyIsSignedAsHive() throws {
        // codesign signs Mach-O programs in place; a real one stands in for hive.
        let app = try bundle(holding: nil)
        let hive = app.appendingPathComponent("Contents/Helpers/hive")
        try FileManager.default.copyItem(at: URL(fileURLWithPath: "/usr/bin/true"), to: hive)
        let destination = HiveSetup.installedBinary(home: root.appendingPathComponent("home"))

        // The real signer; the copy is not run (a re-signed system program
        // need not start on every Mac, and the signature is what is read).
        let outcome = HiveInstall.run(from: HiveInstall.bundled(in: app), to: destination, trial: starts)

        #expect(outcome == .success(HiveInstall.Done(binary: destination)))
        let read = Command.runBlocking("/usr/bin/codesign", ["-d", "-r-", destination.path], environment: nil, currentDirectory: nil, timeout: 30)
        let requirement = (read.stdout + read.stderr).replacingOccurrences(of: "\"", with: "")
        #expect(read.succeeded)
        #expect(requirement.contains("designated => identifier hive"), "\(requirement)")
        #expect(!requirement.contains("cdhash"))
        let checked = Command.runBlocking("/usr/bin/codesign", ["--verify", "--strict", destination.path], environment: nil, currentDirectory: nil, timeout: 30)
        #expect(checked.succeeded, "\(checked.output)")
        #expect(try mode(destination) == 0o755)
    }

    @Test func aFailedSigningIsSaidInOneLineAndDoesNotStopTheSetup() throws {
        let app = try bundle()
        let destination = HiveSetup.installedBinary(home: root.appendingPathComponent("home"))
        let fails: HiveInstall.Signer = { _ in HiveInstall.signingProblemLine }

        let outcome = HiveInstall.run(from: HiveInstall.bundled(in: app), to: destination, sign: fails, trial: starts)

        #expect(outcome == .success(HiveInstall.Done(binary: destination, signingProblem: HiveInstall.signingProblemLine)))
        #expect(!HiveInstall.signingProblemLine.contains("\n"))
        #expect(FileManager.default.isExecutableFile(atPath: destination.path))
    }

    /// The app was quit while it copied: the next try clears what it left,
    /// and leaves the installer's own staged file (`.hive.XXXXXX`) alone.
    @Test func aCopyLeftByAnEarlierTryIsCleared() throws {
        let app = try bundle()
        let destination = HiveSetup.installedBinary(home: root.appendingPathComponent("home"))
        let bin = destination.deletingLastPathComponent()
        try FileManager.default.createDirectory(at: bin, withIntermediateDirectories: true)
        try Data("half a copy".utf8).write(to: bin.appendingPathComponent(".hive-app.Ab12Cd"))
        try Data("install.sh at work".utf8).write(to: bin.appendingPathComponent(".hive.Xy34Zw"))

        #expect(HiveInstall.run(from: HiveInstall.bundled(in: app), to: destination, sign: signed, trial: starts)
            == .success(HiveInstall.Done(binary: destination)))
        #expect(names(in: bin) == [".hive.Xy34Zw", "hive"])
    }

    /// The app quits in the middle of a copy: nothing is left in the folder.
    @Test func aQuitInTheMiddleLeavesNoCopy() throws {
        let app = try bundle()
        let destination = HiveSetup.installedBinary(home: root.appendingPathComponent("home"))
        let bin = destination.deletingLastPathComponent()
        let seen = Seen()
        let quits: HiveInstall.Signer = { staged in
            seen.note(FileManager.default.fileExists(atPath: staged.path))
            HiveInstall.removeStagedCopies(under: bin)
            return nil
        }

        let outcome = HiveInstall.run(from: HiveInstall.bundled(in: app), to: destination, sign: quits, trial: starts)

        #expect(seen.value == true, "the copy was there while it was being made")
        #expect(names(in: bin).isEmpty)
        guard case .failure(.write) = outcome else {
            Issue.record("expected the install to say it could not finish, got \(outcome)")
            return
        }
    }

    /// As install.sh does: a program that does not start is not installed.
    @Test func aHiveThatDoesNotStartIsNotInstalled() throws {
        let app = try bundle(holding: "#!/bin/sh\necho 'bad CPU type in executable' >&2\nexit 126\n")
        let destination = HiveSetup.installedBinary(home: root.appendingPathComponent("home"))

        let outcome = HiveInstall.run(from: HiveInstall.bundled(in: app), to: destination, sign: signed)

        #expect(outcome == .failure(.doesNotStart("bad CPU type in executable")))
        #expect(!FileManager.default.fileExists(atPath: destination.path))
        #expect(names(in: destination.deletingLastPathComponent()).isEmpty, "the staged copy is removed")
        #expect(HiveInstall.Failure.doesNotStart("bad CPU type in executable").words.contains("nothing was installed"))
    }

    /// The trial run answers `version` with a home of its own that it never makes.
    @Test func theTrialRunLeavesNoHomeBehind() throws {
        let app = try bundle(holding: "#!/bin/sh\n[ \"$1\" = version ] || exit 2\n[ -e \"$HIVE_HOME\" ] && exit 3\necho v1\n")
        let hive = try #require(HiveInstall.bundled(in: app))
        #expect(HiveInstall.startsOnce(hive) == nil)
    }

    /// The place the app installs to is the place it looks first, for any home.
    @Test func theInstallPlaceIsWhereTheAppLooks() throws {
        let userHome = root.appendingPathComponent("user")
        let agents = root.appendingPathComponent("agents")
        let byDefault = SetupReader.read(overrides: SetupOverrides(), environment: [:], userHome: userHome, launchAgents: agents)
        #expect(byDefault.binary == byDefault.installedBinary)
        #expect(byDefault.installedBinary.path == userHome.path + "/.hive/bin/hive")

        let other = root.appendingPathComponent("other")
        let given = SetupReader.read(
            overrides: SetupOverrides(hiveHome: other.path), environment: [:], userHome: userHome, launchAgents: agents
        )
        #expect(given.binary == given.installedBinary)
        #expect(given.installedBinary.path == other.path + "/bin/hive")
    }
}

/// What a closure on another isolation saw, for a test to read back.
final class Seen: @unchecked Sendable {
    private let lock = NSLock()
    private var seen: Bool?
    var value: Bool? { lock.lock(); defer { lock.unlock() }; return seen }
    func note(_ next: Bool) { lock.lock(); defer { lock.unlock() }; seen = next }
}
