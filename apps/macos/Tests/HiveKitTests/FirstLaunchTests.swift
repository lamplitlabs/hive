import Foundation
import Testing
@testable import HiveKit

/// A Mac that has never had Hive (docs/mac-app.md "First launch"): the app
/// offers to set it up when it carries a hive, and does on the owner's yes:
/// the program, the store, hive on the terminal's PATH and the services that
/// keep Hive running, each only where it is missing.
@MainActor @Suite struct FirstLaunchTests {
    let bundled = URL(fileURLWithPath: "/Applications/Hive.app/Contents/Helpers/hive")

    /// No hive and no store, as on a Mac Hive was never on.
    func newMac(carriesHive: Bool = true) -> FakeWorld {
        let world = FakeWorld(service: false)
        world.files = []
        world.bundled = carriesHive ? bundled : nil
        // Hive answers once something serves it: the services a set-up
        // installed, or a console the app started.
        world.answer = { url in
            if world.setup.hubService != nil, url == world.setup.consoleURL { return .hive }
            return world.launched.last?.servingURL == url ? .hive : .unreachable("refused")
        }
        return world
    }

    func problem(_ state: HubState) -> HubProblem? {
        if case .problem(let problem) = state { problem } else { nil }
    }

    @Test func anAppThatCarriesHiveWelcomesAndOffersToSetItUp() async throws {
        let world = newMac()
        let supervisor = HubSupervisor(world: world)
        supervisor.start()
        #expect(await settle(supervisor, until: { problemKind($0) != nil }))

        let shown = try #require(problem(supervisor.state))
        #expect(shown.kind == .hiveMissing(world.setup.binary))
        #expect(shown.canSetUp)
        #expect(!shown.setUpFailed)
        #expect(shown.title == "Welcome to Hive")
        #expect(!shown.detail.contains("cargo"))
        // The screen names all three things the press puts on this Mac.
        #expect(shown.detail.contains("puts the hive program in `/fake/.hive/bin`"))
        #expect(shown.detail.contains("adds one line to `/fake/.zprofile` so Terminal finds it"))
        #expect(shown.detail.contains("installs the two services that keep Hive running in the background from login on"))
        #expect(shown.detail.hasSuffix(" Your first steps open here."))
        // Nothing is put on the Mac before the owner says so.
        #expect(world.installs.isEmpty)
        #expect(world.storesMade == 0)
        #expect(world.pathAdds.isEmpty)
        #expect(world.serviceInstalls == 0)
        #expect(world.launched.isEmpty)
    }

    /// A line for the owner waits for the screen it belongs to: the console,
    /// once a page of it has loaded, or the screen that says there is none.
    @Test func aLineForTheOwnerWaitsForTheConsolesPage() {
        let none = HubProblem(kind: .hubStopped, title: "Hive stopped", detail: "")
        #expect(!HubState.connecting("Setting up Hive…").showsNotices(pageLoaded: false))
        #expect(!HubState.connecting("Starting Hive…").showsNotices(pageLoaded: true))
        #expect(!HubState.reconnecting(console, "Hive is restarting…").showsNotices(pageLoaded: true))
        // Hive answers, and the window still says "Starting Hive…" until its page is there.
        #expect(!HubState.ready(console).showsNotices(pageLoaded: false))
        #expect(HubState.ready(console).showsNotices(pageLoaded: true))
        #expect(HubState.problem(none).showsNotices(pageLoaded: false))
    }

    /// Two lines for the owner in the same moment (a step the set-up left,
    /// a newer app is out) are shown one after the other, oldest first.
    @Test func aSecondLineWaitsUntilTheFirstHasHadItsTime() {
        var lines = NoticeQueue<String>()
        lines.add(BackgroundServices.takenLine)
        lines.add("Hive.app 0.1.18 is available; this one is 0.1.17.")
        // No page yet: nothing is put up, and nothing is lost.
        #expect(lines.next(canShow: false) == nil)
        #expect(lines.next(canShow: true) == BackgroundServices.takenLine)
        // The first is still up.
        #expect(lines.next(canShow: true) == nil)
        lines.shownLongEnough()
        #expect(lines.next(canShow: true) == "Hive.app 0.1.18 is available; this one is 0.1.17.")
        lines.shownLongEnough()
        #expect(lines.next(canShow: true) == nil)
        #expect(lines.isEmpty)
    }

