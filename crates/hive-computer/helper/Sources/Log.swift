// The helper's own record, in the unified log, which no user process can
// edit:
//   log show --predicate 'subsystem == "dev.hivefleet.hive.computer-use"'
// One line per op carried out or refused: the op, the app, the point, the
// code of a refusal, the length of a typed text. Never the text, never a
// window title, never image data.

import Foundation
import os

let knownOps: Set<String> = [
    "hello", "status", "apps", "request", "consent", "screenshot", "probe", "click", "scroll",
    "type", "key", "focus", "check", "stop",
]

struct ActionRecord: Equatable {
    var op: String
    var app: String?
    var x: Double?
    var y: Double?
    /// "ok", or the code of the refusal.
    var code: String
    var length: Int?
}

/// The line that is logged. Every part is checked here, so nothing a caller
/// wrote reaches the log as it came: an op that is not one of ours is
/// "unknown", an app that is not shaped like a bundle id is "invalid".
func logLine(_ record: ActionRecord) -> String {
    var parts = ["op=\(knownOps.contains(record.op) ? record.op : "unknown")"]
    if let app = record.app, !app.isEmpty {
        parts.append("app=\(validBundleID(app) ? app : "invalid")")
    }
    if let x = record.x, let y = record.y, x.isFinite, y.isFinite, abs(x) < 1e6, abs(y) < 1e6 {
        parts.append("x=\(Int(x.rounded())) y=\(Int(y.rounded()))")
    }
    if let length = record.length { parts.append("len=\(length)") }
    let known = record.code == "ok" || Code(rawValue: record.code) != nil
    parts.append("code=\(known ? record.code : "unknown")")
    return parts.joined(separator: " ")
}

enum Log {
    private static let logger = Logger(subsystem: "dev.hivefleet.hive.computer-use", category: "action")

    static func action(_ record: ActionRecord) {
        let line = logLine(record)
        if record.code == "ok" {
            logger.notice("\(line, privacy: .public)")
        } else {
            logger.error("\(line, privacy: .public)")
        }
    }

    /// The owner's own acts in the helper's window and menu: allow, deny, stop.
    static func owner(_ what: String) {
        logger.notice("owner=\(what, privacy: .public)")
    }
}
