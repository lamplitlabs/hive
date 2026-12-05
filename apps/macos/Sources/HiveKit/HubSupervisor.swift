import Foundation
import os

/// Why the console cannot be shown, in the console's plain words.
public struct HubProblem: Equatable, Sendable {
    public enum Kind: Equatable, Sendable {
        /// No hive at this path: Hive is not installed (or moved).
        case hiveMissing(URL)
        /// No store yet: a first project (`hive init <folder>`) sets one up.
        case firstProject
        /// Another program answers on the console's port.
        case portBusy(Int)
        /// launchd's hive.hub would not come up.
        case serviceDown
        /// The console the app started kept stopping.
        case hubStopped
        /// The console at a `HubURL` override does not answer.
        case unreachable(URL)
    }

    public var kind: Kind
    public var title: String
    public var detail: String
    /// The log that says more, shown as a tail and openable in Console.
    public var log: URL?
    /// With `.hiveMissing`: Hive.app carries a hive it can put where it looks
    /// (`HubSupervisor.setUpHive`), so the screen offers that.
    public var canSetUp: Bool
    /// With `canSetUp`: the last try failed, and `detail` says why.
    public var setUpFailed: Bool

    public init(
        kind: Kind, title: String, detail: String, log: URL? = nil, canSetUp: Bool = false, setUpFailed: Bool = false
    ) {
        self.kind = kind
        self.title = title
        self.detail = detail
        self.log = log
        self.canSetUp = canSetUp
        self.setUpFailed = setUpFailed
    }
}

public enum HubState: Equatable, Sendable {
    /// Finding or starting the console; the words say what is happening.
    case connecting(String)
    case ready(URL)
    /// The console answered before and does not now (a restart, an update, a
    /// handover); windows that still show a page keep it.
    case reconnecting(URL, String)
    case problem(HubProblem)

    public var consoleURL: URL? {
        switch self {
        case .ready(let url), .reconnecting(let url, _): return url
        case .connecting, .problem: return nil
        }
    }

    /// Whether a line for the owner (`HubSupervisor.onNotice`) can be shown
    /// now and be read where it belongs: over the console once a page of it
    /// has loaded in a window, or over the screen that says why there is no
    /// console. While Hive is being found or started the window says so,
    /// and a line shown then is gone before the console is there.
    public func showsNotices(pageLoaded: Bool) -> Bool {
        switch self {
        case .ready: return pageLoaded
        case .problem: return true
        case .connecting, .reconnecting: return false
        }
    }
}

/// Everything the supervisor does to the outside world, so its decisions can
/// be tested without launchd, a port or a hive binary.
@MainActor
public protocol HubWorld: AnyObject {
    func readSetup() -> HiveSetup
    func probe(_ url: URL) async -> ProbeResult
    func job(_ label: String) async -> LaunchdJob
    func kickstart(_ label: String, restart: Bool) async
    func bootstrap(_ plist: URL) async
    func fileExists(_ url: URL) -> Bool
    func childEnvironment(for setup: HiveSetup) async -> [String: String]
    func launchHub(_ setup: HiveSetup, port: Int, environment: [String: String]) throws -> any OwnedHub
    func runInit(_ setup: HiveSetup, folder: URL, environment: [String: String]) async -> CommandResult
    /// The hive inside Hive.app, when the bundle holds one (HiveInstall).
    func bundledHive() -> URL?
    /// Puts the app's hive at `destination` when nothing is there.
    func installHive(to destination: URL) async -> Result<HiveInstall.Done, HiveInstall.Failure>
    /// `hive init --store-only`: the store a first `hive hub` in a terminal makes.
    func makeStore(_ setup: HiveSetup, environment: [String: String]) async -> CommandResult
    /// The login profile a first set-up would add its one line to
    /// (ShellPath), named on the screen before the press; nil when that
    /// profile names `bin` already.
    func profileToChange(bin: URL) -> URL?
    /// Puts `bin` on the PATH of the owner's terminal unless it is there.
    func addToTerminalPath(bin: URL) async -> ShellPath.Outcome
    /// What already holds one of Hive's launchd labels on this Mac
    /// (BackgroundServices.inTheWay); nil when nothing does.
    func servicesInTheWay() async -> BackgroundServices.Obstacle?
    /// `hive service install`: the runner and the console as launchd services.
    func installServices(_ setup: HiveSetup, environment: [String: String]) async -> BackgroundServices.Outcome
    /// One line of what a set-up did, kept in the set-up's log (`HiveSetup.setUpLog`).
    func recordSetUp(_ line: String, setup: HiveSetup)
    /// Changes when the binary is replaced (mtime and size).
    func binaryStamp(_ url: URL) -> String?
    func logTail(_ url: URL) -> String?
    func sleep(seconds: Double) async throws
    func now() -> Date
}

