//! Swap filling the work disk, said before the disk floor is reached, and a
//! record of which program grew and what ran then (TASK-265).
//!
//! On 2026-12-11 the queue stopped at `daemon.min_free_mb` because macOS's
//! fseventsd had grown to 43 GB of memory over seven days and its swap files
//! (44 GB) filled the disk Hive works on. The reclaim ladder names the swap
//! once the floor is crossed (`swapuse`, TASK-252); by then the queue has
//! stopped already, and nothing showed how the growth went. The growth was
//! not steady (the same program held 7 MB a day after macOS restarted it), so
//! a record is the only way to find what set it off.
//!
//! Each maintenance pass (`tend_swap`, not the 15 s tick):
//!
//! 1. reads the swap on the work filesystem (`swapuse::read`); with at least
//!    a gigabyte of it, it appends one [`EVENT`] row: the swap, the free
//!    disk, the three programs holding the most memory and what ran then
//!    (jobs in flight by project, programs left running under the work
//!    folder by no run in flight, booted simulators);
//! 2. with the swap over `daemon.swap_warn_mb` while the disk is still over
//!    its floor, says it once - a finding on the brain project and a `swap`
//!    line in `hive status` - with TASK-252's sentence, the free disk left
//!    and the growth since the last reading; again only when it grew by half
//!    again, or after it fell under the threshold and came back;
//! 3. in that finding, reads the record: the passes in which the largest
//!    program grew the most, and what ran in them - nothing beyond what the
//!    rows hold.
//!
//! Hive reports; it stops nothing.

use crate::swapuse::{Program, SwapUse};
use crate::util::Row;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

/// The event each pass with swap of a gigabyte or more writes.
pub const EVENT: &str = "capacity.swap";
/// The swap, in MB, over which the warning is said; 0 turns it off.
pub const WARN_SETTING: &str = "daemon.swap_warn_mb";
/// The warning's state: what was said last and the current status line.
const WARN_META: &str = "swap.warn";
/// Swap under this many MB writes no row: it is not the story.
const RECORD_MIN_MB: u64 = 1024;
/// How many programs a row names.
const PROGRAMS: usize = 3;
/// How far back the finding reads the record.
const READ_DAYS: i64 = 7;
/// How many growth spans the finding names.
const SPANS: usize = 2;

/// What ran while the swap was read.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct Activity {
    /// Runs in flight, by project.
    #[serde(default)]
    pub jobs: BTreeMap<String, i64>,
    /// Programs working under HIVE_HOME/work that belong to no run in
    /// flight (dev servers and watchers of finished jobs, mostly).
    #[serde(default)]
    pub left_running: i64,
    /// Their names, with how many of each (the five most common).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub left_names: BTreeMap<String, i64>,
    /// Booted iOS simulators (one `launchd_sim` each).
    #[serde(default)]
    pub simulators: i64,
}

/// One `capacity.swap` row.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct SwapRow {
    #[serde(default, skip_serializing)]
    pub at: String,
    pub swap_mb: u64,
    pub free_mb: i64,
    #[serde(default)]
    pub programs: Vec<Program>,
    #[serde(flatten)]
    pub ran: Activity,
}

/// The warning's state in `meta`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
struct WarnState {
    /// The swap, in MB, when the warning was last said; 0 while it is not.
    #[serde(default)]
    said_mb: u64,
    #[serde(default)]
    said_at: String,
    /// The `hive status` line; empty while there is nothing to say.
    #[serde(default)]
    line: String,
}

fn mb(bytes: u64) -> u64 {
    bytes >> 20
}

fn size(bytes: u64) -> String {
    crate::sweep::size_text(bytes as i64)
}

fn size_mb(n: u64) -> String {
    size(n << 20)
}

