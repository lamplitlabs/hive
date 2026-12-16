//! The `browser` tool: the agent of a hub session opens pages in the
//! session's own browser, reads them, clicks, types and takes pictures,
//! while the owner watches the same page in the console's Browser tab and
//! can use it too.
//!
//! The browser itself is [`hive_browser`]: one Chromium without a window
//! per session, driven over a pipe only the hub holds. This module is the
//! tool's side of it: what the model is offered, what one call means, the
//! line a call shows as, and where a picture goes. Whether a call may run
//! (a web site outside this machine asks the owner first) is the agent's
//! to decide, in `harness.rs`.

use crate::picture::{PICTURE_FOLLOWS, PictureFile};
use hive_browser::{Browser, guard};
use hive_provider::Tool;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

/// The name of the tool.
pub const BROWSER_TOOL: &str = "browser";

/// The setting that says whether sessions have a browser (`on`, `off`).
pub const BROWSER_SETTING: &str = "harness.browser";
/// The setting that names the browser program; empty: Hive finds one.
pub const BROWSER_PATH_SETTING: &str = "harness.browser_path";

/// Exit code of a call the browser could not do.
pub const BROWSER_FAILED_EXIT: i32 = 1;

/// The `browser` tool as the model sees it.
pub fn browser_tool() -> Tool {
    Tool {
        name: BROWSER_TOOL.to_string(),
        description: "The session's own browser, which you and the owner share: you open pages in it, read them, click, type and take pictures, and the owner watches the same page live in the console's Browser tab and can use it too (for a sign-in, a password or a code, ask them to do it there and read the page afterwards). Use it to look at what you build - start the dev server with bash background:true, then open its address - and for the before and after pictures of a change. \
action open goes to url (localhost:3000, a full address, or a file under your working folder) and returns the page as an outline: one line per thing on it, with a name in brackets ([e12]) on everything you can act on. Give that name as ref to click (double, right), hover, type (text; it replaces what the field holds unless append; submit presses Enter after), select (value: the choice's label), scroll (to: down, up, top, bottom, or ref) and screenshot (ref: only that element). \
An action that changes the page answers with what changed (- went, + came), so read again only when you need the whole page: read returns the outline (ref: one part of it; find: the lines that hold some words; plain: the page's words as text). key presses a key or chord where the focus is (Enter, Escape, Tab, ArrowDown, cmd+a). wait waits up to seconds for text to show on the page. screenshot shows you the page as a picture and saves it in the session's artifacts under name (full: the whole page, not only what shows). console returns what the page logged and the errors it threw; eval runs script in the page and returns its value. back, forward and reload move through the page's history; tab brings the page numbered tab to the front (close: closes it); dialog answers a message the page shows (accept, text); resize sets the page's size (width, height; 390 by 844 is a phone) and scheme (light, dark, auto); close ends the browser. \
Pages on this machine open freely; a web site asks the owner first. A name belongs to its page: once the page moved, use the names of the new outline.".to_string(),
        parameters: json!({
            "type": "object",
            "properties": {
                "action": {"type": "string", "enum": ["open", "read", "click", "hover", "type", "select", "key", "scroll", "wait", "screenshot", "console", "eval", "back", "forward", "reload", "tab", "dialog", "resize", "close"], "description": "What to do."},
                "description": {"type": "string", "description": "One short plain-English sentence saying what this does, for the owner watching."},
                "url": {"type": "string", "description": "open: the address - localhost:3000, a full http(s) address, or the path of a file under your working folder."},
                "ref": {"type": "string", "description": "click, hover, type, select, scroll, screenshot, read: the name of an element from the outline, such as e12."},
                "text": {"type": "string", "description": "type: what to type; wait: the words to wait for; dialog: what to type into a prompt."},
                "value": {"type": "string", "description": "select: the choice, by its label or value."},
                "key": {"type": "string", "description": "key: a key or chord - Enter, Escape, Tab, Backspace, ArrowDown, cmd+a, shift+Tab."},
                "to": {"type": "string", "description": "scroll: down, up, top or bottom (or give ref to scroll to an element)."},
                "find": {"type": "string", "description": "read: only the lines that hold these words."},
                "plain": {"type": "boolean", "description": "read: the page's words as plain text, not the outline."},
                "double": {"type": "boolean", "description": "click: a double click."},
                "right": {"type": "boolean", "description": "click: with the right button."},
                "append": {"type": "boolean", "description": "type: after what the field holds, not in its place."},
                "submit": {"type": "boolean", "description": "type: press Enter afterwards."},
                "seconds": {"type": "number", "description": "wait: how long at most (default 10, at most 60)."},
                "name": {"type": "string", "description": "screenshot: the file name to save under in the session's artifacts, such as after-settings.png."},
                "full": {"type": "boolean", "description": "screenshot: the whole page, not only what shows."},
                "script": {"type": "string", "description": "eval: a JavaScript expression; its value comes back."},
                "tab": {"type": "integer", "description": "tab: the page's number, as the outline's Tabs list numbers them."},
                "close": {"type": "boolean", "description": "tab: close that page."},
                "accept": {"type": "boolean", "description": "dialog: true for OK, false for Cancel."},
                "width": {"type": "integer", "description": "resize: the page's width in CSS pixels."},
                "height": {"type": "integer", "description": "resize: the page's height in CSS pixels."},
                "scheme": {"type": "string", "enum": ["light", "dark", "auto"], "description": "resize: the colour scheme the page is told the system has."}
            },
            "required": ["action"]
        }),
    }
}

