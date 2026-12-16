//! The measures of the lifecycle, read from the events the store already
//! keeps (ADR-073, point 4): the time from a task to its merge and where
//! that time went, the time work waited on the owner, the review's findings
//! per pull request, how long the default branch's check was red, and the
//! share of steps done again.
//!
//! [`derive`] holds every rule. It reads rows handed to it and nothing
//! else - no store, no clock - so each rule is tested with rows written by
//! hand. [`measures`] loads the rows of one window from the store and calls
//! it. Every block answers its number together with the rows it was
//! counted from (`items`, at most [`MEASURES_ITEMS`] of them, the rest
//! counted in `items_more`) and the same number over the window before
//! (`before`), so the owner can check a figure by hand and see which way
//! it moved.

use anyhow::{Result, anyhow};
use rusqlite::params;
use serde::Serialize;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

pub const MEASURES_DEFAULT_DAYS: i64 = 14;
pub const MEASURES_MAX_DAYS: i64 = 90;
/// The most rows a block lists; its counts and sums cover every row.
pub const MEASURES_ITEMS: usize = 100;

/// The phases a task's time is cut into, in the order they are answered.
pub const PHASES: [&str; 5] = ["plan", "queue", "work", "deliver", "review"];
const PLAN: usize = 0;
const QUEUE: usize = 1;
const WORK: usize = 2;
const DELIVER: usize = 3;
const REVIEW: usize = 4;

const DAY: i64 = 86_400;
/// How long before a window a wait or a red stretch may have begun and
/// still be found.
const LOOK_BACK: i64 = 90 * DAY;

/// The events the measures read. The events table has no index on `at`, so
/// every read leads with these.
const ACTIONS: [&str; 13] = [
    "land.pr",
    "land.merged",
    "land.pr-closed",
    "review.owner",
    "review.changes",
    "review.merged",
    "review.ask",
    "review.queued",
    "review.again",
    "task.status",
    "task.cancelled",
    "pipeline.failed",
    "pipeline.passed",
];

/// A task as the measures read it.
#[derive(Debug, Clone, Default)]
pub struct TaskRow {
    pub id: String,
    pub project: String,
    pub title: String,
    pub created_at: String,
}

/// A job: a task's step (`source` is `task:<id>` or `task:<id>:<label>`)
/// or the fix job of a reviewer's change request.
#[derive(Debug, Clone, Default)]
pub struct JobRow {
    pub id: String,
    pub project: String,
    pub kind: String,
    pub source: String,
    pub status: String,
    pub created_at: String,
    /// Empty while the job is open.
    pub finished_at: String,
}

/// One run of a job. A run without `finished_at` ends `seconds` after it
/// started.
#[derive(Debug, Clone, Default)]
pub struct RunRow {
    pub job_id: String,
    pub started_at: String,
    pub finished_at: String,
    pub seconds: f64,
}

/// One event; `detail` is its JSON text as stored.
#[derive(Debug, Clone, Default)]
pub struct EventRow {
    pub seq: i64,
    pub at: String,
    pub actor: String,
    pub action: String,
    pub subject: String,
    pub detail: String,
}

/// Everything [`derive`] reads.
#[derive(Debug, Clone, Default)]
pub struct Rows {
    pub tasks: Vec<TaskRow>,
    pub jobs: Vec<JobRow>,
    pub runs: Vec<RunRow>,
    pub events: Vec<EventRow>,
}

/// The answer of `GET /api/v1/measures`.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Measures {
    pub project: String,
    pub days: i64,
    pub since: String,
    pub until: String,
    pub lead_time: LeadTime,
    pub owner_wait: OwnerWait,
    pub review: Review,
    pub red: Red,
    pub rework: Rework,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct LeadCounts {
    pub tasks: i64,
    pub median_minutes: i64,
    pub p90_minutes: i64,
}

/// From a task's creation to the merge of its pull request, and where that
/// time went.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct LeadTime {
    #[serde(flatten)]
    pub counts: LeadCounts,
    pub before: LeadCounts,
    pub phases: Vec<Phase>,
    pub items: Vec<LeadItem>,
    pub items_more: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Phase {
    pub phase: &'static str,
    pub minutes: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct LeadItem {
    pub task: String,
    pub project: String,
    pub title: String,
    pub number: i64,
    pub url: String,
    pub created_at: String,
    pub merged_at: String,
    pub minutes: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct WaitCounts {
    pub waits: i64,
    pub open: i64,
    pub median_minutes: i64,
    pub minutes: i64,
}

/// The times work waited on the owner.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct OwnerWait {
    #[serde(flatten)]
    pub counts: WaitCounts,
    pub before: WaitCounts,
    pub items: Vec<WaitItem>,
    pub items_more: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct WaitItem {
    /// `pull_request` (the reviewer handed it over) or `task` (the lead
    /// asked the owner).
    pub kind: &'static str,
    pub project: String,
    pub number: i64,
    pub url: String,
    pub task: String,
    pub from: String,
    /// Empty while the wait is open.
    pub to: String,
    pub minutes: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct ReviewCounts {
    pub pull_requests: i64,
    pub merged: i64,
    pub changes: i64,
    pub handed_over: i64,
    pub changes_per_pr: f64,
}

/// The reviewer's verdicts.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Review {
    #[serde(flatten)]
    pub counts: ReviewCounts,
    pub before: ReviewCounts,
    pub items: Vec<ReviewItem>,
    pub items_more: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct ReviewItem {
    pub project: String,
    pub number: i64,
    pub url: String,
    pub changes: i64,
    pub handed_over: i64,
    pub merged: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct RedCounts {
    pub windows: i64,
    pub open: i64,
    pub minutes: i64,
}

/// The stretches in which a default branch's pipeline was red.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Red {
    #[serde(flatten)]
    pub counts: RedCounts,
    pub before: RedCounts,
    pub items: Vec<RedItem>,
    pub items_more: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct RedItem {
    pub project: String,
    pub branch: String,
    pub from: String,
    /// Empty while the branch is still red.
    pub to: String,
    pub minutes: i64,
    pub sha: String,
    pub failed: Vec<String>,
    pub green_sha: String,
    pub green_by: String,
    /// Empty when no fix job was planned.
    pub fix_job: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct ReworkCounts {
    pub steps: i64,
    pub again: i64,
    /// `again` of `steps`, a whole percent.
    pub share: i64,
}

/// Of the steps of the tasks merged in the window, those done again.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Rework {
    #[serde(flatten)]
    pub counts: ReworkCounts,
    pub before: ReworkCounts,
    pub items: Vec<ReworkItem>,
    pub items_more: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct ReworkItem {
    pub task: String,
    pub project: String,
    pub job: String,
    /// `review_changes`, `after_pull_request` or `after_failed_step`.
    pub why: &'static str,
}

/// A time of the store (RFC 3339) as seconds since the epoch.
pub fn seconds_of(at: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(at)
        .ok()
        .map(|t| t.timestamp())
}

/// Seconds as whole minutes, to the nearest.
fn minutes_of(seconds: i64) -> i64 {
    (seconds + 30).div_euclid(60)
}

/// Seconds since the epoch as the store writes a time.
fn stamp(seconds: i64) -> String {
    chrono::DateTime::from_timestamp(seconds, 0)
        .map(|t| t.format("%Y-%m-%dT%H:%M:%SZ").to_string())
        .unwrap_or_default()
}

/// One event with its time read and its detail parsed.
struct Ev<'a> {
    at: i64,
    seq: i64,
    action: &'a str,
    actor: &'a str,
    subject: &'a str,
    detail: Value,
}

impl Ev<'_> {
    /// A detail field as text: strings as they are, numbers rendered,
    /// anything else empty.
    fn text(&self, key: &str) -> String {
        match self.detail.get(key) {
            Some(Value::String(s)) => s.clone(),
            Some(Value::Number(n)) => n.to_string(),
            _ => String::new(),
        }
    }

    /// The pull request's number, 0 when the event names none.
    fn number(&self) -> i64 {
        match self.detail.get("number") {
            Some(Value::Number(n)) => n.as_i64().unwrap_or(0),
            Some(Value::String(s)) => s.parse().unwrap_or(0),
            _ => 0,
        }
    }

    /// The pull request the event is about.
    fn pull(&self) -> Option<Pull> {
        let number = self.number();
        (number > 0).then(|| (self.text("project"), number))
    }

    fn within(&self, since: i64, until: i64) -> bool {
        since <= self.at && self.at < until
    }
}

/// A pull request: its project and number.
type Pull = (String, i64);

/// The events of one project (every project when `project` is empty) in
/// the order they happened. An event whose time cannot be read is left out.
fn events_of<'a>(rows: &'a Rows, project: &str) -> Vec<Ev<'a>> {
    let mut out: Vec<Ev<'a>> = rows
        .events
        .iter()
        .filter_map(|e| {
            let ev = Ev {
                at: seconds_of(&e.at)?,
                seq: e.seq,
                action: &e.action,
                actor: &e.actor,
                subject: &e.subject,
                detail: serde_json::from_str(&e.detail).unwrap_or_default(),
            };
            (project.is_empty() || ev.text("project") == project).then_some(ev)
        })
        .collect();
    out.sort_by_key(|e| (e.at, e.seq));
    out
}

/// A step of a task: a job queued for it that was not cancelled.
struct Step<'a> {
    id: &'a str,
    created: i64,
    /// `None` while the step is open.
    finished: Option<i64>,
    failed: bool,
    /// Start and end of each of its runs.
    runs: Vec<(i64, i64)>,
}

/// The task a job's `source` names: `task:<id>` or `task:<id>:<label>`.
fn task_of(source: &str) -> Option<&str> {
    let rest = source.strip_prefix("task:")?;
    let id = rest.split(':').next().unwrap_or(rest);
    (!id.is_empty()).then_some(id)
}

/// The rows, keyed the way the rules ask for them.
struct Index<'a> {
    tasks: HashMap<&'a str, &'a TaskRow>,
    /// Every job that counts as a step - not cancelled, not a lead's own
    /// job - with the time it was queued.
    jobs: HashMap<&'a str, i64>,
    /// A task's steps, oldest first.
    steps: HashMap<&'a str, Vec<Step<'a>>>,
    /// When a task's pull request opened: its first `land.pr`.
    first_pr: HashMap<String, i64>,
    /// The pull requests of a task.
    pulls: HashMap<String, BTreeSet<Pull>>,
    /// The fix jobs the change requests on a pull request named.
    fixes: HashMap<Pull, Vec<String>>,
}

