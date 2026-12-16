//! Keys: what the agent names (`Enter`, `cmd+a`, `shift+Tab`) and what the
//! console passes on from the owner's keyboard, as the key events a page
//! gets.

use serde_json::{Value, json};

/// The modifier bits of a key or mouse event.
pub const ALT: u8 = 1;
pub const CTRL: u8 = 2;
pub const META: u8 = 4;
pub const SHIFT: u8 = 8;

/// One key, as a page's `keydown` describes it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Key {
    /// `KeyboardEvent.key`: `a`, `A`, `Enter`, `ArrowLeft`.
    pub key: String,
    /// `KeyboardEvent.code`: `KeyA`, `Enter`, `ArrowLeft`.
    pub code: String,
    /// `KeyboardEvent.keyCode`.
    pub key_code: u32,
    /// What the key types; empty for a key that types nothing.
    pub text: String,
    pub modifiers: u8,
}

/// Named keys: the name as the agent may write it (lower case), the DOM
/// key, the DOM code, the key code, and what it types.
const NAMED: &[(&str, &str, &str, u32, &str)] = &[
    ("enter", "Enter", "Enter", 13, "\r"),
    ("return", "Enter", "Enter", 13, "\r"),
    ("tab", "Tab", "Tab", 9, ""),
    ("escape", "Escape", "Escape", 27, ""),
    ("esc", "Escape", "Escape", 27, ""),
    ("backspace", "Backspace", "Backspace", 8, ""),
    ("delete", "Delete", "Delete", 46, ""),
    ("space", " ", "Space", 32, " "),
    ("arrowleft", "ArrowLeft", "ArrowLeft", 37, ""),
    ("left", "ArrowLeft", "ArrowLeft", 37, ""),
    ("arrowup", "ArrowUp", "ArrowUp", 38, ""),
    ("up", "ArrowUp", "ArrowUp", 38, ""),
    ("arrowright", "ArrowRight", "ArrowRight", 39, ""),
    ("right", "ArrowRight", "ArrowRight", 39, ""),
    ("arrowdown", "ArrowDown", "ArrowDown", 40, ""),
    ("down", "ArrowDown", "ArrowDown", 40, ""),
    ("home", "Home", "Home", 36, ""),
    ("end", "End", "End", 35, ""),
    ("pageup", "PageUp", "PageUp", 33, ""),
    ("pagedown", "PageDown", "PageDown", 34, ""),
    ("insert", "Insert", "Insert", 45, ""),
];

/// Punctuation on a US keyboard: the character, its shifted twin, the
/// code and the key code.
const PUNCTUATION: &[(char, char, &str, u32)] = &[
    ('-', '_', "Minus", 189),
    ('=', '+', "Equal", 187),
    ('[', '{', "BracketLeft", 219),
    (']', '}', "BracketRight", 221),
    ('\\', '|', "Backslash", 220),
    (';', ':', "Semicolon", 186),
    ('\'', '"', "Quote", 222),
    (',', '<', "Comma", 188),
    ('.', '>', "Period", 190),
    ('/', '?', "Slash", 191),
    ('`', '~', "Backquote", 192),
];

const DIGIT_SHIFTED: &[u8; 10] = b")!@#$%^&*(";

