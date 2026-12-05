import Foundation

/// The real world: launchd, the hub's health route, a hive child process.
@MainActor
public final class LiveWorld: HubWorld {
    private let defaults: UserDefaults
    private var loginPath: String??
    /// A test run (`-EphemeralRun YES`, scripts/check.sh): launchd is neither
    /// asked about nor changed. Its jobs belong to the person at the Mac,
    /// whatever home the run pretends to have.
    private let testRun: Bool

    public init(defaults: UserDefaults = .standard, testRun: Bool = false) {
        self.defaults = defaults
        self.testRun = testRun
    }

    private var userHome: URL { FileManager.default.homeDirectoryForCurrentUser }
    private var userShell: String? { ShellPath.userShell(environment: ProcessInfo.processInfo.environment) }

    /// What a new terminal has on its PATH, asked of a login shell once.
    private func loginShellPath() async -> String? {
        if loginPath == nil {
            loginPath = .some(await LoginShell.path(shell: userShell))
        }
        return loginPath ?? nil
    }

    public func readSetup() -> HiveSetup {
        SetupReader.read(
            overrides: .from(defaults),
            environment: ProcessInfo.processInfo.environment,
            userHome: FileManager.default.homeDirectoryForCurrentUser
        )
    }

    public func probe(_ url: URL) async -> ProbeResult {
        await HubProbe().check(url)
    }

    public func job(_ label: String) async -> LaunchdJob {
        await Launchd.job(label)
    }

    public func kickstart(_ label: String, restart: Bool) async {
        await Launchd.kickstart(label, restart: restart)
    }

    public func bootstrap(_ plist: URL) async {
        await Launchd.bootstrap(plist)
    }

    public func fileExists(_ url: URL) -> Bool {
        FileManager.default.fileExists(atPath: url.path)
    }

    public func childEnvironment(for setup: HiveSetup) async -> [String: String] {
        let base = ProcessInfo.processInfo.environment
        var path: String?
        if setup.hubService == nil, setup.daemonService == nil {
            // No unit recorded a PATH: ask a login shell once, like a new terminal.
            path = await loginShellPath()
        }
        return setup.childEnvironment(base: base, loginPath: path)
    }

    public func launchHub(_ setup: HiveSetup, port: Int, environment: [String: String]) throws -> any OwnedHub {
        let bin = setup.home.appendingPathComponent("bin", isDirectory: true)
        let workingDirectory = fileExists(bin) ? bin : FileManager.default.homeDirectoryForCurrentUser
        return try HubProcess.launch(
            binary: setup.binary, port: port, environment: environment, log: setup.appHubLog,
            workingDirectory: workingDirectory
        )
    }

    public func runInit(_ setup: HiveSetup, folder: URL, environment: [String: String]) async -> CommandResult {
        await Command.run(
            setup.binary.path, ["init", folder.path], environment: environment, currentDirectory: folder, timeout: 120
        )
    }

    /// Asked of the bundle each time: an app opened from its disk image runs
    /// from a path macOS makes up for that launch.
    public func bundledHive() -> URL? {
        let bundle = Bundle.main.bundleURL
        return HiveInstall.bundled(in: bundle.pathExtension == "app" ? bundle : nil)
    }

    public func installHive(to destination: URL) async -> Result<HiveInstall.Done, HiveInstall.Failure> {
        let source = bundledHive()
        return await withCheckedContinuation { continuation in
            DispatchQueue.global(qos: .userInitiated).async {
                continuation.resume(returning: HiveInstall.run(from: source, to: destination))
            }
        }
    }

    public func makeStore(_ setup: HiveSetup, environment: [String: String]) async -> CommandResult {
        await Command.run(
            setup.binary.path, ["init", "--store-only"], environment: environment,
            currentDirectory: setup.binary.deletingLastPathComponent(), timeout: 120
        )
    }

    public func profileToChange(bin: URL) -> URL? {
        let profile = ShellPath.profile(shell: userShell, home: userHome)
        // The login PATH takes a shell to ask; the screen reads the file alone.
        return ShellPath.present(bin: bin, loginPath: nil, profile: profile, home: userHome) ? nil : profile
    }

    public func addToTerminalPath(bin: URL) async -> ShellPath.Outcome {
        let loginPath = await loginShellPath()
        return ShellPath.ensure(shell: userShell, bin: bin, home: userHome, loginPath: loginPath)
    }

    public func servicesInTheWay() async -> BackgroundServices.Obstacle? {
        let agents = userHome.appendingPathComponent("Library/LaunchAgents", isDirectory: true)
        var jobs: [String: BackgroundServices.Job] = [:]
        if !testRun {
            for label in BackgroundServices.labels {
                jobs[label] = await Launchd.ask(label)
            }
        }
        return BackgroundServices.inTheWay(agents: agents, jobs: jobs) {
            FileManager.default.fileExists(atPath: $0.path)
        }
    }

    /// hive writes the units and loads them, as from a terminal. A test run
    /// asks hive for the preview only, so nothing reaches launchd.
    public func installServices(_ setup: HiveSetup, environment: [String: String]) async -> BackgroundServices.Outcome {
        let folder = setup.binary.deletingLastPathComponent()
        func hive(_ arguments: [String]) async -> CommandResult {
            let result = await Command.run(
                setup.binary.path, arguments, environment: environment, currentDirectory: folder, timeout: 120
            )
            let said = [result.stdout, result.stderr]
                .map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }.filter { !$0.isEmpty }
                .joined(separator: "\n")
            recordSetUp("$ hive \(arguments.joined(separator: " ")) -> \(result.timedOut ? "timed out" : "exit \(result.status)")\n\(said)", setup: setup)
            return result
        }
        let result = await hive(BackgroundServices.arguments(port: setup.port, preview: testRun))
        if result.succeeded { return testRun ? .previewed : .installed }
        // Nothing held Hive's labels before this install, so all it wrote is its own.
        if !testRun { _ = await hive(BackgroundServices.undoArguments) }
        return .failed(BackgroundServices.reason(result))
    }

    public func recordSetUp(_ line: String, setup: HiveSetup) {
        HubProcess.appendLog(setup.setUpLog, "\(HubProcess.timestamp()) \(line)\n")
    }

    public func binaryStamp(_ url: URL) -> String? {
        guard let attributes = try? FileManager.default.attributesOfItem(atPath: url.path) else { return nil }
        let modified = (attributes[.modificationDate] as? Date)?.timeIntervalSince1970 ?? 0
        let size = (attributes[.size] as? NSNumber)?.int64Value ?? 0
        return "\(modified):\(size)"
    }

    public func logTail(_ url: URL) -> String? {
        LogTail.read(url)
    }

    public func sleep(seconds: Double) async throws {
        try await Task.sleep(nanoseconds: UInt64(max(seconds, 0) * 1_000_000_000))
    }

    public func now() -> Date {
        Date()
    }
}