/// A console the app started; HubProcess in the app, a fake in tests.
@MainActor
public protocol OwnedHub: AnyObject {
    var port: Int { get }
    var servingURL: URL? { get }
    var exit: HubExit? { get }
    /// Ended, as far as the operating system knows (ahead of `exit`).
    var hasExited: Bool { get }
    var onEvent: ((HubProcess.Event) -> Void)? { get set }
    func terminate(grace: TimeInterval) async
    func requestStop()
    func forceStop()
}

extension HubProcess: OwnedHub {}

/// Keeps one console reachable for every window: the launchd service's when
/// `hive service install` set one up, a `hive hub` of the app's own when
/// not (until the console's "Keep Hive running" hands it over), or the one
/// the owner pointed the app at.
@MainActor
public final class HubSupervisor {
    public private(set) var state: HubState = .connecting("Looking for Hive…")
    public private(set) var setup: HiveSetup
    /// True from "Set up Hive on this Mac" until Hive answers or the set-up
    /// fails: a window says what is happening instead of keeping its welcome.
    public private(set) var settingUp = false

    /// How long the service may take to answer again: up to 17 s of shutdown,
    /// launchd's 30 s throttle, then the store and conversations reopening.
    public var serviceGrace: TimeInterval = 90
    /// How long an app-started console may take to print its Serving line.
    public var startGrace: TimeInterval = 60
    /// How often the app's own console is checked for a new binary or a service.
    public var watchInterval: TimeInterval = 15

    /// One plain line for the owner that stops nothing (the copy of hive
    /// could not be signed, a first set-up left a step undone); the app
    /// shows it in its windows.
    public var onNotice: ((String) -> Void)?

    private let world: any HubWorld
    private var observers: [UUID: (HubState) -> Void] = [:]
    private var flow: Task<Void, Never>?
    private var watcher: Task<Void, Never>?
    private var owned: (any OwnedHub)?
    /// A console the app is stopping to replace; none starts until it is gone.
    private var retiring: (any OwnedHub)?
    private var ownedStamp: String?
    /// The spawn flow decides what an early exit means; the event handler
    /// handles exits once the console is up.
    private var spawning = false
    private var stopping = false
    private var unexpectedExits: [Date] = []
    private var serviceSeenAt: Date?
    private let log = Logger(subsystem: AppIdentity.bundleID, category: "supervisor")

    public init(world: any HubWorld) {
        self.world = world
        self.setup = world.readSetup()
    }

    /// Whether quitting the app stops the console (it started it).
    public var ownsRunningHub: Bool { owned != nil && owned?.exit == nil }

    @discardableResult
    public func observe(_ observer: @escaping (HubState) -> Void) -> UUID {
        let token = UUID()
        observers[token] = observer
        observer(state)
        return token
    }

    public func removeObserver(_ token: UUID) {
        observers[token] = nil
    }

    public func start() {
        begin { await $0.connect() }
    }

    /// Try Again on the problem screen.
    public func retry() {
        unexpectedExits.removeAll()
        begin { await $0.connect() }
    }

