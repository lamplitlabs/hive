//! `hive lead`: seat, list, pause, resume, end and run the role leads of
//! a project, and ask which roles the project is missing.

use anyhow::{Result, anyhow};
use hive_cli::{Context, FlagSet};
use hive_tasks::leads::{self, GapRule, Lead};
use serde::Serialize;
use std::io::Write;

pub(crate) fn lead_flags(fs: &mut FlagSet) {
    fs.string_var(
        "role",
        "",
        "add: the role word (rsi|tests|quality|docs|perf|security|monitor and the others that hive lead roles lists, or a word of your own)",
    );
    fs.string_var(
        "title",
        "",
        "add: the lead's title; a built-in role brings its own",
    );
    fs.string_var(
        "brief",
        "",
        "add: the standing brief; a built-in role brings its own, a custom role needs one",
    );
    fs.string_var(
        "brief-file",
        "",
        "add: read the standing brief from a file (- for stdin)",
    );
    fs.string_var(
        "every",
        "",
        "add: how often the lead sits (30m, 6h, 1d, 1w); a built-in role has a default",
    );
    fs.string_var("note", "", "pause|end: why");
    fs.string_var(
        "until",
        "",
        "pause: resume automatically at a future RFC3339 time with a timezone (e.g. 2030-01-15T09:00:00+01:00); omit to pause indefinitely",
    );
    fs.string_var("status", "", "list: active|paused|ended");
}

#[derive(Serialize)]
struct LeadOut<'a> {
    lead: &'a Lead,
}

#[derive(Serialize)]
struct LeadsOut<'a> {
    leads: &'a [Lead],
}

#[derive(Serialize)]
struct LeadShowOut<'a> {
    lead: &'a Lead,
    jobs: &'a [hive_tasks::Job],
}

#[derive(Serialize)]
struct SuggestOut<'a> {
    project: &'a str,
    suggestions: &'a [crate::lead_roles::LeadGap],
    roles: Vec<RoleOut>,
}

#[derive(Serialize)]
pub(crate) struct RoleOut {
    pub role: String,
    pub title: String,
    pub about: String,
    pub every: String,
    /// `builtin`, or `store` for a role a `role` record defines.
    pub source: leads::RoleSource,
    /// Whether every project gets a lead for this role without being asked
    /// (`lead.default_roles`).
    pub default: bool,
}

#[derive(Serialize)]
struct RolesOut<'a> {
    project: &'a str,
    roles: Vec<RoleOut>,
    /// The words a role record's section may put in braces.
    variables: &'static [&'static str],
    /// The signals a role record's `gaps` may name.
    signals: Vec<&'static str>,
}

fn signal_names() -> Vec<&'static str> {
    leads::BUILTIN_SIGNALS.iter().map(GapRule::name).collect()
}

pub(crate) fn roles_out(s: &hive_store::Store, project: &str) -> Vec<RoleOut> {
    let defaults = leads::default_roles(s);
    leads::roles(s, project)
        .into_iter()
        .map(|r| RoleOut {
            default: defaults.contains(&r.name),
            role: r.name,
            title: r.title,
            about: r.about,
            every: r.every,
            source: r.source,
        })
        .collect()
}

fn store(c: &Context) -> Result<&hive_store::Store> {
    c.store
        .as_ref()
        .ok_or_else(|| anyhow!("lead: store is needed"))
}

fn actor(c: &Context) -> String {
    if c.agent.is_empty() {
        hive_store::HUMAN_AGENT.into()
    } else {
        c.agent.clone()
    }
}

fn usage(sub: &str) -> anyhow::Error {
    let what = if sub.is_empty() {
        "hive lead needs a subcommand".to_string()
    } else {
        format!("hive lead: unknown subcommand {sub:?}")
    };
    hive_cli::errorf(2, &what, "see the usage", "hive help lead").into()
}

