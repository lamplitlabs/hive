//! A card proves itself (evolve.require_check). A job planned from a voted
//! card that names a check - `Signal: check:<command>` - lands only when the
//! check fails on the default branch and passes with the job's change: the
//! test the change adds or fixes is red on main and green on the branch. The
//! fixtures the experiments measure saw almost none of the changes the loop
//! made (76 of 85 experiments tied by 2026-11-08), so a card's own check is
//! the proof. Experiments are measured on both trees by the lane already
//! (hive-evolve, the card-check fixture); this is the same proof for the
//! improve jobs the planner builds from cards, run in the job's clone after
//! its worker: the check as it stands, then the check in a scratch worktree
//! of the run's base. On both trees it runs in the environment the worker and
//! the project's check have: the recipe's variables and tool pins. A check
//! that finds no command on either tree says nothing about the change; it is
//! the machine's fault and is reported as one.
use crate::exec::RunLog;
use regex::Regex;
use std::sync::LazyLock;

/// Why a card's check does not prove the job's change.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Unproven {
    /// The check judged the change, or cannot be run as written.
    Change(String),
    /// The check exited 127 on both trees: this command is missing where it
    /// ran, so the change was not judged.
    CommandMissing(String),
}

/// Why the job's change is not proven by its card's check, or None when it
/// is - or when there is nothing to prove here: the rule is off, the job is
/// no card's, or the card names no check (the planner holds those).
/// `in_env` puts the check itself under the recipe's variables and tool pins,
/// so it runs under them in the base worktree too; `verify` runs a shell
/// command in the job's clone.
pub(crate) fn card_unproven(
    s: &hive_store::Store,
    job: &crate::util::Row,
    base: &str,
    log: &RunLog,
    in_env: &dyn Fn(&str) -> String,
    verify: &dyn Fn(&str) -> (Option<i32>, String),
) -> Option<Unproven> {
    if !s.setting_bool(hive_store::EVOLVE_REQUIRE_CHECK) || job.str("kind") == "experiment" {
        return None;
    }
    let id = job.str("source").strip_prefix("suggestion:")?.to_string();
    let post = hive_tally::load_post(s, &id).ok()?;
    let check = hive_tally::card_check_of(&post.body);
    if check.is_empty() {
        return None;
    }
    if hive_store::secret_shaped(&check) || check.contains(['\n', '\0']) || base.is_empty() {
        return Some(Unproven::Change(
            "the card's check cannot be run as written".into(),
        ));
    }
    let wrapped = in_env(&check);
    let (rc, out) = verify(&wrapped);
    // The wrapped check can be several statements: the `cd` guards them all,
    // or a worktree that could not be entered runs them in the clone.
    let base_cmd = format!(
        "d=$(mktemp -d) && git worktree add --detach --quiet \"$d\" {base} && (cd \"$d\" || exit 125\n{wrapped}\n); rc=$?; git worktree remove --force \"$d\" >/dev/null 2>&1; exit $rc"
    );
    let (base_rc, base_out) = verify(&base_cmd);
    let verdict = proof(rc, &out, base_rc, &base_out);
    log.add(format!(
        "card check `{check}` (card {id}): on the default branch {}, with the change {}",
        side(base_rc, &base_out),
        side(rc, &out)
    ));
    let why = match verdict {
        Proof::Proven => return None,
        Proof::CommandMissing => {
            return Some(Unproven::CommandMissing(missing_command(
                &check, &out, &base_out,
            )));
        }
        Proof::AlreadyGreen => format!(
            "the card's check already passes on the default branch (`{check}`), so it shows nothing the change fixes"
        ),
        Proof::StillRed => format!("the card's check still fails with the change (`{check}`)"),
        Proof::CountNotDown(b, n) => format!(
            "the card's check counted {b} on the default branch and {n} with the change (`{check}`); the count must fall"
        ),
    };
    Some(Unproven::Change(why))
}

/// The shell's exit status for a command it did not find.
const COMMAND_NOT_FOUND: i32 = 127;

/// The command a check that exited 127 did not find, read from what the shell
/// or `env` said last - on the changed tree, else on the base - or the check's
/// own first word when neither said.
fn missing_command(check: &str, out: &str, base_out: &str) -> String {
    static NOT_FOUND: LazyLock<[Regex; 2]> = LazyLock::new(|| {
        [
            // sh, bash, dash: `sh: line 1: node: command not found`.
            Regex::new(
                r#"(?m)(?:^|[\s:])['"`‘]?([^\s:'"`‘’]+)['"`’]?: (?:command )?not found\s*$"#,
            )
            .unwrap(),
            // `env: node: No such file or directory`, a script's path.
            Regex::new(
                r#"(?m)(?:^|[\s:])['"`‘]?([^\s:'"`‘’]+)['"`’]?: No such file or directory\s*$"#,
            )
            .unwrap(),
        ]
    });
    [out, base_out]
        .into_iter()
        .flat_map(|text| NOT_FOUND.iter().map(move |re| (re, text)))
        .find_map(|(re, text)| re.captures_iter(text).last().map(|m| m[1].to_string()))
        .or_else(|| {
            Some(crate::recipe::check_tool_missing(
                check,
                COMMAND_NOT_FOUND,
                "",
            ))
            .filter(|tool| !tool.is_empty())
        })
        .unwrap_or_else(|| "the check's command".into())
}

