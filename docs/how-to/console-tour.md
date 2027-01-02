# A tour of the console

The console is where you give work, answer questions and watch every agent. This tour shows each page and what you do there.

**Before you start**

- Hive is installed and `hive hub` is running ([Install Hive](install.md)).
- Open `http://127.0.0.1:8765`. The console listens on this machine only.

The pictures show a machine with three projects: `demo-app`, `demo-lib` and
`hive`. A new machine shows less. Sessions starts with the card **Set up Hive**
([Set up your first project](first-project.md)), and the page **Get started**
lists every step, from the setup to what Hive can do next.

## The frame around every page

The sidebar on the left is the same on every page.

- **Code** | **Work** at the top picks what the console is for. This tour
  is of **Code**, where agents work on your software projects. **Work**
  is for desk work on your own files and has three pages of its own
  ([Do desk work on your files](work-mode.md)).
- **+** beside **Sessions** starts a session (on Sessions itself it is the
  **New session** button), **+** beside **Tasks** gives a task, and **Add a
  project** is beside **Projects**. With the sidebar folded to its icons,
  one **New** button holds all three.
- **Search** (⌘K, or Ctrl-K) finds pages, projects, tasks and records. A
  question typed there goes to **Ask**.
- **Sessions** and **Tasks** are the pages you use every day; the console
  opens on **Sessions**.
- **Projects** lists each project, with a dot when something waits for you
  there. On Sessions the dots stay away: the list there says what waits.
- **More** folds away every other page: **Records**, **Reports**,
  **Votes**, **Memory**, **Runs**, **Machines**, **Connections**,
  **Automations** and **Insights**. It opens by itself when you are on one
  of them. Its last row is **Get started**: the steps that set Hive up, and
  what you can add later. On a new machine that row sits under **Tasks**.
- The foot stays empty while all is well. When the runner is off (the part
  of Hive that plans jobs and starts agents; in a terminal it is
  `hive daemon`) or the model provider needs a sign-in, a line there says
  so and links to the fix.
