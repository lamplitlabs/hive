# Delivery: every branch becomes a pull request

Workers commit in their own clones and never push; the runner copies each
job's commits to a `hive/<agent>/<job>` branch in your checkout. From there
the daemon delivers: every finished branch is pushed to the project's upstream
and becomes a pull request against the upstream default branch, a `review` job
reads it and merges it or hands it to you ([The reviewer](review.md)), and the
daemon fast-forwards the local default branch from the upstream on every pass.
Nothing merges into the local default branch any more: the forge holds the
merge, the review and the pipeline, and the checkout follows it. (A project
with no upstream at all - no remote for its default branch and no `origin` -
has no forge to hold them, so its finished branches land locally as before;
the daemon says so in its delivery line and `hive land --dry-run` says so
per project.)

A finished branch's way to the local default branch, with the event each step
records:

```text
┌────────────────────────┐ push, gh pr create ┌────────────────────────┐
│ finished branch        │ ─────────────────→ │ pull request on        │
│ in your checkout       │      land.pr       │ the upstream           │
└────────────────────────┘                    └───────────┬────────────┘
                                            review.queued │
                                                          ↓
┌────────────────────────┐  hands it to you   ┌────────────────────────┐
│ you: Needs your review │ ←───────────────── │ a review job           │
│ and the Merge button   │    review.owner    │ reads the diff         │
└───────────┬────────────┘                    └───────────┬────────────┘
            │ review.ask                            merge │
            ↓                                             ↓
┌──────────────────────────────────────────────────────────────────────┐
│                merged on the upstream (review.merged)                │
└───────────────────────────────────┬──────────────────────────────────┘
                                    │ next delivery pass: land.merged
                                    ↓
┌──────────────────────────────────────────────────────────────────────┐
│       local default branch fast-forwarded (land.fast-forward)        │
└──────────────────────────────────────────────────────────────────────┘
```

