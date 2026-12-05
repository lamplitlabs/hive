import CryptoKit
import Darwin
import Foundation
import Security

/// Keeping Hive.app itself current (docs/mac-app.md, "Keeping the app
/// current"). hive keeps itself current (`hive update`, the runner); nothing
/// else brings a newer app to a Mac that installed Hive.dmg once.
///
/// A release is laid out the way GitHub serves one and scripts/install.sh
/// reads it (HIVE_RELEASE_BASE): `<base>/latest/download/SHA256SUMS` names
/// the newest release in its hive archives and lists Hive.dmg's digest;
/// `<base>/download/<tag>/Hive.dmg` is the app. A folder laid out the same
/// way (`file://`) is a release too, which is how the tests and
/// scripts/check.sh make one.
///
/// Installing goes in steps that each leave a working app behind: the disk
/// image is downloaded into a folder of its own and checked against
/// SHA256SUMS; the app inside is copied out beside the running one, into a
/// hidden folder of the same parent (so the same volume); that copy must be
/// newer than the running app and meet the running app's designated
/// requirement (same signer; for an ad hoc build, the same requirement
/// `identifier "<bundle id>"`). Only then are the two swapped in one atomic
/// rename (`renamex_np` with `RENAME_SWAP`). The old app is left in the
/// hidden folder, because it is still running; the next launch removes it
/// (`sweep`). A step that is interrupted leaves the old app in place, or the
/// new one once the swap happened, never neither.
public enum AppUpdate {
    /// Where Hive's releases are: the same place scripts/install.sh reads.
    public static let defaultBase = URL(string: "https://github.com/lamplitlabs/hive/releases")!
    public static let checksumsName = "SHA256SUMS"
    public static let imageName = "Hive.dmg"
    /// The targets a release builds hive for (.github/workflows/release.yml);
    /// a hive archive is `hive-<tag>-<target>.tar.gz`.
    static let targets = [
        "aarch64-apple-darwin", "x86_64-apple-darwin",
        "x86_64-unknown-linux-gnu", "aarch64-unknown-linux-gnu",
    ]

    /// Copies what an address holds into a file: `file://` straight from the
    /// folder, http(s) through URLSession.
    public typealias Fetch = @Sendable (_ source: URL, _ destination: URL) async throws -> Void

    /// The newest release, as its SHA256SUMS names it.
    public struct Release: Equatable, Sendable {
        /// `v0.2.0`, as the release is tagged.
        public var tag: String
        public var image: URL
        /// Hive.dmg's SHA-256 in that release's SHA256SUMS, lower-case hex.
        public var digest: String

        public init(tag: String, image: URL, digest: String) {
            self.tag = tag
            self.image = image
            self.digest = digest
        }

        /// The tag without its `v`: what the app's CFBundleShortVersionString says.
        public var version: String { tag.hasPrefix("v") || tag.hasPrefix("V") ? String(tag.dropFirst()) : tag }
    }

    /// How far an install got. Tests stop it after one, as a kill would.
    public enum Step: String, Sendable, CaseIterable {
        case downloaded, staged, swapped
    }

    public enum Failure: Error, Equatable, Sendable {
        case unreadable(URL, String)
        case noRelease(URL)
        case manyReleases([String])
        case noImage(String)
        case download(String)
        case checksum(tag: String)
        case mount(String)
        case noAppInImage
        case notNewer(found: String, running: String)
        case otherSigner(String)
        case unsigned
        case notABundle
        case readOnlyPlace(URL)
        case copy(String)
        case swap(String)
        /// A test stopped the install after this step, as a kill would.
        case interrupted(Step)