impl<'a> Index<'a> {
    fn new(rows: &'a Rows, events: &[Ev<'a>]) -> Self {
        let mut runs: HashMap<&str, Vec<(i64, i64)>> = HashMap::new();
        for r in &rows.runs {
            let Some(start) = seconds_of(&r.started_at) else {
                continue;
            };
            let end = seconds_of(&r.finished_at).unwrap_or(start + r.seconds.round() as i64);
            runs.entry(r.job_id.as_str())
                .or_default()
                .push((start, end));
        }
        let mut jobs = HashMap::new();
        let mut steps: HashMap<&str, Vec<Step>> = HashMap::new();
        for j in &rows.jobs {
            if j.kind == "lead" || j.status == "cancelled" || jobs.contains_key(j.id.as_str()) {
                continue;
            }
            let Some(created) = seconds_of(&j.created_at) else {
                continue;
            };
            jobs.insert(j.id.as_str(), created);
            let Some(task) = task_of(&j.source) else {
                continue;
            };
            steps.entry(task).or_default().push(Step {
                id: &j.id,
                created,
                finished: seconds_of(&j.finished_at),
                failed: j.status == "failed",
                runs: runs.get(j.id.as_str()).cloned().unwrap_or_default(),
            });
        }
        for list in steps.values_mut() {
            list.sort_by(|a, b| a.created.cmp(&b.created).then(a.id.cmp(b.id)));
        }
        let mut first_pr = HashMap::new();
        let mut pulls: HashMap<String, BTreeSet<Pull>> = HashMap::new();
        let mut fixes: HashMap<Pull, Vec<String>> = HashMap::new();
        for e in events {
            match e.action {
                "land.pr" | "land.merged" => {
                    let task = e.text("task");
                    if task.is_empty() {
                        continue;
                    }
                    if e.action == "land.pr" {
                        first_pr.entry(task.clone()).or_insert(e.at);
                    }
                    if let Some(pull) = e.pull() {
                        pulls.entry(task).or_default().insert(pull);
                    }
                }
                "review.changes" => {
                    let job = e.text("follow_up");
                    if let (Some(pull), false) = (e.pull(), job.is_empty()) {
                        fixes.entry(pull).or_default().push(job);
                    }
                }
                _ => {}
            }
        }
        Index {
            tasks: rows.tasks.iter().map(|t| (t.id.as_str(), t)).collect(),
            jobs,
            steps,
            first_pr,
            pulls,
            fixes,
        }
    }

    fn steps_of(&self, task: &str) -> &[Step<'a>] {
        self.steps.get(task).map(Vec::as_slice).unwrap_or(&[])
    }
}

/// A task whose pull request merged in a window.
struct Counted {
    item: LeadItem,
    created: i64,
    merged: i64,
}

/// The tasks whose pull request merged in `since <= at < until`, slowest
/// first: the first `land.merged` of each task in the window. A task the
/// store does not know, or one merged no later than it was created, is not
/// counted.
fn counted(ix: &Index, events: &[Ev], since: i64, until: i64) -> Vec<Counted> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for e in events {
        if e.action != "land.merged" || !e.within(since, until) {
            continue;
        }
        let task = e.text("task");
        if task.is_empty() || !seen.insert(task.clone()) {
            continue;
        }
        let Some(row) = ix.tasks.get(task.as_str()) else {
            continue;
        };
        let Some(created) = seconds_of(&row.created_at) else {
            continue;
        };
        let merged = seconds_of(&e.text("merged_at")).unwrap_or(e.at);
        if merged <= created {
            continue;
        }
        let project = e.text("project");
        out.push(Counted {
            item: LeadItem {
                task,
                project: if project.is_empty() {
                    row.project.clone()
                } else {
                    project
                },
                title: row.title.clone(),
                number: e.number(),
                url: e.text("url"),
                created_at: stamp(created),
                merged_at: stamp(merged),
                minutes: minutes_of(merged - created),
            },
            created,
            merged,
        });
    }
    out.sort_by(|a, b| {
        (b.item.minutes.cmp(&a.item.minutes)).then_with(|| a.item.task.cmp(&b.item.task))
    });
    out
}

/// The median of a sorted list: of an even count, the mean of the two
/// middle values, rounded.
fn median(sorted: &[i64]) -> i64 {
    let n = sorted.len();
    match n {
        0 => 0,
        _ if n % 2 == 1 => sorted[n / 2],
        _ => (sorted[n / 2 - 1] + sorted[n / 2] + 1).div_euclid(2),
    }
}

/// The 90th percentile of a sorted list: the value at `ceil(0.9 n) - 1`.
pub(crate) fn p90(sorted: &[i64]) -> i64 {
    match sorted.len() {
        0 => 0,
        n => sorted[(9 * n).div_ceil(10) - 1],
    }
}

/// At most [`MEASURES_ITEMS`] of the rows, and how many were left out.
fn capped<T>(mut items: Vec<T>) -> (Vec<T>, i64) {
    let more = items.len().saturating_sub(MEASURES_ITEMS);
    items.truncate(MEASURES_ITEMS);
    (items, more as i64)
}

fn lead_counts(tasks: &[Counted]) -> LeadCounts {
    let mut minutes: Vec<i64> = tasks.iter().map(|c| c.item.minutes).collect();
    minutes.sort_unstable();
    LeadCounts {
        tasks: minutes.len() as i64,
        median_minutes: median(&minutes),
        p90_minutes: p90(&minutes),
    }
}

/// Where one task's time from its creation to its merge went, in seconds
/// per phase. The time is cut at every moment something changed - a step
/// queued or finished, a run begun or ended, the pull request opened - and
/// each piece goes to one phase, judged at its middle: an agent was running
/// a step (work); else the pull request was open (review); else no step
/// was queued yet (plan); else a step was open (queue); else every step
/// had finished and the pull request was not open yet (deliver).
fn phase_seconds(ix: &Index, task: &Counted) -> [i64; 5] {
    let steps = ix.steps_of(&task.item.task);
    let opened = ix.first_pr.get(&task.item.task).copied();
    let (from, to) = (task.created, task.merged);
    let mut cuts = vec![from, to];
    cuts.extend(opened);
    for s in steps {
        cuts.push(s.created);
        cuts.extend(s.finished);
        cuts.extend(s.runs.iter().flat_map(|(a, b)| [*a, *b]));
    }
    cuts.retain(|t| from <= *t && *t <= to);
    cuts.sort_unstable();
    cuts.dedup();
    let first_step = steps.iter().map(|s| s.created).min();
    let mut out = [0; 5];
    for piece in cuts.windows(2) {
        // Twice the piece's middle, so every comparison stays in whole
        // seconds.
        let m = piece[0] + piece[1];
        let running = |s: &Step| s.runs.iter().any(|(a, b)| 2 * a <= m && m < 2 * b);
        let open = |s: &Step| 2 * s.created <= m && s.finished.is_none_or(|f| 2 * f > m);
        let phase = if steps.iter().any(running) {
            WORK
        } else if opened.is_some_and(|at| m >= 2 * at) {
            REVIEW
        } else if first_step.is_none_or(|at| m < 2 * at) {
            PLAN
        } else if steps.iter().any(open) {
            QUEUE
        } else {
            DELIVER
        };
        out[phase] += piece[1] - piece[0];
    }
    out
}

fn lead_time(ix: &Index, now: Vec<Counted>, was: &[Counted]) -> LeadTime {
    let mut seconds = [0i64; 5];
    for task in &now {
        for (sum, part) in seconds.iter_mut().zip(phase_seconds(ix, task)) {
            *sum += part;
        }
    }
    let counts = lead_counts(&now);
    let (items, items_more) = capped(now.into_iter().map(|c| c.item).collect());
    LeadTime {
        counts,
        before: lead_counts(was),
        phases: PHASES
            .iter()
            .zip(seconds)
            .map(|(phase, s)| Phase {
                phase,
                minutes: minutes_of(s),
            })
            .collect(),
        items,
        items_more,
    }
}

/// A wait that began at `from` and ended at `to`, or is open at `until`.
fn wait_item(mut item: WaitItem, from: i64, to: Option<i64>, until: i64) -> WaitItem {
    item.from = stamp(from);
    item.to = to.map(stamp).unwrap_or_default();
    item.minutes = minutes_of(to.unwrap_or(until) - from);
    item
}

/// The waits on the owner that ended in `since <= at < until`, longest
/// first, and with `open` those still open at `until`. A pull request
/// waits from the reviewer's hand-over (`review.owner`) to the next thing
/// that happens to it; a task from the lead's question (its status turns
/// `review`) to the status that follows, or to its cancellation, which
/// writes no status of its own. A wait is found when it began no more than
/// 90 days before `since`.
fn owner_waits(events: &[Ev], since: i64, until: i64, open: bool) -> Vec<WaitItem> {
    let mut pulls: HashMap<Pull, (i64, WaitItem)> = HashMap::new();
    let mut tasks: HashMap<&str, (i64, WaitItem)> = HashMap::new();
    let mut out = Vec::new();
    for e in events {
        if !e.within(since - LOOK_BACK, until) {
            continue;
        }
        match e.action {
            "review.owner" => {
                let Some(pull) = e.pull() else { continue };
                let item = WaitItem {
                    kind: "pull_request",
                    project: pull.0.clone(),
                    number: pull.1,
                    url: e.text("url"),
                    ..WaitItem::default()
                };
                pulls.entry(pull).or_insert((e.at, item));
            }
            "review.ask" | "review.merged" | "review.changes" | "review.queued"
            | "review.again" | "land.pr" | "land.merged" | "land.pr-closed" => {
                if let Some(pull) = e.pull()
                    && let Some((from, item)) = pulls.remove(&pull)
                    && e.at >= since
                {
                    out.push(wait_item(item, from, Some(e.at), until));
                }
            }
            "task.cancelled" => {
                if let Some((from, item)) = tasks.remove(e.subject)
                    && e.at >= since
                {
                    out.push(wait_item(item, from, Some(e.at), until));
                }
            }
            "task.status" if !e.subject.is_empty() => {
                if e.text("from") == "review"
                    && let Some((from, item)) = tasks.remove(e.subject)
                    && e.at >= since
                {
                    out.push(wait_item(item, from, Some(e.at), until));
                }
                if e.text("to") == "review" {
                    let item = WaitItem {
                        kind: "task",
                        project: e.text("project"),
                        task: e.subject.to_string(),
                        ..WaitItem::default()
                    };
                    tasks.entry(e.subject).or_insert((e.at, item));
                }
            }
            _ => {}
        }
    }
    if open {
        let left = pulls.into_values().chain(tasks.into_values());
        out.extend(left.map(|(from, item)| wait_item(item, from, None, until)));
    }
    out.sort_by(|a, b| {
        (b.minutes.cmp(&a.minutes))
            .then_with(|| a.from.cmp(&b.from))
            .then_with(|| (&a.project, a.number, &a.task).cmp(&(&b.project, b.number, &b.task)))
    });
    out
}

