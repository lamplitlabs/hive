// The rules of docs/design/computer-use.md, section 3.2, as pure functions:
// nothing here looks at the screen or posts an event, so `selftest` runs all
// of it. The code that reads the screen (Platform, Capture, Input) only
// feeds these functions and does what they answer.

import CoreGraphics
import Foundation

let consentSeconds: TimeInterval = 8 * 3600
let consentTimeoutCap = 120.0
/// Allow answers only after the consent window has been in plain sight this
/// long, so a click the owner was already making cannot land on it.
let consentArmSeconds = 1.0
/// A consent window stays up at least this long, whatever the caller asks:
/// shorter, the owner could not read it.
let consentTimeoutFloor = 10.0
/// After the owner said no, no new window comes up for this long; after a
/// window nobody answered, for the shorter time. Asking again and again is
/// how a tired owner is brought to press Allow.
let consentQuietAfterNo = 120.0
let consentQuietAfterTimeout = 30.0
let maxConsentApps = 12
let quietSeconds = 1.0
let quietWaitSeconds = 3.0
let ownPostSlack = 0.05
let edgeMargin: CGFloat = 6
let maxTypedCharacters = 2000
let maxScrollLines = 50
let maxSideCap = 1280
let minSide = 160
let maxJPEGBytes = 240_000

// MARK: The Hive console

/// A window with such a title shows Hive's own console, or a browser's
/// tools opened on it. It is never captured, clicked or typed into,
/// whatever app shows it.
///
/// A browser puts its own words around a page's title ("Hive - Google
/// Chrome", "Personal — Hive", "Hive and 3 more pages - Microsoft Edge",
/// "(2) Hive"), so the title is read in parts: any part that is the word
/// Hive alone, or that begins "Hive and ", is the console. "Beehive",
/// "Archive" and "Hive-notes" are not. This goes by titles and nothing
/// else: a page that names itself otherwise is not seen, and a window
/// without a title (a menu, a panel) is not the console.
func consoleLike(_ title: String) -> Bool {
    var t = ""
    for scalar in title.unicodeScalars {
        switch scalar.properties.generalCategory {
        case .spaceSeparator, .control, .format, .lineSeparator, .paragraphSeparator:
            t.append(" ")
        default:
            t.unicodeScalars.append(scalar)
        }
    }
    t = t.trimmingCharacters(in: .whitespaces)
    if t.isEmpty { return false }
    let low = t.lowercased()
    // A browser's developer tools on a page can run anything in it.
    for tools in ["devtools", "developer tools", "web inspector"] where low.hasPrefix(tools) { return true }
    for mark in [" - ", " \u{2014} ", " \u{2013} ", " | ", " \u{00B7} ", ": ", " \u{2022} "] {
        t = t.replacingOccurrences(of: mark, with: "\n")
    }
    for part in t.split(separator: "\n") {
        var words = part.trimmingCharacters(in: .whitespaces)
        // "(3) Hive", "● Hive", "* Hive": a count or a mark in front.
        while let first = words.unicodeScalars.first, !first.properties.isAlphabetic {
            if first == "(", let close = words.firstIndex(of: ")") {
                words = String(words[words.index(after: close)...])
            } else {
                words = String(words.unicodeScalars.dropFirst())
            }
            words = words.trimmingCharacters(in: .whitespaces)
        }
        if words == "Hive" || words.hasPrefix("Hive and ") { return true }
    }
    return false
}

// MARK: Words the caller gave, before they are shown or logged

func validBundleID(_ id: String) -> Bool {
    guard (1...155).contains(id.utf8.count) else { return false }
    return id.utf8.allSatisfy { c in
        (c >= 0x30 && c <= 0x39) || (c >= 0x41 && c <= 0x5A) || (c >= 0x61 && c <= 0x7A)
            || c == 0x2E || c == 0x2D || c == 0x5F
    }
}