        public var words: String {
            switch self {
            case .unreadable(let url, let why):
                return "Could not read \(url.absoluteString): \(why)"
            case .noRelease(let url):
                return "\(url.absoluteString) names no release of hive."
            case .manyReleases(let tags):
                return "SHA256SUMS of the newest release names more than one release (\(tags.joined(separator: ", "))), so none was trusted."
            case .noImage(let tag):
                return "Release \(tag) carries no Hive.dmg."
            case .download(let why):
                return "Could not download Hive.dmg: \(why)"
            case .checksum(let tag):
                return "The Hive.dmg that was downloaded does not match its line in SHA256SUMS of \(tag), so it was not installed."
            case .mount(let why):
                return "Could not open Hive.dmg: \(why)"
            case .noAppInImage:
                return "Hive.dmg holds no Hive.app."
            case .notNewer(let found, let running):
                return "The Hive.app there is \(found), which is not newer than this one (\(running)), so it was not installed."
            case .otherSigner(let why):
                return "The Hive.app in Hive.dmg is not signed by the signer of this one, so it was not installed (\(why)). Download Hive.dmg from the release page and drag Hive onto Applications to change it by hand."
            case .unsigned:
                return "This Hive.app carries no signature to compare a new one with, so it cannot update itself."
            case .notABundle:
                return "Hive is not running as Hive.app (a build run with swift run), so there is no app to update."
            case .readOnlyPlace(let folder):
                return "Hive.app runs from \(folder.path), where it cannot be replaced. Drag Hive onto Applications, open it from there and update again."
            case .copy(let why):
                return "Could not copy the new Hive.app out of Hive.dmg: \(why)"
            case .swap(let why):
                return "Could not put the new Hive.app in place: \(why). The old one is still there."
            case .interrupted(let step):
                return "The update stopped after \(step.rawValue)."
            }
        }
    }

    // MARK: - Finding the newest release

