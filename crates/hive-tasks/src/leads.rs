//! Role leads: besides the one lead every project has, the owner can seat a
//! lead per concern - RSI, guide docs, security, monitoring, tests,
//! dependencies, releases, performance, accessibility, issue triage,
//! code quality, developer experience, or a word of their own - each with a
//! standing brief and a cadence. The daemon queues a
//! lead job for a role lead when it is due; the job runs as the role's own
//! agent (`<slug>-lead-<role>`), so its posts, runs and memory carry its
//! name. The daemon also looks at each project for a concern nobody owns
//! and asks the owner, once, whether to seat a lead for it.

use anyhow::Result;
use rusqlite::{OptionalExtension, params};
use serde::Serialize;
use serde_json::json;

use crate::schedules::{advance, format_every, parse_every};
use crate::tasks::{check_project, clean, input, next_id};

pub const LEAD_STATUSES: &[&str] = &["active", "paused", "ended"];
/// The `source` of every job a role lead's sitting queues:
/// `lead-role:<slug>:<role>:<stamp>`. The prefix is what tells a role lead's
/// job from the project lead's.
pub const SOURCE_PREFIX: &str = "lead-role:";
/// The board thread the daemon asks the owner on about a missing lead:
/// `lead/<role>`.
pub const BOARD_AREA: &str = "lead";
/// The shortest cadence a role lead may sit at.
pub const MIN_EVERY_MINUTES: i64 = 60;

/// Where a role's spec comes from: compiled into hive, or a `role` record
/// in the store.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum RoleSource {
    Builtin,
    Store,
}

/// A signal `missing_leads` reads to say a concern has nobody: the signals
/// hive computes from the store and the checkout, and `Sql`, the owner's
/// own count. `Sql` is accepted from a store-made `role` record only, never
/// from a file in a repository: a query that widens what the daemon looks
/// at is the owner's to write.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "signal", rename_all = "kebab-case")]
pub enum GapRule {
    /// The self-improvement loop is on (level D) and not stopped.
    EvolveLoopOn,
    /// Landings changed code in the window and none touched a doc.
    DocsWithoutPages,
    /// Dependency manifests at the root and no schedule audits them.
    ManifestsUnaudited,
    /// No check or watcher on a project that has landed, or red ones.
    NoCheckOrRed,
    /// No verify command on a project that has landed, or failed verifies.
    NoVerifyOrFailed,
    /// A lockfile nobody changed for `DEPS_STALE_DAYS`.
    StaleLockfile,
    /// Commits on the default branch since the last tag.
    CommitsSinceTag,
    /// Benchmarks in the tree and no schedule runs them.
    BenchesUnscheduled,
    /// A user interface in the tree on a project that has landed.
    UiShipped,
    /// A verify command that runs no linter or formatter.
    VerifyWithoutLinter,
    /// Jobs that stopped on the environment, not the work, in the window.
    EnvBlockedJobs,
    /// The owner's count: a read-only query over the store with `?1` bound to
    /// the project slug; the gap fires when its first column reaches
    /// `threshold`, and `why` says so with `{n}` for the count.
    Sql {
        query: String,
        threshold: i64,
        why: String,
    },
}

impl GapRule {
    /// The signal's name, the word a role record uses for it.
    pub fn name(&self) -> &'static str {
        match self {
            GapRule::EvolveLoopOn => "evolve-loop-on",
            GapRule::DocsWithoutPages => "docs-without-pages",
            GapRule::ManifestsUnaudited => "manifests-unaudited",
            GapRule::NoCheckOrRed => "no-check-or-red",
            GapRule::NoVerifyOrFailed => "no-verify-or-failed",
            GapRule::StaleLockfile => "stale-lockfile",
            GapRule::CommitsSinceTag => "commits-since-tag",
            GapRule::BenchesUnscheduled => "benches-unscheduled",
            GapRule::UiShipped => "ui-shipped",
            GapRule::VerifyWithoutLinter => "verify-without-linter",
            GapRule::EnvBlockedJobs => "env-blocked-jobs",
            GapRule::Sql { .. } => "sql",
        }
    }
    /// The built-in signal of that name; `None` for `sql` and unknown words.
    pub fn named(name: &str) -> Option<GapRule> {
        BUILTIN_SIGNALS
            .iter()
            .find(|g| g.name() == name.trim())
            .cloned()
    }
}

/// Every signal a role record may name.
pub const BUILTIN_SIGNALS: &[GapRule] = &[
    GapRule::EvolveLoopOn,
    GapRule::DocsWithoutPages,
    GapRule::ManifestsUnaudited,
    GapRule::NoCheckOrRed,
    GapRule::NoVerifyOrFailed,
    GapRule::StaleLockfile,
    GapRule::CommitsSinceTag,
    GapRule::BenchesUnscheduled,
    GapRule::UiShipped,
    GapRule::VerifyWithoutLinter,
    GapRule::EnvBlockedJobs,
];

/// What hive knows about a role: the words a lead is seated with, its
/// cadence, the `## Your concern` section a sitting's brief opens with, and
/// the signals that say the concern has nobody.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RoleSpec {
    pub name: String,
    pub title: String,
    /// What it owns, for the suggestion and the list.
    pub about: String,
    pub every: String,
    /// Whether the daemon may seat the role itself while the owner is away.
    pub away_seatable: bool,
    /// The model class a sitting runs on: empty for the lead kind's own,
    /// `worker` or `light` for another.
    pub model_class: String,
    /// The section text with `{slug}`, `{role}` and the signal variables the
    /// runner fills in (`hive lead roles` lists them).
    pub section: String,
    pub gaps: Vec<GapRule>,
    pub source: RoleSource,
}

/// A concern hive knows how to brief a lead on. Custom roles need a title
/// and a brief from whoever seats them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Role {
    pub name: &'static str,
    pub title: &'static str,
    /// What it owns, for the suggestion and the list.
    pub about: &'static str,
    pub every: &'static str,
    pub away_seatable: bool,
    pub model_class: &'static str,
    pub section: &'static str,
    pub gaps: &'static [GapRule],
}

impl Role {
    pub fn spec(&self) -> RoleSpec {
        RoleSpec {
            name: self.name.into(),
            title: self.title.into(),
            about: self.about.into(),
            every: self.every.into(),
            away_seatable: self.away_seatable,
            model_class: self.model_class.into(),
            section: self.section.into(),
            gaps: self.gaps.to_vec(),
            source: RoleSource::Builtin,
        }
    }
}

/// The section of a role hive has no words for: the standing brief is the
/// whole instruction.
pub const CUSTOM_SECTION: &str = "## Your concern: {role}\n\nYour standing brief above says what you own and what counts as done. Look at it the way the built-in leads look at theirs: what changed since your last sitting, what is red, what nobody is watching, what the owner would want to know.\n\n";

