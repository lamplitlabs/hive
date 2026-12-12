//! How much of the work filesystem the operating system's swap holds, and
//! which program holds the most memory, for the disk-floor note.
//!
//! On 2026-12-11 forty jobs waited a day under `daemon.min_free_mb` while
//! the reclaim ladder freed under a megabyte each pass: macOS kept 44 GB of
//! swap files in the VM volume of the work disk's APFS container, because
//! one system program (fseventsd) had grown to 43 GB of memory. Nothing of
//! Hive's was the reason and Hive said nothing about swap, so the owner had
//! to ask why the queue waited. The ladder now reads the swap in use when it
//! ends under the floor and, when that swap sits on the work filesystem and
//! is large against the floor, says it first, with the program that holds
//! the most memory. Hive only reports it; it never stops that program.
//!
//! macOS: `sysctl -n vm.swapusage` for the swap in use, the swap files'
//! folder (`vm.swapfileprefix`) on the same APFS container as the work
//! folder (`df -P`), and the memory footprint `top` reports (`MEM`, which
//! counts compressed and swapped pages; RSS showed fseventsd at 1.4 GB).
//! Linux: the swap files of `/proc/swaps` on the work folder's filesystem
//! and the largest `VmRSS + VmSwap` of `/proc/<pid>/status`.

use serde::{Deserialize, Serialize};
use std::path::Path;

/// Swap under this many MB is never "large": the floor alone is the story.
const LARGE_MIN_MB: u64 = 1024;

/// The swap of the work filesystem as one ladder read it.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct SwapUse {
    /// Bytes of swap in use in files on the work filesystem.
    pub used: u64,
    /// The program holding the most memory, by its footprint; empty when
    /// it could not be read.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub top_process: String,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub top_bytes: u64,
}

fn is_zero(n: &u64) -> bool {
    *n == 0
}

impl SwapUse {
    /// Large against the floor: at least a gigabyte, and at least half the
    /// floor, so giving it back would go most of the way to clearing it.
    pub(crate) fn large(&self, floor_mb: i32) -> bool {
        let used_mb = self.used >> 20;
        used_mb >= LARGE_MIN_MB && used_mb.saturating_mul(2) >= floor_mb.max(0) as u64
    }

    /// The sentence the note, the hold line and `hive status` lead with.
    pub(crate) fn sentence(&self) -> String {
        let size = crate::sweep::size_text(self.used as i64);
        let machine = if cfg!(target_os = "macos") {
            "the Mac"
        } else {
            "the machine"
        };
        if self.top_process.is_empty() {
            format!(
                "{size} of swap files are on this disk; restarting the program that holds the most memory, or {machine}, gives the space back"
            )
        } else {
            format!(
                "{size} of swap files are on this disk; {} holds {} of memory; restarting it, or {machine}, gives the space back",
                self.top_process,
                crate::sweep::size_text(self.top_bytes as i64)
            )
        }
    }
}

/// The swap in use on the filesystem of `work`, `None` when there is none,
/// its files sit on another disk, or it cannot be read. In a test, what the
/// thread pinned (`pin_swap`), or none: the machine's own swap would make
/// every disk-floor test depend on the host.
pub(crate) fn read(work: &Path) -> Option<SwapUse> {
    #[cfg(test)]
    {
        let _ = work;
        SWAP_PIN.with(|pin| pin.borrow().clone())
    }
    #[cfg(not(test))]
    {
        read_machine(work)
    }
}

#[cfg(test)]
thread_local! {
    static SWAP_PIN: std::cell::RefCell<Option<SwapUse>> = const { std::cell::RefCell::new(None) };
}

/// Pins what `read` reports on this thread until the guard drops.
#[cfg(test)]
pub(crate) fn pin_swap(swap: SwapUse) -> SwapPin {
    SwapPin(SWAP_PIN.with(|pin| pin.replace(Some(swap))))
}

#[cfg(test)]
#[must_use = "the pin holds only while its guard lives"]
pub(crate) struct SwapPin(Option<SwapUse>);

#[cfg(test)]
impl Drop for SwapPin {
    fn drop(&mut self) {
        let was = self.0.take();
        SWAP_PIN.with(|pin| *pin.borrow_mut() = was);
    }
}

#[cfg(all(not(test), any(target_os = "macos", target_os = "linux")))]
fn output(program: &str, args: &[&str]) -> Option<String> {
    let mut cmd = std::process::Command::new(program);
    cmd.args(args);
    let out = crate::proc::output_within(&mut cmd, std::time::Duration::from_secs(10)).ok()?;
    (!out.timed_out && out.status.is_some_and(|s| s.success())).then_some(out.stdout)
}

