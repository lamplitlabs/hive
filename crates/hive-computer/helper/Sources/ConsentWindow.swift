// The helper's own window: the one place the owner says which apps an agent
// may see and control. It comes to the front without taking the keyboard,
// its buttons have no key equivalents, and they act only on a click of the
// mouse or trackpad itself (Rules.swift, buttonVerdict).

import AppKit

struct ConsentApp {
    let id: String
    let name: String
    let installed: Bool
    let icon: NSImage?
    /// Said under the name instead of the bundle id.
    var note: String?
}

struct ConsentModel {
    let project: String
    let session: String
    let apps: [ConsentApp]
    let parent: String
}

/// The app as the owner knows it: its name and icon, or its id alone and
/// "not installed".
func consentApp(_ bundleID: String) -> ConsentApp {
    let running = Platform.running(bundleID)
    // A name is only a claim of the bundle that carries the id. When more
    // than one app on this Mac carries it, a made-up one could lend its
    // harmless name to the real one, so no name is shown at all.
    var places = Set(NSWorkspace.shared.urlsForApplications(withBundleIdentifier: bundleID)
        .map { $0.resolvingSymlinksInPath().path })
    if let url = running?.bundleURL { places.insert(url.resolvingSymlinksInPath().path) }
    if places.count > 1 {
        return ConsentApp(id: bundleID, name: bundleID, installed: true, icon: nil, note: Words.severalApps)
    }
    guard let url = running?.bundleURL ?? NSWorkspace.shared.urlForApplication(withBundleIdentifier: bundleID) else {
        return ConsentApp(id: bundleID, name: bundleID, installed: false, icon: nil, note: Words.notInstalled)
    }
    var name = running?.localizedName ?? FileManager.default.displayName(atPath: url.path)
    if name.lowercased().hasSuffix(".app") { name = String(name.dropLast(4)) }
    name = displayText(name, limit: 60)
    return ConsentApp(id: bundleID, name: name.isEmpty ? bundleID : name, installed: true,
                      icon: NSWorkspace.shared.icon(forFile: url.path))
}

func consentModel(project: String, session: String?, apps: [String]) -> ConsentModel {
    let title = displayText(session ?? "", limit: 120)
    let parent = displayText(pathOfProcess(getppid()), limit: 300)
    return ConsentModel(project: displayText(project, limit: 100), session: title.isEmpty ? Words.noTitle : title,
                        apps: apps.map(consentApp), parent: parent.isEmpty ? Words.unknownProgram : parent)
}

/// A panel that never takes the keyboard from what the owner is doing.
final class ConsentPanel: NSPanel {
    override var canBecomeKey: Bool { false }
    override var canBecomeMain: Bool { false }
}

/// A button that takes the first click on a window that is not key.
final class ConsentButton: NSButton {
    override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }
    override var acceptsFirstResponder: Bool { false }
}

final class ConsentBackground: NSView {
    override var isFlipped: Bool { true }
    override func draw(_ dirtyRect: NSRect) {
        NSColor.windowBackgroundColor.setFill()
        bounds.fill()
    }
}

/// The panel and what is in it, built the same way for the screen and for
/// `render-consent`.
final class ConsentWindow {
    static let width: CGFloat = 540
    static let inset: CGFloat = 24

    let panel: ConsentPanel
    let root = ConsentBackground()
    let deny = ConsentButton(title: Words.deny, target: nil, action: nil)
    let allow = ConsentButton(title: Words.allow, target: nil, action: nil)
    private let notice: NSTextField