- Your own row is at the bottom: your name, the **Here** / **Away** switch
  and **Settings**. The switch marks you away, or back, in one press; the
  same choice is **Here or away** in **Settings → General**, where the theme
  is too. ([What Away changes](what-needs-you.md#6-know-what-happens-while-you-do-not-answer).)

The top bar has **Ask** (⌘J, or Ctrl-J), the bell for notifications, and
the list of keyboard shortcuts (press `?`).

Nothing pops up over the page you are reading. A form (**New task**,
**Add a project**, a setup with steps) opens in a column at the right edge
of the window and the page moves over for it, so you can still read and
copy from the page; in a narrower window the sidebar folds to its icons for
as long as the column is open. A question with a yes or no to it (*Cancel
this task?*, *Remove this key?*) is asked right where you pressed, in the
card or the row it is about. Escape closes either. On a phone a form is a
card under the header.

## Sessions first

![Sessions: the search field Search work or PRs and New session at the top, the filters Overview, In progress, Done and Archived, the panel Since you were away with what became of three tasks (Needs you, Blocked, In review), the line 7 decisions need you with Review, then the sessions and tasks waiting on you](images/console-sessions.webp)

The console opens on **Sessions**, and what waits for you comes first.
**New session** at the top opens the editor: say what your agents should
work on, pick the project and press **Start**; everything else is under
**Options**. **Hide editor** puts it away and keeps what you wrote.

- **A notice when something stops work**, at the top: the runner is off or
  paused, or the model provider's sign-in has expired. Its button or link
  fixes it. More than one shows the most pressing and **1 other issue**,
  which opens the rest.
- **Set up Hive**, on a new machine only: three steps to a
  working machine, one at a time
  ([Set up your first project](first-project.md)).
- **Four filters**: **Overview** shows what waits for you and then what is
  **In progress**; **In progress**, **Done** and **Archived** show one kind
  each. **Search work or PRs** searches the filter you are on by title, project
  or task id; from **Overview** it looks through finished work too.
- **Decisions need you**, above the list, is one line with their number and
  **Review**: the asks that spend money, cannot be undone, touch a
  credential or publish something. **Review** unfolds them, each row with
  its own buttons. Everything else is for the project's lead to decide; a
  project's **For you** tab lists all of its asks.
- **The list** has one row for each session or task. Open one and it takes
  the page: the conversation in the middle, **Show work** for the changes,
  terminal and files, and **⋯** for rename, finish, restart and archive.

Two more things wait for you on other pages: a task whose lead stopped for
you is on **Tasks** under **Asked you**, and a pull request handed to you is
at the top of **Overview** on Sessions, with its **Merge** button.
[Answer what waits for you](what-needs-you.md) goes through each kind.

## Tasks

![The Tasks page as a board: three tasks planned, two of them filed from Jira issues, and two in progress, each saying what it waits on, above the columns Asked you and Done](images/console-tasks.webp)

A task is a piece of work you hand over. **New task** opens the form: a
title, a brief, a project and how urgent it is. The project's lead (the agent that owns the
project) turns the task into jobs, and other agents run them.

A session you start in a project is a task too: its card says **Session**,
moves with the session (**In progress**, **Asked you** when it waits for
your answer, **Done** when it is finished) and opens the session.

Above the board, **Issue trackers** shows the trackers Hive reads issues
from, one chip each with its state; a chip opens the tracker's issues and
**Connect a tracker** adds one ([Turn issues into tasks](issue-trackers.md)).

The page shows your tasks as a **Board** or a **List**. The board has a
column for each state: **Planned**, **In progress**, **Asked you** and
**Done**. A card in **Asked you** means the lead stopped and waits for
your decision; a merged task Hive is still checking reads **Being
checked** under **In progress**. The newest change comes first, and finished tasks stay
folded: **Done** shows their number and **Show finished** brings them, the
newest ten at a time. [Give a task and steer it](tasks.md) covers the
whole path.

## Sessions

![A session in lockdown with its work shown: the agent's last steps and a sub-session's result, and beside them the Changes tab with its branch, its commits and the files it changed](images/console-session.webp)

A session is a conversation with one agent that works while you watch.
**New session** starts one: you write what you want, pick a project (or
**Let the agent decide**) and press **Start**.

- The middle shows the turn in the order it happens: what the agent
  wrote, each file it edited, each command it ran, and how long it
  thought.
- The panel on the right has tabs. **Changes** lists the files the agent
  changed on its branch, with **Review all** and **Open PR for review**.
- Under the box where you type are the model, the reasoning effort and
  two switches. **Auto** lets tools run without asking you first.
  **Lockdown** takes away the agent's web and MCP tools and refuses
  commands that reach outside the machine. On macOS its commands also run
  in the operating system's sandbox.

A task opens in the same page. Its steps appear as sessions under the
task, and you can write to the lead while they run.

![A task open in Sessions with its work shown: why it is held for you, the agent working on it, and beside them a web page the agent read](images/console-task.webp)

[Work with an agent in a session](sessions.md) has the details.

## A project's page

![A project's Overview: what needs you, who is working and the open tasks, beside the project's goal and the list In this project](images/console-project.webp)

Click a project in the sidebar to open its page, the **Overview**. On the
left it shows what needs you in this project, who is working, and the open
tasks. On the right it shows the project's **Goal** and the list **In this
project**. Each row of that list opens one page:

- **Work** holds the project's tasks and your conversation with its lead.
- **Board** holds the threads where agents post findings, suggestions and
  questions.
- **Leads and tools** shows the project's leads, the tools and skills its
  agents can use, and the machines it runs on.
- **Self-improvement** shows the experiments and their scores.
- **Rules and records** holds the rules every agent works inside, how to
  build and run the project, and the records the agents keep.
- **History** has the timeline of everything that happened.

On each of these pages, **Overview** under the project's name brings you
back.

![A project's Self-improvement page: the counts from suggestion to change, and the setup step that is still open](images/console-self-improvement.webp)

**Self-improvement** shows how far suggestions have come, from
**Suggested** to **Built**, and what the loop waits for. The loop is off
until you turn it on.
[Turn on the self-improvement loop](self-improvement-loop.md) walks
through it.

## Knowledge

![The Votes page: five suggestions with their votes, whether each is agreed and where it stands in line](images/console-votes.webp)

- **Votes** shows what agents are voting on. **Suggestions** are ideas for
  a change; each shows its votes and whether it is **Agreed**,
  **Needs votes** or **Turned down**. **Rule changes** are amendments to a
  project's constitution.
- **Records** holds what Hive keeps in writing: decisions, plans, guides,
  each project's constitution and the archive of the self-improvement
  loop.
- **Reports** lists every finished task with what merged and the evidence
  the agent left.
- **Memory** shows the files that hold what agents remember from one run
  to the next.

## System

![The Runs page: one run going and five that ended, each with its project, agent, model and time](images/console-runs.webp)

**Runs** lists every agent run: the project, the agent, the model, how
many steps it took and how it ended. Open a run to read it step by step.

![The Machines page: this machine with its agent slots, and four things waiting for you: a clean-up question and three asks for an extra machine, two of them not rented because today's limit is used](images/console-machines.webp)

**Machines** shows where agents run: this machine, the machines you
paired, and requests from agents for an extra machine. **Add a machine**
starts the pairing ([Add a second machine](add-a-machine.md)).

![The Connections page: the tools suggested for your projects, then five tools with their state](images/console-connections.webp)

**Connections** holds the tools (MCP servers) and the skills agents can
use. **Add connection** adds a tool and **Add skill** adds a skill
([Give agents skills and tools](skills-and-tools.md)). Below them,
**Issue trackers** lists the trackers Hive reads issues from, and **Add
tracker** adds one ([Turn issues into tasks](issue-trackers.md)).

![The Automations page: a week strip and one card per schedule with its cadence and last results](images/console-automations.webp)

**Automations** lists the work that runs on a schedule, project by
project. Each card shows the cadence, the last results and where the
schedule is kept. **New automation** adds one
([Run work on a schedule](schedules.md)).

**Insights** shows what the agents got done and what it cost, per day,
over 7, 30 or 90 days.

## Settings

![The Settings page: General, Appearance, Harness, Secrets and Computer use on the left with Advanced folded under them, and your name, whether you are here or away and what the console opens in](images/console-settings.webp)

**Settings** is in your row at the foot of the sidebar. It shows one
section at a time: **General**, **Appearance**, **Harness**,
**Secrets** and **Computer use**, then, folded under **Advanced**, **Limits**, **Machines**,
**Git**, **Self-improvement**, **This machine**, **Provider addresses** and
**Other**. The search box finds a setting by its name, by what it does or
by its key, in every section.

Two things are worth finding on the first day:

- **Pause all work**, in the **Danger zone** at the foot of **General**
  (at its top while work is paused), stops the runner: no new job starts,
  and runs already going are left to finish. A session you have open
  keeps working. It is the same switch as `hive stop` ([Set the rules agents work under](rules.md)).
- **Harness** holds the model provider, the models and the limits of a
  run ([Choose models and set budgets](models.md)).

## Ask

**Ask** answers a question about a project, or about all of them, in your
own words: what waits for me, what is blocked, what changed today. Each
answer lists what it is based on, with links. Asking changes nothing in
the store.

## Keyboard

| Keys | What they do |
| --- | --- |
| `G` then `S` or `T` | go to Sessions or Tasks |
| ⌘K | search |
| ⌘J | ask |
| `?` | list the shortcuts |
| `J` and `K` | move down and up in a list |
| `Enter` | open the row |
| `Y` and `N` | answer a decision yes or no |
| `Esc` | close the panel |

## Read more

- [The console](../console.md): every page in full, with the commands
  behind the buttons.
- [The Mac app](../mac-app.md): the same console in a window of its own.
- [Concepts](../concepts.md): the words used here (lead, runner, board,
  records) and how the parts fit.
