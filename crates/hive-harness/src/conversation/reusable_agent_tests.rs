use super::tests::{script, sent_to_model, store, wait_idle};
use super::*;
use hive_provider::Role;

fn start_agent(m: &Manager, job: &str) -> Result<String> {
    Ok(m.create_work_session(
        "",
        "",
        "",
        "",
        "",
        true,
        false,
        job,
        hive_store::HUMAN_AGENT,
        Some(job),
    )?
    .id)
}

fn latest_user_turn(home: &Path, row: &Row) -> String {
    sent_to_model(home, &row.session_id)
        .into_iter()
        .rfind(|msg| msg.role == Role::User)
        .expect("the model received a user turn")
        .content
}

#[test]
fn a_reusable_agent_adapts_to_feedback_and_takes_files_alone_after_resume() -> Result<()> {
    let _env = hive_testutil::env_lock();
    hive_provider_fake::register();
    let home = tempfile::tempdir()?;
    let s = store(home.path());
    let replies = script(
        home.path(),
        json!([
            // A fresh worker replays the script. Its command must find the
            // same working folder and app after release, not a new copy.
            {"command": r#"printf x >> turns && printf '<main>%s</main>' "$(cat turns)" > "$HIVE_ARTIFACTS/app.html""#},
            {"content":"Ready."},
            {"content":"Updated."}
        ]),
    );
    let _script = hive_testutil::setenv("HIVE_HARNESS_FAKE_SCRIPT", replies);
    let m = Manager::new(&home.path().display().to_string(), s).with_provider("fake", "fake-1");
    let job = "Help me rehearse dialogue from my scripts, one scene at a time.";
    let id = start_agent(&m, job)?;
    let artifacts = m.artifacts_dir(&id);
    let check_turn = |turn: &str| {
        let row = wait_idle(&m, &id);
        let latest = latest_user_turn(home.path(), &row);
        assert!(latest.contains(job), "missing job for {turn}");
        assert!(
            latest.contains("$HIVE_ARTIFACTS/app.html"),
            "missing app destination for {turn}"
        );
        assert_eq!(m.artifacts_dir(&row.id), artifacts);
        (row.session_id, latest)
    };
    check_turn("creation");
    let app = artifacts.join("app.html");
    assert_eq!(std::fs::read_to_string(&app)?, "<main>x</main>");

    let upload = |text: &str, name: &str, data: &[u8]| -> Result<String> {
        let file = m.save_attachment(&id, name, data)?;
        m.send_with(&id, text, &[file.name])?;
        let (session_id, latest) = check_turn(name);
        if !text.is_empty() {
            assert!(latest.contains(&format!("This turn:\n{text}")));
        }
        assert!(latest.contains(&file.path), "missing upload: {name}");
        Ok(session_id)
    };
    let first = upload(
        "Hide Mira's lines until I tap to reveal them.",
        "harbor.txt",
        b"Jo: Who goes there?\nMira: An old friend.\n",
    )?;

    // The worker can stand down just after the row first reads idle.
    let rt = m.running(&id).expect("runtime");
    for _ in 0..400 {
        if !rt.shared.lock().worker {
            break;
        }
        thread::sleep(Duration::from_millis(25));
    }
    assert_eq!(m.release_idle(Duration::ZERO), std::slice::from_ref(&id));
    // A file dropped on its own should resume the agent without another instruction.
    let resumed = upload(
        "",
        "island.json",
        br#"[{"speaker":"Mira","line":"Land at last!"}]"#,
    )?;
    assert_ne!(first, resumed, "the upload should start a fresh harness");
    assert_eq!(std::fs::read_to_string(&app)?, "<main>xx</main>");
    Ok(())
}

#[test]
fn unrelated_agents_receive_only_their_own_goal_without_a_preset_solution() -> Result<()> {
    let _env = hive_testutil::env_lock();
    hive_provider_fake::register();
    let home = tempfile::tempdir()?;
    let replies = script(home.path(), json!([{"content":"Ready."}]));
    let _script = hive_testutil::setenv("HIVE_HARNESS_FAKE_SCRIPT", replies);
    let m = Manager::new(&home.path().display().to_string(), store(home.path()))
        .with_provider("fake", "fake-1");
    let music = "Let me tap a rhythm and play it back.\nDon't require uploads.";
    let botany = "Find plants for my shaded garden using the nursery's catalog.";
    let a = start_agent(&m, music)?;
    let b = start_agent(&m, botany)?;
    assert_ne!(m.artifacts_dir(&a), m.artifacts_dir(&b));
    for (id, job, other) in [(&a, music, botany), (&b, botany, music)] {
        let row = wait_idle(&m, id);
        let turn = latest_user_turn(home.path(), &row);
        let instructions = turn
            .strip_suffix(&format!("Original job:\n{job}"))
            .expect("the original request reaches the model verbatim");
        assert!(!instructions.contains(other));
        assert!(instructions.contains("data model, layout, actions"));
        for preset in [
            "spreadsheets, documents, slides",
            "Q3-sales.xlsx",
            "the totals",
            "reconcile numbers",
            "Show sources, changes",
        ] {
            assert!(!instructions.contains(preset), "unrelated advice: {preset}");
        }
    }
    Ok(())
}