/// A project as the window may name it: what a Hive project slug holds
/// (letters, digits, `.`, `_`, `-`), at most 100 of them. Nothing a caller
/// can write a sentence with.
func validProject(_ project: String) -> Bool {
    guard (1...100).contains(project.utf8.count) else { return false }
    return project.utf8.allSatisfy { c in
        (c >= 0x30 && c <= 0x39) || (c >= 0x41 && c <= 0x5A) || (c >= 0x61 && c <= 0x7A)
            || c == 0x2E || c == 0x2D || c == 0x5F
    }
}

/// Letters that draw nothing: a line of them is a blank the caller could
/// push its words down the window with.
private let blankLetters: Set<UInt32> = [0x115F, 0x1160, 0x2800, 0x3164, 0xFFA0]

/// One line of text safe to draw beside the window's own words. Control
/// and formatting characters (line breaks, direction overrides), blanks of
/// every kind and characters that draw nothing become one space; marks that
/// enclose their letter are dropped and at most two marks stay on a letter,
/// so nothing reaches over the lines above or below; and it is cut at
/// `limit`, counted in Unicode scalars, so a letter under a pile of marks
/// does not count as one.
func displayText(_ text: String, limit: Int) -> String {
    var scalars: [Unicode.Scalar] = []
    var space = false
    var marks = 0
    for scalar in text.precomposedStringWithCanonicalMapping.unicodeScalars {
        var hidden = false
        var mark = false
        switch scalar.properties.generalCategory {
        case .control, .format, .lineSeparator, .paragraphSeparator, .surrogate, .privateUse, .unassigned,
             .spaceSeparator, .enclosingMark:
            hidden = true
        case .nonspacingMark, .spacingMark:
            mark = true
        default:
            hidden = blankLetters.contains(scalar.value)
        }
        if hidden {
            space = !scalars.isEmpty
            marks = 0
            continue
        }
        if mark {
            // A mark with no letter under it, or a third one on a letter.
            if scalars.isEmpty || space || marks >= 2 { continue }
            marks += 1
        } else {
            if space { scalars.append(" ") }
            marks = 0
        }
        space = false
        scalars.append(scalar)
    }
    if scalars.count > limit {
        scalars = Array(scalars.prefix(max(0, limit - 1)))
        scalars.append("\u{2026}")
    }
    var out = ""
    out.unicodeScalars.append(contentsOf: scalars)
    return out
}

// MARK: Consent

enum ConsentAsk: Equatable {
    case refused(Refusal)
    /// A consent is held that covers what is asked: no window.
    case held(Consent)
    /// The window must be shown, naming all of these.
    case ask(project: String, apps: [String])
}

/// The consent still in force at `now`, nil once it has expired.
func liveConsent(_ held: Consent?, now: Date) -> Consent? {
    guard let held, held.until > now else { return nil }
    return held
}

func consentAsk(project: String?, apps: [String]?, held: Consent?, now: Date) -> ConsentAsk {
    guard let project, validProject(project) else {
        return .refused(Refusal(.badRequest, "project must be a project's name: 1 to 100 letters, digits, dots, hyphens or underscores"))
    }
    guard let apps, !apps.isEmpty else {
        return .refused(Refusal(.badRequest, "apps must name at least one bundle id"))
    }
    var asked: [String] = []
    for app in apps {
        guard validBundleID(app) else {
            return .refused(Refusal(.badRequest, "apps holds something that is not a bundle id"))
        }
        if !asked.contains(where: { $0.lowercased() == app.lowercased() }) { asked.append(app) }
    }
    guard asked.count <= maxConsentApps else {
        return .refused(Refusal(.badRequest, "one consent names at most \(maxConsentApps) apps"))
    }
    for app in asked {
        if let name = neverAllowed(app) {
            return .refused(Refusal(.neverAllowed, "\(name) (\(app)) can never be allowed"))
        }
    }
    if let live = liveConsent(held, now: now), live.project == project, asked.allSatisfy(live.covers) {
        return .held(live)
    }
    return .ask(project: project, apps: asked)
}

