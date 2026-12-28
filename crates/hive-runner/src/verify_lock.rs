//! One verification at a time (setting `verify.lock`).
//!
//! A worker clone's pre-commit hook, the post-run check and the landing's verify all run
//! the project's verification command. On a machine whose checkouts share one build cache
//! (a Cargo target directory, a Gradle or Bazel cache) two of them running at once rewrite
//! each other's artifacts mid-run: both fail for reasons neither branch contains, and the
//! daemon then judges the branch, or the default branch itself, red. With `verify.lock`
//! set to `project` the verifications of one project take turns on the machine; with
//! `machine` every verification does. The command is wrapped in a POSIX shell prelude
//! that takes an atomic symlink lock (its target is the holder's pid, so a lock whose
//! holder died is removed by the next arrival) and releases it when the command ends,
//! whatever its exit code. A wait longer than `minutes_per_job` gives up with exit 75
//! (EX_TEMPFAIL) without running the command.
//!
//! The waiters take turns first come, first served, the checks that end a run (and a
//! landing's verify) ahead of commit hooks: each waiter leaves a ticket
//! `<lock>.queue/<turn>-<seconds>-<pid>` (turn 0 for an end check, 1 for a hook) and takes
//! the lock only when its ticket is the first live one. Before, whichever waiter polled
//! first after a release won, so a finished run's end check could wait behind hooks that
//! arrived after it (TASK-143 item 4). An end check's ticket holds its run's id
//! (`HIVE_VERIFY_RUN`): the daemon does not count a run that waits only for the lock
//! against the machine's slots ([`runs_waiting`]).

pub(crate) const SETTING: &str = "verify.lock";
pub(crate) const OFF: &str = "off";
pub(crate) const PROJECT: &str = "project";
pub(crate) const MACHINE: &str = "machine";
pub(crate) const GAVE_UP_EXIT: i32 = 75;
/// Exit code of a verification that did not run because the disk was under
/// `daemon.min_free_mb` (EX_OSERR).
pub(crate) const DISK_FULL_EXIT: i32 = 71;

/// Whether `rc` is one of the prelude's own exits: the verification did not
/// run, so the code says nothing about the tree it was to check - neither
/// the branch nor the default branch is red for it.
pub(crate) fn did_not_run(rc: i32) -> bool {
    rc == DISK_FULL_EXIT || rc == GAVE_UP_EXIT
}

/// Why a verification with the prelude's exit `rc` did not run, for a note;
/// empty for any other code.
pub(crate) fn did_not_run_reason(rc: i32) -> &'static str {
    match rc {
        DISK_FULL_EXIT => "disk full: under daemon.min_free_mb",
        GAVE_UP_EXIT => "the verify lock was still held after minutes_per_job",
        _ => "",
    }
}

/// The run's verify note for exit `rc`: `verify exit N`, and for the
/// prelude's own exits the reason and that the verification did not run.
pub(crate) fn exit_note(rc: i32) -> String {
    let reason = did_not_run_reason(rc);
    if reason.is_empty() {
        format!("verify exit {rc}")
    } else {
        format!("verify exit {rc} ({reason}, verification did not run)")
    }
}

/// The lock file name for `slug` under the executor's `$HIVE_HOME/locks`, or None when
/// verifications may overlap.
pub(crate) fn lock_name(s: &hive_store::Store, slug: &str) -> Option<String> {
    match s.setting(SETTING, OFF).trim() {
        PROJECT => Some(format!("verify-{}.lock", safe_slug(slug))),
        MACHINE => Some("verify.lock".to_string()),
        _ => None,
    }
}

fn safe_slug(slug: &str) -> String {
    let safe: String = slug
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if safe.is_empty() {
        "project".to_string()
    } else {
        safe
    }
}