pub const BUILTIN_ROLES: &[Role] = &[
    Role {
        name: "rsi",
        title: "RSI lead",
        about: "keeps the self-improvement loop measured and moving: the evolution plan, the ballot, the experiment lane and the archive",
        every: "1d",
        away_seatable: false,
        // The loop's lead reads code and writes fixtures: worker work, on
        // the worker's model.
        model_class: "worker",
        section: "## Your concern: the self-improvement loop (level {level}: {reason})\n\n\
1. Read the loop as it stands: `hive evolve status --project {slug}`, `hive evolve report --project {slug}` (the last 7 days: research, ballots, plans, experiments, landings), `hive ballot --project {slug}`, and `docs/evolution/archive.md` in the clone (summaries only, never the whole file). When the level is not D the loop is not running yet: fix what an agent can (a fixture that does not score, a baseline job that failed), tell the owner the one step `hive evolve status` names as theirs - once: skip it when a post on `hive board --project {slug} --area rsi` already says it, and record it there as a `finding` when you send it - and leave points 2 to 5 until the loop runs.\n\
2. Judge the selection pressure, not the throughput: kept rows whose scores are flat mean the fixtures measure hygiene, not behaviour. When that is so, add ONE fixture that measures something the product does for its users (`hive evolve fixture list --project {slug}`, `hive help evolve`), landed with its baseline re-measured; one new fixture per sitting.\n\
3. Clear what stalls the loop: cards below quorum nobody votes on (vote on the eligible ones yourself with evidence from the clone), blocked jobs whose cause has cleared (`hive jobs --project {slug} --status blocked`), stale `evolve/*` branches with no job (`hive evolve status` names them), a baseline older than the fixtures.\n\
4. Leave the experiment lane alone: the daemon runs one cycle at a time; you do not start a cycle, edit the constitution or the evaluators' tolerances (Tier 2), or touch another agent's worktree.\n\
5. {archive_rule}\n\n",
        gaps: &[GapRule::EvolveLoopOn],
    },
    Role {
        name: "docs",
        title: "Guide docs lead",
        about: "keeps the guides and README true to what the code does, writing the pages a change left behind",
        every: "1d",
        away_seatable: false,
        model_class: "",
        section: "## Your concern: the guide docs ({code} landings with code files in the last {docs_window_days} days, {with_docs} of them touched docs)\n\n\
1. See what changed since your last sitting: `git log --since=<last sitting> --stat` in the clone, and `hive record list adr --project {slug}` for accepted decisions without a page. Every behaviour change a user can see needs its sentence in the README or the guide it belongs to; a new command needs its usage, a removed one its line gone.\n\
2. Read the guides as a newcomer would: the first page a user opens, the install steps, the three most-used commands. Run the commands the docs show; a doc that lies is a bug you fix now, in the doc or by a job on the code.\n\
3. Write the page a change left behind, in the repository's own voice and structure (follow `docs/` and the README's headings; no new top-level sections without a reason). Keep each page true to the code at HEAD, not to the plan.\n\
4. Run the project's docs checks before you commit (`hive env show --project {slug}` names the verify command; a link checker or a doctest in the repo counts).\n\n",
        gaps: &[GapRule::DocsWithoutPages],
    },
    Role {
        name: "security",
        title: "Security lead",
        about: "watches dependencies, secrets, permissions and the attack surface, and queues the fixes",
        every: "1w",
        // A vulnerable dependency with a fix is Tier 0 work that should not
        // wait for a question nobody is there to answer, and a weekly
        // sitting is a bounded cost. Every other seat stays the owner's.
        away_seatable: true,
        model_class: "",
        section: "## Your concern: security ({manifests_text}{github_suffix})\n\n\
1. Dependencies: {dependabot_lead}run the ecosystem's audit when the tool is installed (`cargo audit`, `npm audit`, `pip-audit`, `govulncheck`, `bundle audit`) in every directory that holds a lockfile, and read the result; when the tool is not installed, say so in your summary instead of installing anything system-wide. A vulnerable dependency with a fixed version is a Tier 0 bump you do now and prove with the project's checks - critical and high first, one commit per lockfile, made in that lockfile's own directory; one without a fix is a `finding` with the affected path.\n\
2. The code that changed since your last sitting (`git log --since=<last sitting> -p -- <paths>`): secrets or tokens in the tree or the history, shell commands built from input, deserialization of untrusted data, file permissions on keys and sockets, new network listeners, missing authentication on a new route.\n\
3. The repository's posture: a `.gitignore` that covers env files and keys, a lockfile committed, CI that runs the audit. A project without a standing audit gets one from you: a small script in the repo that runs the audit and exits non-zero on a finding{audit_github_note}, landed first, then `hive schedule add --project {slug} --title \"Dependency audit\" --every 1w --kind check --script <repo-relative path>`.\n\
4. Never put a secret, a token or a private key in a post, a message, a job brief or a commit - name where it is, not what it is. A critical finding goes to the owner in your one message at once, with the fix you queued.\n\n",
        gaps: &[GapRule::ManifestsUnaudited],
    },
    Role {
        name: "monitor",
        title: "Monitoring lead",
        about: "keeps the checks and watchers that tell when the product is broken, and reads what they say",
        every: "6h",
        away_seatable: false,
        model_class: "",
        section: "## Your concern: monitoring ({checks} checks and watchers, {red} red or broken)\n\n\
1. `hive schedule list --project {slug}` shows the standing checks and watchers; `hive schedule log SCHED-NNN` what the last run printed. A red check or a broken watcher is yours to fix now - the script, or the thing it found.\n\
2. A project without one `check` gets one from you: a script in the repo that runs the project's own verify or its smoke test, landed first, then `hive schedule add --project {slug} --title \"...\" --every 1d --kind check --script <repo-relative path>`. Something you looked at by hand this sitting and would look at again (a deploy's health, a log for errors, a dependency feed, an issue tracker) becomes a `watch` script that prints only when there is work.\n\
3. Read the runner's own signals for this project: `hive status`, `hive jobs --project {slug} --status failed`, runs that gave up on their first step, jobs blocked on the environment; several failures with one environmental cause are ONE job that fixes the cause.\n\
4. When the project runs a service, check it is up the way a user would (the port, the health route, the last log lines) and that something checks it when you are not sitting.\n\n",
        gaps: &[GapRule::NoCheckOrRed],
    },
    Role {
        name: "tests",
        title: "Test lead",
        about: "tests the system the way its users use it and keeps the test suite worth trusting: what is untested, flaky or slow, and that the check proves what a change claims",
        every: "1d",
        away_seatable: false,
        model_class: "",
        section: "## Your concern: the tests ({verify_text}; {failed_verifies} landings failed the check in the last {window_days} days)\n\n\
1. The check is the contract: `hive env show --project {slug}` names the verify command, and the runner runs it before every commit lands. A project without one gets one from you: the smallest script in the repo that runs the project's own tests, landed first; pointing `hive init --verify` at it is the owner's, so put the exact command in your one message.\n\
2. Test the system, not only its tests: build it and use it the way its user does - the command, the page, the API, the install - along one path per sitting that no test walks (the README's promises and `hive goal --project {slug}` name the paths that matter). What breaks is a `finding` with the exact steps and the output, and a failing test that reproduces it: with its fix when the fix is small, as a job with the reproduction in its brief when it is not.\n\
3. Flaky tests are bugs: `hive jobs --project {slug} --status failed` and the landings that failed the check (`hive status`) name them. A test that fails and passes on the same code gets fixed now, or a job with the failing output in its brief; never deleted, never retried into green.\n\
4. Judge the suite as a whole, once it is green: which layer is thin (unit, integration, end to end), which module has no test that would fail if it broke (the ecosystem's coverage tool when it is installed - `cargo llvm-cov`, `c8`, `coverage.py`, `go test -cover` - otherwise what changed since your last sitting, `git log --since=<last sitting> --stat` in the clone, against the test files), which tests assert nothing or mock away the thing they test. Write the test that would have caught the last bug the board or the failed jobs show; a reproducing test with its fix is a Tier 0 job. One good test per sitting beats a sweep.\n\
5. Keep the check fast enough to run on every commit: the slowest tests, tests that hit the network or the clock, fixtures that could be shared. Time the check when you start and when you finish, and say in your summary whether it moved.\n\
6. Say where testing stands, in your summary and as a `finding` on thread `tests/state` when it moved: what you used and what broke, what is covered now that was not, what is still untested and why that matters to a user.\n\n",
        gaps: &[GapRule::NoVerifyOrFailed],
    },
    Role {
        name: "deps",
        title: "Dependencies lead",
        about: "keeps dependencies current and the upgrade path short: the lockfile, major versions, deprecations, the toolchain pin",
        every: "1w",
        away_seatable: false,
        model_class: "",
        section: "## Your concern: dependencies ({lockfile_text})\n\n\
1. Read the ecosystem's outdated list when its tool is installed (`cargo update --dry-run`, `npm outdated`, `pip list --outdated`, `go list -m -u all`, `bundle outdated`, `flutter pub outdated`); when it is not, say so in your summary instead of installing anything system-wide. Vulnerabilities belong to the security lead; you own currency: patch and minor bumps you do now, one commit per ecosystem, proved by the project's checks.\n\
2. Major versions one at a time: read the changelog, make the change the upgrade needs, land it as its own job with the migration notes in the brief. Never two majors in one change; never an upgrade the checks do not cover.\n\
3. Deprecations and the toolchain: the compiler and runtime pins (`rust-toolchain.toml`, `.nvmrc`, `.python-version`, the `go` line in `go.mod`), APIs the build warns about, a dependency nobody has released in a year - a `finding` with the replacement candidates and what each would cost.\n\
4. Keep the lockfile honest: committed, installed from as written (`--locked`, `npm ci`, `--frozen-lockfile`), and free of packages nothing imports (`cargo machete`, `knip`, `deptry`).\n\n",
        gaps: &[GapRule::StaleLockfile],
    },
    Role {
        name: "release",
        title: "Release lead",
        about: "prepares each release: the changelog, the version, the notes a user reads, and what must be true before shipping",
        every: "1w",
        away_seatable: false,
        model_class: "",
        section: "## Your concern: releases ({release_text})\n\n\
1. What is on the default branch since the last tag (`git describe --tags --abbrev=0`, then `git log <tag>..HEAD --oneline` in the clone): group it the way a user reads it - added, changed, fixed, removed - in the changelog the repository keeps (`CHANGELOG.md`, `docs/releases/`, or the convention the README names). Follow the one convention the repository has; never start a second.\n\
2. What must be true before shipping: the project's checks green on the default branch, the version bumped where the ecosystem keeps it (`Cargo.toml`, `package.json`, `pubspec.yaml`, a `VERSION` file), the docs for the new behaviour landed, migration notes for anything a user must do by hand. Each missing piece is a job or a line in your message.\n\
3. Prepare the release, never publish it: the changelog and the version bump are a commit the runner lands like any other; the tag, the push, the registry or store upload are the owner's. Put the exact commands in your one message, in order, when the branch is ready.\n\
4. After a release: the next section opened in the changelog, a `finding` with what shipped and what broke, the issues the release closed named for the owner.\n\n",
        gaps: &[GapRule::CommitsSinceTag],
    },
    Role {
        name: "perf",
        title: "Performance lead",
        about: "reviews the algorithms on the paths users wait for, measures them, reports what to change in words the owner can read, and puts a better algorithm - a new one when none fits - to the vote before it is built",
        every: "1w",
        away_seatable: false,
        model_class: "",
        section: "## Your concern: performance ({benches_text})\n\n\
1. Measure before you touch: the project's benchmarks when it has them (`cargo bench`, `npm run bench`, `go test -bench .`, `pytest --benchmark-only`), otherwise the startup, the request or the build a user waits for. Run it three times, keep the median, and write the numbers in your summary and on your board thread so the next sitting can compare.\n\
2. A project without one measurement gets one from you: a benchmark or a timed smoke script in the repo that prints one number, landed first, then `hive schedule add --project {slug} --title \"Benchmark\" --every 1w --kind check --script <repo-relative path>` so a regression shows as a red check.\n\
3. Review the algorithms, not only the numbers: for the two or three paths the measurements or the code name as hot (the request, the loop over every row, the query inside a loop, the build step), read the code and write down what it does now - the algorithm and its data structure, its cost as the input grows (O(n), O(n log n), O(n^2), the queries or allocations per item), the work it repeats or does and throws away - and what would do the same job for less: another algorithm or data structure, an index, a cache with a rule for when it goes stale, a batch in place of a loop, work moved off the path. When nothing known fits the problem, design one: say the idea, why it gives the same answers (the invariant, the edge cases) and what it costs.\n\
4. Write the report so the owner can read it without the code: as the body of a `finding` on thread `perf/report-<YYYY-MM-DD>` (`hive post finding --project {slug} --area perf --thread report-<YYYY-MM-DD> --summary \"...\" --body-file F`; the hub's board shows it, table and all), with a copy kept as `performance-report.md` in `$HIVE_ARTIFACTS` when that folder is set. Open with three lines - what users wait for, the slowest thing you measured, the one change you would make first - then a table with one row per path, `Path | What it does now | Measured (median of 3) | Cost as input grows | Proposed change | Expected gain | Risk`, then one short part per proposal in plain words: the algorithm today, the algorithm proposed, a small worked example, how the gain will be measured. No term without its meaning, every number with its unit and the command that produced it.\n\
5. Ask for the vote before a change of algorithm is built: one `suggestion` per proposal (`hive post suggestion --project {slug} --area perf --thread <topic> --summary \"...\" --body-file F`) whose body explains it as the report does and ends in the card, on one line: `Class: product; File: <the one file>; Variable: <the algorithm changed>; Hypothesis: <what gets faster and by how much, with the answers unchanged>; Tier: 0|1; Signal: check:<a command that fails today and passes with the change, such as a test that holds the path to a time or a count budget>`. `hive ballot --project {slug}` lists the open cards: vote on the other agents' performance cards with your measurements as the evidence. A card the fleet votes eligible is planned into a job by the daemon and built by a worker; a card of yours that is voted eligible and still has no job at your next sitting (`hive queue --project {slug}` lists the cards and their state; one whose `Signal:` names no check that fails today, or no evidence that exists at HEAD, is listed and never planned) is yours to finish - post what it lacks as an `opinion` on its thread, or build it in this sitting under a claim on its thread (`hive post claim --project {slug} --area perf --thread <topic> --claim-hours 4 --summary \"...\"`), measured on both sides.\n\
6. Regressions are bugs: a number a fifth worse than your last sitting's with no reason in `git log` is a Tier 0 job with both measurements in its brief.\n\
7. Improve only with a measurement on both sides and the project's checks green, and never trade correctness or a readable function for a microsecond nobody waits for. Sizes count too: the binary, the bundle, the image, the dependency tree. A fix that keeps the algorithm (a missing index, a call hoisted out of a loop) needs no vote: make it now, with both numbers in the commit message.\n\n",
        gaps: &[GapRule::BenchesUnscheduled],
    },
    Role {
        name: "a11y",
        title: "Accessibility lead",
        about: "uses the product the way every user does - keyboard, screen reader, zoom, a phone - and fixes what gets in the way",
        every: "1w",
        away_seatable: false,
        model_class: "",
        section: "## Your concern: accessibility ({ui_text})\n\n\
1. Use the product the way every user does: keyboard only (every control reachable and operable, a visible focus, no trap), through a screen reader's view (names on buttons and inputs, headings in order, images described, live regions for what changes), at 200% zoom and in high contrast; on a phone when it is an app (VoiceOver and TalkBack labels, touch targets, dynamic type).\n\
2. Run the checker the ecosystem has when it is installed (`axe`, `pa11y`, `lighthouse --only-categories=accessibility`, `eslint-plugin-jsx-a11y`, Xcode's Accessibility Inspector); one that is not installed is a `finding`, not a system-wide install. Wire the lint into the project's check when the repository has none.\n\
3. Fix what you find: contrast, labels, focus order, motion that cannot be turned off (`prefers-reduced-motion`), meaning carried by colour alone, errors a form does not name. Small fixes in this clone; a pattern repeated across the product as one job.\n\
4. Plain words count: the first screen, the error messages, the empty states. A sentence a newcomer misreads is a bug you fix like any other.\n\n",
        gaps: &[GapRule::UiShipped],
    },
    Role {
        name: "triage",
        title: "Issue triage lead",
        about: "reads the repository's issues and pull requests, reproduces the bugs, drafts the answers and turns the rest into jobs",
        every: "1d",
        away_seatable: false,
        model_class: "",
        section: "## Your concern: issues and pull requests ({remote_text})\n\n\
1. Read what came in since your last sitting with `gh issue list --state open --search \"updated:>=<date>\"` and `gh pr list` in the clone, when `gh` is installed and signed in (`gh auth status`); when it is not, say so in your summary and stop - never ask for a token. The repository's own labels and templates are the convention; invent none.\n\
2. Reproduce before you reply: a bug report becomes a reproducing test in this clone when you can, and the fix a Tier 0 job with the issue number in its brief. A question gets an answer that names the doc it should have found (and a docs job when there is none). A feature request becomes a `suggestion` on the board for the owner's vote, not a job.\n\
3. You read and draft; writing to the tracker is the owner's unless your standing brief says otherwise. Put the drafts in your one message, numbered - the comments, the labels, the duplicates to link, the issues a landed change fixed and the owner can close. Stale issues get one ask for a reproduction, never a silent close.\n\
4. Pull requests from others: read the diff, run the project's checks on it in the clone, and draft the review; merging is the owner's.\n\n",
        gaps: &[],
    },
    Role {
        name: "quality",
        title: "Code quality lead",
        about: "reviews the code the way a senior engineer would - design, readability, duplication, error handling, dead code, lint - reports where it stands and improves it one coherent change at a time",
        every: "1w",
        away_seatable: false,
        model_class: "",
        section: "## Your concern: code quality ({linter_text})\n\n\
1. Review before you change anything: read what changed since your last sitting (`git log --since=<last sitting> --stat` in the clone) and the two or three modules it touched most, the way a senior engineer reviews a pull request - does each function do one thing, does each module keep to its name, are errors handled or swallowed (an error that is a string, a result nobody reads), is the same logic written twice, would a newcomer follow it, do the tests pin the behaviour or the implementation. Judge by the repository's own conventions (the README, `CONTRIBUTING`, the ADRs), not by taste.\n\
2. Run the linters and formatters the ecosystem has with everything on (`cargo clippy --all-targets -- -W clippy::pedantic`, `eslint`, `ruff check --select ALL`, `golangci-lint`, `rubocop`) and read the findings as a reviewer would: fix the ones that make the code harder to change, in small commits proved by the project's checks; a rule the repository disagrees with is a `finding`, not an allow on every file.\n\
3. The dead and the duplicate: functions nothing calls (`cargo udeps`, `knip`, `vulture`, `deadcode`), copies of one helper, files past a thousand lines that two concerns share, `TODO` and `FIXME` older than a quarter - each either done now or a job with the plan.\n\
4. Report where the code stands, so the owner can read it without the code: as the body of a `finding` on thread `quality/report-<YYYY-MM-DD>` (`hive post finding --project {slug} --area quality --thread report-<YYYY-MM-DD> --summary \"...\" --body-file F`; the hub's board shows it, table and all), with a copy kept as `code-quality-report.md` in `$HIVE_ARTIFACTS` when that folder is set. Open with three lines - the state of the code in a sentence, the worst thing you found, what you changed this sitting - then the score, `Design | Readability | Duplication | Error handling | Dead code and lint`, each out of 5 (5: you would change this code without fear; 3: it works and it slows every change; 1: nobody dares touch it) with the fact that set it and the last report's score beside it, so the owner sees what moved - a score is never rounded up to be kind; then a table, worst first and ten rows at most, `Area | Finding | What it costs | Fix | Size (now, a job, the owner)`, each row with its file and line; then the numbers the next sitting can compare: lint findings, files past a thousand lines, `TODO` and `FIXME`, functions nothing calls.\n\
5. Improve it: the fix that makes the code easiest to change is made now, in small commits proved by the project's checks - one coherent improvement per sitting, readable as one change, never a sweep that touches every file; the next ones are jobs with the plan in their brief; a change of design (a module split, a new boundary, a public interface) is a `suggestion` for the vote with its `File:` and `Signal:` lines, not yours to make alone.\n\
6. A check without a linter gets one from you: the ecosystem's formatter and linter wired into the verify script with the existing findings fixed first, so the check is green the day it lands - then ask the owner in your one message to point `hive init --verify` at it.\n\n",
        gaps: &[GapRule::VerifyWithoutLinter],
    },
    Role {
        name: "dx",
        title: "Developer experience lead",
        about: "keeps the path from clone to green short: setup, the env recipe, build and test time, the tooling every worker and newcomer touches",
        every: "1w",
        away_seatable: false,
        model_class: "",
        section: "## Your concern: the path from clone to green ({blocked_jobs} stopped on the environment in the last {window_days} days)\n\n\
1. Walk it yourself: a fresh clone, the setup the README says, the project's check. Time each step; a step that needs a human (a license click, a credential, a tool nobody wrote down) is the finding. `hive env show --project {slug}` and `hive env check --project {slug}` show what the workers get; `hive jobs --project {slug} --status blocked` the jobs that stopped on the environment, not the work - the same cause twice is ONE job that fixes the cause.\n\
2. Make the check fast: a cache nothing uses, a build that rebuilds everything, tests that run one after another and need not. Measure before and after and say the numbers in your summary.\n\
3. The tooling every worker and newcomer touches: the env recipe (changing it is the owner's - draft the new recipe in your message), editor config, formatter on save, pre-commit, the scripts in the repository's task runner. One `make dev`, `npm run dev` or `cargo run` that works is worth a page of instructions.\n\
4. Write down what you learned where a newcomer looks first (the README's setup section or `CONTRIBUTING.md`), in the project's own voice; a setup doc that lies is a bug.\n\n",
        gaps: &[GapRule::EnvBlockedJobs],
    },
    Role {
        name: "review",
        title: "Review lead",
        about: "reviews the pull requests Hive opens for finished work and settles each one - merge, send back, or hand to the owner - so nothing reaches the default branch unreviewed and nothing waits unseen",
        every: "1h",
        away_seatable: false,
        model_class: "",
        section: "## Your concern: the open pull requests of {slug} ({github})\n\n\
1. List them: `hive review list --project {slug}` shows every pull request Hive opened that has no verdict yet, with the reasons the complexity rule found and the review job each one has or waits for. The daemon queues one review job per pull request on its own; your sitting covers what slipped - a review that failed twice, a pull request whose job was retired, a pull request nobody opened for Hive (`for the owner: opened by a human/other tool`).\n\
2. For each, oldest first: `hive review show N` (title, body, files, reasons, then what was asked: the brief and the checks of its proof by number), `hive review checkout N` in your clone, `hive review check N` (runs the project's check on that head and records it; `hive review merge N` refuses without a green one), then `hive review diff N` and read it as a reviewer - does it do what was asked and what its body says, is it tested, does it break a convention the README or an ADR states. Never merge on a red check or a diff you did not read, and never fix the code yourself.\n\
3. Give exactly one verdict with the review commands, which talk to GitHub for you: good and nothing listed under `for the owner` -> `hive review merge N` (when `show` lists a proof, say of each check what you found: `--met 1,2` for those you saw hold, `--later 3` for one that can only be seen after the merge; the merge is refused while one is unnamed, and one that does not hold is `--unmet N` on a `changes` verdict); fixable -> `hive review changes N --note \"<the exact fixes, file by file>\"` (it queues the job that makes them); anything for the owner - listed reasons, a change you would not sign, a conflict with the base -> `hive review owner N --note \"<what you checked and what you would ask>\"`. Never run `gh pr merge`, `gh pr review` or `gh pr checkout` yourself, never push to a pull request's branch and never force anything.\n\
4. The daemon updates the local default branch after each merge. Tracked requests stay in review until an independent check confirms the outcome; never mark them done yourself. Say in your one message what you merged, what you sent back, what you handed to the owner and why.\n\n",
        gaps: &[],
    },
];

