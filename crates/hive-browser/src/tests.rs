//! The browser driven for real: a Chromium of this machine, pages served
//! by a small server in the test. Skipped where no browser is found.

use crate::chrome;
use crate::guard::{self, Policy};
use crate::session::{Browser, Config};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use url::Url;

const SHOP: &str = r#"<!doctype html><title>Shop</title>
<body style="font:18px sans-serif;margin:30px">
<h1 id=h>Shop</h1>
<p>Pick a <b>size</b> and go.</p>
<label>Size <select id=s><option value=s>Small<option value=m>Medium<option value=l>Large</select></label>
<label>Email <input id=e type=email value="old@example.com"></label>
<label><input type=checkbox id=c> Gift</label>
<button id=b onclick="document.getElementById('h').textContent='Bought '+document.getElementById('s').value+' for '+document.getElementById('e').value">Buy</button>
<a id=l href="/two" target=_blank>Opens a tab</a>
<a id=out href="http://not-allowed.example/x">Elsewhere</a>
<button id=d onclick="document.getElementById('h').textContent='confirm:'+confirm('Sure?')">Ask</button>
<a id=dl href="/file">Get the file</a>
<form action="/sent"><input name=q id=q aria-label="Search words"><button>Search</button></form>
<button id=later onclick="setTimeout(function(){document.body.insertAdjacentHTML('beforeend','<p>Arrived late</p>')},700)">Later</button>
<p id=copy>Copy these words</p>
<div style="height:1500px"></div>
<button id=far onclick="document.getElementById('h').textContent='far clicked'">Far</button>
<script>console.log('shop ready', 7); console.error('a bad thing');</script>
"#;

struct Answer {
    status: u16,
    headers: Vec<(&'static str, String)>,
    body: Vec<u8>,
}

fn html(body: &str) -> Answer {
    Answer {
        status: 200,
        headers: vec![("Content-Type", "text/html; charset=utf-8".to_string())],
        body: body.as_bytes().to_vec(),
    }
}

/// A server on a port of this machine; `hits` lists the paths asked for.
struct Server {
    port: u16,
    hits: Arc<Mutex<Vec<String>>>,
}

impl Server {
    fn start(route: impl Fn(&str) -> Answer + Send + Sync + 'static) -> Server {
        let listener = TcpListener::bind("127.0.0.1:0").expect("a free port");
        let port = listener.local_addr().unwrap().port();
        let hits = Arc::new(Mutex::new(Vec::new()));
        let seen = hits.clone();
        let route = Arc::new(route);
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let (route, seen) = (route.clone(), seen.clone());
                std::thread::spawn(move || {
                    let mut reader = BufReader::new(&stream);
                    let mut first = String::new();
                    if reader.read_line(&mut first).is_err() {
                        return;
                    }
                    loop {
                        let mut line = String::new();
                        if reader.read_line(&mut line).unwrap_or(0) == 0 || line.trim().is_empty() {
                            break;
                        }
                    }
                    let path = first.split_whitespace().nth(1).unwrap_or("/").to_string();
                    seen.lock().unwrap().push(path.clone());
                    let answer = route(&path);
                    let mut head = format!(
                        "HTTP/1.1 {} X\r\nContent-Length: {}\r\nConnection: close\r\n",
                        answer.status,
                        answer.body.len()
                    );
                    for (name, value) in &answer.headers {
                        head.push_str(&format!("{name}: {value}\r\n"));
                    }
                    head.push_str("\r\n");
                    let mut out = &stream;
                    let _ = out.write_all(head.as_bytes());
                    let _ = out.write_all(&answer.body);
                });
            }
        });
        Server { port, hits }
    }

    fn url(&self, path: &str) -> Url {
        Url::parse(&format!("http://127.0.0.1:{}{path}", self.port)).unwrap()
    }

    fn hits(&self) -> Vec<String> {
        self.hits.lock().unwrap().clone()
    }
}

fn shop() -> Server {
    Server::start(|path| match path.split('?').next().unwrap_or("/") {
        "/two" => html("<title>Two</title><h1>Second page</h1><a href='/'>Home</a>"),
        "/sent" => html(&format!(
            "<title>Sent</title><h1>Sent</h1><p>{}</p>",
            path.replace('<', "")
        )),
        "/file" => Answer {
            status: 200,
            headers: vec![
                ("Content-Type", "text/csv".to_string()),
                (
                    "Content-Disposition",
                    "attachment; filename=\"export.csv\"".to_string(),
                ),
            ],
            body: b"a,b\n1,2\n".to_vec(),
        },
        _ => html(SHOP),
    })
}

/// A browser for a test, or None (with a line saying why) where this
/// machine has none a test may start.
fn browser(dir: &Path, policy: Policy) -> Option<Browser> {
    let found = match chrome::find_for_tests() {
        Ok(found) => found,
        Err(why) => {
            eprintln!("skipped: {why}");
            return None;
        }
    };
    let cfg = Config {
        found,
        profile: dir.join("profile"),
        downloads: dir.join("downloads"),
        width: 900,
        height: 600,
        fit: true,
        policy,
        version: 40,
    };
    Some(Browser::start(&cfg).expect("the browser starts"))
}

