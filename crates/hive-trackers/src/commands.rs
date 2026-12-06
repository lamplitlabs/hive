//! `hive tracker`: issue trackers whose open issues become tasks.

use std::sync::Once;

use anyhow::{Result, anyhow};
use hive_cli::{Command, Context, FlagSet, errorf};
use hive_store::{Store, TRACKER_KINDS, Tracker, TrackerPatch};
use serde::Serialize;

use crate::sync::{Synced, Tried, sync_tracker, try_tracker};

static REGISTER: Once = Once::new();

const USAGE: &str = "hive tracker add --name N --kind K --project P [--url U] [--scope S] [--filter F] [--auth none|basic|bearer] [--user U] [--secret REF] [--every MINUTES] [--max-open N] [--priority N]
hive tracker list [--project P] [--json]
hive tracker show N|TRK-NNN [--json]        (the tracker and the issues it imported)
hive tracker update N|TRK-NNN [the flags of add]
hive tracker test N|TRK-NNN [--json]        (signs in, checks the filter, shows the first matches; files nothing)
hive tracker sync N|TRK-NNN [--json]        (one read now: files, updates and cancels tasks)
hive tracker disable|enable N|TRK-NNN       (pause it, start it again)
hive tracker remove N|TRK-NNN               (its tasks stay)
hive tracker kinds [--json]                 (what each kind asks for)

A tracker reads the open issues one filter matches in Jira Cloud (jira-cloud), Jira Data Center (jira-dc), GitHub (github), GitLab (gitlab) or Azure DevOps (azure-devops) and files each one as a task of one project; the daemon reads it every --every minutes (15). Hive only reads: it never writes to the tracker. A task the lead has not started is cancelled when its issue is closed there; one in progress gets a note.

--scope is the Jira project key, the GitHub owner/repo, the GitLab group/project or the Azure DevOps project. --filter is a JQL condition for Jira (labels = hive) and labels or tags, comma-separated, for the others (hive). --secret is where the token is kept (op://VAULT/ITEM/FIELD, keychain://SERVICE/ACCOUNT or file:///PATH), never the token itself. --max-open (10) is how many of its tasks may be open at once; the rest wait for room.

Adding, changing, testing, reading and removing a tracker are the owner's; list, show and kinds are anyone's.";

pub fn register() {
    REGISTER.call_once(|| {
        hive_cli::register(Command {
            name: "tracker".into(),
            group: "agents".into(),
            summary: "issue trackers (Jira Cloud and Data Center, GitHub, GitLab, Azure DevOps) whose open issues become tasks: add, list, show, update, test, sync, enable, disable, remove, kinds".into(),
            usage: USAGE.into(),
            aliases: vec!["trackers".into()],
            no_store: false,
            read_only: false,
            raw: false,
            run,
            flags: Some(flags),
        });
    });
}

fn flags(fs: &mut FlagSet) {
    fs.string_var("name", "", "the tracker's name, a slug (add, update)");
    fs.string_var(
        "kind",
        "",
        "jira-cloud, jira-dc, github, gitlab or azure-devops (add)",
    );
    fs.string_var("url", "", "the site or API address (add, update)");
    fs.string_var(
        "scope",
        "",
        "the Jira project key, GitHub owner/repo, GitLab group/project or Azure DevOps project (add, update)",
    );
    fs.string_var(
        "filter",
        "",
        "which open issues become tasks: a JQL condition for Jira, labels or tags for the others (add, update; --filter '' takes every open issue)",
    );
    fs.string_var("auth", "", "none, basic or bearer (add, update)");
    fs.string_var(
        "user",
        "",
        "the user or email of a basic sign-in (add, update)",
    );
    fs.string_var(
        "secret",
        "",
        "a `reference` to where the token or password is kept (add, update)",
    );
    fs.int_var(
        "every",
        0,
        "least minutes between two reads (add, update; 15)",
    );
    fs.int_var(
        "max-open",
        0,
        "most of its tasks open at once (add, update; 10)",
    );
    fs.int_var(
        "priority",
        0,
        "the priority its tasks are filed with (add, update; 10)",
    );
}

fn store(c: &Context) -> Result<&Store> {
    c.store
        .as_ref()
        .ok_or_else(|| anyhow!("command requires a store"))
}

fn actor(c: &Context) -> String {
    if c.agent.is_empty() {
        hive_store::HUMAN_AGENT.into()
    } else {
        c.agent.clone()
    }
}

/// A tracker holds a sign-in to an outside system and decides what work
/// enters a project, so setting one up is the owner's: not an agent's, and
/// not from a shell Hive started.
fn owners_own(c: &Context, sub: &str) -> Result<()> {
    let named = !c.agent.is_empty() && !hive_store::human_actor(&c.agent);
    let why = match hive_store::run_marker() {
        Some(marker) => format!(
            "only the owner runs it, from a terminal of their own; this shell was started by Hive ({marker} is set), so it would be an agent's"
        ),
        None if named => {
            "only the owner runs it, from a terminal of their own without HIVE_AGENT".to_string()
        }
        None => return Ok(()),
    };
    Err(errorf(
        2,
        &format!("hive: tracker {sub} is the owner's"),
        &why,
        "hive tracker list",
    )
    .into())
}

fn need(args: &[String], sub: &str) -> Result<String> {
    args.first().cloned().ok_or_else(|| {
        errorf(
            2,
            "Missing argument",
            "the command needs a tracker's name or id",
            &format!("hive tracker {sub} NAME (see hive tracker list)"),
        )
        .into()
    })
}

/// The fields the flags name; a flag that was not passed changes nothing.
fn patch_of(fs: &FlagSet, c: &Context) -> TrackerPatch {
    let text = |flag: &str| fs.is_set(flag).then(|| fs.get_string(flag));
    let number = |flag: &str| fs.is_set(flag).then(|| i64::from(fs.get_int(flag)));
    TrackerPatch {
        name: text("name"),
        kind: text("kind"),
        project: (!c.project.is_empty()).then(|| c.project.clone()),
        url: text("url"),
        scope: text("scope"),
        filter: text("filter"),
        auth: text("auth"),
        auth_user: text("user"),
        secret_ref: text("secret"),
        every_minutes: number("every"),
        max_open: number("max-open"),
        priority: number("priority"),
    }
}

#[derive(Serialize)]
struct TrackersOut<'a> {
    trackers: &'a [Tracker],
}