fn need(args: &[String], fix: &str) -> Result<()> {
    if args.is_empty() {
        Err(hive_cli::errorf(
            2,
            "Missing argument",
            &format!("the command needs {fix}"),
            "hive help lead",
        )
        .into())
    } else {
        Ok(())
    }
}

fn need_project(c: &Context) -> Result<String> {
    if c.project.is_empty() {
        return Err(hive_cli::errorf(
            2,
            "Missing --project",
            "a lead belongs to one project",
            "hive lead ... --project SLUG",
        )
        .into());
    }
    Ok(c.project.clone())
}

fn read_body(inline: &str, file: &str) -> Result<String> {
    if !inline.is_empty() {
        return Ok(inline.to_string());
    }
    if file.is_empty() {
        return Ok(String::new());
    }
    if file == "-" {
        let mut text = String::new();
        std::io::Read::read_to_string(&mut std::io::stdin(), &mut text)?;
        return Ok(text);
    }
    std::fs::read_to_string(file).map_err(|e| {
        hive_cli::errorf(
            2,
            &format!("Cannot read {file}"),
            &e.to_string(),
            "--brief-file FILE or --brief TEXT",
        )
        .into()
    })
}

pub(crate) fn cmd_lead(c: &mut Context, fs: &FlagSet, args: &[String]) -> Result<()> {
    if args.is_empty() {
        return Err(usage(""));
    }
    let (sub, rest) = (args[0].as_str(), &args[1..]);
    if fs.is_set("until") && sub != "pause" {
        return Err(hive_cli::errorf(
            2,
            "--until only applies to hive lead pause",
            "it sets when a paused lead resumes",
            "hive lead pause LEAD-NNN --until RFC3339",
        )
        .into());
    }
    match sub {
        "add" => {
            let project = need_project(c)?;
            let brief = read_body(
                &crate::commands::str_flag(fs, "brief"),
                &crate::commands::str_flag(fs, "brief-file"),
            )?;
            let lead = leads::add(
                store(c)?,
                leads::LeadInput {
                    project,
                    role: crate::commands::str_flag(fs, "role"),
                    title: crate::commands::str_flag(fs, "title"),
                    brief,
                    every: crate::commands::str_flag(fs, "every"),
                    author: actor(c),
                },
            )?;
            // The agent exists from the first minute, so the board and the
            // hub can name it before its first sitting.
            crate::lead_roles::ensure_role_lead(store(c)?, &lead)?;
            if c.json {
                return hive_cli::write_json(&mut c.out, &LeadOut { lead: &lead });
            }
            writeln!(
                c.out,
                "{} seated in {}: {} ({}) as agent {}, sits every {}; the daemon queues the first sitting on its next tick",
                lead.id,
                lead.project,
                lead.title,
                lead.role,
                lead.agent,
                lead.every(),
            )?;
            Ok(())
        }
        "list" => {
            let list = leads::list(
                store(c)?,
                &c.project,
                &crate::commands::str_flag(fs, "status"),
            )?;
            if c.json {
                return hive_cli::write_json(&mut c.out, &LeadsOut { leads: &list });
            }
            if list.is_empty() {
                writeln!(c.out, "No leads.")?;
                if !c.project.is_empty() {
                    writeln!(
                        c.out,
                        "hive lead suggest --project {} names the roles this project is missing.",
                        c.project
                    )?;
                }
                return Ok(());
            }
            let rows = list
                .iter()
                .map(|l| {
                    vec![
                        l.id.clone(),
                        l.project.clone(),
                        l.role.clone(),
                        l.status.clone(),
                        l.every(),
                        if l.status == "active" {
                            l.next_at.clone()
                        } else if !l.resume_at.is_empty() {
                            format!("resume {}", l.resume_at)
                        } else {
                            String::new()
                        },
                        l.runs.to_string(),
                        l.agent.clone(),
                        l.title.clone(),
                    ]
                })
                .collect::<Vec<_>>();
            hive_cli::table(
                &mut c.out,
                c.color,
                Some(&[
                    "ID", "PROJECT", "ROLE", "STATUS", "EVERY", "NEXT", "RUNS", "AGENT", "TITLE",
                ]),
                &rows,
            )?;
            Ok(())
        }
        "show" => {
            need(rest, "a lead id")?;
            let lead = leads::get(store(c)?, &rest[0])?;
            let jobs = leads::jobs(store(c)?, &lead)?;
            if c.json {
                return hive_cli::write_json(
                    &mut c.out,
                    &LeadShowOut {
                        lead: &lead,
                        jobs: &jobs,
                    },
                );
            }
            let st = c.style();
            writeln!(
                c.out,
                "{} {} {} lead ({}) {} every {}",
                st.bold(&lead.id),
                lead.project,
                lead.title,
                lead.role,
                lead.status,
                lead.every()
            )?;
            writeln!(
                c.out,
                "agent {}, seated by {} at {}",
                lead.agent, lead.created_by, lead.created_at
            )?;
            if lead.status == "active" {
                writeln!(c.out, "next sitting {}", lead.next_at)?;
            } else if !lead.resume_at.is_empty() {
                writeln!(c.out, "resumes at {}", lead.resume_at)?;
            }
            if !lead.last_at.is_empty() {
                writeln!(
                    c.out,
                    "last sitting {} ({}), {} so far",
                    lead.last_at, lead.last_job, lead.runs
                )?;
            }
            if !lead.note.is_empty() {
                writeln!(c.out, "note: {}", lead.note)?;
            }
            writeln!(c.out)?;
            if lead.brief.trim().is_empty() {
                let about = leads::spec_of(store(c)?, &lead.project, &lead.role)
                    .map(|r| r.about)
                    .unwrap_or_default();
                writeln!(c.out, "Built-in brief: {about}")?;
            } else {
                writeln!(c.out, "{}", lead.brief.trim_end_matches('\n'))?;
            }
            if !jobs.is_empty() {
                writeln!(c.out)?;
                writeln!(c.out, "{}", st.bold("SITTINGS"))?;
                let rows = jobs
                    .iter()
                    .map(|j| {
                        vec![
                            j.id.clone(),
                            j.status.clone(),
                            j.created_at.clone(),
                            j.finished_at.clone(),
                            j.branch.clone(),
                        ]
                    })
                    .collect::<Vec<_>>();
                hive_cli::table(
                    &mut c.out,
                    c.color,
                    Some(&["JOB", "STATUS", "CREATED", "FINISHED", "BRANCH"]),
                    &rows,
                )?;
            }
            Ok(())
        }
        "pause" | "end" | "resume" | "run" => {
            need(rest, "a lead id")?;
            let s = store(c)?;
            let who = actor(c);
            let note = crate::commands::str_flag(fs, "note");
            let lead = match sub {
                "pause" if fs.is_set("until") => {
                    let until = crate::commands::str_flag(fs, "until");
                    leads::pause_until(s, &rest[0], &note, &until, &who)?
                }
                "pause" => leads::pause(s, &rest[0], &note, &who)?,
                "end" => leads::end(s, &rest[0], &note, &who)?,
                "resume" => leads::resume(s, &rest[0], &who)?,
                _ => leads::run_now(s, &rest[0], &who)?,
            };
            if c.json {
                return hive_cli::write_json(&mut c.out, &LeadOut { lead: &lead });
            }
            if sub == "run" {
                writeln!(
                    c.out,
                    "{} sits at the daemon's next pass (within its interval)",
                    lead.id
                )?;
            } else if !lead.resume_at.is_empty() {
                writeln!(c.out, "{} paused until {}", lead.id, lead.resume_at)?;
            } else {
                writeln!(c.out, "{} {}", lead.id, lead.status)?;
            }
            Ok(())
        }
        "suggest" => {
            let project = need_project(c)?;
            let s = store(c)?;
            if s.project(&project)?.is_none() {
                return Err(hive_cli::errorf(
                    2,
                    &format!("No project {project:?}"),
                    "it is not registered in this store",
                    "hive projects",
                )
                .into());
            }
            let now = s.now();
            let gaps = crate::lead_roles::missing_leads(s, &project, &now);
            let roles = roles_out(s, &project);
            if c.json {
                return hive_cli::write_json(
                    &mut c.out,
                    &SuggestOut {
                        project: &project,
                        suggestions: &gaps,
                        roles,
                    },
                );
            }
            if gaps.is_empty() {
                writeln!(
                    c.out,
                    "{project} shows no gap a built-in role would fill; a word of your own still works: hive lead add --project {project} --role content --title \"Content lead\" --brief \"...\""
                )?;
                return Ok(());
            }
            for g in &gaps {
                writeln!(c.out, "{} ({}): {}", g.title, g.role, g.why)?;
                writeln!(c.out, "  {}", g.command)?;
            }
            Ok(())
        }
        "roles" => {
            let project = need_project(c)?;
            let s = store(c)?;
            if s.project(&project)?.is_none() {
                return Err(hive_cli::errorf(
                    2,
                    &format!("No project {project:?}"),
                    "it is not registered in this store",
                    "hive projects",
                )
                .into());
            }
            let roles = roles_out(s, &project);
            if c.json {
                return hive_cli::write_json(
                    &mut c.out,
                    &RolesOut {
                        project: &project,
                        roles,
                        variables: crate::lead_roles::SECTION_VARIABLES,
                        signals: signal_names(),
                    },
                );
            }
            let st = c.style();
            for r in &roles {
                let source = match r.source {
                    leads::RoleSource::Builtin => "built in",
                    leads::RoleSource::Store => "role record",
                };
                let default = if r.default {
                    ", seated on every project"
                } else {
                    ""
                };
                writeln!(
                    c.out,
                    "{} {} every {}, {source}{default}: {}",
                    st.bold(&r.role),
                    r.title,
                    r.every,
                    r.about
                )?;
            }
            writeln!(
                c.out,
                "\nA `role` record (hive record new role --project {project} --title T --body-file F) adds a role or replaces a built-in one; its section may use {{{}}}; its gaps may name {}.",
                crate::lead_roles::SECTION_VARIABLES.join("}, {"),
                signal_names().join(", ")
            )?;
            Ok(())
        }
        _ => Err(usage(sub)),
    }
}