fn asking() -> Policy {
    Policy {
        ask_sites: true,
        ..Policy::default()
    }
}

fn never() -> bool {
    false
}

/// The name (`e12`) on the outline line that holds `needle`.
fn name_of(outline: &str, needle: &str) -> String {
    let line = outline
        .lines()
        .find(|l| l.contains(needle))
        .unwrap_or_else(|| panic!("no line holds {needle:?} in:\n{outline}"));
    let at = line
        .find("[e")
        .unwrap_or_else(|| panic!("no name on {line:?}"));
    line[at + 1..].split(']').next().unwrap().to_string()
}

/// The middle of the element `selector`, in the page's view.
fn middle(b: &Browser, selector: &str) -> (f64, f64) {
    let rect = b
        .evaluate(
            &format!("(function(){{var r=document.querySelector('{selector}').getBoundingClientRect();return [r.left+r.width/2, r.top+r.height/2]}})()"),
            &never,
        )
        .unwrap();
    let v: Vec<f64> = serde_json::from_str(&rect).unwrap();
    (v[0], v[1])
}

fn click_events(x: f64, y: f64) -> Vec<Value> {
    vec![
        json!({"type": "mouse", "action": "move", "x": x, "y": y, "button": "none"}),
        json!({"type": "mouse", "action": "down", "x": x, "y": y, "button": "left", "clicks": 1}),
        json!({"type": "mouse", "action": "up", "x": x, "y": y, "button": "left", "clicks": 1}),
    ]
}

fn heading(b: &Browser) -> String {
    b.evaluate("document.getElementById('h').textContent", &never)
        .unwrap()
}

fn until(what: &str, done: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !done() {
        assert!(Instant::now() < deadline, "never: {what}");
        std::thread::sleep(Duration::from_millis(30));
    }
}

#[test]
fn the_agent_opens_a_page_reads_it_and_acts_on_it_by_name() {
    let dir = tempfile::tempdir().unwrap();
    let Some(b) = browser(dir.path(), asking()) else {
        return;
    };
    let server = shop();
    let page = b.open(&server.url("/"), &never).unwrap();
    assert!(
        page.starts_with("Page: Shop\nAddress: http://127.0.0.1:"),
        "{page}"
    );
    for line in [
        "- heading \"Shop\" [level=1]",
        "- paragraph: Pick a size and go.",
        "- button \"Buy\" [e",
        "- textbox \"Email\" [e",
        "- checkbox \"Gift\" [e",
    ] {
        assert!(page.contains(line), "no {line:?} in:\n{page}");
    }
    // A field's value is read, and typing replaces it.
    assert!(page.contains("]: old@example.com"), "{page}");
    let email = name_of(&page, "textbox \"Email\"");
    let typed = b
        .type_text(Some(&email), "new@example.com", false, false, &never)
        .unwrap();
    assert!(
        typed.contains("- textbox \"Email\"") && typed.contains("+ textbox \"Email\""),
        "{typed}"
    );
    assert!(
        typed.contains("new@example.com") && !typed.contains("+ textbox \"Email\" [e2]: old"),
        "{typed}"
    );
    // Appending keeps what is there.
    let more = b
        .type_text(Some(&email), ".au", true, false, &never)
        .unwrap();
    assert!(more.contains("new@example.com.au"), "{more}");
    // A list is chosen in by its label, whatever the case.
    let size = name_of(&page, "combobox \"Size\"");
    let chosen = b.select(&size, "medium", &never).unwrap();
    assert!(chosen.starts_with("Chose \"Medium\"."), "{chosen}");
    let wrong = b.select(&size, "Huge", &never).unwrap_err();
    assert!(
        wrong.contains("no choice \"Huge\"") && wrong.contains("\"Small\", \"Medium\", \"Large\""),
        "{wrong}"
    );
    assert!(
        b.click(&size, false, false, &never)
            .unwrap_err()
            .contains("use the select action")
    );
    // A click says what it changed, and nothing else.
    let bought = b
        .click(&name_of(&page, "button \"Buy\""), false, false, &never)
        .unwrap();
    assert_eq!(
        bought,
        "Changed on the page (- went, + came):\n- heading \"Shop\" [level=1]\n+ heading \"Bought m for new@example.com.au\" [level=1]"
    );
    // The same name still works after the page changed around it.
    let gift = name_of(&page, "checkbox \"Gift\"");
    let ticked = b.click(&gift, false, false, &never).unwrap();
    assert!(
        ticked.contains("+ checkbox \"Gift\"") && ticked.contains("[checked]"),
        "{ticked}"
    );
    // An element far down the page is scrolled to and clicked.
    let far = b
        .click(&name_of(&page, "button \"Far\""), false, false, &never)
        .unwrap();
    assert!(far.contains("+ heading \"far clicked\""), "{far}");
    // Names that stand for nothing say what to do.
    assert!(
        b.click("e999", false, false, &never)
            .unwrap_err()
            .contains("There is no e999 on this page")
    );
    // Reading a part, and finding words.
    let part = b.read(Some(&size), None, false).unwrap();
    assert!(
        part.contains("- combobox \"Size\"") && part.contains("  - option \"Large\""),
        "{part}"
    );
    assert!(!part.contains("button \"Buy\""), "{part}");
    let found = b.read(None, Some("gift"), false).unwrap();
    assert!(
        found.contains("checkbox \"Gift\"") && !found.contains("Buy"),
        "{found}"
    );
    let text = b.read(None, None, true).unwrap();
    assert!(
        text.contains("Pick a size and go.") && text.contains("Scrolled:"),
        "{text}"
    );
    // Enter in a form's field sends it: the page moves and is read anew,
    // and the old page's names are refused by what they are.
    let search = name_of(&page, "textbox \"Search words\"");
    let sent = b
        .type_text(Some(&search), "bees", false, true, &never)
        .unwrap();
    assert!(
        sent.starts_with("The page moved.\nPage: Sent\nAddress: http://127.0.0.1:"),
        "{sent}"
    );
    assert!(
        sent.contains("/sent?q=bees") && sent.contains("- heading \"Sent\""),
        "{sent}"
    );
    let stale = b.click(&email, false, false, &never).unwrap_err();
    assert!(stale.contains("a page that has been left"), "{stale}");
    // Back, and the page before is there again.
    let back = b.travel("back", &never).unwrap();
    assert!(
        back.contains("Page: Shop") && back.contains("button \"Buy\""),
        "{back}"
    );
    assert!(b.travel("forward", &never).unwrap().contains("Page: Sent"));
    assert_eq!(b.state()["can_back"], true);
    assert_eq!(b.state()["can_forward"], false);
}

