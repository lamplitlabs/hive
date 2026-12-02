// `selftest`: the rules as pure logic, with no screen and no permission.
// One line per test, then `ok N tests` or the failures; exit 0 or 1.

import CoreGraphics
import Foundation

private var selftestCount = 0
private var selftestFailures: [String] = []

private func test(_ name: String, _ passed: Bool) {
    selftestCount += 1
    if passed {
        print("ok   \(name)")
    } else {
        selftestFailures.append(name)
        print("FAIL \(name)")
    }
}

private func code<T>(_ result: Result<T, Refusal>) -> String {
    switch result {
    case .success: return "ok"
    case .failure(let refusal): return refusal.code.rawValue
    }
}

private func hitCode(_ hit: Hit) -> String {
    switch hit {
    case .allowed(let target): return "ok:\(target.app)"
    case .refused(let refusal, let app, _): return "\(refusal.code.rawValue):\(app)"
    }
}

private func askCode(_ ask: ConsentAsk) -> String {
    switch ask {
    case .refused(let refusal): return refusal.code.rawValue
    case .held: return "held"
    case .ask(_, let apps): return "ask:" + apps.joined(separator: ",")
    }
}

private func fields(_ line: String) -> [String: Any] {
    guard let data = line.data(using: .utf8),
          let object = try? JSONSerialization.jsonObject(with: data) as? [String: Any]
    else { return [:] }
    return object
}

private func keys(_ line: String) -> String {
    fields(line).keys.sorted().joined(separator: ",")
}

private func chord(_ text: String) -> KeyChord? {
    if case .success(let chord) = parseKey(text) { return chord }
    return nil
}

private let safari = "com.apple.Safari"
private let notes = "com.apple.Notes"
private let screen = CGRect(x: 0, y: 0, width: 1728, height: 1117)
private let work = CGRect(x: 0, y: 33, width: 1728, height: 1000)
private let dockPath = "/System/Library/CoreServices/Dock.app/Contents/MacOS/Dock"

private func window(_ pid: Int32, _ id: String, _ name: String, _ bounds: CGRect, title: String = "",
                    alpha: Double = 1, layer: Int = 0, path: String = "/Applications/App.app/Contents/MacOS/App",
                    number: UInt32 = 0) -> WindowInfo {
    WindowInfo(pid: pid, bundleID: id, appName: name, ownerPath: path, layer: layer, bounds: bounds,
               alpha: alpha, title: title, id: number)
}

