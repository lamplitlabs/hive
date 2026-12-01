// The wire protocol of docs/design/computer-use.md, section 3.1: one JSON
// object per line each way. Pure: nothing here looks at the screen, so
// `selftest` runs all of it.

import Foundation

let protocolVersion = 1
/// A request line longer than this is refused unread.
let maxLineBytes = 1_000_000

/// Every code a refusal can carry (section 3.1).
enum Code: String, CaseIterable {
    case badRequest = "bad_request"
    case unsupported
    case noGui = "no_gui"
    case locked
    case notGrantedScreen = "not_granted_screen"
    case notGrantedAccessibility = "not_granted_accessibility"
    case notConsented = "not_consented"
    case consentDenied = "consent_denied"
    case neverAllowed = "never_allowed"
    case appNotAllowed = "app_not_allowed"
    case notRunning = "not_running"
    case noScreenshot = "no_screenshot"
    case outside
    case covered
    case console
    case secureInput = "secure_input"
    case ownerActive = "owner_active"
    case failed
}

struct Refusal: Error, Equatable {
    let code: Code
    let message: String
    init(_ code: Code, _ message: String) {
        self.code = code
        self.message = message
    }
}

/// What the owner allowed in the helper's own window: these apps, for this
/// project, until then. Bundle ids compare without case.
struct Consent: Equatable {
    let project: String
    let apps: [String]
    let until: Date

    func covers(_ bundleID: String) -> Bool {
        let id = bundleID.lowercased()
        return !id.isEmpty && apps.contains { $0.lowercased() == id }
    }
}

struct DisplayInfo: Equatable {
    var width = 0
    var height = 0
    var scale = 1.0
}

struct AppInfo: Equatable {
    let id: String
    let name: String
}

struct Request {
    let id: Int
    let op: String
    let args: [String: Any]

    func string(_ key: String) -> String? { args[key] as? String }

    /// A JSON number; `true` and `false` are not numbers.
    func number(_ key: String) -> Double? {
        guard let n = args[key] as? NSNumber, CFGetTypeID(n) != CFBooleanGetTypeID() else { return nil }
        let d = n.doubleValue
        return d.isFinite ? d : nil
    }

    func integer(_ key: String) -> Int? {
        guard let d = number(key), d == d.rounded(), abs(d) < 1e9 else { return nil }
        return Int(d)
    }

    func strings(_ key: String) -> [String]? {
        guard let list = args[key] as? [Any] else { return nil }
        var out: [String] = []
        for item in list {
            guard let s = item as? String else { return nil }
            out.append(s)
        }
        return out
    }
}

enum Parsed {
    case request(Request)
    case refused(id: Int, Refusal)
}

/// One line of stdin. A line that is not a JSON object is answered with id 0.
func parseRequest(_ line: String) -> Parsed {
    guard line.utf8.count <= maxLineBytes else {
        return .refused(id: 0, Refusal(.badRequest, "the request line is longer than \(maxLineBytes) bytes"))
    }
    guard let data = line.data(using: .utf8),
          let object = try? JSONSerialization.jsonObject(with: data),
          let fields = object as? [String: Any]
    else {
        return .refused(id: 0, Refusal(.badRequest, "the line is not one JSON object"))
    }
    guard let n = fields["id"] as? NSNumber, CFGetTypeID(n) != CFBooleanGetTypeID(),
          n.doubleValue == n.doubleValue.rounded(), abs(n.doubleValue) < 9e15
    else {
        return .refused(id: 0, Refusal(.badRequest, "id must be a whole number"))
    }
    let id = Int(n.doubleValue)
    guard let op = fields["op"] as? String, !op.isEmpty else {
        return .refused(id: id, Refusal(.badRequest, "op is missing"))
    }
    return .request(Request(id: id, op: op, args: fields))
}

/// One line of stdout, keys sorted so the same reply is the same bytes.
func encodeLine(_ object: [String: Any]) -> String {
    guard JSONSerialization.isValidJSONObject(object),
          let data = try? JSONSerialization.data(withJSONObject: object, options: [.sortedKeys, .withoutEscapingSlashes]),
          let text = String(data: data, encoding: .utf8)
    else {
        return "{\"code\":\"failed\",\"id\":0,\"message\":\"the reply could not be encoded\",\"ok\":false}"
    }
    return text
}

func okLine(id: Int, _ fields: [String: Any] = [:]) -> String {
    var object = fields
    object["id"] = id
    object["ok"] = true
    return encodeLine(object)
}

func refusalLine(id: Int, _ refusal: Refusal) -> String {
    encodeLine(["id": id, "ok": false, "code": refusal.code.rawValue, "message": refusal.message])
}

func rfc3339(_ date: Date) -> String {
    let formatter = ISO8601DateFormatter()
    formatter.formatOptions = [.withInternetDateTime]
    formatter.timeZone = TimeZone(secondsFromGMT: 0)
    return formatter.string(from: date)
}

/// The fields of every reply that is not a refusal, one function per op.
enum Reply {
    static func hello(version: String, pid: Int32, selfResponsible: Bool, macos: String, parent: String) -> [String: Any] {
        ["protocol": protocolVersion, "version": version, "pid": Int(pid),
         "self_responsible": selfResponsible, "macos": macos, "parent": parent]
    }

    static func consentFields(_ consent: Consent) -> [String: Any] {
        ["project": consent.project, "apps": consent.apps, "until": rfc3339(consent.until)]
    }

    static func status(screen: Bool, accessibility: Bool, gui: Bool, locked: Bool, secureInput: Bool,
                       display: DisplayInfo, consent: Consent?) -> [String: Any] {
        ["screen": screen, "accessibility": accessibility, "gui": gui, "locked": locked,
         "secure_input": secureInput,
         "display": ["width": display.width, "height": display.height, "scale": display.scale] as [String: Any],
         "consent": consent.map { consentFields($0) as Any } ?? NSNull()]
    }

    static func apps(_ list: [AppInfo]) -> [String: Any] {
        ["apps": list.map { app -> [String: Any] in
            ["id": app.id, "name": app.name, "running": true, "refused": neverAllowed(app.id) ?? ""]
        }]
    }

    static func request(screen: Bool, accessibility: Bool) -> [String: Any] {
        ["screen": screen, "accessibility": accessibility]
    }

    static func consent(_ consent: Consent) -> [String: Any] {
        var fields = consentFields(consent)
        fields["granted"] = true
        return fields
    }

    static func screenshot(data: String, width: Int, height: Int, sha256: String, apps: [String], front: String) -> [String: Any] {
        ["media_type": "image/jpeg", "data": data, "width": width, "height": height,
         "sha256": sha256, "apps": apps, "front": front]
    }

    static func probe(app: String, name: String, allowed: Bool, code: String) -> [String: Any] {
        ["app": app, "name": name, "allowed": allowed, "code": code]
    }

    /// `clicks`: how many clicks went out, 1 where the second of a double
    /// click was held back because the first changed what was there.
    static func click(app: String, name: String, front: String, clicks: Int) -> [String: Any] {
        ["app": app, "name": name, "front": front, "clicks": clicks]
    }

    static func scroll(app: String, name: String) -> [String: Any] {
        ["app": app, "name": name]
    }

    static func typed(app: String, typed: Int) -> [String: Any] {
        ["app": app, "typed": typed]
    }

    static func app(_ app: String) -> [String: Any] {
        ["app": app]
    }

    static func check(capture: Bool, click: Bool, type: Bool, key: Bool, detail: String) -> [String: Any] {
        ["capture": capture, "click": click, "type": type, "key": key, "detail": detail]
    }
}