/// What ran, from one process listing and the runs in flight.
pub(crate) fn activity(
    s: &hive_store::Store,
    listing: &[hive_hand_core::procs::ProcInfo],
) -> Activity {
    let mut out = Activity::default();
    let mut clones: Vec<String> = Vec::new();
    if let Ok(conn) = s.conn() {
        for r in crate::util::query_rows(
            &conn,
            "SELECT project, clone FROM runs WHERE status = 'running' ORDER BY project",
            &[],
        )
        .unwrap_or_default()
        {
            *out.jobs.entry(r.str("project")).or_default() += 1;
            let clone = r.str("clone");
            if !clone.is_empty() {
                clones.push(clone);
            }
        }
    }
    let work = crate::executor::local_work_root(s);
    let mut counts: BTreeMap<String, i64> = BTreeMap::new();
    for p in hive_hand_core::procs::processes_under_in(&work, listing) {
        let in_run = clones.iter().any(|c| {
            let c = Path::new(c);
            let tmp = format!("{}.tmp", c.display());
            p.cwd.starts_with(c) || p.cwd.starts_with(&tmp) || p.exe.starts_with(c)
        });
        if !in_run {
            out.left_running += 1;
            *counts.entry(p.name.clone()).or_default() += 1;
        }
    }
    let mut ranked: Vec<(String, i64)> = counts.into_iter().collect();
    ranked.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    out.left_names = ranked.into_iter().take(5).collect();
    out.simulators = listing.iter().filter(|p| p.name == "launchd_sim").count() as i64;
    out
}

/// The processes of this user, in a test none: the machine's own would
/// make the record depend on the host.
fn listing() -> Vec<hive_hand_core::procs::ProcInfo> {
    #[cfg(test)]
    {
        Vec::new()
    }
    #[cfg(not(test))]
    {
        hive_hand_core::procs::list_processes()
    }
}

impl Activity {
    /// "3 jobs ran (proj 2, site 1), 4 programs were left running under the
    /// work folder (node 4) and 2 simulators were booted".
    pub(crate) fn phrase(&self) -> String {
        let mut parts = Vec::new();
        let jobs: i64 = self.jobs.values().sum();
        if jobs > 0 {
            let each = self
                .jobs
                .iter()
                .map(|(p, n)| format!("{p} {n}"))
                .collect::<Vec<_>>()
                .join(", ");
            parts.push(format!(
                "{jobs} {} ran ({each})",
                if jobs == 1 { "job" } else { "jobs" }
            ));
        }
        if self.left_running > 0 {
            let names = self
                .left_names
                .iter()
                .map(|(p, n)| format!("{p} {n}"))
                .collect::<Vec<_>>()
                .join(", ");
            parts.push(format!(
                "{} {} left running under the work folder by no run in flight{}",
                self.left_running,
                if self.left_running == 1 {
                    "program was"
                } else {
                    "programs were"
                },
                if names.is_empty() {
                    String::new()
                } else {
                    format!(" ({names})")
                }
            ));
        }
        if self.simulators > 0 {
            parts.push(format!(
                "{} {} booted",
                self.simulators,
                if self.simulators == 1 {
                    "simulator was"
                } else {
                    "simulators were"
                }
            ));
        }
        match parts.len() {
            0 => "no job, left-over program or simulator ran".into(),
            1 => parts.remove(0),
            _ => {
                let last = parts.pop().unwrap_or_default();
                format!("{} and {last}", parts.join(", "))
            }
        }
    }
}

/// The rows since `since`, oldest first.
pub(crate) fn rows_since(s: &hive_store::Store, since: &str) -> Vec<SwapRow> {
    let Ok(conn) = s.conn() else {
        return Vec::new();
    };
    crate::util::query_rows(
        &conn,
        "SELECT at, detail FROM events WHERE action = ? AND at >= ? ORDER BY seq",
        &[&EVENT, &since],
    )
    .unwrap_or_default()
    .iter()
    .filter_map(row_of)
    .collect()
}

fn row_of(r: &Row) -> Option<SwapRow> {
    let mut row: SwapRow = serde_json::from_str(&r.str("detail")).ok()?;
    row.at = r.str("at");
    Some(row)
}

/// The last row written, if any.
pub(crate) fn last_row(s: &hive_store::Store) -> Option<SwapRow> {
    let conn = s.conn().ok()?;
    crate::util::query_rows(
        &conn,
        "SELECT at, detail FROM events WHERE action = ? ORDER BY seq DESC LIMIT 1",
        &[&EVENT],
    )
    .ok()?
    .first()
    .and_then(row_of)
}

/// The last `capacity.swap` row as `hive status --json` and the hub's
/// machine panel show it: its time, swap, free disk, programs and what ran.
pub fn last_record(s: &hive_store::Store) -> Option<serde_json::Value> {
    let row = last_row(s)?;
    let mut v = serde_json::to_value(&row).ok()?;
    if let Some(m) = v.as_object_mut() {
        m.insert("at".into(), serde_json::Value::String(row.at.clone()));
    }
    Some(v)
}

