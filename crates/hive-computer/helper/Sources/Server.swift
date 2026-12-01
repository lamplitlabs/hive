// `serve`: the request loop. stdin is read on a thread of its own; every
// line is handed to the main thread and answered there, one at a time, in
// order. Only this file writes to stdout, and only protocol lines.

import Foundation

enum Incoming {
    case line(String)
    case tooLong
    /// A line that came while `LineReader.unanswered` others waited for
    /// their answer: its id and whether it asks to stop, nothing else.
    case over(id: Int, stop: Bool)
    case end
}

/// Reads stdin line by line and never waits for the main thread, so `stop`
/// and the end of input are heard whatever is in hand. At most `unanswered`
/// lines are kept whole; of a line beyond them only the id is kept, and it
/// is refused. A caller with `ceiling` lines unanswered is not read any
/// further: the helper treats it as gone.
final class LineReader {
    static let unanswered = 8
    static let ceiling = 4096
    private let lock = NSLock()
    private var waiting = 0
    private let deliver: (Incoming) -> Void

    init(deliver: @escaping (Incoming) -> Void) {
        self.deliver = deliver
    }

    func start() {
        let thread = Thread { [self] in read() }
        thread.name = "stdin"
        thread.start()
    }

    private func read() {
        var line = [UInt8]()
        var skipping = false
        var buffer = [UInt8](repeating: 0, count: 65536)
        func finish() {
            if skipping {
                hand(.tooLong)
            } else if let text = String(bytes: line, encoding: .utf8) {
                hand(.line(text))
            } else {
                hand(.line("\u{FFFD}"))
            }
            line.removeAll(keepingCapacity: line.capacity <= 65536)
            skipping = false
        }
        while !flooded {
            let n = Darwin.read(STDIN_FILENO, &buffer, buffer.count)
            if n < 0 && errno == EINTR { continue }
            if n <= 0 { break }
            for byte in buffer[0..<n] {
                if byte == 0x0A {
                    finish()
                    if flooded { break }
                } else if !skipping {
                    if line.count >= maxLineBytes { skipping = true } else { line.append(byte) }
                }
            }
        }
        if !flooded, skipping || !line.isEmpty { finish() }
        DispatchQueue.main.async { [deliver] in deliver(.end) }
    }

    private var flooded = false

    /// The main thread answered one line.
    func answered() {
        lock.lock()
        waiting -= 1
        lock.unlock()
    }

    private func hand(_ item: Incoming) {
        lock.lock()
        let ahead = waiting
        if ahead < LineReader.ceiling { waiting += 1 }
        lock.unlock()
        guard ahead < LineReader.ceiling else {
            flooded = true
            return
        }
        var item = item
        if ahead >= LineReader.unanswered {
            switch item {
            case .line(let text):
                switch parseRequest(text) {
                case .request(let request): item = .over(id: request.id, stop: request.op == "stop")
                case .refused(let id, _): item = .over(id: id, stop: false)
                }
            default:
                item = .over(id: 0, stop: false)
            }
        }
        DispatchQueue.main.async { [deliver] in deliver(item) }
    }
}

enum Outcome {
    case ok([String: Any])
    case refused(Refusal)
    /// Answered later, with `Server.finish`: the consent window is up.
    case pending
}

final class Server {
    let responsible: Bool
    let cleanStart: Bool
    /// The consent the owner gave in the helper's window, if any.
    private(set) var held: Consent?
    /// The last screenshot's size and display: later points are its pixels.
    var shot: ShotGeometry?

    private var reader: LineReader?
    private var queue: [Incoming] = []
    private var busy = false
    private var draining = false
    private var ended = false
    /// The caller sent `stop`: what is in hand ends at its next step, and
    /// what waits in front of the `stop` is refused.
    private(set) var stopAsked = false
    /// The caller closed its end or asked to stop: nothing more is carried
    /// out for it.
    var callerGone: Bool { ended || stopAsked }
    /// Until when (Platform.now) no new consent window comes up: the owner
    /// said no, or did not answer.
    private var consentQuietUntil = 0.0
    /// The permissions macOS was asked for by this process.
    private var askedMacOS: Set<String> = []
    /// How many characters a `type` that was then refused had sent, for the log.
    var typedBeforeRefusal: Int?
    /// Cancels the consent window that is up, if one is.
    private var cancelPending: (() -> Void)?
    private var consentController: ConsentController?
    private lazy var menu = StatusMenu { [unowned self] in
        Log.owner("stop")
        quit()
    }