/// One call of the tool.
#[derive(Clone, Debug, PartialEq)]
pub enum BrowserAction {
    Open {
        url: String,
    },
    Read {
        part: Option<String>,
        find: Option<String>,
        plain: bool,
    },
    Click {
        name: String,
        double: bool,
        right: bool,
    },
    Hover {
        name: String,
    },
    Type {
        name: Option<String>,
        text: String,
        append: bool,
        submit: bool,
    },
    Select {
        name: String,
        value: String,
    },
    Key {
        key: String,
    },
    Scroll {
        to: String,
    },
    Wait {
        text: Option<String>,
        seconds: f64,
    },
    Screenshot {
        part: Option<String>,
        file: Option<String>,
        full: bool,
    },
    Console,
    Eval {
        script: String,
    },
    /// `back`, `forward` or `reload`.
    Travel(&'static str),
    Tab {
        number: usize,
        close: bool,
    },
    Dialog {
        accept: bool,
        text: String,
    },
    Resize {
        width: u32,
        height: u32,
        scheme: Option<String>,
    },
    Close,
}

/// A short form of `text` for a line the owner reads.
fn quoted(text: &str, max: usize) -> String {
    let one: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if one.chars().count() <= max {
        return format!("{one:?}");
    }
    let cut: String = one.chars().take(max).collect();
    format!("{cut:?}…")
}

impl BrowserAction {
    /// Reads the call's arguments. Models write a flag as `"true"` and a
    /// number as `"2"` now and then; both are taken.
    pub fn parse(arguments: &str) -> Result<Self, String> {
        let args: Value =
            serde_json::from_str(arguments).map_err(|e| format!("arguments are not JSON: {e}"))?;
        if !args.is_object() {
            return Err("arguments must be a JSON object with an action".to_string());
        }
        let text = |name: &str| -> Option<String> {
            match args.get(name) {
                Some(Value::String(s)) if !s.trim().is_empty() => Some(s.clone()),
                Some(Value::Number(n)) => Some(n.to_string()),
                _ => None,
            }
        };
        let flag = |name: &str| -> bool {
            match args.get(name) {
                Some(Value::Bool(b)) => *b,
                Some(Value::String(s)) => s.trim().eq_ignore_ascii_case("true"),
                _ => false,
            }
        };
        let number = |name: &str| -> Option<f64> {
            match args.get(name) {
                Some(Value::Number(n)) => n.as_f64(),
                Some(Value::String(s)) => s.trim().parse().ok(),
                _ => None,
            }
        };
        let need = |name: &str, action: &str, what: &str| -> Result<String, String> {
            text(name).ok_or_else(|| format!("{action} needs {name}: {what}"))
        };
        let element = |action: &str| {
            need(
                "ref",
                action,
                "the name of an element from the page's outline, such as e12",
            )
            .map(|r| r.trim().to_string())
        };
        let action = text("action")
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase();
        Ok(match action.as_str() {
            "open" | "goto" | "navigate" => BrowserAction::Open {
                url: need("url", "open", "the address to go to")?.trim().to_string(),
            },
            "read" | "outline" => BrowserAction::Read {
                part: text("ref").map(|r| r.trim().to_string()),
                find: text("find").map(|f| f.trim().to_string()),
                plain: flag("plain"),
            },
            "click" => BrowserAction::Click {
                name: element("click")?,
                double: flag("double"),
                right: flag("right"),
            },
            "hover" => BrowserAction::Hover { name: element("hover")? },
            "type" | "fill" => BrowserAction::Type {
                name: text("ref").map(|r| r.trim().to_string()),
                // Typing nothing into a named field empties it.
                text: match args.get("text") {
                    Some(Value::String(s)) => s.clone(),
                    Some(Value::Number(n)) => n.to_string(),
                    _ if text("ref").is_some() => String::new(),
                    _ => return Err("type needs text: what to type (and ref, the field to type into; without ref it goes where the focus is)".to_string()),
                },
                append: flag("append"),
                submit: flag("submit"),
            },
            "select" => BrowserAction::Select {
                name: element("select")?,
                value: text("value")
                    .or_else(|| text("text"))
                    .ok_or_else(|| "select needs value: the choice, by its label or value".to_string())?
                    .trim()
                    .to_string(),
            },
            "key" | "press" => BrowserAction::Key {
                key: need("key", "key", "a key or chord, such as Enter, Escape or cmd+a")?.trim().to_string(),
            },
            "scroll" => BrowserAction::Scroll {
                to: text("to").or_else(|| text("ref")).unwrap_or_else(|| "down".to_string()).trim().to_string(),
            },
            "wait" => BrowserAction::Wait {
                text: text("text").map(|t| t.trim().to_string()),
                seconds: number("seconds").unwrap_or(if text("text").is_some() { 10.0 } else { 2.0 }),
            },
            "screenshot" => BrowserAction::Screenshot {
                part: text("ref").map(|r| r.trim().to_string()),
                file: text("name").map(|n| n.trim().to_string()),
                full: flag("full"),
            },
            "console" => BrowserAction::Console,
            "eval" | "evaluate" => BrowserAction::Eval {
                script: need("script", "eval", "a JavaScript expression")?,
            },
            "back" => BrowserAction::Travel("back"),
            "forward" => BrowserAction::Travel("forward"),
            "reload" => BrowserAction::Travel("reload"),
            "tab" => BrowserAction::Tab {
                number: number("tab")
                    .filter(|n| *n >= 1.0 && n.fract() == 0.0)
                    .ok_or_else(|| "tab needs tab: the page's number, from 1, as the outline's Tabs list numbers them".to_string())?
                    as usize,
                close: flag("close"),
            },
            "dialog" => BrowserAction::Dialog {
                accept: match args.get("accept") {
                    Some(_) => flag("accept"),
                    None => return Err("dialog needs accept: true for OK, false for Cancel".to_string()),
                },
                text: text("text").unwrap_or_default(),
            },
            "resize" => {
                let side = |name: &str| number(name).filter(|n| *n >= 1.0).map(|n| n as u32);
                let scheme = text("scheme").map(|s| s.trim().to_ascii_lowercase());
                match (side("width"), side("height"), &scheme) {
                    (Some(width), Some(height), _) => BrowserAction::Resize { width, height, scheme },
                    (None, None, Some(_)) => BrowserAction::Resize { width: 0, height: 0, scheme },
                    _ => return Err("resize needs width and height (390 and 844 for a phone), or scheme alone".to_string()),
                }
            }
            "close" => BrowserAction::Close,
            "" => return Err("give an action: open, read, click, type, select, key, scroll, wait, screenshot, console, eval, back, forward, reload, tab, dialog, resize or close".to_string()),
            other => {
                return Err(format!(
                    "{other:?} is not an action: use open, read, click, hover, type, select, key, scroll, wait, screenshot, console, eval, back, forward, reload, tab, dialog, resize or close"
                ));
            }
        })
    }