#[test]
fn keys_waiting_the_console_scripts_and_downloads_work() {
    let dir = tempfile::tempdir().unwrap();
    let Some(b) = browser(dir.path(), asking()) else {
        return;
    };
    let server = shop();
    let page = b.open(&server.url("/"), &never).unwrap();
    // What the page wrote while it loaded, once.
    let console = b.console().unwrap();
    assert!(
        console.contains("[log] shop ready 7") && console.contains("[error] a bad thing"),
        "{console}"
    );
    assert!(b.console().unwrap().contains("wrote nothing"));
    // Something that comes later is waited for.
    b.click(&name_of(&page, "button \"Later\""), false, false, &never)
        .unwrap();
    let waited = b.wait(Some("arrived late"), 5.0, &never).unwrap();
    assert!(
        waited.starts_with("The page shows \"arrived late\"."),
        "{waited}"
    );
    let never_comes = b.wait(Some("no such words"), 0.4, &never).unwrap();
    assert!(
        never_comes.starts_with("The page did not show \"no such words\" within"),
        "{never_comes}"
    );
    // Tab moves the focus; a chord selects; a key that is no key is named.
    let email = name_of(&page, "textbox \"Email\"");
    b.type_text(Some(&email), "", false, false, &never).unwrap();
    assert_eq!(
        b.evaluate("document.getElementById('e').value", &never)
            .unwrap(),
        ""
    );
    b.type_text(None, "ab", false, false, &never).unwrap();
    b.press("Backspace", &never).unwrap();
    b.press("shift+Tab", &never).unwrap();
    assert_eq!(
        b.evaluate(
            "document.getElementById('e').value + '|' + document.activeElement.id",
            &never
        )
        .unwrap(),
        "a|s"
    );
    assert!(
        b.press("hello", &never)
            .unwrap_err()
            .contains("use the type action")
    );
    // Scripts: a value, an object, a promise, an error.
    assert_eq!(b.evaluate("1 + 1", &never).unwrap(), "2");
    assert!(
        b.evaluate("({a: [1, 2]})", &never)
            .unwrap()
            .contains("\"a\"")
    );
    assert_eq!(
        b.evaluate("Promise.resolve('later')", &never).unwrap(),
        "later"
    );
    let threw = b.evaluate("nothing.here", &never).unwrap_err();
    assert!(
        threw.starts_with("the script threw: ReferenceError"),
        "{threw}"
    );
    // Scrolling by a screen, and to the ends.
    let down = b.scroll("down", &never).unwrap();
    assert!(down.starts_with("Showing 510 to 1110 of "), "{down}");
    assert!(b.scroll("bottom", &never).unwrap().contains(" of "));
    assert!(
        b.scroll("top", &never)
            .unwrap()
            .starts_with("Showing 0 to 600 of ")
    );
    assert!(
        b.scroll("sideways", &never)
            .unwrap_err()
            .contains("down, up, top, bottom")
    );
    // A link that is a download: the file lands under its own name.
    let got = b
        .click(
            &name_of(&page, "link \"Get the file\""),
            false,
            false,
            &never,
        )
        .unwrap();
    let file = dir.path().join("downloads/export.csv");
    until("the download lands", || file.exists());
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "a,b\n1,2\n");
    let told = if got.contains("downloaded a file") {
        got
    } else {
        b.wait(None, 0.5, &never).unwrap()
    };
    assert!(
        told.contains(&format!("The page downloaded a file: {}", file.display())),
        "{told}"
    );
}

