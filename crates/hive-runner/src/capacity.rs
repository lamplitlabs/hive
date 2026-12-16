//! One capacity model for the fleet: every machine works out how many runs
//! it takes from its own hardware, the fleet's total is the sum over the
//! machines connected, and a project's share of it follows from how many
//! projects have work. No owner number is needed; the one optional override
//! is `capacity` (this machine's slots), and `hive stop` pauses.
//!
//! Per machine: `max(1, min(physical cores, RAM GB / 3))` - a run is a
//! worker clone with its install, its test run and the harness, about 3 GB
//! and one core at the peak. The load governor ([`crate::daemon_load`])
//! still backs off live on load and free memory with internal constants.
//!
//! Per project: `ceil(fleet / projects with work)`, never under one, so a
//! lone busy project can use every slot and several share them fairly.
//!
//! Per project on one machine ([`machine_share`]): `ceil(machine slots /
//! projects with work that machine could take)`. A lease counts a project's
//! jobs on the machine it leases for against that share (jobs.rs
//! `lease_job`), as the verify lock is a file on each machine: three of the
//! brain's runs on the Mac no longer fill the count of an idle 8-core hand,
//! and a project whose queued job the hand cannot run (it needs macOS, the
//! hand does not serve it) does not divide the hand's slots (TASK-156).

/// Megabytes of RAM one run is taken to need.
pub const MB_PER_RUN: i64 = 3072;

/// Runs a machine with `cores` physical cores and `mem_mb` of RAM takes at
/// once: the smaller of its cores and one run per [`MB_PER_RUN`], never
/// under one. An unknown memory size (0) leaves the cores alone to decide.
pub fn machine_slots(cores: i32, mem_mb: i64) -> i32 {
    let cores = cores.max(1);
    let by_mem = if mem_mb > 0 {
        (mem_mb / MB_PER_RUN).clamp(1, i64::from(i32::MAX)) as i32
    } else {
        cores
    };
    cores.min(by_mem).max(1)
}

/// A project's share of the fleet: `ceil(total / busy)`, at least one;
/// `busy` counts the projects with work (0 counts as one).
pub fn per_project(total: i32, busy: i32) -> i32 {
    let total = total.max(1);
    let busy = busy.max(1);
    ((total + busy - 1) / busy).max(1)
}

/// The `capacity` override: None for auto, Some(n) for a fixed number.
pub fn override_slots(s: &hive_store::Store) -> Option<i32> {
    let v = s.setting("capacity", "auto");
    let v = v.trim();
    if v.is_empty() || v.eq_ignore_ascii_case("auto") || v.eq_ignore_ascii_case("off") {
        return None;
    }
    v.parse::<i64>()
        .ok()
        .map(|n| n.clamp(0, i64::from(i32::MAX)) as i32)
}

/// This machine's slots: the `capacity` override, else its hardware.
pub fn local_slots(s: &hive_store::Store) -> i32 {
    override_slots(s).unwrap_or_else(|| {
        let m = crate::daemon_load::Machine::detect();
        machine_slots(m.cores, m.mem_mb)
    })
}

/// One machine's share of the fleet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MachineSlots {
    pub name: String,
    pub slots: i32,
}

/// The fleet as it stands: each active machine and its slots, the total,
/// the projects with work and a project's share.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fleet {
    pub machines: Vec<MachineSlots>,
    pub total: i32,
    pub busy_projects: i32,
    pub per_project: i32,
}

impl Fleet {
    /// "slots 18 = this machine 10 + vm-1 8, per project 6".
    pub fn line(&self) -> String {
        let parts = self
            .machines
            .iter()
            .map(|m| {
                let name = if m.name == crate::executor::LOCAL_EXECUTOR {
                    "this machine"
                } else {
                    m.name.as_str()
                };
                format!("{name} {}", m.slots)
            })
            .collect::<Vec<_>>()
            .join(" + ");
        format!(
            "slots {} = {parts}, per project {}",
            self.total, self.per_project
        )
    }
}

/// Reads the fleet from the store: this machine, then every active remote
/// executor with its `workers` (sized from its hardware by its probe).
pub fn fleet(s: &hive_store::Store) -> Fleet {
    let mut machines = vec![MachineSlots {
        name: crate::executor::LOCAL_EXECUTOR.to_string(),
        slots: local_slots(s),
    }];
    if let Ok(conn) = s.conn()
        && let Ok(mut stmt) = conn
            .prepare("SELECT name, workers FROM executors WHERE status = 'active' ORDER BY name")
        && let Ok(rows) = stmt.query_map([], |r| {
            Ok(MachineSlots {
                name: r.get(0)?,
                slots: r.get::<_, i64>(1)?.clamp(0, i64::from(i32::MAX)) as i32,
            })
        })
    {
        machines.extend(rows.flatten());
    }
    let busy: i32 = s
        .conn()
        .ok()
        .and_then(|conn| {
            conn.query_row(
                "SELECT COUNT(DISTINCT project) FROM jobs WHERE kind != 'experiment' AND status IN ('queued', 'leased')",
                [],
                |r| r.get::<_, i64>(0),
            )
            .ok()
        })
        .unwrap_or(0) as i32;
    let total: i32 = machines.iter().map(|m| m.slots).sum();
    Fleet {
        per_project: per_project(total, busy),
        machines,
        total,
        busy_projects: busy,
    }
}