The **Merge** button is on the task or the session the pull request belongs
to. A pull request that belongs to neither has no button: you merge it with
`hive review merge <n> --by owner` or on GitHub
([Your part](review.md#your-part)).

Before this (ADR-024) the daemon merged each finished branch into the local
default branch itself - verify command first, fast-forward or a `Land …` merge
commit - and `landing.push` said whether the result went further. [What
changed and why](#what-changed-and-why) has the measured reasons; the rest of
this page describes the flow as it is now. The page keeps its file name so
links to it stay valid.

## What is delivered and when

Which finished work is pushed as which branch, and the kind of pull request it
becomes; a follow-up after a review opens none and goes onto the pull request
it fixes:

```text
 finished work                branch pushed          pull request

┌─────────────────────────┐                         ┌──────────────────┐
│ a task's finished jobs  │ ─ hive/task-<id> ─────→ │ kind task        │
├─────────────────────────┤                         ├──────────────────┤
│ a job with no task      │ ─ hive/<agent>/<job> ─→ │ kind job         │
├─────────────────────────┤                         ├──────────────────┤
│ a kept experiment       │ ─ evolve/<id> ────────→ │ kind experiment  │
├─────────────────────────┤                         ├──────────────────┤
│ a conversation's branch │ ─ hive/chat-<id> ─────→ │ kind proposed    │
├─────────────────────────┤                         │                  │
│ a branch named by hand  │ ─ the branch itself ──→ │                  │
└─────────────────────────┘                         └──────────────────┘

┌─────────────────────────┐                         ┌──────────────────┐
│ a pr-fix follow-up      │ ─ onto the head of ───→ │ the one it fixes │
└─────────────────────────┘                         └──────────────────┘
```

A delivery pass runs inside the daemon's maintenance pass (its stage is named
`delivery` in the pass summary) - every tick, on its own thread, so a slow
`gh` call never holds dispatch, heartbeats or STOP - and by hand as `hive
land`. It delivers four kinds of work:

| Kind | What | Branch | When |
| --- | --- | --- | --- |
| `task` | the owner's task: every job the lead cut for it, as one pull request | `hive/task-<id>`, built in a scratch worktree (`.git/hive-task-pr/<task>`) from the default branch plus every finished job branch of the task, each merged with its own merge commit in finished order | once no job of the task is queued, waiting, running or blocked and at least one finished job has a branch that no pull request carries yet; the branch is rebuilt and pushed again, and the same pull request updated, when a later job of the task finishes |
| `job` | one finished job that belongs to no task: suggestion work, a security update, a lead's or a schedule's job, a pipeline or setup fix, research, a handoff | `hive/<agent>/<job>`, pushed as the runner wrote it | when the job is `done` with a branch; a branch that moves while its pull request is open is pushed again and the pull request updated |
| `experiment` | a kept evolve experiment | the experiment's branch | when the measurement says keep ([Evolve](self-improvement.md#evolve)); the measurement summary is the pull request body |
| `proposed` | a branch proposed by hand, or a conversation's branch | the branch itself; `hive/chat-<id>` for a conversation | `hive land --project X --branch B` at once; a conversation branch once it holds commits the default branch lacks and its last commit is older than ten minutes, so an agent still at work does not get a pull request of half its change |

What is not delivered: a job's branch while another job of its task is still
queued or running (the task is one pull request, so the reviewer reads the
whole change once) - and a job counts as running while its run is, whatever
its status says, because the worker marks the job done itself when its
session ends and names the branch the runner creates only once the run's
verification has passed, up to forty minutes later (nine holds in one day
were a task "branch" that did not exist yet) - a job that ended without a commit (there is nothing to
deliver; the job is simply done), a failed run (its commits were never
verified; the job is retried as before, see [Recovery](recovery.md)), and a
`review` job, which changes nothing in the project and has no branch of its
own - and, while `landing.ui_report` is `require`, a conversation branch
whose change has a face and whose session left no before/after report: the
session is woken once with what to do, and its pull request opens when the
report shows the change, or an hour after the ask for the owner to merge
([Before/after reports](reports.md)). The first push of a branch is a plain `--force` (the branch is Hive's
own); a push onto an open pull request is `--force-with-lease` against the
commit the last push left there, so a branch someone moved on the forge is
not overwritten. After a hold for a failed push or forge call, and until
the work is delivered, a try reads the branch on the upstream first and
forces nothing ([When delivery fails](#when-delivery-fails)). A pass opens at most ten pull requests per project
(GitHub's secondary rate limit is on creations; the rest wait a tick),
tries at most three held deliveries again, the oldest hold first ([When
delivery fails](#when-delivery-fails)), and reads every open one.

### Work for a closed task

A task that is `done` or `cancelled` gets no pull request, and a job whose
source is `task:…` is never delivered on its own. So such work is stopped
before it runs, not after (TASK-140):

- `hive job add --source task:<id>` (and every internal queue) refuses a
  source that names no task of the job's project - `task:126:followups`
  once ran 65 minutes and nothing delivered it - and a source whose task is
  `done` or `cancelled`. The refusal names the fix: file the follow-up as a
  new task and queue its jobs under that task's id. Of the three paths -
  reopen the finished task, deliver the branch on its own, or refuse - Hive
  refuses: a `done` task's pull request merged, and reopening it would turn
  the owner's closed record back into open work behind their back; a
  `cancelled` task was declined by the owner; and a branch delivered on its
  own would skip the task's end-to-end check and the reviewer's view of the
  whole. A new task is visible to the owner, is planned like any other, and
  gets its own pull request.
- A queued job of a closed task is not leased: the lease ends it `cancelled`
  with `TASK-NNN is done: a closed task takes no more runs; ...` (a
  `job.cancelled` event by `lease`).
- `hive job finish JOB queued` and `hive job retry` refuse a blocked, failed
  or cancelled job of a closed task.
- `hive task cancel` cancels the task's queued and blocked jobs and asks the
  run of a leased one to stop, as the owner's **Cancel run** does; the run's
  watch also stops a run whose task is cancelled before its harness session
  exists. The run ends `cancelled by the owner`.

A step that finished anyway and whose branch is not on the default branch
when its task is `done` stays in the checkout, and you are asked once for
that branch at that commit whether to keep or delete it (`land.stale`,
TASK-479). *Keep the branch* is recommended and changes nothing. The daemon
acts on the pick itself (`land.stale-answered`); no job is queued, because a
worker has only a clone and cannot reach the checkout. It deletes the branch
only when you picked it yourself, the branch still stands at the commit you
were asked about, no open pull request, job or reopened task needs it, and no
worktree has it checked out or is rebasing it. The commits are saved first under
`~/.hive/patches/<slug>/`, as a patch, with a git bundle beside it when they
hold a merge (a patch leaves merges out); both are kept for
`daemon.sweep_keep_days`. When any of this fails the branch stays, and the task's
conversation says why, once. A commit added to the branch later is a new
question. The copy of the branch on a remote is never touched. To get a
deleted branch back, run `git fetch <file>.bundle <branch>:<branch>`, or
`git am <file>.patch` on a new branch.

The measured share: of the 260 landings on one machine in the seven days
before this flow, 22 (8%) were task work and 238 were everything else -
suggestion jobs 120, security updates 39, lead idle work 21, role leads 17,
schedules 11, red-base fixes 7, pipeline fixes 7, research 6, handoffs 3,
others 7. PR #53 (the per-task pull request) covered the 8%; this flow covers
every finished branch.

## The pull request

A pull request is Hive's words about the work before its diff, so the
reviewer and you read what was meant first. A task's is titled `<task id>:
<task title>`; its body names the task, lists the jobs with their branches
and says that the reviewer reviews it, that the result is checked after the merge and
that closing it unmerged sends the task back to its lead. A job's is titled
with the job's title; its body is the worker's result summary (cut at 4,000
characters) followed by the job's id, kind and source (`suggestion:…`,
`security:…`, `pipeline:…`) and its branch, so the reviewer knows what the
change set out to do. An experiment's carries the measurement: the experiment
and archive ids, the summary with the baseline and the variant scores, the
fixtures that moved and the verdict, and the job and branch; merging it
finalizes the experiment. A proposed branch's title is, in this order,
the one given with `hive land --branch B --title T`, the title of the
session's before/after report (`report.json` in its artifacts folder), or
its last commit's subject. Its body opens with the text given with
`--body-file F` or else the report's summary, checks and notes, then says who
proposed it (a conversation by id, or `hive land --branch` by hand) and lists
the commits it adds over the upstream default branch. Every push to the open
pull request (`hive land --branch` again, or the daemon's pass) writes the
title and body again from the same sources (`gh pr edit`), so the commit list
is whole; a title or body given by hand is kept for those later pushes, and
given when nothing new is pushed it is written at once. A report written
before the branch's last pull request merged or closed belongs to that one and
is not used. A job's, task's or experiment's pull request keeps the title it
opened with.

The commits are the runner's: each carries its `Hive-Agent`, `Hive-Job` and
`Hive-Executor` trailers and the run key's signature, and `hive verify
<ref>` checks that they match the run that made it (ADR-022; `hive signers`
lists the trusted keys). The trailers come from a `prepare-commit-msg` hook
the runner writes into the job's clone (on a hand, its `key` verb): it adds
them with `git interpret-trailers --no-divider --if-exists addIfDifferent`,
so neither a last paragraph of `Word: text` lines nor a `---` line in the
message hides them, reads them back, and refuses the commit with one sentence
when one is still missing. A commit that reaches the landing without them is
refused, and its work is kept on `hive/<agent>/<job>-failed` and in a patch.
The `land.pr` event names the pull request (`number`,
`url`, `title`), the branches (`head`, `base`, `remote`), the commits (`from`,
the merge base with the default branch; `to`, the head pushed; `commits`, how
many between them), the `jobs` it delivers, whether the pass `opened` the pull
request or updated an open one, and the ids of the work: `task`, `job`,
`experiment` with `archive` and `run_id`, or `conversation`. A follow-up
pushed onto an open pull request after the reviewer asked for changes
([The follow-up after changes](review.md#the-follow-up-after-changes)) is a
`land.pr` with `opened` false and `fix` naming the follow-up job.

## Stacked pull requests

A project's pull requests that depend on each other form a stack. New
work goes onto the default branch beside the open pull requests unless it
truly depends on one of them: it holds commits of that pull request past
the default branch (it was started from that branch, or built on it
before), or the two do not merge cleanly together (`git merge-tree`).
Whatever git cannot read is taken as a dependency, as before. Until
TASK-212 every pull request was stacked on the one before, independent or
not, and 17 (#359-#378) waited in one chain behind #359 when its review
went to the owner on 1 December. When the work does depend on an open
pull request, the next one is built on it rather than beside it: a task's branch
is rebuilt from the head of the open pull request instead of the default
branch, a job's, an experiment's or a hand-proposed branch has that head
merged in (a merge commit on Hive's own branch, in a scratch worktree),
and the pull request is opened with `--base` the open pull request's branch.
Two open pull requests therefore never hold changes to the same lines that
meet for the first time at merge time. The one a new pull request goes on is
the **top**: the newest open stacking pull request it depends on; its `land.pr` records
the branch as `base` and the pull request as `stack_on`. A conversation's
pull request (`hive/chat-<id>`) is never stacked and never stacked on: the
hub keeps its branch checked out in a worktree of its own, so nothing is
merged into it and nothing is built on it. It targets the default branch
whatever is open, and the next pull request of another kind goes on the
task or job pull request below it. An experiment's pull request
(`evolve/<id>`, kind `experiment`, and any `evolve/` branch proposed by hand)
stays out of the stack the same way: the experiment was measured on the
default branch, so its branch goes out based on the default branch, never
on another open pull request, and nothing is built on it - a pull request
merged into a pull request strands its change when the one below is closed
or squashed ([Experiment pull requests](#experiment-pull-requests)). A
`hive review`'s fix goes onto the pull request it fixes, wherever that
stands.

A worker may build on the stack itself: a follow-up task whose brief names
the sibling's branch and commit (TASK-078 on TASK-077's, 2026-11-05) puts
its clone on that commit and commits on top. The landing's identity check
(ADR-022) then answers only for the commits past the default branch as it
stands now and past Hive's own `hive/*` branches - never a conversation's
`hive/chat-*`, which nothing is built on, never a run's kept work
(`hive/<agent>/<job>-failed`, `-failed-<machine>`, `-unchecked`, and the
`<branch>-refused` a refused landing keeps its commits on beside the patch:
commits whose check failed, was refused or never ran), and never the branch under
check itself. The sibling's commits passed that check when their own branch
landed, and carry their own run's signature for `hive verify`; the run log
says `N of the M commit(s) are already on the project's own branches` and
the delivery stacks the pull request on the sibling's as it would any other.
Until 2026-11-05 the check judged every commit past the clone's base as this
run's, and refused the whole branch with `authored by quartz-14, not
cinder-15` after 24 minutes of finished work - also when the sibling's pull
request had merged while the run was on, since the base stays where the
clone started.

The stack is plain git branches and explicit bases, nothing a forge keeps
for Hive. When the pull request below merges, the pass moves every pull
request that targeted its head onto its own base (`gh pr edit <n> --base`;
the default branch when the merged one was the bottom) and writes a fresh
`land.pr` for each with the new `base`, `stack_on` for the new one below or
absent, `opened` false and `retargeted_from` naming the old base; a forge
failure leaves no event and the next pass tries again. The merge below
keeps its branch on the upstream while a pull request is based on it
(`review.merged` names them in `branch_kept_for`): GitHub closes, and never
reopens, the pull requests whose base branch an API merge with
`--delete-branch` deletes - #170 was lost that way when #168 merged. Every
pull request the forge still has open counts, whatever its review said: one
under a "changes" verdict whose fix job is running, one whose approved
merge waits, one handed to you - only a merge or a close takes it off the
list (#267 was closed for good when #266 merged while its fix job ran).
Once
the pass has moved every pull request off it, it deletes that branch,
leased on the merged head (`<head> deleted on origin` in the log).
A pull request below whose review went to the owner (`review.owner` is its
latest review state) no longer holds the pull requests above it. Each one
stacked on it that does not need it is rebuilt onto the blocked one's base
without its commits - the same rebuild a closed one gets, described next -
force-pushed and retargeted, while the blocked one stays open and waits for
you. The fresh `land.pr` carries `unstacked_from`, `land.pr-unstacked` names
the blocked pull request, the origin is told once, and the reviewer takes
the moved pull request on its own (the log says `#8 moved off #7, which
waits for the owner: rebuilt on main`). One whose own commits were made on
top of the blocked one's work, or that conflicts without it, truly depends
on it and stays: `land.pr-kept-stacked` says why once for those heads
(`#8 stays on #7: ... so it depends on it`), and it is reviewed after the
blocked one, as before. A rebuild that conflicts is held the way a closed
base's is.

A pull request below that is closed unmerged leaves its commits in the one
above, and moving that one down would carry the rejected work into the
base through its merge; so the pass rebuilds it instead: the branch as the
forge has it is fetched and rebuilt onto the new base in a scratch worktree
the way it was built in the first place - by merging. Each merge on the
branch's first-parent line past the point it left the closed branch is made
again on the new base with the same side (`git merge --no-ff`), so the job
commits are reached as the worker signed them and a join's merge commits
keep their resolution (a conflicted file the dropped commits never touched
takes the resolution the original merge recorded). Only a branch that is
not such a line of merges has its own commits replayed instead (TASK-143:
#299's join could not be replayed onto main one commit at a time and was
held for the owner so). The result is force-pushed to the same branch
(`--force-with-lease` on the head fetched), and only then is the pull
request retargeted. A fresh `land.pr` records the new `base`,
`from`, `to` and `commits` with `rebuilt` true, `land.pr-rebuilt` names
what was dropped, and the origin is told once - a task in its conversation,
a conversation in its transcript. The project's check runs on the new head
and the reviewer reads it again. Each pull request stacked on a rebuilt one
is rebuilt the same way on its new tip, so the whole stack above loses the
commits. A rebuild that conflicts changes nothing: the pull request keeps
its base and head, a `land.pr-held` hold names the closed pull request and
the files, the origin is told what to do by hand, and the pull requests
above it are left alone. When that is done by hand - a branch rebuilt on the
default branch, force-pushed and the pull request retargeted on the forge's
page - the pass reads the forge's base (`baseRefName`) on its next poll: an
open pull request recorded as stacked whose base on the forge is the default
branch, whose pull request below is no longer open and whose head no longer
holds that one's commits gets a fresh `land.pr` without `stack_on`
(`forge_base` true, `retargeted_from` the old base; the log says `#8
targets main on the forge without #7's commits; recorded off the stack`),
so the reviewer takes it and nothing waits on a pull request that will
never merge. While the one below is still open, or the head still holds its
commits, the record stays as it is. The rebuild moves the pull request's branch only;
a job branch that held the replayed commits stays where it was. A later
build of the task - a follow-up job cut from the rebuilt head - does not
merge such a branch again: a job branch whose own commits past the base
(merges left out) are all in another side of the build already, by
ancestry or as the same patch (`git cherry`), is passed over. Merged again,
the old copies conflicted with the follow-up's edits of them, and #268 was
held for you so. A merge conflict with the pull request
below - rather than with the default branch - goes where a conflict went
before: a task's branch to a rebase job whose brief names the pull request
it must go onto, a job's branch to a `land.pr-held` hold that names the
files and the pull request.

Merging a stack needs merge commits, which is what Hive's reviewer and the
hub's Merge button use (`gh pr merge --merge`). A squash would land the
lower pull request as one new commit the upper one does not have, and the
upper would show the lower's changes again as its own. The reviewer takes
the stack bottom up: only a pull request whose base is the default branch
is queued for review (the log says `#8 stacked on #7: reviewed after #7
merges` for the rest); `hive review merge 8`, and the Merge button, refuse
a stacked pull request and name the one that must merge first - after
reading its base from the forge: one the record still has stacked but the
forge has on the default branch (rebuilt by hand, the delivery's pass not
yet run) is merged, `--by owner` included, and a forge that cannot be read
leaves the refusal standing; `hive
review list` shows `stacked on #7` on its line. Nothing you merge yourself
by hand needs a different order: merge the bottom and the pass moves the
rest down within a pass.

## Experiment pull requests

Each pass looks after an experiment's open pull request
(`crates/hive-runner/src/delivery/experiments.rs`) on top of what any open
pull request gets:

- **Its change is on the default branch already** - landed by a squash, a
  cherry-pick, another pull request, or a merge the forge did not record as
  this one's: merging the head would change nothing (`git merge-tree` of the
  default branch and the head gives the default branch's own tree; after
  the default branch was squashed to a new root, from the base the pull
  request was delivered on). The pass closes it with a comment naming the
  commit that holds its change (`gh pr close <n> --comment`; the commit with
  the same patch when there is one, else the newest that touched its files),
  records `land.pr-closed` with `reason` `superseded` and `superseded_by`,
  moves any pull request built on it onto its base, and deletes its branch
  on the remote (`--force-with-lease` on the head it judged, so a push made
  since keeps it) and in the checkout.
- **Open three days with no push** (`STALE_DAYS`, from its newest
  `land.pr`): one based on the default branch that lacks the default
  branch's tip takes it in and is pushed (`land.pr-refreshed`, as for a
  conflict), which restarts the clock; one that does not merge cleanly, or
  that stands on another pull request, is closed with a comment saying why
  (`land.pr-closed`, `reason` `stale`). Its branch stays on the remote, and
  the experiment can be planned again on the default branch.

A forge or push failure leaves no event and is tried again next pass.

## Polling and bookkeeping

Each pass asks GitHub about every pull request Hive opened and has no verdict
for yet (one `gh pr list --state all` per repository, `gh pr view <n>` for a
number the list missed; both read `state`, `mergedAt`, `url`, `headRefName`,
`headRefOid`, `mergeable`, `mergeStateStatus` and `statusCheckRollup`):

- **Merged** - `land.merged`, with `merged_at` from GitHub. The jobs' branches
  are cleared (nothing of the work waits any more; the hub's row leaves *In
  review*) and the local copies deleted - unless a worktree has one checked
  out, which the line says - a task waits in `review` for an independent
  check of the merged change and is done when it passes (its delivery line
  reads *Merged*, [Tasks and jobs](concepts.md#tasks-and-jobs)), a kept experiment is finalized the way a local
  landing finalized it ([Evolve](self-improvement.md#evolve)), and the local
  default branch is fast-forwarded from the upstream at once rather than when
  the fetch memo runs out. Whether the reviewer merged it or you did, the
  event is the same; the reviewer's own record is `review.merged`
  ([The reviewer](review.md)). The pull requests stacked on it move onto its
  base ([Stacked pull requests](#stacked-pull-requests)). A conversation's
  pull request (`hive/chat-<id>`) finishes the conversation as well: the
  pass says so on the bus (`chat.finish`, subject the conversation, with the
  text *pull request #N merged into main; this session is finished*) and the
  hub's wake loop ends the session there - after a turn in flight, never
  through it - and writes the text into the transcript; a hub that was down
  picks the event up from its cursor when it starts ([Sessions](console.md#sessions)).
  A session with a sub-session still at work - working, waiting for you, or
  stopped by a restart - stays open instead, with a note naming each one
  (*Hive kept this session open: ... is not done*): the sub-session's report
  comes back to it, its agent's join may add commits to the branch, which go
  out as a new pull request, and its agent or you finish it.
- **Closed without merging** - `land.pr-closed`. The branches are cleared
  too; a task goes back to *in progress* with a message in its conversation
  that says the pull request was closed and that its lead reads why on the
  pull request and plans what comes next. A conversation gets a note in its
  transcript (*closed without merging; nothing is marked done; the branch
  stays on the remote; write here to carry on*) and stays as it was, its
  agent gets no turn; anything else is only the log line. The branch stays
  on the remote, so nothing is lost and nothing delivers it again; a new job
  of the task makes a new pull request. The pull requests stacked on it are
  rebuilt without its commits and moved onto its base
  ([Stacked pull requests](#stacked-pull-requests)).
- **Open** - where the review stands is the reviewer's record
  (`review.queued`, `review.owner`, `review.changes`), and the hub reads both
  ([Where the work stands](#where-the-work-stands-in-the-hub)). What the
  reviewer cannot fix - a head the base moved away from, checks that fail -
  is looked after here, once per head ([After the pull request
  opens](#after-the-pull-request-opens)).

The pass remembers what it delivered in the event log alone: the newest of
`land.pr`, `land.merged` and `land.pr-closed` for a task, job or branch says
whether a pull request is open, so a daemon restart loses nothing, and the
`land.*` rows of `hive events --project <slug>` are the whole history.

`gh` is the GitHub CLI logged in on this machine; its login never reaches git.
A machine often has more than one login (`gh auth status` lists them), and `gh`
uses one of them for everything, so a fine-grained token that cannot see a
repository answered 404 to every call while the account beside it could see
them all. The daemon therefore tries every logged-in account when a call
comes back 401, 403 or 404 and remembers, per repository, the one that
answered, for as long as it runs; the list of logins itself is read from `gh
auth status` once every ten minutes. An error names the account and the
command, and no token is ever written to a log, an event or an error. The
same selection serves the pull requests, the reviewer's `hive review`
commands and the pipeline watcher below; git's own push and fetch use the
machine's credentials or `push.credential`, never `gh`
([Credentials](#credentials)).

## After the pull request opens

An open pull request is not left to wait. The same poll reads what stands
between each one and its merge, and the pass acts on it once per head sha:
every follow-up event names the `head_sha` it was about, so a head is never
acted on twice, and a head GitHub has not judged yet (`mergeable` `UNKNOWN`,
or no sha from an older `gh`) waits for the next pass. Four outcomes:

- **Conflicting, and the base merges in cleanly** (`mergeable` `CONFLICTING`
  or `mergeStateStatus` `DIRTY`: the base - the default branch, or the pull
  request below when the pull request is stacked - moved after the head was
  pushed) - the pass fetches the head and the base, merges the base into the
  head in a scratch worktree of the checkout (`.git/hive-pr-refresh/<head>`,
  removed whatever happens) and pushes the merge onto the pull request with
  `--force-with-lease` on the tip GitHub named. `land.pr-refreshed` records
  it (`head_sha` the old tip, `new_sha` the merge), and a `land.pr` naming
  the new tip follows, as a follow-up push writes one, so the next push onto
  the branch leases on what the pull request holds and the reviewer reads the
  new head. The checkout's remote-tracking ref and its local branch of that
  name follow the push (the local branch only when no worktree has it checked
  out and it held the old tip or one behind it), so `hive review checkout`
  finds the new head locally and never needs the upstream for it. Nobody is
  told: there was nothing to decide.
- **Conflicting, and the merge conflicts** - nothing is pushed; `land.pr-conflict`
  records the paths left unmerged (`files`) and the origin is told: a task
  through a message in its conversation (the message names the pull request,
  the sha, the paths and the fix job, or what to do when none is queued), a
  conversation through a `chat.wake` on the bus with the same text (its agent
  gets a turn on it, as on any wake), a job or an experiment only through the
  daemon log line. A task's or a job's pull request onto the default branch
  gets one fix job (`improve` on `pr-fix:<slug>:<N>`, recorded as `job`)
  that merges the base into the head and resolves the conflicts; a fix job
  still queued or running serves a new head too, and after two the origin
  is only told. Its branch is pushed onto the head when it finishes,
  whatever it holds: a fix that found the pull request's change on the
  default branch already and kept that side throughout holds nothing new,
  and the pull request needs that head all the same - with it the merge is
  clean and leaves the default branch as it is, and the pull request is
  closed as landed (`land.merged` with `landed` `base unchanged`).
  A conversation's or an experiment's pull request, and one whose base is
  another pull request, gets no job. A head that moved since GitHub
  was read, or a fetch or push that fails, leaves no record and is read
  again next pass.
- **Checks failing** (a `statusCheckRollup` entry concluded `FAILURE`,
  `CANCELLED`, `TIMED_OUT`, `ACTION_REQUIRED` or `STARTUP_FAILURE`, or a
  status in state `ERROR` or `FAILURE`) - `land.pr-checks` records the names
  (`checks`) and the origin is told the same way, once for this head: *checks
  are failing on pull request #N at <sha>: names; a fix on the branch is the
  next job on this work*. A new head is judged anew and told anew; a run
  still in progress, or green, is no news. The pull request gets one fix
  job (`improve` on `pr-fix:<slug>:<N>`, recorded as `job`): its branch is
  pushed onto the head on its own, without waiting for the task's other
  jobs. A fix job still queued or running serves a new head too, and after
  two fix jobs the origin is only told. A red **inherited** from the pull
  request below (the one it stacks on fails every check that fails here) is
  recorded with `inherited_from` and told as inherited, and it queues
  nothing: a stack of five with one defect at the bottom gets one job, on
  the lowest red pull request. Once the one below is green, the head of the
  one above takes in its base and is pushed (`land.pr-refreshed` with
  `reason: checks` and `below`) so its checks run again. A conflict there
  is recorded as `land.pr-conflict`. While a head's red is Hive's to fix,
  the reviewer queues no review of it. A review whose merge was refused for
  that red is no `review.failed`, and changes the reviewer asks for go to
  the fix job in place of a second one.
  A check GitHub **cancelled because no hosted runner took its job** (its
  check run's annotation says "The job was not acquired by Runner of type
  hosted", or "No hosted runner") is GitHub's capacity, not the code: the
  `land.pr-checks` lists it under `capacity` with its job's page, and when
  that is all that is red the origin gets a capacity notice naming each job
  with its link and saying no check shows the work broken, and no fix job
  is queued. Beside a check that really failed, the code-fix wake and its
  job go out as before and name the cancelled one as capacity. Only a
  `CANCELLED` check whose page is an Actions job is asked about (`gh api
  repos/O/R/check-runs/ID/annotations`); one whose annotations cannot be
  read is the code's. A cancelled check still counts as failed everywhere:
  the merge gate refuses it until it runs again and passes. When every
  failing check of a head is such a shortage, the pass asks GitHub once
  for that head to run the failed jobs of their workflow runs again (`gh
  run rerun RUN --failed`, the run id read from the job's page) and
  records it as `land.pr-rerun`; the capacity notice says the checks were
  rerun, or GitHub's words when it refused. The same head is never asked
  again, and a head with a check that failed a step is the code's and is
  not rerun. A rerun that passes merges as any green pull request does.
  A run GitHub never retries (CodeQL's default setup, `event: dynamic`,
  refused with "This workflow run cannot be retried") is not asked of the
  owner by hand either: the pass merges the base into the head and pushes
  it once for that head (`land.pr-refreshed`, `reason` `runner-shortage`),
  so the new head runs the checks again and is reviewed again; a merge
  that conflicts is told as any conflict. When the head has all of the
  base already, nothing is pushed and the notice says the check waits for
  the next commit on the base; the pass that finds one there merges it in.
  When the base has brought nothing new 30 minutes after the refusal was
  recorded, the pass pushes one empty commit onto the head instead
  (`land.pr-restarted`), made and signed as Hive's merge commits there are:
  it changes no file, the checks run again and the new head is reviewed
  again. Without it a stack whose lowest pull request is red for such a
  check could wait for ever, since nothing below it is left to move the
  base. It is pushed only when every check failing on the head now is still
  cancelled and of a run GitHub refused for good, and nothing on the head
  still runs; a head with a check that really failed gets none. A pull
  request gets at most 2. The origin is told of each, and once, when a head
  would need a third, that there are no more (`land.pr-restart-limit`):
  from then on the check waits for the next commit on the base or a push.
  A head recorded as short of a runner and never asked about (by an older
  build) is asked about on the next pass.
  While every check failing on a head now is such a shortage (named in the
  recorded `capacity` and still cancelled), the reviewer queues no review of
  it, since none could merge it, and a review that was refused for it is no
  `review.failed`. Once another check of that head fails, or the rerun of a
  cancelled one fails a step, the head is reviewed like any other.
- **Anything else open** - nothing; where the review stands is the
  reviewer's ([The reviewer](review.md)).

A conflict GitHub reports before the pull request opens is the per-task
delivery's: a job branch that will not rebase onto the default branch gets a
rebase job (`land.rebase`, [When delivery fails](#when-delivery-fails)); the
follow-up here is for the base moving away after the pull request opened. A
GitHub call that fails leaves everything as it was - no event, no push, no
message - and the next pass reads again.

## The local default branch follows the upstream

Every pass fetches each active project's upstream (`origin/<default>`, or
whatever the local default branch tracks; a fetch is trusted for two minutes,
and a merge the pass just settled fetches at once) and fast-forwards the local
default branch to it. A clean checkout on the default branch is fast-forwarded
in place; a checkout on another branch, or detached, has its default branch
moved by ref (`git update-ref`, with a reflog message) and its working tree
left alone, so your branch, your edits and your stash stay as you left them;
the move is `land.fast-forward` in the log (`behind`, `from`, `to`, `how`:
`checkout` or `ref`) and a `landing fast-forwarded <slug>: main -> origin/main
(N commits)` line in the daemon log. The next worker clone starts from the
commit the forge has.

A dirty checkout on the default branch is stashed around the fast-forward
when `landing.auto_stash` is on (the default), as the old landing stashed
around a merge; with it off the branch is left alone, the daemon records
`land.sync-skipped` with what holds it back (at most once an hour per
project, so the log does not fill with the same line) and tries again on the
next pass - commit or stash your changes and the branch follows.

A local default branch that has diverged from the upstream - each holds
commits the other lacks, so no fast-forward follows - is never merged for
you and never stashed for. What the pass does depends on whose history
changed:

- **The upstream's history was rewritten and the local branch holds no work
  of its own** - the upstream was squashed or force-pushed, and the checkout
  still holds the history from before. The pass realigns the branch to the
  upstream by itself when two things are both true. The local tip holds the
  same files as the upstream's tip (the same tree), so no file changes. And
  the local tip is a commit the upstream held before (the reflog of the
  tracking ref names it), so every local commit was once the upstream's. A
  history you rewrote in this checkout and have not pushed yet fails the
  second test and is not moved back. Before the move the old tip is kept
  under `refs/hive/backup/<branch>/<UTC time>`, for example
  `refs/hive/backup/main/20261201T093000Z`: `git log` reads it, `git branch
  NAME <that ref>` makes a branch of it, and Hive never deletes it. The
  branch moves by ref (`git update-ref`, with a reflog message) whether it
  is checked out or not; no file and no index entry is written. The move is
  `land.realigned` in the log (`from`, `to`, `backup`) and a `landing
  realigned <slug>: main -> origin/main ...` line in the daemon log. The
  branch is never moved under a working tree, whatever `landing.auto_stash`
  says. That is a checkout that has the default branch with uncommitted
  changes - the project's own, or any other worktree of it - and a rebase,
  a merge, a cherry-pick or a bisect in progress on the branch in any
  worktree. (Git ends a rebase by updating the branch from the commit it
  started at, so a branch moved meanwhile would make the rebase fail.) A
  worktree git cannot list or read counts too: nothing moves on a guess.
  You are told as below; once the changes are stashed, the operation is
  finished or aborted, or git can read the worktree again, the next pass
  realigns.
- **Anything else** - the local branch holds commits the upstream never
  held (only a `hive land --branch B --local`, a commit or a merge by hand
  makes them now), or its files differ from the upstream's. The pass does
  not move the branch. It records the failure once for each pair of local
  tip and upstream tip, not on every pass (`land.fast-forward` with `ok`
  false and `why`, `from`, `to`, `ahead`; one line in the daemon log, which
  `hive land` run by hand prints on every run), and it asks you once: a
  question marked for you on the project's `runner/default-branch` thread
  says what happened, why the branch was not moved, and the two ways out.
  Keep the upstream's history: save the local commits under another name
  (`git branch main-local main`), then `git reset --keep origin/main` with
  the branch checked out, or `git branch -f main origin/main` from another
  branch. Or keep the local commits: rebase them onto the upstream and push
  them or open a pull request with them, or, when the local history is the
  one to keep, push it over the upstream's (`git push --force-with-lease
  origin main:main`). A tip that moves after that adds one event and one
  log line, and no second question. When the branch can follow the upstream
  again, the daemon answers the question itself. A question or an answer
  the store would not take is posted on the next pass.

Job branches cut from the old history meet the same rewrite. A finished
job's branch that shares no commit with the upstream's default branch is
not offered to the forge as it is, because GitHub refuses it ("has no
history in common"). Delivery replays the job's own commits, from the
point where the job forked, onto the upstream's tip, and the replayed
branch opens its pull request as usual. When the commits do not apply
there, delivery holds the job once, with the reason, and does not call the
forge for it again on later passes. If the forge still gives that answer,
it is the work's hold, not a forge fault, so it gets no growing retries.
The sweep keeps a branch or worktree with no merge base, lists it as held
with the reason, and reports no error for it. `hive status` adds a
`diverged` line for each such project, for example "proj: 15 finished jobs
cannot be delivered until main follows origin/main". The security planner
queues no new job for alerts while a done branch for them still waits to
be delivered.

Following the upstream is what keeps Hive updating itself: the brain project
(Hive on the machine that runs it) rebuilds and restarts the daemon when its
local default branch moves ([Services and self-update](runner.md#services-and-self-update)), and
with the merge on the forge, the fast-forward is how a merged change reaches
the running binary. The pass fast-forwards whether or not anything of Hive's
merged, so a change you merged on GitHub by hand reaches the checkout within a
pass too.

## Events

An event's subject is the project slug unless its row says otherwise; `hive watch --project X --action
'land.*'` streams them (`--since 0 --detail` replays them), and the hub lists
them at `GET /api/v1/events?project=X&action=land.*`.

| Event | When | Detail |
| --- | --- | --- |
| `land.pr` | a pull request opened, updated or moved onto another base | `project`, `kind` (`task`, `job`, `experiment`, `proposed`), `number`, `url`, `title`, `head`, `base`, `remote`, `from`, `to`, `commits`, `jobs`, `opened`; the ids: `task`, `job`, `experiment` with `archive` and `run_id`, `conversation`; `stack_on` (the pull request `base` is the head of) when it is stacked; `fix` (the follow-up job) when a follow-up was pushed onto it; `refreshed` true when the pass merged the base into the head; `retargeted_from` (the old base) when the pull request below merged or closed; `forge_base` true when the forge had already moved it off a closed stack (rebuilt by hand) and the pass recorded that |
| `land.pr-refreshed` | an open pull request conflicted with its base, inherited a red check from the pull request below that is green now, or had a runner-shortage check GitHub never retries, and the base was merged into its head and pushed | `project`, `kind`, `number`, `head`, `head_sha` (the tip before), `new_sha` (the merge), `base`; for an inherited red `reason` (`checks`) and `below`; for a runner-shortage check GitHub never retries `reason` (`runner-shortage`) |
| `land.pr-conflict` | an open pull request conflicted with its base and the merge did not go cleanly; the origin was told | `project`, `kind`, `number`, `head`, `head_sha`, `base`, `files` (the paths left unmerged), `job` (the fix job queued for it, when one was) |
| `land.pr-checks` | checks failed on an open pull request's head; the origin was told | `project`, `kind`, `number`, `head`, `head_sha`, `base`, `checks` (the failing names), `job` (the fix job queued or reused) or `inherited_from` (the pull request below whose red this is), `capacity` (the failing checks GitHub cancelled because no hosted runner took their jobs, each `name` and `url`) |
| `land.pr-rerun` | every failing check of an open pull request's head was cancelled because no hosted runner took its job, and the pass asked GitHub once for that head to rerun their runs' failed jobs | `project`, `number`, `head_sha`, `checks` (the cancelled names), `runs` (the workflow runs rerun), `refused` (each `run` and GitHub's words `why`, when a rerun was refused) |
| `land.pr-restarted` | every failing check of an open pull request's head was cancelled for want of a hosted runner in a run GitHub never reruns, the base brought nothing new for 30 minutes after the refusal, and one empty commit was pushed onto the head | `project`, `kind`, `number`, `head`, `head_sha` (the tip before), `new_sha` (the empty commit), `base`, `checks` (the cancelled names), `nth` and `limit` (which of how many); the `land.pr` beside it names the commit in `restarted` |
| `land.pr-restart-limit` | such a head came up again after the pull request had all its empty commits; written once per pull request, and nothing is pushed | `project`, `kind`, `number`, `head`, `head_sha`, `base`, `checks`, `pushed`, `limit` |
| `land.merged` | the poll found the pull request merged | `project`, `kind`, `number`, `url`, `head`, `base`, `jobs`, `merged_at`, the same ids |
| `land.evidence` | the pass after a merge read which files the pull request changed: the merge commit on the default branch against its first parent, or the pull request's base against its head when the history no longer holds that merge; the Code delivered report counts source changes from it | `project`, `number`, `merged_seq` (the `land.merged` it completes), `sha`, `code_delivery`, `work` |
| `land.pr-closed` | the poll found it closed unmerged, or the pass closed an experiment's pull request | the same, without `merged_at`; when the pass closed it, `reason` (`superseded`: its change is on the default branch, in `superseded_by`; `stale`: no push for three days and it could not be brought up to date) and `head_sha` |
| `land.pr-rebuilt` | a pull request stacked on one closed unmerged was rebuilt on the new base without the closed one's commits, force-pushed and retargeted | `project`, `kind`, `number`, `url`, `head`, `old_base`, `base` (the new one), `from` (the head before), `to` (the new head), `commits` (its own), `dropped` (`number` of the closed pull request, `commits` it took with it); the matching `land.pr` carries `rebuilt` true and `retargeted_from`. A rebuild that conflicts is a `land.pr-held` with `closed`, `base` and `files` instead |
| `land.pr-unstacked` | a pull request stacked on one whose review went to the owner did not depend on it, so it was rebuilt on that one's base without its commits, force-pushed and retargeted; the one below stays open (TASK-212) | `project`, `kind`, `number`, `url`, `head`, `old_base`, `base` (the new one), `from`, `to`, `commits` (its own), `blocked` (`number` of the pull request waiting for the owner, `commits` left out); the matching `land.pr` carries `rebuilt` true, `retargeted_from` and `unstacked_from` |
| `land.pr-kept-stacked` | a pull request stacked on one whose review went to the owner depends on it and stays stacked; written once per pair of heads | `project`, `kind`, `number`, `url`, `head`, `head_sha`, `below` (the blocked pull request), `below_sha`, `why` |
| `land.pr-held` | a branch could not be delivered this pass; written again each time a push or forge call that is tried again fails | `project`, `task`, `job` or `head` (with `conversation`, `experiment`, `archive` when they apply), `work` (the branch and commit it tried; a task's branches each with its commit, and the pull request they would stack on), `note` (why); `tries` on a hold for a failure on the way to the forge (how many such holds this work has had in a row, which sets the wait before the next try); `pushed` on a task's hold whose try pushed the branch before a later step failed (the commit it pushed, by which the next try knows the branch on the upstream as Hive's own); `waits_on` and `waits_fix` on a task held until the fix job `waits_fix` of pull request `waits_on` below is on it |
| `land.merge-broken` | a task's job branches merged onto its base without a conflict, but the merged tree does not compile (`landing.merge_check`), and a job was queued to make them compile together | `project`, `task`, `tip` (the merged commit that failed), `base`, `jobs`, `branches` (the job branches merged this pass), `errors` (cargo's error lines, at most 20), `follow_up` (the fix job) |
| `land.rebase` | a task's job branch conflicted with the task's base and a job was queued to merge it over; or, with `join` true, the task's own branches conflicted with each other and one job was queued to merge them all | `project`, `task`, `job`, `branch`, `sha`, `files` (the paths left unmerged), `follow_up` (the rebase or join job), `base` (the default branch, or the branch of the pull request the task's stacks on); a join adds `join` true, `jobs`, `branches` and `shas` (every branch of the task it merges), `scope` (the base, its tip and the files: a join for a scope already joined is the owner's question), `onto` (the base's tip) and `stack_on` (the pull request below, 0 on the default branch) |
| `land.fast-forward` | the local default branch moved to the upstream, or could not | `project`, `branch`, `upstream`, `behind`, `ok`; `from`, `to`, `how` (`checkout`, `ref`) when it moved; `why` when it could not; a diverged branch is recorded once for each pair of tips, with `why`, `from`, `to` and `ahead` |
| `land.realigned` | the local default branch held no work of its own and was moved to an upstream whose history was rewritten | `project`, `branch`, `upstream`, `from`, `to` (the full commit ids), `backup` (the ref that keeps the old tip), `ahead`, `behind` |
| `land.settled` | a finished job's branch was let go without a pull request: the owner dropped it on the question about an old copy on the upstream, or it was a security update whose alerts a pull request merged since closed (TASK-266) | `project`, `job`, `branch`, `outcome` (`dropped`, `overtaken`); a drop adds `post` (the question) and `remote_copy` (the copy's commit), an overtaken job `why` |
| `land.stale` | a done task's step branch is not on the default branch and no pull request carries it; you were asked once for that job and commit | `project`, `task`, `job`, `branch`, `sha`, `question` (the post; `post` is the same); an event without `question` is from before TASK-479, when a finding only told you, and such a branch is asked about once more |
| `land.stale-answered` | the daemon acted on the pick on that question; the subject is the question's post id, not the project | `project`, `job`, `branch`, `sha`, `decided_by`, `outcome` (`kept`, `deleted`, `refused`: picked for deletion but left in place, `gone`: somebody deleted it first), `why`, `patch` and `bundle` (the files the commits were saved in, when it was deleted) |
| `land.sync-skipped` | the local default branch was left behind the upstream because the checkout is dirty and `landing.auto_stash` is off | `project`, `branch`, `upstream`, `behind`, `why`; at most once an hour per project |

The reviewer's events (`review.queued`, `review.merged`, `review.changes`,
`review.owner`, `review.failed`, `review.ask`) are listed with [the
reviewer](review.md#events). Older stores hold the events of the local flow -
`land.landed`, `land.batch`, `land.pushed`, `land.synced`, `land.held`,
`land.failed-verify`, `land.deferred`, `land.conflict` - as history; only a
project without an upstream writes `land.landed` now. The goal review counts
`land.landed` and `land.merged` alike ([Goal review](board.md#goal-review-how-far-the-work-has-moved-it)), and so does the
code-delivery report (the hub's Merged work), which reads a pull
request's changed files from its `land.evidence`; a merge whose
`land.evidence` is not written yet shows as still being read, never as
zero. The loop report (`hive evolve report`) counts `land.landed` and
`land.merged` alike too: its Landings line and the improver's landings per
worker-hour and lead time (from the job's creation to the merge, the job
named by `job` or the first of `jobs`). Its first pass still counts only
the local flow's `land.conflict` and `land.failed-verify` as failed
attempts, so under the pull-request flow it reads 100% of the merges.

## When delivery fails

What a task's finished work passes before its pull request opens, and what
each failure sets going:

```text
┌──────────────────┐ no ┌───────────────────┐ no, again ┌──────────────┐
│ the job branches │ ─→ │ rebase job, or a  │ ────────→ │ held until   │
│ merge cleanly?   │    │ join job when they│           │ the work     │
│                  │    │ conflict with each│           │ changes      │
│                  │    │ other; land.rebase│           │              │
└────────┬─────────┘    └───────────────────┘           │              │
         │ yes                                          │              │
         ↓                                              │ land.pr-held │
┌──────────────────┐ no ┌───────────────────┐ no, again │              │
│ the merged tree  │ ─→ │ fix job           │ ────────→ │              │
│ compiles?        │    │ land.merge-broken │           └──────────────┘
└────────┬─────────┘    └───────────────────┘
         │ yes, or not checked
         ↓
┌──────────────────┐ no                                 ┌──────────────┐
│ push and gh pr   │ ─────────────────────────────────→ │ held, tried  │
│ create succeed?  │ ←───────────────────────────────── │ again after  │
└────────┬─────────┘         5 min, then longer         │ the wait     │
         │ yes                                          │              │
         ↓                                              │ land.pr-held │
 pull request (land.pr)                                 └──────────────┘
```

A branch the pass cannot deliver is held with `land.pr-held` and the reason in
`note`, shown on the task's conversation and on the hub's row. How long the
hold stands depends on what it is about:

- **The work itself**: a conflict, a merged tree that does not compile, a
  branch that is gone, a follow-up that is not built on its pull request, a
  push the upstream answered and rejected, a pull request with nothing to
  show. The hold stands until the work changes (a new job of the task
  finishes, a branch of it appears or moves to a new commit) or you propose
  the branch by hand with `hive land --branch`. It is not retried blind
  every tick: these reasons do not clear by themselves. A finished job's
  branch proposed by hand is that job's delivery: its `land.pr` names the
  job in `jobs`, and a `land.pr` whose `head` is the job's branch counts the
  same (one proposed by hand before names no job). So the next pass leaves
  the branch alone instead of merging the stack's top into it and pushing it
  again: that branch is the head of the pull request by hand and may be the
  base of the one above, which the forge then takes for merged. On 26
  November azure-compliance had pull requests 5, 6 and 8 opened by hand,
  11, 12 and 13 opened from the same heads a minute later, and 6, 8 and 9
  marked merged into sibling branches.
- **The way to the forge**: the push, a fetch, a `gh` call or the push
  credential failed. No commit of the work repairs that; an account, a
  remote or a network does. So the pass tries the same work again after a
  wait, and the wait grows with the tries that failed in a row: 5 minutes
  after the first hold, 15 after the second, 45 after the third, 135 after
  the fourth, and 6 hours after every later one. These are the pauses of a
  failed job's recovery ([Failed jobs and
  recovery](recovery.md#failed-jobs-and-recovery)). A store the pass cannot read when it decides a push's lease is such a
  fault too (`store not read:`): the delivery is held and tried again, never
  pushed with a plain force on that silence. A hold younger than its
  wait is not tried. A try that fails writes a new hold, which carries the
  count as `tries`; a hold without one counts as the first. So an outage of
  minutes heals within minutes, and a fault that lasts is tried four times
  a day, not every tick. The count is of one piece of work failing in a
  row. A delivery that goes through ends it, and so does a change of the
  work: a new commit is new work, tried at once and counted from one.
  Before this such a hold stood like the others: three finished jobs stood
  for a day after an account was repaired, and nine after a remote was.

**A few tries again a pass, the oldest first.** Holds tend to stop standing
together: the forge comes back for every held work at once, and a new pull
request moves the top of the stack every held job would build on, which
changes their hold keys all at once. On 26 November one new pull request
released 38 holds of one project together, and each would have opened a
pull request of its own. So a pass tries at most 3 held works again (a task,
a job or a conversation branch whose newest delivery event is a hold and
whose own branches have not moved since), those with the oldest holds first,
and leaves the rest for the next pass. The log says `<slug>: N held
deliveries wait for a later pass (3 are tried again a pass, the oldest hold
first)`. Work never held, and work whose commits changed since its hold, is
new work and is not bounded by this; the 10 pull requests a pass may open
([above](#what-is-delivered-and-when)) still bound everything. The bound
spreads a release over passes and does not cap it: every held work is tried
in the end, three a pass, so the 38 holds of 26 November take 13 passes.

**A job whose commits a newer pull request carries is not tried again.**
Where two jobs came from says nothing of their work: one source names
different work from one sitting to the next. A lead's idle work counts
again at every sitting (`lead-idle:azure-compliance:2026-11-11:1` is both
the parser and normalizer tests and the theme-toggle lint fix, and
`lead-idle:blog:2026-11-25:1` three different posts), a schedule does what
it finds, and a newer security job inside the quiet period answers only the
alerts the older one left. So the commits are compared, not the sources. A
held job whose own commits (its branch's first-parent commits beyond the
default branch, merges of the stack's top left out) a newer finished job's
pull request carries - every one of them, by patch (`git cherry`), so a
commit picked or rebased onto the newer branch counts - is held for that
instead of being tried again: `B is not tried again: job J finished later
and its pull request #N (open|merged) carries every commit of it`. It
counts only while that pull request is open or merged: a newer job whose
own delivery is held, or whose pull request was closed unmerged, holds
nothing. The hold is read again each pass, so the held job is tried once
the newer pull request closes unmerged, and it stands until then or until
the held job's commits change. On 26 November azure-compliance had 40 jobs
held; by source nine were security updates of two manifests and six were
three items of lead sittings, but by their commits those are different
work, and each is delivered as its own.

After such a hold, and until the work is delivered, no try forces the
branch onto the upstream as the first push of a branch does. A try before
it may have pushed the branch before the call that failed: `gh pr create`
comes after the push, and its answer can be lost once the pull request is
open. And somebody may have pushed onto the branch during the wait. So the
try reads the branch on the upstream first, as it reads the head of an open
pull request. The holds read for this are every hold of the work since its
last `land.pr`, `land.merged` or `land.pr-closed`, however many: each
refusal below is a hold of its own, and the stack's top moving writes a new
one, so a window of the newest few (64 were read at first) would let the
forge hold fall out of it and the next try push with a plain force over the
commits those refusals said it would not push over. For a branch that is
pushed as it is - a job's, a
conversation's, an experiment's:

- not there: the branch is pushed, and the push is refused should the
  branch have appeared meanwhile;
- there, with nothing the local branch has not: the push leases on what was
  read, and changes nothing when the two are the same commit;
- there, with commits the local branch has not: nothing is pushed. The hold
  reads `B on origin is at SHA, which the branch here is not built on, and
  a try after a failed one does not push over it: take those commits into
  B, or delete B on origin and run hive land --branch B`. It is about the
  work and stands until the work changes. A change that leaves those
  commits out is held the same way; with them in the branch, it goes out on
  top of them.

A job's branch rebuilt on an upstream whose default branch was rewritten
(the copy on origin was pushed by a failed try before the rewrite, on the
old history) is settled instead of held for good (TASK-266). What the copy
carries decides, patch by patch (`git rev-list --cherry-pick`):

- nothing that is not on the default branch, on the old history Hive kept
  (`refs/hive/backup/<default>/`, the job's run base) or in the rebuilt
  branch: the rebuild goes out as `B-r1` (or the next name free) with its
  own pull request; the copy on origin is left as it is;
- a patch found nowhere else, on a copy that shares no commit with
  origin's default branch: the owner is asked once (`old-remote-copy`),
  with three answers - *Deliver it renamed* (recommended: the rebuild goes
  out as `B-r1`), *Drop this job's work* (the job lets its branch go, a
  `land.settled` event with `outcome` `dropped`), *Leave it* (the hold
  stands until the branch changes) - and the next pass acts on the pick.
  The hold waits on the question and nobody is asked again;
- a patch found nowhere else on origin's own history: somebody pushed onto
  the branch, and the hold stands as above.

A hold written before this, which names no `old_copy` outcome, lapses once
so the job is tried again and settled by these rules.

A task's branch is built for its pull request, and what it holds does not
say whose it is: a build stacked on a pull request that has since closed
holds the task's commits and that one's too, and once a rebase job has
replaced the task's branches it holds none of them. So for a task Hive goes
by its own record. The hold of a try whose push went through, written
because `gh` failed after it, names the commit that was pushed (`pushed`).
The next try reads the branch on the upstream:

- not there: the branch is built and pushed as for a first delivery, and
  the push is refused should the branch have appeared meanwhile;
- at the commit a try since pushed, or at the last push of the task's own
  pull request once that is closed (it keeps its branch on the upstream,
  and the task's next round has the same name for its own): the branch is
  Hive's own. When nothing has changed - the same branches at the same
  commits, the same pull request below, a base that has not moved - it is
  left as it is and the pull request opens on it. Otherwise it is built
  anew on the base as it is now, as a first delivery builds it, and
  replaced, leasing on the commit that was read;
- at any other commit: nothing is pushed. The hold reads `hive/task-T on
  origin holds commits Hive did not put there (it is at SHA), and a try
  after a failed one does not push over them: delete hive/task-T on origin
  once nothing there is wanted; the task's pull request opens when its work
  next changes`. It is about the work and stands until the work changes.

A kept experiment is the experiment lane's to deliver, not the pass's
([Evolve](self-improvement.md#evolve)). Its hold is written, counted and
waited for in the same way. The lane tries again on its own schedule
(`lane.retry_minutes`, or `lane.short_retry_minutes` after a failure it
reads as transient), and a try made while the hold stands makes no call to
the forge: it is told the branch `was delivered at SHA already`. So a forge
that stays down is asked eight times in the lane's one day, however often
the lane tries, and after that day the lane gives the experiment up as it
did. Before this the first hold stood for good, every later try was told
the same, and one failed push lost a kept experiment.

**A failure that repeats itself is held once.** The lane counts its
deferrals of an experiment by their reason, with the volatile parts folded
away (shas, job ids, `#N`, times, countdowns). After four identical
deferrals in a row on the same branch tip and the same default-branch tip it
stops trying: the result line reads `landing held: evolve/X failed 4 times
the same way: <reason>; not tried again until it or main moves`, one
`repeat.held` event is written, and `hive status` lists it on a `held` line
until either branch moves (one more try; the same failure holds it again
without a second word), the experiment lands, or `hive land --project P`
asks by hand. The same rule (`repeat_hold.rs`, memory in the `meta` rows
`repeat:<kind>:<slug>:<item>`) keeps a security manifest whose last job
ended `blocked` from being planned again, and says a job held because a
newer pull request carries its commits once, however many carriers follow
one another.

The pass tells the two apart by how the note begins: `push of`, `fetch of`,
`gh pr` (and `gh` not installed, or not naming the pull request it opened)
and `push credential:` are the way to the forge (a follow-up's fetch reads
`pull request #N: fetch of`), and a hold with any other note stands until
the work changes. Two answers of the forge are about the work, so their
notes begin otherwise:

- a push that was turned down for what it is, is held as `origin/main
  rejected the push of B to B: ...`: one git refused itself (`!
  [rejected]`: a lease that no longer holds), and one the upstream refused
  for a rule of the repository (`! [remote rejected]` with `hook declined`,
  `push declined due to`, `refusing to allow` or `non-fast-forward` as its
  reason). The reason is the text inside the status line's final
  parentheses only: the line also names the branches, and a branch named
  `fix/non-fast-forward` must not turn every passing trouble of its push
  into a standing hold. The upstream reports its own passing trouble under
  the same mark - a ref it could not lock, objects it could not store - and
  any other reason stays a failed push, tried again after the wait;
- `gh pr create` answering `No commits between` the two branches is held as
  `nothing to open a pull request for: gh pr create failed: ...`.

The same push or call would get the same answer four times a day for ever.

The reasons, one by one:

- **A task's branch does not merge onto the default branch**: the branch was
  cut before something else landed on the same lines. The first time, the
  pass does not hold the task: it queues a `task` job on the same task -
  "Rebase `<branch>` onto `<default>`: `<task title>`", with the conflicting
  files and the job's own account of its work in the brief - records
  `land.rebase`, tells the task's conversation, and the conflicting job
  keeps its result but loses the branch, so the task's pull request opens
  from the rebased one once that job finishes. The brief says merge, not
  copy: `git merge --no-ff <commit>` from the base, the conflicts resolved
  in the merge commit. The landing accepts another agent's commits as they
  are when a merge reaches them and answers only for the worker's own; a
  `git cherry-pick` or `git rebase` writes them anew under the worker's
  name, and the landing refuses them (TASK-128's were refused so). A rebase
  counts for the base it went onto - the default branch, or the pull
  request the task would stack on - and a task gets three. A task without
  a pull request is built on the stack's top, which can be another pull
  request by the time the rebase job finishes: a conflict with that one is
  a rebase job again, onto it (TASK-205 and TASK-209 were each held for you
  on 30 November after one rebase onto a pull request that was no longer
  the top, and stood so on every base after it). A second conflict with a
  base the task was rebased onto, or one after the third rebase, is held
  with the note naming the branch, the files and the rebase job that
  already ran: the work itself is at odds with what landed there, and that
  is yours to settle. A hold of this kind from before rebases were counted
  by base is read again: when the task still has a rebase for the base it
  would be built on now, the next pass queues it.
- **A task's branches conflict with each other**: two jobs of one task
  changed the same lines, and each branch merges onto the base alone. That
  is one job's work, not a rebase of the branch that came last: the pass
  queues "Join the branches of `<task>` onto `<default>`: `<task title>`",
  whose brief lists every branch of the task with the `git merge --no-ff
  <commit>` that takes it in, records `land.rebase` with `join` true (and
  `jobs`, `branches`, `shas`) and tells the task's conversation. The branches
  stay with their jobs: once the join finishes, its branch carries them, so
  the build passes them over (see the rebuild above) and merges the join
  alone, and the pull request opens. One job branch that holds every other
  branch of the task as an ancestor - a join's - is merged alone before any
  patch is compared, so the originals are never merged first into the
  conflict it settled. Joins are counted apart from rebases: a rebase that
  ran for a conflict with the base does not use up the join (TASK-129 was
  held for you at once so, with three done jobs and eleven conflicting
  files). A conflict after a join - the stack below moved, or another job
  finished - is a join job again, its brief naming both sides: the task's
  branches and the base they meet (the pull request below by number and
  title when the task stacks on one). Up to three joins run per task, each
  for a different scope (base, its tip and the conflicting files); the same
  scope again, or a fourth, is one question for you on the task with
  answers to tap - "Join once more" (recommended) queues one more join, the
  others close or amend the task - and until you answer the task waits and
  nothing else is queued for it (TASK-129 and TASK-144 were held "for you"
  with no question so on 26-27 November).
- **The pull request below waits for its fix**: when the pull request a
  task would stack on - or one lower in that stack - has a changes verdict
  whose fix job has not reached it yet (queued, running, or done with its
  branch not yet pushed onto it), a join or rebase onto it now would be made
  again once the fix lands. The task is held instead, with no join queued:
  `land.pr-held` carries `waits_on` (the pull request's number) and
  `waits_fix` (the fix job) and its note says "waits for the fix of #N". The
  hold is not your turn and lapses by itself: once the fix is on the pull
  request (a `land.pr` naming it as `fix`), or the fix job failed, was
  cancelled or ended with no branch to push, the next pass tries the task
  again on the head the pull request has. The project's pull
  requests (`GET /projects/<slug>/prs`) list under each one the tasks so
  held on it (`held`, how many wait), and a held task's delivery names the
  pull request (`waits_on`). Before this, a join was queued onto #278 forty
  minutes after its changes verdict, while its fix ran.
- **A task's job re-lands earlier jobs**: a job that redoes, ports or
  replaces earlier jobs of its task names them on a `Supersedes: <job ids>`
  line - in its brief, where the lead writes it when it queues the job, or
  in its result, where the worker writes it when it finds it redid them.
  The build leaves the named jobs' branches out of the merge and the pull
  request body lists them under "Left out, superseded by a later job of the
  task", each with the job that superseded it. Only a done job supersedes.
  Before this, TASK-117's three branches of 22 November were merged with
  the re-land of 26 November, conflicted, and the task was held for you.
- **A task's branches merge but do not compile together**: each job's
  branch passed its own check in its own clone, yet one of them changed a
  signature or moved a name the other still uses, and git merges the two
  without a conflict. With `landing.merge_check` on (the default), a Cargo
  project's task branch is compiled once its branches are merged
  (`cargo check --workspace --all-targets`, in the throwaway worktree, into
  a free lane of the project's build cache, the default branch's recipe
  pinning the toolchain) whenever the merge made a tree none of the merged
  sides had. A tree that does not compile is not pushed: the pass queues a
  `task` job on the same task - "Make `<branches>` compile together:
  `<task title>`", with cargo's error lines and the jobs' own accounts in
  the brief - records `land.merge-broken`, tells the task's conversation,
  and the merged jobs keep their results but lose their branches, so the
  pull request opens from the fix job's branch. A second broken merge on
  the same task is held for you. Before this, such a branch reached the
  forge and every job started on it - a rebase, a follow-up - failed its
  pre-commit check on code it never touched (`pulse/task-TASK-096` at
  770cf7ea, 2026-11-10). A check that cannot run (cargo missing, a
  registry out of reach, past its 20 minutes) never holds the work; the
  delivery line says it was skipped.
- **The push could not be made**: a credential that cannot be resolved (the
  note begins `push credential:`, [Credentials](#credentials)), a network
  that is down, a forge that does not answer. The note carries git's words
  with secrets removed. The push is tried again after the wait.
- **The upstream rejected the push**: a branch protection or another rule of
  the repository, a hook that declined it (a file that is too large, a
  secret in it), a lease that no longer holds because somebody pushed to
  the branch. The note begins with the upstream (`origin/main rejected the
  push of ...`) and carries git's words. The hold stands until the work
  changes. A rejection for the upstream's own trouble (it could not lock
  the branch or store the objects) is a push that could not be made.
- **`gh` could not open or read the pull request**: no account that can see
  the repository, a rate limit, GitHub down. The note names the account and
  the command that failed. The call is tried again after the wait. An
  answer that there are no commits between the branches is about the work
  (`nothing to open a pull request for: ...`), and that hold stands; the
  same words in an answer that GitHub cannot find the head (`Head sha can't
  be blank`) are not.
- **The branch is gone**: a job whose branch no longer exists in the checkout
  is held once and forgets the branch, so it is not asked about again.
- **A follow-up is not built on the pull request**: a `pr-fix` job's branch
  that does not descend from the pull request's head is held with the head
  to rebase onto ([The follow-up after changes](review.md#the-follow-up-after-changes)).

A pull request closed on GitHub without a merge is not a failure of the
delivery: `land.pr-closed` records it, the task goes back to its lead with the
pull request's words, and the branch stays on the remote (above). A review
that could not be made - the review job ended twice without a verdict on the
same head - is the reviewer's `review.failed`, and the pull request waits for
you ([The reviewer](review.md#when-the-review-fails)). A checkout that cannot
follow the upstream is `land.fast-forward` with `ok` false or
`land.sync-skipped`, and a branch that has diverged is a question for you,
asked once ([above](#the-local-default-branch-follows-the-upstream)).

## Where the work stands in the hub

A task's conversation shows one delivery line under its title, read from the
same events: *PR #n open, waiting for review*, then *PR #n is being reviewed*
while the review job runs, then one of *Needs your review: PR #n — <the
reviewer's reasons>* with a **Merge** button (the button records `review.ask`,
and the daemon merges as you on its next pass - the same as `hive review
merge <n> --by owner`), *Changes requested on PR #n: <note>. Follow-up <job>
is queued.*, *Merging PR #n…*, *The review of PR #n failed* (with the button
too) and *Merged*. A finished step whose branch still waits for the task's
pull request reads *Opening a pull request*. A finished task gets no new
pull request ([Work for a closed task](#work-for-a-closed-task)): unless
one of it is still open, a step of a `done` or `cancelled` task that still
names its branch reads *Done*, the task reads *Done* or *Cancelled*, and
its delivery line says nothing of steps waiting. The Sessions page's list
puts a pull request handed to you first in **Overview**, with its **Merge**
button, and the rest under **In progress** with the pull request's word on
the row (*Waiting for review*, *Being reviewed*, *Merging*)
([Sessions](console.md#sessions)). The old *Waiting to
land* and *Reviewing* groups are gone with the local landing they described.

## By hand

- `hive land [--project X | --all]` runs one delivery pass now: it pushes the
  ready branches, opens or updates their pull requests, polls the open ones
  and fast-forwards the local default branch. It prints one line per pull
  request (`task pr <slug> <task>: #n opened|updated <url>`, `job pr <slug>
  job <id>: …`, `task pr <slug> <task>: held: <why>`, `task pr <slug>: #n
  merged; task done`, `… closed unmerged; the branch stays on the remote`)
  and `<slug>: nothing waiting` when there is nothing to do; a project
  without an upstream prints `<slug>: no upstream, landing locally` and the
  local landing's lines. A project whose default branch has diverged from
  its upstream prints where that stands on every run, with the reason the
  pass found this time, where the daemon logs it once
  ([above](#the-local-default-branch-follows-the-upstream)).
  `--limit` is accepted for older scripts and does
  nothing: a pass opens at most ten pull requests per project.
- `hive land --dry-run` lists what the next pass would deliver, per project,
  without pushing anything: where the pull requests go (`pull requests go to
  origin/main (<url>)`, or `no upstream, finished branches land locally on
  main`), then each task with its jobs and branches, each job's branch and
  whether it becomes a pull request or a push onto one, and each conversation
  branch with how far ahead it is and how old its last commit is.
- `hive land --project X --branch B` proposes `B` as a pull request: the
  branch is pushed and a pull request opened from it into the upstream default
  branch, delivered and reviewed like any other; it prints `proposed pr <slug>
  B: #n opened <url>`, or says the branch is delivered already (`--propose` is accepted
  as an alias; a conversation's **Open PR for review** button runs the same).
  A branch not under `hive/` counts as a person's to the reviewer, so it is
  handed to you rather than merged ([The complexity
  rule](review.md#the-complexity-rule)).
- `hive land --project X --branch B --local` is the escape hatch: it merges
  `B` into the local default branch the way the old landing did (the verify
  command first unless `--no-verify`, then a fast-forward or a `Land …` merge
  commit) and warns that the local default branch will be ahead of its
  upstream until that is pushed or reset, and that the daemon only ever
  fast-forwards it. Use it when the forge is unreachable and a change cannot
  wait; the rest of the time, propose the branch.
- `hive review …` reads and decides pull requests ([The
  reviewer](review.md#the-verdict-commands)); `hive pipeline` shows what the
  merges set running ([Pipelines](#pipelines-what-a-push-set-running-on-github)).

## Moving from the local landing

Nothing needs doing: on its first pass under this flow the daemon delivers
every branch that was waiting to land - each finished job's branch of a task
as that task's pull request, each other finished branch as its own - and the
hub's *Waiting to land* rows become pull requests (*Waiting for review*). A branch the old flow had
held (an owner-only path, a lockfile too young, a verify that failed on the
merged result) is a pull request now too, and the reviewer's complexity rule
hands the ones that need a person to you ([The complexity
rule](review.md#the-complexity-rule)). A project with no upstream keeps the
local landing, verify command and all, until you give its default branch one
(`git remote add origin …` or `git branch --set-upstream-to`).

Settings: `review.merge`, `review.max_files` and `review.max_lines` are new
(review.md has them). `landing.parallel` is gone with the per-project landing
workers. `landing.batch` is removed too: the local landing of a project
without an upstream verifies and lands one branch at a time, and a stored
value is ignored. `landing.push` is kept so an older store's
value still parses, but no code reads it: the daemon pushes branches and
never the default branch, and the merge is the forge's. `landing.auto_stash`
keeps its meaning for the fast-forward of a dirty checkout
([above](#the-local-default-branch-follows-the-upstream)) and for `hive land
--local`; `landing.verify_memo` and `landing.verify_memo_hours` govern the
local landings and the run's own check ([The verify
command](#the-verify-command)). `landing.base_red_retry_minutes` keeps its
meaning for a local landing that finds the default branch red ([A red default
branch](#a-red-default-branch)), and `landing.setup_repair` for the runs and
local landings that find the setup broken. `push.credential` is used for the push and
the fetch alike ([Credentials](#credentials)). Patches the old flow saved
under `~/.hive/patches/<slug>/` stay where they are; only a local landing
writes there now.

What the local flow had, in one paragraph each, so the older events and
settings read right:

- **Verify before landing.** Each branch was merged in a throwaway worktree
  and the project's verify command run on the merged result before the
  default branch moved; a failure was charged to the branch (patch saved, job
  requeued) only when the default branch passed the same command. The check
  now runs in the worker's clone (the pre-commit hook and the run-end check,
  [The verify command](#the-verify-command)) and once more where the reviewer
  checks the pull request out.
- **Batch landing** (`landing.batch`). Two or more waiting branches were
  merged into one chain and verified once, because one verify took 1,210 s on
  average on the brain and the branches queued behind each other. A pull
  request per branch has no shared verify to save, and the local landing of a
  project without an upstream has too few branches to need one: the setting
  and the chain code are removed, and a stored value is ignored. Older stores
  still hold `land.batch` events as history.
- **The landing lock and parallel landings** (`landing.parallel`). One lock
  per project (`.git/hive-land.lock`) kept landings serial; a lock left by a
  daemon killed mid-landing froze the project's queue until it expired, 30
  minutes at a time. There is no lock: the pass pushes and reads, and nothing
  it does needs the checkout to hold still.
- **The red-base fix and the setup repair at landing.** A landing that found
  the default branch itself failing the check held the project's landings and
  queued a fix job; one whose worktree setup failed queued a repair. The
  repair is still planned from the runs that find the same thing. The fix job
  and the hold are gone: a run that finds the default branch red says so and
  is tried again ([A red default branch](#a-red-default-branch)).
- **Resync.** When someone had moved the upstream, the landing merged the
  remote commits in as a landing of their own and re-applied the local
  commits the upstream lacked onto its tip, with a `task` job per commit that
  could not be re-applied. The local default branch has no commits of its own
  any more, so there is nothing to re-apply: it fast-forwards.
- **Landing hold notes.** `hive status` and the hub carried a `landing` line
  (how many branches waited and why: a red base, a refused push, a young
  lockfile, an owner-only path). A branch that cannot be delivered is
  `land.pr-held` on its own task or job, and a pull request that waits for a
  person is *Needs your review* on the hub.

## What changed and why

The local landing was the slowest and most fragile part of the day, and it
served the smallest share of the work. Of the 260 landings on one machine in
the seven days before this flow, 22 (8%) were task work; the rest - suggestion
jobs, security updates, lead and schedule work, fixes, research, handoffs -
went through the same serial path. That path stalled in ways that had nothing
to do with the change being landed: a landing lock left by the restart of a
self-update froze a project's queue for 30 minutes, four times in one day;
each branch's verify ran 7-10 minutes on the brain and serialised every branch
behind it; and the owner saw task after task *waiting to land* for hours while
nothing was wrong with the work.

Delivering by pull request removes the serial step. The daemon pushes a branch
and opens a pull request in seconds, the forge runs the project's pipeline on
every pull request at once, the reviewer reads each one as a job like any
other, and the local default branch follows the upstream by a fetch and a
fast-forward that touches nothing of yours. The owner reads pull requests, not
hold notes: a diff with the reviewer's findings beside it, a **Merge** button
in the hub for the ones the rule hands over, and GitHub's own history of who
merged what. The 8% that PR #53 had already moved to pull requests showed the
shape worked; this is the same shape for the other 92%.

## Workers and the load governor

The rest of this page is what else happens on the machine around a run: the
workers and paired hands, the disk floor and the headroom per run, the load
governor and the express lane, the verify command and how its runs take turns,
a red default branch, the pipelines a merge sets running, the dependency
watcher and the credentials the daemon pushes and fetches with.

### The verify command

The verify command is the project's `verify_cmd` (`hive init PATH --verify
CMD` sets or replaces it; re-registering keeps everything else); a project
registered without one adopts its recipe's `suggested_check` the first time the
daemon or a run reads a recipe that parses - once, with a `finding` on the
project's `runner/verify` thread and a `verify.adopted` event - so a project is
never left delivering unchecked work because nobody passed `--verify` (`hive
env status` shows both when they differ, and an owner's own command is never
replaced; before this, seven of eleven projects on one machine had no verify
command and landed every job unchecked, three of them with a `make test`
committed in their recipe that the daemon never ran).

The command runs where the work is made: in the worker clone's pre-commit hook
at every commit, so a commit that fails the check is never made, and once more
when the run ends, on the clone as the worker left it - unless the clone is
clean and its committed tree is the one the hook just passed: the hook leaves
a memo of the tree and the command under `~/.hive/verified/<slug>/`, and a
run that finds a fresh one (`landing.verify_memo`, `landing.verify_memo_hours`)
says `verify skipped: tree <tree> already passed this check on this store` and
records `verified earlier by hook at <when>` as its verification rather than
run the identical command on the identical tree again; a check that does run
and passes on a clean clone leaves a memo of its own (`by: run`), so a landing
or a [base check](#a-red-default-branch) on that tree can skip in turn. The
measured reason:
on the brain, 42 run checks in three days ran 720 minutes and waited 462 for
the project's verify lock while the hook had written 46 memos for those
trees in the same days - twenty hours, a third of the project's lock time,
spent passing the same trees twice. A run whose worker left changes
uncommitted, or on a remote executor (whose hook writes its memo on the
remote store), runs the check as before. A run whose check fails
is a failed run - nothing is delivered, its commits are kept on
`hive/<agent>/<job>-failed` in the project's checkout and as a patch under
`~/.hive/patches/<slug>/` for the retry (a later kept run of the same job
moves the branch to its own commits), and the job is retried as
[Recovery](recovery.md) describes - so every branch the daemon delivers
passed the project's own check on the commit it carries. The forge then runs
the project's pipeline on the
pull request ([Pipelines](#pipelines-what-a-push-set-running-on-github)), and
the reviewer runs the command again where it checks the pull request out
([The reviewer](review.md)). The merged result is not verified on this machine
before the default branch moves, because the default branch does not move
here: a merge the forge makes is a merge the forge's pipeline checked.

The clone starts bare, so the runner first runs the project's setup there -
the recipe's `setup:` lines from the default branch, else the lockfile rules
(`corepack pnpm install`, `uv sync`, `npm ci`, …) - within ten minutes
(`SETUP_MINUTES`, the budget every setup gets, whatever `minutes_per_job`
says: a hung `pnpm install` once held a slot for the two hours a job may run).
A setup that fails that way - not a timeout, not a dead network or a full
disk, judged on the output's last lines where the error is, so that npm's
`could not resolve dependency` peer note above a lockfile error never passes
for a DNS failure - is a fault of the default branch itself that no retry and
no other job can get past, since every clone of the project runs the same
setup first. Two such failures with the same signature mark the project unfit
for that executor ([Workers and paired hands](#workers-and-paired-hands)), and
the daemon plans the fix (`landing.setup_repair`, default `on`): one Tier 1
`task` job with source `setup:SLUG` (a `setup.repair` event records the
command, the exit code and the last lines), briefed with the base commit, the
recipe file, the command and the output, and told the three ways such a setup
breaks and how to prove each fixed: the recipe names paths or tools the tree no
longer has (`hive env set --project SLUG --file …`, and `hive init PATH
--verify` for a verify command that moved with them), a lockfile out of step
with its manifest (regenerated only at the versions the manifest already pins,
since the release-age rule reads every new version it adds), or the tree
itself. That job is the one job of the project the setup is not run for - the
runner says so in its log and the brief's rule 3 tells the worker to install
only what the setup would have - and it is leased even while the project is
marked unfit for the machine, which holds everything else of the project back.
No repair is planned while the checkout is behind its upstream, because the
recipe may already describe the upstream's tree, set by hand after the owner
renamed a solution, and a worker sent to fix it at the stale head would write
the old paths back; the fast-forward brings the checkout up on the next pass,
and a setup that still fails there plans one.

Three repairs a day per project at most; a failing repair stays open and is
briefed afresh at the next failure rather than queued again; and the mark
clears when the executor's next probe gets through the setup (an `executor.fit`
event; the daemon re-probes a marked machine on `daemon.unfit_reprobe_minutes`
and the mark expires after 24 hours in any case), so the held work follows the
repair out. Before this, a project whose `server/package-lock.json` had drifted
from its manifest sat frozen on the hub for a day behind an `npm ci` that no
job was allowed to fix, and a pnpm workspace whose lockfile no longer matched
its `overrides` held every run the same way.

### Workers and paired hands

Each worker is one `hive harness run` process (the daemon's own binary here;
on a paired hand the shipped `hive-hands` binary, which `/usr/local/bin/hive`
links to) given the brief, the clone, the limits and the model from Settings,
one minute less than `minutes_per_job` so it can stop with a report of its own,
and the run id as its session; its stdout is the report the runner reads. A
paired hand needs the same sign-in once: the native harness reuses the brain's
stored provider login during heal/provision (a machine the daemon buys is
paired first and logged in right after, before the probe that makes it
active), and `hive executor login NAME
--admin admin@host` copies that login to the hand's `hive` user
(`--with-token` still reads a token from stdin; `--remove` forgets it). The
hand's probe reports `harness=yes|no` and the `hive` build it runs. The probe
also refuses a hand whose workdir filesystem has under `daemon.min_free_mb`
(default 10240, ten gigabytes: a build and the clones beside it, since a run
that hits ENOSPC mid-build is lost work) megabytes free and names that path in
its note; 0 turns the check off. A hand that was drained but never active
(added with `hive executor add`, registered in the console, or paired while
the host was still booting) becomes active on its first passing probe,
including the daemon's own; a hand drained by the owner, by errors or by the
login gate still needs a human probe.

### Disk: the floor and the reclaim ladder

The daemon checks the same floor before it leases new work or starts an
experiment measurement, so a full work filesystem pauses dispatch with `disk
under floor: <free> MB free on <path> (daemon.min_free_mb <floor>)`; after
fifteen minutes it writes one runner finding that says to free space or adjust
the floor. It does not only wait for you: while the disk stays under the floor,
each maintenance pass (at most every thirty minutes) climbs a reclaim ladder
(`crates/hive-runner/src/reclaim.rs`) and stops at the first rung that puts
the free space back over the floor. Rung one removes what the runner's own
tools left in the OS temp directory (`TMPDIR`, and `/tmp` when that is a
different place): folders holding Hive's `.hive-temp` marker (whatever their
name; another program's `.tmpXXXXXX` or `hive-*` folder stays) that nothing has written to for
two hours and no live process has its working directory or executable
under - on 2026-10-12 one laptop carried 105,774 of them, 19.7 GB, the test
homes of `cargo test` runs the step deadline had killed before their
destructors ran. Rung two runs the sweep in pressure mode: finished job work
goes at once instead of after its hour of grace, work the store does not know
and run logs after a day instead of the configured keep, build-cache lanes and
Hive's other Cargo caches (a project's measurement target, a scheduled check's)
idle for an hour instead of `daemon.build_cache_keep_days`, and the store gives its
free pages back past 64 MB instead of `daemon.vacuum_free_mb`; the things the
sweep never touches stay untouched under pressure too. A floor still not clear
after both rungs is reported with the five largest entries under the temp roots
and `~/.hive`, so the owner knows what to look at. Hive's cargo caches and its
work folder (`~/.hive/work/chat`, the sessions' folders, and the rest of
`~/.hive/work`) are measured whole, not to the walk cap that reads any other
entry, and a capped entry is measured whole before it is ranked; a cache
reached under two names (a verify command naming `~/.pulse/...` where
`~/.pulse` links to `~/.hive`) is listed and summed once. Before any folder,
the ladder reads the operating system's swap: when its files sit on the work
disk (macOS: `sysctl vm.swapusage` and the VM volume in the same APFS
container; Linux: swap files in `/proc/swaps` on the same filesystem) and
hold at least a gigabyte and half the floor, the note, the idle hold line
and the `disk` line of `hive status` say so first, with the program holding
the most memory by its footprint (`top`'s `MEM`, not RSS) - "44.0 GB of swap
files are on this disk; fseventsd holds 43.0 GB of memory; restarting it, or
the Mac, gives the space back". Hive reports that program; it never stops it.
On 2026-12-11 forty jobs waited a day under a 10 GB floor for exactly that
reason while the ladder freed under a megabyte a pass. Each pass that removed or
listed something writes one `daemon.reclaim` event, and the disk-floor finding
carries the last pass: what it freed, over which rungs, and what is left.
`hive sweep --reclaim [--dry-run]` climbs every rung by hand, floor or not, and
decides which cache is a project's own as the daemon does: a verify command's
`${CARGO_TARGET_DIR:-<default>}` reads as its default whatever
`CARGO_TARGET_DIR` the calling shell carries, so the command run in a session
shell never removes a landing cache whole that the daemon's ladder keeps.

The swap is also said before the floor is reached. The daemon's maintenance
pass (not its 15-second tick) reads the same swap; over `daemon.swap_warn_mb`
(default 10240; 0 turns it off) while free disk is still over the floor, it
says so once: a finding on the brain project and a `swap` line in
`hive status` (and on the console's Machines page), with the sentence above,
the free disk left and how the swap grew since the last reading. It says it
again only when the swap has grown by half again, or after it fell under the
threshold and came back. Each maintenance pass that finds a gigabyte of swap
or more appends one `capacity.swap` event: the swap, the free disk, the three
programs with the largest memory footprint (name, pid, footprint) and what ran
then - runs in flight by project, programs left working under `~/.hive/work`
by no run in flight (dev servers and watchers of finished jobs), booted iOS
simulators. The warning's finding reads those rows back and names the passes
where the largest program grew most and what ran during them; `hive status
--json` (`swap_record`) and the Machines page show the last row. Hive stops
nothing here either.

The leak itself is closed at the source: a local run's worker, its pre-commit
hook and its run-end check get `TMPDIR` set to `<clone>.tmp` beside the clone
(a recipe that sets `TMPDIR` wins), and a by-hand `hive land --local` gets
`<worktree>.tmp` beside its worktree, so what a killed test leaves behind goes
with the clone or the worktree instead of piling up in the system temp
directory.

### Disk headroom per run

The floor alone cannot see that the ten setups one tick is about to start each
need a gigabyte (on 2026-10-02 a restart with a ten-job backlog did exactly
that on 1.1 GB of headroom: every clone and `npm install` ended in ENOSPC, the
failures counted as transient, and the same jobs failed the same way after each
five-minute pause, fifty-four times in an hour), so the daemon also measures
the work directory of every local run as it ends (`runs.work_mb`) and, each
tick, lets a local slot take only a project whose footprint the free space
above the floor still pays for - the largest of the project's last ten measured
local runs, or `daemon.setup_mb` (default 1024) until a project's runs have
measured it. Each start claims its project's footprint, a run still in setup
(no brief written yet) holds its footprint until its brief exists, and a
project the rest no longer pays for waits while a smaller one starts (the first
hour of the admission held every slot behind the fleet's largest footprint:
1455 MB of room and nothing started, while four of five projects took under 900
MB). One run is always admitted while none is in flight so a small disk still
measures itself, and a slot held back this way leaves the queue as short of
hands as a busy one (below).

A held project shows in the idle reason as `N queued wait: N for <project>
(local needs M MB of disk)`, and a slot no project fits says `disk headroom: R
MB above daemon.min_free_mb F with K run(s) setting up; waits: <project> (M
MB), ...`; `daemon.setup_mb` 0 turns the admission off. Hands keep their own
disks.

### The load governor

The machine itself is governed the same way
(`crates/hive-runner/src/daemon_load.rs`, sized by `capacity.rs`): a 12-core
16 GB laptop once told to run twelve local slots leased seven jobs within a few
seconds and ran their `npm ci`, test suites and `cargo test` builds at once, at a
load average of forty with 2.3 GB of its 3 GB swap in use. There is no slot
setting any more: every machine works out its own slots from its hardware - the
smaller of its physical cores and one run per 3 GB of RAM, never under one (a
12-core 16 GB laptop: five; a 32-core 64 GB box: twenty-one) - and each paired
machine does the same from the cores and memory its hands report on every
probe. The fleet's total is the sum over the active machines, and the fleet's
own work of a project may have `ceil(total / projects with work)` jobs in
flight, so a lone busy project uses every slot and several share them fairly;
the owner's work is not held to that share (see the express lane below), but
the last free slot of a machine is kept back from it; `hive status` shows it as
`slots 18 = this machine 10 + vm-1 8, per project 6`. The one optional override is
`capacity` (auto by default; a number caps this machine, 0 keeps it idle), and
`hive daemon --max-jobs N` overrides both for one daemon; `hive stop` pauses.
The startup line `load governor: up to N local run(s) at once
(auto|capacity|--max-jobs; C cores, P CPUs, M MB), nothing new over load L or
under F MB of memory free; children run at nice 10, builds at -jJ, the daemon
itself at nice 5` names what is in force.

Before leasing it also reads the one-minute load average and the memory a new
run could use (free, inactive, speculative and purgeable pages on macOS - the
caches the kernel drops on request, a gigabyte or two on a 16 GB laptop whose
`free` reads a few hundred megabytes - `MemAvailable` on Linux) and leases
nothing new while the load is over the load line (twice the number
of CPUs - the load average counts runnable threads, and a laptop with an
emulator or a browser build sits at its CPU count for hours while its CPUs are
not busy; a line at the CPU count held the fleet all day) or the memory is
under 1024 MB (both internal constants, not settings), or while macOS itself
reports critical memory pressure; the runs in flight finish, the idle line says
`machine saturated: load 40.1 on 12 CPUs is over the line 24` or
`machine saturated: 512 MB of memory free, under the floor 1024`
once per change rather than per tick. A queue behind held slots is as short of
hands as one behind busy slots: once an improve or task job has waited half an
hour that way, the daemon rents a machine itself when `compute.auto_approve` is
on and `compute.max_vms` and `compute.max_hours_per_day` allow (one open
request at a time, four hours, `AUTO_COMPUTE_HOURS`). Otherwise it says why
in the log (`hands wanted: the daemon rents none (compute.auto_approve is
off)`, said again when the reason changes) and posts `hands wanted` to the
owner once; after a request that failed it waits and asks again by itself
(`docs/machines.md`, "When a request fails"). A job
whose needs only a rented machine meets does not wait for the slots to fill:
it rents after ten minutes on the same terms (`docs/machines.md`, "When no
machine fits").

The kernel's memory warning (the level under critical, which a 16 GB laptop
reports for hours with a browser open) is not a hold: while it stands the
daemon starts half as many local runs at once (the machine's slots halved, never
under one), and the experiment lane's measurements in progress count as runs
under the cap, since their builds are load like any other.

Dictating in the console adds one hold. While the hub is transcribing and
memory is short (the kernel warns, or under 3072 MB are free), the local slots
still offered take the owner's work alone, and local background work, a
measurement of the experiment lane among it, waits. Running jobs are not
interrupted. The hold reads `machine saturated: low memory during
dictation; local background work waits`.

### The express lane for the owner's work

A load hold alone (not memory, not a restart window) keeps one local slot open
as the express lane: it leases only the owner's work - lead runs, answers,
`task:` jobs, the jobs your own answers queued - while the load stays under twice the load line and the run
cap has room; the idle line adds `one express slot stays open for the owner's
work`. The fleet's own builds and checks are what push the load over the
line, and without the lane they held the owner's tasks behind themselves. The
cap itself is the other way they did it: with two local slots and both
slots on fleet verifies, the lead sitting your *Try again another way* queued
waited forty minutes for a slot. So when every slot under the cap is busy with
the fleet's work, none of it is the owner's, no slot is reserved for a restart
and the machine is not hard-pressed (memory, the floor, twice the load line),
the daemon lends one slot over the cap to the owner's work alone - one at a
time, never while an owner run is already in flight - with the line `every slot of this machine is busy
with the fleet's work; one express slot stays open for the owner's work`.

On top of that, while owner-driven work this machine could run is queued,
one local slot is held for it. Under the cap the fleet's work cannot take
that slot. Over the cap, the load line at any height or the memory floor, the
owner's one run starts there anyway, and only the kernel's critical memory
pressure keeps it shut. A fleet run is asked to yield only when the owner's job
could then start. [owner-reservation.md](owner-reservation.md) explains how
this works and why.

A free slot was not a free lane, though: a project's own work lanes
(the fleet's per-project share, narrowed to what fits the commit cap while its checks
take turns) counted the fleet's runs and the owner's alike, so an owner's task
queued behind one long fleet `improve` job in its project waited four hours
while the daemon leased fifty runs in other projects around it. Now the owner's
work goes first in its own project: while an owner-driven work job (`task:`,
`security:`) is queued in a project, the fleet's work jobs of that project stay
in the queue, and when the lanes in the owner's job's way are held and some by
the fleet's runs - the narrowed lanes (fewer than the share), the owner's own
bound under the verify lock (below), or every slot of the fleet (no slot the
dispatch would offer this tick: a paired machine's free slot or the load
governor's room here, not the fleet's nominal total) - the daemon
asks the youngest of those runs to hold at its current
step - the same hold the restart uses: the clone and its commits stay, the job
goes back to the queue costing it no attempt, and the same agent carries it on
from its harness session once the owner's run has a lane. The daemon says
`<project>: <job> (improve) holds after its current step so the owner's <job>
can start; it carries on later`, writes a `job.yield` event on the fleet job
(`project`, `run`, `to`), and the held run's summary reads `held so the owner's
work could start first after N steps`. The owner's own runs are never held.

The narrowed lanes are the fleet's, not the owner's. On the brain the check
takes twenty to twenty-seven minutes against a forty-minute commit cap, so one
lane of five is open, and the jobs the lead planned from the owner's tasks -
one and a half to two and a half hours each - serialised behind each other
through that one lane: four of them sat queued ten to thirteen hours with no
attempt, and the yield could not help, since the run in the lane was the
owner's own. And the share itself starved the owner: eight projects holding one
idle job each made it one lane of five, and on 2026-11-26 the brain ran eight
owner tasks one at a time while the other slots went to idle work elsewhere. So
the owner's work (a lead's sitting, an answer, the jobs planned from the owner's
tasks, `task:…`, the security updates) takes any free slot, past the narrowed
count and past the share, with two bounds. The last free local slot of a tick is
kept back from the owner's work past its project's share, so a lead's sitting
for the owner's message, an answer, a review or another project's owner task
does not wait for one of the tasks to end ("past the share" counts the owner's
own work jobs in the project, so its first task in a project the fleet fills
still takes that slot). And while `verify.lock` is on, a project runs at most
its share plus one work jobs, the owner's past that wait: a run's commit cap is
fixed when it starts, and a run past the bound would queue one more check in
front of an earlier run's commit than its cap covers. Every owner work run of
the project, the first one started alone included, gets a commit cap that
covers the bound - `(share + 1) × the verify median + harness.step_timeout`,
never below the configured cap - since the runs that start after it may put
their checks before its commit; at a share of one with the default five-minute
step the run log says `commit cap widened to 51 min: up to 2 checks share the
verify lock on amistio-template (verify ~23 min each)`. The share counts the
paired machines' slots too, so the checks counted are never more than this
machine holds runs at once - its slots and the owner's one express slot past
them: a two-slot machine at a share of four counts three checks, not five.
The fleet's work runs count toward the bound but keep the configured cap, as
they stay within the narrowed lanes. At a share of one nothing is narrowed,
yet a fleet run already in flight keeps the configured cap beside the owner's
run: its commit may wait out the owner's check and fail at that cap, as before
the bound (the project's fleet work queued after the owner's waits for it, so
only a run started earlier is exposed); a lead's commit and the landing's own check take the same lock
and are not counted, the step's grace covers them. The fleet's work keeps the narrowed
lanes, and a fleet run in the owner's way is still asked to hold, so the lanes
return to their count and its own commit is not killed waiting on the owner's
check.

These counts are per machine (TASK-156). The verify lock is a file under each
machine's own home, so a commit waits only for the checks on its machine, and
a lease counts a project's jobs in flight on the machine it leases for - the
run's executor, or the machine named in the `job.lease` event (`executor`)
until the run starts. The share there is that machine's slots over the
projects with work it could take - a job it could run: the machine serves the
project, offers every word the job needs, and is not kept for other work -
never below the fleet's share; the owner's bound is that share plus one. On
2026-11-27 the brain had three runs on the Mac and three Mac-only research
jobs of other projects queued: the fleet-wide count left a rented 8-core Linux
machine one or two of the brain's nine waiting jobs. Counted per machine, the
three on the Mac do not fill the hand's count and the Mac-only jobs do not
divide its eight slots.

The owner's work fits every restart window too (the window names the
kinds expected to end before the runs in flight, a task on the brain never was
one, and the same tasks waited through seven windows in a day; see
[runner.md](runner.md)).

The lead's own sitting is outside its project's count altogether. A sitting
reads and posts for a minute, plans the owner's work and directs the fleet's;
with a per-project share of 2 and two long fleet `improve` runs in the project,
the sitting an owner's *continue* queued once waited 54 minutes for a lane the
express slot had offered it every tick. Now a project lead's sitting leases
whatever the project's lanes hold (at most one short run over the limit: one
lead leases one job at a time); a role lead's standing sitting (`lead-role:`)
is the fleet's work and keeps the count.

### Nice, build jobs and probes

Remote hands carry their own load and are not capped by this machine's
governor. Every run the daemon starts here - the worker, its `npm ci`, its test
suite, the clone's removal - runs at nice 10, so the owner's own work and the
daemon's loop stay responsive while the fleet works. Nice keeps the machine
responsive, not cool: four runs each compiling on all twelve cores still ran
the laptop hot for most of a day, so the daemon also exports
`CARGO_BUILD_JOBS=<daemon.build_jobs>` (default 0: half the physical cores) to
everything it spawns - a worker's `cargo test`, the pre-commit verification
that inherits the worker's environment, the run-end check, the
self-update build's `-j`, the experiment lane's measurements (each fixture's
share of the cores, `evolve.measure_parallel`, never over this cap) - whenever
the environment does not set it already, so an owner's own export or a recipe's
`env:` wins and a `-j` on a command line still overrides it. Other toolchains
read their own variables (`GOMAXPROCS`, `MAKEFLAGS`); a recipe sets those where
a project needs them.

The daemon itself lowers its own priority to `daemon.nice` (default 5) as it
starts, so its planning, sweeps and delivery passes yield to the owner's
foreground work while the loop still comes before the fleet's builds; 0 leaves
the level the service started it at, and a `renice` by hand does not survive
the restart a self-update brings, which is why the daemon does it itself.

`hive executor probe local` probes this machine the same way (git, free space
under `~/.hive/work`), and a passing probe run by the owner clears the
projects a failed setup marked unfit here, instead of waiting a day for the
marks to expire. While queued work waits behind an unfit mark, the maintenance
pass also re-probes after `daemon.unfit_reprobe_minutes` (default 60; 0 off),
then doubles the wait for that executor/project/tool up to one day; a passing
daemon probe clears only that project's mark. A mark about a tool (`lacks
node@22`, `lacks bundle`, `lacks mise`) is cleared only once the tool
answers - the probe runs `mise where PIN` or `TOOL --version` on the machine
first (on remote hands through their `tool` verb; older hands are cleared as
before), since a probe that looked only at git and disk sent the jobs back into
the same failing setup every hour; while the tool is still missing the mark
stays, the re-probe wait doubles as after a failed probe, and the mark expires
a day after the setup failed, so the setup gets one real try a day. A pin the
recipe no longer lists is cleared whether or not it is installed.

A `mise install` that fails because the network did (a name that does not
resolve, a refused, reset or timed-out connection) says nothing about the
machine. The job goes back to the queue with its attempt intact, the project
waits five minutes on that executor (`could not reach the network to install
node@22`), and then the install is tried again; no probe is needed and nobody
is asked to install anything.

Remote hands take a recipe's `tools:` and `env:` the way the hub does - the
worker runs under `mise exec PIN… --` with the recipe's env set, after the
`setup:` lines ran there - once their probe answers `recipe=1` (hands shipped
since this landed do; `hive pair` refreshes older ones, then `hive executor
probe NAME`); until then such a project runs on the hub only, as before, which
kept five of eight projects off the hands.

A setup that fails twice the same way marks the project unfit for that executor
and plans the setup repair job described under [the verify
command](#the-verify-command), which that mark lets through; a failure the machine did not cause - a dead network, a full disk (`no
space left on device`, `disk quota exceeded`) - never does, and the job simply
goes back to the queue. While a mark holds queued jobs, the daemon's idle line
says so (`no queued job; 3 queued wait: 3 for blog (local cannot set up
Gemfile.lock); …`) with the probe command, instead of a bare `no queued job`
over a queue nobody can see. The login check the daemon runs on an executor is
a two-step harness run asked for the one line `SUMMARY: ok`; it passes when the
provider answered, which includes a run that spent its two steps on a command
and stopped at the budget after one or more model calls - the login held, the
model merely wandered. A run the provider never answered fails the check.

### A red default branch

When a run's own check fails, the run asks whether the base was already red
before it charges the job: it runs the same check on the base tree, the
commit the job branched from, in a throwaway worktree beside the clone. When
the base fails too, the run's summary says so (`... the base <sha> was already
red before this job (verify exit N on the base tree), so this is not a
regression the job introduced; nothing landed`), the run's commits are kept so
that a retry can start from them, and the failure counts as transient: the job
runs again after a growing pause
([Failed jobs and recovery](recovery.md#failed-jobs-and-recovery)).

Nothing more follows from a red default branch under delivery by pull
request. The local landing queued one fix job for it, held the project's
other work and asked the owner after half an hour; none of the three is in
the runner today, so nothing sets out to repair a default branch that stays
red. Give the project a task for it, or fix it by hand. A project without an
upstream, which still lands locally, keeps one rule of its own: when the
merged result fails the check and the default branch fails it too, the
branch is kept and the landing waits `landing.base_red_retry_minutes` (10)
before it is tried again (event `land.base-red`).

A check that did not run to a verdict - the disk under `daemon.min_free_mb`
(exit 71), the verify lock given up (exit 75), a timeout, a worktree that could
not be made - says nothing about either tree: the base is not called red, and
the base tree is not checked at all when the job's own check could not run.

The base check reads and leaves the same verified-tree memos as the run's own
check ([The verify command](#the-verify-command)): a base tree this user
passed within `landing.verify_memo_hours` - as a run's committed tree, a local
landing's, or an earlier base check's - is green without taking the project's
verify lock (`base verify skipped: tree <tree> already passed this check on
this store`), and a base the check passes here is memoed for the next run that
fails on it. The measured reason: the three brain runs that failed their check
on 2026-11-04 each re-checked the same main tree, fifteen to twenty-five
minutes of the lock apiece, to learn the same thing.

A branch that changes `docs/context/environment.md` alone was yours to merge
under the local landing (ADR-026: the daemon held the branch and asked once
on the project's `runner/environment` thread). It is delivered as a pull
request like any other now, and the reviewer's rule does not single the path
out ([The complexity rule](review.md#the-complexity-rule)): the reviewer
merges it unless another reason holds it, or every pull request when
`review.merge=ask`.

### Verifications take turns

The same verification command runs more than once per change - in the worker
clone's pre-commit hook at every commit, once more when the run ends, and
again where the reviewer checks the pull request out - and on one machine
those runs overlap across clones.
When the clones share a build cache (a `CARGO_TARGET_DIR`, a Gradle or Bazel
cache: the usual way to keep a large build fast and the disk small) two
overlapping runs rewrite each other's artifacts mid-run and both fail for
reasons neither branch contains, so a good branch is charged or the default
branch is judged red. `hive settings set verify.lock project` makes the
verifications of one project take turns on the machine (`machine`: every
verification does); the command runs under an atomic lock in
`$HIVE_HOME/locks/`, a later arrival prints that it is waiting and for whom, a
lock whose holder has died is removed by the next arrival, and a wait longer
than `minutes_per_job` gives up with exit 75 without running the command.
Waiters take turns first come, first served, and the checks that end a run
(and a landing's verify) go ahead of commit hooks: each waiter leaves a
ticket in `$HIVE_HOME/locks/<lock>.queue/` (`<turn>-<seconds>-<pid>`, turn 0
for an end check, 1 for a hook; a dead waiter's ticket is removed by the next
one to look) and takes the lock only when its ticket is the first live one.
Before (TASK-143 item 4), whichever waiter polled first after a release won,
so a finished run's end check could wait behind hooks that arrived after it
while its slot stayed taken. A run's end check also writes the run's id into
its ticket (`HIVE_VERIFY_RUN`): while a finished run waits only for the lock,
the daemon does not count it against this machine's slots, so the next job
starts meanwhile; the run counts again once its check holds the lock.
Taking turns does not make a shared cache tell one checkout from another: a
build system that decides freshness by file times still needs what the
checkout owns refreshed before it builds. For a Cargo project whose check
builds into a target dir outside the clone - the recipe's `CARGO_TARGET_DIR`
or the one the verify command names - the daemon does this itself: every
check it runs (the pre-commit hook's, the run's own, the base tree's, a
landing's) touches the tree's tracked `*.rs`, `Cargo.toml` and `build.rs`
files *inside the lock, after the wait*, so the workspace crates rebuild from
the tree being judged while the dependency cache stays. The place matters:
Cargo names a workspace crate by its path relative to the workspace root and
calls it fresh when its sources are older than the artifact, so a clone whose
hook waited an hour behind another clone's check inherited that clone's test
binaries - on 2026-11-04 two brain runs passed their hook that way and failed
the run-end check, one with a compile error, after a day's work each.

Taking turns also sets how many work jobs a project can usefully run at once:
with a per-project share of 4 and a check that takes eight minutes, a clone's
commit may wait for three other checks before its own and the harness kills the
command at `harness.commit_timeout` (25 min by default; plain commands stop at
`harness.step_timeout`) - the run retries, and the lanes burn their budget
waiting on each other. So the daemon measures the check's own run time
(`verify_seconds`, the lock's wait excluded; the local flow recorded it on
every `land.landed` event, and those measurements are what an older store
still reads) and leases `improve` and `task` jobs for the project only up to the lanes that
fit that commit cap (`commit_timeout / median of the last five`, never below
one; the cap is `harness.commit_timeout`, never below `harness.step_timeout`,
the same deadline the harness gives the gated commit); research, ballots and
answers keep the plain limit. The project's idle line says so: `2 of 4 work
lanes open: the check takes ~10 min and 2 in a row fit the 25 min commit cap
(harness.commit_timeout)`. A quicker check, a longer commit cap, or
`verify.lock off` opens the lanes again. The lanes are the fleet's: the owner's
work takes lanes beyond the count at once, up to the share plus one work jobs,
each of its runs with a commit cap widened to cover that many checks - at a
share of one too (see the express lane above).

When the deadline still lands on a worker's `git commit` - the change finished,
the pre-commit check did not - the runner does not discard the tree: if the
worker exited normally, left no commit, and the run's transcript shows a `git
commit` step that timed out, the runner commits what the worker left (tracked
changes and whatever it had staged, under the worker's own `-m` message when it
gave one, signed with the run key and carrying the provenance trailers; only
the pre-commit check is skipped) and the run's own verification judges it like
any other commit. The run log says `the runner committed its work for
verification`; a worker that stopped for a reason of its own keeps its verdict.

## Pipelines: what a push set running on GitHub

A push is not the end of a delivery: the repository's GitHub Actions
workflows run on it, and a red one is a regression Hive made. So the daemon
watches what its own pushes set off - and, since a project's default branch
is Hive's to keep green whoever pushed to it, the head of that branch on
the forge as well. Each tick, for every active project
whose remote is on GitHub, it takes the pushes of the last 48 hours that
still have no verdict - every `land.pr` push, the head a pull request was
opened or updated from - and asks GitHub for the runs on that commit (`gh
run list --commit`, the GitHub CLI logged in as the user the daemon runs
as, with read access to the repository's Actions). It counts the runs the
push itself caused (`push`, `pull_request`, `pull_request_target`,
`merge_group`, and the `dynamic` runs of the repository's own workflows,
not GitHub's **Dependabot Updates** and **Dependency Graph**) and records
one verdict per push as an event with the runs in its detail:
`pipeline.passed` when every counted run finished green (`skipped` and
`neutral` count as green); `pipeline.failed` when one failed, timed out,
did not start or wants your approval; `pipeline.none` when nothing ran for
the push ten minutes after it, or every run was cancelled; `pipeline.gave-up`
when a run is still going `pipeline.wait_hours` (default `3`) after the push.
While runs are still going the daemon looks again every three minutes - a
failure beside a run that is still going is reported once the push is half
an hour old, so one slow deployment does not hide a failed test suite.

A `failed` or `gave-up` verdict is a `finding` for you on the project's
`runner/pipeline` thread: which workflow failed, the step that failed in
each failed job, the last lines of its log and, above them, the lines that
start with `error` (a compiler's errors come long before the tail of
`Checking ...` lines; at most 40 lines or 6 KB, then a line naming the
command that lists them all; secrets redacted), what the push
landed, and the command that re-runs the failed jobs (`gh run rerun <id>
--failed`); `none` is only recorded, since a push that ran nothing broke
nothing. When a later push to the default branch passes, the daemon closes
the `failed` findings it posted for older pushes to that branch: each gets a
`result`, resolution `dropped`, that names the green commit. A finding closes
only when every workflow that failed there succeeded on the green commit; one
that did not run there, or has a cancelled or skipped run there, leaves it
open. A finding about a pull request, about a newer push, or by anyone else
stays open too. With `pipeline.watch` at `fix`, the default, a red pipeline also
queues one fix job for the project (`task`, tier 1, priority 60, source
`pipeline:<slug>`) whose brief carries the same evidence and the project's
verify command: a worker takes it like any other job, and its branch is
delivered as a pull request and watched in turn. When the red push was to a
pull request, the job's clone starts on that pull request's head (the
default branch does not hold the red code), the brief says so, and while
the pull request is open the branch is pushed onto it rather than opened as
a second pull request. A worker has no `gh` of its own, so the brief is
what it knows of the failure; when GitHub no longer has the failed log
(HTTP 410 or 404: the repository's log retention passed, or someone deleted
it) the daemon does not plan a job around a brief with no error in it. It
reruns the failed jobs instead (`gh run rerun <id> --failed`, once per
commit, recorded as `pipeline.rerun` with the reason), polls the rerun like
a push of its own and judges that: green means there was nothing to fix and
the verdict says so; red again gives a fresh log, and the brief carries it
with a line that says the first attempt's log had expired. A rerun GitHub
refuses, and a log the daemon could not read for another reason (a timeout,
say), plan the job at once with the error named in the brief and the
finding, so a worker knows the log is missing rather than empty. A run that
is red only because GitHub found no runner for a job (`runs-on:
macos-latest` while hosted macOS runners are short; the job is cancelled
before any step and its check run's annotation says "not acquired by
Runner") is not the code's either: the daemon reads those annotations
(`gh api repos/R/check-runs/JOB/annotations`), reruns the failed jobs once
in the same way, and when the rerun finds no runner again it posts the
finding naming the jobs and GitHub's words and plans no fix job, since no
change to the code can make it green. On the default branch it says so once:
while that finding is open, a later push that is red only for want of a
runner, in no workflow the finding does not name, gets its `pipeline.failed`
event with the same post and no finding of its own. A new finding follows
once the first is closed or answered, when another workflow fails too, or
when a step ran and failed. A finding about a shortage closes only when the
push that passes is newer than every red push of the branch. A run in which any job failed a step
stays the code's, and so does one whose annotations cannot be read. One such
job is open per project at a time -
a second red push while it waits refreshes the queued job's brief instead
of queueing a second one - and after three fix jobs in 24 hours the daemon
plans no more and says so in the finding, so a pipeline that is red for a
reason outside the code (a secret that expired, a runner that is off) does
not turn into a day of workers. When several pushes of one project are
waiting for a verdict, only the newest gets the finding and the job; the
older ones are recorded as superseded. `watch` keeps the findings and skips
the jobs; `off` reads nothing. A repository the active gh login cannot read
(HTTP 403 or 404) is read as another account `gh auth status` lists when
one can see it, and that account is remembered for the project; when none
can, it is reported once as `pipeline.unreadable` with the accounts tried,
left alone for an hour and tried again after it ([the
runner](runner.md#the-daemon-loop) has the detail).

The branch head is read every ten minutes (`gh api
repos/<owner>/<repo>/branches/<branch>`, the branch the local default branch
tracks, `origin/<default>` when it tracks none). A head that is one of
Hive's own pushes, or a commit already judged, is left alone; any other
is judged by the same rules, its verdict recorded with `head: true` and the
login or name that pushed it (`by`), and a red one is a finding and a fix job
like a push's. The merge of a pull request is such a head: the merge commit
is the forge's, not a push of Hive's, so a merge that turns the default
branch red is found here, whoever merged it. One difference from a push's
fix job: a worker starts from the project checkout, so the job is planned
only once the checkout's default branch holds the commit. The delivery pass
brings it there - it fetches each project's upstream and fast-forwards the
local default branch every pass ([above](#the-local-default-branch-follows-the-upstream)),
because a tracking ref nobody fetches never says the forge moved: before
this, a merge made on GitHub never reached the checkout, and the red head
waited its two hours for nothing. Until the checkout holds the commit the
daemon looks again every three minutes and the log says it is waiting; when
the checkout still lacks the commit two hours after the daemon first saw the
failure - a dirty checkout on the default branch is the usual reason - the
finding goes out without a job and names what holds the checkout behind (the
`land.sync-skipped` reason, when there is one), so you can see what to clear. The
brief of a head's fix job says that the push was not Hive's and that Hive
looks after the branch all the same.

`hive pipeline` shows, per project, the branch head last read (who pushed
it, and since when a red one waits for the checkout), the pushes still being
watched and the last verdicts (`(pushed by X)` on a head's; a red one names
its fix job and how that job stands - `(queued)`, `(leased)`, `(done)`, or
`(failed: blocked: ...)` with the worker's first words, so a red pipeline
whose fix came back blocked reads as yours, not as looked after), with `--project
<slug>` for one, `--all` for every active project, `--limit N` for more
history and `--json` for the records (`head` holds the sha, `by`, `read`,
`next` and `waiting_since`); `hive pipeline --check` reads GitHub now
instead of waiting for the daemon's pass. `GET /api/v1/tasks/<id>` carries
the verdict on a task's own push (`delivery.pipeline` and
`delivery.pipeline_job`); the console's delivery line does not show it.

## Dependencies: security alerts and the release-age rule

One rule governs every dependency change in every project Hive manages: **a
version is adopted only once it is `dependencies.min_release_age_days` old**
(default `3` days, a store-wide setting, `0` turns the wait off). A package
that is hijacked or shipped broken is usually pulled within days; waiting
that long costs little against a known vulnerability and nothing against a
routine bump. The publish dates come from the package's own registry - npm,
crates.io, PyPI, the Go module proxy, RubyGems - and are cached in the store
once known (`release_age:<ecosystem>:<name>:<version>` in `meta`), since a
publish date never changes. The rule is applied by the watcher before it
queues an update and by the local landing before it merges a branch; a pull
request on the forge does not apply it (below).

**The watcher.** Once per `dependencies.alert_check_minutes` (default `60`)
the daemon reads each active project's open Dependabot alerts through the
`gh` CLI it already uses (`gh api repos/<owner>/<repo>/dependabot/alerts`,
GitHub remotes only), groups them by manifest and asks the registry, for
every vulnerable package, for the newest patched version that stays within
the installed version's compatible range - same major, same minor below
`1.0` - and is at least the rule's age. Those become **one Tier 1 `task` job
per manifest** (source `security:<slug>:<manifest>:<alert numbers>`, priority
`90`, `security.queued` in the log) whose brief is the exact versions and the
package-manager commands that adopt them - `npm install next@16.4.2`, `cargo
update -p x --precise 1.2.3`, `uv lock --upgrade-package`, `go get`, `bundle
update --conservative` - and nothing else: change no other package, never a
blanket update, rebuild a committed bundle when the repository has one, run
the project's check, one commit. Because the owner is waiting on it, a
security job counts as the owner's own work: it may take the load governor's
express lane, and on any other slot it waits its turn, oldest job first; its
worker brief names the lockfile change as the job instead of forbidding it (every other job still
reads "never change a lockfile - dependencies are Tier 2"). A patched version
younger than the rule is not queued yet: the daemon logs the date it becomes
eligible (`security.waiting`) and queues it on the first pass after that.
Alerts a job already covers - queued, running, or finished within the last
24 hours, while its pull request may still be open - are not queued again.
A manifest whose last job ended `blocked` (no solution for the lockfile, a
Tier 2 change the worker would not make) is not queued again while the
alerts and the versions on offer are what that job was given: a new job
would block the same way and ask you the same question again. The hold is
said once (`repeat.held`, a `held` line in `hive status` naming the reason)
and lifts by itself when an alert opens or closes or a newer patched
version is published.
What the watcher cannot take it hands to you, once each, as a `finding` marked
for the owner on the project's `security/dependabot` thread, where it waits in
the console's For you inbox with two buttons: a fix that
needs a **major upgrade** (`security.major`; a Tier 2 change by the
constitution, so the finding asks "Yes: Upgrade it / No: Leave it to me" and
your yes queues the upgrade as a security job - or set
`dependencies.major_updates auto` and the watcher queues major upgrades like
any other fix, to the newest eligible version of the patched line, and
answers the finding that asked you itself (`security.auto_major`, naming the
job) so the question leaves your inbox the moment the setting decides it), an alert
whose advisory names **no patched version** yet (`security.unfixable`, "Yes:
Look for a way around it / No: Keep watching"; the update is queued the
moment one is published and old enough), an **ecosystem the watcher does
not read** (`security.unsupported`: it reads npm, Cargo, pip, Go and
RubyGems), and alerts **switched off** on GitHub or unreadable to the
signed-in `gh` account (`security.disabled`, with the setting to turn on).
When an alert behind a finding is closed on GitHub - fixed by hand, dismissed,
or gone with the dependency - the watcher answers the finding itself
(`security.closed`) so nothing stale waits for you. A security job whose
branch was never delivered is settled as overtaken (`land.settled`,
`outcome` `overtaken`) once none of its alerts is open and a pull request
merged after it finished: that merge closed them, and the branch has
nothing left to deliver. One with a pull request open is left to it.
`dependencies.security_updates off` stops the watcher; the watcher's memory
per project is the `meta` row `dependabot:<slug>`.

**The pull request.** The local landing read the rule itself: it diffed the
pins between the default branch and the branch (`Cargo.lock`,
`package-lock.json`, `pnpm-lock.yaml` in every shape pnpm has written,
`yarn.lock` classic and berry, `uv.lock`, `Gemfile.lock`), asked the registry
how old every new version was, recorded a `land.release-age` event naming the
versions adopted, and held a branch with a version younger than the rule
(reason `release-age`, with the date it could land from), a jump past the
compatible range (`next 16.3.8 -> 17.0.0`), a lockfile it did not read
(`poetry.lock`, `go.sum`, `bun.lock`) or a registry it could not ask - with
one exception, a branch the **security watcher** queued (job source
`security:…`) past the compatible range when `dependencies.major_updates` is
`auto`, which carried `authorized: dependencies.major_updates` in its event.
That reading still runs where a branch lands locally: a project without an
upstream and `hive land --branch B --local` ([Moving from the local
landing](#moving-from-the-local-landing)). A pull request carries no
release-age reading today: the watcher already waits for a patched version to
be the rule's age before it queues the update, and a pull request that bumps
a lockfile is read by the reviewer like any other - its rule looks at
guarded paths and who pushed the branch, not versions ([The complexity
rule](review.md#the-complexity-rule)). A lockfile change you want to see
before it merges is one to set `review.merge=ask` for, until the pull request
body carries the versions and their ages.

## Credentials

"With the git credentials this machine already has" means the daemon is only
as unattended as your credentials are. An SSH key that lives in an agent
which asks you before each use (1Password's SSH agent, a hardware key) makes
every push wait for a click that never comes at 3 a.m.: `push failed:
sign_and_send_pubkey: signing failed ... communication with agent failed`
lines in the daemon log, branches piling up undelivered. No vault whitelists a
process for good - 1Password's agent remembers an approval only until the app
locks - so the honest answer is a key of the daemon's own (ADR-041):

- Make the daemon a key GitHub knows and that can do nothing but push this
  repository: a **deploy key with write access** on the repository (or a
  machine user's key). In 1Password, keep it as an SSH Key item in a vault of
  its own, say `Hive`, and create a **Service Account** (Developer > Service
  Accounts) with **read-only** access to that vault only - service accounts
  cannot see your Private vault and never need the app to be unlocked.
- `hive cred token` - paste the service-account token once. It goes to the
  login Keychain on macOS (service `hive`, account
  `OP_SERVICE_ACCOUNT_TOKEN`), to `$HIVE_HOME/secrets/` as a 0600 file
  elsewhere, never on a command line, never in the store.
- `hive cred set "op://Hive/hive push key/private key?ssh-format=openssh"`
  - the setting `push.credential` holds a **reference**, never the key. `set`
  reads the key, prints its fingerprint and public key, probes every
  project's upstream with a dry-run push through that key alone, and saves
  the reference only when the remote answers. A key the remote refuses names
  the public key to add as a deploy key and saves nothing.
- `hive cred status` (also `--json`) says what is set and where the token was
  found; `hive cred clear [--token]` returns the daemon to your credentials.

The same steps live in the hub (ADR-042): Settings > **Push key** > *Choose a
key…* opens a picker that lists the providers this machine has (1Password,
the macOS Keychain, a key file), takes the service-account token once, lets
you browse the vaults and SSH Key items the token can see and pick one, then
**Test and save** runs the same read-and-probe as `hive cred set`. A refused
key shows its public key to add as a deploy key and saves nothing; *Remove*
is `hive cred clear`. The hub route (`/api/v1/cred`) answers only on
loopback, only with the `X-Hive-Cred` header, and records the change as
`human:dashboard`, so the browser gets no more than the CLI does - the token
and the key never pass through the settings store or the page.

Without 1Password, `keychain://SERVICE/ACCOUNT` names a macOS Keychain item
holding the key, and `file:///ABSOLUTE/PATH` a 0600 file (a symlink or a
looser mode is refused). Whatever the reference, the daemon resolves it when
it pushes a branch and when it fetches the upstream to fast-forward the local
default branch, writes the key 0600 into a 0700 directory under
`$HIVE_HOME/tmp` for the seconds of the call, runs `ssh -oBatchMode=yes
-oIdentitiesOnly=yes -oIdentityAgent=none -i <that file>` for exactly that
push or fetch, and removes it. A key that cannot be resolved holds the
delivery (`land.pr-held` with `push credential: <why>` in its note, shown on
the task's row in the hub and by `hive land`); the daemon never falls back to your
credentials, and no reference is resolved inside a worker - the one exception
is an MCP server's secret, which `hive mcp` resolves on the local executor
for the request it sends and never prints (see [Connecting the outside
world](board.md#connecting-the-outside-world-hive-mcp)). Only the owner runs `hive
cred token|set|clear` or sets `push.credential`; agents may read `hive cred
status`. Rolling back is `hive cred clear` (ADR-037's behaviour
returns at once), then revoke the service account and the deploy key.

### An upstream with an https url

Git offers a key over ssh only. An upstream whose url is an https one
(`origin` cloned over https, with no ssh push url beside it) therefore
ignores the daemon's key: the push fails with `could not read Username for
'https://github.com': terminal prompts disabled`, however good the key is.
Nine deliveries of one project were held that way in three days, while a
project with an ssh push url beside the same kind of url delivered.

So with `push.credential` set, a push or fetch that GitHub refuses for want
of a credential is made once more over ssh:

- the daemon runs the command against the url as the checkout has it, as
  before;
- when all git answers is `fatal: could not read Username for
  'https://github.com': terminal prompts disabled` and the url is GitHub's
  (`https://github.com/OWNER/REPO`, with or without `.git`), it runs the
  same command against `git@github.com:OWNER/REPO.git`, with the key.

Both are read strictly, because a push must never go anywhere but where the
url points:

- git ends the host at the first `/`, `?` or `#`, so
  `https://HOST?@github.com/OWNER/REPO` goes to HOST. Only GitHub's address,
  one `/` and the two names count, the names of letters, digits, `.`, `_`
  and `-` alone. A url with a user name, a port, a query, a fragment, a
  further path or a trailing `/` stays on the url it has;
- git's answer must end with that line and hold nothing else; only its
  notice of a redirect within GitHub (`warning: redirecting to
  https://github.com/...`) may come before it. The line names the address
  git asked the credential for, but one such line among others proves
  nothing. The host git reached writes part of what git prints: a server's
  error comes out as `fatal: remote error:` and the server's own words,
  line breaks included, so a host can end git's answer with this very
  line. And that host is not always the url's: the checkout's own config
  may send the url elsewhere (`url.*.insteadOf`), and a server may redirect
  it. So a line before or after it, another address in it, or the address
  with the repository's path (`credential.useHttpPath`) leaves the command
  where it failed. So does a failure that names no address (`unable to get
  password from user`, which git says where `credential.interactive` is
  `never`) or asks for the password alone (`could not read Password`, where
  the config names the user). The note says what to do;
- the url must be the one git asks. Where the checkout's own config puts
  another in its place (`url.*.insteadOf`: `git ls-remote --get-url URL`
  answers another url), nothing is tried over ssh, whatever git says. The
  host such a url is sent to can send git on to GitHub, and GitHub's
  question is then git's own answer although the command went elsewhere
  first.

This holds for every push and fetch the daemon makes on the upstream: a
branch pushed or deleted, the default branch and a pull request's head
fetched, the head a review checks out. The checkout's config is not changed.
A command that succeeds over https is not touched - a GitHub App token
(below), or a credential the checkout's own config holds. A credential git
has and the forge refuses (`Authentication failed`) is not a reason to try
ssh either. Without `push.credential`, and for a url on any other host,
nothing is tried over ssh.

When the command fails over ssh as well, the note of a push or of a pull
request head's fetch says both, since you know the remote as an https one:
`push of B to B on origin/main failed over https (what git said), then over
ssh with the daemon's key: what ssh said`.

A push that still fails for an authentication reason ends its hold's note
with one sentence on what to do:

| Git or ssh said | The note ends with |
| --- | --- |
| `could not read Username` or `Password`, `unable to get password from user`, `Authentication failed`, `The requested URL returned error: 403` | *git has no credential that opens this https url: give origin an ssh push url (git remote set-url --push origin git@github.com:OWNER/REPO.git)*, with the remote's own name, and `SSH-URL` where the url has no ssh form (another host, or a shape that is not read) |
| the same with a GitHub App token in force | *GitHub refused the App's token: install the GitHub App on this repository with read and write access to its contents* |
| `Permission denied (publickey)` or `Permission to OWNER/REPO.git denied to ...` over ssh, with `push.credential` set | *the forge refused the key push.credential names: add its public key to the repository as a deploy key with write access, or name a key that may push with hive cred set* |
| the same without `push.credential` | *the forge refused this machine's ssh keys: give the daemon a key of its own with hive cred set* |
| `Host key verification failed` | *ssh does not know the forge's host key: connect to the forge over ssh once by hand, as the user the daemon runs as, and accept it* |

After a retry over ssh the sentence follows what ssh said.

Two more pushes hold an ssh key and follow the same rule, read by the same
code (`hive_gitenv::forge`: the url's ssh form, GitHub's question, and
whether the repository's config sends the url elsewhere, asked with the
push's own environment and given up after 10 seconds), so the three cannot
drift apart:

- the probe of `hive cred set` makes a dry-run push to each project's
  remote with the key alone. On a GitHub https url it is made once more
  over the url's ssh form when GitHub asking for a credential is all git
  says, and that answer decides whether the key is saved; a refusal there
  names both answers (`failed over https (...), then over ssh (...)`).
  The test is
  `hive-cred-setup` `the_probe_reaches_an_https_github_remote_over_ssh_with_the_key`;
- a paired machine's own push with the key the brain leased it
  ([Machines](machines.md)): the hand pushes to the url, and when GitHub
  asks for a credential it pushes once more over the url's ssh form, with
  the key. Its output says `pushed over ssh (git@github.com:OWNER/REPO.git)`;
  a push that fails both ways says what https said, then what ssh said.
  The test is `hive-hand-core`
  `hands_push_reaches_an_https_github_url_over_ssh_with_the_leased_key`.

Neither writes to the repository's config. A hand and the probe read urls
against `https://github.com` (`HIVE_FORGE_WEB` names another, for a test's
git server); the daemon reads them against its GitHub App endpoint.

### One git login for every machine: a GitHub App (ADR-070 step 3)

A push key belongs to one machine. A GitHub App is logged in to once, on the
web, and every git command Hive runs inherits it through a token that lasts
an hour and opens one repository - no key and no personal access token stays
on any machine. Three settings name it, all in Settings → **Git**:

- `git.github_app.app_id` - the number on the App's settings page;
- `git.github_app.installation_id` - the number at the end of its installation
  page (`github.com/settings/installations/N`, or the organization's);
- `git.github_app.private_key_ref` - where the App's private key (the `.pem`
  GitHub downloads) lives: `op://`, `keychain://` or `file://`, as for
  `push.credential`. Only the reference is stored; only the brain reads the
  key (ADR-041 D4 refuses it inside a job).

The owner's steps, once:

1. On GitHub, **Settings → Developer settings → GitHub Apps → New GitHub App**
   (Settings → Git → *Register a GitHub App* opens the page). Give it a name,
   any homepage, no webhook, and the repository permissions **Contents: Read
   and write**, **Pull requests: Read and write** and **Metadata: Read**
   (add **Actions: Read** and **Checks: Read** for the pipeline reads).
2. Note its **App ID**, then **Generate a private key** and keep the
   downloaded `.pem` where a reference can reach it (a 1Password item, a
   Keychain item, or a 0600 file).
3. **Install App** on your account or organization and pick the repositories
   Hive works on; the installation page's url ends in the installation id.
4. Fill in the three settings. Settings → Git then shows the installation's
   account and the repositories it covers (asked of the App API through
   `GET /api/v1/git-app`), and *Add or remove repositories* opens GitHub's
   install page for the App.

For one repository the brain signs a ten-minute App JWT (RS256, with the
`openssl` command; the key reaches it on stdin), exchanges it at
`POST /app/installations/{id}/access_tokens` for a token scoped to that
repository alone, and keeps the token in memory until five minutes before it
expires, so it is minted again after 55 minutes. The token then goes where
the push key went, as a lease that lives as long as one command:

- the daemon's own fetches and pushes of a remote on the App's host (an
  `https`, `ssh` or `git@host:` url) run with a credential helper installed
  for that call under `$HIVE_HOME/tmp/gitcred` and removed afterwards; an
  ssh remote is sent over https for the call (`url.*.insteadOf`), so the
  configured remote never changes;
- `gh` for pull requests and reviews gets it as `GH_TOKEN` and runs as the App
  before any remembered login is tried;
- the pipeline's CI reads (the runs of a push, the default branch's head, a
  failed run's jobs and log, and the rerun of a run whose log is gone) run
  as the App the same way; a read the App cannot make (not installed on the
  repository, no Actions permission) falls back to the remembered `gh` login
  and the account rotation for the rest of that pass;
- a hand gets it on the stdin of its `push` verb and installs the same helper
  for the push (see [Machines](machines.md)).

When the App is not configured, or the remote is on another host, nothing
changes: `push.credential` and then the machine's own logins are used as
above. When it is configured but GitHub refuses the exchange (a revoked key,
an installation that lost the repository), the call falls back to the same
path, a `gitapp.fallback` event names the repository and GitHub's words, and
Settings → Git shows the error. Neither the token nor the key appears in a log
line, an event or an error. `hive executor login --with-token` stays in place
for now; the App is preferred when it is set. Not yet on the App: hands that
dial in from another machine (ADR-070 step 2).

Where this runs: the daemon is a launchd agent on macOS and a `systemd
--user` service on Linux, and the credential behaves the same on both - the
one difference is where the service-account token rests (the login Keychain
on macOS, a 0600 file under `$HIVE_HOME/secrets/` on Linux, or the
`OP_SERVICE_ACCOUNT_TOKEN` environment variable on either) and that
`keychain://` is refused on Linux with a pointer to `op://` or `file://`.
1Password's Linux agent asks the same questions as the macOS one, and a
`systemd --user` service does not even see its socket, so the reasons for a
key of the daemon's own hold there too. Windows is not a host for the daemon
today - the module builds there but runs no work (process groups, signals and
disk statistics are stubs off unix, [windows-port.md](windows-port.md)), so
nothing in this section applies until that is a decision of its own.