#[test]
fn the_owner_uses_the_same_page_the_agent_does() {
    let dir = tempfile::tempdir().unwrap();
    let Some(b) = browser(dir.path(), asking()) else {
        return;
    };
    let server = shop();
    let page = b.open(&server.url("/"), &never).unwrap();
    let state = b.state();
    assert_eq!(state["open"], true);
    assert_eq!(state["title"], "Shop");
    assert_eq!(
        (state["width"].as_u64(), state["height"].as_u64()),
        (Some(900), Some(600))
    );
    assert_eq!(state["agent"], false);
    assert!(
        state["engine"].as_str().unwrap().starts_with("Chromium "),
        "{state}"
    );
    assert!(
        state["version"].as_u64().unwrap() > 40,
        "the version starts past the one given"
    );
    // A poll that is behind on the state is answered at once; one that
    // is not waits for a picture of the page.
    let started = Instant::now();
    let (behind, _) = b.poll(0, 0, Duration::from_secs(5));
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "a poll that was behind waited"
    );
    assert_eq!(behind["version"], b.version());
    let (state, frame) = b.poll(b.version(), 0, Duration::from_secs(5));
    let frame = frame.expect("a picture of the page");
    assert_eq!((frame.width, frame.height), (900, 600));
    let jpeg =
        base64::Engine::decode(&base64::engine::general_purpose::STANDARD, &frame.data).unwrap();
    assert_eq!(&jpeg[..3], &[0xff, 0xd8, 0xff], "not a JPEG");
    // An idle page sends nothing new: the poll waits its time out.
    let version = state["version"].as_u64().unwrap();
    let started = Instant::now();
    let (_, none) = b.poll(version, frame.seq, Duration::from_millis(400));
    assert!(none.is_none() && started.elapsed() >= Duration::from_millis(380));
    // The owner clicks Buy; the picture changes and the agent reads it.
    let (x, y) = middle(&b, "#b");
    let answer = b.input(&click_events(x, y)).unwrap();
    assert_eq!(answer["ok"], true);
    assert_eq!(answer["cursor"], "default");
    assert!(heading(&b).starts_with("Bought s for "), "{}", heading(&b));
    let (_, newer) = b.poll(version, frame.seq, Duration::from_secs(5));
    assert!(newer.expect("a picture after the click").seq > frame.seq);
    // Over a link the console is told to show a hand.
    let (lx, ly) = middle(&b, "#l");
    let over = b
        .input(&[json!({"type": "mouse", "action": "move", "x": lx, "y": ly})])
        .unwrap();
    assert_eq!(over["cursor"], "pointer");
    // The owner types into the field, and copies from it.
    let (ex, ey) = middle(&b, "#e");
    b.input(&click_events(ex, ey)).unwrap();
    let meta = if cfg!(target_os = "macos") { 4 } else { 2 };
    let key = |k: &str, code: &str, n: u32, text: &str, modifiers: u32| {
        [
            json!({"type": "key", "action": "down", "key": k, "code": code, "key_code": n, "text": text, "modifiers": modifiers}),
            json!({"type": "key", "action": "up", "key": k, "code": code, "key_code": n, "text": "", "modifiers": modifiers}),
        ]
    };
    b.input(&key("a", "KeyA", 65, "", meta)).unwrap();
    let copied = b.input(&key("c", "KeyC", 67, "", meta)).unwrap();
    assert_eq!(copied["copied"], "old@example.com");
    // Paste arrives as text; the chord itself is not passed on.
    let mut events = key("v", "KeyV", 86, "", meta).to_vec();
    events.push(json!({"type": "text", "text": "pasted@example.com"}));
    events.extend(key("!", "Digit1", 49, "!", 8));
    b.input(&events).unwrap();
    assert_eq!(
        b.evaluate("document.getElementById('e').value", &never)
            .unwrap(),
        "pasted@example.com!"
    );
    // Cut takes the words out of the field and hands them over.
    b.input(&key("a", "KeyA", 65, "", meta)).unwrap();
    let cut = b.input(&key("x", "KeyX", 88, "", meta)).unwrap();
    assert_eq!(cut["copied"], "pasted@example.com!");
    assert_eq!(
        b.evaluate("document.getElementById('e').value", &never)
            .unwrap(),
        ""
    );
    // A press on a list is kept from the page: the console draws the menu.
    let (sx, sy) = middle(&b, "#s");
    let pressed = b.input(&click_events(sx, sy)).unwrap();
    let select = &pressed["select"];
    let labels: Vec<&str> = select["options"]
        .as_array()
        .unwrap()
        .iter()
        .map(|o| o["label"].as_str().unwrap())
        .collect();
    assert_eq!(labels, ["Small", "Medium", "Large"]);
    assert_eq!(select["options"][0]["selected"], true);
    assert!(select["w"].as_f64().unwrap() > 20.0, "{select}");
    b.choose(select["ref"].as_str().unwrap(), "l").unwrap();
    assert_eq!(
        b.evaluate("document.getElementById('s').value", &never)
            .unwrap(),
        "l"
    );
    assert!(b.choose("at:1,1", "l").is_err());
    assert!(b.choose("e4", "l").is_err());
    // A message of the page stops everything until it is answered.
    let (dx, dy) = middle(&b, "#d");
    b.input(&click_events(dx, dy)).unwrap();
    until("the message shows", || b.state()["dialog"].is_object());
    let dialog = b.state()["dialog"].clone();
    assert_eq!(
        (dialog["kind"].as_str(), dialog["message"].as_str()),
        (Some("confirm"), Some("Sure?"))
    );
    let held = b
        .click(&name_of(&page, "button \"Buy\""), false, false, &never)
        .unwrap_err();
    assert!(
        held.contains("a question to confirm: \"Sure?\"") && held.contains("dialog action"),
        "{held}"
    );
    assert_eq!(
        b.input(&click_events(x, y)).unwrap(),
        json!({"ok": true}),
        "input is dropped meanwhile"
    );
    b.dialog(false, "").unwrap();
    assert!(b.state()["dialog"].is_null());
    until("the page goes on", || heading(&b) == "confirm:false");
    assert!(b.dialog(true, "").unwrap_err().contains("no message"));
    // The agent meets a message its own click opened, and answers it.
    let asked = b
        .click(&name_of(&page, "button \"Ask\""), false, false, &never)
        .unwrap();
    assert!(
        asked.contains("The page shows a question to confirm: \"Sure?\""),
        "{asked}"
    );
    let answered = b.answer(true, "", &never).unwrap();
    assert!(
        answered.starts_with("Accepted.") && answered.contains("confirm:true"),
        "{answered}"
    );
    // While the agent acts the state says so.
    {
        let _acting = b.acting();
        assert_eq!(b.state()["agent"], true);
    }
    assert_eq!(b.state()["agent"], false);
    // Picking: the box under the pointer, and the element itself.
    let probe = b.probe(x, y).unwrap();
    assert!(
        probe["label"].as_str().unwrap().starts_with("button#b"),
        "{probe}"
    );
    assert!(probe["rect"]["w"].as_f64().unwrap() > 10.0);
    let pick = b.pick(x, y).unwrap().expect("an element under the point");
    assert_eq!(
        (
            pick["tag"].as_str(),
            pick["id"].as_str(),
            pick["text"].as_str()
        ),
        (Some("button"), Some("b"), Some("Buy"))
    );
    assert_eq!(pick["selector"], "button#b");
    assert!(
        pick["url"]
            .as_str()
            .unwrap()
            .starts_with("http://127.0.0.1:")
    );
    assert!(
        pick["html"]
            .as_str()
            .unwrap()
            .starts_with("<button id=\"b\"")
    );
}