/// Reads a key the agent named: a named key, a single character, or
/// either with modifiers in front (`cmd+shift+z`, `ctrl+k`, `alt+Enter`).
pub fn parse(name: &str) -> Result<Key, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("name a key: Enter, Tab, Escape, ArrowDown, a, cmd+a".to_string());
    }
    // `+` alone, or as the last part (`ctrl++`), is the plus key.
    let (mods, last) = match name.strip_suffix('+') {
        Some(rest) if !name.eq("+") => (rest.trim_end_matches('+'), "+"),
        _ if name == "+" => ("", "+"),
        _ => match name.rsplit_once('+') {
            Some((mods, last)) => (mods, last),
            None => ("", name),
        },
    };
    let mut modifiers = 0u8;
    for m in mods.split('+').filter(|m| !m.trim().is_empty()) {
        modifiers |= match m.trim().to_ascii_lowercase().as_str() {
            "cmd" | "command" | "meta" | "super" | "win" => META,
            "ctrl" | "control" => CTRL,
            "alt" | "option" | "opt" => ALT,
            "shift" => SHIFT,
            // What the platform uses for its shortcuts.
            "mod" | "cmdorctrl" => {
                if cfg!(target_os = "macos") {
                    META
                } else {
                    CTRL
                }
            }
            other => {
                return Err(format!(
                    "{other:?} is not a modifier: use cmd, ctrl, alt or shift before the key, as in cmd+a"
                ));
            }
        };
    }
    let last = last.trim();
    let lower = last.to_ascii_lowercase();
    if let Some((_, key, code, key_code, text)) = NAMED.iter().find(|n| n.0 == lower) {
        // A chord types nothing: ctrl+Enter is not a line break.
        let types = modifiers & (CTRL | META | ALT) == 0;
        return Ok(Key {
            key: (*key).to_string(),
            code: (*code).to_string(),
            key_code: *key_code,
            text: if types {
                (*text).to_string()
            } else {
                String::new()
            },
            modifiers,
        });
    }
    if let Some(n) = lower.strip_prefix('f').and_then(|n| n.parse::<u32>().ok())
        && (1..=12).contains(&n)
    {
        return Ok(Key {
            key: format!("F{n}"),
            code: format!("F{n}"),
            key_code: 111 + n,
            text: String::new(),
            modifiers,
        });
    }
    let mut chars = last.chars();
    let (Some(c), None) = (chars.next(), chars.next()) else {
        return Err(format!(
            "{last:?} is not a key: use a single character or a name such as Enter, Tab, Escape, Backspace, Delete, Space, ArrowUp, ArrowDown, ArrowLeft, ArrowRight, Home, End, PageUp, PageDown, F1-F12, with cmd, ctrl, alt or shift in front (cmd+a). To type words use the type action."
        ));
    };
    // In a chord the letter's case says nothing: people write Ctrl+K and
    // mean the k key; shift is named when it is meant.
    let c = if modifiers != 0 {
        c.to_ascii_lowercase()
    } else {
        c
    };
    Ok(character(c, modifiers))
}

/// The key that types `c`, with the modifiers already held.
pub fn character(c: char, mut modifiers: u8) -> Key {
    let chord = modifiers & (CTRL | META) != 0;
    let (key, code, key_code) = if c.is_ascii_alphabetic() {
        let upper = c.to_ascii_uppercase();
        if c.is_ascii_uppercase() {
            modifiers |= SHIFT;
        }
        let key = if modifiers & SHIFT != 0 {
            upper
        } else {
            c.to_ascii_lowercase()
        };
        (key.to_string(), format!("Key{upper}"), upper as u32)
    } else if c.is_ascii_digit() {
        (c.to_string(), format!("Digit{c}"), c as u32)
    } else if let Some(d) = DIGIT_SHIFTED.iter().position(|s| *s as char == c) {
        modifiers |= SHIFT;
        (c.to_string(), format!("Digit{d}"), 48 + d as u32)
    } else if let Some((plain, shifted, code, key_code)) =
        PUNCTUATION.iter().find(|p| p.0 == c || p.1 == c)
    {
        if *shifted == c {
            modifiers |= SHIFT;
        }
        let _ = plain;
        (c.to_string(), (*code).to_string(), *key_code)
    } else if c == ' ' {
        (" ".to_string(), "Space".to_string(), 32)
    } else {
        // A character no US key types: the page gets it as text.
        (c.to_string(), String::new(), 0)
    };
    Key {
        text: if chord { String::new() } else { key.clone() },
        key,
        code,
        key_code,
        modifiers,
    }
}

