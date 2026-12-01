// What the helper reads from macOS, and the one main loop. Nothing here
// prompts: the grants are read with the preflight calls only, and AppKit is
// not touched before a desktop session is known to be there.

import AppKit
import ApplicationServices
import Carbon

enum Platform {
    // MARK: The session

    /// `gui`: this process is in the desktop session that owns the screen.
    /// False for an ssh login, a CI machine, a session switched away.
    static func session() -> (gui: Bool, locked: Bool) {
        guard let fields = CGSessionCopyCurrentDictionary() as? [String: Any] else { return (false, false) }
        let console = (fields["kCGSSessionOnConsoleKey"] as? Bool) ?? false
        let locked = (fields["CGSSessionScreenIsLocked"] as? Bool) ?? false
        return (console, locked)
    }

    // MARK: The grants (never a prompt)

    static func screenGranted() -> Bool { CGPreflightScreenCaptureAccess() }
    static func accessibilityGranted() -> Bool { AXIsProcessTrusted() }
    static func postingAllowed() -> Bool { CGPreflightPostEventAccess() }
    static func secureInput() -> Bool { IsSecureEventInputEnabled() }

    // MARK: Time and input

    /// Seconds since boot, the clock of NSEvent.timestamp.
    static func now() -> Double { ProcessInfo.processInfo.systemUptime }

    /// Seconds since the last keyboard or mouse event the system counted.
    static func idle() -> Double {
        guard let any = CGEventType(rawValue: UInt32.max) else { return 0 }
        return CGEventSource.secondsSinceLastEventType(.hidSystemState, eventType: any)
    }

    /// A mouse button or a modifier key is down.
    static func holding() -> Bool {
        for button in [CGMouseButton.left, .right, .center]
        where CGEventSource.buttonState(.hidSystemState, button: button) {
            return true
        }
        let held = CGEventSource.flagsState(.hidSystemState)
        return !held.intersection([.maskShift, .maskControl, .maskAlternate, .maskCommand]).isEmpty
    }

    /// How many events the system counted of the kinds a typed text never
    /// posts: the mouse, the scroll wheel, the modifier keys.
    static func otherInputCount() -> UInt64 {
        let kinds: [CGEventType] = [
            .mouseMoved, .leftMouseDown, .leftMouseUp, .rightMouseDown, .rightMouseUp, .otherMouseDown,
            .otherMouseUp, .leftMouseDragged, .rightMouseDragged, .otherMouseDragged, .scrollWheel, .flagsChanged,
        ]
        return kinds.reduce(UInt64(0)) { $0 &+ UInt64(CGEventSource.counterForEventType(.hidSystemState, eventType: $1)) }
    }

    /// How many key presses the system counted.
    static func keyDownCount() -> UInt32 {
        CGEventSource.counterForEventType(.hidSystemState, eventType: .keyDown)
    }

    // MARK: The display

    /// The main display in global points (origin top left), and its size.
    static func display() -> (bounds: CGRect, info: DisplayInfo)? {
        let id = CGMainDisplayID()
        let bounds = CGDisplayBounds(id)
        guard bounds.width >= 1, bounds.height >= 1 else { return nil }
        var scale = 1.0
        if let mode = CGDisplayCopyDisplayMode(id), mode.width > 0 {
            scale = Double(mode.pixelWidth) / Double(mode.width)
        }
        return (bounds, DisplayInfo(width: Int(bounds.width), height: Int(bounds.height), scale: scale))
    }

    static func displays() -> [CGRect] {
        var count: UInt32 = 0
        var ids = [CGDirectDisplayID](repeating: 0, count: 16)
        guard CGGetActiveDisplayList(16, &ids, &count) == .success else { return [] }
        return ids.prefix(Int(count)).map { CGDisplayBounds($0) }
    }

    /// The main screen without its menu bar and Dock, in the same top-left
    /// coordinates. nil when AppKit and CoreGraphics do not agree on the
    /// display, and then nothing is clicked.
    static func workArea(display: CGRect) -> CGRect? {
        guard let screen = NSScreen.screens.first else { return nil }
        let frame = screen.frame
        guard abs(frame.width - display.width) < 1, abs(frame.height - display.height) < 1 else { return nil }
        let visible = screen.visibleFrame
        return CGRect(x: display.minX + (visible.minX - frame.minX), y: display.minY + (frame.maxY - visible.maxY),
                      width: visible.width, height: visible.height)
    }

    // MARK: Windows and apps