    /// The screen promises only what the press would add.
    @Test func theWelcomeNamesOnlyWhatThePressAdds() async throws {
        let world = newMac()
        world.profile = nil
        let supervisor = HubSupervisor(world: world)
        #expect(supervisor.setUpSummary() == "Setting it up puts the hive program in `/fake/.hive/bin` and installs the two services that keep Hive running in the background from login on.")
        // A Mac that works for a brain gets no runner of its own.
        #expect(supervisor.setUpSummary(keepRunning: false) == "Setting it up puts the hive program in `/fake/.hive/bin`.")
        world.profile = URL(fileURLWithPath: "/fake/.zprofile")
        #expect(supervisor.setUpSummary(keepRunning: false) == "Setting it up puts the hive program in `/fake/.hive/bin` and adds one line to `/fake/.zprofile` so Terminal finds it.")
        // A home that was set up before gets its program back, nothing else.
        world.files.insert(world.setup.store.path)
        #expect(supervisor.setUpSummary() == "Setting it up puts the hive program back in `/fake/.hive/bin`.")
    }

    @Test func anAppWithoutHiveSaysSoAndNamesTheInstallLine() async throws {
        let world = newMac(carriesHive: false)
        let supervisor = HubSupervisor(world: world)
        supervisor.start()
        #expect(await settle(supervisor, until: { problemKind($0) != nil }))

        let shown = try #require(problem(supervisor.state))
        #expect(shown.kind == .hiveMissing(world.setup.binary))
        #expect(!shown.canSetUp)
        #expect(shown.title == "Hive is not on this Mac")
        #expect(shown.detail.contains("`curl -fsSL https://hivefleet.dev/install.sh | sh`"))
        #expect(shown.detail.contains("/fake/.hive/bin/hive"))
        #expect(!shown.detail.contains("cargo"))

        // Pressed all the same (the launch flag), nothing is installed.
        supervisor.setUpHive()
        #expect(await settle(supervisor, until: { problemKind($0) != nil && !supervisor.settingUp }))
        #expect(world.installs.isEmpty)
        #expect(world.launched.isEmpty)
    }

    /// One press does the whole install: the program, the store, hive on the
    /// terminal's PATH and the services, and the console is the service's.
    @Test func setUpPutsHiveOnThisMacAndKeepsItRunning() async {
        let world = newMac()
        let supervisor = HubSupervisor(world: world)
        var notices: [String] = []
        supervisor.onNotice = { notices.append($0) }
        supervisor.start()
        #expect(await settle(supervisor, until: { problemKind($0) != nil }))
        var said: [String] = []
        supervisor.observe { state in
            if case .connecting(let words) = state, said.last != words { said.append(words) }
        }

        supervisor.setUpHive()
        #expect(supervisor.settingUp)
        #expect(supervisor.state == .connecting("Setting up Hive…"))
        #expect(await settle(supervisor, until: isReady))

        #expect(world.installs == [world.setup.installedBinary])
        #expect(world.installs.first?.path == "/fake/.hive/bin/hive")
        #expect(world.storesMade == 1)
        #expect(world.pathAdds.map(\.path) == ["/fake/.hive/bin"])
        #expect(world.serviceInstalls == 1)
        // The service serves the console: the app starts none of its own,
        // so quitting the app leaves Hive running.
        #expect(world.launched.isEmpty)
        #expect(!supervisor.ownsRunningHub)
        #expect(supervisor.state == .ready(console))
        #expect(!supervisor.settingUp)
        #expect(said.first == "Setting up Hive…")
        #expect(!said.contains("Hive is restarting…"))
        #expect(notices.isEmpty)
        #expect(world.setUpLines.contains("installed the services that keep Hive running (hive service install)"))
        #expect(world.setUpLines.contains("added /fake/.hive/bin to the terminal's PATH: one line at the end of /fake/.zprofile"))
    }