#[derive(Debug, PartialEq, Eq)]
enum Proof {
    Proven,
    AlreadyGreen,
    StillRed,
    CountNotDown(u64, u64),
    CommandMissing,
}

/// Red on the base and green with the change; a check that prints a count
/// proves the change when the count falls, as the measurement scores it. A
/// command found on neither tree is no verdict; missing on the base alone, it
/// is what the change adds.
fn proof(rc: Option<i32>, out: &str, base_rc: Option<i32>, base_out: &str) -> Proof {
    if let (Some(b), Some(n)) = (count(base_out), count(out)) {
        return if n < b {
            Proof::Proven
        } else {
            Proof::CountNotDown(b, n)
        };
    }
    if passed(base_rc, base_out) {
        Proof::AlreadyGreen
    } else if rc == Some(COMMAND_NOT_FOUND) && base_rc == Some(COMMAND_NOT_FOUND) {
        Proof::CommandMissing
    } else if !passed(rc, out) {
        Proof::StillRed
    } else {
        Proof::Proven
    }
}

/// A check passes when it exits 0 and its test runner ran a test; the
/// evolve planner retires a voted card by the same rule.
fn passed(rc: Option<i32>, out: &str) -> bool {
    hive_evolve::check_passed(rc, out)
}

/// Output that is one integer: a count. The output holds stderr too, where
/// mise writes notes of its own (`mise WARN ...`) around a check it runs;
/// those lines are not the check's.
fn count(out: &str) -> Option<u64> {
    let said: Vec<&str> = out.lines().filter(|l| !l.starts_with("mise ")).collect();
    hive_evolve::check_count(&said.join("\n"))
}

