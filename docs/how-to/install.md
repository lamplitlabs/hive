# Install Hive

Put `hive` on your machine, see that it runs and open its console. Then, on
a Mac, add the app if you want it: it is optional.

Hive is one program, `hive`. The runner that starts agents, the console you
look at and the store that keeps everything are all inside it, so it is the
one thing you must install. **Hive.app**, for the Mac, is extra: the same
console in a window of its own. This guide installs `hive` first, in the way
that suits your machine, and the app after it.

**Before you start**

- macOS or Linux, on an arm64 or x86_64 processor. On Windows, Hive runs
  inside WSL, the Linux that Windows runs ([On Windows](#on-windows)).
- A terminal.
- Nothing else for the install itself. To do work, Hive later needs a model
  and, to deliver pull requests, `git` and the GitHub CLI (`gh`):
  [Set up your first project](first-project.md) is where those come in.

## 1. Install `hive`

There are four ways, and every one gives you the same program. Take one.
You do not need two.

| Way | Use it when | A newer version later |
| --- | --- | --- |
| [The install line](#the-install-line) | You are on macOS, Linux or WSL and have no reason to pick another. This is the one most people want. | `hive update` |
| [Homebrew](#homebrew) | You keep your programs in Homebrew and want it to keep this one too. | `brew upgrade hivefleet` |
| [A release archive, by hand](#a-release-archive-by-hand) | You want to download the file and check it yourself, or the machine may not run a script from the web. | `hive update` |
| [From source](#from-source) | No release runs on your machine (a Linux with musl, such as Alpine, a Linux too old for the release, another processor), or you want to build what you can read. | the same line again |

Two cases that are not a fifth way:

- **On Windows** you first get WSL, then take any way above inside it
  ([On Windows](#on-windows)).
- **On a Mac, with no terminal at all**, the app can install `hive` for
  you and keep it running. Go straight to
  [step 3](#3-add-the-mac-app-optional).

A second machine that only takes work from your Hive runs another, smaller
program, `hive-hand`. That is a different job with its own guide:
[Add a second machine](add-a-machine.md).

### The install line

```bash
curl -fsSL https://hivefleet.dev/install.sh | sh
```

It finds the release for your machine, checks the download against the
release's checksums, runs the program once to see that it starts, and puts
it at `~/.hive/bin/hive`. It never asks for `sudo` and never edits your
shell profile. It ends like this:

```text
Downloading hive v0.1.17 for aarch64-apple-darwin
The archive matches its SHA-256 in SHA256SUMS
Installed hive v0.1.17 at /Users/you/.hive/bin/hive

/Users/you/.hive/bin is not on your PATH. Add this line to your shell profile,
then open a new terminal:

  export PATH="$HOME/.hive/bin:$PATH"
```

Do what it says: [step 2](#2-check-it-and-open-the-console) has the line
for your shell.

Things you can change:

```bash
curl -fsSL https://hivefleet.dev/install.sh | sh -s -- --version v0.1.16   # that release, not the latest
curl -fsSL https://hivefleet.dev/install.sh | sh -s -- --dir ~/bin         # another folder
curl -fsSL https://hivefleet.dev/install.sh | sh -s -- --service         # also start the console for good
wget -qO- https://hivefleet.dev/install.sh | sh                            # a machine with wget and no curl
```

The script is [`scripts/install.sh`](../../scripts/install.sh) in the
repository, and the site serves the same file. To read it before you run
it, end the line with `| less` in place of `| sh`.
[Installing](../release.md#installing) says what it does, step by step.

### Homebrew

```bash
brew install lamplitlabs/tap/hivefleet
```

The formula is called `hivefleet` because Homebrew has another `hive`. The
program it installs is still `hive`, and Homebrew puts it on your `PATH`
itself, so you can skip the `PATH` line in step 2. It works on macOS, on
Linux and inside WSL.

Homebrew owns the file it installed. A newer version comes with
`brew upgrade hivefleet`; `hive update` names that command and installs
nothing. [Homebrew](../release.md#homebrew) has the rest.

### A release archive, by hand

Each release carries one archive for each kind of machine and one file of
checksums, `SHA256SUMS`. Find your machine with `uname -sm`:

| `uname -sm` prints | Your target |
| --- | --- |
| `Darwin arm64` | `aarch64-apple-darwin` |
| `Darwin x86_64` | `x86_64-apple-darwin` |
| `Linux x86_64` | `x86_64-unknown-linux-gnu` |
| `Linux aarch64` | `aarch64-unknown-linux-gnu` |

Then download, check, unpack and put the program in place:

```bash
target=aarch64-apple-darwin      # yours, from the table
latest=https://github.com/lamplitlabs/hive/releases/latest/download
curl -fsSLO "$latest/SHA256SUMS"
archive=$(grep -o "hive-v[^ ]*-$target\.tar\.gz" SHA256SUMS)
curl -fsSLO "$latest/$archive"
shasum -a 256 -c SHA256SUMS --ignore-missing    # on Linux: sha256sum -c SHA256SUMS --ignore-missing
tar -xzf "$archive"
mkdir -p ~/.hive/bin && install -m 755 "${archive%.tar.gz}/hive" ~/.hive/bin/hive
```

The check must print the archive's name and `OK`, for example
`hive-v0.1.17-aarch64-apple-darwin.tar.gz: OK`. If it does not, stop and
download again.

The same files are on the
[latest release](https://github.com/lamplitlabs/hive/releases/latest) page,
if you would rather click. On a Mac, first clear the mark macOS puts on
what a browser downloads, or the program will not start. In the folder you
downloaded to:

```bash
xattr -dr com.apple.quarantine hive-v*    # the archive, and its folder if the browser unpacked it
```

### From source

You need Rust 1.95 or newer and Node.js 22 or newer. Node.js is there
because the build makes the console and puts it inside the program.

```bash
cargo install --git https://github.com/lamplitlabs/hive --locked --root ~/.hive hive
```

It builds the newest commit of the repository and puts the program at
`~/.hive/bin/hive`, the place the install line uses. On a 12-core Mac the
build took four minutes. Run the same line again later and it builds what
is newest then; when nothing is newer it says the package is installed
already.

A build from source names itself by its commit, not by a release:
`hive version` prints something like
`v0.1.18-0.20261204034526-a3d8bcc13dbb+dirty`. That is expected.

### On Windows

Hive does not run on Windows itself yet. It runs inside WSL. Get WSL once,
in PowerShell opened as administrator, and restart when it asks:

```powershell
wsl --install
```

Then open the Linux it set up (**Ubuntu** in the Start menu) and take any
way above in it. The install line is the usual choice. The console opens in
your Windows browser at the same address.
[Run Hive on Windows](windows.md) has every step, and how to keep Hive
running after the window is closed.

### On a server

A Linux server is a Linux machine: the install line and the archive work
there over SSH as they do on a laptop. One thing differs. The console
listens on the server's own `127.0.0.1` and on nothing else, so you reach it
through an SSH tunnel from your own machine:

```bash
ssh -L 8765:127.0.0.1:8765 you@your-server    # then open http://127.0.0.1:8765 here
```

The services that keep Hive running (the card's third step, in step 2)
belong to your user and run under its `systemd`. On a server, `systemd`
stops a user's services when that user logs out, unless lingering is on for
the user
([loginctl](https://www.freedesktop.org/software/systemd/man/latest/loginctl.html)):

```bash
loginctl enable-linger    # keep your services running after you log out, and start them at boot
```

Some systems ask for `sudo loginctl enable-linger "$USER"` instead. While
lingering is off, `hive service install` and `hive service status` end with a
line that says so and names both commands; Hive never runs them itself.

The repository also holds a Dockerfile and scripts for a brain in a
container (`deploy/`). You build that image yourself, it runs without your
projects' code, and it is not finished:
[A brain on a server of your own](../security.md#a-brain-on-a-server-of-your-own-deploy)
says what it does and what it cannot do yet.

## 2. Check it and open the console

Put `~/.hive/bin` on your `PATH`, so that typing `hive` finds the program.
With Homebrew, skip this: it is done.

```bash
echo 'export PATH="$HOME/.hive/bin:$PATH"' >> ~/.zshrc     # zsh, the shell of a Mac
echo 'export PATH="$HOME/.hive/bin:$PATH"' >> ~/.bashrc    # bash, the shell of most Linux systems
```

Run the one for your shell (`echo $SHELL` says which), then open a new
terminal and check:

```bash
hive version     # prints the version, such as v0.1.17
```

Now open the console. If you installed with `--service`, it is already
running as a service of your user: open `http://127.0.0.1:8765` and skip
`hive hub`.

```bash
hive hub
```

The first time, it makes the store and says so in a line that starts
`No store yet: made one at`, with the path of the file. Then it prints a
line that starts `Serving on http://127.0.0.1:8765` and opens the console
in your browser. It keeps running until you press Ctrl-C.

The page says **Welcome to Hive** and shows the card **Set up Hive** with
three steps: **Connect a model provider**, **Add a project** and **Keep
Hive running**.

![The console on a machine Hive was just installed on: Welcome to Hive, and the card Set up Hive with its three steps, none done yet](images/console-first-run.webp)

Hive is installed. [Set up your first project](first-project.md) takes
those three steps with you.

Only this computer can reach that address. `hive hub` serves the console
and nothing more; the third step of the card is what starts the runner and
keeps both going after you close the terminal.

## 3. Add the Mac app (optional)

You can stop after step 2: the app is extra. It shows the same console in
a window of its own, with a Dock icon and Mac notifications, and it needs
macOS 13.3 or later. It is one file for Apple silicon and Intel:

**[Download Hive.dmg](https://github.com/lamplitlabs/hive/releases/latest/download/Hive.dmg)**

1. Open `Hive.dmg` and drag **Hive** onto **Applications**.
2. Open Hive from Applications.

What happens next depends on the Mac:

- **`hive` is installed already** (steps 1 and 2). The app finds it and
  opens its console. It never replaces a `hive` that is there.
- **There is no `hive` on this Mac.** The first screen is **Welcome to
  Hive**, and it names what its one button puts on the Mac. Choose **Set up
  Hive on this Mac**. The app then:

  1. copies the `hive` it carries to `~/.hive/bin/hive`;
  2. makes the store;
  3. adds one line to your shell's profile (`~/.zprofile` for zsh), so a
     new terminal window finds `hive` when you type it;
  4. installs the two background services, the runner and the console, as
     `hive service install` does;
  5. shows the console.

  That is steps 1 and 2 done for you, and **Keep Hive running**, the third
  step of the console's card, with them: the card shows it ticked. From
  then on Hive starts when you log in and goes on when you quit the app.
  Two steps are left on the card, **Connect a model provider** and **Add a
  project**.

  The app leaves alone what is there already. It adds no line when a
  terminal finds `hive`, and it installs no service over one of Hive's
  that this Mac has. When it leaves a step, one line at the foot of the
  window says so for a few seconds, and the step is in the menu bar for
  later: **Hive**, **Keep Hive Running…** or **Hive**, **Add hive to the
  Terminal…**. To undo the two, run `hive service uninstall` and delete
  the line the app added to the profile, under the comment
  `# Added by Hive.app`.

Each release's app carries that release's `hive`. After the first launch
the two keep current separately: the app looks for a newer app when it
starts and once an hour after that, says *Hive.app … is available* and
offers **Update and restart** (also under **Hive**, **Update and Restart
Hive.app…**), and `hive` updates as step 4 says. Before the app restarts
it says what happens to the work in progress: sessions of the console it
started are put on hold and carry on by themselves, and runs are the
runner's and are not touched.

[The Mac app](../mac-app.md) has the rest: its menus, its settings and
joining a Hive that runs on another machine.

## 4. Keep it current, or remove it

How you installed `hive` decides how you update it and how you take it
away:

| Installed with | A newer version | Remove the program |
| --- | --- | --- |
| The install line, or an archive | **Update and restart** in the console, or `hive update` | `rm ~/.hive/bin/hive` |
| Homebrew | `brew upgrade hivefleet` | `brew uninstall hivefleet` |
| Source | the `cargo install` line again | `cargo uninstall --root ~/.hive hive` |
| The Mac app (the app itself) | **Hive**, **Update and Restart Hive.app…** | quit it and move it to the Trash |

Hive looks for a newer release when it starts and once an hour, and the
console says when one is out. `hive update --check` says the same in a
terminal and installs nothing. Before you remove the program, run `hive service uninstall`, so
that nothing tries to start it again. Removing the program, or the app,
leaves your data where it is, under `~/.hive`.
[Keep Hive running, updated and backed up](operations.md) covers updates in
full and, under **Remove Hive**, everything else there is to take away.

## Check that it worked

- `hive version` prints a version.
- `command -v hive` prints where the program is: `~/.hive/bin/hive`, or a
  path under Homebrew's folder.
- `hive hub` prints a line that starts `Serving on http://127.0.0.1:8765`,
  and that address shows the console.

## When something goes wrong

- **`hive: command not found`.** The program is installed and your shell
  does not look in its folder. Do the `PATH` line of step 2 and open a new
  terminal. `~/.hive/bin/hive version` runs it meanwhile.
- **The install line says there is no release for this machine, or that
  this Linux uses musl.** Releases are built for macOS and for Linux with
  glibc, on arm64 and x86_64. [Build from source](#from-source).
- **On Linux, the install line says that `hive` does not start on this
  machine, so nothing was installed.** The usual reason is a glibc older
  than the release needs. A release promises to run on glibc 2.36 and
  newer, which Debian 12 and Ubuntu 24.04 have.
  [Build from source](#from-source).
- **On a Mac, a `hive` from an archive does not start, and the terminal
  prints `Killed: 9`.** A browser downloaded the archive. macOS marks what
  a browser downloads, the mark passes to the program when you unpack, and
  macOS stops a marked program it has not checked. In the folder you
  downloaded to, clear the mark with
  `xattr -dr com.apple.quarantine hive-v*`, then install the program again.
  The install line and `curl` leave no mark.
- **In Git Bash on Windows, the install line stops and names WSL.** Git
  Bash is a Windows shell, and Hive needs the Linux
  ([On Windows](#on-windows)).
- **`hive version` prints an older version than you just installed.** Two
  copies are on this machine, and the shell runs the first it finds.
  `type -a hive` lists them in that order. Remove the one you do not want
  (step 4).
- **`The hub could not listen`.** Another program holds port 8765, often a
  console that already runs. [Troubleshooting](troubleshooting.md#the-hub-could-not-listen)
  has the fix.
- **macOS will not open the app because it cannot check it.** Apple has not
  checked that release; its notes on GitHub say whether it has. Open
  **System Settings**, **Privacy & Security**, and choose **Open Anyway**.

## Read more

- [Set up your first project](first-project.md): the guide to follow next.
- [Releases and `hive update`](../release.md): what a release carries,
  what the install line does, the systems each release is tried on.
- [The Mac app](../mac-app.md): everything about Hive.app.
- [Run Hive on Windows](windows.md): WSL from the first step.
- [Keep Hive running, updated and backed up](operations.md): services,
  updates, backups and removing Hive.