    /// Every window on screen, front to back. Titles are there only with
    /// Screen Recording.
    static func windows() -> [WindowInfo] {
        let options: CGWindowListOption = [.optionOnScreenOnly, .excludeDesktopElements]
        guard let list = CGWindowListCopyWindowInfo(options, kCGNullWindowID) as? [[String: Any]] else { return [] }
        var owners: [Int32: (id: String, name: String, path: String)] = [:]
        var out: [WindowInfo] = []
        for entry in list {
            guard let pid = (entry[kCGWindowOwnerPID as String] as? NSNumber)?.int32Value,
                  let box = entry[kCGWindowBounds as String] as? NSDictionary,
                  let bounds = CGRect(dictionaryRepresentation: box as CFDictionary)
            else { continue }
            if owners[pid] == nil {
                let app = NSRunningApplication(processIdentifier: pid)
                let name = app?.localizedName ?? (entry[kCGWindowOwnerName as String] as? String) ?? ""
                owners[pid] = (app?.bundleIdentifier ?? "", name, pathOfProcess(pid))
            }
            let owner = owners[pid] ?? ("", "", "")
            out.append(WindowInfo(
                pid: pid, bundleID: owner.id, appName: owner.name, ownerPath: owner.path,
                layer: (entry[kCGWindowLayer as String] as? NSNumber)?.intValue ?? 0,
                bounds: bounds,
                alpha: (entry[kCGWindowAlpha as String] as? NSNumber)?.doubleValue ?? 1,
                title: (entry[kCGWindowName as String] as? String) ?? "",
                id: (entry[kCGWindowNumber as String] as? NSNumber)?.uint32Value ?? 0))
        }
        return out
    }

    /// The number of the window the window server names at `point` (in the
    /// display's top-left coordinates, as the window list uses), nil when it
    /// names none. The main display's bottom-left corner is AppKit's origin.
    static func serverWindow(at point: CGPoint, display: CGRect) -> UInt32? {
        let below = NSPoint(x: point.x, y: display.maxY - point.y)
        let number = NSWindow.windowNumber(at: below, belowWindowWithWindowNumber: 0)
        return number > 0 ? UInt32(number) : nil
    }

    /// The running apps with a Dock presence, sorted by name.
    static func regularApps() -> [AppInfo] {
        var out: [AppInfo] = []
        for app in NSWorkspace.shared.runningApplications where app.activationPolicy == .regular && !app.isTerminated {
            guard let id = app.bundleIdentifier, !id.isEmpty else { continue }
            let name = displayText(app.localizedName ?? id, limit: 80)
            out.append(AppInfo(id: id, name: name.isEmpty ? id : name))
        }
        return out.sorted { a, b in
            let order = a.name.localizedCaseInsensitiveCompare(b.name)
            return order == .orderedSame ? a.id < b.id : order == .orderedAscending
        }
    }

    /// The running app with this bundle id, the active one first.
    static func running(_ bundleID: String) -> NSRunningApplication? {
        let id = bundleID.lowercased()
        let found = NSWorkspace.shared.runningApplications.filter {
            !$0.isTerminated && ($0.bundleIdentifier ?? "").lowercased() == id
        }
        return found.first(where: { $0.isActive }) ?? found.first
    }

    static func front() -> (pid: Int32, bundleID: String) {
        guard let app = NSWorkspace.shared.frontmostApplication else { return (0, "") }
        return (app.processIdentifier, app.bundleIdentifier ?? "")
    }

    /// The frontmost app's bundle id when the consent covers it, else "".
    static func consentedFront(_ consent: Consent) -> String {
        let id = front().bundleID
        return consent.covers(id) ? id : ""
    }

    // MARK: Who we are

    static func version() -> String {
        (Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String) ?? ""
    }

    static func macos() -> String {
        let v = ProcessInfo.processInfo.operatingSystemVersion
        return "\(v.majorVersion).\(v.minorVersion).\(v.patchVersion)"
    }

    // MARK: The main loop

    /// The NSApplication, made when a window or the menu-bar item is first
    /// needed. Until then the helper has no connection to AppKit's events.
    private(set) static var app: NSApplication?

    static func ensureApp() -> NSApplication {
        if let app { return app }
        let made = NSApplication.shared
        made.setActivationPolicy(.accessory)
        made.finishLaunching()
        app = made
        // The plain run loop turn that called us ends, and the next turn
        // takes AppKit's events too.
        CFRunLoopStop(CFRunLoopGetMain())
        return made
    }

    /// One turn of the main loop: timers, the main queue, and one event of
    /// AppKit when there is an application.
    static func turn(until deadline: Date) {
        autoreleasepool {
            if let app {
                if let event = app.nextEvent(matching: .any, until: deadline, inMode: .default, dequeue: true) {
                    app.sendEvent(event)
                    app.updateWindows()
                }
            } else {
                let seconds = max(0, deadline.timeIntervalSinceNow)
                if CFRunLoopRunInMode(.defaultMode, min(seconds, 3600), true) == .finished {
                    usleep(useconds_t(min(seconds, 0.02) * 1_000_000))
                }
            }
        }
    }

    /// Waits on the main thread while the main loop keeps turning, so the
    /// menu-bar Stop and the end of input are still heard.
    static func pump(_ seconds: Double) {
        let deadline = Date(timeIntervalSinceNow: seconds)
        repeat { turn(until: deadline) } while deadline.timeIntervalSinceNow > 0
    }

    /// Pumps until `done` answers true; false when `seconds` passed first.
    static func pump(upTo seconds: Double, step: Double = 0.01, until done: () -> Bool) -> Bool {
        let deadline = Date(timeIntervalSinceNow: seconds)
        while !done() {
            if deadline.timeIntervalSinceNow <= 0 { return false }
            turn(until: min(deadline, Date(timeIntervalSinceNow: step)))
        }
        return true
    }
}
