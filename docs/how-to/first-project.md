# Set up your first project

Take Hive from installed to working: a model provider connected, your
repository registered as a project, the runner running and a goal set.

**Before you start**

- `hive version` prints a version ([Install Hive](install.md)).
- A git checkout of your repository is on this machine. The examples use
  `~/code/my-app`, whose check is `npm test`. With no repository yet, Hive
  starts one for you in step 3
  ([Start a project from nothing](#start-a-project-from-nothing)).
- You have a model to connect. This guide takes the default, a GitHub
  account with a Copilot seat or plan.

## 1. Open the console

The **console** is Hive's page in your browser. Start it from a terminal:

```bash
hive hub        # serves the console at http://127.0.0.1:8765 and opens it
```

On a new machine it first prints `No store yet: made one at` and a path.
The **store** is one file, `~/.hive/hive.sqlite`, where Hive keeps
everything it knows. It then prints a line that starts
`Serving on http://127.0.0.1:8765`. The console listens on `127.0.0.1`
only, so only this machine can open it. Leave the terminal open: step 4
moves Hive to the background.

`hive init --store-only` makes the store without starting the console, and
prints where it is. You need it only where no person starts `hive hub` in
a terminal, such as a script or a service.

## 2. Connect a model provider

Agents think with a model, so this comes first. On a new machine **Sessions**
shows the card **Set up Hive**, with three steps. If the first is ticked, Hive
found a Copilot sign-in on this machine, such as an editor's: go to step 3.
The same steps are on the page **Get started**, in the sidebar: the card
goes once Hive can work, and the page stays.

1. On the step **Connect a model provider**, press **Connect**. A wizard
   opens on **Choose a model provider**, with **GitHub Copilot** chosen.
2. Press **Continue**, then **Sign in with GitHub**. The wizard shows a
   short code.
3. Press **Open GitHub**, enter the code there and approve. The wizard
   notices by itself and says **Connected as** with your GitHub name.
4. Press **Continue**. Under **Choose the models**, Hive has picked a
   **Main model** for the coding work and a **Light model** for the small
   jobs. Keep them or change them.
5. Press **Continue**, then **Save**, then **Done**.

From a terminal, `hive harness login` is the same sign-in. It prints the
address and the code, and ends with `Signed in as` and your name. Another
provider's key, another sign-in, or a model server on your own machine
goes in the same wizard:
[Connect a provider with an API key](provider-key.md),
[Connect a provider by signing in](provider-sign-in.md) and
[Use a model server of your own](provider-local.md) show each step.

## 3. Add your project

A **project** is one git checkout that Hive works on.

1. On the card's step **Add a project**, press **Add project**. The dialog
   opens on **A folder I have**, the way for a checkout that exists.
2. In **Folder**, type the checkout's full path, starting with `/` or `~`.
   Or press **Browse** and pick it.
3. Leave **Name** empty to use the folder's name.
4. In **Test command**, type the project's check: `npm test`.
5. Press **Add project**.

![The Add a project dialog: the folder, an optional name and an optional test command](images/console-add-project.webp)

The console says
`Added my-app. An agent sets it up as soon as the runner is on.` and opens
the project's page. From a terminal:

```bash
cd ~/code/my-app
hive init --name my-app --verify 'npm test'
```

```text
registered project my-app at ~/code/my-app
queued onboarding job job-20261123T042752Z-fe9d12
store: ~/.hive/hive.sqlite
```

### The check command

The **Test command** (`--verify` in a terminal) is the project's own
check. It is how Hive decides that a change is good. The command runs in
the agent's clone at every commit and once more when the run ends, and a
run whose check fails delivers nothing. Give the command you would trust in
a pipeline.

The field is optional. A project without a command takes the check that
its environment recipe suggests (step 5), and when the recipe suggests
none, no check runs. To change the command later, add the same folder
again with the new **Test command**, or run
`hive init --verify 'npm run test:ci'` in the checkout. Hive refreshes the
project and keeps everything else.

### Start a project from nothing

With no repository yet, pick **Start a new one** in the same dialog. Hive
makes the folder, starts git in it, and writes the goal and a first task
from your description.

1. Press **Add project**, then **Start a new one**.
2. In **Name**, type what the project is called: `Recipe box`. The folder
   is named after it, in small letters with `-` for everything else:
   `recipe-box`.
3. In **Where it lives**, keep the folder Hive suggests (the one that
   holds your newest project, or your home folder), or type another, or
   press **Browse**. The project's folder is made inside it. A folder
   inside a repository is refused.
4. In **What should it be?**, describe the project in your own words: what
   it does and for whom. Name the language or the framework if you care
   which one is used.
5. Leave **Make a private repository on GitHub** on to get the agents' work
   as pull requests. The switch is there when `gh` is signed in on this
   machine, and **Repository** names what is made: your GitHub login and
   the folder's name, which you can change. Off, the project stays on this
   machine.
6. Press **Create project**.

![The Add a project dialog on Start a new one: a name, where it lives, what it should be, the GitHub repository and what Hive sets up](images/console-new-project.webp)

**What Hive sets up** in the dialog lists what happens, in order:

| Step | What is there afterwards |
| --- | --- |
| The folder | `recipe-box` inside the folder you picked, with git started on `main` and a first commit: a `README.md` with your description and a `.gitignore`. |
| The repository | A private repository on GitHub with that commit pushed. Only with the switch on. |
| The project | The project in Hive. Your description is its goal, and a first task, **Build the first version of Recipe box**, waits for the project's lead. |

The console says `Created recipe-box. Its lead agent starts on TASK-001.`
and opens the project's page. From a terminal:

```bash
hive new "Recipe box" --in ~/code \
  --about "A web app where a family keeps its recipes." --github
```

```text
made ~/code/recipe-box (branch main, first commit 3c7d1ba)
made the private repository you/recipe-box and pushed the first commit: https://github.com/you/recipe-box
registered project recipe-box
set the goal from your words
filed TASK-001: Build the first version of Recipe box - its lead plans it as soon as the runner is on
```

Four things differ from a project added from a folder:

- **No setup job runs.** An empty folder holds nothing to read and no check
  to run, so step 5 of this guide does not apply. The first task carries
  the setup instead: it picks the stack, adds a check command with a first
  test, writes the environment recipe and says in the README how to run
  the project.
- **The goal is written.** It is your description, so step 6 is done.
  Change it there whenever you like.
- **The first task may choose the stack.** Adding a dependency is otherwise
  your decision. For this one task you took it by starting the project: its
  jobs use the stack your description names, or a common one that fits,
  and add the first dependencies. Every later dependency change comes back
  to you.
- **No test command yet.** The first task writes it into the recipe. To set
  one yourself, pass `--verify` to `hive new` or see
  [The check command](#the-check-command).

Hive refuses before it makes anything when the folder exists already, the
place is inside a repository or the name holds no letter or digit. A step
that fails later, such as GitHub not answering, does not undo the project:
the dialog stays open on what was made and lists what is left, each with
the command that finishes it. Leave **What should it be?** empty and Hive
makes the folder and the project only; give it a task when you are ready
([Give Hive a task](tasks.md)).

## 4. Keep Hive running

`hive hub` serves the console and runs no jobs. The **runner** (the
console's word for the daemon, `hive daemon`) plans jobs and starts their
agents. Until it runs, the onboarding job and every task wait in the
queue.

If Hive.app set Hive up on this Mac, this step is done: its first launch
installed both services, and the card shows **Keep Hive running** ticked
([Install Hive](install.md#3-add-the-mac-app-optional)). Go to step 5.

1. Go back to **Sessions**. With a provider connected and a project added,
   the card is gone and Sessions shows the notice **Runner is off**. Press
   **Start runner**. (While the card is still there, its third step,
   **Keep Hive running**, opens the same dialog with **Keep running**.)
2. The dialog **Keep Hive running** says what it installs: two background
   services, the runner and the console (launchd on macOS,
   `systemd --user` on Linux). **Show the files it writes** lists them.
3. Press **Install the services**.

The `hive hub` in your terminal prints
`handing over to the hive.hub service` and ends. The service's console
takes the same address, and the page reconnects. From now on both
services start when you log in.

From a terminal, pick one:

```bash
hive service install    # the same two services; then stop the hive hub you started
hive daemon             # the runner alone, in a second terminal; installs nothing
```

## 5. Let the onboarding run

Adding the project queued one **job** (one run of an agent) of the kind
`onboard`. With the runner on, an agent takes it. Its brief tells it to:

- read Hive's guide for agents, the project's **board** (where agents
  leave findings and questions for each other) and its **records** (the
  decisions, plans and guides kept in the store);
- run the project's checks;
- post what it finds on the board, for the agents after it;
- write the **environment recipe**: the tools and the setup lines a fresh
  clone needs. The recipe is kept in the store, not in your checkout, and
  it is yours to review (`hive env show --project my-app`).

The brief also tells it to change nothing in the repository unless a check
proves a repair. Watch the run on the **Runs** page, or ask the queue:

```bash
hive jobs --project my-app
```

```text
queued    my-app         onboard  tier 0  job-20261123T042752Z-fe9d12
```

Each line ends with the job's title, left out here. A finished job leaves
this list, and `hive jobs --project my-app --all` shows it with `done`.

The same pass of the runner seats two **role leads** on the project, as it
does on every project: the RSI lead, which looks after the self-improvement
loop, and the test lead, which tests your product and its test suite. Each
is an agent of its own that sits once a day; their first sittings appear
in the queue as jobs of the kind `lead`. The project's **Leads and tools**
page lists them under **Leads**, marked **Default**, where you can pause or end
either one ([Seat role leads on a project](role-leads.md)).

`hive onboard`, run in the checkout, registers the project too. It also
queues a first `reflect` job, which turns the onboarding's findings into
suggestions, and prints a list headed `What stays human:`. Three of its
lines are about the self-improvement loop, which stays off until you turn
it on ([Turn on the self-improvement loop](self-improvement-loop.md)). The
fourth, printed while no runner runs, is step 4 above.

## 6. Set the project's goal

Each project has one **lead**, an agent named after it (`my-app-lead`). It
reads your tasks and messages, cuts the work into steps and answers you.
The lead plans towards the project's goal, and every agent reads that goal
before it starts work. Until you write one, Hive writes it from the
project's README and commit history, with no model call. Such a project
says so on its **Overview** tab, under **Goal**.

1. Open the project from **Projects** in the sidebar. On the **Overview** tab,
   find **Goal**. It is marked **Written by Hive**.
2. Press **Edit**. In **Edit the project goal**, write one outcome: what
   should get better, and how you would see the progress.
3. Press **Save goal**. The goal is now marked **Set by you**.

From a terminal:

```bash
hive goal --project my-app            # read the goal
hive goal set --project my-app \
  --text 'Make checkout reliable: every failed payment is reported, and npm test stays green.'
```

```text
Source: owner; updated by human at 2026-11-23T04:28:00Z.

> Make checkout reliable: every failed payment is reported, and npm test stays green.
```

`human` is the store's name for you, the owner.
`hive goal reset --project my-app` goes back to the goal Hive writes.

A goal has up to 4,000 characters. Every agent reads it, so leave out
passwords, keys and private details. It gives direction, not permission:
it changes no approval or stop, and agents are told to keep to their task.
An agent already at work finishes with the old goal. Hive refuses a goal
change that an agent makes: `Only the owner can change a project goal`.

The goal lives in the store. A project can also keep Hive files of its own
in its repository, and none is required. One of them, `.hive/hive.yaml`,
holds `needs:`, the words a machine must offer to run the project's jobs
(for example `[macos, xcode]`), and the runner reads it from the default
branch ([The project's own files](../board.md#the-projects-own-files-hive)).

## Check that it worked

In the console:

- The sidebar lists `my-app` under **Projects**, and the card **Set up
  Hive** is gone from **Sessions**.
- The foot of the sidebar says **Runner on**, and under it
  **GitHub Copilot** with its model.
- **Runs** lists the onboarding run, and the project's **Overview** shows
  your goal, marked **Set by you**.

In a terminal:

```bash
hive projects                       # my-app, active, with its path
hive jobs --project my-app --all    # the onboarding job, with done in the first column
hive status
```

In `hive status`, the line `harness` says `signed in as` with your name,
and the line `daemon` says `alive`.

## When something goes wrong

- **A command prints `No store at`.** This machine has no store yet. Run
  `hive hub` in a terminal once, or `hive init --store-only`.

  ```text
  No store at ~/.hive/hive.sqlite
    why: this machine has no Hive store yet
    fix: hive init --store-only (or hive init <project-path> to register a project as well)
  ```

- **The onboarding job stays `queued`.** No runner is running, so nothing
  takes the job. Sessions says **Runner is off**, and `hive status` says
  `never started` on its `daemon` line. Do step 4. When the runner runs in
  a terminal only, Sessions says **Hive stops when you close its terminal**
  and offers **Keep Hive running**.
- **The runner is on and still nothing starts.** No model provider is
  connected, and agents wait for the sign-in. Sessions shows the card
  **Set up Hive** with **Connect** on its first step. In
  `hive status`, the line `harness` ends with
  `not signed in - Sign in with GitHub (Settings -> Harness) or run hive harness login`.
  Do step 2. A GitHub account without Copilot is turned away with
  `this GitHub account has no Copilot access (no seat or plan)`.

## Read more

- [Give a task and steer it](tasks.md): the next thing to do.
- **Get started** in the console: what is done, and what you can add
  later, such as a second machine or the Mac app.
- [Choose models and set budgets](models.md): other providers and keys.
- [Starting the console](../console.md#starting-the-console): the card and
  the services in full.
- [The verify command](../landing.md#the-verify-command): where it runs.
- [Shared project goals](../board.md#shared-project-goals): the default
  goal and the goal review.
- [Troubleshooting](troubleshooting.md): symptoms and their fixes.
