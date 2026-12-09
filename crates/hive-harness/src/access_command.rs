//! `hive access`: what an agent in a session runs once the owner answered
//! its access card ([`crate::access`]).
//!
//! `hive access run -- PROGRAM ARGS...` starts one of 1Password's own
//! programs so that macOS judges the program itself and not `hive`: the
//! 1Password app's files are kept from everything Hive starts, and its
//! command line finds no account otherwise. It runs only in a session whose
//! owner pressed "Allow in this session" on the card, and only a program
//! signed by 1Password. `hive access status` says whether that is so, and
//! `hive access end` takes the yes back.
use crate::access::{exec_target, find_program, onepassword_key, signed_by_onepassword};
use crate::conversation::CONVERSATION_ENV;
use anyhow::Result;
use hive_cli::{Command, Context, FlagSet, errorf, register as cli_register, write_json};
use serde_json::json;
use std::io::Write;
use std::sync::Once;

static REGISTER: Once = Once::new();

const USAGE: &str = "hive access run -- PROGRAM [ARGS...]\n       hive access status [--id ID] [--json]\n       hive access end [--id ID]";

pub fn register() {
    REGISTER.call_once(|| {
        cli_register(Command {
            name: "access".into(),
            group: "human".into(),
            summary:
                "what a session's owner allowed its agent: run a 1Password program as itself, see the grant, end it"
                    .into(),
            usage: USAGE.into(),
            aliases: Vec::new(),
            no_store: false,
            read_only: false,
            raw: false,
            run,
            flags: Some(flags),
        });
    });
}

fn flags(fs: &mut FlagSet) {
    fs.string_var(
        "id",
        "",
        &format!(
            "status, end: the session (default: ${CONVERSATION_ENV}, set in the shells a session's agent starts)"
        ),
    );
}

fn session_id(fs: &FlagSet, verb: &str) -> Result<String> {
    let mut id = fs.get_string("id");
    if id.is_empty() {
        id = std::env::var(CONVERSATION_ENV).unwrap_or_default();
    }
    if id.is_empty() {
        return Err(errorf(
            2,
            &format!("hive access {verb}: which session?"),
            &format!("Run it from inside a session's agent (${CONVERSATION_ENV} is set there) or pass --id."),
            &format!("hive access {verb} --id chat-..."),
        )
        .into());
    }
    Ok(id)
}