#[test]
fn the_rules_hold_for_links_redirects_scripts_and_files() {
    let dir = tempfile::tempdir().unwrap();
    let site = dir.path().join("site");
    std::fs::create_dir_all(&site).unwrap();
    std::fs::write(site.join("index.html"), "<title>A file</title><h1>From a file</h1><img id=in src='pic.svg'><img id=out src='file:///etc/hosts'>").unwrap();
    std::fs::write(
        site.join("pic.svg"),
        "<svg xmlns='http://www.w3.org/2000/svg' width='20' height='20'/>",
    )
    .unwrap();
    std::fs::write(dir.path().join("secret.html"), "<h1>secret</h1>").unwrap();
    let mut policy = asking();
    policy.file_roots = vec![site.clone()];
    let Some(b) = browser(dir.path(), policy) else {
        return;
    };
    // The console's own port: a second server stands in for it.
    let console = Server::start(|_| html("<h1>the console</h1>"));
    guard::close_port(console.port);
    let console_port = console.port;
    let app = Server::start(move |path| match path {
        "/redir" => Answer {
            status: 302,
            headers: vec![("Location", format!("http://127.0.0.1:{console_port}/api"))],
            body: Vec::new(),
        },
        _ => html(&format!(
            "<title>App</title><h1>App</h1><a href='http://not-allowed.example/x'>Elsewhere</a>\
             <script>fetch('http://localhost:{console_port}/api/v1/chat', {{mode: 'no-cors'}}).then(function(){{document.title='reached'}}, function(){{document.title='kept out'}})</script>"
        )),
    });
    let refused = b.open(&console.url("/"), &never).unwrap_err();
    assert!(refused.contains("Hive's own console"), "{refused}");
    // A page's script cannot reach it either, by another name of this machine.
    let page = b.open(&app.url("/"), &never).unwrap();
    until("the script's request is answered", || {
        b.state()["title"] != "App"
    });
    assert_eq!(b.state()["title"], "kept out");
    // Nor does a redirect lead there.
    let redirected = b.open(&app.url("/redir"), &never).unwrap();
    assert!(
        redirected.contains("Not opened: http://127.0.0.1:")
            && redirected.contains("Hive's own console"),
        "{redirected}"
    );
    assert!(
        redirected.contains("- heading \"This page was not opened\""),
        "{redirected}"
    );
    assert_eq!(
        console.hits(),
        Vec::<String>::new(),
        "the console was reached"
    );
    // A web site is not opened for the agent before it is allowed, and a
    // link the agent follows there is held the same way.
    let site_url = Url::parse("https://not-allowed.example/").unwrap();
    let held = b.open(&site_url, &never).unwrap_err();
    assert_eq!(
        held,
        "not-allowed.example is a web site this session has not been allowed to open"
    );
    assert!(!b.host_allowed("not-allowed.example"));
    // The page opened again is a new page: the first reading's names
    // are refused, the new reading's work.
    let again = b.open(&app.url("/"), &never).unwrap();
    let old_name = b
        .click(&name_of(&page, "link \"Elsewhere\""), false, false, &never)
        .unwrap_err();
    assert!(old_name.contains("a page that has been left"), "{old_name}");
    let followed = b
        .click(&name_of(&again, "link \"Elsewhere\""), false, false, &never)
        .unwrap();
    assert!(followed.contains("Not opened: http://not-allowed.example/x: not-allowed.example is a web site this session has not been allowed to open. To go there, use the open action"), "{followed}");
    b.allow_host("not-allowed.example");
    assert!(b.host_allowed("www.not-allowed.example"));
    // Files: from the session's folder, and from nowhere else.
    let file = b
        .open(
            &Url::from_file_path(site.join("index.html")).unwrap(),
            &never,
        )
        .unwrap();
    assert!(
        file.contains("Page: A file") && file.contains("- heading \"From a file\""),
        "{file}"
    );
    assert_eq!(b.evaluate("document.getElementById('in').naturalWidth + '/' + document.getElementById('out').naturalWidth", &never).unwrap(), "20/0");
    let outside = b
        .open(
            &Url::from_file_path(dir.path().join("secret.html")).unwrap(),
            &never,
        )
        .unwrap_err();
    assert!(
        outside.contains("outside this session's folders"),
        "{outside}"
    );
    // Nothing answering is said in words a person would use.
    let dead = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let nobody = b
        .open(
            &Url::parse(&format!("http://127.0.0.1:{dead}/")).unwrap(),
            &never,
        )
        .unwrap_err();
    assert!(
        nobody.contains(&format!(
            "nothing answers at 127.0.0.1:{dead}. Is the server running?"
        )),
        "{nobody}"
    );
}