fn wait_counts(waits: &[WaitItem]) -> WaitCounts {
    let mut minutes: Vec<i64> = waits.iter().map(|w| w.minutes).collect();
    minutes.sort_unstable();
    WaitCounts {
        waits: waits.len() as i64,
        open: waits.iter().filter(|w| w.to.is_empty()).count() as i64,
        median_minutes: median(&minutes),
        minutes: minutes.iter().sum(),
    }
}

fn owner_wait(events: &[Ev], since: i64, until: i64) -> OwnerWait {
    let now = owner_waits(events, since, until, true);
    let was = owner_waits(events, 2 * since - until, since, false);
    let counts = wait_counts(&now);
    let (items, items_more) = capped(now);
    OwnerWait {
        counts,
        before: wait_counts(&was),
        items,
        items_more,
    }
}

/// The reviewer's verdicts in `since <= at < until`: the counts, and the
/// pull requests that got a change request or were handed to the owner,
/// most change requests first. A merge counts as the reviewer's when the
/// owner did not make it (`by` is not `owner`, the actor is not `human`:
/// the rule of the daily KPIs). A listed pull request is `merged` when it
/// merged in the window, whoever merged it.
fn reviews(events: &[Ev], since: i64, until: i64) -> (ReviewCounts, Vec<ReviewItem>) {
    let mut pulls: BTreeMap<Pull, ReviewItem> = BTreeMap::new();
    let mut landed = HashSet::new();
    let mut merged = 0;
    for e in events {
        if !e.within(since, until) {
            continue;
        }
        let Some(pull) = e.pull() else { continue };
        match e.action {
            "review.merged" | "review.changes" | "review.owner" => {}
            "land.merged" => {
                landed.insert(pull);
                continue;
            }
            _ => continue,
        }
        let item = pulls.entry(pull).or_insert_with_key(|pull| ReviewItem {
            project: pull.0.clone(),
            number: pull.1,
            ..ReviewItem::default()
        });
        if item.url.is_empty() {
            item.url = e.text("url");
        }
        match e.action {
            "review.merged" => {
                item.merged = true;
                if e.text("by") != "owner" && e.actor != "human" {
                    merged += 1;
                }
            }
            "review.changes" => item.changes += 1,
            _ => item.handed_over += 1,
        }
    }
    let changes: i64 = pulls.values().map(|p| p.changes).sum();
    let counts = ReviewCounts {
        pull_requests: pulls.len() as i64,
        merged,
        changes,
        handed_over: pulls.values().filter(|p| p.handed_over > 0).count() as i64,
        changes_per_pr: match pulls.len() {
            0 => 0.0,
            n => (changes as f64 * 100.0 / n as f64).round() / 100.0,
        },
    };
    let mut items: Vec<ReviewItem> = pulls
        .into_iter()
        .filter(|(_, item)| item.changes > 0 || item.handed_over > 0)
        .map(|(pull, mut item)| {
            item.merged |= landed.contains(&pull);
            item
        })
        .collect();
    items.sort_by_key(|item| std::cmp::Reverse((item.changes, item.handed_over)));
    (counts, items)
}

fn review(events: &[Ev], since: i64, until: i64) -> Review {
    let (counts, items) = reviews(events, since, until);
    let (items, items_more) = capped(items);
    Review {
        counts,
        before: reviews(events, 2 * since - until, since).0,
        items,
        items_more,
    }
}

/// A detail field as a list of words; anything else is none.
fn words(detail: &Value, key: &str) -> Vec<String> {
    let list = detail.get(key).and_then(Value::as_array);
    list.map(|l| {
        l.iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect()
    })
    .unwrap_or_default()
}

/// The stretches in which a default branch's pipeline was red and that
/// ended in `since <= at < until`, longest first, and with `open` those
/// still red at `until`. A stretch opens at a `pipeline.failed` of a branch
/// that was not red and closes at its next `pipeline.passed`; a verdict
/// that names a pull request is not about the default branch. A stretch is
/// found when it began no more than 90 days before `since`.
fn red_stretches(events: &[Ev], since: i64, until: i64, open: bool) -> Vec<RedItem> {
    let mut red: HashMap<(String, String), (i64, RedItem)> = HashMap::new();
    let mut out = Vec::new();
    for e in events {
        let failed = match e.action {
            "pipeline.failed" => true,
            "pipeline.passed" => false,
            _ => continue,
        };
        if !e.within(since - LOOK_BACK, until) || e.number() != 0 {
            continue;
        }
        let key = (e.text("project"), e.text("branch"));
        if failed {
            let item = RedItem {
                project: key.0.clone(),
                branch: key.1.clone(),
                from: stamp(e.at),
                sha: e.text("sha"),
                failed: words(&e.detail, "failed"),
                fix_job: e.text("job"),
                ..RedItem::default()
            };
            red.entry(key).or_insert((e.at, item));
        } else if let Some((from, mut item)) = red.remove(&key)
            && e.at >= since
        {
            item.to = stamp(e.at);
            item.minutes = minutes_of(e.at - from);
            item.green_sha = e.text("sha");
            item.green_by = e.text("by");
            out.push(item);
        }
    }
    if open {
        out.extend(red.into_values().map(|(from, mut item)| {
            item.minutes = minutes_of(until - from);
            item
        }));
    }
    out.sort_by(|a, b| {
        (b.minutes.cmp(&a.minutes))
            .then_with(|| (&a.from, &a.project, &a.branch).cmp(&(&b.from, &b.project, &b.branch)))
    });
    out
}

fn red_counts(stretches: &[RedItem]) -> RedCounts {
    RedCounts {
        windows: stretches.len() as i64,
        open: stretches.iter().filter(|r| r.to.is_empty()).count() as i64,
        minutes: stretches.iter().map(|r| r.minutes).sum(),
    }
}

fn red(events: &[Ev], since: i64, until: i64) -> Red {
    let now = red_stretches(events, since, until, true);
    let was = red_stretches(events, 2 * since - until, since, false);
    let counts = red_counts(&now);
    let (items, items_more) = capped(now);
    Red {
        counts,
        before: red_counts(&was),
        items,
        items_more,
    }
}

/// The steps of the counted tasks and those of them done again, task by
/// task in the order given, each task's steps oldest first. A task's steps
/// are its own jobs plus the fix jobs the reviewer's change requests on
/// its pull requests named. A step was done again because it is such a fix
/// job (`review_changes`), or was queued after the task's pull request
/// opened (`after_pull_request`), or after another step of the task had
/// failed (`after_failed_step`): the first that holds.
fn reworked(ix: &Index, tasks: &[Counted]) -> (ReworkCounts, Vec<ReworkItem>) {
    let (mut steps, mut items) = (0, Vec::new());
    for task in tasks {
        let id = task.item.task.as_str();
        let own = ix.steps_of(id);
        let opened = ix.first_pr.get(id).copied();
        let fixes: HashSet<&str> = (ix.pulls.get(id).into_iter().flatten())
            .flat_map(|pull| ix.fixes.get(pull).into_iter().flatten())
            .map(String::as_str)
            .filter(|job| ix.jobs.contains_key(job))
            .collect();
        let mut all: BTreeSet<(i64, &str)> = own.iter().map(|s| (s.created, s.id)).collect();
        all.extend(fixes.iter().map(|job| (ix.jobs[job], *job)));
        steps += all.len() as i64;
        for (created, job) in all {
            let after_failed =
                |s: &Step| s.id != job && s.failed && s.finished.is_some_and(|at| created > at);
            let why = if fixes.contains(job) {
                "review_changes"
            } else if opened.is_some_and(|at| created > at) {
                "after_pull_request"
            } else if own.iter().any(after_failed) {
                "after_failed_step"
            } else {
                continue;
            };
            items.push(ReworkItem {
                task: id.to_string(),
                project: task.item.project.clone(),
                job: job.to_string(),
                why,
            });
        }
    }
    let again = items.len() as i64;
    let counts = ReworkCounts {
        steps,
        again,
        share: match steps {
            0 => 0,
            n => (200 * again + n) / (2 * n),
        },
    };
    (counts, items)
}

fn rework(ix: &Index, now: &[Counted], was: &[Counted]) -> Rework {
    let (counts, items) = reworked(ix, now);
    let (items, items_more) = capped(items);
    Rework {
        counts,
        before: reworked(ix, was).0,
        items,
        items_more,
    }
}

/// The measures of the window `since <= t < until` (seconds since the
/// epoch) for one project, or for every project when `project` is empty.
/// `before` in each block is the same measure over the window of the same
/// length that ends at `since`. `rows` must reach back that far, plus the
/// 90 days a wait or a red stretch may have begun earlier.
pub fn derive(rows: &Rows, since: i64, until: i64, project: &str) -> Measures {
    let span = until - since;
    let events = events_of(rows, project);
    let ix = Index::new(rows, &events);
    let now = counted(&ix, &events, since, until);
    let was = counted(&ix, &events, since - span, since);
    Measures {
        project: project.to_string(),
        days: span / DAY,
        since: stamp(since),
        until: stamp(until),
        owner_wait: owner_wait(&events, since, until),
        review: review(&events, since, until),
        red: red(&events, since, until),
        rework: rework(&ix, &now, &was),
        lead_time: lead_time(&ix, now, &was),
    }
}

/// The measures of the `days` days ending at `now` (1..=90, clamped), for
/// one project or (empty `project`) every project.
pub fn measures(s: &hive_store::Store, now: &str, days: i64, project: &str) -> Result<Measures> {
    let days = days.clamp(1, MEASURES_MAX_DAYS);
    let until = seconds_of(now).ok_or_else(|| anyhow!("{now:?} is not a time"))?;
    let since = until - days * DAY;
    let rows = load(s, since, until)?;
    Ok(derive(&rows, since, until, project))
}

const JOB_COLUMNS: &str =
    "j.id, j.project, j.kind, j.source, j.status, j.created_at, j.finished_at";

