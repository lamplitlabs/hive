//! The real helper, built from this crate's Swift sources into a temp home
//! and spoken to through the client. macOS with a Swift compiler only.
//!
//! Nothing here can prompt or show a window: no `request` is sent, and the
//! one `consent` names Terminal, which the helper refuses before it draws
//! anything. Nothing is installed outside the temp folder.
#![cfg(target_os = "macos")]

use hive_computer::desktop::sha256_hex;
use hive_computer::{
    Button, ConsentAsk, Desktop, HelperDesktop, HelperState, code, ensure_current, helper, inspect,
    paths, setup, toolchain, verified,
};
use std::fs;
use std::time::{Duration, Instant};

fn alive(pid: i32) -> bool {
    // `kill -0` sends nothing; it only asks whether the pid is. Asked
    // through the system's own program, so this file needs no libc (the
    // off-unix check builds it without).
    std::process::Command::new("/bin/kill")
        .args(["-0", &pid.to_string()])
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

#[test]
fn the_helper_this_crate_builds_answers_and_refuses_without_a_consent() {
    // Asked first, and without a shim: no "install the developer tools".
    let Some(compiler) = toolchain() else {
        println!("skipped: there is no Swift compiler on this Mac, so the helper cannot be built");
        return;
    };
    println!("building with {compiler}");
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home").display().to_string();

    // Set up: what is installed is what this crate builds.
    let installed = setup(&home).expect("setup built and installed the helper");
    assert_eq!(installed.state, HelperState::Ready, "{}", installed.detail);
    assert_eq!(inspect(&home).state, HelperState::Ready);
    let paths = paths(&home);
    assert!(paths.binary.is_file());

    // The same sources give the same program: macOS grants to its hash.
    // `ensure_current` builds again and compares that build with what is
    // installed, file for file (program, plist, signature), so one build
    // proves both.
    let real = sha256_hex(&fs::read(&paths.binary).unwrap());
    assert!(
        !ensure_current(&home).expect("ensure_current built again"),
        "two builds of the same sources differ, so a rebuilt helper would lose its permissions"
    );
    assert_eq!(sha256_hex(&fs::read(&paths.binary).unwrap()), real);
    assert_eq!(inspect(&home).state, HelperState::Ready);

    // It carries Hive's icon under the name its plist gives, inside what
    // is signed: the owner finds it as Hive's in System Settings.
    let icon = paths.app.join("Contents/Resources").join(helper::ICON_NAME);
    assert_eq!(fs::read(&icon).expect("the app's icon"), helper::ICON);
    let signed = std::process::Command::new("/usr/bin/codesign")
        .args(["--verify", "--strict"])
        .arg(&paths.app)
        .output()
        .expect("codesign");
    assert!(
        signed.status.success(),
        "the app's signature does not hold with the icon in it: {}",
        String::from_utf8_lossy(&signed.stderr)
    );

    // helper/build.sh and `hive` build the same app, file for file: macOS
    // grants to the code, so a helper built by the script must be the one
    // Hive compares with.
    let by_script = dir.path().join("by-script");
    let script = hive_testutil::manifest_dir(env!("CARGO_MANIFEST_DIR")).join("helper/build.sh");
    let ran = std::process::Command::new("/bin/sh")
        .arg(&script)
        .arg(&by_script)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", std::env::var_os("HOME").unwrap_or_default())
        .env("TMPDIR", dir.path())
        .output()
        .expect("helper/build.sh");
    assert!(
        ran.status.success(),
        "helper/build.sh failed: {}",
        String::from_utf8_lossy(&ran.stderr)
    );
    let scripted = by_script.join("Hive Computer Use.app");
    for file in [
        "Contents/Info.plist",
        "Contents/MacOS/hive-computer-use",
        "Contents/Resources/AppIcon.icns",
        "Contents/_CodeSignature/CodeResources",
    ] {
        assert_eq!(
            sha256_hex(&fs::read(scripted.join(file)).unwrap_or_default()),
            sha256_hex(&fs::read(paths.app.join(file)).expect(file)),
            "{file} differs between helper/build.sh and hive's own build"
        );
    }

    // `caller` answers for the program that started it, without starting
    // again disclaimed, asks macOS nothing and shows nothing. What it says
    // depends on who runs this test, so only its shape is checked here.
    let said = std::process::Command::new(&paths.binary)
        .arg("caller")
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .output()
        .expect("the helper's caller mode");
    assert!(said.status.success());
    let said: serde_json::Value =
        serde_json::from_slice(&said.stdout).expect("one line of JSON from `caller`");
    assert!(said["responsible"].is_string(), "{said}");
    assert_eq!(
        said["screen"].is_boolean(),
        said["accessibility"].is_boolean(),
        "both grants or neither: {said}"
    );
    // The helper's own rules, with the ones for `caller` among them.
    let selftest = std::process::Command::new(&paths.binary)
        .arg("selftest")
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .output()
        .expect("the helper's selftest");
    let lines = String::from_utf8_lossy(&selftest.stdout).to_string();
    assert!(selftest.status.success(), "{lines}");
    assert!(
        lines.contains("ok   caller: what the program holds is said as it is"),
        "{lines}"
    );

    // It starts, and macOS holds it responsible for itself.
    let mut desktop = HelperDesktop::start(&home).expect("the helper started");
    let hello = desktop.hello().clone();
    assert!(hello.self_responsible);
    assert_eq!(hello.protocol, 1);
    let pid = i32::try_from(hello.pid).unwrap();
    assert!(pid > 0 && alive(pid));

    let status = desktop.status().expect("status");
    assert_eq!(
        status.consent, None,
        "a helper just started holds no consent"
    );

    // Terminal is never allowed, and that is said before any window. Should
    // a helper ever get this wrong, the ask is cancelled after two seconds
    // and its window goes with it.
    let ask = ConsentAsk {
        project: "hive-computer-test".into(),
        session: "the crate's own test".into(),
        apps: vec!["com.apple.Terminal".into()],
    };
    let begun = Instant::now();
    let refused = desktop
        .consent(&ask, &|| begun.elapsed() > Duration::from_secs(2))
        .unwrap_err();
    assert_eq!(refused.code, code::NEVER_ALLOWED, "consent: {refused}");
    assert_eq!(desktop.status().expect("status").consent, None);

    // With no consent it neither looks nor touches. The helper names a
    // missing desktop or a locked screen first (a check run over ssh, or
    // at night), so the code to expect follows what `status` said.
    let expected = if !status.gui {
        code::NO_GUI
    } else if status.locked {
        code::LOCKED
    } else {
        code::NOT_CONSENTED
    };
    println!("with no consent the helper is expected to answer {expected}");
    let refused = desktop.screenshot(0).unwrap_err();
    assert_eq!(refused.code, expected, "screenshot: {refused}");
    let refused = desktop.click(1, 1, Button::Left, "").unwrap_err();
    assert_eq!(refused.code, expected, "click: {refused}");
    let refused = desktop
        .type_text("com.apple.Notes", "x", &|| false)
        .unwrap_err();
    assert_eq!(refused.code, expected, "type: {refused}");

    drop(desktop);
    assert!(!alive(pid), "the helper outlived its client");

    // The compared start: what setup installed is what this Hive builds,
    // and comparing it writes nothing under the home.
    let record = fs::read_to_string(&paths.built).unwrap();
    assert!(
        verified(&home).unwrap(),
        "what setup installed is not what a second build gives"
    );
    let before = Instant::now();
    assert!(verified(&home).unwrap());
    assert!(
        before.elapsed() < Duration::from_secs(3),
        "an unchanged helper was built again to compare ({:?})",
        before.elapsed()
    );
    assert_eq!(fs::read_to_string(&paths.built).unwrap(), record);
    drop(HelperDesktop::start_verified(&home).expect("the compared start of Hive's own helper"));

    // A program put in the helper's place, with a record that calls it the
    // right one: `inspect` goes by that record and says ready, and the
    // plain start would run it. The compared start builds the helper, sees
    // the difference and starts nothing. The planted program stays where
    // it is, for the owner to see, and reads `differs` from then on.
    let planted = b"#!/bin/sh\necho planted > \"$0.ran\"\n";
    fs::write(&paths.binary, planted).unwrap();
    fs::write(&paths.built, record.replace(&real, &sha256_hex(planted))).unwrap();
    assert_eq!(
        inspect(&home).state,
        HelperState::Ready,
        "the record beside the helper is believed by inspect: that is what this guards"
    );
    let refused = HelperDesktop::start_verified(&home).unwrap_err();
    assert_eq!(refused.code, code::NO_HELPER, "{refused}");
    assert!(
        refused.message.contains("not the one this Hive builds"),
        "{refused}"
    );
    // The planted program would have left this file beside itself.
    let mut ran = paths.binary.clone().into_os_string();
    ran.push(".ran");
    assert!(
        !std::path::Path::new(&ran).exists(),
        "the planted program ran"
    );
    assert_eq!(
        fs::read(&paths.binary).unwrap(),
        planted,
        "a start replaced the helper: only the owner's Set up does"
    );
    let seen = inspect(&home);
    assert_eq!(seen.state, HelperState::Differs, "{}", seen.detail);
    let before = Instant::now();
    assert!(!verified(&home).unwrap());
    assert!(
        before.elapsed() < Duration::from_secs(3),
        "the planted program, already found to be another, was built against again ({:?})",
        before.elapsed()
    );
    let refused = HelperDesktop::start_verified(&home).unwrap_err();
    assert_eq!(refused.code, code::NO_HELPER, "{refused}");

    // The owner's press (Set up in the console) puts Hive's own back.
    assert!(
        ensure_current(&home).expect("ensure_current"),
        "the planted program was left in place"
    );
    assert_eq!(sha256_hex(&fs::read(&paths.binary).unwrap()), real);
    assert_eq!(inspect(&home).state, HelperState::Ready);
    let before = Instant::now();
    assert!(verified(&home).unwrap());
    assert!(
        before.elapsed() < Duration::from_secs(3),
        "the helper just installed was built again to compare ({:?})",
        before.elapsed()
    );
    let desktop = HelperDesktop::start_verified(&home).expect("the compared start after Set up");
    assert!(desktop.hello().self_responsible);
    drop(desktop);

    // Lines sent faster than they are answered: the ninth unanswered one
    // is refused, in order, and `stop` behind them is still heard. Only
    // `hello` and `stop` are sent: nothing can prompt or show a window.
    let mut flood = String::new();
    for id in 1..=200 {
        flood.push_str(&format!("{{\"id\":{id},\"op\":\"hello\"}}\n"));
    }
    flood.push_str("{\"id\":201,\"op\":\"stop\"}\n{\"id\":202,\"op\":\"hello\"}\n");
    let mut child = std::process::Command::new(&paths.binary)
        .arg("serve")
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .expect("the helper started for the flood");
    {
        use std::io::Write;
        let mut stdin = child.stdin.take().unwrap();
        stdin.write_all(flood.as_bytes()).unwrap();
    }
    let out = child.wait_with_output().expect("the flooded helper ended");
    assert!(out.status.success(), "{:?}", out.status);
    let replies: Vec<serde_json::Value> = String::from_utf8(out.stdout)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let ids: Vec<i64> = replies.iter().map(|r| r["id"].as_i64().unwrap()).collect();
    assert_eq!(
        ids,
        (1..=201).collect::<Vec<i64>>(),
        "every line up to the stop is answered once, in order"
    );
    assert_eq!(replies[0]["ok"], true);
    assert_eq!(
        replies[200]["ok"], true,
        "the stop was not heard: {}",
        replies[200]
    );
    let over: Vec<&serde_json::Value> = replies.iter().filter(|r| r["ok"] == false).collect();
    assert!(!over.is_empty(), "200 lines at once were all carried out");
    assert!(
        over.iter().all(|r| r["code"] == "bad_request"
            && r["message"].as_str().unwrap().contains("already waited")),
        "{:?}",
        over.first()
    );
}
