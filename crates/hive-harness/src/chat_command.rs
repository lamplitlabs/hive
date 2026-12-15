//! `hive session` (alias `hive chat`): the hub's sessions from the
//! command line - list them, read one, `attach` a project from inside a
//! session's own agent (the brief tells it to), and `wake` a session's
//! agent from a script it left running (the "I am done" signal of a long
//! job). The store, the wire and the hub's /chat URLs keep the older name.
use crate::conversation::{CONVERSATION_ENV, START_ACTION, WAKE_ACTION, attach_workspace};
use anyhow::Result;
use hive_cli::{Command, Context, FlagSet, errorf, register as cli_register, write_json};
use serde_json::json;
use std::io::Write;
use std::sync::Once;

static REGISTER: Once = Once::new();

const USAGE: &str = "hive session list [--all] [--json]\n       hive session show ID [--json]\n       hive session attach SLUG [--id ID]\n       hive session wake [--id ID] MESSAGE...\n       hive session start --project P [--title T] --brief-file F\n       hive session start --from ID [--project P] [--title T] --brief-file F";

pub fn register() {
    REGISTER.call_once(|| {
        cli_register(Command {
            name: "session".into(),
            group: "human".into(),
            summary:
                "the hub's sessions: list them, read one, start one from a brief or split one off another, attach a project from inside one, wake one's agent from a script"
                    .into(),
            usage: USAGE.into(),
            aliases: vec!["chat".into()],
            no_store: false,
            read_only: false,
            raw: false,
            run,
            flags: Some(flags),
        });
    });
}

fn flags(fs: &mut FlagSet) {
    fs.bool_var("all", false, "list archived sessions too");
    fs.string_var(
        "title",
        "",
        "start: the new session's title (default: the brief's first line)",
    );
    fs.string_var(
        "brief-file",
        "",
        "start: the file holding the new session's first message (- reads standard input)",
    );
    fs.string_var(
        "from",
        "",
        "start: split the new session off session ID: it carries that session's conversation",
    );
    fs.string_var(
        "id",
        "",
        &format!("the session to attach or wake (default: ${CONVERSATION_ENV}, set inside a session's agent and in the shells it starts)"),
    );
}

/// The session a verb run from inside an agent's shell means: `--id`,
/// else the environment the harness sets there.
fn conversation_id(fs: &FlagSet, verb: &str) -> Result<String> {
    let mut id = fs.get_string("id");
    if id.is_empty() {
        id = std::env::var(CONVERSATION_ENV).unwrap_or_default();
    }
    if id.is_empty() {
        return Err(errorf(
            2,
            &format!("hive session {verb}: which session?"),
            &format!("Run it from inside a session's agent (${CONVERSATION_ENV} is set there, and in the scripts it starts) or pass --id."),
            &format!("hive session {verb} --id chat-... ..."),
        )
        .into());
    }
    Ok(id)
}