#[cfg(test)]
mod tests {
    use crate::test_helpers::{new_bare_repo, new_store};
    use crate::test_helpers_provider::{invoke, invoke_ok};

    #[test]
    fn lead_command_seats_lists_shows_and_ends() {
        let _serial = crate::test_helpers::serial();
        let s = new_store();
        new_bare_repo(&s);
        let out = invoke_ok(&s, "lead", "proj", &["add", "--role", "monitor"]);
        assert!(
            out.contains("LEAD-001 seated in proj: Monitoring lead (monitor) as agent proj-lead-monitor, sits every 6h"),
            "{out}"
        );
        let agent = s.agent("proj-lead-monitor").unwrap().unwrap();
        assert_eq!(agent.kind, "lead");
        let (_, err, code) = invoke(&s, "lead", "proj", &["add", "--role", "monitor"]);
        assert!(
            code != 0 && err.contains("already has a monitor lead"),
            "{code} {err}"
        );
        let (_, err, code) = invoke(&s, "lead", "proj", &["add", "--role", "content"]);
        assert!(
            code != 0 && err.contains("title"),
            "custom role needs words: {code} {err}"
        );
        let out = invoke_ok(
            &s,
            "lead",
            "proj",
            &[
                "add",
                "--role",
                "content",
                "--title",
                "Content lead",
                "--brief",
                "Write one post a week.",
                "--every",
                "1w",
            ],
        );
        assert!(
            out.contains("LEAD-002 seated in proj: Content lead (content)"),
            "{out}"
        );
        let out = invoke_ok(&s, "lead", "proj", &["list"]);
        assert!(
            out.contains("LEAD-001") && out.contains("LEAD-002") && out.contains("monitor"),
            "{out}"
        );
        let out = invoke_ok(&s, "lead", "", &["show", "LEAD-002"]);
        assert!(out.contains("Write one post a week."), "{out}");
        let out = invoke_ok(&s, "lead", "proj", &["suggest"]);
        assert!(
            !out.contains("Monitoring lead"),
            "seated roles are not suggested: {out}"
        );
        let (_, err, code) = invoke(&s, "lead", "nope", &["suggest"]);
        assert!(code != 0 && err.contains("No project"), "{code} {err}");
        let out = invoke_ok(&s, "lead", "", &["pause", "LEAD-001", "--note", "holiday"]);
        assert!(out.contains("LEAD-001 paused"), "{out}");
        let out = invoke_ok(&s, "lead", "", &["resume", "LEAD-001"]);
        assert!(out.contains("LEAD-001 active"), "{out}");
        let out = invoke_ok(&s, "lead", "", &["run", "LEAD-001"]);
        assert!(
            out.contains("LEAD-001 sits at the daemon's next pass"),
            "{out}"
        );
        let out = invoke_ok(&s, "lead", "", &["end", "LEAD-002"]);
        assert!(out.contains("LEAD-002 ended"), "{out}");
        let out = invoke_ok(&s, "lead", "proj", &["list", "--status", "ended"]);
        assert!(
            out.contains("LEAD-002") && !out.contains("LEAD-001"),
            "{out}"
        );
        let (_, _, code) = invoke(&s, "lead", "", &["dance"]);
        assert_ne!(code, 0);
    }