    /// The service's console is slow to come up after the install: the
    /// screen says Hive is starting, not that it is restarting.
    @Test func aServiceStillComingUpIsWaitedForAsAStart() async {
        let world = newMac()
        var asked = 0
        world.answer = { _ in
            guard world.setup.hubService != nil else { return .unreachable("refused") }
            asked += 1
            return asked > 6 ? .hive : .unreachable("refused")
        }
        let supervisor = HubSupervisor(world: world)
        supervisor.start()
        #expect(await settle(supervisor, until: { problemKind($0) != nil }))
        var said: [String] = []
        supervisor.observe { state in
            if case .connecting(let words) = state, said.last != words { said.append(words) }
        }

        supervisor.setUpHive()
        #expect(await settle(supervisor, until: isReady))
        #expect(said == ["Setting up Hive…", "Starting Hive…"])
        #expect(world.launched.isEmpty)
        #expect(world.bootstraps == 0)
    }

    /// hive could not install the services: one line says so, and Hive
    /// starts as a console of the app's own, as it did before this step.
    @Test func servicesThatCannotBeInstalledAreSaidAndHiveStillStarts() async {
        let world = newMac()
        world.servicesOutcome = .failed("could not load the daemon service; the file is written, load it by hand: launchctl bootstrap gui/501 /fake/Library/LaunchAgents/hive.daemon.plist")
        let supervisor = HubSupervisor(world: world)
        var notices: [String] = []
        supervisor.onNotice = { notices.append($0) }
        supervisor.start()
        #expect(await settle(supervisor, until: { problemKind($0) != nil }))

        supervisor.setUpHive()
        #expect(await settle(supervisor, until: isReady))
        #expect(world.serviceInstalls == 1)
        #expect(notices == ["Hive is not kept running in the background yet."])
        #expect(world.launchPorts == [8765])
        #expect(supervisor.ownsRunningHub)
        #expect(world.setUpLines.contains { $0.hasPrefix("the services were not installed: could not load the daemon service") })
    }

    /// Something holds Hive's launchd labels already (a unit of another
    /// home, or of before the rename): it is left as it is, and the line
    /// that says so offers no way to install over it.
    @Test func servicesThatAreThereAreNeverInstalledOver() async {
        let world = newMac()
        world.inTheWay = BackgroundServices.Obstacle(words: "/fake/Library/LaunchAgents/pulse.hub.plist is there already", taken: true)
        let supervisor = HubSupervisor(world: world)
        var notices: [String] = []
        supervisor.onNotice = { notices.append($0) }
        supervisor.start()
        #expect(await settle(supervisor, until: { problemKind($0) != nil }))

        supervisor.setUpHive()
        #expect(await settle(supervisor, until: isReady))
        #expect(world.serviceInstalls == 0)
        #expect(notices == ["This Mac already had Hive services; they were left."])
        #expect(world.launched.count == 1)
        #expect(world.setUpLines.contains("the services were not installed: /fake/Library/LaunchAgents/pulse.hub.plist is there already; it was left as it is"))
    }

    /// launchd gave no answer about one of Hive's labels: nothing is
    /// installed over a job that may run, and the owner is told where to do it.
    @Test func noAnswerFromLaunchdInstallsNothing() async {
        let world = newMac()
        world.inTheWay = BackgroundServices.Obstacle(words: "launchd did not say whether it runs hive.hub", taken: false)
        let supervisor = HubSupervisor(world: world)
        var notices: [String] = []
        supervisor.onNotice = { notices.append($0) }
        supervisor.start()
        #expect(await settle(supervisor, until: { problemKind($0) != nil }))

        supervisor.setUpHive()
        #expect(await settle(supervisor, until: isReady))
        #expect(world.serviceInstalls == 0)
        #expect(notices == ["Hive is not kept running in the background yet."])
        #expect(world.setUpLines.contains("the services were not installed: launchd did not say whether it runs hive.hub"))
    }

    /// Another program holds the console's port: a service could not take
    /// it, so none is installed and the app's console takes a free port.
    @Test func aBusyPortKeepsTheServicesOut() async {
        let world = newMac()
        world.answer = { url in
            if url == console { return .notHive("HTTP 404") }
            return world.launched.last?.servingURL == url ? .hive : .unreachable("refused")
        }
        let supervisor = HubSupervisor(world: world)
        var notices: [String] = []
        supervisor.onNotice = { notices.append($0) }
        supervisor.start()
        #expect(await settle(supervisor, until: { problemKind($0) != nil }))

        supervisor.setUpHive()
        #expect(await settle(supervisor, until: isReady))
        #expect(world.serviceInstalls == 0)
        #expect(world.launchPorts == [0])
        #expect(notices == ["Hive is not kept running in the background yet."])
        #expect(world.setUpLines.contains("the services were not installed: another program answers on port 8765 (HTTP 404)"))
    }