    /// Reads `<base>/latest/download/SHA256SUMS`: the release its hive
    /// archives name, and the Hive.dmg it lists.
    public static func latest(base: URL, fetch: @escaping Fetch = live, scratch: URL? = nil) async -> Result<Release, Failure> {
        let sums = base.appendingPathComponent("latest/download/\(checksumsName)")
        let folder = (scratch ?? FileManager.default.temporaryDirectory)
            .appendingPathComponent("hive-app-sums-\(UUID().uuidString)", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: folder) }
        let file = folder.appendingPathComponent(checksumsName)
        do {
            try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
            try await fetch(sums, file)
        } catch {
            return .failure(.unreadable(sums, describe(error)))
        }
        guard let text = try? String(contentsOf: file, encoding: .utf8) else {
            return .failure(.unreadable(sums, "it is not text"))
        }
        return release(fromChecksums: text, base: base, source: sums)
    }

    /// The release a SHA256SUMS names, laid out under `base`.
    public static func release(fromChecksums text: String, base: URL, source: URL) -> Result<Release, Failure> {
        let digests = checksums(text)
        var tags = Set<String>()
        for name in digests.keys where name.hasPrefix("hive-") && name.hasSuffix(".tar.gz") {
            let middle = String(name.dropFirst("hive-".count).dropLast(".tar.gz".count))
            for target in targets where middle.hasSuffix("-" + target) {
                tags.insert(String(middle.dropLast(target.count + 1)))
            }
        }
        let valid = tags.filter { ReleaseVersion($0) != nil }
        guard let tag = valid.first else { return .failure(.noRelease(source)) }
        guard valid.count == 1 else { return .failure(.manyReleases(valid.sorted())) }
        guard let digest = digests[imageName] else { return .failure(.noImage(tag)) }
        return .success(Release(tag: tag, image: base.appendingPathComponent("download/\(tag)/\(imageName)"), digest: digest))
    }

    /// `<digest>  <name>` lines (sha256sum's, with `*` before a binary
    /// file's name), by name; anything else is skipped.
    public static func checksums(_ text: String) -> [String: String] {
        var found: [String: String] = [:]
        for line in text.split(whereSeparator: \.isNewline) {
            let parts = line.split(maxSplits: 1, whereSeparator: { $0 == " " || $0 == "\t" })
            guard parts.count == 2 else { continue }
            let digest = parts[0].lowercased()
            guard digest.count == 64, digest.allSatisfy({ $0.isHexDigit }) else { continue }
            var name = parts[1].trimmingCharacters(in: .whitespaces)
            if name.hasPrefix("*") { name.removeFirst() }
            if !name.isEmpty { found[name] = digest }
        }
        return found
    }

    /// Whether `release` is newer than the running version. A version that
    /// is not one (`dev`) is never offered anything.
    public static func isNewer(_ release: String, than running: String) -> Bool {
        guard let new = ReleaseVersion(release), let old = ReleaseVersion(running) else { return false }
        return new > old
    }

    // MARK: - Installing

    /// Downloads, checks and puts the release's Hive.app in place of `app`.
    /// Answers where the new app is (the same path). `scratch` is where the
    /// disk image is downloaded and opened; `stopAfter` stops after a step
    /// as a kill would, leaving everything as it is at that moment.
    public static func install(
        _ release: Release,
        over app: URL,
        fetch: @escaping Fetch = live,
        scratch: URL? = nil,
        stopAfter: Step? = nil,
        progress: @escaping @Sendable (String) -> Void = { _ in }
    ) async -> Result<URL, Failure> {
        let app = app.standardizedFileURL
        guard app.pathExtension == "app", let running = bundleVersion(app) else { return .failure(.notABundle) }
        let parent = app.deletingLastPathComponent()
        if app.path.contains("/AppTranslocation/") || access(parent.path, W_OK) != 0 {
            return .failure(.readOnlyPlace(parent))
        }
        guard let requirement = designatedRequirement(of: app) else { return .failure(.unsigned) }
        guard isNewer(release.version, than: running) else {
            return .failure(.notNewer(found: release.version, running: running))
        }

        let work = (scratch ?? FileManager.default.temporaryDirectory)
            .appendingPathComponent("hive-app-update-\(UUID().uuidString)", isDirectory: true)
        let staging = parent.appendingPathComponent("\(stagingPrefix(for: app))\(UUID().uuidString)", isDirectory: true)
        let mount = work.appendingPathComponent("mount", isDirectory: true)
        var mounted = false
        var keepStaging = false
        var stopped = false
        defer {
            if !stopped {
                if mounted { detach(mount) }
                try? FileManager.default.removeItem(at: work)
                if !keepStaging { try? FileManager.default.removeItem(at: staging) }
            }
        }

        // 1. Hive.dmg, checked against the release's SHA256SUMS.
        let image = work.appendingPathComponent(imageName)
        do {
            try FileManager.default.createDirectory(at: work, withIntermediateDirectories: true)
            progress("Downloading Hive.app \(release.version)…")
            try await fetch(release.image, image)
        } catch {
            return .failure(.download(describe(error)))
        }
        guard sha256(of: image) == release.digest.lowercased() else { return .failure(.checksum(tag: release.tag)) }
        if stopAfter == .downloaded { stopped = true; return .failure(.interrupted(.downloaded)) }

        // 2. The app inside, copied out beside the running one and checked.
        progress("Checking Hive.app \(release.version)…")
        let attach = Command.runBlocking(
            "/usr/bin/hdiutil",
            ["attach", "-nobrowse", "-readonly", "-noautoopen", "-quiet", "-mountpoint", mount.path, image.path],
            environment: nil, currentDirectory: nil, timeout: 120
        )
        guard attach.succeeded else { return .failure(.mount(attach.output.isEmpty ? "hdiutil attach exited with \(attach.status)" : attach.output)) }
        mounted = true
        let apps = ((try? FileManager.default.contentsOfDirectory(atPath: mount.path)) ?? [])
            .filter { $0.hasSuffix(".app") }
        guard let inside = apps.first(where: { $0 == app.lastPathComponent }) ?? apps.first(where: { $0 == "Hive.app" }) ?? (apps.count == 1 ? apps.first : nil) else {
            return .failure(.noAppInImage)
        }
        var kind = stat()
        guard lstat(mount.appendingPathComponent(inside).path, &kind) == 0, (kind.st_mode & S_IFMT) == S_IFDIR else {
            return .failure(.noAppInImage)
        }
        let staged = staging.appendingPathComponent(app.lastPathComponent, isDirectory: true)
        do {
            try FileManager.default.createDirectory(at: staging, withIntermediateDirectories: true)
        } catch {
            return .failure(.readOnlyPlace(parent))
        }
        let copy = Command.runBlocking(
            "/usr/bin/ditto", [mount.appendingPathComponent(inside).path, staged.path],
            environment: nil, currentDirectory: nil, timeout: 600
        )
        detach(mount)
        mounted = false
        guard copy.succeeded else { return .failure(.copy(copy.output.isEmpty ? "ditto exited with \(copy.status)" : copy.output)) }
        let found = bundleVersion(staged) ?? "no version"
        guard isNewer(found, than: running) else { return .failure(.notNewer(found: found, running: running)) }
        if let refusal = refusal(of: staged, requirement: requirement) { return .failure(.otherSigner(refusal)) }
        if stopAfter == .staged { stopped = true; return .failure(.interrupted(.staged)) }

        // 3. The swap, in one rename. The app at the path now is read again:
        // what is there may have changed while the image downloaded.
        let current = bundleVersion(app) ?? running
        guard isNewer(found, than: current) else { return .failure(.notNewer(found: found, running: current)) }
        progress("Putting Hive.app \(found) in place…")
        if let why = swap(staged, app) { return .failure(.swap(why)) }
        // The old app is in the hidden folder now, and still running: the
        // next launch removes it (`sweep`).
        keepStaging = true
        if stopAfter == .swapped { stopped = true; return .failure(.interrupted(.swapped)) }
        return .success(app)
    }

    /// Removes what an earlier update left beside `app`: the old app it
    /// replaced, or a copy it never put in place. Never the running app.
    @discardableResult
    public static func sweep(beside app: URL) -> [URL] {
        let app = app.standardizedFileURL
        let parent = app.deletingLastPathComponent()
        let prefix = stagingPrefix(for: app)
        var removed: [URL] = []
        for name in (try? FileManager.default.contentsOfDirectory(atPath: parent.path)) ?? [] where name.hasPrefix(prefix) {
            let folder = parent.appendingPathComponent(name, isDirectory: true)
            if app.path.hasPrefix(folder.path + "/") { continue }
            if (try? FileManager.default.removeItem(at: folder)) != nil { removed.append(folder) }
        }
        return removed
    }

    /// The arguments for /bin/sh that wait for `pid` to end, then run
    /// `command`: how the app opens its new self once it has quit.
    public static func relaunchArguments(waitingFor pid: Int32, command: [String]) -> [String] {
        ["-c", "while kill -0 \(pid) 2>/dev/null; do sleep 0.2; done; exec \"$0\" \"$@\""] + command
    }

    /// The hidden folders an update stages in: `.Hive.app.update-<uuid>`.
    static func stagingPrefix(for app: URL) -> String { ".\(app.lastPathComponent).update-" }

    // MARK: - Pieces

    /// CFBundleShortVersionString of an app bundle.
    public static func bundleVersion(_ app: URL) -> String? {
        let plist = app.appendingPathComponent("Contents/Info.plist")
        guard let data = try? Data(contentsOf: plist),
              let info = try? PropertyListSerialization.propertyList(from: data, format: nil) as? [String: Any] else { return nil }
        return info["CFBundleShortVersionString"] as? String
    }

    /// The running app's designated requirement as text, or nil when it is
    /// not signed (then nothing can be compared with it).
    public static func designatedRequirement(of app: URL) -> String? {
        var code: SecStaticCode?
        guard SecStaticCodeCreateWithPath(app as CFURL, [], &code) == errSecSuccess, let code else { return nil }
        var requirement: SecRequirement?
        guard SecCodeCopyDesignatedRequirement(code, [], &requirement) == errSecSuccess, let requirement else { return nil }
        var text: CFString?
        guard SecRequirementCopyString(requirement, [], &text) == errSecSuccess, let text else { return nil }
        return text as String
    }

    /// Why `candidate` does not pass as the same app (a whole, valid
    /// signature that meets `requirement`), or nil when it does.
    public static func refusal(of candidate: URL, requirement: String) -> String? {
        var parsed: SecRequirement?
        guard SecRequirementCreateWithString(requirement as CFString, [], &parsed) == errSecSuccess, let parsed else {
            return "the requirement \(requirement) does not parse"
        }
        var code: SecStaticCode?
        guard SecStaticCodeCreateWithPath(candidate as CFURL, [], &code) == errSecSuccess, let code else {
            return "it is not code macOS can read"
        }
        let flags = SecCSFlags(rawValue: kSecCSCheckAllArchitectures | kSecCSStrictValidate | kSecCSCheckNestedCode)
        let status = SecStaticCodeCheckValidity(code, flags, parsed)
        guard status != errSecSuccess else { return nil }
        let message = SecCopyErrorMessageString(status, nil) as String? ?? "error \(status)"
        return "\(message); this app requires \(requirement)"
    }

    /// The SHA-256 of a file, lower-case hex, read a megabyte at a time.
    public static func sha256(of file: URL) -> String? {
        guard let handle = try? FileHandle(forReadingFrom: file) else { return nil }
        defer { try? handle.close() }
        var hasher = SHA256()
        while let chunk = try? handle.read(upToCount: 1 << 20), !chunk.isEmpty {
            hasher.update(data: chunk)
        }
        return hasher.finalize().map { String(format: "%02x", $0) }.joined()
    }

    /// Swaps two folders in one step; answers why not, or nil. A volume
    /// that cannot swap (not APFS) gets two renames, the second undone when
    /// it fails.
    static func swap(_ staged: URL, _ app: URL) -> String? {
        if renamex_np(staged.path, app.path, UInt32(RENAME_SWAP)) == 0 { return nil }
        let code = errno
        guard code == ENOTSUP || code == EINVAL else { return String(cString: strerror(code)) }
        let aside = staged.deletingLastPathComponent().appendingPathComponent("old-" + app.lastPathComponent)
        guard rename(app.path, aside.path) == 0 else { return String(cString: strerror(errno)) }
        guard rename(staged.path, app.path) == 0 else {
            let why = String(cString: strerror(errno))
            rename(aside.path, app.path)
            return why
        }
        return nil
    }

    static func detach(_ mount: URL) {
        let gentle = Command.runBlocking("/usr/bin/hdiutil", ["detach", "-quiet", mount.path], environment: nil, currentDirectory: nil, timeout: 60)
        if !gentle.succeeded {
            _ = Command.runBlocking("/usr/bin/hdiutil", ["detach", "-force", "-quiet", mount.path], environment: nil, currentDirectory: nil, timeout: 60)
        }
    }

    static func describe(_ error: Error) -> String {
        if let fetch = error as? FetchError { return fetch.words }
        return error.localizedDescription
    }

    public enum FetchError: Error, Sendable {
        case status(Int)
        public var words: String {
            switch self {
            case .status(let code): return "the server answered \(code)"
            }
        }
    }

    /// `file://` from the folder; http(s) through URLSession, which follows
    /// GitHub's redirect from a release asset to where it is stored.
    public static let live: Fetch = { source, destination in
        try? FileManager.default.removeItem(at: destination)
        if source.isFileURL {
            try FileManager.default.copyItem(at: source, to: destination)
            return
        }
        var request = URLRequest(url: source, cachePolicy: .reloadIgnoringLocalCacheData, timeoutInterval: 60)
        request.setValue("Hive.app/\(AppIdentity.version)", forHTTPHeaderField: "User-Agent")
        let (downloaded, response) = try await URLSession.shared.download(for: request)
        if let http = response as? HTTPURLResponse, !(200..<300).contains(http.statusCode) {
            try? FileManager.default.removeItem(at: downloaded)
            throw FetchError.status(http.statusCode)
        }
        try FileManager.default.moveItem(at: downloaded, to: destination)
    }
}

