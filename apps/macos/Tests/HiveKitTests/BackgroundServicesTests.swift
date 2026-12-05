import Foundation
import Testing
@testable import HiveKit

/// What a first set-up asks before it installs the services that keep Hive
/// running, and the command it runs (docs/mac-app.md "First launch").
@Suite struct BackgroundServicesTests {
    let agents = URL(fileURLWithPath: "/Users/me/Library/LaunchAgents", isDirectory: true)

    @Test func nothingIsInTheWayOnAMacWithoutHivesUnits() {
        #expect(BackgroundServices.inTheWay(agents: agents, jobs: [:], fileExists: { _ in false }) == nil)
        let none = Dictionary(uniqueKeysWithValues: BackgroundServices.labels.map { ($0, BackgroundServices.Job.none) })
        #expect(BackgroundServices.inTheWay(agents: agents, jobs: none, fileExists: { _ in false }) == nil)
        // Another program's job is not Hive's.
        #expect(BackgroundServices.inTheWay(agents: agents, jobs: ["com.apple.Finder": .loaded], fileExists: { _ in false }) == nil)
    }

    /// launchd knows a job by its label for the whole user: a unit file with
    /// one of Hive's labels is in the way whatever home it serves.
    @Test func aUnitFileWithOneOfHivesLabelsIsInTheWay() {
        for label in ["hive.daemon", "hive.hub", "pulse.daemon", "pulse.hub"] {
            let said = BackgroundServices.inTheWay(agents: agents, jobs: [:]) { $0.lastPathComponent == "\(label).plist" }
            #expect(said == BackgroundServices.Obstacle(words: "/Users/me/Library/LaunchAgents/\(label).plist is there already", taken: true))
        }
    }

    /// A job launchd has loaded without a file in the usual folder.
    @Test func aLoadedJobWithOneOfHivesLabelsIsInTheWay() {
        #expect(BackgroundServices.inTheWay(agents: agents, jobs: ["hive.hub": .loaded], fileExists: { _ in false }) == BackgroundServices.Obstacle(words: "launchd runs hive.hub already", taken: true))
        #expect(BackgroundServices.inTheWay(agents: agents, jobs: ["pulse.daemon": .loaded], fileExists: { _ in false }) == BackgroundServices.Obstacle(words: "launchd runs pulse.daemon already", taken: true))
    }

    /// launchd gave no answer about a label: the label may be taken, and an
    /// install over a job that runs would stop it, so nothing is installed.
    @Test func aLabelLaunchdDidNotAnswerAboutCountsAsTaken() {
        let jobs: [String: BackgroundServices.Job] = ["hive.daemon": .none, "hive.hub": .unsure]
        #expect(BackgroundServices.inTheWay(agents: agents, jobs: jobs, fileExists: { _ in false }) == BackgroundServices.Obstacle(words: "launchd did not say whether it runs hive.hub", taken: false))
        // A job that is known to run is named before one that is only unsure.
        let both: [String: BackgroundServices.Job] = ["hive.daemon": .unsure, "pulse.hub": .loaded]
        #expect(BackgroundServices.inTheWay(agents: agents, jobs: both, fileExists: { _ in false }) == BackgroundServices.Obstacle(words: "launchd runs pulse.hub already", taken: true))
    }

    @Test func launchdsAnswerIsReadFromItsExitCode() {
        #expect(BackgroundServices.job(status: 0, timedOut: false) == .loaded)
        // "Could not find service": launchd knows no job of that name.
        #expect(BackgroundServices.job(status: 113, timedOut: false) == .none)
        #expect(BackgroundServices.job(status: 1, timedOut: false) == .unsure)
        #expect(BackgroundServices.job(status: 127, timedOut: false) == .unsure)
        #expect(BackgroundServices.job(status: 113, timedOut: true) == .unsure)
    }

    /// This Mac's own launchd, asked for real (a read): a name no one uses
    /// is not there, so the exit code the app goes by is the one launchd gives.
    @Test func launchdKnowsNoJobOfAMadeUpName() async {
        // Without a login at the screen (over ssh) there is no domain to ask.
        guard await Command.run(Launchd.launchctl, ["print", Launchd.domain], timeout: 10).succeeded else { return }
        #expect(await Launchd.ask("hive.test-\(UUID().uuidString)") == .none)
    }

    @Test func theCommandIsHivesOwnAndATestRunOnlyPreviews() {
        #expect(BackgroundServices.arguments(port: 8765) == ["service", "install", "--hub-port", "8765"])
        #expect(BackgroundServices.arguments(port: 18931, preview: true) == ["service", "install", "--hub-port", "18931", "--dry-run"])
        #expect(BackgroundServices.undoArguments == ["service", "uninstall"])
    }

    @Test func aFailureIsSaidInHivesFirstLine() {
        let refused = CommandResult(status: 1, stderr: "could not load the daemon service; the file is written\nrun it by hand\n")
        #expect(BackgroundServices.reason(refused) == "could not load the daemon service; the file is written")
        #expect(BackgroundServices.reason(CommandResult(status: 2)) == "hive service install ended with code 2")
        #expect(BackgroundServices.reason(CommandResult(status: -1, timedOut: true)) == "hive service install did not finish")
    }
}
