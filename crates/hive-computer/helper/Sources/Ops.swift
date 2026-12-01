// The ops that touch the screen: probe, click, scroll, type, key, focus.
// Each one passes the gate of Rules.swift first (self-responsible, desktop
// session, unlocked, consent, grants), then its own checks, and only then
// reaches for Input.

import AppKit

extension Server {
    private var allGrants: Needs { [.consent, .screen, .accessibility] }

    /// The point a request names and what is there, read fresh each time.
    private func look(_ request: Request, expected: String?) -> Result<(point: CGPoint, hit: Hit), Refusal> {
        guard let consent = consent() else {
            return .failure(Refusal(.notConsented, "the consent ended"))
        }
        _ = Platform.ensureApp()
        guard let display = Platform.display(), let work = Platform.workArea(display: display.bounds) else {
            return .failure(Refusal(.failed, "the main display cannot be read"))
        }
        switch mapPoint(x: request.number("x"), y: request.number("y"), shot: shot, display: display.bounds) {
        case .failure(let refusal):
            return .failure(refusal)
        case .success(let point):
            // The list and the window server's own answer, read together.
            let windows = Platform.windows()
            let top = Platform.serverWindow(at: point, display: display.bounds)
            return .success((point, hitTest(point: point, windows: windows, display: display.bounds,
                                            workArea: work, consent: consent, expected: expected,
                                            serverTop: top ?? 0)))
        }
    }

    private func aim(_ request: Request, expected: String?) -> Result<(point: CGPoint, target: Target), Refusal> {
        switch look(request, expected: expected) {
        case .failure(let refusal): return .failure(refusal)
        case .success(let seen):
            switch seen.hit {
            case .allowed(let target): return .success((seen.point, target))
            case .refused(let refusal, _, _): return .failure(refusal)
            }
        }
    }

    /// `app` on click and scroll: the app the caller expects at the point.
    private func expectedApp(_ request: Request) -> Result<String?, Refusal> {
        guard request.args["app"] != nil else { return .success(nil) }
        guard let app = request.string("app"), app.isEmpty || validBundleID(app) else {
            return .failure(Refusal(.badRequest, "app must be a bundle id"))
        }
        return .success(app)
    }

    /// Hit test, quiet, pointer there, 60 ms, quiet and hit test again.
    private func settle(_ request: Request) -> Result<(point: CGPoint, target: Target), Refusal> {
        let expected: String?
        switch expectedApp(request) {
        case .failure(let refusal): return .failure(refusal)
        case .success(let app): expected = app
        }
        let first: (point: CGPoint, target: Target)
        switch aim(request, expected: expected) {
        case .failure(let refusal): return .failure(refusal)
        case .success(let aimed): first = aimed
        }
        if let refusal = Input.waitQuiet() { return .failure(refusal) }
        if let refusal = Input.arrive(at: first.point) { return .failure(refusal) }
        switch aim(request, expected: expected) {
        case .failure(let refusal):
            return .failure(refusal)
        case .success(let second):
            guard second.target.app.lowercased() == first.target.app.lowercased() else {
                return .failure(Refusal(.covered, "what is at that point changed while the pointer moved there"))
            }
            return .success(second)
        }
    }

    // MARK: probe

    func probe(_ request: Request) -> Outcome {
        let s = situation()
        if let refusal = gate(s, [.consent]) { return .refused(refusal) }
        switch look(request, expected: nil) {
        case .failure(let refusal):
            return .refused(refusal)
        case .success(let seen):
            switch seen.hit {
            case .refused(let refusal, let app, let name):
                return .ok(Reply.probe(app: app, name: name, allowed: false, code: refusal.code.rawValue))
            case .allowed(let target):
                // Without the grants a click there would be refused, and the
                // title of the window cannot be read: say so.
                let missing = gate(s, allGrants)
                return .ok(Reply.probe(app: target.app, name: target.name, allowed: missing == nil,
                                       code: missing?.code.rawValue ?? ""))
            }
        }
    }

    // MARK: click