    #[test]
    fn lead_pause_until_shows_the_resume_time_only_for_timed_pauses() {
        let _serial = crate::test_helpers::serial();
        let s = new_store();
        new_bare_repo(&s);
        invoke_ok(&s, "lead", "proj", &["add", "--role", "monitor"]);
        let out = invoke_ok(
            &s,
            "lead",
            "",
            &[
                "pause",
                "LEAD-001",
                "--until",
                "2030-01-15T09:00:00+01:00",
                "--note",
                "maintenance",
            ],
        );
        assert!(
            out.contains("LEAD-001 paused until 2030-01-15T08:00:00Z"),
            "{out}"
        );
        let out = invoke_ok(&s, "lead", "", &["show", "LEAD-001"]);
        assert!(out.contains("resumes at 2030-01-15T08:00:00Z"), "{out}");
        assert!(out.contains("note: maintenance"), "{out}");
        let out = invoke_ok(&s, "lead", "proj", &["list", "--status", "paused"]);
        assert!(out.contains("resume 2030-01-15T08:00:00Z"), "{out}");

        invoke_ok(&s, "lead", "", &["resume", "LEAD-001"]);
        let out = invoke_ok(&s, "lead", "", &["pause", "LEAD-001"]);
        assert_eq!(out.trim(), "LEAD-001 paused");
        let out = invoke_ok(&s, "lead", "", &["show", "LEAD-001"]);
        assert!(!out.contains("resumes at"), "{out}");
    }