    init(responsible: Bool, cleanStart: Bool) {
        self.responsible = responsible
        self.cleanStart = cleanStart
    }

    func run() -> Never {
        signal(SIGPIPE, SIG_IGN)
        let reader = LineReader { [unowned self] item in received(item) }
        self.reader = reader
        reader.start()
        while true { Platform.turn(until: .distantFuture) }
    }

    // MARK: The queue

    private func received(_ item: Incoming) {
        switch item {
        case .end:
            ended = true
            cancelPending?()
        case .line(let text):
            // `stop` does not wait behind a consent window or a text.
            if busy, case .request(let request) = parseRequest(text), request.op == "stop" { hearStop() }
            queue.append(item)
        case .over(_, let stop):
            if stop { hearStop() }
            queue.append(item)
        case .tooLong:
            queue.append(item)
        }
        drain()
    }

    private func hearStop() {
        stopAsked = true
        cancelPending?()
    }

    private func drain() {
        guard !draining else { return }
        draining = true
        defer { draining = false }
        while !busy, !queue.isEmpty {
            let item = queue.removeFirst()
            busy = true
            switch item {
            case .tooLong:
                finish(id: 0, .refused(Refusal(.badRequest, "the request line is longer than \(maxLineBytes) bytes")), nil)
            case .line(let text):
                switch parseRequest(text) {
                case .refused(let id, let refusal): finish(id: id, .refused(refusal), nil)
                case .request(let request):
                    if stopAsked, request.op != "stop" {
                        finish(id: request.id, .refused(Refusal(.failed, "the caller asked the helper to stop")), request)
                    } else {
                        finish(id: request.id, handle(request), request)
                    }
                }
            case .over(let id, let stop):
                if stop {
                    let request = Request(id: id, op: "stop", args: [:])
                    finish(id: id, handle(request), request)
                } else {
                    finish(id: id, .refused(Refusal(.badRequest, "\(LineReader.unanswered) requests already waited for an answer")), nil)
                }
            case .end:
                busy = false
            }
        }
        if !busy, ended { quit() }
    }

    /// Writes the reply of the request in hand and takes the next one.
    func finish(id: Int, _ outcome: Outcome, _ request: Request?) {
        switch outcome {
        case .pending:
            return
        case .ok(let fields):
            record(request, code: "ok", fields: fields)
            write(okLine(id: id, fields))
        case .refused(let refusal):
            record(request, code: refusal.code.rawValue, fields: [:])
            write(refusalLine(id: id, refusal))
        }
        busy = false
        reader?.answered()
        if request?.op == "stop" { quit() }
        DispatchQueue.main.async { [weak self] in self?.drain() }
    }

    private func write(_ line: String) {
        var bytes = Array(line.utf8)
        bytes.append(0x0A)
        var sent = 0
        while sent < bytes.count {
            let n = bytes[sent...].withUnsafeBytes { Darwin.write(STDOUT_FILENO, $0.baseAddress, $0.count) }
            if n < 0 && errno == EINTR { continue }
            // Nobody reads the replies any more: the caller is gone.
            if n <= 0 { quit() }
            sent += n
        }
    }

    func quit() -> Never {
        dropConsent()
        exit(0)
    }

    // MARK: The consent in force

    func consent() -> Consent? {
        let live = liveConsent(held, now: Date())
        if live == nil, held != nil { dropConsent() }
        return live
    }