pub fn builtin(role: &str) -> Option<&'static Role> {
    BUILTIN_ROLES.iter().find(|r| r.name == role)
}

/// Every role hive can seat for a project: the built-in roles, in their
/// order, overlaid by the project's `role` records - a record with a
/// built-in's name replaces it, another name adds a role - the commons'
/// records first, the project's own last.
pub fn roles(s: &hive_store::Store, project: &str) -> Vec<RoleSpec> {
    let mut out: Vec<RoleSpec> = BUILTIN_ROLES.iter().map(Role::spec).collect();
    for spec in record_roles(s, project) {
        match out.iter_mut().find(|r| r.name == spec.name) {
            Some(slot) => *slot = spec,
            None => out.push(spec),
        }
    }
    out
}

/// The role of that name for the project, built in or from a record.
pub fn spec_of(s: &hive_store::Store, project: &str, role: &str) -> Option<RoleSpec> {
    roles(s, project).into_iter().find(|r| r.name == role)
}

/// Built-in role words hive no longer seats: the old word, the word that
/// took its place, and the title the old built-in gave its leads. A seat
/// under the old word is carried over by `carry_renamed`.
pub const RENAMED_ROLES: &[(&str, &str, &str)] = &[("tidy", "quality", "Tidy-up lead")];

/// The word that took the place of a retired built-in role word.
pub fn renamed_to(role: &str) -> Option<&'static str> {
    RENAMED_ROLES
        .iter()
        .find(|(old, _, _)| *old == role)
        .map(|(_, new, _)| *new)
}

/// The roles every project gets a lead for without being asked
/// (`lead.default_roles`), in the setting's order; empty for `none`.
pub fn default_roles(s: &hive_store::Store) -> Vec<String> {
    hive_store::default_lead_role_names(&s.setting("lead.default_roles", ""))
}

/// Carries the project's live seat of a renamed built-in role over to the
/// role's new word. The lead keeps its id, its agent, its cadence, its
/// standing brief and its sittings - the sources of the jobs it queued are
/// rewritten, so they stay its history - and takes the new role word and,
/// when it still carries the old built-in title, the new title. A project
/// whose `role` records still define the old word keeps its seat as it is;
/// so does one that already has a live lead under the new word. Returns the
/// leads carried over.
pub fn carry_renamed(s: &hive_store::Store, project: &str, author: &str) -> Result<Vec<Lead>> {
    let mut out = Vec::new();
    for (old, new, old_title) in RENAMED_ROLES {
        let Some(lead) = for_role(s, project, old)? else {
            continue;
        };
        if spec_of(s, project, old).is_some() || for_role(s, project, new)?.is_some() {
            continue;
        }
        let Some(spec) = spec_of(s, project, new) else {
            continue;
        };
        let title = if lead.title == *old_title {
            spec.title.clone()
        } else {
            lead.title.clone()
        };
        let from = format!("{SOURCE_PREFIX}{project}:{old}:");
        let to = format!("{SOURCE_PREFIX}{project}:{new}:");
        let now = s.now();
        let tx = s.begin()?;
        tx.execute(
            "UPDATE leads SET role = ?, title = ?, updated_at = ? WHERE id = ?",
            params![new, title, now, lead.id],
        )?;
        // Equality on the prefix, not LIKE: a slug may hold `_` or `%`.
        let jobs = tx.execute(
            "UPDATE jobs SET source = ? || substr(source, ?) WHERE substr(source, 1, ?) = ?",
            params![to, from.len() as i64 + 1, from.len() as i64, from],
        )?;
        tx.execute(
            "UPDATE agents SET display = ? WHERE name = ? AND display = ?",
            params![
                format!("{project} {}", title.to_lowercase()),
                lead.agent,
                format!("{project} {}", old_title.to_lowercase())
            ],
        )?;
        tx.event(
            author,
            "lead.renamed",
            &lead.id,
            hive_store::Detail::json(json!({
                "project": project,
                "from": old,
                "role": new,
                "agent": lead.agent,
                "title": title,
                "jobs": jobs,
            }))?,
        )?;
        tx.commit()?;
        out.push(get(s, &lead.id)?);
    }
    Ok(out)
}

/// Record statuses that take a role record out of the registry.
const RETIRED_STATUSES: &[&str] = &[
    "retired",
    "deprecated",
    "superseded",
    "rejected",
    "archived",
    "ended",
    "withdrawn",
];

/// The roles the project's `role` records define: the commons' records,
/// then the project's own, so the most specific record of a name wins; in
/// one project a record made in the store wins over one read from a
/// repository. A record that names no role hive can seat is skipped.
fn record_roles(s: &hive_store::Store, project: &str) -> Vec<RoleSpec> {
    let mut out: Vec<RoleSpec> = Vec::new();
    let mut scopes = vec![hive_store::COMMONS_SLUG.to_string()];
    if project != hive_store::COMMONS_SLUG {
        scopes.push(project.to_string());
    }
    for scope in scopes {
        let Ok(mut records) = s.list_records(hive_store::RecordFilter {
            project: scope,
            kind: "role".into(),
            ..Default::default()
        }) else {
            continue;
        };
        records.sort_by_key(|r| !r.origin.starts_with("markdown:"));
        for r in records {
            if RETIRED_STATUSES
                .iter()
                .any(|st| r.status.eq_ignore_ascii_case(st))
            {
                continue;
            }
            let Ok((_, Some(rev))) = s.get_record(&r.id, 0) else {
                continue;
            };
            let Some(spec) = spec_from_record(&r, &rev) else {
                continue;
            };
            match out.iter_mut().find(|x| x.name == spec.name) {
                Some(slot) => *slot = spec,
                None => out.push(spec),
            }
        }
    }
    out
}