/// When the app looks for a newer Hive.app and what it says about one, in
/// the console's words (web/hub/src/lib/update-state.ts): it looks at launch
/// and once an hour while it runs, as hive does (crates/hive-cli/src/update.rs,
/// CHECK_HOURS), never while the setting is off, and says the line once per
/// release (the menu item stays while the release is newer).
public struct AppUpdatePolicy: Equatable, Sendable {
    /// How long a look stays good: an hour, as hive's own.
    public static let interval: TimeInterval = 60 * 60
    /// The longest the app sleeps before it asks again whether a look is
    /// due: a Mac that slept through the hour, or the setting turned on
    /// again, is heard within this.
    public static let recheck: TimeInterval = 10 * 60

    /// The setting `AppUpdateCheck` (default on).
    public var enabled: Bool
    /// When the app last looked, if ever.
    public var lastCheck: Date?
    /// The tag the quiet line last named.
    public var announced: String?
    /// How long a look stays good here: `interval`, shorter only for a
    /// test run (`-AppUpdateEvery`).
    public var every: TimeInterval

    public init(enabled: Bool, lastCheck: Date?, announced: String?, every: TimeInterval = AppUpdatePolicy.interval) {
        self.enabled = enabled
        self.lastCheck = lastCheck
        self.announced = announced
        self.every = every > 0 ? every : Self.interval
    }