fn run(c: &mut Context, fs: &FlagSet, args: &[String]) -> Result<()> {
    let Some(s) = c.store.clone() else {
        return Err(errorf(2, "hive session: no store", "", hive_cli::NO_STORE_FIX).into());
    };
    let verb = args.first().map(String::as_str).unwrap_or("list");
    match (verb, args.len()) {
        ("list", 1) | ("list", 0) => {
            let rows = s.chat_list(fs.get_bool("all"), 200)?;
            if c.json {
                return write_json(c.out.as_mut(), &rows);
            }
            if rows.is_empty() {
                writeln!(c.out, "No sessions yet. Start one in the hub: Sessions.")?;
                return Ok(());
            }
            for r in rows {
                writeln!(
                    c.out,
                    "{}  {:<8} {:<16} {}",
                    r.id,
                    r.status,
                    // A work session has no project: it works on the
                    // owner's files, and says so where the project stands.
                    if r.is_work() {
                        "work"
                    } else if r.project.is_empty() {
                        "(no project)"
                    } else {
                        r.project.as_str()
                    },
                    r.title
                )?;
            }
            Ok(())
        }
        ("show", 2) => {
            let id = &args[1];
            let Some(row) = s.chat_get(id)? else {
                return Err(errorf(
                    2,
                    &format!("hive session show: no session {id}"),
                    "",
                    "hive session list --all",
                )
                .into());
            };
            let messages = s.chat_messages(id, 0)?;
            if c.json {
                return write_json(
                    c.out.as_mut(),
                    &json!({"conversation": row, "messages": messages}),
                );
            }
            writeln!(c.out, "{}  {}", row.id, row.title)?;
            writeln!(
                c.out,
                "status {}{}  project {}  branch {}  turns {}  harness session {}",
                row.status,
                if row.note.is_empty() {
                    String::new()
                } else {
                    format!(" ({})", row.note)
                },
                if row.project.is_empty() {
                    "-"
                } else {
                    &row.project
                },
                if row.branch.is_empty() {
                    "-"
                } else {
                    &row.branch
                },
                row.turns,
                if row.session_id.is_empty() {
                    "-"
                } else {
                    &row.session_id
                },
            )?;
            if !row.task_id.is_empty() {
                // Its work as the board lists it (`hive task show`).
                writeln!(c.out, "task {}", row.task_id)?;
            }
            if row.is_work() {
                // Desk work on the owner's files: the folder they picked,
                // or the session's own (its cwd) when they picked none.
                writeln!(
                    c.out,
                    "work session  folder {}",
                    if row.folder.is_empty() {
                        "its own"
                    } else {
                        &row.folder
                    }
                )?;
            }
            if !row.cwd.is_empty() {
                writeln!(c.out, "cwd {}", row.cwd)?;
            }
            // A running turn shows what it is doing: its transcript stays
            // empty until it replies.
            if matches!(row.status.as_str(), "running" | "waiting") {
                let steps = crate::conversation::recent_steps(&s, &row.session_id);
                if !steps.is_empty() {
                    writeln!(c.out, "{steps}")?;
                }
            }
            if row.lockdown {
                writeln!(
                    c.out,
                    "lockdown (sandbox): network off, writes confined to the {}, no fetch/web_search/MCP, credentials unreadable",
                    if row.is_work() { "folder" } else { "worktree" }
                )?;
            }
            for m in messages {
                writeln!(c.out)?;
                writeln!(c.out, "[{}] {}", m.role, m.at)?;
                writeln!(c.out, "{}", m.content.trim_end())?;
            }
            Ok(())
        }
        ("wake", n) if n >= 2 => {
            let id = conversation_id(fs, "wake")?;
            let text = args[1..].join(" ");
            if text.trim().is_empty() {
                return Err(errorf(
                    2,
                    "hive session wake: the message is empty",
                    "Say what ended and how, in one line; the agent reads the rest from your log file.",
                    "hive session wake \"benchmark done: exit 0, results in /tmp/bench.csv\"",
                )
                .into());
            }
            let Some(row) = s.chat_get(&id)? else {
                return Err(errorf(
                    2,
                    &format!("hive session wake: no session {id}"),
                    "",
                    "hive session list --all",
                )
                .into());
            };
            if row.status == "archived" {
                return Err(errorf(
                    2,
                    &format!("hive session wake: session {id} is archived"),
                    "Nothing listens there any more.",
                    "hive session list",
                )
                .into());
            }
            let actor = crate::commands::actor_of(c);
            s.event(&actor, WAKE_ACTION, &id, json!({"text": text}))?;
            if c.json {
                return write_json(c.out.as_mut(), &json!({"id": id, "text": text}));
            }
            writeln!(
                c.out,
                "Woke session {id}: the hub gives its agent a turn on your message."
            )?;
            Ok(())
        }
        ("start", 1) => {
            // `--from ID`: the new session is split off that one and
            // carries its conversation.
            let from = fs.get_string("from").trim().to_string();
            let source = if from.is_empty() {
                None
            } else {
                match s.chat_get(&from)? {
                    Some(row) => Some(row),
                    None => {
                        return Err(errorf(
                            2,
                            &format!("hive session start: no session {from}"),
                            "--from names the session the new one is split off.",
                            "hive session list --all",
                        )
                        .into());
                    }
                }
            };
            // A split works in its source's project unless one is named:
            // the project of the shell the command runs in ($HIVE_PROJECT,
            // the checkout) is not a choice made for the new session.
            let project = match &source {
                Some(_) if !fs.is_set("project") => String::new(),
                _ => c.project.trim().to_string(),
            };
            if project.is_empty() && source.is_none() {
                return Err(errorf(
                    2,
                    "hive session start: which project?",
                    "A session works in one project; name it, or split the session off another with --from ID.",
                    "hive session start --project P --title T --brief-file F",
                )
                .into());
            }
            if !project.is_empty()
                && let Some(src) = &source
                && src.is_work()
            {
                return Err(errorf(
                    2,
                    &format!(
                        "hive session start: session {from} is a work session and has no project"
                    ),
                    "A session split off a work session is a work session too.",
                    &format!("hive session start --from {from} --brief-file F"),
                )
                .into());
            }
            if !project.is_empty() {
                match s.project(&project)? {
                    Some(p) if p.status == "active" => {}
                    Some(p) => {
                        return Err(errorf(
                            2,
                            &format!("hive session start: project {project} is {}", p.status),
                            "",
                            "hive project list",
                        )
                        .into());
                    }
                    None => {
                        return Err(errorf(
                            2,
                            &format!("hive session start: no project {project}"),
                            "",
                            "hive project list",
                        )
                        .into());
                    }
                }
            }
            let file = fs.get_string("brief-file");
            let text = match file.as_str() {
                "" => String::new(),
                "-" => {
                    let mut buf = String::new();
                    std::io::Read::read_to_string(&mut std::io::stdin(), &mut buf)?;
                    buf
                }
                path => std::fs::read_to_string(path).map_err(|e| {
                    errorf(
                        2,
                        &format!("hive session start: cannot read {path}: {e}"),
                        "",
                        "hive session start --project P --title T --brief-file F",
                    )
                })?,
            };
            if text.trim().is_empty() {
                return Err(errorf(
                    2,
                    "hive session start: the brief is empty",
                    "Write the session's first message into a file and pass --brief-file.",
                    "hive session start --project P --title T --brief-file F",
                )
                .into());
            }
            let title = fs.get_string("title").trim().to_string();
            let actor = crate::commands::actor_of(c);
            let titled = if title.is_empty() {
                String::new()
            } else {
                format!(" titled {title:?}")
            };
            if let Some(src) = &source {
                // The event's subject is the project the session will work
                // in, as for a plain start; the hub reads the project to
                // use from the detail (empty: the source's).
                let subject = if project.is_empty() {
                    src.project.clone()
                } else {
                    project.clone()
                };
                s.event(
                    &actor,
                    START_ACTION,
                    &subject,
                    json!({"title": title, "project": project, "text": text, "split_from": from}),
                )?;
                if c.json {
                    return write_json(
                        c.out.as_mut(),
                        &json!({"project": subject, "title": title, "split_from": from}),
                    );
                }
                writeln!(
                    c.out,
                    "Asked the hub to start a session split off {from}{}{titled}: it carries that session's conversation and has a workspace of its own, and it opens in the console's Sessions within seconds while a hub runs, or when the next one starts.",
                    if subject.is_empty() {
                        String::new()
                    } else {
                        format!(" on {subject}")
                    }
                )?;
                return Ok(());
            }
            s.event(
                &actor,
                START_ACTION,
                &project,
                json!({"title": title, "project": project, "text": text}),
            )?;
            if c.json {
                return write_json(c.out.as_mut(), &json!({"project": project, "title": title}));
            }
            writeln!(
                c.out,
                "Asked the hub to start a session on {project}{titled}: it opens in the console's Sessions within seconds while a hub runs, or when the next one starts."
            )?;
            Ok(())
        }
        ("attach", 2) => {
            let slug = &args[1];
            let id = conversation_id(fs, "attach")?;
            let home = s.home.clone();
            let attached = attach_workspace(&s, &home, &id, slug)?;
            if c.json {
                return write_json(c.out.as_mut(), &attached);
            }
            writeln!(
                c.out,
                "Session {} now works in {} (project {}, branch {} from {}).",
                attached.id, attached.cwd, attached.project, attached.branch, attached.base
            )?;
            writeln!(
                c.out,
                "The move takes effect after this turn: finish your reply now; the next turn starts there by itself."
            )?;
            Ok(())
        }
        _ => Err(errorf(
            2,
            &format!(
                "hive session: unknown or incomplete command {:?}",
                args.join(" ")
            ),
            "",
            USAGE,
        )
        .into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hive_cli::Buffer;
    use hive_store::{Options, Store};

    fn store(home: &std::path::Path) -> Store {
        hive_testutil::neutralize_runner_environment();
        Store::open(Options {
            home: home.display().to_string(),
            create: true,
            now: "2026-11-02T03:00:00Z".into(),
            ..Options::default()
        })
        .expect("store")
    }

    fn invoke(s: &Store, flags: &[(&str, &str)], args: &[&str]) -> (String, String, i32) {
        register();
        let out = Buffer::new();
        let err = Buffer::new();
        let mut c = Context {
            store: Some(s.clone()),
            home: s.home.clone(),
            out: Box::new(out.clone()),
            err: Box::new(err.clone()),
            json: false,
            quiet: false,
            color: false,
            agent: "build.sh".into(),
            project: "".into(),
            session: "".into(),
            now: "2026-11-02T03:00:00Z".into(),
            args: Vec::new(),
        };
        let cmd = hive_cli::lookup("session").unwrap();
        let mut fs = FlagSet::new("session");
        (cmd.flags.unwrap())(&mut fs);
        fs.string_var("project", "", "the CLI's global flag");
        for (name, value) in flags {
            // --project is the CLI's global flag: it reaches a command as
            // the context's project, and as a set flag when it was written
            // out. `ambient-project` is the one of the shell the command
            // runs in ($HIVE_PROJECT): the context's project alone.
            if *name == "ambient-project" {
                c.project = (*value).to_string();
                continue;
            }
            if *name == "project" {
                c.project = (*value).to_string();
            }
            fs.set(name, value).expect("flag");
        }
        let argv: Vec<String> = args.iter().map(|s| (*s).to_string()).collect();
        let code = match (cmd.run)(&mut c, &fs, &argv) {
            Ok(()) => 0,
            Err(e) => {
                if let Some(ce) = e.downcast_ref::<hive_cli::Error>() {
                    let _ = write!(c.err, "{ce}");
                    ce.exit_code()
                } else {
                    let _ = write!(c.err, "{e}");
                    1
                }
            }
        };
        (out.string(), err.string(), code)
    }

    fn conversation(s: &Store, id: &str, status: &str) {
        s.chat_create(&hive_store::Conversation {
            id: id.into(),
            title: "soak".into(),
            status: status.into(),
            created_by: "owner".into(),
            ..Default::default()
        })
        .expect("conversation");
    }

    #[test]
    fn start_publishes_the_brief_for_the_hub() {
        let dir = tempfile::tempdir().unwrap();
        let s = store(dir.path());
        s.conn()
            .unwrap()
            .execute(
                "INSERT INTO projects (slug, name, path, added_at) VALUES ('demo', 'Demo', ?, ?)",
                rusqlite::params![dir.path().display().to_string(), s.now()],
            )
            .unwrap();
        let brief = dir.path().join("brief.md");
        std::fs::write(&brief, "The queue stands still.\nLook into it.\n").unwrap();
        let brief = brief.display().to_string();
        let (out, err, code) = invoke(
            &s,
            &[
                ("project", "demo"),
                ("title", "Doctor"),
                ("brief-file", &brief),
            ],
            &["start"],
        );
        assert_eq!(code, 0, "{out}{err}");
        assert!(out.contains("start a session on demo"), "{out}");
        let starts = hive_bus::since(
            &s,
            0,
            hive_bus::Filter {
                actions: vec![START_ACTION.to_string()],
                ..Default::default()
            },
            10,
        )
        .unwrap();
        assert_eq!(starts.len(), 1);
        let d: serde_json::Value = serde_json::from_str(&starts[0].detail).unwrap();
        assert_eq!(d["project"], "demo");
        assert_eq!(d["title"], "Doctor");
        assert!(
            d["text"]
                .as_str()
                .unwrap()
                .starts_with("The queue stands still.")
        );
        let (_, err, code) = invoke(
            &s,
            &[("project", "nope"), ("brief-file", &brief)],
            &["start"],
        );
        assert_eq!(code, 2, "{err}");
        let (_, err, code) = invoke(&s, &[("brief-file", &brief)], &["start"]);
        assert_eq!(code, 2, "{err}");
        assert!(err.contains("which project"), "{err}");
    }

    /// `start --from ID` asks the hub for a session split off ID: the
    /// event names the source, and the project is the source's unless one
    /// is written out - the project of the shell the command runs in is
    /// not taken for a choice.
    #[test]
    fn start_from_publishes_a_split_and_needs_no_project() {
        let dir = tempfile::tempdir().unwrap();
        let s = store(dir.path());
        for slug in ["demo", "other"] {
            s.conn()
                .unwrap()
                .execute(
                    "INSERT INTO projects (slug, name, path, added_at) VALUES (?, ?, ?, ?)",
                    rusqlite::params![
                        slug,
                        slug,
                        dir.path().join(slug).display().to_string(),
                        s.now()
                    ],
                )
                .unwrap();
        }
        s.chat_create(&hive_store::Conversation {
            id: "chat-queue".into(),
            title: "Fix the queue".into(),
            project: "demo".into(),
            status: "closed".into(),
            created_by: "owner".into(),
            ..Default::default()
        })
        .expect("conversation");
        s.chat_create(&hive_store::Conversation {
            id: "chat-desk".into(),
            title: "Receipts".into(),
            status: "idle".into(),
            created_by: "owner".into(),
            mode: "work".into(),
            ..Default::default()
        })
        .expect("conversation");
        let brief = dir.path().join("brief.md");
        std::fs::write(&brief, "Now look at the retry.\n").unwrap();
        let brief = brief.display().to_string();
        let starts = |s: &Store| -> Vec<serde_json::Value> {
            hive_bus::since(
                s,
                0,
                hive_bus::Filter {
                    actions: vec![START_ACTION.to_string()],
                    ..Default::default()
                },
                10,
            )
            .unwrap()
            .iter()
            .map(|e| {
                let mut d: serde_json::Value = serde_json::from_str(&e.detail).unwrap();
                d["subject"] = json!(e.subject);
                d["actor"] = json!(e.actor);
                d
            })
            .collect()
        };

        // No project named: the source's, also from a shell that stands
        // in another project.
        let (out, err, code) = invoke(
            &s,
            &[
                ("from", "chat-queue"),
                ("ambient-project", "other"),
                ("title", "Retry"),
                ("brief-file", &brief),
            ],
            &["start"],
        );
        assert_eq!(code, 0, "{out}{err}");
        assert!(
            out.contains("start a session split off chat-queue on demo titled \"Retry\"")
                && out.contains("it carries that session's conversation"),
            "{out}"
        );
        let d = starts(&s);
        assert_eq!(d.len(), 1, "{d:?}");
        assert_eq!(d[0]["split_from"], "chat-queue");
        assert_eq!(d[0]["project"], "", "the hub takes the source's project");
        assert_eq!(d[0]["subject"], "demo");
        assert_eq!(d[0]["title"], "Retry");
        assert_eq!(d[0]["actor"], "build.sh");
        assert!(
            d[0]["text"]
                .as_str()
                .unwrap()
                .starts_with("Now look at the retry.")
        );

        // A project written out is the new session's.
        let (out, err, code) = invoke(
            &s,
            &[
                ("from", "chat-queue"),
                ("project", "other"),
                ("brief-file", &brief),
            ],
            &["start"],
        );
        assert_eq!(code, 0, "{out}{err}");
        assert!(
            out.contains("start a session split off chat-queue on other:"),
            "{out}"
        );
        let d = starts(&s);
        assert_eq!(d[1]["split_from"], "chat-queue");
        assert_eq!(d[1]["project"], "other");

        // A work session has no project, and its split needs none.
        let (out, err, code) = invoke(
            &s,
            &[("from", "chat-desk"), ("brief-file", &brief)],
            &["start"],
        );
        assert_eq!(code, 0, "{out}{err}");
        assert!(
            out.contains("start a session split off chat-desk:"),
            "{out}"
        );
        let d = starts(&s);
        assert_eq!(d[2]["split_from"], "chat-desk");
        assert_eq!(d[2]["project"], "");
        assert_eq!(d[2]["subject"], "");

        // What it refuses: a source that does not exist, a project for a
        // work session, a project that does not exist, an empty brief.
        let (_, err, code) = invoke(
            &s,
            &[("from", "chat-gone"), ("brief-file", &brief)],
            &["start"],
        );
        assert_eq!(code, 2, "{err}");
        assert!(err.contains("no session chat-gone"), "{err}");
        let (_, err, code) = invoke(
            &s,
            &[
                ("from", "chat-desk"),
                ("project", "demo"),
                ("brief-file", &brief),
            ],
            &["start"],
        );
        assert_eq!(code, 2, "{err}");
        assert!(
            err.contains("is a work session and has no project"),
            "{err}"
        );
        let (_, err, code) = invoke(
            &s,
            &[
                ("from", "chat-queue"),
                ("project", "nope"),
                ("brief-file", &brief),
            ],
            &["start"],
        );
        assert_eq!(code, 2, "{err}");
        assert!(err.contains("no project nope"), "{err}");
        let (_, err, code) = invoke(&s, &[("from", "chat-queue")], &["start"]);
        assert_eq!(code, 2, "{err}");
        assert!(err.contains("the brief is empty"), "{err}");
        assert_eq!(starts(&s).len(), 3, "a refused start publishes nothing");
    }

    fn wakes(s: &Store) -> Vec<hive_bus::Event> {
        hive_bus::since(
            s,
            0,
            hive_bus::Filter {
                actions: vec![WAKE_ACTION.to_string()],
                ..Default::default()
            },
            0,
        )
        .expect("events")
    }

    /// Run with no store open, the command says how to make one.
    #[test]
    fn session_with_no_store_says_how_to_make_one() {
        register();
        let cmd = hive_cli::lookup("session").unwrap();
        let mut fs = FlagSet::new("session");
        (cmd.flags.unwrap())(&mut fs);
        let mut c = Context {
            store: None,
            home: String::new(),
            out: Box::new(Buffer::new()),
            err: Box::new(Buffer::new()),
            json: false,
            quiet: false,
            color: false,
            agent: String::new(),
            project: String::new(),
            session: String::new(),
            now: String::new(),
            args: Vec::new(),
        };
        let err = (cmd.run)(&mut c, &fs, &["list".to_string()]).unwrap_err();
        let ce = err.downcast_ref::<hive_cli::Error>().expect("a cli error");
        assert_eq!(ce.exit_code(), 2);
        assert_eq!(
            err.to_string(),
            "hive session: no store\n  fix: hive init --store-only (or hive init <project-path> to register a project as well)"
        );
    }

    #[test]
    fn session_is_the_name_and_chat_still_works() {
        register();
        let session = hive_cli::lookup("session").expect("hive session");
        let chat = hive_cli::lookup("chat").expect("hive chat still resolves");
        assert_eq!(session.name, "session");
        assert_eq!(chat.name, "session", "chat is an alias of session");
        assert_eq!(session.aliases, vec!["chat".to_string()]);
        assert!(session.usage.starts_with("hive session list"));
        assert!(!session.summary.contains("conversation"));
    }

    /// A work session reads as one in a terminal: `work` where a project
    /// stands in the list, and its folder when shown.
    #[test]
    fn a_work_session_is_listed_and_shown_with_its_folder() {
        let _env = hive_testutil::env_lock();
        let home = tempfile::tempdir().expect("tempdir");
        let s = store(home.path());
        conversation(&s, "chat-1", "idle");
        for (id, folder, lockdown) in [
            ("chat-2", "/Users/me/Documents/Finance", true),
            ("chat-3", "", false),
        ] {
            s.chat_create(&hive_store::Conversation {
                id: id.into(),
                title: "Q3 totals".into(),
                status: "idle".into(),
                created_by: "owner".into(),
                mode: "work".into(),
                folder: folder.into(),
                lockdown,
                ..Default::default()
            })
            .expect("work conversation");
        }
        let (out, err, code) = invoke(&s, &[], &["list"]);
        assert_eq!(code, 0, "{err}");
        let line = |id: &str| {
            out.lines()
                .find(|l| l.starts_with(id))
                .unwrap_or_else(|| panic!("no {id} in {out}"))
                .to_string()
        };
        assert_eq!(line("chat-1"), "chat-1  idle     (no project)     soak");
        assert_eq!(
            line("chat-2"),
            "chat-2  idle     work             Q3 totals"
        );

        let (out, err, code) = invoke(&s, &[], &["show", "chat-2"]);
        assert_eq!(code, 0, "{err}");
        assert!(
            out.contains("\nwork session  folder /Users/me/Documents/Finance\n"),
            "{out}"
        );
        assert!(
            out.contains("writes confined to the folder,") && !out.contains("worktree"),
            "{out}"
        );
        let (out, _, _) = invoke(&s, &[], &["show", "chat-3"]);
        assert!(out.contains("\nwork session  folder its own\n"), "{out}");
        // A code session says nothing of a folder.
        let (out, _, _) = invoke(&s, &[], &["show", "chat-1"]);
        assert!(!out.contains("work session"), "{out}");
    }

    #[test]
    fn wake_writes_the_bus_event_for_the_conversation_the_shell_belongs_to() {
        let _env = hive_testutil::env_lock();
        let home = tempfile::tempdir().expect("tempdir");
        let s = store(home.path());
        conversation(&s, "chat-1", "idle");
        conversation(&s, "chat-2", "archived");

        // Without --id, the conversation is the one the harness named in
        // the shell's environment.
        let _guard = hive_testutil::setenv(CONVERSATION_ENV, "chat-1");
        let (out, err, code) = invoke(&s, &[], &["wake", "build", "passed:", "212 tests ok"]);
        assert_eq!(code, 0, "{err}");
        assert!(out.starts_with("Woke session chat-1:"), "{out}");
        let events = wakes(&s);
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].subject, "chat-1");
        assert_eq!(events[0].actor, "build.sh");
        let detail: serde_json::Value = serde_json::from_str(&events[0].detail).unwrap();
        assert_eq!(detail["text"], "build passed: 212 tests ok");

        // --id wins over the environment; an archived conversation and an
        // unknown one are refused, and so is an empty message.
        let (_, err, code) = invoke(&s, &[("id", "chat-2")], &["wake", "done"]);
        assert_eq!(code, 2);
        assert!(err.contains("chat-2 is archived"), "{err}");
        let (_, err, code) = invoke(&s, &[("id", "chat-9")], &["wake", "done"]);
        assert_eq!(code, 2);
        assert!(err.contains("no session chat-9"), "{err}");
        let (_, err, code) = invoke(&s, &[], &["wake", "  "]);
        assert_eq!(code, 2);
        assert!(err.contains("the message is empty"), "{err}");
        let (_, err, code) = invoke(&s, &[], &["wake"]);
        assert_eq!(code, 2);
        assert!(err.contains("unknown or incomplete"), "{err}");
        assert_eq!(wakes(&s).len(), 1, "refusals write nothing");
    }

    #[test]
    fn wake_outside_a_conversation_says_which_one_it_needs() {
        let _env = hive_testutil::env_lock();
        let home = tempfile::tempdir().expect("tempdir");
        let s = store(home.path());
        let _guard = hive_testutil::setenv(CONVERSATION_ENV, "");
        let (_, err, code) = invoke(&s, &[], &["wake", "done"]);
        assert_eq!(code, 2);
        assert!(err.contains("which session?"), "{err}");
        assert!(err.contains("--id"), "{err}");
        assert!(wakes(&s).is_empty());
    }
}
