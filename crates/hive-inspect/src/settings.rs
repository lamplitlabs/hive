use crate::register::{actor, input_error, json_output, no_args};
use anyhow::Result;
use hive_cli::Context;
use hive_cli::flags::{FlagError, FlagSet};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub fn settings_usage() -> String {
    format!(
        r#"hive settings [get NAME | set NAME VALUE | list | help] [--json]

Runner and evolution caps (built-in defaults):
  minutes_per_job  default {} minutes
    Worker wall-clock cap; also the deadline for each measurement harness and
    scorer. Measurement requires a positive value.
  harness.max_steps  default {} model calls
    Model calls one worker run may make before the built-in harness stops it;
    none lifts the cap (the wall clock, cost cap and context window still
    bound a run); harness.max_cost caps what a run may spend ({} = no cap).
    harness.task_max_steps (default empty) raises the step budget for task,
    improve and experiment runs only, so a task can spend more without every
    answer, ballot, reflect or onboard run getting the same.
  worker_model     default empty (the runner's default model)
    Model of the runs that change code: task, improve and experiment jobs; also
    the loop's measurements while measure_model is empty, and every other run
    while light_model is empty.
  light_model      default empty (the same as worker_model)
    Model of the light runs: lead, answer, ballot, reflect, onboard and clean
    jobs, the sealed held-out call and the executor login check. A cheaper
    model here leaves the strong one to implementation.
  measure_model    default empty (the same as worker_model)
    Model the self-improvement loop measures fixtures with: every baseline,
    experiment and landing re-measure. Part of the evaluator: a change
    re-measures every baseline; pinned, it keeps them when worker_model changes.
  worker_reasoning  default empty (the same as harness.reasoning)
    Reasoning effort of the runs that change code: task, improve and
    experiment jobs. light_reasoning (default empty, the same as
    harness.reasoning) is the effort of the light runs, and measure_reasoning
    (default empty, the same as worker_reasoning) the effort the loop measures
    fixtures with; like measure_model, a change re-measures every baseline.
  evolve.limits   default {}
    Optional loop budget: cycles=N,hours=H. none does not remove runner caps.

evolve_minutes and evolve_credits are not supported by this CLI; they are
not aliases for the settings above.

Use hive settings get NAME for an effective value, or hive settings list --json
for values, defaults, validation rules and descriptions. Only the owner changes caps."#,
        hive_store::DEFAULT_SETTINGS["minutes_per_job"],
        hive_store::HARNESS_SETTINGS["harness.max_steps"],
        hive_store::HARNESS_SETTINGS["harness.max_cost"],
        hive_store::EVOLVE_SETTINGS["evolve.limits"]
    )
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SettingReport {
    pub name: String,
    pub value: String,
    pub default: String,
    pub kind: String,
    pub min: Option<i64>,
    #[serde(with = "hive_store::gojson::nil_slice", default)]
    pub choices: Vec<String>,
    pub description: String,
    pub updated_at: String,
    pub updated_by: String,
}

pub fn settings_report(s: &hive_store::Store) -> Result<Vec<SettingReport>> {
    let rows = s.setting_rows()?;
    let stored: BTreeMap<_, _> = rows.into_iter().map(|r| (r.name.clone(), r)).collect();
    let mut names = hive_store::setting_names();
    names.extend(hive_store::extra_setting_names());
    let mut report = Vec::with_capacity(names.len());
    for name in names {
        let (def, rule) = rule_for(&name);
        let mut r = SettingReport {
            name: name.clone(),
            value: def.clone(),
            default: def,
            kind: rule.kind,
            min: rule.has_min.then_some(rule.min),
            choices: rule.choices,
            description: rule.description,
            ..Default::default()
        };
        if let Some(row) = stored.get(&name) {
            r.value = row.value.clone();
            r.updated_at = row.updated_at.clone();
            r.updated_by = row.updated_by.clone();
        } else if name == "voice.model" {
            // A pre-voice store can still have the old model on disk.
            r.value = s.setting(&name, "");
        } else if !hive_store::DEFAULT_SETTINGS.contains_key(&name) {
            r.updated_by = "default".into();
        }
        report.push(r);
    }
    Ok(report)
}

fn rule_for(name: &str) -> (String, hive_store::SettingRule) {
    for (defs, rules) in [
        (&*hive_store::DEFAULT_SETTINGS, &*hive_store::SETTING_RULES),
        (&*hive_store::MODEL_SETTINGS, &*hive_store::MODEL_RULES),
        (&*hive_store::HARNESS_SETTINGS, &*hive_store::HARNESS_RULES),
        (&*hive_store::COMPUTE_SETTINGS, &*hive_store::COMPUTE_RULES),
        (&*hive_store::EVOLVE_SETTINGS, &*hive_store::EVOLVE_RULES),
        (&*hive_store::DAEMON_SETTINGS, &*hive_store::DAEMON_RULES),
        (&*hive_store::LEAD_SETTINGS, &*hive_store::LEAD_RULES),
        (&*hive_store::OWNER_SETTINGS, &*hive_store::OWNER_RULES),
    ] {
        if let Some(def) = defs.get(name) {
            return (def.clone(), rules.get(name).cloned().unwrap_or_default());
        }
    }
    (String::new(), hive_store::SettingRule::default())
}

pub fn listed_settings(s: &hive_store::Store) -> Result<Vec<hive_store::SettingRow>> {
    let stored = s.setting_rows()?;
    let extra_names = hive_store::extra_setting_names();
    let mut extras: BTreeMap<String, hive_store::SettingRow> = extra_names
        .iter()
        .map(|name| {
            (
                name.clone(),
                hive_store::SettingRow {
                    name: name.clone(),
                    value: s.setting(name, ""),
                    updated_by: "default".into(),
                    ..Default::default()
                },
            )
        })
        .collect();
    let mut rows = Vec::with_capacity(stored.len() + extras.len());
    for row in stored {
        if extras.contains_key(&row.name) {
            extras.insert(row.name.clone(), row);
        } else {
            rows.push(row);
        }
    }
    for name in extra_names {
        if let Some(row) = extras.remove(&name) {
            rows.push(row);
        }
    }
    Ok(rows)
}

pub fn agent_setting_value(name: &str, value: &str) -> String {
    if hive_bus::PRIVATE_SETTINGS.contains(&name) && !value.is_empty() {
        hive_bus::PRIVATE_VALUE.into()
    } else {
        value.into()
    }
}

pub fn run_settings(c: &mut Context, _fs: &FlagSet, args: &[String]) -> Result<()> {
    let action = args.first().map_or("list", String::as_str);
    if action == "help" {
        no_args(&args[1..])?;
        return Err(FlagError::Help.into());
    }
    if args.len() > 3 {
        no_args(&args[3..])?;
    }
    let opened;
    if c.store.is_none() {
        opened = hive_store::Store::open(hive_store::Options {
            home: c.home.clone(),
            now: c.now.clone(),
            ..Default::default()
        })?;
        c.store = Some(opened);
    }
    match action {
        "list" | "get" => {
            let s = c.store.as_ref().expect("settings store open").clone();
            if action == "get" && args.len() > 1 {
                let values = s.settings()?;
                let name = &args[1];
                let mut exists = true;
                let mut value = values.get(name).cloned().unwrap_or_else(|| {
                    let (def, _) = rule_for(name);
                    if def.is_empty() && !known_default_exists(name) {
                        exists = false;
                    }
                    def
                });
                value = agent_setting_value(name, &value);
                if c.json {
                    #[derive(Serialize)]
                    struct Out<'a> {
                        name: &'a str,
                        value: Option<String>,
                    }
                    return json_output(
                        c,
                        &Out {
                            name,
                            value: exists.then_some(value),
                        },
                    );
                }
                if !exists {
                    value = "None".into();
                }
                c.println(value)?;
                return Ok(());
            }
            if c.json {
                let mut report = settings_report(&s)?;
                for r in &mut report {
                    r.value = agent_setting_value(&r.name, &r.value);
                }
                return json_output(c, &report);
            }
            for r in listed_settings(&s)? {
                c.printf(format_args!(
                    "{:<18} {:<40} {} {}\n",
                    r.name,
                    agent_setting_value(&r.name, &r.value),
                    r.updated_at,
                    r.updated_by
                ))?;
            }
            Ok(())
        }
        "set" => {
            if args.len() < 3 {
                return Err(hive_cli::errorf(2, "hive: settings set NAME VALUE", "", "").into());
            }
            if args[1].starts_with("owner.") {
                let named = !c.agent.is_empty() && c.agent != hive_store::HUMAN_AGENT;
                // A console session's shell carries no agent name, and a
                // write from it used to be recorded as the owner's.
                let started_by_hive = hive_store::run_marker();
                if named || started_by_hive.is_some() {
                    let why = match started_by_hive {
                        Some(marker) if !named => format!(
                            "only the owner sets it - in the console, or from a terminal of their own; this shell was started by Hive ({marker} is set), so the write would be an agent's"
                        ),
                        _ => "only the owner sets it - in the console, or from a terminal of their own without HIVE_AGENT".to_string(),
                    };
                    return Err(hive_cli::errorf(
                        2,
                        &format!("hive: {} is the owner's setting", args[1]),
                        &why,
                        &format!("hive settings get {}", args[1]),
                    )
                    .into());
                }
            }
            let s = c.store.as_ref().expect("settings store open").clone();
            if args[1] == "push.credential"
                && ((!c.agent.is_empty() && c.agent != hive_store::HUMAN_AGENT)
                    || hive_store::worker_guard(&s.home))
            {
                return Err(hive_cli::errorf(
                    2,
                    "hive: push.credential is the owner's setting",
                    "it names the key the daemon pushes with (ADR-041), so only the owner sets it - with hive cred set, which probes the remote first",
                    "hive cred status",
                )
                .into());
            }
            s.set_setting(&actor(c), &args[1], &args[2])
                .map_err(input_error)?;
            if c.json {
                #[derive(Serialize)]
                struct Out<'a> {
                    name: &'a str,
                    value: String,
                }
                return json_output(
                    c,
                    &Out {
                        name: &args[1],
                        value: agent_setting_value(&args[1], &s.setting(&args[1], "")),
                    },
                );
            }
            c.printf(format_args!(
                "{}={}\n",
                args[1],
                agent_setting_value(&args[1], &args[2])
            ))?;
            Ok(())
        }
        _ => Err(hive_cli::errorf(
            2,
            "hive: settings action must be get, set, list, or help",
            "",
            "",
        )
        .into()),
    }
}