    /// "Set up Hive on this Mac", on a Mac with no hive where the app looks:
    /// the app's own copy goes there (never over one that is there), the
    /// store is made, and the console starts as it does on any other launch.
    ///
    /// A first set-up (the home held no store) does the rest of an install
    /// too, as its screen said before the press (`setUpSummary`): hive goes
    /// on the PATH of the owner's terminal and, with `keepRunning`, the
    /// services that keep Hive running are installed, each only where it is
    /// missing. Putting the program back into a home that was set up before
    /// changes nothing else. `keepRunning` is false on a Mac that works for
    /// a brain: its jobs come through hive-hand, and a runner of its own is
    /// the owner's to ask for (Hive > Keep Hive Running…).
    public func setUpHive(keepRunning: Bool = true) {
        unexpectedExits.removeAll()
        begin(settingUp: true) { await $0.installThenConnect(keepRunning: keepRunning) }
        say("Setting up Hive…")
    }

    /// What "Set up Hive on this Mac" puts on this Mac, for the screen that
    /// offers it: the program, the line in the shell's profile and, with
    /// `keepRunning`, the services. Each is named only when the press would
    /// add it: a home that was set up before gets its program back and
    /// nothing else, a profile that names the folder gets no second line,
    /// and services that are there stay as they are.
    public func setUpSummary(keepRunning: Bool = true) -> String {
        let bin = setup.installedBinary.deletingLastPathComponent()
        let folder = Self.tilde(bin.path)
        guard !world.fileExists(setup.store), !world.fileExists(setup.legacyStore) else {
            return "Setting it up puts the hive program back in `\(folder)`."
        }
        var steps = ["puts the hive program in `\(folder)`"]
        if let profile = world.profileToChange(bin: bin) {
            steps.append("adds one line to `\(Self.tilde(profile.path))` so Terminal finds it")
        }
        if keepRunning, setup.hubOverride == nil, setup.hubService == nil, setup.daemonService == nil {
            steps.append("installs the two services that keep Hive running in the background from login on")
        }
        let last = steps.removeLast()
        switch steps.count {
        case 0: return "Setting it up \(last)."
        case 1: return "Setting it up \(steps[0]) and \(last)."
        default: return "Setting it up \(steps.joined(separator: ", ")), and \(last)."
        }
    }

    /// A window could not reach the console (a navigation failed to connect).
    public func consoleLooksDown() {
        guard case .ready(let url) = state else { return }
        begin { supervisor in
            if await supervisor.world.probe(url) == .hive {
                // A blip: say ready again so the window loads what it wanted.
                supervisor.become(.ready(url))
                return
            }
            supervisor.become(.reconnecting(url, "Reconnecting to Hive…"))
            await supervisor.connect()
        }
    }

    /// After sleep: the console may have restarted, the app's own may be gone,
    /// and a wait that spanned the sleep has outlived its deadline without
    /// the console having had the time; start that wait again.
    public func checkAfterWake() {
        switch state {
        case .ready:
            consoleLooksDown()
        case .connecting, .reconnecting:
            retry()
        case .problem(let problem):
            switch problem.kind {
            case .serviceDown, .hubStopped, .unreachable, .portBusy: retry()
            case .hiveMissing, .firstProject: break
            }
        }
    }

    /// Registers the first project (`hive init <folder>`), which creates the
    /// store, then starts the console.
    public func createFirstProject(at folder: URL) async -> CommandResult {
        let setup = world.readSetup()
        let environment = await world.childEnvironment(for: setup)
        let result = await world.runInit(setup, folder: folder, environment: environment)
        if result.succeeded { retry() }
        return result
    }

    /// Quitting: stop the console the app started. The service's is left alone.
    /// The hub drains its connections (5 s) and ends working conversations
    /// (12 s) on its way out; launchd gives it 20 s, so does the app.
    public static let stopGrace: TimeInterval = 20

    public func shutdown() async {
        beginShutdown()
        if let hub = owned, hub.exit == nil {
            await hub.terminate(grace: Self.stopGrace)
        }
    }

    /// Quitting, without awaiting anything: AppKit waits for the app's reply
    /// inside the call that asked it to quit, so the app polls
    /// `ownedHubStopped` from a run-loop timer instead of awaiting a task.
    public func beginShutdown() {
        stopping = true
        flow?.cancel()
        watcher?.cancel()
        if let hub = owned, hub.exit == nil {
            log.notice("stopping the app's console (port \(hub.port, privacy: .public))")
            hub.requestStop()
        }
    }