enum OwnerAnswer: Equatable {
    case allow
    case deny
    case closed
    case timeout
    /// The caller went away (end of input, `stop`) while the window was up.
    case cancelled
}

/// The consent after the owner answered. Anything but Allow leaves none:
/// a consent held before is dropped too.
func consentAfter(_ answer: OwnerAnswer, project: String, apps: [String], now: Date) -> Consent? {
    guard answer == .allow else { return nil }
    return Consent(project: project, apps: apps, until: now.addingTimeInterval(consentSeconds))
}

func consentTimeout(_ asked: Double?) -> Double {
    guard let asked, asked.isFinite else { return consentTimeoutCap }
    return min(consentTimeoutCap, max(consentTimeoutFloor, asked))
}

/// A consent window is shown only when all of it is on the display.
func consentFits(window: CGSize, visible: CGSize) -> Bool {
    window.width > 0 && window.height > 0 && window.width <= visible.width && window.height <= visible.height
}

/// How long no new consent window comes up after `answer`; 0 after an
/// answer that does not say the owner would rather not be asked.
func consentQuiet(after answer: OwnerAnswer) -> TimeInterval {
    switch answer {
    case .deny, .closed: return consentQuietAfterNo
    case .timeout: return consentQuietAfterTimeout
    default: return 0
    }
}

// MARK: The buttons of the consent window

enum PressKind: Equatable {
    case none
    case leftMouseUp
    case other
}

/// The event that was current when a button's action fired.
struct Press: Equatable {
    var kind: PressKind
    /// `eventSourceUnixProcessID` of its CGEvent: 0 for the mouse or trackpad
    /// itself, the poster's pid for an event a process made, nil without one.
    var sourcePid: Int64?
    /// The event is in the consent window and inside the button.
    var inside: Bool
    /// Seconds since the event happened.
    var age: Double
    /// Seconds the window has been on screen with no window of another
    /// program over it.
    var clearFor: Double
}

enum PressVerdict: Equatable {
    case act
    /// Not a click of the mouse or trackpad itself on this button.
    case notHardware
    /// The window was not in plain sight long enough to be read.
    case notClear
}

/// A button acts only on a real left-mouse-up from hardware, on itself,
/// just now. Allow also needs the window to have been in plain sight for a
/// second: a click the owner was already making, or one on a window that
/// another program painted over, does not allow anything. Anything else is
/// ignored: it is not a denial either.
func buttonVerdict(_ press: Press, allow: Bool) -> PressVerdict {
    guard press.kind == .leftMouseUp, press.sourcePid == 0, press.inside,
          press.age > -0.25, press.age < 1.0
    else { return .notHardware }
    if allow, press.clearFor < consentArmSeconds { return .notClear }
    return .act
}

/// The words of the consent window. What the caller named is marked as such.
enum Words {
    static let windowTitle = "Hive Computer Use"
    static let heading = "An agent wants to see and control these apps on this Mac"
    static let project = "Project (as the caller named it)"
    static let session = "Session (as the caller named it)"
    static let startedBy = "Started by"
    static let notInstalled = "not installed"
    static let severalApps = "several apps on this Mac carry this id; all of them are meant"
    static let noTitle = "(no title given)"
    static let unknownProgram = "(a program whose path cannot be read)"
    static let sees = "The agent will see what these apps show, and can click and type in them, including in anything you are signed in to there."
    static let lasts = "This lasts until the session ends or 8 hours pass. Stop in the menu bar ends it at once."
    static let deny = "Don\u{2019}t Allow"
    static let allow = "Allow Until This Session Ends"
    static let covered = "Another program\u{2019}s window lies over this one, so Allow is off until it is gone."
    static let notHardware = "That click came from a program, not from the mouse or trackpad itself, so it did not count."
    static let notClear = "Read it first: Allow answers once this window has been in plain sight for a second."
    static let stop = "Stop"
    static let checkTitle = "Hive Computer Use check"
    static let checkWords = "Hive Computer Use is checking that it can see, click and type in this window. It closes by itself; please leave the keyboard and mouse alone for a few seconds."
    static let checkButton = "Check"
    static let menuHeading = "An agent can see and control these apps"
    static let menuProject = "Project (as the caller named it)"
    static let menuUntil = "Until the session ends, or"
}

