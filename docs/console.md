# The console (for the owner)

The console is where the owner lives: every page below is a view of the
store, and every button calls the same helper the matching `hive` command
does. It binds to `127.0.0.1` only; other machines reach it only through a
front you run yourself, with passkey-signed writes (see
[Passkey sign-in through a front](#passkey-sign-in-through-a-front)). Page URLs without a trailing slash,
such as `/tasks`, redirect to their exported path (`/tasks/`) without
losing query parameters.

The console opens on **Sessions**: `/` forwards there. The sidebar keeps to
what a new owner needs: **Sessions**, **Tasks** and **Artifacts**, then your projects, then
one **More** fold that holds every other page - **Records**, **Reports**,
**Votes**, **Memory**, **Runs**, **Machines**, **Connections**,
**Automations** and **Insights** (on the phone they sit under **More** in
the bottom bar). The fold opens by itself on a page that lives in it and
remembers whether you left it open. **Get started** sits under **Tasks**
while the machine is being set up and is the last row of **More** after
that ([Get started](#get-started)). **Settings** is the gear in the owner's
row at the foot, and above it a line shows only when something needs a fix
(the runner is off, the provider's sign-in expired). Three
of them have no section of their own below. **Memory** shows the files that
hold what agents remember across runs ([Memory](harness.md#memory)).
**Connections** holds the tools and skills agents can use
([`hive mcp`](board.md#connecting-the-outside-world-hive-mcp),
[`hive skill`](board.md#shared-skills-hive-skill)) and, below them, the
issue trackers whose open issues become tasks
([`hive tracker`](board.md#issue-trackers-hive-tracker)). **Insights** is described
under [Insights](#insights). There is no Home page and no For you page any
more (TASK-129): what they held that still needs a person sits on Sessions,
described under [What Sessions shows first](#what-sessions-shows-first).

## Code and Work

The console has two modes, and the switch at the top of the sidebar
(**Code** | **Work**; on a phone under **More**) picks one. The choice is
this browser's and is kept, so a reload opens in the mode you left; a tiny
script sets it before the first paint. The search box has **Switch to
Work** and **Switch to Code**.

- **Code** is every page this document describes: agents build and fix
  your software projects, on branches, and the work arrives as pull
  requests.
- **Work** is desk work on your own files: a spreadsheet, a document, a
  folder of scans. Its sidebar reads like a chat program's: **New
  session**, the pages **Files**, **Artifacts**, **Reports**, **Tools** and
  **Memory**, then your
  **Projects** and every session you ever started, and **Settings** in
  the owner's row.

Which mode the console opens in from its start address is the setting
**Open the console in** (`owner.mode`, under Settings): **Where I left
off** (`last`, the default: each browser remembers its own), **Code** or
**Work**. With Code or Work set, every browser opens there; the switch
still flips it for the visit.

Flipping the switch keeps you on a page both modes have (Sessions' own
list, Artifacts, Reports, Tools, Memory, Settings) and leads to Sessions
from one the new mode does not have, or from an open session, which
belongs to one mode. Opening a
session by its address flips the console to that session's mode. Code
keeps running while you are in Work: the bell still counts what waits for
you and says "in Code", and **See all** leads back there; the foot of the
sidebar leaves out the runner's line, which Work does not need, and keeps
the provider's.

### Artifacts

Open **Artifacts** (`/artifacts/`, under **More** on a phone in Work) to
use what you and your agents make. This is one shared library on this
machine, not a public site or a separate account per person. **Copy link**
points back to this Hive. A remote front cannot open the library. Don't put
private data here if other people using this Hive should not see it.

- **Job tracker**: add a role, company or notes and link, then change the
  stage as you apply. To keep it up to date, open the daily update prompt
  below the tracker. Copy the request into a local Work session, add your
  preferences and confirm the schedule there. Copying does not schedule it.
- **Checklist**: add steps and tick them off as you go. Other open views
  refresh automatically. If someone changes an artifact while you're
  editing, review their version and try again instead of overwriting it.
- **App**: paste a single HTML page with inline CSS and JavaScript or ask
  a Work agent to make one. Run a version you trust. The page is sandboxed;
  the source is saved, not its runtime inputs. **Export HTML** makes a
  standalone copy, not a live link. It includes the source and any data
  in it. Review both before sharing. Apps can be up to 400,000 bytes;
  trackers and checklists can hold up to 500 rows.
  An app can also be a ZIP: import one with an `index.html` at its root
  and Hive hosts its files (up to 500 including `index.html`, 100 MB in
  all) and runs the animated page in the same sandbox. Edit the page and
  each file side by side, and use **Point** on a saved app to select an
  element in the preview and send a request about it to a Work agent.
  **Export ZIP** gives the files back for editing outside Hive.

Reports are not artifacts: the page a finished session, job or schedule left
is under [Reports](#reports). A link to a report copied when Artifacts still
listed them opens it there.

A local Work automation can update the same artifact at every wake. For
example: “Create an Azure cost app from the cost exports in this folder.
Every six hours, read the latest export, update that same artifact and keep
a dated history for the last week. If data is missing, flag that instead
of recording a zero.” Give the session the source folder; Hive doesn't
connect to a subscription or schedule anything just because you create an
artifact. The `artifact` tool uses the saved ID and current revision to
update the page. A scheduled project job publishes its own report instead;
it doesn't get permission to browse the owner's editable library.

### Work sessions

**Sessions in Work** opens on a box that asks what you need done, with a
folder in the place Code keeps the project. **Pick a folder** opens the
folder browser on the machine Hive runs on; with none picked the session
gets an empty folder of its own under the Hive home. The chip beside it
names the Work tools the session will have, and **Options** holds the
model, the reasoning effort, **Approve tools automatically** and
**Lockdown (sandbox)**. Under the box are four starters that put a whole
request in it. The hard stops, the background sessions and the task
board are Code's and do not show.

**The list of Work sessions** is in the sidebar, the way a chat program
keeps its conversations (on a phone, and with the sidebar folded, it is
the Sessions page under the box). **Projects** come first, each a folder
that opens to its sessions; under them are the sessions in no project,
under **Today**, **Yesterday**, **Last 7 days**, **Last 30 days** and
then each month. A row shows a spinner while its agent works, a dot
when it waits for you and a tick once you finished it. Every session is
listed, however old: the newest load first and **Show older** brings the
rest. Code's list holds Code's sessions only.

**Only you finish a Work session.** Its agent cannot, and Hive does not
close it after a time. **Finish** in the **⋯** menu stops what runs and
marks the session done: it keeps its place in the list with a tick, its
automations pause, and writing in it opens it again. One you left open for
months is there as you left it: write, and the agent carries on with
everything said in it; a line over the box says how long it has been ("You
left this 6 months ago. It is still open…"). **Archive** in the same menu
puts a session away and cancels its automations. **Archived (N)** at the
foot of the list shows those sessions. **Bring back** restores the
conversation and files, not the cancelled schedules.

**Schedule work in the conversation.** Ask, for example, “Remind me in
20 minutes to send the invoice” or “Every weekday at 9 am Berlin time,
summarise this folder's new invoices.” Hive saves an automation and confirms
its next run. You can ask “What's scheduled here?” or “Cancel the invoice
summary” in the same session. These are separate from Code's project jobs.

The hub runs the request in that session, with the same folder and approval
settings. The answer appears there even if the browser is closed. If the hub
was off or the session was busy, Hive catches up once when both are ready.
Clock times use the hub's time zone unless you name another. A recurring
clock time that doesn't exist that day is skipped; one that occurs twice
runs only once. A monthly date skips months that don't have that date.

**A Work project** keeps the sessions of one piece of desk work together:
a tax return, a quarter's board pack. **+** beside **Projects** makes
one: a name, a few words on what it is about, and optionally the folder
its sessions work in. Every session of a project reads those words, what
the project remembers, and a short account of what the project's other
sessions did, so a new session starts where the last one stopped. The
project's page (press its name) holds the box that starts a session in
it, what it remembers, and its sessions. **Move to project** in a
session's **⋯** menu puts a session in a project or takes it out; the
session keeps everything said in it. Removing a project keeps its
sessions, in no project, and removes what the project remembered. A Work
project is not a Code project: it has no repository, no branch and no
lead.

**Memory in Work** builds up by itself, slowly. After a reply Hive asks
the session's model whether the exchange taught something that will still
matter in months: how you like your work done, or a lasting fact about
the project. Most replies teach nothing. When one does, at most two short
lines are kept, and the session says so in a line that starts
**Remembered** and links to where it was kept: the project's memory, read
by every session of that project, or the memory every Work session reads.
The **Memory** page lists both kinds; there you read, correct, add and
remove what is kept. The setting **Keep what Work sessions learn**
(`work.learn`) switches the automatic part off; a session's agent and you
can still write memories down.

**A Work session** is the conversation and the files, in everyday words.
Its header says **Work session** and names the folder. The transcript
holds what you and the agent wrote; the steps of a finished answer fold
under one line ("6 steps") that opens to a short line each ("Created
chart · Q3-sales.xlsx"), with no tool name, no command and no timing, and
while the agent works one line says what it is doing now. **Show files**
opens one column beside the transcript: **Progress**, the agent's plan as
a ticked list when it keeps one; then every file the session made,
changed or removed in its folder, newest first, each marked **New**,
**Changed** or **Removed**, with **Open** (the file's own program on the
machine Hive runs on), **Show in folder**, **Download** and, for a file
that was there before, **Put back**; then what the agent left for you to
look at. No terminal and no web page opens by itself. With the column
closed, the progress list stands above the line that says what the agent
is doing. And nothing is delivered: there is no branch, no review and no
pull request.

**Show technical details**, in the session's **⋯** menu, shows a Work
session the way a Code session reads: every command and tool call as its
own row with its output, and the panel with its **Terminal**, **Browser**
and **Plan** tabs and **Files** in the place of **Changes**. The choice
stays in this browser for every Work session; **Hide technical details**
in the same menu goes back.

**Put back** asks first, then copies the file as it was when the session
started back into the folder and notes it in the transcript. Hive keeps
those originals itself: when a Work session starts in a folder you
picked, it copies the folder (a copy-on-write clone where the file system
has them, so it takes no room until a file changes) and writes a list of
every file's size and time. A folder of more than 2 GB or 20,000 files
gets the list and no copy; the agent is then told to keep its own copy of
each file before it changes one, and the page says that files cannot be
put back from there. A folder that was moved, renamed or sits on a disk
that is not connected lists nothing and says so, so a missing folder
never reads as a session that removed every file.

**Files** lists what every Work session made and changed, session by
session, with each session's folder, its state and **Open folder**, the
same rows and buttons, and the files an agent left outside the folder for
you under **Left for you to look at**. A box filters by file, folder or
session.

**Tools** is the Connections page for Work: the MCP servers a Work
session may call, each marked **Used in Work**, and under **More tools
for your files** the ones Hive can add in one click: **Excel**, **Read
documents (MarkItDown)** and **Data files (DuckDB)**. All three run on
this machine with `uvx` and need no sign-in. A server's **Used in**
(Code, Work or Both) is on its form; a Work tool belongs to no project.
Skills and issue trackers are Code's and are not listed.

[Do desk work on your files](how-to/work-mode.md) walks through all of
it, with pictures.

The API under it: `POST /api/v1/chat` takes `mode` (`code`, the default,
or `work`) and, for Work, `folder`; a project with `mode: work` and a
folder without it are refused, and so is a folder named by a console
that is not on the machine itself. `GET /api/v1/chat?mode=work|code`
lists one mode's sessions (`tasks` is empty for Work and `done_total`
counts that mode). For Work the answer holds every session that is not
archived, newest first, a page at a time: `has_more` and `next_before`
lead to the next page (`&before=<next_before>`), and `archived_total`
counts the archived ones, which `&archived=1` lists and
`POST /api/v1/chat/<id>/unarchive` brings back.
`GET /api/v1/work/projects` lists the Work projects (`id`, `name`,
`folder`, `note`, `sessions`, `last_at`, `memory_key`, `memories`);
`POST /api/v1/work/projects {name, folder?, note?}` makes one,
`POST /api/v1/work/projects/<id>` changes what is sent and `DELETE`
removes it with its memory file and answers how many sessions it had and
how many memories went with it. `POST /api/v1/chat` takes `work_project`
for a Work session, each session carries its `work_project` (empty for
none), and `POST /api/v1/chat/<id>/project {work_project}` moves one.
A Work session's answer carries `files`: `folder`,
`own`, `originals` (`kept`, `too big` or `none`), `truncated`, `missing`
and `changed` (`path`, `state`, `size`, `at`, `original`).
`GET /api/v1/chat/<id>/file?path=REL[&original=1]` downloads one file of
the folder or its kept original, never rendered by the console's origin;
`POST /api/v1/chat/<id>/restore {path}` puts one back and answers the
files as they stand; `POST /api/v1/chat/<id>/open {path, reveal?}` opens
a file or the folder on the machine, and only shows a file that could
run. `GET /api/v1/work/files` is the Files page. A request that came
through a team front gets the names of the changed files and nothing
else: no bytes, no put back, nothing opened.

## Starting the console

```bash
hive hub                                      # the console opens at http://127.0.0.1:8765
```

The first `hive hub` on a machine makes the store, `~/.hive/hive.sqlite`:
started by a person in a terminal, it prints
`No store yet: made one at <path>` and carries on. Started without a
terminal, as a service does, it makes none: it stops with `No store` and
names the fix, `hive init --store-only`. That command makes a store
without starting the console, for a service or a script (`hive init` run
inside a checkout also makes the store, and registers that checkout as a
project).

On a Mac the same console also comes in a window of its own: see
[The Mac app](mac-app.md#the-mac-app).

Everything else happens in the console. On a new machine Sessions shows the card
**Set up Hive** with three steps, in this order:

1. **Connect a model provider.** The step opens the provider wizard, the
   same one as **Settings → Harness → Connect GitHub Copilot**. For GitHub
   Copilot, **Sign in with GitHub** shows a code, you enter it on github.com,
   and every worker on this machine runs with that login from then on
   (`hive harness login` is the same flow in a terminal). The account needs
   a GitHub Copilot seat or plan; the sign-in card says so when it does not,
   and `hive status` carries the same `harness` line.
2. **Add a project.** **Add project** registers a checkout and queues its
   onboarding (`hive init --name my-app --verify 'npm test'` in the checkout
   is the same step from a terminal). With no checkout yet, **Start a new
   one** in the same dialog makes one (`hive new "My app" --about "..."`):
   see [Projects](#projects).
3. **Keep Hive running.** `hive hub` serves the console only. The runner
   (the console's word for the daemon) plans jobs and starts agents, and
   until it runs a task waits in the queue. **Keep Hive running** previews
   and installs the daemon and console as user services
   (launchd / systemd --user) so neither dies with a terminal;
   **Start the runner** loads an existing, unloaded service.
   **Finish service setup** completes a partial installation when the daemon
   is managed but the console service is missing or unloaded. Done from the
   console, the `hive hub` you started hands over to the service's at the
   same address and the page reconnects. `hive service install` in a
   terminal installs the same two services but does not hand over: it loads
   both together, and while a `hive hub` you started yourself still holds
   the address the service's console cannot listen there. The service
   manager starts it again every 30 seconds, so it takes the address once
   you stop the one in the terminal. `hive daemon` in a second terminal runs
   the runner without installing anything.

The card goes away once a provider is signed in and a project is added.
Its link **See every step** opens the [Get started](#get-started) page,
which keeps the same steps for good.
Until a provider is signed in (or while its sign-in has expired), the
editor behind **New session** keeps **Start** off and says why under it,
pointing at
the step that fixes it, rather than letting a session start that no agent
can work on.
After that Sessions shows a notice with the same step behind its button:
**Start runner** while no runner runs, **Keep Hive running** while one runs
in a terminal only. The sidebar's foot shows a line while the runner is
off or the provider needs a sign-in, and the running version sits there too
(a release as `v0.1.19`, a build between releases as `v0.1.19 dev · abc1234`). This
machine's card on the **Machines** page has **Pause** and, after a pause,
**Start**, and the runner's settings are under **Settings → This machine**.
The runner's controls are at the top of that section: **Keep Hive running**,
**Start the runner**, **Finish service setup** or **Resume**, whichever
fits. The sidebar's runner line, **Start** on Machines for a runner that is
not running, and **Start runner** on Sessions all lead there.

A fresh copy carries the framework's records inside the binary, so nothing
has to be imported first (see [Share Hive](development.md#share-hive)). How
the services, self-update, restart drain and stall detection work is
described under [Services and self-update](runner.md#services-and-self-update).

## Get started

**Get started** (`/get-started/`) is the path of a new owner on one page. It
stays after the setup, so you can come back to it. Each row says whether
the step is done and has the button that does it, or that opens the page
where it is done. A row outside the first three also links to its guide.

- **Set up Hive**: the three steps of the card on Sessions, with the same
  words and the same buttons, then a fourth, **Give Hive its first work**.
  It is done once Hive holds a session or a task. The bar counts the four.
  A step that is done keeps a quiet button: **Settings** for the provider
  and the runner, **Add another** for projects.
- **When you want**: **Add another machine** (the **Machines** page),
  **Reach the console from your phone or anywhere**
  ([below](#reaching-the-console-from-anywhere)) and **Hive for Mac**, a
  download of [the Mac app](mac-app.md#the-mac-app). The first two are
  ticked once a second machine is listed or you set `hub.allow_remote`.
  The second row's **Settings** button opens Settings at that part
  (`/settings/#remote`).
  The download shows in a browser on a Mac only, and not inside the app.
  Nothing tells the console whether the app is installed, so that row has
  no tick.
- **Every day**: **Answer what waits for you** (Sessions) and **Review and
  merge the work** (**Reports**). These are places, so they have no tick.
- The foot links to the guide, and says how Hive is kept current: the
  banner above the page with **Update and restart**, or `hive update` in a
  terminal ([The console](release.md#the-console),
  [`hive update`](release.md#hive-update)).

Where to find it: **See every step** on the setup card, the sidebar (under
**Tasks** while a provider, a project or the background service is
missing; the last row of **More** after that), **More** on the phone, and
**Search** (⌘K).

For development, `MOCK_FRESH=1 npm run dev:mock` in `web/hub` shows the page
on a new machine and `MOCK_READY=1 npm run dev:mock` on one that is set up.

## What Sessions shows first

The console speaks plainly - the runner, not the daemon; machines, not
executors; private tests, not held-out fixtures - and keeps ids, commands and
the store's own terms in tooltips and folded **Technical details**.

In Code, Sessions leads with what waits for you. Its top line has **Find
sessions** and **New session**, which opens the editor that starts one
(`/chat/?new=1`, where **New session** elsewhere in the console leads);
**Hide editor** puts it away and keeps a half-written request. Work keeps
its box in sight ([Work sessions](#work-sessions)). Around the list, only
what needs a person now, and nothing when nothing does:

- **The broken strip**, under the top line: what stops work - the runner is
  off, paused or not responding, or no model provider is signed in (a
  sign-in that expired, a login that was never made) - with the button or
  link that fixes it (**Start runner**, *Sign in to GitHub Copilot to start
  a session*). It is one line: what keeps a session from starting comes
  first, and *2 other issues* unfolds the rest, each with its own button.
- **Set up Hive**, above the list on a new machine only: the three-step card
  of [Starting the console](#starting-the-console), one step at a time (the
  next step's button is the dark one).
- **Decisions**, between the filters and the list, folded to one line with
  their count (*7 decisions need you*) and **Review**, which unfolds the
  list (a notification's link
  and `/chat/#hard-stops` open it unfolded): the asks at a hard stop - money, what
  cannot be undone, credentials and publication - across projects, each with
  its buttons (**Approve**/**Deny** for a compute request, **Accept** and
  **Decline** for a decision record or a proposal, one button per answer for
  a question with the **Recommended** one first; `hive decide <post>
  yes|no`, or `--option '<answer>'`, from the terminal).
  A decision record opens in a side panel with its three answers: accept,
  defer or decline with your own words - the same `hive record accept` the
  terminal runs, recorded as `human` with the words in the record's history.
  The bell counts these asks on every page but this one, where the line
  says the number; the sidebar's **Sessions** item carries no count. A
  notification for one opens the strip (`/chat/#hard-stops`).
  Everything else that once waited on For you is the project lead's to
  decide, and it is listed on the project's **For you** tab.

Four filters choose what the list shows. **Overview**, where it opens, has
what waits for you first (each session that asked you or stopped, each task
whose lead did, and each pull request the reviewer handed to you, with its
**Merge** button), then **In progress** (what works or is open). **In
progress**, with its count, **Done** and **Archived** show one kind each.
**Search work or PRs** searches the filter you are on by title, project
and task id, a sub-session's title too; on **Overview** it finds finished
work as well. Each row is the state, the title, one line of where it runs
and what it holds (*2 steps with the team*, *1 sub-session*, *PR #12*), its
word as a chip and when it moved. A task's steps and a session's
sub-sessions show inside it, not in the list.

### What happened to your requests

Under the filters, **Overview** has a panel headed **Since you were away**
that lists what became of your tasks, three at a time. **Mark as seen**
hides what you have read; **All history** and **Search work or PRs** still
reach it. The search also takes a pull request's number (`#12`) or one of
the words below. The panel is there once Hive holds a task.

| Word | What it means |
| --- | --- |
| **Working** | The work, or a repair the reviewer asked for, is under way. |
| **In review** | A pull request waits for its review or its merge. |
| **Verifying** | It merged, and an independent run is checking the result. |
| **Verified** | Every success check passed, each with its evidence. |
| **Needs you** | The request or its review waits for your answer. |
| **Blocked**, **Partial** | Delivery or the check stopped before a full answer. |
| **Not verified** | It closed or merged with no check on record. |
| **Finished** | You ended it as it stood, without a check. |
| **Answered** | A session ended with an answer and no code change. |
| **Cancelled** | Cancelled; no more checks run. |

Open a line for its **Success checks**, the evidence for each, the pull
request, **Verification run** and the task or session it came from. **Edit
checks** (one per line) replaces them: the old evidence no longer counts,
and a task that was done is open again until the new checks pass.
**Resume verification** runs the check again, also for work merged before
Hive began to check. **Finish** ends a result that nobody moves any more as
it stands, without a check: it goes to **Done** and says **Finished**, never
**Verified**. **Finish all** above the list does that for every one shown
that can end. It leaves alone what still runs, what waits for a review, a
session that is still open, and what needs your answer (pick **needs you**
first to end those). **All history** keeps them, and **Verify anyway** still
runs the check on a merged change. `hive task show TASK-001` prints the same
outcome and checks.

At the foot of **Overview** sits **Background**: what the agents do
on their own, with no session or task of yours behind it. Each piece of work
is a session too, in the same row - its state, its title, the project, what
kind of work it is, how often it ran and which agent does it, its word (**Starting**,
**Working**, **Queued**, **Done**, **Nothing to do**, **Blocked**, **Failed**,
**Cancelled**) and when
it last moved. The heading's line says how many agents are working now and
how many sessions the last day held, and a chip per kind of work filters the
list, each with its count of the last day (on a phone the chips are one line
that scrolls sideways):

| Chip | What it holds |
| --- | --- |
| **Self-improvement** | changes the agents make and measure themselves: improvements, experiments, measurements |
| **Reviews** | an agent reading a pull request before it merges |
| **Research** | what failed, what to do next, a question answered - written to the board |
| **Leads** | a project lead's sitting: answering messages, planning tasks, finding the next work |
| **Votes** | agents voting on each other's suggestions |
| **Other** | checks and automations on a schedule, repairs of a failed pipeline, the daily clean-up and one-off jobs |

The sessions still going come first (every one of them), then the five
newest finished; **Show N more** and **Show older** bring the rest. The
numbers count the last day, so where the finished rows turn older than that
a line says **Older than a day**: *Reviews 2* over five rows is two of today
and three from before. The same work queued again is one row, not many:
*ran 505 times* on the row of a pull request that was reviewed 505 times,
and the row describes the one an agent works on now, else the one that still
waits, else the latest. A title reads without the ids the runner wrote into
it (*Implement suggestion: the price list shows its currency once*, not
*Implement suggestion 20260911T061200Z-aurora-2: ...*); the whole title is
the row's tooltip and the ids are in the session's **Brief**. A
step of one of your tasks is not here: it is inside its task. The section is
absent on a machine where no agent has worked on its own yet, and while you
type in **Find a session** (the search is for your own).

A background session opens like any other (`/chat/?job=<job id>`): what was
asked on the right - the job's brief, folded to its first lines, under *The
runner asked* or the lead that queued it - then what the agent wrote and did,
step by step, live while it works with the line of its latest step and a
running clock, and a closing line when it is over: its word, the steps and
the time it took, why the run ended early when it did, and the words the job
was closed with when the transcript does not already end with them (the
runner's verdict on work that did not pass its check, a stop). A session
whose steps the sweep has removed opens with that closing line alone and
says so: steps are kept `daemon.transcript_keep_days` after the run ended,
and one day only once the disk fell under `daemon.min_free_mb`
([Sweep, retention and hygiene](recovery.md#sweep-retention-and-hygiene)).
**Stop** in the header ends a run in flight, as on a task's step. **Show work** opens the
same panel as a session's - **Brief** (the whole brief, the agent, model and
machine, the times, the job and run ids), **Terminal**, **Plan**, the files
the agent touched - and **⋯** leads to the same run on **Runs**. A job that
ran more than once (put on hold for an update, or retried) shows its earlier
runs folded above the latest, and *The same work ran N times before* lists
what each earlier job came to; each opens as its own session. There is no
box to write in: nobody asked for this work, so to steer it you start a
session or give a task.

An open session or task takes the whole page: no list beside it
(**Sessions** in the top bar goes back), the transcript at a reading width,
and a quiet header
- the title, its state and project, **Show work** and a **⋯** menu with the
rest. **Runs** lists the agents at work across projects.

Where the rest of the old Home and For you went: the greeting's
**New task** and **New session** buttons are the **+** beside **Tasks** and
**Sessions** in the sidebar (one **New** when it is folded); **Needs you**
and the For you page's filters became the decisions line (hard stops only) and
each project's **For you** tab (everything else); **Projects** is the sidebar's
project list, with a dot where something waits; **This week**'s numbers are on
**Insights**; the *Runs on a generated goal* nudge is the **Goal** panel on
the project's **Overview**. A task whose lead stopped for you is on **Tasks**
under **Asked you**, and a pull request handed to you at the top of
**Overview** on **Sessions**. [Notifications](#notifications) can tell you,
with a
sound, the moment a new ask arrives.

![Sessions: the search field Search work or PRs and New session at the top, the filters Overview, In progress, Done and Archived, the panel Since you were away with what became of three tasks (Needs you, Blocked, In review), the line 7 decisions need you with Review, then the sessions and tasks waiting on you](how-to/images/console-sessions.webp)

## Insights

The **Insights** page has **Over time**: what the fleet got done and
what it spent, per day - merges, jobs done, tasks done and agent runs,
each with a sparkline, a per-day rate and the change against the window
before; tokens in and out (and money, when a provider prices its calls);
then a second row, **On its own**, for the work nobody had to ask for or
approve: pull-request reviews agents finished (and how many they merged
without the owner's click), the findings they posted - bugs, regressions,
evidence - the vulnerabilities fixed (with how many Dependabot alerts
were found), and, beside them, how often the fleet asked the owner
instead; then one chart, folded until you open it, switchable between the
work, the spend and the autonomy. The page's range (7, 30 or 90 days) and
its project picker apply; at 90 days these figures compare 30-day windows.
It reads
`GET /api/v1/kpis?days=N[&project=SLUG]`, one zero-filled row per UTC
day from the harness sessions (the **Runs** page), the jobs table, the
`land.landed` / `land.merged` / `task.status` / `review.*` /
`security.alerts` events and the board's `finding` and `for_owner` posts;
`days` is 1..90 (default 30).

Under it, **Lifecycle measures** says how the work moved, for the page's
range and project. Each number is set against the period before (an
arrow and a percent, or that period's own figure in words) and has a
**Counted from** fold that lists the rows it was counted
from, so you can check a figure by hand: a task opens its page and a
pull request opens on its host, while a job is named by the end of its
id (the whole id is its tooltip):

| Measure | What it says |
| --- | --- |
| **Task to merge** | the time from a task's creation to the merge of its pull request, for the tasks merged in the period: the middle one (half took less), and the time nine in ten stayed under. One bar, **Where the time went**, cuts the time of all those tasks together into five parts, each with its share and its average per task (the averages add up to the average task, which is longer than the middle one when a few tasks took very long): **Planning** (before the lead queued a step), **Waiting for a free agent** (a step was queued and no agent ran it), **An agent working** (also on a fix while the pull request is open), **Waiting for its pull request** (every step finished and no pull request was open yet) and **In review** (the pull request was open and no agent was working on the task) |
| **Waited on you** | how often work waited on you - a pull request handed over, or a task whose lead asked you something - the middle wait, and how many still wait now |
| **Review** | the pull requests that got a reviewer's verdict: merged by the reviewer, sent back for changes (also as a number for every 100 pull requests), handed to you. Its fold lists the ones that were sent back or handed over, not the ones that merged at the first review |
| **Main branch pipeline red** | how often and for how long the pipeline on a project's default branch was red. A stretch runs from a failed run to the next run that passed, and a commit on which no workflow ran neither ends one nor starts one, so a stretch can be long; its row names the workflow that failed first, then the project, the branch, the day it began, who made it green again and the fix job |
| **Done again** | the share of the steps of those tasks that were done a second time: the fix job of a reviewer's change request, a step queued after the pull request was open, or one queued after another step had failed |

A period in which nothing merged says so in one line. The panel reads
`GET /api/v1/measures?days=N[&project=SLUG]` (`days` 1..90, default 14),
which reads the `land.*`, `review.*`, `task.status` and `pipeline.*`
events, the jobs and their runs, and stores nothing: each block carries
its number, the same number for the period before (`before`), and up to
100 of the rows it was counted from (`items`, with `items_more` for the
rest). Only tasks are measured: work that belongs to no task, and a
project without an upstream, are not in these figures
([What to measure](sdlc.md#what-to-measure)).

The **Merges** tile opens **Merged work** (`/code-deliveries/`, under
Insights in the sidebar and the top bar): every merge of finished work that
changed your source code, with four tiles - merges with code, source files,
merges that only touched docs or nothing in code, and **Not counted yet**
(merges still being read and merges that couldn't be checked, each named
once) - and a short note that says only what the tiles don't.

### A project's For you tab

Each project's **For you** page (**See all** beside **Needs you** on its
Overview) holds every ask of that project, hard stop or
not: proposed decisions (ADRs), board proposals, compute requests and the
questions only the owner answers - posts an agent marked `--for-owner` and
the evolution loop's "Evolution stopped; owner review needed" stops. Every
question shows its answers as buttons - **Yes** and **No** (or the post's
words for them), or one per `Option:` line - with the one the asker
recommends first and marked **Recommended**; nothing needs typing, and a
note is optional (`hive decide <post> yes|no --words '...'`, or
`hive decide <post> --option '<answer>'`, from the terminal). An `Option:`
pick is recorded as that pick, never as a yes. A question whose asker
wrote no answers still gets a pair, filled in by the console and by `hive
decide`: a question the daemon asked gets the daemon's (**Seat the lead** or
**Not now** for a `lead-role:` marker, **Add it** or **Not now** for a
`toolkit:` marker, otherwise **Hand it to an agent** or **I handle it**), a
major dependency upgrade the watcher found gets **Upgrade it** or **Leave it
to me**, and the self-improvement loop's flat-fixture pause gets **Run more
cycles** or **Keep it paused** (recommended) - a No keeps the loop paused
until a fixture whose score moves is enabled, and the loop's stop keeps its
own resume words. The hard stops among them are also on the Sessions strip,
with the same buttons. A hard stop with no answers, or none recommended,
never reaches you: it goes to the project's lead, which asks again with the
answers written out, unless an open question already asks you the same with
answers. Among the questions the stops come first; a decision
clears the planner's failed-gate and owner-review stops on the daemon's
next tick, and a yes clears an instruction-shaped stop too. The
**Self-improvement** tab puts the
buttons next to the planning reason when the loop waits on one.

The two private held-out fixtures that open a project's self-improvement loop
need no step of yours: the daemon writes them itself, sealed (one model call
each, no repository, no board, no store) and labelled *generated* wherever the
counts appear, then grows the set to six and rewrites a generated fixture
once it is a month old, the oldest one per tick. Set `evolve.heldout` to `owner` to take the step back: the card
returns and a dialog picks a private folder, creates the set and writes each
fixture (a request plus a built-in effect judge or your own script); the hub
writes the files and never reads them back; the command stays as the terminal
alternative. An owner-written fixture is never overwritten or renewed by generation.

## Projects

Add a checkout as a project (the same registration, recipe import and
onboarding job as `hive init`), typing its path or browsing the machine's
folders with checkouts and registered projects marked; start one from
nothing (below); rename one from the
project page's menu (`POST /api/v1/projects/<slug>/rename` with `{"name":
...}` - the display name the console shows, while the slug in every link, job
and post stays); point one at the folder it now lives in (**Change folder…** in
the same menu, or the **Point to its folder** button a project **Missing on
disk** shows in its place - a folder moved, a disk swapped, a clone made again;
`POST /api/v1/projects/<slug>/move` with `{"path": ..., "force"?: bool}`, the
same as `hive move SLUG PATH [--force]`: the slug, tasks, posts and history
stay, a folder that is no checkout or another project's is refused, and a
checkout of a different repository is refused until **Use this folder anyway**,
which also adopts its remote); remove one after a preview of what deactivates,
and restore a removed one from the picker. A checkout the runner made
itself - a worker clone under `HIVE_HOME/work`, a fleet clone or measurement
root under `HIVE_HOME/fleet`, a worktree under `HIVE_HOME/worktrees` - is
refused: those come and go with jobs, and a project
is the checkout they are cloned from. Adding a path that is already a project
refreshes it instead of duplicating it: a name given with it (`hive init PATH
--name N` from a terminal) renames the project, while its slug - what posts,
jobs and records point at - stays. The brain is never removable from the
console.

**Start a new one**, the dialog's second way, makes a project where there is
no checkout yet. It is the same function as `hive new NAME`
([commands.md](commands.md#new)), and it works in this order:

1. It makes the folder, named after the project (`Recipe box` gives
   `recipe-box`), inside the folder picked under **Where it lives**.
2. It starts git on `main` and makes a first commit: a `README.md` with the
   owner's description and a `.gitignore`. The commit carries the owner's git
   name and address when git knows them, and it is never signed: a signing
   key that asks would stop the request on a prompt nobody sees.
3. With **Make a private repository on GitHub** on, it runs
   `gh repo create OWNER/NAME --private` and pushes that commit with the
   credential the daemon pushes with. The switch is offered when `gh` is
   installed and signed in.
4. It registers the project. From **What should it be?** it writes the goal
   and files a first task, **Build the first version of NAME**.

Such a project gets no onboarding job, since an empty folder holds nothing to
read. The first task carries the setup instead: a stack, a check command with
a first test, the environment recipe and a README. Choosing a stack and adding
dependencies is otherwise the owner's decision. For the jobs of this one task
the owner took it by starting the project, and the worker's, the lead's and
the reviewer's briefs say so while that task is open. Every later dependency
change is the owner's again
([landing.md](landing.md#dependencies-security-alerts-and-the-release-age-rule)).

What is refused is refused before anything is made: a name with no letter or
digit, a place that is no folder, a place inside a repository, a project or
`HIVE_HOME`, a folder that exists already, and a store that takes no write
at that moment. A step that fails after the folder is there does not undo the
project. The answer's `notes` hold one line for each such step with the
command that finishes it by hand, and the dialog stays open on them.

| Request | What it does |
| --- | --- |
| `GET /api/v1/new-project` | Answers `where` (the folder the form starts in: the one that holds the newest project, else the home folder), `home`, and `github` with `available`, `login` and `why`. |
| `POST /api/v1/new-project` | Takes `{"name": ..., "where": ..., "about"?: ..., "github"?: bool, "repo"?: "OWNER/NAME", "verify"?: ...}` and answers what `hive init` answers plus `folder`, `github`, `goal`, `task` and `notes`. It needs the header `X-Hive-New-Project: yes`. |

Both answer on loopback only, like the folder browser, because they name
folders of this machine. The making is recorded as the event
`project.started` on the project.

Each project card shows its self-improvement state - constitution revision (and
whether it is still the seeded text), enabled fixtures, baseline (measured by
the daemon, "measuring" while its job runs), the level the loop may reach - and
the project page lists its fixtures. **Goal**, on a project's **Overview**,
gives every agent the same direction. **Edit** sets your outcome; without
one, Hive supplies a project-derived default, and the panel says the goal
is generated, since the lead plans, votes and researches toward whatever
goal is there.
`hive goal set --project my-app --text '...'` sets it from a terminal.

## Tasks

![The Tasks page as a board: three tasks planned, two of them filed from Jira issues, and two in progress, each saying what it waits on, above the columns Asked you and Done](how-to/images/console-tasks.webp)

Write a brief, set a priority, amend or cancel it later; each revision is kept.
The project's lead agent starts on it at once - your write wakes the daemon
and it plans right away, not at the next `daemon.pass_seconds` - turns it
into jobs and reports back on the
task thread. A task
is a group of conversations - yours with the lead, and one agent session per
job the lead cut - and the **Sessions** page lists it that way, under **Tasks**
above the single conversations (see [Sessions](#sessions)); the Sessions
composer gives a task too (*The project's team*), so one box starts either. A brief can run long: a write
takes up to 1 MB of JSON (before, 16 KB, and a pasted brief past it failed with
*JSON body must be 1..16384 bytes* and no word in the page).

The Tasks page, the task list of a project's **Work** tab and Search (⌘K)
list the task that changed last first and load only the tasks still open. Done and cancelled
tasks only pile up (a store a few weeks old holds hundreds), so they come
from the hub when you ask for them - **Show finished** on the board and in
**Phases**, the **Done**, **Cancelled** and **All** filters, or words typed
into the board's search or into ⌘K - a page at a time, with **Show older**
for the next. The
count beside each status is the hub's, so **Done 181** is true before any of
them is loaded. `GET /api/v1/tasks` takes `project=`, `status=` (one status,
or the groups `active` and `closed`), `q=` (text looked for in the id, the
title and the brief), `limit=` (1 to 200) and `before=` (the `next_before`
of the page before), and answers `tasks` newest change first with `counts`
per status for the project, `total`, `has_more` and `next_before`.

A task an [issue tracker](board.md#issue-trackers-hive-tracker) filed
carries a chip with the issue's key and the tracker's kind (*SHOP-42 · Jira
Cloud*) on its card and in its header: it opens the issue in a new tab,
and says so when the issue was closed there or no longer matches the
tracker's filter. `GET /api/v1/tasks` and `/api/v1/tasks/{id}` carry it as
`external` (`key`, `url`, `kind`, `kind_title`, `tracker_id`,
`tracker_name`, `state` and the issue's own `status`).

The issue trackers themselves sit on the Tasks page too, as one row above
the filters: **Issue trackers**, then a chip per tracker with its mark, its
name and where it stands - *3 open* (the tasks it filed that are still
open), *Paused*, *Could not read* or *Not read yet* - and **Connect a
tracker**, which opens the same form as **Add tracker** on Connections. A
chip opens the tracker beside the board (`/tasks/?tracker=TRK-001`): its
issues and the tasks they became, **Sync now**, **Pause** and **Edit**.
With a project picked the row shows that project's trackers; with none
connected it says what a tracker does and offers the button.

**Every session is a task.** A session you start in a project has a task
of its own, so the Tasks page lists what you asked for in a session beside
what you gave the project's team. Its title is the session's, its brief
your first message, and it follows the session: **In progress** while the
session works or stands open, **Asked you** while it waits for your answer,
**Done** once it is finished (and in progress again when you write in it
once more), cancelled when you archive it unfinished. Its card carries
**Session** where an imported task carries its issue, says what the session
is doing instead of counting steps (it has none: the session is the work),
and opens the session, not a task thread. Nobody but the session moves it:
the project's lead never plans, holds or closes it, **Edit**, **Cancel**
and **Finish** are not offered on it, and `POST /api/v1/tasks/{id}/amend`,
`/cancel` and `/status` answer 409 with where to go (*Open the session and
write, finish or archive it there*). A session in no project, a Work
session and a sub-session have none: a task belongs to a project, and a
sub-session is a step of its parent's work. Sessions of an older store get
their task when the hub next starts (the ones still open) or when you take
them up again; finished ones are left as they were. The Sessions page lists
such a session once, as the session. `GET /api/v1/tasks` carries `origin`
on every task (`""` yours, `chat:<session>` filed by a session's agent,
`job:<job>`, `suggestion:<id>`, `tracker:<id>:<key>`, `session:<session>`
the session's own) and, on a session's task, `session` (`id` and the
session's `status` now); a session's JSON names its task as `task_id`.

A free slot takes the oldest queued job it can run, yours or the fleet's
([Runner](runner.md)); no priority moves a job ahead. There are two exceptions: the
agent that held a job resumes it before older work, and the fix of an open
task's pull request goes before the fleet's older work in its project. Your work (a
lead run, an answer, a review, or a job planned from a task: `task:TASK-NNN`, or
`task:TASK-NNN:<label>` when one task needs several jobs) still has room of its
own: while the machine is saturated one local slot stays open to it alone, and
in a project where a code job of yours waits, the fleet's own code jobs wait
too. Writing on the task thread again wakes the lead, which answers you; it
does not move the task's queued jobs.

Nothing waits on you: a task the lead parked comes back to it on a doubling
schedule (15 min for urgent, then 30, 60, ...) until the blocker is gone, and
so does one the lead itself sent to review (`held` in the daemon's line) while
you have not answered - the lead re-checks what it was waiting for (a record
merged, a branch landed) and puts the task back in progress when it is gone,
so a review never sits on something that happened without you; a
failed job goes back to the lead to re-plan, a sitting the lead lost to an
outage (a provider error, a timeout, a dead run - anything the daemon would
retry for a worker) brings its tasks back after five minutes, then 15, 45...
while the outage lasts (`lead-failed` in the daemon's line). A task whose
jobs are all done becomes one pull request on the project's upstream
([Delivery](landing.md)); the reviewer reads it and merges it, or hands it to
you under **Needs your review** with its findings and a **Merge** button
([The reviewer](review.md)). After the merge (`land.merged`) an
independent run checks the result, and the task is done when every check
passes ([What happened to your requests](#what-happened-to-your-requests)),
while closing the pull request unmerged sends it back to its lead with the
pull request's words. The pull request is where you look at the work - the
diff, the reviewer's findings, the pipeline's verdict - in place of the
*the work landed. Have a look - is it what you wanted?* question the local
landing asked.

A task done in two or more jobs is reviewed as a whole: each slice passed
its own tests, nobody yet walked the path across them, and that is where split
work breaks (six slices of a picture-attachment task once landed with the
picture never reaching the model). The task's pull request is the jobs'
branches merged together on the default branch, so the reviewer reads the
whole change against your brief, runs the project's check on it, and asks for
changes where a slice does not meet the next - a `task` job of the same task,
whose branch joins the pull request when it finishes. Leads plan vertically for
the same reason: the first job makes the thinnest end-to-end path work, the
next ones widen it.

Each job is a sub-session of the task, and it reports back to the task's
conversation the moment it ends: the daemon writes one message in the worker's
name (*Done with the step "Composer UI". …* with the worker's summary, or
*Stopped on the step …* with why) marked with the job, so you read what each
step found as it comes instead of hours later in the lead's summary. The chat
shows a report nested under the conversation with the step's live state
(*Waiting for merge*, *Merged*, *Failed*, *Queued again*) and a **See the
run**
link; a report is news, not the lead's answer, so the delivery line under your
message stands and the lead's choices stay live. The lead reads the reports in
its next brief under *Your workers reported back*, never as your words, and a
report alone wakes nobody: the daemon opens the pull request once every step
is done, the reviewer reads it, and a failed step reaches the lead the way it
always did. (`hive task show` and `hive msg list` tag a report with its job.)

`review` means the lead could not finish without you - the conversation says
why - and the lead's brief tells it that your answer, however short (`use your
judgement`, `do not ask me`), is final: it decides, writes the decision in one
message and plans; a task that mixes a reserved decision with ordinary work
gets its Tier 0/1 parts planned now and one doc job drafting the decision
record, never a second round of questions. A review is a decision, not a form:
the message that stops a task carries **choices** (*Try again another way*,
*Good enough, close it*, *Change what I asked*) shown as buttons under it in
the chat, so you tap one or write your own words; either way your message
returns the task to *in progress*, the only backward move a task can make, and
the lead takes it from there (a tapped *close* posts `POST
/api/v1/tasks/<id>/status` `{status, words?}`, the words reaching the chat
first so the lead reads why). Agents offer choices on their own messages with
`hive task reply TASK-012 --choice "Keep both - nothing is removed" --choice
"Drop the old one=done" --recommend "Keep both"` (two to six, exactly one
recommended, shown first; `=done` closes the task with that label as your
words, `=amend` opens the brief, plain labels reply). An agent's message that
asks you something without `--choice` is refused. A lead that stops a task with
no answers to pick gets them from the daemon on the next tick, in its own
name and with its own reason (*Use your judgement*, *Good enough, close it*,
*Change what I asked*), so no review is a blank you stare at. The daemon writes the stop to
the chat itself - `I stopped TASK-012 (...): three jobs failed ...` - and the
delivery too, so nothing shows *waits for your decision* unless a message of
yours would change what happens next: a review whose jobs are still running or
whose pull request is still open goes back to in progress on the next tick,
and one you have answered stays with the lead until it replies - *Not what I
meant* tells the lead to ask in one message what fell short, or to plan the fix
when your words already say.

Under your latest message in a task's chat one line says where it stands, so
you never type into silence: *Sent* when nobody has it, *Sent · ember reads it
next* while the lead's sitting waits for a slot (or is busy in another one),
the typing dots with *ember is reading it…* while its sitting runs, *Seen by
ember* once a sitting that had it in its brief finished, and after two minutes
with no pick-up *Sent · nobody has picked it up yet* in amber - the daemon's
own doing, not the lead's: the project's lead sitting (`lead_work` on `GET
/api/v1/tasks/<id>` and `GET /api/v1/messages?project=`) and the message's read
marks are what it reads. An answer under your message replaces the line.

A project's conversation with its lead titles each part with the task it is
about and stops offering answers once that task is done or cancelled. `GET
/api/v1/messages` names those tasks itself: beside `messages` it answers
`tasks`, the `id`, `title` and `status` of each task the messages returned are
about and of the one asked for with `task=` even before anybody wrote in it.
The page therefore never loads the finished tasks for their titles; the list
of what a session can be about holds the open tasks, and the one picked.

Opening a task - from the Tasks page, the palette, an agent's, run's or
delivery's task link, or the board chat - opens its conversation on the
Sessions page (see [Sessions](#sessions) below), and that conversation is the
whole story of the
task, not just the words: one feed, in order, of everything that happened to
it - your brief and messages (the lead's answers as buttons under its latest
word), the jobs the lead cut, each run as a chapter under the agent who did it
with the commands it ran (✓/✗ and how long), the files it edited, its plans and
what it said between tools, the quiet stretches folded into one line (*read ×3
· grep*), the delivery and the status changes, and the posts agents wrote about
it on the board. A running chapter shows the typing dots and its last step's
age and the feed follows the work live, so while an agent is at a step you
watch it think and type; a finished one folds to a line (*cinder worked 11
minutes: 12 commands, 4 files changed — finished*) you open when you want it.
**Full run** on a chapter opens the whole harness session; the feed loads the
newest 400 lines, a poll asks only for what came since the newest one it holds
(`?since=<line id>`, plus the lines that can still change), and *Show earlier*
adds the 400 before the oldest (`?before=<line id>`) without moving the line
you were reading. The lead chat (`GET /api/v1/messages`: the latest 100,
`before=<id>` and `since=<id>` likewise) and a board thread's sheet (the latest
50 posts, *Show earlier posts*) load the same way.

Beside the conversation sit the steps, the brief, a **History** of its versions
once you changed it, and the facts. The **Lifecycle** tab lists the task's
phases in order, and in its Review phase the **Proof**: the checks the
brief ends with (or, when your brief names none, the ones the lead wrote
into its steps), each *Met*, *Not met*, *After the merge* or *Not checked
yet*, under one line that says who checked them - *Checked by yarrow-175
on pull request #426*, *Approved by ... ; not merged yet*, *The reviewer
asked for changes*, *Handed to you*, or *The reviewer checks these off*
before any review ([The proof of a brief](review.md#the-proof-of-a-brief)). Under the title a delivery line says where
the task's code is once its jobs are done: *PR #n open, waiting for review*
once the daemon opened the pull request, *PR #n is being reviewed* while the
review job runs, then *Needs your review: PR #n — <reasons>. <the review>*
with a **Merge** button (it records `review.ask`; the daemon's next pass
merges the pull request on GitHub as you), *Changes requested on PR #n:
<note>. Follow-up <job> is queued.*, *The review of PR #n failed: <why>* (the
Merge button again), *Merging PR #n…*, *Approved: PR #n — <what the merge
waits for>* (the reviewer said merge and its checks still run or GitHub
answered 5xx; the Merge button lets you merge it now; [When an approved merge waits](review.md#when-an-approved-merge-waits))
and *Merged*; a branch the pass could
not deliver shows its `land.pr-held` note
(`delivery` on `GET /api/v1/tasks/<id>`; [Delivery](landing.md), [The
reviewer](review.md)). Once the pull request is open, `delivery.pipeline`
carries the daemon's verdict on the runs its push set off - `watching`,
`passed`, `failed` (with `pipeline_job`, the fix job it queued), `none` or
`gave-up` (see `pipeline.watch`).

The task screen polls `GET /api/v1/tasks/<id>` (every 10 s, every 3 s while
agents are at its steps). The reply carries an `ETag`, the console sends it
back as `If-None-Match`, and an unchanged task answers `304 Not Modified`
with no body, so a long task costs a few hundred bytes a poll instead of its
whole thread; any change to the task, its revisions, jobs, thread, lead or
delivery makes a new tag and the next poll brings it.

## Suggested work

The agents propose the next task; another agent judges it before it reaches
you. The Work page's **Suggested next** panel lists each suggestion with who
made it and where its review stands; a verdict the reviewer would not make for
you (*Your call*) joins the project's **For you** page with Accept and Decline, Accept making the
task on the spot. You can suggest work yourself from the same panel - an agent
reviews it the same way - and withdraw a suggestion of yours while it waits.
See [Suggested work](board.md#suggested-work-hive-task-suggest).

## Sessions

A session with an agent that works while you watch, the way the Copilot
and Claude Code apps do, so the hub is the one place you ask for work. Type
what you want and press Start: the hub runs the agent itself (the same harness
jobs use, with the model the project runs on) and the page shows the turn in
the order it happens, the way the Copilot app does: the words the agent writes
as plain text, then the tools it runs as one flat line each - the `>_` icon,
what the agent says the command does (the `description` it gives the `bash`
tool, kept with the step as its title), the command itself dimmed after it, a
**Failed** mark only when it went wrong; the request and the output fold open
under the line - with **Thought for 3s** rows between them for the time the
model took, then more words, and last the text still being written. No cards,
no avatars; what you wrote sits on the right in a quiet bubble, the time shows
on hover, and a run longer than eight lines folds its earlier rows under one.

Every command the console shows can be copied with one click, here and on
every other page (a record, a brief, a post, the console's own help text):

- A block of commands shows one row per command, each with its own copy
  button, and **Copy all** above them. A comment after a command stays on
  its row and is not copied, and a block of one command is a box with one
  **Copy**. A script that cannot be cut by line (an `if`, a loop, a file that
  starts with `#!`) and any other block of code keep their shape and get one
  copy button in the corner.
- A command inside a sentence is itself the button: click it, or reach the
  small copy sign at its end with Tab. Dragging across it still selects its
  text.
- A command the agent ran has a copy button on its row in the steps, in the
  **Terminal** tab and on the Runs page, to run it again yourself.

What lands on the clipboard is the command alone: no `$` before it, no
comment after it, no line break at its end, so a paste never runs before you
have read it. The button shows a check for a moment. Where the browser gives
a page no clipboard (the console opened over plain `http` from another
machine) the console copies the old way, and when that is refused too it
selects the command and says which keys copy it.

The checklist the agent keeps with its `plan` tool (to do, doing, done) shows
as a card in the transcript where it changed and, for the current plan, as the
**Plan** tab of the canvas; the sub-tasks it hands to a helper (the `subagent`
tool, on by default) show one level in, with the helper's report.

The agent keeps going turn after turn; when it needs you it stops and one card
appears - a question with its two to six choices stacked full width, the one
the agent recommends first, filled and starred, or a tool it wants to run - and
the session says **Asked you** in the list and the tab title counts what waits
(the transcript does not echo the question above the card; the steps fold while
it waits). Answer with one pick (the `question` tool refuses a call without
choices and a recommended one, so there is no box to type in; a message you
send from the composer still reaches the agent), **Allow once**, **Always
allow** or **Deny** with a reason the agent reads; nothing else blocks.

On a Mac a third card can wait: **the agent asks for access**. macOS keeps
your Downloads, Desktop and Documents folders, other disks and the
1Password app from every program Hive starts, so an agent that needs a file
from there used to tell you to copy it over by hand. Now it asks, with the
place and one line on what it needs it for, and the card has the answers:

- **Hand over the files** - *Choose files…* opens your file picker. The
  files you pick (up to 12, 8 MB each) go into the session as copies and
  the agent is told their paths; nothing else in the folder is read.
- **Open the whole folder** - *Open macOS settings* opens System Settings at
  the switch (Files and Folders for the three folders of your home, Full
  Disk Access for anything else) and the card names the row to switch on:
  the program macOS says it judges, which is `hive` when Hive runs as its
  own service. Back in the console, *I switched it on* tries the folder
  again; while macOS still refuses, the card stays and says so. The switch
  is macOS's and opens the folder to every session, not to this one, until
  you switch it off there.
- **Allow in this session** (the 1Password card) - the session may start
  1Password's own programs as themselves (`hive access run -- op ...`),
  until the session is finished, archived or put in Lockdown. 1Password may
  then ask you itself, on screen; when it asks and for how long its yes
  holds are its settings, not Hive's.
- **Not now**, with a reason the agent reads. A no is final: the agent is
  told not to reach for the same thing another way.

**Auto** does not answer this card, and it is answered on the Mac that runs
Hive only: with the console open at your team's address the card shows the
ask and no button. The transcript keeps the answer as one line - *Handed
over 2 files from ~/Downloads*, *Opened ~/Downloads to Hive*, *Allowed
1Password in this session*, *Not now: ~/Downloads* - and *Not answered* when
the turn was stopped or the place went away before you pressed anything.
What the card is worth, and what it is not, is in
[security.md](security.md#what-macos-keeps-from-an-agent).

A fourth card says **Your turn**. Some steps of a job are yours and nobody
else's: the one-time code a publish asks for, a password, a passphrase, a
sign-in in your browser, a key to plug in. The agent used to stop there and
tell you to run the command in a terminal of your own. Now you do the step
together, in the session's **shared terminal**: one live shell in the
session's folder that the agent types into and you type into, both in the
same window.

- The agent starts the program (`npm publish`, say) in the shared terminal,
  so it sits there waiting, and hands you the step. The card names the step,
  says in one line why it is yours, and shows what the agent started.
- **Show the terminal** brings the **Terminal** tab forward on its **Shell**
  view. The bar over it reads *You have the keyboard · the agent waits*.
  Click into it and type as in any terminal: the code, the password (the bar
  says *What you type now is not shown* while the program hides it), `y`,
  Ctrl+C. On a phone a row of keys under it sends Enter, Ctrl+C, Tab, Esc and
  the arrows. The line under the terminal says it as it is: *The agent reads
  what it prints* - a password a prompt hides is not printed, a secret you
  paste at the plain prompt is.
- When the program ends, the agent carries on by itself with what the
  terminal printed; you press nothing. For a step with nothing running (plug
  in the key, approve on your phone) press **Done - carry on**; **Give it
  back** in the terminal's bar and the tick on your line of the checklist do
  the same.
- **I can't do this** takes a line on why. The agent reads it and is told
  not to hand you the same step again.

The plan shows whose each step is: a marigold **You** on yours, a quiet
**Agent** on the rest. A session that waits on a step of yours says *Your
turn* in the list and in its header, and the card says which one: *Your
turn · step 3 of 5*. The transcript
keeps each step as one line - *Your step*, then *You did it*, *The program
ended, so the agent carried on* or *You could not do it* with your reason.
**Auto** does not answer this card: only you can do the step.

The shell is yours at any other time too. With none running, the Terminal
tab shows what it always did - every command the agent ran, each a process
of its own - under **Commands**, with **Open a shell** beside it; a shell you
open is the same one the agent types into with its `terminal` tool, and the
bar says *The agent is typing* while it does. **End shell** stops it and
what runs in it; it also ends when the session is finished, archived or
switched into or out of Lockdown. A Work session has no terminal. The shell
is a shell on the Mac that runs Hive, so with the console open at your
team's address the tab says so and offers none; the card can still be
answered there. What the agent may type, and what the shared terminal is
not, is in [security.md](security.md#the-shared-terminal).

When what you asked for is a look - a new screen, a redesign, a layout with
more than one good answer - the agent shows before it builds. It draws two to
four takes that really differ, in the project's own styles, saves a picture of
each in the session's artifacts and asks with them: the card then shows the
takes side by side (stacked on a phone), each with its name, what picking it
gives and its own **Pick** button, the one the agent would build first and
marked **Recommended**. A click on a picture opens it large in the canvas
beside the transcript. You pick one and the agent builds that one, and only
that one; a choice with nothing to show (*none of these*) stays a line under
the takes. Once answered, the transcript keeps the takes small beside your
answer, the one you picked marked **Picked**. A request that already says how
it should look, or has one right look (a fix, an alignment), is built without
asking. On a card taller than the transcript's box - a phone, three takes -
the box opens at the question, not at the last take.

![A session's question with three takes of a pricing page side by side - Cards, marked Recommended, Table and Slider - each with a picture, a line on what it gives and its own Pick button](how-to/images/console-question-takes.webp)

**Auto** (on by default) lets tools run
without asking, as the daemon's own jobs do; switch it off for a
session you want to watch step by step, and flipping it on while an
approval waits grants it.

**Lockdown** (off by default) is the switch beside it. In lockdown the
harness withdraws web search, page fetching and the MCP tools and refuses a
command that reaches outside the machine; on macOS each command also runs in
the operating system's sandbox. Switched on in a running session, it applies
from the next turn. [Security notes](security.md#agents) says what is
enforced where.

A message typed while a turn runs goes one of two ways. Enter steers the
running turn (**Steer the running turn**): the agent reads the message before
its next step, and it is in the transcript at once, marked *Steered*.
⌘/Ctrl+Enter queues it (**Queue message**): it waits in line and starts a turn
of its own once this one ends - shown as *Queued* under the transcript until
the agent picks it up, and written into it only then. **Stop** ends the turn
now, and a message still in line stays in the transcript with a note that it
never reached the agent.

The controls sit in one place, under the message box the way the Copilot app
keeps them: the **Model** picker (also on the start form) chooses the model
from the ones the harness lists (the provider's default when you leave it) and
changing it mid-session takes effect on the next turn, which starts a
fresh session with the transcript carried over; the **Effort** picker beside it
(also on the start form) asks the model for a reasoning effort - `minimal` to
`xhigh`, *Model default* to send nothing - and leaves the `harness.reasoning`
setting in charge when you leave it, with the same next-turn restart; **Auto**
and **Lockdown** sit with them under the message box's **Options**, which
counts the ones changed from the defaults, and **Stop** stays beside the box
while a turn runs.

When an assessment, review or plan recommends work you haven't approved,
the Code session stays at the top of **Overview** as **Ready to decide**. The
agent stops after listing the recommendations. **Implement all** drafts a
reply. **Choose changes** starts a reply you can complete with the numbers
or names of the changes you want. Edit either draft before you send it,
or ask a follow-up instead. Nothing starts until you send a message.
**Mark done** closes the session without starting work. If you ask for a
report only, the session can finish as usual.

A session has an end: the agent calls its `finish` tool with a one-line
summary when the request is done (the brief tells it to, and to give its
closing reply after), or you press **Finish** in the **⋯** menu (which stops a running turn), and
the session is marked *Done* with the summary as its note; your next
message reopens it, so nothing is lost.

The list on the Sessions landing is one list of sessions and tasks behind
four filters, ordered by what moved last. First in **Overview**, what needs
you: a pull request
the reviewer handed to you (with its reasons and the **Merge** button), a
session that is ready for a decision, asked you, needs a yes or was stopped by a restart, and a task
whose lead stopped for you - counted in the tab title. **In progress**:
what is running, open between turns, or on its way through a pull request
(a task's once its jobs are done, a session's once its `hive/chat-<id>`
branch holds commits the default branch lacks - before the pull request is
opened, while it is open or being reviewed, while changes are made and
while a merge you asked for runs). **Done**: finished, with *Show older*
for the rest. **Archived**: what you put away (put away
is your word, so an archived session stays there whatever its branch
holds). A `done` or `cancelled` task with no pull request open is there
whatever branches its steps still name: a finished task gets no new pull
request ([Work for a closed task](landing.md#work-for-a-closed-task)). Each
row's chip says where it stands in the same words everywhere:
*Working*, *Asked you*, *Needs a yes*, *Idle*, *Opening a pull request*,
*Waiting for review*, *Being reviewed*, *Needs your review*, *Updating the
pull request*, *Changes requested*, *Merging*, *Approved, merging soon*,
*Review failed*, *Merge conflict* (the work does not merge cleanly and only
you can move it), *Starting*, *Planned*, *Done*, *Cancelled*. A task the
project's team works
on is a row like any session, its chip in the Tasks board's words (*In
progress*, spinning while a step's agent runs, where a session says
*Working*), its line saying how many steps the lead cut (*2 steps with the
team*); the steps themselves - the agent on each, its state and when it
last moved - are on the task's **Steps** tab, and a session's sub-sessions
on its **Sub-sessions** tab.

A session's pull request asks you only while nobody is moving its branch.
The reviewer's hand-over is about the commit it read, and so is the
**Merge** button. Write to the session again and its agent is at work on
that same branch: the row leaves what needs you for **In progress** and
reads *Working* (or *Asked you*, when the agent has a question of its own),
without the **Merge** row. When the turn is over and it committed, the row
reads *Updating the pull request*: the branch holds commits the pull request
has not got, Hive pushes them once the last one is ten minutes old
([Landing](landing.md)), and the reviewer reads the new commit afresh - the
row is *Waiting for review*, then *Being reviewed*, and comes back to
the top of **Overview** only if that review hands it to you again. A turn that
committed nothing leaves the pull request as it was, so *Needs your review*
and the **Merge** row are back the moment it ends; so they are when the
push of the new commits is held. A sub-session works on its session's
branch: while one is at work the session reads as working, and the pull
request is never asked for on a sub-session's own row.

A session whose turn is over is not idle while something it started still
runs. A command its agent left running in the background, or a sub-session
still at work, keeps the spinner on its row and on its header, and the word
counts what runs - *2 commands running*, *1 sub-session working*, *2
commands, 1 sub-session* - where it would say *Idle* or *Done*; such a
session stays under **In progress**, not under **Done**. What waits
on you comes first: a question, a pull request that needs you (also over a
command left running; a sub-session still at work on its branch holds it
back, as above) and a stop by a restart keep their own words. On the
session's page a card above the
message box lists what runs: each command by the sentence the agent gave it,
the command itself, how long it has run and what becomes of it - *The agent
carries on when it ends* for one it handed over with `process notify`, *Ends
when Hive lets the idle agent go* for one it still holds (the setting
`chat.idle_release_minutes`) - and each sub-session with its word and a link.
On a phone the card is docked with the message box, over the transcript, as
its heading alone; a tap on the heading opens the list and another folds it.
In a Work session read in everyday words the card shows no command line: a
command goes by the agent's sentence, or *A step on this computer*.
A command leaves the card when it ends, also when nobody has read its
result yet. The hub sends the list as `live.background` with every session:
`id`, `title`, `command`, `pid`, `started_at` and `kept`.

A session's title follows the session: it starts as the first line
you wrote, and after each reply the agent asks its model for a short name of
what the talk is about now and renames the row (the list and the tab title
pick it up on the next poll). Rename one yourself and it is yours - the agent
leaves it alone from then on.

Opening a task, or a step without an agent yet, opens the task in place the way
a session opens (`?task=TASK-NNN` in the address, so a link lands on it):
a header with its state and project, **Show work**, and a **⋯** menu holding
the lead agent, the step count and the task id, **Edit the task**, **Finish**
and **Cancel the task**; under it the task's whole feed as the
session (see **Tasks** above) - what you asked on the right, the lead's
replies on the left with any choices it offers as buttons, a step agent's
report back framed with where its work stands, and each run as a live chapter
under the agent doing it, its commands and words arriving as it works - and a
box to answer or steer, which the lead reads on its next turn (a finished task
says so and takes no more); the canvas, behind **Show work** (the same one a
session has), opens with the **Steps** - who is on each, how far they are,
the one whose run is on the canvas marked - and **What you asked** with the
task's history and facts, and while a step's agent works, that run's plan,
terminal, the files it edits and the pages it reads open there by themselves,
the canvas following whichever step is working now. A step's row opens its run
on the Harness page. Finished tasks stay listed a week, all of them with **Show
archived**.

A session can hold **sub-sessions** of its own: whole
sessions - their own transcript, session and page, opened and steered like
any other - that its agent starts with the `chat` tool (`start` with a title
and a brief) for a part of the work worth a page of its own - a long check, a
second opinion, a piece that should keep going while it answers you - or that
you start from the **Sub-sessions** panel on its page (**Start one**: a
title and the brief). The agent's brief tells it to fan work out rather than do
all of it in one thread: a request with several parts, or with one part that
takes a while, is split - the agent keeps the decision, the join and the answer
to you, and hands the rest to a helper inside its turn (the `subagent` tool,
for a bounded lookup or a long check summarised) or to sub-sessions, one
per independent part, running at the same time on their own files; only a
request small enough for a few tool calls is done alone. A sub-session
inherits the parent's project,
worktree and branch (it works in the same folder, so it attaches nothing of its
own), model, effort and **Auto**; what it does comes back to the parent as a
framed note in the parent's transcript with a link to it - *replied*,
*finished* with its summary, *asks you* with the question and its choices, *is
blocked*, *stopped*, *ended its session* - and the note wakes the parent's
agent (reopening it if it had finished) so it can read the report and answer,
steer the child (`send`), read it (`read`) or stop it (`stop`). A parent's
`send` reaches a child whose turn runs before that turn's next step, as your
own steer does, and shows in the child on the right as *From <parent>*, marked
as steered; it answers a question the child was asking if one waits, and starts
a turn when none runs.

Two sub-sessions sharing a parent and workspace can coordinate directly.
`peers` lists the other open sub-sessions by ID, title and state. `note` sends
a short update (up to 1,000 characters) to one of them, for example to say
who is editing a file. The recipient gets it before its next model call in
that turn. You see it in the transcript as **Peer update**, linked to the
sender. A note cannot answer a question, start a turn or reopen a session.
If the recipient takes no further step, the note expires. Only the parent
can use `read`, `send` or `stop` on its children.

`read` on a running child names when it last took a step
and the titles of its last five steps (so does `hive session show`), since its
transcript stays empty until it replies. `stop` stops the child's turn, the
background processes it started and its own sub-sessions, and leaves it
*stopped by the session that started it* with no report back; a later `send`
reopens it. Each report carries the time it was written, and
reports that waited behind the parent's turn reach its agent together, oldest
first, in one turn (a finished parent reopens once for all of them). A
sub-session's turn stopped with `hive harness cancel` on its session (what a
parent's agent uses) stops that turn only: the child's note and the report
name `hive harness cancel` rather than your **Stop**, the messages sent into
it that it had not read yet are noted as never sent, as **Stop** leaves them,
and the next message runs. Two levels deep at most and eight open
sub-sessions to a parent by default - `chat.sub_depth` and `chat.sub_open`
under Settings, `0` lifting a cap (each level is a paid session, and each open
sub-session a live one in the parent's worktree, so the defaults stay); an
archived parent takes no new ones and its reports are dropped, while archiving
a parent leaves its sub-sessions in place. In the list each
sub-session is a line under its parent with its own state, the parent's
card taking the family's most pressing state, and a sub-session's header
says *part of <parent>* with the way back.

**Split** a session to carry on in a new one: the **Split** button in its
header (on a phone, **Split into a new session**, the first line of its
**⋯** menu) asks what the new session should do, shows what it starts with -
*This whole conversation*, counted in messages: what you asked and what the
agent answered - and, for a Code session, takes the project (the first
session's own unless you pick another). **Start session** opens a session of
its own at the top of the list, not a sub-session: it has no parent and
reports back to nobody, and the first session stays as it is. Its agent
starts knowing what was said and decided - the conversation is carried over
from the transcript, the newest part of a very long one, with `hive session
show` named for the rest - and with the first session's model, effort,
approvals and lockdown. It works on a branch of its own, so nothing the first
session changed and did not land is in its files; a Work session's split
works in the same folder you picked, or gets a new folder of its own. Each of
the two transcripts keeps one line with a link to the other: *Split from
Fix the checkout test. It starts with that conversation (12 messages).* opens
the new one (and says so when the conversation was long and its agent read the
newest part), and *Split off a new session: Try the other fix* marks the place
in the first. Any
session can be split - a finished or an archived one too, and one whose agent
is working - while a model provider is signed in; a session whose project was
removed since asks for another project first.
`hive session start --from ID --brief-file F` is the same from a shell
(`--title`, and `--project` to put it in another project).

The start form is the same form whoever does the work - one box, one
**Start** - and asks **Who does it**: *One agent* starts a session as
before; *The project's team* gives a task - the whole text is the brief, its
first line (without list or heading marks, cut at a word past 120 characters)
the title, priority 10 - and the lead agent answers in the task's session,
which opens at once. A task needs a project, so *Let the agent decide* steps
aside for that choice; the model, effort and auto-approve controls belong to a
single session and hide, the project's settings governing the team.

An open session is three columns on a desktop - the list, the transcript,
and the **canvas** - and on a phone the canvas sits under the message box; the
open session fits the window - the transcript scrolls inside its card, the
message box stays on screen, the list and the canvas scroll on their own - and
a page left open across a Hive update reloads itself when it reconnects to the
new hub (the stream names its build in an `X-Hive-Version` header), so no tab
keeps showing the old page.

The canvas is a strip of tabs the way the Copilot app opens things beside its
chat, and the agent opens most of them: the file it edits or writes opens as a
**File** tab (reloaded on each later edit, the branch's changed lines marked;
when the worktree is gone the tab shows its edit blocks and the diff instead),
a command opens the **Terminal** - every command of the session, its output,
exit code and time, a dot while one runs, and beside them the live shell you
and the agent share (**Shell**, above) - a page it reads, a search it makes
or a page it opens with an MCP browser tool (Playwright's `browser_navigate`)
opens a **Page** tab (what came back - the text, or the browser's snapshot of
the page - with **Open** for the real one), and a plan it writes opens
**Plan** with its items ticked as they finish; while the agent works the newest
of these comes to the front, and a tab you pick yourself stays in front for
half a minute so the agent cannot pull it from under you. **+** opens the rest:
**Changes**, **Artifacts**, **Sub-sessions** and **Project** (the three
that apply open with the session), a **Files** list of every file the
session touched and the branch changed, **Pages** of every page it read, and
**Links** - the URLs in the transcript and in what the agent read, the hub's
own first. A closed tab stays closed (a file the agent edits again comes back),
tabs behind the front one keep only their icons when the strip gets crowded,
and a terminal, file, page or diff in front widens the canvas by itself -
the ⤢ button at the strip's end holds it wide or narrow until your next pick.
A run that is over opens its tabs without bringing one forward, so an old
session opens on its Changes, not on a stale terminal. Files come from
the session's worktree through `GET
/api/v1/harness/sessions/ID/file?path=REL` - a path inside that folder only
(no `..`, nothing under `.git` or the hub's private folder, symlinks that
leave it refused), the first 512 KiB as text, binaries named as such.

A `file:` link in a reply works when it names a file the session already
offers. One it saved for you (its artifacts) opens in the canvas; a kind the
browser cannot show downloads instead. One a Work session made or changed in
its folder opens as **Open** in its list of files does: with the file's own
program on the machine Hive runs on, or shown in its folder when it is not a
document, table, slides or picture (a script, a web page). A console open on
another machine is refused and says so. A link to any other file, a file a
Code session's branch changed among them, reads as plain text.

The **Browser** tab is the session's own browser, live: one real browser
without a window that runs on the machine Hive runs on, which the agent
drives with its `browser` tool ([harness.md](harness.md#the-sessions-browser))
and which you see and use in the same moment. A page the agent opens comes
up there by itself, as does a dev server it starts (a command whose output
announces a local address - `localhost:3000`, `127.0.0.1:5173`, a
`*.localhost` host); **+ → Browser** opens it for the newest local page the
session saw (or lists them when there are several). What you see is the
page the agent sees, and your mouse, wheel and keys reach it: click a
link, type into a field, paste, copy out of it, pick from a list, answer
a message the page shows. While the agent is acting a line at the foot of
the page says *The agent is using this page*.

The bar above the page has back, forward and reload (stop while it loads),
the address - type any address and press Enter; a web site you go to
yourself is allowed for the agent from then on - **Pick**, open in a new
tab of your own browser, the size menu and close. The size menu sets how
large the page is - **Fit the panel**, **Phone** 390 × 844, **Tablet**
820 × 1180, **Desktop** 1440 × 900 - and which colours the page is told the
system has (**Auto**, **Light**, **Dark**); a page larger than the panel is
scaled down to fit and your clicks still land. A link that opens a new tab
adds a row of the pages open in this browser, each with its own ×. Closing
the browser asks first: the page goes away, what it was signed in to is
kept for the session, and you or the agent can open it again at any time.
It also closes by itself after 30 minutes in which nobody used or watched
it.

**A sign-in is yours to do there.** The browser starts signed in to nothing
(it has a profile of its own, not your browser's), so when a page wants a
password or a one-time code, the agent asks you to type it in the Browser
tab and reads the page again afterwards. When the agent reads the page, a
password field shows a dot per letter; a script the agent runs in the page
could still read it ([security.md](security.md#the-sessions-browser)).

**Pick** names an element for the agent: press it, point at an element on
the page - its outline and name follow the pointer - and click, and the
element becomes a chip in the composer - `button#save.btn.primary “Save
changes”` - that goes with your next message, so "make this teal" names
exactly which this (**Polish**). Several picks stack; × takes one back; a
message of picks and no words asks the agent to polish them. Each pick
travels inside the message as a fenced ```` ```pick ```` block - the page's
URL, the element as a selector-shaped name, its text, label and role, the
nearest React components in a dev build, a CSS path that finds it again,
its box and its outer HTML - which the agent reads as it is and the
transcript folds back into chips. In the session's browser this needs
nothing from the page.

Where there is no such browser the tab shows local pages in a frame, as it
did before there was one: on a machine with no Chrome, Chromium, Edge or
Brave to run (the tab says so; `harness.browser_path` names one), with
`harness.browser` off, in a Work session, and in a console opened through
your team's address, since the browser is on the Mac that runs Hive. The
frame takes addresses served on this machine only - most sites will not be
framed and the hub's frame policy allows only local origins - with reload,
open in a new tab and Pick. The frame is another origin, so picking there
needs a one-line helper in the app's development pages: `<script
src="http://HUB/pick.js"></script>` (the hub serves it; plain script, no
dependencies, it only speaks to the window framing it, inert when not
framed - keep it out of production). Press Pick on a page without it and
the tab shows the line with **Copy** and **Ask the agent to add it**, which
puts the ask into the composer.

A frame that stays empty says why. When nothing has answered at the address
after five seconds - the agent's dev server stopped, or is still building -
the tab says so over the frame (*Nothing has answered at localhost:3000
yet.*), with what to do: ask the agent to start the server again and press
Reload; a page that was only slow takes the words' place when it arrives.
With the console open from another machine (the team's address, a phone),
`localhost` is that device and not the machine Hive runs on, and the words
say that instead of asking for a restart.
This works where the browser tells the page nothing about such a frame:
Hive.app's web view (WebKit, the engine Safari is built on) draws it empty
and fires no load event. Chromium (Chrome's engine) reports the frame as
loaded even when nothing answered, so there the tab cannot tell and stays
silent. A Hive.app from before it
showed local pages inside the console (see
[the Mac app](mac-app.md)) blocks the frame outright: there the tab says
*This Hive.app cannot show a page here* at once, and the arrow button beside
the address still opens the page in the app's browser panel.

Attach files with the paper clip, by dropping them on the composer or by
pasting them: up to 8 MB each and twelve per message, kept outside the branch
under the session's own folder, named in the message with their paths so
the agent reads them; a message with files and no words asks it to look at
them. When a provider breaks off mid-reply (the connection drops, the body
stops decoding) the harness asks for the reply again, twice, before the turn
reports the error.

**Dictate** with the microphone beside the message box. Words appear as you
speak, at the caret or in place of selected text. Press the square to finish
(or wait for the five-minute limit). The last words can take a moment on a
busy machine. Wait for them, check the draft and send it yourself. Escape or
**Cancel** stops transcription without sending anything.

**Recordings** lists up to five recent takes in this browser, including ones
that failed or were interrupted. **Retry** transcribes the audio into the
current draft, **WAV** downloads it and the trash button deletes it. The
browser saves audio as you speak. It drops takes older than 24 hours when
checking the list, including after a reload. If you see **Only in this tab**,
browser storage is unavailable: download the WAV before leaving the page.

The speech runs on this machine - NVIDIA's Nemotron
streaming ASR, the open model Copilot ships for dictation, through ONNX
Runtime inside the hub process - so no audio leaves the computer and no
provider is involved. The first press opens a dialog that fetches what the
model needs into `~/.hive/voice` (ONNX Runtime 1.31.1 for this platform and
the model, every file checked against a pinned SHA-256, resumed
if interrupted, **Stop** keeps the parts) and shows the progress bar; a
terminal does the same with `hive voice setup`, and `hive voice status`,
`hive voice transcribe FILE.wav` and `hive voice remove [--all]` read,
test and free it. **Compact multilingual** (`nemotron-3.5-asr-streaming-0.6b-int8`,
683 MB) is the default for new setups. A saved choice still wins. To switch,
search Settings for `voice.model`, choose Compact multilingual, save, then
open the microphone to download it. The original full multilingual model
(`nemotron-3.5-asr-streaming-0.6b`) and English-only model
(`nemotron-speech-streaming-en-0.6b`) are about 2.5 GB each. Both multilingual
models detect the spoken language or accept `voice.language` (`auto`, or a
tag such as `de-DE` or `ja-JP`). The hub releases the model after ten idle
minutes. While transcribing under memory pressure, Hive defers new local
background work without interrupting running jobs. Apple-silicon Macs and x86-64 or
arm64 Linux have a runtime build; elsewhere the button says so. The console
sends 16 kHz 16-bit mono PCM as the body of `POST /api/v1/voice/transcribe`
(`audio/pcm`, or `audio/wav` for a file, up to 300 seconds) and gets
`{transcript: {text, model, language, seconds, took_ms}}`. When `GET
/api/v1/voice` reports `streaming: true`, the console sends consecutive PCM
parts with `stream` (32 hex digits), `offset` (preceding samples, starting
at zero) and `final` (`0`, then `1` to flush, even with an empty last part).
Each reply contains the words so far. If streaming fails, Stop retries the
complete recording. `POST /voice/setup`
(`{model?}` or `{stop: true}`) runs the download, `POST /voice/unload` frees
the memory, `DELETE /voice/model?id=…` (or `all=1`) the disk. The microphone
needs the hub on `127.0.0.1`, `localhost` or https - browsers give no
microphone to a plain http page on another host.

Pick a project and the agent works in its own worktree on a `hive/chat-<id>`
branch of that project's default branch, so your checkout stays clean. A Cargo
project builds the way the daemon's own runs do, outside the worktree: into
`~/.hive/cache/cargo-target/<slug>/chat-<id>`, one folder per worktree, shared
by a session and its sub-sessions and removed with the worktree
([development.md](development.md#where-a-chat-sessions-check-builds)); the
worktree's `target/` is a link to it. It builds with `CARGO_BUILD_JOBS` at `daemon.build_jobs` (else half the
CPUs), no debug info and no incremental caches - before this one session's
`cargo test` wrote a 5.9 GB `target/` of its own on every core and, with the
daemon's runs beside it, took a 16 GB laptop down; a variable you export to the
hub's environment still wins, and a folder you pointed a session at keeps
its own `target/`.

The **Changes** tab is the list of changed files, the way the Copilot and
Claude Code apps show it: the branch, the commits and what is not committed
yet, then one line per file with its status letter (A, M, D, R), its folder and
its +/− counts, the ones not committed yet under their own divider. Pick a file
and it opens on the canvas as a tab - a file the agent edited in this session
as it is now with the changed lines marked, one only the branch changed on its
hunks, **File** and **Changes** switching between the two - and **Review all**
opens the whole diff as a tab: old and new line numbers, a sticky header per
file, files over 400 lines folded until you open them; the transcript and the
message box never move, so you read and keep talking, and the list reloads
itself when the branch moves. **Open PR for review** asks the agent to run the
check and then `hive land --project <slug> --branch hive/chat-<id>`: the
branch is pushed and a pull request opened against the upstream default
branch, and nothing is merged locally. A session's branch left alone for
ten minutes after its last commit is proposed the same way by the daemon's
next pass, so finished work does not wait for the button. The review job
reads the pull request, runs the check, and merges it or hands it to you
([The reviewer](review.md)); the daemon then fast-forwards the local default
branch from the upstream.

Leave the project on **Let the agent decide** and the agent starts in a scratch
folder with the list of your projects and their goals in its brief, reads
around, and attaches the one the work belongs to by itself with `hive session
attach <slug>` - the move takes effect after that turn, the transcript carries
over, and the session carries on in the worktree without being asked; one
that spans several projects attaches each in turn. Sessions with no
project share one memory file, `~/.hive/memory/conversations.md`, so what one
learns the next one knows (a session on a project uses that project's
memory, as its jobs do), and every brief tells the agent that the owner's words
are Hive's own - RSI, lead, board, ballot, evolve, land - and to look a word
up before asking what it means: `hive ask --all "..."` answers from the shared
board of every project, `hive guide` explains how Hive works, `hive lead
list` names the standing leads, `hive board --project <slug>` reads one
project's board.

Files the agent saves for you - a screenshot, a report, an HTML page - go to a
folder it knows as `$HIVE_ARTIFACTS` and appear under **Artifacts** as a list;
pick one and it opens as a tab on the canvas - images at their size, Markdown
rendered, text as text, HTML and PDF in a frame, anything else as a download
(every tab has **Download** too). Every finished session and job has a
report Hive builds ([Before/after reports](reports.md)): where the work
stands, who did it, its commits and files, the checks and the screenshots.
A finished session and a done task open it on the canvas by themselves, the
"finished" line links it, and **See the report** above the list opens it in a
new tab; a task's worker reports and a run's panel link a job's report the
same way.

Each session runs on one harness session at a time (the **Harness** page
shows it too, with cost); when that harness session ends (a limit, a provider
error) the page says so and the next message starts a new one with the whole
transcript carried over. **Restart session** does the same on your say-so,
without a hub restart: the harness session ends where it stands (a turn in
flight has to be stopped first), the transcript and the workspace stay, and
the next message reloads it from the saved transcript - the way out of a
harness session whose memory holds something the provider refuses. A reply the
provider cut mid-stream is asked for again rather than kept; a transcript
that already carries a tool call whose arguments are not JSON from one (the
provider then refuses every request with it: *Invalid JSON format in tool call
arguments*) is repaired as it loads, and a running session repairs its own
history on that refusal and sends the request again, saying so in a note.
**Archive** puts a session away for good (no message reopens it) and
leaves its branch and folder where they are; `hive remove project <slug>
--forget` drops its rows with the project's.

When the hub restarts (a new build, the service), a turn it stopped on the
way down carries on by itself once it is back (*Hive is back after the
update and carries this turn on by itself*), and so do the messages that
were still on their way to the agent then - the owner's next words, a
parent's steering of its sub-session: each is kept with what the agent would
have read, and passed on after the carried-on turn (*... then passes on the
message that waited for it*). A turn cut by a crash rather than a clean stop,
or a waiting message Hive cannot pass on as it was (one with pictures), is
left for you: the page says to send it again. A session that is stopped and
waits on you this way reads **Stopped by a restart**.

Everything is yours to script: `hive session list [--all]`, `hive session show
<id>` and `hive session wake [--id <id>] <message>` (`hive chat` is the same command) print or do what the page shows, and `/api/v1/chat` (`GET` for the
list - `conversations`, and `tasks` with each task's thread summed up and one
entry per job with its latest harness session: every open session and the
tasks in progress whatever their age, plus a week of closed and finished ones,
with `done_total` counting every closed session; `?closed=1` or `?archived=1`
is a page of 50 of those, newest first (the closed ones from a week back), with `has_more` and `next_before` for
`&before=`, the closed page with the finished tasks of its stretch - the
list's **Done** and **Archived** filters read those pages) - `POST` to start
(`parent` with
a session's id makes a sub-session of it: 409 when there is no such
session, refused when it is archived, two levels down or has eight open
ones; `split_from` with a session's id starts a top-level session that
carries that session's conversation, with `text` for what it should do and an
optional `title`, `project` and `upto` - a message's number to carry the
conversation up to that message only - and is refused together with
`parent`), `GET /chat/<id>?since=N&after=N` for the transcript and live steps past
what you hold, with `parent_title` and the `children` it holds, `/message` with
an optional `attachments` list of uploaded names and an optional `images` list
of inline pictures (`mime`, base64 `data`, optional `name`; png, jpeg or webp)
that the model sees with the message when its provider takes images and the hub
shows back as thumbnails - this one write takes a body sized for twelve inline
pictures, where every other JSON write stops at 1 MB and says so (*The request
body holds N bytes; this write takes up to 1 MB*) - `/upload?name=` with the
raw bytes, `/attachments/<name>`, `/image/<message>/<n>`, `/model`,
`/reasoning`, `/answer`, `/approve`, `/cancel`, `/close`, `/restart` (the
session, from the transcript; 409 while a turn runs), `/auto`, `/attach`,
`/title`, `/archive`, `/diff`, `/artifacts/<name>`) serves other tools.
`GET /api/v1/chat/background` is the Background section: `sessions` (one per
project, kind and title of a job that is not a task's, describing the job of
them an agent works on now, else one that still waits, else the newest that
ended, and that job's latest harness session, with `runs` counting the jobs
folded into it and `result` as one line), `counts` per category (`all`,
`improve`, `review`, `research`, `lead`, `vote`, `other`) of the last 24
hours plus whatever is still going, and `working`; every unfinished one
comes first, then 30 finished ones, with `has_more` and `next_before` for
`&before=`; `?category=` narrows the sessions (never the counts) and
`?project=` all three. `GET /api/v1/chat/background/<job id>` is one of them
with its whole `brief` and `result`, the job's `runs` oldest first (read a
run's steps at `/api/v1/harness/sessions/<id>`), and `earlier`: the latest 20
of the `earlier_total` jobs that did the same work before. Every
`POST` is same-origin only - 403 when `Origin` names another host or
`Sec-Fetch-Site` is `cross-site` (`curl` sends neither) - and every one but
`/upload` takes `Content-Type: application/json` (415 otherwise) and a JSON
object body (400 when empty; send `{}` to `/archive`, `/close`, `/restart`,
`/cancel` and `/api/v1/running/restart`). The agents run inside the hub process: restarting
the hub ends their turns, and the session picks up from its transcript on
the next message. A session needs a signed-in model (**Settings →
Harness**); without one the first turn says so instead of working.

A session's agent does not sit through work that runs for hours or days;
it hands the wait over and is woken. A command it started with `bash
background:true` goes past the turn with `process notify ID`: the agent ends
its turn, the process keeps running inside the hub, and when it ends a note
with its exit code and last output starts the next turn (closing or archiving
the session stops what it kept; a hub restart ends it with a note saying
so). Until then the session's row and header say a command is running, and
the card above its message box names it. Anything the agent cannot hold - a
script it wrote, a cron job, a hook at
the end of a pipeline, a job on another machine - says "I am done" with `hive
session wake "what ended and how"`: the session's id comes from
`$HIVE_CONVERSATION` (set in every shell the agent starts) or `--id`, the
command publishes a `chat.wake` event on the bus, and the hub turns it into a
turn of that session (a wake sent while no hub runs is delivered when the
next one starts; the hub keeps its place in `chat.wake.cursor`). The transcript
shows both as notes.

## Votes

Everything in vote across projects: suggestions still needing votes,
suggestions decided eligible or rejected (the console says **Agreed** and
**Turned down**), and open amendments (**Rule changes**). At quorum, more ups
make a suggestion `eligible`, more downs make it `rejected`, and a tie stays
`needs votes`. Each eligible card says whether the daemon will plan it or which
gate holds it back - addressed to the owner, no `Signal:` evidence, owner-only
paths, or a job already carrying it. Blocked jobs never hide the rest of the
ballot: the planner skips a card whose job is queued, leased or blocked and
takes the next plannable one. Near-identical ballot cards with the same
normalized files and summary appear once, on the oldest card, with the newer
ids shown as `dup of <id>` lines so voters put quorum on one thread.

## A project's page

A project is one page, its **Overview**, and the pages that open from it.
There is no strip of tabs. The Overview shows, on the left, **Needs you**
(the first three asks; **See all** opens the project's **For you** page),
**Working now** and **Open tasks** (five at most, the ones being worked on
first; **All tasks** opens Work). On the right stand the **Goal** and **In
this project**, the list that opens every other page:

In the project's menu and in a session's menu, **Open in Finder** (**Open in Explorer** on Windows, **Open folder** elsewhere) shows the project's or session's folder in the machine's file manager; a session's menu also has **Open artifacts folder**. It works only from a console opened on 127.0.0.1 on the machine Hive runs on, and says so otherwise.

| Row | What is behind it | What the row adds |
| --- | --- | --- |
| **Work** | Tasks, and sessions with the lead | how many tasks are open |
| **Board** | Threads, suggestions, rule changes and notices | how many threads are open |
| **Leads and tools** | The leads who run the project, their toolkit, the machines it runs on | *No machine runs it* when none fits |
| **Self-improvement** | The path from suggestion to change, the test cases, the experiments, the scoring rules | *On*, *Off*, *Stopped* or *Not set up* |
| **Rules and records** | The rules (constitution), how to build and run the project, its records | |
| **History** | The repository and what was merged, the timeline, the posts, the cleanup | when work was last merged |

A page other than the Overview shows, under the project's name, the way back:
**← Overview / Work**. The rules are printed once, on **Rules and records**;
**Board › Rule changes** and **Self-improvement** link there. Long lists open
short and say how much more there is: five experiments, six test cases and
nine records, each with a button for the rest. On a phone **In this project**
comes right after **Needs you**. The shared board's Overview lists its open
threads where a project lists its open tasks.

The address still carries the page as `?tab=`, and old ids still work: tasks
and chat land in Work; proposals land in For you; threads, suggestions,
amendments and notices land in Board; timeline lands in History; `env` and
`tab=team&sub=env` (the old *Team & tools › Setup and records*) land in Rules
and records. Work holds the
task list and lead conversation (`msg`), optionally pinned to a task. Board
holds suggestions that reached the vote threshold and constitutional
amendments; a yes queues one job. With `owner.presence` set to `away`, each
project's lead answers its board proposals here in your stead, signed as the
lead.

## Machines

![The Machines page: this machine with its agent slots, and four things waiting for you: a clean-up question and three asks for an extra machine, two of them not rented because today's limit is used](how-to/images/console-machines.webp)

Every machine that runs agents (`/compute/`), with what it offers (`macos arm64
xcode docker`; *Reserved* when it is kept for the work that needs it,
[Machines: what runs where](machines.md#machines-what-runs-where); this machine's card
links to the setting that changes its words), and agents' requests for more
machines (size, hours, why). **Add a machine** starts with **Run one
command on it**: a six-word join code, good for ten minutes and one join, and
the `hive-hand join` line to copy to the machine. The step says when the
machine has joined. Each machine's card lists the jobs running on it, a remote one
with a **Stop**. A machine that dials in shows its last call and a
**Revoke** button that drops its key ([Enrolling a
hand](machines.md#enrolling-a-hand)). The other ways pair a machine over
ssh, add one prepared by hand, or rent one - for one project, or for **Any
project** when every project's work may run on it. Approve or deny; approved requests are provisioned
by the configured provider (`compute.provider`: `azure`, `aws`, `gcp`, or
`multipass` for a VM on the hub machine itself; `hive compute providers` lists
them) inside the caps you set. Every provider works through its own CLI logged
in as the daemon's user (`az login`, `aws configure`, `gcloud auth login`, a
running `multipassd`) - Hive stores no cloud credential - boots Ubuntu 24.04
with the same cloud-init, learns the machine's ssh host key over a channel the
provider vouches for before the first connection, and tags what it makes
`hive=hands` with the request id. Nothing is bought before the daemon has a
linux `hive` binary for the size's architecture to pair the machine with
(`HIVE_HANDS_BINARY`, a `hive-linux-amd64`/`-arm64` beside the hub's binary,
or a cross-build from the brain project's checkout - `rustup target add
x86_64-unknown-linux-musl`, plus `cargo-zigbuild` and `zig` on macOS), nor
while there is no login source for the machine (`hive executor token
--with-token`, or the brain's own harness sign-in): the request is held, not
failed, and the hold is explained once a day. Once the machine answers, the
daemon waits for cloud-init, pairs it as `hive pair` would (the machine has
no Copilot login yet, so a probe that lacks only that leaves the hand paired
and waiting rather than failing it), places the login over the admin session,
and probes again; the hand is `active` and the request `ready` when that
probe passes. Every step reaches the daemon log as `compute CR-NNN: ...` and
the request's card on this page carries the latest one while it runs. A
request that fails after that point carries the reason the way the daemon
saw it - the probe's note (`under 10 GiB free on /srv/hive`), the step that
failed - on its card and in the finding, releases what it created first (on
Azure the VM and its public IP, VNet and NSG), and removes the executor row
the pairing registered together with the `~/.ssh/config` blocks and
`known_hosts` lines written for the machine, so no probe keeps trying an
address that is gone; the sweep every 30 minutes releases any machine
still running under a request that is over - a daemon restarted mid-create
cannot leave one billing - and removes the `hands-cr-NNN` executors older
daemons left behind once their machine is released. A request that failed before a machine was ready
gives its hours back to the day's `compute.max_hours_per_day`: nothing was
bought, so the retry that fixes the cause is not held by the attempt that found
it. The daemon's own next request waits first, 5 minutes and longer after
each further failure ([machines.md](machines.md#machines-what-runs-where),
"When a request fails"); a request you make yourself does not. Each
executor row offers the same preview-then-remove as `hive remove
executor`.

**Add machine** on the same
page takes a machine in without the terminal, three ways: *Pair* does what
`hive pair` does from an admin account on a Linux machine - the console
answers at once, the pairing runs on the hub, and its report sits above the
machines until you dismiss it; *Register* adds a machine you prepared by
hand (`hive executor add`, with a probe when asked); *Ask the cloud* makes
a compute request in your name, approved on the spot
([Adding a machine from the console](machines.md#adding-a-machine-from-the-console)).

## Settings

Runner caps, board rules, amendment quorum, the models the runs get
(`worker_model` for the work that changes code - task, improve and experiment
jobs; `light_model` for the rest - the lead, answers, ballots, reflects,
onboarding, the sealed held-out call and the login check - which means
`worker_model` while empty, so a cheaper model can take the routine: `hive
settings set worker_model claude-fable-5.1` and `hive settings set light_model
claude-sonnet-5`; `measure_model` for the loop's fixture measurements,
`worker_model` while empty, so the evaluator can be pinned while the worker
changes; and the reasoning effort each of those asks for - `worker_reasoning`,
`light_reasoning`, `measure_reasoning` - `harness.reasoning` while empty), the
compute provider and its target (Azure resource group / location / VM size, AWS
region / instance type, GCP project / zone / machine type, Multipass size), the
self-improvement loop's gates, the harness (which harness runs the workers, the
provider, the step, per-command time and output limits - see
[The harness](harness.md)), and your presence (`owner.presence`: `present`, or `away` to let each
project's lead decide board proposals with its best judgement - see [When the owner
is away](recovery.md#when-the-owner-is-away)). Secret-shaped values are stored but
never echoed; the held-out evaluator directory is owner-private and is masked
in every agent-facing view and event.

The page shows one section at a time. The section list starts with the
four a new owner needs - **General**, **Appearance**, **Harness** and
**Secrets** - then **Computer use**, which is yours to turn on, and folds the rest (**Limits**, **Machines**, **Git**,
**Self-improvement**, **This machine**, **Provider addresses**, **Other**)
under **Advanced** until you open it, search, or follow a link to one of
them (`/settings/#daemon`). **Show setting keys**, which prints each
setting's raw key, appears with Advanced. On **General**, **Pause all work**
sits at the foot of the page, and moves to the top while work is paused.

Every setting is saved the same way, on every section of the page,
**Harness** included: change the field (pick from its list, type, or flip
its switch), press **Save** beside it (or Enter), and a question under
the field says what changes from what to what before Hive writes it; **Undo** puts the field
back. Nothing saves on its own when you leave a field.

### Reaching the console from anywhere

The console listens on 127.0.0.1 and nowhere else; `hive hub --host`
refuses any other address. Other machines and phones can reach it through
a **front**: a web address you run yourself that decides who may come in
and relays their requests to this machine. Hive ships no front and nobody
runs one for you ([ADR-071](decisions/ADR-071-hive-is-an-open-source-tool.md)); what is built is the brain's side of
one. The brain does not trust the front: every write that comes through it
must carry a member's passkey signature, and the brain checks that
signature itself.

The console answers only to the host names `localhost`, an IP address or a
name listed in the setting `hub.hosts` (empty by default); any other `Host`
header gets 403, which stops DNS rebinding. To open the console in a
browser under a name of your own, through a tunnel or a proxy, add that
name first (`hive settings set hub.hosts hive.example.com`); the routes a
hand calls are exempt ([Enrolling a hand](machines.md#enrolling-a-hand)).

What this machine does today:

1. **Open it.** Set **Settings → Reaching the console from anywhere →
   `hub.allow_remote`** to the front's origin, such as
   `https://team.example.com` (`hive settings set hub.allow_remote
   https://team.example.com`). It counts only when you set it. A value an
   agent wrote is ignored, so no agent can open the console. Clear it to
   close the console to the front at once.
2. **Give the relay a port.** `hive hub --front-port 8766` also listens
   on `127.0.0.1:8766` for the front's relay. The serving output adds a
   `Front relay on ...` line that says whether the relay is open. Every
   request on that listener is treated as remote, whatever `Host` it names:
   - while `hub.allow_remote` is empty, every request gets 403;
   - reads pass;
   - routes that only work on this machine (folders, credentials,
     held-out fixtures, job repair) refuse it.
3. **Register the members' passkeys.** `GET /api/v1/members` lists them.
   `POST /api/v1/members` with `X-Hive-Members: yes` and
   `{credential_id, member, name, role, public_key}` registers or
   replaces one. `public_key` is the passkey's ES256 SubjectPublicKeyInfo
   in base64url, and `role` is `owner` or `member`.
   `DELETE /api/v1/members/<credential_id>` revokes one. These member
   routes work on this machine like any other write; through the front
   they also need an owner's passkey.
4. **Sign every write.** The browser asks for a nonce with
   `GET /api/v1/nonce`, which answers only while `hub.allow_remote` is set.
   A nonce lasts five minutes and can be spent once. The browser then
   signs the challenge
   `SHA-256("hive-write-v1\n" + nonce + "\n" + METHOD + " " + path?query + "\n" + body)`
   with `navigator.credentials.get` (the front's host as `rpId`,
   `userVerification: "required"`). It sends the write with the nonce in
   `X-Hive-Nonce` and the assertion, base64url, in
   `X-Hive-Passkey-Credential`, `X-Hive-Passkey-Authenticator`,
   `X-Hive-Passkey-Client-Data` and `X-Hive-Passkey-Signature`. Before
   the write reaches its route, the brain checks:
   - the type, challenge and origin in the client data;
   - the front's RP ID hash;
   - the user-present and user-verified flags;
   - that the signature counter moved forward;
   - the ES256 signature under the member's key.

   Only after these checks does it spend the nonce and record the counter.
   An unsigned write, a spent or made-up nonce, another key, another body
   or a counter that did not move gets 403 with the reason. Settings and
   members changes need a member whose role is `owner`.

Not part of Hive: the front itself. No web login and no relay ship with
it, and the hosted one that ADR-070 planned was withdrawn
([ADR-071](decisions/ADR-071-hive-is-an-open-source-tool.md)). Until you put a relay there, nothing outside this
machine reaches the relay port. See
[Security notes](security.md#a-relay-in-front-of-the-console-huballow_remote)
for the model.

### Notifications

**Settings → Notifications** (`/settings/#notify`) has three switches, all
off until you turn them on:

- **When something waits for you**: every ask the project **For you** pages count (a
  proposed decision, a proposal, a question only you can answer or a
  loop stop, a compute request, suggested work the agents could not settle,
  a drafted constitution or evaluators, a gate step), a task whose lead waits
  for your reply, and a conversation whose agent asks you something or asks
  to run a tool.
- **When a task or session finishes**: a task done, a session its
  agent finished, and an agent's reply that ended its turn. A sub-session
  reports to its parent, not to you; a session you closed yourself and
  the session or task you are looking at stay quiet.
- **Play a sound**: a short two-note chime the page makes itself (no sound
  file). Browsers start sound only after a click or a key press on the page,
  so the chime waits for your first one after a reload; until then the
  browser's own notification sound stands in. **Play the sound** tries it.

While the console tab is in front, a note appears at the bottom right with
**Open**; in the background the browser shows a notification, and a click
opens the page it is about (the conversation, the task, the project's **For
you** tab, the record, **Machines**). Turning a switch on asks the browser
for permission; a browser that blocks the console still gets the note on the
page and the chime, and the card says how to allow it. More than three things
at once become one notification ("5 things wait for you").

The bell keeps the last 30 notifications this browser showed. Its menu lists
them under **Recent notifications**, newest first, each linking to the page it
is about; a dot marks the ones you have not seen, and the bell shows a dot
until you open the menu. The list lives in localStorage (`hive.notify.log`).

The choices and what has been told live in this browser's localStorage
(`hive.notify`, `hive.notify.seen`), not in Hive's settings: another
browser, or another person on the console, decides for itself, and nothing
reaches agents. Each thing notifies once - by its id (a question's post, a
conversation's pending question, a task's latest lead message, a
conversation's turn count), kept across reloads and shared by every tab, with
one tab at a time doing the telling. Turning notifications on starts from
now: what already waits is taken as seen, never replayed. They come only
while a console tab is open: a hidden tab checks the few lists it needs every
30 seconds while notifications are on (browsers slow a background tab's
timers to about once a minute). The rules are in
`web/hub/src/lib/owner-notify.ts` (tested in `owner-notify.test.mjs`); the
shell's `OwnerNotifier` delivers them. In [the Mac app](mac-app.md) they are
Mac notifications.

## Automations

The standing jobs of every project on one page (`/automations/`): the ones
each project keeps in its repository, one file per automation under
[`.hive/automations/`](board.md#the-projects-own-files-hive) (and the older
`schedules:` list of `.hive/hive.yaml`, still read), and the ones set by
hand (`hive schedule add`, or a lead). A strip at the top shows the next
seven days with a dot for each scheduled run. Below it the automations are
grouped by project, under a line with the repository's state - the folder
and how many files it holds, the list file when there is one, when the
daemon last read them - and any problem the daemon wrote down. Each
automation is a card: its cadence in your own time zone, the next start
(**Due now** once the daemon is behind it), the last five results, where it
is kept (*in .hive/automations/NAME.yaml*, *in .hive/hive.yaml* with its
`#name`, or *set by you* / *set by AGENT*) and its status. A file the daemon
has not applied yet, or holds because of a problem, has a card of its own,
marked **Not applied yet** or **Held**. What is held or failing comes first,
with its problem in one sentence and a **Fix** button; a check or watch
whose script sits outside `.hive/` carries a warning mark that names the
path it belongs at. A card's one button is **Run now** (**Resume** on a
paused one); **History**, **Pause**, **Edit**, **Move into the repository**
and **End it** are in its **More** menu. **History** opens what happened to the
automation, newest first: each run of its script with the exit code, how
long it took and the state it left (green or red, quiet or broken), the
job a run queued or found still open and where that job stands now, every
turn of state with the finding posted, and every change by hand or by the
file (added, changed and what changed, paused with its note, resumed, ended,
run now) - with the last output in full at the top and the jobs it queued
below; **Older** pages back through the rest. **Run now**, **Pause**,
**Resume** and **End it** are the `hive schedule` verbs, in your name. What
the daemon said about a skill folder is the Skills page's business and does
not show here.

**New automation** writes the YAML for you: the project, what it does (a
task, improve, clean or reflect job; or a check or a watch that runs a
script), a title that proposes the `name` - lowercase, digits and dashes;
the file is named after it and it must be unique in the project - a cadence
from the presets or typed (`45m`, `3d`), the clock for a cadence of whole
days, the brief and an optional skill - or the script, which lives under
`.hive/` (`.hive/automations/<name>.sh` is proposed; an edit may keep a
script that already runs from outside), and the kind of job a
red run queues - and under **More** the tier, the priority, the custom
agent, how many times it runs and whether it starts paused. The preview
beside the form is the file exactly as it will sit at
`.hive/automations/<name>.yaml` (or the item exactly as it will sit under
`schedules:`, when you edit one the list keeps), built and checked by the
hub with the code the daemon applies the files with: the cadence, the kind,
a script that exists on the default branch, a skill the project is offered
(its own, a shared one, or one another project's repository keeps), an agent
that loads, a name no other file or list item holds. What
the daemon would hold is red before anything is written. Two ways to keep
it: **Add to the repository** writes the file on the project's default
branch as one commit - a checkout that has the branch out is used when its
copy of the folder is clean and otherwise the commit is made against the
branch itself with no working copy touched; nothing is pushed, the commit
travels with your next push - and applies it at once with the daemon's
sync, so the schedule is there in the same breath. **Keep in the store**
sets it by hand, as `hive schedule add` would, for a job that should not
travel with the code. **Edit** on a repository-kept automation rewrites its
file (or its list item) in place and commits; a new name moves the file in
the same commit, and the old schedule ends as a new one starts; on a
hand-set schedule it updates the row. **Move into the repository** moves a
hand-set schedule into a file of its own: the file takes over and the row
ends with a note saying where it went. **End it** on a repository-kept
automation deletes its file (or takes its item out of the list), because
ending the row alone would last only until the next commit that touches the
folder.

The hub serves the page at `GET /api/v1/automations?project=` (each project
with its folder - `automations: {dir, files: [{path, name, text, entry,
problems}]}` - its list file when there is one - path, branch, commit,
entries, problems - what the daemon last applied, `applied`, with the
`files` it read, and its schedules, plus `limits` and the kinds),
`POST /api/v1/automations/check` (`{project, entry, where?, replace?}`: the
YAML, its `path`, the `form` it takes - `file` or `list` - the problems and a
warning, nothing written), `POST /api/v1/automations` (`{project, entry,
where: "repo"|"store", replace?: NAME, id?: SCHED-NNN, move?: SCHED-NNN}`:
the commit and the schedule, or `400` with `problems[]`),
`POST /api/v1/automations/remove` (`{project, name, note?}`),
`POST /api/v1/automations/<id>/pause|resume|end|run` (`{note?}`) and
`GET /api/v1/automations/<id>/history?before=SEQ&limit=N` (the schedule,
its `entries` newest first - each with `seq, at, actor, what` (`ran`,
`fired`, `skipped`, `red`, `green`, `added`, `updated`, `paused`, `resumed`,
`ended`, `run`) and, as they apply, `run, rc, timeout, seconds, state,
previous, job, job_status, job_agent, job_finished_at, queued, why, note,
changed[]` - `more` when older entries exist below the last `seq`, the
`jobs` it queued and its `last_output`). `entry`
takes the fields of an automation file: `name, title, every, at, kind,
brief, skill, script, job_kind, tier, priority, run_as, times, paused`.

## Runs

Every run row records what it cost as it ends: the prompt and completion
tokens of the harness sessions it ran, summed from their steps, and the
provider's priced cost where the provider reports one (`runs.prompt_tokens`,
`runs.completion_tokens`, `runs.cost`; the run log says
`cost: 1500 prompt + 100 completion tokens, 0.04 (provider units)` and the
`run.finish` event carries the same numbers). A task's **Work** feed shows
each run's tokens and cost on its chapter line, and `hive status` adds a
`cost today` row per job kind, the dearest kind first, beside an `outcomes`
row counting how the day's runs were classified (`code` from the worker's
`SUMMARY:` outcome code, `text` from the regex fallback, `none` without a
summary):

```
cost today task 12 runs, 4.1M prompt + 58.2k completion tokens, cost 3.10
           lead 30 runs, 610.0k prompt + 9.8k completion tokens
outcomes   10 code, 31 text, 1 none today (code = the worker's SUMMARY outcome code, text = regex fallback)
```

`hive status --json` carries both as `cost_today` and `outcomes_today`. No
kind is capped or ranked by cost yet.

Every worker run (`/harness/`) as the harness saw it: which job, agent, machine
and model, how many model calls and commands, tokens, how it ended (finished,
or why it stopped: step limit, time limit, format errors, provider error, not
signed in), and the transcript step by step - the model's message, the command,
the output - live while it runs. Its **Sign-in & models** button opens
**Settings → Harness**, which holds the sign-in card, the model lists, **All
models from** the provider and the limits. **All models from** shows every model
the provider lists, each **Available** or **Not available** to agents and why,
with a count of both; only an available model can be picked.

## Records

ADRs, plans, features, guides, memory, prompts, environment recipes, the
constitution and the evolution archive, with revisions and delivery marks.

The decisions that wait for you come first, under **Waiting on you**, each
with **Decline**, **Defer** and **Accept**. A click on a record opens it
beside the list, and a long record gets a list of its contents. A decision
record opens with **At a glance**, a few lines the owner can decide from,
and a diagram of the change drawn in text
([Diagrams in the docs](development.md#diagrams-in-the-docs)).

![The Records page with a proposed decision open beside the list: its answers Decline, Defer and Accept, then At a glance and a diagram of today beside the proposal](how-to/images/console-decision.webp)

## Reports

**Reports** (`/reports/`, under **More** in Code and in the sidebar in Work)
has two tabs. **Finished tasks** lists every done task, newest first, as a
report: what each of its jobs merged and where (the merged
commit, the pull request, or "not merged"), the first release tag that
contains the merged commit (the nearest one), whether the project's check passed, and the
evidence the agent left in its job folder. Open a task to see its brief and
one panel per job: the agent's summary (its `code` shown as code), the merge, the commit and pull
request links, the checks named in the job's `report.json`, and every file
in the job's artifacts folder - **Open the report** opens `report.html`
when the job wrote one. The project picker narrows the list to one project,
and the search box matches task words, job ids, agents and release tags.
A session's own task (see [Tasks](#tasks)) is not listed: it has no jobs,
and what the session did is on the session's own work report.

**Report pages** (`/reports/?view=pages`, where Work's **Reports** row opens)
lists the page each finished session and job left, beside the one that is
open. Work that left nothing to show - no change, no file, no report of its
own - has no page and is not listed. For recurring project jobs, one
schedule entry opens the latest report; choose **Run** to inspect an older one. The project picker and the search box
narrow the list, and **Copy link** points back to this Hive. These are the
original pages, not a backup: the job evidence retention setting still
applies. The list reads `GET /api/v1/artifact-reports`, which a remote front
cannot open.

**Finished tasks** reads `GET /api/v1/reports[?project=SLUG][&limit=N]` (newest first,
50 by default, at most 200): each done task with its jobs, and for each job
its landing (`land.merged`, `land.landed` or `land.pr` with the commit,
pull request and verify line), the release tag (`git name-rev --tags` on the
project's checkout), the run's verify line, its artifact files and the
title, summary, status and checks of its `report.json`.

## Words the console uses

One thing has one name on every page, in the sidebar, the page title, the
top bar's breadcrumb and these docs:

- **Merged work** - finished work that merged into a project's default
  branch. A single one is a *merge*; the Insights figure is **Merges**; a
  report says *Merged* or *Not merged*. (The store's events keep their
  names, `land.landed` and `land.merged`.)
- **Reports** - the page of finished tasks with what merged and the evidence.
- **Ask** - the quick-answer panel (⌘J), on its button, in ⌘K and in the
  shortcuts list.
- A project's page and its sub-page read as the Overview's list and the
  picker name them: *Board › Threads*, *Rules and records*,
  *History › Timeline*.
- A task's state is its column on the Tasks board - *Planned*, *In
  progress*, *Asked you*, *Done* - on Sessions too; *Working* is a single
  run's or step's word.

A failed list says what didn't load, why, and what to check, the same way
everywhere: *The task list didn't load (HTTP 502). Check that Hive is
running, then try again.*, with **Try again** beside it. An empty list is a
grey tile with the list's icon, a one-line title and, where there is one,
the button that fills it; the list on **Sessions** says it in one line
under its filters. On **Tasks**, **Phases** with *Every
project* offers the projects to pick from. On **Memory**, **Edit** and
**Forget** are always in sight on each entry.

## What just happened

The live event feed (server-sent events over the store's event log) is on a
project's **History → Timeline**, under **Everything that happened**. The project's **Board** tab lists every thread with its
status, participants, last activity and the questions and claims still open.

## Ask

A quick answer in your own words about a project, or all of them (⌘J / Ctrl-J,
the **Ask** button under Search, or a question typed into ⌘K): *what waits for
me?*, *what is blocked, and on whom?*, *what changed today?*. The panel opens
on the project of the page you are on and switches with a picker. Each answer
is a few sentences that name what it is based on - the posts, records, tasks,
jobs and runs it drew on, listed under **Based on** with links - and a
follow-up keeps the thread; the conversation lives in this browser tab only and
clears when the tab closes. Once Ask has answered, **Take it from here** over
the question box turns the thread into work: **Start a session** (one agent
starts on it now; pick the project or *Let the agent decide*) or **Give as a
task** (the project's lead agent plans it into steps; a task needs a
project). Either asks one thing - what the agent, or the team, should do,
starting from what you had typed in the question box - and sends your words
with the whole Ask conversation under them: each question, each answer and
what it was based on, with a line telling the agent that Ask answered from
what Hive knew at that moment. The panel closes on the new session or task;
the session's first message shows your words with the conversation folded
under them (*From Ask · 2 answers*), and a task has it at the end of its
brief. Asking itself changes nothing: the store gets one `ask`
event (question length, model, how long it took - never the words). The answer
comes from the model `ask.model` names, or the light model, or the main model
when both are empty; **Settings → Harness → Models** has the picker (a fast
model keeps answers under a few seconds), and `hive settings set ask.model
claude-haiku-5.5` is the terminal way. With no model signed in, or when the
model is too slow or fails, the panel says so and shows the matching facts
instead - the same lines the model would have read - so the box always answers.
`hive ask "what is blocked?" --project my-app` is the same from a terminal
(`--all` for every project, `--no-model` for the facts alone, `--json` for the
answer with its sources), and `POST /api/v1/ask` with `{"project": "my-app",
"question": "..."}` serves other tools; `GET /api/v1/ask` tells which model
would answer and whether the provider is signed in.

## Agents

The console has no Agents page. **Runs** lists the agents at
work, a project's **Leads and tools** page shows its lead agents, and **Runs**
lists every run with the agent that made it. The roster itself is in a
terminal: `hive agents` lists each agent with its presence, its last
heartbeat and its last useful output, which are separate, and what it is
doing now: the job it holds, the thread it claimed and the executor it runs
on. An agent counts as online with a heartbeat within `heartbeat.dead_after`
(five minutes by default); an unexpired claim alone does not mean working
now. `hive agents --all` adds the pruned agents: every worker that ever ran
is there, retired the tick its run ended, since workers are not kept idle.
`GET /api/v1/roster` serves the same list to other tools.

## Passkey sign-in through a front

Built as ADR-070 step 5 and kept for a front you run yourself
([ADR-071](decisions/ADR-071-hive-is-an-open-source-tool.md)). Through a **front**, a member uses the same
console as the owner does on `127.0.0.1`, and the front still cannot act for
anyone. Every write (POST, PUT, PATCH, DELETE) that comes through the front
carries the member's **passkey** signature. The brain checks that signature
before it writes anything. A console opened on this machine (`localhost`,
`127.0.0.1`, `::1`) never signs and keeps the same-origin write guard.

There are two pages for this:

- **Passkey** (`/passkey/`): **Sign in with passkey** asks the browser
  (`navigator.credentials.get()`) for one of the team's passkeys. It then
  says whether the brain knows that passkey (the member's name), whether
  the passkey was revoked, or whether the brain has never seen it. After
  sign-in, each write first fetches a one-use nonce from the brain, then
  asks the authenticator to sign, then sends the request with the
  `X-Hive-Nonce` and `X-Hive-Passkey-*` headers. **Sign out** forgets the
  passkey in this browser. Nothing secret is stored there: only the
  credential id and the member's name are kept.
- **Register a passkey** (`/passkey/register/`): the member types their
  member name and makes a passkey on this device. Only ES256 (P-256) keys
  are accepted, because that is the only kind the brain checks. The page
  prints the line for the owner to run on the brain's machine. It registers
  the passkey through the members route on the console's own port:

  ```bash
  curl -sS -X POST http://127.0.0.1:8765/api/v1/members \
    -H 'Content-Type: application/json' -H 'X-Hive-Members: yes' \
    -d '{"credential_id":"...","member":"ana","name":"ana","role":"member","public_key":"..."}'
  ```

  `public_key` is the passkey's SubjectPublicKeyInfo in base64url. The role
  is `member`; change it to `owner` before you run the line to let that
  passkey change settings and members. The private key never leaves the
  member's authenticator, and the front never sees it.

### What the brain checks

The page and the brain share this format. The page's half lives in
`web/hub/src/lib/passkey-state.ts`. The brain's half lives in
`crates/hive-hub/src/remote.rs` and `crates/hive-runner/src/webauthn.rs`.
`web/hub/src/lib/passkey-wire.json` is one signed write in this format.
Two tests use it: the hub's npm test checks that the page makes exactly
those bytes and headers, and hive-hub's
`the_consoles_signed_write_fixture_is_accepted_by_the_brain` checks that
the brain accepts the write. If one side changes and the other does not,
one of the two tests fails.

| Step | Wire |
| --- | --- |
| Nonce | `GET /api/v1/nonce`, answer `{"nonce", "expires_at", "origin", "rp_id"}`. Issued only while `hub.allow_remote` is set; five minutes, spendable once. |
| Bytes signed | `hive-write-v1` `\n` nonce `\n` METHOD, a space, path with query `\n` exact body bytes |
| Challenge | SHA-256 of those bytes, passed to `navigator.credentials.get()` |
| Headers | `X-Hive-Nonce`: the nonce as issued. `X-Hive-Passkey-Credential`, `X-Hive-Passkey-Authenticator`, `X-Hive-Passkey-Client-Data`, `X-Hive-Passkey-Signature`: the assertion's credential id, authenticator data, client data JSON and DER signature, each base64url |
| Registration | `POST /api/v1/members` with `X-Hive-Members: yes` and `{credential_id, member, name, role, public_key}` |
| Refused | a missing header, a reused or made-up nonce, a changed body or path, an unknown or revoked key, a counter that did not move; settings and members need an `owner` |

Uploads and voice recordings are signed over their raw bytes. JSON writes
are signed over the exact string that is sent.

### Owner steps

The pages are code only. The owner sets up the parts that cost money or
need an account. None of these steps can be done by a worker:

1. **Domain.** Pick the address the team will open, for example
   `console.example.com`. Passkeys are tied to that domain (the WebAuthn
   relying party), so a passkey made on one domain does not work on another.
   Pick the domain before members register.
2. **Hosting.** Run a front of your own on that domain over HTTPS; Hive
   ships none. Browsers only offer passkeys on a secure origin. The front
   relays requests to the brain's relay port. It serves this console's
   static export (`web/hub/out/`) and passes `/api/v1/*` through unchanged,
   including the `X-Hive-Nonce` and `X-Hive-Passkey-*` headers and the exact
   request body.
3. **A login of your choice.** Put the login you trust on the front: it
   decides who may reach the front at all. The passkey decides what that
   person may change on the brain.
4. **Turn on remote access on the brain.** `hub.allow_remote` is owner-only
   and empty by default. While it is empty the brain only listens on this
   machine. Set it to the front's address, in **Settings** or with
   `hive settings set hub.allow_remote <origin>`.
5. **Add each member's passkey.** The member opens **Register a passkey**
   through the front and sends the printed line to the owner. The owner runs
   that line on the brain's machine (with `hive hub` on its default port
   8765; change the address in the line otherwise). After that, the member's **Sign in with passkey**
   shows their name, and their writes go through.
