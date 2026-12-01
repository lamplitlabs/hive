// The `key` and `type` arguments, parsed. Pure: `selftest` runs all of it.
// Chords use the US key positions (virtual key codes); typed text goes as
// characters and does not depend on the keyboard layout.

import CoreGraphics
import Foundation

struct KeyChord: Equatable {
    var keyCode: UInt16
    var command = false
    var shift = false
    var option = false
    var control = false
    /// The arrow, paging and function keys carry these flags on a real keyboard.
    var function = false
    var numericPad = false

    var flags: CGEventFlags {
        var f: CGEventFlags = []
        if command { f.insert(.maskCommand) }
        if shift { f.insert(.maskShift) }
        if option { f.insert(.maskAlternate) }
        if control { f.insert(.maskControl) }
        if function { f.insert(.maskSecondaryFn) }
        if numericPad { f.insert(.maskNumericPad) }
        return f
    }
}

let returnKeyCode: UInt16 = 36
let tabKeyCode: UInt16 = 48

private let letterKeyCodes: [Character: UInt16] = [
    "a": 0, "s": 1, "d": 2, "f": 3, "h": 4, "g": 5, "z": 6, "x": 7, "c": 8, "v": 9, "b": 11,
    "q": 12, "w": 13, "e": 14, "r": 15, "y": 16, "t": 17, "o": 31, "u": 32, "i": 34, "p": 35,
    "l": 37, "j": 38, "k": 40, "n": 45, "m": 46,
    "1": 18, "2": 19, "3": 20, "4": 21, "6": 22, "5": 23, "9": 25, "7": 26, "8": 28, "0": 29,
    "=": 24, "-": 27, "]": 30, "[": 33, "'": 39, ";": 41, "\\": 42, ",": 43, "/": 44, ".": 47, "`": 50,
]

private let namedKeyCodes: [String: UInt16] = [
    "return": 36, "enter": 36, "tab": 48, "space": 49, "delete": 51, "backspace": 51,
    "escape": 53, "esc": 53, "forwarddelete": 117,
    "home": 115, "pageup": 116, "end": 119, "pagedown": 121,
    "left": 123, "right": 124, "down": 125, "up": 126,
    "f1": 122, "f2": 120, "f3": 99, "f4": 118, "f5": 96, "f6": 97,
    "f7": 98, "f8": 100, "f9": 101, "f10": 109, "f11": 103, "f12": 111,
    "minus": 27, "equal": 24, "comma": 43, "period": 47, "slash": 44, "semicolon": 41,
    "quote": 39, "backslash": 42, "leftbracket": 33, "rightbracket": 30, "grave": 50,
]

private let arrowKeyCodes: Set<UInt16> = [123, 124, 125, 126]
private let functionKeyCodes: Set<UInt16> = [
    115, 116, 117, 119, 121, 122, 120, 99, 118, 96, 97, 98, 100, 101, 109, 103, 111,
]