/// The console's port is closed to more than a page and a script's
/// fetch: a socket, a worker, a beacon, a picture and an event stream ask
/// for it too, and none of them reaches it - in a lockdown session, whose
/// browser may reach this machine, as little as in any other.
#[test]
fn the_console_port_is_closed_to_sockets_workers_beacons_and_pictures() {
    for local_only in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        // As the hub does it: the port is named before a browser starts.
        let console = Server::start(|_| html("<h1>the console</h1>"));
        guard::close_port(console.port);
        let port = console.port;
        let mut policy = asking();
        policy.local_only = local_only;
        let Some(b) = browser(dir.path(), policy) else {
            return;
        };
        let app = Server::start(move |_| {
            html(&format!(
                "<title>App</title><h1>App</h1><script>
var marks = {{}};
function mark(k, v) {{ marks[k] = v; document.title = Object.keys(marks).sort().map(function (n) {{ return n + '=' + marks[n] }}).join(' '); }}
function socket(k, url) {{
  try {{
    var ws = new WebSocket(url);
    ws.onopen = function () {{ mark(k, 'open') }};
    ws.onerror = function () {{ mark(k, 'kept out') }};
  }} catch (e) {{ mark(k, 'kept out') }}
}}
socket('socket', 'ws://localhost:{port}/socket');
socket('socket4', 'ws://127.0.0.1:{port}/socket4');
socket('socket6', 'ws://[::1]:{port}/socket6');
socket('socketsub', 'ws://app.localhost:{port}/socketsub');
var img = new Image();
img.onload = function () {{ mark('picture', 'loaded') }};
img.onerror = function () {{ mark('picture', 'kept out') }};
img.src = 'http://127.0.0.1:{port}/picture';
navigator.sendBeacon('http://localhost:{port}/beacon', 'x');
var es = new EventSource('http://localhost:{port}/events');
es.onopen = function () {{ mark('stream', 'open'); es.close() }};
es.onerror = function () {{ mark('stream', 'kept out'); es.close() }};
var w = new Worker(URL.createObjectURL(new Blob([\"fetch('http://localhost:{port}/worker', {{mode: 'no-cors'}}).then(function () {{ return 'reached' }}, function () {{ return 'kept out' }}).then(function (got) {{ var ws = new WebSocket('ws://localhost:{port}/workersocket'); ws.onopen = function () {{ postMessage(got + '+open') }}; ws.onerror = function () {{ postMessage(got) }} }})\"])));
w.onmessage = function (e) {{ mark('worker', e.data) }};
</script>"
            ))
        });
        b.open(&app.url("/"), &never).unwrap();
        let want = "picture=kept out socket=kept out socket4=kept out socket6=kept out \
                    socketsub=kept out stream=kept out worker=kept out";
        // Not `until`: a failure here should say which of them got through.
        let deadline = Instant::now() + Duration::from_secs(10);
        while b.state()["title"] != want && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(30));
        }
        assert_eq!(b.state()["title"], want, "lockdown {local_only}");
        // The beacon has no answer a page can see: it gets the time the
        // rest took, and a little more.
        std::thread::sleep(Duration::from_millis(500));
        assert_eq!(
            console.hits(),
            Vec::<String>::new(),
            "the console was reached (lockdown {local_only})"
        );
        // Closing the console's port closed no other: the app still opens
        // by every name of this machine.
        for name in ["localhost", "app.localhost", "127.0.0.1"] {
            let by_name = Url::parse(&format!("http://{name}:{}/", app.port)).unwrap();
            let opened = b.open(&by_name, &never);
            // The page's script has renamed it by now; its heading stays.
            assert!(
                opened
                    .as_ref()
                    .is_ok_and(|p| p.contains("- heading \"App\"")),
                "{name} (lockdown {local_only}): {opened:?}"
            );
        }
        assert_eq!(console.hits(), Vec::<String>::new());
    }
}

#[test]
fn a_lockdown_browser_stays_on_this_machine() {
    let dir = tempfile::tempdir().unwrap();
    let mut policy = asking();
    policy.local_only = true;
    policy.allow_host("example.com");
    let Some(b) = browser(dir.path(), policy) else {
        return;
    };
    let app = Server::start(|_| {
        html(
            "<title>App</title><h1>App</h1><a href='https://example.com/'>Out</a><img id=i src='https://example.com/x.png'>",
        )
    });
    let page = b.open(&app.url("/"), &never).unwrap();
    assert!(page.contains("Page: App"), "{page}");
    // Other names of this machine still open.
    for name in ["localhost", "app.localhost", "127.0.0.1"] {
        let by_name = Url::parse(&format!("http://{name}:{}/", app.port)).unwrap();
        let opened = b.open(&by_name, &never);
        assert!(
            opened.as_ref().is_ok_and(|p| p.contains("Page: App")),
            "{name}: {opened:?}"
        );
    }
    let page = b.open(&app.url("/"), &never).unwrap();
    let held = b
        .open(&Url::parse("https://example.com/").unwrap(), &never)
        .unwrap_err();
    assert!(
        held.contains("example.com is not on this machine, and this session is in lockdown"),
        "{held}"
    );
    let followed = b
        .click(&name_of(&page, "link \"Out\""), false, false, &never)
        .unwrap();
    assert!(
        followed.contains("Not opened: https://example.com/: example.com is not on this machine"),
        "{followed}"
    );
    // The owner is held to it too.
    assert!(
        b.go(&Url::parse("https://example.com/").unwrap())
            .unwrap_err()
            .contains("lockdown")
    );
}

#[test]
fn tabs_sizes_pictures_and_the_end() {
    let dir = tempfile::tempdir().unwrap();
    let Some(b) = browser(dir.path(), asking()) else {
        return;
    };
    let server = shop();
    let page = b.open(&server.url("/"), &never).unwrap();
    // A link that opens a new tab: that page comes to the front.
    let opened = b
        .click(
            &name_of(&page, "link \"Opens a tab\""),
            false,
            false,
            &never,
        )
        .unwrap();
    assert!(
        opened.starts_with("Another page is in front now.\nPage: Two\n"),
        "{opened}"
    );
    assert!(
        opened.contains("Tabs:\n  1 Shop - ") && opened.contains("\n  2 (in front) Two - "),
        "{opened}"
    );
    let tabs = b.state()["tabs"].as_array().unwrap().clone();
    assert_eq!(tabs.len(), 2);
    assert_eq!(
        (tabs[0]["current"].as_bool(), tabs[1]["current"].as_bool()),
        (Some(false), Some(true))
    );
    // The owner switches back; the agent closes the second.
    b.tab(tabs[0]["id"].as_str().unwrap(), false).unwrap();
    assert_eq!(b.state()["title"], "Shop");
    let closed = b.tab_by_number(2, true, &never).unwrap();
    assert!(
        closed.starts_with("Page: Shop") && !closed.contains("Tabs:"),
        "{closed}"
    );
    assert!(
        b.tab_by_number(5, false, &never)
            .unwrap_err()
            .contains("there is no tab 5")
    );
    assert!(b.tab("nothing", false).is_err());
    // Pictures: what shows, an element, the whole page; one pixel per CSS pixel.
    let size = |png: &[u8]| {
        assert_eq!(&png[1..4], b"PNG");
        (
            u32::from_be_bytes(png[16..20].try_into().unwrap()),
            u32::from_be_bytes(png[20..24].try_into().unwrap()),
        )
    };
    let view = b.screenshot(None, false).unwrap();
    assert_eq!(
        (size(&view.png), (view.width, view.height)),
        ((900, 600), (900, 600))
    );
    let whole = b.screenshot(None, true).unwrap();
    assert_eq!(size(&whole.png).0, 900);
    assert!(size(&whole.png).1 > 1500, "{:?}", size(&whole.png));
    let one = b
        .screenshot(Some(&name_of(&page, "button \"Far\"")), false)
        .unwrap();
    let (w, h) = size(&one.png);
    assert!((20..200).contains(&w) && (10..80).contains(&h), "{w}x{h}");
    // A phone's size, and dark colours.
    b.resize(390, 844, Some(false), Some("dark")).unwrap();
    until("the page takes the size", || {
        b.evaluate("innerWidth + 'x' + innerHeight", &never)
            .unwrap()
            == "390x844"
    });
    assert_eq!(
        b.evaluate("matchMedia('(prefers-color-scheme: dark)').matches", &never)
            .unwrap(),
        "true"
    );
    let state = b.state();
    assert_eq!(
        (
            state["width"].as_u64(),
            state["fit"].as_bool(),
            state["scheme"].as_str()
        ),
        (Some(390), Some(false), Some("dark"))
    );
    b.resize(10, 99_999, None, Some("auto")).unwrap();
    assert_eq!(
        (b.state()["width"].as_u64(), b.state()["height"].as_u64()),
        (Some(320), Some(1600))
    );
    assert!(b.resize(800, 600, None, Some("pink")).is_err());
    let (_, frame) = b.poll(b.version(), 0, Duration::from_secs(5));
    assert_eq!(
        frame.map(|f| (f.width, f.height)),
        Some((320, 1600)),
        "the picture follows the size"
    );
    // The page calls itself a browser people use.
    let agent = b.evaluate("navigator.userAgent", &never).unwrap();
    assert!(
        agent.contains("Chrome/") && !agent.contains("Headless"),
        "{agent}"
    );
    // Closing ends the process; what comes after says the browser is gone.
    let pid = b.pid();
    let alive = |pid: i32| nix::sys::signal::kill(nix::unistd::Pid::from_raw(pid), None).is_ok();
    assert!(alive(pid));
    b.close();
    assert!(!b.is_open());
    until("the process is gone", || !alive(pid));
    assert_eq!(b.state()["open"], false);
    assert!(
        b.read(None, None, false)
            .unwrap_err()
            .contains("the browser has closed")
    );
    assert!(b.input(&click_events(1.0, 1.0)).is_err());
    let (state, frame) = b.poll(0, 0, Duration::from_secs(2));
    assert!(frame.is_none() && state["open"] == false);
    // The profile stays for the next browser of the session.
    assert!(dir.path().join("profile").is_dir());
}

#[test]
fn a_dropped_browser_leaves_no_process() {
    let dir = tempfile::tempdir().unwrap();
    let Some(b) = browser(dir.path(), asking()) else {
        return;
    };
    let pid = b.pid();
    drop(b);
    until("the process is gone", || {
        nix::sys::signal::kill(nix::unistd::Pid::from_raw(pid), None).is_err()
    });
}

/// What a password field holds is not read out: the outline shows dots
/// where the letters are, also after somebody typed there, and the page's
/// words as text leave it out.
#[test]
fn a_password_is_not_read_out_of_its_field() {
    let dir = tempfile::tempdir().unwrap();
    let Some(b) = browser(dir.path(), asking()) else {
        return;
    };
    let server = Server::start(|_| {
        html(
            "<title>Sign in</title><label>Password <input type=password id=p value='hunter2'></label><button>Sign in</button>",
        )
    });
    let page = b.open(&server.url("/"), &never).unwrap();
    assert!(
        page.contains("- textbox \"Password\" [e1]: •••••••\n"),
        "{page}"
    );
    assert!(!page.contains("hunter2"), "{page}");
    let field = name_of(&page, "textbox \"Password\"");
    let typed = b
        .type_text(Some(&field), "correct horse", false, false, &never)
        .unwrap();
    assert!(
        typed.contains("+ textbox \"Password\" [e1]: •••••••••••••"),
        "{typed}"
    );
    assert!(!typed.contains("correct horse"), "{typed}");
    for plain in [false, true] {
        let read = b.read(None, None, plain).unwrap();
        assert!(
            !read.contains("correct horse") && !read.contains("hunter2"),
            "{read}"
        );
    }
}