    #[test]
    fn lead_pause_until_rejects_bad_deadlines_and_other_commands() {
        let _serial = crate::test_helpers::serial();
        let s = new_store();
        new_bare_repo(&s);
        invoke_ok(&s, "lead", "proj", &["add", "--role", "monitor"]);
        for value in [
            "",
            " ",
            "tomorrow",
            "2030-01-15T09:00:00",
            "2020-01-15T09:00:00Z",
        ] {
            let flag = format!("--until={value}");
            let (_, err, code) = invoke(&s, "lead", "", &["pause", "LEAD-001", &flag]);
            assert_ne!(code, 0, "accepted {flag:?}: {err}");
        }
        for sub in ["list", "resume", "end", "run"] {
            let (_, err, code) = invoke(
                &s,
                "lead",
                "",
                &[sub, "LEAD-001", "--until", "2030-01-15T08:00:00Z"],
            );
            assert!(code == 2 && err.contains("--until"), "{sub}: {code} {err}");
        }
        let lead = hive_tasks::leads::get(&s, "LEAD-001").unwrap();
        assert_eq!(lead.status, "active");
        assert!(lead.resume_at.is_empty());
    }

    #[test]
    fn lead_pause_until_needs_an_argument() {
        let mut fs = hive_cli::FlagSet::new("lead");
        fs.set_output(hive_cli::flags::Output::Discard);
        super::lead_flags(&mut fs);
        let args = ["pause", "LEAD-001", "--until"].map(String::from);
        let err = hive_cli::flags::parse_interleaved(&mut fs, &args).unwrap_err();
        assert!(err.to_string().contains("needs an argument"), "{err}");
    }