/// `return`, `cmd+l`, `shift+tab`, `ctrl+alt+f5`: modifiers first, one key
/// last, joined by `+`, in any letter case.
func parseKey(_ text: String?) -> Result<KeyChord, Refusal> {
    guard let text else { return .failure(Refusal(.badRequest, "key is missing")) }
    let spec = text.trimmingCharacters(in: .whitespaces).lowercased()
    guard !spec.isEmpty, spec.count <= 40 else {
        return .failure(Refusal(.badRequest, "key must be one key or a chord such as cmd+l"))
    }
    var parts = spec.split(separator: "+", omittingEmptySubsequences: false).map(String.init)
    // `cmd++` is cmd with the `+` key, which sits on `=` in the US layout.
    if parts.count >= 2, parts[parts.count - 1].isEmpty, parts[parts.count - 2].isEmpty {
        parts.removeLast(2)
        parts.append("=")
    } else if spec == "+" {
        parts = ["="]
    }
    guard let name = parts.last, !name.isEmpty else {
        return .failure(Refusal(.badRequest, "key names no key"))
    }
    let code: UInt16
    if let named = namedKeyCodes[name] {
        code = named
    } else if name.count == 1, let c = name.first, let single = letterKeyCodes[c] {
        code = single
    } else {
        return .failure(Refusal(.badRequest, "unknown key: use return, tab, escape, space, delete, an arrow, home, end, pageup, pagedown, f1 to f12, a letter or a digit"))
    }
    var chord = KeyChord(keyCode: code)
    chord.function = functionKeyCodes.contains(code) || arrowKeyCodes.contains(code)
    chord.numericPad = arrowKeyCodes.contains(code)
    for modifier in parts.dropLast() {
        switch modifier {
        case "cmd", "command":
            guard !chord.command else { return .failure(Refusal(.badRequest, "cmd is named twice")) }
            chord.command = true
        case "shift":
            guard !chord.shift else { return .failure(Refusal(.badRequest, "shift is named twice")) }
            chord.shift = true
        case "alt", "option", "opt":
            guard !chord.option else { return .failure(Refusal(.badRequest, "alt is named twice")) }
            chord.option = true
        case "ctrl", "control":
            guard !chord.control else { return .failure(Refusal(.badRequest, "ctrl is named twice")) }
            chord.control = true
        default:
            return .failure(Refusal(.badRequest, "unknown modifier: use cmd, shift, alt or ctrl before the key"))
        }
    }
    return .success(chord)
}

/// One event of a typed text.
enum TypeStep: Equatable {
    /// Sent as a Unicode string on one key event.
    case text(String)
    /// The Return key; `scalars` is 1, or 2 for a CR LF pair.
    case lineBreak(scalars: Int)
    /// The Tab key.
    case tab

    /// How many characters (Unicode scalars) of the text this step is.
    var scalars: Int {
        switch self {
        case .text(let s): return s.unicodeScalars.count
        case .lineBreak(let n): return n
        case .tab: return 1
        }
    }
}

let typeChunkCharacters = 8
/// A key event carries at most 20 UTF-16 units.
let typeChunkUnits = 16

/// A text as the events that type it. At most 2000 characters, counted as
/// Unicode scalars; no control character but a line break or a tab (`key`
/// is for those).
func typePlan(_ text: String?) -> Result<[TypeStep], Refusal> {
    guard let text else { return .failure(Refusal(.badRequest, "text is missing")) }
    guard !text.isEmpty else { return .failure(Refusal(.badRequest, "text is empty")) }
    guard text.unicodeScalars.count <= maxTypedCharacters else {
        return .failure(Refusal(.badRequest, "text is longer than \(maxTypedCharacters) characters"))
    }
    var steps: [TypeStep] = []
    var chunk = ""
    var chunkCharacters = 0
    func flush() {
        if !chunk.isEmpty { steps.append(.text(chunk)) }
        chunk = ""
        chunkCharacters = 0
    }
    for character in text {
        if character.isNewline {
            flush()
            steps.append(.lineBreak(scalars: character.unicodeScalars.count))
            continue
        }
        if character == "\t" {
            flush()
            steps.append(.tab)
            continue
        }
        for scalar in character.unicodeScalars {
            switch scalar.properties.generalCategory {
            case .control, .surrogate, .unassigned:
                return .failure(Refusal(.badRequest, "text holds a control character: use key for keys that are not text"))
            default:
                break
            }
        }
        let units = character.utf16.count
        if units > typeChunkUnits {
            // One very long cluster: cut between its scalars.
            flush()
            for scalar in character.unicodeScalars {
                let piece = String(scalar)
                if chunk.utf16.count + piece.utf16.count > typeChunkUnits { flush() }
                chunk.append(piece)
            }
            flush()
            continue
        }
        if chunkCharacters >= typeChunkCharacters || chunk.utf16.count + units > typeChunkUnits { flush() }
        chunk.append(character)
        chunkCharacters += 1
    }
    flush()
    return .success(steps)
}
