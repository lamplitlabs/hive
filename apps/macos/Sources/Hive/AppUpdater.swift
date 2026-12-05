import AppKit
import HiveKit
import os

/// Keeps Hive.app current (docs/mac-app.md, "Keeping the app current"): at
/// launch and once an hour while it runs (as hive does) it reads the newest
/// release's SHA256SUMS (where scripts/install.sh and `hive update` look);
/// when that release carries a newer Hive.dmg it says so once, in the
/// console's words, in a quiet line over the console ("… is available",
/// "Update and restart"). The line's button and the Hive menu's "Update and
/// Restart Hive.app…" first say what happens to the work in progress
/// (`AppUpdatePolicy.confirm`, the console's updateConfirm), then install
/// it on the owner's yes (`AppUpdate.install`) and open the new app, which
/// says "Hive.app is now on X" once. The setting `AppUpdateCheck` (Hive >
/// Check for App Updates Automatically) turns the hourly look off; the menu
/// item still looks when chosen.
@MainActor
final class AppUpdater {
    /// Where the line goes and what remembers: the AppDelegate's own.
    struct Hooks {
        var stored: (String) -> Any?
        var store: (Any, String) -> Void
        var say: (String, String?, (() -> Void)?) -> Void
        var tell: (String, String) -> Void
        var argument: (String) -> String?
        var ephemeral: Bool
        /// Whose the console is, and where: what the dialog says about
        /// the work in progress.
        var console: () -> (kind: AppUpdateWork.Console, url: URL?)
    }

    private let hooks: Hooks
    private let log = Logger(subsystem: AppIdentity.bundleID, category: "update")
    /// The newest release the last look found, newer or not.
    private(set) var release: AppUpdate.Release?
    private(set) var busy = false
    private var lineWaiting: String?
    private var pageShown = false
    /// The hourly look while the app runs (`start`).
    private var ticking: Task<Void, Never>?

    init(hooks: Hooks) {
        self.hooks = hooks
    }

    /// The app on disk: only a bundle can be updated.
    var app: URL? {
        let bundle = Bundle.main.bundleURL
        return bundle.pathExtension == "app" ? bundle : nil
    }

    var running: String { AppIdentity.version }

    /// Where releases are: `-AppReleaseBase` / the AppReleaseBase setting (a
    /// folder laid out like a release, for scripts/check.sh), else GitHub.
    var base: URL {
        if let text = hooks.argument("AppReleaseBase") ?? hooks.stored("AppReleaseBase") as? String,
           let url = text.hasPrefix("/") ? URL(fileURLWithPath: text) : URL(string: text) {
            return url
        }
        return AppUpdate.defaultBase
    }

    /// The setting: on unless turned off (`-AppUpdateCheck NO` comes in as text).
    var automatic: Bool {
        get {
            switch hooks.stored("AppUpdateCheck") {
            case let value as Bool: return value
            case let value as NSNumber: return value.boolValue
            case let value as String: return !["NO", "no", "0", "false"].contains(value)
            default: return true
            }
        }
        set { hooks.store(newValue, "AppUpdateCheck") }
    }

    private var policy: AppUpdatePolicy {
        AppUpdatePolicy(
            enabled: automatic,
            lastCheck: hooks.stored("AppUpdateLastCheck") as? Date,
            announced: hooks.stored("AppUpdateAnnounced") as? String,
            every: every
        )
    }

    /// An hour; a test run may ask for less (`-AppUpdateEvery <seconds>`,
    /// scripts/check.sh) to see the look come round while the app runs.
    private var every: TimeInterval {
        guard hooks.ephemeral, let text = hooks.argument("AppUpdateEvery"), let seconds = TimeInterval(text), seconds > 0 else {
            return AppUpdatePolicy.interval
        }
        return seconds
    }

    /// The menu item's title: names the release once one is known.
    var menuTitle: String { AppUpdatePolicy.menuTitle(release, running: running) }

    var newerKnown: Bool { release.map { AppUpdate.isNewer($0.version, than: running) } ?? false }

    // MARK: - Launch

