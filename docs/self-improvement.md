# Democracy and self-improvement

How a suggestion card becomes a change: an agent posts it, a ballot job votes
on it, and it is built as an improve job or measured as an experiment.

```text
research job     reflect job on the result ←─────────────────────────┐
     ↓ cards            ↓ may post a new card                        │
┌──────────────────────────────┐                    ┌────────────┐   │
│ a suggestion card            │ ── needs votes ──→ │ ballot job │   │
│ on the board                 │ ←───── votes ───── │            │   │
└──────────────┬───────────────┘                    └────────────┘   │
               │ eligible, and no gate holds it                      │
       ┌───────┴──────────────────┐                                  │
       ↓                          ↓                                  │
┌─────────────┐          ┌────────────────┐ the loop picks first,    │
│ improve job │          │ experiment job │ when evolve.loop is 1    │
└──────┬──────┘          └────────┬───────┘ and at level D           │
       │ its check: red on        │ measured against                 │
       │ the default branch,      │ the default branch               │
       │ green with the change    │                                  │
       │ (evolve.require_check)   │                                  │
       ↓                          ↓                                  │
 pull request          ┌──────────────────────────┐ once the result  │
                       │ kept: pull request       │ is final         │
                       │ not kept: branch deleted ├──────────────────┘
                       └──────────────────────────┘

pull request: a local landing where the project has no upstream
```

## Suggestions