    /// Whether to look now: at launch (never looked), and once `every` has
    /// passed since the last look. A clock set back counts as due.
    public func due(now: Date) -> Bool {
        guard enabled else { return false }
        guard let lastCheck else { return true }
        let since = now.timeIntervalSince(lastCheck)
        return since < 0 || since >= every
    }

    /// How long to sleep before asking `due` again: until the next look,
    /// at most `recheck` (and never more than `every`).
    public func wait(now: Date) -> TimeInterval {
        let most = min(every, Self.recheck)
        guard enabled, let lastCheck else { return enabled ? 0 : most }
        let since = now.timeIntervalSince(lastCheck)
        if since < 0 { return 0 }
        return max(0, min(every - since, most))
    }

    /// The Hive menu's item: "Update and Restart Hive.app…" while a newer
    /// app is known (the console's "Update and restart"), else the item
    /// that looks for one.
    public static func menuTitle(_ release: AppUpdate.Release?, running: String) -> String {
        guard let release, AppUpdate.isNewer(release.version, than: running) else { return "Check for Hive.app Update…" }
        return "Update and Restart Hive.app…"
    }

    /// The button beside the line, the console's own.
    public static let button = "Update and restart"

    /// The quiet line for `release`, unless it was said already for that
    /// release or the release is not newer. The console says "Hive 0.3.0 is
    /// available"; the app names itself.
    public func line(_ release: AppUpdate.Release?, running: String) -> String? {
        guard enabled, let release, AppUpdate.isNewer(release.version, than: running), announced != release.tag else { return nil }
        return "Hive.app \(release.version) is available; this one is \(running)."
    }