// MARK: The owner wins

/// What the helper knows about the keyboard and mouse at one moment.
struct InputState: Equatable {
    /// Seconds since the last keyboard or mouse event the system counted.
    var idle: Double
    /// Seconds since the helper's last event at the session's tap and its
    /// last event to a process; empty when it posted nothing lately.
    var sinceOwnPosts: [Double] = []
    /// A modifier key or a mouse button is held down.
    var holding = false
}

/// The keyboard and mouse are quiet when nothing came in for a second, or
/// when the last event was the helper's own: the idle time then equals the
/// time since the helper's last post, give or take 50 ms. An idle time that
/// is shorter is the owner's hand; one that is longer, and under a second,
/// is an event the helper did not make. A held key or button is never quiet.
func ownerQuiet(_ state: InputState) -> Bool {
    if state.holding { return false }
    if state.idle >= quietSeconds { return true }
    return state.sinceOwnPosts.contains { abs(state.idle - $0) <= ownPostSlack }
}

/// Whether the events the helper posts to a process reset the system's idle
/// time. Not documented, so every typed text learns it from its first events.
enum PostWorld: Equatable {
    case unknown
    case uncounted
    case counted
}

let typingSlack = 0.005
/// Between two events of a typed text: long beside the slack, so the two
/// worlds can be told apart and the owner's key is rarely missed.
let typingGap = 0.02
/// One typed text holds the helper at most this long; what went out by then
/// is reported.
let typingBudgetSeconds = 60.0

/// How close the idle time must be to the time since the helper's last key
/// for that key to be what reset it.
let typingOwnSlack = 0.015

/// Asked before each event of a typed text: did the owner touch the keyboard
/// or the mouse since the text began? `elapsed` is the time since it began,
/// `sinceLastPost` the time since the helper's last event of this text (nil
/// before the first). `otherMoved`: the system counted an event of a kind a
/// typed text never posts (the mouse, the scroll wheel, a modifier key).
/// `keyDowns`: key presses the system counted since the text began;
/// `posted`: key presses the helper made.
func ownerTouched(idle: Double, elapsed: Double, sinceLastPost: Double?, otherMoved: Bool,
                  keyDowns: Int, posted: Int, world: PostWorld) -> (touched: Bool, world: PostWorld) {
    // The owner's whatever the world: the mouse or a modifier key, or more
    // key presses than the helper made.
    if otherMoved || keyDowns > posted { return (true, world) }
    let reset = idle < elapsed - typingSlack
    guard let sinceLastPost, posted > 0 else {
        // Before the first key nothing may have come in since the text began.
        return (keyDowns > 0 || reset, world)
    }
    // The idle time is the time since the helper's last key.
    let own = abs(idle - sinceLastPost) <= typingOwnSlack
    switch world {
    case .counted:
        // The helper's keys are counted with the owner's: the count is exact.
        return (keyDowns != posted, world)
    case .uncounted:
        // Nothing of the helper's is counted: any key press and any reset
        // of the idle time is the owner's.
        return (keyDowns > 0 || reset, world)
    case .unknown:
        if keyDowns == posted {
            // Every key the helper made was counted. Nothing came after its
            // last one when the idle time says so.
            return own ? (false, .counted) : (true, world)
        }
        if keyDowns > 0 { return (true, world) }
        // No key press was counted at all.
        if !reset {
            // And nothing reset the idle time. When the helper posted well
            // after the beginning, its events are not counted.
            return (false, elapsed - sinceLastPost >= 4 * typingSlack ? .uncounted : world)
        }
        // Something that is not a key press reset the idle time: the
        // helper's own key, on a system that counts it there alone, or not.
        return (!own, world)
    }
}

