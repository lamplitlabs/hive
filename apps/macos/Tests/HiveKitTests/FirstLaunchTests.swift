import Foundation
import Testing
@testable import HiveKit

/// A Mac that has never had Hive (docs/mac-app.md "First launch"): the app
/// offers to set it up when it carries a hive, and does on the owner's yes.
@MainActor @Suite struct FirstLaunchTests {
    let bundled = URL(fileURLWithPath: "/Applications/Hive.app/Contents/Helpers/hive")

    /// No hive and no store, as on a Mac Hive was never on.
    func newMac(carriesHive: Bool = true) -> FakeWorld {
        let world = FakeWorld(service: false)
        world.files = []
        world.bundled = carriesHive ? bundled : nil
        world.answer = { url in world.launched.last?.servingURL == url ? .hive : .unreachable("refused") }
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
        // Nothing is put on the Mac before the owner says so.
        #expect(world.installs.isEmpty)
        #expect(world.storesMade == 0)
        #expect(world.launched.isEmpty)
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

    @Test func setUpPutsHiveWhereTheAppLooksMakesTheStoreAndStarts() async {
        let world = newMac()
        let supervisor = HubSupervisor(world: world)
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
        #expect(world.launchPorts == [8765])
        #expect(supervisor.state == .ready(console))
        #expect(supervisor.ownsRunningHub)
        #expect(!supervisor.settingUp)
        #expect(said.first == "Setting up Hive…")
        #expect(said.contains("Starting Hive…"))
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
        #expect(world.launched.count == 1)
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
        #expect(world.launched.count == 1)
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
        #expect(world.launched.count == 1)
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
    }
}