    func click(_ request: Request) -> Outcome {
        if let refusal = gate(situation(), allGrants) { return .refused(refusal) }
        var button = MouseButton.left
        if request.args["button"] != nil {
            guard let named = request.string("button").flatMap(MouseButton.init(rawValue:)) else {
                return .refused(Refusal(.badRequest, "button must be left, right or double"))
            }
            button = named
        }
        switch settle(request) {
        case .failure(let refusal):
            return .refused(refusal)
        case .success(let aimed):
            let expected = aimed.target.app
            // The first click of a double can close or move what it landed
            // on: the second is made only where the same app's window is
            // still at the point, and the owner has not taken over.
            let made = Input.press(at: aimed.point, button: button) { [self] in
                guard Input.quietNow(), case .success(let again) = aim(request, expected: expected) else { return false }
                return again.target.pid == aimed.target.pid
            }
            guard made > 0 else {
                return .refused(Refusal(.failed, "the click could not be made"))
            }
            Platform.pump(0.15)
            let front = consent().map(Platform.consentedFront) ?? ""
            return .ok(Reply.click(app: aimed.target.app, name: aimed.target.name, front: front, clicks: made))
        }
    }

    // MARK: scroll

    func scroll(_ request: Request) -> Outcome {
        if let refusal = gate(situation(), allGrants) { return .refused(refusal) }
        guard let lines = request.integer("dy"), lines != 0, abs(lines) <= maxScrollLines else {
            return .refused(Refusal(.badRequest, "dy must be a whole number of lines, not 0, at most \(maxScrollLines) either way"))
        }
        switch settle(request) {
        case .failure(let refusal):
            return .refused(refusal)
        case .success(let aimed):
            guard Input.scroll(at: aimed.point, lines: lines) else {
                return .refused(Refusal(.failed, "the scroll could not be made"))
            }
            return .ok(Reply.scroll(app: aimed.target.app, name: aimed.target.name))
        }
    }

    // MARK: type, key, focus

    /// The app a request names: in the consent, not never-allowed, running.
    private func namedApp(_ request: Request) -> Result<(id: String, app: NSRunningApplication), Refusal> {
        guard let id = request.string("app"), validBundleID(id) else {
            return .failure(Refusal(.badRequest, "app must be a bundle id"))
        }
        _ = Platform.ensureApp()
        guard let consent = consent(), consent.covers(id), neverAllowed(id) == nil else {
            return .failure(Refusal(.appNotAllowed, "\(id) is not an app the owner allowed"))
        }
        guard let app = Platform.running(id) else {
            return .failure(Refusal(.notRunning, "\(id) is not running"))
        }
        return .success((app.bundleIdentifier ?? id, app))
    }

    /// Quiet, no password field, the app in front, no console, still quiet:
    /// what must hold before a key goes to the app.
    func readyForKeys(_ app: NSRunningApplication) -> Refusal? {
        if let refusal = Input.waitQuiet() { return refusal }
        // Read before the app is brought forward: a password field loses
        // the keyboard when its app leaves the front, and what the owner
        // types next would land in the app the agent can see.
        if Platform.secureInput() {
            return Refusal(.secureInput, "a password field has the keyboard")
        }
        guard Input.bringToFront(app, accessibility: true) else {
            return Refusal(.failed, "the app did not come to the front in 1.5 seconds")
        }
        if let refusal = Input.keysRefused(to: app) { return refusal }
        // Last, so nothing lies between this and the first key.
        guard Input.quietNow() else {
            return Refusal(.ownerActive, "the keyboard or mouse is in use, and the owner goes first")
        }
        return nil
    }

