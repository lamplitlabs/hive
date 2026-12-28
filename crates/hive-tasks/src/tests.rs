use super::*;
use hive_cli::{Buffer, Context, FlagSet};
use rusqlite::params;
use std::path::Path;
use std::time::{Duration, Instant};
use tempfile::TempDir;

struct TestStore {
    _home: TempDir,
    store: hive_store::Store,
}
impl std::ops::Deref for TestStore {
    type Target = hive_store::Store;
    fn deref(&self) -> &Self::Target {
        &self.store
    }
}

fn new_store() -> TestStore {
    let _guard = hive_testutil::env_lock();
    unsafe {
        std::env::set_var("HIVE_JOB", "");
    }
    let home = tempfile::tempdir().unwrap();
    let s = hive_store::Store::open(hive_store::Options {
        home: home.path().display().to_string(),
        create: true,
        now: "2026-09-06T21:00:00Z".into(),
        ..hive_store::Options::default()
    })
    .unwrap();
    s.conn()
        .unwrap()
        .execute(
            "INSERT INTO projects (slug, name, path, added_at) VALUES ('demo', 'Demo', ?, ?)",
            params![
                Path::new(home.path()).join("demo").display().to_string(),
                s.now()
            ],
        )
        .unwrap();
    s.conn()
        .unwrap()
        .execute(
            "INSERT INTO agents (name, kind, created_at) VALUES ('demo-lead', 'lead', ?)",
            [s.now()],
        )
        .unwrap();
    TestStore {
        _home: home,
        store: s,
    }
}

fn events(s: &hive_store::Store, action: &str) -> Vec<hive_bus::Event> {
    hive_bus::since(
        s,
        0,
        hive_bus::Filter {
            actions: vec![action.to_string()],
            ..hive_bus::Filter::default()
        },
        0,
    )
    .unwrap()
}