/// The `swap` line of `hive status`: the warning while the swap is over
/// `daemon.swap_warn_mb` and the disk over its floor; empty otherwise.
pub fn status_line(s: &hive_store::Store) -> String {
    read_state(s).line
}

fn read_state(s: &hive_store::Store) -> WarnState {
    match s.meta(WARN_META) {
        Ok((text, true)) if !text.is_empty() => serde_json::from_str(&text).unwrap_or_default(),
        _ => WarnState::default(),
    }
}

fn write_state(s: &hive_store::Store, state: &WarnState) {
    let text = if *state == WarnState::default() {
        String::new()
    } else {
        serde_json::to_string(state).unwrap_or_default()
    };
    let _ = s.set_meta(WARN_META, &text);
}

fn bytes_of(row: &SwapRow, name: &str) -> Option<u64> {
    row.programs
        .iter()
        .filter(|p| p.name == name)
        .map(|p| p.bytes)
        .max()
}

/// A span's two times: the first with its date, the second as "03:40"
/// when it falls on the same day.
fn span_times(from: &str, to: &str) -> (String, String) {
    let a = crate::util::must_iso(from);
    let b = crate::util::must_iso(to);
    let to_text = if a.date_naive() == b.date_naive() {
        b.format("%H:%M").to_string()
    } else {
        b.format("%Y-%m-%d %H:%M").to_string()
    };
    (a.format("%Y-%m-%d %H:%M").to_string(), to_text)
}

/// The passes of the record in which `name` grew the most, and what ran
/// in them: "fseventsd grew 12.0 GB between 2026-12-10 02:10 and 03:40 UTC
/// while 3 jobs ran (proj 3) and 2 simulators were booted". Two
/// consecutive rows that both name the program make one span; the growth
/// is the later footprint less the earlier, and what ran is the later
/// row's. Empty when no span shows it growing.
pub(crate) fn growth_reading(rows: &[SwapRow], name: &str) -> Vec<String> {
    if name.is_empty() {
        return Vec::new();
    }
    let mut spans: Vec<(u64, usize)> = rows
        .windows(2)
        .enumerate()
        .filter_map(|(i, w)| {
            let before = bytes_of(&w[0], name)?;
            let after = bytes_of(&w[1], name)?;
            (after > before).then_some((after - before, i))
        })
        .collect();
    spans.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    spans
        .into_iter()
        .take(SPANS)
        .map(|(grew, i)| {
            let (from, to) = span_times(&rows[i].at, &rows[i + 1].at);
            format!(
                "{name} grew {} between {from} and {to} UTC while {}",
                size(grew),
                rows[i + 1].ran.phrase()
            )
        })
        .collect()
}

/// The maintenance pass's stage: record, warn, read the record. Returns
/// the daemon's lines.
pub(crate) fn tend_swap(s: &hive_store::Store, now: &str, actor: &str) -> Vec<String> {
    let work = crate::executor::local_work_root(s);
    let reading = crate::swapuse::read(&work);
    let free = crate::executor::free_mb(&work);
    let programs = match &reading {
        Some(r) if mb(r.used) >= RECORD_MIN_MB => crate::swapuse::largest(PROGRAMS),
        _ => Vec::new(),
    };
    tend_with(s, now, actor, reading, free, programs, &listing())
}