#[cfg(all(not(test), target_os = "macos"))]
fn read_machine(work: &Path) -> Option<SwapUse> {
    let used = parse_swapusage(&output("sysctl", &["-n", "vm.swapusage"])?)?;
    if used == 0 {
        return None;
    }
    let prefix = output("sysctl", &["-n", "vm.swapfileprefix"])
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "/System/Volumes/VM/swapfile".into());
    let dir = Path::new(&prefix).parent()?.to_path_buf();
    let device =
        |p: &Path| output("df", &["-P", &p.display().to_string()]).and_then(|t| df_device(&t));
    if apfs_container(&device(&dir)?) != apfs_container(&device(work)?) {
        return None;
    }
    let (top_process, top_bytes) = output(
        "top",
        &[
            "-l",
            "1",
            "-o",
            "mem",
            "-n",
            "1",
            "-stats",
            "pid,mem,command",
        ],
    )
    .and_then(|t| parse_top(&t))
    .unwrap_or_default();
    Some(SwapUse {
        used,
        top_process,
        top_bytes,
    })
}

#[cfg(all(not(test), target_os = "linux"))]
fn read_machine(work: &Path) -> Option<SwapUse> {
    use std::os::unix::fs::MetadataExt;
    let text = std::fs::read_to_string("/proc/swaps").ok()?;
    let dev = std::fs::metadata(work).ok()?.dev();
    let used: u64 = parse_proc_swaps(&text)
        .into_iter()
        .filter(|(path, kind, _)| {
            kind == "file" && std::fs::metadata(path).is_ok_and(|m| m.dev() == dev)
        })
        .map(|(_, _, used)| used)
        .sum();
    if used == 0 {
        return None;
    }
    let (top_process, top_bytes) = top_linux().unwrap_or_default();
    Some(SwapUse {
        used,
        top_process,
        top_bytes,
    })
}

#[cfg(all(not(test), not(any(target_os = "macos", target_os = "linux"))))]
fn read_machine(_work: &Path) -> Option<SwapUse> {
    None
}

/// The program with the largest `VmRSS + VmSwap` under `/proc`.
#[cfg(all(not(test), target_os = "linux"))]
fn top_linux() -> Option<(String, u64)> {
    let mut best: Option<(String, u64)> = None;
    for e in std::fs::read_dir("/proc").ok()?.flatten() {
        if !e
            .file_name()
            .to_string_lossy()
            .chars()
            .all(|c| c.is_ascii_digit())
        {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(e.path().join("status")) else {
            continue;
        };
        if let Some((name, bytes)) = parse_proc_status(&text)
            && best.as_ref().is_none_or(|(_, b)| bytes > *b)
        {
            best = Some((name, bytes));
        }
    }
    best
}

/// One program and the memory it holds, by its footprint, for the
/// `capacity.swap` record (`swapwatch`).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct Program {
    pub name: String,
    pub pid: i64,
    pub bytes: u64,
}

/// The `n` programs holding the most memory, largest first; empty when it
/// cannot be read. In a test, what the thread pinned (`pin_programs`), or
/// none.
pub(crate) fn largest(n: usize) -> Vec<Program> {
    #[cfg(test)]
    {
        PROGRAMS_PIN.with(|pin| pin.borrow().iter().take(n).cloned().collect())
    }
    #[cfg(not(test))]
    {
        largest_machine(n)
    }
}

#[cfg(test)]
thread_local! {
    static PROGRAMS_PIN: std::cell::RefCell<Vec<Program>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Pins what `largest` reports on this thread until the guard drops.
#[cfg(test)]
pub(crate) fn pin_programs(programs: Vec<Program>) -> ProgramsPin {
    ProgramsPin(PROGRAMS_PIN.with(|pin| pin.replace(programs)))
}

#[cfg(test)]
#[must_use = "the pin holds only while its guard lives"]
pub(crate) struct ProgramsPin(Vec<Program>);

#[cfg(test)]
impl Drop for ProgramsPin {
    fn drop(&mut self) {
        let was = std::mem::take(&mut self.0);
        PROGRAMS_PIN.with(|pin| *pin.borrow_mut() = was);
    }
}

#[cfg(all(not(test), target_os = "macos"))]
fn largest_machine(n: usize) -> Vec<Program> {
    let count = n.max(1).to_string();
    output(
        "top",
        &[
            "-l",
            "1",
            "-o",
            "mem",
            "-n",
            &count,
            "-stats",
            "pid,mem,command",
        ],
    )
    .map(|t| parse_top_rows(&t, n))
    .unwrap_or_default()
}

#[cfg(all(not(test), target_os = "linux"))]
fn largest_machine(n: usize) -> Vec<Program> {
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return Vec::new();
    };
    let mut all: Vec<Program> = entries
        .flatten()
        .filter_map(|e| {
            let pid: i64 = e.file_name().to_string_lossy().parse().ok()?;
            let text = std::fs::read_to_string(e.path().join("status")).ok()?;
            let (name, bytes) = parse_proc_status(&text)?;
            Some(Program { name, pid, bytes })
        })
        .collect();
    all.sort_by(|a, b| b.bytes.cmp(&a.bytes));
    all.truncate(n);
    all
}