// MARK: From a pixel of the last screenshot to a point of the display

struct ShotGeometry: Equatable {
    let imageWidth: Int
    let imageHeight: Int
    /// The captured display in global points, origin top left.
    let display: CGRect
}

func mapPoint(x: Double?, y: Double?, shot: ShotGeometry?, display: CGRect) -> Result<CGPoint, Refusal> {
    guard let x, let y else { return .failure(Refusal(.badRequest, "x and y must be numbers")) }
    guard let shot, shot.imageWidth > 0, shot.imageHeight > 0 else {
        return .failure(Refusal(.noScreenshot, "take a screenshot first: x and y are pixels of the last one"))
    }
    guard shot.display == display else {
        return .failure(Refusal(.noScreenshot, "the display changed since the last screenshot: take a new one"))
    }
    guard x >= 0, y >= 0, x < Double(shot.imageWidth), y < Double(shot.imageHeight) else {
        return .failure(Refusal(.badRequest, "the point is outside the \(shot.imageWidth)x\(shot.imageHeight) screenshot"))
    }
    let px = shot.display.minX + CGFloat((x + 0.5) / Double(shot.imageWidth)) * shot.display.width
    let py = shot.display.minY + CGFloat((y + 0.5) / Double(shot.imageHeight)) * shot.display.height
    return .success(CGPoint(x: px, y: py))
}

// MARK: Hit test

struct WindowInfo: Equatable {
    var pid: Int32
    var bundleID: String
    var appName: String
    /// The executable of the owner, to know the Dock and the window server.
    var ownerPath: String
    var layer: Int
    var bounds: CGRect
    var alpha: Double
    var title: String
    /// The window number, 0 when it does not matter.
    var id: UInt32 = 0
}

struct Target: Equatable {
    let pid: Int32
    let app: String
    let name: String
}

enum Hit: Equatable {
    case allowed(Target)
    case refused(Refusal, app: String, name: String)
}

/// The full-display windows of the Dock and the window server lie over
/// everything and take no clicks. Both are known by their place on the
/// sealed system volume, which no other program can have.
func isSystemOverlay(_ window: WindowInfo, displays: [CGRect]) -> Bool {
    guard window.ownerPath.hasPrefix("/System/") else { return false }
    let dock = window.bundleID.lowercased() == "com.apple.dock"
    let server = window.ownerPath.hasSuffix("/WindowServer")
    guard dock || server else { return false }
    let grown = window.bounds.insetBy(dx: -0.5, dy: -0.5)
    return displays.contains { !$0.isEmpty && grown.contains($0) }
}

/// A window of another program lies over the consent window, so what the
/// owner reads there may not be the helper's words: a click on Allow does
/// not count then. Also true when the consent window is not on screen.
func consentCovered(windows: [WindowInfo], panel: UInt32, ownPid: Int32, displays: [CGRect]) -> Bool {
    guard let mine = windows.first(where: { $0.id == panel && $0.pid == ownPid }) else { return true }
    for window in windows {
        if window.id == panel && window.pid == ownPid { return false }
        if window.pid == ownPid || window.alpha <= 0 || isSystemOverlay(window, displays: displays) { continue }
        if window.bounds.intersects(mine.bounds) { return true }
    }
    return true
}

/// The window a click at `point` lands on: the first one, front to back,
/// that holds the point, skipping the invisible ones and the system's
/// full-display overlays.
func topWindow(at point: CGPoint, windows: [WindowInfo], displays: [CGRect]) -> WindowInfo? {
    windows.first { $0.alpha > 0 && !isSystemOverlay($0, displays: displays) && $0.bounds.contains(point) }
}