    /// At launch: tidy what an earlier update left, say once that one
    /// worked, look when it is time, and from then on once an hour.
    func start() {
        log.notice("launched: Hive.app \(self.running, privacy: .public) (pid \(ProcessInfo.processInfo.processIdentifier, privacy: .public))")
        if let app {
            for removed in AppUpdate.sweep(beside: app) {
                log.notice("app update: removed \(removed.lastPathComponent, privacy: .public)")
            }
        }
        if let from = hooks.stored("AppUpdatedFrom") as? String, !from.isEmpty {
            hooks.store("", "AppUpdatedFrom")
            if let line = AppUpdatePolicy.updatedLine(from: from, running: running) {
                log.notice("app update: updated from \(from, privacy: .public)")
                lineWaiting = line
            }
        }
        if policy.due(now: Date()) {
            Task { await look(asked: false) }
        } else {
            log.notice("app update: no look now (\(self.automatic ? "looked in the last hour" : "turned off", privacy: .public))")
        }
        tick()
    }

    /// The look while the app runs: it wakes when the next one is due (at
    /// most every ten minutes, so a Mac that slept or a setting turned back
    /// on is heard soon) and looks when `AppUpdatePolicy.due` says so.
    private func tick() {
        ticking?.cancel()
        ticking = Task { @MainActor [weak self] in
            while !Task.isCancelled {
                guard let self else { return }
                let wait = max(self.policy.wait(now: Date()), 1)
                try? await Task.sleep(nanoseconds: UInt64(wait * 1_000_000_000))
                if Task.isCancelled { return }
                if !self.busy, self.policy.due(now: Date()) {
                    self.log.notice("app update: the hourly look")
                    await self.look(asked: false)
                }
            }
        }
    }

    /// The first console page is up: a line found before it is shown now.
    func pageFinished() {
        pageShown = true
        if let line = lineWaiting {
            lineWaiting = nil
            say(line)
        }
    }

    // MARK: - Looking

    private func look(asked: Bool) async {
        let base = self.base
        log.notice("app update: looking at \(base.absoluteString, privacy: .public)")
        let result = await AppUpdate.latest(base: base)
        hooks.store(Date(), "AppUpdateLastCheck")
        switch result {
        case .failure(let failure):
            log.error("app update: \(failure.words, privacy: .public)")
            if asked { hooks.tell("Hive could not look for a newer Hive.app", failure.words) }
        case .success(let found):
            release = found
            if AppUpdate.isNewer(found.version, than: running) {
                log.notice("app update: found \(found.tag, privacy: .public) (running \(self.running, privacy: .public))")
                if asked {
                    confirm()
                } else if let line = policy.line(found, running: running) {
                    hooks.store(found.tag, "AppUpdateAnnounced")
                    if pageShown { say(line) } else { lineWaiting = line }
                }
                // A test run's stand-in for the owner's yes (scripts/check.sh).
                if hooks.ephemeral && hooks.argument("AppUpdateInstall") == "YES" {
                    log.notice("test hook: Update Hive.app")
                    await install(found)
                }
            } else {
                log.notice("app update: up to date (\(found.tag, privacy: .public), running \(self.running, privacy: .public))")
                if asked { hooks.tell("Hive.app is up to date", "\(running) is the newest Hive.app (release \(found.tag)).") }
            }
        }
    }

    private func say(_ line: String) {
        log.notice("app update: said \(line, privacy: .public)")
        if newerKnown {
            hooks.say(line, AppUpdatePolicy.button) { [weak self] in self?.confirm() }
        } else {
            // "Hive.app is now on X": news without a button.
            hooks.say(line, nil, nil)
        }
    }

    // MARK: - Menu

    /// Hive > Update and Restart Hive.app…: the owner's yes for a known
    /// release, or a look first.
    func menuChosen() {
        guard !busy else { return }
        if newerKnown { confirm() } else { Task { await look(asked: true) } }
    }