    /// True once the console the app started has ended (or there was none).
    public var ownedHubStopped: Bool {
        guard let hub = owned else { return true }
        return hub.exit != nil || hub.hasExited
    }

    /// The console outlived its grace: kill it.
    public func forceStopOwnedHub() {
        guard let hub = owned, hub.exit == nil else { return }
        log.error("the app's console outlived its grace; killing it")
        hub.forceStop()
    }

    // MARK: - Flows

    private func begin(settingUp: Bool = false, _ body: @escaping @MainActor (HubSupervisor) async -> Void) {
        flow?.cancel()
        self.settingUp = settingUp
        flow = Task { @MainActor [weak self] in
            guard let self else { return }
            await body(self)
        }
    }

    private func connect() async {
        if let old = retiring, !old.hasExited {
            say("Restarting Hive…")
            await old.terminate(grace: 20)
        }
        retiring = nil
        guard !Task.isCancelled else { return }
        setup = world.readSetup()
        if let url = setup.hubOverride {
            await connectOverride(url)
        } else if setup.hubService != nil, !ownsRunningHub {
            await connectService()
        } else {
            await connectOwned()
        }
    }

    private func installThenConnect(keepRunning: Bool) async {
        setup = world.readSetup()
        // A home that holds a store had a Hive before: only its program is put back.
        let first = !world.fileExists(setup.store) && !world.fileExists(setup.legacyStore)
        if !world.fileExists(setup.binary) {
            guard offersSetUp(setup.binary) else {
                become(.problem(missingProblem(setup.binary)))
                return
            }
            let outcome = await world.installHive(to: setup.installedBinary)
            guard !Task.isCancelled else { return }
            setup = world.readSetup()
            switch outcome {
            case .success(let done):
                record("put the app's hive at \(done.binary.path)")
                if let line = done.signingProblem {
                    record(line)
                    onNotice?(line)
                }
            case .failure(let failure):
                // One that got there meanwhile (a terminal's install) is the one to run.
                guard world.fileExists(setup.binary) else {
                    log.error("set up failed: \(failure.words, privacy: .public)")
                    become(.problem(missingProblem(setup.binary, failure: failure.words)))
                    return
                }
            }
        }
        // A console started without a terminal makes no store of its own.
        if setup.hubOverride == nil, setup.hubService == nil,
           !world.fileExists(setup.store), !world.fileExists(setup.legacyStore) {
            let environment = await world.childEnvironment(for: setup)
            guard !Task.isCancelled else { return }
            let made = await world.makeStore(setup, environment: environment)
            guard !Task.isCancelled else { return }
            if !made.succeeded {
                log.error("hive init --store-only failed: \(made.output, privacy: .public)")
                become(.problem(HubProblem(
                    kind: .hubStopped,
                    title: "Hive didn't start",
                    detail: "Hive is on this Mac now, at `\(Self.tilde(setup.binary.path))`, and it could not make its first files in `\(Self.tilde(setup.home.path))`: \(made.output.isEmpty ? "hive init ended with code \(made.status)" : made.output)"
                )))
                return
            }
            record("made the store in \(setup.home.path)")
        }
        if first {
            // A console the owner pointed the app at is theirs to keep running.
            await finishFirstSetUp(keepRunning: keepRunning && setup.hubOverride == nil)
            guard !Task.isCancelled else { return }
        }
        await connect()
    }

