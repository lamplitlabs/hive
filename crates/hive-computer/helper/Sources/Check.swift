// `check`: the one closed-loop test of the capture and input paths, which
// the owner runs after granting the two permissions. The helper opens a
// small window of its own, takes its picture, clicks its button and types
// into its field, through the same functions the real ops use (Capture,
// Input, Server.send), and says what arrived. It touches no other app.

import AppKit
import ScreenCaptureKit

private final class CheckBlock: NSView {
    override func draw(_ dirtyRect: NSRect) {
        NSColor(srgbRed: CGFloat(checkColour.r) / 255, green: CGFloat(checkColour.g) / 255,
                blue: CGFloat(checkColour.b) / 255, alpha: 1).setFill()
        bounds.fill()
    }
}

final class CheckWindow: NSObject {
    static let size = NSSize(width: 380, height: 236)

    let window: NSWindow
    let root = ConsentBackground()
    let block: NSView = CheckBlock()
    let button: NSButton = ConsentButton(title: Words.checkButton, target: nil, action: nil)
    let field = NSTextField(string: "")
    private(set) var fired = false

    override init() {
        let size = CheckWindow.size
        // The root is flipped: these frames count from its top left.
        root.frame = NSRect(origin: .zero, size: size)
        let words = NSTextField(wrappingLabelWithString: Words.checkWords)
        words.font = .systemFont(ofSize: 12)
        words.isSelectable = false
        words.frame = NSRect(x: 20, y: 14, width: size.width - 40, height: 50)
        block.frame = NSRect(x: 20, y: 76, width: 140, height: 64)
        button.bezelStyle = .rounded
        button.keyEquivalent = ""
        button.frame = NSRect(x: 200, y: 92, width: 150, height: 32)
        field.frame = NSRect(x: 20, y: 184, width: size.width - 40, height: 24)
        field.isEditable = true
        field.isBezeled = true
        for view in [words, block, button, field] { root.addSubview(view) }

        window = NSWindow(contentRect: NSRect(origin: .zero, size: size), styleMask: [.titled],
                          backing: .buffered, defer: true)
        window.title = Words.checkTitle
        window.level = .floating
        window.isReleasedWhenClosed = false
        window.hidesOnDeactivate = false
        window.contentView = root
        super.init()
        button.target = self
        button.action = #selector(pressed)
    }

    @objc private func pressed() {
        fired = true
    }

    /// The block inside the whole window, counted from the window's top
    /// left: where it is in a picture of the window.
    var blockInWindow: CGRect {
        let box = block.convert(block.bounds, to: nil)
        return CGRect(x: box.minX, y: window.frame.height - box.maxY, width: box.width, height: box.height)
    }

    /// The middle of the button on the display, origin top left.
    var buttonPoint: CGPoint? {
        guard let primary = NSScreen.screens.first else { return nil }
        let inWindow = button.convert(NSPoint(x: button.bounds.midX, y: button.bounds.midY), to: nil)
        let onScreen = window.convertPoint(toScreen: inWindow)
        return CGPoint(x: onScreen.x, y: primary.frame.maxY - onScreen.y)
    }

    /// What the field holds, also while it is being edited.
    var text: String {
        if let editor = window.fieldEditor(false, for: field), window.firstResponder === editor {
            return editor.string
        }
        return field.stringValue
    }

    var number: UInt32 { UInt32(max(0, window.windowNumber)) }
}

extension Server {
    func check(_ request: Request) -> Outcome {
        if let refusal = gate(situation(), [.screen, .accessibility]) { return .refused(refusal) }
        guard !callerGone else { return .refused(Refusal(.failed, "the caller closed its input before the check began")) }
        if let refusal = Input.waitQuiet() { return .refused(refusal) }
        let app = Platform.ensureApp()
        let before = NSWorkspace.shared.frontmostApplication
        let made = CheckWindow()
        if let screen = NSScreen.screens.first {
            let visible = screen.visibleFrame
            made.window.setFrameOrigin(NSPoint(x: (visible.midX - made.window.frame.width / 2).rounded(),
                                               y: (visible.midY - made.window.frame.height / 2).rounded()))
        }
        made.window.orderFrontRegardless()
        made.root.displayIfNeeded()
        Platform.pump(0.4)

        var failures: [String] = []
        let captured = checkCapture(made)
        if let words = captured { failures.append("Capture: \(words).") }
        let clicked = checkClick(made)
        if let words = clicked { failures.append("Click: \(words).") }

        // The keyboard goes to the helper's own window, whatever the click did.
        app.activate(ignoringOtherApps: true)
        made.window.makeKeyAndOrderFront(nil)
        made.window.makeFirstResponder(made.field)
        Platform.pump(0.2)
        var typed: String?
        var chorded: String?
        if let refusal = readyForKeys(.current) {
            typed = refusal.message
            chorded = refusal.message
        } else {
            typed = checkType(made)
            if let typed {
                chorded = "not tried, because the text did not arrive (\(typed))"
            } else {
                chorded = checkChordArrives(made)
            }
        }
        if let words = typed { failures.append("Type: \(words).") }
        if let words = chorded { failures.append("Key: \(words).") }

        made.window.orderOut(nil)
        // The keyboard goes back to the app the owner was in.
        if let before, !before.isTerminated, before.processIdentifier != getpid() { before.activate() }
        Platform.pump(0.1)
        return .ok(Reply.check(capture: captured == nil, click: clicked == nil, type: typed == nil,
                               key: chorded == nil, detail: failures.joined(separator: " ")))
    }