#[test]
fn new_get_list_and_ids() {
    let _serial = crate::test_helpers::serial();
    let s = new_store();
    assert!(new(&s, "nope", "x", "", 0, "human").is_err());
    assert!(new(&s, "demo", "   ", "", 0, "human").is_err());
    let a = new(
        &s,
        "demo",
        "  Ship   the thing ",
        "do it well\n",
        3,
        "human",
    )
    .unwrap();
    let b = new(
        &s,
        hive_store::COMMONS_SLUG,
        "Second",
        "why it matters",
        0,
        "demo-lead",
    )
    .unwrap();
    assert_eq!((a.id.as_str(), b.id.as_str()), ("TASK-001", "TASK-002"));
    assert_eq!(a.title, "Ship the thing");
    assert_eq!(a.brief, "do it well\n");
    assert_eq!(a.status, "open");
    assert_eq!(a.priority, 3);
    assert_eq!(a.current_rev, 1);
    assert_eq!(a.created_by, "human");
    assert_eq!(a.origin, "");
    let (got, revs) = get(&s, "TASK-001").unwrap();
    assert_eq!(got.id, a.id);
    assert_eq!(revs.len(), 1);
    assert_eq!(revs[0].brief, "do it well\n");
    let all = list(&s, "", "").unwrap();
    let demo = list(&s, "demo", "open").unwrap();
    let none = list(&s, "demo", "done").unwrap();
    assert_eq!(
        (all.len(), demo.len(), none.len(), all[0].id.as_str()),
        (2, 1, 0, "TASK-002")
    );
    let evs = events(&s, "task.created");
    assert_eq!(evs.len(), 2);
    assert_eq!(evs[0].subject, "TASK-001");
    assert!(evs[0].detail.contains(r#""project": "demo""#));
    assert!(get(&s, "TASK-999").is_err());
}

#[test]
fn an_agent_files_with_an_origin_and_inside_the_guard_rails() {
    let _serial = crate::test_helpers::serial();
    let s = new_store();
    let chat = Origin::Conversation("chat-1".into());
    // An agent's task says why; the owner's may be a title alone.
    let err = file(&s, "demo", "Fix the footer", "  ", 0, "demo-lead", &chat).unwrap_err();
    assert!(err.to_string().contains("needs a brief"), "{err}");
    assert!(new(&s, "demo", "Owner's bare title", "", 0, "human").is_ok());
    let t = file(
        &s,
        "demo",
        "Fix the footer",
        "it overlaps",
        2,
        "demo-lead",
        &chat,
    )
    .unwrap();
    assert_eq!(t.origin, "chat:chat-1");
    assert_eq!(t.created_by, "demo-lead");
    assert!(agent_origin(&t.origin));
    assert!(!agent_origin(""));
    assert_eq!(get(&s, &t.id).unwrap().0.origin, "chat:chat-1");
    let ev = events(&s, "task.created").pop().unwrap();
    assert!(
        ev.detail.contains(r#""origin": "chat:chat-1""#),
        "{}",
        ev.detail
    );
    // The same open title is refused and named; the owner's own is not.
    let err = file(
        &s,
        "demo",
        "fix the FOOTER",
        "again",
        0,
        "other-agent",
        &chat,
    )
    .unwrap_err();
    assert!(
        err.to_string()
            .contains(&format!("Already a task: {}", t.id)),
        "{err}"
    );
    let owners = new(&s, "demo", "Fix the footer", "", 0, "human").unwrap();
    // Cancelled ones free the title.
    cancel(&s, &t.id, "dup", "demo-lead").unwrap();
    cancel(&s, &owners.id, "dup", "human").unwrap();
    assert!(
        file(
            &s,
            "demo",
            "Fix the footer",
            "again",
            0,
            "other-agent",
            &chat
        )
        .is_ok()
    );
    // The cap counts the author's open tasks in the project.
    let job = Origin::Job(String::from("job-9"));
    for i in 0..AGENT_OPEN_CAP {
        file(&s, "demo", &format!("Slice {i}"), "why", 0, "busy", &job).unwrap();
    }
    let err = file(&s, "demo", "One more", "why", 0, "busy", &job).unwrap_err();
    assert!(err.to_string().contains("tasks open in demo"), "{err}");
    // Another project, another author, and an accepted suggestion still go through.
    assert!(
        file(
            &s,
            hive_store::COMMONS_SLUG,
            "One more",
            "why",
            0,
            "busy",
            &job
        )
        .is_ok()
    );
    assert!(file(&s, "demo", "One more", "why", 0, "idle", &job).is_ok());
    let sug = Origin::Suggestion("SUG-001".into());
    let accepted = file(&s, "demo", "Reviewed slice", "why", 0, "busy", &sug).unwrap();
    assert_eq!(accepted.origin, "suggestion:SUG-001");
    // Finishing makes room: the accepted suggestion counted too, so two
    // must close before a plain filing fits again.
    let busy: Vec<Task> = list(&s, "demo", "open")
        .unwrap()
        .into_iter()
        .filter(|t| t.created_by == "busy")
        .collect();
    assert_eq!(busy.len() as i64, AGENT_OPEN_CAP + 1);
    set_status(&s, &busy[0].id, "done", "demo-lead").unwrap();
    assert!(file(&s, "demo", "Room again", "why", 0, "busy", &job).is_err());
    set_status(&s, &busy[1].id, "done", "demo-lead").unwrap();
    assert!(file(&s, "demo", "Room again", "why", 0, "busy", &job).is_ok());
}

#[test]
fn an_issue_trackers_task_names_its_issue_and_skips_the_agent_rails() {
    let _serial = crate::test_helpers::serial();
    let s = new_store();
    let from = |key: &str| Origin::Tracker {
        tracker: "TRK-001".into(),
        key: key.into(),
    };
    // The tracker's own limit of open tasks bounds it, so more than an
    // agent's cap may be open, and two issues may carry the same title.
    for i in 0..AGENT_OPEN_CAP + 2 {
        let t = file(
            &s,
            "demo",
            "SHOP: Checkout fails",
            "the issue's text",
            10,
            "tracker-shop-jira",
            &from(&format!("SHOP-{i}")),
        )
        .unwrap();
        assert_eq!(t.origin, format!("tracker:TRK-001:SHOP-{i}"));
        assert_eq!(t.created_by, "tracker-shop-jira");
        assert_eq!(t.priority, 10);
    }
    // It still needs a brief: the lead plans from the issue's text.
    let err = file(
        &s,
        "demo",
        "SHOP-99: Empty",
        " ",
        0,
        "tracker-shop-jira",
        &from("SHOP-99"),
    )
    .unwrap_err();
    assert!(err.to_string().contains("needs a brief"), "{err}");
    // The stored form gives the tracker and the key back, colons in a key included.
    assert_eq!(
        tracker_origin("tracker:TRK-001:SHOP-42"),
        Some(("TRK-001", "SHOP-42"))
    );
    assert_eq!(
        tracker_origin("tracker:TRK-002:group:sub#7"),
        Some(("TRK-002", "group:sub#7"))
    );
    for other in [
        "",
        "chat:chat-1",
        "job:job-9",
        "tracker:",
        "tracker:TRK-001",
        "tracker:TRK-001:",
        "tracker::K",
    ] {
        assert_eq!(tracker_origin(other), None, "{other:?}");
    }
    assert!(agent_origin("tracker:TRK-001:SHOP-42"));
}

#[test]
fn origin_reads_the_run_environment() {
    let _serial = crate::test_helpers::serial();
    let _chat = hive_testutil::unsetenv("HIVE_CONVERSATION");
    let _job = hive_testutil::unsetenv("HIVE_JOB");
    assert_eq!(Origin::from_env(), Origin::Owner);
    assert_eq!(Origin::Owner.as_stored(), "");
    {
        let _job = hive_testutil::setenv("HIVE_JOB", "job-20261101T000000Z-abc");
        assert_eq!(
            Origin::from_env().as_stored(),
            "job:job-20261101T000000Z-abc"
        );
        let _chat = hive_testutil::setenv("HIVE_CONVERSATION", "chat-20261101T112251-f04f7b");
        assert_eq!(
            Origin::from_env().as_stored(),
            "chat:chat-20261101T112251-f04f7b"
        );
    }
    assert_eq!(Origin::from_env(), Origin::Owner);
}

#[test]
fn amend_creates_revisions_and_refuses_finished() {
    let _serial = crate::test_helpers::serial();
    let s = new_store();
    let a = new(&s, "demo", "Title", "v1", 0, "human").unwrap();
    s.conn().unwrap().execute("INSERT INTO jobs (id, project, kind, title, brief, source, created_at) VALUES ('J-1', 'demo', 'task', 'Title', 'old brief', 'task:TASK-001', ?)", [s.now()]).unwrap();
    assert!(amend(&s, &a.id, "", "", "", "human").is_err());
    let b = amend(&s, &a.id, "", "v2", "more detail", "human").unwrap();
    assert_eq!(
        (b.current_rev, b.brief.as_str(), b.title.as_str()),
        (2, "v2", "Title")
    );
    let c = amend(&s, &a.id, "New title", "", "", "demo-lead").unwrap();
    assert_eq!(
        (c.current_rev, c.title.as_str(), c.brief.as_str()),
        (3, "New title", "v2")
    );
    let (_, revs) = get(&s, &a.id).unwrap();
    assert_eq!(revs.len(), 3);
    assert_eq!(revs[1].note, "more detail");
    assert_eq!(revs[2].author, "demo-lead");
    assert_eq!(revs[0].brief, "v1");
    let evs = events(&s, "task.amended");
    assert_eq!(evs.len(), 2);
    assert!(evs[0].detail.contains(r#""rev": 2"#));
    let brief: String = s
        .conn()
        .unwrap()
        .query_row("SELECT brief FROM jobs WHERE id = 'J-1'", [], |r| r.get(0))
        .unwrap();
    assert!(brief.contains("task amended: rev 2"));
    assert!(brief.contains("rev 3"));
    assert!(
        s.conn()
            .unwrap()
            .execute(
                "UPDATE task_revisions SET brief = 'hacked' WHERE task_id = ? AND rev = 1",
                [&a.id]
            )
            .is_err()
    );
    assert!(
        s.conn()
            .unwrap()
            .execute("DELETE FROM task_revisions WHERE task_id = ?", [&a.id])
            .is_err()
    );
    assert!(
        s.conn()
            .unwrap()
            .execute("DELETE FROM tasks WHERE id = ?", [&a.id])
            .is_err()
    );
    for st in ["planned", "in_progress", "review", "done"] {
        set_status(&s, &a.id, st, "demo-lead").unwrap();
    }
    assert!(amend(&s, &a.id, "", "v3", "", "human").is_err());
    assert!(cancel(&s, &a.id, "x", "human").is_err());
}

#[test]
fn state_machine() {
    let _serial = crate::test_helpers::serial();
    let s = new_store();
    let a = new(&s, "demo", "T", "", 0, "human").unwrap();
    assert!(set_status(&s, &a.id, "bogus", "x").is_err());
    assert!(set_status(&s, &a.id, "open", "x").is_err());
    let b = set_status(&s, &a.id, "in_progress", "demo-lead").unwrap();
    assert_eq!(b.status, "in_progress");
    assert!(set_status(&s, &a.id, "planned", "demo-lead").is_err());
    let evs = events(&s, "task.status");
    assert_eq!(evs.len(), 1);
    assert!(evs[0].detail.contains(r#""from": "open""#));
    assert!(evs[0].detail.contains(r#""to": "in_progress""#));
    // The one step back: review goes to in_progress when the work goes on.
    let r = set_status(&s, &a.id, "review", "demo-lead").unwrap();
    assert_eq!(r.status, "review");
    assert!(set_status(&s, &a.id, "planned", "demo-lead").is_err());
    let back = set_status(&s, &a.id, "in_progress", "demo-lead").unwrap();
    assert_eq!(back.status, "in_progress");
    assert!(set_status(&s, &a.id, "review", "demo-lead").is_ok());
    let c = set_status(&s, &a.id, "cancelled", "human").unwrap();
    assert_eq!(c.status, "cancelled");
    assert!(set_status(&s, &a.id, "done", "human").is_err());
    assert!(set_status(&s, &a.id, "in_progress", "human").is_err());
}

#[test]
fn only_a_planned_task_reopens_and_the_event_says_why() {
    let _serial = crate::test_helpers::serial();
    let s = new_store();
    let a = new(&s, "demo", "T", "", 0, "human").unwrap();
    assert!(reopen(&s, &a.id, "no job", "daemon").is_err(), "open");
    set_status(&s, &a.id, "planned", "demo-lead").unwrap();
    assert!(reopen(&s, &a.id, "no job", "").is_err(), "no actor");
    let back = reopen(&s, &a.id, "no job carries it", "daemon").unwrap();
    assert_eq!(back.status, "open");
    let evs = events(&s, "task.status");
    let last = evs.last().unwrap();
    assert!(
        last.detail.contains(r#""from": "planned""#),
        "{}",
        last.detail
    );
    assert!(last.detail.contains(r#""to": "open""#), "{}", last.detail);
    assert!(last.detail.contains("no job carries it"), "{}", last.detail);
    set_status(&s, &a.id, "in_progress", "demo-lead").unwrap();
    assert!(
        reopen(&s, &a.id, "no job", "daemon").is_err(),
        "in progress"
    );
}

#[test]
fn owner_answer_ends_review_and_choices_are_checked() {
    let _serial = crate::test_helpers::serial();
    let s = new_store();
    let a = new(&s, "demo", "T", "", 0, "human").unwrap();
    for st in ["planned", "in_progress", "review"] {
        set_status(&s, &a.id, st, "demo-lead").unwrap();
    }
    // The lead asks with choices; the message keeps them in order.
    let ask = reply_with_choices(
        &s,
        &a.id,
        "demo-lead",
        "Two steps failed. How do we go on?",
        &[
            Choice::reply("Try again another way").recommended(),
            Choice::with_action("Good enough, close it", "done"),
            Choice::with_action("Change what I asked", "amend"),
        ],
    )
    .unwrap();
    assert_eq!(ask.choices.len(), 3);
    assert_eq!(
        (
            ask.choices[1].label.as_str(),
            ask.choices[1].action.as_str()
        ),
        ("Good enough, close it", "done")
    );
    assert_eq!(get_message(&s, &ask.id).unwrap().choices, ask.choices);
    assert_eq!(get(&s, &a.id).unwrap().0.status, "review");
    // An agent's message changes nothing; the owner's answer ends the review.
    reply(&s, &a.id, "demo-lead", "still waiting").unwrap();
    assert_eq!(get(&s, &a.id).unwrap().0.status, "review");
    let answer = reply(&s, &a.id, "human", "Try again another way").unwrap();
    assert!(answer.choices.is_empty());
    assert_eq!(get(&s, &a.id).unwrap().0.status, "in_progress");
    let evs = events(&s, "task.status");
    let last = evs.last().unwrap();
    assert!(last.detail.contains(r#""from": "review""#));
    assert!(last.detail.contains(r#""to": "in_progress""#));
    assert!(
        last.detail
            .contains(&format!(r#""message": "{}""#, answer.id))
    );
    // The owner writing on a task in progress leaves its status alone.
    reply(&s, &a.id, "human", "and hurry").unwrap();
    assert_eq!(get(&s, &a.id).unwrap().0.status, "in_progress");
    assert_eq!(events(&s, "task.status").len(), evs.len());
    // Choices the hub could not show are refused.
    let other = || Choice::reply("Other").recommended();
    assert!(check_choices(&[Choice::reply(""), other()]).is_err());
    assert!(check_choices(&[Choice::reply("a".repeat(MAX_CHOICE_LABEL + 1)), other()]).is_err());
    assert!(check_choices(&[Choice::with_action("x", "explode"), other()]).is_err());
    assert!(check_choices(&[Choice::reply("Yes").recommended(), Choice::reply("yes")]).is_err());
    let many = (0..=MAX_CHOICES)
        .map(|i| Choice::reply(format!("c{i}")))
        .map(|c| if c.label == "c0" { c.recommended() } else { c })
        .collect::<Vec<_>>();
    assert!(check_choices(&many).is_err());
    let pair = [Choice::reply("y").recommended(), Choice::reply("n")];
    assert!(send_message_with_choices(&s, "demo", "", "demo-lead", "x", &pair).is_err());
    // TASK-129: a question offers two answers or more and names one
    // recommended; a lone OK or an unmarked set is refused.
    assert!(check_choices(&[Choice::reply("OK").recommended()]).is_err());
    assert!(check_choices(&[Choice::reply("Yes"), Choice::reply("No")]).is_err());
    assert!(
        check_choices(&[
            Choice::reply("Yes").recommended(),
            Choice::reply("No").recommended()
        ])
        .is_err()
    );
    assert!(check_choices(&[Choice::reply("Yes").recommended(), Choice::reply("No")]).is_ok());
    assert!(check_choices(&[]).is_ok());
    // --recommend names one --choice by label; a leading * does the same;
    // a label it does not name is refused.
    let picked =
        choices_from_flags_recommending(&["Ship it - merge now".into(), "Wait".into()], "ship it")
            .unwrap();
    assert_eq!(
        picked
            .iter()
            .map(|c| (c.label.as_str(), c.note.as_str(), c.recommended))
            .collect::<Vec<_>>(),
        vec![("Ship it", "merge now", true), ("Wait", "", false)]
    );
    assert!(choices_from_flags_recommending(&["A".into(), "B".into()], "C").is_err());
    assert!(choices_from_flags(&["A".into(), "B".into()]).is_err());
    // --choice values: a bare label replies; label=action names the action.
    let parsed = choices_from_flags(&[
        "*Ship it".into(),
        "Close it=done".into(),
        "a=b".into(),
        "  ".into(),
    ])
    .unwrap();
    assert!(parsed[0].recommended && !parsed[1].recommended);
    assert_eq!(
        parsed
            .iter()
            .map(|c| format!("{}:{}", c.label, c.action))
            .collect::<Vec<_>>(),
        vec!["Ship it:reply", "Close it:done", "a=b:reply"]
    );
}

#[test]
fn cancel_ends_queued_blocked_and_leased_jobs() {
    let _serial = crate::test_helpers::serial();
    let s = new_store();
    let a = new(&s, "demo", "T", "", 0, "human").unwrap();
    for (id, status) in [
        ("J-q", "queued"),
        ("J-b", "blocked"),
        ("J-l", "leased"),
        ("J-d", "done"),
    ] {
        s.conn().unwrap().execute("INSERT INTO jobs (id, project, kind, title, source, status, created_at) VALUES (?, 'demo', 'task', 'T', 'task:TASK-001', ?, ?)", params![id, status, s.now()]).unwrap();
    }
    // The leased job is running: its run and the run's harness session.
    s.conn()
        .unwrap()
        .execute(
            "INSERT INTO runs (id, job_id, agent, project, started_at) VALUES ('run-l', 'J-l', 'aurora', 'demo', ?)",
            [s.now()],
        )
        .unwrap();
    s.begin_harness_session(hive_store::HarnessSession {
        id: "run-l".into(),
        run_id: "run-l".into(),
        job_id: "J-l".into(),
        ..Default::default()
    })
    .unwrap();
    set_lead(&s, &a.id, "demo-lead", "J-q", "runner").unwrap();
    let c = cancel(&s, &a.id, "changed my mind", "human").unwrap();
    assert_eq!(
        (c.status.as_str(), c.lead.as_str(), c.job_id.as_str()),
        ("cancelled", "demo-lead", "J-q")
    );
    let conn = s.conn().unwrap();
    let status = |id: &str| -> String {
        conn.query_row("SELECT status FROM jobs WHERE id = ?", [id], |r| r.get(0))
            .unwrap()
    };
    // Queued and blocked jobs end; the leased one ends with its run, which
    // is asked to stop; a finished job keeps its result.
    assert_eq!(
        (status("J-q"), status("J-b"), status("J-l"), status("J-d")),
        (
            "cancelled".into(),
            "cancelled".into(),
            "leased".into(),
            "done".into()
        )
    );
    let blocked_result: String = conn
        .query_row("SELECT result FROM jobs WHERE id = 'J-b'", [], |r| r.get(0))
        .unwrap();
    assert_eq!(blocked_result, "task cancelled: changed my mind");
    assert_ne!(
        s.harness_session_head("run-l")
            .unwrap()
            .unwrap()
            .cancel_requested_at,
        "",
        "the leased job's run is asked to stop"
    );
    let evs = events(&s, "task.cancelled");
    assert_eq!(evs.len(), 1);
    assert!(
        evs[0].detail.contains(r#""cancelled_jobs": 2"#),
        "{}",
        evs[0].detail
    );
    assert!(
        evs[0].detail.contains(r#""blocked_jobs": 1"#),
        "{}",
        evs[0].detail
    );
    assert!(
        evs[0].detail.contains(r#""leased_jobs": 1"#),
        "{}",
        evs[0].detail
    );
    assert!(
        evs[0].detail.contains(r#""stopped_runs": 1"#),
        "{}",
        evs[0].detail
    );
    assert!(evs[0].detail.contains(r#""lead": "demo-lead""#));
    assert_eq!(jobs(&s, &a.id).unwrap().len(), 4);
}

#[test]
fn waiting_step_keeps_task_open_without_a_worker_until_cancelled() {
    let _serial = crate::test_helpers::serial();
    let s = new_store();
    let task = new(&s, "demo", "T", "", 0, "human").unwrap();
    let until = "2026-09-07T21:00:00Z";
    s.conn().unwrap().execute(
        "INSERT INTO jobs (id, project, kind, title, source, status, created_at, wait_until) VALUES ('J', 'demo', 'task', 'T', ?, 'waiting', ?, ?)",
        params![format!("task:{}:follow-up", task.id), s.now(), until],
    ).unwrap();
    let jobs_json = serde_json::to_value(jobs(&s, &task.id).unwrap()).unwrap();
    assert_eq!(jobs_json[0]["wait_until"], until);
    let work = work_for(&s, std::slice::from_ref(&task)).unwrap();
    let w = &work[&task.id];
    assert_eq!(
        (w.total, w.timed_waits, w.queued, w.running, w.blocked),
        (1, 1, 0, 0, 0)
    );
    assert!(w.working.is_empty() && w.waiting.is_none());
    let json = serde_json::to_value(w).unwrap();
    assert_eq!(json["jobs_waiting"], 1);
    assert!(json.get("waiting").is_none());
    let life = lifecycle_for(&s, &task.id).unwrap();
    assert_eq!((life.phase, life.waits_on), (Phase::Build, WaitsOn::Runner));
    assert!(life.note.contains(until));
    assert!(set_status(&s, &task.id, "done", "demo-lead").is_err());
    amend(&s, &task.id, "", "Revised brief", "", "human").unwrap();
    let brief: String = s
        .conn()
        .unwrap()
        .query_row("SELECT brief FROM jobs WHERE id='J'", [], |r| r.get(0))
        .unwrap();
    assert!(brief.contains("task amended"));
    cancel(&s, &task.id, "No longer needed", "human").unwrap();
    let job = jobs(&s, &task.id).unwrap().remove(0);
    assert_eq!(job.status, "cancelled");
    assert!(job.wait_until.is_empty());
}

#[test]
fn labelled_task_sources_count_as_the_tasks_jobs() {
    let _serial = crate::test_helpers::serial();
    let s = new_store();
    let a = new(&s, "demo", "T", "", 0, "human").unwrap();
    let other = new(&s, "demo", "U", "", 0, "human").unwrap();
    assert_eq!((a.id.as_str(), other.id.as_str()), ("TASK-001", "TASK-002"));
    for (id, source) in [
        ("J-plain", "task:TASK-001"),
        ("J-ui", "task:TASK-001:hub-ui"),
        ("J-skills", "task:TASK-001:skills"),
        ("J-other", "task:TASK-002"),
        ("J-prefix", "task:TASK-0010"),
    ] {
        s.conn().unwrap().execute("INSERT INTO jobs (id, project, kind, title, source, status, created_at) VALUES (?, 'demo', 'task', 'T', ?, 'queued', ?)", params![id, source, s.now()]).unwrap();
    }
    let mut mine = jobs(&s, &a.id)
        .unwrap()
        .into_iter()
        .map(|j| j.id)
        .collect::<Vec<_>>();
    mine.sort();
    assert_eq!(mine, vec!["J-plain", "J-skills", "J-ui"]);
    let work = work_for(&s, &[a.clone(), other.clone()]).unwrap();
    assert_eq!((work[&a.id].queued, work[&other.id].queued), (3, 1));
    let c = cancel(&s, &a.id, "changed my mind", "human").unwrap();
    assert_eq!(c.status, "cancelled");
    let conn = s.conn().unwrap();
    let status = |id: &str| -> String {
        conn.query_row("SELECT status FROM jobs WHERE id = ?", [id], |r| r.get(0))
            .unwrap()
    };
    assert_eq!(
        (
            status("J-plain"),
            status("J-ui"),
            status("J-skills"),
            status("J-other"),
            status("J-prefix")
        ),
        (
            "cancelled".into(),
            "cancelled".into(),
            "cancelled".into(),
            "queued".into(),
            "queued".into()
        )
    );
}

#[test]
fn work_for_summarizes_task_jobs() {
    let _serial = crate::test_helpers::serial();
    let s = new_store();
    let mut task = new(&s, "demo", "Owner task", "brief", 0, "human").unwrap();
    let empty = new(&s, "demo", "Empty task", "", 0, "human").unwrap();
    let jobs_rows = [
        (
            "JOB-plan",
            "demo",
            "plan",
            "Plan task",
            "lead:demo:20260906T210000Z",
            "leased",
            "demo-lead",
            "",
            "2026-09-06T21:01:00Z",
        ),
        (
            "JOB-queued",
            "demo",
            "improve",
            "Queued work",
            "task:TASK-001",
            "queued",
            "",
            "",
            "2026-09-06T21:02:00Z",
        ),
        (
            "JOB-blocked",
            "demo",
            "improve",
            "Blocked work",
            "task:TASK-001",
            "blocked",
            "",
            "",
            "2026-09-06T21:03:00Z",
        ),
        (
            "JOB-run",
            "demo",
            "improve",
            "Running work",
            "task:TASK-001",
            "leased",
            "cinder",
            "2026-09-06T22:00:00Z",
            "2026-09-06T21:04:00Z",
        ),
        (
            "JOB-expired",
            "demo",
            "improve",
            "Expired lease",
            "task:TASK-001",
            "leased",
            "ember",
            "2026-09-06T20:00:00Z",
            "2026-09-06T21:05:00Z",
        ),
        (
            "JOB-done",
            "demo",
            "improve",
            "Done work",
            "task:TASK-001",
            "done",
            "",
            "",
            "2026-09-06T21:06:00Z",
        ),
        (
            "JOB-failed",
            "demo",
            "improve",
            "Failed work",
            "task:TASK-001",
            "failed",
            "",
            "",
            "2026-09-06T21:07:00Z",
        ),
        (
            "JOB-cancelled",
            "demo",
            "improve",
            "Cancelled work",
            "task:TASK-001",
            "cancelled",
            "",
            "",
            "2026-09-06T21:08:00Z",
        ),
        (
            "JOB-other",
            "other",
            "improve",
            "Wrong project",
            "task:TASK-001",
            "failed",
            "",
            "",
            "2026-09-06T21:09:00Z",
        ),
    ];
    for row in jobs_rows {
        s.conn().unwrap().execute("INSERT INTO jobs (id, project, kind, title, source, status, lease_agent, lease_until, created_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)", params![row.0, row.1, row.2, row.3, row.4, row.5, row.6, row.7, row.8]).unwrap();
    }
    s.conn()
        .unwrap()
        .execute(
            "INSERT INTO events(at, actor, action, subject, detail) VALUES
        ('2026-09-06T21:00:30Z', 'demo-lead', 'job.lease', 'JOB-plan', '{}'),
        ('2026-09-06T21:10:00Z', 'cinder', 'job.lease', 'JOB-run', '{}'),
        ('2026-09-06T21:11:00Z', 'ember', 'job.lease', 'JOB-expired', '{}')",
            [],
        )
        .unwrap();
    s.conn().unwrap().execute("INSERT INTO runs (id, job_id, agent, project, started_at, status, mode, executor) VALUES ('RUN-1', 'JOB-run', 'cinder', 'demo', '2026-09-06T21:12:00Z', 'running', 'real', 'remote')", []).unwrap();
    task = set_lead(&s, &task.id, "demo-lead", "JOB-plan", "runner").unwrap();
    let work = work_for(&s, &[task.clone(), empty.clone()]).unwrap();
    let got = &work[&task.id];
    assert_eq!(
        (
            got.total,
            got.queued,
            got.blocked,
            got.running,
            got.done,
            got.failed
        ),
        (8, 1, 1, 3, 1, 1)
    );
    assert_eq!(got.working.len(), 2);
    assert_eq!(
        got.working[0],
        Worker {
            job: "JOB-plan".into(),
            kind: "plan".into(),
            title: "Plan task".into(),
            agent: "demo-lead".into(),
            since: "2026-09-06T21:00:30Z".into(),
            executor: String::new()
        }
    );
    assert_eq!(
        got.working[1],
        Worker {
            job: "JOB-run".into(),
            kind: "improve".into(),
            title: "Running work".into(),
            agent: "cinder".into(),
            since: "2026-09-06T21:12:00Z".into(),
            executor: "remote".into()
        }
    );
    let empty_work = &work[&empty.id];
    assert_eq!(empty_work.total, 0);
    assert!(empty_work.working.is_empty());
    assert!(
        serde_json::to_string(empty_work)
            .unwrap()
            .contains(r#""working":[]"#)
    );
}

#[test]
fn lead_work_for_tells_the_owner_where_the_lead_is() {
    let _serial = crate::test_helpers::serial();
    let s = new_store();
    let insert = |id: &str,
                  source: &str,
                  status: &str,
                  agent: &str,
                  lease_until: &str,
                  created: &str,
                  finished: &str| {
        s.conn().unwrap().execute("INSERT INTO jobs (id, project, kind, title, source, status, lease_agent, lease_until, created_at, finished_at) VALUES (?, 'demo', 'lead', ?, ?, ?, ?, ?, ?, ?)", params![id, format!("Lead: {id}"), source, status, agent, lease_until, created, finished]).unwrap();
    };
    let lease = |id: &str, agent: &str, at: &str| {
        s.conn()
            .unwrap()
            .execute(
                "INSERT INTO events(at, actor, action, subject, detail) VALUES (?, ?, 'job.lease', ?, '{}')",
                params![at, agent, id],
            )
            .unwrap();
    };
    // Nothing of the lead's yet: idle, never sat down.
    assert_eq!(
        lead_work_for(&s, "demo").unwrap(),
        LeadWork {
            state: "idle".into(),
            ..LeadWork::default()
        }
    );
    // A role lead's sitting is not the owner's.
    insert(
        "JOB-role",
        "lead-role:demo:ops:20260906T200000Z",
        "leased",
        "demo-ops",
        "2026-09-06T23:00:00Z",
        "2026-09-06T20:00:00Z",
        "",
    );
    lease("JOB-role", "demo-ops", "2026-09-06T20:00:30Z");
    assert_eq!(lead_work_for(&s, "demo").unwrap().state, "idle");
    // The lead's earlier sitting finished: it read the chat when it began.
    insert(
        "JOB-earlier",
        "lead:demo:20260906T190000Z",
        "done",
        "",
        "",
        "2026-09-06T19:00:00Z",
        "2026-09-06T19:20:00Z",
    );
    lease("JOB-earlier", "demo-lead", "2026-09-06T19:05:00Z");
    let idle = lead_work_for(&s, "demo").unwrap();
    assert_eq!(
        (
            idle.state.as_str(),
            idle.read_at.as_str(),
            idle.job.as_str()
        ),
        ("idle", "2026-09-06T19:05:00Z", "")
    );
    // The owner wrote: the lead's answer waits for a slot.
    insert(
        "JOB-next",
        "lead:demo:20260906T210000Z",
        "queued",
        "",
        "",
        "2026-09-06T21:00:00Z",
        "",
    );
    let queued = lead_work_for(&s, "demo").unwrap();
    assert_eq!(
        queued,
        LeadWork {
            state: "queued".into(),
            job: "JOB-next".into(),
            title: "Lead: JOB-next".into(),
            agent: String::new(),
            since: "2026-09-06T21:00:00Z".into(),
            read_at: "2026-09-06T19:05:00Z".into(),
        }
    );
    // Leased and running: reading since the run began.
    s.conn()
        .unwrap()
        .execute(
            "UPDATE jobs SET status = 'leased', lease_agent = 'demo-lead', lease_until = '2026-09-06T23:00:00Z' WHERE id = 'JOB-next'",
            [],
        )
        .unwrap();
    lease("JOB-next", "demo-lead", "2026-09-06T21:01:00Z");
    let leased = lead_work_for(&s, "demo").unwrap();
    assert_eq!(
        (
            leased.state.as_str(),
            leased.agent.as_str(),
            leased.since.as_str()
        ),
        ("running", "demo-lead", "2026-09-06T21:01:00Z")
    );
    s.conn().unwrap().execute("INSERT INTO runs (id, job_id, agent, project, started_at, status, mode, executor) VALUES ('RUN-lead', 'JOB-next', 'demo-lead', 'demo', '2026-09-06T21:01:30Z', 'running', 'real', 'local')", []).unwrap();
    assert_eq!(
        lead_work_for(&s, "demo").unwrap().since,
        "2026-09-06T21:01:30Z"
    );
    // An expired lease is no sitting: the job waits again.
    s.conn()
        .unwrap()
        .execute(
            "UPDATE jobs SET lease_until = '2026-09-06T20:00:00Z' WHERE id = 'JOB-next'",
            [],
        )
        .unwrap();
    assert_eq!(lead_work_for(&s, "demo").unwrap().state, "queued");
    // A timer keeps the lead's sitting open without a worker.
    s.conn().unwrap().execute(
        "UPDATE jobs SET status = 'waiting', wait_until = '2026-09-06T21:08:00Z', lease_agent = '', lease_until = '' WHERE id = 'JOB-next'",
        [],
    ).unwrap();
    let paused = lead_work_for(&s, "demo").unwrap();
    assert_eq!(paused.state, "waiting");
    assert!(paused.agent.is_empty());
    // Finished: idle again, and the chat was read when this sitting began.
    s.conn()
        .unwrap()
        .execute(
            "UPDATE jobs SET status = 'done', wait_until = '', finished_at = '2026-09-06T21:10:00Z' WHERE id = 'JOB-next'",
            [],
        )
        .unwrap();
    let after = lead_work_for(&s, "demo").unwrap();
    assert_eq!(
        (after.state.as_str(), after.read_at.as_str()),
        ("idle", "2026-09-06T21:01:00Z")
    );
    assert_eq!(lead_work_for(&s, "other").unwrap().state, "idle");
}

#[test]
fn messages_since_unread_and_immutable() {
    let _serial = crate::test_helpers::serial();
    let s = new_store();
    let a = new(&s, "demo", "T", "", 0, "human").unwrap();
    assert!(send_message(&s, "demo", "", "human", "   ").is_err());
    let m1 = send_message(&s, "demo", "", "human", "hello lead").unwrap();
    let m2 = reply(&s, &a.id, "demo-lead", "on it").unwrap();
    let m3 = send_message(&s, "demo", &a.id, "human", "thanks").unwrap();
    assert_eq!(
        (m1.id.as_str(), m2.id.as_str(), m3.id.as_str()),
        (
            "MSG-20260906T210000Z-1",
            "MSG-20260906T210000Z-2",
            "MSG-20260906T210000Z-3"
        )
    );
    assert!(m1.task_id.is_empty());
    assert_eq!(m2.task_id, a.id);
    assert_eq!(m2.project, "demo");
    assert!(send_message(&s, hive_store::COMMONS_SLUG, &a.id, "human", "x").is_err());
    let all = messages(&s, "demo", "", "", "").unwrap();
    let on_task = messages(&s, "", &a.id, "", "").unwrap();
    let since = messages(&s, "demo", "", &m1.id, "").unwrap();
    let unread = messages(&s, "demo", "", "", "demo-lead").unwrap();
    assert_eq!(
        (all.len(), on_task.len(), since.len(), unread.len()),
        (3, 2, 2, 2)
    );
    assert_eq!(since[0].id, m2.id);
    assert_eq!(
        mark_read(
            &s,
            &[m1.id.clone(), m3.id.clone(), "MSG-nope".into()],
            "demo-lead"
        )
        .unwrap(),
        2
    );
    assert_eq!(
        mark_read(&s, std::slice::from_ref(&m1.id), "demo-lead").unwrap(),
        0
    );
    assert!(
        messages(&s, "demo", "", "", "demo-lead")
            .unwrap()
            .is_empty()
    );
    let got = get_message(&s, &m1.id).unwrap();
    assert_eq!(got.read_by.join(","), "demo-lead,human");
    let evs = events(&s, "message.sent");
    assert_eq!(evs.len(), 3);
    assert_eq!(
        evs[1].detail,
        r#"{"author": "demo-lead", "project": "demo", "task_id": "TASK-001"}"#
    );
    assert!(
        s.conn()
            .unwrap()
            .execute("UPDATE messages SET body = 'x' WHERE id = ?", [&m1.id])
            .is_err()
    );
    assert!(
        s.conn()
            .unwrap()
            .execute("DELETE FROM messages WHERE id = ?", [&m1.id])
            .is_err()
    );
}

#[test]
fn finished_task_jobs_report_back_into_the_conversation_once() {
    let _serial = crate::test_helpers::serial();
    let s = new_store();
    let t = new(&s, "demo", "Ship the composer", "the brief", 30, "human").unwrap();
    let now = s.now();
    let job = |id: &str,
               source: &str,
               status: &str,
               finished: &str,
               result: &str,
               branch: &str,
               agent: &str| {
        s.conn().unwrap().execute(
            "INSERT INTO jobs (id, project, kind, title, source, status, created_at, finished_at, result, branch, lease_agent, created_by) VALUES (?, 'demo', 'task', ?, ?, ?, ?, ?, ?, ?, ?, 'demo-lead')",
            params![id, format!("Step {id}"), source, status, now, finished, result, branch, agent],
        ).unwrap();
    };
    job(
        "J-ui",
        &format!("task:{}:ui", t.id),
        "done",
        &now,
        "SUMMARY: the composer landed with its test",
        "hive/demo/J-ui",
        "cinder",
    );
    job(
        "J-api",
        &format!("task:{}:api", t.id),
        "failed",
        &now,
        "the route's test failed: 500 on POST",
        "",
        "quartz",
    );
    job(
        "J-live",
        &format!("task:{}:live", t.id),
        "leased",
        "",
        "",
        "",
        "ember",
    );
    job(
        "J-evolve",
        "evolve",
        "done",
        &now,
        "SUMMARY: unrelated",
        "",
        "cinder",
    );
    job(
        "J-check",
        &format!("task:{}:{ACCEPT_LABEL}", t.id),
        "done",
        &now,
        "PASS: works end to end",
        "",
        "cinder",
    );
    s.conn().unwrap().execute(
        "INSERT INTO runs (id, job_id, agent, project, started_at, finished_at, status, commits, summary) VALUES ('RUN-ui', 'J-ui', 'cinder', 'demo', ?, ?, 'done', 2, 'the composer landed')",
        params![now, now],
    ).unwrap();

    let reports = report_settled_jobs(&s, "demo").unwrap();
    assert_eq!(
        reports
            .iter()
            .map(|r| (r.job_id.as_str(), r.status.as_str(), r.author.as_str()))
            .collect::<Vec<_>>(),
        vec![("J-api", "failed", "quartz"), ("J-ui", "done", "cinder")]
    );
    let msgs = messages(&s, "", &t.id, "", "").unwrap();
    assert_eq!(msgs.len(), 2);
    let ui = msgs.iter().find(|m| m.job_id == "J-ui").unwrap();
    assert!(ui.is_report());
    assert_eq!(ui.author, "cinder");
    assert!(
        ui.body
            .starts_with("**Done** with the step \u{201c}Step J-ui\u{201d}."),
        "{}",
        ui.body
    );
    assert!(
        ui.body.contains("the composer landed with its test"),
        "{}",
        ui.body
    );
    assert!(
        ui.body.contains("wait on branch `hive/demo/J-ui`"),
        "{}",
        ui.body
    );
    assert!(ui.choices.is_empty());
    assert_eq!(ui.read_by, vec!["cinder".to_string()]);
    let api = msgs.iter().find(|m| m.job_id == "J-api").unwrap();
    assert!(
        api.body
            .starts_with("**Stopped** on the step \u{201c}Step J-api\u{201d}"),
        "{}",
        api.body
    );
    assert!(api.body.contains("500 on POST"), "{}", api.body);
    assert!(api.body.contains("the lead's call"), "{}", api.body);
    let sent = events(&s, "message.sent");
    assert_eq!(sent.len(), 2);
    assert!(
        sent.iter().all(|e| e.detail.contains("\"job_id\"")),
        "{:?}",
        sent[0].detail
    );

    // The activity feed shows them as reports on their job, the CLI tags them.
    let feed = activity_for(&s, &t.id, 0).unwrap();
    let report_items = feed
        .items
        .iter()
        .filter(|i| i.kind == "message" && i.what == "report")
        .collect::<Vec<_>>();
    assert_eq!(report_items.len(), 2);
    assert!(
        report_items
            .iter()
            .any(|i| i.job_id == "J-ui" && i.who == "cinder")
    );
    assert!(
        feed.items
            .iter()
            .all(|i| i.kind != "message" || i.what != "sent")
    );

    // A second tick writes nothing; the live job reports once it ends.
    assert!(report_settled_jobs(&s, "demo").unwrap().is_empty());
    assert_eq!(messages(&s, "", &t.id, "", "").unwrap().len(), 2);
    s.conn().unwrap().execute(
        "UPDATE jobs SET status = 'done', finished_at = ?, result = 'SUMMARY: live path checked' WHERE id = 'J-live'",
        [&now],
    ).unwrap();
    let again = report_settled_jobs(&s, "demo").unwrap();
    assert_eq!(again.len(), 1);
    assert_eq!(
        (again[0].job_id.as_str(), again[0].author.as_str()),
        ("J-live", "ember")
    );
    let live = get_message(&s, &again[0].message_id).unwrap();
    assert!(live.body.contains("It changed no code."), "{}", live.body);

    // A job requeued after a landing failure that ends anew reports anew,
    // and only once more.
    let later = hive_store::Store::open(hive_store::Options {
        home: s.home.clone(),
        now: "2026-09-06T22:30:00Z".into(),
        ..hive_store::Options::default()
    })
    .unwrap();
    s.conn().unwrap().execute(
        "UPDATE jobs SET status = 'done', finished_at = '2026-09-06T22:00:00Z', result = 'SUMMARY: second attempt' WHERE id = 'J-api'",
        [],
    ).unwrap();
    let third = report_settled_jobs(&later, "demo").unwrap();
    assert_eq!(
        third.iter().map(|r| r.job_id.as_str()).collect::<Vec<_>>(),
        vec!["J-api"]
    );
    assert_eq!(messages(&s, "", &t.id, "", "").unwrap().len(), 4);
    assert!(report_settled_jobs(&later, "demo").unwrap().is_empty());

    // A closed task's jobs stay quiet; so does a job that ended long ago.
    s.conn()
        .unwrap()
        .execute("UPDATE tasks SET status = 'done' WHERE id = ?", [&t.id])
        .unwrap();
    job(
        "J-late",
        &format!("task:{}:late", t.id),
        "done",
        &now,
        "late",
        "",
        "cinder",
    );
    assert!(report_settled_jobs(&later, "demo").unwrap().is_empty());
    s.conn()
        .unwrap()
        .execute(
            "UPDATE tasks SET status = 'in_progress' WHERE id = ?",
            [&t.id],
        )
        .unwrap();
    s.conn()
        .unwrap()
        .execute(
            "UPDATE jobs SET finished_at = '2026-09-06T10:00:00Z' WHERE id = 'J-late'",
            [],
        )
        .unwrap();
    assert!(report_settled_jobs(&later, "demo").unwrap().is_empty());
    s.conn()
        .unwrap()
        .execute(
            "UPDATE jobs SET finished_at = ? WHERE id = 'J-late'",
            [&now],
        )
        .unwrap();
    assert_eq!(report_settled_jobs(&later, "demo").unwrap().len(), 1);

    // A report needs its job; a plain message is no report.
    assert!(send_report(&s, &t.id, "cinder", "words", " ").is_err());
    let plain = reply(&s, &t.id, "demo-lead", "all landed").unwrap();
    assert!(!plain.is_report());
    assert!(plain.job_id.is_empty());
}

#[test]
fn report_body_says_how_the_step_ended_and_where_its_code_is() {
    let done = ReportFacts {
        title: "Add the composer".into(),
        status: "done".into(),
        result: "SUMMARY: composer added".into(),
        branch: String::new(),
        commits: 3,
    };
    let body = report_body(&done);
    assert!(
        body.contains("**Done** with the step \u{201c}Add the composer\u{201d}."),
        "{body}"
    );
    assert!(body.contains("have landed on the default branch"), "{body}");
    let untitled = ReportFacts {
        status: "failed".into(),
        result: "x".repeat(REPORT_RESULT_CAP + 10),
        ..ReportFacts::default()
    };
    let body = report_body(&untitled);
    assert!(
        body.starts_with("**Stopped** on my step: it did not finish."),
        "{body}"
    );
    assert!(body.contains("The full report is on the run."), "{body}");
    assert!(
        body.chars().count() < REPORT_RESULT_CAP + 300,
        "{}",
        body.chars().count()
    );
}

#[test]
fn compute_post_summary_limit() {
    let _serial = crate::test_helpers::serial();
    const PREFIX: &str = "compute request CR-001: Standard_B2ms for 1h - ";
    for length in [
        hive_board::MAX_SUMMARY_CHARS,
        hive_board::MAX_SUMMARY_CHARS + 1,
    ] {
        let s = new_store();
        let reason = "x".repeat(length - PREFIX.len());
        let request =
            request_compute(&s, "demo", "demo-lead", "Standard_B2ms", 1, &reason).unwrap();
        assert!(!request.proposal_post.is_empty());
        let (summary, body): (String, String) = s
            .conn()
            .unwrap()
            .query_row(
                "SELECT summary, body FROM posts WHERE id = ?",
                [&request.proposal_post],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        let mut want = format!("{PREFIX}{reason}");
        if length > hive_board::MAX_SUMMARY_CHARS {
            want.truncate(hive_board::MAX_SUMMARY_CHARS - 3);
            want.push_str("...");
        }
        assert_eq!(summary, want);
        assert!(summary.len() <= hive_board::MAX_SUMMARY_CHARS);
        assert!(body.contains(&format!("Reason: {reason}")));
    }
}

/// A reason in any script fits the board's limit by characters: the clip
/// never lands inside a character (which panicked the request and the
/// owner's answer to it), and text under the limit in characters but over
/// it in bytes is kept whole.
#[test]
fn compute_post_summary_clips_by_characters() {
    let _serial = crate::test_helpers::serial();
    const PREFIX: &str = "compute request CR-001: Standard_B2ms for 1h - ";
    let room = hive_board::MAX_SUMMARY_CHARS - PREFIX.len();
    let summary_of = |s: &TestStore, post: &str| -> String {
        s.conn()
            .unwrap()
            .query_row("SELECT summary FROM posts WHERE id = ?", [post], |r| {
                r.get(0)
            })
            .unwrap()
    };
    // Fits in characters, not in bytes: kept whole.
    let s = new_store();
    let reason = "é".repeat(room);
    let request = request_compute(&s, "demo", "demo-lead", "Standard_B2ms", 1, &reason).unwrap();
    assert_eq!(
        summary_of(&s, &request.proposal_post),
        format!("{PREFIX}{reason}")
    );
    // Over the limit, with a multi-byte character across every byte cut.
    let s = new_store();
    let reason = format!("a{}", "🙂".repeat(room));
    let request = request_compute(&s, "demo", "demo-lead", "Standard_B2ms", 1, &reason).unwrap();
    let summary = summary_of(&s, &request.proposal_post);
    assert_eq!(summary.chars().count(), hive_board::MAX_SUMMARY_CHARS);
    assert!(summary.starts_with(&format!("{PREFIX}a🙂")), "{summary}");
    assert!(summary.ends_with("🙂..."), "{summary}");
    // The owner's answer quotes the proposal's summary, clipped the same way.
    let denied = deny(&s, &request.id, "not now", "human").unwrap();
    assert_eq!(denied.status, "denied");
    let result: String = s
        .conn()
        .unwrap()
        .query_row(
            "SELECT summary FROM posts WHERE on_post = ? AND kind = 'result'",
            [&request.proposal_post],
            |r| r.get(0),
        )
        .unwrap();
    assert!(result.starts_with("declined: compute request"), "{result}");
    assert!(result.ends_with("🙂..."), "{result}");
    assert_eq!(result.chars().count(), "declined: ".len() + 200);
}

#[test]
fn compute_request_says_how_many_machine_runs_landed() {
    let _serial = crate::test_helpers::serial();
    let s = new_store();
    assert_eq!(machine_landing_line(&s).unwrap(), "");
    let conn = s.conn().unwrap();
    let add = |id: &str, executor: &str, status: &str, commits: i64, at: &str| {
        conn.execute(
            "INSERT INTO runs (id, job_id, agent, project, started_at, finished_at, status, commits, executor) VALUES (?, ?, 'w', 'demo', ?, ?, ?, ?, ?)",
            params![id, format!("job-{id}"), at, at, status, commits, executor],
        )
        .unwrap();
    };
    // Two runs with commits on machines whose work never came back, one
    // without commits and one on this machine: neither of those counts.
    add("r1", "hands-cr-1", "failed", 2, "2026-11-20T10:00:00Z");
    add("r2", "hands-cr-1", "failed", 1, "2026-11-21T10:00:00Z");
    // r1 failed before the fetch-failed event existed; r2 wrote one.
    conn.execute(
        "UPDATE runs SET summary = 'could not land the branch: fatal: Could not read from remote repository.' WHERE id = 'r1'",
        [],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO events (at, actor, action, subject, detail) VALUES ('2026-11-21T10:00:00Z', 'runner', 'executor.fetch-failed', 'hands-cr-1', '{\"job\":\"job-r2\",\"run\":\"r2\"}')",
        [],
    )
    .unwrap();
    add("r3", "hands-cr-1", "done", 0, "2026-11-22T10:00:00Z");
    add("r4", "local", "done", 3, "2026-11-22T11:00:00Z");
    // Ordinary failures on a machine would have ended the same here: a
    // failed check, an identity refusal, a stale lease (TASK-138 item 5).
    add("r6", "hands-cr-1", "failed", 1, "2026-11-22T12:00:00Z");
    add("r7", "hands-cr-1", "failed", 1, "2026-11-22T13:00:00Z");
    add("r8", "hands-cr-1", "stale", 1, "2026-11-22T14:00:00Z");
    for (id, summary) in [
        ("r6", "1 commit(s) but verify exit 1; nothing landed"),
        (
            "r7",
            "1 commit(s) refused: commit abc is not signed by the run's key; nothing landed",
        ),
        (
            "r8",
            "lease lost: generation 2 is no longer current; 1 commit(s) discarded",
        ),
    ] {
        conn.execute(
            "UPDATE runs SET summary = ? WHERE id = ?",
            params![summary, id],
        )
        .unwrap();
    }
    let line = machine_landing_line(&s).unwrap();
    assert!(
        line.starts_with("Machines so far: 0 of the last 2 runs with commits"),
        "{line}"
    );
    assert!(line.contains("did not come back"), "{line}");
    let r = request_compute(&s, "demo", "demo-lead", "Standard_B2ms", 4, "a big run").unwrap();
    let body: String = conn
        .query_row(
            "SELECT body FROM posts WHERE id = ?",
            [&r.proposal_post],
            |r| r.get(0),
        )
        .unwrap();
    assert!(body.contains(&line), "{body}");
    add("r5", "hands-cr-2", "done", 1, "2026-11-23T10:00:00Z");
    let line = machine_landing_line(&s).unwrap();
    assert_eq!(
        line,
        "Machines so far: 1 of the last 3 runs with commits on rented or paired machines landed (the last at 2026-11-23T10:00:00Z)."
    );
}

/// A request for the shared board is a request for a machine every project can use: it is
/// filed like any other, its proposal says whose work the machine takes, and the projects its
/// machine is paired for are `*`. Read as a project's slug, "commons" would keep the machine
/// for a board, which is not a project whose jobs a machine runs.
#[test]
fn compute_request_for_any_project_serves_every_project() {
    let _serial = crate::test_helpers::serial();
    let s = new_store();
    assert_eq!(ANY_PROJECT, hive_store::COMMONS_SLUG);
    assert_eq!(machine_projects(ANY_PROJECT), "*");
    assert_eq!(machine_projects("demo"), "demo");
    assert_eq!(machine_projects_words(ANY_PROJECT), "every project");
    assert_eq!(machine_projects_words("demo"), "project `demo`");
    let any = request_compute(
        &s,
        ANY_PROJECT,
        "demo-lead",
        "Standard_B2ms",
        4,
        "a full queue",
    )
    .unwrap();
    assert_eq!(
        (any.project.as_str(), any.status.as_str()),
        (ANY_PROJECT, "pending")
    );
    let body_of = |post: &str| -> (String, String) {
        s.conn()
            .unwrap()
            .query_row(
                "SELECT project, body FROM posts WHERE id = ?",
                [post],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap()
    };
    let (project, body) = body_of(&any.proposal_post);
    assert_eq!(project, ANY_PROJECT);
    assert!(
        body.starts_with(
            "demo-lead asks for one Standard_B2ms machine for 4 hours. Every project's work can run on it.\n"
        ),
        "{body}"
    );
    // One project's request says nothing of the kind.
    let one = request_compute(&s, "demo", "demo-lead", "Standard_B2ms", 4, "one build").unwrap();
    let (_, body) = body_of(&one.proposal_post);
    assert!(
        body.starts_with("demo-lead asks for one Standard_B2ms machine for 4 hours.\n\nReason:"),
        "{body}"
    );
    // The owner's yes is recorded where the request was filed, and the list finds it there.
    let yes = approve(&s, &any.id, "go ahead", "human").unwrap();
    assert_eq!(yes.status, "approved");
    let listed = list_compute(&s, ANY_PROJECT, "approved").unwrap();
    assert_eq!(
        listed.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(),
        vec![any.id.as_str()]
    );
    // A slug that names no project is still refused.
    assert!(request_compute(&s, "nobody", "demo-lead", "Standard_B2ms", 4, "x").is_err());
}

/// PR 291 review, item 2: a machine for any project is one machine like any other. The caps
/// count it beside a project's own request for the whole hub, so asking for "Any project" never
/// buys a machine past `compute.max_vms`, and the request after both waits for the owner.
#[test]
fn an_any_project_request_counts_against_max_vms_beside_a_projects() {
    let _serial = crate::test_helpers::serial();
    let s = new_store();
    for (k, v) in [
        ("compute.auto_approve", "1"),
        ("compute.max_vms", "2"),
        ("compute.max_hours_per_day", "24"),
    ] {
        s.set_setting("human", k, v).unwrap();
    }
    let one = request_compute(&s, "demo", "demo-lead", "", 2, "one build").unwrap();
    assert_eq!(one.status, "approved", "{one:?}");
    let any = request_compute(&s, ANY_PROJECT, "demo-lead", "", 2, "a full queue").unwrap();
    assert_eq!(any.status, "approved", "{any:?}");
    let caps = get_caps(&s).unwrap();
    assert_eq!((caps.vms_now, caps.max_vms), (2, 2), "{caps:?}");
    // Either kind of request past the cap waits for the owner, whichever came first.
    for project in ["demo", ANY_PROJECT] {
        let over = request_compute(&s, project, "demo-lead", "", 1, "one more").unwrap();
        assert_eq!(over.status, "pending", "{project}: {over:?}");
    }
    // An any-project request alone at the cap holds a project's back the same way.
    s.set_setting("human", "compute.max_vms", "1").unwrap();
    set_compute_status(&s, &one.id, "released", "", "daemon").unwrap();
    let caps = get_caps(&s).unwrap();
    assert_eq!(
        caps.vms_now, 1,
        "the any-project machine still counts: {caps:?}"
    );
    let held = request_compute(&s, "demo", "demo-lead", "", 1, "after it").unwrap();
    assert_eq!(held.status, "pending", "{held:?}");
}

#[test]
fn compute_auto_approve_under_caps_else_proposal() {
    let _serial = crate::test_helpers::serial();
    let s = new_store();
    assert!(request_compute(&s, "demo", "demo-lead", "", 0, "x").is_err());
    let r1 = request_compute(
        &s,
        "demo",
        "demo-lead",
        "Standard_B2ms",
        4,
        "run the  parity suite",
    )
    .unwrap();
    assert_eq!((r1.id.as_str(), r1.status.as_str()), ("CR-001", "pending"));
    assert!(!r1.proposal_post.is_empty());
    let (kind, area, thread, summary, project): (String, String, String, String, String) = s
        .conn()
        .unwrap()
        .query_row(
            "SELECT kind, area, thread, summary, project FROM posts WHERE id = ?",
            [&r1.proposal_post],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        )
        .unwrap();
    assert_eq!(
        (
            kind.as_str(),
            area.as_str(),
            thread.as_str(),
            project.as_str(),
            summary.as_str()
        ),
        (
            "proposal",
            "runner",
            "compute",
            "demo",
            "compute request CR-001: Standard_B2ms for 4h - run the parity suite"
        )
    );
    assert!(r1.proposal_post.starts_with("20260906T210000Z-demo-lead"));
    let posts: i64 = s
        .conn()
        .unwrap()
        .query_row(
            "SELECT posts FROM agents WHERE name = 'demo-lead'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(posts, 1);
    let r2 = request_compute(&s, "demo", "demo-lead", "Standard_B2ms", 1, "again").unwrap();
    assert_eq!(r2.proposal_post, format!("{}-2", r1.proposal_post));
    for (k, v) in [
        ("compute.auto_approve", "1"),
        ("compute.max_vms", "1"),
        ("compute.max_hours_per_day", "8"),
    ] {
        s.set_setting("human", k, v).unwrap();
    }
    let r3 = request_compute(&s, "demo", "demo-lead", "", 2, "under caps").unwrap();
    assert_eq!(
        (
            r3.status.as_str(),
            r3.decided_by.as_str(),
            r3.size.as_str(),
            r3.proposal_post.as_str()
        ),
        ("approved", "hive", "Standard_B2ms", "")
    );
    let caps = get_caps(&s).unwrap();
    assert_eq!(
        (
            caps.vms_now,
            caps.hours_today,
            caps.auto_approve,
            caps.max_vms
        ),
        (1, 7, true, 1)
    );
    let r4 = request_compute(&s, "demo", "demo-lead", "", 1, "over the vm cap").unwrap();
    assert_eq!(r4.status, "pending");
    s.set_setting("human", "compute.max_vms", "5").unwrap();
    let r5 = request_compute(&s, "demo", "demo-lead", "", 3, "over the hours cap").unwrap();
    assert_eq!(r5.status, "pending");
    assert!(approve(&s, &r3.id, "", "human").is_err());
    let ok = approve(&s, &r1.id, "go ahead", "").unwrap();
    assert_eq!(
        (
            ok.status.as_str(),
            ok.decided_by.as_str(),
            ok.words.as_str()
        ),
        ("approved", "human", "go ahead")
    );
    s.set_setting("human", "light_model", "lead-light").unwrap();
    let no = deny(&s, &r2.id, "not now", "demo-lead").unwrap();
    assert_eq!(no.status, "denied");
    let (answer, result, model, provider): (String, String, String, String) = s
        .conn()
        .unwrap()
        .query_row(
            "SELECT answer, result_post, decided_model, decided_provider FROM decisions WHERE post_id = ?",
            [&r1.proposal_post],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .unwrap();
    assert_eq!(answer, "yes");
    // The human's compute decision names no model or provider; an agent's
    // names its model and the hub's provider, on the row and the event
    // (ADR-072).
    assert_eq!((model.as_str(), provider.as_str()), ("", ""));
    let (model, provider): (String, String) = s
        .conn()
        .unwrap()
        .query_row(
            "SELECT decided_model, decided_provider FROM decisions WHERE post_id = ?",
            [&r2.proposal_post],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert!(!model.is_empty(), "the agent's model or the light model");
    assert_eq!(provider, s.setting("provider", ""));
    let ev = events(&s, "decide");
    let denied: serde_json::Value = serde_json::from_str(
        &ev.iter()
            .find(|e| e.subject == r2.proposal_post)
            .map(|e| e.detail.clone())
            .unwrap_or_default(),
    )
    .unwrap_or_default();
    assert_eq!(denied["decided_model"], model.as_str(), "{ev:?}");
    assert_eq!(denied["decided_provider"], provider.as_str());
    assert!(!result.is_empty());
    let (resolution, rsum): (String, String) = s
        .conn()
        .unwrap()
        .query_row(
            "SELECT resolution, summary FROM posts WHERE id = ?",
            [&result],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(resolution, "accepted");
    assert!(rsum.starts_with("accepted: compute request CR-001"));
    assert_eq!(events(&s, "compute.approved").len(), 2);
    assert_eq!(events(&s, "compute.denied").len(), 1);
    assert_eq!(events(&s, "decide").len(), 2);
    let rd = set_compute_status(&s, &r1.id, "ready", "hand-1", "runner").unwrap();
    assert_eq!(
        (rd.status.as_str(), rd.executor.as_str()),
        ("ready", "hand-1")
    );
    assert!(
        s.conn()
            .unwrap()
            .execute("DELETE FROM compute_requests WHERE id = ?", [&r1.id])
            .is_err()
    );
    assert_eq!(list_compute(&s, "demo", "pending").unwrap().len(), 2);
}

#[test]
fn a_request_that_failed_before_a_machine_was_ready_does_not_spend_the_day() {
    let _serial = crate::test_helpers::serial();
    let s = new_store();
    for (k, v) in [
        ("compute.auto_approve", "1"),
        ("compute.max_vms", "1"),
        ("compute.max_hours_per_day", "4"),
    ] {
        s.set_setting("human", k, v).unwrap();
    }
    let r1 = request_compute(&s, "demo", "demo-lead", "", 4, "first try").unwrap();
    assert_eq!(r1.status, "approved");
    assert_eq!(get_caps(&s).unwrap().hours_today, 4);
    // Provisioning never produced a machine: the probe failed, the executor
    // stays empty. The day's hours come back and the retry is approved.
    set_compute_status(&s, &r1.id, "provisioning", "", "runner").unwrap();
    let failed = set_compute_status(&s, &r1.id, "failed", "", "runner").unwrap();
    assert_eq!(
        (failed.status.as_str(), failed.executor.as_str()),
        ("failed", "")
    );
    assert_eq!(get_caps(&s).unwrap().hours_today, 0);
    let r2 = request_compute(&s, "demo", "demo-lead", "", 4, "second try").unwrap();
    assert_eq!(r2.status, "approved");
    assert_eq!(get_caps(&s).unwrap().hours_today, 4);
    // A machine that was ready and then failed did run: its hours stay spent.
    set_compute_status(&s, &r2.id, "ready", "hand-2", "runner").unwrap();
    let ran = set_compute_status(&s, &r2.id, "failed", "", "runner").unwrap();
    assert_eq!(
        (ran.status.as_str(), ran.executor.as_str()),
        ("failed", "hand-2")
    );
    assert_eq!(get_caps(&s).unwrap().hours_today, 4);
    let r3 = request_compute(&s, "demo", "demo-lead", "", 1, "over the day").unwrap();
    assert_eq!(r3.status, "pending");
}

/// Two rentals replayed on one hub ran 5.2 and 8.0 hours on 4-hour approvals while the day
/// counted 4 each: the cap counts what machines ran that UTC day, not what was asked.
#[test]
fn the_day_counts_the_hours_machines_ran_not_the_hours_asked() {
    let _serial = crate::test_helpers::serial();
    let s = new_store();
    // The store's clock reads 2026-09-06T21:00:00Z.
    let conn = s.conn().unwrap();
    let request = |id: &str, hours: i32, status: &str, executor: &str, at: &str| {
        conn.execute(
            "INSERT INTO compute_requests(id,project,requested_by,size,hours,reason,status,decided_by,executor,at,updated_at) VALUES(?,'demo','demo-lead','Standard_B2ms',?,'more hands',?,'human',?,?,?)",
            params![id, hours, status, executor, at, at],
        )
        .unwrap();
    };
    let machine = |id: &str, made: &str, released: &str| {
        conn.execute(
            "INSERT INTO compute_machines(request_id,provider,name,executor,created_at,released_at) VALUES(?,'azure',?,?,?,?)",
            params![id, id.to_lowercase(), format!("hands-{}", id.to_lowercase()), made, released],
        )
        .unwrap();
    };
    // Approved for 4 hours, ran 8 before its last run ended and it was released.
    request(
        "CR-001",
        4,
        "released",
        "hands-cr-001",
        "2026-09-06T08:00:00Z",
    );
    machine("CR-001", "2026-09-06T08:10:00Z", "2026-09-06T16:10:00Z");
    // Made yesterday, ran 3 hours into today.
    request(
        "CR-002",
        4,
        "released",
        "hands-cr-002",
        "2026-09-05T22:00:00Z",
    );
    machine("CR-002", "2026-09-05T23:00:00Z", "2026-09-06T03:00:00Z");
    // Failed before a machine was made: nothing spent.
    request("CR-003", 4, "failed", "", "2026-09-06T17:00:00Z");
    // Ready half an hour of its two: it holds the rest.
    request("CR-004", 2, "ready", "hands-cr-004", "2026-09-06T20:30:00Z");
    machine("CR-004", "2026-09-06T20:30:00Z", "");
    drop(conn);
    assert_eq!(get_caps(&s).unwrap().hours_today, 8 + 3 + 2);
    for (k, v) in [
        ("compute.auto_approve", "1"),
        ("compute.max_vms", "5"),
        ("compute.max_hours_per_day", "14"),
    ] {
        s.set_setting("human", k, v).unwrap();
    }
    let over = request_compute(&s, "demo", "demo-lead", "", 2, "past what ran today").unwrap();
    assert_eq!(over.status, "pending", "{over:?}");
}

/// `compute.max_hours_per_day` 0 means none, as its description says and as the compute
/// worker reads it when it provisions; approval read it as no cap.
#[test]
fn no_hours_a_day_approves_nothing() {
    let _serial = crate::test_helpers::serial();
    let s = new_store();
    for (k, v) in [
        ("compute.auto_approve", "1"),
        ("compute.max_vms", "2"),
        ("compute.max_hours_per_day", "0"),
    ] {
        s.set_setting("human", k, v).unwrap();
    }
    let r = request_compute(&s, "demo", "demo-lead", "", 1, "none allowed").unwrap();
    assert_eq!(r.status, "pending", "{r:?}");
    // The pending request holds its hour, so two make room for one more.
    s.set_setting("human", "compute.max_hours_per_day", "2")
        .unwrap();
    let r = request_compute(&s, "demo", "demo-lead", "", 1, "one allowed").unwrap();
    assert_eq!(r.status, "approved", "{r:?}");
}

/// `hive compute request --hours 2147483647` with an hour already counted today wrapped the
/// day's sum round to a negative number in a release build, was approved on its own, and the
/// worker's cap let a machine with no hour limit be rented. It is refused at the door now, with
/// the most a request may ask in the error.
#[test]
fn a_request_for_more_hours_than_a_day_allows_is_refused() {
    let _serial = crate::test_helpers::serial();
    let s = new_store();
    for (k, v) in [
        ("compute.auto_approve", "1"),
        ("compute.max_vms", "2"),
        ("compute.max_hours_per_day", "8"),
    ] {
        s.set_setting("human", k, v).unwrap();
    }
    let first = request_compute(&s, "demo", "demo-lead", "", 1, "one hour").unwrap();
    assert_eq!(first.status, "approved", "{first:?}");
    let err = request_compute(&s, "demo", "demo-lead", "", i32::MAX, "forever")
        .expect_err("an absurd request is refused");
    let said = format!("{err:#}");
    assert!(
        said.contains("2147483647 hours") && said.contains("(8)"),
        "{said}"
    );
    let err = request_compute(&s, "demo", "demo-lead", "", 9, "past the cap").expect_err("refused");
    assert!(format!("{err:#}").contains("(8)"), "{err:#}");
    // A cap above a day still lets one request ask no more than a day.
    s.set_setting("human", "compute.max_hours_per_day", "100")
        .unwrap();
    let err = request_compute(&s, "demo", "demo-lead", "", 25, "past a day").expect_err("refused");
    assert!(format!("{err:#}").contains("(24)"), "{err:#}");
    let fine = request_compute(&s, "demo", "demo-lead", "", 24, "a day").unwrap();
    assert_eq!(fine.status, "approved", "{fine:?}");
    // Nothing of the refused ones was recorded.
    let n: i64 = s
        .conn()
        .unwrap()
        .query_row("SELECT COUNT(*) FROM compute_requests", [], |r| r.get(0))
        .unwrap();
    assert_eq!(n, 2);
}

/// A pending request filed before the door refused absurd hours (here written straight into
/// the store) is refused at `hive compute approve` with the reason: approved, it would count
/// `i32::MAX` against the day and the worker would refuse it after the owner said yes. It can
/// still be denied, and a request inside a day is approved as before.
#[test]
fn approving_a_request_for_absurd_hours_is_refused_with_the_reason() {
    let _serial = crate::test_helpers::serial();
    let s = new_store();
    let conn = s.conn().unwrap();
    for (id, hours) in [("CR-001", i32::MAX), ("CR-002", 25), ("CR-003", 24)] {
        conn.execute(
            "INSERT INTO compute_requests(id,project,requested_by,size,hours,reason,status,decided_by,executor,at,updated_at) VALUES(?,'demo','demo-lead','Standard_B2ms',?,'more hands','pending','','',?,?)",
            params![id, hours, "2026-09-06T08:00:00Z", "2026-09-06T08:00:00Z"],
        )
        .unwrap();
    }
    drop(conn);
    for (id, hours) in [("CR-001", i32::MAX), ("CR-002", 25)] {
        let err = approve(&s, id, "yes", "human").expect_err("absurd hours are refused");
        let said = format!("{err:#}");
        assert!(
            said.contains(&format!("{id} asks for {hours} hours")) && said.contains("1 to 24"),
            "{said}"
        );
        assert_eq!(get_compute(&s, id).unwrap().status, "pending");
    }
    let denied = deny(&s, "CR-001", "too many hours", "human").unwrap();
    assert_eq!(denied.status, "denied", "{denied:?}");
    let fine = approve(&s, "CR-003", "a day", "human").unwrap();
    assert_eq!(fine.status, "approved", "{fine:?}");
}

/// A day whose sum passes what an i32 holds (rows written before the door refused such asks)
/// counts as over every cap; it never wraps round to a small or negative number.
#[test]
fn a_day_sum_past_i32_counts_as_over_the_cap() {
    let _serial = crate::test_helpers::serial();
    let s = new_store();
    let conn = s.conn().unwrap();
    for id in ["CR-001", "CR-002"] {
        conn.execute(
            "INSERT INTO compute_requests(id,project,requested_by,size,hours,reason,status,decided_by,executor,at,updated_at) VALUES(?,'demo','demo-lead','Standard_B2ms',?,'more hands','approved','hive','',?,?)",
            params![id, i32::MAX, "2026-09-06T20:00:00Z", "2026-09-06T20:00:00Z"],
        )
        .unwrap();
    }
    drop(conn);
    let caps = get_caps(&s).unwrap();
    assert_eq!(caps.hours_today, i32::MAX);
    for (k, v) in [
        ("compute.auto_approve", "1"),
        ("compute.max_vms", "5"),
        ("compute.max_hours_per_day", "24"),
    ] {
        s.set_setting("human", k, v).unwrap();
    }
    let r = request_compute(&s, "demo", "demo-lead", "", 1, "one more").unwrap();
    assert_eq!(r.status, "pending", "{r:?}");
}

/// The day's hours are counted from the store's clock; one that does not read is an error, so
/// nothing is rented on a count of zero.
#[test]
fn a_clock_that_does_not_read_counts_no_hours() {
    let _serial = crate::test_helpers::serial();
    let s = new_store();
    let conn = s.conn().unwrap();
    let err = hours_today(&conn, "not a time").expect_err("no count from a bad clock");
    assert!(format!("{err:#}").contains("does not read"), "{err:#}");
}

#[test]
fn request_refused_before_a_machine_when_the_hands_binary_is_missing() {
    let _serial = crate::test_helpers::serial();
    let old = crate::hands::set_hands_binary_probe(Some(Box::new(|arch| {
        Some(format!(
            "hands binary linux/{arch}: none; install cargo-zigbuild (cargo install cargo-zigbuild)"
        ))
    })));
    let s = new_store();
    let (mut c, _out) = ctx_for(&s, "owner", "demo", false);
    let err = run_cmd(
        &mut c,
        "compute",
        &["request", "--size", "Standard_B2ms", "--reason", "build"],
    )
    .expect_err("the missing toolchain refuses the request");
    let text = format!("{err:#}");
    assert!(text.contains("refused"), "{text}");
    assert!(text.contains("cargo-zigbuild"), "{text}");
    // Nothing was requested: no CR row, so nothing can be approved and
    // provisioned into the CR-001/CR-002 failure.
    let n: i64 = s
        .conn()
        .unwrap()
        .query_row("SELECT COUNT(*) FROM compute_requests", [], |r| r.get(0))
        .unwrap();
    assert_eq!(n, 0);
    let _ = crate::hands::set_hands_binary_probe(old);
}

fn ctx_for(s: &hive_store::Store, agent: &str, project: &str, json: bool) -> (Context, Buffer) {
    let out = Buffer::new();
    let err = out.clone();
    (
        Context {
            store: Some(s.clone()),
            home: s.home.clone(),
            out: Box::new(out.clone()),
            err: Box::new(err),
            json,
            quiet: false,
            color: false,
            agent: agent.into(),
            project: project.into(),
            session: String::new(),
            now: String::new(),
            args: Vec::new(),
        },
        out,
    )
}

fn run_cmd(c: &mut Context, name: &str, args: &[&str]) -> anyhow::Result<()> {
    register();
    let cmd = hive_cli::lookup(name).unwrap();
    let mut fs = FlagSet::new(name);
    if let Some(flags) = cmd.flags {
        flags(&mut fs);
    }
    let args = args.iter().map(|s| (*s).to_string()).collect::<Vec<_>>();
    let positional = hive_cli::flags::parse_interleaved(&mut fs, &args)?;
    (cmd.run)(c, &fs, &positional)
}

#[test]
fn commands_end_to_end() {
    let _serial = crate::test_helpers::serial();
    // `hive compute approve` below is the owner's at a terminal: no run of Hive's around it.
    let _runs: Vec<_> = [
        "HIVE_CONVERSATION",
        "HIVE_JOB",
        "HIVE_SCHEDULE",
        "HIVE_HARNESS",
        "HIVE_AGENT",
    ]
    .into_iter()
    .map(hive_testutil::unsetenv)
    .collect();
    let s = new_store();
    let brief_dir = tempfile::tempdir().unwrap();
    let brief_file = brief_dir.path().join("brief.md");
    std::fs::write(&brief_file, "# Brief\n\nDo the thing.\n").unwrap();
    let (mut c, out) = ctx_for(&s, "", "demo", false);
    run_cmd(
        &mut c,
        "task",
        &[
            "new",
            "--title",
            "Ship it",
            "--brief-file",
            brief_file.to_str().unwrap(),
            "--priority",
            "2",
        ],
    )
    .unwrap();
    assert!(out.string().contains("TASK-001 created in demo: Ship it"));
    let (mut c, out) = ctx_for(&s, "demo-lead", "", true);
    run_cmd(&mut c, "task", &["show", "TASK-001"]).unwrap();
    let show: serde_json::Value = serde_json::from_str(&out.string()).unwrap();
    assert_eq!(show["task"]["created_by"], "human");
    assert_eq!(show["task"]["brief"], "# Brief\n\nDo the thing.\n");
    assert_eq!(show["revisions"].as_array().unwrap().len(), 1);
    assert!(show["messages"].is_array());
    assert!(show["jobs"].is_array());
    let (mut c, out) = ctx_for(&s, "demo-lead", "", false);
    run_cmd(&mut c, "task", &["reply", "TASK-001", "starting", "now"]).unwrap();
    run_cmd(&mut c, "task", &["status", "TASK-001", "in_progress"]).unwrap();
    run_cmd(
        &mut c,
        "task",
        &[
            "amend",
            "TASK-001",
            "--note",
            "clarified",
            "--brief",
            "Do it faster.",
        ],
    )
    .unwrap();
    run_cmd(&mut c, "task", &["list"]).unwrap();
    let text = out.string();
    assert!(text.contains("MSG-"));
    assert!(text.contains("TASK-001 is in_progress"));
    assert!(text.contains("amended: rev 2"));
    assert!(text.contains("in_progress"));
    let (mut c, _) = ctx_for(&s, "", "demo", false);
    run_cmd(
        &mut c,
        "msg",
        &["send", "--task", "TASK-001", "how", "is", "it", "going?"],
    )
    .unwrap();
    let (mut c, out) = ctx_for(&s, "demo-lead", "demo", true);
    run_cmd(&mut c, "msg", &["list", "--unread"]).unwrap();
    let list: serde_json::Value = serde_json::from_str(&out.string()).unwrap();
    let arr = list["messages"].as_array().unwrap();
    assert_eq!(arr.len(), 1);
    assert_eq!(arr[0]["author"], "human");
    assert_eq!(arr[0]["body"], "how is it going?");
    let msg_id = arr[0]["id"].as_str().unwrap();
    let (mut c, out) = ctx_for(&s, "demo-lead", "", false);
    run_cmd(&mut c, "msg", &["read", msg_id]).unwrap();
    assert!(out.string().contains("1 marked read for demo-lead"));
    // The lead asks with choices; the terminal lists them, the owner's pick
    // (a plain reply) ends the review.
    let (mut c, out) = ctx_for(&s, "demo-lead", "", false);
    run_cmd(&mut c, "task", &["status", "TASK-001", "review"]).unwrap();
    run_cmd(
        &mut c,
        "task",
        &[
            "reply",
            "TASK-001",
            "The check fails twice. How do we go on?",
            "--choice",
            "Try again another way",
            "--choice",
            "Good enough, close it=done",
            "--recommend",
            "Try again another way",
        ],
    )
    .unwrap();
    let text = out.string();
    assert!(
        text.contains("[1] Try again another way  (recommended)\n"),
        "{text}"
    );
    assert!(
        text.contains("[2] Good enough, close it  (done)\n"),
        "{text}"
    );
    let (mut c, _) = ctx_for(&s, "demo-lead", "demo", false);
    let err = run_cmd(
        &mut c,
        "msg",
        &["send", "no task", "--choice", "*x", "--choice", "y"],
    )
    .unwrap_err();
    assert!(err.to_string().contains("belong to a task"), "{err}");
    // An agent's question with no answers to pick is refused; a lone choice
    // or one with none recommended too.
    let (mut c, _) = ctx_for(&s, "demo-lead", "", false);
    let err = run_cmd(&mut c, "task", &["reply", "TASK-001", "Shall I merge it?"]).unwrap_err();
    assert!(err.to_string().contains("carries its answers"), "{err}");
    let (mut c, _) = ctx_for(&s, "demo-lead", "", false);
    let err = run_cmd(
        &mut c,
        "task",
        &["reply", "TASK-001", "Shall I merge it?", "--choice", "OK"],
    )
    .unwrap_err();
    assert!(err.to_string().contains("not a choice"), "{err}");
    let (mut c, _) = ctx_for(&s, "demo-lead", "", false);
    let err = run_cmd(
        &mut c,
        "task",
        &[
            "reply", "TASK-001", "Merge?", "--choice", "Yes", "--choice", "No",
        ],
    )
    .unwrap_err();
    assert!(err.to_string().contains("recommended"), "{err}");
    let (mut c, out) = ctx_for(&s, "", "", true);
    run_cmd(&mut c, "task", &["show", "TASK-001"]).unwrap();
    let show: serde_json::Value = serde_json::from_str(&out.string()).unwrap();
    assert_eq!(show["task"]["status"], "review");
    let msgs = show["messages"].as_array().unwrap();
    let asked = msgs.last().unwrap();
    assert_eq!(asked["choices"][1]["action"], "done");
    let (mut c, _) = ctx_for(&s, "", "", false);
    run_cmd(
        &mut c,
        "task",
        &["reply", "TASK-001", "Try again another way"],
    )
    .unwrap();
    let (mut c, out) = ctx_for(&s, "", "", true);
    run_cmd(&mut c, "task", &["show", "TASK-001"]).unwrap();
    let show: serde_json::Value = serde_json::from_str(&out.string()).unwrap();
    assert_eq!(show["task"]["status"], "in_progress");
    let (mut c, out) = ctx_for(&s, "demo-lead", "demo", false);
    run_cmd(
        &mut c,
        "compute",
        &[
            "request",
            "--size",
            "Standard_D4s",
            "--hours",
            "3",
            "--reason",
            "parity runs",
        ],
    )
    .unwrap();
    assert!(out.string().contains("CR-001 pending"));
    let (mut c, out) = ctx_for(&s, "", "", false);
    run_cmd(
        &mut c,
        "compute",
        &["approve", "CR-001", "--words", "yes please"],
    )
    .unwrap();
    assert!(out.string().contains("CR-001 approved by human"));
    let (mut c, out) = ctx_for(&s, "", "", true);
    run_cmd(&mut c, "compute", &["list"]).unwrap();
    let cl: serde_json::Value = serde_json::from_str(&out.string()).unwrap();
    assert_eq!(cl["requests"].as_array().unwrap().len(), 1);
    assert_eq!(cl["caps"]["vms_now"], 1);
    let (mut c, _) = ctx_for(&s, "", "no-such-project", false);
    let err = run_cmd(&mut c, "compute", &["list"]).unwrap_err();
    assert!(
        err.to_string().contains("No project"),
        "unexpected error: {err}"
    );
    let (mut c, _) = ctx_for(&s, "", "", false);
    run_cmd(
        &mut c,
        "task",
        &["cancel", "TASK-001", "--reason", "done differently"],
    )
    .unwrap();
    assert!(run_cmd(&mut c, "task", &["bogus"]).is_err());
    assert!(run_cmd(&mut c, "task", &["show", "TASK-404"]).is_err());
    let (mut c, out) = ctx_for(&s, "", "", false);
    run_cmd(&mut c, "task", &["show", "TASK-001"]).unwrap();
    for want in [
        "TASK-001  cancelled  Ship it",
        "REVISIONS",
        "MESSAGES",
        "starting now",
        "JOBS",
        "Do it faster.",
    ] {
        assert!(
            out.string().contains(want),
            "missing {want}:\n{}",
            out.string()
        );
    }
}

#[test]
fn task_list_rejects_unknown_project() {
    let _serial = crate::test_helpers::serial();
    let s = new_store();
    let (mut c, _) = ctx_for(&s, "", "demmo", false);
    let err = run_cmd(&mut c, "task", &["list"]).unwrap_err();
    assert!(
        err.to_string().contains("No project \"demmo\""),
        "unexpected error: {err}"
    );
    let (mut c, out) = ctx_for(&s, "", "demo", false);
    run_cmd(&mut c, "task", &["list"]).unwrap();
    assert!(out.string().contains("No tasks."));
}

#[test]
fn watch_delivers_events_from_another_connection() {
    let _serial = crate::test_helpers::serial();
    let s = new_store();
    let other = hive_store::Store::open(hive_store::Options {
        home: s.home.clone(),
        now: "2026-09-06T21:05:00Z".into(),
        ..hive_store::Options::default()
    })
    .unwrap();
    let (mut c, out) = ctx_for(&s, "", "demo", false);
    let cancel = hive_bus::CancellationToken::new();
    let done_cancel = cancel.clone();
    let handle = std::thread::spawn(move || {
        watch(
            done_cancel,
            &mut c,
            -1,
            hive_bus::Filter {
                project: "demo".into(),
                ..hive_bus::Filter::default()
            },
            Duration::from_millis(10),
            false,
        )
    });
    std::thread::sleep(Duration::from_millis(60));
    new(&other, "demo", "From elsewhere", "", 0, "human").unwrap();
    new(&other, hive_store::COMMONS_SLUG, "Not demo", "", 0, "human").unwrap();
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline && !out.string().contains("TASK-001") {
        std::thread::sleep(Duration::from_millis(20));
    }
    cancel.cancel();
    handle.join().unwrap().unwrap();
    let text = out.string();
    assert!(text.contains("2026-09-06T21:05:00Z human task.created TASK-001"));
    assert!(!text.contains("TASK-002"));

    let (mut c, out) = ctx_for(&s, "", "", true);
    let cancel = hive_bus::CancellationToken::new();
    let done_cancel = cancel.clone();
    let handle = std::thread::spawn(move || {
        watch(
            done_cancel,
            &mut c,
            0,
            hive_bus::Filter {
                actions: vec!["task.created".into()],
                ..hive_bus::Filter::default()
            },
            Duration::from_millis(10),
            false,
        )
    });
    let deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < deadline && out.string().lines().count() < 2 {
        std::thread::sleep(Duration::from_millis(20));
    }
    cancel.cancel();
    handle.join().unwrap().unwrap();
    let lines = out
        .string()
        .trim()
        .lines()
        .map(ToString::to_string)
        .collect::<Vec<_>>();
    assert_eq!(lines.len(), 2);
    let e: hive_bus::Event = serde_json::from_str(&lines[1]).unwrap();
    assert_eq!(e.subject, "TASK-002");
    assert_eq!(e.action, "task.created");
}

#[test]
fn compute_auto_approve_held_without_login_source() {
    let _serial = crate::test_helpers::serial();
    let s = new_store();
    for (k, v) in [
        ("compute.auto_approve", "1"),
        ("compute.max_vms", "2"),
        ("compute.max_hours_per_day", "8"),
    ] {
        s.set_setting("human", k, v).unwrap();
    }
    *LOGIN_SOURCE_CHECK.write().unwrap() = Some(|_| false);
    let r = request_compute(&s, "demo", "demo-lead", "", 1, "no login anywhere").unwrap();
    assert_eq!(r.status, "pending");
    assert!(!r.proposal_post.is_empty());
    let body: String = s
        .conn()
        .unwrap()
        .query_row(
            "SELECT body FROM posts WHERE id = ?",
            [&r.proposal_post],
            |r| r.get(0),
        )
        .unwrap();
    assert!(body.contains(NO_LOGIN_SOURCE));
    assert!(body.contains("hive executor token --with-token"));
    assert!(!get_caps(&s).unwrap().login_source);
    *LOGIN_SOURCE_CHECK.write().unwrap() = Some(|_| true);
    let r2 = request_compute(&s, "demo", "demo-lead", "", 1, "with a source").unwrap();
    assert_eq!(r2.status, "approved");
    *LOGIN_SOURCE_CHECK.write().unwrap() = None;
}

fn sched_input(every: &str) -> schedules::ScheduleInput {
    schedules::ScheduleInput {
        project: "demo".into(),
        title: "Audit the dependencies".into(),
        kind: "task".into(),
        brief: "Run the audit; fix or file what it names.".into(),
        tier: 1,
        every: every.into(),
        author: "demo-lead".into(),
        ..Default::default()
    }
}

#[test]
fn schedule_cadence_parsing_and_arithmetic() {
    for (text, minutes) in [
        ("30m", 30),
        ("6h", 360),
        ("1d", 1440),
        ("2w", 20160),
        ("hourly", 60),
        ("daily", 1440),
        ("weekly", 10080),
        ("90", 90),
        (" 2 hours ", 120),
    ] {
        assert_eq!(schedules::parse_every(text).unwrap(), minutes, "{text}");
    }
    for text in ["", "0m", "soon", "3x", "-5m"] {
        assert!(schedules::parse_every(text).is_err(), "{text:?} parsed");
    }
    assert_eq!(schedules::format_every(20160), "2w");
    assert_eq!(schedules::format_every(2880), "2d");
    assert_eq!(schedules::format_every(360), "6h");
    assert_eq!(schedules::format_every(90), "90m");

    let now = "2026-09-06T21:00:00Z";
    assert_eq!(
        schedules::first_due(now, 360, None).unwrap(),
        "2026-09-07T03:00:00Z"
    );
    let nine = chrono::NaiveTime::from_hms_opt(9, 0, 0);
    assert_eq!(
        schedules::first_due(now, 1440, nine).unwrap(),
        "2026-09-07T09:00:00Z",
        "the next 09:00 is tomorrow"
    );
    let late = chrono::NaiveTime::from_hms_opt(23, 30, 0);
    assert_eq!(
        schedules::first_due(now, 1440, late).unwrap(),
        "2026-09-06T23:30:00Z",
        "23:30 is still ahead today"
    );
    assert_eq!(
        schedules::advance("2026-09-07T03:00:00Z", 360, "2026-09-07T03:04:00Z").unwrap(),
        "2026-09-07T09:00:00Z"
    );
    assert_eq!(
        schedules::advance("2026-09-07T03:00:00Z", 360, "2026-09-08T10:00:00Z").unwrap(),
        "2026-09-08T15:00:00Z",
        "a day of missed ticks collapses to the next one after now"
    );
}

fn hm(h: u32, m: u32) -> Option<chrono::NaiveTime> {
    chrono::NaiveTime::from_hms_opt(h, m, 0)
}

#[test]
fn advance_at_brings_a_daily_schedule_run_by_hand_back_to_its_at_time() {
    // `hive schedule run` at 14:18 made the 05:00 schedule due then; the
    // run fires a few seconds later and the next one is tomorrow's 05:00,
    // not 14:18 for ever.
    assert_eq!(
        schedules::advance_at(
            "2026-11-01T14:18:00Z",
            1440,
            hm(5, 0),
            "2026-11-01T14:18:30Z"
        )
        .unwrap(),
        "2026-11-02T05:00:00Z"
    );
    // Run by hand before the day's 05:00: that 05:00 still runs.
    assert_eq!(
        schedules::advance_at(
            "2026-11-01T03:10:00Z",
            1440,
            hm(5, 0),
            "2026-11-01T03:10:05Z"
        )
        .unwrap(),
        "2026-11-01T05:00:00Z"
    );
    // On time, and a tick a few minutes late: the next day's 05:00.
    for now in ["2026-11-02T05:00:00Z", "2026-11-02T05:07:00Z"] {
        assert_eq!(
            schedules::advance_at("2026-11-02T05:00:00Z", 1440, hm(5, 0), now).unwrap(),
            "2026-11-03T05:00:00Z",
            "{now}"
        );
    }
}

#[test]
fn advance_at_puts_a_weekly_schedule_run_by_hand_on_the_first_at_time_a_full_week_after_the_run() {
    // A manual run replaces next_at, so the weekday the schedule was set on
    // is not kept anywhere: the next run is the first 05:30 at least one
    // cadence after the manual one. Sunday 2026-11-01 14:18 -> a week on is
    // Sunday 14:18, the first 05:30 from there is Monday the 9th.
    assert_eq!(
        schedules::advance_at(
            "2026-11-01T14:18:00Z",
            10080,
            hm(5, 30),
            "2026-11-01T14:18:30Z"
        )
        .unwrap(),
        "2026-11-09T05:30:00Z"
    );
    // Run by hand at 03:00: a week on is 03:00, its day's 05:30 follows.
    assert_eq!(
        schedules::advance_at(
            "2026-11-01T03:00:00Z",
            10080,
            hm(5, 30),
            "2026-11-01T03:00:10Z"
        )
        .unwrap(),
        "2026-11-08T05:30:00Z"
    );
    // On time it keeps its weekday: Monday 05:30 -> the next Monday 05:30.
    assert_eq!(
        schedules::advance_at(
            "2026-11-02T05:30:00Z",
            10080,
            hm(5, 30),
            "2026-11-02T05:30:20Z"
        )
        .unwrap(),
        "2026-11-09T05:30:00Z"
    );
    // A daemon down for ten days: one run, still on Monday's 05:30.
    assert_eq!(
        schedules::advance_at(
            "2026-11-02T05:30:00Z",
            10080,
            hm(5, 30),
            "2026-11-12T10:00:00Z"
        )
        .unwrap(),
        "2026-11-16T05:30:00Z"
    );
}

#[test]
fn advance_at_without_an_at_time_is_plain_advance() {
    for (next_at, every, now) in [
        ("2026-09-07T03:00:00Z", 360, "2026-09-07T03:04:00Z"),
        ("2026-09-07T03:00:00Z", 360, "2026-09-08T10:00:00Z"),
        ("2026-11-01T14:18:00Z", 1440, "2026-11-01T14:18:30Z"),
        ("2026-11-01T14:18:00Z", 10080, "2026-11-05T09:00:00Z"),
    ] {
        assert_eq!(
            schedules::advance_at(next_at, every, None, now).unwrap(),
            schedules::advance(next_at, every, now).unwrap(),
            "{next_at} every {every} at {now}"
        );
    }
    // A cadence that is not whole days has no time of day to keep (add and
    // the manifest refuse the pair; a stored one is ignored).
    assert_eq!(
        schedules::advance_at(
            "2026-09-07T03:00:00Z",
            360,
            hm(5, 0),
            "2026-09-07T03:04:00Z"
        )
        .unwrap(),
        "2026-09-07T09:00:00Z"
    );
}

#[test]
fn advance_at_collapses_missed_days_into_one_run_at_the_at_time() {
    // Due Monday 05:00, the daemon is back on Thursday at 10:00: one run
    // now, the next at Friday's 05:00.
    assert_eq!(
        schedules::advance_at(
            "2026-11-02T05:00:00Z",
            1440,
            hm(5, 0),
            "2026-11-05T10:00:00Z"
        )
        .unwrap(),
        "2026-11-06T05:00:00Z"
    );
    // Every two days, due on the 2nd, back on the 5th: the 6th keeps the
    // two-day step from the 2nd.
    assert_eq!(
        schedules::advance_at(
            "2026-11-02T05:00:00Z",
            2880,
            hm(5, 0),
            "2026-11-05T10:00:00Z"
        )
        .unwrap(),
        "2026-11-06T05:00:00Z"
    );
}

#[test]
fn a_daily_at_schedule_keeps_its_at_time_after_a_manual_run_and_missed_days() {
    let s = new_store();
    let sc = schedules::add(
        &s,
        schedules::ScheduleInput {
            at: "05:00".into(),
            ..sched_input("1d")
        },
    )
    .unwrap();
    assert_eq!(sc.next_at, "2026-09-07T05:00:00Z");
    let ran = schedules::run_now(&s, &sc.id, "demo-lead").unwrap();
    assert_eq!(ran.next_at, "2026-09-06T21:00:00Z");
    let demo = vec!["demo".to_string()];
    let fired = schedules::fire_due(&s, "2026-09-06T21:00:30Z", &demo, "daemon").unwrap();
    assert_eq!(fired.len(), 1);
    assert!(fired[0].queued);
    assert_eq!(
        fired[0].schedule.next_at, "2026-09-07T05:00:00Z",
        "the manual run did not move the 05:00 run"
    );
    s.conn()
        .unwrap()
        .execute(
            "UPDATE jobs SET status = 'done', finished_at = ? WHERE id = ?",
            params!["2026-09-06T22:00:00Z", fired[0].job],
        )
        .unwrap();

    // The daemon was down from the 7th to the 10th: one job, then 05:00.
    let fired = schedules::fire_due(&s, "2026-09-10T10:00:00Z", &demo, "daemon").unwrap();
    assert_eq!(fired.len(), 1, "missed days queue one run");
    assert!(fired[0].queued);
    assert_eq!(fired[0].schedule.runs, 2);
    assert_eq!(fired[0].schedule.next_at, "2026-09-11T05:00:00Z");
    assert!(
        schedules::fire_due(&s, "2026-09-10T10:00:30Z", &demo, "daemon")
            .unwrap()
            .is_empty(),
        "fired twice for the missed days"
    );
}

#[test]
fn schedule_add_validates_and_lists() {
    let s = new_store();
    let sc = schedules::add(&s, sched_input("6h")).unwrap();
    assert_eq!(sc.id, "SCHED-001");
    assert_eq!(sc.status, "active");
    assert_eq!(sc.every(), "6h");
    assert_eq!(sc.next_at, "2026-09-07T03:00:00Z");
    assert_eq!(sc.source(), "schedule:SCHED-001");
    assert_eq!(events(&s, "schedule.added").len(), 1);

    let daily = schedules::add(
        &s,
        schedules::ScheduleInput {
            at: "9:00".into(),
            times: 3,
            ..sched_input("daily")
        },
    )
    .unwrap();
    assert_eq!(daily.id, "SCHED-002");
    assert_eq!(
        daily.at_time, "09:00",
        "the time of day is stored normalised"
    );
    assert_eq!(daily.next_at, "2026-09-07T09:00:00Z");
    assert_eq!(daily.max_runs, 3);

    let refused = |input: schedules::ScheduleInput, needle: &str| {
        let err = schedules::add(&s, input).expect_err(needle).to_string();
        assert!(err.contains(needle), "wanted {needle:?} in {err}");
    };
    refused(sched_input("10m"), "shorter than the 30m floor");
    refused(sched_input("soon"), "Not a cadence");
    refused(
        schedules::ScheduleInput {
            at: "09:00".into(),
            ..sched_input("6h")
        },
        "whole days",
    );
    refused(
        schedules::ScheduleInput {
            at: "noon".into(),
            ..sched_input("1d")
        },
        "Not a time of day",
    );
    refused(
        schedules::ScheduleInput {
            kind: "experiment".into(),
            ..sched_input("1d")
        },
        "cannot queue",
    );
    refused(
        schedules::ScheduleInput {
            brief: "  ".into(),
            ..sched_input("1d")
        },
        "needs a brief",
    );
    refused(
        schedules::ScheduleInput {
            title: String::new(),
            ..sched_input("1d")
        },
        "needs a title",
    );
    refused(
        schedules::ScheduleInput {
            tier: 2,
            ..sched_input("1d")
        },
        "Tier 0 and Tier 1",
    );
    refused(
        schedules::ScheduleInput {
            author: String::new(),
            ..sched_input("1d")
        },
        "author is needed",
    );
    refused(
        schedules::ScheduleInput {
            project: "nope".into(),
            ..sched_input("1d")
        },
        "nope",
    );

    s.set_setting("human", "schedule.max_per_project", "2")
        .unwrap();
    refused(sched_input("1d"), "already holds 2 schedules");

    let all = schedules::list(&s, "", "").unwrap();
    assert_eq!(
        all.iter().map(|x| x.id.as_str()).collect::<Vec<_>>(),
        ["SCHED-001", "SCHED-002"],
        "active first, then by next time"
    );
    assert_eq!(schedules::list(&s, "demo", "paused").unwrap().len(), 0);
    assert_eq!(schedules::list(&s, "other", "").unwrap().len(), 0);
    assert!(schedules::get(&s, "SCHED-009").is_err());
}

/// `--run-as`: the agent is checked when the schedule is set, by shape
/// alone without the harness, by the installed check with it, and every
/// job the schedule queues carries it.
#[test]
fn schedule_run_as_is_checked_when_set_and_carried_to_its_jobs() {
    fn only_the_auditor(
        _s: &hive_store::Store,
        project: &str,
        checkout: &str,
        name: &str,
    ) -> Result<(), String> {
        assert_eq!(project, "demo");
        assert!(checkout.ends_with("demo"), "the project's path: {checkout}");
        if name == "auditor" {
            Ok(())
        } else {
            Err(format!("there is no custom agent {name:?}"))
        }
    }
    let s = new_store();
    let refused = |input: schedules::ScheduleInput, needle: &str| {
        let err = schedules::add(&s, input).expect_err(needle).to_string();
        assert!(err.contains(needle), "wanted {needle:?} in {err}");
    };
    refused(
        schedules::ScheduleInput {
            agent: "Not An Agent".into(),
            ..sched_input("1d")
        },
        "is not an agent name",
    );

    *hive_board::AGENT_SPEC_CHECK.write().unwrap() = Some(only_the_auditor);
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        refused(
            schedules::ScheduleInput {
                agent: "nobody".into(),
                ..sched_input("1d")
            },
            "No custom agent nobody runs jobs for demo",
        );
        let sc = schedules::add(
            &s,
            schedules::ScheduleInput {
                agent: " auditor ".into(),
                ..sched_input("1h")
            },
        )
        .unwrap();
        assert_eq!(sc.agent, "auditor", "stored trimmed");
        assert_eq!(schedules::get(&s, &sc.id).unwrap().agent, "auditor");
        let fired =
            schedules::fire_due(&s, "2026-09-06T22:00:00Z", &["demo".to_string()], "daemon")
                .unwrap();
        assert_eq!(fired.len(), 1);
        let job = hive_board::job_by_id(&s, &fired[0].job).unwrap().unwrap();
        assert_eq!(job.agent, "auditor");
        assert_eq!(job.source, "schedule:SCHED-001");
    }));
    *hive_board::AGENT_SPEC_CHECK.write().unwrap() = None;
    outcome.unwrap();
}

#[test]
fn schedule_fires_once_per_open_job_and_ends_after_its_runs() {
    let s = new_store();
    let sc = schedules::add(
        &s,
        schedules::ScheduleInput {
            times: 2,
            ..sched_input("1h")
        },
    )
    .unwrap();
    let demo = vec!["demo".to_string()];
    assert!(
        schedules::fire_due(&s, "2026-09-06T21:30:00Z", &demo, "daemon")
            .unwrap()
            .is_empty(),
        "fired early"
    );
    assert!(
        schedules::fire_due(&s, "2026-09-06T22:00:00Z", &["other".to_string()], "daemon")
            .unwrap()
            .is_empty(),
        "fired for a project the daemon does not tend"
    );

    let fired = schedules::fire_due(&s, "2026-09-06T22:00:00Z", &demo, "daemon").unwrap();
    assert_eq!(fired.len(), 1);
    assert!(fired[0].queued && !fired[0].ended);
    assert_eq!(fired[0].schedule.runs, 1);
    assert_eq!(fired[0].schedule.next_at, "2026-09-06T23:00:00Z");
    assert_eq!(fired[0].schedule.last_at, "2026-09-06T22:00:00Z");
    assert_eq!(fired[0].schedule.last_job, fired[0].job);
    let job = hive_board::job_by_id(&s, &fired[0].job).unwrap().unwrap();
    assert_eq!(job.source, "schedule:SCHED-001");
    assert_eq!(job.created_by, "demo-lead");
    assert_eq!(job.kind, "task");
    assert_eq!(job.title, "Audit the dependencies");
    assert!(
        job.brief
            .contains("run 1 of schedule SCHED-001 (every 1h), set by demo-lead")
            && job.brief.contains("It ends after 2 runs."),
        "brief = {}",
        job.brief
    );
    assert_eq!(schedules::jobs(&s, &sc.id).unwrap().len(), 1);

    // A timed pause outlasts the next tick: skipped, moved on, runs unchanged.
    s.conn()
        .unwrap()
        .execute(
            "UPDATE jobs SET status = 'waiting', wait_until = '2026-09-06T23:15:00Z' WHERE id = ?",
            [&job.id],
        )
        .unwrap();
    let fired = schedules::fire_due(&s, "2026-09-06T23:00:00Z", &demo, "daemon").unwrap();
    assert_eq!(fired.len(), 1);
    assert!(!fired[0].queued);
    assert_eq!(fired[0].job, job.id);
    assert_eq!(fired[0].schedule.runs, 1);
    assert_eq!(fired[0].schedule.next_at, "2026-09-07T00:00:00Z");
    assert_eq!(fired[0].schedule.last_at, "2026-09-06T22:00:00Z");
    assert_eq!(events(&s, "schedule.skipped").len(), 1);
    assert_eq!(schedules::jobs(&s, &sc.id).unwrap().len(), 1);

    s.conn()
        .unwrap()
        .execute(
            "UPDATE jobs SET status = 'done', wait_until = '', finished_at = ? WHERE id = ?",
            params!["2026-09-06T23:30:00Z", job.id],
        )
        .unwrap();
    let fired = schedules::fire_due(&s, "2026-09-07T00:00:00Z", &demo, "daemon").unwrap();
    assert_eq!(fired.len(), 1);
    assert!(fired[0].queued && fired[0].ended);
    assert_eq!(fired[0].schedule.status, "ended");
    assert_eq!(fired[0].schedule.runs, 2);
    assert_eq!(fired[0].schedule.note, "ended after 2 runs");
    assert_eq!(events(&s, "schedule.fired").len(), 2);
    assert_eq!(events(&s, "schedule.ended").len(), 1);
    assert_eq!(schedules::jobs(&s, &sc.id).unwrap().len(), 2);
    assert!(
        schedules::fire_due(&s, "2026-09-07T05:00:00Z", &demo, "daemon")
            .unwrap()
            .is_empty(),
        "an ended schedule fired"
    );
    let err = schedules::resume(&s, &sc.id, "demo-lead")
        .expect_err("resumed an ended schedule")
        .to_string();
    assert!(err.contains("has ended"), "{err}");
}

#[test]
fn schedule_owner_controls_pause_resume_end_and_run() {
    let s = new_store();
    let sc = schedules::add(&s, sched_input("1d")).unwrap();
    let err = schedules::pause(&s, &sc.id, "", "someone-else")
        .expect_err("another agent paused it")
        .to_string();
    assert!(err.contains("belongs to demo-lead"), "{err}");
    let err = schedules::end(&s, &sc.id, "", "")
        .expect_err("anonymous end")
        .to_string();
    assert!(err.contains("author is needed"), "{err}");

    let paused = schedules::pause(&s, &sc.id, "holiday", hive_store::HUMAN_AGENT).unwrap();
    assert_eq!(paused.status, "paused");
    assert_eq!(paused.note, "holiday");
    let demo = vec!["demo".to_string()];
    assert!(
        schedules::fire_due(&s, "2026-09-09T00:00:00Z", &demo, "daemon")
            .unwrap()
            .is_empty(),
        "a paused schedule fired"
    );
    let err = schedules::run_now(&s, &sc.id, "demo-lead")
        .expect_err("ran a paused schedule")
        .to_string();
    assert!(err.contains("is paused"), "{err}");

    let resumed = schedules::resume(&s, &sc.id, "demo-lead").unwrap();
    assert_eq!(resumed.status, "active");
    assert_eq!(resumed.note, "");
    let fired = schedules::fire_due(&s, "2026-09-09T00:00:00Z", &demo, "daemon").unwrap();
    assert_eq!(fired.len(), 1, "the missed time fires once after resume");
    assert_eq!(fired[0].schedule.next_at, "2026-09-09T21:00:00Z");

    let ran = schedules::run_now(&s, &sc.id, "demo-lead").unwrap();
    assert_eq!(ran.next_at, s.now(), "run makes it due now");
    assert_eq!(events(&s, "schedule.run").len(), 1);

    let ended = schedules::end(&s, &sc.id, "done with it", "demo-lead").unwrap();
    assert_eq!(ended.status, "ended");
    assert_eq!(ended.note, "done with it");
    assert_eq!(events(&s, "schedule.ended").len(), 1);
    assert!(
        s.conn()
            .unwrap()
            .execute("DELETE FROM schedules WHERE id = ?", params![sc.id])
            .is_err(),
        "schedules are never deleted"
    );
}

#[test]
fn schedule_repeated_pause_or_resume_is_a_no_op() {
    let s = new_store();
    let sched = schedules::add(&s, sched_input("1d")).unwrap();
    schedules::pause(&s, &sched.id, "first reason", "demo-lead").unwrap();
    let again = schedules::pause(&s, &sched.id, "second reason", "demo-lead").unwrap();
    assert_eq!(again.status, "paused");
    assert_eq!(
        again.note, "first reason",
        "a repeated pause keeps the original note"
    );
    assert_eq!(events(&s, "schedule.paused").len(), 1);
    schedules::resume(&s, &sched.id, "demo-lead").unwrap();
    schedules::resume(&s, &sched.id, "demo-lead").unwrap();
    assert_eq!(events(&s, "schedule.resumed").len(), 1);
}

#[test]
fn schedule_commands_end_to_end() {
    let s = new_store();
    let (mut c, out) = ctx_for(&s, "demo-lead", "demo", false);
    run_cmd(
        &mut c,
        "schedule",
        &[
            "add",
            "--title",
            "Audit the dependencies",
            "--every",
            "daily",
            "--at",
            "09:00",
            "--brief",
            "Run the audit.",
            "--times",
            "5",
        ],
    )
    .unwrap();
    assert!(
        out.string().contains(
            "SCHED-001 set in demo: Audit the dependencies every 1d, first at 2026-09-07T09:00:00Z"
        ),
        "{}",
        out.string()
    );
    out.clear();
    run_cmd(&mut c, "schedule", &["list"]).unwrap();
    let text = out.string();
    assert!(
        text.contains("SCHED-001") && text.contains("0/5") && text.contains("demo-lead"),
        "{text}"
    );
    out.clear();
    run_cmd(&mut c, "schedule", &["show", "SCHED-001"]).unwrap();
    let text = out.string();
    assert!(
        text.contains("every 1d at 09:00 UTC, 0 of 5 runs")
            && text.contains("Run the audit.")
            && text.contains("JOBS"),
        "{text}"
    );
    out.clear();
    run_cmd(
        &mut c,
        "schedule",
        &["pause", "SCHED-001", "--note", "later"],
    )
    .unwrap();
    assert!(
        out.string().contains("SCHED-001 paused"),
        "{}",
        out.string()
    );
    out.clear();
    run_cmd(&mut c, "schedule", &["resume", "SCHED-001"]).unwrap();
    assert!(
        out.string().contains("SCHED-001 active, next at"),
        "{}",
        out.string()
    );
    out.clear();
    run_cmd(&mut c, "schedule", &["run", "SCHED-001"]).unwrap();
    assert!(
        out.string().contains("SCHED-001 due now"),
        "{}",
        out.string()
    );
    out.clear();
    run_cmd(&mut c, "schedule", &["end", "SCHED-001"]).unwrap();
    assert!(out.string().contains("SCHED-001 ended"), "{}", out.string());
    assert!(
        run_cmd(&mut c, "schedule", &["show"]).is_err(),
        "show without an id"
    );
    assert!(run_cmd(&mut c, "schedule", &["bogus"]).is_err());
    assert!(
        run_cmd(
            &mut c,
            "schedule",
            &["add", "--title", "x", "--every", "5m", "--brief", "b"]
        )
        .is_err(),
        "a 5m cadence passed the floor"
    );

    let (mut c, out) = ctx_for(&s, "demo-lead", "demo", true);
    run_cmd(&mut c, "schedule", &["list", "--status", "ended"]).unwrap();
    let v: serde_json::Value = serde_json::from_str(&out.string()).unwrap();
    assert_eq!(v["schedules"][0]["id"], "SCHED-001");
    assert_eq!(v["schedules"][0]["status"], "ended");
    out.clear();
    run_cmd(&mut c, "schedule", &["show", "SCHED-001"]).unwrap();
    let v: serde_json::Value = serde_json::from_str(&out.string()).unwrap();
    assert_eq!(v["schedule"]["every_minutes"], 1440);
    assert_eq!(v["jobs"].as_array().unwrap().len(), 0);
}

#[test]
fn schedule_list_rejects_unknown_project() {
    let s = new_store();
    let (mut c, out) = ctx_for(&s, "demo-lead", "nope", false);
    let err = run_cmd(&mut c, "schedule", &["list"]).unwrap_err();
    let text = format!("{err}");
    assert!(text.contains("No project \"nope\""), "{text}");
    assert!(!out.string().contains("No schedules"), "{}", out.string());
    out.clear();
    // The default (all projects) listing still works.
    let (mut c, out) = ctx_for(&s, "demo-lead", "", false);
    run_cmd(&mut c, "schedule", &["list"]).unwrap();
    assert!(out.string().contains("No schedules"), "{}", out.string());
}

/// A git repo for project `demo` whose `main` holds `.hive/automations/check.sh` and
/// `.hive/automations/watch.sh`, with the project row pointed at it.
fn script_repo(s: &hive_store::Store) -> String {
    let repo = Path::new(&s.home).join("demo-repo");
    std::fs::create_dir_all(repo.join(".hive/automations")).unwrap();
    std::fs::write(
        repo.join(".hive/automations/check.sh"),
        "#!/bin/sh\nexit 0\n",
    )
    .unwrap();
    std::fs::write(
        repo.join(".hive/automations/watch.sh"),
        "#!/bin/sh\necho hi\n",
    )
    .unwrap();
    let dir = repo.display().to_string();
    let git = |args: &[&str]| {
        let mut full = vec!["-C", dir.as_str()];
        full.extend_from_slice(args);
        hive_testutil::git(&full).unwrap();
    };
    git(&["init", "-q", "-b", "main"]);
    git(&["config", "user.email", "t@example.com"]);
    git(&["config", "user.name", "t"]);
    git(&["add", "."]);
    git(&["commit", "-q", "-m", "scripts"]);
    // One file only in the working tree, never committed: not on main.
    std::fs::write(repo.join(".hive/automations/draft.sh"), "#!/bin/sh\n").unwrap();
    s.conn()
        .unwrap()
        .execute(
            "UPDATE projects SET path = ?, default_branch = 'main' WHERE slug = 'demo'",
            [&dir],
        )
        .unwrap();
    dir
}

fn detail(e: &hive_bus::Event) -> serde_json::Value {
    serde_json::from_str(&e.detail).unwrap()
}

fn script_input(kind: &str, script: &str) -> schedules::ScheduleInput {
    schedules::ScheduleInput {
        project: "demo".into(),
        title: format!("{kind} {script}"),
        kind: kind.into(),
        every: "1d".into(),
        author: "demo-lead".into(),
        script: script.into(),
        ..Default::default()
    }
}

#[test]
fn schedule_script_path_validation() {
    for (path, want) in [
        (".hive/automations/check.sh", ".hive/automations/check.sh"),
        ("./.hive/automations/check.sh", ".hive/automations/check.sh"),
        ("check.sh", "check.sh"),
        (" scripts/a b.sh ", "scripts/a b.sh"),
    ] {
        assert_eq!(
            schedules::validate_script_path(path).unwrap(),
            want,
            "{path:?}"
        );
    }
    for (path, why) in [
        ("", "needs a script"),
        ("   ", "needs a script"),
        ("/usr/bin/true", "not absolute"),
        ("../other/check.sh", "`..`"),
        ("scripts/../../x.sh", "`..`"),
        ("scripts\\check.sh", "forward slashes"),
        ("./", "names no file"),
    ] {
        let err = schedules::validate_script_path(path).unwrap_err();
        let text = format!("{err}");
        assert!(text.contains(why), "{path:?}: {text}");
    }
}

#[test]
fn schedule_script_kinds_need_a_script_on_the_default_branch() {
    let _serial = crate::test_helpers::serial();
    let s = new_store();
    let repo = script_repo(&s);
    // A job kind takes no script and no job kind.
    let mut input = sched_input("1d");
    input.script = ".hive/automations/check.sh".into();
    let err = format!("{}", schedules::add(&s, input).unwrap_err());
    assert!(err.contains("--script is for a check or a watch"), "{err}");
    let mut input = sched_input("1d");
    input.job_kind = "improve".into();
    let err = format!("{}", schedules::add(&s, input).unwrap_err());
    assert!(
        err.contains("--job-kind is for a check or a watch"),
        "{err}"
    );
    // A script kind needs one.
    let err = format!(
        "{}",
        schedules::add(&s, script_input("check", "")).unwrap_err()
    );
    assert!(err.contains("needs a script"), "{err}");
    let err = format!(
        "{}",
        schedules::add(&s, script_input("watch", "/abs/watch.sh")).unwrap_err()
    );
    assert!(err.contains("not absolute"), "{err}");
    // On the default branch, not merely in the working tree.
    let err = format!(
        "{}",
        schedules::add(&s, script_input("check", ".hive/automations/draft.sh")).unwrap_err()
    );
    assert!(
        err.contains("No file \".hive/automations/draft.sh\" on main of demo"),
        "{err}"
    );
    let err = format!(
        "{}",
        schedules::add(&s, script_input("check", ".hive/automations")).unwrap_err()
    );
    assert!(
        err.contains("No file \".hive/automations\" on main"),
        "{err}"
    );
    // A new script lives under .hive/; one set before the rule stays
    // where it is until the script changes.
    let err = format!(
        "{}",
        schedules::add(&s, script_input("check", "scripts/check.sh")).unwrap_err()
    );
    assert!(
        err.contains("The script \"scripts/check.sh\" is outside .hive/"),
        "{err}"
    );
    assert!(err.contains(".hive/automations/<name>.sh"), "{err}");
    // The folder's name from before the rename is the project's folder
    // too: the place rule lets the script through, and what stops it is
    // only that this repository has no such file.
    let err = format!(
        "{}",
        schedules::add(&s, script_input("check", ".pulse/automations/check.sh")).unwrap_err()
    );
    assert!(
        err.contains("No file \".pulse/automations/check.sh\" on main of demo"),
        "{err}"
    );
    // The job kind of a script is task or improve.
    let mut input = script_input("check", ".hive/automations/check.sh");
    input.job_kind = "clean".into();
    let err = format!("{}", schedules::add(&s, input).unwrap_err());
    assert!(err.contains("A check cannot queue \"clean\" jobs"), "{err}");
    // Brief optional; job_kind defaults to task.
    let (sc, warning) =
        schedules::add_checked(&s, script_input("check", "./.hive/automations/check.sh")).unwrap();
    assert_eq!(warning, "");
    assert_eq!(
        (
            sc.kind.as_str(),
            sc.script.as_str(),
            sc.job_kind.as_str(),
            sc.state.as_str(),
            sc.last_rc,
            sc.fails
        ),
        ("check", ".hive/automations/check.sh", "task", "", None, 0)
    );
    assert!(sc.is_script());
    let mut input = script_input("watch", ".hive/automations/watch.sh");
    input.job_kind = "improve".into();
    input.brief = "Triage the issues it lists.".into();
    let sc = schedules::add(&s, input).unwrap();
    assert_eq!(
        (sc.kind.as_str(), sc.job_kind.as_str()),
        ("watch", "improve")
    );
    let added = events(&s, "schedule.added");
    assert_eq!(added.len(), 2);
    assert_eq!(detail(&added[1])["script"], ".hive/automations/watch.sh");
    assert_eq!(detail(&added[1])["job_kind"], "improve");
    // The job kinds record their own kind as the job kind.
    let sc = schedules::add(&s, sched_input("1d")).unwrap();
    assert_eq!((sc.kind.as_str(), sc.job_kind.as_str()), ("task", "task"));
    // A repo out of reach: accepted with a warning.
    s.conn()
        .unwrap()
        .execute(
            "UPDATE projects SET path = ? WHERE slug = 'demo'",
            [format!("{repo}-gone")],
        )
        .unwrap();
    let (sc, warning) =
        schedules::add_checked(&s, script_input("check", ".hive/automations/nowhere.sh")).unwrap();
    assert_eq!(sc.script, ".hive/automations/nowhere.sh");
    assert!(
        warning.contains("could not look for .hive/automations/nowhere.sh on main"),
        "{warning}"
    );
    // The commons has no repo to run a script in.
    let mut input = script_input("check", ".hive/automations/check.sh");
    input.project = hive_store::COMMONS_SLUG.into();
    let err = format!("{}", schedules::add(&s, input).unwrap_err());
    assert!(err.contains("needs a repo"), "{err}");
}

#[test]
fn schedule_scripts_are_not_fired_as_jobs() {
    let _serial = crate::test_helpers::serial();
    let s = new_store();
    script_repo(&s);
    let check = schedules::add(&s, script_input("check", ".hive/automations/check.sh")).unwrap();
    let job = schedules::add(&s, sched_input("1d")).unwrap();
    let later = "2026-09-08T10:00:00Z";
    let fired = schedules::fire_due(&s, later, &[], "daemon").unwrap();
    assert_eq!(fired.len(), 1);
    assert_eq!(fired[0].schedule.id, job.id);
    let due = schedules::due_scripts(&s, later, &[]).unwrap();
    assert_eq!(due.len(), 1);
    assert_eq!(due[0].id, check.id);
    assert!(
        schedules::due_scripts(&s, later, &["other".to_string()])
            .unwrap()
            .is_empty()
    );
    assert!(
        schedules::due_scripts(&s, "2026-09-07T10:00:00Z", &[])
            .unwrap()
            .is_empty(),
        "not due yet"
    );
    // The longest overdue first.
    let watch = schedules::add(&s, script_input("watch", ".hive/automations/watch.sh")).unwrap();
    s.conn()
        .unwrap()
        .execute(
            "UPDATE schedules SET next_at = '2026-09-01T00:00:00Z' WHERE id = ?",
            [&watch.id],
        )
        .unwrap();
    let due = schedules::due_scripts(&s, later, &[]).unwrap();
    assert_eq!(
        due.iter().map(|d| d.id.as_str()).collect::<Vec<_>>(),
        [watch.id.as_str(), check.id.as_str()]
    );
}

#[test]
fn schedule_verdicts_and_briefs() {
    let sched = schedules::Schedule {
        id: "SCHED-007".into(),
        project: "demo".into(),
        title: "Store tests".into(),
        kind: "check".into(),
        brief: "Keep the store green.".into(),
        script: ".hive/automations/check.sh".into(),
        every_minutes: 1440,
        created_by: "demo-lead".into(),
        ..Default::default()
    };
    let v = schedules::verdict(&sched, 0, "");
    assert_eq!(
        (v.state.as_str(), v.fails, v.transition, v.job_why.as_str()),
        ("green", 0, false, ""),
        "a first green run is not a transition"
    );
    let v = schedules::verdict(&sched, 1, "");
    assert_eq!(
        (v.state.as_str(), v.fails, v.transition, v.job_why.as_str()),
        ("red", 1, true, "red")
    );
    let red = schedules::Schedule {
        state: "red".into(),
        fails: 1,
        ..sched.clone()
    };
    let v = schedules::verdict(&red, 2, "");
    assert_eq!(
        (v.state.as_str(), v.fails, v.transition, v.job_why.as_str()),
        ("red", 2, false, "red"),
        "every red run wants the job; the dedupe keeps one"
    );
    let v = schedules::verdict(&red, 0, "");
    assert_eq!(
        (v.state.as_str(), v.fails, v.transition, v.job_why.as_str()),
        ("green", 0, true, "")
    );
    let watch = schedules::Schedule {
        kind: "watch".into(),
        script: ".hive/automations/watch.sh".into(),
        brief: String::new(),
        ..sched.clone()
    };
    let v = schedules::verdict(&watch, 0, "  \n");
    assert_eq!((v.state.as_str(), v.job_why.as_str()), ("ok", ""));
    let v = schedules::verdict(&watch, 0, "issue #12 opened\n");
    assert_eq!((v.state.as_str(), v.job_why.as_str()), ("ok", "trigger"));
    let v = schedules::verdict(&watch, 2, "");
    assert_eq!(
        (v.state.as_str(), v.fails, v.transition, v.job_why.as_str()),
        ("broken", 1, true, "")
    );
    let failing = schedules::Schedule {
        state: "broken".into(),
        fails: 2,
        ..watch.clone()
    };
    let v = schedules::verdict(&failing, 2, "");
    assert_eq!(
        (v.state.as_str(), v.fails, v.transition, v.job_why.as_str()),
        ("broken", 3, false, "fix")
    );
    let v = schedules::verdict(&failing, 0, "");
    assert_eq!(
        (v.state.as_str(), v.fails, v.transition, v.job_why.as_str()),
        ("ok", 0, true, "")
    );

    let tree = schedules::Tree {
        branch: "main".into(),
        sha: "0123456789abcdef0123".into(),
    };
    let brief = schedules::check_job_brief(
        &sched,
        3,
        1,
        "2026-09-07T09:00:00Z",
        &tree,
        "test store::x ... FAILED\n",
    );
    assert!(brief.starts_with("Keep the store green.\n\nThe check `.hive/automations/check.sh` failed (exit 1) at 2026-09-07T09:00:00Z on main@0123456789ab. Output tail:\n\n    test store::x ... FAILED\n\nMake it pass on the default branch. If the check itself is wrong, fix the script, or end the schedule with `hive schedule end SCHED-007 --note WHY` and say why."), "{brief}");
    assert!(
        brief.contains("run 3 of schedule SCHED-007 (a check of `.hive/automations/check.sh`, every 1d), set by demo-lead")
            && brief.contains("hive schedule log SCHED-007"),
        "{brief}"
    );
    let brief = schedules::check_job_brief(&sched, 1, -1, "t", &tree, "");
    assert!(
        brief.contains("failed (timed out and was killed) at t")
            && brief.contains("    (no output)"),
        "{brief}"
    );
    let brief = schedules::watch_job_brief(
        &watch,
        1,
        "2026-09-07T09:00:00Z",
        "#12 Crash on start\n#13 Typo\n",
    );
    assert!(
        brief.starts_with("The watcher `.hive/automations/watch.sh` reported at 2026-09-07T09:00:00Z:\n\n    #12 Crash on start\n    #13 Typo\n\nHandle what it reports; when done, the next run of the watcher will see your changes."),
        "{brief}"
    );
    let brief = schedules::watch_fix_brief(&watch, 4, 2, 3, "t", &tree, "gh: not found");
    assert!(
        brief.contains("The watcher `.hive/automations/watch.sh` itself is broken: it failed (exit 2) 3 runs in a row, last at t on main@0123456789ab.")
            && brief.contains("    gh: not found")
            && brief.contains("hive schedule end SCHED-007 --note WHY"),
        "{brief}"
    );
    assert_eq!(
        schedules::script_job_title(&sched, "red"),
        "Make check `.hive/automations/check.sh` pass: Store tests"
    );
    assert_eq!(
        schedules::script_job_title(&watch, "fix"),
        "Fix watcher `.hive/automations/watch.sh`: Store tests"
    );
    assert_eq!(
        schedules::script_job_title(&watch, "trigger"),
        "Store tests"
    );
}

#[test]
fn schedule_script_runs_are_recorded() {
    let _serial = crate::test_helpers::serial();
    let s = new_store();
    script_repo(&s);
    let mut input = script_input("check", ".hive/automations/check.sh");
    input.times = 2;
    let sc = schedules::add(&s, input).unwrap();
    let t1 = "2026-09-08T10:00:00Z";
    let run = schedules::ScriptRun {
        rc: Some(1),
        seconds: 3.21,
        output: "boom\n".into(),
        verdict: schedules::verdict(&sc, 1, ""),
        job: "job-1".into(),
        queued: true,
        post: "POST-1".into(),
        ..Default::default()
    };
    let rec = schedules::record_script_run(&s, &sc, t1, "daemon", &run).unwrap();
    assert_eq!(rec.previous, "");
    assert!(!rec.ended);
    let got = &rec.schedule;
    assert_eq!(
        (
            got.state.as_str(),
            got.state_since.as_str(),
            got.last_rc,
            got.last_output.as_str(),
            got.fails,
            got.runs,
            got.last_at.as_str(),
            got.last_job.as_str()
        ),
        ("red", t1, Some(1), "boom\n", 1, 1, t1, "job-1")
    );
    assert_eq!(
        got.next_at, "2026-09-08T21:00:00Z",
        "one cadence on from its due time"
    );
    let ran = events(&s, "schedule.ran");
    assert_eq!(ran.len(), 1);
    let d = detail(&ran[0]);
    assert_eq!(d["rc"], 1);
    assert_eq!(d["seconds"], 3.2);
    assert_eq!(d["state"], "red");
    assert_eq!(d["job"], "job-1");
    let red = events(&s, "schedule.red");
    assert_eq!(red.len(), 1);
    assert_eq!(detail(&red[0])["post"], "POST-1");
    assert_eq!(events(&s, "schedule.fired").len(), 1);
    assert_eq!(events(&s, "schedule.green").len(), 0);
    // A second red run: no transition; the dedupe found the job open.
    let t2 = "2026-09-09T10:00:00Z";
    let run = schedules::ScriptRun {
        rc: Some(1),
        seconds: 1.0,
        output: "boom again\n".into(),
        verdict: schedules::verdict(got, 1, ""),
        job: "job-1".into(),
        queued: false,
        ..Default::default()
    };
    let rec = schedules::record_script_run(&s, got, t2, "daemon", &run).unwrap();
    assert_eq!(rec.previous, "red");
    assert!(rec.ended, "--times 2 counts script runs");
    let got = &rec.schedule;
    assert_eq!(
        (
            got.state.as_str(),
            got.state_since.as_str(),
            got.fails,
            got.runs,
            got.status.as_str(),
            got.note.as_str()
        ),
        ("red", t1, 2, 2, "ended", "ended after 2 runs")
    );
    assert_eq!(events(&s, "schedule.red").len(), 1);
    assert_eq!(events(&s, "schedule.skipped").len(), 1);
    assert_eq!(events(&s, "schedule.ended").len(), 1);
    // A run that could not start: counted, nothing else changes.
    let other = schedules::add(&s, script_input("watch", ".hive/automations/watch.sh")).unwrap();
    let run = schedules::ScriptRun {
        rc: None,
        output: "no worktree: git failed".into(),
        ..Default::default()
    };
    let rec = schedules::record_script_run(&s, &other, t2, "daemon", &run).unwrap();
    assert_eq!(
        (
            rec.schedule.state.as_str(),
            rec.schedule.last_rc,
            rec.schedule.runs,
            rec.schedule.last_output.as_str()
        ),
        ("", None, 1, "no worktree: git failed")
    );
    assert_eq!(events(&s, "schedule.ran").len(), 3);
    // The output tail is capped.
    let long = "x".repeat(schedules::OUTPUT_TAIL + 100);
    let run = schedules::ScriptRun {
        rc: Some(0),
        output: format!("{long}END"),
        verdict: schedules::verdict(&rec.schedule, 0, ""),
        ..Default::default()
    };
    let rec = schedules::record_script_run(&s, &rec.schedule, t2, "daemon", &run).unwrap();
    assert_eq!(rec.schedule.last_output.len(), schedules::OUTPUT_TAIL);
    assert!(rec.schedule.last_output.ends_with("END"));
    assert_eq!(rec.schedule.state, "ok");
}

#[test]
fn a_weekly_at_check_run_by_hand_comes_back_to_its_at_time() {
    let _serial = crate::test_helpers::serial();
    let s = new_store();
    script_repo(&s);
    let mut input = script_input("check", ".hive/automations/check.sh");
    input.every = "1w".into();
    input.at = "05:30".into();
    let sc = schedules::add(&s, input).unwrap();
    assert_eq!(sc.next_at, "2026-09-07T05:30:00Z");
    let ran = schedules::run_now(&s, &sc.id, "demo-lead").unwrap();
    assert_eq!(ran.next_at, "2026-09-06T21:00:00Z");
    let run = schedules::ScriptRun {
        rc: Some(0),
        verdict: schedules::verdict(&ran, 0, ""),
        ..Default::default()
    };
    let rec =
        schedules::record_script_run(&s, &ran, "2026-09-06T21:00:40Z", "daemon", &run).unwrap();
    assert_eq!(
        rec.schedule.next_at, "2026-09-14T05:30:00Z",
        "the first 05:30 a full week after the manual run, not 21:00"
    );
}

/// `history` lists what happened to one schedule newest first - each run
/// with its exit code and state, the job it queued or found open with the
/// job's status now, red/green turns, and the changes by hand - and pages
/// by sequence number.
#[test]
fn schedule_history_lists_runs_jobs_and_changes_newest_first() {
    let _serial = crate::test_helpers::serial();
    let s = new_store();
    script_repo(&s);
    let sc = schedules::add(&s, script_input("check", ".hive/automations/check.sh")).unwrap();
    let job_id = "job-check-1".to_string();
    s.conn()
        .unwrap()
        .execute(
            "INSERT INTO jobs (id, project, kind, title, brief, source, status, created_at, created_by, lease_agent) VALUES (?, 'demo', 'task', 'Fix the check', 'fix it', ?, 'leased', ?, 'daemon', 'demo-dev')",
            params![job_id, sc.id, s.now()],
        )
        .unwrap();
    let t1 = "2026-09-08T10:00:00Z";
    let run = schedules::ScriptRun {
        rc: Some(1),
        seconds: 3.21,
        output: "boom\n".into(),
        verdict: schedules::verdict(&sc, 1, ""),
        job: job_id.clone(),
        queued: true,
        post: "POST-1".into(),
        ..Default::default()
    };
    let rec = schedules::record_script_run(&s, &sc, t1, "daemon", &run).unwrap();
    schedules::pause(&s, &sc.id, "looking into it", "demo-lead").unwrap();
    let other = schedules::add(&s, script_input("watch", ".hive/automations/watch.sh")).unwrap();
    schedules::pause(&s, &other.id, "not this one", "demo-lead").unwrap();

    let got = schedules::history(&s, &sc.id, 0, 50).unwrap();
    let whats: Vec<&str> = got.iter().map(|e| e.what.as_str()).collect();
    assert_eq!(
        whats,
        vec!["paused", "fired", "red", "ran", "added"],
        "newest first, this schedule's events alone: {got:#?}"
    );
    assert!(got.windows(2).all(|w| w[0].seq > w[1].seq));
    let paused = &got[0];
    assert_eq!(
        (paused.actor.as_str(), paused.note.as_str()),
        ("demo-lead", "looking into it")
    );
    let fired = &got[1];
    assert_eq!(
        (
            fired.job.as_str(),
            fired.queued,
            fired.run,
            fired.job_status.as_str(),
            fired.job_agent.as_str()
        ),
        (job_id.as_str(), true, 1, "leased", "demo-dev"),
        "the job's status as it is now rides along"
    );
    assert_eq!(fired.why, schedules::verdict(&sc, 1, "").job_why);
    let red = &got[2];
    assert_eq!(
        (red.state.as_str(), red.previous.as_str(), red.note.as_str()),
        ("red", "", "POST-1")
    );
    let ran = &got[3];
    assert_eq!(
        (ran.rc, ran.seconds, ran.state.as_str(), ran.run),
        (Some(1), 3.2, "red", 1)
    );
    assert!(!ran.at.is_empty());
    assert!(!ran.timeout);
    assert_eq!(got[4].what, "added");
    assert_eq!(got[4].origin, "", "a hand-set schedule names no file");
    // One the file brought in says which file.
    let mut from_file = script_input("watch", ".hive/automations/watch.sh");
    from_file.title = "From the file".into();
    from_file.origin = "repo:.hive/automations/w.yaml#w".into();
    from_file.author = "daemon".into();
    let filed = schedules::add(&s, from_file).unwrap();
    let got_filed = schedules::history(&s, &filed.id, 0, 10).unwrap();
    assert_eq!(got_filed.len(), 1);
    assert_eq!(
        (got_filed[0].actor.as_str(), got_filed[0].origin.as_str()),
        ("daemon", "repo:.hive/automations/w.yaml#w")
    );
    assert_eq!(rec.schedule.last_output, "boom\n");
    // Paging: `before` names the oldest seq seen, `limit` caps the page.
    let page = schedules::history(&s, &sc.id, 0, 2).unwrap();
    assert_eq!(page.len(), 2);
    assert_eq!(page[0].what, "paused");
    let rest = schedules::history(&s, &sc.id, page[1].seq, 50).unwrap();
    let whats: Vec<&str> = rest.iter().map(|e| e.what.as_str()).collect();
    assert_eq!(whats, vec!["red", "ran", "added"]);
    // An update by hand lists the fields that changed.
    schedules::resume(&s, &sc.id, "demo-lead").unwrap();
    let mut input = script_input("check", ".hive/automations/check.sh");
    input.every = "2d".into();
    let (_, changed, _) = schedules::update(&s, &sc.id, &input, "demo-lead").unwrap();
    assert_eq!(changed, vec!["every"]);
    let got = schedules::history(&s, &sc.id, 0, 1).unwrap();
    assert_eq!(got[0].what, "updated");
    assert_eq!(got[0].changed, vec!["every"]);
    // Nothing for an unknown id.
    assert!(
        schedules::history(&s, "SCHED-999", 0, 50)
            .unwrap()
            .is_empty()
    );
}

/// A check or watch set before the .hive/ rule keeps running its script
/// from where it is - `script_outside` flags it - and an edit that keeps
/// that script passes; one that names another path outside .hive/ does
/// not.
#[test]
fn schedule_scripts_outside_hive_are_kept_but_flagged() {
    let _serial = crate::test_helpers::serial();
    let s = new_store();
    let repo = script_repo(&s);
    // The rule did not exist when this row was written: put it there directly.
    let sc = schedules::add(&s, script_input("check", ".hive/automations/check.sh")).unwrap();
    assert!(!sc.script_outside());
    std::fs::create_dir_all(Path::new(&repo).join("scripts")).unwrap();
    std::fs::write(
        Path::new(&repo).join("scripts/old.sh"),
        "#!/bin/sh\nexit 0\n",
    )
    .unwrap();
    std::fs::write(
        Path::new(&repo).join("scripts/new.sh"),
        "#!/bin/sh\nexit 0\n",
    )
    .unwrap();
    hive_testutil::git(&["-C", &repo, "add", "."]).unwrap();
    hive_testutil::git(&["-C", &repo, "commit", "-q", "-m", "old scripts"]).unwrap();
    s.conn()
        .unwrap()
        .execute(
            "UPDATE schedules SET script = 'scripts/old.sh' WHERE id = ?",
            [&sc.id],
        )
        .unwrap();
    let sc = schedules::get(&s, &sc.id).unwrap();
    assert!(sc.script_outside());
    assert_eq!(schedules::script_home("site"), ".hive/automations/site.sh");
    // `hive schedule show` says so, and where the script belongs.
    let (mut c, out) = ctx_for(&s, "demo-lead", "demo", false);
    run_cmd(&mut c, "schedule", &["show", &sc.id]).unwrap();
    let text = out.string();
    assert!(
        text.contains(&format!(
            "script outside .hive/: it keeps running from there; the place for it is .hive/automations/{}.sh\n",
            sc.id.to_lowercase()
        )),
        "{text}"
    );
    // An edit that keeps the script passes; the cadence changes.
    let mut input = script_input("check", "scripts/old.sh");
    input.every = "2d".into();
    let (up, changed, _) = schedules::update(&s, &sc.id, &input, "demo-lead").unwrap();
    assert_eq!(changed, vec!["title", "every"]);
    assert!(up.script_outside());
    assert_eq!(
        schedules::check_update(&s, &input, "scripts/old.sh").unwrap(),
        ""
    );
    // Another path outside .hive/ is refused, by hand and by the check.
    let input = script_input("check", "scripts/new.sh");
    let err = schedules::update(&s, &sc.id, &input, "demo-lead")
        .unwrap_err()
        .to_string();
    assert!(err.contains("is outside .hive/"), "{err}");
    let err = schedules::check(&s, &input).unwrap_err().to_string();
    assert!(err.contains("is outside .hive/"), "{err}");
    // Moving it under .hive/ clears the flag.
    let (up, changed, _) = schedules::update(
        &s,
        &sc.id,
        &script_input("check", ".hive/automations/check.sh"),
        "demo-lead",
    )
    .unwrap();
    assert_eq!(changed, vec!["title", "every", "script"]);
    assert!(!up.script_outside());
}

#[test]
fn schedule_script_commands_end_to_end() {
    let _serial = crate::test_helpers::serial();
    let s = new_store();
    script_repo(&s);
    let (mut c, out) = ctx_for(&s, "demo-lead", "demo", false);
    let err = run_cmd(
        &mut c,
        "schedule",
        &[
            "add",
            "--title",
            "Store tests",
            "--every",
            "1d",
            "--kind",
            "check",
        ],
    )
    .unwrap_err();
    assert!(format!("{err}").contains("needs a script"), "{err}");
    let err = run_cmd(
        &mut c,
        "schedule",
        &[
            "add",
            "--title",
            "x",
            "--every",
            "1d",
            "--script",
            ".hive/automations/check.sh",
            "--brief",
            "b",
        ],
    )
    .unwrap_err();
    assert!(
        format!("{err}").contains("--script is for a check or a watch"),
        "{err}"
    );
    run_cmd(
        &mut c,
        "schedule",
        &[
            "add",
            "--title",
            "Store tests",
            "--every",
            "1d",
            "--at",
            "03:00",
            "--kind",
            "check",
            "--script",
            ".hive/automations/check.sh",
            "--job-kind",
            "improve",
        ],
    )
    .unwrap();
    assert!(
        out.string().contains(
            "SCHED-001 set in demo: check `.hive/automations/check.sh` every 1d, first run at 2026-09-07T03:00:00Z"
        ),
        "{}",
        out.string()
    );
    out.clear();
    run_cmd(
        &mut c,
        "schedule",
        &[
            "add",
            "--title",
            "New issues",
            "--every",
            "6h",
            "--kind",
            "watch",
            "--script",
            ".hive/automations/watch.sh",
            "--brief",
            "Triage each issue.",
        ],
    )
    .unwrap();
    out.clear();
    run_cmd(&mut c, "schedule", &["list"]).unwrap();
    let text = out.string();
    assert!(text.contains("KIND") && text.contains("STATE"), "{text}");
    let line = text.lines().find(|l| l.starts_with("SCHED-001")).unwrap();
    assert!(
        line.contains("check") && line.contains("Store tests (.hive/automations/check.sh)"),
        "{line}"
    );
    assert_eq!(
        line.split_whitespace().nth(4),
        Some("-"),
        "no run yet: {line}"
    );
    out.clear();
    run_cmd(&mut c, "schedule", &["show", "SCHED-001"]).unwrap();
    let text = out.string();
    assert!(
        text.contains(
            "check `.hive/automations/check.sh`, queues improve jobs at tier 1, priority 0; set by demo-lead"
        ) && text.contains("state: not run yet")
            && text.contains("JOBS"),
        "{text}"
    );
    out.clear();
    run_cmd(&mut c, "schedule", &["log", "SCHED-001"]).unwrap();
    assert!(
        out.string()
            .contains("SCHED-001 has not run `.hive/automations/check.sh` yet"),
        "{}",
        out.string()
    );
    out.clear();
    run_cmd(&mut c, "schedule", &["run", "SCHED-001"]).unwrap();
    assert!(
        out.string().contains(
            "SCHED-001 due now; the daemon runs `.hive/automations/check.sh` on the next tick"
        ),
        "{}",
        out.string()
    );
    out.clear();
    // After a run.
    let sc = schedules::get(&s, "SCHED-001").unwrap();
    let t = "2026-09-07T03:00:05Z";
    let run = schedules::ScriptRun {
        rc: Some(101),
        seconds: 12.0,
        output: "line 1\nline 2\ntest x FAILED\n".into(),
        verdict: schedules::verdict(&sc, 101, ""),
        job: "job-abc".into(),
        queued: true,
        ..Default::default()
    };
    schedules::record_script_run(&s, &sc, t, "daemon", &run).unwrap();
    run_cmd(&mut c, "schedule", &["list"]).unwrap();
    let line = out
        .string()
        .lines()
        .find(|l| l.starts_with("SCHED-001"))
        .unwrap()
        .to_string();
    assert_eq!(line.split_whitespace().nth(4), Some("red"), "{line}");
    out.clear();
    run_cmd(&mut c, "schedule", &["show", "SCHED-001"]).unwrap();
    let text = out.string();
    assert!(
        text.contains("state: red since 2026-09-07T03:00:05Z; last exit 101, 1 failure in a row")
            && text.contains("last run at 2026-09-07T03:00:05Z (last job job-abc)")
            && text.contains("LAST OUTPUT")
            && text.contains("test x FAILED"),
        "{text}"
    );
    out.clear();
    run_cmd(&mut c, "schedule", &["log", "SCHED-001"]).unwrap();
    let text = out.string();
    assert!(
        text.contains(
            "SCHED-001 `.hive/automations/check.sh` at 2026-09-07T03:00:05Z: red (exit 101)"
        ) && text.contains("line 1\nline 2\ntest x FAILED"),
        "{text}"
    );
    out.clear();
    // A job schedule has no log.
    run_cmd(
        &mut c,
        "schedule",
        &["add", "--title", "Audit", "--every", "1d", "--brief", "b"],
    )
    .unwrap();
    let err = run_cmd(&mut c, "schedule", &["log", "SCHED-003"]).unwrap_err();
    assert!(
        format!("{err}").contains("SCHED-003 is a task schedule, not a check or watch"),
        "{err}"
    );
    out.clear();
    run_cmd(&mut c, "schedule", &["list"]).unwrap();
    let line = out
        .string()
        .lines()
        .find(|l| l.starts_with("SCHED-003"))
        .unwrap()
        .to_string();
    assert!(line.contains(" task ") && line.contains("Audit"), "{line}");

    let (mut c, out) = ctx_for(&s, "demo-lead", "demo", true);
    run_cmd(&mut c, "schedule", &["show", "SCHED-001"]).unwrap();
    let v: serde_json::Value = serde_json::from_str(&out.string()).unwrap();
    assert_eq!(v["schedule"]["kind"], "check");
    assert_eq!(v["schedule"]["script"], ".hive/automations/check.sh");
    assert_eq!(v["schedule"]["job_kind"], "improve");
    assert_eq!(v["schedule"]["state"], "red");
    assert_eq!(v["schedule"]["state_since"], t);
    assert_eq!(v["schedule"]["last_rc"], 101);
    assert_eq!(v["schedule"]["fails"], 1);
    assert_eq!(
        v["schedule"]["last_output"],
        "line 1\nline 2\ntest x FAILED\n"
    );
    out.clear();
    run_cmd(&mut c, "schedule", &["list"]).unwrap();
    let v: serde_json::Value = serde_json::from_str(&out.string()).unwrap();
    let watch = v["schedules"]
        .as_array()
        .unwrap()
        .iter()
        .find(|sc| sc["id"] == "SCHED-002")
        .unwrap();
    assert_eq!(watch["kind"], "watch");
    assert_eq!(watch["script"], ".hive/automations/watch.sh");
    assert_eq!(watch["job_kind"], "task");
    assert!(watch["last_rc"].is_null());
    out.clear();
    run_cmd(&mut c, "schedule", &["log", "SCHED-001"]).unwrap();
    let v: serde_json::Value = serde_json::from_str(&out.string()).unwrap();
    assert_eq!(
        v["schedule"]["last_output"],
        "line 1\nline 2\ntest x FAILED\n"
    );
}

#[test]
fn schedule_add_rejects_a_cadence_the_row_cannot_hold() {
    let s = new_store();
    let err = schedules::add(&s, sched_input("3000000000m")).unwrap_err();
    assert!(err.to_string().contains("cadence"), "{err}");
    assert_eq!(schedules::list(&s, "demo", "").unwrap().len(), 0);
}

fn suggest(s: &hive_store::Store, title: &str, by: &str) -> suggestions::Suggestion {
    suggestions::suggest(s, "demo", title, "Because the README promises it.", 1, by).unwrap()
}

fn job_for(s: &hive_store::Store, g: &suggestions::Suggestion) -> String {
    let id = format!("job-review-{}-{}", g.id, g.reviews + 1);
    s.conn()
        .unwrap()
        .execute(
            "INSERT INTO jobs (id, project, kind, title, brief, source, status, created_at, created_by) VALUES (?, 'demo', 'reflect', 'Review', '', ?, 'queued', ?, 'daemon')",
            params![id, g.source(), s.now()],
        )
        .unwrap();
    id
}

fn job_status(s: &hive_store::Store, id: &str) -> String {
    s.conn()
        .unwrap()
        .query_row("SELECT status FROM jobs WHERE id = ?", [id], |r| r.get(0))
        .unwrap()
}

#[test]
fn suggestions_are_made_reviewed_and_become_tasks() {
    let s = new_store();
    let g = suggest(&s, "Add a smoke test for the installer", "scout");
    assert_eq!(g.id, "SUG-001");
    assert_eq!(g.status, "suggested");
    assert_eq!(g.suggested_by, "scout");
    assert_eq!(events(&s, "suggestion.new").len(), 1);

    // Nobody reviews their own; the daemon's job marks it reviewing.
    let v = suggestions::Verdict {
        verdict: "accept".into(),
        reason: "fits the goal".into(),
        ..Default::default()
    };
    let err = suggestions::review(&s, "SUG-001", &v, "scout").unwrap_err();
    assert!(err.to_string().contains("own suggestion"), "{err}");
    let job = job_for(&s, &g);
    let g = suggestions::reviewing(&s, "SUG-001", &job, "daemon").unwrap();
    assert_eq!(g.status, "reviewing");
    assert_eq!(g.job_id, job);

    // Another agent accepts with a sharper title: the task exists, the
    // queued review job is cancelled, the suggestion points at the task.
    let v = suggestions::Verdict {
        verdict: "accept".into(),
        reason: "fits the goal; the README promises it".into(),
        title: "Smoke-test the installer on a clean macOS".into(),
        priority: Some(3),
        ..Default::default()
    };
    let (g, task) = suggestions::review(&s, "SUG-001", &v, "demo-lead").unwrap();
    let task = task.unwrap();
    assert_eq!(g.status, "accepted");
    assert_eq!(g.reviewer, "demo-lead");
    assert_eq!(g.task_id, task.id);
    assert_eq!(task.id, "TASK-001");
    assert_eq!(task.title, "Smoke-test the installer on a clean macOS");
    assert_eq!(task.priority, 3);
    assert_eq!(task.created_by, "scout");
    assert!(task.brief.contains("Because the README promises it."));
    assert!(
        task.brief
            .contains("Suggested by scout as SUG-001; accepted by demo-lead: fits the goal")
    );
    assert_eq!(job_status(&s, &job), "cancelled");
    assert_eq!(events(&s, "suggestion.review").len(), 1);

    // A closed suggestion does not change.
    let err = suggestions::review(&s, "SUG-001", &v, "demo-lead").unwrap_err();
    assert!(err.to_string().contains("already accepted"), "{err}");
    let err = suggestions::withdraw(&s, "SUG-001", "", "scout").unwrap_err();
    assert!(err.to_string().contains("already accepted"), "{err}");
}

#[test]
fn suggestions_refuse_duplicates_and_cap_an_agent() {
    let s = new_store();
    suggest(&s, "Add a smoke test", "scout");
    let err =
        suggestions::suggest(&s, "demo", "add a SMOKE   test", "why", 0, "other").unwrap_err();
    assert!(
        err.to_string().contains("Already suggested as SUG-001"),
        "{err}"
    );
    new(&s, "demo", "Ship the docs", "", 0, "human").unwrap();
    let err = suggestions::suggest(&s, "demo", "ship the docs", "why", 0, "scout").unwrap_err();
    assert!(
        err.to_string().contains("Already a task: TASK-001"),
        "{err}"
    );
    let err = suggestions::suggest(&s, "demo", "No brief", "", 0, "scout").unwrap_err();
    assert!(err.to_string().contains("needs a brief"), "{err}");
    // The owner may suggest without a brief and without a cap.
    for i in 0..suggestions::OPEN_PER_AGENT + 1 {
        suggestions::suggest(&s, "demo", &format!("Owner idea {i}"), "", 0, "human").unwrap();
    }
    for i in 1..suggestions::OPEN_PER_AGENT {
        suggest(&s, &format!("Scout idea {i}"), "scout");
    }
    let err = suggestions::suggest(&s, "demo", "One too many", "why", 0, "scout").unwrap_err();
    assert!(err.to_string().contains("waiting for a review"), "{err}");
    // Withdrawing frees a slot.
    let g = suggestions::withdraw(&s, "SUG-001", "superseded", "scout").unwrap();
    assert_eq!(g.status, "withdrawn");
    assert_eq!(g.verdict, "superseded");
    suggest(&s, "One too many", "scout");
    let open = suggestions::list(&s, "demo", "open").unwrap();
    assert!(open.iter().all(|g| g.status == "suggested"));
    assert_eq!(suggestions::list(&s, "demo", "withdrawn").unwrap().len(), 1);
    let err = suggestions::list(&s, "demo", "bogus").unwrap_err();
    assert!(err.to_string().contains("Unknown status"), "{err}");
}

#[test]
fn suggestions_decline_hand_to_owner_and_wear_out() {
    let s = new_store();
    let g = suggest(&s, "Rewrite the storage layer", "scout");
    let v = suggestions::Verdict {
        verdict: "owner".into(),
        reason: "Tier 2: it rewrites a shipped module".into(),
        ..Default::default()
    };
    // The owner cannot hand a decision to the owner.
    let err = suggestions::review(&s, "SUG-001", &v, "human").unwrap_err();
    assert!(err.to_string().contains("You are the owner"), "{err}");
    let (g1, task) = suggestions::review(&s, &g.id, &v, "reviewer").unwrap();
    assert!(task.is_none());
    assert_eq!(g1.status, "owner");
    assert_eq!(g1.verdict, "Tier 2: it rewrites a shipped module");
    // Agents leave it alone now; the owner rules.
    let d = suggestions::Verdict {
        verdict: "decline".into(),
        reason: "not now".into(),
        ..Default::default()
    };
    let err = suggestions::review(&s, "SUG-001", &d, "another").unwrap_err();
    assert!(err.to_string().contains("waits for the owner"), "{err}");
    let (g2, _) = suggestions::review(&s, "SUG-001", &d, "human").unwrap();
    assert_eq!(g2.status, "declined");
    assert_eq!(g2.reviewer, "human");
    // A reviewer needs a reason; the owner does not.
    let g = suggest(&s, "Second idea", "scout");
    let bare = suggestions::Verdict {
        verdict: "decline".into(),
        ..Default::default()
    };
    let err = suggestions::review(&s, &g.id, &bare, "reviewer").unwrap_err();
    assert!(err.to_string().contains("needs a reason"), "{err}");
    suggestions::review(&s, &g.id, &bare, "human").unwrap();
    // Three review jobs ending without a verdict send it to the owner.
    let g = suggest(&s, "Third idea", "scout");
    for n in 1..=suggestions::MAX_REVIEWS {
        let g = suggestions::get(&s, &g.id).unwrap();
        let job = job_for(&s, &g);
        suggestions::reviewing(&s, &g.id, &job, "daemon").unwrap();
        let g = suggestions::review_ended(&s, &g.id, "daemon").unwrap();
        assert_eq!(g.reviews, n);
        if n < suggestions::MAX_REVIEWS {
            assert_eq!(g.status, "suggested");
        } else {
            assert_eq!(g.status, "owner");
            assert!(g.verdict.contains("without a verdict"));
        }
    }
    let err = suggestions::review_ended(&s, &g.id, "daemon").unwrap_err();
    assert!(err.to_string().contains("is owner"), "{err}");
    assert_eq!(events(&s, "suggestion.unreviewed").len(), 3);
}

#[test]
fn suggestion_commands_end_to_end() {
    let _serial = crate::test_helpers::serial();
    let s = new_store();
    let (mut c, out) = ctx_for(&s, "scout", "demo", false);
    set_stdin_for_tests(Some(b"The installer has no smoke test.\n".to_vec()));
    run_cmd(
        &mut c,
        "task",
        &[
            "suggest",
            "--title",
            "Smoke-test the installer",
            "--priority",
            "2",
        ],
    )
    .unwrap();
    set_stdin_for_tests(None);
    assert!(
        out.string()
            .contains("SUG-001 suggested in demo: Smoke-test the installer"),
        "{}",
        out.string()
    );
    out.clear();
    let err = run_cmd(
        &mut c,
        "task",
        &["review", "SUG-001", "accept", "--reason", "mine"],
    )
    .unwrap_err();
    assert!(err.to_string().contains("own suggestion"), "{err}");
    let (mut c, out) = ctx_for(&s, "demo-lead", "", true);
    run_cmd(&mut c, "task", &["show", "SUG-001"]).unwrap();
    let v: serde_json::Value = serde_json::from_str(&out.string()).unwrap();
    assert_eq!(v["suggestion"]["brief"], "The installer has no smoke test.");
    assert_eq!(v["suggestion"]["status"], "suggested");
    out.clear();
    run_cmd(
        &mut c,
        "task",
        &[
            "review",
            "SUG-001",
            "accept",
            "--reason",
            "fits the goal",
            "--priority",
            "4",
        ],
    )
    .unwrap();
    let v: serde_json::Value = serde_json::from_str(&out.string()).unwrap();
    assert_eq!(v["suggestion"]["status"], "accepted");
    assert_eq!(v["task"]["id"], "TASK-001");
    assert_eq!(v["task"]["priority"], 4);
    out.clear();
    run_cmd(&mut c, "task", &["suggestions", "--status", "accepted"]).unwrap();
    let v: serde_json::Value = serde_json::from_str(&out.string()).unwrap();
    assert_eq!(v["suggestions"].as_array().unwrap().len(), 1);
    assert_eq!(v["suggestions"][0]["task_id"], "TASK-001");
    let (mut c, out) = ctx_for(&s, "scout", "demo", false);
    run_cmd(
        &mut c,
        "task",
        &["suggest", "--title", "Second", "--brief", "why"],
    )
    .unwrap();
    out.clear();
    run_cmd(
        &mut c,
        "task",
        &["withdraw", "SUG-002", "--reason", "done elsewhere"],
    )
    .unwrap();
    assert!(out.string().contains("SUG-002 withdrawn"));
    out.clear();
    run_cmd(&mut c, "task", &["suggestions"]).unwrap();
    assert!(out.string().contains("SUG-002"));
    assert!(out.string().contains("withdrawn"));
    let err = run_cmd(&mut c, "task", &["review", "SUG-002"]).unwrap_err();
    assert!(err.to_string().contains("Missing argument"), "{err}");
}

fn activity_step(
    session: &str,
    n: i64,
    at: &str,
    kind: &str,
    content: &str,
) -> hive_store::HarnessStep {
    hive_store::HarnessStep {
        session_id: session.into(),
        n,
        at: at.into(),
        kind: kind.into(),
        content: content.into(),
        ..hive_store::HarnessStep::default()
    }
}

#[test]
fn activity_tells_the_task_story_in_order() {
    let _serial = crate::test_helpers::serial();
    let s = new_store();
    let task = new(&s, "demo", "Ship it", "the brief", 0, "human").unwrap();
    let id = task.id.clone();
    // 21:00 created; 21:01 the lead's planning job; 21:02 a worker job.
    s.conn().unwrap().execute(
        "INSERT INTO jobs (id, project, kind, title, source, status, created_at, created_by, branch) VALUES \
         ('JOB-plan', 'demo', 'task', 'Plan the work', ?, 'done', '2026-09-06T21:01:00Z', 'daemon', ''), \
         ('JOB-work', 'demo', 'task', 'Do the work', ?, 'running', '2026-09-06T21:02:00Z', 'demo-lead', 'hive/cinder/JOB-work')",
        params![format!("task:{id}"), format!("task:{id}:work")],
    ).unwrap();
    set_lead(&s, &id, "demo-lead", "JOB-plan", "runner").unwrap();
    set_status(&s, &id, "in_progress", "demo-lead").unwrap();
    s.conn().unwrap().execute(
        "INSERT INTO runs (id, job_id, agent, project, started_at, finished_at, status, exit_code, summary, branch, commits, mode, executor) VALUES \
         ('RUN-1', 'JOB-work', 'cinder', 'demo', '2026-09-06T21:03:00Z', '2026-09-06T21:10:00Z', 'done', 0, 'did the work', 'hive/cinder/JOB-work', 2, 'real', 'local'), \
         ('RUN-2', 'JOB-work', 'cinder', 'demo', '2026-09-06T21:12:00Z', '', 'running', NULL, '', '', 0, 'real', 'local')",
        [],
    ).unwrap();
    s.conn()
        .unwrap()
        .execute(
            "UPDATE runs SET prompt_tokens = 40000, completion_tokens = 1200, cost = 0.12 WHERE id = 'RUN-1'",
            [],
        )
        .unwrap();
    s.begin_harness_session(hive_store::HarnessSession {
        id: "HS-1".into(),
        run_id: "RUN-1".into(),
        job_id: "JOB-work".into(),
        agent: "cinder".into(),
        project: "demo".into(),
        started_at: "2026-09-06T21:03:00Z".into(),
        ..hive_store::HarnessSession::default()
    })
    .unwrap();
    let long = "x".repeat(2500);
    for step in [
        activity_step("HS-1", 0, "2026-09-06T21:03:01Z", "note", "read memory"),
        activity_step("HS-1", 1, "2026-09-06T21:03:02Z", "note", "MCP connected"),
        activity_step("HS-1", 2, "2026-09-06T21:03:05Z", "assistant", &long),
        activity_step("HS-1", 3, "2026-09-06T21:03:06Z", "read", "src/lib.rs:1-40"),
        activity_step("HS-1", 4, "2026-09-06T21:03:06Z", "observation", "fn main"),
        activity_step("HS-1", 5, "2026-09-06T21:03:07Z", "grep", "fn main"),
        activity_step(
            "HS-1",
            6,
            "2026-09-06T21:03:07Z",
            "observation",
            "src/lib.rs:3",
        ),
        activity_step("HS-1", 7, "2026-09-06T21:03:08Z", "assistant", ""),
        hive_store::HarnessStep {
            command: "cargo test -q".into(),
            title: "Run the tests".into(),
            ..activity_step("HS-1", 8, "2026-09-06T21:03:09Z", "command", "")
        },
        hive_store::HarnessStep {
            exit_code: Some(101),
            duration_ms: 4200,
            ..activity_step(
                "HS-1",
                9,
                "2026-09-06T21:03:13Z",
                "observation",
                "test failed",
            )
        },
        activity_step(
            "HS-1",
            10,
            "2026-09-06T21:03:20Z",
            "edit",
            "src/lib.rs\n<<<<<<< SEARCH\nold\n=======\nnew\n>>>>>>> REPLACE",
        ),
        activity_step("HS-1", 11, "2026-09-06T21:03:20Z", "observation", "edited"),
        activity_step("HS-1", 12, "2026-09-06T21:09:59Z", "exit", "submitted"),
    ] {
        s.append_harness_step(step).unwrap();
    }
    s.finish_harness_session("HS-1", "ended", "submitted", "", "", 0.0, "")
        .unwrap();
    send_message(&s, "demo", &id, "human", "How is it going?").unwrap();
    hive_bus::emit(
        &s,
        "daemon",
        "land.landed",
        "hive/cinder/JOB-work",
        r#"{"before": "aaa", "code_delivery": {"after": "bbb"}}"#,
    )
    .unwrap();
    hive_bus::emit(
        &s,
        "daemon",
        "land.held",
        "hive/other/JOB-else",
        r#"{"job": "JOB-else", "reason": "not ours"}"#,
    )
    .unwrap();
    s.conn().unwrap().execute(
        "INSERT INTO posts (id, project, area, thread, kind, agent, date, summary, resolution, created_at) VALUES \
         ('20260906T211100Z-cinder', 'demo', 'jobs', 'job-work', 'result', 'cinder', '2026-09-06', 'done: the work', 'proceeded', '2026-09-06T21:11:00Z'), \
         ('20260906T211200Z-other', 'demo', 'jobs', 'job-other', 'result', 'other', '2026-09-06', 'not this task', '', '2026-09-06T21:12:00Z')",
        [],
    ).unwrap();

    let a = activity_for(&s, &id, 0).unwrap();
    assert_eq!(a.task_id, id);
    assert!(a.running);
    assert!(!a.has_more);
    assert_eq!(a.total, a.items.len());
    let ids: Vec<&str> = a.items.iter().map(|i| i.id.as_str()).collect();
    assert_eq!(
        ids,
        vec![
            // Everything the test wrote through the API happened "now", 21:00:
            // the task, the lead and status events, the message, the landing.
            "task:created",
            "msg:MSG-20260906T210000Z-1",
            "land:6",
            "task:3",
            "task:4",
            "job:add:JOB-plan",
            "job:add:JOB-work",
            "run:start:RUN-1",
            "quiet:HS-1:0",
            "step:HS-1:2",
            "quiet:HS-1:3",
            "step:HS-1:8",
            "step:HS-1:10",
            "step:HS-1:12",
            "run:end:RUN-1",
            "post:20260906T211100Z-cinder",
            "run:start:RUN-2",
        ],
        "{:#?}",
        a.items
    );
    let by_id = |want: &str| a.items.iter().find(|i| i.id == want).unwrap();
    let created = by_id("task:created");
    assert_eq!(
        (
            created.kind.as_str(),
            created.what.as_str(),
            created.who.as_str()
        ),
        ("task", "created", "human")
    );
    assert_eq!(
        (created.title.as_str(), created.text.as_str()),
        ("Ship it", "the brief")
    );
    let lead = a.items.iter().find(|i| i.what == "lead").unwrap();
    assert_eq!(
        (lead.title.as_str(), lead.job_id.as_str()),
        ("demo-lead", "JOB-plan")
    );
    let status = a.items.iter().find(|i| i.what == "status").unwrap();
    assert_eq!(
        (status.title.as_str(), status.status.as_str()),
        ("open", "in_progress")
    );
    let quiet = by_id("quiet:HS-1:0");
    assert_eq!((quiet.title.as_str(), quiet.count), ("note ×2", 2));
    assert_eq!(by_id("quiet:HS-1:3").title, "read · grep");
    let words = by_id("step:HS-1:2");
    assert!(words.truncated);
    assert_eq!(words.text.chars().count(), 2001);
    assert_eq!(words.who, "cinder");
    let cmd = by_id("step:HS-1:8");
    assert_eq!(
        (cmd.title.as_str(), cmd.text.as_str()),
        ("Run the tests", "cargo test -q")
    );
    assert_eq!((cmd.exit_code, cmd.duration_ms), (Some(101), 4200));
    assert_eq!(by_id("step:HS-1:10").title, "src/lib.rs");
    assert_eq!(by_id("step:HS-1:12").status, "submitted");
    let end = by_id("run:end:RUN-1");
    assert_eq!(
        (
            end.status.as_str(),
            end.exit_code,
            end.count,
            end.text.as_str()
        ),
        ("done", Some(0), 2, "did the work")
    );
    let landed = by_id("land:6");
    assert_eq!(
        (
            landed.what.as_str(),
            landed.title.as_str(),
            landed.status.as_str()
        ),
        ("landed", "hive/cinder/JOB-work", "bbb")
    );
    let post = by_id("post:20260906T211100Z-cinder");
    assert_eq!(
        (
            post.what.as_str(),
            post.who.as_str(),
            post.job_id.as_str(),
            post.status.as_str()
        ),
        ("result", "cinder", "JOB-work", "proceeded")
    );
    let msg = by_id("msg:MSG-20260906T210000Z-1");
    assert_eq!(
        (msg.who.as_str(), msg.text.as_str()),
        ("human", "How is it going?")
    );

    assert_eq!(a.runs.len(), 2);
    let r1 = &a.runs[0];
    assert_eq!(
        (
            r1.id.as_str(),
            r1.job_title.as_str(),
            r1.session_id.as_str()
        ),
        ("RUN-1", "Do the work", "HS-1")
    );
    assert_eq!((r1.calls, r1.commands, r1.edits, r1.steps), (2, 1, 1, 13));
    // What the run cost, as the runner recorded it when the run ended.
    assert_eq!(
        (r1.prompt_tokens, r1.completion_tokens, r1.cost),
        (40_000, 1_200, 0.12)
    );
    assert_eq!(
        (a.runs[1].prompt_tokens, a.runs[1].cost),
        (0, 0.0),
        "a live run has recorded no cost"
    );
    let wire = serde_json::to_value(r1).unwrap();
    assert_eq!(wire["prompt_tokens"], 40_000);
    assert!(
        serde_json::to_value(&a.runs[1])
            .unwrap()
            .get("cost")
            .is_none(),
        "a zero cost is left off the wire"
    );
    assert_eq!(
        (
            a.runs[1].id.as_str(),
            a.runs[1].status.as_str(),
            a.runs[1].session_id.as_str()
        ),
        ("RUN-2", "running", "")
    );

    // The limit keeps the newest lines and says what it cut.
    let cut = activity_for(&s, &id, 3).unwrap();
    assert!(cut.has_more);
    assert_eq!(cut.total, 17);
    assert_eq!(
        cut.items.iter().map(|i| i.id.as_str()).collect::<Vec<_>>(),
        vec![
            "run:end:RUN-1",
            "post:20260906T211100Z-cinder",
            "run:start:RUN-2"
        ]
    );
    assert_eq!(cut.next_before, "run:end:RUN-1");

    // TASK-206: walking back with `before` gives every line once, in order.
    let whole: Vec<String> = a.items.iter().map(|i| i.id.clone()).collect();
    let mut got: Vec<String> = cut.items.iter().map(|i| i.id.clone()).collect();
    let mut cursor = cut.next_before.clone();
    while !cursor.is_empty() {
        let page = activity_window(&s, &id, &ActivityWindow::Before(cursor, 4)).unwrap();
        assert!(page.items.len() <= 4);
        let mut older: Vec<String> = page.items.iter().map(|i| i.id.clone()).collect();
        older.extend(got);
        got = older;
        cursor = page.next_before.clone();
    }
    assert_eq!(got, whole);
    // `since` the newest line holds only what can still change: the live
    // run's lines and the unfinished jobs; an unknown anchor resets.
    let last = whole.last().unwrap().clone();
    let since = activity_window(&s, &id, &ActivityWindow::Since(last)).unwrap();
    assert!(!since.reset);
    assert!(since.items.len() < whole.len());
    assert!(
        since
            .items
            .iter()
            .all(|i| i.kind == "job" || i.kind == "quiet"),
        "{:?}",
        since.items.iter().map(|i| &i.id).collect::<Vec<_>>()
    );
    let gone = activity_window(&s, &id, &ActivityWindow::Since("msg:gone".into())).unwrap();
    assert!(gone.reset);
    assert_eq!(gone.items.len(), whole.len());
    assert!(
        activity_window(&s, &id, &ActivityWindow::Before("msg:gone".into(), 4))
            .unwrap()
            .items
            .is_empty()
    );
    assert!(activity_for(&s, "TASK-999", 0).is_err());
}

#[test]
fn activity_clip_cuts_on_character_boundaries() {
    assert_eq!(clip("héllo wörld", 5), ("héllo…".to_string(), true));
    assert_eq!(clip("short  \n", 50), ("short".to_string(), false));
    assert_eq!(clip("", 0), (String::new(), false));
}

/// The Phase B invariant: every job kind the table in `hive_store::kinds`
/// names is a real job kind the tree exercises, and the store and board list
/// exactly the same kinds. A job kind enters the codebase through the table
/// and the board's `JOB_KINDS` validator, so the table cannot drift from the
/// kinds a job can carry; this guards the other direction, that the table
/// names no kind the daemon never runs.
#[test]
fn every_kind_in_the_kinds_table_is_exercised_in_the_tree() {
    let manifest = hive_testutil::manifest_dir(env!("CARGO_MANIFEST_DIR"));
    let crates = manifest
        .parent()
        .and_then(Path::parent)
        .expect("the workspace root holds crates/");
    let mut files = Vec::new();
    collect_rs(&crates.join("crates"), &mut files);
    assert!(
        files.len() > 50,
        "expected the crate sources under {crates:?}"
    );

    let mut corpus = String::new();
    for file in &files {
        corpus.push_str(&std::fs::read_to_string(file).unwrap_or_else(|e| panic!("{file:?}: {e}")));
        corpus.push('\n');
    }

    // The board lists exactly the kinds the store table names.
    let mut board = hive_board::JOB_KINDS.to_vec();
    board.sort_unstable();
    let mut store = hive_store::JOB_KINDS.to_vec();
    store.sort_unstable();
    assert_eq!(
        board, store,
        "hive_board::JOB_KINDS and hive_store::JOB_KINDS must name the same job kinds"
    );

    // Every name the kind-class lists carry is a kind the table names: a
    // list entry is always a job-kind literal, so this direction is exact.
    for list in [
        hive_store::IMPLEMENTATION_JOB_KINDS,
        hive_store::READ_ONLY_JOB_KINDS,
    ] {
        for name in list {
            assert!(
                hive_store::is_kind(name),
                "kind-class list names {name:?} but the kinds table does not"
            );
        }
    }

    // Every kind the table names is exercised somewhere in the tree, so the
    // table names no kind the daemon never runs. (The reverse - that no
    // stray job-kind literal sits outside the table - is not scanned here:
    // a job `kind:` field shares its shape with the kind of a post, thread,
    // suggestion or claim, so a source scan cannot tell them apart.)
    for spec in hive_store::KIND_SPECS {
        let needle = format!("\"{}\"", spec.name);
        assert!(
            corpus.contains(&needle),
            "the kinds table names {:?} but no source uses it; drop the row or wire the kind",
            spec.name
        );
    }
}

fn collect_rs(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
    let read = match std::fs::read_dir(dir) {
        Ok(read) => read,
        Err(_) => return,
    };
    for entry in read.flatten() {
        let path = entry.path();
        if path.is_dir() {
            let name = entry.file_name();
            if name != "target"
                && name != "node_modules"
                && !name.to_string_lossy().starts_with('.')
            {
                collect_rs(&path, out);
            }
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

#[test]
fn delivery_follows_a_landing_to_the_forge() {
    let _serial = crate::test_helpers::serial();
    let s = new_store();
    let task = new(
        &s,
        "demo",
        "Add the Impressum page",
        "the brief",
        0,
        "human",
    )
    .unwrap();
    let id = task.id.clone();
    s.conn()
        .unwrap()
        .execute(
            "INSERT INTO jobs (id, project, kind, title, source, status, created_at, created_by, branch) VALUES \
             ('JOB-imp', 'demo', 'task', 'Add the page', ?, 'done', '2026-10-30T14:00:00Z', 'demo-lead', 'hive/worker/JOB-imp')",
            params![format!("task:{id}:page")],
        )
        .unwrap();
    // The worker said done; its run is still verifying, so the branch it
    // named is not there to land yet.
    s.conn()
        .unwrap()
        .execute(
            "INSERT INTO runs (id, job_id, agent, project, started_at, status) VALUES \
             ('run-imp', 'JOB-imp', 'worker', 'demo', '2026-10-30T13:00:00Z', 'running')",
            [],
        )
        .unwrap();
    let d = delivery_for(&s, &id).unwrap();
    assert_eq!((d.state.as_str(), d.waiting), ("none", 0), "{d:?}");
    s.conn()
        .unwrap()
        .execute(
            "UPDATE runs SET status = 'done', branch = 'hive/worker/JOB-imp' WHERE id = 'run-imp'",
            [],
        )
        .unwrap();
    let d = delivery_for(&s, &id).unwrap();
    assert_eq!(
        (d.state.as_str(), d.waiting, d.landed, d.can_ask),
        ("waiting", 1, 0, false)
    );
    // Closed with the branch still named: a finished task gets no pull
    // request, so the step waits for nothing.
    let status = get(&s, &id).unwrap().0.status;
    for closed in ["done", "cancelled", status.as_str()] {
        s.conn()
            .unwrap()
            .execute(
                "UPDATE tasks SET status = ? WHERE id = ?",
                params![closed, id],
            )
            .unwrap();
        let d = delivery_for(&s, &id).unwrap();
        let want = if closed == status { "waiting" } else { "none" };
        assert_eq!((d.state.as_str(), d.waiting), (want, 1), "{closed}");
    }

    // The landing empties the job's branch and names the project.
    s.conn()
        .unwrap()
        .execute("UPDATE jobs SET branch = '' WHERE id = 'JOB-imp'", [])
        .unwrap();
    hive_bus::emit(
        &s,
        "daemon",
        "land.landed",
        "hive/worker/JOB-imp",
        r#"{"project": "demo", "job": "JOB-imp", "before": "aaa", "code_delivery": {"after": "59f641d2c3b4"}}"#,
    )
    .unwrap();
    let d = delivery_for(&s, &id).unwrap();
    assert_eq!(
        (d.state.as_str(), d.landed, d.sha.as_str(), d.can_ask),
        ("landed", 1, "59f641d2c3b4", true)
    );
    assert!(d.note.contains("landing.push is off"), "{}", d.note);

    // The push held: the hold is the task's, the lead can read it.
    hive_bus::emit(
        &s,
        "daemon",
        "land.held",
        "demo",
        r#"{"project": "demo", "waiting": 0, "state": "push-failed", "note": "3 commits landed but not pushed; origin/main has 16 commits main does not"}"#,
    )
    .unwrap();
    let d = delivery_for(&s, &id).unwrap();
    assert_eq!(d.state, "held");
    assert!(
        d.note.starts_with("3 commits landed but not pushed"),
        "{}",
        d.note
    );
    assert!(d.can_ask);

    // The owner asks for a pull request; nothing more can be asked until
    // the daemon answers.
    ask_pull_request(&s, "demo", &id, "human").unwrap();
    assert!(pull_request_asked(&s, "demo"));
    let d = delivery_for(&s, &id).unwrap();
    assert_eq!((d.state.as_str(), d.can_ask), ("asked", false));

    hive_bus::emit(
        &s,
        "daemon",
        "land.pr",
        "demo",
        r#"{"project": "demo", "remote": "origin", "branch": "main", "head": "hive/landed", "base": "main", "number": 12, "url": "https://github.com/o/r/pull/12", "commits": 3, "opened": true, "to": "59f641d2c3b4"}"#,
    )
    .unwrap();
    assert!(!pull_request_asked(&s, "demo"));
    let d = delivery_for(&s, &id).unwrap();
    assert_eq!(
        (
            d.state.as_str(),
            d.number,
            d.url.as_str(),
            d.remote.as_str(),
            d.can_ask
        ),
        (
            "pr",
            12,
            "https://github.com/o/r/pull/12",
            "origin/main",
            false
        )
    );
    // The pipeline watcher has no verdict yet on the pushed commit; with
    // the watcher off the sheet says nothing about it.
    assert_eq!(
        (d.pipeline.as_str(), d.pipeline_job.as_str()),
        ("watching", "")
    );
    s.set_setting("human", "pipeline.watch", "off").unwrap();
    assert_eq!(delivery_for(&s, &id).unwrap().pipeline, "");
    s.set_setting("human", "pipeline.watch", "fix").unwrap();
    // A rerun of the failed jobs for a fresh log is not a verdict yet.
    hive_bus::emit(
        &s,
        "daemon",
        "pipeline.rerun",
        "demo",
        r#"{"project": "demo", "sha": "59f641d2c3b4", "failed": ["CI"], "rerun": [11]}"#,
    )
    .unwrap();
    assert_eq!(delivery_for(&s, &id).unwrap().pipeline, "watching");
    hive_bus::emit(
        &s,
        "daemon",
        "pipeline.failed",
        "demo",
        r#"{"project": "demo", "sha": "59f641d2c3b4", "failed": ["CI"], "job": "JOB-fix"}"#,
    )
    .unwrap();
    let d = delivery_for(&s, &id).unwrap();
    assert_eq!(
        (d.pipeline.as_str(), d.pipeline_job.as_str()),
        ("failed", "JOB-fix")
    );

    // The task's story carries the project-level delivery, not just the
    // branch landing.
    let a = activity_for(&s, &id, 0).unwrap();
    let land: Vec<(String, String, String)> = a
        .items
        .iter()
        .filter(|i| i.kind == "land")
        .map(|i| (i.what.clone(), i.status.clone(), i.text.clone()))
        .collect();
    assert_eq!(
        land,
        vec![
            (
                "landed".to_string(),
                "59f641d2c3b4".to_string(),
                String::new()
            ),
            (
                "held".to_string(),
                String::new(),
                "3 commits landed but not pushed; origin/main has 16 commits main does not"
                    .to_string()
            ),
            ("pr-asked".to_string(), String::new(), String::new()),
            (
                "pr".to_string(),
                "#12".to_string(),
                "https://github.com/o/r/pull/12".to_string()
            ),
        ]
    );

    // The first delivery after a task's last landing is its answer: a later
    // push of the project does not rewrite it.
    hive_bus::emit(
        &s,
        "daemon",
        "land.pushed",
        "demo",
        r#"{"project": "demo", "remote": "origin", "branch": "main", "from": "aaa", "to": "cccc", "commits": 4}"#,
    )
    .unwrap();
    assert_eq!(delivery_for(&s, &id).unwrap().state, "pr");

    // Another task, landed by a run's branch and pushed to the upstream.
    let other = new(&s, "demo", "Fix the footer", "brief", 0, "human").unwrap();
    s.conn()
        .unwrap()
        .execute(
            "INSERT INTO jobs (id, project, kind, title, source, status, created_at, created_by, branch) VALUES \
             ('JOB-foot', 'demo', 'task', 'Fix it', ?, 'done', '2026-10-30T15:00:00Z', 'demo-lead', '')",
            params![format!("task:{}", other.id)],
        )
        .unwrap();
    s.conn().unwrap().execute(
        "INSERT INTO runs (id, job_id, agent, project, started_at, finished_at, status, exit_code, summary, branch, commits, mode, executor) VALUES \
         ('RUN-foot', 'JOB-foot', 'cinder', 'demo', '2026-10-30T15:01:00Z', '2026-10-30T15:10:00Z', 'done', 0, 'fixed', 'hive/cinder/JOB-foot', 1, 'real', 'local')",
        [],
    ).unwrap();
    hive_bus::emit(
        &s,
        "daemon",
        "land.landed",
        "hive/cinder/JOB-foot",
        r#"{"project": "demo", "code_delivery": {"after": "dddd"}}"#,
    )
    .unwrap();
    hive_bus::emit(
        &s,
        "daemon",
        "land.pushed",
        "demo",
        r#"{"project": "demo", "remote": "origin", "branch": "main", "from": "cccc", "to": "dddd", "commits": 1}"#,
    )
    .unwrap();
    let d = delivery_for(&s, &other.id).unwrap();
    assert_eq!(
        (d.state.as_str(), d.landed, d.remote.as_str(), d.can_ask),
        ("pushed", 1, "origin/main", false)
    );
    assert_eq!(
        delivery_for(&s, &id).unwrap().state,
        "pr",
        "the first task keeps its answer"
    );
}

/// One pull request's events, oldest first, as `pr_state_of` reads them.
fn pr_trail(events: &[(&str, &str)]) -> Vec<LandEvent> {
    events
        .iter()
        .enumerate()
        .map(|(i, (action, detail))| LandEvent {
            seq: i as i64 + 1,
            at: format!("2026-10-31T13:{:02}:00Z", i),
            actor: "daemon".into(),
            action: (*action).to_string(),
            detail: (*detail).to_string(),
        })
        .collect()
}

#[test]
fn an_approved_merge_that_waits_reads_merge_waiting_with_what_it_waits_for() {
    let opened = r#"{"project":"demo","kind":"task","task":"TASK-1","number":7,"url":"https://github.com/o/r/pull/7","head":"hive/task/TASK-1","base":"main","title":"Add the page","opened":true}"#;
    let queued = r#"{"project":"demo","number":7,"job":"JOB-rev","kind":"task","reasons":[]}"#;
    let wait = r#"{"project":"demo","number":7,"waiting":"forge","attempt":1,"due":"2026-10-31T13:10:00Z","note":"approved; GitHub refused the merge (HTTP 502); retried at 2026-10-31T13:10:00Z (attempt 2)"}"#;
    let merged = r#"{"project":"demo","number":7,"by":"reviewer"}"#;
    let p = pr_state_of(&pr_trail(&[
        ("land.pr", opened),
        ("review.queued", queued),
        ("review.merge-wait", wait),
    ]));
    assert_eq!(p.state, "merge_waiting");
    assert!(p.note.contains("retried at 2026-10-31T13:10:00Z"), "{p:?}");
    assert!(p.can_merge, "the owner may merge it now rather than wait");
    let p = pr_state_of(&pr_trail(&[
        ("land.pr", opened),
        ("review.queued", queued),
        ("review.merge-wait", wait),
        ("review.merged", merged),
    ]));
    assert_eq!(p.state, "merged");
    assert!(p.note.is_empty(), "{p:?}");
}

#[test]
fn a_pull_requests_state_is_its_newest_event() {
    let opened = r#"{"project":"demo","kind":"task","task":"TASK-1","number":7,"url":"https://github.com/o/r/pull/7","head":"hive/task/TASK-1","base":"main","title":"Add the page","opened":true}"#;
    let queued = r#"{"project":"demo","number":7,"job":"JOB-rev","kind":"task","reasons":[]}"#;
    let big = r#"{"project":"demo","number":7,"job":"JOB-rev","kind":"task","reasons":["touches 40 files","migrations"]}"#;
    let owner = r#"{"project":"demo","number":7,"reasons":["touches 40 files"],"note":"the schema change needs you"}"#;
    let ask = r#"{"project":"demo","number":7,"action":"merge","task":"TASK-1"}"#;
    let changes = r#"{"project":"demo","number":7,"note":"the test for the footer is missing","follow_up":"JOB-fix"}"#;
    let failed = r#"{"project":"demo","number":7,"error":"gh pr merge: merge conflict"}"#;
    let merged = r#"{"project":"demo","number":7,"by":"owner"}"#;
    let closed = r#"{"project":"demo","kind":"task","task":"TASK-1","number":7}"#;
    let updated = r#"{"project":"demo","kind":"task","task":"TASK-1","number":7,"url":"https://github.com/o/r/pull/7","head":"hive/task/TASK-1","base":"main","opened":false}"#;

    assert_eq!(pr_state_of(&[]).state, "");

    let p = pr_state_of(&pr_trail(&[("land.pr", opened)]));
    assert_eq!(
        (
            p.state.as_str(),
            p.number,
            p.kind.as_str(),
            p.task.as_str(),
            p.head.as_str(),
            p.base.as_str(),
            p.title.as_str(),
            p.can_merge
        ),
        (
            "pr_open",
            7,
            "task",
            "TASK-1",
            "hive/task/TASK-1",
            "main",
            "Add the page",
            false
        )
    );
    assert_eq!(p.opened_at, "2026-10-31T13:00:00Z");

    // Each reviewer event names the state; only the owner's turn can merge.
    type Trail<'a> = Vec<(&'a str, &'a str)>;
    let table: Vec<(Trail, &str, bool)> = vec![
        (
            vec![("land.pr", opened), ("review.queued", queued)],
            "in_review",
            false,
        ),
        (
            vec![("land.pr", opened), ("review.queued", big)],
            "needs_owner",
            true,
        ),
        (
            vec![
                ("land.pr", opened),
                ("review.queued", queued),
                ("review.owner", owner),
            ],
            "needs_owner",
            true,
        ),
        (
            vec![
                ("land.pr", opened),
                ("review.owner", owner),
                ("review.ask", ask),
            ],
            "merge_asked",
            false,
        ),
        (
            vec![
                ("land.pr", opened),
                ("review.queued", queued),
                ("review.changes", changes),
            ],
            "changes_requested",
            false,
        ),
        (
            vec![("land.pr", opened), ("review.failed", failed)],
            "review_failed",
            true,
        ),
        (
            vec![
                ("land.pr", opened),
                ("review.ask", ask),
                ("review.merged", merged),
            ],
            "merged",
            false,
        ),
        (
            vec![("land.pr", opened), ("land.merged", closed)],
            "merged",
            false,
        ),
        (
            vec![("land.pr", opened), ("land.pr-closed", closed)],
            "closed",
            false,
        ),
        // New commits put it back in front of the reviewer.
        (
            vec![
                ("land.pr", opened),
                ("review.owner", owner),
                ("land.pr", updated),
            ],
            "pr_open",
            false,
        ),
    ];
    for (trail, state, can_merge) in table {
        let p = pr_state_of(&pr_trail(&trail));
        assert_eq!(
            (p.state.as_str(), p.can_merge),
            (state, can_merge),
            "{trail:?}"
        );
        assert_eq!(
            p.at,
            format!("2026-10-31T13:{:02}:00Z", trail.len() - 1),
            "{trail:?}"
        );
    }

    // Merged and closed are final: a late review event changes nothing,
    // not even the time.
    let p = pr_state_of(&pr_trail(&[
        ("land.pr", opened),
        ("land.merged", closed),
        ("review.failed", failed),
    ]));
    assert_eq!(
        (p.state.as_str(), p.at.as_str(), p.can_merge),
        ("merged", "2026-10-31T13:01:00Z", false)
    );

    // What each state carries for the owner.
    let p = pr_state_of(&pr_trail(&[("land.pr", opened), ("review.queued", big)]));
    assert_eq!(p.reasons, ["touches 40 files", "migrations"]);
    let p = pr_state_of(&pr_trail(&[
        ("land.pr", opened),
        ("review.queued", big),
        ("review.owner", owner),
    ]));
    assert_eq!(
        (p.reasons.clone(), p.note.as_str()),
        (
            vec!["touches 40 files".to_string()],
            "the schema change needs you"
        )
    );
    let p = pr_state_of(&pr_trail(&[
        ("land.pr", opened),
        ("review.changes", changes),
    ]));
    assert_eq!(
        (p.note.as_str(), p.follow_up.as_str()),
        ("the test for the footer is missing", "JOB-fix")
    );
    let p = pr_state_of(&pr_trail(&[("land.pr", opened), ("review.failed", failed)]));
    assert_eq!(p.note, "gh pr merge: merge conflict");
    let p = pr_state_of(&pr_trail(&[
        ("land.pr", opened),
        ("review.owner", owner),
        ("land.pr", updated),
    ]));
    assert!(p.reasons.is_empty() && p.note.is_empty(), "{p:?}");
    assert_eq!(p.title, "Add the page", "the update keeps the title");
    assert_eq!(p.opened_at, "2026-10-31T13:00:00Z");
}

#[test]
fn delivery_follows_the_review_of_the_tasks_pull_request() {
    let _serial = crate::test_helpers::serial();
    let s = new_store();
    let task = new(&s, "demo", "Add the page", "brief", 0, "human").unwrap();
    let id = task.id.clone();
    s.conn()
        .unwrap()
        .execute(
            "INSERT INTO jobs (id, project, kind, title, source, status, created_at, created_by, branch) VALUES \
             ('JOB-page', 'demo', 'task', 'Add it', ?, 'done', '2026-10-30T14:00:00Z', 'demo-lead', 'hive/worker/JOB-page')",
            params![format!("task:{id}")],
        )
        .unwrap();
    let emit = |action: &str, detail: String| {
        hive_bus::emit(&s, "daemon", action, "demo", detail).unwrap();
    };
    emit(
        "land.pr",
        format!(
            r#"{{"project":"demo","kind":"task","task":"{id}","number":7,"url":"https://github.com/o/r/pull/7","head":"hive/task/{id}","base":"main","remote":"origin","to":"abc123","opened":true,"title":"Add the page"}}"#
        ),
    );
    let d = delivery_for(&s, &id).unwrap();
    assert_eq!(
        (
            d.state.as_str(),
            d.number,
            d.kind.as_str(),
            d.base.as_str(),
            d.can_merge
        ),
        ("pr_open", 7, "task", "main", false)
    );
    assert_eq!(d.remote, "origin/main");

    emit(
        "review.queued",
        r#"{"project":"demo","number":7,"url":"https://github.com/o/r/pull/7","job":"JOB-rev","kind":"task","reasons":[]}"#.into(),
    );
    assert_eq!(delivery_for(&s, &id).unwrap().state, "in_review");

    emit(
        "review.owner",
        r#"{"project":"demo","number":7,"url":"https://github.com/o/r/pull/7","reasons":["touches 40 files"],"note":"please look at the schema change"}"#.into(),
    );
    let d = delivery_for(&s, &id).unwrap();
    assert_eq!((d.state.as_str(), d.can_merge), ("needs_owner", true));
    assert_eq!(d.reasons, ["touches 40 files"]);
    assert_eq!(d.note, "please look at the schema change");
    assert_eq!(d.url, "https://github.com/o/r/pull/7");

    // The owner's Merge is one event the daemon answers.
    ask_merge(&s, "demo", 7, &id, "", hive_store::HUMAN_AGENT).unwrap();
    let asks = events(&s, "review.ask");
    assert_eq!(asks.len(), 1);
    assert_eq!(
        (asks[0].actor.as_str(), asks[0].subject.as_str()),
        ("human", "demo")
    );
    let detail: serde_json::Value = serde_json::from_str(&asks[0].detail).unwrap();
    assert_eq!(
        detail,
        serde_json::json!({"project": "demo", "number": 7, "action": "merge", "task": id, "sha": "abc123"}),
        "the ask names the head it was pressed for"
    );
    let d = delivery_for(&s, &id).unwrap();
    assert_eq!((d.state.as_str(), d.can_merge), ("merge_asked", false));
    assert!(d.reasons.is_empty() && d.note.is_empty(), "{d:?}");

    emit(
        "review.merged",
        r#"{"project":"demo","number":7,"url":"https://github.com/o/r/pull/7","by":"owner"}"#
            .into(),
    );
    assert_eq!(delivery_for(&s, &id).unwrap().state, "merged");

    // A failed merge offers the button again; a request for changes names
    // the follow-up job.
    let other = new(&s, "demo", "Fix the footer", "brief", 0, "human").unwrap();
    s.conn()
        .unwrap()
        .execute(
            "INSERT INTO jobs (id, project, kind, title, source, status, created_at, created_by, branch) VALUES \
             ('JOB-foot', 'demo', 'task', 'Fix it', ?, 'done', '2026-10-30T15:00:00Z', 'demo-lead', 'hive/worker/JOB-foot')",
            params![format!("task:{}", other.id)],
        )
        .unwrap();
    emit(
        "land.pr",
        format!(
            r#"{{"project":"demo","kind":"task","task":"{}","number":8,"url":"https://github.com/o/r/pull/8","head":"hive/task/{}","base":"main","remote":"origin","to":"def456","opened":true}}"#,
            other.id, other.id
        ),
    );
    emit(
        "review.changes",
        r#"{"project":"demo","number":8,"url":"https://github.com/o/r/pull/8","note":"the footer test is missing","follow_up":"JOB-fix"}"#.into(),
    );
    let d = delivery_for(&s, &other.id).unwrap();
    assert_eq!(
        (
            d.state.as_str(),
            d.note.as_str(),
            d.follow_up.as_str(),
            d.can_merge
        ),
        (
            "changes_requested",
            "the footer test is missing",
            "JOB-fix",
            false
        )
    );
    emit(
        "review.failed",
        r#"{"project":"demo","number":8,"url":"https://github.com/o/r/pull/8","error":"gh pr merge: not mergeable"}"#.into(),
    );
    let d = delivery_for(&s, &other.id).unwrap();
    assert_eq!(
        (d.state.as_str(), d.note.as_str(), d.can_merge),
        ("review_failed", "gh pr merge: not mergeable", true)
    );
    assert_eq!(
        delivery_for(&s, &id).unwrap().state,
        "merged",
        "#7 keeps its own state"
    );

    // Old sheets' JSON without the review fields still reads.
    let old: TaskDelivery =
        serde_json::from_str(r#"{"state":"pr_open","number":3,"can_ask":false}"#).unwrap();
    assert_eq!(
        (old.state.as_str(), old.number, old.can_merge),
        ("pr_open", 3, false)
    );
}

#[test]
fn pr_states_list_the_projects_pull_requests_newest_first() {
    let _serial = crate::test_helpers::serial();
    let s = new_store();
    // Events are append-only, so each is written with its own time.
    let emit = |at: &str, action: &str, detail: &str| {
        hive_bus::emit_conn(&s.conn().unwrap(), at, "daemon", action, "demo", detail).unwrap();
    };
    // A task's pull request under review, a conversation's proposed as is,
    // one merged last week, one merged a month ago, one closed yesterday,
    // and the older landings' project-level pull request.
    emit(
        "2026-09-01T10:00:00Z",
        "land.pr",
        r#"{"project":"demo","kind":"task","task":"TASK-a","number":7,"url":"https://github.com/o/r/pull/7","head":"hive/task/TASK-a","base":"main","title":"Add the page","opened":true}"#,
    );
    emit(
        "2026-09-02T10:00:00Z",
        "review.queued",
        r#"{"project":"demo","number":7,"url":"https://github.com/o/r/pull/7","job":"JOB-rev","kind":"task","reasons":[]}"#,
    );
    emit(
        "2026-09-03T10:00:00Z",
        "land.pr",
        r#"{"project":"demo","kind":"proposed","conversation":"chat-1","number":8,"url":"https://github.com/o/r/pull/8","head":"hive/chat-chat-1","base":"main","title":"Chat: the footer","opened":true}"#,
    );
    emit(
        "2026-09-04T10:00:00Z",
        "review.owner",
        r#"{"project":"demo","number":8,"url":"https://github.com/o/r/pull/8","reasons":["no tests"],"note":"the change has no test"}"#,
    );
    emit(
        "2026-08-30T10:00:00Z",
        "land.pr",
        r#"{"project":"demo","kind":"job","job":"JOB-x","number":5,"url":"https://github.com/o/r/pull/5","head":"hive/job/JOB-x","base":"main","opened":true}"#,
    );
    emit(
        "2026-08-31T10:00:00Z",
        "land.merged",
        r#"{"project":"demo","kind":"job","job":"JOB-x","number":5,"url":"https://github.com/o/r/pull/5","head":"hive/job/JOB-x","base":"main"}"#,
    );
    emit(
        "2026-08-01T10:00:00Z",
        "land.pr",
        r#"{"project":"demo","kind":"task","task":"TASK-old","number":3,"url":"https://github.com/o/r/pull/3","head":"hive/task/TASK-old","base":"main","opened":true}"#,
    );
    emit(
        "2026-08-02T10:00:00Z",
        "land.merged",
        r#"{"project":"demo","kind":"task","task":"TASK-old","number":3,"url":"https://github.com/o/r/pull/3"}"#,
    );
    emit(
        "2026-09-05T10:00:00Z",
        "land.pr",
        r#"{"project":"demo","kind":"experiment","experiment":"EXP-1","number":9,"url":"https://github.com/o/r/pull/9","head":"hive/exp/EXP-1","base":"main","opened":true}"#,
    );
    emit(
        "2026-09-05T12:00:00Z",
        "land.pr-closed",
        r#"{"project":"demo","kind":"experiment","experiment":"EXP-1","number":9,"url":"https://github.com/o/r/pull/9"}"#,
    );
    emit(
        "2026-09-06T10:00:00Z",
        "land.pr",
        r#"{"project":"demo","remote":"origin","branch":"main","head":"hive/landed","base":"main","number":12,"url":"https://github.com/o/r/pull/12","commits":3,"opened":true}"#,
    );
    // Another project's pull request is not this project's.
    hive_bus::emit(
        &s,
        "daemon",
        "land.pr",
        "other",
        r#"{"project":"other","kind":"task","task":"TASK-o","number":1,"url":"https://github.com/o/q/pull/1","head":"hive/task/TASK-o","base":"main","opened":true}"#,
    )
    .unwrap();

    let prs = pr_states_for(&s, "demo").unwrap();
    let seen: Vec<(i64, &str, &str)> = prs
        .iter()
        .map(|p| (p.number, p.state.as_str(), p.at.as_str()))
        .collect();
    assert_eq!(
        seen,
        vec![
            (9, "closed", "2026-09-05T12:00:00Z"),
            (8, "needs_owner", "2026-09-04T10:00:00Z"),
            (7, "in_review", "2026-09-02T10:00:00Z"),
            (5, "merged", "2026-08-31T10:00:00Z"),
        ],
        "#3 settled a month ago and #12 is the older landings' head"
    );
    let chat = prs.iter().find(|p| p.number == 8).unwrap();
    assert_eq!(
        (
            chat.kind.as_str(),
            chat.conversation.as_str(),
            chat.head.as_str(),
            chat.title.as_str(),
            chat.can_merge
        ),
        (
            "proposed",
            "chat-1",
            "hive/chat-chat-1",
            "Chat: the footer",
            true
        )
    );
    assert_eq!(chat.reasons, ["no tests"]);
    assert_eq!(chat.note, "the change has no test");
    let job = prs.iter().find(|p| p.number == 5).unwrap();
    assert_eq!((job.kind.as_str(), job.job.as_str()), ("job", "JOB-x"));
    assert!(pr_states_for(&s, "nowhere").unwrap().is_empty());
}

// ---- manifest: the project's own .hive/hive.yaml and SKILL.md folders ----

use crate::manifest;

/// Writes `files` (path -> text) into the demo repo and commits them on
/// main; an empty text removes the file.
fn commit_files(dir: &str, files: &[(&str, &str)], message: &str) {
    let git = |args: &[&str]| {
        let mut full = vec!["-C", dir];
        full.extend_from_slice(args);
        hive_testutil::git(&full).unwrap();
    };
    for (path, text) in files {
        let full = Path::new(dir).join(path);
        if text.is_empty() {
            let _ = std::fs::remove_file(&full);
        } else {
            std::fs::create_dir_all(full.parent().unwrap()).unwrap();
            std::fs::write(&full, text).unwrap();
        }
    }
    git(&["add", "-A", "."]);
    git(&["commit", "-q", "--allow-empty", "-m", message]);
}

const MANIFEST_V1: &str = r#"
schedules:
  - name: deps-audit
    title: Audit the dependencies
    every: 1d
    at: "02:00"
    brief: Run the audit and fix what it names.
  - name: nightly-check
    kind: check
    script: .hive/automations/check.sh
    every: daily
    job_kind: improve
  - name: release-notes
    skill: release
    every: weekly
    tier: 0
    priority: 2
"#;

const SKILL_RELEASE: &str = "---\nname: release\ndescription: How to cut a release of this project\n---\n# Release\n\n1. Tag.\n2. Push.\n";

#[test]
fn manifest_parses_entries_and_names_what_is_wrong() {
    let m = manifest::parse(MANIFEST_V1).unwrap();
    assert_eq!(m.schedules.len(), 3);
    assert_eq!(m.schedules[0].at, "02:00");
    assert_eq!(m.schedules[0].tier, 1, "tier defaults to 1");
    assert_eq!(m.schedules[2].tier, 0);
    assert!(manifest::static_problems(&m).is_empty());
    assert_eq!(manifest::parse("").unwrap(), manifest::Manifest::default());
    assert_eq!(
        manifest::parse("# nothing yet\n").unwrap(),
        manifest::Manifest::default()
    );

    let err = manifest::parse("schedules:\n  - name: x\n    evry: 1d\n").unwrap_err();
    assert!(err.contains("evry"), "names the unknown key: {err}");
    let err = manifest::parse("schedules:\n  - name: x\n   every: [\n").unwrap_err();
    assert!(!err.is_empty());

    let m = manifest::parse(
        "schedules:\n  - name: Bad Name\n    every: 10m\n    at: \"09:00\"\n  - name: dup\n    every: 1d\n    brief: a\n  - name: dup\n    every: 1d\n    brief: b\n  - name: s\n    kind: check\n    every: 1d\n  - name: t\n    kind: task\n    every: 1d\n    skill: release\n    script: x.sh\n    tier: 2\n",
    )
    .unwrap();
    let problems = manifest::static_problems(&m);
    let text = problems.join("\n");
    assert!(
        text.contains("`Bad Name`: the name is not a slug"),
        "{text}"
    );
    assert!(
        text.contains("`Bad Name`: `at` needs a cadence of whole days"),
        "{text}"
    );
    assert!(text.contains("`Bad Name`: needs a `brief`"), "{text}");
    assert!(text.contains("`dup`: the name is used twice"), "{text}");
    assert!(text.contains("`s`: a check needs `script`"), "{text}");
    assert!(
        text.contains("`t`: `script` is for a check or a watch"),
        "{text}"
    );
    assert!(text.contains("`t`: tier 2 is not 0 or 1"), "{text}");
    assert_eq!(problems.len(), 7, "{text}");
}

#[test]
fn manifest_needs_take_a_list_or_one_string_and_name_a_bad_word() {
    let m = manifest::parse("needs: [Mac, xcode]\n").unwrap();
    assert_eq!(m.needs, Some(vec!["Mac".to_string(), "xcode".to_string()]));
    assert!(manifest::static_problems(&m).is_empty());
    let m = manifest::parse("needs: linux, arm64\n").unwrap();
    assert_eq!(m.needs, Some(vec!["linux, arm64".to_string()]));
    assert!(manifest::static_problems(&m).is_empty());
    assert_eq!(manifest::parse("schedules: []\n").unwrap().needs, None);
    let m = manifest::parse("needs: [macos, \"x/code\"]\n").unwrap();
    let problems = manifest::static_problems(&m);
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(problems[0].starts_with("needs: "), "{problems:?}");
    assert!(problems[0].contains("x/code"), "{problems:?}");
}

/// TASK-156 item 2: the brain's own `.hive/hive.yaml` says its work needs
/// macOS, so no code job of the brain is offered to a rented Linux machine
/// (where the check was red and no work landed) and nobody marks jobs by
/// hand. The file is read from the tree the test runs in, as the daemon
/// reads it from the default branch.
#[test]
fn the_brains_own_manifest_says_its_work_needs_macos() {
    let manifest = hive_testutil::manifest_dir(env!("CARGO_MANIFEST_DIR"));
    let root = manifest
        .parent()
        .and_then(Path::parent)
        .expect("the workspace root holds crates/");
    let path = root.join(manifest::MANIFEST_PATHS[0]);
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("{path:?}: {e}; the brain says what it needs there"));
    let m = manifest::parse(&text).unwrap_or_else(|e| panic!("{path:?}: {e}"));
    assert!(
        manifest::static_problems(&m).is_empty(),
        "{:?}",
        manifest::static_problems(&m)
    );
    let needs = hive_store::needs::canonical(&m.needs.unwrap_or_default().join(",")).unwrap();
    assert_eq!(needs, "macos", "{path:?}");
    let linux = hive_store::needs::caps_of("linux", "amd64", "");
    assert!(!hive_store::needs::met(&needs, &linux));
    // The way back says to write the empty list: a file without the key
    // leaves the stored needs alone (`sync_needs`), so dropping the line
    // would keep the brain on macOS (review of PR 295, item 1).
    assert!(text.contains("`needs: []`"), "{text}");
    assert!(!text.contains("Drop it"), "{text}");
    assert_eq!(
        manifest::parse(&text.replace("needs: macos", "needs: []"))
            .unwrap()
            .needs,
        Some(Vec::new()),
        "the comment's own words parse as the empty list"
    );
}

#[test]
fn manifest_sync_sets_the_project_needs_and_clears_them_on_an_empty_list() {
    let _serial = crate::test_helpers::serial();
    let t = new_store();
    let s = &t;
    let dir = script_repo(s);
    let project_needs = || -> String {
        s.conn()
            .unwrap()
            .query_row("SELECT needs FROM projects WHERE slug = 'demo'", [], |r| {
                r.get(0)
            })
            .unwrap()
    };
    let (job, _) = hive_board::add_job(
        s,
        hive_board::JobInput {
            project: "demo".into(),
            kind: "task".into(),
            title: "Waits for a Mac".into(),
            brief: "b".into(),
            tier: 1,
            priority: 5,
            source: "test:needs".into(),
            created_by: "human".into(),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(job.needs, "");

    commit_files(
        &dir,
        &[(".hive/hive.yaml", "needs: [Mac, xcode]\n")],
        "needs",
    );
    let first = manifest::sync(s, "demo", "daemon", false).unwrap().unwrap();
    assert!(!first.skipped, "{}", first.line());
    assert_eq!(first.needs.as_deref(), Some("macos,xcode"));
    assert!(
        first.line().contains("needs macos,xcode"),
        "{}",
        first.line()
    );
    assert_eq!(project_needs(), "macos,xcode");
    assert_eq!(
        hive_board::job_by_id(s, &job.id).unwrap().unwrap().needs,
        "macos,xcode",
        "the queued job follows its project"
    );

    // Unchanged words: nothing to report.
    commit_files(
        &dir,
        &[(".hive/hive.yaml", "needs: macos, xcode\n")],
        "same words, one string",
    );
    let again = manifest::sync(s, "demo", "daemon", false).unwrap().unwrap();
    assert_eq!(again.needs, None, "{}", again.line());
    assert_eq!(project_needs(), "macos,xcode");

    // A bad word is a problem and leaves the needs as they were.
    commit_files(&dir, &[(".hive/hive.yaml", "needs: [\"x/code\"]\n")], "bad");
    let bad = manifest::sync(s, "demo", "daemon", false).unwrap().unwrap();
    assert!(
        bad.problems.iter().any(|p| p.contains("x/code")),
        "{:?}",
        bad.problems
    );
    assert_eq!(project_needs(), "macos,xcode");

    // An empty list clears them; a file without the key leaves them alone.
    commit_files(&dir, &[(".hive/hive.yaml", "needs: []\n")], "clear");
    let cleared = manifest::sync(s, "demo", "daemon", false).unwrap().unwrap();
    assert_eq!(cleared.needs.as_deref(), Some(""));
    assert!(
        cleared.line().contains("needs cleared"),
        "{}",
        cleared.line()
    );
    assert_eq!(project_needs(), "");
    assert_eq!(
        hive_board::job_by_id(s, &job.id).unwrap().unwrap().needs,
        ""
    );
    hive_board::set_project_needs(s, "demo", "linux", "human").unwrap();
    commit_files(&dir, &[(".hive/hive.yaml", "schedules: []\n")], "no key");
    let none = manifest::sync(s, "demo", "daemon", false).unwrap().unwrap();
    assert_eq!(none.needs, None, "{}", none.line());
    assert_eq!(project_needs(), "linux");
}

#[test]
fn manifest_sync_adds_updates_pauses_and_ends_schedules_and_imports_skills() {
    let _serial = crate::test_helpers::serial();
    let t = new_store();
    let s = &t;
    let dir = script_repo(s);
    commit_files(
        &dir,
        &[
            (".hive/hive.yaml", MANIFEST_V1),
            (".hive/skills/release/SKILL.md", SKILL_RELEASE),
            (".hive/skills/release/checklist.md", "- changelog\n"),
            (
                ".claude/skills/triage/SKILL.md",
                "# Triage\n\nRead the failing test first.\n",
            ),
            (
                ".claude/skills/release/SKILL.md",
                "# Shadowed\n\nnever loaded\n",
            ),
        ],
        "hive file",
    );

    let first = manifest::sync(s, "demo", "daemon", false).unwrap().unwrap();
    assert!(!first.skipped);
    assert_eq!(first.path, ".hive/hive.yaml");
    assert_eq!(first.schedules.added, 3, "{}", first.line());
    assert_eq!(first.skills.added, 2, "{}", first.line());
    assert_eq!(
        first.problems,
        vec![
            "skill .claude/skills/release/SKILL.md: .hive/skills/release/SKILL.md already gives the skill release; the first folder wins".to_string()
        ]
    );
    let release = s.skill("release").unwrap();
    assert_eq!(release.project, "demo");
    assert_eq!(release.origin, "repo:.hive/skills/release/SKILL.md");
    assert_eq!(release.description, "How to cut a release of this project");
    assert!(release.body.starts_with("# Release"), "{}", release.body);
    assert!(
        release.body.contains("Support files beside this SKILL.md")
            && release.body.contains("checklist.md")
    );
    let triage = s.skill("triage").unwrap();
    assert_eq!(triage.description, "Read the failing test first.");

    let rows = schedules::list(s, "demo", "").unwrap();
    assert_eq!(rows.len(), 3);
    let by_name = |name: &str| {
        rows.iter()
            .find(|r| r.origin == manifest::origin_of(".hive/hive.yaml", name))
            .cloned()
            .unwrap_or_else(|| panic!("no schedule {name}: {rows:?}"))
    };
    let deps = by_name("deps-audit");
    assert_eq!(
        (
            deps.title.as_str(),
            deps.at_time.as_str(),
            deps.every_minutes
        ),
        ("Audit the dependencies", "02:00", 1440)
    );
    assert!(deps.from_repo());
    let check = by_name("nightly-check");
    assert_eq!(
        (
            check.kind.as_str(),
            check.script.as_str(),
            check.job_kind.as_str()
        ),
        ("check", ".hive/automations/check.sh", "improve")
    );
    let notes = by_name("release-notes");
    assert_eq!(
        (
            notes.skill.as_str(),
            notes.tier,
            notes.priority,
            notes.title.as_str()
        ),
        ("release", 0, 2, "release-notes")
    );
    let brief = schedules::job_brief(&notes, 1);
    assert!(
        brief.starts_with("Load the skill `release` first"),
        "{brief}"
    );
    assert!(brief.contains("it is the whole brief"), "{brief}");
    let st = manifest::status(s, "demo").unwrap().unwrap();
    assert_eq!(
        st.schedules,
        vec!["deps-audit", "nightly-check", "release-notes"]
    );
    assert_eq!(st.skills, vec!["release", "triage"]);
    assert_eq!(events(s, "manifest.synced").len(), 1);

    // Nothing changed: no reads, no writes, no event.
    let again = manifest::sync(s, "demo", "daemon", false).unwrap().unwrap();
    assert!(again.skipped, "{}", again.line());
    assert_eq!(events(s, "manifest.synced").len(), 1);
    assert_eq!(events(s, "schedule.updated").len(), 0);

    // The owner pauses one by hand; an unrelated commit must not undo it.
    schedules::pause(s, &deps.id, "holiday", hive_store::HUMAN_AGENT).unwrap();
    commit_files(&dir, &[("README.md", "# Demo\n")], "readme");
    let third = manifest::sync(s, "demo", "daemon", false).unwrap().unwrap();
    assert!(
        third.skipped,
        "a commit outside the trees changes nothing: {}",
        third.line()
    );

    // The file changes: one entry edited, one paused, one removed, one new;
    // a skill edited, one removed.
    let v2 = r#"
schedules:
  - name: deps-audit
    title: Audit the dependencies
    every: 2d
    at: "03:30"
    brief: Run the audit and fix what it names.
  - name: nightly-check
    kind: check
    script: .hive/automations/check.sh
    every: daily
    job_kind: improve
    paused: true
  - name: tidy
    kind: clean
    every: weekly
    brief: Remove what nobody uses.
"#;
    commit_files(
        &dir,
        &[
            (".hive/hive.yaml", v2),
            (
                ".hive/skills/release/SKILL.md",
                "---\nname: release\ndescription: How to cut a release\n---\n# Release\n\n1. Tag.\n2. Push.\n3. Announce.\n",
            ),
            (".claude/skills/triage/SKILL.md", ""),
            (".claude/skills/release/SKILL.md", ""),
        ],
        "v2",
    );
    let fourth = manifest::sync(s, "demo", "daemon", false).unwrap().unwrap();
    assert!(!fourth.skipped);
    assert!(fourth.problems.is_empty(), "{:?}", fourth.problems);
    assert_eq!(
        (
            fourth.schedules.added,
            fourth.schedules.updated,
            fourth.schedules.kept,
            fourth.schedules.paused,
            fourth.schedules.removed
        ),
        (1, 1, 1, 1, 1),
        "{}",
        fourth.line()
    );
    assert_eq!(
        (fourth.skills.updated, fourth.skills.removed),
        (1, 1),
        "{}",
        fourth.line()
    );
    let deps2 = schedules::get(s, &deps.id).unwrap();
    assert_eq!(
        (
            deps2.every_minutes,
            deps2.at_time.as_str(),
            deps2.status.as_str(),
            deps2.note.as_str()
        ),
        (2880, "03:30", "paused", "holiday")
    );
    assert_eq!(events(s, "schedule.updated").len(), 1);
    let d = detail(&events(s, "schedule.updated")[0]);
    assert_eq!(d["changed"], serde_json::json!(["every", "at"]));
    let check2 = schedules::get(s, &check.id).unwrap();
    assert_eq!(
        (check2.status.as_str(), check2.note.as_str()),
        ("paused", manifest::PAUSED_NOTE)
    );
    let notes2 = schedules::get(s, &notes.id).unwrap();
    assert_eq!(
        (notes2.status.as_str(), notes2.note.as_str()),
        ("ended", manifest::ENDED_NOTE)
    );
    assert_eq!(s.skill("triage").unwrap().status, "disabled");
    assert!(s.skill("release").unwrap().body.contains("3. Announce."));
    assert_eq!(
        s.skill("release").unwrap().description,
        "How to cut a release"
    );

    // Un-pausing in the file resumes the file's pause; the owner's stays.
    let v3 = v2.replace("    paused: true\n", "");
    commit_files(&dir, &[(".hive/hive.yaml", &v3)], "v3");
    let fifth = manifest::sync(s, "demo", "daemon", false).unwrap().unwrap();
    assert_eq!(
        (fifth.schedules.resumed, fifth.schedules.kept),
        (1, 3),
        "{}",
        fifth.line()
    );
    assert_eq!(schedules::get(s, &check.id).unwrap().status, "active");
    assert_eq!(schedules::get(s, &deps.id).unwrap().status, "paused");

    // A broken file keeps every schedule as it is and says so.
    commit_files(
        &dir,
        &[(
            ".hive/hive.yaml",
            "schedules:\n  - name: tidy\n    evry: 1d\n",
        )],
        "typo",
    );
    let sixth = manifest::sync(s, "demo", "daemon", false).unwrap().unwrap();
    assert_eq!(sixth.problems.len(), 1, "{:?}", sixth.problems);
    assert!(
        sixth.problems[0].contains("could not be read, so its schedules stay as they were")
            && sixth.problems[0].contains("evry"),
        "{}",
        sixth.problems[0]
    );
    assert_eq!(sixth.schedules, manifest::Counts::default());
    assert_eq!(schedules::list(s, "demo", "active").unwrap().len(), 2);
    assert!(!sixth.had_problems);
    // Fixing it clears the problem; the daemon sees the transition.
    commit_files(&dir, &[(".hive/hive.yaml", &v3)], "fixed");
    let seventh = manifest::sync(s, "demo", "daemon", false).unwrap().unwrap();
    assert!(
        seventh.problems.is_empty() && seventh.had_problems,
        "{}",
        seventh.line()
    );

    // Removing the file ends what it kept; a forced sync of the same tree runs again.
    commit_files(&dir, &[(".hive/hive.yaml", "")], "drop");
    let eighth = manifest::sync(s, "demo", "daemon", false).unwrap().unwrap();
    assert_eq!(eighth.schedules.removed, 3, "{}", eighth.line());
    assert!(eighth.path.is_empty());
    assert!(
        schedules::list(s, "demo", "")
            .unwrap()
            .iter()
            .all(|r| r.status == "ended")
    );
    let forced = manifest::sync(s, "demo", "daemon", true).unwrap().unwrap();
    assert!(!forced.skipped);
}

#[test]
fn manifest_parse_automation_reads_one_entry_named_by_its_file() {
    let e = manifest::parse_automation(
        "deps-audit",
        "title: Audit\nevery: 1d\nat: \"02:00\"\nbrief: Audit.\n",
    )
    .unwrap();
    assert_eq!(
        (
            e.name.as_str(),
            e.title.as_str(),
            e.every.as_str(),
            e.at.as_str()
        ),
        ("deps-audit", "Audit", "1d", "02:00")
    );
    // The key may repeat the file's name, and nothing else.
    assert_eq!(
        manifest::parse_automation("deps-audit", "name: deps-audit\nevery: 1d\n")
            .unwrap()
            .name,
        "deps-audit"
    );
    let err = manifest::parse_automation("deps-audit", "name: other\nevery: 1d\n").unwrap_err();
    assert!(
        err.contains("`name: other` does not match the file name deps-audit"),
        "{err}"
    );
    let err = manifest::parse_automation("x", MANIFEST_V1).unwrap_err();
    assert!(err.contains("one automation per file"), "{err}");
    assert_eq!(
        manifest::parse_automation("x", "\n").unwrap(),
        manifest::Entry {
            name: "x".to_string(),
            ..manifest::Entry::default()
        }
    );
    assert_eq!(
        manifest::automation_path("deps-audit"),
        ".hive/automations/deps-audit.yaml"
    );
    assert_eq!(
        manifest::automation_stem(".hive/automations/deps-audit.yaml"),
        Some("deps-audit")
    );
    assert_eq!(
        manifest::automation_stem(".hive/automations/deps-audit.yml"),
        Some("deps-audit")
    );
    for other in [
        ".hive/automations/README.md",
        ".hive/automations/.yaml",
        ".hive/automations/sub/x.yaml",
        ".hive/automations",
        ".hive/hive.yaml",
    ] {
        assert_eq!(manifest::automation_stem(other), None, "{other}");
    }
    assert_eq!(
        manifest::origin_parts("repo:.hive/automations/deps-audit.yaml#deps-audit"),
        Some((".hive/automations/deps-audit.yaml", "deps-audit"))
    );
    assert_eq!(manifest::origin_parts("human"), None);
}

#[test]
fn manifest_sync_reads_one_file_per_automation_beside_the_list() {
    let _serial = crate::test_helpers::serial();
    let t = new_store();
    let s = &t;
    let dir = script_repo(s);
    const DEPS: &str = "title: Audit the dependencies\nevery: 1d\nat: \"02:00\"\nbrief: Run the audit and fix what it names.\n";
    const CHECK: &str =
        "kind: check\nscript: .hive/automations/check.sh\nevery: daily\njob_kind: improve\n";
    const TIDY_LIST: &str = "schedules:\n  - name: tidy\n    kind: clean\n    every: weekly\n    brief: Remove what nobody uses.\n";
    const TIDY_FILE: &str = "kind: clean\nevery: weekly\nbrief: Remove what nobody uses.\n";
    commit_files(
        &dir,
        &[
            (".hive/hive.yaml", TIDY_LIST),
            (".hive/automations/deps-audit.yaml", DEPS),
            (".hive/automations/nightly-check.yml", CHECK),
            (".hive/automations/Bad Name.yaml", "every: 1d\n"),
            (".hive/automations/notes.txt", "not an automation\n"),
            (".hive/automations/nested/x.yaml", "every: 1d\n"),
        ],
        "automations",
    );

    // The list and the folder together: one schedule per entry, the
    // folder's files in name order, a file that is not a slug reported.
    let first = manifest::sync(s, "demo", "daemon", false).unwrap().unwrap();
    assert_eq!(first.path, ".hive/hive.yaml");
    assert_eq!(
        first.files,
        vec![
            ".hive/automations/Bad Name.yaml",
            ".hive/automations/deps-audit.yaml",
            ".hive/automations/nightly-check.yml",
        ]
    );
    assert_eq!(first.schedules.added, 3, "{}", first.line());
    assert_eq!(
        first.problems,
        vec![
            ".hive/automations/Bad Name.yaml: the file name is the automation's name and must be a slug (lowercase letters, digits and dashes)".to_string()
        ]
    );
    assert!(
        first
            .line()
            .contains(".hive/hive.yaml and 3 files in .hive/automations/ at"),
        "{}",
        first.line()
    );
    assert_eq!(first.source(), ".hive/hive.yaml");
    let rows = schedules::list(s, "demo", "").unwrap();
    let by_origin = |origin: &str| {
        rows.iter()
            .find(|r| r.origin == origin)
            .cloned()
            .unwrap_or_else(|| panic!("no schedule from {origin}: {rows:?}"))
    };
    let deps = by_origin("repo:.hive/automations/deps-audit.yaml#deps-audit");
    assert_eq!(
        (
            deps.title.as_str(),
            deps.at_time.as_str(),
            deps.every_minutes
        ),
        ("Audit the dependencies", "02:00", 1440)
    );
    let check = by_origin("repo:.hive/automations/nightly-check.yml#nightly-check");
    assert_eq!(
        (check.kind.as_str(), check.script.as_str()),
        ("check", ".hive/automations/check.sh")
    );
    let tidy = by_origin("repo:.hive/hive.yaml#tidy");
    assert_eq!(tidy.kind, "clean");
    let st = manifest::status(s, "demo").unwrap().unwrap();
    assert_eq!(st.files, first.files);
    assert_eq!(st.schedules, vec!["tidy", "deps-audit", "nightly-check"]);
    let d = detail(&events(s, "manifest.synced")[0]);
    assert_eq!(d["files"], serde_json::json!(first.files));

    // A `.yml` twin is reported and the `.yaml` is still the one read; a
    // name in both the list and a file is held until one of them goes.
    commit_files(
        &dir,
        &[
            (".hive/automations/deps-audit.yml", "every: 3d\n"),
            (".hive/automations/tidy.yaml", "kind: clean\nevery: daily\n"),
        ],
        "twins",
    );
    let second = manifest::sync(s, "demo", "daemon", false).unwrap().unwrap();
    assert_eq!(
        second.problems,
        vec![
            ".hive/automations/Bad Name.yaml: the file name is the automation's name and must be a slug (lowercase letters, digits and dashes)".to_string(),
            "both .hive/automations/deps-audit.yaml and .hive/automations/deps-audit.yml exist; .hive/automations/deps-audit.yaml is read, remove the other".to_string(),
            "schedule `tidy`: named in both .hive/hive.yaml and .hive/automations/tidy.yaml; keep one of them".to_string(),
        ]
    );
    assert_eq!(
        (
            second.schedules.kept,
            second.schedules.updated,
            second.schedules.removed
        ),
        (2, 0, 0),
        "{}",
        second.line()
    );
    assert_eq!(schedules::get(s, &deps.id).unwrap().every_minutes, 1440);
    let tidy2 = schedules::get(s, &tidy.id).unwrap();
    assert_eq!(
        (tidy2.status.as_str(), tidy2.every_minutes),
        ("active", 10080)
    );
    assert_eq!(tidy2.origin, "repo:.hive/hive.yaml#tidy");

    // The list lets go of the name: the file takes the row over, and its
    // origin moves with it.
    commit_files(
        &dir,
        &[
            (".hive/hive.yaml", "schedules: []\n"),
            (".hive/automations/deps-audit.yml", ""),
            (".hive/automations/tidy.yaml", TIDY_FILE),
        ],
        "moved",
    );
    let third = manifest::sync(s, "demo", "daemon", false).unwrap().unwrap();
    assert_eq!(third.problems.len(), 1, "{}", third.line());
    assert_eq!(
        (
            third.schedules.kept,
            third.schedules.updated,
            third.schedules.added,
            third.schedules.removed
        ),
        (2, 1, 0, 0),
        "{}",
        third.line()
    );
    let tidy3 = schedules::get(s, &tidy.id).unwrap();
    assert_eq!(tidy3.origin, "repo:.hive/automations/tidy.yaml#tidy");
    assert_eq!(
        (tidy3.status.as_str(), tidy3.every_minutes),
        ("active", 10080)
    );
    let updated = events(s, "schedule.updated");
    assert_eq!(updated.len(), 1);
    assert_eq!(
        detail(&updated[0])["changed"],
        serde_json::json!(["origin"])
    );
    assert_eq!(
        manifest::status(s, "demo").unwrap().unwrap().schedules,
        vec!["deps-audit", "nightly-check", "tidy"]
    );

    // A file that does not read holds its own row and nothing else.
    commit_files(
        &dir,
        &[(
            ".hive/automations/nightly-check.yml",
            "kind: check\nevry: daily\n",
        )],
        "typo",
    );
    let fourth = manifest::sync(s, "demo", "daemon", false).unwrap().unwrap();
    assert!(
        fourth.problems.iter().any(|p| p
            .starts_with(".hive/automations/nightly-check.yml could not be read, so its schedule stays as it was:")
            && p.contains("evry")),
        "{:?}",
        fourth.problems
    );
    assert_eq!(fourth.schedules.kept, 2, "{}", fourth.line());
    assert_eq!(schedules::get(s, &check.id).unwrap().status, "active");

    // Removing files ends what they kept; without a list file the folder
    // is the source, and the rest stays.
    commit_files(
        &dir,
        &[
            (".hive/hive.yaml", ""),
            (".hive/automations/deps-audit.yaml", ""),
            (".hive/automations/nightly-check.yml", ""),
            (".hive/automations/Bad Name.yaml", ""),
        ],
        "fewer",
    );
    let fifth = manifest::sync(s, "demo", "daemon", false).unwrap().unwrap();
    assert!(fifth.path.is_empty());
    assert_eq!(fifth.files, vec![".hive/automations/tidy.yaml"]);
    assert_eq!(fifth.source(), ".hive/automations/");
    assert!(fifth.problems.is_empty(), "{:?}", fifth.problems);
    assert_eq!(
        (fifth.schedules.kept, fifth.schedules.removed),
        (1, 2),
        "{}",
        fifth.line()
    );
    assert!(
        fifth.line().contains("1 file in .hive/automations/ at"),
        "{}",
        fifth.line()
    );
    let deps5 = schedules::get(s, &deps.id).unwrap();
    assert_eq!(
        (deps5.status.as_str(), deps5.note.as_str()),
        ("ended", manifest::ENDED_NOTE)
    );
    assert_eq!(schedules::get(s, &check.id).unwrap().status, "ended");
    assert_eq!(schedules::get(s, &tidy.id).unwrap().status, "active");
    let sixth = manifest::sync(s, "demo", "daemon", false).unwrap().unwrap();
    assert!(sixth.skipped, "{}", sixth.line());
}

/// A repository set up before the rename keeps its Hive files under
/// `.pulse/`. They are read from there as they are, beside whatever the
/// repository has since put under `.hive/`.
#[test]
fn manifest_sync_reads_the_folder_from_before_the_rename() {
    let _serial = crate::test_helpers::serial();
    let t = new_store();
    let s = &t;
    let dir = script_repo(s);
    const WATCH: &str = "title: Daily status check\nkind: watch\nscript: .pulse/automations/evaluation-sync.sh\nevery: daily\nat: \"14:00\"\ntier: 0\nbrief: Follow the skill bamf-data-sync.\n";
    const CATALOGUE: &str = "kind: watch\nscript: .hive/automations/watch.sh\nevery: daily\nbrief: Sync the catalogue.\n";
    const SKILL: &str = "---\nname: bamf-data-sync\ndescription: How to sync the data\n---\n# Sync\n\nRun the script.\n";

    // A repository without the older folder keeps the fingerprint it had
    // before that folder was read, so the update alone re-reads nothing.
    let old_way = hive_testutil::git(&[
        "-C",
        &dir,
        "ls-tree",
        "main",
        "--",
        ".hive",
        ".claude/skills",
        ".github/skills",
        ".agents/skills",
    ])
    .unwrap();
    {
        use sha2::Digest;
        assert_eq!(
            manifest::fingerprint(&dir, "main").unwrap(),
            hex::encode(sha2::Sha256::digest(old_way.as_bytes()))
        );
    }
    let before = manifest::sync(s, "demo", "daemon", false).unwrap().unwrap();
    assert!(before.files.is_empty() && before.path.is_empty());

    commit_files(
        &dir,
        &[
            (".pulse/automations/evaluation-sync.yaml", WATCH),
            (
                ".pulse/automations/evaluation-sync.sh",
                "#!/bin/sh\nexit 0\n",
            ),
            (".pulse/skills/bamf-data-sync/SKILL.md", SKILL),
            (".hive/automations/catalogue.yaml", CATALOGUE),
        ],
        "both folders",
    );
    let first = manifest::sync(s, "demo", "daemon", false).unwrap().unwrap();
    assert!(
        !first.skipped,
        "the older folder is part of the fingerprint"
    );
    assert_eq!(
        first.files,
        vec![
            ".hive/automations/catalogue.yaml",
            ".pulse/automations/evaluation-sync.yaml",
        ]
    );
    assert!(first.problems.is_empty(), "{:?}", first.problems);
    assert_eq!(
        (first.schedules.added, first.skills.added),
        (2, 1),
        "{}",
        first.line()
    );
    assert!(
        first
            .line()
            .contains("1 file in .hive/automations/ and 1 file in .pulse/automations/ at"),
        "{}",
        first.line()
    );
    assert_eq!(first.source(), ".hive/automations/ and .pulse/automations/");
    let rows = schedules::list(s, "demo", "").unwrap();
    let watch = rows
        .iter()
        .find(|r| r.origin == "repo:.pulse/automations/evaluation-sync.yaml#evaluation-sync")
        .cloned()
        .unwrap_or_else(|| panic!("{rows:?}"));
    assert_eq!(
        (
            watch.kind.as_str(),
            watch.script.as_str(),
            watch.at_time.as_str(),
            watch.status.as_str()
        ),
        (
            "watch",
            ".pulse/automations/evaluation-sync.sh",
            "14:00",
            "active"
        )
    );
    assert!(
        !watch.script_outside(),
        "a script under the older folder is in its place"
    );
    let skill = s.skill_in("demo", "bamf-data-sync").unwrap().unwrap();
    assert_eq!(
        (skill.origin.as_str(), skill.status.as_str()),
        ("repo:.pulse/skills/bamf-data-sync/SKILL.md", "enabled")
    );

    // The same name under both folders: `.hive/` is the one read, the
    // other is reported, and the schedule is the row it was.
    commit_files(
        &dir,
        &[
            (
                ".hive/automations/evaluation-sync.yaml",
                "kind: watch\nscript: .pulse/automations/evaluation-sync.sh\nevery: weekly\nbrief: Follow the skill.\n",
            ),
            (".hive/skills/bamf-data-sync/SKILL.md", SKILL),
        ],
        "twins",
    );
    let second = manifest::sync(s, "demo", "daemon", false).unwrap().unwrap();
    assert_eq!(
        second.problems,
        vec![
            "skill .pulse/skills/bamf-data-sync/SKILL.md: .hive/skills/bamf-data-sync/SKILL.md already gives the skill bamf-data-sync; the first folder wins".to_string(),
            "both .hive/automations/evaluation-sync.yaml and .pulse/automations/evaluation-sync.yaml exist; .hive/automations/evaluation-sync.yaml is read, remove the other".to_string(),
        ]
    );
    let moved = schedules::get(s, &watch.id).unwrap();
    assert_eq!(
        (
            moved.origin.as_str(),
            moved.every_minutes,
            moved.status.as_str()
        ),
        (
            "repo:.hive/automations/evaluation-sync.yaml#evaluation-sync",
            10080,
            "active"
        )
    );
    assert_eq!(
        s.skill_in("demo", "bamf-data-sync")
            .unwrap()
            .unwrap()
            .origin,
        "repo:.hive/skills/bamf-data-sync/SKILL.md"
    );

    // The list file under its older name is read while it is the only
    // one, and reported once the current one is there too.
    commit_files(
        &dir,
        &[(
            ".pulse/pulse.yaml",
            "schedules:\n  - name: tidy\n    kind: clean\n    every: weekly\n    brief: Remove what nobody uses.\n",
        )],
        "older list",
    );
    let third = manifest::sync(s, "demo", "daemon", false).unwrap().unwrap();
    assert_eq!(third.path, ".pulse/pulse.yaml");
    assert_eq!(third.schedules.added, 1, "{}", third.line());
    let tidy = schedules::list(s, "demo", "")
        .unwrap()
        .into_iter()
        .find(|r| r.origin == "repo:.pulse/pulse.yaml#tidy")
        .unwrap();
    commit_files(
        &dir,
        &[(".hive/hive.yaml", "schedules: []\n")],
        "newer list",
    );
    let fourth = manifest::sync(s, "demo", "daemon", false).unwrap().unwrap();
    assert_eq!(fourth.path, ".hive/hive.yaml");
    assert!(
        fourth.problems.contains(
            &"both .hive/hive.yaml and .pulse/pulse.yaml exist; .hive/hive.yaml is read, remove the other"
                .to_string()
        ),
        "{:?}",
        fourth.problems
    );
    assert_eq!(schedules::get(s, &tidy.id).unwrap().status, "ended");
}

/// `hive manifest check` with no path reads a working copy the way the
/// daemon reads the branch: the first list file present, then both
/// automation folders.
#[test]
fn manifest_check_finds_the_working_copy_files_of_both_folders() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    assert_eq!(
        crate::commands::working_copy_files(root),
        (Vec::<&str>::new(), Vec::<String>::new())
    );
    for (path, text) in [
        (".pulse/pulse.yaml", "schedules: []\n"),
        (".pulse/automations/b.yaml", "every: 1d\n"),
        (".pulse/automations/b.sh", "exit 0\n"),
        (".hive/automations/z.yml", "every: 1d\n"),
        (".hive/automations/a.yaml", "every: 1d\n"),
        (".hive/automations/nested/x.yaml", "every: 1d\n"),
    ] {
        let full = root.join(path);
        std::fs::create_dir_all(full.parent().unwrap()).unwrap();
        std::fs::write(full, text).unwrap();
    }
    let (found, paths) = crate::commands::working_copy_files(root);
    assert_eq!(found, vec![".pulse/pulse.yaml"]);
    assert_eq!(
        paths,
        vec![
            ".pulse/pulse.yaml",
            ".hive/automations/a.yaml",
            ".hive/automations/z.yml",
            ".pulse/automations/b.yaml",
        ]
    );
    std::fs::write(root.join(".hive/hive.yaml"), "schedules: []\n").unwrap();
    let (found, paths) = crate::commands::working_copy_files(root);
    assert_eq!(found, vec![".hive/hive.yaml", ".pulse/pulse.yaml"]);
    assert_eq!(paths[0], ".hive/hive.yaml");
    assert_eq!(paths.len(), 4);
}

#[test]
fn manifest_entry_with_a_problem_keeps_its_row_and_a_taken_skill_name_is_reported() {
    let _serial = crate::test_helpers::serial();
    let t = new_store();
    let s = &t;
    let dir = script_repo(s);
    s.add_skill(
        "demo-lead",
        hive_store::SkillInput {
            name: "release".into(),
            project: String::new(),
            description: "The owner's own release recipe".into(),
            body: "# Mine\n".into(),
            origin: String::new(),
        },
    )
    .unwrap();
    commit_files(
        &dir,
        &[
            (
                ".hive/hive.yaml",
                "schedules:\n  - name: audit\n    every: 1d\n    brief: Audit.\n",
            ),
            (".hive/skills/release/SKILL.md", SKILL_RELEASE),
        ],
        "v1",
    );
    let first = manifest::sync(s, "demo", "daemon", false).unwrap().unwrap();
    assert_eq!(first.schedules.added, 1);
    assert_eq!(first.skills, manifest::Counts::default());
    assert_eq!(first.problems.len(), 1, "{:?}", first.problems);
    assert!(
        first.problems[0].contains("SKILL-001 already uses the name release")
            && first.problems[0].contains("added for every project by demo-lead"),
        "{}",
        first.problems[0]
    );
    assert_eq!(s.skill("release").unwrap().body, "# Mine");

    // The entry goes bad (a script that is not on main): its row stays active.
    commit_files(
        &dir,
        &[(
            ".hive/hive.yaml",
            "schedules:\n  - name: audit\n    kind: check\n    script: .hive/automations/missing.sh\n    every: 1d\n",
        )],
        "v2",
    );
    let second = manifest::sync(s, "demo", "daemon", false).unwrap().unwrap();
    assert_eq!(
        second.schedules,
        manifest::Counts::default(),
        "{}",
        second.line()
    );
    let row = &schedules::list(s, "demo", "active").unwrap()[0];
    assert_eq!((row.kind.as_str(), row.brief.as_str()), ("task", "Audit."));
    assert!(
        second.problems.iter().any(|p| p
            .contains("schedule `audit`: No file \".hive/automations/missing.sh\" on main")
            && p.contains("stays as it was")),
        "{:?}",
        second.problems
    );

    // A schedule for a skill nobody has is refused with the way out.
    commit_files(
        &dir,
        &[(
            ".hive/hive.yaml",
            "schedules:\n  - name: audit\n    every: 1d\n    brief: Audit.\n  - name: notes\n    every: 1d\n    skill: nothing-here\n",
        )],
        "v3",
    );
    let third = manifest::sync(s, "demo", "daemon", false).unwrap().unwrap();
    assert_eq!(
        (third.schedules.kept, third.schedules.added),
        (1, 0),
        "{}",
        third.line()
    );
    assert!(
        third
            .problems
            .iter()
            .any(|p| p.contains("schedule `notes`: No enabled skill \"nothing-here\" for demo")),
        "{:?}",
        third.problems
    );
    // The hand-set schedule is untouched by the file.
    let (mine, _) = schedules::add_checked(s, sched_input("1d")).unwrap();
    commit_files(&dir, &[(".hive/hive.yaml", "")], "drop");
    let fourth = manifest::sync(s, "demo", "daemon", false).unwrap().unwrap();
    assert_eq!(fourth.schedules.removed, 1);
    assert_eq!(schedules::get(s, &mine.id).unwrap().status, "active");
}

#[test]
fn two_projects_each_keep_a_repository_skill_of_the_same_name() {
    // Repositories copy skill folders from each other: the first live sync
    // met `office-hours` in two of them and refused the second.
    let _serial = crate::test_helpers::serial();
    let t = new_store();
    let s = &t;
    let demo = script_repo(s);
    let other = Path::new(&s.home).join("other-repo");
    std::fs::create_dir_all(&other).unwrap();
    let other = other.display().to_string();
    for args in [
        vec!["init", "-q", "-b", "main"],
        vec!["config", "user.email", "t@example.com"],
        vec!["config", "user.name", "t"],
    ] {
        let mut full = vec!["-C", other.as_str()];
        full.extend_from_slice(&args);
        hive_testutil::git(&full).unwrap();
    }
    s.conn()
        .unwrap()
        .execute(
            "INSERT INTO projects (slug, name, path, default_branch, added_at) VALUES ('other', 'Other', ?, 'main', ?)",
            params![other, s.now()],
        )
        .unwrap();
    commit_files(
        &demo,
        &[(".hive/skills/release/SKILL.md", SKILL_RELEASE)],
        "v1",
    );
    commit_files(
        &other,
        &[(
            ".github/skills/release/SKILL.md",
            "---\nname: release\ndescription: The other project's release\n---\n# Other\n",
        )],
        "v1",
    );
    let a = manifest::sync(s, "demo", "daemon", false).unwrap().unwrap();
    let b = manifest::sync(s, "other", "daemon", false)
        .unwrap()
        .unwrap();
    assert_eq!(
        (a.skills.added, b.skills.added),
        (1, 1),
        "{:?} {:?}",
        a.problems,
        b.problems
    );
    assert!(a.problems.is_empty() && b.problems.is_empty());
    let mine = s.skill_for("demo", "release").unwrap();
    let theirs = s.skill_for("other", "release").unwrap();
    assert_ne!(mine.id, theirs.id);
    assert!(mine.body.contains("1. Tag."));
    assert_eq!(theirs.body.trim(), "# Other");
    assert_eq!(
        s.skills_for("demo")
            .unwrap()
            .iter()
            .filter(|k| k.name == "release")
            .count(),
        1
    );
    // A second sync of either keeps its own and leaves the other alone.
    let again = manifest::sync(s, "other", "daemon", true).unwrap().unwrap();
    assert_eq!(
        (again.skills.kept, again.skills.added),
        (1, 0),
        "{}",
        again.line()
    );
    assert_eq!(s.skill_for("demo", "release").unwrap(), mine);
}

#[test]
fn manifest_sync_skips_a_project_without_a_checkout() {
    let _serial = crate::test_helpers::serial();
    let t = new_store();
    let s = &t;
    assert!(
        manifest::sync(s, "demo", "daemon", false)
            .unwrap()
            .is_none()
    );
    assert!(manifest::status(s, "demo").unwrap().is_none());
    let err = manifest::sync(s, "nope", "daemon", false)
        .unwrap_err()
        .to_string();
    assert!(err.contains("No project"), "{err}");
}

/// A schedule may name a skill another project's repository keeps: the
/// worker of this project is offered it. One added by hand for another
/// project stays that project's.
#[test]
fn a_schedule_may_name_a_skill_another_projects_repository_keeps() {
    let _serial = crate::test_helpers::serial();
    let t = new_store();
    let s = &t;
    s.conn()
        .unwrap()
        .execute(
            "INSERT INTO projects (slug, name, path, added_at) VALUES ('other', 'Other', '/x/other', ?)",
            params![s.now()],
        )
        .unwrap();
    let add = |name: &str, origin: &str| {
        s.add_skill(
            "daemon",
            hive_store::SkillInput {
                name: name.into(),
                project: "other".into(),
                description: format!("How to {name}"),
                body: format!("# {name}\n"),
                origin: origin.into(),
            },
        )
        .unwrap()
    };
    let kept = add("pentest", "repo:.github/skills/pentest/SKILL.md");
    add("notes", "");
    let sc = schedules::add(
        s,
        schedules::ScheduleInput {
            skill: "pentest".into(),
            ..sched_input("1d")
        },
    )
    .unwrap();
    assert_eq!(
        (sc.project.as_str(), sc.skill.as_str()),
        ("demo", "pentest")
    );
    let err = schedules::add(
        s,
        schedules::ScheduleInput {
            skill: "notes".into(),
            ..sched_input("1d")
        },
    )
    .unwrap_err()
    .to_string();
    assert!(
        err.contains("No enabled skill \"notes\" for demo") && err.contains("it belongs to other"),
        "{err}"
    );
    // The repository's skill of a project that stopped being active is
    // offered to nobody, and the refusal says why.
    s.conn()
        .unwrap()
        .execute(
            "UPDATE projects SET status = 'inactive' WHERE slug = 'other'",
            [],
        )
        .unwrap();
    let err = schedules::add(
        s,
        schedules::ScheduleInput {
            skill: "pentest".into(),
            title: "Again".into(),
            ..sched_input("1d")
        },
    )
    .unwrap_err()
    .to_string();
    assert!(
        err.contains(&format!(
            "other's repository keeps it ({}), and other is not an active project",
            kept.id
        )),
        "{err}"
    );
}

#[test]
fn schedule_skill_flag_is_checked_and_shapes_the_brief() {
    let _serial = crate::test_helpers::serial();
    let t = new_store();
    let s = &t;
    let err = schedules::add(
        s,
        schedules::ScheduleInput {
            skill: "release".into(),
            brief: String::new(),
            ..sched_input("1d")
        },
    )
    .unwrap_err()
    .to_string();
    assert!(
        err.contains("No enabled skill \"release\" for demo"),
        "{err}"
    );
    s.add_skill(
        "demo-lead",
        hive_store::SkillInput {
            name: "release".into(),
            project: "demo".into(),
            description: "How to release".into(),
            body: "# Release\n".into(),
            origin: String::new(),
        },
    )
    .unwrap();
    let sc = schedules::add(
        s,
        schedules::ScheduleInput {
            skill: "release".into(),
            ..sched_input("1d")
        },
    )
    .unwrap();
    assert_eq!(sc.skill, "release");
    let brief = schedules::job_brief(&sc, 1);
    assert!(brief.starts_with("Load the skill `release` first (the skill tool, or `hive skill show release`) and follow it for the work below.\n\n"), "{brief}");
    let d = detail(events(s, "schedule.added").last().unwrap());
    assert_eq!(d["skill"], "release");
    // update: a changed brief and skill; an unchanged input writes nothing.
    let (same, changed, _) = schedules::update(
        s,
        &sc.id,
        &schedules::ScheduleInput {
            skill: "release".into(),
            ..sched_input("1d")
        },
        "demo-lead",
    )
    .unwrap();
    assert!(changed.is_empty() && same == sc);
    let (up, changed, _) = schedules::update(
        s,
        &sc.id,
        &schedules::ScheduleInput {
            skill: String::new(),
            brief: "New brief".into(),
            kind: "improve".into(),
            ..sched_input("1d")
        },
        "demo-lead",
    )
    .unwrap();
    assert_eq!(changed, vec!["kind", "brief", "job_kind", "skill"]);
    assert_eq!(
        (
            up.kind.as_str(),
            up.brief.as_str(),
            up.skill.as_str(),
            up.next_at.as_str()
        ),
        ("improve", "New brief", "", sc.next_at.as_str())
    );
    let err = schedules::update(s, &sc.id, &sched_input("1d"), "stranger")
        .unwrap_err()
        .to_string();
    assert!(err.contains("belongs to demo-lead"), "{err}");
}

#[test]
fn manifest_command_checks_a_working_copy_and_shows_and_syncs_a_project() {
    let _serial = crate::test_helpers::serial();
    let t = new_store();
    let s = &t;
    let dir = script_repo(s);
    let file = Path::new(&dir).join(".hive/hive.yaml");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, MANIFEST_V1).unwrap();
    let path = file.to_str().unwrap();

    // The file alone: sound, three schedules.
    let (mut c, out) = ctx_for(s, "", "", false);
    run_cmd(&mut c, "manifest", &["check", path]).unwrap();
    assert!(
        out.string().contains("sound; 3 schedules"),
        "{}",
        out.string()
    );

    // Against the store, the skill the third entry names does not exist yet.
    let (mut c, out) = ctx_for(s, "", "demo", true);
    let err = run_cmd(&mut c, "manifest", &["check", path]).unwrap_err();
    assert_eq!(
        err.downcast_ref::<hive_cli::Error>().unwrap().exit_code(),
        1
    );
    let v: serde_json::Value = serde_json::from_str(&out.string()).unwrap();
    assert_eq!(
        v["schedules"],
        serde_json::json!(["deps-audit", "nightly-check", "release-notes"])
    );
    let problems = v["problems"].as_array().unwrap();
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(
        problems[0]
            .as_str()
            .unwrap()
            .starts_with("schedule `release-notes`: No enabled skill \"release\""),
        "{problems:?}"
    );

    // A broken file: the YAML error and the static problems, exit 1.
    std::fs::write(&file, "schedules:\n  - name: Bad Name\n    evry: 1d\n").unwrap();
    let (mut c, out) = ctx_for(s, "", "", false);
    let err = run_cmd(&mut c, "manifest", &["check", path])
        .unwrap_err()
        .to_string();
    assert!(err.contains("1 problem in"), "{err}");
    assert!(
        out.string().contains("could not be read") && out.string().contains("evry"),
        "{}",
        out.string()
    );

    // A file under .hive/automations/ is one automation named by the
    // file: sound alone, refused when its name is not a slug or the key
    // inside disagrees.
    let one = Path::new(&dir).join(".hive/automations/deps-audit.yaml");
    std::fs::create_dir_all(one.parent().unwrap()).unwrap();
    std::fs::write(
        &one,
        "title: Audit\nevery: 1d\nat: \"02:00\"\nbrief: Audit.\n",
    )
    .unwrap();
    let (mut c, out) = ctx_for(s, "", "", true);
    run_cmd(&mut c, "manifest", &["check", one.to_str().unwrap()]).unwrap();
    let v: serde_json::Value = serde_json::from_str(&out.string()).unwrap();
    assert_eq!(v["schedules"], serde_json::json!(["deps-audit"]));
    assert_eq!(v["files"], serde_json::json!([one.to_str().unwrap()]));
    assert_eq!(v["problems"], serde_json::json!([]));
    std::fs::write(&one, "name: other\nevery: 1d\n").unwrap();
    let (mut c, out) = ctx_for(s, "", "", false);
    let err = run_cmd(&mut c, "manifest", &["check", one.to_str().unwrap()])
        .unwrap_err()
        .to_string();
    assert!(err.contains("1 problem in"), "{err}");
    assert!(
        out.string()
            .contains("does not match the file name deps-audit"),
        "{}",
        out.string()
    );
    let bad = Path::new(&dir).join(".hive/automations/Bad Name.yaml");
    std::fs::write(&bad, "every: 1d\n").unwrap();
    let (mut c, out) = ctx_for(s, "", "", false);
    run_cmd(&mut c, "manifest", &["check", bad.to_str().unwrap()]).unwrap_err();
    assert!(out.string().contains("must be a slug"), "{}", out.string());
    // The scripts of `script_repo` stay beside them.
    std::fs::remove_file(&one).unwrap();
    std::fs::remove_file(&bad).unwrap();

    // Nothing applied yet: show says so; sync applies the committed file.
    let (mut c, out) = ctx_for(s, "", "demo", false);
    run_cmd(&mut c, "manifest", &["show"]).unwrap();
    assert!(
        out.string().contains("has not read a Hive file"),
        "{}",
        out.string()
    );
    commit_files(
        &dir,
        &[
            (".hive/hive.yaml", MANIFEST_V1),
            (".hive/skills/release/SKILL.md", SKILL_RELEASE),
        ],
        "hive file",
    );
    let (mut c, out) = ctx_for(s, "", "demo", false);
    run_cmd(&mut c, "manifest", &["sync"]).unwrap();
    assert!(
        out.string().contains("schedules: 3 added; skills: 1 added"),
        "{}",
        out.string()
    );
    let (mut c, out) = ctx_for(s, "", "demo", true);
    run_cmd(&mut c, "manifest", &["show"]).unwrap();
    let v: serde_json::Value = serde_json::from_str(&out.string()).unwrap();
    assert_eq!(v["status"]["path"], ".hive/hive.yaml");
    assert_eq!(v["schedules"].as_array().unwrap().len(), 3);
    assert_eq!(v["skills"][0]["name"], "release");
    let (mut c, out) = ctx_for(s, "", "demo", false);
    run_cmd(&mut c, "manifest", &["show"]).unwrap();
    let text = out.string();
    assert!(
        text.contains("Problems: none.")
            && text.contains("release-notes active every 1w, skill `release`")
            && text.contains("release enabled (.hive/skills/release/SKILL.md)"),
        "{text}"
    );

    // Without --project, show and sync refuse; an unknown subcommand too.
    let (mut c, _) = ctx_for(s, "", "", false);
    let err = run_cmd(&mut c, "manifest", &["show"])
        .unwrap_err()
        .to_string();
    assert!(err.contains("needs --project"), "{err}");
    let err = run_cmd(&mut c, "manifest", &["bogus"])
        .unwrap_err()
        .to_string();
    assert!(err.contains("unknown subcommand"), "{err}");
}

/// `hive manifest` opens no store by itself. Where it needs one and the
/// machine has none, it says how to make one.
#[test]
fn manifest_on_a_machine_with_no_store_says_how_to_make_one() {
    let _serial = crate::test_helpers::serial();
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("hive");
    let out = Buffer::new();
    let mut c = Context {
        store: None,
        home: home.display().to_string(),
        out: Box::new(out.clone()),
        err: Box::new(out.clone()),
        json: false,
        quiet: false,
        color: false,
        agent: String::new(),
        project: "demo".into(),
        session: String::new(),
        now: String::new(),
        args: Vec::new(),
    };
    for args in [vec!["show"], vec!["sync"], vec!["check"]] {
        let err = run_cmd(&mut c, "manifest", &args).unwrap_err();
        let ce = err.downcast_ref::<hive_cli::Error>().expect("a cli error");
        assert_eq!(ce.exit_code(), 2, "{args:?}");
        assert_eq!(
            err.to_string(),
            format!(
                "No store at {}\n  why: this machine has no Hive store yet; hive manifest check without --project needs none\n  fix: hive init --store-only (or hive init <project-path> to register a project as well)",
                home.join(hive_store::STORE_NAME).display()
            ),
            "{args:?}"
        );
    }
    assert!(
        out.string().is_empty() && !home.exists(),
        "{}",
        out.string()
    );
}

#[test]
fn an_owner_wait_names_its_holds_until_the_job_is_leased() {
    let _serial = crate::test_helpers::serial();
    let s = new_store();
    let task = new(&s, "demo", "Owner task", "brief", 0, "human").unwrap();
    let conn = s.conn().unwrap();
    for (id, title) in [("JOB-wait", "Owner step"), ("JOB-fresh", "Fresh step")] {
        conn.execute(
            "INSERT INTO jobs (id, project, kind, title, source, status, created_at) VALUES (?, 'demo', 'improve', ?, ?, 'queued', '2026-09-06T04:40:00Z')",
            params![id, title, format!("task:{}", task.id)],
        )
        .unwrap();
    }
    let detail = serde_json::json!({
        "since": "2026-09-06T04:40:00Z",
        "waited_s": 660,
        "reasons": ["lanes full", "load 27 > 24"],
    })
    .to_string();
    conn.execute(
        "INSERT INTO events(at, actor, action, subject, detail) VALUES ('2026-09-06T04:51:00Z', 'daemon', ?, 'JOB-wait', ?)",
        params![OWNER_WAIT_EVENT, detail],
    )
    .unwrap();
    let waits = open_owner_waits(&s).unwrap();
    assert_eq!(waits.len(), 1, "{waits:?}");
    let w = &waits[0];
    assert_eq!(
        (w.job.as_str(), w.project.as_str(), w.title.as_str()),
        ("JOB-wait", "demo", "Owner step")
    );
    assert_eq!(w.reasons, vec!["lanes full", "load 27 > 24"]);
    assert_eq!(
        w.line("2026-09-06T05:00:00Z"),
        "waiting since 04:40 UTC: lanes full, load 27 > 24"
    );
    assert_eq!(
        w.line("2026-09-07T05:00:00Z"),
        "waiting since 2026-09-06 04:40 UTC: lanes full, load 27 > 24"
    );
    // The task's work carries the wait to the hub's wait line.
    let work = work_for(&s, std::slice::from_ref(&task)).unwrap();
    assert_eq!(work[&task.id].queued, 2);
    assert_eq!(work[&task.id].waiting.as_ref(), Some(w));
    let json = serde_json::to_value(&work[&task.id]).unwrap();
    assert_eq!(json["waiting"]["reasons"][1], "load 27 > 24");
    // Leased: the wait is over, and the work says so.
    conn.execute(
        "INSERT INTO events(at, actor, action, subject, detail) VALUES ('2026-09-06T05:10:00Z', 'cinder', 'job.lease', 'JOB-wait', '{}')",
        [],
    )
    .unwrap();
    assert!(open_owner_waits(&s).unwrap().is_empty());
    let work = work_for(&s, std::slice::from_ref(&task)).unwrap();
    assert_eq!(work[&task.id].waiting, None);
    let json = serde_json::to_value(&work[&task.id]).unwrap();
    assert!(json.get("waiting").is_none());
    assert_eq!(json["jobs_waiting"], 0);
}

/// The lifecycle read from a real store: the task's jobs by source, the
/// branch a landing emptied read back from its run, the lead's
/// `task.lead` event and the task's pull request with its review.
#[test]
fn task_cli_receipt_requires_task_merge_and_distinguishes_unchanged_base() {
    let s = new_store();
    let t = new(&s, "demo", "Change", "Proof:\n- Works", 0, "human").unwrap();
    let show = || {
        let (mut c, out) = ctx_for(&s, "", "", true);
        run_cmd(&mut c, "task", &["show", &t.id]).unwrap();
        let data: serde_json::Value = serde_json::from_str(&out.string()).unwrap();
        data["receipt"].clone()
    };
    s.conn()
        .unwrap()
        .execute("UPDATE tasks SET status='done' WHERE id=?", [&t.id])
        .unwrap();
    let emit = |action: &str, detail| hive_bus::emit(&s, "r1", action, "demo", detail).unwrap();
    emit(
        "land.merged",
        serde_json::json!({"number":8,"task":"TASK-999"}),
    );
    assert_eq!(show()["outcome"], "unknown");
    emit(
        "land.pr",
        serde_json::json!({"number":7,"task":t.id,"url":"https://example.org/7"}),
    );
    emit(
        "review.proof",
        serde_json::json!({"number":7,"verdict":"merge","proof":[{"n":1,"text":"Works","state":"met"}]}),
    );
    let event = emit(
        "land.merged",
        serde_json::json!({"number":7,"task":t.id,"head_sha":"not-a-merge"}),
    );
    let receipt = show();
    assert_eq!(receipt["outcome"], "delivered");
    assert_eq!(receipt["reviewer"], "r1");
    assert_eq!(receipt["proof"]["items"][0]["state"], "met");
    assert_eq!(receipt["url"], "https://example.org/7");
    assert!(receipt.get("sha").is_none());
    emit(
        "land.evidence",
        serde_json::json!({"merged_seq":event.id,"sha":"abc"}),
    );
    assert_eq!(show()["sha"], "abc");
    emit(
        "land.merged",
        serde_json::json!({"number":9,"task":t.id,"landed":"base unchanged","sha":"def"}),
    );
    let (mut c, out) = ctx_for(&s, "", "", false);
    run_cmd(&mut c, "task", &["show", &t.id]).unwrap();
    assert!(out.string().contains("Delivery: already present"));
    assert!(out.string().contains("sha def"));
    assert!(show().get("reviewer").is_none());
}

#[test]
fn task_cli_receipt_names_the_blocker_and_distinguishes_running_work() {
    let s = new_store();
    let t = new(&s, "demo", "Steps", "", 0, "human").unwrap();
    s.conn().unwrap().execute("INSERT INTO jobs(id,project,kind,title,source,created_at,status,result) VALUES ('j','demo','task','T',?,?,'blocked','needs input')", params![format!("task:{}:step",t.id),s.now()]).unwrap();
    let show = || {
        let (mut c, out) = ctx_for(&s, "", "", false);
        run_cmd(&mut c, "task", &["show", &t.id]).unwrap();
        out.string()
    };
    assert!(show().contains("Delivery: blocked · j is blocked: needs input"));
    s.conn()
        .unwrap()
        .execute("UPDATE jobs SET status='leased' WHERE id='j'", [])
        .unwrap();
    assert!(show().contains("Delivery: running"));
}

#[test]
fn task_cli_latency_counts_first_starts_once_and_uses_nearest_rank() {
    let s = new_store();
    let conn = s.conn().unwrap();
    for n in 1..=10 {
        conn.execute("INSERT INTO jobs(id, project, kind, title, created_at) VALUES (?, 'demo', 'task', 'T', '2026-09-06T20:00:00Z')", [format!("j{n}")]).unwrap();
        conn.execute("INSERT INTO runs(id, job_id, agent, project, started_at, status) VALUES (?, ?, 'w', 'demo', ?, 'done')", [format!("r{n}"), format!("j{n}"), format!("2026-09-06T20:00:{n:02}Z")]).unwrap();
    }
    conn.execute_batch(
        "INSERT INTO jobs(id,project,kind,title,source,created_at) VALUES
        ('rev','demo','review','R','task:TASK-001','2026-09-06T20:00:00Z'),
        ('bg','demo','lead','L','','2026-08-06T20:00:00Z'),
        ('bg2','demo','lead','L','','2026-09-06T20:00:00Z');
        INSERT INTO runs(id,job_id,agent,project,started_at,status) VALUES
        ('later','j1','w','demo','2026-09-06T20:20:00Z','running'),
        ('review','rev','w','demo','2026-09-06T20:02:00Z','running'),
        ('old','bg','w','demo','2026-08-06T20:01:00Z','failed'),
        ('retry','bg','w','demo','2026-09-06T20:01:00Z','done'),
        ('invalid','bg2','w','demo','2026-09-06T19:00:00Z','done')",
    )
    .unwrap();
    let (mut c, out) = ctx_for(&s, "", "demo", true);
    run_cmd(&mut c, "task", &["latency", "--days", "1"]).unwrap();
    let rows: serde_json::Value = serde_json::from_str(&out.string()).unwrap();
    assert_eq!(
        rows,
        serde_json::json!([
            {"group":"task","jobs":10,"p90_seconds":9},
            {"group":"review","jobs":1,"p90_seconds":120},
            {"group":"background","jobs":0,"p90_seconds":null}
        ])
    );
}

#[test]
fn lifecycle_for_reads_the_tasks_rows() {
    let s = new_store();
    let t = new(&s, "demo", "Footer", "", 0, "human").unwrap();
    let l = lifecycle_for(&s, &t.id).unwrap();
    assert_eq!((l.phase, l.waits_on), (Phase::Intake, WaitsOn::Lead));

    set_lead(&s, &t.id, "demo-lead", "J-lead", "daemon").ok();
    s.conn()
        .unwrap()
        .execute(
            "INSERT INTO jobs (id, project, kind, title, source, status, branch, created_at, finished_at) VALUES \
             ('J-1', 'demo', 'task', 'T', ?, 'done', '', '2026-09-06T21:01:00Z', '2026-09-06T21:30:00Z'), \
             ('J-other', 'demo', 'task', 'T', 'task:TASK-999', 'leased', '', '2026-09-06T21:01:00Z', '')",
            [format!("task:{}:footer", t.id)],
        )
        .unwrap();
    s.conn()
        .unwrap()
        .execute(
            "INSERT INTO runs (id, job_id, agent, project, started_at, status, branch) VALUES \
             ('run-1', 'J-1', 'worker', 'demo', '2026-09-06T21:02:00Z', 'running', 'hive/worker/J-1')",
            [],
        )
        .unwrap();
    let l = lifecycle_for(&s, &t.id).unwrap();
    assert_eq!(
        (l.phase, l.waits_on),
        (Phase::Verify, WaitsOn::Runner),
        "{l:?}"
    );

    s.conn()
        .unwrap()
        .execute("UPDATE runs SET status = 'done' WHERE id = 'run-1'", [])
        .unwrap();
    // The job's own column is empty (a landing or a rebase job took it):
    // the run's branch is what Verify left, but nothing waits to be opened.
    let l = lifecycle_for(&s, &t.id).unwrap();
    assert_eq!(
        (l.phase, l.waits_on),
        (Phase::Shape, WaitsOn::Lead),
        "{l:?}"
    );
    let verify = l.steps.iter().find(|p| p.phase == Phase::Verify).unwrap();
    assert_eq!(verify.left[0].id, "hive/worker/J-1");
    // With its branch in the job's column the step delivers.
    s.conn()
        .unwrap()
        .execute(
            "UPDATE jobs SET branch = 'hive/worker/J-1' WHERE id = 'J-1'",
            [],
        )
        .unwrap();
    let l = lifecycle_for(&s, &t.id).unwrap();
    assert_eq!(
        (l.phase, l.waits_on),
        (Phase::Review, WaitsOn::Runner),
        "{l:?}"
    );

    let opened = serde_json::json!({"project": "demo", "task": t.id, "number": 41, "url": "https://github.com/o/r/pull/41", "kind": "task"});
    hive_bus::emit(&s, "daemon", "land.pr", "demo", opened.clone()).unwrap();
    hive_bus::emit(
        &s,
        "reviewer",
        "review.queued",
        "demo",
        serde_json::json!({"project": "demo", "number": 41}),
    )
    .unwrap();
    let l = lifecycle_for(&s, &t.id).unwrap();
    assert_eq!(
        (l.phase, l.waits_on),
        (Phase::Review, WaitsOn::Reviewer),
        "{l:?}"
    );

    hive_bus::emit(
        &s,
        "reviewer",
        "review.merged",
        "demo",
        serde_json::json!({"project": "demo", "number": 41}),
    )
    .unwrap();
    let all = lifecycles_for(&s, "demo").unwrap();
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].phase, Phase::Done);
    assert_eq!(by_phase(&all)[&Phase::Done], vec![t.id.clone()]);
}

thread_local! {
    static STATEMENTS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn count_statement(e: rusqlite::trace::TraceEvent<'_>) {
    if let rusqlite::trace::TraceEvent::Stmt(..) = e {
        STATEMENTS.with(|c| c.set(c.get() + 1));
    }
}

/// The statements one read of a project's lifecycles runs on `conn`.
fn lifecycle_statements(s: &hive_store::Store, project: &str) -> (usize, Vec<TaskLifecycle>) {
    let mut conn = s.conn().unwrap();
    STATEMENTS.with(|c| c.set(0));
    conn.trace_v2(
        rusqlite::trace::TraceEventCodes::SQLITE_TRACE_STMT,
        Some(count_statement),
    )
    .unwrap();
    let all = crate::lifecycle::project_lifecycles(&conn, project).unwrap();
    conn.trace_v2(
        rusqlite::trace::TraceEventCodes::empty(),
        None::<fn(rusqlite::trace::TraceEvent<'_>)>,
    )
    .unwrap();
    (STATEMENTS.with(std::cell::Cell::get), all)
}

/// Adds `n` open tasks to `demo`, each with a lead, two steps (one with a
/// run) and an open pull request with a review, plus one done task.
fn busy_tasks(s: &hive_store::Store, n: usize) {
    for i in 0..n {
        let t = new(s, "demo", &format!("Task {i}"), "", 0, "human").unwrap();
        set_lead(s, &t.id, "demo-lead", "", "daemon").ok();
        let conn = s.conn().unwrap();
        for (k, status, branch) in [("a", "done", "hive/w/a"), ("b", "leased", "")] {
            let id = format!("J-{}-{k}", t.id);
            conn.execute(
                "INSERT INTO jobs (id, project, kind, title, source, status, branch, created_at, finished_at) \
                 VALUES (?, 'demo', 'task', 'T', ?, ?, ?, '2026-09-06T21:01:00Z', '')",
                params![id, format!("task:{}:{k}", t.id), status, branch],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO runs (id, job_id, agent, project, started_at, status, branch) \
                 VALUES (?, ?, 'w', 'demo', '2026-09-06T21:02:00Z', 'done', ?)",
                params![format!("run-{id}"), id, branch],
            )
            .unwrap();
        }
        drop(conn);
        let number = 100 + i as i64;
        hive_bus::emit(
            s,
            "daemon",
            "land.pr",
            "demo",
            serde_json::json!({"project": "demo", "task": t.id, "number": number, "kind": "task"}),
        )
        .unwrap();
        hive_bus::emit(
            s,
            "reviewer",
            "review.queued",
            "demo",
            serde_json::json!({"project": "demo", "number": number}),
        )
        .unwrap();
    }
    let done = new(s, "demo", "Old", "", 0, "human").unwrap();
    s.conn()
        .unwrap()
        .execute("UPDATE tasks SET status = 'done' WHERE id = ?", [&done.id])
        .unwrap();
}

/// The project view reads a fixed number of statements however many tasks
/// the project holds (PR #280 review: one read per task was 457 to 607
/// statements a request for 150 tasks).
#[test]
fn project_lifecycles_read_a_fixed_number_of_statements() {
    let small = new_store();
    busy_tasks(&small, 2);
    let (few, all) = lifecycle_statements(&small, "demo");
    assert_eq!(all.len(), 3);
    let big = new_store();
    busy_tasks(&big, 30);
    let (many, all) = lifecycle_statements(&big, "demo");
    assert_eq!(all.len(), 31);
    assert_eq!(few, many, "the statements grew with the tasks");
    assert!(many <= 5, "{many} statements");
    // Each open task still reads its own rows: Build, its pull request
    // under review behind the step at work.
    let open: Vec<_> = all.iter().filter(|l| l.phase != Phase::Done).collect();
    assert_eq!(open.len(), 30);
    assert!(
        open.iter()
            .all(|l| (l.phase, l.waits_on) == (Phase::Build, WaitsOn::Agent)),
        "{open:?}"
    );
    // The done task is placed by its status alone.
    assert_eq!(all.iter().filter(|l| l.phase == Phase::Done).count(), 1);
}

thread_local! {
    static ROWS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn count_row(e: rusqlite::trace::TraceEvent<'_>) {
    if let rusqlite::trace::TraceEvent::Row(..) = e {
        ROWS.with(|c| c.set(c.get() + 1));
    }
}

/// The rows one read of a project's lifecycles brings back on `conn`.
fn lifecycle_rows(s: &hive_store::Store, project: &str) -> (usize, Vec<TaskLifecycle>) {
    let mut conn = s.conn().unwrap();
    ROWS.with(|c| c.set(0));
    conn.trace_v2(
        rusqlite::trace::TraceEventCodes::SQLITE_TRACE_ROW,
        Some(count_row),
    )
    .unwrap();
    let all = crate::lifecycle::project_lifecycles(&conn, project).unwrap();
    conn.trace_v2(
        rusqlite::trace::TraceEventCodes::empty(),
        None::<fn(rusqlite::trace::TraceEvent<'_>)>,
    )
    .unwrap();
    (ROWS.with(std::cell::Cell::get), all)
}

/// Adds `n` closed tasks to `demo`, each with a lead, a step with a run and
/// a merged pull request with its review: a project's long history.
fn closed_tasks(s: &hive_store::Store, n: usize) {
    for i in 0..n {
        let t = new(s, "demo", &format!("Old {i}"), "", 0, "human").unwrap();
        set_lead(s, &t.id, "demo-lead", "", "daemon").ok();
        let conn = s.conn().unwrap();
        let id = format!("J-{}", t.id);
        conn.execute(
            "INSERT INTO jobs (id, project, kind, title, source, status, branch, created_at, finished_at) \
             VALUES (?, 'demo', 'task', 'T', ?, 'done', '', '2026-09-06T21:01:00Z', '2026-09-06T21:30:00Z')",
            params![id, format!("task:{}", t.id)],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO runs (id, job_id, agent, project, started_at, status, branch) \
             VALUES (?, ?, 'w', 'demo', '2026-09-06T21:02:00Z', 'done', 'hive/w/old')",
            params![format!("run-{id}"), id],
        )
        .unwrap();
        conn.execute("UPDATE tasks SET status = 'done' WHERE id = ?", [&t.id])
            .unwrap();
        drop(conn);
        let number = 500 + i as i64;
        for (actor, action) in [
            ("daemon", "land.pr"),
            ("reviewer", "review.queued"),
            ("daemon", "land.merged"),
        ] {
            hive_bus::emit(
                s,
                actor,
                action,
                "demo",
                serde_json::json!({"project": "demo", "task": t.id, "number": number, "kind": "task"}),
            )
            .unwrap();
        }
    }
}

/// The project view reads the rows of its open tasks only: a project's
/// closed tasks - their jobs, their runs and every pull-request event
/// older than the oldest open task - add nothing but their own task row
/// (TASK-153: the read was every task's jobs and every land and review
/// event of the project).
#[test]
fn project_lifecycles_read_no_rows_of_closed_tasks() {
    let rows_with = |closed: usize| {
        let s = new_store();
        closed_tasks(&s, closed);
        busy_tasks(&s, 2);
        let (rows, all) = lifecycle_rows(&s, "demo");
        assert_eq!(all.len(), closed + 3);
        let open: Vec<_> = all.iter().filter(|l| l.phase != Phase::Done).collect();
        assert_eq!(open.len(), 2);
        assert!(
            open.iter()
                .all(|l| (l.phase, l.waits_on) == (Phase::Build, WaitsOn::Agent)),
            "{open:?}"
        );
        rows
    };
    let few = rows_with(2);
    let many = rows_with(40);
    // One task row each, nothing else.
    assert_eq!(
        many - few,
        38,
        "{few} rows with 2 closed tasks, {many} with 40"
    );
}

/// A task without its `task.created` event (written before the event, or
/// by hand) still reads its whole pull-request history.
#[test]
fn a_task_without_its_created_event_reads_every_pull_request_event() {
    let s = new_store();
    closed_tasks(&s, 1);
    s.conn()
        .unwrap()
        .execute(
            "INSERT INTO tasks (id, project, title, status, created_by, created_at, updated_at, current_rev) \
             VALUES ('TASK-900', 'demo', 'By hand', 'in_progress', 'human', ?1, ?1, 1)",
            [s.now()],
        )
        .unwrap();
    hive_bus::emit(
        &s,
        "daemon",
        "land.pr",
        "demo",
        serde_json::json!({"project": "demo", "task": "TASK-900", "number": 9, "kind": "task"}),
    )
    .unwrap();
    let l = lifecycle_for(&s, "TASK-900").unwrap();
    assert_eq!(
        (l.phase, l.waits_on),
        (Phase::Review, WaitsOn::Reviewer),
        "{l:?}"
    );
    let all = lifecycles_for(&s, "demo").unwrap();
    let mine = all.iter().find(|l| l.task == "TASK-900").unwrap();
    assert_eq!(mine.phase, Phase::Review, "{mine:?}");
}

/// The `EXPLAIN QUERY PLAN` lines of one of the lifecycle's reads.
fn lifecycle_plan(s: &hive_store::Store, sql: &str) -> Vec<String> {
    s.conn()
        .unwrap()
        .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))
        .unwrap()
        .query_map(params!["demo", r#"["TASK-001"]"#], |r| {
            r.get::<_, String>(3)
        })
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

/// The runs of a task's jobs are found through `runs_job`, not a scan of
/// every run the store holds, and the jobs through their source, not every
/// job of the project (TASK-153).
#[test]
fn the_runs_and_jobs_reads_use_their_indexes() {
    let s = new_store();
    let plan = lifecycle_plan(&s, &crate::lifecycle::runs_sql());
    assert!(plan.iter().any(|l| l.contains("runs_job")), "{plan:#?}");
    assert!(!plan.iter().any(|l| l == "SCAN r"), "{plan:#?}");
    for plan in [plan, lifecycle_plan(&s, &crate::lifecycle::jobs_sql())] {
        // Only the task ids (`json_each`) are scanned; no jobs table read
        // takes every job of the project.
        assert!(
            !plan
                .iter()
                .any(|l| l.starts_with("SCAN") && !l.contains("VIRTUAL TABLE")),
            "{plan:#?}"
        );
        assert!(!plan.iter().any(|l| l.contains("(project=?)")), "{plan:#?}");
    }
}

/// Measures the project view on a copy of a real store (never the live
/// one): `HIVE_LIFECYCLE_HOME=<dir holding hive.sqlite> HIVE_LIFECYCLE_PROJECT=<slug>
/// cargo test -p hive-tasks --lib -- --ignored project_lifecycles_on_a_store_copy --nocapture`.
#[test]
#[ignore = "reads a copy of a real store named by HIVE_LIFECYCLE_HOME"]
fn project_lifecycles_on_a_store_copy() {
    let home = std::env::var("HIVE_LIFECYCLE_HOME").expect("HIVE_LIFECYCLE_HOME");
    let project = std::env::var("HIVE_LIFECYCLE_PROJECT").expect("HIVE_LIFECYCLE_PROJECT");
    let s = hive_store::Store::open(hive_store::Options {
        home,
        read_only: true,
        ..hive_store::Options::default()
    })
    .unwrap();
    for round in 0..3 {
        let started = Instant::now();
        let (statements, all) = lifecycle_statements(&s, &project);
        let open = all
            .iter()
            .filter(|l| !matches!(l.phase, Phase::Done | Phase::Cancelled))
            .count();
        println!(
            "round {round}: {} tasks ({open} open) in {:?}, {statements} statements",
            all.len(),
            started.elapsed()
        );
    }
}

/// TASK-165 item 1, as the PR 314 review set it: a rental limit is lifted by the owner's
/// approval, never by the name a request was filed under. With auto_approve on, a request over
/// compute.max_vms and compute.max_hours_per_day waits whoever files it - the agent's and the
/// "human" one alike - and the owner's approval makes it the owner's call. Before, a request
/// filed as "human" was approved past both limits and counted as the owner's call.
#[test]
fn the_owners_approval_passes_the_limits_a_name_does_not() {
    let _serial = crate::test_helpers::serial();
    let s = new_store();
    for (k, v) in [
        ("compute.auto_approve", "1"),
        ("compute.max_vms", "0"),
        ("compute.max_hours_per_day", "0"),
    ] {
        s.set_setting("human", k, v).unwrap();
    }
    let agent = request_compute(&s, "demo", "demo-lead", "Standard_B2ms", 4, "agent").unwrap();
    assert_eq!(agent.status, "pending", "an agent stays capped");
    let human = request_compute(&s, "demo", "human", "Standard_B2ms", 12, "mine").unwrap();
    assert_eq!(
        (human.status.as_str(), human.decided_by.as_str()),
        ("pending", ""),
        "over a limit a request filed as the owner waits for the owner's approval too"
    );
    assert!(!owners_call(&human), "the requester's name lifts no limit");
    // An agent approving does not make it the owner's call; the owner approving does.
    let by_agent = approve(&s, &agent.id, "yes", "demo-lead").unwrap();
    assert!(!owners_call(&by_agent));
    let approved = approve(&s, &human.id, "yes", "human").unwrap();
    assert!(owners_call(&approved));
    // The caps an agent's request would pass, in the words its row shows.
    let caps = get_caps(&s).unwrap();
    let hit = caps.limit_hit(4).expect("over compute.max_vms=0");
    assert_eq!(hit.setting, "compute.max_vms");
    assert_eq!(
        hit.words(),
        "Not rented: the limit of extra machines at once is 0 - Hive rents nothing by itself"
    );
    // Under the limits nothing changed: auto_approve approves whoever asks.
    for (k, v) in [
        ("compute.max_vms", "none"),
        ("compute.max_hours_per_day", "none"),
    ] {
        s.set_setting("human", k, v).unwrap();
    }
    let under = request_compute(&s, "demo", "demo-lead", "Standard_B2ms", 2, "room").unwrap();
    assert_eq!(
        (under.status.as_str(), under.decided_by.as_str()),
        ("approved", "hive")
    );
}

/// PR 314 review item 1c: `hive compute request` from a run of Hive's - a console
/// conversation's agent (HIVE_CONVERSATION, no HIVE_AGENT), a job's worker (HIVE_JOB), and a
/// worker typing `--agent human` - is an agent's request, named after the run: with both limits
/// at 0 and auto_approve on it waits and nothing is approved for the worker to provision. Before,
/// each was filed as "human" and approved past both limits.
#[test]
fn a_compute_request_from_a_run_is_never_the_owners() {
    let _serial = crate::test_helpers::serial();
    let s = new_store();
    for (k, v) in [
        ("compute.auto_approve", "1"),
        ("compute.max_vms", "0"),
        ("compute.max_hours_per_day", "0"),
    ] {
        s.set_setting("human", k, v).unwrap();
    }
    let old = crate::hands::set_hands_binary_probe(None);
    let mut clean = Vec::new();
    for key in [
        "HIVE_CONVERSATION",
        "HIVE_JOB",
        "HIVE_SCHEDULE",
        "HIVE_HARNESS",
        "HIVE_AGENT",
    ] {
        clean.push(hive_testutil::unsetenv(key));
    }
    let ask = |agent: &str| {
        let (mut c, out) = ctx_for(&s, agent, "demo", true);
        run_cmd(
            &mut c,
            "compute",
            &[
                "request",
                "--size",
                "Standard_B2ms",
                "--hours",
                "2",
                "--reason",
                "more",
            ],
        )
        .unwrap();
        let v: serde_json::Value = serde_json::from_str(&out.string()).unwrap();
        let id = v["request"]["id"].as_str().unwrap().to_string();
        get_compute(&s, &id).unwrap()
    };
    type Case<'a> = (&'a str, &'a [(&'a str, &'a str)], &'a str);
    let cases: [Case; 3] = [
        (
            "",
            &[
                ("HIVE_CONVERSATION", "chat-20261127T120000-abc123"),
                ("HIVE_HARNESS", "1"),
            ],
            "chat-20261127T120000-abc123",
        ),
        (
            "",
            &[("HIVE_JOB", "job-20261127T120000Z-def456")],
            "job-20261127T120000Z-def456",
        ),
        (
            "human",
            &[
                ("HIVE_JOB", "job-20261127T120000Z-fed654"),
                ("HIVE_HARNESS", "1"),
            ],
            "job-20261127T120000Z-fed654",
        ),
    ];
    for (agent, env, named) in cases {
        let guards: Vec<_> = env
            .iter()
            .map(|(k, v)| hive_testutil::setenv(k, v))
            .collect();
        let r = ask(agent);
        drop(guards);
        assert_eq!(
            (
                r.status.as_str(),
                r.requested_by.as_str(),
                r.decided_by.as_str()
            ),
            ("pending", named, ""),
            "{env:?}"
        );
        assert!(!owners_call(&r), "{env:?}");
    }
    // A schedule's script is named after its schedule.
    {
        let _sched = hive_testutil::setenv("HIVE_SCHEDULE", "SCHED-007");
        let r = ask("");
        assert_eq!(
            (r.status.as_str(), r.requested_by.as_str()),
            ("pending", "schedule-SCHED-007")
        );
    }
    // Nothing approved, so nothing for the worker to provision.
    let approved: i64 = s
        .conn()
        .unwrap()
        .query_row(
            "SELECT COUNT(*) FROM compute_requests WHERE status != 'pending'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(approved, 0);
    let _ = crate::hands::set_hands_binary_probe(old);
}

/// PR 314 review items 1c and 1d: `hive compute approve` from a run of Hive's is not the
/// owner's approval - it lifts no limit - while the owner at a terminal over a limit gets
/// `pending` (never "auto, under the caps") and one `hive compute approve` makes it the owner's
/// call, which the worker rents past the limits.
#[test]
fn only_the_owners_terminal_approval_lifts_a_limit() {
    let _serial = crate::test_helpers::serial();
    let s = new_store();
    for (k, v) in [
        ("compute.auto_approve", "1"),
        ("compute.max_vms", "0"),
        ("compute.max_hours_per_day", "0"),
    ] {
        s.set_setting("human", k, v).unwrap();
    }
    let old = crate::hands::set_hands_binary_probe(None);
    let mut clean = Vec::new();
    for key in [
        "HIVE_CONVERSATION",
        "HIVE_JOB",
        "HIVE_SCHEDULE",
        "HIVE_HARNESS",
        "HIVE_AGENT",
    ] {
        clean.push(hive_testutil::unsetenv(key));
    }
    // The owner at a terminal, over both limits.
    let (mut c, out) = ctx_for(&s, "", "demo", false);
    run_cmd(
        &mut c,
        "compute",
        &[
            "request",
            "--size",
            "Standard_B2ms",
            "--hours",
            "3",
            "--reason",
            "mine",
        ],
    )
    .unwrap();
    let said = out.string();
    assert!(said.contains("CR-001 pending"), "{said}");
    assert!(!said.contains("auto, under the caps"), "{said}");
    assert!(said.contains("hive compute approve CR-001"), "{said}");
    let r = get_compute(&s, "CR-001").unwrap();
    assert_eq!(
        (r.status.as_str(), r.requested_by.as_str()),
        ("pending", "human")
    );
    // A conversation's agent approving it, even as --agent human, is not the owner.
    {
        let _chat = hive_testutil::setenv("HIVE_CONVERSATION", "chat-20261127T120000-abc123");
        let (mut c, out) = ctx_for(&s, "human", "", false);
        run_cmd(&mut c, "compute", &["approve", "CR-001", "--words", "go"]).unwrap();
        assert!(
            out.string()
                .contains("CR-001 approved by chat-20261127T120000-abc123"),
            "{}",
            out.string()
        );
    }
    let r = get_compute(&s, "CR-001").unwrap();
    assert!(
        !owners_call(&r),
        "an agent's approval lifts no limit: {r:?}"
    );
    // The owner's own approval does.
    let (mut c, _) = ctx_for(&s, "", "demo", false);
    run_cmd(
        &mut c,
        "compute",
        &[
            "request",
            "--size",
            "Standard_B2ms",
            "--hours",
            "3",
            "--reason",
            "mine again",
        ],
    )
    .unwrap();
    let (mut c, out) = ctx_for(&s, "", "", false);
    run_cmd(&mut c, "compute", &["approve", "CR-002", "--words", "yes"]).unwrap();
    assert!(
        out.string().contains("CR-002 approved by human"),
        "{}",
        out.string()
    );
    assert!(owners_call(&get_compute(&s, "CR-002").unwrap()));
    let _ = crate::hands::set_hands_binary_probe(old);
}

/// TASK-184 item d: the list file that sets a project's needs is named, so the console says a
/// store change would not last instead of offering it; no file, or a file without `needs:`,
/// names nothing.
#[test]
fn the_list_file_that_sets_the_needs_is_named() {
    let _serial = crate::test_helpers::serial();
    let s = new_store();
    assert_eq!(manifest::file_needs(&s, "demo"), None, "no checkout");
    let dir = script_repo(&s);
    commit_files(&dir, &[(".hive/hive.yaml", "schedules: []\n")], "no key");
    assert_eq!(manifest::file_needs(&s, "demo"), None);
    commit_files(&dir, &[(".hive/hive.yaml", "needs: [macos]\n")], "needs");
    assert_eq!(
        manifest::file_needs(&s, "demo").as_deref(),
        Some(".hive/hive.yaml")
    );
    commit_files(&dir, &[(".hive/hive.yaml", "needs: []\n")], "empty");
    assert_eq!(
        manifest::file_needs(&s, "demo").as_deref(),
        Some(".hive/hive.yaml"),
        "an empty list sets the needs too"
    );
}

/// TASK-184 item g: a negative limit written straight into the store reads as 0 - a limit of
/// nothing - never as "none", which only the words lift.
#[test]
fn a_negative_stored_limit_reads_as_zero() {
    let s = new_store();
    for (k, v) in [
        ("compute.max_vms", "-1"),
        ("compute.max_hours_per_day", "-7"),
    ] {
        s.conn()
            .unwrap()
            .execute(
                "INSERT INTO settings (name, value, updated_at, updated_by) VALUES (?1, ?2, '2026-11-27T00:00:00Z', 'test') \
                 ON CONFLICT(name) DO UPDATE SET value = excluded.value",
                rusqlite::params![k, v],
            )
            .unwrap();
    }
    let caps = get_caps(&s).unwrap();
    assert_eq!((caps.max_vms, caps.max_hours_per_day), (0, 0));
    assert_ne!(limit_words(caps.max_vms), "none");
    assert!(caps.limit_hit(1).is_some(), "a limit of 0 refuses");
}

/// TASK-184 item i: every failed request's open limit hit comes from one query, and it agrees
/// with [`open_limit_hit`] request by request - answered ones and other failures left out.
#[test]
fn open_limit_hits_agree_with_one_request_at_a_time() {
    let _serial = crate::test_helpers::serial();
    let s = new_store();
    s.set_setting("human", "compute.max_hours_per_day", "8")
        .unwrap();
    let hit = LimitHit {
        setting: "compute.max_hours_per_day".into(),
        limit: 8,
        used: 6,
        asks: 4,
        raise_to: 10,
    };
    let ids: Vec<String> = (0..4)
        .map(|n| {
            request_compute(
                &s,
                "demo",
                "demo-lead",
                "Standard_B2ms",
                4,
                &format!("r{n}"),
            )
            .unwrap()
            .id
        })
        .collect();
    for id in &ids[..3] {
        not_rented(&s, id, &hit, "hive").unwrap();
    }
    keep_off(&s, &ids[2], "human").unwrap();
    let hits = open_limit_hits(&s).unwrap();
    for id in &ids {
        assert_eq!(
            hits.get(id).cloned(),
            open_limit_hit(&s, id).unwrap(),
            "{id}"
        );
    }
    assert_eq!(hits.len(), 2);
    assert_eq!(refused_today(&s).unwrap().len(), 2);
}

/// TASK-184 (PR 314 review item 2a): the owner's word on a request auto-approve already took
/// under the limits makes it the owner's call, so a limit that fills before the worker's pass
/// does not refuse it; a run's name changes nothing.
#[test]
fn the_owners_approval_also_takes_a_request_hive_approved() {
    let _serial = crate::test_helpers::serial();
    let s = new_store();
    for (k, v) in [("compute.auto_approve", "1"), ("compute.max_vms", "none")] {
        s.set_setting("human", k, v).unwrap();
    }
    s.set_setting("human", "compute.max_hours_per_day", "24")
        .unwrap();
    let r = request_compute(&s, "demo", "human", "Standard_B2ms", 2, "mine").unwrap();
    assert_eq!(r.status, "approved");
    assert!(!owners_call(&r), "auto-approve is hive's word");
    let same = owners_approval(&s, &r.id, "go", "job-20261127T120000Z-abc123").unwrap();
    assert!(!owners_call(&same), "a run is not the owner");
    let got = owners_approval(&s, &r.id, "go", "human").unwrap();
    assert_eq!(got.status, "approved");
    assert!(owners_call(&got), "{got:?}");
    s.set_setting("human", "compute.auto_approve", "0").unwrap();
    let pending = request_compute(&s, "demo", "demo-lead", "Standard_B2ms", 2, "more").unwrap();
    assert_eq!(pending.status, "pending");
    let got = owners_approval(&s, &pending.id, "go", "human").unwrap();
    assert_eq!(got.status, "approved");
    assert!(owners_call(&got));
}

/// TASK-184 item f: the `hive compute approve` hint is the owner's alone and only when a limit
/// held the request - a worker that followed it would approve nothing past a limit and close
/// the owner's proposal - and it names the limit in plain words.
#[test]
fn the_approve_hint_is_the_owners_and_only_past_a_limit() {
    let _serial = crate::test_helpers::serial();
    let s = new_store();
    for (k, v) in [
        ("compute.auto_approve", "1"),
        ("compute.max_vms", "0"),
        ("compute.max_hours_per_day", "none"),
    ] {
        s.set_setting("human", k, v).unwrap();
    }
    let old = crate::hands::set_hands_binary_probe(None);
    let mut clean = Vec::new();
    for key in [
        "HIVE_CONVERSATION",
        "HIVE_JOB",
        "HIVE_SCHEDULE",
        "HIVE_HARNESS",
        "HIVE_AGENT",
    ] {
        clean.push(hive_testutil::unsetenv(key));
    }
    let ask = |c: &mut _| {
        run_cmd(
            c,
            "compute",
            &[
                "request",
                "--size",
                "Standard_B2ms",
                "--hours",
                "2",
                "--reason",
                "build",
            ],
        )
        .unwrap();
    };
    // A job's worker over the limit: pending, no hint.
    {
        let _job = hive_testutil::setenv("HIVE_JOB", "job-20261127T120000Z-abc123");
        let (mut c, out) = ctx_for(&s, "", "demo", false);
        ask(&mut c);
        let said = out.string();
        assert!(said.contains("CR-001 pending"), "{said}");
        assert!(said.contains("waits for the owner"), "{said}");
        assert!(!said.contains("hive compute approve"), "{said}");
    }
    // The owner over the limit: the hint, naming the limit.
    let (mut c, out) = ctx_for(&s, "", "demo", false);
    ask(&mut c);
    let said = out.string();
    assert!(
        said.contains(
            "CR-002 pending: Standard_B2ms for 2h - the limit of extra machines at once is 0"
        ),
        "{said}"
    );
    assert!(said.contains("hive compute approve CR-002"), "{said}");
    // The owner under the limits with auto-approve off: pending for the owner, no hint.
    s.set_setting("human", "compute.max_vms", "none").unwrap();
    s.set_setting("human", "compute.auto_approve", "0").unwrap();
    let (mut c, out) = ctx_for(&s, "", "demo", false);
    ask(&mut c);
    let said = out.string();
    assert!(said.contains("CR-003 pending"), "{said}");
    assert!(!said.contains("hive compute approve"), "{said}");
    drop(clean);
    let _ = crate::hands::set_hands_binary_probe(old);
}

/// TASK-165 items 2 and 4: `none` is its own choice - no limit at all - while 0 rents nothing;
/// a limit refusal reads "Not rented: today's limit of 24 hours is used (12 used, this asks
/// 13)", never "Failed".
#[test]
fn none_lifts_a_rental_limit_and_a_refusal_reads_not_rented() {
    let _serial = crate::test_helpers::serial();
    let s = new_store();
    s.set_setting("human", "compute.max_vms", "none").unwrap();
    s.set_setting("human", "compute.max_hours_per_day", "24")
        .unwrap();
    let mut caps = get_caps(&s).unwrap();
    assert_eq!(caps.max_vms, NO_LIMIT);
    assert_eq!(limit_words(caps.max_vms), "none");
    caps.vms_now = 50;
    caps.hours_today = 12;
    let hit = caps.limit_hit(13).expect("12 + 13 is past 24");
    assert_eq!(
        hit.words(),
        "Not rented: today's limit of 24 hours is used (12 used, this asks 13)"
    );
    assert_eq!(hit.raise_to, 25);
    assert!(caps.limit_hit(12).is_none(), "12 + 12 fits a limit of 24");
    s.set_setting("human", "compute.max_hours_per_day", "unlimited")
        .unwrap();
    let mut caps = get_caps(&s).unwrap();
    caps.vms_now = 50;
    caps.hours_today = 10_000;
    assert!(caps.limit_hit(24).is_none(), "no limit refuses nothing");
}

/// TASK-165 items 1 and 2: a request a limit refused offers Rent it anyway / Rent it and raise
/// the limit to N / Do not rent; it is among today's refusals a limit change offers again until
/// answered, and Rent it anyway files the owner's own request, approved, raising the limit
/// when asked.
#[test]
fn a_refused_request_is_rented_anyway_or_kept_off_by_the_owner() {
    let _serial = crate::test_helpers::serial();
    let s = new_store();
    s.set_setting("human", "compute.max_hours_per_day", "8")
        .unwrap();
    let a = request_compute(&s, "demo", "demo-lead", "Standard_B2ms", 6, "fuzz").unwrap();
    let b = request_compute(&s, "demo", "demo-lead", "Standard_B2ms", 4, "matrix").unwrap();
    let hit = LimitHit {
        setting: "compute.max_hours_per_day".into(),
        limit: 8,
        used: 6,
        asks: 4,
        raise_to: 10,
    };
    for id in [&a.id, &b.id] {
        not_rented(&s, id, &hit, "hive").unwrap();
    }
    let got = get_compute(&s, &b.id).unwrap();
    assert_eq!(
        got.note,
        "Not rented: today's limit of 8 hours is used (6 used, this asks 4)"
    );
    assert_eq!(open_limit_hit(&s, &b.id).unwrap(), Some(hit.clone()));
    assert_eq!(refused_today(&s).unwrap().len(), 2);
    // Do not rent: the row asks no more.
    keep_off(&s, &a.id, "human").unwrap();
    assert_eq!(open_limit_hit(&s, &a.id).unwrap(), None);
    assert!(refile(&s, &a.id, false, "human").is_err());
    // Rent it and raise the limit to 10.
    let new = refile(&s, &b.id, true, "human").unwrap();
    assert_eq!(
        (
            new.status.as_str(),
            new.requested_by.as_str(),
            new.hours,
            new.project.as_str()
        ),
        ("approved", "human", 4, "demo")
    );
    assert!(new.reason.contains(&b.id), "{}", new.reason);
    assert_eq!(s.setting("compute.max_hours_per_day", ""), "10");
    assert!(refused_today(&s).unwrap().is_empty());
}

#[test]
fn a_branch_push_is_held_while_its_newest_delivery_event_is_a_hold_for_that_head() {
    let s = new_store();
    let conn = s.conn().unwrap();
    let branch = "hive/chat-abc123";
    let sha = "0123456789abcdef0123456789abcdef01234567";
    assert_eq!(
        branch_work_key(branch, sha),
        "hive/chat-abc123 0123456789ab"
    );
    assert_eq!(branch_work_key(branch, "0123"), "hive/chat-abc123 0123");
    let held = |sha: &str| branch_push_held(&conn, "demo", branch, sha).unwrap();
    assert!(!held(sha), "nothing recorded");
    let emit = |action: &str, detail: String| {
        hive_bus::emit(&s, "daemon", action, "demo", detail).unwrap();
    };
    emit(
        "land.pr",
        format!(r#"{{"project":"demo","head":"{branch}","number":4,"to":"aaa"}}"#),
    );
    assert!(!held(sha), "a pull request, no hold");
    // The push of the new head was refused: held for exactly this work.
    emit(
        "land.pr-held",
        format!(
            r#"{{"project":"demo","head":"{branch}","work":"{}","note":"the push was refused"}}"#,
            branch_work_key(branch, sha)
        ),
    );
    assert!(held(sha));
    // The branch moved on: the hold was for the older head.
    assert!(!held("fedcba9876543210fedcba9876543210fedcba98"));
    // Another branch's hold, another project's, and a detail that is not
    // JSON say nothing about this one.
    assert!(!branch_push_held(&conn, "demo", "hive/chat-other", sha).unwrap());
    assert!(!branch_push_held(&conn, "elsewhere", branch, sha).unwrap());
    emit("land.pr-held", "not json".to_string());
    assert!(held(sha));
    // Pushed after all: the newest event is the pull request again.
    emit(
        "land.pr",
        format!(r#"{{"project":"demo","head":"{branch}","number":4,"to":"{sha}"}}"#),
    );
    assert!(!held(sha));
}

/// A session of the demo project with the owner's first message stored:
/// the store files its task (`hive_store::Store::session_task_sync`).
fn session_with_task(s: &hive_store::Store, id: &str, title: &str) -> Task {
    s.chat_create(&hive_store::Conversation {
        id: id.into(),
        title: title.into(),
        project: "demo".into(),
        status: "idle".into(),
        created_by: "human".into(),
        ..hive_store::Conversation::default()
    })
    .unwrap();
    s.chat_add_message(
        id,
        "user",
        "the owner's first words",
        &serde_json::Value::Null,
    )
    .unwrap();
    let task = s.chat_get(id).unwrap().unwrap().task_id;
    get(s, &task).unwrap().0
}

#[test]
fn a_sessions_task_is_the_sessions_and_nobody_elses_to_move() {
    let _serial = crate::test_helpers::serial();
    let s = new_store();
    let t = session_with_task(&s, "chat-1", "Fix the footer");
    assert_eq!(
        (
            t.status.as_str(),
            t.origin.as_str(),
            t.lead.as_str(),
            t.job_id.as_str()
        ),
        ("in_progress", "session:chat-1", "", "")
    );
    assert_eq!(t.brief, "the owner's first words");
    assert_eq!(session_task(&t), Some("chat-1"));
    assert_eq!(
        session_task(&new(&s, "demo", "By hand", "", 0, "human").unwrap()),
        None
    );
    assert!(jobs(&s, &t.id).unwrap().is_empty());

    // Every write the board offers on a task is refused with where to go.
    let refused = |e: anyhow::Error| {
        let text = e.to_string();
        assert!(text.contains("is the work of session chat-1"), "{text}");
        assert!(text.contains("hive session wake --id chat-1"), "{text}");
    };
    refused(amend(&s, &t.id, "Another title", "", "", "human").unwrap_err());
    refused(cancel(&s, &t.id, "no longer needed", "human").unwrap_err());
    refused(set_status(&s, &t.id, "done", "human").unwrap_err());
    refused(set_status(&s, &t.id, "cancelled", "human").unwrap_err());
    refused(set_status(&s, &t.id, "review", "demo-lead").unwrap_err());
    refused(reopen(&s, &t.id, "no job", "daemon").unwrap_err());
    refused(set_lead(&s, &t.id, "demo-lead", "", "daemon").unwrap_err());
    refused(send_message(&s, "demo", &t.id, "human", "and the header").unwrap_err());
    refused(send_message(&s, "", &t.id, "demo-lead", "shall I?").unwrap_err());
    let after = get(&s, &t.id).unwrap().0;
    assert_eq!(after, t, "nothing moved");
    assert!(events(&s, "message.sent").is_empty());
    assert!(events(&s, "task.amended").is_empty());

    // The session moves it, and the events name the session, not the owner:
    // an owner's task event makes the daemon plan at once.
    s.chat_set_status("chat-1", "waiting", "a question waits")
        .unwrap();
    assert_eq!(get(&s, &t.id).unwrap().0.status, "review");
    s.chat_set_status("chat-1", "closed", "finished").unwrap();
    assert_eq!(get(&s, &t.id).unwrap().0.status, "done");
    let own: Vec<hive_bus::Event> = events(&s, "task.status")
        .into_iter()
        .chain(events(&s, "task.created"))
        .filter(|e| e.subject == t.id)
        .collect();
    assert_eq!(own.len(), 3, "created, asked, finished: {own:?}");
    for e in &own {
        assert_eq!(e.actor, "chat-1", "{e:?}");
    }
}

#[test]
fn a_sessions_task_is_no_twin_of_a_filed_one_and_fills_no_agents_cap() {
    let _serial = crate::test_helpers::serial();
    let s = new_store();
    // Sessions an agent started (`hive session start`): their tasks carry
    // its name, and are still not tasks it filed.
    for n in 0..AGENT_OPEN_CAP {
        s.chat_create(&hive_store::Conversation {
            id: format!("chat-{n}"),
            title: format!("Session {n}"),
            project: "demo".into(),
            status: "idle".into(),
            created_by: "busy".into(),
            ..hive_store::Conversation::default()
        })
        .unwrap();
        s.chat_add_message(&format!("chat-{n}"), "user", "go", &serde_json::Value::Null)
            .unwrap();
    }
    assert_eq!(
        list(&s, "demo", "in_progress").unwrap().len(),
        AGENT_OPEN_CAP as usize
    );
    let job = Origin::Job("job-1".into());
    // The same title as an open session's task, and a full cap of them.
    let filed = file(&s, "demo", "Session 3", "why", 0, "busy", &job).unwrap();
    assert_eq!(filed.status, "open");
    assert!(suggestions::suggest(&s, "demo", "Session 4", "why", 0, "busy").is_ok());
    // Two filed tasks of one title are still twins.
    let err = file(&s, "demo", "session 3", "why", 0, "other", &job).unwrap_err();
    assert!(err.to_string().contains("Already a task"), "{err}");
}

#[test]
fn a_mistyped_status_filter_is_refused_not_answered_with_an_empty_list() {
    let t = new_store();
    let s = &t.store;
    let errors = [
        crate::tasks::list(s, "", "opne").err(),
        crate::schedules::list(s, "", "opne").err(),
        crate::leads::list(s, "", "opne").err(),
        crate::compute::list_compute(s, "", "opne").err(),
    ];
    for e in errors {
        let e = e.expect("refused").to_string();
        assert!(e.contains("Unknown status \"opne\""), "{e}");
    }
    assert!(crate::tasks::list(s, "", "open").unwrap().is_empty());
}