/// The slots of machine `name` (empty or `local` is this one): this
/// machine's [`local_slots`], a paired machine's `workers` while it is
/// active, else none.
pub fn slots_of(s: &hive_store::Store, name: &str) -> i32 {
    if name.is_empty() || name == crate::executor::LOCAL_EXECUTOR {
        return local_slots(s);
    }
    s.conn()
        .ok()
        .and_then(|conn| {
            conn.query_row(
                "SELECT workers FROM executors WHERE name = ? AND status = 'active'",
                [name],
                |r| r.get::<_, i64>(0),
            )
            .ok()
        })
        .unwrap_or(0)
        .clamp(0, i64::from(i32::MAX)) as i32
}

/// The machine-level filters shared by the project-share count and status.
/// Cache capabilities once per machine, not once per job in the queue.
struct MachineFit<'a> {
    row: &'a crate::util::Row,
    remote: bool,
    caps: std::collections::BTreeSet<String>,
    reserved: bool,
}

impl<'a> MachineFit<'a> {
    fn new(row: &'a crate::util::Row) -> Self {
        Self {
            row,
            remote: row.str("name") != crate::executor::LOCAL_EXECUTOR,
            caps: crate::executor::caps(row),
            reserved: crate::executor::reserved(row),
        }
    }

    fn refusal(&self, project: &str, kind: &str, needs: &str) -> Option<String> {
        if self.remote && crate::jobs::STORE_KINDS.contains(&kind) {
            return Some("require the local store".into());
        }
        if !crate::executor::executor_allows(self.row, project) {
            return Some("outside project list".into());
        }
        if self.reserved && needs.trim().is_empty() {
            return Some("excluded by reservation".into());
        }
        let missing = hive_store::needs::missing(needs, &self.caps);
        (!missing.is_empty()).then(|| format!("need {}", missing.join(", ")))
    }
}

/// Idle nominal slots whose machine matches *some* queued work. This is an
/// upper bound, not a dry-run lease: lanes, load, agents and checks can still
/// hold work. Read the queue once, collapsing equivalent jobs before matching.
pub fn queue_fit_line(s: &hive_store::Store) -> anyhow::Result<String> {
    let groups = crate::util::query_rows(
        &*s.conn()?,
        "SELECT j.project, j.kind, j.needs, COUNT(*) AS n FROM jobs j \
         JOIN projects p ON p.slug = j.project WHERE j.status = 'queued' \
         AND p.status = 'active' AND j.kind != 'experiment' GROUP BY j.project, j.kind, j.needs",
        &[],
    )?;
    if groups.is_empty() {
        return Ok(String::new());
    }
    let now = s.now();
    let expired = crate::compute::rentals_past_hours(s, &now);
    let no_code = crate::jobs::brain_code_none(s);
    let mut idle = 0;
    let mut matching = 0;
    let mut details = Vec::new();
    for row in crate::executor::executor_rows(s, true) {
        let name = row.str("name");
        // Do not count the owner's conditional express lane as a fleet slot.
        let free = crate::executor::executor_free_slots(s, &row, &now, 0);
        let free = if name == crate::executor::LOCAL_EXECUTOR {
            (free - 1).max(0)
        } else {
            free
        };
        if free == 0 {
            continue;
        }
        idle += free;
        if expired.contains(&name) {
            details.push(format!("{name}: rental hours up"));
            continue;
        }
        let machine = MachineFit::new(&row);
        let mut reasons = std::collections::BTreeMap::new();
        let fits = groups.iter().any(|g| {
            let kind = g.str("kind");
            let reason = if !machine.remote
                && no_code
                && !crate::jobs::NO_CODE_KINDS.contains(&kind.as_str())
            {
                Some("need a checkout (brain.code none)".into())
            } else {
                machine.refusal(&g.str("project"), &kind, &g.str("needs"))
            };
            if let Some(reason) = reason {
                *reasons.entry(reason).or_insert(0) += g.int("n");
                false
            } else {
                true
            }
        });
        if fits {
            matching += free;
        } else {
            let why = reasons
                .into_iter()
                .map(|(why, n)| format!("{n} {why}"))
                .collect::<Vec<_>>();
            details.push(format!("{name}: {}", why.join(", ")));
        }
    }
    let mut line =
        format!("{matching} of {idle} idle slot(s) match queued work before scheduling limits");
    if !details.is_empty() {
        line.push_str("; ");
        line.push_str(&details.join("; "));
    }
    Ok(line)
}

