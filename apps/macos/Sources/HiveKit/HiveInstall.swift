import Darwin
import Foundation

/// Hive.app's own copy of hive, for a Mac that has none (docs/mac-app.md
/// "First launch"). build.sh bundles it as Contents/Helpers/hive when
/// HIVE_BIN names one; the app puts it at <HIVE_HOME>/bin/hive
/// (`HiveSetup.installedBinary`), where it looks first and where
/// scripts/install.sh puts hive.
///
/// The copy is a new file that holds the same bytes, so it carries none of
/// the bundle's extended attributes: macOS marks every file of a downloaded
/// app `com.apple.quarantine`, and a hive that kept the mark would be refused
/// when a terminal or launchd runs it. It is signed the way install.sh signs
/// hive (`sign_for_macos`, ADR-035), written beside its destination and
/// renamed into place only when nothing is there: the app never replaces a
/// hive. Updating one is `hive update`'s work.
public enum HiveInstall {
    /// The name hive is signed under on a Mac; scripts/install.sh (SIGN_AS)
    /// and crates/hive-cli/src/signed.rs (SIGNING_IDENTIFIER) have the same one.
    public static let signingIdentifier = "hive"
    /// The mark macOS puts on what was downloaded.
    public static let downloadMark = "com.apple.quarantine"
    /// The copy's name while it is made, beside its destination. Not
    /// install.sh's `.hive.XXXXXX`: the app clears its own leftovers only.
    static let stagedPrefix = ".hive-app."

    public struct Done: Equatable, Sendable {
        public var binary: URL
        /// One plain line when the copy could not be signed; the setup went on.
        public var signingProblem: String?

        public init(binary: URL, signingProblem: String? = nil) {
            self.binary = binary
            self.signingProblem = signingProblem
        }
    }

    public enum Failure: Error, Equatable, Sendable {
        /// The app carries no hive (a build without HIVE_BIN), or it cannot be read.
        case noBundledHive
        /// Something is at the destination: it stays as it is.
        case alreadyThere(URL)
        /// The folder for hive could not be made.
        case folder(URL, String)
        /// The folder is there and the copy could not be written into it.
        case write(URL, String)
        /// The copy does not start on this Mac; nothing was installed.
        case doesNotStart(String)

        /// What the screen says, in whole sentences.
        public var words: String {
            switch self {
            case .noBundledHive:
                return "This copy of the app does not carry Hive. Run `\(HiveInstall.installLine)` in Terminal instead."
            case .alreadyThere(let url):
                return "There is something at `\(HandSetup.tilde(url.path))` already, and the app does not replace it. Move it away and try again, or use Choose hive… to point the app at the hive to run."
            case .folder(let url, let why):
                return "The folder `\(HandSetup.tilde(url.path))` could not be made: \(why)."
            case .write(let url, let why):
                return "Hive could not be written to `\(HandSetup.tilde(url.path))`: \(why)."
            case .doesNotStart(let why):
                return "The Hive inside this app does not start on this Mac\(why.isEmpty ? "" : " (\(why))"), so nothing was installed. Run `\(HiveInstall.installLine)` in Terminal instead."
            }
        }
    }

    /// The README's install line, for a Mac the app cannot set up itself.
    public static let installLine = "curl -fsSL https://hivefleet.dev/install.sh | sh"

    /// Signs the staged copy; nil when it did, else one plain line.
    public typealias Signer = @Sendable (URL) -> String?
    /// Runs the staged copy once; nil when it started, else what it said.
    public typealias Trial = @Sendable (URL) -> String?

    /// The hive inside the app, when the bundle holds one. Asked of the bundle
    /// each time and never remembered: an app opened from its disk image or
    /// from Downloads runs from a read-only path macOS makes up for that
    /// launch (App Translocation).
    public static func bundled(in bundle: URL?, fileManager: FileManager = .default) -> URL? {
        guard let bundle else { return nil }
        let hive = bundle.appendingPathComponent("Contents/Helpers/hive")
        var isDirectory: ObjCBool = false
        guard fileManager.fileExists(atPath: hive.path, isDirectory: &isDirectory), !isDirectory.boolValue,
              fileManager.isExecutableFile(atPath: hive.path) else { return nil }
        return hive
    }

