// The helper's hands: the few functions that post an event, and what they
// need to know first. Mouse events go in at the HID tap; key events go to
// one process and never to the session. `check` uses these same functions.
// Callers hold the Accessibility grant (Server.situation) before any of it.

import AppKit
import ApplicationServices

enum MouseButton: String {
    case left
    case right
    case double
}

enum Input {
    /// A source with a state of its own: the helper's events carry no
    /// modifier the owner happens to hold, and are kept apart from the
    /// hardware's state, which the quiet rule reads.
    private static let source = CGEventSource(stateID: .privateState)
    /// When the helper last posted at the HID tap, and to a process.
    private static var lastTapPost: Double?
    private static var lastPidPost: Double?

    // MARK: The owner wins

    static func state() -> InputState {
        let now = Platform.now()
        let since = [lastTapPost, lastPidPost].compactMap { $0 }.map { now - $0 }
        return InputState(idle: Platform.idle(), sinceOwnPosts: since.filter { $0 < quietSeconds + ownPostSlack },
                          holding: Platform.holding())
    }

    static func quietNow() -> Bool {
        ownerQuiet(state())
    }

    /// Waits up to three seconds for the keyboard and mouse to be quiet.
    static func waitQuiet() -> Refusal? {
        if Platform.pump(upTo: quietWaitSeconds, step: 0.05, until: quietNow) { return nil }
        return Refusal(.ownerActive, "the keyboard or mouse is in use, and the owner goes first")
    }

    // MARK: The mouse

    @discardableResult
    static func move(to point: CGPoint) -> Bool {
        guard let event = CGEvent(mouseEventSource: source, mouseType: .mouseMoved,
                                  mouseCursorPosition: point, mouseButton: .left)
        else { return false }
        event.flags = []
        event.post(tap: .cghidEventTap)
        lastTapPost = Platform.now()
        return true
    }

    static func pointerIs(at point: CGPoint) -> Bool {
        guard let here = CGEvent(source: nil)?.location else { return false }
        return abs(here.x - point.x) <= 1.5 && abs(here.y - point.y) <= 1.5
    }

    /// The pointer goes to `point`. 60 ms later it must still be there, with
    /// the keyboard and mouse quiet: a hand on the mouse moves it away.
    static func arrive(at point: CGPoint) -> Refusal? {
        guard move(to: point) else { return Refusal(.failed, "the pointer could not be moved") }
        Platform.pump(0.06)
        guard quietNow() else {
            return Refusal(.ownerActive, "the keyboard or mouse is in use, and the owner goes first")
        }
        guard pointerIs(at: point) else {
            return Refusal(.ownerActive, "the pointer did not stay where the helper put it: the mouse is in use, and the owner goes first")
        }
        return nil
    }

    /// Down and up at `point`; twice, with click states 1 and 2, for a
    /// double click. Every event is made before the first is posted, so a
    /// button is never left down. The first click can close or move what it
    /// landed on, so `beforeSecond` is asked between the two: false, and
    /// the second click is not made. Answers how many clicks went out, 0
    /// when the events could not be made.
    static func press(at point: CGPoint, button: MouseButton, beforeSecond: () -> Bool = { true }) -> Int {
        let right = button == .right
        let rounds = button == .double ? 2 : 1
        var clicks: [(down: CGEvent, up: CGEvent)] = []
        for round in 1...rounds {
            var pair: [CGEvent] = []
            for down in [true, false] {
                let type: CGEventType = right ? (down ? .rightMouseDown : .rightMouseUp)
                    : (down ? .leftMouseDown : .leftMouseUp)
                guard let event = CGEvent(mouseEventSource: source, mouseType: type,
                                          mouseCursorPosition: point, mouseButton: right ? .right : .left)
                else { return 0 }
                event.setIntegerValueField(.mouseEventClickState, value: Int64(round))
                event.flags = []
                pair.append(event)
            }
            clicks.append((pair[0], pair[1]))
        }
        var made = 0
        for (index, click) in clicks.enumerated() {
            if index > 0 {
                // Long enough for the first click to have done its work,
                // well inside the system's double-click time.
                Platform.pump(0.07)
                guard beforeSecond() else { break }
            }
            click.down.post(tap: .cghidEventTap)
            usleep(30000)
            click.up.post(tap: .cghidEventTap)
            lastTapPost = Platform.now()
            made += 1
        }
        return made
    }