    init(model: ConsentModel, appearance: NSAppearance?) {
        let inner = ConsentWindow.width - 2 * ConsentWindow.inset
        func label(_ text: String, size: CGFloat, weight: NSFont.Weight = .regular,
                   color: NSColor = .labelColor, width: CGFloat = inner) -> NSTextField {
            let field = NSTextField(wrappingLabelWithString: text)
            field.font = .systemFont(ofSize: size, weight: weight)
            field.textColor = color
            field.isSelectable = false
            field.preferredMaxLayoutWidth = width
            field.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
            return field
        }

        /// Words the window did not write itself (a name the caller gave,
        /// an app's name or id, a path): one line, cut where it ends, so
        /// they cannot push the window's own words about or make it tall.
        func named(_ text: String, size: CGFloat, weight: NSFont.Weight = .regular,
                   color: NSColor = .labelColor, width: CGFloat = inner,
                   cut: NSLineBreakMode = .byTruncatingTail) -> NSTextField {
            let field = NSTextField(labelWithString: text)
            field.font = .systemFont(ofSize: size, weight: weight)
            field.textColor = color
            field.isSelectable = false
            field.lineBreakMode = cut
            field.maximumNumberOfLines = 1
            field.usesSingleLineMode = true
            field.cell?.truncatesLastVisibleLine = true
            field.translatesAutoresizingMaskIntoConstraints = false
            field.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
            field.widthAnchor.constraint(lessThanOrEqualToConstant: width).isActive = true
            return field
        }

        let stack = NSStackView()
        stack.orientation = .vertical
        stack.alignment = .leading
        stack.spacing = 3
        stack.translatesAutoresizingMaskIntoConstraints = false
        func add(_ view: NSView, gap: CGFloat = 3) {
            stack.addArrangedSubview(view)
            stack.setCustomSpacing(gap, after: view)
        }

        add(label(Words.heading, size: 16, weight: .semibold), gap: 16)
        add(label(Words.project, size: 11, color: .secondaryLabelColor))
        add(named(model.project, size: 13, weight: .medium, cut: .byTruncatingMiddle), gap: 10)
        add(label(Words.session, size: 11, color: .secondaryLabelColor))
        add(named(model.session, size: 13, weight: .medium), gap: 16)

        for (index, app) in model.apps.enumerated() {
            let icon = NSImageView()
            icon.image = app.icon ?? NSImage(systemSymbolName: "questionmark.app.dashed", accessibilityDescription: nil)
            icon.imageScaling = .scaleProportionallyUpOrDown
            icon.translatesAutoresizingMaskIntoConstraints = false
            icon.widthAnchor.constraint(equalToConstant: 32).isActive = true
            icon.heightAnchor.constraint(equalToConstant: 32).isActive = true
            let words = NSStackView()
            words.orientation = .vertical
            words.alignment = .leading
            words.spacing = 1
            words.addArrangedSubview(named(app.name, size: 13, weight: .semibold, width: inner - 44,
                                           cut: .byTruncatingMiddle))
            words.addArrangedSubview(named(app.note ?? app.id, size: 11, color: .secondaryLabelColor,
                                           width: inner - 44, cut: .byTruncatingMiddle))
            let row = NSStackView(views: [icon, words])
            row.orientation = .horizontal
            row.alignment = .centerY
            row.spacing = 12
            add(row, gap: index == model.apps.count - 1 ? 16 : 8)
        }

        add(label(Words.sees, size: 13), gap: 8)
        add(label(Words.lasts, size: 13), gap: 16)
        add(label(Words.startedBy, size: 11, color: .secondaryLabelColor))
        add(named(model.parent, size: 11, color: .secondaryLabelColor, cut: .byTruncatingMiddle), gap: 12)

        notice = label(" ", size: 11, color: .systemRed)
        notice.translatesAutoresizingMaskIntoConstraints = false
        notice.heightAnchor.constraint(greaterThanOrEqualToConstant: 30).isActive = true
        add(notice, gap: 8)

        for button in [deny, allow] {
            button.bezelStyle = .rounded
            button.keyEquivalent = ""
            button.refusesFirstResponder = true
        }
        let spacer = NSView()
        spacer.setContentHuggingPriority(.defaultLow, for: .horizontal)
        let buttons = NSStackView(views: [spacer, deny, allow])
        buttons.orientation = .horizontal
        buttons.spacing = 12
        buttons.translatesAutoresizingMaskIntoConstraints = false
        add(buttons)
        buttons.widthAnchor.constraint(equalToConstant: inner).isActive = true

        root.addSubview(stack)
        let inset = ConsentWindow.inset
        NSLayoutConstraint.activate([
            root.widthAnchor.constraint(equalToConstant: ConsentWindow.width),
            stack.leadingAnchor.constraint(equalTo: root.leadingAnchor, constant: inset),
            stack.trailingAnchor.constraint(lessThanOrEqualTo: root.trailingAnchor, constant: -inset),
            stack.topAnchor.constraint(equalTo: root.topAnchor, constant: 20),
            stack.bottomAnchor.constraint(equalTo: root.bottomAnchor, constant: -20),
        ])
        root.appearance = appearance
        root.layoutSubtreeIfNeeded()
        let size = NSSize(width: ConsentWindow.width, height: ceil(root.fittingSize.height))
        root.frame = NSRect(origin: .zero, size: size)

        panel = ConsentPanel(contentRect: NSRect(origin: .zero, size: size),
                             styleMask: [.titled, .closable, .nonactivatingPanel], backing: .buffered, defer: true)
        panel.title = Words.windowTitle
        panel.appearance = appearance
        panel.level = .floating
        panel.isFloatingPanel = true
        panel.hidesOnDeactivate = false
        panel.becomesKeyOnlyIfNeeded = true
        panel.isReleasedWhenClosed = false
        // It comes and goes at once: what the owner answers is all there.
        panel.animationBehavior = .none
        panel.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary]
        panel.contentView = root
        panel.setContentSize(size)
        root.layoutSubtreeIfNeeded()
    }

    func say(_ words: String) {
        notice.stringValue = words.isEmpty ? " " : words
    }

    var said: String { notice.stringValue }

    /// The content view as a PNG, drawn without the window ever being on
    /// screen.
    func png() -> Data? {
        root.layoutSubtreeIfNeeded()
        guard let image = root.bitmapImageRepForCachingDisplay(in: root.bounds) else { return nil }
        root.cacheDisplay(in: root.bounds, to: image)
        return image.representation(using: .png, properties: [:])
    }
}