/// A key as the console passes it on from the owner's keyboard (the
/// fields of a page's `KeyboardEvent`). What a browser leaves out is
/// filled in: Enter types a line break (a form is sent on that, not on
/// the key going down), and a key without a code number gets the one its
/// name has.
pub fn from_dom(key: &str, code: &str, key_code: u32, text: &str, modifiers: u8) -> Key {
    let chord = modifiers & (CTRL | META | ALT) != 0;
    let lower = key.to_ascii_lowercase();
    let named = NAMED
        .iter()
        .find(|n| n.1.eq_ignore_ascii_case(key) && n.0 == lower);
    let mut out = Key {
        key: key.to_string(),
        code: code.to_string(),
        key_code,
        text: if chord && modifiers & (CTRL | META) != 0 {
            String::new()
        } else {
            text.to_string()
        },
        modifiers,
    };
    if let Some((_, dom_key, dom_code, number, types)) = named {
        out.key = (*dom_key).to_string();
        if out.code.is_empty() {
            out.code = (*dom_code).to_string();
        }
        if out.key_code == 0 {
            out.key_code = *number;
        }
        if out.text.is_empty() && !chord && *dom_key == "Enter" {
            out.text = (*types).to_string();
        }
    } else if out.key_code == 0 || out.code.is_empty() {
        let mut chars = key.chars();
        if let (Some(c), None) = (chars.next(), chars.next()) {
            let known = character(c, modifiers & !SHIFT);
            if out.key_code == 0 {
                out.key_code = known.key_code;
            }
            if out.code.is_empty() {
                out.code = known.code;
            }
        }
    }
    out
}

/// Whether the key is the platform's paste chord. The console sends what
/// was pasted as text, so the chord itself is never passed on.
pub fn is_paste(key: &Key, mac: bool) -> bool {
    let want = if mac { META } else { CTRL };
    key.modifiers & (ALT | CTRL | META) == want && key.key.eq_ignore_ascii_case("v")
}

/// The editing commands a chord stands for on a Mac. A page there gets
/// them from the system's text machinery, which a browser without a
/// window does not have, so they are named with the key.
pub fn mac_commands(key: &Key) -> Vec<&'static str> {
    let shift = key.modifiers & SHIFT != 0;
    if key.modifiers & META == 0 || key.modifiers & (CTRL | ALT) != 0 {
        return Vec::new();
    }
    match (key.key.to_ascii_lowercase().as_str(), shift) {
        ("a", false) => vec!["selectAll"],
        ("z", false) => vec!["undo"],
        ("z", true) => vec!["redo"],
        ("arrowleft", false) => vec!["moveToBeginningOfLine"],
        ("arrowleft", true) => vec!["moveToBeginningOfLineAndModifySelection"],
        ("arrowright", false) => vec!["moveToEndOfLine"],
        ("arrowright", true) => vec!["moveToEndOfLineAndModifySelection"],
        ("arrowup", false) => vec!["moveToBeginningOfDocument"],
        ("arrowup", true) => vec!["moveToBeginningOfDocumentAndModifySelection"],
        ("arrowdown", false) => vec!["moveToEndOfDocument"],
        ("arrowdown", true) => vec!["moveToEndOfDocumentAndModifySelection"],
        ("backspace", false) => vec!["deleteToBeginningOfLine"],
        _ => Vec::new(),
    }
}

/// Whether the key is the platform's copy (`c`) or cut (`x`) chord; the
/// letter when it is.
pub fn copy_or_cut(key: &Key, mac: bool) -> Option<char> {
    let want = if mac { META } else { CTRL };
    if key.modifiers & (ALT | CTRL | META) != want {
        return None;
    }
    match key.key.to_ascii_lowercase().as_str() {
        "c" => Some('c'),
        "x" => Some('x'),
        _ => None,
    }
}

/// The parameters of `Input.dispatchKeyEvent` for the key going down
/// (`down`) or up. `mac` adds the editing commands a Mac chord stands for.
pub fn event(key: &Key, down: bool, repeat: bool, mac: bool) -> Value {
    let mut p = json!({
        "type": if !down { "keyUp" } else if key.text.is_empty() { "rawKeyDown" } else { "keyDown" },
        "key": key.key,
        "code": key.code,
        "windowsVirtualKeyCode": key.key_code,
        "nativeVirtualKeyCode": key.key_code,
        "modifiers": key.modifiers,
    });
    if down {
        if !key.text.is_empty() {
            p["text"] = json!(key.text);
            p["unmodifiedText"] = json!(key.text);
        }
        if repeat {
            p["autoRepeat"] = json!(true);
        }
        if mac {
            let commands = mac_commands(key);
            if !commands.is_empty() {
                p["commands"] = json!(commands);
            }
        }
    }
    p
}