    func hold(_ consent: Consent) {
        held = consent
        shot = nil
        menu.show(consent)
        let life = consent.until.timeIntervalSinceNow + 1
        DispatchQueue.main.asyncAfter(deadline: .now() + max(1, life)) { [weak self] in _ = self?.consent() }
    }

    func dropConsent() {
        if held != nil { menu.hide() }
        held = nil
        shot = nil
    }

    // MARK: Where things stand

    func situation() -> Situation {
        let session = Platform.session()
        // A grant counts only when it is this helper's own, and is read only
        // where there is a screen.
        let own = responsible && cleanStart && session.gui
        return Situation(
            cleanStart: cleanStart, selfResponsible: responsible, gui: session.gui, locked: session.locked, consent: consent(),
            screen: own && Platform.screenGranted(),
            accessibility: own && Platform.accessibilityGranted() && Platform.postingAllowed())
    }

    // MARK: The ops

    private func handle(_ request: Request) -> Outcome {
        switch request.op {
        case "hello":
            return .ok(Reply.hello(version: Platform.version(), pid: getpid(), selfResponsible: responsible,
                                   macos: Platform.macos(), parent: pathOfProcess(getppid())))
        case "status":
            let s = situation()
            return .ok(Reply.status(
                screen: s.screen, accessibility: s.accessibility, gui: s.gui, locked: s.locked,
                secureInput: s.gui && Platform.secureInput(),
                display: (s.gui ? Platform.display()?.info : nil) ?? DisplayInfo(), consent: s.consent))
        case "apps":
            return .ok(Reply.apps(Platform.session().gui ? Platform.regularApps() : []))
        case "request":
            return askMacOS(request)
        case "consent":
            return askOwner(request)
        case "screenshot":
            return screenshot(request)
        case "probe":
            return probe(request)
        case "click":
            return click(request)
        case "scroll":
            return scroll(request)
        case "type":
            return type(request)
        case "key":
            return key(request)
        case "focus":
            return focus(request)
        case "check":
            return check(request)
        case "stop":
            cancelPending?()
            dropConsent()
            return .ok([:])
        default:
            return .refused(Refusal(.unsupported, "unknown op"))
        }
    }

    /// `request`: the one op that may make macOS prompt.
    private func askMacOS(_ request: Request) -> Outcome {
        guard let what = request.string("what"), Permission.panes[what] != nil else {
            return .refused(Refusal(.badRequest, "what must be screen or accessibility"))
        }
        let before = situation()
        if let refusal = gate(before, []) { return .refused(refusal) }
        guard !callerGone else { return .refused(Refusal(.failed, "the caller closed its input before macOS was asked")) }
        // Held already: nothing to ask, and System Settings stays shut.
        if what == "screen" ? before.screen : before.accessibility {
            return .ok(Reply.request(screen: before.screen, accessibility: before.accessibility))
        }
        // One prompt and one opening of System Settings per permission for
        // as long as this helper runs. Hive starts a helper for each press
        // of the owner's button, so the owner can ask again; a caller that
        // keeps one helper cannot open the pane over and over.
        guard !askedMacOS.contains(what) else {
            return .refused(Refusal(.failed, "macOS was already asked for this permission by this helper: it is switched on in System Settings, Privacy & Security"))
        }
        askedMacOS.insert(what)
        Permission.ask(what)
        let s = situation()
        return .ok(Reply.request(screen: s.screen, accessibility: s.accessibility))
    }