    /// The rest of a first set-up, after the program and the store: hive on
    /// the terminal's PATH, then the services. Neither stops the set-up. A
    /// step that could not be done is said in one line (`onNotice`) and
    /// written to the set-up's log, and Hive starts as it did before the app
    /// took these two steps: a console of the app's own, in this window.
    private func finishFirstSetUp(keepRunning: Bool) async {
        let bin = setup.binary.deletingLastPathComponent()
        if setup.binary.standardizedFileURL.path != setup.installedBinary.standardizedFileURL.path {
            // A hive that came another way while the welcome was shown
            // (Homebrew, cargo): whoever put it there keeps its folder on
            // the PATH, and the app adds no folder of theirs to a profile.
            record("hive is at \(setup.binary.path), which the app did not put there; the terminal's PATH was left as it is")
        } else {
            switch await world.addToTerminalPath(bin: bin) {
            case .added(let profile):
                record("added \(bin.path) to the terminal's PATH: one line at the end of \(profile.path)")
            case .present:
                record("a terminal finds hive already; no profile was changed")
            case .failed(let why):
                record("hive is not on the terminal's PATH: \(why)")
                onNotice?(ShellPath.notAddedLine)
            }
        }
        guard !Task.isCancelled, keepRunning else { return }

        // launchd knows a job by its label, for the whole user: units that
        // are there, whatever home they serve, are the owner's and stay.
        if setup.hubService != nil || setup.daemonService != nil {
            record("Hive's services are there already; left as they are")
            return
        }
        if let obstacle = await world.servicesInTheWay() {
            if obstacle.taken {
                record("the services were not installed: \(obstacle.words); it was left as it is")
                onNotice?(BackgroundServices.takenLine)
            } else {
                notKeptRunning(obstacle.words)
            }
            return
        }
        // The service's console needs its port. With something on it the
        // app's own console finds its way as before (a Hive there is used, a
        // free port is taken beside another program), which a service cannot.
        guard !Task.isCancelled else { return }
        switch await world.probe(setup.consoleURL) {
        case .unreachable:
            break
        case .hive:
            notKeptRunning("a Hive console answers on port \(setup.port) already")
            return
        case .notHive(let what):
            notKeptRunning("another program answers on port \(setup.port) (\(what))")
            return
        }
        guard !Task.isCancelled else { return }
        let environment = await world.childEnvironment(for: setup)
        guard !Task.isCancelled else { return }
        switch await world.installServices(setup, environment: environment) {
        case .installed:
            record("installed the services that keep Hive running (hive service install)")
        case .previewed:
            record("a test run: the services were shown and not installed")
        case .failed(let why):
            notKeptRunning(why)
        }
        setup = world.readSetup()
    }

    /// A first set-up that ends without the services: why, in the log, and
    /// where to do it, in one line for the owner.
    private func notKeptRunning(_ why: String) {
        record("the services were not installed: \(why)")
        onNotice?(BackgroundServices.notKeptLine)
    }

    private func record(_ line: String) {
        log.notice("set-up: \(line, privacy: .public)")
        world.recordSetUp(line, setup: setup)
    }

    /// The owner pointed the app at a console: wait for it, never start one.
    private func connectOverride(_ url: URL) async {
        say("Connecting to \(Self.address(url))…")
        if await waitForConsole(url, upTo: 30) {
            become(.ready(url))
        } else if !Task.isCancelled {
            become(.problem(HubProblem(
                kind: .unreachable(url),
                title: "Hive doesn't answer at \(Self.address(url))",
                detail: "The app was told to use the console at \(url.absoluteString) (the HubURL setting), and nothing answers there. Start that console, or remove the setting with `defaults delete \(AppIdentity.bundleID) HubURL`."
            )))
        }
    }