    /// The call as one line: what the owner reads in the transcript.
    pub fn shown(&self) -> String {
        match self {
            BrowserAction::Open { url } => format!("open {url}"),
            BrowserAction::Read {
                part: Some(part), ..
            } => format!("read {part}"),
            BrowserAction::Read {
                find: Some(find), ..
            } => format!("read find {}", quoted(find, 60)),
            BrowserAction::Read { plain: true, .. } => "read plain".to_string(),
            BrowserAction::Read { .. } => "read".to_string(),
            BrowserAction::Click {
                name,
                double,
                right,
            } => format!(
                "click {name}{}{}",
                if *double { " double" } else { "" },
                if *right { " right" } else { "" }
            ),
            BrowserAction::Hover { name } => format!("hover {name}"),
            BrowserAction::Type {
                name, text, submit, ..
            } => format!(
                "type {}{}{}",
                name.as_ref().map(|n| format!("{n} ")).unwrap_or_default(),
                quoted(text, 80),
                if *submit { " + Enter" } else { "" }
            ),
            BrowserAction::Select { name, value } => format!("select {name} {}", quoted(value, 60)),
            BrowserAction::Key { key } => format!("key {key}"),
            BrowserAction::Scroll { to } => format!("scroll {to}"),
            BrowserAction::Wait {
                text: Some(text), ..
            } => format!("wait {}", quoted(text, 60)),
            BrowserAction::Wait { seconds, .. } => format!("wait {seconds} s"),
            BrowserAction::Screenshot { file, part, full } => format!(
                "screenshot{}{}{}",
                file.as_ref().map(|f| format!(" {f}")).unwrap_or_default(),
                part.as_ref()
                    .map(|p| format!(" of {p}"))
                    .unwrap_or_default(),
                if *full { " (whole page)" } else { "" }
            ),
            BrowserAction::Console => "console".to_string(),
            BrowserAction::Eval { script } => {
                format!("eval {}", quoted(script, 120).trim_matches('"'))
            }
            BrowserAction::Travel(way) => (*way).to_string(),
            BrowserAction::Tab { number, close } => {
                format!("tab {number}{}", if *close { " close" } else { "" })
            }
            BrowserAction::Dialog { accept, .. } => {
                format!("dialog {}", if *accept { "accept" } else { "dismiss" })
            }
            BrowserAction::Resize {
                width: 0, scheme, ..
            } => {
                format!("resize {}", scheme.as_deref().unwrap_or("auto"))
            }
            BrowserAction::Resize {
                width,
                height,
                scheme,
            } => format!(
                "resize {width}x{height}{}",
                scheme.as_ref().map(|s| format!(" {s}")).unwrap_or_default()
            ),
            BrowserAction::Close => "close".to_string(),
        }
    }
}

/// The web site an `open` goes to: the address as the browser takes it
/// and, when it is not on this machine, its host - what a permission rule
/// names (`browser(example.com)`) and what the owner is asked about.
pub fn destination(typed: &str) -> Result<(url::Url, Option<String>), String> {
    let url = guard::address(typed)?;
    let site = matches!(url.scheme(), "http" | "https")
        .then(|| guard::host_of(&url))
        .filter(|host| !host.is_empty() && !guard::is_local_host(host));
    Ok((url, site))
}

/// What a permission rule matches a call against: the host an `open`
/// goes to, and nothing for the rest.
pub fn subject_of(arguments: &str) -> String {
    match BrowserAction::parse(arguments) {
        Ok(BrowserAction::Open { url }) => guard::address(&url)
            .map(|u| guard::host_of(&u))
            .unwrap_or_default(),
        _ => String::new(),
    }
}

/// What a call brought back.
#[derive(Debug, Default)]
pub struct Done {
    pub text: String,
    /// The picture's file name in the session's artifacts, when one was saved.
    pub image: String,
    /// The picture, on its way to the model.
    pub picture: Option<PictureFile>,
}

impl Done {
    fn words(text: String) -> Self {
        Done {
            text,
            ..Done::default()
        }
    }
}

/// Does `action` in `browser`. `artifacts` is where a picture is saved;
/// `stop` says when the turn was stopped. `Close` is not done here: the
/// session ends its own browser.
pub fn perform(
    action: &BrowserAction,
    browser: &Browser,
    artifacts: Option<&Path>,
    stop: &dyn Fn() -> bool,
) -> Result<Done, String> {
    let _acting = browser.acting();
    let text = match action {
        BrowserAction::Open { url } => browser.open(&guard::address(url)?, stop)?,
        BrowserAction::Read { part, find, plain } => {
            browser.read(part.as_deref(), find.as_deref(), *plain)?
        }
        BrowserAction::Click {
            name,
            double,
            right,
        } => browser.click(name, *double, *right, stop)?,
        BrowserAction::Hover { name } => browser.hover(name, stop)?,
        BrowserAction::Type {
            name,
            text,
            append,
            submit,
        } => browser.type_text(name.as_deref(), text, *append, *submit, stop)?,
        BrowserAction::Select { name, value } => browser.select(name, value, stop)?,
        BrowserAction::Key { key } => browser.press(key, stop)?,
        BrowserAction::Scroll { to } => browser.scroll(to, stop)?,
        BrowserAction::Wait { text, seconds } => browser.wait(text.as_deref(), *seconds, stop)?,
        BrowserAction::Console => browser.console()?,
        BrowserAction::Eval { script } => browser.evaluate(script, stop)?,
        BrowserAction::Travel(way) => browser.travel(way, stop)?,
        BrowserAction::Tab { number, close } => browser.tab_by_number(*number, *close, stop)?,
        BrowserAction::Dialog { accept, text } => browser.answer(*accept, text, stop)?,
        BrowserAction::Resize {
            width,
            height,
            scheme,
        } => {
            let (now_w, now_h, _) = browser.size();
            let (width, height, fit) = if *width == 0 {
                (now_w, now_h, None)
            } else {
                // A size the agent chose stays: the console's panel no
                // longer sets it.
                (*width, *height, Some(false))
            };
            browser.resize(width, height, fit, scheme.as_deref())?;
            std::thread::sleep(std::time::Duration::from_millis(250));
            browser.header()
        }
        BrowserAction::Screenshot { part, file, full } => {
            // The name is checked before the picture is taken.
            let name = match file {
                Some(file) => Some(picture_name(file)?),
                None => None,
            };
            let shot = browser.screenshot(part.as_deref(), *full)?;
            let (saved, image) = match artifacts {
                Some(dir) => {
                    let name = match name {
                        Some(name) => name,
                        None => next_picture_name(dir),
                    };
                    let path = save_picture(dir, &name, &shot.png)?;
                    (
                        format!(
                            "Saved {name} ({}x{}) in the session's artifacts, at {}",
                            shot.width,
                            shot.height,
                            path.display()
                        ),
                        name,
                    )
                }
                None => (
                    format!(
                        "A picture of the page ({}x{}); it is not saved, since this run has no artifacts folder",
                        shot.width, shot.height
                    ),
                    String::new(),
                ),
            };
            return Ok(Done {
                text: format!("{saved}: {PICTURE_FOLLOWS}"),
                picture: Some(PictureFile {
                    name: if image.is_empty() {
                        "the page".to_string()
                    } else {
                        image.clone()
                    },
                    data: shot.png,
                    rows: None,
                }),
                image,
            });
        }
        BrowserAction::Close => "The browser is closed.".to_string(),
    };
    Ok(Done::words(text))
}

/// The file name a picture is saved under: one plain name, a PNG.
fn picture_name(given: &str) -> Result<String, String> {
    let given = given.trim();
    if !crate::artifacts::plain_file_name(given) || given.starts_with('.') {
        return Err(format!(
            "{given:?} is not a file name: give a plain name such as after-settings.png; the picture is saved in the session's artifacts folder"
        ));
    }
    let lower = given.to_ascii_lowercase();
    if lower.ends_with(".png") {
        return Ok(given.to_string());
    }
    if [".jpg", ".jpeg", ".webp", ".gif"]
        .iter()
        .any(|ext| lower.ends_with(ext))
    {
        return Err(format!(
            "the browser saves a PNG picture: name it {}.png",
            given.rsplit_once('.').map_or(given, |(stem, _)| stem)
        ));
    }
    Ok(format!("{given}.png"))
}

/// The next free `page-NNNN.png` in `dir`: one past the highest there.
fn next_picture_name(dir: &Path) -> String {
    let highest = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            e.file_name()
                .to_string_lossy()
                .strip_prefix("page-")?
                .strip_suffix(".png")?
                .parse::<u64>()
                .ok()
        })
        .max()
        .unwrap_or(0);
    format!("page-{:04}.png", highest + 1)
}