#[cfg(all(not(test), not(any(target_os = "macos", target_os = "linux"))))]
fn largest_machine(_n: usize) -> Vec<Program> {
    Vec::new()
}

/// The first `n` rows of `top -l 1 -o mem -n N -stats pid,mem,command`.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn parse_top_rows(text: &str, n: usize) -> Vec<Program> {
    text.lines()
        .skip_while(|l| !l.trim_start().starts_with("PID"))
        .skip(1)
        .filter(|l| !l.trim().is_empty())
        .filter_map(|row| {
            let mut fields = row.split_whitespace();
            let pid = fields.next()?.parse::<i64>().ok()?;
            let bytes = parse_size(fields.next()?)?;
            let name = fields.collect::<Vec<_>>().join(" ");
            (!name.is_empty()).then_some(Program { name, pid, bytes })
        })
        .take(n)
        .collect()
}

/// A size as `sysctl` and `top` write it: `41774.00M`, `43G`, `512K`,
/// `1234B` or a bare number of bytes; a trailing `+` or `-` (top's trend)
/// is dropped.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn parse_size(text: &str) -> Option<u64> {
    let t = text.trim().trim_end_matches(['+', '-']);
    let (num, unit) = match t.char_indices().last()? {
        (i, c) if c.is_ascii_alphabetic() => (&t[..i], c.to_ascii_uppercase()),
        _ => (t, 'B'),
    };
    let n: f64 = num.parse().ok()?;
    let mult: f64 = match unit {
        'B' => 1.0,
        'K' => 1024.0,
        'M' => 1024.0 * 1024.0,
        'G' => 1024.0 * 1024.0 * 1024.0,
        'T' => 1024.0 * 1024.0 * 1024.0 * 1024.0,
        _ => return None,
    };
    (n >= 0.0).then(|| (n * mult).round() as u64)
}

/// The `used` of `sysctl -n vm.swapusage`:
/// `total = 43008.00M  used = 41774.00M  free = 1234.00M  (encrypted)`.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn parse_swapusage(text: &str) -> Option<u64> {
    let rest = &text[text.find("used")? + "used".len()..];
    let rest = rest.trim_start().strip_prefix('=')?;
    parse_size(rest.split_whitespace().next()?)
}

/// The device of the second line of `df -P <path>`.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn df_device(text: &str) -> Option<String> {
    text.lines()
        .nth(1)
        .and_then(|l| l.split_whitespace().next())
        .map(str::to_string)
}

/// The APFS container of a volume's device: `/dev/disk3s6` and
/// `/dev/disk3s1s1` are both `disk3`. A device of another shape is itself.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn apfs_container(device: &str) -> String {
    let name = device.rsplit('/').next().unwrap_or(device);
    if let Some(rest) = name.strip_prefix("disk") {
        let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
        if !digits.is_empty() {
            return format!("disk{digits}");
        }
    }
    device.to_string()
}

/// The first process of `top -l 1 -o mem -n 1 -stats pid,mem,command`: its
/// command (which may hold spaces) and its memory footprint.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn parse_top(text: &str) -> Option<(String, u64)> {
    let mut lines = text
        .lines()
        .skip_while(|l| !l.trim_start().starts_with("PID"));
    lines.next()?;
    let row = lines.find(|l| !l.trim().is_empty())?;
    let mut fields = row.split_whitespace();
    fields.next()?.parse::<u64>().ok()?;
    let bytes = parse_size(fields.next()?)?;
    let command = fields.collect::<Vec<_>>().join(" ");
    (!command.is_empty()).then_some((command, bytes))
}

/// `/proc/swaps` as (file, type, bytes used).
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn parse_proc_swaps(text: &str) -> Vec<(String, String, u64)> {
    text.lines()
        .skip(1)
        .filter_map(|l| {
            let f: Vec<&str> = l.split_whitespace().collect();
            let used_kb: u64 = f.get(3)?.parse().ok()?;
            Some((
                f[0].replace("\\040", " "),
                f.get(1)?.to_string(),
                used_kb * 1024,
            ))
        })
        .collect()
}