    /// `lines` down (negative: up) at `point`.
    static func scroll(at point: CGPoint, lines: Int) -> Bool {
        guard let event = CGEvent(scrollWheelEvent2Source: source, units: .line, wheelCount: 1,
                                  wheel1: Int32(-lines), wheel2: 0, wheel3: 0)
        else { return false }
        event.location = point
        event.flags = []
        event.post(tap: .cghidEventTap)
        lastTapPost = Platform.now()
        return true
    }

    // MARK: The keyboard, to one process

    /// A few characters as one key press that carries them as text, so the
    /// keyboard layout does not matter.
    static func text(_ text: String, to pid: pid_t) -> Bool {
        let units = Array(text.utf16)
        guard !units.isEmpty,
              let down = CGEvent(keyboardEventSource: source, virtualKey: 0, keyDown: true),
              let up = CGEvent(keyboardEventSource: source, virtualKey: 0, keyDown: false)
        else { return false }
        for event in [down, up] {
            event.flags = []
            event.keyboardSetUnicodeString(stringLength: units.count, unicodeString: units)
            event.postToPid(pid)
        }
        lastPidPost = Platform.now()
        return true
    }

    static func chord(_ chord: KeyChord, to pid: pid_t) -> Bool {
        guard let down = CGEvent(keyboardEventSource: source, virtualKey: chord.keyCode, keyDown: true),
              let up = CGEvent(keyboardEventSource: source, virtualKey: chord.keyCode, keyDown: false)
        else { return false }
        down.flags = chord.flags
        down.postToPid(pid)
        usleep(20000)
        // Made again now, so its time is the time it is posted; the one made
        // before stands in, and a key is never left down.
        let release = CGEvent(keyboardEventSource: source, virtualKey: chord.keyCode, keyDown: false) ?? up
        release.flags = chord.flags
        release.postToPid(pid)
        lastPidPost = Platform.now()
        return true
    }

    // MARK: The app in front

    /// Brings the app to the front and waits up to 1.5 s for it.
    static func bringToFront(_ app: NSRunningApplication, accessibility: Bool) -> Bool {
        let pid = app.processIdentifier
        if Platform.front().pid == pid { return true }
        if accessibility {
            let element = AXUIElementCreateApplication(pid)
            AXUIElementSetMessagingTimeout(element, 1.0)
            _ = AXUIElementSetAttributeValue(element, kAXFrontmostAttribute as CFString, kCFBooleanTrue)
        }
        app.activate()
        return Platform.pump(upTo: 1.5, step: 0.05) { Platform.front().pid == pid }
    }

    /// The titles of the window the app's keys go to: its focused window as
    /// the Accessibility API names it, and its frontmost ordinary window in
    /// the window list. Either one being the console is enough to refuse.
    static func keyWindowTitles(of app: NSRunningApplication, accessibility: Bool) -> [String] {
        let pid = app.processIdentifier
        var titles: [String] = []
        if accessibility {
            let element = AXUIElementCreateApplication(pid)
            AXUIElementSetMessagingTimeout(element, 1.0)
            var window: CFTypeRef?
            if AXUIElementCopyAttributeValue(element, kAXFocusedWindowAttribute as CFString, &window) == .success,
               let window, CFGetTypeID(window) == AXUIElementGetTypeID() {
                var title: CFTypeRef?
                // swiftlint:disable:next force_cast
                if AXUIElementCopyAttributeValue(window as! AXUIElement, kAXTitleAttribute as CFString, &title) == .success,
                   let words = title as? String {
                    titles.append(words)
                }
            }
        }
        if let front = Platform.windows().first(where: { $0.pid == pid && $0.layer == 0 && $0.alpha > 0 }) {
            titles.append(front.title)
        }
        return titles
    }

    static func consoleHasKeys(of app: NSRunningApplication, accessibility: Bool) -> Bool {
        keyWindowTitles(of: app, accessibility: accessibility).contains(where: consoleLike)
    }

    /// Why no key may go to `app` right now, read at this moment: it is no
    /// longer in front, a password field has the keyboard, or its window
    /// shows the console. Asked before every key the helper posts.
    static func keysRefused(to app: NSRunningApplication) -> Refusal? {
        if app.isTerminated { return Refusal(.notRunning, "the app ended") }
        if app.processIdentifier != getpid(), Platform.front().pid != app.processIdentifier {
            return Refusal(.covered, "another app came to the front, so the keys would not go where the owner allowed")
        }
        if Platform.secureInput() { return Refusal(.secureInput, "a password field has the keyboard") }
        if consoleHasKeys(of: app, accessibility: true) {
            return Refusal(.console, "the window that has the keyboard shows the Hive console, which is never typed into")
        }
        return nil
    }
}