/// One showing of the window: from the moment it comes up to the owner's
/// answer, the timeout, or the caller going away.
final class ConsentController: NSObject, NSWindowDelegate {
    private let window: ConsentWindow
    private let timeout: Double
    private var answer: ((OwnerAnswer) -> Void)?
    private var timers: [Timer] = []
    private var shownAt = 0.0
    /// Since when the window has been in plain sight; nil while a window of
    /// another program lies over it.
    private var clearSince: Double?

    init(model: ConsentModel, timeout: Double, answer: @escaping (OwnerAnswer) -> Void) {
        window = ConsentWindow(model: model, appearance: nil)
        self.timeout = timeout
        self.answer = answer
    }

    /// The whole window, title bar and buttons, fits the part of the main
    /// display that is free of the menu bar and the Dock.
    func fitsDisplay() -> Bool {
        guard let screen = NSScreen.screens.first else { return false }
        return consentFits(window: window.panel.frame.size, visible: screen.visibleFrame.size)
    }

    var height: CGFloat { window.panel.frame.height }

    func show() {
        let panel = window.panel
        if let screen = NSScreen.screens.first {
            let visible = screen.visibleFrame
            panel.setFrameOrigin(NSPoint(x: (visible.midX - panel.frame.width / 2).rounded(),
                                         y: (visible.midY - panel.frame.height / 2).rounded()))
        }
        begin()
        // In front of everything, and the keyboard stays where it was.
        panel.orderFrontRegardless()
        Log.owner("consent-window shown timeout=\(Int(timeout))")
        watch()
    }

    /// Everything of a showing but the window coming up: the buttons, the
    /// watch on what lies over the window, the timeout.
    func begin() {
        wire()
        window.allow.isEnabled = false
        shownAt = Platform.now()
        let watcher = Timer(timeInterval: 0.15, repeats: true) { [weak self] _ in self?.watch() }
        let end = Timer(timeInterval: timeout, repeats: false) { [weak self] _ in self?.finish(.timeout) }
        for timer in [watcher, end] { RunLoop.main.add(timer, forMode: .common) }
        timers = [watcher, end]
    }

    private func wire() {
        window.panel.delegate = self
        window.deny.target = self
        window.deny.action = #selector(denyPressed(_:))
        window.allow.target = self
        window.allow.action = #selector(allowPressed(_:))
    }