/// A `/proc/<pid>/status`: its `Name` and `VmRSS + VmSwap` in bytes.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn parse_proc_status(text: &str) -> Option<(String, u64)> {
    let mut name = String::new();
    let mut kb = 0u64;
    for line in text.lines() {
        if let Some(v) = line.strip_prefix("Name:") {
            name = v.trim().to_string();
        } else if let Some(v) = line
            .strip_prefix("VmRSS:")
            .or_else(|| line.strip_prefix("VmSwap:"))
        {
            kb += v
                .split_whitespace()
                .next()
                .and_then(|n| n.parse::<u64>().ok())
                .unwrap_or(0);
        }
    }
    (!name.is_empty() && kb > 0).then_some((name, kb * 1024))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn swap_and_memory_are_read_from_what_the_system_tools_print() {
        assert_eq!(
            parse_swapusage("total = 43008.00M  used = 41774.00M  free = 1234.00M  (encrypted)\n"),
            Some(41774 << 20)
        );
        assert_eq!(
            parse_swapusage("total = 0.00M  used = 0.00M  free = 0.00M"),
            Some(0)
        );
        assert_eq!(parse_swapusage("nonsense"), None);
        assert_eq!(parse_size("43G+"), Some(43 << 30));
        assert_eq!(parse_size("512K"), Some(512 << 10));
        assert_eq!(parse_size("1234"), Some(1234));
        assert_eq!(parse_size("12Q"), None);
        assert_eq!(
            df_device(
                "Filesystem 512-blocks Used Available Capacity Mounted on\n/dev/disk3s6 965595304 10489672 91366328 11% /System/Volumes/VM\n"
            )
            .as_deref(),
            Some("/dev/disk3s6")
        );
        // The VM volume and the data volume share one APFS container.
        assert_eq!(
            apfs_container("/dev/disk3s6"),
            apfs_container("/dev/disk3s5")
        );
        assert_eq!(apfs_container("/dev/disk3s1s1"), "disk3");
        assert_ne!(
            apfs_container("/dev/disk3s6"),
            apfs_container("/dev/disk5s1")
        );
        assert_eq!(apfs_container("map auto_home"), "map auto_home");
        // `top` names the footprint, compressed memory included, and a
        // command with spaces whole.
        let top =
            "Processes: 700 total\nLoad Avg: 2.0\n\nPID    MEM   COMMAND\n361    43G+  fseventsd\n";
        assert_eq!(parse_top(top), Some(("fseventsd".into(), 43 << 30)));
        let top = "PID    MEM   COMMAND\n93005  659M  Microsoft Edge H\n";
        assert_eq!(parse_top(top), Some(("Microsoft Edge H".into(), 659 << 20)));
        assert_eq!(parse_top("no table"), None);
        let top = "PID    MEM   COMMAND\n361    43G+  fseventsd\n93005  659M  Microsoft Edge H\n88  12M-  launchd\n7  1M  kernel_task\n";
        assert_eq!(
            parse_top_rows(top, 3),
            vec![
                Program {
                    name: "fseventsd".into(),
                    pid: 361,
                    bytes: 43 << 30
                },
                Program {
                    name: "Microsoft Edge H".into(),
                    pid: 93005,
                    bytes: 659 << 20
                },
                Program {
                    name: "launchd".into(),
                    pid: 88,
                    bytes: 12 << 20
                },
            ]
        );
        assert!(parse_top_rows("no table", 3).is_empty());
        let swaps = "Filename\tType\tSize\tUsed\tPriority\n/swapfile file 4194300 1048576 -2\n/dev/sda2 partition 999 10 -3\n";
        assert_eq!(
            parse_proc_swaps(swaps),
            vec![
                ("/swapfile".into(), "file".into(), 1 << 30),
                ("/dev/sda2".into(), "partition".into(), 10 << 10),
            ]
        );
        assert_eq!(
            parse_proc_status("Name:\tjava\nVmRSS:\t 2048 kB\nVmSwap:\t 1024 kB\n"),
            Some(("java".into(), 3 << 20))
        );
    }

    #[test]
    fn swap_is_large_against_the_floor_from_half_of_it_and_a_gigabyte() {
        let swap = |mb: u64| SwapUse {
            used: mb << 20,
            ..Default::default()
        };
        assert!(swap(44_000).large(10_240));
        assert!(swap(5_120).large(10_240));
        assert!(!swap(4_000).large(10_240));
        assert!(
            !swap(900).large(1_000),
            "under a gigabyte is never the story"
        );
        let s = SwapUse {
            used: 44 << 30,
            top_process: "fseventsd".into(),
            top_bytes: 43 << 30,
        }
        .sentence();
        assert!(
            s.starts_with("44.0 GB of swap files are on this disk; fseventsd holds 43.0 GB of memory; restarting it, or the "),
            "{s}"
        );
    }
}