fn side(rc: Option<i32>, out: &str) -> String {
    match (count(out), rc) {
        (Some(n), _) => format!("counted {n}"),
        (None, Some(0)) if hive_evolve::ran_no_test(out) => "ran no test".into(),
        (None, Some(0)) => "passed".into(),
        (None, Some(code)) => format!("failed (exit {code})"),
        (None, None) => "did not finish".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_change_is_proven_by_a_check_red_on_the_base_and_green_with_it() {
        let ok = "test result: ok. 1 passed; 0 failed";
        let none = "running 0 tests\ntest result: ok. 0 passed; 0 failed";
        // The test the change adds: absent on the base (no test ran), green after.
        assert_eq!(proof(Some(0), ok, Some(0), none), Proof::Proven);
        // A test the change fixes: red on the base, green after.
        assert_eq!(proof(Some(0), ok, Some(101), "1 failed"), Proof::Proven);
        // Already green on the base: nothing to prove.
        assert_eq!(proof(Some(0), ok, Some(0), ok), Proof::AlreadyGreen);
        // Still red with the change.
        assert_eq!(proof(Some(1), "failed", Some(1), "failed"), Proof::StillRed);
        // Ran no test with the change either: still red.
        assert_eq!(proof(Some(0), none, Some(0), none), Proof::StillRed);
        // A check cut short counts as red.
        assert_eq!(proof(None, "", Some(1), "failed"), Proof::StillRed);
        // A count must fall.
        assert_eq!(proof(Some(0), "3\n", Some(0), "7\n"), Proof::Proven);
        assert_eq!(proof(Some(0), "7", Some(0), "7"), Proof::CountNotDown(7, 7));
        // What mise says on stderr leaves a count a count.
        let noted = "3\nmise WARN  mise version 2026.12.19 available\n";
        assert_eq!(proof(Some(0), noted, Some(0), "7\n"), Proof::Proven);
        // No command on either tree: no verdict on the change.
        let gone = "sh: node: command not found";
        assert_eq!(
            proof(Some(127), gone, Some(127), gone),
            Proof::CommandMissing
        );
        // Missing on the base only: the change adds it.
        assert_eq!(proof(Some(0), ok, Some(127), gone), Proof::Proven);
        assert_eq!(proof(Some(1), "failed", Some(127), gone), Proof::StillRed);
        // Missing with the change only: the change broke it.
        assert_eq!(proof(Some(127), gone, Some(1), "failed"), Proof::StillRed);
        // A count is judged as a count, whatever the exit.
        assert_eq!(
            proof(Some(127), "7", Some(127), "7"),
            Proof::CountNotDown(7, 7)
        );
        assert_eq!(side(Some(0), none), "ran no test");
        assert_eq!(side(Some(2), "x"), "failed (exit 2)");
        assert_eq!(side(Some(0), "4"), "counted 4");
    }

    #[test]
    fn the_missing_command_is_read_from_what_the_shell_said() {
        for (out, want) in [
            ("/bin/sh: node: command not found\n", "node"),
            ("sh: line 1: node: command not found\n", "node"),
            ("sh: 1: node: not found\n", "node"),
            ("env: node: No such file or directory\n", "node"),
            ("env: ‘node’: No such file or directory\n", "node"),
            (
                "cat: x.txt: No such file or directory\nsh: vitest: command not found\n",
                "vitest",
            ),
            ("sh: a: not found\nsh: b: not found\n", "b"),
        ] {
            assert_eq!(missing_command("npm test", out, ""), want, "{out}");
        }
        // Said on the base only, and said nowhere.
        assert_eq!(
            missing_command("npm test", "", "sh: node: not found"),
            "node"
        );
        assert_eq!(missing_command("CI=1 npm test", "", ""), "npm");
    }

    #[test]
    fn only_a_card_job_with_a_check_is_held_to_its_check() {
        let _serial = crate::test_helpers::serial();
        let s = crate::test_helpers::new_store();
        // new_store pins the card-proof rule off for the rest of the suite;
        // this test is about the rule itself.
        s.set_setting("human", hive_store::EVOLVE_REQUIRE_CHECK, "on")
            .unwrap();
        let conn = s.conn().unwrap();
        for (id, body) in [
            (
                "card-check",
                "Class: product\nFile: src/a.rs\nVariable: v\nSignal: check:cargo test -p a parses -- --exact\n",
            ),
            (
                "card-path",
                "Class: product\nFile: src/a.rs\nVariable: v\nSignal: src/a.rs\n",
            ),
        ] {
            conn.execute(
                "INSERT INTO posts (id, project, area, thread, kind, agent, date, summary, body, created_at) VALUES (?1, 'proj', 'a', ?1, 'suggestion', 'w', '2026-11-08T00:00:00Z', 's', ?2, '2026-11-08T00:00:00Z')",
                [id, body],
            )
            .unwrap();
        }
        drop(conn);
        let job = |kind: &str, source: &str| {
            let mut r = crate::util::Row::new();
            r.insert("kind", serde_json::json!(kind));
            r.insert("source", serde_json::json!(source));
            r
        };
        let log = RunLog::default();
        let bare = |check: &str| check.to_string();
        let ran = std::cell::RefCell::new(Vec::<String>::new());
        let verify = |cmd: &str| -> (Option<i32>, String) {
            ran.borrow_mut().push(cmd.to_string());
            if cmd.contains("git worktree add") {
                (
                    Some(0),
                    "running 0 tests\ntest result: ok. 0 passed; 0 failed".into(),
                )
            } else {
                (Some(0), "test result: ok. 1 passed; 0 failed".into())
            }
        };
        // Red on the base (no such test yet), green with the change: proven.
        assert_eq!(
            card_unproven(
                &s,
                &job("improve", "suggestion:card-check"),
                "abc123",
                &log,
                &bare,
                &verify
            ),
            None
        );
        assert_eq!(ran.borrow().len(), 2);
        assert!(ran.borrow()[1].contains("git worktree add --detach --quiet \"$d\" abc123"));
        assert!(
            log.text()
                .contains("on the default branch ran no test, with the change passed"),
            "{}",
            log.text()
        );
        // No check, no card, an experiment, or the rule off: nothing run.
        ran.borrow_mut().clear();
        assert_eq!(
            card_unproven(
                &s,
                &job("improve", "suggestion:card-path"),
                "abc123",
                &log,
                &bare,
                &verify
            ),
            None
        );
        assert_eq!(
            card_unproven(
                &s,
                &job("improve", "task:TASK-1"),
                "abc123",
                &log,
                &bare,
                &verify
            ),
            None
        );
        assert_eq!(
            card_unproven(
                &s,
                &job("experiment", "suggestion:card-check"),
                "abc123",
                &log,
                &bare,
                &verify
            ),
            None
        );
        s.set_setting("human", hive_store::EVOLVE_REQUIRE_CHECK, "off")
            .unwrap();
        assert_eq!(
            card_unproven(
                &s,
                &job("improve", "suggestion:card-check"),
                "abc123",
                &log,
                &bare,
                &verify
            ),
            None
        );
        assert!(ran.borrow().is_empty());
        // Already green on the base: unproven, and the reason says so.
        s.set_setting("human", hive_store::EVOLVE_REQUIRE_CHECK, "on")
            .unwrap();
        let green = |_: &str| -> (Option<i32>, String) {
            (Some(0), "test result: ok. 1 passed; 0 failed".into())
        };
        let why = card_unproven(
            &s,
            &job("improve", "suggestion:card-check"),
            "abc123",
            &log,
            &bare,
            &green,
        );
        let Some(Unproven::Change(why)) = why else {
            panic!("{why:?}");
        };
        assert!(
            why.starts_with("the card's check already passes on the default branch"),
            "{why}"
        );
    }
}