/// The rows [`derive`] needs for the window and the one before it: the
/// events back to 90 days before the earlier window (every `land.pr` and
/// `review.changes`, so the opening of an old task's pull request and the
/// fix jobs asked for on it are found), the tasks merged in either window
/// with their steps and runs, and the fix jobs change requests named.
fn load(s: &hive_store::Store, since: i64, until: i64) -> Result<Rows> {
    let conn = s.conn()?;
    let before = stamp(2 * since - until);
    let floor = stamp(2 * since - until - LOOK_BACK);
    let actions = ACTIONS.map(|a| format!("'{a}'")).join(", ");
    let events = conn
        .prepare(&format!(
            "SELECT seq, at, COALESCE(actor, ''), action, COALESCE(subject, ''), \
             COALESCE(detail, '') FROM events WHERE action IN ({actions}) \
             AND at < ?2 AND (at >= ?1 OR action IN ('land.pr', 'review.changes'))"
        ))?
        .query_map(params![floor, stamp(until)], |r| {
            Ok(EventRow {
                seq: r.get(0)?,
                at: r.get(1)?,
                actor: r.get(2)?,
                action: r.get(3)?,
                subject: r.get(4)?,
                detail: r.get(5)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;

    let mut merged = BTreeSet::new();
    let mut fixes = BTreeSet::new();
    for e in &events {
        let named = match e.action.as_str() {
            "land.merged" if e.at >= before => (&mut merged, "task"),
            "review.changes" => (&mut fixes, "follow_up"),
            _ => continue,
        };
        let id = crate::detail_field(&e.detail, named.1);
        if !id.is_empty() {
            named.0.insert(id);
        }
    }
    let merged = serde_json::to_string(&merged)?;
    let fixes = serde_json::to_string(&fixes)?;

    let tasks = conn
        .prepare(
            "SELECT id, project, title, created_at FROM tasks \
             WHERE id IN (SELECT value FROM json_each(?1))",
        )?
        .query_map(params![merged], |r| {
            Ok(TaskRow {
                id: r.get(0)?,
                project: r.get(1)?,
                title: r.get(2)?,
                created_at: r.get(3)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;

    // A task's steps are `task:<id>` and `task:<id>:<label>`; both reads
    // walk the index on `source`.
    let jobs = conn
        .prepare(&format!(
            "SELECT {JOB_COLUMNS} FROM json_each(?1) t JOIN jobs j \
             ON j.source = 'task:' || t.value \
             UNION SELECT {JOB_COLUMNS} FROM json_each(?1) t JOIN jobs j \
             ON j.source >= 'task:' || t.value || ':' AND j.source < 'task:' || t.value || ';' \
             UNION SELECT {JOB_COLUMNS} FROM jobs j \
             WHERE j.id IN (SELECT value FROM json_each(?2))"
        ))?
        .query_map(params![merged, fixes], |r| {
            Ok(JobRow {
                id: r.get(0)?,
                project: r.get(1)?,
                kind: r.get(2)?,
                source: r.get(3)?,
                status: r.get(4)?,
                created_at: r.get(5)?,
                finished_at: r.get(6)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;

    let ids = serde_json::to_string(&jobs.iter().map(|j| j.id.as_str()).collect::<Vec<_>>())?;
    let runs = conn
        .prepare(
            "SELECT job_id, started_at, COALESCE(finished_at, ''), COALESCE(seconds, 0.0) \
             FROM runs WHERE job_id IN (SELECT value FROM json_each(?1))",
        )?
        .query_map(params![ids], |r| {
            Ok(RunRow {
                job_id: r.get(0)?,
                started_at: r.get(1)?,
                finished_at: r.get(2)?,
                seconds: r.get(3)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;

    Ok(Rows {
        tasks,
        jobs,
        runs,
        events,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const SINCE: &str = "2026-12-01T00:00:00Z";
    const UNTIL: &str = "2026-12-15T00:00:00Z";

    fn t(at: &str) -> i64 {
        seconds_of(at).expect(at)
    }

    /// Rows written by hand.
    #[derive(Default)]
    struct Written {
        rows: Rows,
    }

    impl Written {
        fn task(&mut self, id: &str, project: &str, created_at: &str) {
            self.rows.tasks.push(TaskRow {
                id: id.into(),
                project: project.into(),
                title: format!("Title of {id}"),
                created_at: created_at.into(),
            });
        }

        fn job(&mut self, id: &str, source: &str, status: &str, created_at: &str, finished: &str) {
            self.rows.jobs.push(JobRow {
                id: id.into(),
                project: "demo".into(),
                kind: "task".into(),
                source: source.into(),
                status: status.into(),
                created_at: created_at.into(),
                finished_at: finished.into(),
            });
        }

        fn run(&mut self, job: &str, started_at: &str, finished_at: &str) {
            self.rows.runs.push(RunRow {
                job_id: job.into(),
                started_at: started_at.into(),
                finished_at: finished_at.into(),
                seconds: 0.0,
            });
        }

        fn event(&mut self, at: &str, action: &str, detail: Value) {
            self.event_by(at, action, "daemon", "", detail);
        }

        fn event_by(&mut self, at: &str, action: &str, actor: &str, subject: &str, detail: Value) {
            self.rows.events.push(EventRow {
                seq: self.rows.events.len() as i64 + 1,
                at: at.into(),
                actor: actor.into(),
                action: action.into(),
                subject: subject.into(),
                detail: detail.to_string(),
            });
        }

        /// A task created at `created_at` whose pull request merged at
        /// `merged_at`. The pull request carries the task's own number
        /// (`TASK-12` is pull request 12).
        fn merged(&mut self, task: &str, project: &str, created_at: &str, merged_at: &str) {
            let number: i64 = task.trim_start_matches("TASK-").parse().expect(task);
            self.task(task, project, created_at);
            self.event(
                merged_at,
                "land.merged",
                json!({"project": project, "kind": "task", "task": task, "number": number,
                       "url": format!("https://forge/{project}/pull/{number}")}),
            );
        }

        fn derive(&self, project: &str) -> Measures {
            derive(&self.rows, t(SINCE), t(UNTIL), project)
        }
    }

    fn phases(m: &Measures) -> Vec<(&'static str, i64)> {
        (m.lead_time.phases.iter())
            .map(|p| (p.phase, p.minutes))
            .collect()
    }

    #[test]
    fn median_and_p90_follow_their_rules() {
        assert_eq!((median(&[]), p90(&[])), (0, 0));
        assert_eq!((median(&[7]), p90(&[7])), (7, 7));
        // An even count: the mean of the two middle values, rounded.
        assert_eq!(median(&[1, 2]), 2);
        assert_eq!(median(&[10, 20, 30, 40]), 25);
        assert_eq!(median(&[10, 20, 30]), 20);
        // The value at ceil(0.9 n) - 1.
        let ten: Vec<i64> = (1..=10).collect();
        assert_eq!(p90(&ten), 9);
        let eleven: Vec<i64> = (1..=11).collect();
        assert_eq!(p90(&eleven), 10);
        assert_eq!(p90(&[60, 60, 600, 4320]), 4320);
    }

    #[test]
    fn lead_time_counts_the_tasks_merged_in_the_window() {
        let mut w = Written::default();
        // Ten hours and 59 seconds, 601 minutes to the nearest; the merge
        // time is the event's `merged_at`, not its `at`.
        w.task("TASK-1", "demo", "2026-12-02T00:00:00Z");
        w.event(
            "2026-12-02T10:07:30Z",
            "land.merged",
            json!({"project": "demo", "kind": "task", "task": "TASK-1", "number": 41,
                   "url": "https://forge/demo/pull/41", "merged_at": "2026-12-02T10:00:59Z"}),
        );
        // Created before the window, merged in it: three days.
        w.merged(
            "TASK-2",
            "demo",
            "2026-11-30T00:00:00Z",
            "2026-12-03T00:00:00Z",
        );
        // Only the first merge of a task counts.
        w.merged(
            "TASK-3",
            "other",
            "2026-12-04T00:00:00Z",
            "2026-12-04T01:00:00Z",
        );
        w.event(
            "2026-12-05T01:00:00Z",
            "land.merged",
            json!({"project": "other", "kind": "task", "task": "TASK-3", "number": 8}),
        );
        // The window starts at `since` and ends before `until`.
        w.merged("TASK-7", "demo", "2026-11-30T23:00:00Z", SINCE);
        w.merged("TASK-8", "demo", "2026-12-14T00:00:00Z", UNTIL);
        // The window before.
        w.merged(
            "TASK-4",
            "demo",
            "2026-11-20T00:00:00Z",
            "2026-11-20T02:00:00Z",
        );
        w.merged(
            "TASK-5",
            "demo",
            "2026-11-21T00:00:00Z",
            "2026-11-21T04:00:00Z",
        );
        w.merged(
            "TASK-0",
            "demo",
            "2026-11-10T00:00:00Z",
            "2026-11-16T23:59:59Z",
        );
        // Not counted: a job's pull request, a task the store does not
        // know, a merge that is not after the creation.
        w.event(
            "2026-12-06T00:00:00Z",
            "land.merged",
            json!({"project": "demo", "kind": "job", "number": 50}),
        );
        w.event(
            "2026-12-06T00:00:00Z",
            "land.merged",
            json!({"project": "demo", "kind": "task", "task": "TASK-9", "number": 51}),
        );
        w.merged(
            "TASK-6",
            "demo",
            "2026-12-08T00:00:00Z",
            "2026-12-08T00:00:00Z",
        );

        let m = w.derive("");
        assert_eq!((m.project.as_str(), m.days), ("", 14));
        assert_eq!((m.since.as_str(), m.until.as_str()), (SINCE, UNTIL));
        let lead = &m.lead_time;
        assert_eq!(
            lead.counts,
            LeadCounts {
                tasks: 4,
                median_minutes: 331,
                p90_minutes: 4320
            }
        );
        assert_eq!(
            lead.before,
            LeadCounts {
                tasks: 2,
                median_minutes: 180,
                p90_minutes: 240
            }
        );
        // Slowest first; equal times by task.
        let listed: Vec<(&str, i64)> = (lead.items.iter())
            .map(|i| (i.task.as_str(), i.minutes))
            .collect();
        assert_eq!(
            listed,
            vec![
                ("TASK-2", 4320),
                ("TASK-1", 601),
                ("TASK-3", 60),
                ("TASK-7", 60)
            ]
        );
        assert_eq!(lead.items_more, 0);
        assert_eq!(
            lead.items[1],
            LeadItem {
                task: "TASK-1".into(),
                project: "demo".into(),
                title: "Title of TASK-1".into(),
                number: 41,
                url: "https://forge/demo/pull/41".into(),
                created_at: "2026-12-02T00:00:00Z".into(),
                merged_at: "2026-12-02T10:00:59Z".into(),
                minutes: 601,
            }
        );

        // One project: the filter reads the event's project.
        let demo = w.derive("demo");
        assert_eq!(demo.project, "demo");
        assert_eq!(demo.lead_time.counts.tasks, 3);
        assert!(demo.lead_time.items.iter().all(|i| i.project == "demo"));
        let other = w.derive("other");
        assert_eq!(
            (other.lead_time.counts.tasks, other.lead_time.before.tasks),
            (1, 0)
        );
    }

    #[test]
    fn phases_cut_a_task_into_plan_queue_work_deliver_and_review() {
        let mut w = Written::default();
        w.merged(
            "TASK-1",
            "demo",
            "2026-12-02T00:00:00Z",
            "2026-12-02T02:00:00Z",
        );
        // 00:00 created, 00:10 first step queued (plan 10), 00:30 an agent
        // takes it (queue 20), 01:00 it finishes (work 30), 01:20 the pull
        // request opens (deliver 20), 01:30 a second step is queued and
        // runs 01:40 to 01:50 (work 10), 02:00 merged (review 30).
        w.job(
            "job-a",
            "task:TASK-1",
            "done",
            "2026-12-02T00:10:00Z",
            "2026-12-02T01:00:00Z",
        );
        w.run("job-a", "2026-12-02T00:30:00Z", "2026-12-02T01:00:00Z");
        w.event(
            "2026-12-02T01:20:00Z",
            "land.pr",
            json!({"project": "demo", "kind": "task", "task": "TASK-1", "number": 1, "opened": true}),
        );
        w.job(
            "job-b",
            "task:TASK-1:fix",
            "done",
            "2026-12-02T01:30:00Z",
            "2026-12-02T01:50:00Z",
        );
        w.run("job-b", "2026-12-02T01:40:00Z", "2026-12-02T01:50:00Z");
        // A later push of the pull request does not move its opening.
        w.event(
            "2026-12-02T01:51:00Z",
            "land.pr",
            json!({"project": "demo", "kind": "task", "task": "TASK-1", "number": 1}),
        );
        // Not steps: a cancelled job, a lead's own job, another task's job.
        w.job(
            "job-c",
            "task:TASK-1",
            "cancelled",
            "2026-12-02T00:01:00Z",
            "",
        );
        w.run("job-c", "2026-12-02T00:01:00Z", "2026-12-02T00:09:00Z");
        w.job("job-d", "task:TASK-1", "done", "2026-12-02T00:02:00Z", "");
        w.rows.jobs.last_mut().unwrap().kind = "lead".into();
        w.job("job-e", "task:TASK-10", "done", "2026-12-02T00:03:00Z", "");
        w.run("job-e", "2026-12-02T00:03:00Z", "2026-12-02T00:09:00Z");

        let m = w.derive("");
        assert_eq!(
            phases(&m),
            vec![
                ("plan", 10),
                ("queue", 20),
                ("work", 40),
                ("deliver", 20),
                ("review", 30)
            ]
        );
        assert_eq!(m.lead_time.items[0].minutes, 120);
    }

    #[test]
    fn phases_of_tasks_without_steps_or_pull_request_and_of_open_runs() {
        // No step at all: plan until the pull request opens, review after.
        let mut w = Written::default();
        w.merged(
            "TASK-1",
            "demo",
            "2026-12-02T00:00:00Z",
            "2026-12-02T01:00:00Z",
        );
        w.event(
            "2026-12-02T00:45:00Z",
            "land.pr",
            json!({"project": "demo", "task": "TASK-1", "number": 1}),
        );
        assert_eq!(
            phases(&w.derive("")),
            vec![
                ("plan", 45),
                ("queue", 0),
                ("work", 0),
                ("deliver", 0),
                ("review", 15)
            ]
        );

        // No pull request event: nothing is review. A run without an end
        // lasts its `seconds`; a step still open keeps the task queued; what
        // happened before the creation or after the merge is cut off.
        let mut w = Written::default();
        w.merged(
            "TASK-2",
            "demo",
            "2026-12-02T00:00:00Z",
            "2026-12-02T01:00:00Z",
        );
        w.job(
            "job-a",
            "task:TASK-2",
            "running",
            "2026-12-01T23:00:00Z",
            "",
        );
        w.run("job-a", "2026-12-01T23:30:00Z", "2026-12-02T00:10:00Z");
        w.run("job-a", "2026-12-02T00:20:00Z", "");
        w.rows.runs.last_mut().unwrap().seconds = 599.6;
        w.run("job-a", "2026-12-02T00:50:00Z", "2026-12-02T03:00:00Z");
        assert_eq!(
            phases(&w.derive("")),
            vec![
                ("plan", 0),
                ("queue", 30),
                ("work", 30),
                ("deliver", 0),
                ("review", 0)
            ]
        );

        // The sum over two tasks, and an empty window.
        w.merged(
            "TASK-3",
            "demo",
            "2026-12-03T00:00:00Z",
            "2026-12-03T00:30:00Z",
        );
        assert_eq!(phases(&w.derive(""))[0], ("plan", 30));
        assert_eq!(
            phases(&Written::default().derive("")),
            PHASES.map(|p| (p, 0)).to_vec()
        );
    }

    fn pull(project: &str, number: i64) -> Value {
        json!({"project": project, "number": number,
               "url": format!("https://forge/{project}/pull/{number}")})
    }

    fn status(project: &str, from: &str, to: &str) -> Value {
        json!({"project": project, "from": from, "to": to})
    }

    #[test]
    fn owner_wait_runs_from_a_hand_over_or_a_question_to_what_follows() {
        let mut w = Written::default();
        // Handed over, then the owner clicks Merge 90 minutes later; the
        // merge that follows is not a second wait.
        w.event_by(
            "2026-12-02T10:00:00Z",
            "review.owner",
            "yarrow-1",
            "",
            pull("demo", 5),
        );
        // A second hand-over while one is open does not start another.
        w.event_by(
            "2026-12-02T10:30:00Z",
            "review.owner",
            "yarrow-1",
            "",
            pull("demo", 5),
        );
        // Another pull request's events do not end it.
        w.event("2026-12-02T10:40:00Z", "review.queued", pull("demo", 6));
        w.event("2026-12-02T10:50:00Z", "review.queued", pull("other", 5));
        w.event_by(
            "2026-12-02T11:30:00Z",
            "review.ask",
            "human",
            "",
            pull("demo", 5),
        );
        w.event("2026-12-02T11:35:00Z", "review.merged", pull("demo", 5));
        // Handed over before the window, ended in it by a push: 2 days.
        w.event_by(
            "2026-11-29T00:00:00Z",
            "review.owner",
            "yarrow-1",
            "",
            pull("other", 9),
        );
        w.event("2026-12-01T00:00:00Z", "land.pr", pull("other", 9));
        // Still open at the end of the window: counted up to `until`.
        w.event_by(
            "2026-12-14T23:00:00Z",
            "review.owner",
            "yarrow-1",
            "",
            pull("demo", 8),
        );
        // The lead asked the owner about a task; the answer came 30
        // minutes later. A status that does not leave `review` ends nothing.
        w.event_by(
            "2026-12-03T00:00:00Z",
            "task.status",
            "lead",
            "TASK-1",
            status("demo", "in_progress", "review"),
        );
        w.event_by(
            "2026-12-03T00:10:00Z",
            "task.status",
            "lead",
            "TASK-2",
            status("demo", "open", "planned"),
        );
        w.event_by(
            "2026-12-03T00:30:00Z",
            "task.status",
            "human",
            "TASK-1",
            status("demo", "review", "in_progress"),
        );
        // A task cancelled while it waited stops waiting: 45 minutes. The
        // cancellation of a task that did not wait is nothing.
        w.event_by(
            "2026-12-05T00:00:00Z",
            "task.status",
            "lead",
            "TASK-4",
            status("demo", "open", "review"),
        );
        w.event_by(
            "2026-12-05T00:45:00Z",
            "task.cancelled",
            "human",
            "TASK-4",
            json!({"project": "demo", "reason": ""}),
        );
        w.event_by(
            "2026-12-05T01:00:00Z",
            "task.cancelled",
            "human",
            "TASK-5",
            json!({"project": "demo", "reason": ""}),
        );
        // Asked again and still waiting.
        w.event_by(
            "2026-12-14T22:00:00Z",
            "task.status",
            "lead",
            "TASK-1",
            status("demo", "in_progress", "review"),
        );
        // Ended in the window before: one pull request (60 minutes, each
        // kind of ending counts), one task (20 minutes).
        w.event("2026-11-20T00:00:00Z", "review.owner", pull("demo", 2));
        w.event("2026-11-20T01:00:00Z", "land.pr-closed", pull("demo", 2));
        w.event_by(
            "2026-11-21T00:00:00Z",
            "task.status",
            "lead",
            "TASK-3",
            status("demo", "in_progress", "review"),
        );
        w.event_by(
            "2026-11-21T00:20:00Z",
            "task.status",
            "human",
            "TASK-3",
            status("demo", "review", "done"),
        );
        // Ended before both windows: counted nowhere.
        w.event("2026-11-01T00:00:00Z", "review.owner", pull("demo", 1));
        w.event("2026-11-02T00:00:00Z", "review.changes", pull("demo", 1));

        let m = w.derive("");
        let wait = &m.owner_wait;
        assert_eq!(
            wait.counts,
            WaitCounts {
                waits: 6,
                open: 2,
                median_minutes: 75,
                minutes: 3225
            }
        );
        assert_eq!(
            wait.before,
            WaitCounts {
                waits: 2,
                open: 0,
                median_minutes: 40,
                minutes: 80
            }
        );
        let listed: Vec<_> = (wait.items.iter())
            .map(|i| (i.kind, i.number, i.task.as_str(), i.to.as_str(), i.minutes))
            .collect();
        assert_eq!(
            listed,
            vec![
                ("pull_request", 9, "", "2026-12-01T00:00:00Z", 2880),
                ("task", 0, "TASK-1", "", 120),
                ("pull_request", 5, "", "2026-12-02T11:30:00Z", 90),
                ("pull_request", 8, "", "", 60),
                ("task", 0, "TASK-4", "2026-12-05T00:45:00Z", 45),
                ("task", 0, "TASK-1", "2026-12-03T00:30:00Z", 30),
            ]
        );
        assert_eq!(
            wait.items[2],
            WaitItem {
                kind: "pull_request",
                project: "demo".into(),
                number: 5,
                url: "https://forge/demo/pull/5".into(),
                task: String::new(),
                from: "2026-12-02T10:00:00Z".into(),
                to: "2026-12-02T11:30:00Z".into(),
                minutes: 90,
            }
        );
        assert_eq!(
            (wait.items[1].project.as_str(), wait.items[1].url.as_str()),
            ("demo", "")
        );
        assert_eq!(wait.items_more, 0);

        // One project sees its own waits only.
        let other = w.derive("other");
        assert_eq!(
            other.owner_wait.counts,
            WaitCounts {
                waits: 1,
                open: 0,
                median_minutes: 2880,
                minutes: 2880
            }
        );
        assert_eq!(other.owner_wait.before, WaitCounts::default());
    }

    #[test]
    fn owner_wait_looks_back_ninety_days_for_its_start() {
        let mut w = Written::default();
        // 89 days before the window: found. 91 days before: not.
        w.event("2026-09-03T00:00:00Z", "review.owner", pull("demo", 1));
        w.event("2026-12-02T00:00:00Z", "review.merged", pull("demo", 1));
        w.event("2026-09-01T00:00:00Z", "review.owner", pull("demo", 2));
        w.event("2026-12-03T00:00:00Z", "review.merged", pull("demo", 2));
        let m = w.derive("");
        assert_eq!(
            (m.owner_wait.counts.waits, m.owner_wait.counts.open),
            (1, 0)
        );
        assert_eq!(m.owner_wait.items[0].number, 1);
        assert_eq!(m.owner_wait.items[0].minutes, 90 * 24 * 60);
    }

    #[test]
    fn review_counts_verdicts_per_pull_request() {
        let mut w = Written::default();
        // Two change requests, then merged by the reviewer.
        w.event_by(
            "2026-12-02T01:00:00Z",
            "review.changes",
            "yarrow-1",
            "",
            pull("demo", 1),
        );
        w.event_by(
            "2026-12-02T02:00:00Z",
            "review.changes",
            "yarrow-1",
            "",
            pull("demo", 1),
        );
        let mut merged = pull("demo", 1);
        merged["by"] = json!("yarrow-1");
        w.event_by(
            "2026-12-02T03:00:00Z",
            "review.merged",
            "yarrow-1",
            "",
            merged,
        );
        // Merged by the reviewer, nothing else: counted, not listed.
        w.event_by(
            "2026-12-03T00:00:00Z",
            "review.merged",
            "yarrow-1",
            "",
            pull("demo", 2),
        );
        // An approved merge the daemon made after its checks.
        w.event_by(
            "2026-12-03T01:00:00Z",
            "review.merged",
            "daemon",
            "",
            pull("demo", 3),
        );
        // Handed over twice, then merged on the owner's click: a pull
        // request with a verdict, not one merged without the owner.
        w.event_by(
            "2026-12-04T00:00:00Z",
            "review.owner",
            "yarrow-1",
            "",
            pull("demo", 4),
        );
        w.event_by(
            "2026-12-04T01:00:00Z",
            "review.owner",
            "yarrow-1",
            "",
            pull("demo", 4),
        );
        let mut by_owner = pull("demo", 4);
        by_owner["by"] = json!("owner");
        w.event_by(
            "2026-12-04T02:00:00Z",
            "review.merged",
            "daemon",
            "",
            by_owner,
        );
        // Merged by the owner as the actor.
        w.event_by(
            "2026-12-05T00:00:00Z",
            "review.merged",
            "human",
            "",
            pull("demo", 5),
        );
        // Handed over and merged outside the review: the landing says so.
        w.event_by(
            "2026-12-06T00:00:00Z",
            "review.owner",
            "yarrow-1",
            "",
            pull("other", 1),
        );
        w.event("2026-12-06T01:00:00Z", "land.merged", pull("other", 1));
        // One change request, not merged in the window.
        w.event_by(
            "2026-12-07T00:00:00Z",
            "review.changes",
            "yarrow-1",
            "",
            pull("other", 2),
        );
        w.event("2026-12-15T00:00:00Z", "review.merged", pull("other", 2));
        // The window before.
        w.event_by(
            "2026-11-20T00:00:00Z",
            "review.changes",
            "yarrow-1",
            "",
            pull("demo", 90),
        );
        w.event_by(
            "2026-11-20T01:00:00Z",
            "review.merged",
            "yarrow-1",
            "",
            pull("demo", 90),
        );
        w.event_by(
            "2026-11-21T00:00:00Z",
            "review.owner",
            "yarrow-1",
            "",
            pull("demo", 91),
        );
        w.event_by(
            "2026-11-22T00:00:00Z",
            "review.merged",
            "yarrow-1",
            "",
            pull("demo", 92),
        );

        let m = w.derive("");
        let review = &m.review;
        assert_eq!(
            review.counts,
            ReviewCounts {
                pull_requests: 7,
                merged: 3,
                changes: 3,
                handed_over: 2,
                changes_per_pr: 0.43
            }
        );
        assert_eq!(
            review.before,
            ReviewCounts {
                pull_requests: 3,
                merged: 2,
                changes: 1,
                handed_over: 1,
                changes_per_pr: 0.33
            }
        );
        let listed: Vec<_> = (review.items.iter())
            .map(|i| {
                (
                    i.project.as_str(),
                    i.number,
                    i.changes,
                    i.handed_over,
                    i.merged,
                )
            })
            .collect();
        assert_eq!(
            listed,
            vec![
                ("demo", 1, 2, 0, true),
                ("other", 2, 1, 0, false),
                ("demo", 4, 0, 2, true),
                ("other", 1, 0, 1, true),
            ]
        );
        assert_eq!(review.items[0].url, "https://forge/demo/pull/1");
        assert_eq!(review.items_more, 0);

        let other = w.derive("other");
        assert_eq!(
            other.review.counts,
            ReviewCounts {
                pull_requests: 2,
                merged: 0,
                changes: 1,
                handed_over: 1,
                changes_per_pr: 0.5
            }
        );
        assert_eq!(other.review.before, ReviewCounts::default());
    }

    fn verdict(project: &str, sha: &str) -> Value {
        json!({"project": project, "branch": "main", "sha": sha, "head": true})
    }

    #[test]
    fn red_stretches_run_from_the_first_failure_to_the_next_pass() {
        let mut w = Written::default();
        let mut failed = verdict("demo", "aaa");
        failed["failed"] = json!(["Deploy site", "ci"]);
        failed["job"] = json!("job-fix");
        w.event("2026-12-02T13:24:00Z", "pipeline.failed", failed);
        // A second failure while red opens nothing; a pull request's
        // verdict is not the default branch's; neither is another branch's
        // or another project's pass.
        w.event(
            "2026-12-02T14:00:00Z",
            "pipeline.failed",
            verdict("demo", "bbb"),
        );
        let mut of_pull = verdict("demo", "ccc");
        of_pull["number"] = json!(12);
        w.event("2026-12-02T14:10:00Z", "pipeline.passed", of_pull.clone());
        w.event(
            "2026-12-02T14:15:00Z",
            "pipeline.none",
            verdict("demo", "ccc"),
        );
        let mut release = verdict("demo", "ddd");
        release["branch"] = json!("release");
        w.event("2026-12-02T14:20:00Z", "pipeline.passed", release);
        w.event(
            "2026-12-02T14:30:00Z",
            "pipeline.passed",
            verdict("other", "eee"),
        );
        let mut passed = verdict("demo", "bbb");
        passed["by"] = json!("someone");
        passed["number"] = json!(0);
        w.event("2026-12-02T14:55:00Z", "pipeline.passed", passed);
        // A pass while green ends nothing.
        w.event(
            "2026-12-02T15:55:00Z",
            "pipeline.passed",
            verdict("demo", "fff"),
        );
        // A pull request's failure opens nothing.
        w.event("2026-12-03T00:00:00Z", "pipeline.failed", of_pull);
        // Red before the window, green in it; no fix job was planned.
        w.event(
            "2026-11-30T00:00:00Z",
            "pipeline.failed",
            verdict("other", "ggg"),
        );
        w.event(
            "2026-12-01T00:00:00Z",
            "pipeline.passed",
            verdict("other", "hhh"),
        );
        // Still red at the end of the window.
        w.event(
            "2026-12-14T23:30:00Z",
            "pipeline.failed",
            verdict("other", "iii"),
        );
        // The window before.
        w.event(
            "2026-11-18T00:00:00Z",
            "pipeline.failed",
            verdict("demo", "jjj"),
        );
        w.event(
            "2026-11-18T00:10:00Z",
            "pipeline.passed",
            verdict("demo", "kkk"),
        );

        let m = w.derive("");
        assert_eq!(
            m.red.counts,
            RedCounts {
                windows: 3,
                open: 1,
                minutes: 1561
            }
        );
        assert_eq!(
            m.red.before,
            RedCounts {
                windows: 1,
                open: 0,
                minutes: 10
            }
        );
        assert_eq!(
            m.red.items,
            vec![
                RedItem {
                    project: "other".into(),
                    branch: "main".into(),
                    from: "2026-11-30T00:00:00Z".into(),
                    to: "2026-12-01T00:00:00Z".into(),
                    minutes: 1440,
                    sha: "ggg".into(),
                    failed: vec![],
                    green_sha: "hhh".into(),
                    green_by: String::new(),
                    fix_job: String::new(),
                },
                RedItem {
                    project: "demo".into(),
                    branch: "main".into(),
                    from: "2026-12-02T13:24:00Z".into(),
                    to: "2026-12-02T14:55:00Z".into(),
                    minutes: 91,
                    sha: "aaa".into(),
                    failed: vec!["Deploy site".into(), "ci".into()],
                    green_sha: "bbb".into(),
                    green_by: "someone".into(),
                    fix_job: "job-fix".into(),
                },
                RedItem {
                    project: "other".into(),
                    branch: "main".into(),
                    from: "2026-12-14T23:30:00Z".into(),
                    to: String::new(),
                    minutes: 30,
                    sha: "iii".into(),
                    failed: vec![],
                    green_sha: String::new(),
                    green_by: String::new(),
                    fix_job: String::new(),
                },
            ]
        );
        assert_eq!(m.red.items_more, 0);

        let demo = w.derive("demo");
        assert_eq!(
            demo.red.counts,
            RedCounts {
                windows: 1,
                open: 0,
                minutes: 91
            }
        );
    }

    #[test]
    fn rework_names_the_steps_done_again() {
        let mut w = Written::default();
        w.merged(
            "TASK-1",
            "demo",
            "2026-12-02T00:00:00Z",
            "2026-12-02T10:00:00Z",
        );
        // The first step fails, a second is queued after it (again), a
        // third was queued before the failure (not again).
        w.job(
            "job-a",
            "task:TASK-1",
            "failed",
            "2026-12-02T00:10:00Z",
            "2026-12-02T01:00:00Z",
        );
        w.job(
            "job-b",
            "task:TASK-1:hub",
            "done",
            "2026-12-02T00:20:00Z",
            "2026-12-02T02:00:00Z",
        );
        w.job(
            "job-c",
            "task:TASK-1",
            "done",
            "2026-12-02T01:10:00Z",
            "2026-12-02T03:00:00Z",
        );
        // The pull request opens; a step queued after it is again.
        w.event(
            "2026-12-02T04:00:00Z",
            "land.pr",
            json!({"project": "demo", "task": "TASK-1", "number": 1}),
        );
        w.job(
            "job-d",
            "task:TASK-1",
            "done",
            "2026-12-02T05:00:00Z",
            "2026-12-02T06:00:00Z",
        );
        // The reviewer asks for changes twice: one fix job is the
        // reviewer's own (`pr-fix`), one is a step of the task. Each is
        // counted once and named `review_changes` before anything else.
        let mut asked = pull("demo", 1);
        asked["follow_up"] = json!("job-e");
        w.event("2026-12-02T06:30:00Z", "review.changes", asked.clone());
        w.job(
            "job-e",
            "pr-fix:demo:1",
            "done",
            "2026-12-02T06:30:00Z",
            "2026-12-02T07:00:00Z",
        );
        w.rows.jobs.last_mut().unwrap().kind = "improve".into();
        asked["follow_up"] = json!("job-f");
        w.event("2026-12-02T07:30:00Z", "review.changes", asked.clone());
        w.job(
            "job-f",
            "task:TASK-1",
            "done",
            "2026-12-02T07:30:00Z",
            "2026-12-02T08:00:00Z",
        );
        // Not steps: a cancelled step, a cancelled fix job, a fix job the
        // store does not know, the fix job of another pull request.
        w.job(
            "job-g",
            "task:TASK-1",
            "cancelled",
            "2026-12-02T08:10:00Z",
            "",
        );
        asked["follow_up"] = json!("job-h");
        w.event("2026-12-02T08:20:00Z", "review.changes", asked.clone());
        w.job(
            "job-h",
            "pr-fix:demo:1",
            "cancelled",
            "2026-12-02T08:20:00Z",
            "",
        );
        asked["follow_up"] = json!("job-gone");
        w.event("2026-12-02T08:30:00Z", "review.changes", asked);
        let mut elsewhere = pull("demo", 70);
        elsewhere["follow_up"] = json!("job-i");
        w.event("2026-12-02T08:40:00Z", "review.changes", elsewhere);
        w.job(
            "job-i",
            "pr-fix:demo:70",
            "done",
            "2026-12-02T08:40:00Z",
            "",
        );
        // A task done in one step.
        w.merged(
            "TASK-2",
            "demo",
            "2026-12-03T00:00:00Z",
            "2026-12-03T01:00:00Z",
        );
        w.job(
            "job-j",
            "task:TASK-2",
            "done",
            "2026-12-03T00:10:00Z",
            "2026-12-03T00:50:00Z",
        );
        // The window before: two steps, one after a failed one.
        w.merged(
            "TASK-3",
            "demo",
            "2026-11-20T00:00:00Z",
            "2026-11-20T05:00:00Z",
        );
        w.job(
            "job-k",
            "task:TASK-3",
            "failed",
            "2026-11-20T00:10:00Z",
            "2026-11-20T01:00:00Z",
        );
        w.job(
            "job-l",
            "task:TASK-3",
            "done",
            "2026-11-20T01:00:01Z",
            "2026-11-20T02:00:00Z",
        );

        let m = w.derive("");
        assert_eq!(
            m.rework.counts,
            ReworkCounts {
                steps: 7,
                again: 4,
                share: 57
            }
        );
        assert_eq!(
            m.rework.before,
            ReworkCounts {
                steps: 2,
                again: 1,
                share: 50
            }
        );
        let listed: Vec<_> = (m.rework.items.iter())
            .map(|i| (i.task.as_str(), i.project.as_str(), i.job.as_str(), i.why))
            .collect();
        assert_eq!(
            listed,
            vec![
                ("TASK-1", "demo", "job-c", "after_failed_step"),
                ("TASK-1", "demo", "job-d", "after_pull_request"),
                ("TASK-1", "demo", "job-e", "review_changes"),
                ("TASK-1", "demo", "job-f", "review_changes"),
            ]
        );
        assert_eq!(m.rework.items_more, 0);
        assert_eq!(
            Written::default().derive("").rework.counts,
            ReworkCounts::default()
        );
    }

    #[test]
    fn items_stop_at_a_hundred_and_say_how_many_were_left_out() {
        let mut w = Written::default();
        for n in 1..=103i64 {
            let at = stamp(t("2026-12-02T00:00:00Z") + n * 60);
            w.merged(&format!("TASK-{n:03}"), "demo", "2026-12-01T12:00:00Z", &at);
            w.event("2026-12-01T13:00:00Z", "review.owner", pull("demo", n));
            w.event(&at, "review.merged", pull("demo", n));
        }
        let m = w.derive("");
        assert_eq!(
            (
                m.lead_time.counts.tasks,
                m.lead_time.items.len(),
                m.lead_time.items_more
            ),
            (103, 100, 3)
        );
        // The slowest are the ones kept.
        assert_eq!(m.lead_time.items[0].task, "TASK-103");
        assert_eq!(
            (
                m.owner_wait.counts.waits,
                m.owner_wait.items.len(),
                m.owner_wait.items_more
            ),
            (103, 100, 3)
        );
        let sum: i64 = (1..=103).map(|n| 660 + n).sum();
        assert_eq!(m.owner_wait.counts.minutes, sum);
        assert_eq!(
            (
                m.review.counts.handed_over,
                m.review.items.len(),
                m.review.items_more
            ),
            (103, 100, 3)
        );
    }

    #[test]
    fn an_empty_window_answers_the_whole_shape_with_zeros() {
        let m = derive(&Rows::default(), t(SINCE), t(UNTIL), "demo");
        assert_eq!(
            serde_json::to_value(&m).unwrap(),
            json!({
                "project": "demo", "days": 14, "since": SINCE, "until": UNTIL,
                "lead_time": {
                    "tasks": 0, "median_minutes": 0, "p90_minutes": 0,
                    "before": {"tasks": 0, "median_minutes": 0, "p90_minutes": 0},
                    "phases": [
                        {"phase": "plan", "minutes": 0}, {"phase": "queue", "minutes": 0},
                        {"phase": "work", "minutes": 0}, {"phase": "deliver", "minutes": 0},
                        {"phase": "review", "minutes": 0}
                    ],
                    "items": [], "items_more": 0
                },
                "owner_wait": {
                    "waits": 0, "open": 0, "median_minutes": 0, "minutes": 0,
                    "before": {"waits": 0, "open": 0, "median_minutes": 0, "minutes": 0},
                    "items": [], "items_more": 0
                },
                "review": {
                    "pull_requests": 0, "merged": 0, "changes": 0, "handed_over": 0,
                    "changes_per_pr": 0.0,
                    "before": {"pull_requests": 0, "merged": 0, "changes": 0, "handed_over": 0,
                               "changes_per_pr": 0.0},
                    "items": [], "items_more": 0
                },
                "red": {
                    "windows": 0, "open": 0, "minutes": 0,
                    "before": {"windows": 0, "open": 0, "minutes": 0},
                    "items": [], "items_more": 0
                },
                "rework": {
                    "steps": 0, "again": 0, "share": 0,
                    "before": {"steps": 0, "again": 0, "share": 0},
                    "items": [], "items_more": 0
                }
            })
        );
    }

    #[test]
    fn the_answer_serializes_to_the_contract_field_for_field() {
        let mut w = Written::default();
        w.merged(
            "TASK-1",
            "demo",
            "2026-12-02T00:00:00Z",
            "2026-12-02T01:00:00Z",
        );
        w.job(
            "job-a",
            "task:TASK-1",
            "failed",
            "2026-12-02T00:10:00Z",
            "2026-12-02T00:20:00Z",
        );
        w.job(
            "job-b",
            "task:TASK-1",
            "done",
            "2026-12-02T00:30:00Z",
            "2026-12-02T00:40:00Z",
        );
        w.event("2026-12-02T00:45:00Z", "review.owner", pull("demo", 7));
        w.event("2026-12-02T00:50:00Z", "review.ask", pull("demo", 7));
        let mut failed = verdict("demo", "aaa");
        failed["failed"] = json!(["ci"]);
        w.event("2026-12-02T02:00:00Z", "pipeline.failed", failed);
        let v = serde_json::to_value(w.derive("")).unwrap();
        let keys = |v: &Value| -> Vec<String> { v.as_object().unwrap().keys().cloned().collect() };
        let sorted = |words: &[&str]| -> Vec<String> {
            let mut out: Vec<String> = words.iter().map(|w| w.to_string()).collect();
            out.sort();
            out
        };
        assert_eq!(
            keys(&v),
            sorted(&[
                "project",
                "days",
                "since",
                "until",
                "lead_time",
                "owner_wait",
                "review",
                "red",
                "rework"
            ])
        );
        assert_eq!(
            keys(&v["lead_time"]),
            sorted(&[
                "tasks",
                "median_minutes",
                "p90_minutes",
                "before",
                "phases",
                "items",
                "items_more"
            ])
        );
        assert_eq!(
            keys(&v["lead_time"]["items"][0]),
            sorted(&[
                "task",
                "project",
                "title",
                "number",
                "url",
                "created_at",
                "merged_at",
                "minutes"
            ])
        );
        assert_eq!(
            keys(&v["owner_wait"]),
            sorted(&[
                "waits",
                "open",
                "median_minutes",
                "minutes",
                "before",
                "items",
                "items_more"
            ])
        );
        assert_eq!(
            keys(&v["owner_wait"]["items"][0]),
            sorted(&[
                "kind", "project", "number", "url", "task", "from", "to", "minutes"
            ])
        );
        assert_eq!(
            keys(&v["review"]),
            sorted(&[
                "pull_requests",
                "merged",
                "changes",
                "handed_over",
                "changes_per_pr",
                "before",
                "items",
                "items_more"
            ])
        );
        assert_eq!(
            keys(&v["review"]["items"][0]),
            sorted(&[
                "project",
                "number",
                "url",
                "changes",
                "handed_over",
                "merged"
            ])
        );
        assert_eq!(
            keys(&v["red"]),
            sorted(&[
                "windows",
                "open",
                "minutes",
                "before",
                "items",
                "items_more"
            ])
        );
        assert_eq!(
            keys(&v["red"]["items"][0]),
            sorted(&[
                "project",
                "branch",
                "from",
                "to",
                "minutes",
                "sha",
                "failed",
                "green_sha",
                "green_by",
                "fix_job"
            ])
        );
        assert_eq!(v["red"]["items"][0]["failed"], json!(["ci"]));
        assert_eq!(
            keys(&v["rework"]),
            sorted(&["steps", "again", "share", "before", "items", "items_more"])
        );
        assert_eq!(
            keys(&v["rework"]["items"][0]),
            sorted(&["task", "project", "job", "why"])
        );
        assert_eq!(v["rework"]["items"][0]["why"], "after_failed_step");
    }

    struct TestStore {
        store: hive_store::Store,
        _guards: Vec<hive_testutil::SetenvGuard>,
        _home: tempfile::TempDir,
    }

    /// An empty store whose clock stands at [`UNTIL`].
    fn new_store() -> TestStore {
        let guards = vec![
            hive_testutil::setenv("HIVE_JOB", ""),
            hive_testutil::setenv("HIVE_AGENT", ""),
            hive_testutil::setenv("HIVE_SESSION", ""),
        ];
        let home = tempfile::tempdir().unwrap();
        let store = hive_store::Store::open(hive_store::Options {
            home: home.path().display().to_string(),
            create: true,
            now: UNTIL.into(),
            ..hive_store::Options::default()
        })
        .unwrap();
        TestStore {
            store,
            _guards: guards,
            _home: home,
        }
    }

    /// Writes hand-written rows into a store, the events in their order.
    fn keep(s: &hive_store::Store, rows: &Rows) {
        let conn = s.conn().unwrap();
        for t in &rows.tasks {
            conn.execute(
                "INSERT INTO tasks (id, project, title, created_by, created_at, updated_at) \
                 VALUES (?, ?, ?, 'human', ?, ?)",
                params![t.id, t.project, t.title, t.created_at, t.created_at],
            )
            .expect("insert task");
        }
        for j in &rows.jobs {
            conn.execute(
                "INSERT INTO jobs (id, project, kind, title, source, status, created_at, finished_at) \
                 VALUES (?, ?, ?, 'T', ?, ?, ?, ?)",
                params![j.id, j.project, j.kind, j.source, j.status, j.created_at, j.finished_at],
            )
            .expect("insert job");
        }
        for (n, r) in rows.runs.iter().enumerate() {
            let seconds = (r.finished_at.is_empty()).then_some(r.seconds);
            conn.execute(
                "INSERT INTO runs (id, job_id, agent, project, started_at, finished_at, seconds) \
                 VALUES (?, ?, 'agent', 'demo', ?, ?, ?)",
                params![
                    format!("run-{n}"),
                    r.job_id,
                    r.started_at,
                    r.finished_at,
                    seconds
                ],
            )
            .expect("insert run");
        }
        for e in &rows.events {
            conn.execute(
                "INSERT INTO events (at, actor, action, subject, detail) VALUES (?, ?, ?, ?, ?)",
                params![e.at, e.actor, e.action, e.subject, e.detail],
            )
            .expect("insert event");
        }
    }

    #[test]
    fn measures_load_the_rows_of_the_window_from_the_store() {
        let _guard = hive_testutil::env_lock();
        let ts = new_store();
        let s = &ts.store;
        let mut w = Written::default();
        // A task merged in the window: created long before, its pull
        // request opened more than the look-back ago, a change request as
        // old with its fix job, steps under `task:<id>` and
        // `task:<id>:<label>`, runs with and without an end.
        w.merged(
            "TASK-1",
            "demo",
            "2026-03-01T00:00:00Z",
            "2026-12-02T00:00:00Z",
        );
        w.job(
            "job-a",
            "task:TASK-1",
            "failed",
            "2026-03-01T01:00:00Z",
            "2026-03-01T02:00:00Z",
        );
        w.run("job-a", "2026-03-01T01:30:00Z", "2026-03-01T02:00:00Z");
        w.job(
            "job-b",
            "task:TASK-1:hub",
            "done",
            "2026-03-01T03:00:00Z",
            "2026-03-01T05:00:00Z",
        );
        w.run("job-b", "2026-03-01T04:00:00Z", "");
        w.rows.runs.last_mut().unwrap().seconds = 1800.0;
        w.event(
            "2026-03-02T00:00:00Z",
            "land.pr",
            json!({"project": "demo", "kind": "task", "task": "TASK-1", "number": 1, "opened": true}),
        );
        let mut asked = pull("demo", 1);
        asked["follow_up"] = json!("job-c");
        w.event_by(
            "2026-03-03T00:00:00Z",
            "review.changes",
            "yarrow-1",
            "",
            asked,
        );
        w.job(
            "job-c",
            "pr-fix:demo:1",
            "done",
            "2026-03-03T00:00:00Z",
            "2026-03-03T01:00:00Z",
        );
        w.rows.jobs.last_mut().unwrap().kind = "improve".into();
        w.run("job-c", "2026-03-03T00:10:00Z", "2026-03-03T01:00:00Z");
        // Jobs that are not this task's: a longer id, another source.
        w.job(
            "job-d",
            "task:TASK-10",
            "done",
            "2026-03-01T03:00:00Z",
            "2026-03-01T04:00:00Z",
        );
        w.job(
            "job-e",
            "experiment:x",
            "done",
            "2026-03-01T03:00:00Z",
            "2026-03-01T04:00:00Z",
        );
        // A task merged in the window before, and one before both.
        w.merged(
            "TASK-2",
            "other",
            "2026-11-20T00:00:00Z",
            "2026-11-20T03:00:00Z",
        );
        w.job(
            "job-f",
            "task:TASK-2",
            "done",
            "2026-11-20T01:00:00Z",
            "2026-11-20T02:00:00Z",
        );
        w.merged(
            "TASK-3",
            "demo",
            "2026-11-01T00:00:00Z",
            "2026-11-02T00:00:00Z",
        );
        // A wait, a verdict and a red stretch in the window; events the
        // measures do not read.
        w.event_by(
            "2026-12-03T00:00:00Z",
            "review.owner",
            "yarrow-1",
            "",
            pull("demo", 4),
        );
        w.event_by(
            "2026-12-03T02:00:00Z",
            "review.ask",
            "human",
            "",
            pull("demo", 4),
        );
        w.event(
            "2026-12-04T00:00:00Z",
            "pipeline.failed",
            verdict("demo", "aaa"),
        );
        w.event(
            "2026-12-04T00:30:00Z",
            "pipeline.passed",
            verdict("demo", "bbb"),
        );
        w.event(
            "2026-12-04T01:00:00Z",
            "pipeline.none",
            verdict("demo", "ccc"),
        );
        w.event(
            "2026-12-04T02:00:00Z",
            "land.landed",
            json!({"project": "demo", "sha": "ddd"}),
        );
        // What happens after `now` is not there yet.
        w.merged(
            "TASK-4",
            "demo",
            "2026-12-14T00:00:00Z",
            "2026-12-15T01:00:00Z",
        );
        keep(s, &w.rows);

        let m = measures(s, &s.now(), 14, "").unwrap();
        // The store's rows answer what the hand-written rows answer.
        assert_eq!(m, w.derive(""));
        assert_eq!(
            (m.days, m.since.as_str(), m.until.as_str()),
            (14, SINCE, UNTIL)
        );
        assert_eq!((m.lead_time.counts.tasks, m.lead_time.before.tasks), (1, 1));
        assert_eq!(m.lead_time.items[0].title, "Title of TASK-1");
        assert_eq!(m.lead_time.items[0].minutes, 276 * 24 * 60);
        // Plan 60; queue 30 + 60 + 30; work 30 (job-a) + 30 (job-b, by its
        // seconds); deliver from 02:00 to 03:00 and from 05:00 to the
        // opening; review from there on. The fix job is not a step of the
        // task's own, so its run is review time.
        assert_eq!(
            phases(&m),
            vec![
                ("plan", 60),
                ("queue", 120),
                ("work", 60),
                ("deliver", 1200),
                ("review", 275 * 24 * 60)
            ]
        );
        assert_eq!(
            m.rework.counts,
            ReworkCounts {
                steps: 3,
                again: 2,
                share: 67
            }
        );
        assert_eq!(
            m.rework.before,
            ReworkCounts {
                steps: 1,
                again: 0,
                share: 0
            }
        );
        let again: Vec<_> = m
            .rework
            .items
            .iter()
            .map(|i| (i.job.as_str(), i.why))
            .collect();
        assert_eq!(
            again,
            vec![("job-b", "after_failed_step"), ("job-c", "review_changes")]
        );
        assert_eq!(
            (m.owner_wait.counts.waits, m.owner_wait.counts.minutes),
            (1, 120)
        );
        assert_eq!(
            (m.review.counts.pull_requests, m.review.counts.handed_over),
            (1, 1)
        );
        assert_eq!((m.red.counts.windows, m.red.counts.minutes), (1, 30));

        // One project, another window, and the bounds of `days`.
        assert_eq!(
            measures(s, &s.now(), 14, "other").unwrap(),
            w.derive("other")
        );
        let week = measures(s, &s.now(), 7, "demo").unwrap();
        assert_eq!(week, derive(&w.rows, t(UNTIL) - 7 * DAY, t(UNTIL), "demo"));
        assert_eq!(
            (week.days, week.since.as_str()),
            (7, "2026-12-08T00:00:00Z")
        );
        assert_eq!(week.lead_time.counts.tasks, 0);
        assert_eq!(measures(s, &s.now(), 500, "").unwrap().days, 90);
        assert_eq!(measures(s, &s.now(), 0, "").unwrap().days, 1);
        assert!(measures(s, "soon", 14, "").is_err());
    }
}