    /// Puts `source` at `destination` when nothing is there, the way
    /// install.sh's `install_program` does: staged beside the destination,
    /// signed, run once, and only then moved into place. Blocking: the copy
    /// is tens of megabytes and codesign reads all of it.
    public static func run(
        from source: URL?, to destination: URL,
        sign: Signer = HiveInstall.codesign, trial: Trial = HiveInstall.startsOnce
    ) -> Result<Done, Failure> {
        guard let source, let bytes = try? Data(contentsOf: source, options: .mappedIfSafe), !bytes.isEmpty else {
            return .failure(.noBundledHive)
        }
        if exists(destination) { return .failure(.alreadyThere(destination)) }

        let folder = destination.deletingLastPathComponent()
        do {
            try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        } catch {
            return .failure(.folder(folder, reason(error)))
        }

        // A copy an earlier try left behind (the app was quit in the middle of one).
        for name in (try? FileManager.default.contentsOfDirectory(atPath: folder.path)) ?? []
        where name.hasPrefix(stagedPrefix) {
            unlink(folder.appendingPathComponent(name).path)
        }

        // A new file beside the destination, so the rename stays on one disk.
        var template = Array(folder.appendingPathComponent("\(stagedPrefix)XXXXXX").path.utf8CString)
        let fd = mkstemp(&template)
        guard fd >= 0 else { return .failure(.write(folder, reason(errno))) }
        let staged = template.withUnsafeBufferPointer { String(cString: $0.baseAddress!) }
        staging.add(staged)
        defer { staging.remove(staged) }

        let written: Int32 = bytes.withUnsafeBytes { buffer in
            var offset = 0
            while offset < buffer.count {
                let count = Darwin.write(fd, buffer.baseAddress! + offset, buffer.count - offset)
                if count < 0 {
                    if errno == EINTR { continue }
                    return errno
                }
                offset += count
            }
            return 0
        }
        let closed = close(fd)
        guard written == 0 else { return .failure(.write(folder, reason(written))) }
        guard closed == 0 else { return .failure(.write(folder, reason(errno))) }

        // A file the app wrote is not a download; signing rewrites the file,
        // so the mode and the mark are settled once more after it.
        settle(staged)
        let signingProblem = sign(URL(fileURLWithPath: staged))
        settle(staged)
        if let said = trial(URL(fileURLWithPath: staged)) { return .failure(.doesNotStart(said)) }

        // Into place only when nothing took the name meanwhile.
        if renamex_np(staged, destination.path, UInt32(RENAME_EXCL)) != 0 {
            var code = errno
            if code == ENOTSUP {
                // A disk without exclusive renames: a hard link fails the same way.
                code = link(staged, destination.path) == 0 ? 0 : errno
            }
            if code == EEXIST { return .failure(.alreadyThere(destination)) }
            if code != 0 { return .failure(.write(folder, reason(code))) }
        }
        return .success(Done(binary: destination, signingProblem: signingProblem))
    }

    /// `codesign --force --sign - --identifier hive --requirements
    /// '=designated => identifier "hive"'`: the requirement every build of
    /// hive meets, so macOS keeps its folder and microphone answers (ADR-035).
    public static let codesign: Signer = { file in
        let result = Command.runBlocking(
            "/usr/bin/codesign",
            [
                "--force", "--sign", "-", "--identifier", signingIdentifier,
                "--requirements", "=designated => identifier \"\(signingIdentifier)\"", file.path,
            ],
            environment: nil, currentDirectory: nil, timeout: 120
        )
        return result.succeeded ? nil : signingProblemLine
    }

    /// install.sh's words for the same failure.
    public static let signingProblemLine = "Hive could not be signed, so macOS may ask about your folders again."

    /// `hive version` with a home of its own that is never made, as
    /// install.sh tries a program before it installs it.
    public static let startsOnce: Trial = { file in
        let home = FileManager.default.temporaryDirectory.appendingPathComponent("hive-app-try-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: home) }
        let result = Command.runBlocking(
            file.path, ["version"],
            environment: ["HIVE_HOME": home.path, "HOME": NSHomeDirectory(), "PATH": "/usr/bin:/bin"],
            currentDirectory: nil, timeout: 60
        )
        if result.succeeded { return nil }
        if result.timedOut { return "it did not answer in a minute" }
        let said = result.output.split(separator: "\n").first.map(String.init) ?? ""
        return said.isEmpty ? "it ended with code \(result.status)" : said
    }

    /// The copies being made. Each is removed when its install ends, and
    /// all of them when the app quits in the middle of one: tens of megabytes
    /// under a hidden name would otherwise stay in the folder until the next try.
    private static let staging = Staging()

    private final class Staging: @unchecked Sendable {
        private let lock = NSLock()
        private var paths: Set<String> = []
        private var atExit = false

        func add(_ staged: String) {
            lock.lock()
            defer { lock.unlock() }
            paths.insert(staged)
            if !atExit {
                atExit = true
                atexit { HiveInstall.removeStagedCopies() }
            }
        }

        func remove(_ staged: String) {
            lock.lock()
            defer { lock.unlock() }
            unlink(staged)
            paths.remove(staged)
        }

        func removeAll(under folder: String?) {
            lock.lock()
            defer { lock.unlock() }
            for path in paths where folder.map({ path.hasPrefix($0 + "/") }) ?? true {
                unlink(path)
                paths.remove(path)
            }
        }
    }

    /// Removes the copies that are being made, as the app's exit does
    /// (`under`: only those in that folder, for a test beside other tests).
    static func removeStagedCopies(under folder: URL? = nil) {
        staging.removeAll(under: folder?.path)
    }

    /// Anything at all under that name, a link to nowhere included.
    static func exists(_ url: URL) -> Bool {
        var info = stat()
        return lstat(url.path, &info) == 0
    }

    private static func settle(_ path: String) {
        chmod(path, 0o755)
        // ENOATTR when the mark is not there, which is the usual case.
        removexattr(path, downloadMark, 0)
    }

    private static func reason(_ error: Error) -> String {
        let underlying = (error as NSError).userInfo[NSUnderlyingErrorKey] as? NSError
        if let underlying, underlying.domain == NSPOSIXErrorDomain { return reason(Int32(underlying.code)) }
        return error.localizedDescription
    }

    private static func reason(_ code: Int32) -> String {
        String(cString: strerror(code))
    }
}
