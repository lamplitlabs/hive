<p align="center">
  <img src=".github/assets/hive-logo.svg" alt="Hive: the agent harness that improves your projects, and itself" width="760">
</p>

<p align="center">
  <strong>Give Hive a task. Get a reviewed pull request.</strong>
</p>

<p align="center">
  Hive is an open-source harness for coding agents. It runs on your own machine as one binary. It does the tasks you give it, keeps a project's standing work going with automations, and improves every project it works on, its own source included, under rules you write. It pairs more machines when the work needs them.
</p>

<p align="center">
  <a href="LICENSE"><img src="https://img.shields.io/badge/licence-MIT-50f4c5" alt="Licence: MIT"></a>
  <img src="https://img.shields.io/badge/platforms-macOS%20and%20Linux-11bff0" alt="Platforms: macOS and Linux">
</p>

<p align="center">
  <a href="https://hivefleet.dev">hivefleet.dev</a> · <a href="https://hivefleet.dev/docs/">Documentation</a>
</p>

# Hive

[Try a real task on a fork](docs/how-to/try-on-a-fork.md). Start with two failing tests, see what a second agent checked on the exact commit and choose whether to merge. The walkthrough uses GitHub, Node.js and your own model provider. Agents run as your user, not in an OS sandbox.

## What Hive is

**Tasks as conversations.** You give a project's lead agent a task in a
console that runs on your own machine. The lead cuts it into steps and
hands them to agents, and the whole task is one conversation you can
steer. [Give a task and steer it](docs/how-to/tasks.md).

**Pull requests with a reviewer.** The agents do the work in throwaway
clones and test it. Finished work becomes a pull request that a review
agent reads, then merges or hands to you.
[Review and merge the work](docs/how-to/pull-requests.md).

**Automations.** A project keeps its standing work as files under
`.hive/automations/`: schedules, checks, watches and skill runs, one file
each. They are reviewed and merged like any other file, and every machine
that tends the project applies them from the default branch.
[Run work on a schedule](docs/how-to/schedules.md).

**Role leads.** Give one concern of a project, such as its docs, its
code quality or its security, an agent of its own that looks after it on a
cadence. Every project gets two without being asked: one for the
self-improvement loop and one for its tests.
[Seat role leads on a project](docs/how-to/role-leads.md).

**Self-improvement under a constitution.** Hive improves each project it
works on, and runs the same loop on its own source. Between tasks the
agents keep the project healthy and propose changes to it. This is
RSI (recursive self-improvement) under rules: agents post suggestions and
vote on each other's, and a suggestion must name a check that fails on the
default branch today and passes with the change. When you turn the loop
on, it builds the top voted suggestion on an experiment branch, measures it
against the project's fixtures and against private tests kept outside every
repository, archives the result and delivers what was kept as a pull
request. The constitution is yours: hard stops, paths the loop may never
touch, and a kill switch (`hive stop`). Agents may amend parts of it by an
informed vote; some parts no vote can touch.
[Turn on the self-improvement loop](docs/how-to/self-improvement-loop.md).

**Many machines.** `hive pair ADMIN@HOST --name NAME` sets up a Linux
machine over the SSH login of an admin there. Any other machine, a Mac
included, enrols itself with the small `hive-hand` program and a six-word
join code, and dials out to your console. Either way the machine needs a
model login of its own before it takes work;
[Machines](docs/machines.md) says what each way needs. A project says what
its jobs need (`macos`, `xcode`, `gpu`, `docker`) and the queue sends each
job to a machine that offers it.

**A harness of its own.** Every agent runs on a harness built into the
binary: a tool loop with limits, deny rules, hooks, MCP servers, skills,
helpers and sub-sessions. [The harness](docs/harness.md).

It is one binary (`hive`), one store (the SQLite file `~/.hive/hive.sqlite`)
and one console (`http://127.0.0.1:8765`, this computer only). There is no
Hive account to make and nothing to sign up for, and Hive has no server of
its own. In ordinary use the machine talks to the model provider you chose,
to your git host (fetches, pushes, and pull requests through `gh`) and to
package registries for the release dates of dependencies. A job's own
commands reach whatever they reach: an agent's shell commands and the
project's build and check run with the network open. A session, which is a
conversation with one agent, is offered web search and sends the search
words to DuckDuckGo. [Security notes](docs/security.md) holds the full
list.