/// Writes the picture as `dir/name`, in place of a file of that name (an
/// after picture taken again). Written beside it first and then moved
/// over it, so a half-written picture is never there and a link of that
/// name is replaced, not followed.
fn save_picture(dir: &Path, name: &str, bytes: &[u8]) -> Result<PathBuf, String> {
    use std::io::Write as _;
    let cannot = |e: std::io::Error| format!("the picture cannot be saved: {e}");
    std::fs::create_dir_all(dir).map_err(cannot)?;
    let path = dir.join(name);
    let beside = dir.join(format!(".{name}.{}.part", std::process::id()));
    let _ = std::fs::remove_file(&beside);
    let written = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&beside)
        .and_then(|mut file| file.write_all(bytes))
        .and_then(|()| std::fs::rename(&beside, &path));
    if let Err(e) = written {
        let _ = std::fs::remove_file(&beside);
        return Err(cannot(e));
    }
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parsed(args: Value) -> BrowserAction {
        BrowserAction::parse(&args.to_string()).unwrap_or_else(|e| panic!("{args}: {e}"))
    }

    fn refused(args: Value) -> String {
        BrowserAction::parse(&args.to_string()).expect_err("a call that says too little was taken")
    }

    #[test]
    fn calls_are_read_and_shown_as_one_line() {
        let cases = [
            (
                json!({"action": "open", "url": " localhost:3000 "}),
                "open localhost:3000",
            ),
            (
                json!({"action": "goto", "url": "https://example.com/a"}),
                "open https://example.com/a",
            ),
            (json!({"action": "read"}), "read"),
            (json!({"action": "read", "ref": "e4"}), "read e4"),
            (
                json!({"action": "read", "find": "Sign in"}),
                "read find \"Sign in\"",
            ),
            (json!({"action": "read", "plain": true}), "read plain"),
            (json!({"action": "click", "ref": "e12"}), "click e12"),
            (
                json!({"action": "click", "ref": "e12", "double": "true", "right": true}),
                "click e12 double right",
            ),
            (json!({"action": "hover", "ref": "e3"}), "hover e3"),
            (
                json!({"action": "type", "ref": "e6", "text": "a@b.c"}),
                "type e6 \"a@b.c\"",
            ),
            (
                json!({"action": "type", "text": "hello  there\nyou", "submit": true}),
                "type \"hello there you\" + Enter",
            ),
            (
                json!({"action": "fill", "ref": "e6", "text": 42}),
                "type e6 \"42\"",
            ),
            (json!({"action": "type", "ref": "e6"}), "type e6 \"\""),
            (
                json!({"action": "select", "ref": "e4", "value": "Medium"}),
                "select e4 \"Medium\"",
            ),
            (json!({"action": "key", "key": "cmd+a"}), "key cmd+a"),
            (json!({"action": "press", "key": "Enter"}), "key Enter"),
            (json!({"action": "scroll"}), "scroll down"),
            (json!({"action": "scroll", "to": "bottom"}), "scroll bottom"),
            (json!({"action": "scroll", "ref": "e40"}), "scroll e40"),
            (json!({"action": "wait", "text": "Saved"}), "wait \"Saved\""),
            (json!({"action": "wait", "seconds": "3"}), "wait 3 s"),
            (json!({"action": "screenshot"}), "screenshot"),
            (
                json!({"action": "screenshot", "name": "after-settings.png", "full": true}),
                "screenshot after-settings.png (whole page)",
            ),
            (
                json!({"action": "screenshot", "ref": "e9"}),
                "screenshot of e9",
            ),
            (json!({"action": "console"}), "console"),
            (
                json!({"action": "eval", "script": "document.title"}),
                "eval document.title",
            ),
            (json!({"action": "back"}), "back"),
            (json!({"action": "reload"}), "reload"),
            (json!({"action": "tab", "tab": 2}), "tab 2"),
            (
                json!({"action": "tab", "tab": "2", "close": true}),
                "tab 2 close",
            ),
            (
                json!({"action": "dialog", "accept": false}),
                "dialog dismiss",
            ),
            (
                json!({"action": "dialog", "accept": true, "text": "Ada"}),
                "dialog accept",
            ),
            (
                json!({"action": "resize", "width": 390, "height": 844}),
                "resize 390x844",
            ),
            (
                json!({"action": "resize", "width": 390, "height": 844, "scheme": "Dark"}),
                "resize 390x844 dark",
            ),
            (json!({"action": "resize", "scheme": "dark"}), "resize dark"),
            (json!({"action": "close"}), "close"),
        ];
        for (args, line) in cases {
            assert_eq!(parsed(args.clone()).shown(), line, "{args}");
        }
        // A long text is cut in the line, not in the call.
        let long = "x".repeat(300);
        let typed = parsed(json!({"action": "type", "ref": "e1", "text": long}));
        assert!(
            typed.shown().len() < 110 && typed.shown().ends_with('…'),
            "{}",
            typed.shown()
        );
        assert!(matches!(typed, BrowserAction::Type { text, .. } if text.len() == 300));
        assert_eq!(
            parsed(json!({"action": "wait"})),
            BrowserAction::Wait {
                text: None,
                seconds: 2.0
            }
        );
        assert_eq!(
            parsed(json!({"action": "wait", "text": "Done"})),
            BrowserAction::Wait {
                text: Some("Done".into()),
                seconds: 10.0
            }
        );
    }

    #[test]
    fn a_call_that_says_too_little_names_what_is_missing() {
        assert!(
            BrowserAction::parse("not json")
                .unwrap_err()
                .contains("not JSON")
        );
        assert!(
            BrowserAction::parse("[1]")
                .unwrap_err()
                .contains("JSON object")
        );
        assert!(refused(json!({})).starts_with("give an action: open, read, click"));
        assert!(refused(json!({"action": "fly"})).contains("\"fly\" is not an action"));
        assert!(refused(json!({"action": "open"})).contains("open needs url"));
        assert!(
            refused(json!({"action": "click"})).contains("click needs ref: the name of an element")
        );
        assert!(refused(json!({"action": "type"})).contains("type needs text"));
        assert!(refused(json!({"action": "select", "ref": "e1"})).contains("select needs value"));
        assert!(refused(json!({"action": "key"})).contains("key needs key"));
        assert!(refused(json!({"action": "eval"})).contains("eval needs script"));
        assert!(refused(json!({"action": "tab"})).contains("tab needs tab"));
        assert!(refused(json!({"action": "tab", "tab": 0})).contains("from 1"));
        assert!(refused(json!({"action": "dialog"})).contains("dialog needs accept"));
        assert!(refused(json!({"action": "resize", "width": 390})).contains("width and height"));
    }

    #[test]
    fn a_rule_names_the_host_an_open_goes_to() {
        let subject = |args: Value| subject_of(&args.to_string());
        assert_eq!(
            subject(json!({"action": "open", "url": "https://Docs.Example.com/a?b"})),
            "docs.example.com"
        );
        assert_eq!(
            subject(json!({"action": "open", "url": "example.com"})),
            "example.com"
        );
        assert_eq!(
            subject(json!({"action": "open", "url": "localhost:3000"})),
            "localhost"
        );
        assert_eq!(subject(json!({"action": "open", "url": "/tmp/x.html"})), "");
        assert_eq!(subject(json!({"action": "click", "ref": "e1"})), "");
        assert_eq!(subject_of("nonsense"), "");
        // What is asked about is a site outside this machine, and only that.
        let site = |typed: &str| destination(typed).unwrap().1;
        assert_eq!(site("example.com/x"), Some("example.com".to_string()));
        assert_eq!(site("http://[::1]:8080/"), None);
        assert_eq!(site("127.0.0.1:5173"), None);
        assert_eq!(site("app.localhost:3000"), None);
        assert_eq!(site("/tmp/site/index.html"), None);
        assert_eq!(site("about:blank"), None);
        assert!(destination("javascript:alert(1)").is_err());
        assert_eq!(
            destination("localhost:3000").unwrap().0.as_str(),
            "http://localhost:3000/"
        );
    }

    #[test]
    fn a_picture_is_saved_under_a_plain_png_name_and_taken_again_in_place() {
        assert_eq!(
            picture_name("after-settings.png").unwrap(),
            "after-settings.png"
        );
        assert_eq!(picture_name(" before ").unwrap(), "before.png");
        assert_eq!(picture_name("Shot.PNG").unwrap(), "Shot.PNG");
        assert!(picture_name("a.jpg").unwrap_err().contains("name it a.png"));
        for bad in [
            "../x.png",
            "a/b.png",
            "",
            ".",
            "..",
            ".hidden.png",
            "a\\b.png",
        ] {
            assert!(
                picture_name(bad).unwrap_err().contains("not a file name"),
                "{bad:?}"
            );
        }
        let dir = tempfile::tempdir().unwrap();
        let art = dir.path().join("artifacts");
        assert_eq!(next_picture_name(&art), "page-0001.png");
        let first = save_picture(&art, "page-0001.png", b"one").unwrap();
        assert_eq!(std::fs::read(&first).unwrap(), b"one");
        std::fs::write(art.join("page-0007.png"), "x").unwrap();
        std::fs::write(art.join("page-nine.png"), "x").unwrap();
        assert_eq!(next_picture_name(&art), "page-0008.png");
        // The same name again replaces the picture and leaves nothing beside it.
        save_picture(&art, "page-0001.png", b"two").unwrap();
        assert_eq!(std::fs::read(&first).unwrap(), b"two");
        let left: Vec<String> = std::fs::read_dir(&art)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().to_string())
            .filter(|n| n.ends_with(".part"))
            .collect();
        assert!(left.is_empty(), "{left:?}");
        // A link of that name is replaced, not written through.
        #[cfg(unix)]
        {
            let outside = dir.path().join("outside.txt");
            std::fs::write(&outside, "keep").unwrap();
            std::os::unix::fs::symlink(&outside, art.join("link.png")).unwrap();
            save_picture(&art, "link.png", b"picture").unwrap();
            assert_eq!(std::fs::read_to_string(&outside).unwrap(), "keep");
            assert_eq!(std::fs::read(art.join("link.png")).unwrap(), b"picture");
        }
    }

    #[test]
    fn the_tool_names_every_action_it_takes() {
        let tool = browser_tool();
        assert_eq!(tool.name, BROWSER_TOOL);
        let actions: Vec<String> = tool.parameters["properties"]["action"]["enum"]
            .as_array()
            .unwrap()
            .iter()
            .map(|a| a.as_str().unwrap().to_string())
            .collect();
        for action in &actions {
            // Every action offered is one the parser knows (a missing
            // argument is another refusal than an unknown action).
            let said = BrowserAction::parse(&json!({"action": action}).to_string());
            assert!(
                !said.as_ref().is_err_and(|e| e.contains("is not an action")),
                "{action}: {said:?}"
            );
            assert!(
                tool.description.contains(action.as_str()),
                "the description never says {action}"
            );
        }
        assert_eq!(actions.len(), 19);
    }
}