    /// launchd runs the console as hive.hub: wait out its restarts, start it
    /// when launchd has it stopped or unloaded, never start a second one.
    private func connectService() async {
        let url = setup.consoleURL
        switch await world.probe(url) {
        case .hive:
            become(.ready(url))
            return
        case .notHive:
            become(.problem(portBusyProblem(port: setup.port, service: true)))
            return
        case .unreachable:
            break
        }
        guard world.fileExists(setup.binary) else {
            become(.problem(missingProblem(setup.binary)))
            return
        }
        let deadline = world.now().addingTimeInterval(serviceGrace)
        var nudged = false
        var lastJob = LaunchdJob.notLoaded
        while !Task.isCancelled {
            let label = setup.hubService?.label ?? HiveSetup.hubLabel
            let job = await world.job(label)
            lastJob = job
            if !job.loaded, let plist = setup.hubService?.plist, !nudged {
                say("Starting Hive's console…")
                log.notice("\(label, privacy: .public) is not loaded; bootstrapping \(plist.path, privacy: .public)")
                await world.bootstrap(plist)
                nudged = true
            } else if job.loaded, !job.running, !nudged {
                say("Starting Hive's console…")
                log.notice("\(label, privacy: .public) is loaded but not running; kickstarting it")
                await world.kickstart(label, restart: false)
                nudged = true
            } else {
                say(settingUp ? "Starting Hive…" : "Hive is restarting…")
            }
            let answer = await waitForAnswer(url, upTo: 8)
            if answer == .hive {
                become(.ready(url))
                return
            }
            if case .notHive = answer {
                become(.problem(portBusyProblem(port: setup.port, service: true)))
                return
            }
            if world.now() >= deadline { break }
        }
        guard !Task.isCancelled else { return }
        var detail = "Hive's console runs in the background on this Mac, and it hasn't answered for \(Int(serviceGrace)) seconds."
        if let code = lastJob.lastExitCode, !lastJob.running {
            detail += " It last stopped with code \(code)."
        }
        detail += " The end of its log is below. Restart the Console tries again; if it still won't start, `hive service install` in a terminal sets it up afresh."
        become(.problem(HubProblem(
            kind: .serviceDown, title: "Hive's console didn't start", detail: detail, log: setup.serviceLog
        )))
    }

    /// No service: use a console someone already started on the port, or
    /// start one, as `hive hub` in a terminal would.
    private func connectOwned() async {
        if let hub = owned, hub.exit == nil {
            let url = hub.servingURL ?? HiveSetup.consoleURL(port: hub.port)
            say("Waiting for Hive…")
            if await waitForConsole(url, upTo: 30) {
                become(.ready(url))
                return
            }
            guard !Task.isCancelled else { return }
            log.error("the app's console runs but has not answered for 30 s; restarting it")
            stopWatching()
            owned = nil
            await hub.terminate(grace: 10)
        }
        let preferred = HiveSetup.consoleURL(port: setup.port)
        var port = setup.port
        switch await world.probe(preferred) {
        case .hive:
            // Someone started one (a terminal's `hive hub`): use it, own nothing.
            become(.ready(preferred))
            return
        case .notHive(let what):
            log.notice("port \(self.setup.port, privacy: .public) holds another program (\(what, privacy: .public)); the console takes a free port")
            port = 0
        case .unreachable:
            break
        }
        guard !Task.isCancelled else { return }
        guard world.fileExists(setup.binary) else {
            become(.problem(missingProblem(setup.binary)))
            return
        }
        guard world.fileExists(setup.store) || world.fileExists(setup.legacyStore) else {
            become(.problem(firstProjectProblem()))
            return
        }
        await spawn(port: port)
    }

    private func spawn(port: Int) async {
        say("Starting Hive…")
        let environment = await world.childEnvironment(for: setup)
        guard !Task.isCancelled else { return }
        let hub: any OwnedHub
        do {
            hub = try world.launchHub(setup, port: port, environment: environment)
        } catch {
            become(.problem(HubProblem(
                kind: .hubStopped,
                title: "Hive didn't start",
                detail: "The app could not run \(setup.binary.path): \(error).",
                log: setup.appHubLog
            )))
            return
        }
        owned = hub
        ownedStamp = world.binaryStamp(setup.binary)
        spawning = true
        defer { spawning = false }
        hub.onEvent = { [weak self, weak hub] event in
            guard let self, let hub else { return }
            self.ownedEvent(event, from: hub)
        }

        let deadline = world.now().addingTimeInterval(startGrace)
        while hub.servingURL == nil, hub.exit == nil, world.now() < deadline {
            guard (try? await world.sleep(seconds: 0.1)) != nil else { return }
        }
        guard !Task.isCancelled else { return }

        if let url = hub.servingURL, hub.exit == nil {
            if await waitForConsole(url, upTo: 20) {
                become(.ready(url))
                startWatching()
                return
            }
            guard !Task.isCancelled else { return }
        }

        switch hub.exit {
        case .portTaken?:
            // Taken between the check and the bind: whoever took it may be Hive.
            owned = nil
            let preferred = HiveSetup.consoleURL(port: setup.port)
            if await world.probe(preferred) == .hive {
                become(.ready(preferred))
            } else if port != 0 {
                await spawn(port: 0)
            } else {
                become(.problem(stoppedProblem("could not listen on any port")))
            }
        case .noStore?:
            owned = nil
            become(.problem(firstProjectProblem()))
        case let ended?:
            owned = nil
            become(.problem(stoppedProblem(ended.words)))
        case nil:
            owned = nil
            await hub.terminate(grace: 5)
            become(.problem(stoppedProblem("did not start serving within \(Int(startGrace)) seconds")))
        }
    }