    /// The line the new app says once after an update put it in place
    /// (the console's "Hive is now on vX"), or nil when `from` is not older.
    public static func updatedLine(from: String?, running: String) -> String? {
        guard let from, !from.isEmpty, AppUpdate.isNewer(running, than: from) else { return nil }
        return "Hive.app is now on \(running)."
    }

    /// What the dialog before an update says (the console's updateConfirm,
    /// web/hub/src/lib/update-state.ts): what happens first, what becomes
    /// of the work in progress when the app restarts, and the buttons.
    public static func confirm(_ release: AppUpdate.Release, running: String, work: AppUpdateWork) -> AppUpdateConfirm {
        let n = { (count: Int, one: String) in "\(count) \(one)\(count == 1 ? "" : "s")" }
        let first = "First Hive downloads Hive.dmg of \(release.tag), checks it against the release's SHA256SUMS and checks that the app inside is signed as this one is (\(running)). Everything keeps running meanwhile."
        let then: String
        switch work.console {
        case .app:
            // The app stops the console it started as it quits, and the new
            // app starts it again: the console's sessions are put on hold
            // (Manager::shutdown) and carried on (carry_on_restarted).
            let restart = "Then Hive.app restarts on it, and the console it started restarts with it."
            if let sessions = work.sessions, sessions > 0 {
                then = "\(restart) \(n(sessions, "session")) \(sessions == 1 ? "is" : "are") in progress: each is put on hold and carries on by itself afterwards."
            } else if work.sessions == 0 {
                then = "\(restart) No session is in progress right now; one that starts meanwhile is put on hold and carries on by itself afterwards."
            } else {
                then = "\(restart) A session in progress is put on hold and carries on by itself afterwards."
            }
        case .service:
            then = "Then Hive.app restarts on it. The console is the hive.hub service's and keeps running, so sessions in progress go on without a pause."
        case .elsewhere:
            then = "Then Hive.app restarts on it. The console was not started by the app (a hive hub in a terminal, for one) and keeps running, so sessions in progress go on without a pause."
        }
        let runs: String
        if let count = work.runs, count > 0 {
            runs = "\(n(count, "run")) in progress \(count == 1 ? "is" : "are") not touched: runs belong to the runner, which Hive.app neither starts nor stops."
        } else {
            runs = "Runs are not touched: they belong to the runner, which Hive.app neither starts nor stops."
        }
        return AppUpdateConfirm(
            title: "Update Hive.app to \(release.version) and restart?",
            lines: [first, then, runs, "The window comes back where it was."],
            action: "Update and restart",
            dismiss: "Not now"
        )
    }
}