fn known_default_exists(name: &str) -> bool {
    hive_store::DEFAULT_SETTINGS.contains_key(name)
        || hive_store::MODEL_SETTINGS.contains_key(name)
        || hive_store::HARNESS_SETTINGS.contains_key(name)
        || hive_store::COMPUTE_SETTINGS.contains_key(name)
        || hive_store::EVOLVE_SETTINGS.contains_key(name)
        || hive_store::DAEMON_SETTINGS.contains_key(name)
        || hive_store::LEAD_SETTINGS.contains_key(name)
        || hive_store::OWNER_SETTINGS.contains_key(name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_helpers::*;
    use hive_cli::flags::FlagSet;
    use std::fmt::Write as _;

    #[test]
    fn settings_set_refuses_bad_input() {
        let (_dir, s) = temporary_store();
        for args in [
            vec!["set"],
            vec!["set", "capacity"],
            vec!["set", "not-a-setting", "1"],
            vec!["set", "capacity", "many"],
            vec!["set", "capacity", "-1"],
            vec!["set", "workers", "4"],
            vec!["set", "parallel_per_project", "2"],
            vec!["set", "daemon.max_jobs", "2"],
            vec!["set", "jobs_per_day", "two"],
            vec!["set", "harness.max_steps", "0"],
            vec!["set", "amend_majority", "1/0"],
            vec!["set", "landing", "automatic"],
        ] {
            let before = event_count(&s);
            let got = invoke(Some(s.clone()), false, "", "settings", &args);
            assert_eq!(got.code, 2, "{args:?}: {got:?}");
            assert_eq!(event_count(&s), before);
        }
    }

    #[test]
    fn settings_successful_writes() {
        let (_dir, s) = temporary_store();
        for (name, input, normalized) in [
            ("capacity", " 0002 ", "2"),
            ("capacity", "AUTO", "auto"),
            ("jobs_per_day", "OFF", "off"),
            ("amend_majority", " 2 / 3 ", "2/3"),
            ("landing", "HUMAN", "human"),
            ("worker_model", "", ""),
        ] {
            let got = invoke(
                Some(s.clone()),
                false,
                "",
                "settings",
                &["set", name, input],
            );
            assert_eq!(got.code, 0, "{got:?}");
            assert_eq!(s.setting(name, ""), normalized);
        }
    }

    #[test]
    fn settings_report() {
        let (_dir, s) = temporary_store();
        // It sets an owner setting as the owner; a test that marks the
        // process as a run of Hive's must not run beside it.
        let _env = hive_testutil::env_lock();
        let before = event_count(&s);
        let report = super::settings_report(&s).unwrap();
        let mut want = hive_store::setting_names();
        want.extend(hive_store::extra_setting_names());
        let got: Vec<_> = report.iter().map(|r| r.name.clone()).collect();
        assert_eq!(got, want);
        for row in &report {
            assert!(
                !row.kind.is_empty() && !row.description.is_empty(),
                "{row:?}"
            );
        }
        let json = invoke(Some(s.clone()), true, "", "settings", &[]);
        let decoded: Vec<SettingReport> = serde_json::from_str(&json.out).unwrap();
        assert_eq!(decoded, report, "{json:?}");
        assert_eq!(event_count(&s), before);
        assert_eq!(
            invoke(
                Some(s.clone()),
                false,
                "",
                "settings",
                &["get", "compute.provider"]
            )
            .out,
            "azure\n"
        );
        assert_eq!(
            invoke(
                Some(s.clone()),
                false,
                "",
                "settings",
                &["get", "owner.presence"]
            )
            .out,
            "present\n"
        );
        let get = invoke(
            Some(s.clone()),
            false,
            "",
            "settings",
            &["get", "light_model"],
        );
        assert_eq!((get.code, get.out.as_str()), (0, "\n"));
        let set = invoke(
            Some(s.clone()),
            false,
            "",
            "settings",
            &["set", "light_model", "claude-sonnet-5"],
        );
        assert_eq!(set.code, 0, "{set:?}");
        assert_eq!(set.out, "light_model=claude-sonnet-5\n");
        assert_eq!(s.light_model(), "claude-sonnet-5");
        assert_eq!(s.run_model("task"), "");
        let set = invoke(
            Some(s.clone()),
            false,
            "",
            "settings",
            &["set", "owner.presence", "Away"],
        );
        assert_eq!(set.code, 0, "{set:?}");
        assert_eq!(set.out, "owner.presence=Away\n");
        assert_eq!(s.setting("owner.presence", ""), "away");
        assert!(s.owner_away());

        crate::register();
        let cmd = hive_cli::lookup("settings").unwrap();
        let out = hive_cli::Buffer::new();
        let err = hive_cli::Buffer::new();
        let mut c = hive_cli::Context {
            store: Some(s.clone()),
            home: s.home.clone(),
            out: Box::new(out.clone()),
            err: Box::new(err.clone()),
            json: false,
            quiet: false,
            color: false,
            agent: "proj-lead".into(),
            project: String::new(),
            session: String::new(),
            now: TEST_NOW.into(),
            args: vec![],
        };
        let fs = FlagSet::new("settings");
        let args = vec![
            "set".to_string(),
            "owner.presence".to_string(),
            "present".to_string(),
        ];
        let run_err = (cmd.run)(&mut c, &fs, &args).unwrap_err();
        let ce = run_err.downcast_ref::<hive_cli::Error>().unwrap();
        assert_eq!(ce.exit_code(), 2);
        assert!(
            run_err
                .to_string()
                .contains("owner.presence is the owner's setting")
        );
        assert_eq!(s.setting("owner.presence", ""), "away");

        let args = vec![
            "set".to_string(),
            "push.credential".to_string(),
            "file:///tmp/key".to_string(),
        ];
        let run_err = (cmd.run)(&mut c, &fs, &args).unwrap_err();
        let ce = run_err.downcast_ref::<hive_cli::Error>().unwrap();
        assert_eq!(ce.exit_code(), 2);
        assert!(
            run_err
                .to_string()
                .contains("push.credential is the owner's setting")
        );
        assert_eq!(s.setting("push.credential", ""), "");
        let set = invoke(
            Some(s.clone()),
            false,
            "",
            "settings",
            &["set", "push.credential", "file:///tmp/key"],
        );
        assert_eq!(set.code, 0, "{set:?}");
        assert_eq!(set.out, "push.credential=file:///tmp/key\n");
        assert_eq!(s.setting("push.credential", ""), "file:///tmp/key");
    }

    /// A console session's shell carries no agent name, so its write of an
    /// owner setting used to be recorded as the owner's (board finding
    /// 20261126T231654Z-copilot-selfheal-2bc288c3). Each run marker refuses.
    #[test]
    fn a_shell_hive_started_cannot_set_an_owner_setting() {
        let (_dir, s) = temporary_store();
        let _env = hive_testutil::env_lock();
        for (marker, value) in [
            ("HIVE_CONVERSATION", "chat-20261126T051629-51da01"),
            ("HIVE_JOB", "job-20261130T101010Z-abcdef"),
            ("HIVE_SCHEDULE", "nightly"),
            ("HIVE_HARNESS", "1"),
        ] {
            let _marker = hive_testutil::setenv(marker, value);
            for (name, value) in [
                ("owner.computer_use", "on"),
                ("owner.computer_use.allow", "web=com.apple.Safari"),
                ("owner.presence", "away"),
            ] {
                let set = invoke(
                    Some(s.clone()),
                    false,
                    "",
                    "settings",
                    &["set", name, value],
                );
                assert_eq!(set.code, 2, "{marker}: {set:?}");
                assert!(
                    set.err.contains(&format!("{name} is the owner's setting"))
                        && set.err.contains(marker),
                    "{marker}: {set:?}"
                );
            }
            // Reading stays open, and so does every setting that is not the
            // owner's.
            let get = invoke(
                Some(s.clone()),
                false,
                "",
                "settings",
                &["get", "owner.computer_use"],
            );
            assert_eq!((get.code, get.out.as_str()), (0, "off\n"), "{marker}");
            let set = invoke(
                Some(s.clone()),
                false,
                "",
                "settings",
                &["set", "light_model", "claude-sonnet-5"],
            );
            assert_eq!(set.code, 0, "{marker}: {set:?}");
        }
        assert_eq!(s.computer_use(), hive_store::ComputerUse::Off);
        assert!(s.computer_use_apps("web").is_empty());
        assert!(!s.owner_away());

        // The owner's own terminal carries none of them.
        for (name, value) in [
            ("owner.computer_use.allow", "web=com.apple.Safari"),
            ("owner.computer_use", "ask"),
        ] {
            let set = invoke(
                Some(s.clone()),
                false,
                "",
                "settings",
                &["set", name, value],
            );
            assert_eq!(set.code, 0, "{set:?}");
        }
        assert_eq!(s.computer_use(), hive_store::ComputerUse::Ask);
        assert_eq!(s.computer_use_apps("web"), vec!["com.apple.Safari"]);
    }

    #[test]
    fn settings_list_appends_effective_extras() {
        let (_dir, s) = temporary_store();
        let legacy_rows = s.setting_rows().unwrap();
        assert_eq!(legacy_rows.len(), hive_store::DEFAULT_SETTINGS.len());
        let mut prefix = String::new();
        for row in &legacy_rows {
            writeln!(
                &mut prefix,
                "{:<18} {:<40} {} {}",
                row.name, row.value, row.updated_at, row.updated_by
            )
            .unwrap();
        }
        let before = event_count(&s);
        for args in [vec![], vec!["list"], vec!["get"]] {
            let got = invoke(Some(s.clone()), false, "", "settings", &args);
            let mut want = prefix.clone();
            for name in hive_store::extra_setting_names() {
                writeln!(
                    &mut want,
                    "{:<18} {:<40}  default",
                    name,
                    s.setting(&name, "")
                )
                .unwrap();
            }
            assert_eq!((got.code, got.out), (0, want), "{args:?}");
        }
        let rows = s.setting_rows().unwrap();
        assert_eq!(rows.len(), legacy_rows.len());
        assert_eq!(event_count(&s), before);
        s.set_setting("owner", "compute.max_vms", "2").unwrap();
        let got = invoke(Some(s.clone()), false, "", "settings", &[]);
        assert!(got.out.starts_with(&prefix), "{}", got.out);
        let needle = format!(
            "{:<18} {:<40} {} {}\n",
            "compute.max_vms", "2", TEST_NOW, "owner"
        );
        assert!(got.out.contains(&needle), "{}", got.out);
        assert_eq!(got.out.matches("compute.max_vms").count(), 1);
    }

    #[test]
    fn heldout_path_never_appears_in_agent_views() {
        let (_dir, s) = temporary_store();
        let private_path = "/tmp/owner-fixtures";
        let set = invoke(
            Some(s.clone()),
            false,
            "",
            "settings",
            &["set", "evolve.heldout_dir", private_path],
        );
        assert_eq!(set.code, 0);
        assert!(!set.out.contains(private_path));
        for (name, args) in [
            ("settings", vec![]),
            ("settings", vec!["get", "evolve.heldout_dir"]),
            ("status", vec![]),
            ("events", vec![]),
        ] {
            let got = invoke(Some(s.clone()), false, "", name, &args);
            assert!(!got.out.contains(private_path), "{name}: {got:?}");
            assert!(got.out.contains("[owner-private]"), "{name}: {got:?}");
        }
        assert_eq!(s.setting("evolve.heldout_dir", ""), private_path);
    }

    #[test]
    fn snapshot_json_stable() {
        let (_dir, s) = temporary_store();
        for name in [
            "status", "projects", "jobs", "agents", "events", "settings", "signers",
        ] {
            let a = invoke(Some(s.clone()), true, "", name, &[]);
            let b = invoke(Some(s.clone()), true, "", name, &[]);
            assert_eq!(a, b, "{name}");
            serde_json::from_str::<serde_json::Value>(&a.out).unwrap();
        }
    }
}