/// The key as a person writes it: `cmd+shift+Z`, `Enter`.
pub fn words(key: &Key) -> String {
    let mut out = String::new();
    for (bit, name) in [
        (CTRL, "ctrl"),
        (ALT, "alt"),
        (META, "cmd"),
        (SHIFT, "shift"),
    ] {
        if key.modifiers & bit != 0 {
            out.push_str(name);
            out.push('+');
        }
    }
    out.push_str(if key.key == " " { "Space" } else { &key.key });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn named_keys_and_chords_are_read() {
        let enter = parse("Enter").unwrap();
        assert_eq!(
            (
                enter.key.as_str(),
                enter.code.as_str(),
                enter.key_code,
                enter.text.as_str(),
                enter.modifiers
            ),
            ("Enter", "Enter", 13, "\r", 0)
        );
        let k = parse("cmd+shift+z").unwrap();
        assert_eq!(
            (
                k.key.as_str(),
                k.code.as_str(),
                k.key_code,
                k.text.as_str(),
                k.modifiers
            ),
            ("Z", "KeyZ", 90, "", META | SHIFT)
        );
        assert_eq!(words(&k), "cmd+shift+Z");
        let k = parse(" Ctrl + K ").unwrap();
        assert_eq!(
            (
                k.key.as_str(),
                k.code.as_str(),
                k.text.as_str(),
                k.modifiers
            ),
            ("k", "KeyK", "", CTRL)
        );
        let k = parse("shift+Tab").unwrap();
        assert_eq!((k.key.as_str(), k.key_code, k.modifiers), ("Tab", 9, SHIFT));
        let k = parse("alt+ArrowLeft").unwrap();
        assert_eq!(
            (k.key.as_str(), k.key_code, k.modifiers),
            ("ArrowLeft", 37, ALT)
        );
        // A chord with Enter types no line break.
        assert_eq!(parse("ctrl+Enter").unwrap().text, "");
        assert_eq!(parse("F5").unwrap().key_code, 116);
        assert_eq!(parse("esc").unwrap().key, "Escape");
        assert_eq!(parse("space").unwrap().text, " ");
    }

    #[test]
    fn single_characters_know_their_key() {
        let a = parse("a").unwrap();
        assert_eq!(
            (
                a.key.as_str(),
                a.code.as_str(),
                a.key_code,
                a.text.as_str(),
                a.modifiers
            ),
            ("a", "KeyA", 65, "a", 0)
        );
        let big = parse("A").unwrap();
        assert_eq!(
            (big.key.as_str(), big.text.as_str(), big.modifiers),
            ("A", "A", SHIFT)
        );
        let bang = parse("!").unwrap();
        assert_eq!(
            (
                bang.key.as_str(),
                bang.code.as_str(),
                bang.key_code,
                bang.modifiers
            ),
            ("!", "Digit1", 49, SHIFT)
        );
        let slash = parse("/").unwrap();
        assert_eq!(
            (slash.code.as_str(), slash.key_code, slash.modifiers),
            ("Slash", 191, 0)
        );
        let q = parse("?").unwrap();
        assert_eq!((q.code.as_str(), q.modifiers), ("Slash", SHIFT));
        let plus = parse("+").unwrap();
        assert_eq!(
            (plus.key.as_str(), plus.code.as_str(), plus.modifiers),
            ("+", "Equal", SHIFT)
        );
        let zoom = parse("ctrl++").unwrap();
        assert_eq!(
            (zoom.key.as_str(), zoom.modifiers, zoom.text.as_str()),
            ("+", CTRL | SHIFT, "")
        );
        let e = parse("é").unwrap();
        assert_eq!(
            (e.key.as_str(), e.code.as_str(), e.text.as_str()),
            ("é", "", "é")
        );
    }

    #[test]
    fn what_is_not_a_key_says_how_to_name_one() {
        assert!(parse("").unwrap_err().contains("name a key"));
        assert!(parse("hello").unwrap_err().contains("use the type action"));
        assert!(parse("hyper+a").unwrap_err().contains("not a modifier"));
    }

    #[test]
    fn a_key_from_the_owners_keyboard_is_completed() {
        // What a browser reports for Enter: no text. The page needs it.
        let enter = from_dom("Enter", "Enter", 13, "", 0);
        assert_eq!(enter.text, "\r");
        assert_eq!(event(&enter, true, false, false)["type"], "keyDown");
        assert_eq!(
            from_dom("Enter", "NumpadEnter", 13, "", CTRL).text,
            "",
            "a chord types nothing"
        );
        let a = from_dom("a", "", 0, "a", 0);
        assert_eq!(
            (a.code.as_str(), a.key_code, a.text.as_str()),
            ("KeyA", 65, "a")
        );
        let all = from_dom("a", "KeyA", 65, "a", META);
        assert_eq!(all.text, "", "cmd+a types no letter");
        let tab = from_dom("Tab", "", 0, "", SHIFT);
        assert_eq!(
            (tab.code.as_str(), tab.key_code, tab.text.as_str()),
            ("Tab", 9, "")
        );
        let umlaut = from_dom("ü", "BracketLeft", 219, "ü", 0);
        assert_eq!(
            (
                umlaut.key.as_str(),
                umlaut.code.as_str(),
                umlaut.text.as_str()
            ),
            ("ü", "BracketLeft", "ü")
        );
        assert!(is_paste(&from_dom("v", "KeyV", 86, "", META), true));
        assert!(!is_paste(&from_dom("v", "KeyV", 86, "", META), false));
        assert!(is_paste(&from_dom("V", "KeyV", 86, "", CTRL), false));
        assert!(!is_paste(&from_dom("v", "KeyV", 86, "v", 0), true));
    }

    #[test]
    fn events_carry_text_only_for_keys_that_type() {
        let a = event(&parse("a").unwrap(), true, false, true);
        assert_eq!(a["type"], "keyDown");
        assert_eq!(a["text"], "a");
        assert!(a.get("commands").is_none());
        let up = event(&parse("a").unwrap(), false, false, true);
        assert_eq!(up["type"], "keyUp");
        assert!(up.get("text").is_none());
        let esc = event(&parse("Escape").unwrap(), true, true, true);
        assert_eq!(esc["type"], "rawKeyDown");
        assert_eq!(esc["autoRepeat"], true);
        assert_eq!(esc["windowsVirtualKeyCode"], 27);
    }

    #[test]
    fn a_mac_chord_names_its_editing_command_and_other_systems_get_none() {
        let all = parse("cmd+a").unwrap();
        assert_eq!(
            event(&all, true, false, true)["commands"],
            json!(["selectAll"])
        );
        assert!(event(&all, true, false, false).get("commands").is_none());
        assert!(
            event(&all, false, false, true).get("commands").is_none(),
            "a key going up runs nothing"
        );
        assert_eq!(mac_commands(&parse("cmd+shift+z").unwrap()), ["redo"]);
        assert_eq!(
            mac_commands(&parse("cmd+shift+ArrowLeft").unwrap()),
            ["moveToBeginningOfLineAndModifySelection"]
        );
        assert!(mac_commands(&parse("ctrl+a").unwrap()).is_empty());
        assert!(mac_commands(&parse("a").unwrap()).is_empty());
        // Copy and cut are never the browser's own: the selection is read
        // and handed to whoever pressed the keys.
        assert!(mac_commands(&parse("cmd+c").unwrap()).is_empty());
        assert_eq!(copy_or_cut(&parse("cmd+c").unwrap(), true), Some('c'));
        assert_eq!(copy_or_cut(&parse("cmd+x").unwrap(), true), Some('x'));
        assert_eq!(copy_or_cut(&parse("ctrl+c").unwrap(), true), None);
        assert_eq!(copy_or_cut(&parse("ctrl+c").unwrap(), false), Some('c'));
        assert_eq!(copy_or_cut(&parse("cmd+shift+c").unwrap(), true), Some('c'));
        assert_eq!(copy_or_cut(&parse("c").unwrap(), true), None);
    }
}