/// What is at work when the app updates itself, as the dialog tells it.
public struct AppUpdateWork: Equatable, Sendable {
    /// Whose the console in the window is.
    public enum Console: Equatable, Sendable {
        /// The app started it (no service): it stops and starts with the app.
        case app
        /// The hive.hub service's: launchd keeps it, the app leaves it be.
        case service
        /// Started otherwise (a terminal, `-HubURL`): the app leaves it be.
        case elsewhere
    }

    public var console: Console
    /// Conversations with a turn in flight; nil when the console did not say.
    public var sessions: Int?
    /// The runner's runs in progress; nil when the console did not say.
    public var runs: Int?

    public init(console: Console, sessions: Int? = nil, runs: Int? = nil) {
        self.console = console
        self.sessions = sessions
        self.runs = runs
    }

    /// The sessions at work in GET /api/v1/chat: conversations whose
    /// status is `running`, as the console's dialog counts them.
    public static func sessions(chat body: Data) -> Int? {
        guard let object = try? JSONSerialization.jsonObject(with: body) as? [String: Any],
              let list = object["conversations"] as? [[String: Any]] else { return nil }
        return list.filter { ($0["status"] as? String) == "running" }.count
    }

    /// The runs in progress in GET /api/v1/runner (`jobs.running`).
    public static func runs(runner body: Data) -> Int? {
        guard let object = try? JSONSerialization.jsonObject(with: body) as? [String: Any],
              let jobs = object["jobs"] as? [String: Any],
              let running = jobs["running"] as? NSNumber else { return nil }
        return running.intValue
    }

