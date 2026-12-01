// The menu-bar item that is there for as long as a consent is: it names the
// apps an agent can see and control, and its Stop ends that at once.

import AppKit

final class StatusMenu: NSObject {
    private var item: NSStatusItem?
    private let stopped: () -> Void

    init(stopped: @escaping () -> Void) {
        self.stopped = stopped
    }

    func show(_ consent: Consent) {
        _ = Platform.ensureApp()
        let item = self.item ?? NSStatusBar.system.statusItem(withLength: NSStatusItem.variableLength)
        self.item = item
        if let button = item.button {
            if let image = NSImage(systemSymbolName: "cursorarrow.rays", accessibilityDescription: Words.windowTitle) {
                image.isTemplate = true
                button.image = image
            } else {
                button.title = "Hive"
            }
            button.toolTip = Words.menuHeading
        }

        item.menu = menu(for: consent)
    }

    /// The menu: what is allowed, and Stop.
    func menu(for consent: Consent) -> NSMenu {
        let menu = NSMenu()
        menu.autoenablesItems = false
        func line(_ words: String) {
            let entry = NSMenuItem(title: words, action: nil, keyEquivalent: "")
            entry.isEnabled = false
            menu.addItem(entry)
        }
        line(Words.menuHeading)
        for id in consent.apps {
            let app = consentApp(id)
            line(app.name != id ? "    \(app.name) (\(id))" : "    \(id)")
        }
        line("\(Words.menuProject): \(displayText(consent.project, limit: 60))")
        let time = DateFormatter()
        time.dateStyle = .none
        time.timeStyle = .short
        line("\(Words.menuUntil) \(time.string(from: consent.until))")
        menu.addItem(.separator())
        let stop = NSMenuItem(title: Words.stop, action: #selector(stopPicked), keyEquivalent: "")
        stop.target = self
        stop.isEnabled = true
        menu.addItem(stop)
        return menu
    }

    /// Run by `render-consent` with nothing on screen: the menu names every
    /// app of the consent, and its last item is a Stop that stops.
    static func menuStops() -> Bool {
        var stopped = 0
        let made = StatusMenu { stopped += 1 }
        let consent = Consent(project: "p", apps: ["org.example.hive-test", "org.example.hive-other"],
                              until: Date(timeIntervalSinceNow: 60))
        let menu = made.menu(for: consent)
        let titles = menu.items.map(\.title)
        guard consent.apps.allSatisfy({ id in titles.contains { $0.contains(id) } }),
              let last = menu.items.last, last.title == Words.stop, last.isEnabled, menu.items.count == 7
        else { return false }
        menu.performActionForItem(at: menu.items.count - 1)
        return stopped == 1 && made.item == nil
    }

    func hide() {
        if let item { NSStatusBar.system.removeStatusItem(item) }
        item = nil
    }

    @objc private func stopPicked() {
        stopped()
    }
}