/// What a click or a scroll at `point` would land on. `windows` is the
/// on-screen list, front to back. `expected` is the app the caller says is
/// there, the one the owner approved for this action; empty means any
/// consented app.
///
/// `serverTop` is the number of the window the window server itself names
/// at the point, when it was asked. A window takes the pointer a few points
/// outside the rectangle it reports, and the Dock takes it over its bar, so
/// the rectangles alone can name the window behind: when the two disagree
/// the click is refused.
func hitTest(point: CGPoint, windows: [WindowInfo], display: CGRect, workArea: CGRect,
             consent: Consent, expected: String?, serverTop: UInt32? = nil) -> Hit {
    guard workArea.contains(point) else {
        return .refused(Refusal(.outside, "the point is outside the screen's working area (the menu bar and the Dock are never clicked)"), app: "", name: "")
    }
    guard point.x >= display.minX + edgeMargin, point.x <= display.maxX - edgeMargin,
          point.y >= display.minY + edgeMargin, point.y <= display.maxY - edgeMargin
    else {
        return .refused(Refusal(.outside, "the point is within \(Int(edgeMargin)) points of the edge of the display"), app: "", name: "")
    }
    guard let window = topWindow(at: point, windows: windows, displays: [display]) else {
        return .refused(Refusal(.outside, "no window is at that point"), app: "", name: "")
    }
    let name = displayText(window.appName, limit: 60)
    let shown = name.isEmpty ? (window.bundleID.isEmpty ? "another program" : window.bundleID) : name
    guard !window.bundleID.isEmpty, consent.covers(window.bundleID), neverAllowed(window.bundleID) == nil else {
        return .refused(Refusal(.covered, "\(shown) is in the way at that point, and it is not an app the owner allowed"),
                        app: window.bundleID, name: name)
    }
    if consoleLike(window.title) {
        return .refused(Refusal(.console, "the window at that point shows the Hive console, which is never touched"),
                        app: window.bundleID, name: name)
    }
    if let expected, !expected.isEmpty, expected.lowercased() != window.bundleID.lowercased() {
        return .refused(Refusal(.covered, "\(shown) is at that point, not \(displayText(expected, limit: 155))"),
                        app: window.bundleID, name: name)
    }
    if let serverTop, serverTop != window.id {
        return .refused(Refusal(.covered, "the pointer at that point would go to another window than the one that shows there (the edge of a window in front, or the Dock)"),
                        app: window.bundleID, name: name)
    }
    return .allowed(Target(pid: window.pid, app: window.bundleID, name: name))
}

// MARK: The order of the refusals

struct Situation: Equatable {
    /// The helper was started with nothing in its environment but what it
    /// passes on to itself.
    var cleanStart = true
    var selfResponsible: Bool
    var gui: Bool
    var locked: Bool
    var consent: Consent?
    var screen: Bool
    var accessibility: Bool
}

struct Needs: OptionSet {
    let rawValue: Int
    static let consent = Needs(rawValue: 1)
    static let screen = Needs(rawValue: 2)
    static let accessibility = Needs(rawValue: 4)
}

/// The first reason an op that sees or touches the screen cannot run, in the
/// order the protocol fixes; nil when it may go on to its own checks.
func gate(_ s: Situation, _ needs: Needs) -> Refusal? {
    if !s.selfResponsible {
        return Refusal(.failed, "macOS does not hold this helper responsible for itself, so a permission it used would be its starter's: refused")
    }
    if !s.cleanStart {
        return Refusal(.failed, "this helper was started with environment variables it does not accept, so it does nothing: start it with HOME, USER, LOGNAME, TMPDIR, PATH and LANG alone")
    }
    if !s.gui { return Refusal(.noGui, "there is no desktop session here") }
    if s.locked { return Refusal(.locked, "the screen is locked") }
    if needs.contains(.consent), s.consent == nil {
        return Refusal(.notConsented, "the owner has not allowed any app for this session, or that ended: send consent first")
    }
    if needs.contains(.screen), !s.screen {
        return Refusal(.notGrantedScreen, "Hive Computer Use has no Screen Recording permission")
    }
    if needs.contains(.accessibility), !s.accessibility {
        return Refusal(.notGrantedAccessibility, "Hive Computer Use has no Accessibility permission")
    }
    return nil
}