    /// Asks the console at `console` what is in progress, each answer within
    /// `timeout`; what it does not answer stays nil.
    public static func read(console: URL, timeout: TimeInterval = 2) async -> (sessions: Int?, runs: Int?) {
        func get(_ path: String) async -> Data? {
            var request = URLRequest(url: console.appendingPathComponent(path))
            request.timeoutInterval = timeout
            request.cachePolicy = .reloadIgnoringLocalCacheData
            request.setValue("application/json", forHTTPHeaderField: "Accept")
            guard let (data, response) = try? await HubProbe.session.data(for: request),
                  (response as? HTTPURLResponse)?.statusCode == 200 else { return nil }
            return data
        }
        async let chat = get("api/v1/chat")
        async let runner = get("api/v1/runner")
        let (c, r) = await (chat, runner)
        return (c.flatMap(sessions(chat:)), r.flatMap(runs(runner:)))
    }
}

/// The dialog before the app updates itself.
public struct AppUpdateConfirm: Equatable, Sendable {
    public var title: String
    public var lines: [String]
    public var action: String
    public var dismiss: String

    public init(title: String, lines: [String], action: String, dismiss: String) {
        self.title = title
        self.lines = lines
        self.action = action
        self.dismiss = dismiss
    }
}

/// A release version as hive reads one (crates/hive-cli/src/update.rs,
/// parse_semver and compare_semver): `v1.2.3`, `1.2.3-rc.1`, build metadata
/// ignored; a pre-release ranks below its release.
public struct ReleaseVersion: Comparable, Sendable {
    public var major: UInt64
    public var minor: UInt64
    public var patch: UInt64
    public var pre: [String]

    public init?(_ text: String) {
        var t = Substring(text.trimmingCharacters(in: .whitespaces))
        if t.hasPrefix("v") || t.hasPrefix("V") { t = t.dropFirst() }
        if let plus = t.firstIndex(of: "+") { t = t[..<plus] }
        var core = t
        var pre: [String] = []
        if let dash = t.firstIndex(of: "-") {
            core = t[..<dash]
            let ids = t[t.index(after: dash)...].split(separator: ".", omittingEmptySubsequences: false).map(String.init)
            guard ids.allSatisfy({ !$0.isEmpty && $0.allSatisfy { $0.isASCII && ($0.isLetter || $0.isNumber || $0 == "-") } }) else { return nil }
            pre = ids
        }
        let parts = core.split(separator: ".", omittingEmptySubsequences: false)
        guard parts.count == 3 else { return nil }
        var numbers: [UInt64] = []
        for part in parts {
            guard !part.isEmpty, part.allSatisfy({ $0.isASCII && $0.isNumber }), let n = UInt64(part) else { return nil }
            numbers.append(n)
        }
        major = numbers[0]
        minor = numbers[1]
        patch = numbers[2]
        self.pre = pre
    }

    public static func < (a: ReleaseVersion, b: ReleaseVersion) -> Bool {
        if (a.major, a.minor, a.patch) != (b.major, b.minor, b.patch) {
            return (a.major, a.minor, a.patch) < (b.major, b.minor, b.patch)
        }
        switch (a.pre.isEmpty, b.pre.isEmpty) {
        case (true, true), (true, false): return false
        case (false, true): return true
        case (false, false): break
        }
        for (x, y) in zip(a.pre, b.pre) where x != y {
            let nx = x.allSatisfy(\.isNumber)
            let ny = y.allSatisfy(\.isNumber)
            switch (nx, ny) {
            case (true, true):
                let (tx, ty) = (x.drop { $0 == "0" }, y.drop { $0 == "0" })
                if tx.count != ty.count { return tx.count < ty.count }
                if tx != ty { return tx < ty }
            case (true, false): return true
            case (false, true): return false
            case (false, false): return x < y
            }
        }
        return a.pre.count < b.pre.count
    }

    public static func == (a: ReleaseVersion, b: ReleaseVersion) -> Bool {
        !(a < b) && !(b < a)
    }
}