    /// The app's console after it came up: a handover, a stop, a crash.
    private func ownedEvent(_ event: HubProcess.Event, from hub: any OwnedHub) {
        guard hub === owned else { return }
        switch event {
        case .line(.handingOver):
            if let url = state.consoleURL { become(.reconnecting(url, "Handing Hive over to its service…")) }
        case .line:
            break
        case .exited(let ended):
            guard !spawning, !stopping else { return }
            owned = nil
            stopWatching()
            switch ended {
            case .handedOver:
                log.notice("the console moved to the hive.hub service")
                begin { await $0.connect() }
            default:
                unexpectedExits.append(world.now())
                unexpectedExits = unexpectedExits.filter { world.now().timeIntervalSince($0) < 120 }
                if unexpectedExits.count >= 4 {
                    become(.problem(stoppedProblem("\(ended.words), four times in two minutes")))
                    return
                }
                if let url = state.consoleURL { become(.reconnecting(url, "Hive stopped; starting it again…")) }
                let pause = Double(unexpectedExits.count)
                begin { supervisor in
                    guard (try? await supervisor.world.sleep(seconds: pause)) != nil else { return }
                    await supervisor.connect()
                }
            }
        }
    }

    /// While the app's console runs: restart it onto a new hive binary (the
    /// service does the same with --restart-on-change), and give the port to
    /// a service someone installed from a terminal.
    private func startWatching() {
        stopWatching()
        serviceSeenAt = nil
        watcher = Task { @MainActor [weak self] in
            while !Task.isCancelled {
                guard let self, (try? await self.world.sleep(seconds: self.watchInterval)) != nil else { return }
                await self.watchOnce()
            }
        }
    }

    private func stopWatching() {
        watcher?.cancel()
        watcher = nil
    }

    private func watchOnce() async {
        guard let hub = owned, hub.exit == nil, case .ready(let url) = state else { return }
        let current = world.readSetup()
        if current.hubService != nil {
            // The console's own handover finishes in seconds; a service the
            // owner installed from a terminal waits for the port instead.
            let seen = serviceSeenAt ?? world.now()
            serviceSeenAt = seen
            if world.now().timeIntervalSince(seen) >= 60 {
                log.notice("a hive.hub service exists; stopping the app's console so it can serve")
                stopWatching()
                owned = nil
                retiring = hub
                become(.reconnecting(url, "Handing Hive over to its service…"))
                begin { await $0.connect() }
            }
            return
        }
        serviceSeenAt = nil
        let stamp = world.binaryStamp(setup.binary)
        if let stamp, let old = ownedStamp, stamp != old {
            log.notice("hive changed on disk; restarting the app's console onto it")
            stopWatching()
            owned = nil
            retiring = hub
            become(.reconnecting(url, "Restarting Hive on its new version…"))
            begin { await $0.connect() }
        }
    }

    // MARK: - Helpers

    private func become(_ next: HubState) {
        if next != state {
            log.notice("state: \(String(describing: next), privacy: .public)")
        }
        switch next {
        case .ready, .problem: settingUp = false
        case .connecting, .reconnecting: break
        }
        state = next
        for observer in observers.values { observer(next) }
    }

    /// New words for what is happening, keeping a console that was up as the one to come back to.
    private func say(_ words: String) {
        if let url = state.consoleURL {
            become(.reconnecting(url, words))
        } else {
            become(.connecting(words))
        }
    }