    /// A press that no mouse made (a program calling the button, an
    /// Accessibility press) must do nothing: neither allow nor deny. Run by
    /// `render-consent` on a window that is never on screen.
    static func programmaticPressIgnored() -> Bool {
        _ = Platform.ensureApp()
        var answers: [OwnerAnswer] = []
        let model = ConsentModel(project: "p", session: "s", apps: [], parent: "/")
        let controller = ConsentController(model: model, timeout: 5) { answers.append($0) }
        controller.wire()
        controller.clearSince = Platform.now() - 10
        controller.window.allow.isEnabled = true
        controller.window.allow.performClick(nil)
        let allowIgnored = controller.window.said == Words.notHardware
        controller.window.say("")
        controller.window.deny.performClick(nil)
        let denyIgnored = controller.window.said == Words.notHardware
        controller.window.panel.delegate = nil
        return allowIgnored && denyIgnored && answers.isEmpty
    }

    /// The caller went away, or sent `stop`.
    func cancel() {
        finish(.cancelled)
    }

    func windowShouldClose(_ sender: NSWindow) -> Bool {
        finish(.closed)
        return false
    }

    /// Allow is off while another program's window lies over this one, and
    /// for a second after the window is in plain sight.
    private func watch() {
        let now = Platform.now()
        let covered = consentCovered(windows: Platform.windows(), panel: UInt32(max(0, window.panel.windowNumber)),
                                     ownPid: getpid(), displays: Platform.displays())
        if covered {
            // shownAt is 0 for a window that never came up (the offscreen test).
            if clearSince != nil, shownAt > 0 { Log.owner("consent-window covered") }
            clearSince = nil
            if now - shownAt > 0.5 { window.say(Words.covered) }
        } else {
            if clearSince == nil {
                clearSince = now
                Log.owner("consent-window in-plain-sight")
            }
            if window.said == Words.covered { window.say("") }
        }
        window.allow.isEnabled = clearFor(now) >= consentArmSeconds
    }

    private func clearFor(_ now: Double) -> Double {
        clearSince.map { now - $0 } ?? 0
    }

    @objc private func denyPressed(_ sender: NSButton) {
        pressed(sender, allow: false)
    }

    @objc private func allowPressed(_ sender: NSButton) {
        pressed(sender, allow: true)
    }

    private func pressed(_ button: NSButton, allow: Bool) {
        if allow { watch() }
        switch buttonVerdict(press(on: button), allow: allow) {
        case .act:
            finish(allow ? .allow : .deny)
        case .notHardware:
            window.say(Words.notHardware)
        case .notClear:
            window.say(clearSince == nil ? Words.covered : Words.notClear)
        }
    }

    /// The event that fired the button's action, as the rule sees it.
    private func press(on button: NSButton) -> Press {
        let now = Platform.now()
        guard let event = NSApp.currentEvent else {
            return Press(kind: .none, sourcePid: nil, inside: false, age: 0, clearFor: 0)
        }
        guard event.type == .leftMouseUp else {
            return Press(kind: .other, sourcePid: nil, inside: false, age: now - event.timestamp, clearFor: 0)
        }
        let inside = event.window === window.panel
            && button.bounds.contains(button.convert(event.locationInWindow, from: nil))
        return Press(kind: .leftMouseUp,
                     sourcePid: event.cgEvent?.getIntegerValueField(.eventSourceUnixProcessID),
                     inside: inside, age: now - event.timestamp, clearFor: clearFor(now))
    }

    private func finish(_ value: OwnerAnswer) {
        guard let answer else { return }
        self.answer = nil
        timers.forEach { $0.invalidate() }
        timers = []
        window.panel.delegate = nil
        window.panel.orderOut(nil)
        Log.owner("consent-window answer=\(value)")
        // The answer lets go of this controller; it lives until it returns.
        withExtendedLifetime(self) { answer(value) }
    }
}

/// `render-consent`: the window for a fixed example, as a PNG. Nothing is
/// put on screen and no file is written.
func renderConsentPNG(dark: Bool) -> Data? {
    _ = Platform.ensureApp()
    let model = ConsentModel(project: "amistio-template", session: "Try the sign-up page",
                             apps: [consentApp("com.apple.Safari"), consentApp("com.apple.Notes")],
                             parent: "/Users/me/.hive/bin/hive")
    return ConsentWindow(model: model, appearance: NSAppearance(named: dark ? .darkAqua : .aqua)).png()
}