    /// The events of a typed text, to one process. Stops at the owner's
    /// first touch of the keyboard or mouse and answers how many characters
    /// went out; `stop` says why when something else ended it. `check` types
    /// into its own window through this same function.
    func send(_ steps: [TypeStep], to app: NSRunningApplication) -> (typed: Int, stop: Refusal?, measured: String) {
        let pid = app.processIdentifier
        let start = Platform.now()
        let others = Platform.otherInputCount()
        let keysAtStart = Platform.keyDownCount()
        var world = PostWorld.unknown
        var lastPost: Double?
        var typed = 0
        // Key presses the helper made: one for every step.
        var posted = 0
        // Numbers only, for `check` to say why a text stopped.
        var measured = ""
        func touched() -> Bool {
            let now = Platform.now()
            let idle = Platform.idle()
            let since = lastPost.map { now - $0 }
            let moved = Platform.otherInputCount() != others
            let keys = Int(Platform.keyDownCount() &- keysAtStart)
            let verdict = ownerTouched(idle: idle, elapsed: now - start, sinceLastPost: since,
                                       otherMoved: moved, keyDowns: keys, posted: posted, world: world)
            let holding = Platform.holding()
            if verdict.touched || holding {
                measured = String(format: "idle %.3f s, %.3f s into the text, %.3f s after the helper's last key, %d key presses counted for %d made, posts %@, other input %@, held %@",
                                  idle, now - start, since ?? -1, keys, posted, "\(world)", moved ? "yes" : "no", holding ? "yes" : "no")
            }
            world = verdict.world
            return verdict.touched || holding
        }
        for step in steps {
            if touched() || callerGone || Platform.now() - start > typingBudgetSeconds { break }
            // Before every key, read now: the app can have lost the front,
            // a password field can have taken the keyboard, the page can
            // have become the console, the screen can have been locked, and
            // the owner can have pressed Stop in the menu bar.
            if let refusal = Input.keysRefused(to: app) { return (typed, refusal, measured) }
            if Platform.session().locked { return (typed, Refusal(.locked, "the screen is locked"), measured) }
            if app.processIdentifier != getpid(), consent() == nil {
                return (typed, Refusal(.notConsented, "the consent ended"), measured)
            }
            let sent: Bool
            switch step {
            case .text(let words): sent = Input.text(words, to: pid)
            case .lineBreak: sent = Input.chord(KeyChord(keyCode: returnKeyCode), to: pid)
            case .tab: sent = Input.chord(KeyChord(keyCode: tabKeyCode), to: pid)
            }
            guard sent else { return (typed, Refusal(.failed, "a key event could not be made"), measured) }
            lastPost = Platform.now()
            posted += 1
            typed += step.scalars
            switch step {
            case .text:
                Platform.pump(typingGap)
            case .tab:
                Platform.pump(0.12)
            case .lineBreak:
                // A new line may have opened another page or window: time
                // for it to show before the next key is checked.
                Platform.pump(0.3)
                if touched() { return (typed, nil, measured) }
            }
        }
        return (typed, nil, measured)
    }

    func type(_ request: Request) -> Outcome {
        if let refusal = gate(situation(), allGrants) { return .refused(refusal) }
        let steps: [TypeStep]
        switch typePlan(request.string("text")) {
        case .failure(let refusal): return .refused(refusal)
        case .success(let plan): steps = plan
        }
        switch namedApp(request) {
        case .failure(let refusal):
            return .refused(refusal)
        case .success(let named):
            if let refusal = readyForKeys(named.app) { return .refused(refusal) }
            let sent = send(steps, to: named.app)
            if let stop = sent.stop {
                typedBeforeRefusal = sent.typed
                return .refused(Refusal(stop.code, "stopped after \(sent.typed) characters: \(stop.message)"))
            }
            return .ok(Reply.typed(app: named.id, typed: sent.typed))
        }
    }

    func key(_ request: Request) -> Outcome {
        if let refusal = gate(situation(), allGrants) { return .refused(refusal) }
        let chord: KeyChord
        switch parseKey(request.string("key")) {
        case .failure(let refusal): return .refused(refusal)
        case .success(let parsed): chord = parsed
        }
        switch namedApp(request) {
        case .failure(let refusal):
            return .refused(refusal)
        case .success(let named):
            if let refusal = readyForKeys(named.app) { return .refused(refusal) }
            guard Input.chord(chord, to: named.app.processIdentifier) else {
                return .refused(Refusal(.failed, "the key event could not be made"))
            }
            return .ok(Reply.app(named.id))
        }
    }

    func focus(_ request: Request) -> Outcome {
        let s = situation()
        if let refusal = gate(s, [.consent]) { return .refused(refusal) }
        switch namedApp(request) {
        case .failure(let refusal):
            return .refused(refusal)
        case .success(let named):
            // Moving the front app moves where the owner's keys go.
            if let refusal = Input.waitQuiet() { return .refused(refusal) }
            // Not while the owner is in a password field: it would lose the
            // keyboard, and the rest of the password would land elsewhere.
            if Platform.secureInput() {
                return .refused(Refusal(.secureInput, "a password field has the keyboard"))
            }
            guard Input.bringToFront(named.app, accessibility: s.accessibility) else {
                return .refused(Refusal(.failed, "the app did not come to the front in 1.5 seconds"))
            }
            return .ok(Reply.app(named.id))
        }
    }
}