    #[test]
    fn lead_roles_lists_builtins_and_role_records() {
        let _serial = crate::test_helpers::serial();
        let s = new_store();
        new_bare_repo(&s);
        let out = invoke_ok(&s, "lead", "proj", &["roles"]);
        assert!(out.contains("rsi RSI lead every 1d, built in:"), "{out}");
        assert!(out.contains("{slug}, {role}"), "{out}");
        assert!(out.contains("evolve-loop-on, docs-without-pages"), "{out}");
        assert!(!out.contains("role record:"), "{out}");
        s.put_record(
            hive_store::Record {
                id: "ROLE-content-proj".into(),
                project: "proj".into(),
                kind: "role".into(),
                slug: "content".into(),
                title: "Content lead".into(),
                ..Default::default()
            },
            Default::default(),
            "---\nevery: 1w\n---\nFeed the blog of {slug}.\n",
            hive_store::HUMAN_AGENT,
            "",
        )
        .unwrap();
        let out = invoke_ok(&s, "lead", "proj", &["roles"]);
        assert!(
            out.contains("content Content lead every 1w, role record:"),
            "{out}"
        );
        // The record's role seats like a built-in one: no title or brief needed.
        let out = invoke_ok(&s, "lead", "proj", &["add", "--role", "content"]);
        assert!(
            out.contains("LEAD-001 seated in proj: Content lead (content) as agent proj-lead-content, sits every 1w"),
            "{out}"
        );
        let (_, err, code) = invoke(&s, "lead", "nope", &["roles"]);
        assert!(code != 0 && err.contains("No project"), "{code} {err}");
        // The roles every project gets say so, in words and in the JSON.
        crate::test_helpers_daemon::set_setting(&s, "lead.default_roles", "rsi,tests");
        let out = invoke_ok(&s, "lead", "proj", &["roles"]);
        assert!(
            out.contains("rsi RSI lead every 1d, built in, seated on every project:"),
            "{out}"
        );
        assert!(
            out.contains("tests Test lead every 1d, built in, seated on every project:"),
            "{out}"
        );
        assert!(
            out.contains("quality Code quality lead every 1w, built in: reviews the code"),
            "{out}"
        );
        assert!(!out.contains("tidy"), "the old word is gone: {out}");
        let v = serde_json::to_value(super::roles_out(&s, "proj")).unwrap();
        let defaults: Vec<&str> = v
            .as_array()
            .unwrap()
            .iter()
            .filter(|r| r["default"] == true)
            .map(|r| r["role"].as_str().unwrap())
            .collect();
        assert_eq!(defaults, ["rsi", "tests"]);
        // The old word is refused with the new one named.
        let (_, err, code) = invoke(&s, "lead", "proj", &["add", "--role", "tidy"]);
        assert!(
            code != 0
                && err.contains("The tidy role is the quality role now")
                && err.contains("--role quality"),
            "{code} {err}"
        );
    }
}