fn run(c: &mut Context, fs: &FlagSet, args: &[String]) -> Result<()> {
    let Some(s) = c.store.clone() else {
        return Err(errorf(2, "hive access: no store", "", hive_cli::NO_STORE_FIX).into());
    };
    let verb = args.first().map(String::as_str).unwrap_or("");
    let allowed = |id: &str| -> Result<String> {
        if s.chat_get(id)?.is_none() {
            return Err(errorf(
                2,
                &format!("hive access {verb}: no such session: {id}"),
                "",
                "hive session list",
            )
            .into());
        }
        // Absent, or emptied when it was ended: both are a no.
        let (at, _) = s.meta(&onepassword_key(id))?;
        Ok(at)
    };
    match verb {
        "status" => {
            let id = session_id(fs, verb)?;
            let at = allowed(&id)?;
            if c.json {
                return write_json(
                    &mut c.out,
                    &json!({"session": id, "onepassword": !at.is_empty(), "since": at}),
                );
            }
            if at.is_empty() {
                writeln!(c.out, "1Password: not allowed in session {id}")?;
            } else {
                writeln!(c.out, "1Password: allowed in session {id} since {at}")?;
            }
            Ok(())
        }
        "end" => {
            let id = session_id(fs, verb)?;
            let at = allowed(&id)?;
            if at.is_empty() {
                writeln!(c.out, "1Password was not allowed in session {id}")?;
            } else {
                s.set_meta(&onepassword_key(&id), "")?;
                writeln!(c.out, "1Password is no longer allowed in session {id}")?;
            }
            Ok(())
        }
        "run" => {
            // For the session whose shell this is: the owner's yes was
            // given to one session. This stops a slip (reaching for
            // another session's yes by its id); an agent that sets the
            // variable itself is not stopped here, see `crate::access`.
            if !fs.get_string("id").is_empty() {
                return Err(errorf(
                    2,
                    "hive access run takes no --id",
                    "It runs for the session whose shell it is started from.",
                    "hive access run -- op whoami",
                )
                .into());
            }
            let id = session_id(fs, verb)?;
            let rest = &args[1..];
            let Some(name) = rest.first() else {
                return Err(errorf(
                    2,
                    "hive access run: which program?",
                    "It starts one of 1Password's own programs as itself.",
                    "hive access run -- op whoami",
                )
                .into());
            };
            if allowed(&id)?.is_empty() {
                return Err(errorf(
                    1,
                    &format!("hive access run: 1Password is not allowed in session {id}"),
                    "The owner allows it on a card in the session; nothing else does.",
                    "Ask with the access tool (what: 1password), and wait for the owner's answer.",
                )
                .into());
            }
            let path_var = std::env::var("PATH").unwrap_or_default();
            let Some(program) = find_program(name, &path_var) else {
                return Err(errorf(
                    1,
                    &format!("hive access run: no program {name:?}"),
                    "It is not a file, and not on PATH.",
                    "Give 1Password's program by name (op) or by its full path.",
                )
                .into());
            };
            if let Err(why) = signed_by_onepassword(&program) {
                return Err(errorf(
                    1,
                    &format!("hive access run: {why}"),
                    "Only 1Password's own programs are started as themselves: the owner's yes was for 1Password, and another program started this way would reach whatever macOS lets it reach on its own.",
                    "Run that program plainly; ask with the access tool for a folder it needs.",
                )
                .into());
            }
            // The buffered words go out before this process becomes the
            // program.
            c.out.flush()?;
            let why = exec_target(&program, &rest[1..]);
            Err(errorf(
                1,
                &format!("hive access run: could not start {}", program.display()),
                &why.to_string(),
                "Run it again; if it keeps failing, say so to the owner.",
            )
            .into())
        }
        _ => Err(errorf(2, &format!("hive access: unknown verb {verb:?}"), "", USAGE).into()),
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
            now: "2026-12-09T06:00:00Z".into(),
            ..Options::default()
        })
        .expect("store")
    }

    fn invoke(
        s: &Store,
        json: bool,
        flags: &[(&str, &str)],
        args: &[&str],
    ) -> (String, String, i32) {
        register();
        let out = Buffer::new();
        let err = Buffer::new();
        let mut c = Context {
            store: Some(s.clone()),
            home: s.home.clone(),
            out: Box::new(out.clone()),
            err: Box::new(err.clone()),
            json,
            quiet: false,
            color: false,
            agent: "".into(),
            project: "".into(),
            session: "".into(),
            now: "2026-12-09T06:00:00Z".into(),
            args: Vec::new(),
        };
        let cmd = hive_cli::lookup("access").unwrap();
        let mut fs = FlagSet::new("access");
        (cmd.flags.unwrap())(&mut fs);
        for (name, value) in flags {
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

    fn session(s: &Store, id: &str) {
        s.chat_create(&hive_store::Conversation {
            id: id.into(),
            title: "sign in".into(),
            status: "idle".into(),
            created_by: "owner".into(),
            ..Default::default()
        })
        .expect("session");
    }

    /// `run` starts nothing without the owner's yes for that very session,
    /// and nothing that is not 1Password's own program. (What it does
    /// start replaces the process, so a test cannot run that part: it is
    /// tried by hand, docs/security.md.)
    #[test]
    fn run_refuses_without_the_owners_yes_and_anything_not_1passwords() {
        let _env = hive_testutil::env_lock();
        let home = tempfile::tempdir().expect("tempdir");
        let s = store(home.path());
        session(&s, "chat-1");
        session(&s, "chat-2");
        let _guard = hive_testutil::setenv(CONVERSATION_ENV, "chat-1");

        let (_, err, code) = invoke(&s, false, &[], &["run", "/bin/ls"]);
        assert_eq!(code, 1);
        assert!(
            err.contains("1Password is not allowed in session chat-1"),
            "{err}"
        );
        assert!(err.contains("access tool (what: 1password)"), "{err}");

        // The yes of another session is not this one's.
        s.set_meta(&onepassword_key("chat-2"), "2026-12-09T06:00:00Z")
            .unwrap();
        let (_, err, code) = invoke(&s, false, &[], &["run", "/bin/ls"]);
        assert_eq!(code, 1);
        assert!(err.contains("not allowed in session chat-1"), "{err}");

        // With the yes: still only a program there is, and only 1Password's.
        s.set_meta(&onepassword_key("chat-1"), "2026-12-09T06:00:00Z")
            .unwrap();
        let (_, err, code) = invoke(&s, false, &[], &["run"]);
        assert_eq!(code, 2);
        assert!(err.contains("which program?"), "{err}");
        let (_, err, code) = invoke(&s, false, &[], &["run", "/nonexistent/hive-test-op"]);
        assert_eq!(code, 1);
        assert!(
            err.contains("no program \"/nonexistent/hive-test-op\""),
            "{err}"
        );
        #[cfg(target_os = "macos")]
        {
            let (out, err, code) = invoke(&s, false, &[], &["run", "/bin/ls", "/"]);
            assert_eq!(code, 1);
            assert!(err.contains("/bin/ls is not signed by 1Password"), "{err}");
            assert!(out.is_empty(), "it ran: {out}");
            // A script that calls itself op is not 1Password's either.
            let fake = home.path().join("op");
            std::fs::write(&fake, "#!/bin/sh\necho ran\n").unwrap();
            let (out, err, code) = invoke(&s, false, &[], &["run", &fake.display().to_string()]);
            assert_eq!(code, 1);
            assert!(err.contains("is not signed by 1Password"), "{err}");
            assert!(out.is_empty(), "it ran: {out}");
        }

        // Not for another session by its id, not for one that is not
        // there, not outside a session.
        let (_, err, code) = invoke(&s, false, &[("id", "chat-2")], &["run", "op"]);
        assert_eq!(code, 2);
        assert!(err.contains("takes no --id"), "{err}");
        let (_, err, code) = invoke(&s, false, &[("id", "chat-9")], &["status"]);
        assert_eq!(code, 2);
        assert!(err.contains("no such session: chat-9"), "{err}");
        let _none = hive_testutil::setenv(CONVERSATION_ENV, "");
        let (_, err, code) = invoke(&s, false, &[], &["run", "op"]);
        assert_eq!(code, 2);
        assert!(err.contains("which session?"), "{err}");
        let (_, err, code) = invoke(&s, false, &[], &["grant"]);
        assert_eq!(code, 2);
        assert!(err.contains("unknown verb \"grant\""), "{err}");
    }

    #[test]
    fn status_says_what_is_allowed_and_end_takes_it_back() {
        let _env = hive_testutil::env_lock();
        let home = tempfile::tempdir().expect("tempdir");
        let s = store(home.path());
        session(&s, "chat-1");
        let _guard = hive_testutil::setenv(CONVERSATION_ENV, "chat-1");

        let (out, _, code) = invoke(&s, false, &[], &["status"]);
        assert_eq!(code, 0);
        assert_eq!(out, "1Password: not allowed in session chat-1\n");
        let (out, _, code) = invoke(&s, false, &[], &["end"]);
        assert_eq!(code, 0);
        assert_eq!(out, "1Password was not allowed in session chat-1\n");

        s.set_meta(&onepassword_key("chat-1"), "2026-12-09T06:00:00Z")
            .unwrap();
        let (out, _, code) = invoke(&s, false, &[], &["status"]);
        assert_eq!(code, 0);
        assert_eq!(
            out,
            "1Password: allowed in session chat-1 since 2026-12-09T06:00:00Z\n"
        );
        let (out, _, _) = invoke(&s, true, &[("id", "chat-1")], &["status"]);
        let v: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert_eq!(
            v,
            json!({"session": "chat-1", "onepassword": true, "since": "2026-12-09T06:00:00Z"})
        );

        let (out, _, code) = invoke(&s, false, &[], &["end"]);
        assert_eq!(code, 0);
        assert_eq!(out, "1Password is no longer allowed in session chat-1\n");
        let (out, _, _) = invoke(&s, true, &[], &["status"]);
        let v: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert_eq!(v["onepassword"], false);
        // And run is refused again.
        let (_, err, code) = invoke(&s, false, &[], &["run", "/bin/ls"]);
        assert_eq!(code, 1);
        assert!(err.contains("not allowed in session chat-1"), "{err}");
    }
}