/// `cmd` as the project's verification should run for `slug`: unchanged while
/// `verify.lock` is off, else wrapped so it holds the lock for its whole run; when
/// `daemon.min_free_mb` is set a disk-space check runs first and fails fast on a full disk.
pub(crate) fn wrap(s: &hive_store::Store, slug: &str, cmd: &str) -> String {
    wrap_turn(s, slug, cmd, END_TURN)
}

/// [`wrap`] for a worker clone's pre-commit hook: it waits behind every end
/// check and landing verify that queued for the lock, first come, first
/// served among hooks.
pub(crate) fn wrap_hook(s: &hive_store::Store, slug: &str, cmd: &str) -> String {
    wrap_turn(s, slug, cmd, HOOK_TURN)
}

/// The queue turn of a run's end check and a landing's verify.
pub(crate) const END_TURN: u8 = 0;
/// The queue turn of a commit hook: after every end check.
pub(crate) const HOOK_TURN: u8 = 1;

fn wrap_turn(s: &hive_store::Store, slug: &str, cmd: &str, turn: u8) -> String {
    if cmd.trim().is_empty() {
        return cmd.to_string();
    }
    let locked = match lock_name(s, slug) {
        Some(name) => {
            let minutes = i64::from(crate::util::setting_int(s, "minutes_per_job")).max(1);
            wrap_with_lock_turn(cmd, &name, minutes, turn)
        }
        None => cmd.to_string(),
    };
    let floor = crate::util::setting_int(s, "daemon.min_free_mb");
    if floor > 0 {
        format!("{}{locked}", disk_prelude(floor))
    } else {
        locked
    }
}

/// A POSIX shell prelude that exits with `DISK_FULL_EXIT` before the verification runs
/// when the clone's filesystem, or `$CARGO_TARGET_DIR` when set, has under `floor_mb` MB
/// free. Without it a verification waits its turn on the lock and then dies mid-link with
/// ENOSPC, often only at the 15-minute command cap, and the run reports
/// "N commit(s) but verify exit N" instead of the real cause. Pure.
pub(crate) fn disk_prelude(floor_mb: i32) -> String {
    let floor_mb = floor_mb.max(1);
    format!(
        r#"# hive: fail fast on a full disk (daemon.min_free_mb)
for hive_disk in . "${{CARGO_TARGET_DIR:-.}}"; do
  hive_free=$(df -Pm "$hive_disk" 2>/dev/null | awk 'NR==2 {{print $4}}')
  case "$hive_free" in
    ''|*[!0-9]*) continue ;;
  esac
  if [ "$hive_free" -lt {floor_mb} ]; then
    echo "hive: disk full: $hive_free MB free on $hive_disk, under daemon.min_free_mb ({floor_mb}); this verification did not run" >&2
    exit {DISK_FULL_EXIT}
  fi
done
"#
    )
}

/// `cmd` wrapped in the lock prelude for `$HIVE_HOME/locks/<lock_name>`, waiting at most
/// `wait_minutes` for a live holder. Pure: the same inputs give the same script.
pub(crate) fn wrap_with_lock(cmd: &str, lock_name: &str, wait_minutes: i64) -> String {
    wrap_with_lock_turn(cmd, lock_name, wait_minutes, END_TURN)
}