    /// `consent`: answered at once when it cannot be asked or is already
    /// held, otherwise when the owner answers the helper's window.
    private func askOwner(_ request: Request) -> Outcome {
        let ask = consentAsk(project: request.string("project"), apps: request.strings("apps"),
                             held: consent(), now: Date())
        if case .refused(let refusal) = ask { return .refused(refusal) }
        if request.args["session"] != nil, request.string("session") == nil {
            return .refused(Refusal(.badRequest, "session must be a string"))
        }
        if request.args["timeout_s"] != nil, request.number("timeout_s") == nil {
            return .refused(Refusal(.badRequest, "timeout_s must be a number"))
        }
        if let refusal = gate(situation(), []) { return .refused(refusal) }
        switch ask {
        case .refused(let refusal):
            return .refused(refusal)
        case .held(let consent):
            return .ok(Reply.consent(consent))
        case .ask(let project, let apps):
            // Nobody is left to hear the answer: no window comes up.
            guard !callerGone else {
                return .refused(Refusal(.consentDenied, "the request went away before the owner could be asked"))
            }
            // The owner said no, or was not there: not asked again at once.
            let wait = consentQuietUntil - Platform.now()
            if wait > 0 {
                return .refused(Refusal(.consentDenied, "the owner did not allow it a moment ago; the helper's window can be shown again in \(Int(wait.rounded(.up))) seconds"))
            }
            _ = Platform.ensureApp()
            let model = consentModel(project: project, session: request.string("session"), apps: apps)
            let timeout = consentTimeout(request.number("timeout_s"))
            let controller = ConsentController(model: model, timeout: timeout) { [unowned self] answer in
                consentController = nil
                cancelPending = nil
                consentQuietUntil = Platform.now() + consentQuiet(after: answer)
                if let consent = consentAfter(answer, project: project, apps: apps, now: Date()) {
                    Log.owner("allow apps=\(apps.joined(separator: ","))")
                    hold(consent)
                    finish(id: request.id, .ok(Reply.consent(consent)), request)
                    return
                }
                dropConsent()
                let words: String
                switch answer {
                case .timeout: words = "the owner did not answer the helper's window in \(Int(timeout)) seconds"
                case .cancelled: words = "the request went away before the owner answered"
                default: words = "the owner did not allow it"
                }
                finish(id: request.id, .refused(Refusal(.consentDenied, words)), request)
            }
            // A window taller than the display would leave its buttons off
            // screen: the owner could neither allow nor read all of it.
            guard controller.fitsDisplay() else {
                return .refused(Refusal(.failed, "the helper's window does not fit on this display with \(apps.count) apps: ask for fewer at a time"))
            }
            consentController = controller
            cancelPending = { [weak controller] in controller?.cancel() }
            controller.show()
            return .pending
        }
    }

    private func screenshot(_ request: Request) -> Outcome {
        let s = situation()
        if let refusal = gate(s, [.consent, .screen]) { return .refused(refusal) }
        if request.args["max_side"] != nil, request.integer("max_side") == nil {
            return .refused(Refusal(.badRequest, "max_side must be a whole number"))
        }
        guard let consent = s.consent, let display = Platform.display() else {
            return .refused(Refusal(.failed, "the main display cannot be read"))
        }
        switch Capture.screenshot(consent: consent, maxSide: request.integer("max_side"), display: display) {
        case .failure(let refusal):
            return .refused(refusal)
        case .success(let taken):
            // The consent may have ended while the picture was taken.
            guard self.consent() == consent else {
                return .refused(Refusal(.notConsented, "the consent ended while the picture was taken"))
            }
            shot = ShotGeometry(imageWidth: taken.width, imageHeight: taken.height, display: display.bounds)
            return .ok(Reply.screenshot(data: taken.jpeg.base64EncodedString(), width: taken.width, height: taken.height,
                                        sha256: taken.sha256, apps: taken.apps, front: Platform.consentedFront(consent)))
        }
    }

    /// One line of the unified log per op carried out or refused. The ops
    /// that only read where things stand are not logged: the hub asks often.
    private func record(_ request: Request?, code: String, fields: [String: Any]) {
        guard let request, !["hello", "status", "apps"].contains(request.op) else { return }
        var entry = ActionRecord(op: request.op, code: code)
        entry.app = (fields["app"] as? String) ?? request.string("app")
        entry.x = request.number("x")
        entry.y = request.number("y")
        if request.op == "type" {
            // The characters that went out; for a refusal before any did,
            // the length that was asked for.
            entry.length = (fields["typed"] as? Int) ?? typedBeforeRefusal ?? request.string("text")?.unicodeScalars.count
            typedBeforeRefusal = nil
        }
        Log.action(entry)
    }
}