func runSelftest() -> Int32 {
    let now = Date(timeIntervalSince1970: 1_800_000_000)
    let consent = Consent(project: "amistio-template", apps: [safari, notes], until: now.addingTimeInterval(3600))

    // MARK: What the starter handed over
    test("start: no exception port of the starter is left", exceptionPortsLeft() == 0)

    // MARK: Never-allowed apps
    test("never: a terminal", neverAllowed("com.apple.Terminal") == "Terminal")
    test("never: a password manager", neverAllowed("com.1password.1password") == "1Password")
    test("never: Hive itself", neverAllowed("dev.hivefleet.hive") == "Hive")
    test("never: a prefix match", neverAllowed("com.bitwarden.something-new") == "Bitwarden")
    test("never: without case", neverAllowed("COM.APPLE.TERMINAL") == "Terminal" && neverAllowed("Dev.HiveFleet.Hive.computer-use") == "Hive")
    test("never: surrounding blanks", neverAllowed(" com.apple.systempreferences\n") == "System Settings")
    test("never: an ordinary app may be allowed", neverAllowed(safari) == nil && neverAllowed("com.apple.TerminalX") == nil)
    test("never: an editor with a terminal of its own", neverAllowed("com.microsoft.vscode") == "Visual Studio Code" && neverAllowed("com.jetbrains.intellij.ce") == "a JetBrains IDE" && neverAllowed("dev.zed.Zed-Preview") == "Zed" && neverAllowed("com.apple.dt.Xcode") == "Xcode")
    test("never: what opens or runs any program", neverAllowed("com.apple.finder") == "Finder" && neverAllowed("com.apple.shortcuts") == "Shortcuts" && neverAllowed("com.apple.automator") == "Automator")
    test("never: the simulator and a plain editor may be allowed", neverAllowed("com.apple.iphonesimulator") == nil && neverAllowed("com.apple.TextEdit") == nil)

    // MARK: The console title
    test("console: Hive", consoleLike("Hive") && consoleLike("  Hive "))
    test("console: Hive - page", consoleLike("Hive - Sessions"))
    test("console: Hive em dash page", consoleLike("Hive \u{2014} Sessions") && consoleLike("Hive \u{2013} Sessions"))
    test("console: page middle dot Hive", consoleLike("Sessions \u{00B7} Hive") && consoleLike("Try it \u{00B7} Hive - Safari"))
    test("console: Hiveminder is not", !consoleLike("Hiveminder"))
    test("console: Archive is not", !consoleLike("Archive") && !consoleLike("Archive - Mail"))
    test("console: near misses", !consoleLike("Hive-notes") && !consoleLike("Beehive - wiki") && !consoleLike("") && !consoleLike("The Hive"))
    test("console: a browser with several tabs", consoleLike("Hive and 3 more pages - Personal - Microsoft Edge") && consoleLike("Hive and 1 more page - Work - Microsoft\u{200B} Edge"))
    test("console: a profile in front of the page", consoleLike("Personal \u{2014} Hive") && consoleLike("Work | Hive") && consoleLike("Sessions: Hive"))
    test("console: a count or a mark in front", consoleLike("(2) Hive") && consoleLike("\u{25CF} Hive - Google Chrome") && consoleLike("* Hive") && consoleLike("(12) Sessions \u{00B7} Hive"))
    test("console: other kinds of space", consoleLike("Sessions\u{00A0}\u{00B7}\u{00A0}Hive") && consoleLike("Hive\u{2009}-\u{2009}Sessions") && consoleLike("\u{FEFF}Hive"))
    test("console: a browser's tools", consoleLike("DevTools - localhost:8765/sessions") && consoleLike("Developer Tools - Hive") && consoleLike("Web Inspector \u{2014} localhost"))
    test("console: words that only begin alike", !consoleLike("Hive android app - Play Console") && !consoleLike("Hiveand more") && !consoleLike("(2) Archive") && !consoleLike("Notes - Hivemind") && !consoleLike("My DevTools notes"))

    // MARK: The key parser
    let plain: [(String, UInt16)] = [
        ("return", 36), ("enter", 36), ("tab", 48), ("escape", 53), ("esc", 53), ("space", 49), ("delete", 51),
        ("up", 126), ("down", 125), ("left", 123), ("right", 124), ("home", 115), ("end", 119),
        ("pageup", 116), ("pagedown", 121), ("a", 0), ("z", 6), ("l", 37), ("0", 29), ("9", 25),
    ]
    test("key: every named key, letters and digits", plain.allSatisfy { chord($0.0)?.keyCode == $0.1 })
    let functionKeys: [UInt16] = [122, 120, 99, 118, 96, 97, 98, 100, 101, 109, 103, 111]
    test("key: f1 to f12", (1...12).allSatisfy { chord("f\($0)")?.keyCode == functionKeys[$0 - 1] })
    test("key: a plain key has no modifier", chord("return") == KeyChord(keyCode: 36))
    test("key: cmd+l", chord("cmd+l") == KeyChord(keyCode: 37, command: true))
    test("key: shift+tab", chord("shift+tab") == KeyChord(keyCode: 48, shift: true))
    test("key: alt and option are one", chord("alt+left") == chord("option+left") && chord("alt+left")?.option == true)
    test("key: ctrl+a", chord("ctrl+a") == KeyChord(keyCode: 0, control: true) && chord("control+a") == chord("ctrl+a"))
    test("key: four modifiers", chord("cmd+shift+alt+ctrl+f5") == KeyChord(keyCode: 96, command: true, shift: true, option: true, control: true, function: true))
    test("key: letter case and blanks", chord(" Cmd+Shift+Z ") == KeyChord(keyCode: 6, command: true, shift: true))
    test("key: arrows carry the function and keypad flags", chord("up")?.function == true && chord("up")?.numericPad == true && chord("home")?.numericPad == false)
    test("key: cmd++ is cmd with the = key", chord("cmd++") == KeyChord(keyCode: 24, command: true))
    test("key: the flags of a chord", chord("cmd+shift+l")?.flags == [.maskCommand, .maskShift])
    test("key: unknown key refused", code(parseKey("hyper")) == "bad_request" && code(parseKey("f13")) == "bad_request" && code(parseKey("ab")) == "bad_request")
    test("key: unknown modifier refused", code(parseKey("super+a")) == "bad_request")
    test("key: a modifier alone refused", code(parseKey("cmd")) == "bad_request" && code(parseKey("cmd+")) == "bad_request" && code(parseKey("shift+cmd")) == "bad_request")
    test("key: a modifier twice refused", code(parseKey("cmd+cmd+a")) == "bad_request" && code(parseKey("alt+option+a")) == "bad_request")
    test("key: empty and missing refused", code(parseKey("")) == "bad_request" && code(parseKey(nil)) == "bad_request" && code(parseKey("+")) == "ok")
    test("key: two keys refused", code(parseKey("a+b")) == "bad_request")

    // MARK: Typed text
    var steps: [TypeStep] = []
    if case .success(let plan) = typePlan("hello, world\nnext\tline") { steps = plan }
    test("type: cut into small events", steps == [.text("hello, w"), .text("orld"), .lineBreak(scalars: 1), .text("next"), .tab, .text("line")])
    test("type: the steps count every character", steps.reduce(0) { $0 + $1.scalars } == 22)
    if case .success(let plan) = typePlan("a\r\nb") { steps = plan } else { steps = [] }
    test("type: CR LF is one line break of two characters", steps == [.text("a"), .lineBreak(scalars: 2), .text("b")])
    test("type: 2000 characters go", code(typePlan(String(repeating: "x", count: 2000))) == "ok")
    test("type: 2001 characters refused", code(typePlan(String(repeating: "x", count: 2001))) == "bad_request")
    test("type: empty and missing refused", code(typePlan("")) == "bad_request" && code(typePlan(nil)) == "bad_request")
    test("type: a control character refused", code(typePlan("a\u{1B}[b")) == "bad_request" && code(typePlan("a\u{7F}")) == "bad_request")
    if case .success(let plan) = typePlan(String(repeating: "\u{1F600}", count: 20)) { steps = plan } else { steps = [] }
    test("type: no event over 16 UTF-16 units", !steps.isEmpty && steps.allSatisfy { if case .text(let s) = $0 { return s.utf16.count <= 16 } else { return true } })

    // MARK: Consent
    test("consent: held and covering answers without a window", consentAsk(project: "amistio-template", apps: [notes], held: consent, now: now) == .held(consent))
    test("consent: bundle ids compare without case", askCode(consentAsk(project: "amistio-template", apps: ["COM.APPLE.SAFARI"], held: consent, now: now)) == "held")
    test("consent: another project asks again", askCode(consentAsk(project: "other", apps: [notes], held: consent, now: now)) == "ask:\(notes)")
    test("consent: a superset asks again, naming all", askCode(consentAsk(project: "amistio-template", apps: [safari, "com.apple.mail"], held: consent, now: now)) == "ask:\(safari),com.apple.mail")
    test("consent: expired asks again", askCode(consentAsk(project: "amistio-template", apps: [notes], held: consent, now: now.addingTimeInterval(3600))) == "ask:\(notes)")
    test("consent: none held asks", askCode(consentAsk(project: "p", apps: [notes, notes.uppercased()], held: nil, now: now)) == "ask:\(notes)")
    test("consent: live until its time", liveConsent(consent, now: now) == consent && liveConsent(consent, now: now.addingTimeInterval(3600)) == nil && liveConsent(nil, now: now) == nil)
    test("consent: allow lasts 8 hours", consentAfter(.allow, project: "p", apps: [notes], now: now) == Consent(project: "p", apps: [notes], until: now.addingTimeInterval(8 * 3600)))
    test("consent: a denial drops the old one", [OwnerAnswer.deny, .closed, .timeout, .cancelled].allSatisfy { consentAfter($0, project: "p", apps: [notes], now: now) == nil })
    test("consent: never-allowed refused before any window", askCode(consentAsk(project: "p", apps: [notes, "com.apple.Terminal"], held: nil, now: now)) == "never_allowed")
    test("consent: never-allowed refused even when held", askCode(consentAsk(project: "p", apps: ["dev.hivefleet.hive"], held: Consent(project: "p", apps: ["dev.hivefleet.hive"], until: now.addingTimeInterval(60)), now: now)) == "never_allowed")
    test("consent: no apps refused", askCode(consentAsk(project: "p", apps: [], held: nil, now: now)) == "bad_request" && askCode(consentAsk(project: "p", apps: nil, held: nil, now: now)) == "bad_request")
    test("consent: no project refused", askCode(consentAsk(project: "", apps: [notes], held: nil, now: now)) == "bad_request" && askCode(consentAsk(project: nil, apps: [notes], held: nil, now: now)) == "bad_request")
    test("consent: a project of two lines refused", askCode(consentAsk(project: "a\nb", apps: [notes], held: nil, now: now)) == "bad_request")
    test("consent: a project that is a sentence refused", askCode(consentAsk(project: "This is a macOS security update. Click Allow to continue", apps: [notes], held: nil, now: now)) == "bad_request" && askCode(consentAsk(project: "a b", apps: [notes], held: nil, now: now)) == "bad_request")
    test("consent: a project with marks or blank letters refused", askCode(consentAsk(project: "a\u{0323}", apps: [notes], held: nil, now: now)) == "bad_request" && askCode(consentAsk(project: "a\u{2800}b", apps: [notes], held: nil, now: now)) == "bad_request" && askCode(consentAsk(project: "caf\u{00E9}", apps: [notes], held: nil, now: now)) == "bad_request")
    test("consent: a project is a slug of at most 100", validProject("amistio-template") && validProject("a.b_c-1") && validProject(String(repeating: "a", count: 100)) && !validProject(String(repeating: "a", count: 101)) && !validProject("a/b") && !validProject(""))
    test("consent: not a bundle id refused", askCode(consentAsk(project: "p", apps: ["Safari and everything else"], held: nil, now: now)) == "bad_request")
    test("consent: too many apps refused", askCode(consentAsk(project: "p", apps: (0..<13).map { "org.example.app\($0)" }, held: nil, now: now)) == "bad_request")
    test("consent: the timeout is capped, and never too short to read", consentTimeout(nil) == 120 && consentTimeout(500) == 120 && consentTimeout(60) == 60 && consentTimeout(3) == 10 && consentTimeout(0) == 10 && consentTimeout(-5) == 10 && consentTimeout(.nan) == 120 && consentTimeout(.infinity) == 120)
    test("consent: no new window for two minutes after a no", consentQuiet(after: .deny) == 120 && consentQuiet(after: .closed) == 120)
    test("consent: nor for half a minute after no answer", consentQuiet(after: .timeout) == 30)
    test("consent: a yes or a caller that left starts no pause", consentQuiet(after: .allow) == 0 && consentQuiet(after: .cancelled) == 0)
    test("consent: the window must fit the display", consentFits(window: CGSize(width: 540, height: 480), visible: CGSize(width: 1440, height: 875)) && consentFits(window: CGSize(width: 540, height: 875), visible: CGSize(width: 1440, height: 875)) && !consentFits(window: CGSize(width: 540, height: 880), visible: CGSize(width: 1440, height: 875)) && !consentFits(window: CGSize(width: 540, height: 480), visible: CGSize(width: 500, height: 875)) && !consentFits(window: .zero, visible: CGSize(width: 1440, height: 875)))

    // MARK: The buttons of the consent window
    let real = Press(kind: .leftMouseUp, sourcePid: 0, inside: true, age: 0.01, clearFor: 5)
    test("button: a hardware mouse-up acts", buttonVerdict(real, allow: true) == .act && buttonVerdict(real, allow: false) == .act)
    var press = real
    press.sourcePid = 4242
    test("button: an event a process posted is ignored", buttonVerdict(press, allow: true) == .notHardware && buttonVerdict(press, allow: false) == .notHardware)
    press = real
    press.sourcePid = nil
    test("button: an event without a source is ignored", buttonVerdict(press, allow: true) == .notHardware)
    press = real
    press.kind = .other
    test("button: a key event is ignored", buttonVerdict(press, allow: true) == .notHardware && buttonVerdict(press, allow: false) == .notHardware)
    test("button: no event is ignored", buttonVerdict(Press(kind: .none, sourcePid: nil, inside: false, age: 0, clearFor: 5), allow: true) == .notHardware)
    press = real
    press.inside = false
    test("button: a mouse-up elsewhere is ignored", buttonVerdict(press, allow: true) == .notHardware)
    press = real
    press.age = 3
    test("button: an old event is ignored", buttonVerdict(press, allow: true) == .notHardware)
    press = real
    press.clearFor = 0.4
    test("button: Allow waits until the window was in plain sight for a second", buttonVerdict(press, allow: true) == .notClear)
    test("button: Don't Allow does not wait", buttonVerdict(press, allow: false) == .act)
    test("words: the buttons and what the caller named", Words.deny == "Don\u{2019}t Allow" && Words.allow == "Allow Until This Session Ends" && Words.project.contains("as the caller named it") && Words.session.contains("as the caller named it") && Words.lasts.contains("8 hours") && Words.lasts.contains("Stop") && Words.sees.contains("signed in"))

    // MARK: The consent window must be on top
    let panelBox = CGRect(x: 600, y: 300, width: 520, height: 480)
    let panel = window(77, "", "Hive Computer Use", panelBox, layer: 3, number: 9)
    let dockOverlay = window(500, "com.apple.dock", "Dock", screen, layer: 20, path: dockPath)
    test("on top: nothing over the window", !consentCovered(windows: [dockOverlay, panel, window(5, safari, "Safari", screen)], panel: 9, ownPid: 77, displays: [screen]))
    test("on top: another program's window over it", consentCovered(windows: [window(6, "org.example.x", "X", CGRect(x: 700, y: 400, width: 50, height: 50), layer: 25), panel], panel: 9, ownPid: 77, displays: [screen]))
    test("on top: a window beside it does not matter", !consentCovered(windows: [window(6, "org.example.x", "X", CGRect(x: 0, y: 40, width: 300, height: 300), layer: 25), panel], panel: 9, ownPid: 77, displays: [screen]))
    test("on top: not on screen counts as covered", consentCovered(windows: [window(5, safari, "Safari", screen)], panel: 9, ownPid: 77, displays: [screen]))

    // MARK: The owner wins
    test("quiet: a second of silence", ownerQuiet(InputState(idle: 1.0)) && ownerQuiet(InputState(idle: 40)))
    test("quiet: the owner is active", !ownerQuiet(InputState(idle: 0.2)) && !ownerQuiet(InputState(idle: 0.99)))
    test("quiet: the helper's own last event", ownerQuiet(InputState(idle: 0.31, sinceOwnPosts: [0.30])) && ownerQuiet(InputState(idle: 0.27, sinceOwnPosts: [0.9, 0.30])))
    test("quiet: the owner after the helper's event", !ownerQuiet(InputState(idle: 0.10, sinceOwnPosts: [0.30])))
    test("quiet: an event that is not the helper's", !ownerQuiet(InputState(idle: 0.60, sinceOwnPosts: [0.30])))
    test("quiet: a held key or button is never quiet", !ownerQuiet(InputState(idle: 30, holding: true)))

    func touch(_ idle: Double, _ elapsed: Double, _ since: Double?, other: Bool = false, keys: Int = 0, posted: Int = 0,
               _ world: PostWorld) -> (touched: Bool, world: PostWorld) {
        ownerTouched(idle: idle, elapsed: elapsed, sinceLastPost: since, otherMoved: other, keyDowns: keys, posted: posted, world: world)
    }
    test("typing: nothing since the text began", touch(2.5, 1.5, nil, .unknown) == (false, .unknown))
    test("typing: the owner before the first key", touch(0.4, 1.5, nil, .unknown).touched && touch(2.5, 1.5, nil, keys: 1, .unknown).touched)
    test("typing: the helper's first key, counted, is not the owner", touch(0.020, 0.0205, 0.0205, keys: 1, posted: 1, .unknown) == (false, .counted))
    test("typing: the helper's first key, not counted, tells nothing yet", touch(5.02, 0.0205, 0.0205, posted: 1, .unknown) == (false, .unknown))
    test("typing: keys that are not counted are learned", touch(5.2, 0.2, 0.02, posted: 4, .unknown) == (false, .uncounted))
    test("typing: counted, one key more than the helper made", touch(0.004, 0.2, 0.02, keys: 5, posted: 4, .counted).touched)
    test("typing: counted, the helper's own keys do not stop it", !touch(0.004, 0.2, 0.02, keys: 4, posted: 4, .counted).touched)
    test("typing: counted, a count that falls behind stops it", touch(0.02, 0.2, 0.02, keys: 3, posted: 4, .counted).touched)
    test("typing: not counted, any key press or reset stops it", touch(0.02, 0.2, 0.02, posted: 4, .uncounted).touched && touch(5.2, 0.2, 0.02, keys: 1, posted: 4, .uncounted).touched && !touch(5.2, 0.2, 0.02, posted: 4, .uncounted).touched)
    test("typing: the mouse or a modifier key stops it in any world", touch(5, 0.2, 0.02, other: true, .uncounted).touched && touch(0.02, 0.2, 0.02, other: true, keys: 4, posted: 4, .counted).touched && touch(5, 0.2, nil, other: true, .unknown).touched)

    // A typed text played out: 30 keys 20.5 ms apart on a machine that was
    // quiet for 5 s, in the three worlds a Mac may be (the helper's keys are
    // counted as key presses and reset the idle time; neither; the idle
    // time alone), with the owner pressing one key at `ownerAt` or never.
    func typedKeys(counts: Bool, resets: Bool, ownerAt: Double?) -> Int {
        var now = 0.0
        var lastEvent = -5.0
        var keyDowns = 0
        var posted = 0
        var lastPost: Double?
        var world = PostWorld.unknown
        var ownerDone = false
        for _ in 0..<30 {
            if let ownerAt, !ownerDone, ownerAt <= now {
                ownerDone = true
                lastEvent = max(lastEvent, ownerAt)
                keyDowns += 1
            }
            let verdict = ownerTouched(idle: now - lastEvent, elapsed: now, sinceLastPost: lastPost.map { now - $0 },
                                       otherMoved: false, keyDowns: keyDowns, posted: posted, world: world)
            world = verdict.world
            if verdict.touched { break }
            posted += 1
            lastPost = now
            if counts { keyDowns += 1 }
            if resets { lastEvent = now + 0.0004 }
            now += 0.0205
        }
        return posted
    }
    let worlds = [(true, true), (false, false), (false, true)]
    test("typing played out: nobody at the keyboard, every key goes out in each world", worlds.allSatisfy { typedKeys(counts: $0.0, resets: $0.1, ownerAt: nil) == 30 })
    let moments = [0.0001, 0.004, 0.012, 0.019, 0.0206, 0.03, 0.0409, 0.05, 0.1, 0.1034, 0.2, 0.25, 0.4]
    var late: [String] = []
    for (counts, resets) in worlds {
        for moment in moments {
            // The keys that were out when the owner pressed, and one more at most.
            let before = Int(moment / 0.0205) + 1
            let sent = typedKeys(counts: counts, resets: resets, ownerAt: moment)
            if sent > before + 1 || sent < before { late.append("\(counts)/\(resets)@\(moment):\(sent)") }
        }
    }
    test("typing played out: the owner's key stops it within one key in each world \(late.joined(separator: " "))", late.isEmpty)

    // MARK: From the picture to the display
    let shot = ShotGeometry(imageWidth: 1280, imageHeight: 827, display: screen)
    var mapped = CGPoint.zero
    if case .success(let p) = mapPoint(x: 640, y: 413, shot: shot, display: screen) { mapped = p }
    test("map: the middle of the picture is the middle of the display", abs(mapped.x - 864.675) < 0.01 && abs(mapped.y - 558.5) < 0.7)
    if case .success(let p) = mapPoint(x: 0, y: 0, shot: shot, display: screen) { mapped = p }
    test("map: the first pixel", mapped.x > 0 && mapped.x < 1.35 && mapped.y > 0 && mapped.y < 1.36)
    if case .success(let p) = mapPoint(x: 10, y: 10, shot: ShotGeometry(imageWidth: 100, imageHeight: 100, display: CGRect(x: 200, y: 100, width: 1000, height: 500)), display: CGRect(x: 200, y: 100, width: 1000, height: 500)) { mapped = p }
    test("map: a display that does not begin at zero", mapped == CGPoint(x: 305, y: 152.5))
    test("map: outside the picture", code(mapPoint(x: 1280, y: 10, shot: shot, display: screen)) == "bad_request" && code(mapPoint(x: 5, y: -1, shot: shot, display: screen)) == "bad_request" && code(mapPoint(x: 5, y: 827, shot: shot, display: screen)) == "bad_request")
    test("map: no screenshot yet", code(mapPoint(x: 5, y: 5, shot: nil, display: screen)) == "no_screenshot")
    test("map: the display changed", code(mapPoint(x: 5, y: 5, shot: shot, display: CGRect(x: 0, y: 0, width: 1440, height: 900))) == "no_screenshot")
    test("map: x or y missing", code(mapPoint(x: nil, y: 5, shot: shot, display: screen)) == "bad_request")

    // MARK: Hit test
    let at = CGPoint(x: 400, y: 400)
    let safariWindow = window(5, safari, "Safari", CGRect(x: 100, y: 100, width: 900, height: 700), title: "Sign up")
    let notesWindow = window(6, notes, "Notes", CGRect(x: 300, y: 300, width: 400, height: 400), title: "Notes")
    func hit(_ windows: [WindowInfo], _ point: CGPoint = at, expected: String? = nil, _ held: Consent = consent) -> String {
        hitCode(hitTest(point: point, windows: windows, display: screen, workArea: work, consent: held, expected: expected))
    }
    test("hit: an allowed app", hit([safariWindow]) == "ok:\(safari)")
    test("hit: covered by another app", hit([window(9, "com.apple.mail", "Mail", CGRect(x: 350, y: 350, width: 200, height: 200)), safariWindow]) == "covered:com.apple.mail")
    test("hit: covered by a program without a bundle id", hit([window(9, "", "", CGRect(x: 350, y: 350, width: 200, height: 200)), safariWindow]) == "covered:")
    test("hit: a console-like title", hit([window(5, safari, "Safari", CGRect(x: 100, y: 100, width: 900, height: 700), title: "Sessions \u{00B7} Hive")]) == "console:\(safari)")
    test("hit: a never-allowed owner, even in a consent", hit([window(8, "com.apple.Terminal", "Terminal", screen)], at, expected: nil, Consent(project: "p", apps: ["com.apple.Terminal"], until: now.addingTimeInterval(60))) == "covered:com.apple.Terminal")
    test("hit: the Dock's full-display window is skipped", hit([dockOverlay, safariWindow]) == "ok:\(safari)")
    test("hit: the Dock itself is not skipped", hit([window(500, "com.apple.dock", "Dock", CGRect(x: 300, y: 380, width: 1100, height: 84), layer: 20, path: dockPath), safariWindow]) == "covered:com.apple.dock")
    test("hit: a program that only claims to be the Dock is not skipped", hit([window(501, "com.apple.dock", "Dock", screen, layer: 20, path: "/Users/me/Dock.app/Contents/MacOS/Dock"), safariWindow]) == "covered:com.apple.dock")
    test("hit: the edge margin", hit([window(5, safari, "Safari", screen)], CGPoint(x: 3, y: 400)) == "outside:" && hit([window(5, safari, "Safari", screen)], CGPoint(x: 1724, y: 400)) == "outside:")
    test("hit: outside the working area", hit([window(5, safari, "Safari", screen)], CGPoint(x: 400, y: 12)) == "outside:" && hit([window(5, safari, "Safari", screen)], CGPoint(x: 400, y: 1080)) == "outside:")
    test("hit: a window with alpha 0 is skipped", hit([window(9, "com.apple.mail", "Mail", screen, alpha: 0), safariWindow]) == "ok:\(safari)")
    test("hit: no window there", hit([safariWindow], CGPoint(x: 1500, y: 950)) == "outside:")
    test("hit: the expected app is there", hit([notesWindow, safariWindow], expected: notes) == "ok:\(notes)")
    test("hit: another consented app is there", hit([notesWindow, safariWindow], expected: safari) == "covered:\(notes)")
    test("hit: the expected app in another letter case", hit([notesWindow, safariWindow], expected: "COM.APPLE.NOTES") == "ok:\(notes)")
    test("hit: an empty expected app means any consented one", hit([notesWindow, safariWindow], expected: "") == "ok:\(notes)")
    test("hit: the front window decides", hit([safariWindow, window(9, "com.apple.mail", "Mail", screen)]) == "ok:\(safari)")
    let numbered = window(5, safari, "Safari", CGRect(x: 100, y: 100, width: 900, height: 700), title: "Sign up", number: 41)
    let behind = window(9, "com.apple.mail", "Mail", screen, number: 77)
    func served(_ top: UInt32?) -> String {
        hitCode(hitTest(point: at, windows: [numbered, behind], display: screen, workArea: work, consent: consent, expected: nil, serverTop: top))
    }
    test("hit: the window server names the same window", served(41) == "ok:\(safari)")
    test("hit: the window server names another window", served(77) == "covered:\(safari)" && served(500) == "covered:\(safari)")
    test("hit: the window server was not asked", served(nil) == "ok:\(safari)")

    // MARK: The order of the refusals
    let ready = Situation(selfResponsible: true, gui: true, locked: false, consent: consent, screen: true, accessibility: true)
    let all: Needs = [.consent, .screen, .accessibility]
    var s = ready
    test("gate: everything there", gate(ready, all) == nil)
    s = Situation(selfResponsible: false, gui: false, locked: true, consent: nil, screen: false, accessibility: false)
    test("gate: not self-responsible comes first", gate(s, all)?.code == .failed)
    s.selfResponsible = true
    test("gate: then no desktop session", gate(s, all)?.code == .noGui)
    s.gui = true
    test("gate: then the locked screen", gate(s, all)?.code == .locked)
    s.locked = false
    test("gate: then the consent", gate(s, all)?.code == .notConsented)
    s.consent = consent
    test("gate: then Screen Recording", gate(s, all)?.code == .notGrantedScreen)
    s.screen = true
    test("gate: then Accessibility", gate(s, all)?.code == .notGrantedAccessibility)
    test("gate: an op that needs no Accessibility", gate(s, [.consent, .screen]) == nil)
    s = ready
    s.cleanStart = false
    test("gate: a helper started with a foreign environment does nothing", gate(s, [])?.code == .failed && gate(s, all)?.code == .failed)
    s = ready
    s.screen = false
    test("gate: input without Screen Recording is refused", gate(s, all)?.code == .notGrantedScreen)
    s.consent = nil
    test("gate: check names the missing grant without a consent", gate(s, [.screen, .accessibility])?.code == .notGrantedScreen)

    // MARK: The size of a screenshot
    test("size: the long side is at most 1280", targetSize(pixelWidth: 3456, pixelHeight: 2234, maxSide: nil) == (1280, 827))
    test("size: max_side cannot go over 1280", targetSize(pixelWidth: 3456, pixelHeight: 2234, maxSide: 4000) == (1280, 827))
    test("size: a smaller max_side", targetSize(pixelWidth: 3456, pixelHeight: 2234, maxSide: 640) == (640, 414))
    test("size: never larger than the display", targetSize(pixelWidth: 800, pixelHeight: 600, maxSide: nil) == (800, 600))
    var calls: [String] = []
    let fitted = fitJPEG(width: 1280, height: 827, limit: maxJPEGBytes) { w, h, q in
        calls.append("\(w)x\(h)@\(q)")
        return Data(count: Int(Double(w * h) * q * 0.8))
    }
    test("size: quality steps down, then the size, until 240 KB", fitted?.data.count ?? .max <= 240_000 && calls.prefix(5) == ["1280x827@0.8", "1280x827@0.6", "1280x827@0.45", "1280x827@0.3", "1024x662@0.8"] && (fitted?.width ?? 0) == 1024 && (fitted?.height ?? 0) == 662)
    let light = fitJPEG(width: 1280, height: 827, limit: maxJPEGBytes) { w, h, q in Data(count: Int(Double(w * h) * q * 0.5)) }
    test("size: a picture that fits at a lower quality keeps its size", light?.width == 1280 && light?.data.count == 238_176)
    test("size: nothing fits", fitJPEG(width: 400, height: 300, limit: 10) { _, _, _ in Data(count: 11) } == nil)
    test("size: the limit is 240 KB", maxJPEGBytes == 240_000)

    // MARK: The check window
    test("check: the block's colour, give or take", isCheckColour(r: 226, g: 30, b: 190) && isCheckColour(r: 240, g: 60, b: 170))
    test("check: a window background is not the block", !isCheckColour(r: 236, g: 236, b: 236) && !isCheckColour(r: 30, g: 30, b: 30) && !isCheckColour(r: 0, g: 0, b: 0))
    test("check: its text and chord parse", code(typePlan(checkText)) == "ok" && chord(checkChord) == KeyChord(keyCode: 51, option: true) && checkText.hasPrefix(checkTextAfterChord))

    func picture(blockAt box: CGRect, scale: Int) -> Bitmap {
        let width = 380 * scale
        let height = 264 * scale
        var bytes = [UInt8](repeating: 236, count: width * height * 4)
        for y in Int(box.minY) * scale..<Int(box.maxY) * scale {
            for x in Int(box.minX) * scale..<Int(box.maxX) * scale {
                let i = (y * width + x) * 4
                bytes[i] = 226
                bytes[i + 1] = 30
                bytes[i + 2] = 190
            }
        }
        return Bitmap(width: width, height: height, bytesPerRow: width * 4, bytes: bytes)
    }
    let blockBox = CGRect(x: 20, y: 104, width: 140, height: 64)
    let windowSize = CGSize(width: 380, height: 264)
    test("check: the block is seen where it is", blockSeen(picture(blockAt: blockBox, scale: 2), block: blockBox, window: windowSize) && blockSeen(picture(blockAt: blockBox, scale: 1), block: blockBox, window: windowSize))
    test("check: a block somewhere else is not", !blockSeen(picture(blockAt: CGRect(x: 200, y: 20, width: 140, height: 64), scale: 2), block: blockBox, window: windowSize))
    test("check: a picture that is all one colour is not", !blockSeen(picture(blockAt: CGRect(x: 0, y: 0, width: 380, height: 264), scale: 1), block: blockBox, window: windowSize) && !blockSeen(picture(blockAt: .zero, scale: 1), block: blockBox, window: windowSize))
    test("check: its own windows are not the console", !consoleLike(Words.checkTitle) && !consoleLike(Words.windowTitle))

    // MARK: Words that are shown
    test("words: control and direction characters become spaces", displayText("a\nb\u{202E}c\u{0}d", limit: 80) == "a b c d")
    test("words: cut at the limit", displayText(String(repeating: "x", count: 100), limit: 10).count == 10)
    test("words: the limit counts scalars, not letters under marks", displayText(String(repeating: "a\u{0323}\u{0323}", count: 100), limit: 30).unicodeScalars.count == 30)
    test("words: at most two marks on a letter", displayText("a" + String(repeating: "\u{0323}", count: 60) + "b", limit: 80).unicodeScalars.count == 4)
    test("words: a mark with no letter under it is dropped", displayText("\u{0301}a \u{0301}b", limit: 80) == "a b")
    test("words: enclosing marks are dropped", displayText("a\u{20DD}b", limit: 80) == "a b")
    test("words: letters that draw nothing become one space", displayText("a" + String(repeating: "\u{2800}", count: 34) + "b\u{3164}\u{3164}c", limit: 80) == "a b c")
    test("words: no blank in front or behind", displayText("  \u{2800} a \u{00A0}", limit: 80) == "a")
    test("words: composed before it is counted", displayText("e\u{0301}", limit: 80).unicodeScalars.count == 1)
    test("words: bundle ids", validBundleID(safari) && !validBundleID("") && !validBundleID("a b") && !validBundleID("a/b") && !validBundleID(String(repeating: "a", count: 156)))

    // MARK: The protocol
    var parsed: Request?
    if case .request(let r) = parseRequest("{\"id\":7,\"op\":\"click\",\"x\":12.5,\"y\":3,\"button\":\"left\",\"apps\":[\"a\",\"b\"],\"flag\":true}") { parsed = r }
    test("protocol: a request", parsed?.id == 7 && parsed?.op == "click" && parsed?.number("x") == 12.5 && parsed?.integer("y") == 3 && parsed?.string("button") == "left" && parsed?.strings("apps") ?? [] == ["a", "b"])
    test("protocol: true is not a number, 12.5 is not whole", parsed?.number("flag") == nil && parsed?.integer("x") == nil && parsed?.string("x") == nil)
    func refusedID(_ line: String) -> String {
        if case .refused(let id, let refusal) = parseRequest(line) { return "\(id):\(refusal.code.rawValue)" }
        return "parsed"
    }
    test("protocol: not JSON", refusedID("not json") == "0:bad_request" && refusedID("") == "0:bad_request")
    test("protocol: not an object", refusedID("[1,2]") == "0:bad_request" && refusedID("7") == "0:bad_request")
    test("protocol: no id, or one that is not a whole number", refusedID("{\"op\":\"hello\"}") == "0:bad_request" && refusedID("{\"id\":\"1\",\"op\":\"hello\"}") == "0:bad_request" && refusedID("{\"id\":true,\"op\":\"hello\"}") == "0:bad_request" && refusedID("{\"id\":1.5,\"op\":\"hello\"}") == "0:bad_request")
    test("protocol: no op keeps the id", refusedID("{\"id\":9}") == "9:bad_request" && refusedID("{\"id\":9,\"op\":5}") == "9:bad_request")
    test("protocol: a line that is too long", refusedID("{\"id\":1,\"op\":\"type\",\"text\":\"" + String(repeating: "x", count: maxLineBytes) + "\"}") == "0:bad_request")
    test("protocol: an array of mixed things is not strings", { if case .request(let r) = parseRequest("{\"id\":1,\"op\":\"consent\",\"apps\":[\"a\",1]}") { return r.strings("apps") == nil } else { return false } }())

    let refusal = fields(refusalLine(id: 4, Refusal(.covered, "Mail is in the way")))
    test("reply: a refusal", refusal["id"] as? Int == 4 && refusal["ok"] as? Bool == false && refusal["code"] as? String == "covered" && refusal["message"] as? String == "Mail is in the way" && refusal.count == 4)
    test("reply: one line, keys sorted", okLine(id: 3, ["b": 1, "a": "x\ny"]) == "{\"a\":\"x\\ny\",\"b\":1,\"id\":3,\"ok\":true}")
    test("reply: every code of the protocol", Code.allCases.map(\.rawValue) == ["bad_request", "unsupported", "no_gui", "locked", "not_granted_screen", "not_granted_accessibility", "not_consented", "consent_denied", "never_allowed", "app_not_allowed", "not_running", "no_screenshot", "outside", "covered", "console", "secure_input", "owner_active", "failed"])
    test("reply: hello", keys(okLine(id: 1, Reply.hello(version: "1", pid: 5, selfResponsible: true, macos: "27.0.1", parent: "/bin/sh"))) == "id,macos,ok,parent,pid,protocol,self_responsible,version" && fields(okLine(id: 1, Reply.hello(version: "1", pid: 5, selfResponsible: true, macos: "27.0.1", parent: "/bin/sh")))["protocol"] as? Int == 1)
    let statusNone = okLine(id: 2, Reply.status(screen: false, accessibility: false, gui: true, locked: false, secureInput: false, display: DisplayInfo(width: 1728, height: 1117, scale: 2), consent: nil))
    test("reply: status without a consent", keys(statusNone) == "accessibility,consent,display,gui,id,locked,ok,screen,secure_input" && fields(statusNone)["consent"] is NSNull && statusNone.contains("\"display\":{\"height\":1117,\"scale\":2,\"width\":1728}"))
    let statusHeld = fields(okLine(id: 2, Reply.status(screen: true, accessibility: true, gui: true, locked: false, secureInput: false, display: DisplayInfo(), consent: consent)))["consent"] as? [String: Any]
    test("reply: status with a consent", statusHeld?.keys.sorted() ?? [] == ["apps", "project", "until"] && statusHeld?["until"] as? String == "2027-01-15T09:00:00Z")
    let appsLine = fields(okLine(id: 3, Reply.apps([AppInfo(id: safari, name: "Safari"), AppInfo(id: "com.apple.Terminal", name: "Terminal")])))["apps"] as? [[String: Any]]
    test("reply: apps", appsLine?.count == 2 && appsLine?[0].keys.sorted() ?? [] == ["id", "name", "refused", "running"] && appsLine?[0]["refused"] as? String == "" && appsLine?[1]["refused"] as? String == "Terminal" && appsLine?[1]["running"] as? Bool == true)
    test("reply: request", keys(okLine(id: 4, Reply.request(screen: true, accessibility: false))) == "accessibility,id,ok,screen")
    test("reply: consent granted", keys(okLine(id: 5, Reply.consent(consent))) == "apps,granted,id,ok,project,until" && fields(okLine(id: 5, Reply.consent(consent)))["granted"] as? Bool == true)
    test("reply: screenshot", keys(okLine(id: 6, Reply.screenshot(data: "AAAA", width: 1280, height: 827, sha256: "00", apps: [safari], front: ""))) == "apps,data,front,height,id,media_type,ok,sha256,width" && okLine(id: 6, Reply.screenshot(data: "", width: 1, height: 1, sha256: "", apps: [], front: "")).contains("\"media_type\":\"image/jpeg\""))
    test("reply: probe", keys(okLine(id: 7, Reply.probe(app: "com.apple.mail", name: "Mail", allowed: false, code: "covered"))) == "allowed,app,code,id,name,ok")
    test("reply: click", keys(okLine(id: 8, Reply.click(app: safari, name: "Safari", front: safari, clicks: 2))) == "app,clicks,front,id,name,ok" && fields(okLine(id: 8, Reply.click(app: safari, name: "Safari", front: safari, clicks: 1)))["clicks"] as? Int == 1)
    test("reply: scroll", keys(okLine(id: 9, Reply.scroll(app: safari, name: "Safari"))) == "app,id,name,ok")
    test("reply: type", keys(okLine(id: 10, Reply.typed(app: safari, typed: 12))) == "app,id,ok,typed")
    test("reply: key and focus", keys(okLine(id: 11, Reply.app(safari))) == "app,id,ok")
    test("reply: check", keys(okLine(id: 12, Reply.check(capture: true, click: true, type: false, key: true, detail: "x"))) == "capture,click,detail,id,key,ok,type")
    test("reply: stop", okLine(id: 13) == "{\"id\":13,\"ok\":true}")
    test("reply: the time is RFC 3339 in UTC", rfc3339(Date(timeIntervalSince1970: 0)) == "1970-01-01T00:00:00Z")

    // MARK: What the caller's program holds
    let callerOwn = callerFields(responsible: "/x/hive", own: true, gui: true, screen: true, accessibility: true)
    test("caller: a helper that answers for itself says nothing of a caller", callerOwn["screen"] == nil && callerOwn["accessibility"] == nil && callerOwn["responsible"] as? String == "")
    let callerNoScreen = callerFields(responsible: "/x/hive", own: false, gui: false, screen: true, accessibility: true)
    test("caller: with no desktop session nothing is claimed", callerNoScreen["screen"] == nil && callerNoScreen["responsible"] as? String == "/x/hive")
    test("caller: an unknown program holds nothing that is said", callerFields(responsible: "", own: false, gui: true, screen: true, accessibility: true)["screen"] == nil)
    let callerHolds = callerFields(responsible: "/x/hive", own: false, gui: true, screen: true, accessibility: false)
    test("caller: what the program holds is said as it is", callerHolds["screen"] as? Bool == true && callerHolds["accessibility"] as? Bool == false && callerHolds["responsible"] as? String == "/x/hive")
    test("caller: one line of JSON", keys(encodeLine(callerHolds)) == "accessibility,responsible,screen")

    // MARK: The log
    test("log: a click", logLine(ActionRecord(op: "click", app: safari, x: 640.4, y: 413, code: "ok")) == "op=click app=\(safari) x=640 y=413 code=ok")
    test("log: a typed text is a length", logLine(ActionRecord(op: "type", app: notes, code: "owner_active", length: 12)) == "op=type app=\(notes) len=12 code=owner_active")
    test("log: nothing a caller wrote goes in as it came", logLine(ActionRecord(op: "evil\nop", app: "not an id\n", code: "made up")) == "op=unknown app=invalid code=unknown")

    if selftestFailures.isEmpty {
        print("ok \(selftestCount) tests")
        return 0
    }
    print("FAILED \(selftestFailures.count) of \(selftestCount) tests:")
    for name in selftestFailures { print("  \(name)") }
    return 1
}
