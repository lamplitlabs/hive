// Hive Computer Use: the one program that holds the macOS permissions an
// agent needs to see and work the owner's screen, and the only place the
// rules of docs/design/computer-use.md (section 3.2) are enforced.
//
//   hive-computer-use serve      the protocol of section 3.1 on stdin/stdout
//   hive-computer-use selftest   the rules as pure logic, with no screen
//   hive-computer-use render-consent [--dark]
//                                the consent window for a fixed example, as
//                                a base64 PNG on stdout; nothing on screen
//   hive-computer-use caller     what macOS grants the program responsible
//                                for the caller, as one JSON line; asks
//                                nothing and shows nothing (Caller.swift)

import Foundation

func usage() -> Never {
    let words = """
    usage: hive-computer-use serve | selftest | render-consent [--dark] | caller
    serve: one JSON request per line on stdin, one reply per line on stdout.
    selftest: checks the helper's rules with no screen and no permission.
    render-consent: prints the consent window for a fixed example as a base64 PNG.
    caller: prints what macOS grants the program responsible for the caller.

    """
    FileHandle.standardError.write(Data(words.utf8))
    exit(2)
}

// Before anything else, in every mode: see Disclaim.swift.
dropInheritedExceptionPorts()

let commandLineWords = Array(CommandLine.arguments.dropFirst())
switch commandLineWords.first ?? "" {
case "serve" where commandLineWords.count == 1:
    restartDisclaimedIfNeeded()
    Server(responsible: selfResponsible(), cleanStart: !foreignEnvironment()).run()
case "selftest" where commandLineWords.count == 1:
    exit(runSelftest())
case "caller" where commandLineWords.count == 1:
    // Not disclaimed, on purpose: the answer is the caller's, not the helper's.
    print(callerLine())
    exit(0)
case "render-consent" where commandLineWords.count == 1 || commandLineWords == ["render-consent", "--dark"]:
    guard Platform.session().gui else {
        FileHandle.standardError.write(Data("hive-computer-use: render-consent needs a desktop session\n".utf8))
        exit(1)
    }
    guard ConsentController.programmaticPressIgnored() else {
        FileHandle.standardError.write(Data("hive-computer-use: a press that no mouse made was not ignored by the consent window\n".utf8))
        exit(1)
    }
    guard StatusMenu.menuStops() else {
        FileHandle.standardError.write(Data("hive-computer-use: the menu of the menu-bar item does not name the apps or its Stop does not stop\n".utf8))
        exit(1)
    }
    guard let png = renderConsentPNG(dark: commandLineWords.count == 2) else {
        FileHandle.standardError.write(Data("hive-computer-use: the window could not be drawn\n".utf8))
        exit(1)
    }
    print(png.base64EncodedString())
    exit(0)
default:
    usage()
}