/// One role record as a spec. The record's front matter and the `---`
/// block its body may open with (the block wins) say what the role changes;
/// what they leave unsaid stays as built in for a built-in's name, and
/// takes the custom defaults for a new one. The body after the block is the
/// section. What widens the daemon's reach - a `sql` gap, `away_seatable`,
/// `model_class` - is read from a record made in the store only, never from
/// one a repository's file became.
fn spec_from_record(r: &hive_store::Record, rev: &hive_store::Revision) -> Option<RoleSpec> {
    let store_made = !r.origin.starts_with("markdown:");
    let (block, body) = role_block(&rev.body);
    let mut map: serde_json::Map<String, serde_json::Value> = rev
        .frontmatter
        .iter()
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    map.extend(block);
    let name = match map.get("role").and_then(serde_json::Value::as_str) {
        Some(word) => check_role(word).ok()?,
        None => check_role(&r.slug).ok()?,
    };
    let mut spec = builtin(&name).map(Role::spec).unwrap_or_else(|| RoleSpec {
        name: name.clone(),
        title: String::new(),
        about: String::new(),
        every: "1d".into(),
        away_seatable: false,
        model_class: String::new(),
        section: CUSTOM_SECTION.into(),
        gaps: Vec::new(),
        source: RoleSource::Store,
    });
    spec.source = RoleSource::Store;
    let text = |key: &str| -> String {
        map.get(key)
            .and_then(|v| match v {
                serde_json::Value::String(s) => Some(s.trim().to_string()),
                serde_json::Value::Number(n) => Some(n.to_string()),
                _ => None,
            })
            .unwrap_or_default()
    };
    if !text("title").is_empty() {
        spec.title = text("title");
    } else if spec.title.is_empty() {
        spec.title = if r.title.is_empty() {
            format!("{name} lead")
        } else {
            r.title.clone()
        };
    }
    if !text("about").is_empty() {
        spec.about = text("about");
    }
    if !text("every").is_empty()
        && parse_every(&text("every")).is_ok_and(|m| m >= MIN_EVERY_MINUTES)
    {
        spec.every = text("every");
    }
    if store_made {
        match text("model_class").as_str() {
            "worker" | "light" => spec.model_class = text("model_class"),
            "" => {}
            _ => spec.model_class.clear(),
        }
        if let Some(v) = map.get("away_seatable") {
            spec.away_seatable = matches!(v, serde_json::Value::Bool(true))
                || v.as_str().is_some_and(|s| s.trim() == "true");
        }
    }
    if let Some(v) = map.get("gaps") {
        spec.gaps = gap_rules_from(v, store_made);
    }
    let section = body.trim();
    if !section.is_empty() {
        spec.section = format!("{section}\n\n");
    }
    Some(spec)
}

/// The gap rules a record names: a list or a comma-separated word of
/// signal names, or a mapping of rule name to a signal name or a
/// `{signal: sql, query, threshold, why}` block. `sql` is kept from a
/// store-made record only.
fn gap_rules_from(v: &serde_json::Value, store_made: bool) -> Vec<GapRule> {
    let mut out = Vec::new();
    let mut push = |v: &serde_json::Value| {
        if let Some(g) = gap_rule_from(v, store_made) {
            out.push(g);
        }
    };
    match v {
        serde_json::Value::Array(items) => items.iter().for_each(&mut push),
        serde_json::Value::Object(map) => map.values().for_each(&mut push),
        serde_json::Value::String(words) => words
            .split(',')
            .for_each(|w| push(&serde_json::Value::String(w.trim().into()))),
        _ => {}
    }
    out
}

fn gap_rule_from(v: &serde_json::Value, store_made: bool) -> Option<GapRule> {
    match v {
        serde_json::Value::String(name) => GapRule::named(name),
        serde_json::Value::Object(m) => {
            let signal = m
                .get("signal")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("")
                .trim();
            if signal != "sql" {
                return GapRule::named(signal);
            }
            if !store_made {
                return None;
            }
            let query = m.get("query")?.as_str()?.trim().to_string();
            if query.is_empty() {
                return None;
            }
            let threshold = match m.get("threshold") {
                Some(serde_json::Value::Number(n)) => n.as_i64().unwrap_or(1),
                Some(serde_json::Value::String(s)) => s.trim().parse().unwrap_or(1),
                _ => 1,
            };
            let why = m
                .get("why")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string();
            Some(GapRule::Sql {
                query,
                threshold,
                why,
            })
        }
        _ => None,
    }
}

/// Splits a role record's body into the `---` block it may open with and
/// the section text after it. The block is the subset of YAML the records'
/// front matter uses - `key: value`, nested mappings by indentation,
/// `- item` lists, `[a, b]` and `{k: v}` flow forms, quoted strings,
/// numbers and booleans - read leniently: a line that is none of these is
/// skipped. A body without a block is all section.
pub fn role_block(body: &str) -> (serde_json::Map<String, serde_json::Value>, &str) {
    let mut map = serde_json::Map::new();
    let Some(rest) = body.strip_prefix("---") else {
        return (map, body);
    };
    let Some(rest) = rest
        .strip_prefix('\n')
        .or_else(|| rest.strip_prefix("\r\n"))
    else {
        return (map, body);
    };
    let mut lines: Vec<&str> = Vec::new();
    let mut after = None;
    let mut cursor = rest;
    while !cursor.is_empty() {
        let (line, remaining) = cursor.split_once('\n').unwrap_or((cursor, ""));
        let line = line.trim_end_matches('\r');
        if line.trim() == "---" {
            after = Some(remaining);
            break;
        }
        lines.push(line);
        cursor = remaining;
    }
    let Some(after) = after else {
        return (map, body);
    };
    let mut pos = 0;
    map = block_mapping(&lines, &mut pos, 0);
    (map, after)
}

fn block_indent(line: &str) -> usize {
    line.len() - line.trim_start_matches(' ').len()
}

fn block_skip(lines: &[&str], pos: &mut usize) {
    while *pos < lines.len() {
        let s = lines[*pos].trim();
        if !s.is_empty() && !s.starts_with('#') {
            return;
        }
        *pos += 1;
    }
}

fn block_mapping(
    lines: &[&str],
    pos: &mut usize,
    indent: usize,
) -> serde_json::Map<String, serde_json::Value> {
    let mut out = serde_json::Map::new();
    loop {
        block_skip(lines, pos);
        if *pos >= lines.len() || block_indent(lines[*pos]) < indent {
            return out;
        }
        let line = lines[*pos];
        if block_indent(line) != indent || line.trim_start().starts_with("- ") {
            // Not a key at this level: a list where a mapping was expected,
            // or a deeper line without a key above it.
            if line.trim_start().starts_with("- ") {
                return out;
            }
            *pos += 1;
            continue;
        }
        *pos += 1;
        let Some((key, raw)) = line.trim().split_once(':') else {
            continue;
        };
        let key = key.trim();
        // A quoted key may hold anything (`"git *": allow`); a bare one
        // with a space or a bracket is not a key at all.
        let quoted = key.len() >= 2
            && ((key.starts_with('"') && key.ends_with('"'))
                || (key.starts_with('\'') && key.ends_with('\'')));
        let key = if quoted { &key[1..key.len() - 1] } else { key };
        if key.is_empty() || (!quoted && key.contains([' ', '\t', '[', ']', '{', '}'])) {
            continue;
        }
        let raw = block_uncomment(raw).trim();
        let value = if raw.is_empty() {
            block_skip(lines, pos);
            if *pos < lines.len() && block_indent(lines[*pos]) > indent {
                let inner = block_indent(lines[*pos]);
                if lines[*pos].trim_start().starts_with("- ") {
                    serde_json::Value::Array(block_sequence(lines, pos, inner))
                } else {
                    serde_json::Value::Object(block_mapping(lines, pos, inner))
                }
            } else {
                serde_json::Value::Null
            }
        } else {
            block_scalar(raw)
        };
        out.insert(key.to_string(), value);
    }
}

fn block_sequence(lines: &[&str], pos: &mut usize, indent: usize) -> Vec<serde_json::Value> {
    let mut out = Vec::new();
    loop {
        block_skip(lines, pos);
        if *pos >= lines.len() || block_indent(lines[*pos]) != indent {
            return out;
        }
        let trimmed = lines[*pos].trim();
        let Some(raw) = trimmed
            .strip_prefix("- ")
            .or_else(|| (trimmed == "-").then_some(""))
        else {
            return out;
        };
        *pos += 1;
        out.push(block_scalar(block_uncomment(raw).trim()));
    }
}

/// Cuts a ` #comment` off a raw value: after the closing quote of a quoted
/// one, at the first ` #` of a bare one.
fn block_uncomment(raw: &str) -> &str {
    let t = raw.trim_start();
    let lead = raw.len() - t.len();
    let bytes = t.as_bytes();
    if let Some(&quote) = bytes.first().filter(|q| **q == b'"' || **q == b'\'') {
        let mut i = 1;
        while i < bytes.len() {
            if quote == b'"' && bytes[i] == b'\\' {
                i += 2;
                continue;
            }
            if bytes[i] == quote {
                if quote == b'\'' && bytes.get(i + 1) == Some(&b'\'') {
                    i += 2;
                    continue;
                }
                return &raw[..lead + i + 1];
            }
            i += 1;
        }
        return raw;
    }
    match raw.find(" #") {
        Some(i) => &raw[..i],
        None => raw,
    }
}

fn block_scalar(raw: &str) -> serde_json::Value {
    use serde_json::Value;
    let raw = raw.trim();
    if raw.is_empty() || raw == "~" || raw.eq_ignore_ascii_case("null") {
        return Value::Null;
    }
    match raw.as_bytes()[0] {
        b'"' => serde_json::from_str::<String>(raw)
            .map(Value::String)
            .unwrap_or_else(|_| Value::String(raw.trim_matches('"').to_string())),
        b'\'' if raw.len() >= 2 && raw.ends_with('\'') => {
            Value::String(raw[1..raw.len() - 1].replace("''", "'"))
        }
        b'[' if raw.ends_with(']') => Value::Array(
            block_split_flow(&raw[1..raw.len() - 1])
                .iter()
                .filter(|p| !p.trim().is_empty())
                .map(|p| block_scalar(p))
                .collect(),
        ),
        b'{' if raw.ends_with('}') => {
            let mut out = serde_json::Map::new();
            for part in block_split_flow(&raw[1..raw.len() - 1]) {
                if let Some((k, v)) = part.split_once(':') {
                    let key = k.trim().trim_matches(['"', '\'']);
                    if !key.is_empty() {
                        out.insert(key.to_string(), block_scalar(v));
                    }
                }
            }
            Value::Object(out)
        }
        _ => {
            if raw == "true" || raw == "false" {
                return Value::Bool(raw == "true");
            }
            if let Ok(n) = raw.parse::<i64>() {
                return Value::Number(n.into());
            }
            if let Ok(f) = raw.parse::<f64>()
                && let Some(n) = serde_json::Number::from_f64(f)
            {
                return Value::Number(n);
            }
            Value::String(raw.to_string())
        }
    }
}

/// Splits a flow list or map on the commas outside quotes and brackets.
fn block_split_flow(inner: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut depth = 0i32;
    let mut quote = 0u8;
    let mut start = 0;
    let bytes = inner.as_bytes();
    for (i, &c) in bytes.iter().enumerate() {
        if quote != 0 {
            if c == quote {
                quote = 0;
            }
            continue;
        }
        match c {
            b'"' | b'\'' => quote = c,
            b'[' | b'{' => depth += 1,
            b']' | b'}' => depth -= 1,
            b',' if depth == 0 => {
                out.push(inner[start..i].to_string());
                start = i + 1;
            }
            _ => {}
        }
    }
    out.push(inner[start..].to_string());
    out
}

/// The agent a role lead runs as.
pub fn agent_name(project: &str, role: &str) -> String {
    format!("{project}-lead-{role}")
}

/// `(project, role)` from a role lead's agent name, if it is one.
pub fn split_agent(agent: &str) -> Option<(&str, &str)> {
    let (project, role) = agent.rsplit_once("-lead-")?;
    if project.is_empty() || role.is_empty() {
        return None;
    }
    Some((project, role))
}

