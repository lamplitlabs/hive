import Foundation

/// Keeping Hive running after a first set-up (docs/mac-app.md "First
/// launch"): the two launchd services `hive service install` writes, the
/// runner (`hive.daemon`) and the console (`hive.hub`). The app never writes
/// a unit itself: hive does, as it does from a terminal and from the
/// console's "Keep Hive running", so the three ways leave the same files.
///
/// launchd knows a job by its label alone, for the whole user, whatever home
/// its unit names. So the app installs only where nothing holds Hive's
/// labels: a unit of another home, or of before the rename, is left as it is.
public enum BackgroundServices {
    /// Hive's two labels, and the two from before the rename.
    public static let labels = [
        HiveSetup.daemonLabel, HiveSetup.hubLabel, HiveSetup.legacyDaemonLabel, HiveSetup.legacyHubLabel,
    ]

    /// How installing the services ended.
    public enum Outcome: Equatable, Sendable {
        /// launchd runs the runner and the console now, and at each login.
        case installed
        /// A test run: hive printed the units and installed nothing.
        case previewed
        /// hive could not install them, and its first line of why. What it
        /// wrote on the way is removed again (`hive service uninstall`).
        case failed(String)
    }

    /// One line for the owner when a first set-up ends without the services;
    /// the app puts the way to do it beside the line (`keepButton`).
    public static let notKeptLine = "Hive is not kept running in the background yet."
    public static let keepButton = "Keep Hive Running…"
    /// The line when this Mac had Hive services of another home, or of
    /// before the rename. It comes with no button: installing would replace
    /// them, and that is for the owner to decide, from the Hive menu.
    public static let takenLine = "This Mac already had Hive services; they were left."

    /// Why a first set-up installs no services: what it found, in words for
    /// the set-up's log.
    public struct Obstacle: Equatable, Sendable {
        public var words: String
        /// Something holds one of Hive's labels for certain. False when
        /// launchd only gave no answer.
        public var taken: Bool

        public init(words: String, taken: Bool) {
            self.words = words
            self.taken = taken
        }
    }

    public static func unitFile(_ label: String, agents: URL) -> URL {
        agents.appendingPathComponent("\(label).plist")
    }

    /// What launchd said when asked about one label.
    public enum Job: Equatable, Sendable {
        /// launchd has a job of that name.
        case loaded
        /// launchd knows no job of that name.
        case none
        /// launchd gave no answer to go by (it did not finish, or failed in
        /// another way): the label may be taken.
        case unsure
    }

    /// Reads `launchctl print gui/<uid>/<label>`: 0 when launchd has the
    /// job, 113 ("Could not find service") when it knows none of that name.
    /// Anything else is no answer.
    public static func job(status: Int32, timedOut: Bool) -> Job {
        if timedOut { return .unsure }
        switch status {
        case 0: return .loaded
        case 113: return .none
        default: return .unsure
        }
    }

    /// What already holds one of Hive's labels on this Mac, in words, or nil
    /// when nothing does: a unit file in `agents` (~/Library/LaunchAgents),
    /// or a job launchd has loaded. A label launchd gave no answer about
    /// counts as taken: installing over a job that runs would stop it.
    public static func inTheWay(agents: URL, jobs: [String: Job], fileExists: (URL) -> Bool) -> Obstacle? {
        for label in labels {
            let file = unitFile(label, agents: agents)
            if fileExists(file) { return Obstacle(words: "\(file.path) is there already", taken: true) }
        }
        if let label = labels.first(where: { jobs[$0] == .loaded }) {
            return Obstacle(words: "launchd runs \(label) already", taken: true)
        }
        if let label = labels.first(where: { jobs[$0] == .unsure }) {
            return Obstacle(words: "launchd did not say whether it runs \(label)", taken: false)
        }
        return nil
    }

    /// `hive service install --hub-port <port>`. With `preview`, hive prints
    /// the units and installs nothing (`--dry-run`).
    public static func arguments(port: Int, preview: Bool = false) -> [String] {
        var arguments = ["service", "install", "--hub-port", String(port)]
        if preview { arguments.append("--dry-run") }
        return arguments
    }

    /// Takes back what a failed install wrote: `hive service uninstall`
    /// unloads Hive's units and removes their files. Only run where nothing
    /// held Hive's labels before the install (`inTheWay` said nil).
    public static let undoArguments = ["service", "uninstall"]

    /// Why an install failed, in one line: the first line hive said.
    public static func reason(_ result: CommandResult) -> String {
        if result.timedOut { return "hive service install did not finish" }
        let said = result.output.split(whereSeparator: \.isNewline).first.map(String.init) ?? ""
        return said.isEmpty ? "hive service install ended with code \(result.status)" : said
    }
}
