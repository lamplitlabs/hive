// `caller`: what macOS grants the program it holds responsible for whoever
// started this process. `serve` re-starts itself disclaimed so that the
// helper answers for itself; this mode does not, so the helper is that
// program's responsibility and the two checks below, which never prompt,
// answer for it.
//
// Hive shows the answer on the Computer use card. A `hive` that holds
// Screen Recording or Accessibility itself hands it to every agent's shell,
// around every rule the helper enforces (docs/design/computer-use.md,
// section 1), and only the owner can take it away, in System Settings.

import ApplicationServices
import CoreGraphics
import Foundation

/// The pid macOS holds responsible for this process; 0 when that cannot be
/// told.
func responsiblePid() -> pid_t {
    guard let symbol = dlsym(UnsafeMutableRawPointer(bitPattern: -2), "responsibility_get_pid_responsible_for_pid") else { return 0 }
    typealias Responsible = @convention(c) (pid_t) -> pid_t
    return unsafeBitCast(symbol, to: Responsible.self)(getpid())
}

/// The line `caller` prints. `screen` and `accessibility` are left out when
/// they would not be the caller's: the helper answers for itself, there is
/// no desktop session to ask in, or the responsible program is not known.
func callerFields(responsible: String, own: Bool, gui: Bool, screen: Bool, accessibility: Bool) -> [String: Any] {
    var fields: [String: Any] = ["responsible": own ? "" : responsible]
    if !own, gui, !responsible.isEmpty {
        fields["screen"] = screen
        fields["accessibility"] = accessibility
    }
    return fields
}

func callerLine() -> String {
    let pid = responsiblePid()
    let own = pid == getpid()
    let gui = Platform.session().gui
    let known = pid > 0 && !own && gui
    return encodeLine(callerFields(
        responsible: pid > 0 ? pathOfProcess(pid) : "", own: own, gui: gui,
        screen: known && CGPreflightScreenCaptureAccess(),
        accessibility: known && AXIsProcessTrusted()))
}