/// `(project, role)` from a job source `lead-role:<slug>:<role>:<stamp>`.
pub fn split_source(source: &str) -> Option<(&str, &str)> {
    let rest = source.strip_prefix(SOURCE_PREFIX)?;
    let mut parts = rest.splitn(3, ':');
    let project = parts.next()?;
    let role = parts.next()?;
    if project.is_empty() || role.is_empty() {
        return None;
    }
    Some((project, role))
}

/// A role word: lowercase letters, digits and hyphens, 2 to 24 characters,
/// starting with a letter.
pub fn check_role(role: &str) -> Result<String> {
    let role = role.trim().to_lowercase();
    let ok = role.len() >= 2
        && role.len() <= 24
        && role.starts_with(|c: char| c.is_ascii_lowercase())
        && role
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        && !role.contains("--")
        && !role.ends_with('-')
        // `<slug>-lead` is the project lead's name; a role containing the
        // word would let two agents share one name.
        && !role.split('-').any(|part| part == "lead");
    if !ok {
        return Err(input(
            2,
            format!("Not a role: {role:?}"),
            "a role is a short lowercase word: letters, digits and hyphens",
            format!(
                "--role {} or a word of your own, like content",
                BUILTIN_ROLES
                    .iter()
                    .map(|r| r.name)
                    .collect::<Vec<_>>()
                    .join("|")
            ),
        ));
    }
    Ok(role)
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Lead {
    pub id: String,
    pub project: String,
    pub role: String,
    pub agent: String,
    pub title: String,
    /// The standing brief; empty means the built-in brief of a built-in role.
    pub brief: String,
    pub every_minutes: i32,
    pub status: String,
    /// UTC deadline of the current pause. Empty for an indefinite pause.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub resume_at: String,
    pub next_at: String,
    pub last_at: String,
    pub last_job: String,
    pub runs: i32,
    pub note: String,
    pub created_by: String,
    pub created_at: String,
    pub updated_at: String,
}

impl Lead {
    pub fn every(&self) -> String {
        format_every(i64::from(self.every_minutes))
    }
    /// The source of the job a sitting at `stamp` queues.
    pub fn source(&self, stamp: &str) -> String {
        format!("{SOURCE_PREFIX}{}:{}:{stamp}", self.project, self.role)
    }
    /// The prefix every job of this lead shares.
    pub fn source_prefix(&self) -> String {
        format!("{SOURCE_PREFIX}{}:{}:", self.project, self.role)
    }
}

#[derive(Debug, Clone, Default)]
pub struct LeadInput {
    pub project: String,
    pub role: String,
    pub title: String,
    pub brief: String,
    pub every: String,
    pub author: String,
}

const COLS: &str = "id, project, role, agent, title, brief, every_minutes, status, next_at, last_at, last_job, runs, note, created_by, created_at, updated_at, resume_at";

fn scan(row: &rusqlite::Row<'_>) -> rusqlite::Result<Lead> {
    Ok(Lead {
        id: row.get(0)?,
        project: row.get(1)?,
        role: row.get(2)?,
        agent: row.get(3)?,
        title: row.get(4)?,
        brief: row.get(5)?,
        every_minutes: row.get(6)?,
        status: row.get(7)?,
        next_at: row.get(8)?,
        last_at: row.get(9)?,
        last_job: row.get(10)?,
        runs: row.get(11)?,
        note: row.get(12)?,
        created_by: row.get(13)?,
        created_at: row.get(14)?,
        updated_at: row.get(15)?,
        resume_at: row.get(16)?,
    })
}

/// Seats a role lead. A built-in role brings its title, cadence and brief;
/// a custom role needs a title and a brief. One live lead per role and
/// project.
pub fn add(s: &hive_store::Store, input: LeadInput) -> Result<Lead> {
    let role = check_role(&input.role)?;
    let known = spec_of(s, &input.project, &role);
    if known.is_none()
        && let Some(new) = renamed_to(&role)
    {
        return Err(self::input(
            2,
            format!("The {role} role is the {new} role now"),
            "hive seats that concern under its new word; a lead seated under the old one was carried over",
            format!("--role {new}"),
        ));
    }
    let title = {
        let t = clean(&input.title);
        if !t.is_empty() {
            t
        } else if let Some(r) = &known {
            r.title.clone()
        } else {
            return Err(self::input(
                2,
                format!("A {role} lead needs a title"),
                "hive knows no such role, so it cannot name what the lead owns",
                format!(
                    "--title 'Content lead' --brief '...' (known roles need neither: {})",
                    role_names(s, &input.project)
                ),
            ));
        }
    };
    if title.len() > 120 {
        return Err(self::input(
            2,
            format!("title is {} chars; limit 120", title.len()),
            "the title names what the lead owns",
            "move detail into the brief (--brief TEXT or --brief-file F)",
        ));
    }
    let brief = input.brief.trim().to_string();
    if brief.is_empty() && known.is_none() {
        return Err(self::input(
            2,
            format!("A {role} lead needs a brief"),
            "the brief is the standing instruction every sitting starts from",
            "--brief 'what it owns, what to check, what counts as done' or --brief-file F",
        ));
    }
    let every_text = if input.every.trim().is_empty() {
        known
            .as_ref()
            .map(|r| r.every.clone())
            .unwrap_or_else(|| "1d".to_string())
    } else {
        input.every.clone()
    };
    let every = parse_every(&every_text)?;
    if every < MIN_EVERY_MINUTES {
        return Err(self::input(
            2,
            format!(
                "{} is shorter than the {} floor",
                format_every(every),
                format_every(MIN_EVERY_MINUTES)
            ),
            "a lead that sits more often than hourly turns into a loop",
            format!("--every {}", format_every(MIN_EVERY_MINUTES)),
        ));
    }
    if input.author.is_empty() {
        return Err(self::input(
            2,
            "An author is needed",
            "every lead records who seated it",
            format!(
                "pass --agent NAME or set HIVE_AGENT (the owner is {})",
                hive_store::HUMAN_AGENT
            ),
        ));
    }
    check_project(s, &input.project)?;
    let now = s.now();
    let tx = s.begin()?;
    let live: Option<String> = tx
        .query_row(
            "SELECT id FROM leads WHERE project = ? AND role = ? AND status != 'ended'",
            params![input.project, role],
            |r| r.get(0),
        )
        .optional()?;
    if let Some(id) = live {
        return Err(self::input(
            2,
            format!("{} already has a {role} lead: {id}", input.project),
            "one lead owns a role at a time",
            format!("hive lead show {id}, or hive lead end {id} first"),
        ));
    }
    let id = next_id(&tx, "leads", "LEAD-")?;
    let agent = agent_name(&input.project, &role);
    // The seat is due at once: the owner seats a lead because the concern
    // wants attention now, so the daemon queues the first sitting on its next
    // tick and the cadence counts from there.
    let next_at = now.clone();
    tx.execute(
        "INSERT INTO leads (id, project, role, agent, title, brief, every_minutes, status, next_at, created_by, created_at, updated_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, 'active', ?, ?, ?, ?)",
        params![
            id,
            input.project,
            role,
            agent,
            title,
            brief,
            every,
            next_at,
            input.author,
            now,
            now
        ],
    )?;
    tx.event(
        &input.author,
        "lead.seated",
        &id,
        hive_store::Detail::json(json!({
            "project": input.project,
            "role": role,
            "agent": agent,
            "title": title,
            "every": format_every(every),
            "next_at": next_at,
        }))?,
    )?;
    tx.commit()?;
    get(s, &id)
}

pub fn builtin_names() -> String {
    BUILTIN_ROLES
        .iter()
        .map(|r| r.name)
        .collect::<Vec<_>>()
        .join(", ")
}

/// The names of every role the project can seat, built in and from records.
pub fn role_names(s: &hive_store::Store, project: &str) -> String {
    roles(s, project)
        .iter()
        .map(|r| r.name.as_str())
        .collect::<Vec<_>>()
        .join(", ")
}

pub fn get(s: &hive_store::Store, id: &str) -> Result<Lead> {
    let conn = s.conn()?;
    get_on(&conn, id)
}

fn get_on(conn: &rusqlite::Connection, id: &str) -> Result<Lead> {
    conn.query_row(
        &format!("SELECT {COLS} FROM leads WHERE id = ?"),
        [id],
        scan,
    )
    .optional()?
    .ok_or_else(|| {
        input(
            2,
            format!("No lead {id:?}"),
            "the id is not in this store",
            "hive lead list",
        )
    })
}

/// The live (active or paused) lead for a role in a project, if one is
/// seated.
pub fn for_role(s: &hive_store::Store, project: &str, role: &str) -> Result<Option<Lead>> {
    let conn = s.conn()?;
    Ok(conn
        .query_row(
            &format!(
                "SELECT {COLS} FROM leads WHERE project = ? AND role = ? AND status != 'ended' ORDER BY created_at DESC LIMIT 1"
            ),
            params![project, role],
            scan,
        )
        .optional()?)
}

/// The live lead that runs as `agent`, if any.
pub fn for_agent(s: &hive_store::Store, agent: &str) -> Result<Option<Lead>> {
    let conn = s.conn()?;
    Ok(conn
        .query_row(
            &format!(
                "SELECT {COLS} FROM leads WHERE agent = ? AND status != 'ended' ORDER BY created_at DESC LIMIT 1"
            ),
            [agent],
            scan,
        )
        .optional()?)
}

pub fn list(s: &hive_store::Store, project: &str, status: &str) -> Result<Vec<Lead>> {
    crate::tasks::known_status(status, LEAD_STATUSES, "hive lead list --status active")?;
    let mut q = format!("SELECT {COLS} FROM leads WHERE 1=1");
    let mut args = Vec::new();
    if !project.is_empty() {
        q.push_str(" AND project = ?");
        args.push(project.to_string());
    }
    if !status.is_empty() {
        q.push_str(" AND status = ?");
        args.push(status.to_string());
    }
    q.push_str(
        " ORDER BY CASE status WHEN 'active' THEN 0 WHEN 'paused' THEN 1 ELSE 2 END, project, role, id",
    );
    let conn = s.conn()?;
    let mut stmt = conn.prepare(&q)?;
    let refs = args.iter().map(String::as_str).collect::<Vec<_>>();
    Ok(stmt
        .query_map(rusqlite::params_from_iter(refs), scan)?
        .collect::<rusqlite::Result<Vec<_>>>()?)
}

/// The jobs a lead's sittings queued, newest first.
pub fn jobs(s: &hive_store::Store, lead: &Lead) -> Result<Vec<crate::tasks::Job>> {
    let conn = s.conn()?;
    let mut stmt = conn.prepare(&format!(
        "SELECT {} FROM jobs WHERE source LIKE ? ORDER BY created_at DESC",
        crate::tasks::JOB_COLS
    ))?;
    Ok(stmt
        .query_map(
            [format!("{}%", lead.source_prefix())],
            crate::tasks::scan_job,
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?)
}

fn owned_by(lead: &Lead, author: &str) -> Result<()> {
    if author.is_empty() {
        return Err(input(
            2,
            "An author is needed",
            "changes to a lead record who made them",
            "pass --agent NAME or set HIVE_AGENT",
        ));
    }
    if author != lead.created_by && author != hive_store::HUMAN_AGENT {
        return Err(input(
            2,
            format!("Lead {} was seated by {}", lead.id, lead.created_by),
            "only who seated a lead, or the owner, changes it",
            format!(
                "post a question for {} on the board, or ask the owner",
                lead.created_by
            ),
        ));
    }
    Ok(())
}

fn set_status(
    s: &hive_store::Store,
    id: &str,
    status: &str,
    note: &str,
    resume_at: &str,
    author: &str,
    action: &str,
) -> Result<Lead> {
    let tx = s.begin()?;
    let lead = get_on(&tx, id)?;
    owned_by(&lead, author)?;
    if lead.status == "ended" {
        return Err(input(
            2,
            format!("Lead {id} has ended"),
            "an ended lead stays in the list for its history and never sits again",
            format!(
                "hive lead add --project {} --role {} for a new one",
                lead.project, lead.role
            ),
        ));
    }
    if lead.status == status && lead.resume_at == resume_at {
        return Ok(lead);
    }
    let now = s.now();
    tx.execute(
        "UPDATE leads SET status = ?, note = ?, resume_at = ?, updated_at = ? WHERE id = ?",
        params![status, clean(note), resume_at, now, id],
    )?;
    tx.event(
        author,
        action,
        id,
        hive_store::Detail::json(json!({
            "project": lead.project,
            "role": lead.role,
            "agent": lead.agent,
            "note": clean(note),
            "resume_at": resume_at,
        }))?,
    )?;
    tx.commit()?;
    get(s, id)
}

/// Pauses a lead: it keeps its seat and sits again after `resume`.
pub fn pause(s: &hive_store::Store, id: &str, note: &str, author: &str) -> Result<Lead> {
    set_status(s, id, "paused", note, "", author, "lead.paused")
}

/// The permission to resume at this instant is part of the pause itself.
/// Keep `next_at` intact: a queued sitting may be waiting ahead of it.
pub fn pause_until(
    s: &hive_store::Store,
    id: &str,
    note: &str,
    until: &str,
    author: &str,
) -> Result<Lead> {
    let now = chrono::DateTime::parse_from_rfc3339(&s.now())?;
    let deadline = chrono::DateTime::parse_from_rfc3339(until.trim())
        .ok()
        .filter(|t| *t > now && t.timestamp_subsec_nanos() == 0)
        .ok_or_else(|| {
            input(
                2,
                format!("Invalid lead restart time: {until:?}"),
                "use a future date and time with a time zone, to the second",
                "hive lead pause LEAD-NNN --until 2030-01-02T07:30:00+01:00",
            )
        })?
        .to_utc()
        .to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    set_status(s, id, "paused", note, &deadline, author, "lead.paused")
}

/// The next pause expiry can wake an otherwise idle runner.
pub fn next_resume(s: &hive_store::Store) -> Result<Option<String>> {
    Ok(s.conn()?.query_row(
        "SELECT MIN(resume_at) FROM leads WHERE status = 'paused' AND resume_at != ''",
        [],
        |row| row.get(0),
    )?)
}

/// Release only deadlines still in force. The common case takes no write
/// lock; the conditional update protects a later pause, resume or end and
/// makes two runners observing the same deadline harmless.
pub fn resume_due(s: &hive_store::Store, actor: &str) -> Result<Vec<String>> {
    let now = chrono::DateTime::parse_from_rfc3339(&s.now())?
        .to_utc()
        .to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let due = {
        let conn = s.conn()?;
        let mut stmt = conn.prepare(
            "SELECT id, project, role, agent, resume_at FROM leads
             WHERE status = 'paused' AND resume_at != '' AND resume_at <= ? ORDER BY id",
        )?;
        stmt.query_map([&now], |r| {
            Ok([
                r.get::<_, String>(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
            ])
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?
    };
    let mut resumed = Vec::new();
    if due.is_empty() {
        return Ok(resumed);
    }
    let tx = s.begin()?;
    for [id, project, role, agent, deadline] in due {
        if tx.execute(
            "UPDATE leads SET status = 'active', note = '', resume_at = '', updated_at = ?
             WHERE id = ? AND status = 'paused' AND resume_at = ?",
            params![now, id, deadline],
        )? == 0
        {
            continue;
        }
        tx.event(
            actor,
            "lead.resumed",
            &id,
            hive_store::Detail::json(json!({
                "project": project, "role": role, "agent": agent,
                "resume_at": deadline, "note": "pause expired",
            }))?,
        )?;
        resumed.push(id);
    }
    tx.commit()?;
    Ok(resumed)
}

pub fn resume(s: &hive_store::Store, id: &str, author: &str) -> Result<Lead> {
    set_status(s, id, "active", "", "", author, "lead.resumed")
}

/// Ends a lead for good; its history and its agent's posts stay. Sittings
/// still queued or waiting are cancelled; one that is running finishes.
pub fn end(s: &hive_store::Store, id: &str, note: &str, author: &str) -> Result<Lead> {
    let lead = set_status(s, id, "ended", note, "", author, "lead.ended")?;
    let queued: Vec<String> = {
        let conn = s.conn()?;
        let mut stmt = conn.prepare(
            "SELECT id FROM jobs WHERE kind = 'lead' AND source LIKE ? AND status IN ('queued', 'waiting', 'blocked') ORDER BY id",
        )?;
        stmt.query_map([format!("{}%", lead.source_prefix())], |r| r.get(0))?
            .collect::<rusqlite::Result<Vec<String>>>()?
    };
    // Every sitting gets its try; one that could not be cancelled is said,
    // never left in the queue without a word.
    let mut stuck: Vec<String> = Vec::new();
    for job in queued {
        if let Err(e) = hive_board::finish_job(
            s,
            &job,
            author,
            "cancelled",
            &format!("lead {} ended", lead.id),
            "",
            None,
        ) {
            stuck.push(format!("{job} ({e:#})"));
        }
    }
    if !stuck.is_empty() {
        let first = stuck[0].split(' ').next().unwrap_or_default().to_string();
        return Err(input(
            1,
            format!(
                "Lead {} has ended, but its queued sitting {} could not be cancelled",
                lead.id,
                stuck.join(", ")
            ),
            "a sitting left in the queue would still run for the ended lead",
            format!("hive job finish {first} cancelled"),
        ));
    }
    Ok(lead)
}

/// Makes the lead due now; the daemon queues its sitting on the next tick.
pub fn run_now(s: &hive_store::Store, id: &str, author: &str) -> Result<Lead> {
    let lead = get(s, id)?;
    owned_by(&lead, author)?;
    if lead.status != "active" {
        return Err(input(
            2,
            format!("Lead {id} is {}", lead.status),
            "only an active lead sits",
            format!("hive lead resume {id}"),
        ));
    }
    let now = s.now();
    let tx = s.begin()?;
    tx.execute(
        "UPDATE leads SET next_at = ?, updated_at = ? WHERE id = ?",
        params![now, now, id],
    )?;
    tx.event(
        author,
        "lead.run",
        id,
        hive_store::Detail::json(json!({"project": lead.project, "role": lead.role}))?,
    )?;
    tx.commit()?;
    get(s, id)
}

/// The active leads whose `next_at` has passed.
pub fn due(s: &hive_store::Store, project: &str, now: &str) -> Result<Vec<Lead>> {
    let conn = s.conn()?;
    let mut stmt = conn.prepare(&format!(
        "SELECT {COLS} FROM leads WHERE project = ? AND status = 'active' AND next_at <= ? ORDER BY next_at, id"
    ))?;
    Ok(stmt
        .query_map(params![project, now], scan)?
        .collect::<rusqlite::Result<Vec<_>>>()?)
}

/// Records that a sitting was queued as `job` and moves `next_at` one
/// cadence past `now`.
pub fn fired(s: &hive_store::Store, id: &str, job: &str, now: &str) -> Result<Lead> {
    let lead = get(s, id)?;
    let next = advance(&lead.next_at, i64::from(lead.every_minutes), now)?;
    let conn = s.conn()?;
    conn.execute(
        "UPDATE leads SET next_at = ?, last_at = ?, last_job = ?, runs = runs + 1, updated_at = ? WHERE id = ?",
        params![next, now, job, now, id],
    )?;
    get(s, id)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TestStore {
        _home: tempfile::TempDir,
        store: hive_store::Store,
    }

    impl std::ops::Deref for TestStore {
        type Target = hive_store::Store;
        fn deref(&self) -> &hive_store::Store {
            &self.store
        }
    }

    fn store() -> TestStore {
        // A worker's HIVE_JOB makes `worker_guard` refuse to create a store;
        // clear it as crate::tests::new_store does so the order tests run in
        // (or the verify hook's environment) cannot fail this one.
        let _guard = hive_testutil::env_lock();
        unsafe {
            std::env::set_var("HIVE_JOB", "");
        }
        let home = tempfile::tempdir().unwrap();
        let s = hive_store::Store::open(hive_store::Options {
            home: home.path().display().to_string(),
            create: true,
            now: "2026-09-06T21:00:00Z".into(),
            ..hive_store::Options::default()
        })
        .unwrap();
        s.conn()
            .unwrap()
            .execute(
                "INSERT INTO projects (slug, name, path, added_at) VALUES ('demo', 'Demo', ?, ?)",
                params![home.path().join("demo").display().to_string(), s.now()],
            )
            .unwrap();
        TestStore {
            _home: home,
            store: s,
        }
    }

    fn seat(s: &hive_store::Store, role: &str) -> Lead {
        add(
            s,
            LeadInput {
                project: "demo".into(),
                role: role.into(),
                author: hive_store::HUMAN_AGENT.into(),
                ..Default::default()
            },
        )
        .unwrap()
    }

    #[test]
    fn the_registry_is_the_thirteen_builtins_in_order() {
        let s = store();
        let specs = roles(&s, "demo");
        assert_eq!(specs.len(), 13);
        assert_eq!(
            specs.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(),
            BUILTIN_ROLES.iter().map(|r| r.name).collect::<Vec<_>>()
        );
        assert!(specs.iter().all(|r| r.source == RoleSource::Builtin));
        // Every built-in section opens as a concern and names its gaps by
        // signals a record could name too.
        for r in &specs {
            assert!(r.section.starts_with("## Your concern: "), "{}", r.name);
            for g in &r.gaps {
                assert_eq!(GapRule::named(g.name()).as_ref(), Some(g), "{}", r.name);
            }
        }
        assert_eq!(GapRule::named("sql"), None);
        assert_eq!(GapRule::named("nope"), None);
        let rsi = spec_of(&s, "demo", "rsi").unwrap();
        assert_eq!(rsi.model_class, "worker");
        assert!(rsi.section.contains("{archive_rule}"));
        assert_eq!(
            specs
                .iter()
                .filter(|r| r.away_seatable)
                .map(|r| r.name.as_str())
                .collect::<Vec<_>>(),
            vec!["security"]
        );
        assert_eq!(spec_of(&s, "demo", "content"), None);
        assert_eq!(role_names(&s, "demo"), builtin_names());
        // Code quality took the tidy-up seat's place in the list.
        assert_eq!(
            spec_of(&s, "demo", "quality").unwrap().title,
            "Code quality lead"
        );
        assert_eq!(spec_of(&s, "demo", "tidy"), None);
        for (old, new, _) in RENAMED_ROLES {
            assert!(
                builtin(old).is_none() && builtin(new).is_some(),
                "{old} -> {new}"
            );
        }
    }

    fn put_role(
        s: &hive_store::Store,
        project: &str,
        slug: &str,
        origin: &str,
        status: &str,
        body: &str,
    ) -> String {
        let id = format!("ROLE-{slug}-{project}");
        s.put_record(
            hive_store::Record {
                id: id.clone(),
                project: project.into(),
                kind: "role".into(),
                slug: slug.into(),
                title: format!("{slug} record"),
                status: status.into(),
                origin: origin.into(),
                ..Default::default()
            },
            Default::default(),
            body,
            hive_store::HUMAN_AGENT,
            "",
        )
        .unwrap();
        id
    }

    const CONTENT_RECORD: &str = r#"---
title: Content lead
about: keeps the blog fed # and the archive tidy
every: 1w
model_class: light
away_seatable: true
gaps:
  stale: stale-lockfile
  failed:
    signal: sql
    query: SELECT COUNT(*) FROM jobs WHERE project = ?1 AND status = 'failed'
    threshold: 3
    why: "{n} jobs failed"
---
## Your concern: {role}

Feed the blog of {slug}.
"#;

    #[test]
    fn a_role_record_joins_the_registry_and_seats_a_lead() {
        let s = store();
        put_role(&s, "demo", "content", "store", "Active", CONTENT_RECORD);
        // A record whose slug is not a role word is not a role.
        put_role(
            &s,
            "demo",
            "content-lead",
            "store",
            "",
            "Twin of the project lead.\n",
        );
        let specs = roles(&s, "demo");
        assert_eq!(specs.len(), 14);
        let c = specs.last().unwrap();
        assert_eq!(c.name, "content");
        assert_eq!(c.source, RoleSource::Store);
        assert_eq!(c.title, "Content lead");
        assert_eq!(c.about, "keeps the blog fed");
        assert_eq!(c.every, "1w");
        assert_eq!(c.model_class, "light");
        assert!(c.away_seatable);
        assert_eq!(c.gaps.len(), 2);
        assert!(c.gaps.contains(&GapRule::StaleLockfile));
        assert!(c.gaps.contains(&GapRule::Sql {
            query: "SELECT COUNT(*) FROM jobs WHERE project = ?1 AND status = 'failed'".into(),
            threshold: 3,
            why: "{n} jobs failed".into(),
        }));
        assert_eq!(
            c.section,
            "## Your concern: {role}\n\nFeed the blog of {slug}.\n\n"
        );
        assert!(role_names(&s, "demo").ends_with(", content"));
        assert_eq!(spec_of(&s, "other", "content"), None);

        let l = seat(&s, "content");
        assert_eq!(l.agent, "demo-lead-content");
        assert_eq!(l.title, "Content lead");
        assert_eq!(l.every(), "1w");
        assert!(l.brief.is_empty());
    }

    #[test]
    fn a_role_record_of_a_builtin_name_overlays_only_what_it_says() {
        let s = store();
        put_role(
            &s,
            "demo",
            "docs",
            "store",
            "",
            "Write the docs of {slug} in plain words.\n",
        );
        let specs = roles(&s, "demo");
        assert_eq!(specs.len(), 13);
        let docs = &specs[1];
        let builtin_docs = builtin("docs").unwrap();
        assert_eq!(docs.name, "docs");
        assert_eq!(docs.source, RoleSource::Store);
        assert_eq!(docs.title, builtin_docs.title);
        assert_eq!(docs.about, builtin_docs.about);
        assert_eq!(docs.every, builtin_docs.every);
        assert_eq!(docs.gaps, builtin_docs.gaps.to_vec());
        assert_eq!(docs.section, "Write the docs of {slug} in plain words.\n\n");
    }

    #[test]
    fn a_repository_role_record_cannot_widen_the_daemon() {
        let s = store();
        put_role(
            &s,
            "demo",
            "content",
            "markdown:.hive/agents/content.md#role@abc1234",
            "",
            "---\n\
every: 30m\n\
model_class: worker\n\
away_seatable: true\n\
gaps: [stale-lockfile, {signal: sql, query: SELECT 1, threshold: 1}, nope]\n\
---\n\
Repository words.\n",
        );
        let c = spec_of(&s, "demo", "content").unwrap();
        assert_eq!(c.model_class, "");
        assert!(!c.away_seatable);
        assert_eq!(c.gaps, vec![GapRule::StaleLockfile]);
        assert_eq!(c.every, "1d", "under MIN_EVERY the cadence stays default");
        assert_eq!(c.title, "content record");
        assert_eq!(c.section, "Repository words.\n\n");

        // The same name made in the store wins over the repository's file.
        s.put_record(
            hive_store::Record {
                id: "ROLE-content-demo-store".into(),
                project: "demo".into(),
                kind: "role".into(),
                slug: "content".into(),
                title: "Content".into(),
                ..Default::default()
            },
            Default::default(),
            CONTENT_RECORD,
            hive_store::HUMAN_AGENT,
            "",
        )
        .unwrap();
        let c = spec_of(&s, "demo", "content").unwrap();
        assert_eq!(c.model_class, "light");
        assert_eq!(c.title, "Content lead");
    }

    #[test]
    fn a_retired_role_record_leaves_the_registry() {
        let s = store();
        let id = put_role(&s, "demo", "content", "store", "Retired", CONTENT_RECORD);
        assert_eq!(spec_of(&s, "demo", "content"), None);
        s.set_record_status(&id, "Active", hive_store::HUMAN_AGENT)
            .unwrap();
        assert!(spec_of(&s, "demo", "content").is_some());
    }

    #[test]
    fn a_commons_role_record_is_shared_and_the_project_wins() {
        let s = store();
        put_role(
            &s,
            hive_store::COMMONS_SLUG,
            "content",
            "store",
            "",
            "---\ntitle: Commons content\n---\nShared words.\n",
        );
        assert_eq!(
            spec_of(&s, "demo", "content").unwrap().title,
            "Commons content"
        );
        put_role(
            &s,
            "demo",
            "content",
            "store",
            "",
            "---\ntitle: Demo content\n---\nOwn words.\n",
        );
        let c = spec_of(&s, "demo", "content").unwrap();
        assert_eq!(c.title, "Demo content");
        assert_eq!(c.section, "Own words.\n\n");
        assert_eq!(roles(&s, "demo").len(), 14);
    }

    #[test]
    fn role_block_reads_the_leading_block_only() {
        let (map, rest) = role_block(
            "---\n# a comment\nrole: content\nevery: \"1w\" # quoted\nn: 3\nflag: true\n\
list: [a, 'b c', 2]\nnested:\n  one: 1\n  deep:\n    - x\n    - y\n---\nBody {slug}\n",
        );
        assert_eq!(map["role"], "content");
        assert_eq!(map["every"], "1w");
        assert_eq!(map["n"], 3);
        assert_eq!(map["flag"], true);
        assert_eq!(map["list"], serde_json::json!(["a", "b c", 2]));
        assert_eq!(
            map["nested"],
            serde_json::json!({"one": 1, "deep": ["x", "y"]})
        );
        assert_eq!(rest, "Body {slug}\n");

        let plain = "## Your concern: {role}\n\nNo block here.\n";
        let (map, rest) = role_block(plain);
        assert!(map.is_empty());
        assert_eq!(rest, plain);

        let open = "---\ntitle: never closed\nBody\n";
        let (map, rest) = role_block(open);
        assert!(map.is_empty());
        assert_eq!(rest, open);
    }

    #[test]
    fn builtin_role_brings_title_and_cadence() {
        let s = store();
        let l = seat(&s, "rsi");
        assert_eq!(l.id, "LEAD-001");
        assert_eq!(l.agent, "demo-lead-rsi");
        assert_eq!(l.title, "RSI lead");
        assert_eq!(l.every(), "1d");
        assert_eq!(l.status, "active");
        assert!(
            l.brief.is_empty(),
            "built-in brief is looked up at run time"
        );
        let m = seat(&s, "monitor");
        assert_eq!(m.every(), "6h");
    }

    #[test]
    fn custom_role_needs_title_and_brief() {
        let s = store();
        let err = add(
            &s,
            LeadInput {
                project: "demo".into(),
                role: "content".into(),
                author: "owner".into(),
                ..Default::default()
            },
        )
        .unwrap_err()
        .to_string();
        assert!(err.contains("needs a title"), "{err}");
        let l = add(
            &s,
            LeadInput {
                project: "demo".into(),
                role: "Content".into(),
                title: "Content lead".into(),
                brief: "Write one post a week.".into(),
                every: "1w".into(),
                author: "owner".into(),
            },
        )
        .unwrap();
        assert_eq!(l.role, "content");
        assert_eq!(l.every(), "1w");
        for bad in ["", "x", "-rsi", "two words", "a--b", "UPPER-", "trailing-"] {
            assert!(check_role(bad).is_err(), "{bad:?}");
        }
        assert_eq!(check_role(" Docs ").unwrap(), "docs");
    }

    #[test]
    fn one_live_lead_per_role() {
        let s = store();
        let first = seat(&s, "docs");
        let err = add(
            &s,
            LeadInput {
                project: "demo".into(),
                role: "docs".into(),
                author: "owner".into(),
                ..Default::default()
            },
        )
        .unwrap_err()
        .to_string();
        assert!(err.contains("already has a docs lead: LEAD-001"), "{err}");
        end(&s, &first.id, "done", hive_store::HUMAN_AGENT).unwrap();
        let again = seat(&s, "docs");
        assert_eq!(again.id, "LEAD-002");
        assert_eq!(
            for_role(&s, "demo", "docs").unwrap().unwrap().id,
            "LEAD-002"
        );
        assert_eq!(
            for_agent(&s, "demo-lead-docs").unwrap().unwrap().id,
            "LEAD-002"
        );
        assert!(for_agent(&s, "demo-lead").unwrap().is_none());
    }

    #[test]
    fn timed_pause_survives_restart_and_resumes_once_at_the_deadline() {
        let s = store();
        let owner = hive_store::HUMAN_AGENT;
        let lead = seat(&s, "docs");
        let until = "2026-09-07T07:30:00+02:00";
        assert!(pause_until(&s, &lead.id, "", until, "worker").is_err());
        assert!(pause_until(&s, &lead.id, "", &s.now(), owner).is_err());
        assert_eq!(get(&s, &lead.id).unwrap(), lead);
        let hold = pause_until(&s, &lead.id, "freeze", until, owner).unwrap();
        assert_eq!(hold.resume_at, "2026-09-07T05:30:00Z");
        assert!(resume(&s, &lead.id, "worker").is_err());
        assert!(resume_due(&s, "daemon").unwrap().is_empty());
        assert_eq!(next_resume(&s).unwrap(), Some(hold.resume_at.clone()));
        let early = hive_store::Store::open(hive_store::Options {
            home: s.home.clone(),
            now: "2026-09-07T07:29:59+02:00".into(),
            ..Default::default()
        })
        .unwrap();
        assert!(resume_due(&early, "daemon").unwrap().is_empty());
        let later = hive_store::Store::open(hive_store::Options {
            home: s.home.clone(),
            now: hold.resume_at,
            ..Default::default()
        })
        .unwrap();
        assert_eq!(
            resume_due(&later, "daemon").unwrap(),
            std::slice::from_ref(&lead.id)
        );
        assert!(resume_due(&later, "daemon").unwrap().is_empty());
        assert_eq!(next_resume(&later).unwrap(), None);
        let active = get(&later, &lead.id).unwrap();
        assert_eq!(active.status, "active");
        assert_eq!(active.next_at, lead.next_at);
        assert!(active.note.is_empty() && active.resume_at.is_empty());
        let events: i64 = later.conn().unwrap().query_row(
            "SELECT COUNT(*) FROM events WHERE action = 'lead.resumed' AND subject = ? AND actor = 'daemon'",
            [&lead.id], |r| r.get(0),
        ).unwrap();
        assert_eq!(events, 1);
    }

    #[test]
    fn later_decisions_supersede_a_timed_pause() {
        let s = store();
        let owner = hive_store::HUMAN_AGENT;
        let [extended, held, resumed, ended] = ["docs", "tests", "monitor", "rsi"].map(|role| {
            let lead = seat(&s, role);
            pause_until(&s, &lead.id, "", "2026-09-06T22:00:00Z", owner).unwrap();
            lead.id
        });
        pause_until(&s, &extended, "extra time", "2026-09-08T00:00:00Z", owner).unwrap();
        pause(&s, &held, "until further notice", owner).unwrap();
        resume(&s, &resumed, owner).unwrap();
        end(&s, &ended, "finished", owner).unwrap();
        let later = hive_store::Store::open(hive_store::Options {
            home: s.home.clone(),
            now: "2026-09-07T00:00:00Z".into(),
            ..Default::default()
        })
        .unwrap();
        assert!(resume_due(&later, "daemon").unwrap().is_empty());
        assert_eq!(
            next_resume(&later).unwrap().as_deref(),
            Some("2026-09-08T00:00:00Z")
        );
        for (id, status) in [(&held, "paused"), (&resumed, "active"), (&ended, "ended")] {
            let lead = get(&later, id).unwrap();
            assert_eq!(lead.status, status);
            assert!(lead.resume_at.is_empty());
        }
        assert_eq!(get(&later, &held).unwrap().note, "until further notice");
    }

    #[test]
    fn cadence_floor_and_status_changes() {
        let s = store();
        let err = add(
            &s,
            LeadInput {
                project: "demo".into(),
                role: "monitor".into(),
                every: "30m".into(),
                author: "owner".into(),
                ..Default::default()
            },
        )
        .unwrap_err()
        .to_string();
        assert!(err.contains("shorter than the 1h floor"), "{err}");
        let l = seat(&s, "security");
        let p = pause(&s, &l.id, "holiday", hive_store::HUMAN_AGENT).unwrap();
        assert_eq!((p.status.as_str(), p.note.as_str()), ("paused", "holiday"));
        assert!(
            pause(&s, &l.id, "x", "stranger").is_err(),
            "only the seater or the owner"
        );
        let r = resume(&s, &l.id, hive_store::HUMAN_AGENT).unwrap();
        assert_eq!(r.status, "active");
        let e = end(&s, &l.id, "", hive_store::HUMAN_AGENT).unwrap();
        assert_eq!(e.status, "ended");
        assert!(resume(&s, &l.id, hive_store::HUMAN_AGENT).is_err());
        assert_eq!(list(&s, "demo", "ended").unwrap().len(), 1);
    }

    fn queue_sitting(s: &hive_store::Store, l: &Lead, id: &str) {
        s.conn()
            .unwrap()
            .execute(
                "INSERT INTO jobs (id, project, kind, title, source, status, created_at) VALUES (?, 'demo', 'lead', 'Sit', ?, 'queued', ?)",
                params![id, l.source("20260101T000000Z"), s.now()],
            )
            .unwrap();
    }

    fn job_status(s: &hive_store::Store, id: &str) -> String {
        s.conn()
            .unwrap()
            .query_row("SELECT status FROM jobs WHERE id = ?", [id], |r| r.get(0))
            .unwrap()
    }

    #[test]
    fn end_cancels_queued_sittings() {
        let s = store();
        let l = seat(&s, "docs");
        queue_sitting(&s, &l, "J-1");
        queue_sitting(&s, &l, "J-2");
        s.conn().unwrap().execute(
            "UPDATE jobs SET status = 'waiting', wait_until = '2099-01-01T00:00:00Z' WHERE id = 'J-2'",
            [],
        ).unwrap();
        let e = end(&s, &l.id, "", hive_store::HUMAN_AGENT).unwrap();
        assert_eq!(e.status, "ended");
        assert_eq!(job_status(&s, "J-1"), "cancelled");
        assert_eq!(job_status(&s, "J-2"), "cancelled");
        assert!(
            jobs(&s, &l)
                .unwrap()
                .iter()
                .all(|j| j.wait_until.is_empty())
        );
    }

    #[test]
    fn end_says_when_a_queued_sitting_could_not_be_cancelled() {
        let s = store();
        let l = seat(&s, "docs");
        queue_sitting(&s, &l, "J-1");
        s.conn()
            .unwrap()
            .execute_batch(
                "CREATE TRIGGER no_cancel BEFORE UPDATE OF status ON jobs \
                 WHEN NEW.status = 'cancelled' BEGIN SELECT RAISE(ABORT, 'jobs table is locked'); END;",
            )
            .unwrap();
        let err = end(&s, &l.id, "", hive_store::HUMAN_AGENT)
            .unwrap_err()
            .to_string();
        assert!(err.contains("could not be cancelled"), "{err}");
        assert!(err.contains("J-1"), "{err}");
        // The lead itself has ended; only the sitting is left to cancel.
        assert_eq!(get(&s, &l.id).unwrap().status, "ended");
        assert_eq!(job_status(&s, "J-1"), "queued");
    }

    #[test]
    fn due_and_fired_advance_the_clock() {
        let s = store();
        let l = seat(&s, "rsi");
        // A fresh seat is due at once: its first sitting is the next tick's.
        let d = due(&s, "demo", &s.now()).unwrap();
        assert_eq!(d.len(), 1);
        let after = fired(&s, &l.id, "JOB-0", &s.now()).unwrap();
        assert!(after.next_at > s.now());
        assert!(due(&s, "demo", &s.now()).unwrap().is_empty());
        let l = run_now(&s, &l.id, hive_store::HUMAN_AGENT).unwrap();
        let d = due(&s, "demo", &s.now()).unwrap();
        assert_eq!(d.len(), 1);
        let after = fired(&s, &l.id, "JOB-1", &s.now()).unwrap();
        assert_eq!(after.runs, 2);
        assert_eq!(after.last_job, "JOB-1");
        assert!(after.next_at > s.now());
        assert!(due(&s, "demo", &s.now()).unwrap().is_empty());
        assert_eq!(
            l.source("20260101T000000Z"),
            "lead-role:demo:rsi:20260101T000000Z"
        );
        assert_eq!(split_source("lead-role:demo:rsi:x"), Some(("demo", "rsi")));
        assert_eq!(split_source("lead-idle:demo:x"), None);
        assert_eq!(split_agent("demo-lead-rsi"), Some(("demo", "rsi")));
        assert_eq!(split_agent("demo-lead"), None);
    }

    /// A seat as a store made before the rename holds it: role `tidy`, the
    /// old built-in title, the old agent name.
    fn seat_old_tidy(s: &hive_store::Store, title: &str) -> Lead {
        s.conn()
            .unwrap()
            .execute(
                "INSERT INTO leads (id, project, role, agent, title, brief, every_minutes, status, next_at, runs, created_by, created_at, updated_at)
                 VALUES ('LEAD-001', 'demo', 'tidy', 'demo-lead-tidy', ?, '', 10080, 'active', ?, 5, 'human', ?, ?)",
                params![title, s.now(), s.now(), s.now()],
            )
            .unwrap();
        get(s, "LEAD-001").unwrap()
    }

    #[test]
    fn the_tidy_seat_is_carried_over_to_code_quality() {
        let s = store();
        let old = seat_old_tidy(&s, "Tidy-up lead");
        queue_sitting(&s, &old, "J-old");
        // A sitting of another role is not this seat's history.
        queue_sitting(&s, &seat(&s, "docs"), "J-docs");
        assert_eq!(spec_of(&s, "demo", "tidy"), None, "the word is retired");
        assert_eq!(renamed_to("tidy"), Some("quality"));
        assert_eq!(renamed_to("quality"), None);

        let carried = carry_renamed(&s, "demo", "daemon").unwrap();
        assert_eq!(carried.len(), 1);
        let l = &carried[0];
        assert_eq!(
            (l.id.as_str(), l.role.as_str(), l.title.as_str()),
            ("LEAD-001", "quality", "Code quality lead")
        );
        // The same agent, cadence and count: its posts and memory keep their name.
        assert_eq!(l.agent, "demo-lead-tidy");
        assert_eq!((l.every_minutes, l.runs), (10080, 5));
        assert_eq!(for_agent(&s, "demo-lead-tidy").unwrap().unwrap().id, l.id);
        assert!(for_role(&s, "demo", "tidy").unwrap().is_none());
        // Its sittings came with it, and only its own.
        let sittings = jobs(&s, l).unwrap();
        assert_eq!(
            sittings.iter().map(|j| j.id.as_str()).collect::<Vec<_>>(),
            ["J-old"]
        );
        let source = |id: &str| -> String {
            s.conn()
                .unwrap()
                .query_row("SELECT source FROM jobs WHERE id = ?", [id], |r| r.get(0))
                .unwrap()
        };
        assert_eq!(source("J-old"), "lead-role:demo:quality:20260101T000000Z");
        assert_eq!(source("J-docs"), "lead-role:demo:docs:20260101T000000Z");
        let events: i64 = s
            .conn()
            .unwrap()
            .query_row(
                "SELECT COUNT(*) FROM events WHERE action = 'lead.renamed' AND subject = 'LEAD-001'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(events, 1);
        // Once carried, a second pass finds nothing to do.
        assert!(carry_renamed(&s, "demo", "daemon").unwrap().is_empty());
        // The old word no longer seats; the refusal names the new one.
        let err = add(
            &s,
            LeadInput {
                project: "demo".into(),
                role: "tidy".into(),
                author: "owner".into(),
                ..Default::default()
            },
        )
        .unwrap_err()
        .to_string();
        assert!(
            err.contains("The tidy role is the quality role now"),
            "{err}"
        );
    }

    #[test]
    fn a_renamed_seat_keeps_a_title_the_owner_gave_it() {
        let s = store();
        seat_old_tidy(&s, "Cleanliness lead");
        let carried = carry_renamed(&s, "demo", "daemon").unwrap();
        assert_eq!(carried[0].role, "quality");
        assert_eq!(carried[0].title, "Cleanliness lead");
    }

    #[test]
    fn a_renamed_seat_stays_when_the_project_defines_the_old_word_or_seats_the_new() {
        // A role record of the project's own named `tidy` is still a role.
        let s = store();
        seat_old_tidy(&s, "Tidy-up lead");
        put_role(
            &s,
            "demo",
            "tidy",
            "store",
            "active",
            "---\ntitle: Tidy-up lead\n---\n## Your concern: tidiness\n\nKeep it tidy.\n",
        );
        assert!(spec_of(&s, "demo", "tidy").is_some());
        assert!(carry_renamed(&s, "demo", "daemon").unwrap().is_empty());
        assert_eq!(
            for_role(&s, "demo", "tidy").unwrap().unwrap().id,
            "LEAD-001"
        );

        // A live quality lead already owns the concern: two leads never share a role.
        let s = store();
        seat_old_tidy(&s, "Tidy-up lead");
        s.conn()
            .unwrap()
            .execute(
                "INSERT INTO leads (id, project, role, agent, title, every_minutes, status, next_at, created_by, created_at, updated_at)
                 VALUES ('LEAD-002', 'demo', 'quality', 'demo-lead-quality', 'Code quality lead', 10080, 'active', ?, 'human', ?, ?)",
                params![s.now(), s.now(), s.now()],
            )
            .unwrap();
        assert!(carry_renamed(&s, "demo", "daemon").unwrap().is_empty());
        assert_eq!(
            for_role(&s, "demo", "tidy").unwrap().unwrap().id,
            "LEAD-001"
        );
    }

    #[test]
    fn default_roles_follow_the_setting() {
        let s = store();
        assert_eq!(default_roles(&s), ["rsi", "tests"]);
        s.set_setting("human", "lead.default_roles", "tests, quality")
            .unwrap();
        assert_eq!(default_roles(&s), ["tests", "quality"]);
        s.set_setting("human", "lead.default_roles", "none")
            .unwrap();
        assert!(default_roles(&s).is_empty());
    }

    #[test]
    fn the_briefs_say_what_each_lead_is_for() {
        let section = |role: &str| builtin(role).unwrap().section;
        // Code quality: review first, a readable report, then one improvement.
        let q = section("quality");
        assert!(q.starts_with("## Your concern: code quality ({linter_text})"));
        for want in [
            "1. Review before you change anything",
            "the way a senior engineer reviews a pull request",
            "as the body of a `finding` on thread `quality/report-<YYYY-MM-DD>`",
            "a copy kept as `code-quality-report.md` in `$HIVE_ARTIFACTS`",
            "`Design | Readability | Duplication | Error handling | Dead code and lint`, each out of 5",
            "the last report's score beside it",
            "`Area | Finding | What it costs | Fix | Size (now, a job, the owner)`",
            "5. Improve it:",
            "one coherent improvement per sitting",
        ] {
            assert!(q.contains(want), "quality lacks {want:?}");
        }
        // Tests: use the system, judge the suite, say where testing stands.
        let t = section("tests");
        for want in [
            "2. Test the system, not only its tests",
            "4. Judge the suite as a whole",
            "which tests assert nothing or mock away the thing they test",
            "6. Say where testing stands",
        ] {
            assert!(t.contains(want), "tests lacks {want:?}");
        }
        // Performance: review the algorithms, report, invent, ask for the vote, build.
        let p = section("perf");
        for want in [
            "3. Review the algorithms, not only the numbers",
            "When nothing known fits the problem, design one",
            "as the body of a `finding` on thread `perf/report-<YYYY-MM-DD>`",
            "a copy kept as `performance-report.md` in `$HIVE_ARTIFACTS`",
            "`Path | What it does now | Measured (median of 3) | Cost as input grows | Proposed change | Expected gain | Risk`",
            "5. Ask for the vote before a change of algorithm is built",
            "hive post suggestion --project {slug} --area perf",
            "Signal: check:<a command that fails today and passes with the change",
            "or build it in this sitting under a claim on its thread",
        ] {
            assert!(p.contains(want), "perf lacks {want:?}");
        }
        // The numbered points of every rewritten section run 1..n with no gap.
        for role in ["quality", "tests", "perf", "rsi"] {
            let s = section(role);
            let mut n = 0;
            for line in s.lines() {
                if let Some((head, _)) = line.split_once(". ")
                    && let Ok(k) = head.parse::<usize>()
                {
                    n += 1;
                    assert_eq!(k, n, "{role}: point {k} follows {}", n - 1);
                }
            }
            assert!(n >= 5, "{role} has {n} points");
        }
    }
}