#[derive(Serialize)]
struct TrackerOut<'a> {
    tracker: &'a Tracker,
}

#[derive(Serialize)]
struct ShownOut<'a> {
    tracker: &'a Tracker,
    links: &'a [hive_store::TrackerLink],
}

#[derive(Serialize)]
struct KindsOut {
    kinds: &'static [hive_store::TrackerKind],
}

#[derive(Serialize)]
struct TestedOut<'a> {
    #[serde(flatten)]
    tried: &'a Tried,
    tracker: &'a Tracker,
}

fn run(c: &mut Context, fs: &FlagSet, args: &[String]) -> Result<()> {
    let Some(sub) = args.first().map(String::as_str) else {
        return Err(errorf(
            2,
            "hive tracker needs a subcommand",
            "add, list, show, update, test, sync, enable, disable, remove or kinds",
            "hive help tracker",
        )
        .into());
    };
    let rest = &args[1..];
    match sub {
        "kinds" => {
            if c.json {
                return hive_cli::write_json(
                    &mut c.out,
                    &KindsOut {
                        kinds: TRACKER_KINDS,
                    },
                );
            }
            for k in TRACKER_KINDS {
                let signs = k
                    .auths
                    .iter()
                    .map(|a| format!("{} ({})", a.name, hive_store::in_sentence(a.label)))
                    .collect::<Vec<_>>()
                    .join(", ");
                c.printf(format_args!(
                    "{}  {}\n  {}\n  --url    {} (such as {}){}\n  --scope  {} (such as {}){}\n  --filter {} (default {})\n  --auth   {signs}\n\n",
                    k.kind,
                    k.title,
                    k.about,
                    hive_store::in_sentence(k.url.label),
                    k.url.placeholder,
                    if k.url.default.is_empty() {
                        String::new()
                    } else {
                        format!("; default {}", k.url.default)
                    },
                    hive_store::in_sentence(k.scope.label),
                    k.scope.placeholder,
                    if k.scope.required { "" } else { "; optional" },
                    hive_store::in_sentence(k.filter.label),
                    k.filter.default,
                ))?;
            }
            Ok(())
        }
        "list" => {
            let list = store(c)?.trackers(&c.project)?;
            if c.json {
                return hive_cli::write_json(&mut c.out, &TrackersOut { trackers: &list });
            }
            if list.is_empty() {
                c.printf(format_args!(
                    "No issue tracker yet. Add one: hive tracker add --name N --kind K --project P ... (hive tracker kinds)\n"
                ))?;
                return Ok(());
            }
            let rows = list
                .iter()
                .map(|t| {
                    vec![
                        t.id.clone(),
                        t.name.clone(),
                        t.kind_title.clone(),
                        t.project.clone(),
                        format!("{} of {}", t.open_tasks, t.max_open),
                        last_read(t),
                    ]
                })
                .collect::<Vec<_>>();
            hive_cli::table(
                &mut c.out,
                c.color,
                Some(&["ID", "NAME", "KIND", "PROJECT", "OPEN TASKS", "LAST READ"]),
                &rows,
            )?;
            Ok(())
        }
        "show" => {
            let key = need(rest, sub)?;
            let s = store(c)?;
            let t = s.tracker(&key)?;
            let links = s.tracker_links(&t.id, 50)?;
            if c.json {
                return hive_cli::write_json(
                    &mut c.out,
                    &ShownOut {
                        tracker: &t,
                        links: &links,
                    },
                );
            }
            print_tracker(c, &t)?;
            if links.is_empty() {
                c.printf(format_args!("No issue imported yet.\n"))?;
                return Ok(());
            }
            let rows = links
                .iter()
                .map(|l| {
                    vec![
                        l.key.clone(),
                        match l.state.as_str() {
                            "open" => l.status.clone(),
                            "closed" => format!("{} (closed there)", l.status),
                            _ => "no longer in the filter".to_string(),
                        },
                        if l.task_status.is_empty() {
                            l.task_id.clone()
                        } else {
                            format!("{} {}", l.task_id, l.task_status)
                        },
                        l.title.clone(),
                    ]
                })
                .collect::<Vec<_>>();
            hive_cli::table(
                &mut c.out,
                c.color,
                Some(&["ISSUE", "THERE", "TASK", "TITLE"]),
                &rows,
            )?;
            Ok(())
        }
        "add" => {
            owners_own(c, sub)?;
            let t = store(c)?.add_tracker(&actor(c), &patch_of(fs, c))?;
            if c.json {
                return hive_cli::write_json(&mut c.out, &TrackerOut { tracker: &t });
            }
            c.printf(format_args!(
                "{} added: {} reads {} and files tasks in {}. Try it: hive tracker test {}\n",
                t.id, t.name, t.kind_title, t.project, t.name
            ))?;
            if t.auth != "none" && t.secret_ref.starts_with("keychain://") {
                c.printf(format_args!(
                    "Keep the secret where the reference points, for example in the macOS Keychain: security add-generic-password -s SERVICE -a ACCOUNT -U -w   (for {})\n",
                    t.secret_ref
                ))?;
            }
            Ok(())
        }
        "update" => {
            owners_own(c, sub)?;
            let key = need(rest, sub)?;
            let s = store(c)?;
            let old = s.tracker(&key)?;
            let mut patch = patch_of(fs, c);
            // The project of the shell does not move a tracker; --project does.
            if c.project == old.project || !project_named(&c.args) {
                patch.project = None;
            }
            let t = s.update_tracker(&actor(c), &old.id, &patch)?;
            if c.json {
                return hive_cli::write_json(&mut c.out, &TrackerOut { tracker: &t });
            }
            c.printf(format_args!("{} updated: {}\n", t.id, t.name))?;
            Ok(())
        }
        "enable" | "disable" => {
            owners_own(c, sub)?;
            let key = need(rest, sub)?;
            let s = store(c)?;
            let t = s.tracker(&key)?;
            let status = if sub == "enable" {
                "enabled"
            } else {
                "disabled"
            };
            let t = s.set_tracker_status(&actor(c), &t.id, status)?;
            if c.json {
                return hive_cli::write_json(&mut c.out, &TrackerOut { tracker: &t });
            }
            c.printf(format_args!(
                "{}: {}\n",
                t.name,
                if t.enabled() {
                    "on again; Hive reads it on the daemon's next pass"
                } else {
                    "paused; Hive stops reading it, and its tasks stay as they are"
                }
            ))?;
            Ok(())
        }
        "remove" => {
            owners_own(c, sub)?;
            let key = need(rest, sub)?;
            let s = store(c)?;
            let t = s.tracker(&key)?;
            let (t, kept) = s.remove_tracker(&actor(c), &t.id)?;
            if c.json {
                return hive_cli::write_json(
                    &mut c.out,
                    &serde_json::json!({"removed": t.id, "tasks_kept": kept}),
                );
            }
            c.printf(format_args!(
                "{} removed: {}. {}\n",
                t.id,
                t.name,
                match kept {
                    0 => "It had filed no task.".to_string(),
                    1 => "The task it filed stays as it is.".to_string(),
                    n => format!("The {n} tasks it filed stay as they are."),
                }
            ))?;
            Ok(())
        }
        "test" => {
            owners_own(c, sub)?;
            let key = need(rest, sub)?;
            let s = store(c)?;
            let t = s.tracker(&key)?;
            let tried = try_tracker(&t, &hive_cred::new(&c.home));
            s.record_tracker_check(&actor(c), &t.id, tried.ok, &tried.note)?;
            if c.json {
                hive_cli::write_json(
                    &mut c.out,
                    &TestedOut {
                        tried: &tried,
                        tracker: &t,
                    },
                )?;
            } else {
                print_tried(c, &t, &tried)?;
            }
            if tried.ok {
                Ok(())
            } else {
                Err(errorf(1, &format!("{} could not be read", t.name), &tried.note, "").into())
            }
        }
        "sync" => {
            owners_own(c, sub)?;
            let key = need(rest, sub)?;
            let s = store(c)?;
            let t = s.tracker(&key)?;
            let done = sync_tracker(s, &actor(c), &t, &hive_cred::new(&c.home), true)?;
            if c.json {
                hive_cli::write_json(&mut c.out, &done)?;
            } else {
                print_synced(c, &t, &done)?;
            }
            if done.ok {
                Ok(())
            } else {
                Err(errorf(1, &format!("{} could not be read", t.name), &done.note, "").into())
            }
        }
        other => Err(errorf(
            2,
            &format!("hive tracker: unknown subcommand {other:?}"),
            "add, list, show, update, test, sync, enable, disable, remove or kinds",
            "hive help tracker",
        )
        .into()),
    }
}