    private func confirm() {
        guard let release, !busy, !confirming else { return }
        guard app != nil else {
            hooks.tell("Hive.app cannot update itself here", AppUpdate.Failure.notABundle.words)
            return
        }
        confirming = true
        Task { @MainActor [weak self] in
            guard let self else { return }
            let alert = await self.confirmAlert(release)
            self.confirming = false
            self.log.notice("app update: asked \(alert.messageText, privacy: .public) \(alert.informativeText, privacy: .public)")
            let go: @MainActor (NSApplication.ModalResponse) -> Void = { [weak self] response in
                guard response == .alertFirstButtonReturn, let self else { return }
                Task { await self.install(release) }
            }
            if let window = NSApp.keyWindow ?? NSApp.windows.first(where: { $0.isVisible }) {
                alert.beginSheetModal(for: window) { go($0) }
                self.shown?(alert, window)
            } else {
                go(alert.runModal())
            }
        }
    }

    /// A test run's stand-in for the owner's yes at a chosen moment
    /// (`-Commands "N:updatenow"`): installs the release the last look found.
    func installForTest() {
        guard hooks.ephemeral, let release, newerKnown else {
            log.error("test hook: no newer app to install")
            return
        }
        log.notice("test hook: Update Hive.app")
        Task { await install(release) }
    }

    private var confirming = false
    /// The dialog is up (a test run's snapshot of it, AppDelegate).
    var shown: ((NSAlert, NSWindow) -> Void)?

    /// The dialog for `release`, with what the console says is in progress.
    func confirmAlert(_ release: AppUpdate.Release) async -> NSAlert {
        let console = hooks.console()
        var work = AppUpdateWork(console: console.kind)
        if let url = console.url {
            let read = await AppUpdateWork.read(console: url)
            work.sessions = read.sessions
            work.runs = read.runs
        }
        let words = AppUpdatePolicy.confirm(release, running: running, work: work)
        let alert = NSAlert()
        alert.messageText = words.title
        alert.informativeText = words.lines.joined(separator: "\n\n")
        alert.addButton(withTitle: words.action)
        alert.addButton(withTitle: words.dismiss)
        return alert
    }

    // MARK: - Installing

    private func install(_ release: AppUpdate.Release) async {
        guard let app, !busy else { return }
        busy = true
        defer { busy = false }
        let log = self.log
        let result = await AppUpdate.install(release, over: app, progress: { line in
            log.notice("app update: \(line, privacy: .public)")
            Task { @MainActor [weak self] in self?.hooks.say(line, nil, nil) }
        })
        switch result {
        case .failure(let failure):
            log.error("app update: refused: \(failure.words, privacy: .public)")
            hooks.tell("Hive.app was not updated", failure.words)
        case .success(let placed):
            log.notice("app update: installed \(AppUpdate.bundleVersion(placed) ?? "?", privacy: .public) at \(placed.path, privacy: .public)")
            relaunch(placed)
        }
    }

    /// Opens the new app once this one has gone. A test run (scripts/check.sh,
    /// `-EphemeralRun`) runs the new program straight away with the same
    /// arguments and environment, so it stays in the check's pretend home.
    private func relaunch(_ app: URL) {
        let pid = ProcessInfo.processInfo.processIdentifier
        let command: [String]
        // The new app says once that it is now on its version.
        hooks.store(running, "AppUpdatedFrom")
        if hooks.ephemeral {
            command = [app.appendingPathComponent("Contents/MacOS/\(Bundle.main.executableURL?.lastPathComponent ?? "Hive")").path]
                + CommandLine.arguments.dropFirst() + ["-AppUpdatedFrom", running]
        } else {
            command = ["/usr/bin/open", app.path]
        }
        let process = Process()
        process.executableURL = URL(fileURLWithPath: "/bin/sh")
        process.arguments = AppUpdate.relaunchArguments(waitingFor: pid, command: command)
        process.standardInput = FileHandle.nullDevice
        process.standardOutput = FileHandle.nullDevice
        process.standardError = FileHandle.nullDevice
        do {
            try process.run()
            log.notice("app update: relaunching")
        } catch {
            hooks.tell("Hive.app is updated", "Quit Hive and open it again to use the new app (\(error.localizedDescription)).")
            return
        }
        NSApp.terminate(nil)
    }
}