    private func waitForConsole(_ url: URL, upTo seconds: TimeInterval) async -> Bool {
        await waitForAnswer(url, upTo: seconds) == .hive
    }

    /// Probes until Hive or another program answers, or time runs out.
    private func waitForAnswer(_ url: URL, upTo seconds: TimeInterval) async -> ProbeResult {
        let deadline = world.now().addingTimeInterval(seconds)
        var pause = 0.25
        var last = ProbeResult.unreachable("not asked yet")
        while !Task.isCancelled {
            last = await world.probe(url)
            if case .unreachable = last {} else { return last }
            if world.now() >= deadline { return last }
            guard (try? await world.sleep(seconds: pause)) != nil else { return last }
            pause = min(pause * 1.6, 1.5)
        }
        return last
    }

    /// Whether the app can put its own hive where it found none: the bundle
    /// holds one, and the place it looks is the place an install goes. A
    /// `HiveBinary` that names another place is the owner's to put right.
    private func offersSetUp(_ binary: URL) -> Bool {
        world.bundledHive() != nil
            && binary.standardizedFileURL.path == setup.installedBinary.standardizedFileURL.path
    }

    /// No hive where the app looks: a welcome when the app can set Hive up
    /// itself, else where it looked and the README's install line.
    private func missingProblem(_ binary: URL, failure: String? = nil) -> HubProblem {
        let offered = offersSetUp(binary)
        if let failure {
            return HubProblem(
                kind: .hiveMissing(binary), title: "Hive could not be set up", detail: failure,
                canSetUp: offered, setUpFailed: true
            )
        }
        if offered {
            let folder = Self.tilde(binary.deletingLastPathComponent().path)
            // A home that holds a store had a Hive before: say what is gone, not a welcome.
            if world.fileExists(setup.store) || world.fileExists(setup.legacyStore) {
                return HubProblem(
                    kind: .hiveMissing(binary),
                    title: "The hive program is missing",
                    detail: "Hive was set up on this Mac before, and its program is no longer in `\(folder)`. Setting it up puts the program back. Your projects and everything else Hive keeps stay as they are.",
                    canSetUp: true
                )
            }
            return HubProblem(
                kind: .hiveMissing(binary),
                title: "Welcome to Hive",
                detail: "Hive runs coding agents on your own Mac, on the projects you choose. \(setUpSummary()) Your first steps open here.",
                canSetUp: true
            )
        }
        return HubProblem(
            kind: .hiveMissing(binary),
            title: "Hive is not on this Mac",
            detail: "The app looked for the hive program at `\(Self.tilde(binary.path))` and found none. To install it, run `\(HiveInstall.installLine)` in Terminal, then choose Try Again. Choose hive… points the app at one kept somewhere else."
        )
    }

    private func firstProjectProblem() -> HubProblem {
        HubProblem(
            kind: .firstProject,
            title: "Add your first project",
            detail: "Hive keeps everything it knows in \(Self.tilde(setup.home.path)), and that is empty so far. Choose a folder with a git checkout to start; it becomes your first project, as `hive init` does in a terminal."
        )
    }

    private func portBusyProblem(port: Int, service: Bool) -> HubProblem {
        HubProblem(
            kind: .portBusy(port),
            title: "Another program is using port \(port)",
            detail: service
                ? "Hive's console runs on 127.0.0.1:\(port), and something else answers there, so it can't start. Quit that program and try again."
                : "Something other than Hive answers on 127.0.0.1:\(port).",
            log: service ? setup.serviceLog : nil
        )
    }

    private func stoppedProblem(_ how: String) -> HubProblem {
        HubProblem(
            kind: .hubStopped,
            title: "Hive stopped",
            detail: "The console the app started \(how). The end of its log is below.",
            log: setup.appHubLog
        )
    }

    static func address(_ url: URL) -> String {
        guard let host = url.host else { return url.absoluteString }
        return url.port.map { "\(host):\($0)" } ?? host
    }

    static func tilde(_ path: String) -> String {
        let home = FileManager.default.homeDirectoryForCurrentUser.path
        return path.hasPrefix(home + "/") ? "~" + path.dropFirst(home.count) : path
    }
}
