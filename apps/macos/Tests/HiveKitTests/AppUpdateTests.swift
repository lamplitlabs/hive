import Darwin
import Foundation
import Testing
@testable import HiveKit

/// Hive.app updating itself from a made-up release in a temporary folder,
/// laid out as GitHub serves a release: no network, no real app, no home.
@Suite(.serialized) final class AppUpdateTests {
    let root: URL
    let bundleID = "dev.hivefleet.hive.test"

    init() throws {
        root = FileManager.default.temporaryDirectory.appendingPathComponent("hive-app-update-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
    }

    deinit {
        try? FileManager.default.removeItem(at: root)
    }

    // MARK: - Fixtures

    /// A tiny app: an Info.plist, a script for a program that prints its
    /// version, signed ad hoc with the requirement build.sh gives Hive.app.
    func makeApp(version: String, at folder: URL, identifier: String? = nil, sign: Bool = true) throws -> URL {
        let app = folder.appendingPathComponent("Hive.app", isDirectory: true)
        let macOS = app.appendingPathComponent("Contents/MacOS", isDirectory: true)
        try FileManager.default.createDirectory(at: macOS, withIntermediateDirectories: true)
        let program = macOS.appendingPathComponent("Hive")
        try Data("#!/bin/sh\necho \(version)\n".utf8).write(to: program)
        chmod(program.path, 0o755)
        let info: [String: Any] = [
            "CFBundleExecutable": "Hive",
            "CFBundleIdentifier": bundleID,
            "CFBundlePackageType": "APPL",
            "CFBundleShortVersionString": version,
            "CFBundleVersion": version,
        ]
        let plist = try PropertyListSerialization.data(fromPropertyList: info, format: .xml, options: 0)
        try plist.write(to: app.appendingPathComponent("Contents/Info.plist"))
        if sign {
            let id = identifier ?? bundleID
            let signed = Command.runBlocking(
                "/usr/bin/codesign",
                ["--force", "--sign", "-", "--identifier", id, "--requirements", "=designated => identifier \"\(id)\"", app.path],
                environment: nil, currentDirectory: nil, timeout: 60
            )
            #expect(signed.succeeded, "codesign: \(signed.output)")
        }
        return app
    }

    /// A release folder: `latest/download/SHA256SUMS` and
    /// `download/<tag>/Hive.dmg` holding `app`, with the hive archives'
    /// names that tell the tag. `digest` overrides Hive.dmg's line.
    func makeRelease(tag: String, app: URL, digest: String? = nil) throws -> URL {
        let base = root.appendingPathComponent("releases-\(UUID().uuidString)", isDirectory: true)
        let download = base.appendingPathComponent("download/\(tag)", isDirectory: true)
        let latest = base.appendingPathComponent("latest/download", isDirectory: true)
        try FileManager.default.createDirectory(at: download, withIntermediateDirectories: true)
        try FileManager.default.createDirectory(at: latest, withIntermediateDirectories: true)
        let image = download.appendingPathComponent("Hive.dmg")
        let made = Command.runBlocking(
            "/usr/bin/hdiutil",
            ["create", "-quiet", "-srcfolder", app.path, "-volname", "Hive", "-format", "UDZO", "-ov", image.path],
            environment: nil, currentDirectory: nil, timeout: 120
        )
        #expect(made.succeeded, "hdiutil create: \(made.output)")
        let real = try #require(AppUpdate.sha256(of: image))
        var lines = [
            "\(String(repeating: "a", count: 64))  hive-\(tag)-aarch64-apple-darwin.tar.gz",
            "\(String(repeating: "b", count: 64))  hive-\(tag)-x86_64-apple-darwin.tar.gz",
            "\(String(repeating: "c", count: 64))  hand-\(tag)-aarch64-apple-darwin.tar.gz",
        ]
        lines.append("\(digest ?? real)  Hive.dmg")
        let sums = Data((lines.joined(separator: "\n") + "\n").utf8)
        try sums.write(to: latest.appendingPathComponent("SHA256SUMS"))
        try sums.write(to: download.appendingPathComponent("SHA256SUMS"))
        return base
    }

    /// The running app, in an Applications folder of its own.
    func installed(version: String) throws -> URL {
        let applications = root.appendingPathComponent("Applications", isDirectory: true)
        return try makeApp(version: version, at: applications)
    }

    /// A newer app to put in a release, in a folder of its own.
    func built(version: String, identifier: String? = nil, sign: Bool = true) throws -> URL {
        try makeApp(version: version, at: root.appendingPathComponent("build-\(UUID().uuidString)"), identifier: identifier, sign: sign)
    }

    /// The app works: its signature is whole and its program runs.
    func works(_ app: URL, saying version: String) -> Bool {
        let verify = Command.runBlocking("/usr/bin/codesign", ["--verify", "--strict", app.path], environment: nil, currentDirectory: nil, timeout: 60)
        let run = Command.runBlocking(app.appendingPathComponent("Contents/MacOS/Hive").path, [], environment: nil, currentDirectory: nil, timeout: 10)
        return verify.succeeded && run.succeeded && run.stdout.trimmingCharacters(in: .whitespacesAndNewlines) == version
            && AppUpdate.bundleVersion(app) == version
    }

    func leftovers(beside app: URL) -> [String] {
        ((try? FileManager.default.contentsOfDirectory(atPath: app.deletingLastPathComponent().path)) ?? [])
            .filter { $0.hasPrefix(".Hive.app.update-") }
    }

    func cleanUp() {
        try? FileManager.default.removeItem(at: root)
    }

    var scratch: URL { root.appendingPathComponent("scratch", isDirectory: true) }

    // MARK: - Finding a release

    @Test func versionsCompareAsHiveComparesThem() {
        #expect(AppUpdate.isNewer("v0.2.0", than: "0.1.15"))
        #expect(AppUpdate.isNewer("0.1.16", than: "0.1.15"))
        #expect(AppUpdate.isNewer("0.10.0", than: "0.9.9"))
        #expect(!AppUpdate.isNewer("0.1.15", than: "0.1.15"), "an equal version is ignored")
        #expect(!AppUpdate.isNewer("v0.1.14", than: "0.1.15"), "an older version is ignored")
        #expect(!AppUpdate.isNewer("0.2.0-rc.1", than: "0.2.0"), "a pre-release ranks below its release")
        #expect(AppUpdate.isNewer("0.2.0", than: "0.2.0-rc.1"))
        #expect(AppUpdate.isNewer("0.2.0-rc.10", than: "0.2.0-rc.9"))
        #expect(!AppUpdate.isNewer("0.2.0", than: "dev"), "a build with no version is never offered one")
        #expect(!AppUpdate.isNewer("nonsense", than: "0.1.0"))
    }

    @Test func aNewerAppIsFoundAndAnOlderOrEqualOneIsIgnored() async throws {
        defer { cleanUp() }
        let base = try makeRelease(tag: "v0.3.0", app: try built(version: "0.3.0"))
        let found = try await AppUpdate.latest(base: URL(fileURLWithPath: base.path), scratch: scratch).get()
        #expect(found.tag == "v0.3.0")
        #expect(found.version == "0.3.0")
        #expect(found.image.path.hasSuffix("download/v0.3.0/Hive.dmg"))
        #expect(AppUpdatePolicy.menuTitle(found, running: "0.2.0") == "Update and Restart Hive.app…")
        #expect(AppUpdatePolicy.menuTitle(found, running: "0.3.0") == "Check for Hive.app Update…", "equal: nothing to offer")
        #expect(AppUpdatePolicy.menuTitle(found, running: "0.4.0") == "Check for Hive.app Update…", "older: nothing to offer")
        #expect(AppUpdatePolicy.menuTitle(nil, running: "0.2.0") == "Check for Hive.app Update…")
        #expect(names(in: scratch).isEmpty, "the look leaves nothing behind")
    }

    @Test func aReleaseWithNoAppOrNoHiveNamesNothing() {
        let base = URL(fileURLWithPath: "/nowhere")
        let source = base.appendingPathComponent("latest/download/SHA256SUMS")
        let hash = String(repeating: "d", count: 64)
        let noImage = AppUpdate.release(fromChecksums: "\(hash)  hive-v1.0.0-x86_64-apple-darwin.tar.gz\n", base: base, source: source)
        #expect(noImage == .failure(.noImage("v1.0.0")))
        let noHive = AppUpdate.release(fromChecksums: "\(hash)  Hive.dmg\n", base: base, source: source)
        #expect(noHive == .failure(.noRelease(source)))
        let two = AppUpdate.release(
            fromChecksums: "\(hash)  hive-v1.0.0-x86_64-apple-darwin.tar.gz\n\(hash)  hive-v1.0.1-aarch64-apple-darwin.tar.gz\n\(hash) *Hive.dmg\n",
            base: base, source: source
        )
        #expect(two == .failure(.manyReleases(["v1.0.0", "v1.0.1"])))
        let binaryMark = AppUpdate.release(fromChecksums: "\(hash)  hive-v1.0.0-x86_64-apple-darwin.tar.gz\n\(hash.uppercased()) *Hive.dmg\n", base: base, source: source)
        #expect(binaryMark == .success(.init(tag: "v1.0.0", image: base.appendingPathComponent("download/v1.0.0/Hive.dmg"), digest: hash)))
    }

    @Test func aMissingReleaseSaysWhereItLooked() async {
        defer { cleanUp() }
        let base = root.appendingPathComponent("no-releases")
        let result = await AppUpdate.latest(base: base, scratch: scratch)
        guard case .failure(.unreadable(let url, _)) = result else {
            Issue.record("expected unreadable, got \(result)")
            return
        }
        #expect(url.path.hasSuffix("no-releases/latest/download/SHA256SUMS"))
    }

    @Test func theLineIsSaidOncePerReleaseAndNotWhenOff() {
        let release = AppUpdate.Release(tag: "v0.3.0", image: URL(fileURLWithPath: "/x"), digest: "")
        let fresh = AppUpdatePolicy(enabled: true, lastCheck: nil, announced: nil)
        #expect(fresh.line(release, running: "0.2.0") == "Hive.app 0.3.0 is available; this one is 0.2.0.")
        #expect(AppUpdatePolicy(enabled: true, lastCheck: nil, announced: "v0.3.0").line(release, running: "0.2.0") == nil, "said already")
        #expect(AppUpdatePolicy(enabled: true, lastCheck: nil, announced: "v0.2.5").line(release, running: "0.2.0") != nil, "a newer release is said again")
        #expect(AppUpdatePolicy(enabled: false, lastCheck: nil, announced: nil).line(release, running: "0.2.0") == nil)
        #expect(fresh.line(release, running: "0.3.0") == nil)
    }

    // MARK: - When it looks: at launch and once an hour, as hive does

    let now = Date(timeIntervalSince1970: 1_000_000)
    func policy(lastCheck: Date?, enabled: Bool = true) -> AppUpdatePolicy {
        AppUpdatePolicy(enabled: enabled, lastCheck: lastCheck, announced: nil)
    }

    @Test func theLookIsHourly() {
        #expect(AppUpdatePolicy.interval == 3600, "hive's own CHECK_HOURS is 1")
    }

    @Test func aLookIsDueAtLaunch() {
        #expect(policy(lastCheck: nil).due(now: now), "never looked: look at launch")
        #expect(policy(lastCheck: nil).wait(now: now) == 0)
    }

    @Test func aLookIsDueAfterAnHour() {
        #expect(policy(lastCheck: now.addingTimeInterval(-3600)).due(now: now))
        #expect(policy(lastCheck: now.addingTimeInterval(-3601)).due(now: now))
        #expect(policy(lastCheck: now.addingTimeInterval(-25 * 3600)).due(now: now))
        #expect(policy(lastCheck: now.addingTimeInterval(3600)).due(now: now), "a clock set back is due")
        #expect(policy(lastCheck: now.addingTimeInterval(-3600)).wait(now: now) == 0)
    }

    @Test func aLookIsNotDueInsideTheHour() {
        #expect(!policy(lastCheck: now).due(now: now))
        #expect(!policy(lastCheck: now.addingTimeInterval(-60)).due(now: now))
        #expect(!policy(lastCheck: now.addingTimeInterval(-3599)).due(now: now))
        // The app wakes when the next look is due, at most ten minutes on.
        #expect(policy(lastCheck: now.addingTimeInterval(-3300)).wait(now: now) == 300)
        #expect(policy(lastCheck: now.addingTimeInterval(-60)).wait(now: now) == AppUpdatePolicy.recheck)
    }

    @Test func theLookIsOffWhenAppUpdateCheckIsOff() {
        #expect(!policy(lastCheck: nil, enabled: false).due(now: now), "not even at launch")
        #expect(!policy(lastCheck: now.addingTimeInterval(-3600), enabled: false).due(now: now))
        #expect(!policy(lastCheck: now.addingTimeInterval(-25 * 3600), enabled: false).due(now: now))
        // It still wakes now and then, so turning the setting on is heard.
        #expect(policy(lastCheck: nil, enabled: false).wait(now: now) == AppUpdatePolicy.recheck)
    }

    @Test func aTestRunMayLookMoreOften() {
        let quick = AppUpdatePolicy(enabled: true, lastCheck: now.addingTimeInterval(-5), announced: nil, every: 5)
        #expect(quick.due(now: now))
        #expect(!AppUpdatePolicy(enabled: true, lastCheck: now.addingTimeInterval(-4), announced: nil, every: 5).due(now: now))
        #expect(AppUpdatePolicy(enabled: true, lastCheck: nil, announced: nil, every: 0).every == AppUpdatePolicy.interval)
    }

    // MARK: - The console's words

    let release = AppUpdate.Release(tag: "v0.3.0", image: URL(fileURLWithPath: "/x"), digest: "")

    @Test func theMenuAndTheButtonUseTheConsolesWords() {
        #expect(AppUpdatePolicy.menuTitle(release, running: "0.2.0") == "Update and Restart Hive.app…")
        #expect(AppUpdatePolicy.menuTitle(release, running: "0.3.0") == "Check for Hive.app Update…")
        #expect(AppUpdatePolicy.button == "Update and restart")
        let words = AppUpdatePolicy.confirm(release, running: "0.2.0", work: AppUpdateWork(console: .app, sessions: 0, runs: 0))
        #expect(words.title == "Update Hive.app to 0.3.0 and restart?")
        #expect(words.action == "Update and restart")
        #expect(words.dismiss == "Not now")
    }

    @Test func theNewAppSaysOnceThatItIsNowOnItsVersion() {
        #expect(AppUpdatePolicy.updatedLine(from: "0.2.0", running: "0.3.0") == "Hive.app is now on 0.3.0.")
        #expect(AppUpdatePolicy.updatedLine(from: "0.3.0", running: "0.3.0") == nil, "not updated")
        #expect(AppUpdatePolicy.updatedLine(from: nil, running: "0.3.0") == nil)
        #expect(AppUpdatePolicy.updatedLine(from: "", running: "0.3.0") == nil)
    }

    @Test func theDialogSaysWhatHappensToSessionsInProgress() {
        let two = AppUpdatePolicy.confirm(release, running: "0.2.0", work: AppUpdateWork(console: .app, sessions: 2, runs: 1))
        #expect(two.lines.first == "First Hive downloads Hive.dmg of v0.3.0, checks it against the release's SHA256SUMS and checks that the app inside is signed as this one is (0.2.0). Everything keeps running meanwhile.")
        #expect(two.lines[1] == "Then Hive.app restarts on it, and the console it started restarts with it. 2 sessions are in progress: each is put on hold and carries on by itself afterwards.")
        #expect(two.lines[2] == "1 run in progress is not touched: runs belong to the runner, which Hive.app neither starts nor stops.")
        let one = AppUpdatePolicy.confirm(release, running: "0.2.0", work: AppUpdateWork(console: .app, sessions: 1))
        #expect(one.lines[1].hasSuffix("1 session is in progress: each is put on hold and carries on by itself afterwards."))
        #expect(one.lines[2] == "Runs are not touched: they belong to the runner, which Hive.app neither starts nor stops.")
        let none = AppUpdatePolicy.confirm(release, running: "0.2.0", work: AppUpdateWork(console: .app, sessions: 0))
        #expect(none.lines[1].hasSuffix("No session is in progress right now; one that starts meanwhile is put on hold and carries on by itself afterwards."))
        let unknown = AppUpdatePolicy.confirm(release, running: "0.2.0", work: AppUpdateWork(console: .app))
        #expect(unknown.lines[1].hasSuffix("A session in progress is put on hold and carries on by itself afterwards."))
    }

    @Test func aConsoleTheAppDidNotStartKeepsRunning() {
        let service = AppUpdatePolicy.confirm(release, running: "0.2.0", work: AppUpdateWork(console: .service, sessions: 3))
        #expect(service.lines[1] == "Then Hive.app restarts on it. The console is the hive.hub service's and keeps running, so sessions in progress go on without a pause.")
        let terminal = AppUpdatePolicy.confirm(release, running: "0.2.0", work: AppUpdateWork(console: .elsewhere))
        #expect(terminal.lines[1].contains("was not started by the app"))
        #expect(!terminal.lines.joined().contains("put on hold"), "nothing is put on hold that keeps running")
    }

    @Test func workInProgressIsReadAsTheConsoleCountsIt() {
        let chat = Data(#"{"conversations":[{"status":"running"},{"status":"idle"},{"status":"running"},{"status":"waiting"}],"tasks":[]}"#.utf8)
        #expect(AppUpdateWork.sessions(chat: chat) == 2)
        #expect(AppUpdateWork.sessions(chat: Data("{}".utf8)) == nil)
        #expect(AppUpdateWork.runs(runner: Data(#"{"jobs":{"running":3,"queued":1}}"#.utf8)) == 3)
        #expect(AppUpdateWork.runs(runner: Data("not json".utf8)) == nil)
    }

    // MARK: - Installing

    @Test func aNewerAppSignedTheSameWayIsPutInPlace() async throws {
        defer { cleanUp() }
        let app = try installed(version: "0.2.0")
        let base = try makeRelease(tag: "v0.3.0", app: try built(version: "0.3.0"))
        let release = try await AppUpdate.latest(base: base, scratch: scratch).get()

        let result = await AppUpdate.install(release, over: app, scratch: scratch)

        #expect(result == .success(app.standardizedFileURL))
        #expect(works(app, saying: "0.3.0"))
        #expect(leftovers(beside: app).count == 1, "the old app stays aside until the next launch")
        #expect(AppUpdate.sweep(beside: app).count == 1)
        #expect(leftovers(beside: app).isEmpty)
        #expect(names(in: scratch).isEmpty, "the download is removed")
        #expect(works(app, saying: "0.3.0"))
    }

    @Test func aHiveDmgWhoseChecksumIsWrongIsRefused() async throws {
        defer { cleanUp() }
        let app = try installed(version: "0.2.0")
        let base = try makeRelease(tag: "v0.3.0", app: try built(version: "0.3.0"), digest: String(repeating: "0", count: 64))
        let release = try await AppUpdate.latest(base: base, scratch: scratch).get()

        let result = await AppUpdate.install(release, over: app, scratch: scratch)

        #expect(result == .failure(.checksum(tag: "v0.3.0")))
        #expect(works(app, saying: "0.2.0"))
        #expect(leftovers(beside: app).isEmpty)
        #expect(names(in: scratch).isEmpty)
    }

    @Test func anAppSignedOtherwiseIsRefused() async throws {
        defer { cleanUp() }
        let app = try installed(version: "0.2.0")
        let base = try makeRelease(tag: "v0.3.0", app: try built(version: "0.3.0", identifier: "dev.someone.else"))
        let release = try await AppUpdate.latest(base: base, scratch: scratch).get()

        let result = await AppUpdate.install(release, over: app, scratch: scratch)

        guard case .failure(.otherSigner(let why)) = result else {
            Issue.record("expected otherSigner, got \(result)")
            return
        }
        #expect(why.contains("identifier \"\(bundleID)\""), "\(why)")
        #expect(works(app, saying: "0.2.0"))
        #expect(leftovers(beside: app).isEmpty)
    }

    @Test func anUnsignedAppIsRefused() async throws {
        defer { cleanUp() }
        let app = try installed(version: "0.2.0")
        let base = try makeRelease(tag: "v0.3.0", app: try built(version: "0.3.0", sign: false))
        let release = try await AppUpdate.latest(base: base, scratch: scratch).get()

        let result = await AppUpdate.install(release, over: app, scratch: scratch)

        guard case .failure(.otherSigner) = result else {
            Issue.record("expected otherSigner, got \(result)")
            return
        }
        #expect(works(app, saying: "0.2.0"))
    }

    @Test func anOlderAppIsNeverPutInPlaceOfANewerOne() async throws {
        defer { cleanUp() }
        let app = try installed(version: "0.4.0")
        // A release that says 0.5.0 but carries an app of 0.3.0.
        let base = try makeRelease(tag: "v0.5.0", app: try built(version: "0.3.0"))
        let release = try await AppUpdate.latest(base: base, scratch: scratch).get()

        let mislabelled = await AppUpdate.install(release, over: app, scratch: scratch)
        #expect(mislabelled == .failure(.notNewer(found: "0.3.0", running: "0.4.0")))
        #expect(works(app, saying: "0.4.0"))

        let older = AppUpdate.Release(tag: "v0.3.0", image: release.image, digest: release.digest)
        let refused = await AppUpdate.install(older, over: app, scratch: scratch)
        #expect(refused == .failure(.notNewer(found: "0.3.0", running: "0.4.0")))
        let equal = AppUpdate.Release(tag: "v0.4.0", image: release.image, digest: release.digest)
        #expect(await AppUpdate.install(equal, over: app, scratch: scratch) == .failure(.notNewer(found: "0.4.0", running: "0.4.0")))
        #expect(works(app, saying: "0.4.0"))
        #expect(leftovers(beside: app).isEmpty)
    }

    @Test func anInterruptedUpdateLeavesAWorkingApp() async throws {
        defer { cleanUp() }
        let app = try installed(version: "0.2.0")
        let base = try makeRelease(tag: "v0.3.0", app: try built(version: "0.3.0"))
        let release = try await AppUpdate.latest(base: base, scratch: scratch).get()

        // Stopped once the image is downloaded: the old app, untouched.
        #expect(await AppUpdate.install(release, over: app, scratch: scratch, stopAfter: .downloaded) == .failure(.interrupted(.downloaded)))
        #expect(works(app, saying: "0.2.0"))

        // Stopped with the new app copied out beside it, before the swap:
        // still the old app; the next launch removes the copy.
        #expect(await AppUpdate.install(release, over: app, scratch: scratch, stopAfter: .staged) == .failure(.interrupted(.staged)))
        #expect(works(app, saying: "0.2.0"))
        #expect(leftovers(beside: app).count == 1)
        AppUpdate.sweep(beside: app)
        #expect(leftovers(beside: app).isEmpty)
        #expect(works(app, saying: "0.2.0"))

        // Stopped right after the swap: the new app, whole.
        #expect(await AppUpdate.install(release, over: app, scratch: scratch, stopAfter: .swapped) == .failure(.interrupted(.swapped)))
        #expect(works(app, saying: "0.3.0"))
        AppUpdate.sweep(beside: app)
        #expect(works(app, saying: "0.3.0"))
        #expect(leftovers(beside: app).isEmpty)

        // A download that breaks off: the old app, nothing left anywhere.
        let broken = AppUpdate.Release(tag: "v0.4.0", image: base.appendingPathComponent("download/v0.4.0/Hive.dmg"), digest: release.digest)
        guard case .failure(.download) = await AppUpdate.install(broken, over: app, scratch: scratch) else {
            Issue.record("a missing Hive.dmg must fail the download")
            return
        }
        #expect(works(app, saying: "0.3.0"))
        #expect(leftovers(beside: app).isEmpty)
    }

    @Test func aSwapThatCannotHappenLeavesTheOldApp() throws {
        defer { cleanUp() }
        let app = try installed(version: "0.2.0")
        let missing = root.appendingPathComponent("not-there/Hive.app")
        #expect(AppUpdate.swap(missing, app) != nil)
        #expect(works(app, saying: "0.2.0"))
    }

    @Test func anAppThatIsNotABundleOrNotSignedCannotUpdate() async throws {
        defer { cleanUp() }
        let release = AppUpdate.Release(tag: "v9.0.0", image: root.appendingPathComponent("x.dmg"), digest: "")
        #expect(await AppUpdate.install(release, over: root.appendingPathComponent("Hive"), scratch: scratch) == .failure(.notABundle))
        let unsigned = try makeApp(version: "0.2.0", at: root.appendingPathComponent("plain"), sign: false)
        #expect(await AppUpdate.install(release, over: unsigned, scratch: scratch) == .failure(.unsigned))
    }

    @Test func relaunchWaitsForTheOldProcess() {
        let args = AppUpdate.relaunchArguments(waitingFor: 4242, command: ["/usr/bin/open", "-n", "/Applications/Hive.app"])
        #expect(args.first == "-c")
        #expect(args[1].contains("kill -0 4242"))
        #expect(Array(args.dropFirst(2)) == ["/usr/bin/open", "-n", "/Applications/Hive.app"])
    }

    func names(in folder: URL) -> [String] {
        ((try? FileManager.default.contentsOfDirectory(atPath: folder.path)) ?? []).sorted()
    }
}