    /// A Hive console answers on the port already (a terminal's `hive hub`):
    /// it is used as it is, and no service is put under it.
    @Test func aConsoleThatAnswersAlreadyIsUsedAndNoServiceIsInstalled() async {
        let world = newMac()
        let supervisor = HubSupervisor(world: world)
        var notices: [String] = []
        supervisor.onNotice = { notices.append($0) }
        supervisor.start()
        #expect(await settle(supervisor, until: { problemKind($0) != nil }))
        // Started in a terminal while the welcome was on the screen.
        world.answer = { _ in .hive }

        supervisor.setUpHive()
        #expect(await settle(supervisor, until: isReady))
        #expect(world.serviceInstalls == 0)
        #expect(world.launched.isEmpty)
        #expect(notices == ["Hive is not kept running in the background yet."])
    }

    /// The profile could not be written: one line says so, the rest goes on.
    @Test func aProfileThatCannotBeWrittenIsSaidAndTheRestGoesOn() async {
        let world = newMac()
        world.pathFailure = "Could not write /fake/.zprofile: Permission denied"
        let supervisor = HubSupervisor(world: world)
        var notices: [String] = []
        supervisor.onNotice = { notices.append($0) }
        supervisor.start()
        #expect(await settle(supervisor, until: { problemKind($0) != nil }))

        supervisor.setUpHive()
        #expect(await settle(supervisor, until: isReady))
        #expect(notices == ["Terminal does not find hive yet."])
        #expect(world.serviceInstalls == 1)
        #expect(world.setUpLines.contains("hive is not on the terminal's PATH: Could not write /fake/.zprofile: Permission denied"))
    }

    /// A Mac that works for a brain (`keepRunning: false`): hive and the
    /// PATH line, and no runner of its own.
    @Test func aSetUpThatIsNotToKeepRunningInstallsNoService() async {
        let world = newMac()
        let supervisor = HubSupervisor(world: world)
        var notices: [String] = []
        supervisor.onNotice = { notices.append($0) }
        supervisor.start()
        #expect(await settle(supervisor, until: { problemKind($0) != nil }))

        supervisor.setUpHive(keepRunning: false)
        #expect(await settle(supervisor, until: isReady))
        #expect(world.pathAdds.count == 1)
        #expect(world.serviceInstalls == 0)
        #expect(world.launched.count == 1)
        #expect(notices.isEmpty)
        #expect(!world.setUpLines.contains { $0.contains("services") })
    }

    /// A test run asks hive for the preview only (LiveWorld, `-EphemeralRun`):
    /// nothing is installed, nothing is said, and the app starts its console.
    @Test func aTestRunShowsTheServicesAndInstallsNone() async {
        let world = newMac()
        world.servicesOutcome = .previewed
        let supervisor = HubSupervisor(world: world)
        var notices: [String] = []
        supervisor.onNotice = { notices.append($0) }
        supervisor.start()
        #expect(await settle(supervisor, until: { problemKind($0) != nil }))

        supervisor.setUpHive()
        #expect(await settle(supervisor, until: isReady))
        #expect(world.serviceInstalls == 1)
        #expect(world.launchPorts == [8765])
        #expect(supervisor.ownsRunningHub)
        #expect(notices.isEmpty)
        #expect(world.setUpLines.contains("a test run: the services were shown and not installed"))
    }