/// The projects with work machine `name` could take: a queued or leased
/// job (not an experiment) of a project the machine serves, needing only
/// what the machine offers - and something, on a machine kept for the work
/// that needs it - and, on a paired machine, not of a kind that works this
/// machine's store (jobs.rs `STORE_KINDS`). The same checks the lease makes
/// of a machine, so a project none of whose jobs could run there does not
/// divide its slots.
pub fn busy_projects_on(s: &hive_store::Store, name: &str) -> i32 {
    let ex = crate::executor::executor_row(s, name);
    if crate::util::is_nil(&ex) {
        return 0;
    }
    let machine = MachineFit::new(&ex);
    let Ok(conn) = s.conn() else {
        return 0;
    };
    let Ok(mut stmt) = conn.prepare(
        "SELECT DISTINCT project, kind, needs FROM jobs WHERE kind != 'experiment' AND status IN ('queued', 'leased')",
    ) else {
        return 0;
    };
    let Ok(rows) = stmt.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
        ))
    }) else {
        return 0;
    };
    let mut busy = std::collections::BTreeSet::new();
    for (project, kind, needs) in rows.flatten() {
        if busy.contains(&project) || machine.refusal(&project, &kind, &needs).is_some() {
            continue;
        }
        busy.insert(project);
    }
    busy.len().min(i32::MAX as usize) as i32
}

/// A project's share of machine `name`'s slots (empty or `local` is this
/// one): [`per_project`] over the machine's slots and the projects with
/// work it could take ([`busy_projects_on`]).
pub fn machine_share(s: &hive_store::Store, name: &str) -> i32 {
    #[cfg(test)]
    if let Ok((n, true)) = s.meta(PIN_KEY)
        && let Ok(n) = n.parse::<i32>()
    {
        return n.max(1);
    }
    per_project(slots_of(s, name), busy_projects_on(s, name))
}

/// The share a lease for machine `name` counts a project's jobs on that
/// machine against: [`machine_share`], never below the fleet's
/// [`parallel_per_project`], so counting per machine never leaves a
/// machine fewer lanes than the fleet-wide count gave it.
pub fn share_on(s: &hive_store::Store, name: &str) -> i32 {
    parallel_per_project(s).max(machine_share(s, name))
}

/// A project's share of the fleet now.
pub fn parallel_per_project(s: &hive_store::Store) -> i32 {
    #[cfg(test)]
    if let Ok((n, true)) = s.meta(PIN_KEY)
        && let Ok(n) = n.parse::<i32>()
    {
        return n.max(1);
    }
    fleet(s).per_project
}

#[cfg(test)]
const PIN_KEY: &str = "test.per_project";

/// Tests fix a project's share on their own store, whatever the fleet says.
#[cfg(test)]
pub(crate) fn pin_per_project(s: &hive_store::Store, n: i32) {
    s.set_meta(PIN_KEY, &n.to_string())
        .expect("pin per project");
}

/// Tests that measure the share itself drop the pin and read the fleet.
#[cfg(test)]
pub(crate) fn unpin_per_project(s: &hive_store::Store) {
    s.conn()
        .expect("conn")
        .execute("DELETE FROM meta WHERE key = ?", [PIN_KEY])
        .expect("unpin per project");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_machine_takes_the_smaller_of_its_cores_and_its_memory() {
        for (name, cores, mem_mb, want) in [
            ("16 GB, 12 cores: five", 12, 16384, 5),
            ("64 GB, 32 cores: twenty-one, no cap of four", 32, 65536, 21),
            ("128 GB, 16 cores: the cores", 16, 131072, 16),
            ("8 GB, 8 cores: two", 8, 8192, 2),
            ("2 GB: never under one", 2, 2048, 1),
            ("memory unknown: the cores", 6, 0, 6),
            ("no cores reported: one", 0, 0, 1),
        ] {
            assert_eq!(machine_slots(cores, mem_mb), want, "{name}");
        }
    }

    #[test]
    fn a_project_gets_a_fair_share_and_a_lone_project_everything() {
        assert_eq!(per_project(18, 1), 18);
        assert_eq!(per_project(18, 0), 18, "no work yet counts as one");
        assert_eq!(per_project(18, 3), 6);
        assert_eq!(per_project(18, 4), 5, "rounded up");
        assert_eq!(per_project(2, 5), 1, "never under one");
        assert_eq!(per_project(0, 1), 1);
    }

    #[test]
    fn the_fleet_sums_its_machines_and_says_so() {
        let f = Fleet {
            machines: vec![
                MachineSlots {
                    name: crate::executor::LOCAL_EXECUTOR.into(),
                    slots: 10,
                },
                MachineSlots {
                    name: "vm-1".into(),
                    slots: 8,
                },
            ],
            total: 18,
            busy_projects: 3,
            per_project: per_project(18, 3),
        };
        assert_eq!(
            f.line(),
            "slots 18 = this machine 10 + vm-1 8, per project 6"
        );
    }
}