/// [`wrap_with_lock`] queuing in `turn` ([`END_TURN`] or [`HOOK_TURN`]).
pub(crate) fn wrap_with_lock_turn(
    cmd: &str,
    lock_name: &str,
    wait_minutes: i64,
    turn: u8,
) -> String {
    let wait_seconds = wait_minutes.max(1) * 60;
    let lock_name = safe_slug(lock_name.trim_end_matches(".lock"));
    format!(
        r#"# hive: one verification at a time (verify.lock), first come first served
hive_lock="${{HIVE_HOME:-$HOME/.hive}}/locks/{lock_name}.lock"
hive_queue="$hive_lock.queue"
mkdir -p "$hive_queue" 2>/dev/null
hive_ticket="$hive_queue/{turn}-$(printf '%012d' "$(date +%s)")-$$"
printf '%s' "${{HIVE_VERIFY_RUN:-}}" > "$hive_ticket" 2>/dev/null || hive_ticket=
hive_first() {{
  for hive_t in "$hive_queue"/*; do
    [ -e "$hive_t" ] || continue
    hive_p=${{hive_t##*-}}
    case "$hive_p" in ''|*[!0-9]*) rm -f "$hive_t"; continue ;; esac
    if [ "$hive_p" != "$$" ] && ! kill -0 "$hive_p" 2>/dev/null; then rm -f "$hive_t"; continue; fi
    echo "$hive_t"
    return
  done
}}
hive_waited=0
while :; do
  hive_head=$(hive_first)
  if [ -z "$hive_ticket" ] || [ -z "$hive_head" ] || [ "$hive_head" = "$hive_ticket" ]; then
    ln -s "$$" "$hive_lock" 2>/dev/null && break
  fi
  hive_holder=$(readlink "$hive_lock" 2>/dev/null)
  case "$hive_holder" in
    ''|*[!0-9]*) ;;
    *) if ! kill -0 "$hive_holder" 2>/dev/null; then rm -f "$hive_lock"; continue; fi ;;
  esac
  if [ "$hive_waited" -ge {wait_seconds} ]; then
    [ -n "$hive_ticket" ] && rm -f "$hive_ticket"
    echo "hive: verify lock $hive_lock still held by pid ${{hive_holder:-?}} after {wait_minutes} min; this verification did not run" >&2
    exit {GAVE_UP_EXIT}
  fi
  if [ "$hive_waited" -eq 0 ]; then
    echo "hive: another verification holds $hive_lock (pid ${{hive_holder:-?}}) or is ahead in its queue; waiting for its turn" >&2
  fi
  sleep 5
  hive_waited=$((hive_waited + 5))
done
[ -n "$hive_ticket" ] && rm -f "$hive_ticket"
trap 'rm -f "$hive_lock"' INT TERM HUP
hive_t0=$(date +%s)
(
{cmd}
)
hive_rc=$?
rm -f "$hive_lock"
hive_t1=$(date +%s)
echo "{RAN_MARKER} $((hive_t1 - hive_t0))s after waiting ${{hive_waited}}s for the lock" >&2
if [ -n "${{HIVE_VERIFY_RAN_FILE:-}}" ]; then echo "$((hive_t1 - hive_t0))" > "$HIVE_VERIFY_RAN_FILE" 2>/dev/null || true; fi
exit $hive_rc
"#
    )
}

/// The runs on this machine whose end check waits in a verify lock's queue
/// (a live turn-0 ticket under `<home>/locks/*.queue` naming the run): a
/// finished run waiting only for the lock does not hold one of the
/// machine's slots.
pub(crate) fn runs_waiting(home: &str) -> std::collections::BTreeSet<String> {
    let mut out = std::collections::BTreeSet::new();
    let Ok(dirs) = std::fs::read_dir(std::path::Path::new(home).join("locks")) else {
        return out;
    };
    for dir in dirs.flatten() {
        if !dir.file_name().to_string_lossy().ends_with(".lock.queue") {
            continue;
        }
        let Ok(tickets) = std::fs::read_dir(dir.path()) else {
            continue;
        };
        for t in tickets.flatten() {
            let name = t.file_name().to_string_lossy().to_string();
            let pid = name.rsplit('-').next().and_then(|p| p.parse::<i32>().ok());
            if !name.starts_with(&format!("{END_TURN}-"))
                || !pid.is_some_and(crate::sweep::process_alive)
            {
                continue;
            }
            let run = std::fs::read_to_string(t.path()).unwrap_or_default();
            if !run.trim().is_empty() {
                out.insert(run.trim().to_string());
            }
        }
    }
    out
}

/// Start of the line the lock prelude writes to stderr when the command ends:
/// `hive: verification ran 412s after waiting 35s for the lock`. The run time
/// excludes the wait, so it measures the project's check itself.
pub(crate) const RAN_MARKER: &str = "hive: verification ran";

/// The verification's own run time in seconds from a wrapped command's stderr
/// (the last `RAN_MARKER` line), or None when the output has no marker - the
/// lock is off, or the command was killed before it ended.
pub(crate) fn ran_seconds(stderr: &str) -> Option<u64> {
    stderr
        .lines()
        .rev()
        .find_map(|l| l.trim().strip_prefix(RAN_MARKER))
        .and_then(|rest| rest.trim().split('s').next())
        .and_then(|n| n.trim().parse().ok())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_helpers::*;
    use std::process::Command;
    use std::time::Instant;

    fn sh(home: &std::path::Path, script: &str) -> std::process::Output {
        Command::new("/bin/sh")
            .arg("-c")
            .arg(script)
            .env("HIVE_HOME", home)
            .output()
            .unwrap()
    }

    /// Waits on what happened, not on the clock: the deadline only bounds a
    /// script that never gets there, however loaded the machine is.
    fn wait_for(what: &str, done: &dyn Fn() -> bool) {
        let deadline = Instant::now() + std::time::Duration::from_secs(60);
        while !done() {
            assert!(Instant::now() < deadline, "{what}");
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }

    /// Whether the wrapped script writing its stderr to `err` said it waits
    /// for the lock: its ticket is in the queue by then.
    fn said_it_waits(err: &std::path::Path) -> bool {
        std::fs::read_to_string(err).is_ok_and(|e| e.contains("another verification holds"))
    }

    #[test]
    fn verify_lock_wraps_only_when_the_setting_asks() {
        let _serial = crate::test_helpers::serial();
        let s = new_store();
        s.set_setting("human", "daemon.min_free_mb", "0").unwrap();
        assert_eq!(wrap(&s, "demo", "make test"), "make test");
        s.set_setting("human", SETTING, PROJECT).unwrap();
        let wrapped = wrap(&s, "demo app/x", "make test");
        assert!(
            wrapped.contains("/locks/verify-demo_app_x.lock\""),
            "{wrapped}"
        );
        assert!(wrapped.contains("\nmake test\n"), "{wrapped}");
        assert!(wrapped.contains("exit 75"), "{wrapped}");
        assert_eq!(wrap(&s, "demo", "  "), "  ");
        s.set_setting("human", SETTING, MACHINE).unwrap();
        assert!(wrap(&s, "demo", "make test").contains("/locks/verify.lock\"\n"));
        s.set_setting("human", SETTING, OFF).unwrap();
        assert_eq!(wrap(&s, "demo", "make test"), "make test");
    }

    #[test]
    fn verify_disk_prelude_fails_fast_when_the_disk_is_under_the_floor() {
        let _serial = crate::test_helpers::serial();
        let s = new_store();
        s.set_setting("human", "daemon.min_free_mb", "1024")
            .unwrap();
        let wrapped = wrap(&s, "demo", "make test");
        assert!(
            wrapped.starts_with("# hive: fail fast on a full disk"),
            "{wrapped}"
        );
        assert!(wrapped.ends_with("\nmake test"), "{wrapped}");
        assert!(wrapped.contains("exit 71"), "{wrapped}");
        s.set_setting("human", SETTING, PROJECT).unwrap();
        let both = wrap(&s, "demo", "make test");
        assert!(both.contains("daemon.min_free_mb") && both.contains("verify-demo.lock"));

        let home = tempfile::tempdir().unwrap();
        // A floor no filesystem reaches: the verification never runs and names the cause.
        let script = format!("{}echo ran", disk_prelude(i32::MAX));
        let out = sh(home.path(), &script);
        assert_eq!(out.status.code(), Some(DISK_FULL_EXIT));
        assert_eq!(String::from_utf8_lossy(&out.stdout), "");
        let stderr = String::from_utf8_lossy(&out.stderr).to_string();
        assert!(
            stderr.contains("disk full") && stderr.contains("did not run"),
            "{stderr}"
        );
        // A floor of one megabyte passes and the command runs.
        let out = sh(home.path(), &format!("{}echo ran", disk_prelude(1)));
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(String::from_utf8_lossy(&out.stdout), "ran\n");
    }

    #[test]
    fn verify_lock_serialises_two_runs_and_keeps_the_exit_code() {
        let home = tempfile::tempdir().unwrap();
        let log = home.path().join("order.log");
        let log_s = log.display().to_string();
        // The first run holds the lock until the test lets it go, so the
        // second one waits however slowly this machine starts a process.
        let go = home.path().join("go");
        let go_s = go.display().to_string();
        let first = wrap_with_lock(
            &format!(
                "echo first-start >> '{log_s}'; while [ ! -e '{go_s}' ]; do sleep 0.1; done; echo first-end >> '{log_s}'; exit 3"
            ),
            "verify-demo.lock",
            1,
        );
        let second = wrap_with_lock(
            &format!("echo second-start >> '{log_s}'; exit 0"),
            "verify-demo.lock",
            1,
        );
        let home_a = home.path().to_path_buf();
        let a = std::thread::spawn(move || sh(&home_a, &first));
        // The first run is inside the lock once it wrote its line.
        wait_for("the first run never took the lock", &|| {
            std::fs::read_to_string(&log).is_ok_and(|l| l.contains("first-start"))
        });
        // The second run's stderr goes to a file the test reads while it
        // runs: the lock is let go only once it said it waits for it.
        let err = home.path().join("second.err");
        let second = format!("exec 2>>'{}'\n{second}", err.display());
        let home_b = home.path().to_path_buf();
        let b = std::thread::spawn(move || sh(&home_b, &second));
        wait_for("the second run never waited for the lock", &|| {
            said_it_waits(&err)
        });
        std::fs::write(&go, "").unwrap();
        let b = b.join().unwrap();
        let stderr = std::fs::read_to_string(&err).unwrap();
        assert!(b.status.success(), "{stderr}");
        assert!(stderr.contains("another verification holds"), "{stderr}");
        assert!(stderr.contains(RAN_MARKER), "{stderr}");
        // The second run waited for the lock; how long either run took is
        // the machine's business, so the seconds are only read, not bounded.
        assert!(
            !stderr.contains("after waiting 0s") && ran_seconds(&stderr).is_some(),
            "the second run did not wait for the lock: {stderr}"
        );
        let a = a.join().unwrap();
        assert_eq!(a.status.code(), Some(3));
        let a_err = String::from_utf8_lossy(&a.stderr).to_string();
        assert!(ran_seconds(&a_err).is_some(), "{a_err}");
        assert!(a_err.contains("after waiting 0s"), "{a_err}");
        let order = std::fs::read_to_string(&log).unwrap();
        assert_eq!(order, "first-start\nfirst-end\nsecond-start\n");
        assert!(!home.path().join("locks/verify-demo.lock").exists());
        assert!(
            std::fs::symlink_metadata(home.path().join("locks/verify-demo.lock")).is_err(),
            "the lock symlink stayed behind"
        );
    }

    /// The queued scripts of a test, stopped when it ends: a failed assert
    /// leaves none of them polling for a lock nobody releases.
    #[cfg(unix)]
    struct Waiters(Vec<std::process::Child>);

    #[cfg(unix)]
    impl Drop for Waiters {
        fn drop(&mut self) {
            for c in &mut self.0 {
                let _ = c.kill();
                let _ = c.wait();
            }
        }
    }

    /// Waiters take the lock in the order they queued, an end check ahead
    /// of the commit hooks that queued before it. The test holds the lock
    /// itself and releases it once all three said they wait for it. The
    /// later a waiter's turn is, the more often it polls, so without the
    /// queue the second hook looks first and wins. With it the end check
    /// that came last runs first, then the hooks in their order (TASK-143
    /// item 4).
    #[cfg(unix)]
    #[test]
    fn verify_lock_serves_end_checks_first_then_hooks_in_their_order() {
        let home = tempfile::tempdir().unwrap();
        let home_s = home.path().display().to_string();
        let locks = home.path().join("locks");
        std::fs::create_dir_all(&locks).unwrap();
        let lock = locks.join("verify-demo.lock");
        let queue = locks.join("verify-demo.lock.queue");
        // Not a pid: no waiter takes the test for a dead holder.
        std::os::unix::fs::symlink("the-test", &lock).unwrap();
        let log = home.path().join("order.log");
        let log_s = log.display().to_string();
        let mut waiters = Waiters(Vec::new());
        // Starts a waiter polling every `poll` seconds and returns once it is
        // in the queue, however slowly this machine starts a process. Each
        // poll counts as one second of `minutes`, so all three wait at least
        // four minutes before they give up.
        let mut queue_up = |name: &str, turn: u8, run: &str, poll: &str, minutes: i64| {
            let script = wrap_with_lock_turn(
                &format!("echo {name} >> '{log_s}'; sleep 1"),
                "verify-demo.lock",
                minutes,
                turn,
            )
            .replace("sleep 5", &format!("sleep {poll}"))
            .replace("+ 5))", "+ 1))");
            let err = home.path().join(format!("{name}.err"));
            let child = Command::new("/bin/sh")
                .arg("-c")
                .arg(script)
                .env("HIVE_HOME", home.path())
                .env("HIVE_VERIFY_RUN", run)
                .stderr(std::fs::File::create(&err).unwrap())
                .spawn()
                .unwrap();
            waiters.0.push(child);
            wait_for(&format!("{name} never queued for the lock"), &|| {
                said_it_waits(&err)
            });
        };
        queue_up("hook-1", HOOK_TURN, "", "1", 4);
        // A ticket's time is in whole seconds: the second hook comes in a
        // later one, so its ticket sorts behind the first hook's.
        let ticket = std::fs::read_dir(&queue).unwrap().next().unwrap().unwrap();
        let ticket = ticket.file_name().to_string_lossy().to_string();
        let queued_at: u64 = ticket.split('-').nth(1).unwrap().parse().unwrap();
        wait_for("the clock never passed the first hook's second", &|| {
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .is_ok_and(|d| d.as_secs() > queued_at)
        });
        queue_up("hook-2", HOOK_TURN, "", "0.2", 20);
        queue_up("end", END_TURN, "run-x", "2", 2);
        assert!(
            runs_waiting(&home_s).contains("run-x"),
            "the end check's ticket names its run"
        );
        std::fs::remove_file(&lock).unwrap();
        for c in &mut waiters.0 {
            assert!(c.wait().unwrap().success());
        }
        let order = std::fs::read_to_string(&log).unwrap();
        assert_eq!(order, "end\nhook-1\nhook-2\n");
        assert_eq!(
            std::fs::read_dir(&queue).unwrap().count(),
            0,
            "a ticket stayed behind"
        );
        assert!(runs_waiting(&home_s).is_empty());
    }

    /// A finished run whose end check waits only for the verify lock does
    /// not hold one of the machine's slots: neither the store's count of
    /// running runs nor the daemon's in-flight count takes it, so the
    /// machine's other slot is free for the next job (TASK-143 item 4).
    #[cfg(unix)]
    #[test]
    fn a_run_waiting_only_for_the_lock_holds_no_slot() {
        let _serial = crate::test_helpers::serial();
        let s = new_store();
        let now = s.now();
        for (run, job) in [("run-a", "job-a"), ("run-b", "job-b")] {
            crate::test_helpers_daemon::exec1(
                &s,
                "INSERT INTO runs (id, job_id, agent, project, started_at, status, executor) VALUES (?, ?, 'aurora', 'proj', ?, 'running', 'local')",
                &[&run, &job, &now],
            );
        }
        let mut inflight = std::collections::BTreeMap::new();
        for job in ["job-a", "job-b"] {
            let mut row = crate::util::Row::new();
            row.insert("id", serde_json::json!(job));
            inflight.insert(
                job.to_string(),
                crate::daemon::Dispatch {
                    slot: crate::executor::LOCAL_EXECUTOR.into(),
                    job: row,
                    ..Default::default()
                },
            );
        }
        let local = crate::executor::LOCAL_EXECUTOR;
        assert_eq!(crate::executor::executor_running(&s, local, &now), 2);
        assert_eq!(
            crate::daemon::slots_busy(&s, &inflight).get(local),
            Some(&2)
        );

        // run-b's end check queues behind a holder: a live ticket names it.
        let queue = std::path::Path::new(&s.home).join("locks/verify-proj.lock.queue");
        std::fs::create_dir_all(&queue).unwrap();
        let ticket = queue.join(format!("{END_TURN}-000000000001-{}", std::process::id()));
        std::fs::write(&ticket, "run-b").unwrap();
        // A commit hook's ticket names no run and takes nothing off.
        let hook = queue.join(format!("{HOOK_TURN}-000000000002-{}", std::process::id()));
        std::fs::write(&hook, "").unwrap();
        assert_eq!(crate::executor::executor_running(&s, local, &now), 1);
        assert_eq!(
            crate::daemon::slots_busy(&s, &inflight).get(local),
            Some(&1)
        );

        // Its turn came: the ticket is gone and the run holds its slot again.
        std::fs::remove_file(&ticket).unwrap();
        assert_eq!(crate::executor::executor_running(&s, local, &now), 2);
        assert_eq!(
            crate::daemon::slots_busy(&s, &inflight).get(local),
            Some(&2)
        );
    }

    #[cfg(unix)]
    #[test]
    fn verify_lock_removes_a_dead_holder_and_leaves_a_live_one() {
        let home = tempfile::tempdir().unwrap();
        let locks = home.path().join("locks");
        std::fs::create_dir_all(&locks).unwrap();
        let lock = locks.join("verify-demo.lock");
        // A holder pid that cannot be alive: the kernel's pid space never reaches it.
        std::os::unix::fs::symlink("4194304999", &lock).unwrap();
        let out = sh(
            home.path(),
            &wrap_with_lock("echo ran", "verify-demo.lock", 1),
        );
        assert!(out.status.success());
        assert_eq!(String::from_utf8_lossy(&out.stdout), "ran\n");
        assert!(std::fs::symlink_metadata(&lock).is_err());

        // A live holder (this test process) keeps the lock: the wrapped command gives up
        // after the wait with exit 75 and never runs.
        std::os::unix::fs::symlink(std::process::id().to_string(), &lock).unwrap();
        let script = wrap_with_lock("echo ran", "verify-demo.lock", 1)
            .replace("-ge 60 ]", "-ge 5 ]")
            .replace("sleep 5", "sleep 1");
        let out = sh(home.path(), &script);
        assert_eq!(out.status.code(), Some(GAVE_UP_EXIT));
        assert_eq!(String::from_utf8_lossy(&out.stdout), "");
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("did not run"),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(std::fs::symlink_metadata(&lock).is_ok());
        std::fs::remove_file(&lock).unwrap();
    }

    #[test]
    fn ran_seconds_reads_the_last_marker_and_nothing_else() {
        assert_eq!(ran_seconds(""), None);
        assert_eq!(ran_seconds("error: test failed\n"), None);
        assert_eq!(
            ran_seconds("hive: another verification holds x (pid 4); waiting for it to finish\n"),
            None
        );
        let out = "warning: unused\nhive: verification ran 412s after waiting 35s for the lock\n";
        assert_eq!(ran_seconds(out), Some(412));
        let two = "hive: verification ran 9s after waiting 0s for the lock\n  hive: verification ran 7s after waiting 0s for the lock\n";
        assert_eq!(ran_seconds(two), Some(7));
    }
}