    @Test func aFailedSetUpSaysWhyAndOffersAnotherTry() async throws {
        let world = newMac()
        let bin = world.setup.installedBinary.deletingLastPathComponent()
        world.installFailure = .write(bin, "No space left on device")
        let supervisor = HubSupervisor(world: world)
        supervisor.start()
        #expect(await settle(supervisor, until: { problemKind($0) != nil }))

        supervisor.setUpHive()
        #expect(await settle(supervisor, until: { self.problem($0)?.setUpFailed == true }))

        let shown = try #require(problem(supervisor.state))
        #expect(shown.kind == .hiveMissing(world.setup.binary))
        #expect(shown.title == "Hive could not be set up")
        #expect(shown.detail == "Hive could not be written to `/fake/.hive/bin`: No space left on device.")
        #expect(shown.canSetUp)
        #expect(!supervisor.settingUp)
        #expect(world.storesMade == 0)
        #expect(world.launched.isEmpty)
        // Nothing else of the install was done around a program that is not there.
        #expect(world.pathAdds.isEmpty)
        #expect(world.serviceInstalls == 0)

        // The next try works once there is room.
        world.installFailure = nil
        supervisor.setUpHive()
        #expect(await settle(supervisor, until: isReady))
        #expect(world.installs.count == 2)
    }

    /// The copy went in unsigned: one line for the owner, and Hive starts.
    @Test func aCopyThatCouldNotBeSignedIsSaidAndHiveStillStarts() async {
        let world = newMac()
        world.signingProblem = HiveInstall.signingProblemLine
        let supervisor = HubSupervisor(world: world)
        var notices: [String] = []
        supervisor.onNotice = { notices.append($0) }
        supervisor.start()
        #expect(await settle(supervisor, until: { problemKind($0) != nil }))

        supervisor.setUpHive()
        #expect(await settle(supervisor, until: isReady))
        #expect(notices == ["Hive could not be signed, so macOS may ask about your folders again."])
        #expect(world.serviceInstalls == 1)
    }

    /// A hive that got there meanwhile (the installer in a terminal) is run, not replaced.
    @Test func aHiveThatIsThereIsRunNotInstalledOver() async {
        let world = newMac()
        let supervisor = HubSupervisor(world: world)
        supervisor.start()
        #expect(await settle(supervisor, until: { problemKind($0) != nil }))
        world.files.insert(world.setup.binary.path)

        supervisor.setUpHive()
        #expect(await settle(supervisor, until: isReady))
        #expect(world.installs.isEmpty)
        #expect(world.storesMade == 1)
        // The rest of a first set-up is done around the hive that is there.
        #expect(world.pathAdds.count == 1)
        #expect(world.serviceInstalls == 1)
    }

    /// Homebrew put a hive on this Mac while the welcome was shown: it is
    /// run and kept running, and Homebrew's folder is not added to a profile.
    @Test func aHiveFromAnotherPlaceGetsNoPathLine() async {
        let world = newMac()
        let supervisor = HubSupervisor(world: world)
        var notices: [String] = []
        supervisor.onNotice = { notices.append($0) }
        supervisor.start()
        #expect(await settle(supervisor, until: { problemKind($0) != nil }))
        world.setup.binary = URL(fileURLWithPath: "/opt/homebrew/bin/hive")
        world.files.insert("/opt/homebrew/bin/hive")

        supervisor.setUpHive()
        #expect(await settle(supervisor, until: isReady))
        #expect(world.installs.isEmpty)
        #expect(world.pathAdds.isEmpty)
        #expect(world.serviceInstalls == 1)
        #expect(notices.isEmpty)
        #expect(world.setUpLines.contains("hive is at /opt/homebrew/bin/hive, which the app did not put there; the terminal's PATH was left as it is"))
    }

    /// The installer in a terminal landed while the app was copying: the
    /// app's copy is refused (it never replaces one) and that hive is run.
    @Test func aHiveThatArrivesDuringTheCopyIsRun() async {
        let world = newMac()
        let binary = world.setup.installedBinary
        world.installFailure = .alreadyThere(binary)
        world.onInstall = { world.files.insert(binary.path) }
        let supervisor = HubSupervisor(world: world)
        supervisor.start()
        #expect(await settle(supervisor, until: { problemKind($0) != nil }))

        supervisor.setUpHive()
        #expect(await settle(supervisor, until: isReady))
        #expect(world.installs.count == 1)
        #expect(world.storesMade == 1)
        #expect(world.serviceInstalls == 1)
    }