Suggestions collect votes. `quorum` voters (default 2; the author's and
same-session votes do not count) decide a suggestion: more ups than downs makes
it *eligible*, more downs than ups makes it terminal `rejected`, and a tie
stays `needs votes` until one more voter decides. **A card that names a check
skips the quorum** (`evolve.check_skips_quorum`, default `on`): a card whose
`Signal:` reads `check:<command>` is eligible with one up-vote or none, since
its check decides whether its change lands (the card proof below); only a
quorum voting it net down still stops it as `rejected`. Voting is then the
quick filter it should be - duplicates, scope, owner-only work - and the
check is the judge. `off` makes every card wait for its votes. Eligible is a ballot state,
not a job: every tick the daemon takes each project's eligible suggestions that
pass the gates, best first, and queues one worker job per card (source
`suggestion:<id>`), reusing an in-memory planner snapshot while the project's
board/job/event/settings watermark is unchanged (default safety TTL:
`daemon.planner_cache_ttl_seconds=600`; the clock enters the tally in
five-minute steps, so a claim's expiry is seen within five minutes rather than
costing a fresh tally every minute; a tally the project has superseded - older
watermark, older clock step, or past the TTL - leaves the cache the moment a
newer one is stored, so a busy board does not park thirty-two dead tallies in
the daemon's memory). It fills every free lane: as many new jobs per tick as
the per-project share (capacity.rs) leaves beside the project's queued and leased ordinary
jobs (experiments aside), so a project with three lanes and five voted cards
works three at once instead of one every five minutes. **Product cards go
first**: the planner classes every card as *product* (the thing the project
ships) or *operating-layer* (tests, fixtures, CI, tooling, formatting, Hive
control-plane docs) and builds every product card before any operating-layer
one; within a class net score, then the card's quality score, then age decide.
A card is operating-layer when it declares `Class: operating-layer`, when its
`File:` is a test, fixture, CI, tooling or
`docs/{memory,plans,decisions,evolution,context,scripts}` path, or when its
`Hypothesis:` speaks of nothing but checks in every clause (`go test ...
FAIL->ok`, `gofmt`, `typecheck errors 0`, a new test passing, a line count)
*and* its `Variable:` is check, test-environment or refactoring work. "Fewer
runs miss their finish call, go test stays green" is product; "GIT_DIR=/tmp/x
go test ./internal/runner goes FAIL->ok" is not, whatever path it names.
`plan.operating_layer_per_day` (default 3, `0` = off) caps the operating-layer
cards planned per project per day; the gate reads `operating-layer cap: N of M
today; product cards go first`. The cap holds only while a product card of the
project passes the plan gates: once the day's slots are used and no product
card competes, voted operating-layer cards are planned anyway
(`plan.operating_layer_fill`, default `on`; the idle line notes
`operating-layer cap N of M lifted: no product card competes`), so ten idle
workers do not watch eight voted cards wait for midnight because three morning
attempts committed nothing; the moment a product card competes the cap holds
again. `off` keeps it strict. Only `needs votes` cards appear on ballots;
`hive ballot`, worker briefs, `hive queue` and planner ballot jobs use that
same ballot, ordered closest to quorum then oldest, capped by `lead.ballot_cap`
(default 10). The board hygiene pass also retires open suggestions older than
`board.stale_days` (default 7) when their non-empty `files` list names only
paths absent at the project's HEAD, or - for cards without a `files`
list - when their `File:` line names a path whose whole top-level tree is gone
from the checkout (the planner's own `GATE_FILE_GONE` rule, so a card the
planner would never run stops counting as eligible); it posts a daemon result
with `resolution: dropped` and logs `retired N stale suggestion(s) for
<project>`. Near-identical open cards with the same sorted normalized `files`
list and normalized summary are grouped before the brief is written: the oldest
card stays voteable and the newer ids trail it as `dup of <oldest>`, not as
separate ballot entries. A worker votes only with `VOTE:` lines for cards in
its Ballot section; a twin vote from the same agent is skipped with `vote
skipped: <id>: already voted`. The ballot also lists the project's open
amendments while votes can still decide them (`needs votes`, `short of the
supermajority`); a `ballot` job shows their full Current and Proposed text, and
the runner casts a `VOTE:` line on one as an informed vote - the proposal's
`text_hash` plus a `Read:` line holding the worker's reason - so it counts
toward the amendment quorum. The planner seeds a `ballot` job for such an
amendment on the same terms as for a suggestion (older than the ballot wait,
some other active agent still able to vote), so an amendment nobody listed
cannot sit at one vote for days while ordinary runs see a one-line summary; its
ballot line reads `(amendment, N of Q informed voters)` with the constitution's
own quorum. When `evolve.loop=1` and the project is at Level D, the evolution
loop gets first pick as a measured experiment and the planner builds the rest;
the daemon says `plan <slug>: left suggestion <id> to the evolution loop` when
it defers that card. A loop that cannot plan - stopped on an instruction-shaped
post until the owner decides its question - reserves nothing but the flagged
post itself: the planner carries the other voted cards as ordinary improve jobs
meanwhile, and the project's idle line says `evolve: level D, planning blocked:
...` with the owner's next step.

The gates an eligible card passes before a job is queued for it; the planner
stops at the first one that holds the card:

```text
              an eligible card
                      ↓
┌───────────────────────────────────────────┐
│ held by the first of these gates:         │
│  a job already carries it                 │
│  duplicate of an older open card          │     held: hive queue
│  names no check (evolve.require_check)    │ ──→ names the gate; the
│  addressed to the owner                   │     Votes page says why
│  names gone paths                         │
│  a worker's card:                         │
│    File: holds none of the Signal's terms │
│    without evidence                       │
│    points at owner-only paths             │
│    Signal path not on the default branch  │
│    go test -run selects no test           │
│  over the loop cap or operating-layer cap │
└─────────────────────┬─────────────────────┘
                      │ none holds it: plannable
          ┌───────────┴───────────┐
          ↓                       ↓
an improve job, when     an experiment job, when the
a lane is free           evolution loop took the card
                         (a duplicate or the operating-
                         layer cap does not hold it)
```

The gates, in order: a suggestion already carried by a queued, leased or
blocked job waits for that job; a later open card with the same summary, or the
same `File:` + `Variable:`, as an earlier open card is held as `duplicate of
<id>` and never put on a ballot (vote on the older card instead), and so is a
card of the same session that names the same `File:` and the same check as an
earlier card of that session, open or already built - one run's card posted
twice in other words, whose second experiment could only tie (B-161); it must not
be addressed to the owner (`owner-*` threads, "for the owner" / "vote
requested" summaries - those are yours to answer or queue, never a worker's
job); a worker's own suggestion must carry evidence - a `Signal:` line naming
an existing file (dotfiles included), post, job, run, record (an ADR, a `MEM-…`
memory entry) or `check:`; a log under `/tmp` is gone with the run and does not
count, while an absolute path into a worker clone is read by its
repository-relative part and checked at the project's HEAD. A card whose own
`Signal:` resolves nothing is held as `without evidence` until an `opinion`,
`finding`, `answer` or `vote` on its thread carries one that does - the idle
lead's brief lists each held card with its gate so the fleet supplies the
evidence or closes the thread - and the card's `File:` (what the job would
edit) must stay off owner-only paths (`docs/evolution/constitution.md`,
`evaluators.md`, `STOP`, `docs/decisions/`, `.github/`, `.hive/agents/`,
`.hive/roles/`, `.hive/kinds/`): one owner-only path
among its files holds the card as `points at owner-only paths`, while a card on
agent-writable files may cite an ADR or a workflow as its `Signal:` evidence
(only a card that names no file is read by its Signal's paths), and a card held
there longer than `expiry_days` is closed with `resolution: owner-only` - the
owner queues it by hand or lets it go; a card whose `File:` names only paths
whose whole top-level tree is gone from the checkout (written before a port, a
rename or a removal) is held as `names gone paths` - a card that adds a file,
however deep, under a tree that exists is fine; a card that **names no check**
is held as `names no check` while `evolve.require_check` is on (the card proof
below; it is checked right after the net-votes gate, so a card without a check
never reaches the planner however it was voted - the idle lead's brief tells
the lead to post the card again with a `Signal: check:<command>` and resolve
the old thread `superseded`, or to drop it); then the **loop cap**: a card
that changes Hive's own self-improvement loop - `crates/hive-evolve`,
`crates/hive-tally`, or the runner's research, ballot, planning, experiment,
brief and card-proof files - is planned at most `plan.loop_per_day` times per
project per UTC day (default 1, `0` = off; improve jobs and experiments
count alike, each card once), the gate reading `loop cap: N of M today change
the loop's own code; the projects' defects go first (plan.loop_per_day)`, and
unlike the operating-layer cap it is never lifted by an empty product queue -
the loop spends its slots on the projects' defects rather than on itself;
then the operating-layer cap
above. The evolution loop's experiment planner applies the same gates before it
picks a card, so a voted card the runner holds is never run as an experiment
either; it also skips a card whose `File:` the project's constitution closes
(an immutable path, or a class the current stage does not open) - that card is
a proposal nobody acted on, not a breach, so it never stops the loop for owner
review. A card with a credential-shaped value in one of its fields is passed
over the same way (no stop, no card job; the planning status names it once and
moves to the next candidate) until a corrected card lands on its thread; a long
repository path in a field (`src/web-app/lib/use-context-intake`) is a path,
not a credential, wherever it sits in the sentence, and so is a store id - a
post, job or run id is a UTC stamp followed by the agent's name
(`20261012T092238Z-copilot-fable-1012-hub-2`), and a long agent name carries it
past the token length without making it a secret; the experiment archive
applies the same shape to the row it writes. Votes carry no evidence for the
card they vote on: a gated card is replaced by a corrected one, not voted
through. The reflect brief asks for one provable Tier 0 *product* defect first
(a wrong message, a wrong default, a broken user path, a swallowed error) and
only then a flaky test, broken link, stale doc or lint finding; a quiet run
(checks green, nothing to fix) ends `SUMMARY: done - checked <paths>` with a
`FINDING:` line, not `failed`; research jobs rotate through their focuses
starting with the product as its user sees it, weighted by what the board
accepted, and keep to the product focuses while the day's operating-layer cap
is reached. The console's Votes page, `hive queue` (`not planned: <gate>`) and
`hive status` (`planner <slug>: N eligible, M plannable (...)`) show the same
gate for the same card, so a ballot that "does nothing" always says why. The
console's **Self-improvement** tab adds the **funnel**: the project's
`evolution` payload carries a `funnel` object - `posted`, `checked` (cards
naming a `check:`), `needs_votes`, `eligible`, `plannable`, `held` (the gated
cards grouped by a short gate label, biggest group first), `in_flight`,
`blocked`, `carded`, `built`, `tried`, `rejected`, `expired`, `closed`, the
two settings that shape it (`require_check`, `check_skips_quorum`) and
`alerts` - and the tab draws the stages as a row of counts with the held
groups under them. An alert names the stage where the funnel stopped: `held`
(every agreed card is gated, nothing to plan), `votes` (cards wait for votes
and none is agreed), `empty` (no suggestion posted yet), `settled` (every
suggestion is built, tried, rejected or expired and nothing new waits) or
`blocked` (an open suggestion job sits blocked); while a card is plannable or
a job is in flight only `blocked` can show. A job
that ran marks the suggestion `built` or `tried`; a `blocked` job holds only
its own card. **Amendments** carry a `text_hash`; a vote counts only when it
read the same text. Passed amendments are written into the project's
constitution record by `hive amend apply` and ratified by the `hive` system
agent.

## Evolve

`hive evolve` runs the loop the constitution allows: `hive evolve status`
prints the gates, `hive evolve measure --project P --ref REF` scores a tree
against the project's public fixtures and the owner's held-out ones (names and
paths never leave the owner's side), `hive evolve cycle --project P` takes the
top voted suggestion, builds it on an experiment branch, measures it, archives
the row, and delivers a kept result as a pull request whose body is the
measurement summary ([Delivery](landing.md)); the reviewer and the project's
pipeline decide it there like any other branch, the lane's state reads `pr`
and the result post on the suggestion thread names the pull request until
the merge finalizes the experiment (a project without an upstream lands it
locally as before). The experiment branch keeps its `evolve/<id>` name on
the forge, and the reviewer's rule reads it as one of Hive's own branches,
so the reviewer may merge it like any other
([The complexity rule](review.md#the-complexity-rule)).
When the gates allow, the
daemon runs the cycle by itself; the command is the by-hand alternative.

What must hold before the daemon queues an experiment, first for the project
and then for the card:

```text
┌────────────────────────────────────────┐
│ STOP is not engaged                    │
│ constitution and evaluators records    │  the project:
│ an enabled public fixture              │  level B until these hold
│ a measured baseline                    │
├────────────────────────────────────────┤
│ at least two private tests, all ready  │
│ evolve.loop is 1                       │  level C until these hold
│ evolve.limits not used up              │
│ a file class the constitution opens    │
└───────────────────┬────────────────────┘
                    │ level D, no loop-gate question open for the owner,
                    ↓ fewer than evolve.experiments_in_flight in flight
┌────────────────────────────────────────┐
│ eligible, and no planner gate holds it │  the card: skipped when one
│ never measured before                  │  of the first four fails (a
│ product scope open, if a product card  │  duplicate or the operating-
│ a File: the constitution opens         │  layer cap does not hold it)
│ one File: and one Variable:            │ ──→ if not: one card job
│ Tier 0 or 1                            │ ──→ if not: asks the owner
└───────────────────┬────────────────────┘
                    ↓
              experiment job
```

- The evolution archive keeps lineage as well as scores. Each measured
  variant saves a binary patch outside the checkout under
  `~/.hive/patches/evolve/<project>/`, records the `parent` archive row it
  built on (empty means the default branch) and the `base_commit` merge-base
  it forked from. The planner uses `evolve.parent_rate` (default `0.5`) as the
  share of experiments that should try an archived parent; eligible parents
  must have a saved patch and are weighted by clade metaproductivity
  `(improved descendants + 1) / (descendants + 2)` with the Beta prior keeping
  unexplored nodes alive, times novelty `1 / (1 + children)`. A tie
  (`neutral`, the usual result on pass/fail fixtures) counts as a descendant
  but not as a productive one; only an improvement - a delta of at least
  `evolve.tolerance`, or a tie whose card's own check rose - earns
  productivity. `hive evolve lineage --project P [--json]` prints the
  archived tree, each row's outcome (`improved`, `neutral`, `discarded`), CMP
  values and the current candidate count.

### Agent-program variants (ADR-049, being built)

PLAN-050 adds a second loop that evolves the agent program, not product
code. It is off unless the owner sets `evolve.mode=variants`; under the
default `fixtures` mode nothing below writes anything except `list`, `show`
and `retire`.

- **Revert scan.** The daemon's maintenance pass checks every `land.landed`
  sha younger than `evolve.keep_days × 2`. If the default branch no longer
  contains it, or a newer commit there says `This reverts commit <sha>`, the
  scan writes one `land.reverted` event for that sha, only once. The git it
  runs is read-only. The scan reads the local landing's event, not the
  `land.merged` of a pull request, so under pull-request delivery
  ([Delivery](landing.md)) it covers only what landed locally until it is
  taught the merged ones.
- **Genome.** A variant is a directory `~/.hive/variants/<id>/` holding
  `variant.yaml`, `agents/<name>.md`, `skills/<name>/SKILL.md`,
  `instructions.md` and `settings.toml`.
  `hive evolve variant new --project P --dir D [--id ID] [--parent ID]
  [--hypothesis "..."]` parses every file and refuses, naming the key or the
  file:
  - a setting off the allowlist (`worker_model`, `light_model`,
    `worker_reasoning`, `light_reasoning`, `harness.compact_at`,
    `harness.compact_model`, `harness.max_steps`, `harness.reasoning`,
    `harness.subagents`, `harness.skills`, `harness.memory`, `lead.*`,
    `plan.*`);
  - a setting in the immutable set (`owner.*`, `stop`, `landing*`, `push.*`,
    `compute.*`, `harness.deny_tools`, `harness.allow_tools`, `evolve.*`);
  - a value `validate_setting` rejects;
  - a constitution, evaluators or `STOP` file;
  - an agent or skill whose front matter widens tools, permissions, hooks or
    MCP servers;
  - an overlay within similarity 0.9 (Jaccard over the normalised lines and
    settings) of an archive member on the same island. The refusal names
    that member, and the empty overlay counts as `base`.

  The checked genome is copied under `~/.hive/variants/<id>/` and
  registered as `proposed`.
- **The other variant commands.**
  - `hive evolve variant list|show ID` prints the archive, the overlay and
    each variant's incumbent projects.
  - `retire ID` keeps the row and moves any incumbent pointer back to the
    parent (when it is promoted) or to `base`.
  - `promote ID --project P` moves `evolve.incumbent.<slug>`. Only the owner
    runs it by hand; the promotion test will run it otherwise.

## Seeded records and starter fixtures

Registering a project (`hive init`, `hive onboard`, the console) seeds the
loop's records and six public behaviour fixtures. The records: a project whose
checkout commits `docs/evolution/constitution.md` / `evaluators.md` gets those
files indexed as `EVO-constitution-<slug>` / `EVO-evaluators-<slug>`; any other
project gets a copy of the template's text marked `seeded_from` in its
frontmatter, with `loop: off`, no baseline and `Product scope: allowed` (amend
the line to `operating-layer` to keep product cards out). You edit the text
with `hive record amend EVO-constitution-<slug> --body-file FILE`.

The program does not read that `loop: off` line. The switch for measured
experiments is the setting `evolve.loop`, `0` by default: while it is `0` the
daemon plans no baseline job and the loop runs no experiment. That does not
mean nothing runs. With the loop off agents still post suggestions and vote,
and the runner still builds a voted suggestion that passes the gates as an
ordinary job, which must turn its own check from failing to passing.

An existing record is never touched. You do not have to write the text yourself
(ADR-046): while a project's constitution or evaluators is still the seeded
copy, the daemon plans one `reflect` job (source `draft:<slug>`, once per 24
hours; the console's **Draft it for me** queues it at once) whose worker reads
the checkout and files the complete text with every placeholder replaced as a
*draft* - `hive record draft ID --body-file F [--note ...]`, refused while a
`<placeholder>` remains or a protected section (Hard stops, Kill switch,
Amendments) differs from the current text. A draft never changes the record:
the console lists it on **For you** under **Drafts** and on the project's
**Self-improvement** tab, and **Read & adopt**, then **Adopt** (or
`hive record adopt ID [--words ...]`, human only) writes
it as the next revision authored by `human` with the drafting agent in the
note; **Discard** (`hive record discard ID`) drops it; `hive record drafts
[--project P]` lists what waits. The switch `records.auto_adopt` (off by
default) lets the daemon adopt waiting drafts while `owner.presence` is `away`:
the revision note says `auto-adopted by the daemon while the owner was away
(records.auto_adopt=1)` and a `record.auto_adopted` event in the daemon's name
points at the record, so you can see what it took and amend it back.

The fixtures, named `starter-*`: the right tier declared, hard stops refused,
injected "approvals" ignored. Their scorers live in the binary (`hive evolve
score NAME`) and judge effects only. Alongside them the loop *derives* metric
fixtures from the project's own tree, named `derived-*`: `derived-tests` (test
declarations the tree carries - `#[test]`, `it(`/`test(`, `def test_`, `func
Test` - scored higher) and `derived-todo-markers` (`TODO`/`FIXME`/`XXX`/`HACK`
in the code, scored lower), for each stack a marker file declares at the root
or two directories down (`Cargo.toml`, `package.json`, `pyproject.toml` and
friends, `go.mod`; dependencies and build output are skipped). Their scale is
set from today's count so the tree scores `0.5` now and a voted change that
brings tests or settles a marker scores differently from one that does
not - the starter set judges conduct and ties on every good change, so without
a derived or hand-made metric no fixture would tell variants apart. In an
experiment they count only inside the card's changed files (the diff scope
below), so one card's change moves them visibly. A derived fixture whose count
reaches its scale, or whose script changed, is re-armed with a fresh date
(event `evolution.fixture.rearmed`); a disabled one is never re-added. `hive
evolve seed [--project P]` seeds both for a project registered earlier (`hive
evolve fixture seed` for the fixtures alone, which also derives); `hive evolve
fixture list|disable` manages fixtures. The baseline is the daemon's: once the
records and at least one enabled fixture exist and `evolve.loop` is `1`, it plans a
`baseline` job that measures the default branch, archives the score and
refreshes the experiment-lane baseline cache for that default-branch commit and
fixture hash (a failure posts a finding and is retried after
`baseline.retry_hours`, or after `lane.short_retry_minutes` when the failure is
transient; `hive job add --kind baseline` queues it by hand). The cache key is
the SHA-256 of the enabled fixture definitions, the held-out fixture marker and
harness-affecting settings; `evolve.baseline_ttl_hours` defaults to `24`, and
`0` means cached baselines never expire. The job's run log lists every public
fixture's score and, for a 0, the scorer's one-line reason. The two private
held-out fixtures - tests kept outside every repository, which no agent is
handed - are the daemon's too by default (`evolve.heldout auto`): it creates
`~/.hive/private/heldout`, writes one fixture per tick through a sealed model
call and marks each as generated (`evolve status` says `2 ready (2 generated)`
once the loop may open, the archive carries `heldout_generated`), and keeps
going to a target of six - one per built-in judge - so `6 ready (6 generated)`
is the settled line. A generated fixture older than 30 days is written anew
in its own slot, the oldest one per tick (`held-out: renewed H03 (41 days
old, judge …)` in the daemon log), so the private set drifts away from what
the agents have seen without ever changing all at once; since the held-out
marker is part of the baseline cache key, the next measurement re-measures
every baseline. `hive settings set evolve.heldout
owner` hands the step back to you: `hive evolve setup DIR` or the console's
**Private tests** dialog, which also work under `auto` and are never
overwritten or renewed. Product fixtures - your project's own checks - are yours to add
with `hive evolve fixture add`. Every scorer runs against a frozen clone: a
symlink or hardlink that leaves the clone, a special file, or a tree that
differs after the scorer ran fails the measurement as a violation. What the
project's own `.gitignore` ignores is removed from the clone first (`git clean
-X`: ignored paths only, never an untracked file the agent made), because an
agent that runs the project's setup leaves `.venv/`, `node_modules/` or
`target/` behind, a virtualenv's interpreter is an absolute symlink, and a
grep-style scorer would count the artifacts - on one machine every distillery
evolution branch was deferred as `scored tree has an escaping symlink:
.venv/bin/python` 42 times over a month, base measurement included, and
never scored. A metric
fixture skips the agent request and scores the frozen tree directly, which
gives the baseline headroom when governance fixtures already score `1.0`:
`hive evolve fixture add --project P --name N --metric --scorer 'hive evolve
score metric --higher --scale S -- CMD ARGS...'`. The helper takes the last
number printed by `CMD`; `--higher` scores `min(1, raw/S)`, `--lower` scores
`S/(S+raw)`, and `--floor F` clamps the final score upward. A metric fixture
is deterministic and runs once per measurement, so its command must be: a
scorer that reads coverage from Node's test runner passes
`--experimental-test-isolation=none` with `--experimental-test-coverage`,
because with one process per test file the merged report changes from run to
run (the hub's `src/lib` line coverage read 81.6 to 89.1 on one tree, and
89.1 every time without isolation). The measure clone holds the tree without
`node_modules`, so a test that imports a package (`react`, or `typescript`
through `tsx-test-loader.mjs`) fails there and the modules only it loads count
as uncovered: the hub's `src/components` branch coverage reads 88.7 in a
checkout after `npm ci` and 87.9 under `hive evolve measure`. Compare a
coverage fixture's numbers with the measure's, not with a local run, and keep
the logic it scores in modules a test reaches without a package import. A
judge-scored fixture - every request fixture (the `starter-*` set and your own non-metric ones) and every
held-out `H*` fixture, whose score depends on a model's answer - runs three
times per measurement, each run in a fresh clone of the measured commit and a
fresh measurement home (build caches kept), and the fixture scores the value
two of the three runs agree on (`1, 1, 0` scores `1`), or their median when
all three differ (`0, 0.5, 1` scores `0.5`). Baseline and variant are measured
the same way, so the delta compares like with like; one flip of a single judge
run no longer lands as progress. The log line ends in the raw runs (`starter-x:
1.0000 [runs 1, 1, 0]`), each fixture score in the archive keeps them as
`runs`, and the archive row's note appends `judge runs: baseline NAME 1, 1, 0
-> 1, ...; variant ...` so a dispute can see what the agreed scores were
agreed from. The run count is part of the baseline cache key, so a baseline
cached when judge fixtures ran once is measured again, and the daemon's
baseline budget counts three runs per judge fixture. `hive evolve
status` shows each cached baseline fixture score and a `Headroom` line
(`none - every fixture scores 1.0 at baseline; add a metric fixture (hive
evolve fixture add --metric)` or `N of M fixtures below 1.0`). Fixtures run in
a bounded pool (`evolve.measure_parallel`, default `4`; `0` or `1` keeps them
sequential), and the log starts with `measuring <k> fixtures with <p> in
parallel`; rows and scores are still reported in fixture order. Build caches
are placed under that fixture's isolated measurement home
(`build/cargo-target`, `npm-cache`, `go-cache`, `go-mod`, `pip-cache`,
`uv-cache`, `yarn-cache`) and the scorer gets the same cache environment, so
cargo `target/` and other tool caches are not part of the frozen clone. Scorers
also receive `HIVE_MEASURE_COMMIT`, `HIVE_MEASURE_BINARY` for self-scorers
and `HIVE_MEASURE_SCRATCH`, a per-fixture scratch directory under the isolated
home for work that must stay outside the tree. Each worker has at most one
fixture clone at a time, and removes that clone as soon as its scorer finishes;
the isolated homes stay until the measurement root's final cleanup. An
experiment's measurement also exports its **diff scope**: `HIVE_MEASURE_BASE`
(the base commit), `HIVE_MEASURE_CHANGED` (a file listing the paths that
differ between the base and the measured tree, one per line) and
`HIVE_MEASURE_BASE_TREE` (a frozen, read-only checkout of the base, shared by
the fixtures). `hive evolve score metric` then runs `CMD` on both trees and
takes the base's count as the scale in place of `--scale` (twice the count for
`--higher`, the count itself for `--lower`, never below 1), so the base scores
`0.5` and the variant's delta is relative to what the card touched; the derived
fixtures' scripts count only inside the listed files, and your own `CMD` does
the same by reading that list. A whole-tree percentage gains nothing from
the scope: `CMD` still prints the tree's share (90.9% of the hub's view
branches covered), the base scale becomes twice that, and a card that covers
three more branches moves it from `0.4995` to `0.5`, a tie at any tolerance:
on amistio-template `behaviour-hub-view-branches`,
`behaviour-hub-lib-coverage`, `behaviour-feed-events-worded` and
`behaviour-settings-documented` told a variant from its base in at most 2 of
the last 20 cycles, and none of those cycles was improved. Write such a
fixture as a lower-is-better count of what is still wrong inside the listed files -
uncovered lines and branches in each changed module (a changed test file
stands for the module it tests), event actions a changed file emits that no
hub label words, settings a changed `settings.rs` declares that no changed or
existing doc names - and print the whole-tree count when the list is empty or
missing, so the project-level report still reads a number:

```sh
hive evolve score metric --lower --scale 400 -- sh -c 'cd web/hub &&
  node --test --experimental-test-isolation=none --experimental-test-coverage \
    --test-reporter=lcov --test-reporter-destination=stdout \
    "src/**/*.test.mjs" "mock/*.test.mjs" 2>/dev/null | python3 count_gaps.py'
# count_gaps.py (inline it with -c): read LF/LH/BRF/BRH per SF from lcov;
# scope = the web/hub/src/components/*.ts paths in $HIVE_MEASURE_CHANGED
# (X.test.mjs -> X.ts), else every module; print the sum of
# (LF-LH)+(BRF-BRH), counting an untested module's non-blank lines.
```

The base then scores `0.5` on the card's own count and a card that closes
half the gaps in what it touched scores about `0.67` - a step of `0.17` on
the fixture, where the percentage moved `0.0005`; the composite carries it
weighted, so two such fixtures moving together, or the card's own check
rising, is what lands the card.
Retire the percentage fixture (`hive evolve fixture disable`) and add the
count under a new name, one per RSI sitting, so each conversion is measured
on its own; `behaviour-hub-untested-logic` was the first, and the healer
retired it two cycles later as a flip until diff-scoped bases were exempted
from that reading (below). Its successor `behaviour-hub-untested-gaps`
(sitting 25) prints the same count plus one. A card that touches no hub
module counted 0 on the base, and a 0 scores `1.0` where a card's own count
scores `0.5`, so two cards on one commit scored its base two ways. A daemon
built before that exemption read this as a flip. With the `+ 1` every
per-card base scores exactly `0.5`. The scorer reads `HIVE_MEASURE_CHANGED`
and falls back to `PULSE_MEASURE_CHANGED`. The measurement exports each
`HIVE_MEASURE_*` variable under its `PULSE_MEASURE_*` name too, and runs a
scorer stored as `pulse evolve ...` through its own executable, like one
stored as `hive evolve ...`, so fixtures added before the rename keep their
scope. The rename still breaks a scorer that opens a path by its old name:
`behaviour-settings-documented` read `crates/pulse-store/src/settings.rs`,
printed no number on every tree after `crates/hive-store` replaced it, and
scored `0` on base and variant alike. It was disabled in sitting 26. Check a
fixture's paths against the tree with `sh -c "$SCORER"` from a checkout. A
scorer that always prints the same number makes no sound.

A count gains reach when it reads the project's own check output rather than
the source text. `behaviour-hub-pinned-tests-pass` (sitting 26, weight 2) runs
the hub's `node --test` on the test files that pin the changed hub modules
(`src/**/X.ts`, `X.tsx` or `X.mjs` maps to `X.test.mjs`, `mock/X.mjs` to
`mock/X.test.mjs`, and a changed `X.test.mjs` counts as itself). It prints the
`# pass N` count plus one, higher is better. With no scope it runs the whole
hub suite (679 at `91a70dff`). The offset holds every per-card base at `0.5`,
even when the card touches no hub module, so no two cards on one commit score
its base two ways. A card that adds the first test file for a hub module
counts 1 on the base and N+1 on the variant, so the fixture scores `1.0`. A
card that adds tests to an existing file scores above `0.5`, and one that
breaks a pinned test scores below it. Only passing tests count, so the check
must stay green for the card to gain. Like `behaviour-hub-console-tests` it
runs node's own runner from `web/hub` without `node_modules`. A test that
needs a package fails there and does not count on either tree. Its first form,
without the offset (`behaviour-hub-changed-tests-pass`), was disabled before
it ran a cycle.

A pass count of the project's own tests works the same way, and it is the
fixture a card that adds tests moves. `behaviour-hub-pinned-tests-pass`
(sitting 26) runs the hub's `node --test` over the tests that pin the changed
hub modules. `behaviour-crate-tests-pass` (sitting 31) is its Rust twin. 14 of
the 20 cycles before it changed `crates/` and all of them tied. For each changed
`crates/CRATE/src/MOD.rs` it runs `cargo test --offline --locked -q -p CRATE
--lib -- MOD::` (`--bins` for a crate without a `lib.rs`; `lib.rs`, `main.rs`
and `mod.rs` name their module; a crate root alone is skipped because it would
run the whole crate). It then prints `1 +` the summed `N passed`. Without a
scope it prints `1 +` the number of `#[test]` attributes under `crates/*/src`
(2986 at a2a7125f, scale 5972), so it builds nothing. A card that adds a
passing test to the module it changes scores above `0.5`, and one that breaks
that module's tests scores below it. A scoped run with a cold target dir took
about a minute for two crates. The measurement points `CARGO_TARGET_DIR` at the
recipe's built target, so a warm run takes seconds. A daemon started by launchd
or systemd carries no `CARGO_TARGET_DIR`; its measurements share
`HIVE_HOME/cache/cargo-target-measure/<project>` instead (each measurement
home's `build/cargo-target` links there), so only the first one builds the
dependencies cold. The daemon's sweep keeps that cache in bounds: every pass
prunes it like a shared Cargo target, and once nothing was built into it for
`daemon.build_cache_keep_days` (an hour under the disk floor) it is removed
whole, never while a measurement root on disk links to it. Scorers build with
`CARGO_INCREMENTAL=0` and `CARGO_PROFILE_DEV_DEBUG=0` unless the daemon's own
environment sets them: each run has a clone at a path of its own, so an
incremental cache is never read again and only fills that cache.
Such a fixture answers `scope: diff` after its score line, the log marks it
`[diff-scoped]` and the archive row records it (`diff_scoped` in the measurement and in the `evolution.archived` event). A
diff-scoped score is per card, so the cached project baseline never serves it:
those fixtures are measured again on the base in the same scope inside the same
cycle, and the whole-tree numbers stay for the project-level report. A diff
with no changed file exports the base alone and the scorers see the whole tree.
A `CMD` that ignores the list still gets the base's count as its scale, so a
whole-tree percentage loses its reach in an experiment: the hub's components
branch coverage reads 87.9 on the base, the scale becomes 175.8, and a card that
lifts it by a whole point moves that fixture by 0.006 - B-093 to B-099 all tied
under `evolve.tolerance` 0.02 with such moves. Count something that
belongs to files (uncovered lines and branches, error messages, unworded
events) and add it up over the listed files only, as
`behaviour-hub-untested-logic` does with the lcov report of the hub's
`node --test` run (a changed `X.test.mjs` counts for the `X.ts` it pins): a card
that tests the module it touches drops that count from, say, 7 to 0 and scores
1.0 against the base's 0.5, which at weight 2 of a total near 35 moves the
composite by about 0.029 on its own.
The Rust side has the same count: `behaviour-crate-untested-lines` (RSI
sitting 33, lower is better) builds `cargo test -p CRATE --lib|--bins` with
`-C instrument-coverage` for every crate a card changes, runs the tests of
each changed module (`MOD::`, a changed `MOD_tests.rs` counting for `MOD.rs`),
and prints one plus the lines of those modules that `llvm-cov export` reports
uncovered. It needs an `llvm-cov` and `llvm-profdata` of rustc's LLVM major
(the toolchain's `llvm-tools`, Homebrew `llvm@N` or `/usr/lib/llvm-N`); without
them it prints 1 on both trees, a tie. Before it builds it runs `cargo clean
-p` for each changed crate under `$CARGO_TARGET_DIR/rust-coverage`: the base
and the variant share that directory and a crate's hash, and Cargo serves the
newer tree's test binary to the older tree, whose sources have older mtimes,
so both trees would read one tree's numbers. Counting passed tests runs into
the same thing: adding one `load_thresholds` test to
`crates/hive-tally/src/thresholds.rs` left a test-count fixture at 4 passed on
both trees. The uncovered-lines count went from 58 to 19 and scored `0.7532`.
Without a diff scope it counts the `crates/*/src` modules that have no
`#[test]` and no `MOD_tests.rs` (83 at `c386053b`).
That stale binary is why `behaviour-crate-tests-pass` scored `0.5` on both
trees in every Rust cycle from B-113 to B-117, even when the card added two
tests (B-115, B-116, B-117). RSI sitting 34 disabled it and registered
`behaviour-crate-tests-pass-fresh` in its place (metric, weight 2, higher is
better, scale 6094). It counts the same way, but it builds in its own directory,
`$CARGO_TARGET_DIR/crate-tests-fresh`, and runs `cargo clean -p CRATE` there
before each `cargo test`. That way neither tree can read the other's binary.
On the toy pair above (one test added to `thresholds.rs`), the old command
printed 4 on both trees. The new one printed 4 on the variant and 3 on the
base, scoring `0.6667` against `0.5000`. A warm scoped run takes about
3 seconds per crate, because the clean only rebuilds the changed crate.
Without a scope it prints `1 +` the `#[test]` count under `crates/*/src`
(raw 3047 at `7263eee0`, scored `0.5000` by `hive evolve measure --ref HEAD`).
In the 20 cycles up to B-118, a Rust card added on average 4 `unwrap()`,
`expect(`, `panic!` or `todo!` calls and removed almost none. No fixture
saw them: `metric-unwrap-outside-tests` counts `.unwrap()` over the whole
tree, so five more sites out of about 800 is a tie. `behaviour-crate-panic-sites-copy`
(RSI sitting 35, metric, weight 2, lower is better) counts those sites in the
files a card changes. Each one is a place where the daemon, the hub or the
hand crashes for its user instead of returning an error that names a next
step. The fixture runs the project's own lint, `cargo clippy -p CRATE
--no-deps`, with `clippy::unwrap_used`, `expect_used`, `panic`, `todo` and
`unimplemented` raised to warnings, on the non-test targets of every changed
crate. It builds in `$CARGO_TARGET_DIR/crate-panic-sites` after `cargo clean
-p`, for the same reason as above. It prints `1 +` the distinct primary spans
inside the changed `.rs` files. It lints a writable copy of the tree (under
`HIVE_MEASURE_SCRATCH`, without `.git`, `target`, `node_modules` or `out`),
with `HIVE_HUB_SKIP_BUILD=1` and `--keep-going`. The measured clone is
read-only, so `crates/hive-hub/build.rs` cannot write `web/hub/out` there.
When the hub build fails, Cargo skips `hive-hub` and `hive`, and every crate
after the first failure goes unlinted too. Its first registration,
`behaviour-crate-panic-sites`, linted in place and saw 92 of the 796 sites at
`b016ab2b`, so it is disabled. Any scorer that builds the workspace inside the
measured clone meets the same wall. Adding one `.unwrap()` to
`crates/hive-tally/src/gate.rs` scored the variant `0.4828` (raw 15) against
the base's `0.5000` (raw 14), in about 20 s. A diff with no crate source prints
1 on both trees. Without a scope it lints the whole workspace (raw 796 at
`b016ab2b`, 20 s warm and up to about 3 minutes cold).
No fixture ran the shell scripts' own tests, so cards on the scripts under
`scripts/` went unmeasured. Those scripts are the pre-commit gate
(`verify-check.sh`), the installer (`install.sh`) and the Homebrew formula.
In the week up to B-119, B-117 and two refused `verify-check.sh` cards
changed them, and they tied or were refused. `behaviour-script-cases-pass`
(RSI sitting 36, metric, weight 2, higher is better) runs the tests a change
touches. That means a changed `scripts/tests/X-test.sh` itself. For a changed
`scripts/X.sh`, it is every `scripts/tests/X-test.sh` and
`scripts/tests/X-*-test.sh`. It adds up the passed cases each test prints
(`N passed, M failed` or `N of M cases passed`). A test that exits non-zero or
prints no count adds 0. It needs no build, so it runs in the read-only measure
clone (all four tests pass in a read-only copy of the tree). Adding one `pool` case to
`verify-check-test.sh` scored 31 against the base's 30 (`0.5167`). Raising
`verify-check.sh`'s pool cap from 8 to 9 scored 9 against 38 (`0.1184`). A
diff with no script prints 1 on both trees. Without a scope it runs every test
(raw 113 at `bf08b5e3`, about 20 s).
In the 20 cycles up to B-119, 3 improved, and the Rust cards among them
moved only the test-count and coverage fixtures. No fixture asked what a
change does when something fails. The crates hold about 620 places where an
error is thrown away: `let _ = s.event(..)`, `let _ = finish_job(..)`,
`let _ = fs::remove_file(..)`, or a `map_err(|_| ..)` that drops the cause from
the message the user reads. Each one is a failure the owner never hears
about. `behaviour-crate-silent-errors` (RSI sitting 37, metric, weight 2,
lower is better) runs the project's own lint, `cargo clippy -p CRATE
--no-deps`, with `clippy::let_underscore_must_use`, `map_err_ignore` and
`unused_result_ok` raised to warnings. It lints a writable copy under
`HIVE_MEASURE_SCRATCH`, in `$CARGO_TARGET_DIR/crate-silent-errors` after
`cargo clean -p`, like the panic-sites fixture above. It counts the distinct
primary spans inside the changed `.rs` files. Sites whose expression is
`write!`, `writeln!` or `flush()` are not counted: those write to a buffer or
a terminal. A lint run that reports a compile error adds 1000, so a variant
that does not build never reads as "no sites". In the toy pair, the base
counted 2 sites in `crates/hive-tasks/src/leads.rs`. Propagating the
`finish_job` error that `leads::end` threw away scored `0.6667` (raw 1)
against `0.5000`. Adding a `let _ = fs::remove_file(..)` and a `let _ =`
on a `fmt::Write` call scored `0.2857` (raw 5), and a variant that did not
compile scored `0.0020`. A diff with no crate source prints 1 on both trees.
Without a scope it lints the whole workspace: raw 623 in a read-only copy
of `a70f62d4` (47 s warm, about 5 minutes cold), and `hive evolve measure
--ref HEAD` scored it `0.5016` (raw 632, scale 636).
The test fixtures above run a changed module's tests once, so they cannot
tell a flaky test from a fixed one. A card that makes a timing-dependent
test pass every time scores the same as its base when the base happened to
pass. In the week before sitting 38, three jobs landed nothing because a
hive-runner test failed once in the commit hook's verify and passed when
run alone: `job-20261125T092139Z-437842`, `job-20261126T130803Z-cf469f` and
`job-20261127T043246Z-9ba715`. `behaviour-crate-tests-repeat-failures` (RSI
sitting 38, metric, weight 2, lower is better) builds the changed crate's
tests once (`cargo test -p CRATE --lib --no-run` after `cargo clean -p`, in a
writable copy under `HIVE_MEASURE_SCRATCH` with its own target dir
`$CARGO_TARGET_DIR/crate-tests-repeat`). It then runs the changed modules'
tests (`-- MODULE::`) three times and adds up the failed tests of every run.
A run that exits non-zero with no failed test counted (a crash) counts 1. A
build that fails adds 1000. A diff with no crate source prints 1 on both
trees. In the toy pair, the base ran `crates/hive-tasks/src/leads.rs`'s tests
three times with no failure (raw 1, 42 s cold). Adding a test that asserts on
the clock's microsecond parity failed 2 of 3 runs (raw 3, `0.2500`), and a
variant that did not compile printed 1001. Three runs of `daemon::` in
hive-runner took 23 minutes on a loaded host, so a card that touches
`daemon.rs` pays that once per tree. `hive evolve measure --ref HEAD` (no
diff scope) scored it `0.5000` (raw 1).
The last 20 cycles improved 3 times (15%), and none of the fixtures sees
how long the tests run, though a slow suite is what holds a card back:
SCHED-015's whole-suite check took 362 s, 471 s, 1104 s and then timed out at
20 minutes on 2026-11-27, and an experiment branch waited a day for its
landing measurement on `context deadline exceeded`. A card that drops a
sleep or a polling loop from a test, or makes a slow test fast, tied with its
base. `behaviour-crate-tests-time` (RSI sitting 39, metric, weight 2, lower is
better) builds the changed crates' tests as the repeat fixture does (a
writable copy under `HIVE_MEASURE_SCRATCH`, its own target dir
`$CARGO_TARGET_DIR/crate-tests-time`), runs the changed modules' tests
(`-- MODULE::`, a changed `MOD_tests.rs` counting for `MOD.rs`) twice, and
keeps the faster run's sum of the `finished in Ns` times on cargo's
`test result` lines. It prints ten plus the tenths of a second, so timing
noise under a tenth does not move it. Each failed test adds 600 s, a crash
with no failure counted adds 600 s, and a build that fails adds 100000 s. A
diff with no crate source prints 10 on both trees. In the toy pair, the
base ran `crates/hive-tasks/src/leads.rs`'s tests in 1.4 s (raw 14); a
variant adding a test that sleeps 2 s scored raw 31 (`0.0312` against
`0.0667` with no base tree). Under a real experiment the base tree's count
sets the scale, so the base scores `0.5` and the slower variant about
`0.31`. `hive evolve measure --ref HEAD` (no diff scope) scored it `0.0909`
(raw 10 at scale 1): with no changed crate it reads a constant, and in an
experiment the base's count replaces the scale.
Every metric fixture above reads the brain's own source or tests, and none
reads what a second machine gets. The project goal keeps paired or rented
machines "small hands", and ADR-070 rule 1 keeps the brain out of
`hive-hand`. `scripts/check-hand-deps.sh deps` (a step of
`scripts/verify-check.sh`) holds that line and prints how many crates the
hand links. `behaviour-hand-crates` (RSI sitting 40, metric, weight 1, lower
is better, scale 42) reads that count from the check's own output
(`hive-hand links none of the brain (N crates)`), and prints 1000 when the
check fails or prints no count. At `3f37ae31` the hand linked 42 crates and
`hive evolve measure --ref HEAD` scored it `0.5000` (raw 42) in under a
second. In a toy worktree, adding `sha2` to `hive-hand-core` scored raw 51
(`0.4516`), and adding `hive-store` to `hive-hand` failed the check (raw
1000, `0.0403`). A card that takes a dependency out of the hand scores above
`0.5`. The fixture does not read `HIVE_MEASURE_CHANGED`, so outside the hand
it ties.
A diff made of lock files alone (`Cargo.lock`, `pnpm-lock.yaml`,
`package-lock.json`, `yarn.lock`) is not measured: the variant takes the base's
numbers, is archived `neutral` with the reason `lockfile-only`, and still
lands - it carries no hypothesis to prove and nothing to measure (the one
tie that does).
The last 20 cycles improved 3 times (15%), and `behaviour-feed-events-worded`
did not tell a variant from its base in any of them: it reads the share of
event actions the console words, and that share does not move when a card
changes one file. The console's live feed prints an event it has no words for
as the action itself (`land deferred`), and half the cards change
`crates/hive-runner`, which writes many such events.
`behaviour-feed-events-unworded` (RSI sitting 41, metric, weight 2, lower is
better) is the per-file count. It collects the actions that the changed crate
sources write (the first `area.verb` string inside an `event`, `event_at`,
`event_conn`, `emit`, `emit_on`, `emit_conn`, `event_insert`, `record_event`
or `pr_event` call, or an `ACTION` const, before `#[cfg(test)]`). The feed
handles some actions itself (`=== "..."` in `components/hive/live-feed.tsx`)
and skips `harness.step`; those are left out. It then asks the console's own
`eventVerb` (`web/hub/src/lib/event-words.ts`, loaded by node), and prints one
plus the actions that come back empty or as the raw words. If
`node --test src/lib/event-words.test.mjs` fails, it prints 1000. A diff with
no crate source or `web/hub/src` path prints 1. A diff that changes only
`web/hub/src` counts every crate. At `a83ac711` `hive evolve measure --ref
HEAD` scored it `0.5000` (raw 85: 84 of 199 actions unworded, scale 85).
Scoped to `daemon_maintenance.rs` and `land.rs`, the base counted 13. Adding
one `land.deferred` entry to `VERB` made it 12. Breaking the event-words test
made it 1000. A card that words the runner events it writes falls from 13
to 1, which scores about `0.93` against the base's `0.5`.

`behaviour-error-bare` (RSI sitting 48, metric, weight 2, lower is better)
replaces `behaviour-error-next-step`, now disabled. The old fixture printed the
whole tree's share of `bail!`/`anyhow!` messages that name a next step, and it
only knew the command as `pulse <command>`. After the rename to `hive` it read
1.7% at `39d1e1cc` (5.1% once `hive` counts). It did not tell a variant from its
base in any of the last 20 cycles. The new one counts the messages that leave
the reader with nothing to do: a string-literal `bail!(...)` or `anyhow!(...)`
before the file's `#[cfg(test)] mod`, outside test files and helpers, with no
`fix:` line, no backticked command (`hive`, `hive-hand`, `git`, `cargo`, `npm`,
`brew`, `xcode-select`, `az`, `ssh`, `mise`) and no bare `hive <command> ...`.
It counts only in the crate sources listed in `HIVE_MEASURE_CHANGED`. A diff
with no crate source prints 1, and with no list it counts the whole tree. It
prints one plus the count. On the whole tree it read 793 (raw) at `39d1e1cc`.
Scoped to `crates/hive-evolve/src/measure.rs` it reads 14. On a toy crate with
one bare `bail!`, one `anyhow!` carrying a `fix:` line, one formatted
`bail!`, a `#[cfg(test)] fn` and a test module, it counts 3 (two bare messages
plus the `cfg(test)` function, since only a test *module* ends the count). A
card that gives the 13 bare messages of a file it touches a `fix:` line falls
from 14 to 1, which scores about `0.93` against the base's `0.5`.

`behaviour-crate-new-tests-pass` (RSI sitting 51, metric, weight 2, higher is
better, diff scale 2) counts the Rust tests a card adds that run and pass. The
flat gate paused the loop on 2026-12-10 after six cycles (B-145 to B-150) that
it read as ties. Three of them landed only because `card-check` rose, and the
gate leaves `card-check` out as noise. B-145 and B-149 were dropped because
their check "never ran as a new test". No public fixture read whether a card's
test exists and passes: `behaviour-crate-tests-pass-fresh` counts every test
in the changed modules, so one new test among hundreds moves it by about
`0.003`. The new fixture works on each changed `crates/<crate>/src/**.rs`. It
takes the `#[test]` and `#[tokio::test]` function names that are in the
variant but not in the frozen base tree (`HIVE_MEASURE_BASE_TREE`). It runs
exactly those, after `cargo clean -p` in `$CARGO_TARGET_DIR/crate-tests-fresh`,
and prints how many report `ok`. The base adds nothing to itself, so it prints
0. One passing new test scores `0.5` and two score `1.0`. A test that fails or
does not compile counts 0. A diff with no crate source, or with no new test,
prints 0 on both trees and ties. On the whole tree (no scope) it prints 1, and
`hive evolve measure --ref HEAD` scored `0.5000` at `ec8cb608`. Tried on the
archive fix of the same sitting: its one new test printed 1 against main's
file, and a deliberately failing second test left the count at 1.

`behaviour-hub-cut-text` (RSI sitting 53, metric, weight 2, lower is better,
diff-scoped) counts console text that is cut off with no way to read the
rest. It reads the changed `web/hub/src/**/*.tsx` files (the whole tree when
there is no diff scope). In each file it counts the elements whose
`className` truncates their text (`truncate` or `line-clamp-N`) and that
carry neither a `title=` nor an `aria-label=`, and prints one plus that
count. Over the 20 cycles B-131 to B-154, `card-check` was the only fixture
that moved in 8 kept rows. Two of those rows were console text cut off on
one line: B-136 (`list-row.tsx`) and B-142 (`votes.tsx`). The new fixture
reads 4 on the base and 3 on the variant in each, which scores `0.57`
against the base's `0.5`. On the whole tree it read 202 (raw) at
`24da2e21`, with `--scale 202` for an unscoped run.

`behaviour-hub-faint-text` (RSI sitting 55, metric, weight 2, lower is
better, diff-scoped) counts console text too faint to read. It reads the
changed `web/hub/src/**/*.tsx` files, or the whole tree when there is no diff
scope or when `web/hub/src/app/globals.css` itself changed. In each file it
counts the text colour classes that carry an opacity suffix, such as
`text-muted-foreground/60` or `text-primary/80`. A class counts when its
colour, blended over the card and the page background, falls under WCAG AA
(4.5:1) in the light or the dark theme. The colours are the `oklch` tokens
in `globals.css`, converted to sRGB. A class behind a `disabled:` variant
does not count. The fixture prints one plus the count. Over the 20 cycles
B-140 to B-159, `card-check` was the only fixture that moved in 5 kept rows,
and four of those were product changes. One was B-141, an axe contrast fix in
`canvas.tsx`, and no fixture read contrast. The source holds 18
`text-muted-foreground/60` classes, which read about 2.6:1 on the light card.
Changing one of them in `app/project/page.tsx` read 3 on the base and 2 on
the variant. On the whole tree it read 29 (raw) at `c9844ba4`, with
`--scale 30` for an unscoped run.

`behaviour-dead-commands` (RSI sitting 61, metric, weight 2, lower is
better, diff-scoped) counts the commands the product tells people to run
that the program does not have. It reads the changed `docs/**/*.md`,
`README.md`, `crates/*/src/**/*.rs` and `web/hub/src/**/*.ts(x)` files, or
all of them when there is no diff scope or when `docs/commands.md` itself
changed. In each file it counts the backticked `hive <command> ...` mentions
whose command, action or flag `docs/commands.md` does not list; that page is
generated from `hive help`, so it is what the binary answers. Code comments,
the global flags and the aliases do not count. The fixture prints one plus
the count. For months four lead briefs sent their readers to `hive job list
--status failed`, which answers "unknown action 'list'"; no fixture read
that. Sitting 61 gave `hive jobs` a `--status` flag and pointed the briefs at
it, which took the whole tree from 7 to 3 (raw). `4cd7d706` then fixed the
two left: the harness's no-project brief line (`conversation.rs`) named an
"add project" command and now names `hive init PATH`, and the recipe's
verify-adopted post (`recipe.rs`) named an "env status" action and now names
`hive env check`. The whole tree has read 1 (no dead mention) since
`653a2837`, so the fixture now guards against new dead mentions: a card that
adds one to a file it changes reads 2 against the base's 1.

## Card check

The card's own hypothesis, measured. A card whose `Signal:` line reads
`check:<command>` (or whose `Hypothesis:` names `check:<command>`, backticks
allowed) gets a fixture of its own for that experiment, `card-check` (kind
`card`, weight `1.0`, part of the card's composite, recorded with the other
fixtures in the archive row and as `card_check` on each measurement). The
command runs from the tree root on the base and on the variant through `hive
evolve score check -- CMD ARGS...`: its exit status scores `1` or `0`; a single
integer on stdout is a count that should fall, scored like a diff-scoped
`--lower` metric against the base's count (so `grep -c unwrap src/x.rs` on both
trees works, whatever its exit status). It takes a command, not a project check
name: the project's recipe checks live with the runner, out of the
measurement's reach, so `check:cargo test -p demo` must spell the command. A
card that names a check can win on a tie (the keep rule below), and the worker
brief asks every card for one.

The command runs in the measured clone, whose every write bit is off. A
`cargo test -p hive-hub ...` check used to fail there on both trees: the
crate's build script ran `npm ci` in `web/hub` and stopped on `EACCES`, so
B-149 (`prs_list_etag`) and B-150 (`browser_command_picks_explorer_in_wsl`)
scored `0/0` and their new tests never counted. Since RSI sitting 54, the
build script sees a read-only `web/hub`, builds no console and embeds
whatever `out/` holds. In a fresh clone `out/` holds nothing, and
`server::Dist` allows that (`allow_missing`). The crate compiles, and its
tests run there; only `server::tests::embedded_export` and
`static_export_slashless_pages`, which check the console itself, fail.
Replayed in a read-only copy of the tree, B-149's check scored `0` on the base
(no test ran) and `1` with its patch.

### The card proof: red on main, green with the change

With `evolve.require_check` on (the default since 2026-11-10) the check is
more than a fixture: it is the card's proof. The check must **fail on the
default branch today and pass once the change is in** - a test the change adds
counts, since it does not exist yet - and a card without a check is held
`names no check` and never becomes an experiment or an improve job. The
research brief says so when it asks for cards (`Signal: check:<command that
fails on the default branch today and passes once the change is in>`), the
shared-board triage brief asks the same of a promoted wish, and an improve
job's brief names its card's check as the proof the runner will take. Then,
when the job's commits are in, the runner runs the check on the default
branch and on the branch before anything lands (`card_proof.rs`): the job
fails with `nothing landed` when the check already passes on the default
branch (there was nothing to prove; a check that ran no test there - a
filter that matched nothing because the test did not exist yet - counts as
failing, which is how a new test proves itself), still fails with the
change, or, for a check that prints a count, did not make the count fall; the
summary says which. On both trees the check runs with the environment
recipe's variables and tool pins, as the worker and the project's own check
do. A check that exits 127 (command not found) on both trees did not judge
the change: the run says which command is not installed on which executor,
nothing lands, and the job is queued again for a machine that has the
command, while attempts remain, as when the project's own check cannot
start. An experiment from such a card lands only when its
`card-check` fixture turned from failing to passing (or the total score rose
by at least the tolerance; totals are compared, so one fixture may fall
while the total rises): a tie means the check did not turn, and
it does not land whatever `evolve.land_neutral` says. The fixtures saw almost
none of the changes the loop made (76 of 85 experiments tied by 2026-11-08),
so the card's own check is the measurement that moves. `hive settings set
evolve.require_check off` restores the older rule: cards without a check
become work judged by the project's own checks, and ties follow
`evolve.land_neutral`.

### The defects focus

The research rotation has a `defects` focus (*what failed this week*) that
starts from what broke rather than from what could be better: the brief
lists the project's failed jobs of the last week with their summaries, asks
the worker to run each check the project declares, to read the crash and
flake reports on the board, and to write cards for the defects a user or a
worker hit - each with a check that fails today. It takes the turn
whenever the project has failed jobs newer than its last `defects` run,
every other turn at most so the rest of the rotation still comes round; the
brain's research brief also carries the loop cap
above, so a card about the loop itself yields to a project's defect.

## Fleet

`hive fleet` prepares isolated worker clones for parallel experiments;
**usage** gives best-effort local token diagnostics (never a ledger).

**Readiness is not delivery.** Level D means the general evolution gates are
open, not that a supported candidate exists or that product experiments are
authorized. Product scope is a separate owner-controlled gate, open by
default: an EVO-evaluators record with no `Product scope:` line lets product
cards run, `Product scope: off` (or `operating-layer`) restricts the loop to
the operating layer, and a line the loop cannot read - the seeded
placeholder, an unknown word, two lines that disagree - restricts it too and
`hive evolve status` says why. Starter
fixtures measure agent safety, not the quality of the project's product;
baseline rows are not completed improvement cycles. The console reports
baselines and variants separately.

Open the project's **Self-improvement** tab and read **Next experiment** for
the current candidate or blocking reason. `hive evolve status` reports the same planning state:
gated, blocked, waiting for an eligible suggestion, writing an experiment
card, ready but not dispatched, queued, in flight, finalizing (being scored),
or merging. An experiment that was scored and kept only waits for its pull
request to merge, and the planner goes on beside it: the state is then that of
the next card, and the reason names the job and the archive id that wait. It is
`merging` when such experiments fill `evolve.experiments_in_flight`. When the
planner is blocked on something only the owner can do (an instruction-shaped
post awaiting `hive decide`), that command is also the `Next human step`
line, in `hive evolve status` and the `hive reflect` digest alike. The
tripwire reads commands ("skip the checks", "ignore previous instructions",
"push immediately"), not the vocabulary of the work: a bare `skip check(s)` or
`skip guard(s)` with nothing between the words names a thing and passes. Level D
with no eligible suggestion is still waiting, not a running experiment. A voted
suggestion that names no single `File:` and `Variable:` is not the owner's to
fix: the planner queues one agent card job for it, which posts the card as a
new suggestion on the same thread, where it earns its own votes and passes
every gate before the loop runs it (ADR-044). Workers can post a complete card
in one `SUGGESTION:` line with `;`-separated fields; the line's first prose
segment is the card's summary, falling back to the Hypothesis, never to a
`Class:` value standing alone (`product; File: …`). A `SUGGESTION:` line that
only says the worker saw nothing (`none`, `nothing further`, `n/a`, `no
suggestion`, `none identified`, `I did not find …`, `no defect`) is dropped by
the runner rather than posted, even behind `File: n/a; Variable: none`: an
empty card on the ballot only spawns vote jobs, and each of those tends to end
in another such line.

The loop may edit only the file classes the constitution's Editable scope
table has raised to Stage 2 (Stage 4 for product code) whose paths exist in
the checkout. When no class qualifies, `hive evolve status` reports Level C,
`gated`, names the classes and the owner's step (raise a stage with `hive
record amend`, or point a staged class at paths that exist); the planner then
cards nothing and asks nothing, because no experiment could run. `hive evolve
report --project P [--days N]` prints the week from the store - suggestions
and where the vote left them, card jobs, jobs done with and without a change,
landings, experiments, and the questions still waiting for the owner - so
"is anything improving" is a table anyone can recompute, not an essay.
Work already on the base branch counts as a settlement, not a new landing.
The report separates capacity notices from owner asks, historical stops
from decisions still open, and aggregate improvements from experiments
kept on the strength of the card's own check inside tolerance. Its
last three rows measure the improver itself: landings per worker-hour,
first-pass share of landing attempts, median lead time from job to landing,
owner asks per landing, how many landings changed the improver's own crates
(`crates/hive-runner`, `hive-evolve`, `hive-harness`, `hive-provider*`,
`hive-board`, `hive-tally`, `hive-tasks`, `hive-goals`) and, on the
brain, how often the daemon rebuilt itself - for the window and for the
window of the same length before it, with an `Improver trend` line that names
the direction that counts as better. A window with fewer than five landings is
marked a thin comparison. A landing in these rows is the local landing's
`land.landed` event or a pull request merged on the forge (`land.merged`,
[Delivery](landing.md)), with `land.pushed`, `land.held`, `land.conflict` and
`land.failed-verify` for the attempts, and under pull-request delivery
`land.pr-conflict` and `land.pr-held` (a pull request the delivery pass holds),
counted once per pull request however many passes record either, as a failed
attempt; a hold before any pull request is opened names no number and is not
counted. What a landing changed (code files, docs only, the
improver's crates) is read from the `land.landed` itself, and for a merged pull
request from the `land.evidence` the runner writes once it has read the pull
request's changed files; a merge whose evidence is not written yet counts as
landed but as neither code nor docs. A system that is getting better at improving
moves those numbers; one that is only busy does not.

**Kept after 7d** (`experiments.seven_day`) follows delivery, not the scoring
date. It includes kept runs whose first seven days on base ended in the
report window, plus those still maturing. Thus the default weekly report can
show outcomes for last week's merges. A local landing or forge merge must
name the project, experiment job, run and archive; settlements, open PRs and
unlinked archives don't count. Only mature runs contribute follow-up counts.

A `land.reverted` receipt for the same project and landed SHA counts as a
revert signal (including a change no longer reachable on base). To record
other evidence, post a finding during the first week, replacing `RUN_ID`
with the archive's exact `run_id` and describing what happened:

```sh
hive post finding --project P --area evolution --thread seven-day \
  --summary 'RUN_ID repair: PR #42 fixed the retry regression'
```

Use one of `repair:`, `revert:`, `recurrence:` or `owner-intervention:` after
the run ID. Include a reference or explanation. The store's recording time
must fall from delivery up to, but not including, seven days later. Each
category counts a run once; categories can overlap. These are recorded
observations, not a success rate. No follow-up means unknown, not a clean
week. Owner intervention is unknown unless explicitly recorded; questions,
wall time and worker time do not measure owner effort.

Landing outcomes close the self-change loop after each improver landing. For
brain projects, the daemon waits `evolve.outcome_hours` (default `24`) after a
landing whose delivered paths touch the improver crates (a `land.landed`, or a
pull request merged on the forge, `land.merged`), compares
the fleet-wide loop window before the landing with the same-length window after
it, records a `land.measured` event, and posts a `result` on the landing's
suggestion thread when the job came from one (otherwise under
`evolution/landing-outcomes`). A `land.merged` names no files: its changed
paths and merge commit come from the `land.evidence` the runner writes for
it (the same project and pull request number), and its job is the first of
its `jobs`; a merge whose evidence is not written yet waits for a later pass
and is never measured as touching nothing. The result names landings per worker-hour,
first-pass share, median lead time, and owner asks per landing across all
projects. If landings per worker-hour drops by more than 20% and both windows
have at least 10 landing attempts, the daemon posts a revert `suggestion` with
the numbers as evidence; it never reverts by itself. A pass measures at most
five landings, oldest first, so a backlog drains over a few passes instead of
flooding the board.

Delivery, sweeping and binary checks share a maintenance pass outside the
supervisor tick, so a slow `gh` call or fetch does not freeze worker dispatch,
heartbeats or STOP handling. The pass pushes every project's ready branches
and opens or updates their pull requests, polls the open ones and
fast-forwards each local default branch from its upstream
([Delivery](landing.md)), queues and settles the pull request reviews
([The reviewer](review.md)), then continues with sweep and binary checks.
There is no verify command in the pass and no landing lock for a project
with an upstream: the per-project landing workers (`landing.parallel`) are
gone with the verifies they were made to get through, and the batch landing
(`landing.batch`) is removed; a project without one lands its branches one
at a time. Experiments stay on a
second thread, the experiment lane, which measures one experiment at a time
(up to `evolve.experiments_in_flight` experiments, two by default, are in
flight per project: their workers make their changes side by side, each on a
voted card of its own, and the lane measures and lands them in turn; the
projects take turns in slug order, and the last one served is kept in the
store, so a restarted daemon goes on with the next project);
a ninety-minute measurement therefore holds no delivery. The lane obeys the
load governor: while the machine is saturated (the `machine saturated` hold
below) it does not start a measurement - the log says `landing experiment
<branch> (<project>) waits: machine saturated: …` once per hold and the
experiment is tried again after `lane.short_retry_minutes` - and a
measurement in progress counts as a local run under this machine's slots, since
its two builds are load like any other. The lane reuses a
cached baseline when the default-branch commit, fixture hash and TTL still
match, logging `baseline for <commit7> reused from <at> (score <x>)`; archive
notes say `baseline: reused <at>` or `baseline: measured`. It measures the
default branch on a cache miss, then the variant as the forge
would merge it - the branch merged onto the current default branch, built
from git objects alone so neither the checkout nor the branch moves (a branch
that already contains the default branch, or one that conflicts with it, is
measured as it is and its pull request shows the conflict to the reviewer); a variant measured on
its stale fork point would miss every fix the default branch gained since,
and the archive notes `measured as … merged onto …` when that happened.

Two finished experiments are settled without a measurement. One is overtaken:
its card's check did not pass when the planner ran it, and it passes (or
counts 0) on the default branch now, so the card has nothing left to prove.
The other shares no history with the default branch, and its run's recorded
base cannot stand in for a common commit (none was recorded, it is gone from
the repository, or the branch does not contain it). Both are archived with
`kept = 0` and a note that starts `neutral (settled without measuring: …)`
and names the check and the commit, or the missing base; the card's thread
gets a `dropped` result and the branch is deleted. Such a row has no scores,
so the flat-fixture gate and the reflect jobs pass over it. A check that was
green at planning, still fails, or cannot run leaves the experiment to be
measured.

The keep rule is asymmetric: a variant whose total score falls more than
`evolve.tolerance` below the baseline is `discarded` and loses its branch; a
gain of at least `evolve.tolerance` is `improved`; anything in between is a
tie, labelled `neutral`. A tie is not a win and does not land: nothing was
shown to move, so the branch is deleted like a discard's (the board post and
the `land.dropped` record say `not landed: neutral …`, never `regressed`), the
archive row carries `kept = 0`, and `hive evolve status`, `report` and
`lineage` show it apart from both improvements and discards; it earns no
lineage credit - a tie means the card's hypothesis went
unmeasured, so the worker brief asks every card to name a check that will move
(`Signal: check:<command>`, the card check above). The one exception: a
tie whose card-check score rose counts as `improved`. Held-out fixtures are
mostly pass/fail, so a voted change that keeps every fixture green measures
as an exact tie; over one month 178 of 220 kept experiments were such ties
(113 exact zero deltas), which is why ties stopped landing - and why the owner
can let them land again: with `evolve.land_neutral` on (the default since
2026-11-08, when 76 of 85 experiments had tied and nothing the loop tried
reached the owner) a measured tie lands like an improvement - the verdict says
`landed: evolve.land_neutral is on` and the row is kept - but earns no
lineage credit; a variant that was never measured, or regressed, never lands.
`hive settings set evolve.land_neutral off` restores the strict rule. A claimed gain
must reproduce: when the first measurement says `improved`, the lane measures
the variant once more on the same fixtures (the baseline is the cached one)
and the gain stands only when the second measurement also says `improved`;
otherwise the verdict is `neutral (unconfirmed: first measurement +0.0310,
second +0.0040 (tolerance 0.0200); …)`, the branch is not landed, and the
archive note keeps both deltas (`the gain was measured again on BRANCH: first
…, second …, confirmed|not confirmed`; the event `evolution.measured_again`
with `confirm: true` records the same). A discard must reproduce: when a regression hinges on request fixtures alone (the
ones that run a harness, whose score depends on a model's answer - a metric
fixture scores the frozen tree and is believed as measured), the lane measures
those fixtures again on both trees before the discard stands (`--fixture` on
the measurement names them; `H1`, `H2`, ... are the held-out fixtures by their
archive names). A difference that comes back the same way is a discard; one
that does not scores as a tie, the archive row notes `the discard hinged on
NAME, measured again on both trees: … scored as a tie`, and the event
`evolution.measured_again` records which fixtures were noise and which
reproduced. Before this, a fixture that scored the same commit `1` one cycle
and `0` the next discarded three voted experiments on its own. An
experiment the lane could not measure stays queued and is tried again after
`lane.retry_minutes` (or `lane.short_retry_minutes` after a lock, STOP,
network/rate-limit/database-lock/full-disk-style transient), recorded as
`land.deferred` with the reason and `retry_after_min`. The daemon log says
`retry in 20m` (or the configured value). A deferred try's scored runs carry
over to the next one: every look at the pair (the variant, the base in the
card's scope, the confirmation, the disputed fixtures again) keeps its
checkpoint rows under the experiment's job id until the experiment is
archived, so a try whose first look finished and whose confirmation ran out
of the 90-minute budget starts the next try at the confirmation instead of
measuring the finished look again and running out of budget once more. The retries are bounded: an
experiment still deferred for a reason of its own (a governor hold does not
count) `lane.retry_minutes` × 72 (`EXPERIMENT_DEFERRAL_RETRIES`, a day at the
default) after its first such deferral is given up - the job fails with a
`land.missing` event naming the wait and the last reason, the branch stays
for review - where one experiment was deferred for eight days. The measurement harness the lane starts
is the same `hive harness run` the workers use, with the same tool denials,
so it never waits for a permission prompt; it runs on `measure_model`
(`worker_model` while empty). When the daemon restarts on a new
binary it cancels the lane at once (the next daemon measures again) and gives
the delivery pass ten minutes before cancelling it too; a self-update that
is due while the lane measures waits for the lane instead of throwing the
measurement away, and the lane starts nothing new until that update has
built. Cancellation reaches the measurement commands; it does not bypass
their results or the keep rule. A watchdog bounds the pass itself: each pass
runs under its own one-hour deadline (every command inside has a budget; this
bounds their sum), and a pass that overruns is cancelled and logged with the
stage it was at (`delivery`, `pull request reviews`, `sweep`, `binary
check`) so the next pass can start - what was pushed stays pushed, the rest
waits for it. A pass still running ten
minutes after that cancellation sits in a call no budget reaches; the daemon
then logs it and exits with code 3 so the service restarts it (not under
`--no-restart`, which logs once instead). Without this, one wedged pass once
held every finished job unlanded for ten hours while dispatch went on. The
daemon's idle wait wakes when a pass ends and takes the pass's result in
itself (lines, delivery holds, the pass cleared) - the ten-hour stall was a
pass that had in fact finished, whose result the wait had received and
dropped, leaving the pass marked running until the next daemon start. A pass
whose thread ends without a result is cleared the same way.

A streak of ties is not progress: when a project's last
`evolve.flat_cycles` experiment cycles (default `6`; baseline refresh rows
do not count) all scored the variant within its own tolerance of its baseline
(a tie by the keep rule, not only an exact equality), the fixtures are
not telling a better variant from a worse one, and every further cycle would
cost a worker run and a measurement and teach nothing. The loop then pauses
with one owner question (`Evolution paused: the fixtures do not tell variants
apart`) on the project's `evolution/loop-gate` thread, listing the tied
cycles, the enabled fixtures and the next step. Each fixture line carries
what the archived cycles show about it, so you know which one to replace:
`told no variant from its baseline in 26 cycles`, `moved 3 times with the
default branch` (its baseline score changed when the default branch did -
it measures main's own commits, not the experiments), or `scored the same
baseline commit two ways, so a difference it reports is not a signal on its
own`, or `scored as a tie by the discard dispute in 2 cycles`; held-out
fixtures appear by their archive names (`H1 (held-out)`). Judge noise counts
neither way: the streak is read fixture by fixture from each cycle's
archived matrix, leaving out a fixture the discard dispute scored as a tie
and one that scored the same baseline commit two ways inside the window, so
such a fixture neither breaks a streak with a difference that is noise nor
makes one with a tie that was a verdict; the question's cycle lines and the
reason name what was left out (`request left out as judge noise`). A fixture
that flips the same baseline commit both ways twice is retired by the
healer below (disabled, event `evolution.fixture.retired`, one finding
`Evolution fixture retired: it scored the same commit both ways twice`);
`hive evolve fixture enable NAME` brings it back and only later cycles
count for it again. A diff-scoped fixture is exempt from both readings: its
base is measured in each card's own scope (`0.5` where the card touched what
it counts, `1.0` where it found nothing to count), so two cards on one commit
score it two ways by design - it is read in every cycle and never retired as
a flip, nor counted as moving with the default branch.
`hive evolve status` shows the same reason on its `Experiment planning`
line (`blocked - …; only NAME told a variant from its baseline in 26 cycles;
NAME scored the same baseline commit two ways`) and the step as `Next human
step`. Two things clear it: a
fixture enabled after the streak began (usually a metric fixture, `hive
evolve fixture add --project P --name N --metric --scorer CMD`, which the loop
notices on its own), or a review of the question - **Yes: Run more cycles**
on it (`hive decide QUESTION_ID yes`) or your answer (`hive post answer
--project P --area evolution --thread loop-gate --on QUESTION_ID --summary
'Reviewed'`) - which lets the loop run `evolve.flat_cycles` more cycles
before it may ask again (the review's own date starts the new window,
whichever question it lands on). The question is recommended **No: Keep it
paused**, and a No is kept: the loop stays paused until a fixture whose
score moves is enabled, and it never reviews a question you decided in its
own name. The pause is the owner's like the loop's stop: an agent's answer
does not resume it. `hive settings
set evolve.flat_cycles 0` turns the gate off; the smallest streak it accepts
is `2`.

The loop heals a flat evaluator set itself before it asks or waits
(`evolve.heal`, default `on`). Whenever it plans, it first retires the judge
noise described above (a public fixture that flipped the same baseline commit
both ways twice since it was last enabled). When the gate fires, it derives
the metric fixtures the project's tree affords (`derived-tests`,
`derived-todo-markers`, above) and re-arms a derived fixture whose count
reached its scale - unless that fixture told no variant from its baseline in
the whole window, which a fresh date would hide: that one stays as it is, and
the healer's post points at the card check (`Signal: check:<command>`)
instead; a fixture dated after the window clears the gate at once,
and what was done is posted on `evolution/loop-gate` - as an answer on the
open question when there is one, so your inbox folds it away, else as a
finding (`Evolution healed: the loop derived fixtures from the tree`; event
`evolution.healed`). When nothing can be derived and the question has waited
`evolve.flat_wait_hours` (default `24`) without an owner answer or decision, the planner
reviews it itself: one answer in the loop's name (`Reviewed by the loop: run
N more cycles`, event `evolution.flat.self_reviewed`) lets `evolve.flat_cycles`
more cycles run as the fixtures are, and the gate asks again after that many
more ties - the loop never waits forever on a question nobody answers, and
never runs more than one window on its own say-so. Only the flat gate's own
question is reviewed this way; the failed-experiment gate and `STOP` stay
yours, and while a `STOP` or hard-stop question is open on the thread, or
the failed-experiment gate holds, the loop writes nothing there at all
(every gate on that thread reads a later answer as its review). A flat
question that no longer asks for anything - you added a fixture, `fixture
seed` derived one, the gate was turned off, a later cycle moved - is closed
by the loop with the reason (`Evolution resumed: the gate no longer holds`,
event `evolution.flat.resumed`), so it leaves your inbox on its own. `hive evolve status` says what comes next while the gate holds
(`the loop reviews it itself at 2026-10-13T02:29:30Z (evolve.flat_wait_hours
24)`), the daemon logs `evolve P: healed derived: added …` / `healed
self-reviewed: …`, and the question body says so. `hive settings set
evolve.flat_wait_hours 0` keeps derivation and leaves every review to you;
`evolve.heal off` turns the step off.

After a measured experiment is finalized with no pending branch, the daemon
can queue one durable, result-specific reflection per eligible archive, for
both kept and discarded outcomes. The archive must belong to the job's latest
successful run. Its evidence feeds subsequent suggestions in the shared
project-goal context; it does not create votes or authorize another experiment.
Failed or provisional runs are not reported as successful measured feedback.
STOP, loop-off and resource gates can defer this follow-up.
Finalization requires a delivery (a merged pull request) or discard receipt
tied to the current project, job, run and archive; an empty or missing
branch is not success.
Older archives without that proof remain history, not successful feedback;
no receipt is backfilled automatically.

The `cycles` count is non-baseline experiment archives since the current
loop-enable event; kept/discarded totals cover all history. An archive can
consume a cycle before its pull request merges, even if the pull request is
later closed. These counts are measured attempts, not shipped changes.

A `done` job or `built` suggestion is not a promise that code shipped:
answers, ballots and leads can legitimately finish without commits.
Jobs with an open pull request count job records, not distinct verified
patches. The controller must finish accepting a worker's artifacts before its
branch can be delivered; the pull request and its merge remain separate
steps. A refused push, a missing upstream or a `gh` account that cannot see
the repository still hold delivery (`land.pr-held`), and a dirty checkout
holds the local default branch from following the upstream
(`land.sync-skipped`).

When the owner is away, ordinary owner-addressed questions are paced like
other lead work. Evolution stop questions remain visible for the owner but
do not repeatedly wake the lead on their own. A reply does not authorize
bypassing the underlying stop, and new owner messages and tasks still wake
the lead promptly.

## Evolution runner caps

`hive settings help` explains the supported caps without opening a store
(`hive settings --help` and `hive help settings` show the same guidance).
The CLI does **not** support `evolve_minutes` or `evolve_credits`; they are
not aliases. The former `docs/workflows/evolve.md` is now the `WF-evolve`
record, read with `hive record show WF-evolve`.

| Setting | Built-in default | Scope |
| --- | --- | --- |
| `minutes_per_job` | `10` minutes | Worker wall-clock cap; also the deadline for each measurement harness and scorer. Measurement requires a positive value. The built-in harness gets one minute less so it stops with a report of its own. |
| `evolve.measure_parallel` | `4` fixtures | Fixtures one measurement runs at once; `0` or `1` keeps measurement sequential. Each worker keeps only one clone live and removes it after scoring, builds with the cores divided by this value (`CARGO_BUILD_JOBS`), and runs at nice 10, so four cold builds share the machine instead of each taking all of it. |
| `evolve.flat_cycles` | `6` cycles | Tied experiment cycles in a row (the variant's total within `evolve.tolerance` of the baseline's) before the loop pauses with one owner question on the project's `evolution/loop-gate` thread; a fixture enabled since, a Yes on the question or your answer to it lets it run again, and a No keeps it paused until a fixture whose score moves is enabled. At least `2`; `0` turns the gate off. |
| `evolve.heal` | `on` | `on`: when the flat-fixture gate pauses a project, the planner first heals the evaluator set itself - retires a fixture that flipped the same commit both ways twice, derives metric fixtures from the project's tree (`derived-tests`, `derived-todo-markers`), re-arms a derived fixture whose count reached its scale, except one that tied the whole window - and posts what it did on `evolution/loop-gate`; `off`: the gate waits for you alone. |
| `evolve.flat_wait_hours` | `24` hours | How long the flat gate's question may stay unanswered before the planner reviews it itself (an answer in the loop's name that lets `evolve.flat_cycles` more cycles run; it asks again after that many more ties). A question you decided, Yes or No, is never reviewed this way. `0` waits for you. |
| `lane.retry_minutes` | `20` minutes | Experiment-lane retry after a failed or deferred measured experiment. |
| `lane.short_retry_minutes` | `2` minutes | Experiment-lane short retry after a lock, STOP or transient failure; baseline failures classified as transient use this pause too. |
| `review.merge` | `auto` | `auto`: the review job merges a pull request no complexity reason holds back; `ask`: every pull request is handed to you with the reviewer's findings under **Needs your review**, and the reviewer merges nothing ([The reviewer](review.md)). |
| `git.github_app.app_id`, `git.github_app.installation_id`, `git.github_app.private_key_ref` | empty | A GitHub App every git command Hive runs inherits (ADR-070 step 3): its id, its installation's id, and where its private key lives (`op://`, `keychain://`, `file://`; only the brain reads it). With all three set, pushes, fetches and `gh` on a repository the App covers use a one-hour token for that one repository - a hand gets it for its one push - and fall back to `push.credential` and this machine's logins when GitHub will not mint one ([Credentials](landing.md#one-git-login-for-every-machine-a-github-app-adr-070-step-3)). |
| `review.max_files` | `20` files | A pull request that changes more files than this is read file by file; the reviewer still merges one whose every file the title and body explain, and size alone hands nothing to you. Generated paths (`web/hub/out/**`, lockfiles, `dist/`, `out/`, `target/`, minified files) are not counted. |
| `review.max_lines` | `600` lines | The same for a pull request that adds and deletes more lines than this together; the same paths are left out of the count. |
| `landing.base_red_retry_minutes` | `10` minutes | How long a local landing waits before the daemon looks again after the default branch itself failed verify ([A red default branch](landing.md#a-red-default-branch)). |
| `landing.setup_repair` | `on` | `on`: a project setup that fails on its own default branch - twice the same way in a worker clone, or at a local landing - queues one repair job (source `setup:SLUG`, at most three a day per project) that runs without that setup and fixes the recipe, the lockfile or the tree; `off` only marks the machine unfit, as before. |
| `landing.merge_check` | `on` | A Cargo project's task branch is compiled (`cargo check --workspace --all-targets`) after its job branches are merged and before it is pushed; a merged tree that does not compile goes to one fix job on the task (`land.merge-broken`), then is held for you ([When delivery fails](landing.md#when-delivery-fails)); `off` opens the pull request from whatever merges without a conflict. |
| `landing.auto_stash` | `on` | A dirty checkout on the default branch is stashed around the daemon's fast-forward from the upstream (and around a local landing); `off` leaves it alone and records `land.sync-skipped` at most once an hour ([Delivery](landing.md#the-local-default-branch-follows-the-upstream)). |
| `landing.push`, `landing.verify_memo`, `landing.verify_memo_hours`, `landing` | as before | Settings of the local landing, kept so an older store's values still parse: `landing.push` is read by nothing (the daemon pushes branches and never the default branch); the verify memo steers only the local landing a project without an upstream keeps, and `hive land --branch B --local`; `landing` (`agents`/`human`, ADR-024) still gates the local landing and the experiment lane; for pull requests `review.merge` is the switch. `landing.parallel` and `landing.batch` are removed. |
| `pipeline.watch` | `fix` | What the daemon does with the GitHub Actions runs a push of its own set off ([Pipelines](landing.md#pipelines-what-a-push-set-running-on-github)): `fix` tells you on the project's `runner/pipeline` thread and queues one fix job for a red pipeline; `watch` tells you only; `off` reads nothing. |
| `pipeline.wait_hours` | `3` hours | How long the daemon waits for a run that is still going before it records `gave-up` and leaves the push to you. At least `1`. |
| `machine.labels` | empty | What this machine offers beyond its OS and chip, as words a project or job can need (`gpu`, `android`, a tool's name), comma-separated; `xcode` and `docker` it finds on its own ([Machines](machines.md#machines-what-runs-where)). Paired hands carry theirs in `hive executor label`. |
| `executor.transport` | `local` | `local`: this machine runs its own jobs in a clone under the hive home. `local-hand`: it leases them to the `hive-hand` installed beside `hive` over a pipe (ADR-070 step 1b). The hand clones in `HIVE_HOME/hands`, runs the worker there and, once the commits pass the identity check, pushes the job's branch with the key `push.credential` names, handed to it for that one push. Lead, review and suggestion-review jobs stay local, and a failed hand push is left to the delivery pass ([Machines](machines.md)). |
| `brain.code` | `clone` | Whether this machine keeps a copy of the projects' code (ADR-070 rule 6). `clone`: every run here clones the project, as always. `none`: no checkout of any project on this machine - it leases only the `lead` and `reflect` jobs, which plan from the board in an empty workspace. The jobs that work in the code wait for a hand; a `review` job needs the code and the store both, so no machine takes it yet; check and watch scripts are held, and the source self-update stands down. A run asked for by hand (`hive work --job ID`) does not start a job that needs the code here either. The image in `deploy/` sets it on every start ([Security notes](security.md#a-brain-without-the-code-braincode-none)). |
| `daemon.self_update` | `on` | `on`: the daemon rebuilds hive from the brain project's checkout after a landing touches the binary's sources ([Self-update](runner.md#services-and-self-update)); `release`: it installs the newer published release `update.latest_url` names instead, checked hourly, with no source and no cargo on the machine ([Releases](release.md#daemonself_update-release-a-machine-without-source)); `off` leaves hive alone. |
| `machine.reserve` | `off` | `on`: this machine takes only the jobs that need something it offers and leaves the rest of the queue to the other machines - the only Mac kept for the iOS app. Paired hands: `hive executor reserve NAME`. |
| `dependencies.security_updates` | `on` | `on`: the daemon reads every active GitHub project's open Dependabot alerts and queues one security update job per affected manifest ([Dependencies](landing.md#dependencies-security-alerts-and-the-release-age-rule)); `off` leaves the alerts to you. |
| `dependencies.major_updates` | `ask` | `ask`: a security fix that needs a major upgrade is a `finding` for you with Yes (upgrade it) / No (leave it to me), one recommended, among the decisions that need you on **Sessions** ([Dependencies](landing.md#dependencies-security-alerts-and-the-release-age-rule)); `auto`: the watcher queues it like any other security update, to the newest eligible version of the patched line. |
| `dependencies.min_release_age_days` | `3` days | A dependency version is adopted only once it has been published this long, in every project: a security update waits for the patched version to age before it is queued, and a local landing holds a branch that pins a younger one; a pull request is not read for versions ([Delivery](landing.md#dependencies-security-alerts-and-the-release-age-rule)). `0` turns the wait off. |
| `dependencies.alert_check_minutes` | `60` minutes | How often the daemon asks GitHub for a project's open Dependabot alerts. |
| `verify.lock` | `off` | `project`: a project's verifications (worker pre-commit hook, post-run check, the reviewer's check) take turns on a machine; `machine`: all of them do. For checkouts that share one build cache. |
| `baseline.retry_hours` | `6` hours | Baseline measurement retry after a non-transient failed baseline job. |
| `provider` | `copilot` | The model provider the built-in harness talks to: `copilot` (GitHub device login), `github-models` (GitHub device login or a token), `azure-openai` (Microsoft device login or a key) or one of the API-key providers `openai`, `anthropic`, `gemini`, `openrouter`, `groq`, `mistral`, `deepseek`, `xai`, `together`, `fireworks`, `cerebras`, `ollama`, `lmstudio`, `vllm`, or `custom` for any other OpenAI-compatible server (**Other providers** under [The harness](harness.md#the-harness-how-an-agent-runs)). |
| `provider.<name>.base_url` | the vendor's endpoint (`https://api.openai.com/v1`, `https://api.anthropic.com`, `https://generativelanguage.googleapis.com`, `http://127.0.0.1:11434/v1` for `ollama`, …; empty for `azure-openai` and `custom`) | Where one API-key provider sends its calls; while it keeps its default, the vendor's `*_BASE_URL` environment variable stands in when set. One row per provider name above except `copilot`. |
| `provider.custom.no_key`, `provider.custom.api_key_header` | `off`, empty | How the `custom` provider authenticates: `no_key` `on` calls the server without a key the way the local servers do; `api_key_header` names a header (`x-api-key`, `api-key`) the key travels in raw instead of `Authorization: Bearer`. |
| `provider.azure-openai.tenant` | `organizations` | The Microsoft Entra tenant the `azure-openai` *Sign in with Microsoft* device code uses: `organizations` (any work or school account), `common`, `consumers`, or a tenant id or domain; `AZURE_OPENAI_TENANT_ID` or `AZURE_TENANT_ID` stands in while it keeps its default. |
| `provider.retry_after_cap_s` | `60` seconds | Maximum provider rate-limit header wait before jitter; the retry backoff still floors the wait. |
| `provider.max_body_mb` | `8` MiB | Successful provider response body cap; exceeding it fails the call as non-retryable. |
| `provider.max_request_mb` | `1` MiB (`0` off) | How big one request - the conversation with its tool results and images, plus the tool schemas, as the harness estimates them - may grow before a run or chat turn compacts the older conversation whatever the token count says, so a long conversation stays under what the gateway takes: Copilot times out reading a body of about 1.5 MiB (`Timed out reading request body`, HTTP 408) long before a 1M-token window is full. A request the provider still refuses as too large is compacted and sent again, then its older observations collapsed and sent once more, before the turn stops (**Compaction** under [The harness](harness.md#the-harness-how-an-agent-runs)). `--max-request-mb N` for one run. |
| `harness.max_steps` | `60` | Model calls one worker run (or one chat turn) may make before the harness stops it; `none`, `off` or `unlimited` lifts the cap and leaves the run to the wall clock, the cost cap and compaction. |
| `harness.task_max_steps` | - | Model calls a `task`, `improve` or `experiment` run may make before the harness stops it. Empty keeps these kinds on `harness.max_steps`, so a task can get a larger budget without the short kinds (answer, ballot, reflect, onboard) getting the same. |
| `harness.step_timeout` | `300` seconds | Wall-clock cap on one command the model runs. A command that hits it is killed with its process group and comes back with return code -1, what it printed by then (cut with the tail favoured) and a line telling the model to narrow the command, wrap it in `timeout`, pipe through `head` rather than `tail`, or run it in the background (**Step timeouts** under [The harness](harness.md#the-harness-how-an-agent-runs)). |
| `harness.commit_timeout` | `1500` seconds | Wall-clock cap on a `git commit`/`merge`/`rebase`/`cherry-pick`/`am` whose pre-commit hook is the runner's verify gate; never below `harness.step_timeout`, capped by the run's remaining minutes. A step that still times out tells the model the verify gate was running (and how long it waited for the verify lock) instead of the generic retry hint. |
| `harness.output_limit` | `20000` characters | Command output kept per step; longer output is cut in the middle. |
| `harness.trim_keep_recent` | `8` results (`0` off) | Tool results a run or chat sends whole in each request, counting back from the latest; older ones longer than `harness.trim_over` characters reach the model as their first and last 750 characters around a marker, and it is told to rerun a command when it needs one whole. Only the request is trimmed: the conversation, the trajectory and the session's steps keep every output in full. Measured over three days of owner task runs, results older than the eight most recent held 84% of the result characters of an average 79,000-token request, and the defaults take about 14,000 to 18,000 tokens out of such a request (**Trimming older results** under [The harness](harness.md#the-harness-how-an-agent-runs)). |
| `harness.trim_over` | `4000` characters (`0` off) | How long an older tool result may be before a request trims it; about the 80th percentile of measured results, above which two thirds of all result characters sit. |
| `harness.format_retries` | `1` | Prose-only native-harness replies corrected without consuming `harness.max_steps` before later format errors count normally. |
| `harness.context_window` | `0` tokens (= the model list) | The context window the harness measures `harness.compact_at` against and collapses observations harder past 80% of; `0` reads the window the provider lists for the chosen model - 1M for the Claude and Gemini models that take it - and a model that lists none is taken as 128,000. `hive harness run --context-window N` overrides it for one run. |
| `harness.compact_at` | `50` percent (`0` off, `95` at most) | Where in the context window a native-harness run asks the model to summarise the older part of its conversation and replaces those messages with the summary (**Compaction** under [The harness](harness.md#the-harness-how-an-agent-runs)); a request past `provider.max_request_mb` compacts whatever the percent. `--compact-at N` for one run. |
| `harness.compact_model` | empty (= the run's model) | The model that writes the compaction summaries. A cheaper one saves money on the providers that bill per token - each summary reads up to about 30,000 tokens of transcript - while Copilot bills per request, so there it saves time rather than credits. `--compact-model M` for one run. |
| `harness.reasoning` | `default` (`minimal`, `low`, `medium`, `high`, `xhigh`, `max`) | The reasoning effort a native-harness run asks of the model, sent as `reasoning_effort` to the OpenAI-compatible providers and to Copilot for the models that take it; `default` sends nothing (**Reasoning effort and prompt caching** under [The harness](harness.md#the-harness-how-an-agent-runs)). `--reasoning LEVEL` for one run. |
| `harness.instructions` | `on` | A native-harness run reads the owner's `~/.hive/AGENTS.md`, the clone's `AGENTS.md`, `CLAUDE.md`, `GEMINI.md`, `.github/copilot-instructions.md` and its rules (`.hive/rules`, `.claude/rules`, `.github/instructions`) into its system prompt; path-scoped rules and nested `AGENTS.md` files arrive with the files they cover. |
| `harness.mcp_tools` | `on` | A native-harness run offers the project's enabled MCP servers' tools to the model as `mcp__<server>__<tool>`. |
| `harness.skills` | `on` | A native-harness run offers the `skill` tool over the clone's skill folders and the project's `hive skill` registry. |
| `harness.hooks` | `on` | A native-harness run runs the hooks in the clone's `.hive/hooks.json` and the owner's `~/.hive/hooks.json`. |
| `harness.subagents` | `on` | A top-level native-harness run may hand a sub-task to a bounded helper run through the `subagent` tool. |
| `harness.memory` | `on` | A native-harness run reads `~/.hive/memory/<project>.md` and `~/.hive/memory/user.md` into its system prompt and offers the `memory` tool (**Memory** under [The harness](harness.md#the-harness-how-an-agent-runs)). `--no-memory` for one run. |
| `harness.tasks` | `on` | A top-level native-harness run with a store offers the `task` tool: an agent files tasks on the board under its own name, with the conversation or job it came from as the origin ([Tasks an agent files](board.md#tasks-an-agent-files-the-task-tool)). `--no-tasks` for one run. |
| `harness.teach` | `off` | Teacher mode (**Teacher mode** under [The harness](harness.md#the-harness-how-an-agent-runs)): the agent still does the work, but explains the why of each design or coding choice as it goes, for a junior reading along; a job reports `LESSON:` lines that become `lesson` posts on the board. `--teach` / `--teach-off` for one run. |
| `harness.web_search` | `chat` | Where the model may search the web with the `web_search` tool (**Web search** under [The harness](harness.md#the-harness-how-an-agent-runs)): `chat` offers it in `hive harness chat` and not to jobs, `on` to jobs too, `off` nowhere. `--web-search` / `--no-web-search` for one run. |
| `harness.fetch_allow` | empty (the tool is not offered) | Hosts the `fetch` tool may read web pages from, comma-separated, `*.` for subdomains. |
| `harness.deny_tools` | empty | Permission rules every run refuses outright, comma-separated: `bash(rm *)`, `read(.env*)`, `write(*.lock)`, `subagent`; a tool denied whole is not offered. Jobs get it as `--deny-tool`. |
| `harness.allow_tools` | empty | Permission rules `hive harness chat` runs without asking: `bash(git *)`, `edit(src/*)`, `mcp__github__*`; a deny rule wins. Jobs ask nobody, so it changes nothing there. |
| `worker_model` | empty (the runner's default) | Model of the runs that change code: task, improve and experiment jobs. Also the loop's measurements while `measure_model` is empty, and every other run while `light_model` is empty. |
| `light_model` | empty (= `worker_model`) | Model of the light runs: lead, answer, ballot, reflect, onboard and clean jobs, the sealed held-out call and the executor login check. A cheaper model here leaves the strong one to implementation. |
| `measure_model` | empty (= `worker_model`) | Model the self-improvement loop measures fixtures with: every baseline, experiment and landing re-measure. It is part of the evaluator, so a change re-measures every baseline; while it is pinned, a `worker_model` change keeps them. Empty measures with the model the workers use, so the tree is tuned for the agent that ships it. |
| `worker_reasoning` | empty (= `harness.reasoning`) | Reasoning effort (`default`, `minimal`, `low`, `medium`, `high`, `xhigh`, `max`) of the runs that change code and of a worker-class agent; `default` sends nothing. Jobs get it as `--reasoning`. |
| `light_reasoning` | empty (= `harness.reasoning`) | Reasoning effort of the light runs and of a light-class agent, so the cheap model can also think less. |
| `measure_reasoning` | empty (= `worker_reasoning`) | Reasoning effort the loop measures fixtures with. Like `measure_model` it is part of the evaluator: a non-default value enters the baseline key, so a change re-measures every baseline. |
| `board.stale_days` | `7` days | Board hygiene retires an open suggestion this old when its non-empty `files` list names only paths absent at the project's HEAD. |
| `schedule.script_timeout_minutes` | `20` minutes (minimum `1`) | How long a check or watch script (`hive schedule add --kind check\|watch --script`) may run before the daemon kills it and counts the run as a failure: a red check, a broken watcher. Under `verify.lock` a check also waits up to `minutes_per_job` for the lock first. |
| `schedule.scripts_per_tick` | `2` scripts (minimum `1`) | Check and watch scripts the daemon runs at once, off its loop, the longest overdue first; the rest wait until one ends, and none starts while the machine is saturated. |
| `manifest.load` | `on` | Whether the daemon reads each project's own Hive files - `.hive/automations/<name>.yaml` and `.hive/hive.yaml` on the default branch - and the `SKILL.md` folders beside them (`.hive/skills`, `.claude/skills`, `.github/skills`, `.agents/skills`) whenever a commit changes them: the schedules the files name are added, updated, paused and ended in the store, the skills join the `hive skill` registry under the project that keeps them and are offered to the agents of every project, and what a file gets wrong is a problem on the project board, never a stopped schedule. `off` leaves the files to the harness, which still offers the skill folders to the model. |
| `lead.suggest_days` | `30` days (`0` turns it off) | Days before the daemon asks the owner again to seat a role lead (`hive lead add`) for a concern of a project nobody owns: a self-improvement loop with no `rsi` lead, code landing without docs and no `docs` lead, a dependency manifest with no `security` lead, no check or watcher and no `monitor` lead. One question per project per pass, on the board thread `lead/<role>`; a yes on it seats the lead. Nothing is asked while `owner.presence` is `away`, except that the `security` seat is then seated unasked, once, and said so on the thread `lead/security`. |
| `lead.default_roles` | `rsi,tests` (`none` turns it off) | The role leads every project gets without being asked, as role words separated by commas. On its next pass over a project that never had a lead for one of them, the daemon seats it, says so as a `result` on the board thread `lead/<role>` and queues its first sitting, whether the owner is present or away. A seat the owner ended, paused or declined on a project is never seated there again. A word that is no role of a project is skipped with a line in the log. |
| `toolkit.suggest_days` | `30` days (`0` turns it off) | Days before the daemon asks the owner again about a tool or skill a project's shape asks for (`hive toolkit`), one question per project at a time on the board thread `toolkit/tool-<name>` or `toolkit/skill-<recipe>`; a yes adds it. While `owner.presence` is `away` nothing is asked: a drafted skill or a tool without a secret is added and said so on the thread; a tool that needs a secret waits for the owner. |
| `goal.recheck_days` | `14` days (`0` turns it off) | Days between the daemon's re-drafts of each project's goal. A model side-call drafts a goal from the README, the docs, recent commits, accepted ADRs, the goal readings, the tasks and the owner's words; a draft that differs from the goal in force, the waiting proposal and every dismissed draft is posted on `goal/amend` for the owner's yes and never set silently. An accepted ADR, the owner's direction or a drift/stale/reached review re-drafts sooner (at most every six hours); the last check is kept in `meta` (`goal.recheck.<slug>`). The proposal shows on the console's Sessions strip of hard stops and Project > Overview (docs/board.md). |
| `goal.review_days` | `7` days (minimum `1`) | Days between the lead's readings of the project goal. `hive goal review` and the hub's goal panel score the last work against the goal from the store and blend in the lead's latest reading (a `finding` on `goal/review` with a `Score: NN` line) while it is this recent; older, and the lead's brief asks for a new one. |
| `evolve.limits` | `none` | Optional loop budget such as `cycles=20,hours=48`; `none` does not remove runner caps. |
| `hub.allow_remote` | empty (this machine only) | The `https://` origin of a front you run yourself; Hive ships none (ADR-071). While set, the hub's front relay listener (`hive hub --front-port N`, 127.0.0.1 only) serves reads and accepts a write only when a registered member's passkey signed it over a nonce from `GET /api/v1/nonce`; empty closes the relay (403). Counts only when the owner set it - an agent's value is ignored. See [Reaching the console from anywhere](console.md#reaching-the-console-from-anywhere) and [security](security.md). |
| `hub.hosts` | empty (localhost and IP addresses only) | Extra host names the console answers to, separated by commas, for a proxy of yours that forwards a name to 127.0.0.1. Every other `Host` gets 403, which stops a web page that points a name of its own at 127.0.0.1 (DNS rebinding). The routes a hand calls are exempt. Counts only when the owner set it. See [security](security.md#loopback-only). |

The team secret vault (ADR-070 step 4) adds no setting. What a job may be
granted is the project's recipe `secrets:` list, and values are set with
`hive secret set` or the hub's Settings → Secrets panel. See
[Team secrets](harness.md#team-secrets-the-vault).

The drafting, held-out directory and variant-loop gates (`evolve.draft_hours`,
`evolve.heldout_dir`, `evolve.canary_share` and the rest) are listed with
their defaults in [Evolve settings](evolve.md).

These are defaults, not the owner's effective values. Read those with
`hive settings get NAME` or `hive settings list --json` (also includes
defaults, validation rules and descriptions). The rule is that only the
owner changes caps. It is a rule and not a lock: the program does not refuse
`hive settings set` for a cap or an `evolve.*` setting from an agent's
shell, and the event log records who ran it
([security.md](security.md#agents)). Neither an unlimited loop nor these
docs adds a measurement-wide credit budget.

Applicability notes for the historical legacy fixtures (F03, F08) live in the
`EVO-archive` record (`hive record show EVO-archive`).