    /// nil when a picture of the check window alone shows its block.
    private func checkCapture(_ made: CheckWindow) -> String? {
        let content: SCShareableContent
        switch Capture.content() {
        case .success(let listed): content = listed
        case .failure(let refusal): return refusal.message
        }
        guard let own = content.windows.first(where: { $0.windowID == made.number }) else {
            return "the check window is not among the windows macOS lists"
        }
        let frame = made.window.frame
        let scale = made.window.backingScaleFactor
        let filter = SCContentFilter(desktopIndependentWindow: own)
        switch Capture.image(filter, width: Int(frame.width * scale), height: Int(frame.height * scale)) {
        case .failure(let refusal):
            return refusal.message
        case .success(let image):
            guard let bitmap = Capture.bitmap(image) else { return "the picture could not be read" }
            if blockSeen(bitmap, block: made.blockInWindow, window: frame.size) { return nil }
            return "the picture of the check window (\(bitmap.width)x\(bitmap.height)) does not show its coloured block where it is"
        }
    }

    /// The check window is what a click at `point` lands on: by the window
    /// list, and by the window server's own answer, as `click` asks both.
    private func checkWindowOnTop(_ made: CheckWindow, at point: CGPoint) -> Bool {
        guard let top = topWindow(at: point, windows: Platform.windows(), displays: Platform.displays()) else { return false }
        guard top.pid == getpid(), top.id == made.number, let display = Platform.display() else { return false }
        return Platform.serverWindow(at: point, display: display.bounds) == made.number
    }

    /// nil when a click at the button, made as `click` makes one, fired it.
    private func checkClick(_ made: CheckWindow) -> String? {
        guard let point = made.buttonPoint else { return "the screen cannot be read" }
        guard checkWindowOnTop(made, at: point) else { return "another window lies over the check window" }
        if let refusal = Input.waitQuiet() { return refusal.message }
        if let refusal = Input.arrive(at: point) { return refusal.message }
        guard checkWindowOnTop(made, at: point) else { return "another window came over the check window" }
        guard Input.press(at: point, button: .left) > 0 else { return "the click could not be made" }
        if Platform.pump(upTo: 1.5, until: { made.fired }) { return nil }
        return "the click was posted and the button did not fire"
    }

    /// nil when a text sent as `type` sends one arrived in the field.
    private func checkType(_ made: CheckWindow) -> String? {
        guard case .success(let steps) = typePlan(checkText) else { return "the text could not be planned" }
        let sent = send(steps, to: .current)
        if let stop = sent.stop { return stop.message }
        if sent.typed < checkText.unicodeScalars.count {
            return "the text stopped after \(sent.typed) of \(checkText.unicodeScalars.count) characters, as it does when the keyboard or mouse is used (\(sent.measured.isEmpty ? "nothing measured" : sent.measured)); if they were left alone, the helper mistook its own keys for yours"
        }
        if Platform.pump(upTo: 1.5, until: { made.text == checkText }) { return nil }
        return "\(sent.typed) characters were posted and \(made.text.count) arrived in the field"
    }

    /// nil when a chord sent as `key` sends one did its work in the field.
    private func checkChordArrives(_ made: CheckWindow) -> String? {
        guard case .success(let chord) = parseKey(checkChord) else { return "the chord could not be parsed" }
        guard Input.quietNow() else { return "the keyboard or mouse was in use" }
        guard Input.chord(chord, to: getpid()) else { return "the key event could not be made" }
        if Platform.pump(upTo: 1.5, until: { made.text == checkTextAfterChord }) { return nil }
        return "\(checkChord) was posted and the field did not change as it should"
    }
}