/// Whether the command line itself names a project.
fn project_named(args: &[String]) -> bool {
    args.iter()
        .any(|a| a == "--project" || a == "-project" || a.starts_with("--project="))
}

fn last_read(t: &Tracker) -> String {
    if !t.enabled() {
        return "paused".into();
    }
    match t.last_sync_ok {
        None => "not read yet".into(),
        Some(true) => format!("{}: {}", t.last_sync_at, t.last_sync_note),
        Some(false) => format!("{}: could not read: {}", t.last_sync_at, t.last_sync_note),
    }
}

fn print_tracker(c: &mut Context, t: &Tracker) -> Result<()> {
    c.printf(format_args!(
        "{}  {}  {}{}\n  files tasks in {} at priority {}, at most {} open at once ({} open now, {} imported in all)\n  reads {}{}{}\n  sign-in {}{}{}\n  every {} minutes; last read: {}{}\n",
        t.id,
        t.name,
        t.kind_title,
        if t.enabled() { "" } else { "  (paused)" },
        t.project,
        t.priority,
        t.max_open,
        t.open_tasks,
        t.linked,
        t.url,
        if t.scope.is_empty() {
            String::new()
        } else {
            format!(", {}", t.scope)
        },
        if t.filter.is_empty() {
            ", every open issue".to_string()
        } else {
            format!(", filter {}", t.filter)
        },
        t.auth,
        if t.auth_user.is_empty() {
            String::new()
        } else {
            format!(" as {}", t.auth_user)
        },
        if t.secret_ref.is_empty() {
            String::new()
        } else {
            format!(", secret kept at {}", t.secret_ref)
        },
        t.every_minutes,
        last_read(t),
        if t.enabled() && !t.next_sync_at.is_empty() {
            format!("; next read from {}", t.next_sync_at)
        } else {
            String::new()
        },
    ))?;
    Ok(())
}

fn print_tried(c: &mut Context, t: &Tracker, tried: &Tried) -> Result<()> {
    if !tried.ok {
        return Ok(());
    }
    c.printf(format_args!("{}: {}\n", t.name, tried.note))?;
    let rows = tried
        .sample
        .iter()
        .map(|i| vec![i.key.clone(), i.status.clone(), i.title.clone()])
        .collect::<Vec<_>>();
    if !rows.is_empty() {
        hive_cli::table(
            &mut c.out,
            c.color,
            Some(&["ISSUE", "THERE", "TITLE"]),
            &rows,
        )?;
    }
    Ok(())
}

fn print_synced(c: &mut Context, t: &Tracker, done: &Synced) -> Result<()> {
    if !done.ok && !done.changed() {
        return Ok(());
    }
    c.printf(format_args!("{}: {}\n", t.name, done.note))?;
    for f in &done.filed {
        c.printf(format_args!("  {}  {}: {}\n", f.task_id, f.key, f.title))?;
    }
    Ok(())
}

#[cfg(test)]
#[path = "commands_tests.rs"]
mod tests;