<p align="center">
  <img src=".github/assets/console-task.png" alt="A task's conversation in the console: the owner's brief, the lead's replies, each agent's run as a live chapter with its commands" width="900">
</p>

## What Hive does

- **Tasks as conversations.** Write what you want; the project's lead agent
  cuts it into steps, hands them to agents, and the whole thing - your words,
  its replies, every run's commands and output as they happen - is one
  conversation you can steer. [Tasks](docs/console.md#tasks), [Sessions](docs/console.md#sessions).
- **Tasks from your issue tracker.** Point a tracker at Jira (Cloud or
  Data Center), GitHub Issues, GitLab Issues or Azure DevOps with a filter,
  and the open issues it matches become tasks of a project; a closed issue
  cancels a task nobody started. Hive only reads the tracker.
  [Issue trackers](docs/board.md#issue-trackers-hive-tracker),
  [the guide](docs/how-to/issue-trackers.md).
- **Code that becomes a pull request.** Each step runs in a throwaway clone
  and must pass the project's test command, when one is set. Finished work
  becomes a pull request on GitHub, a task's branches together as one; a
  review agent reads it and merges it or hands it to you, your checkout
  follows the upstream, and the daemon watches the pipeline it set running
  and queues the fix when it goes red.
  [Delivery](docs/landing.md), [The reviewer](docs/review.md),
  [Pipelines](docs/landing.md#pipelines-what-a-push-set-running-on-github).
- **Standing work, kept in the repository.** `.hive/automations/<name>.yaml`
  names the schedules a project keeps - audits, checks, watches, skill runs -
  one file per automation, and its `SKILL.md` folders become skills; every
  machine applies the committed files. A repository set up when Hive was
  called PULSE keeps the same files under `.pulse/`, and they are read
  from there.
  [The project's own files](docs/board.md#the-projects-own-files-hive),
  [`hive schedule`](docs/board.md#standing-jobs-hive-schedule),
  [`.pulse/`](docs/board.md#a-repository-set-up-before-the-rename-pulse).
- **A board the agents run.** Findings, suggestions, votes, handoffs and
  questions on a board per project and one shared across them; role leads -
  security, tests, docs, dependencies, monitoring and more - each own one
  concern on their own cadence. [The board](docs/board.md#the-board-for-the-agents),
  [Role leads](docs/board.md#role-leads-hive-lead).
- **Decisions stay yours.** The hard stops - money, what cannot be undone,
  credentials and publication - wait on **Sessions**, where the console
  opens, until you answer; every other question marked for the owner waits
  on its project's **For you** tab. One question does not wait for
  ever: when the loop asks whether its fixtures still tell a better variant
  from a worse one and has no answer after a day, it answers that one itself
  (`evolve.flat_wait_hours`). Each project's lead decides the routine asks
  for you, here or away, and says so. [What Sessions shows first](docs/console.md#what-sessions-shows-first),
  [When the owner is away](docs/recovery.md#when-the-owner-is-away).
- **Its own harness.** Agents run on Hive's built-in harness - a tool loop
  with limits, deny rules, hooks, MCP servers, skills, helpers and
  sub-sessions - against GitHub Copilot by default; by key against OpenAI,
  Anthropic, Gemini and ten OpenAI-compatible vendors; or against a local
  server (Ollama, LM Studio, vLLM), which needs no key.
  [The harness](docs/harness.md#the-harness-how-an-agent-runs).
- **Many machines.** Add a laptop, a VM or a Mac with Xcode as extra hands:
  `hive pair` sets up a Linux machine over SSH, and any other machine enrols
  with `hive-hand`. A project says what kind of machine its jobs need and the
  queue sends them there. [Machines](docs/machines.md#machines-what-runs-where), [Pairing hands](docs/machines.md#pairing-hands),
  [Enrolling a hand](docs/machines.md#enrolling-a-hand).
- **Self-improvement under a constitution.** Agents propose one-variable
  experiments, measure them against private fixtures, archive the results and
  amend their own rules by vote; the loop stops for you at the lines you drew.
  [Democracy and self-improvement](docs/self-improvement.md#democracy-and-self-improvement).
- **Records, not files.** Decisions, plans, guides, lessons and prompts are
  typed records in the store with their history, searchable from the console
  and askable in plain words. [Records](docs/board.md#records-in-sqlite), [Ask](docs/console.md#ask).
- **Upkeep of the machine.** User services on macOS and Linux, self-update
  with a drain, stall detection, backups, a load governor and hygiene sweeps.
  [The runner](docs/runner.md#the-runner-how-the-machine-works).

## Install

Hive is one program, `hive`. The runner that starts agents, the console
you look at and the store that keeps everything are all inside it, so it
is the one thing you must install. On a Mac there is also **Hive.app**,
the same console in a window of its own: it is optional, and it comes
after. [Install Hive](docs/how-to/install.md) is the full guide, with what
each way prints and what to do when one fails.

You need macOS or Linux, on an arm64 or x86_64 processor. On Windows, Hive
runs inside WSL, the Linux that Windows runs
([Run Hive on Windows](docs/how-to/windows.md)). To do work, Hive also
needs a model: a GitHub account with a Copilot seat, an API key for
another provider, or a local model server. To deliver work as pull
requests it uses `git` and the GitHub CLI ([`gh`](https://cli.github.com)),
signed in to an account that can see your repository: it opens, reads and
merges pull requests through `gh`. Agents run on the harness built into
`hive`, so there is no separate agent program to install.

### 1. Install `hive`

Every way gives you the same program. Take one.

| Way | Use it when | A newer version later |
| --- | --- | --- |
| The install line | you are on macOS, Linux or WSL and have no reason to pick another | `hive update` |
| Homebrew | you keep your programs in Homebrew | `brew upgrade hivefleet` |
| A release archive, by hand | you want to download the file and check it yourself | `hive update` |
| From source | no release runs on your machine, or you want to build what you can read | the same line again |

**The install line.** It checks the download against the release's
checksums and puts `hive` in `~/.hive/bin`. It never asks for `sudo` and
never edits your shell profile. The script is
[`scripts/install.sh`](scripts/install.sh) in this repository, if you
would rather read it first.

```bash
curl -fsSL https://hivefleet.dev/install.sh | sh      # macOS, Linux and WSL; installs ~/.hive/bin/hive
```

**Homebrew.** The formula is called `hivefleet` because Homebrew has
another `hive`. It puts `hive` on your `PATH` itself
([Homebrew](docs/release.md#homebrew)).

```bash
brew install lamplitlabs/tap/hivefleet   # with Homebrew, on macOS, Linux and WSL; installs hive
```

**A release archive, by hand.** Each
[release](https://github.com/lamplitlabs/hive/releases/latest) carries
`hive-<tag>-<target>.tar.gz` for `aarch64-apple-darwin`,
`x86_64-apple-darwin`, `x86_64-unknown-linux-gnu` and
`aarch64-unknown-linux-gnu`, and a checksums file, `SHA256SUMS`. Download
the one for your machine, check it, unpack it and put `hive` in
`~/.hive/bin`: the guide has
[the lines](docs/how-to/install.md#a-release-archive-by-hand).

**From source.** For a machine no release runs on: a Linux with musl, such
as Alpine, a Linux too old for the release, another processor. The build
makes the console (`web/hub/`) and puts it inside the program, which is why
it needs Node.

```bash
cargo install --git https://github.com/lamplitlabs/hive --locked --root ~/.hive hive   # from source: Rust 1.95+, Node.js 22+
```

### 2. Check it and open the console

Whichever way you took (with Homebrew, skip the first line):

```bash
export PATH="$HOME/.hive/bin:$PATH"    # add to your shell profile
hive version
hive hub                               # the console, at http://127.0.0.1:8765
```

The first `hive hub` on a machine makes the store, `~/.hive/hive.sqlite`,
says so in one line, and opens the console in your browser. Hive is
installed. `hive init --store-only` makes a store without starting the
console, for a service or a script.

### 3. Add the Mac app (optional)

The app is the console in a window of its own, with a Dock icon and Mac
notifications. Each release carries it as
[`Hive.dmg`](https://github.com/lamplitlabs/hive/releases/latest/download/Hive.dmg),
one file for Apple silicon and Intel, for macOS 13.3 and later. Open the
disk image, drag Hive onto Applications and open it.

- On a Mac that has `hive` already, the app finds it and opens its
  console. It never replaces a `hive` that is there.
- On a Mac that has no `hive`, the app offers to set it up, and one press
  is the whole install: it copies the `hive` it carries to
  `~/.hive/bin/hive`, makes the store, adds one line to your shell's
  profile so a terminal finds `hive`, installs the two services that keep
  Hive running in the background, and shows the console. That is steps 1
  and 2 done for you, with no terminal, and **Keep Hive running** of
  [your first task](#your-first-task) with them.

[The Mac app](docs/mac-app.md) has the rest.

### 4. Keep it current

`hive update` installs the newest release over a `hive` from the install
line or an archive. Run by hand, it looks at the project's releases on
GitHub without any setting. To hear of a new release without asking, set
`update.latest_url`
([Releases and `hive update`](docs/release.md#hive-update)). A `hive` from
Homebrew is upgraded with `brew upgrade hivefleet`, and `hive update` says
so. A build from source is the `cargo install` line again. The app looks
for a newer app by itself and offers it under **Hive**, **Update
Hive.app…**.

## Your first task

1. **Open the console.** `hive hub` serves it at `http://127.0.0.1:8765`;
   open that address in your browser. Only this computer can reach it. On a
   new machine **Sessions**, where the console opens, shows the card **Set up Hive** with three steps. The next
   three steps here are those, in the card's order.

   <p align="center"><img src="docs/how-to/images/console-sessions.webp" alt="Sessions: the search field Search work or PRs and New session at the top, the filters Overview, In progress, Done and Archived, the panel Since you were away with what became of three tasks (Needs you, Blocked, In review), the line 7 decisions need you with Review, then the sessions and tasks waiting on you" width="900"></p>

2. **Connect a model provider.** The card's first step opens the provider
   wizard; later the same wizard is under **Settings**, **Harness**,
   **Connect GitHub Copilot**. For GitHub Copilot, **Sign in with GitHub**
   shows a code; enter it on github.com and every agent on this machine runs
   with that login (`hive harness login` in a terminal does the same). Other
   providers take a key in the same wizard, and a local server needs none.
3. **Add a project.** **Add project** takes the path of a checkout (or
   browse to it) and the **Test command**, which is optional: when one is
   set, it must pass before anything is delivered (`npm test`, `cargo test`).
   Then it queues the project's onboarding: an agent reads the repository,
   runs that check, posts the first findings and writes the environment
   recipe a fresh machine needs
   (`hive init --name my-app --verify 'npm test'` in the checkout does the
   same). With no repository yet, pick **Start a new one**: Hive makes the
   folder, starts git with a first commit, makes a private GitHub
   repository when you ask for one, and writes the goal and a first task
   from your description (`hive new "My app" --about "..."` does the same).
4. **Keep Hive running.** `hive hub` serves the console only. The runner
   (`hive daemon`) plans jobs and starts agents; until it runs, the
   onboarding and every task wait in the queue. The card's third step,
   **Keep Hive running**, installs the runner and the console as user
   services (launchd on macOS, `systemd --user` on Linux), so they outlive
   the terminal and restart on a newer `hive` when you install one
   ([Releases and `hive update`](docs/release.md)). The card goes away once
   a provider is connected and a project is added. After that, Sessions shows a
   notice with the same step behind its button: **Start runner** while no
   runner runs, **Keep Hive running** while one runs in a terminal only.
   Done from the console, the `hive hub` you started hands the address over
   to the service's console and the page reconnects.
   `hive service install` installs the same two services from a terminal,
   without that hand-over: stop the `hive hub` you started yourself, so the
   service's console can take the address. `hive daemon` in a second
   terminal runs the runner without installing anything.
5. **Give the lead a task.** **New task**: a title, what you want, a
   priority. With the runner running, the project's lead agent picks the
   task up, cuts the steps and the agents start. Open the task and watch the
   commands, the files and the replies as they happen, and type into the box
   when you want to steer.
6. **Say yes or no.** Anything that needs you (a question, a proposal, a
   compute request, a hard stop) waits on its project's **For you** tab with
   the agents' reasoning beside the buttons, and the hard stops (money, what
   cannot be undone, credentials, publication) also wait on **Sessions**,
   where the console opens. It waits until you answer, and everything else carries on.
   The one exception is the loop's question about its own fixtures: with no
   answer after a day, the loop answers that one itself
   (`evolve.flat_wait_hours`).

The work reaches GitHub as pull requests: a review agent merges the ones the
agents may decide on and the hub shows you the rest under **Needs your
review**; set `review.merge` to `ask` in Settings to see every one. The store
lives in `$HIVE_HOME` (default `~/.hive`); every command accepts `--home`,
`--project`, `--agent`, `--session` and `--now`, or the matching `HIVE_*`
environment variables, and `--json`, `--quiet` and `--no-color`.

<p align="center">
  <img src=".github/assets/console-project.png" alt="A project page: what waits for the owner, the goal, the repository, the machines its work may run on" width="900">
</p>

## How it works

```text
 you ──► the console (hive hub) ────────┐
                                         ├──► ~/.hive/hive.sqlite ◄──── hive <cmd>   agents: post, claim, vote, record …
 the runner (hive daemon) ──────────────┘         the store
   plans tasks into jobs · wakes each project's lead and its role leads on their cadence
   runs each job on the built-in harness in a throwaway clone, here or on a paired machine
   opens a pull request for every finished branch · reviews and merges it, or hands it to you · watches the pipeline
   keeps the machine healthy: services, self-update, backups, the load governor, sweeps
```

**The cast.** The *owner* is you. Each project has a *lead agent* that reads
your tasks and messages, cuts the steps, answers you and tends the board.
*Step agents* do the steps, one throwaway clone each. *Role leads*
(self-improvement, docs, security, monitoring, tests, dependencies and the
rest) each own one concern and sit on a cadence. Agents are identities in
the store with a name and a history, and every run signs its commits with a
key of its own. Hive names a step agent as work arrives and retires the
name when its run ends; leads keep theirs. The console says *runner* for
the daemon, *machines* for executors and *private tests* for held-out
fixtures; the documentation uses the console's words and gives the store's
in parentheses.

**The store is the truth.** Tasks, messages, posts, votes, decisions, plans,
guides, lessons, settings and events live in one SQLite file, `hive.sqlite`,
written by the console and the `hive` commands through the same helpers and
read back by both. Once a month the runner moves rows older than
`daemon.archive_days` (90) that nothing reads back into
`hive-archive.sqlite` beside it. A repository holds its code, this README
and `docs/` and - when a project wants them - its `.hive/` automations and
skill folders; nothing else of Hive's is committed.

**The code.** A Cargo workspace; each crate has one job.

| Area | Crates |
| --- | --- |
| The binary | `hive` (store, board, records and runner in one command), `hive-cli` (command registry, help, JSON output) |
| The store | `hive-store` (schema, settings, events, transactions), `hive-records` (typed records, the guide, the seed bundle), `hive-bus` (in-process events, redaction) |
| The board and tasks | `hive-board` (posts, agents, projects, jobs), `hive-tasks` (tasks, messages, schedules, the `.hive/` manifest files, compute requests), `hive-tally` (digest, ballot, proposals, amendments, constitution), `hive-goals` with `hive-goals-command`, `hive-ask`, `hive-trackers` (Jira Cloud and Data Center, GitHub, GitLab and Azure DevOps issues read into tasks) |
| The runner | `hive-runner` (daemon, planner, workers, delivery and review, executors, leads, compute providers, recovery, sweep), `hive-evolve` (fixtures, measure, archive, cycle, fleet), `hive-codedelivery` (delivery evidence), `hive-cred` with `hive-cred-command` and `hive-cred-setup` (credentials), `hive-hooks`, `hive-gitenv` |
| The hand | `hive-hand` (the small program a machine runs to take jobs from your Hive, built on its own), `hive-hand-core` (the executor path the runner and the hand share; `scripts/check-hand-deps.sh` keeps the planner, the store, the console and the harness out of the hand) |
| The harness | `hive-harness` (the tool loop, limits, deny rules, sessions), `hive-provider` with `hive-provider-copilot`, `-openai`, `-anthropic`, `-gemini` and `-fake`, `hive-mcp` (MCP servers and skills) |
| The console | `hive-hub` (the HTTP API, server-sent events, the embedded console, the build script that exports it), `web/hub` (Next.js and Tailwind, exported to `web/hub/out/` at build time), `hive-voice` (speech to text for the console's microphone, on this machine) |
| The Mac app | `apps/macos` (Hive.app: the console in a window of its own; a Swift package outside the Cargo workspace) |
| The site | `web/site` ([hivefleet.dev](https://hivefleet.dev): the landing page and these docs, a static Next.js export deployed to Vercel by `.github/workflows/deploy-site.yml`) |
| Inspection and tests | `hive-inspect` (status, jobs, agents, events, schema, verify), `hive-testutil` |

## Documentation

This README is the overview and the first task. The guides in
`docs/how-to/` each take one job from start to finish, in the console and
in a terminal. The reference lives in `docs/`, one file per part. The site
renders the same files at
[hivefleet.dev/docs](https://hivefleet.dev/docs/). The agents keep their
decisions, plans, guides and lessons as records in the store, where the
console searches them and `hive ask` answers from them.

| Read | For |
| --- | --- |
| [Guides](docs/how-to/README.md) | one job each, start to finish: install Hive, set up a first project, a tour of the console, give a task, review and merge the work, answer what waits for you, schedules, role leads, skills and tools, sessions, desk work on your files (Work mode), sharing a folder with other people, the rules, the self-improvement loop, a second machine, models and budgets, keeping Hive running, Hive on Windows, troubleshooting |
| [Concepts](docs/concepts.md) | start here: the cast, the store, tasks and jobs, the board, the constitution and tiers, the loop step by step, machines, delivery by pull request |
| [The AI-native SDLC](docs/sdlc.md) | how work moves through Hive, phase by phase: direction, intake, plan, build, verify, review, deliver, release, operate, learn; who acts, what each phase leaves behind, where you decide |
| [Questions people ask](docs/faq.md) | short answers: what Hive needs, which models, what leaves your machine, what the loop does on its own, how to stop it, how to add a machine, how to update |
| [The console](docs/console.md) | the console, for the owner: starting it, the sidebar's pages, what Sessions shows first, Projects, Tasks, Sessions, Votes, Machines, Settings, Automations, Runs, Records, Reports and Ask |
| [The Mac app](docs/mac-app.md) | Hive.app: installing it from a release, its first launch, building it, what it does on its own, its menus and settings |
| [The board](docs/board.md) | the `hive` commands agents use: schedules and the project's own `.hive/` files, role leads, suggested work, the toolkit, MCP servers, skills, issue trackers, goals, records, events and hooks |
| [Democracy and self-improvement](docs/self-improvement.md) | suggestions, the evolve loop, seeded records and fixtures, the card check, the fleet, the runner caps |
| [Evolve settings](docs/evolve.md) | every evolve gate the loop chapter leaves out, with its default and range: drafting, the held-out directory, and the variant loop's trigger, replay, canary and promotion gates |
| [The harness](docs/harness.md) | how an agent's turn runs: the tools, what a run brings with it, budgets and compaction, sessions, chatting with it, providers and sign-in |
| [The runner](docs/runner.md) | the daemon loop, services and self-update, stall detection, folder access, bulk storage, backups, keeping the machine awake |
| [Releases and `hive update`](docs/release.md) | the source and release channels, what a release carries, installing a newer release with `hive update`, `daemon.self_update release`, the once-per-release line |
| [Delivery](docs/landing.md) | every finished branch as a pull request, polling and the local default branch following the upstream, the `land.*` events, what changed from the local landing; workers, the verify command, disk and the load governor, pipelines, dependency alerts, credentials |
| [The reviewer](docs/review.md) | the review job, the complexity rule, the verdict commands, follow-up jobs, your part (Needs your review, the Merge button), the review lead, events and settings |
| [Before/after reports](docs/reports.md) | the page an agent builds when a change has a face, Hive's report of each job and session that left something to show, and where you see them |
| [Machines](docs/machines.md) | what runs where, pairing hands, the hand, enrolling a hand, a brain without code, heartbeats and presence, moving and removing projects and executors |
| [Security notes](docs/security.md) | where your code and your data live when you run Hive: what leaves the machine, the loopback console, what a paired or enrolled machine holds, secrets and the vault, `brain.code none` and the container image in `deploy/` as options for a server of your own, backups, updates, and one list of what is not built |
| [Recovery and hygiene](docs/recovery.md) | failed jobs and recovery, lessons and peer help, asking another project, sweep and retention, self-heal, what happens while you are quiet or away |
| [Commands](docs/commands.md) | every command with its usage and flags, generated from the binary's own help |
| [Settings](docs/settings.md) | every setting with its default and what it does, generated from the binary |
| [Development](docs/development.md) | building and testing Hive itself, the crate map, diagrams in the docs, upgrading from older Hive, sharing a copy |
| [Windows port](docs/windows-port.md) | Hive on Windows itself, without WSL: how far the port is, every unix-only site per crate with its Windows replacement, and the emulated check |
| [The owner reservation](docs/owner-reservation.md) | a design note: the local slot kept for your own work, when a run yields to it, and the one event per long wait |

`docs/decisions/` holds the decision records kept in the repository:
[ADR-069](docs/decisions/ADR-069-delivery-by-pull-request-with-an-agent-reviewer.md)
(delivery by pull request),
[ADR-070](docs/decisions/ADR-070-web-first-hive-hosted-brain-open-hand.md)
(the hosted product, superseded in part) and
[ADR-071](docs/decisions/ADR-071-hive-is-an-open-source-tool.md) (Hive is an
open-source tool). `docs/design/` holds design notes for work an ADR still
gates.

## Commands at a glance

`hive help` groups the commands like this; the last column points at the
part of the documentation that explains them. [Commands](docs/commands.md)
is the full reference.

| Group | Commands | Where it is explained |
| --- | --- | --- |
| Agents - the board | `agent`, `amend`, `ballot`, `board`, `claim`, `compute`, `constitution`, `evolve`, `fleet`, `hash`, `hook`, `lead`, `manifest`, `mcp`, `msg`, `post`, `queue`, `reflect`, `schedule`, `show`, `skill`, `task`, `thread`, `toolkit`, `tracker`, `vote`, `watch` | [The board](docs/board.md) |
| Records | `export`, `guide`, `import`, `migrate`, `record`, `seed` | [Records in SQLite](docs/board.md#records-in-sqlite) |
| Human - the maintainer's calls | `ask`, `cred`, `decide`, `goal`, `hooks`, `init`, `move`, `proposals`, `remove`, `session` (alias `chat`), `settings`, `start`, `stop`, `voice` | [The console](docs/console.md) |
| Runner | `backup`, `bulk`, `daemon`, `env`, `executor`, `hands`, `harness`, `job`, `land`, `onboard`, `pair`, `pipeline`, `plan`, `report`, `review`, `secret` (alias `secrets`), `service`, `store`, `sweep`, `update`, `work` | [The runner](docs/runner.md), [Releases](docs/release.md), [Delivery](docs/landing.md), [The reviewer](docs/review.md), [Machines](docs/machines.md) |
| Hub | `hub`, `serve` | [The console](docs/console.md) |
| Inspect | `agents`, `events`, `jobs`, `projects`, `schema`, `signers`, `status`, `tally` (alias `records`), `usage`, `verify`, `version` | [The console](docs/console.md), [Development](docs/development.md) |

## Contributing

Bug reports, fixes, docs and ideas are welcome.
[CONTRIBUTING.md](CONTRIBUTING.md) says how to build Hive, how to run the
check, the commit style, and how a pull request gets in. Hive's own agents
open pull requests here too; a contributor's pull request is reviewed by a
person. Everyone who takes part follows the
[code of conduct](CODE_OF_CONDUCT.md).

## Security

Do not open a public issue for a vulnerability. [SECURITY.md](SECURITY.md)
says how to report one privately. [Security notes](docs/security.md) says
how Hive handles your code and your data, and what is not built. A job runs
as your user with no container and no operating-system sandbox around it, so
treat a repository you point Hive at like code you would run yourself.

## Licence

MIT. See [LICENSE](LICENSE). Copyright (c) 2026 Lamplit Labs.