    /// A home that already holds a store (a hive that was removed) keeps it,
    /// and the screen says what is gone, not a welcome.
    @Test func aStoreThatIsThereIsNotMadeAgain() async throws {
        let world = newMac()
        world.files.insert(world.setup.store.path)
        let supervisor = HubSupervisor(world: world)
        supervisor.start()
        #expect(await settle(supervisor, until: { problemKind($0) != nil }))
        let shown = try #require(problem(supervisor.state))
        #expect(shown.title == "The hive program is missing")
        #expect(shown.detail.contains("stay as they are"))
        #expect(shown.canSetUp)

        supervisor.setUpHive()
        #expect(await settle(supervisor, until: isReady))
        #expect(world.installs.count == 1)
        #expect(world.storesMade == 0)
        // Putting the program back is not a first set-up: the shell's profile
        // and launchd are left as the owner has them.
        #expect(world.pathAdds.isEmpty)
        #expect(world.serviceInstalls == 0)
        #expect(world.launched.count == 1)
    }

    @Test func aStoreThatCannotBeMadeIsSaidWithHivesOwnWords() async throws {
        let world = newMac()
        world.storeResult = CommandResult(status: 1, stderr: "The home is inside a checkout\n")
        let supervisor = HubSupervisor(world: world)
        supervisor.start()
        #expect(await settle(supervisor, until: { problemKind($0) != nil }))

        supervisor.setUpHive()
        #expect(await settle(supervisor, until: { problemKind($0) == .hubStopped }))
        let shown = try #require(problem(supervisor.state))
        #expect(shown.title == "Hive didn't start")
        #expect(shown.detail.contains("The home is inside a checkout"))
        #expect(shown.detail.contains("/fake/.hive/bin/hive"))
        #expect(world.launched.isEmpty)
        #expect(!supervisor.settingUp)
        #expect(world.pathAdds.isEmpty)
        #expect(world.serviceInstalls == 0)
    }

    /// `HiveBinary` names another place: that is the owner's to put right,
    /// and the app installs nothing somewhere it would not look.
    @Test func aChosenPlaceForHiveIsNotInstalledTo() async throws {
        let world = newMac()
        world.setup.binary = URL(fileURLWithPath: "/elsewhere/hive")
        let supervisor = HubSupervisor(world: world)
        supervisor.start()
        #expect(await settle(supervisor, until: { problemKind($0) != nil }))

        let shown = try #require(problem(supervisor.state))
        #expect(!shown.canSetUp)
        #expect(shown.detail.contains("/elsewhere/hive"))
        supervisor.setUpHive()
        #expect(await settle(supervisor, until: { problemKind($0) != nil && !supervisor.settingUp }))
        #expect(world.installs.isEmpty)
    }

    /// The service's hive went missing: the same offer, and the service is
    /// what serves the console afterwards (no store is made for it here).
    @Test func aServiceWhoseHiveIsGoneGetsItBack() async {
        let world = FakeWorld(service: true)
        world.files.remove(world.setup.binary.path)
        world.bundled = bundled
        let supervisor = HubSupervisor(world: world)
        supervisor.start()
        #expect(await settle(supervisor, until: { problemKind($0) != nil }))
        world.answer = { _ in .hive }

        supervisor.setUpHive()
        #expect(await settle(supervisor, until: isReady))
        #expect(world.installs == [world.setup.installedBinary])
        #expect(world.storesMade == 0)
        #expect(world.launched.isEmpty)
        #expect(world.serviceInstalls == 0)
    }

    /// Units of this home are there and the home is empty (its folder was
    /// removed, the units were not): hive goes back, the units stay as they
    /// are and serve the console.
    @Test func unitsOfAnEmptyHomeAreLeftAndServeTheConsole() async {
        let world = FakeWorld(service: true)
        world.files = []
        world.bundled = bundled
        world.answer = { _ in world.files.contains(world.setup.binary.path) ? .hive : .unreachable("refused") }
        world.job = LaunchdJob(loaded: true, running: true, pid: 10)
        let supervisor = HubSupervisor(world: world)
        var notices: [String] = []
        supervisor.onNotice = { notices.append($0) }
        supervisor.start()
        #expect(await settle(supervisor, until: { problemKind($0) != nil }))

        supervisor.setUpHive()
        #expect(await settle(supervisor, until: isReady))
        #expect(world.serviceInstalls == 0)
        #expect(world.pathAdds.count == 1)
        #expect(notices.isEmpty)
        #expect(world.setUpLines.contains("Hive's services are there already; left as they are"))
    }
}