pub(crate) fn tend_with(
    s: &hive_store::Store,
    now: &str,
    actor: &str,
    reading: Option<SwapUse>,
    free_mb: i32,
    programs: Vec<Program>,
    listing: &[hive_hand_core::procs::ProcInfo],
) -> Vec<String> {
    let mut lines = Vec::new();
    let used = reading.as_ref().map(|r| r.used).unwrap_or(0);
    let previous = last_row(s);
    // 1. The record: one row a pass while the swap is a gigabyte or more.
    if mb(used) >= RECORD_MIN_MB {
        let row = SwapRow {
            at: now.to_string(),
            swap_mb: mb(used),
            free_mb: i64::from(free_mb),
            programs: programs.clone(),
            ran: activity(s, listing),
        };
        if let (Ok(conn), Ok(detail)) = (s.conn(), serde_json::to_value(&row)) {
            crate::util::event_at(
                &conn,
                now,
                actor,
                EVENT,
                crate::executor::LOCAL_EXECUTOR,
                detail,
            );
        }
    }
    // 2. The warning.
    let warn_mb = s.setting_int(WARN_SETTING).max(0) as u64;
    let floor = s.setting_int("daemon.min_free_mb").max(0) as i32;
    let mut state = read_state(s);
    let Some(mut reading) = reading.filter(|_| warn_mb > 0 && mb(used) >= warn_mb) else {
        // Under the threshold (or off): the next crossing says it again.
        write_state(s, &WarnState::default());
        return lines;
    };
    if floor > 0 && free_mb < floor {
        // Under the floor the reclaim ladder and the disk line say it.
        state.line.clear();
        write_state(s, &state);
        return lines;
    }
    if let Some(top) = programs.first()
        && top.bytes >= reading.top_bytes
    {
        reading.top_process = top.name.clone();
        reading.top_bytes = top.bytes;
    }
    let work = crate::executor::local_work_root(s);
    let growth = previous
        .as_ref()
        .filter(|p| !p.at.is_empty())
        .map(|p| {
            let now_mb = mb(used);
            let (from, _) = span_times(&p.at, now);
            if now_mb == p.swap_mb {
                format!("unchanged since {from} UTC")
            } else if now_mb > p.swap_mb {
                format!("up {} since {from} UTC", size_mb(now_mb - p.swap_mb))
            } else {
                format!("down {} since {from} UTC", size_mb(p.swap_mb - now_mb))
            }
        })
        .unwrap_or_default();
    let mut line = format!(
        "{}; {free_mb} MB free on {}",
        reading.sentence(),
        work.display()
    );
    if floor > 0 {
        line.push_str(&format!(" (floor {floor} MB)"));
    }
    if !growth.is_empty() {
        line.push_str(&format!("; swap {growth}"));
    }
    state.line = line.clone();
    let due = state.said_mb == 0 || mb(used).saturating_mul(2) >= state.said_mb.saturating_mul(3);
    if !due {
        write_state(s, &state);
        return lines;
    }
    state.said_mb = mb(used);
    state.said_at = now.to_string();
    write_state(s, &state);
    // 3. The reading of the record.
    let since =
        crate::util::format_iso(crate::util::must_iso(now) - chrono::Duration::days(READ_DAYS));
    let spans = growth_reading(&rows_since(s, &since), &reading.top_process);
    let summary = crate::util::trunc(
        &format!("swap on the work disk: {}", reading.sentence()),
        230,
    );
    let mut body = vec![
        format!(
            "{}. The work filesystem `{}` has {free_mb} MB free{}; nothing is held yet, and no new run waits until free space falls under the floor.",
            reading.sentence(),
            work.display(),
            if floor > 0 {
                format!(", over `daemon.min_free_mb` ({floor} MB)")
            } else {
                String::new()
            }
        ),
        String::new(),
    ];
    if !growth.is_empty() {
        body.push(format!("The swap is {growth} (the last reading)."));
        body.push(String::new());
    }
    if spans.is_empty() {
        body.push(format!(
            "The `{EVENT}` record of the last {READ_DAYS} days shows no pass in which {} grew.",
            if reading.top_process.is_empty() {
                "the largest program".to_string()
            } else {
                reading.top_process.clone()
            }
        ));
    } else {
        body.push(format!(
            "Where the `{EVENT}` record of the last {READ_DAYS} days shows the largest program growing the most:"
        ));
        body.push(String::new());
        for span in &spans {
            body.push(format!("- {span}"));
        }
    }
    body.push(String::new());
    body.push(format!(
        "Hive reports this; it stops nothing. It says it again when the swap grows by half again, or after it falls under `{WARN_SETTING}` ({warn_mb} MB) and comes back; 0 turns this warning off."
    ));
    let brain = s
        .conn()
        .map(|c| crate::board::brain_project(&c))
        .unwrap_or_default();
    if !crate::util::is_nil(&brain) {
        crate::board::create_finding_or_warn(
            s,
            now.to_string(),
            "swap warning",
            crate::board::PostOpts {
                kind: "finding".into(),
                project: brain.str("slug"),
                area: "runner".into(),
                thread: "swap".into(),
                summary: summary.clone(),
                body: body.join("\n") + "\n",
                agent: crate::board::actor_agent(s, actor.to_string()),
                date: now.to_string(),
                ..Default::default()
            },
        );
    }
    lines.push(summary);
    lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_helpers::{TEST_NOW, new_bare_repo, new_store, serial};

    fn at(minutes: i64) -> String {
        crate::util::format_iso(
            crate::util::must_iso(TEST_NOW) + chrono::Duration::minutes(minutes),
        )
    }

    fn program(name: &str, pid: i64, gb: u64) -> Program {
        Program {
            name: name.into(),
            pid,
            bytes: gb << 30,
        }
    }

    fn swap(gb: u64) -> SwapUse {
        SwapUse {
            used: gb << 30,
            top_process: "fseventsd".into(),
            top_bytes: gb << 30,
        }
    }

    fn findings(s: &hive_store::Store) -> Vec<Row> {
        crate::util::query_rows(
            &s.conn().unwrap(),
            "SELECT summary, body, project FROM posts WHERE kind = 'finding' AND area = 'runner' AND thread = 'swap' ORDER BY rowid",
            &[],
        )
        .unwrap()
    }

    fn brain(s: &hive_store::Store) {
        new_bare_repo(s);
        crate::util::exec1(
            &*s.conn().unwrap(),
            "UPDATE projects SET brain = 1 WHERE slug = 'proj'",
            &[],
        );
    }

    /// TASK-265 proof 1: over `daemon.swap_warn_mb` with the disk over its
    /// floor, one finding and the status line; the same reading again says
    /// nothing; a reading half again larger says it once more.
    #[test]
    fn swap_over_the_threshold_is_said_once_before_the_floor() {
        let _serial = serial();
        let s = new_store();
        brain(&s);
        s.set_setting(hive_store::HUMAN_AGENT, "daemon.min_free_mb", "10240")
            .unwrap();
        s.set_setting(hive_store::HUMAN_AGENT, WARN_SETTING, "10240")
            .unwrap();
        let _free = crate::executor::pin_free_mb(60_000);
        let _programs = crate::swapuse::pin_programs(vec![
            program("fseventsd", 361, 20),
            program("Xcode", 900, 4),
            program("node", 77, 1),
        ]);
        assert_eq!(status_line(&s), "");
        {
            let _swap = crate::swapuse::pin_swap(swap(12));
            let lines = tend_swap(&s, &at(0), "daemon");
            assert_eq!(lines.len(), 1, "{lines:?}");
        }
        let posted = findings(&s);
        assert_eq!(posted.len(), 1, "{posted:?}");
        assert_eq!(posted[0].str("project"), "proj");
        assert!(
            posted[0].str("summary").starts_with(
                "swap on the work disk: 12.0 GB of swap files are on this disk; fseventsd holds 20.0 GB of memory; restarting it, or the "
            ),
            "{posted:?}"
        );
        assert!(
            posted[0].str("body").contains("60000 MB free"),
            "{posted:?}"
        );
        let line = status_line(&s);
        assert!(
            line.starts_with("12.0 GB of swap files are on this disk; fseventsd holds 20.0 GB")
                && line.contains("60000 MB free on ")
                && line.contains("(floor 10240 MB)"),
            "{line}"
        );
        // The same reading the next pass: nothing new is said, the line stays.
        {
            let _swap = crate::swapuse::pin_swap(swap(12));
            assert!(tend_swap(&s, &at(10), "daemon").is_empty());
        }
        assert_eq!(findings(&s).len(), 1);
        let line = status_line(&s);
        assert!(
            line.ends_with("; swap unchanged since 2026-09-06 10:00 UTC"),
            "{line}"
        );
        // Grown, but not by half again: still nothing.
        {
            let _swap = crate::swapuse::pin_swap(swap(17));
            assert!(tend_swap(&s, &at(20), "daemon").is_empty());
        }
        assert_eq!(findings(&s).len(), 1);
        assert!(status_line(&s).contains("swap up 5.0 GB since 2026-09-06 10:10 UTC"));
        // Half again larger than when it was said (12 -> 18): once more.
        {
            let _swap = crate::swapuse::pin_swap(swap(18));
            assert_eq!(tend_swap(&s, &at(30), "daemon").len(), 1);
            assert!(tend_swap(&s, &at(40), "daemon").is_empty());
        }
        let posted = findings(&s);
        assert_eq!(posted.len(), 2, "{posted:?}");
        assert!(posted[1].str("summary").contains("18.0 GB of swap files"));
        // Under the threshold the line goes; coming back says it again.
        {
            let _swap = crate::swapuse::pin_swap(swap(5));
            assert!(tend_swap(&s, &at(50), "daemon").is_empty());
        }
        assert_eq!(status_line(&s), "");
        {
            let _swap = crate::swapuse::pin_swap(swap(12));
            assert_eq!(tend_swap(&s, &at(60), "daemon").len(), 1);
        }
        assert_eq!(findings(&s).len(), 3);
        // Under the floor the disk line says it (reclaim), not this warning.
        {
            let _swap = crate::swapuse::pin_swap(swap(40));
            let _low = crate::executor::pin_free_mb(5_000);
            assert!(tend_swap(&s, &at(70), "daemon").is_empty());
            assert_eq!(status_line(&s), "");
        }
        assert_eq!(findings(&s).len(), 3);
        // 0 turns it off.
        s.set_setting(hive_store::HUMAN_AGENT, WARN_SETTING, "0")
            .unwrap();
        {
            let _swap = crate::swapuse::pin_swap(swap(60));
            assert!(tend_swap(&s, &at(80), "daemon").is_empty());
        }
        assert_eq!(status_line(&s), "");
        assert_eq!(findings(&s).len(), 3);
    }

    /// TASK-265 proof 2: under a gigabyte of swap no `capacity.swap` row;
    /// over it, one per pass, with the three largest programs.
    #[test]
    fn a_pass_with_a_gigabyte_of_swap_records_one_row_with_three_programs() {
        let _serial = serial();
        let s = new_store();
        let _free = crate::executor::pin_free_mb(60_000);
        let _programs = crate::swapuse::pin_programs(vec![
            program("fseventsd", 361, 9),
            program("Xcode", 900, 4),
            program("node", 77, 2),
            program("Safari", 12, 1),
        ]);
        let count = || {
            let conn = s.conn().unwrap();
            crate::util::query_rows(
                &conn,
                "SELECT COUNT(*) AS n FROM events WHERE action = 'capacity.swap'",
                &[],
            )
            .unwrap()[0]
                .int("n")
        };
        {
            let _swap = crate::swapuse::pin_swap(SwapUse {
                used: 900 << 20,
                ..Default::default()
            });
            tend_swap(&s, &at(0), "daemon");
        }
        assert_eq!(count(), 0, "under a gigabyte writes nothing");
        {
            // No swap on the work disk at all.
            tend_swap(&s, &at(5), "daemon");
        }
        assert_eq!(count(), 0);
        assert!(last_record(&s).is_none());
        {
            let _swap = crate::swapuse::pin_swap(swap(2));
            tend_swap(&s, &at(10), "daemon");
            assert_eq!(count(), 1);
            tend_swap(&s, &at(20), "daemon");
            assert_eq!(count(), 2, "one row per pass");
        }
        let row = last_row(&s).unwrap();
        assert_eq!(row.at, at(20));
        assert_eq!(row.swap_mb, 2048);
        assert_eq!(row.free_mb, 60_000);
        assert_eq!(
            row.programs
                .iter()
                .map(|p| (p.name.as_str(), p.pid))
                .collect::<Vec<_>>(),
            vec![("fseventsd", 361), ("Xcode", 900), ("node", 77)]
        );
        let v = last_record(&s).unwrap();
        assert_eq!(v["at"], at(20));
        assert_eq!(v["swap_mb"], 2048);
        assert_eq!(v["programs"][0]["name"], "fseventsd");
        assert_eq!(v["programs"].as_array().unwrap().len(), 3);
        assert!(v.get("simulators").is_some(), "{v}");
    }

    /// TASK-265 proof 3: the finding names the passes of largest growth from
    /// the recorded rows, with what ran in them.
    #[test]
    fn the_finding_names_the_passes_where_the_largest_program_grew_most() {
        let _serial = serial();
        let s = new_store();
        brain(&s);
        s.set_setting(hive_store::HUMAN_AGENT, WARN_SETTING, "10240")
            .unwrap();
        let _free = crate::executor::pin_free_mb(60_000);
        let ran = |jobs: &[(&str, i64)], left: i64, sims: i64| Activity {
            jobs: jobs.iter().map(|(p, n)| (p.to_string(), *n)).collect(),
            left_running: left,
            left_names: if left > 0 {
                [("node".to_string(), left)].into_iter().collect()
            } else {
                BTreeMap::new()
            },
            simulators: sims,
        };
        let rows = [
            (at(0), 2, ran(&[], 0, 0)),
            (at(60), 3, ran(&[("proj", 1)], 0, 0)),
            (at(130), 15, ran(&[("site", 2)], 4, 2)),
            (at(200), 16, ran(&[], 0, 0)),
            (at(260), 24, ran(&[("proj", 1)], 0, 1)),
        ];
        let conn = s.conn().unwrap();
        for (when, gb, activity) in rows {
            let row = SwapRow {
                at: when.clone(),
                swap_mb: gb * 1024,
                free_mb: 60_000,
                programs: vec![program("fseventsd", 361, gb), program("Xcode", 900, 2)],
                ran: activity,
            };
            crate::util::event_at(
                &conn,
                &when,
                "daemon",
                EVENT,
                "local",
                serde_json::to_value(&row).unwrap(),
            );
        }
        drop(conn);
        let read = growth_reading(&rows_since(&s, &at(-60)), "fseventsd");
        assert_eq!(
            read,
            vec![
                "fseventsd grew 12.0 GB between 2026-09-06 11:00 and 12:10 UTC while 2 jobs ran (site 2), 4 programs were left running under the work folder by no run in flight (node 4) and 2 simulators were booted",
                "fseventsd grew 8.0 GB between 2026-09-06 13:20 and 14:20 UTC while 1 job ran (proj 1) and 1 simulator was booted",
            ]
        );
        assert!(growth_reading(&rows_since(&s, &at(-60)), "Xcode").is_empty());
        let _programs = crate::swapuse::pin_programs(vec![program("fseventsd", 361, 30)]);
        let _swap = crate::swapuse::pin_swap(swap(30));
        assert_eq!(tend_swap(&s, &at(300), "daemon").len(), 1);
        let posted = findings(&s);
        assert_eq!(posted.len(), 1);
        let body = posted[0].str("body");
        assert!(
            body.contains("- fseventsd grew 12.0 GB between 2026-09-06 11:00 and 12:10 UTC while 2 jobs ran (site 2), 4 programs"),
            "{body}"
        );
        assert!(
            body.contains("The swap is up 6.0 GB since 2026-09-06 14:20 UTC"),
            "{body}"
        );
    }

    #[test]
    fn what_ran_counts_runs_by_project_and_programs_left_by_none() {
        let _serial = serial();
        let s = new_store();
        let work = crate::executor::local_work_root(&s);
        let live = work.join("proj-job-1");
        let done = work.join("proj-job-0");
        std::fs::create_dir_all(&live).unwrap();
        std::fs::create_dir_all(&done).unwrap();
        crate::util::exec1(
            &*s.conn().unwrap(),
            "INSERT INTO runs (id, job_id, agent, project, started_at, status, clone) VALUES ('r1', 'job-1', 'w', 'proj', ?, 'running', ?), ('r0', 'job-0', 'w', 'proj', ?, 'done', ?)",
            &[
                &TEST_NOW,
                &live.display().to_string(),
                &TEST_NOW,
                &done.display().to_string(),
            ],
        );
        let proc = |pid: i32, name: &str, cwd: &Path| hive_hand_core::procs::ProcInfo {
            pid,
            ppid: 1,
            pgid: pid,
            name: name.into(),
            cwd: cwd.to_path_buf(),
            exe: std::path::PathBuf::from("/usr/local/bin").join(name),
        };
        let listing = vec![
            proc(1001, "cargo", &live),
            proc(1002, "node", &done),
            proc(1003, "node", &done.join("web")),
            proc(1004, "esbuild", &done),
            proc(1005, "launchd_sim", Path::new("/")),
            proc(1006, "launchd_sim", Path::new("/")),
            proc(1007, "zsh", Path::new("/Users/someone")),
        ];
        let ran = activity(&s, &listing);
        assert_eq!(ran.jobs, [("proj".to_string(), 1)].into_iter().collect());
        assert_eq!(ran.left_running, 3, "{ran:?}");
        assert_eq!(
            ran.left_names,
            [("esbuild".to_string(), 1), ("node".to_string(), 2)]
                .into_iter()
                .collect()
        );
        assert_eq!(ran.simulators, 2);
        assert_eq!(
            ran.phrase(),
            "1 job ran (proj 1), 3 programs were left running under the work folder by no run in flight (esbuild 1, node 2) and 2 simulators were booted"
        );
        assert_eq!(
            Activity::default().phrase(),
            "no job, left-over program or simulator ran"
        );
    }
}
