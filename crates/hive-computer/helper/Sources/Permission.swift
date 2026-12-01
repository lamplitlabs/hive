// The only code of the helper that can make macOS ask the owner for a
// permission, and it runs for the `request` op alone, which Hive sends when
// the owner presses the button for it. Everything else reads the grants
// with the preflight calls of Platform, which never prompt.

import AppKit
import ApplicationServices

enum Permission {
    static let panes = [
        "screen": "x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture",
        "accessibility": "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility",
    ]

    /// Asks macOS for the permission when it is not held, and opens its pane
    /// of System Settings, where the owner switches it on.
    static func ask(_ what: String) {
        switch what {
        case "screen":
            if !CGPreflightScreenCaptureAccess() { _ = CGRequestScreenCaptureAccess() }
        case "accessibility":
            if !AXIsProcessTrusted() {
                // "AXTrustedCheckOptionPrompt", the value of kAXTrustedCheckOptionPrompt.
                _ = AXIsProcessTrustedWithOptions(["AXTrustedCheckOptionPrompt": true] as CFDictionary)
            } else if !CGPreflightPostEventAccess() {
                _ = CGRequestPostEventAccess()
            }
        default:
            return
        }
        if let pane = panes[what], let url = URL(string: pane) { NSWorkspace.shared.open(url) }
    }
}