// MARK: The check window

/// The colour of the block in the check window (sRGB), and how far a pixel
/// of its picture may be from it: displays and JPEG-free captures still
/// shift colours a little.
let checkColour = (r: 226, g: 30, b: 190)

func isCheckColour(r: Int, g: Int, b: Int) -> Bool {
    abs(r - checkColour.r) <= 60 && abs(g - checkColour.g) <= 60 && abs(b - checkColour.b) <= 60
}

/// A picture as rows of RGBX bytes, the first row at the top.
struct Bitmap {
    let width: Int
    let height: Int
    let bytesPerRow: Int
    let bytes: [UInt8]

    func pixel(_ x: Int, _ y: Int) -> (r: Int, g: Int, b: Int)? {
        guard x >= 0, y >= 0, x < width, y < height else { return nil }
        let i = y * bytesPerRow + x * 4
        guard i + 2 < bytes.count else { return nil }
        return (Int(bytes[i]), Int(bytes[i + 1]), Int(bytes[i + 2]))
    }
}

/// The picture of the check window shows its block where the block is:
/// nine points inside it have its colour, and the points just beside it do
/// not. `block` counts from the window's top left, in the window's points.
func blockSeen(_ picture: Bitmap, block: CGRect, window: CGSize) -> Bool {
    guard window.width > 0, window.height > 0, picture.width > 0, picture.height > 0 else { return false }
    let sx = Double(picture.width) / Double(window.width)
    let sy = Double(picture.height) / Double(window.height)
    func colour(_ x: CGFloat, _ y: CGFloat) -> Bool? {
        picture.pixel(Int(Double(x) * sx), Int(Double(y) * sy)).map { isCheckColour(r: $0.r, g: $0.g, b: $0.b) }
    }
    for fx in [0.3, 0.5, 0.7] {
        for fy in [0.3, 0.5, 0.7] {
            guard colour(block.minX + block.width * fx, block.minY + block.height * fy) == true else { return false }
        }
    }
    let beside = [colour(block.midX, block.maxY + 10), colour(block.maxX + 10, block.midY)]
    return beside.allSatisfy { $0 == false }
}

let checkText = "hive check"
/// Option-Delete removes the last word: what is left of `checkText`.
let checkChord = "alt+delete"
let checkTextAfterChord = "hive "

// MARK: The size of a screenshot

/// The picture's size: the long side at most `maxSide` (never more than
/// 1280), never larger than the display's own pixels.
func targetSize(pixelWidth: Int, pixelHeight: Int, maxSide: Int?) -> (width: Int, height: Int) {
    let side = min(maxSideCap, max(minSide, maxSide ?? maxSideCap))
    let long = max(pixelWidth, pixelHeight, 1)
    let scale = min(1.0, Double(side) / Double(long))
    return (max(1, Int((Double(pixelWidth) * scale).rounded())), max(1, Int((Double(pixelHeight) * scale).rounded())))
}

/// Steps the quality down, then the size, until `encode` gives at most
/// `limit` bytes. nil when even the smallest does not fit.
func fitJPEG(width: Int, height: Int, limit: Int,
             encode: (_ width: Int, _ height: Int, _ quality: Double) -> Data?) -> (data: Data, width: Int, height: Int)? {
    var w = width
    var h = height
    while true {
        for quality in [0.8, 0.6, 0.45, 0.3] {
            if let data = encode(w, h, quality), data.count <= limit { return (data, w, h) }
        }
        guard max(w, h) > minSide else { return nil }
        let scale = max(0.8, Double(minSide) / Double(max(w, h)))
        w = max(1, Int((Double(w) * scale).rounded()))
        h = max(1, Int((Double(h) * scale).rounded()))
    }
}
