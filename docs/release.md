# Releases and `hive update`

How a machine gets Hive, and a newer Hive after that: by installing a
published release (the **release** channel, this page), or by rebuilding
from the brain project's checkout (the **source** channel,
[self-update](runner.md#services-and-self-update)).

Hive is released as a tagged version `vX.Y.Z`. Each release is a public
download at <https://github.com/lamplitlabs/hive/releases>, with prebuilt
programs for macOS and Linux: `hive`, and `hive-hand`, the small program
another machine runs to take work from your Hive
([machines.md](machines.md#the-hand)). A release also carries the Mac app,
`Hive.dmg` ([The Mac app](#the-mac-app)).

## Installing

To install Hive, follow [Install Hive](how-to/install.md): it has every
way to get `hive`, what each prints, and the Mac app after that. This
section is the reference for the installer behind the first of those ways.

```bash
curl -fsSL https://hivefleet.dev/install.sh | sh      # macOS, Linux and WSL; installs ~/.hive/bin/hive
```

then

```bash
export PATH="$HOME/.hive/bin:$PATH"    # add to your shell profile
hive version
hive hub                               # the console, at http://127.0.0.1:8765
```

The first `hive hub` on a machine makes the store, `~/.hive/hive.sqlite`,
and says so in one line. `hive init --store-only` makes one without
starting the console, for a service or a script.

With Homebrew the line is `brew install lamplitlabs/tap/hivefleet`
([Homebrew](#homebrew), below). On a Mac there is also the app,
[`Hive.dmg`](https://github.com/lamplitlabs/hive/releases/latest/download/Hive.dmg),
which brings the same `hive` with it ([mac-app.md](mac-app.md)). The rest
of this section is about the installer.

The script is `scripts/install.sh` in the repository, and the site serves
the same file. To read it before you run it, end the line with `| less`
in place of `| sh`. It never runs `sudo` and never edits a shell profile.
The same file can be taken straight from the repository, for when the site
cannot be reached:

```bash
curl -fsSL https://raw.githubusercontent.com/lamplitlabs/hive/main/scripts/install.sh | sh
```

What it does, in order:

1. **Finds the machine.** macOS or Linux, on arm64 or x86_64
   ([the targets](#the-targets)). The Linux that WSL runs on Windows is a
   Linux here. On anything else it names the machine, prints the line that
   builds Hive from source and stops. A Linux whose C library is musl
   (Alpine, for one) is told that the release is built for glibc. A Windows
   shell that is not WSL (Git Bash, MSYS, Cygwin) is told that Hive runs
   inside WSL, with the two lines that get it there ([Windows](#windows)).
2. **Finds the release.** The latest one, or the one you name. It reads
   the release's `SHA256SUMS` first, and that file names the release's
   archives. So it makes no call to the GitHub API, and GitHub's hourly
   limit on API calls from one address does not stop an install.
3. **Downloads and checks.** It downloads the archive for the machine with
   `curl` (or `wget` where there is no `curl`) into a temporary directory,
   and compares the archive's SHA-256 with its line in `SHA256SUMS`, using
   `sha256sum` or `shasum`. A digest that differs stops it. So does a
   machine with neither tool: nothing is installed unchecked. With only
   BusyBox's `wget` to download with it stops before it downloads anything,
   because that `wget` does not check a server's certificate.
4. **Tries the program.** It writes the program beside the place it will
   go and runs it once (`hive version`). A program that does not start on
   this machine is removed again, and the script says why: on Linux the
   usual reason is an older glibc than the release is built for. On macOS
   it first signs `hive` on your machine the way `hive update` does, with
   no certificate, so macOS does not ask about your folders again after an
   upgrade ([runner.md](runner.md#macos-folder-access)).
5. **Puts it in place.** `~/.hive/bin/hive`, mode 755, moved there in one
   step, so an older `hive` stays whole until the new one takes its place.
   The temporary directory is removed when the script ends, and a run that
   fails leaves nothing behind.
6. **Says what is next.** Where the program is, whether that directory is
   on your `PATH` (with the line to add when it is not), and the command
   to run: `hive hub`.
7. **With `--service`, starts the console for good.** Only when you give
   the option; a script piped from the web starts nothing unasked. It runs
   the program it just installed by its full path: `hive init --store-only`
   when the hive home (`HIVE_HOME`, else `~/.hive`) holds no store yet, then
   `hive service install`, and prints what each said. In place of `hive hub`
   the one thing left is to open `http://127.0.0.1:8765`. The `PATH` line is
   still printed, for typing `hive` later. When a console answered at that
   address before (a `hive hub` in a terminal, or the services of an
   earlier install) it says so and goes on. When either command fails
   (no `systemd` user session, `launchctl` refuses), `hive` stays
   installed, the script prints what the command said and the line to run
   by hand, and it ends with status 0.

Options go after `sh -s --` when the script is piped, or after the file
name (`sh install.sh --hand`):

| Option | Variable | What it does |
| --- | --- | --- |
| `--hand` | | installs `hive-hand` in `~/.hive-hand/bin`, and not `hive` |
| `--version TAG` | `HIVE_VERSION` | installs the release `TAG` (`v0.2.0`), and not the latest one |
| `--dir DIR` | `HIVE_INSTALL_DIR` for `hive`, `HIVE_HAND_INSTALL_DIR` for `hive-hand` | installs into `DIR` |
| `--service` | | after installing `hive`, makes the store when there is none and runs `hive service install`, so the console runs at `http://127.0.0.1:8765` ([step 7](#installing)); refused with `--hand` |
| `--help` | | prints the options |
| | `HIVE_RELEASE_BASE` | reads releases from another address than `https://github.com/lamplitlabs/hive/releases`: a mirror, or with `curl` a folder (`file:///...`), laid out as below |

```sh
curl -fsSL https://hivefleet.dev/install.sh | sh -s -- --version v0.2.0
curl -fsSL https://hivefleet.dev/install.sh | sh -s -- --hand
curl -fsSL https://hivefleet.dev/install.sh | sh -s -- --service
```

Give `HIVE_VERSION` to that one command (`... | HIVE_VERSION=v0.2.0 sh`)
and do not export it: a build from source reads the same variable to stamp
the binary. `HIVE_INSTALL_OS` and `HIVE_INSTALL_ARCH` stand in for what
`uname` says, and `HIVE_INSTALL_CONSOLE` for the address `--service` looks
at and prints; the installer's own test uses them.

Under `HIVE_RELEASE_BASE` the script reads three addresses:
`latest/download/SHA256SUMS` for the latest release, and for a release
`TAG`, `download/TAG/SHA256SUMS` and `download/TAG/<archive>`.

**What the check proves.** The archive you got is the one the release
lists: a download that was damaged, cut short or swapped on the way is
refused. It does not prove who built the release, because the checksums
come from the same place as the archive, and a release carries no
signature of its maker.

**Upgrading.** Run the same line again, or use [`hive update`](#hive-update).
Hive's services (`hive service install`) notice the new program on disk
and restart on it by themselves: the runner once its runs in flight have
ended or been put on hold, the console once no conversation is at work
([`hive update`](#hive-update) has the details, and
[runner.md](runner.md#services-and-self-update) the services). A `hive hub`
you started by hand keeps running the old program until you start it
again. To go back to an older release, run the line with `--version` and
its tag.

**Hearing about new releases.** Hive looks for a newer release by
itself: when it starts, and once an hour after that. It reads the
project's own releases,
`https://api.github.com/repos/lamplitlabs/hive/releases/latest`
([below](#where-releases-are-found-updatelatest_url)), downloads nothing
else and sends nothing about you. When a release is out, `hive version`
says so and the console shows it above every page, with **Update and
restart** ([The console](#the-console)). To stop the look:

```sh
hive settings set update.latest_url off
```

`hive update` installs a release on a machine that follows the release
channel ([the two channels](#the-two-channels-updatechannel)).
[`daemon.self_update release`](#daemonself_update-release-a-machine-without-source)
has the runner install each release with nobody asking; that one waits
until you have set `update.latest_url` yourself.

The test of the installer is `scripts/tests/install-test.sh`. It makes up
a release of stub programs in a temporary directory, runs the installer
against it with a home of its own, and needs no network.

### The targets

| Machine | Target |
| --- | --- |
| macOS on Apple silicon | `aarch64-apple-darwin` |
| macOS on Intel | `x86_64-apple-darwin` |
| Linux on x86_64 | `x86_64-unknown-linux-gnu` |
| Linux on arm64 | `aarch64-unknown-linux-gnu` |

The Linux programs are built on Debian 12, and the release workflow fails
when one of them asks for a glibc newer than 2.36. So they run on Debian
12, on Ubuntu 24.04 and on anything with a glibc that new or newer. That
number is what a release promises, and a build may ask for less: the
workflow prints what each binary asks for, and the installer does not read
the version, it tries the program, so a somewhat older Linux where the
program starts is not turned away. On a Linux where it does not start, on
a Linux with another C library, and on any other processor, build from
source:

```bash
cargo install --git https://github.com/lamplitlabs/hive --locked --root ~/.hive hive   # from source: Rust 1.95+, Node.js 22+
```

The macOS programs are not notarized. Gatekeeper does not check a program
that `curl` downloads and the installer copies, but Finder may refuse one
that a browser downloaded (`xattr -d com.apple.quarantine hive` clears
that).

### Where a release is tried

On 24 November 2026 the install line was run for v0.1.6 on each system
below, on GitHub's machines, and what it installed was tried with
`scripts/tests/smoke-installed.sh`: the program starts, it makes a store
and reads it, and its console answers.

| System | Processor | How |
| --- | --- | --- |
| macOS 26, macOS 15 | arm64 and x86_64 | the install line; Homebrew |
| Ubuntu 26.04, 24.04, 22.04 | x86_64 and arm64 | the install line; Homebrew on 24.04 |
| Debian 13 and 12, Fedora, Rocky Linux 9, Amazon Linux 2023, Arch, openSUSE Tumbleweed | x86_64 | the install line, in a container |
| Windows Server 2025 with WSL 2: Ubuntu 24.04, Ubuntu 22.04, Debian 13 | x86_64 | the install line inside the Linux, typed there, in PowerShell and in the old command prompt; the console asked from Windows; the services, on Ubuntu 24.04 and Debian 13; Homebrew inside Ubuntu 24.04 |

v0.1.6 asks for glibc 2.34, which is why it starts on Rocky Linux 9 (2.34)
and Ubuntu 22.04 (2.35), below the 2.36 a release promises. It was told no,
as it should be, on Ubuntu 20.04 (glibc 2.31), AlmaLinux 8 (2.28) and
Alpine (musl). Amazon Linux's container image has no `tar`, which the
installer asks for by name.

The workflow `.github/workflows/install-check.yml` asks the same of the
latest release every Monday, of a pull request that changes the installer,
and when it is started by hand: the install line on macOS and Linux, in
containers of the other Linux systems, through Homebrew, and inside WSL
with the services and the console asked from Windows. It reads no secret.
It leaves out macOS 15 on Apple silicon, where GitHub often has no machine
to give and then cancels the job: the release workflow starts the program
on that system for every release, on the machine that builds it.

To try an installed `hive` on your own machine the same way:

```sh
sh scripts/tests/smoke-installed.sh              # ~/.hive/bin/hive
sh scripts/tests/smoke-installed.sh "$(command -v hive)"
```

It gives the program a home of its own in a temporary directory, so your
Hive is not read and not changed, and it calls no model.

### `hive-hand`

```sh
curl -fsSL https://hivefleet.dev/install.sh | sh -s -- --hand
```

puts `hive-hand` in `~/.hive-hand/bin`, checked the same way. The machine
then joins your Hive with the line the console shows under **Machines**,
**Add a machine**, **Run one command on it**, **Get a join code**
([machines.md](machines.md#enrolling-a-hand)):

```sh
hive-hand join --brain URL CODE
```

That line enrols the machine and then stays connected, so it does not
return by itself. `hive-hand dial` is for every later start.

### Homebrew

```bash
brew install lamplitlabs/tap/hivefleet   # with Homebrew, on macOS, Linux and WSL; installs hive
```

and on a machine that only takes work from your Hive:

```sh
brew install lamplitlabs/tap/hivefleet-hand
```

The formula is called `hivefleet`, after the site, because Homebrew's own
list already has a formula named `hive` (Apache Hive). The program it
installs is `hive` all the same, so the formula says it conflicts with
that one. The name is given in full, tap and all, the first time: that is
how Homebrew is told that you trust this one formula of a tap that is not
its own.

Homebrew downloads the archive the installer would take, for macOS or
Linux on arm64 or x86_64 (the Linux inside WSL is one), and checks it
against the SHA-256 written in the
formula. That digest is the archive's line in the release's `SHA256SUMS`,
so the check proves what the installer's check proves and no more
([above](#installing)). Nothing is built on your machine. Homebrew puts
`hive` on your `PATH` itself, so what is left is:

```sh
hive version
hive hub                               # the console, at http://127.0.0.1:8765
```

**Upgrading** is `brew upgrade hivefleet`. Homebrew owns the file, so Hive
never writes over it: `hive update` names that command and installs
nothing, the console's banner shows the command and no **Update and
restart** button, and `daemon.self_update` installs nothing
([A hive a package manager installed](#a-hive-a-package-manager-installed)).
`hive update --check` still says whether a release is out. Hive's services
pick an upgrade up by themselves, as they do after `hive update`:
`hive service install` starts them by the path Homebrew keeps the same from
one version to the next, `$(brew --prefix)/opt/hivefleet/bin/hive`, and
they watch that path for the new program.

**On macOS** the installer signs `hive` so that macOS keeps its answer
about your folders across upgrades
([runner.md](runner.md#macos-folder-access)). A `hive` from Homebrew is
left as Homebrew wrote it, and every version is a new file in a new place.
So macOS may ask again, after an upgrade, about a project that lives under
Desktop, Documents or Downloads.

**On Linux**, Homebrew 7.0 can end an install with
`lamplitlabs/tap/hivefleet-hand: Broken pipe`. Run the same line again. On
GitHub's x86_64 machines this happened to the second formula installed
from the tap in one session, ten times in thirteen, and never to the
first. The second try went through each time, six of six. It did not
happen with `HOMEBREW_GITHUB_API_TOKEN` set (four of four), on arm64
(three of three) or on macOS. The formula is not what fails: whichever of
the two is installed first goes in, and the other is the one that stops.

### Checking a download by hand

Every release has one `SHA256SUMS` file beside its archives. To do by
hand what the installer does:

```sh
tag=v0.2.0
target=aarch64-apple-darwin
files=https://github.com/lamplitlabs/hive/releases/download/$tag
curl -fsSLO "$files/hive-$tag-$target.tar.gz"
curl -fsSLO "$files/SHA256SUMS"
shasum -a 256 -c SHA256SUMS --ignore-missing    # on Linux: sha256sum -c SHA256SUMS --ignore-missing
tar -xzf "hive-$tag-$target.tar.gz"
mkdir -p ~/.hive/bin && install -m 755 "hive-$tag-$target/hive" ~/.hive/bin/hive
hive version
```

The check prints `hive-v0.2.0-aarch64-apple-darwin.tar.gz: OK` and fails
when the digest differs. `--ignore-missing` passes over the lines of the
archives you did not download. For `hive-hand` the archive is
`hand-$tag-$target.tar.gz` and the program inside it `hive-hand`. The
Mac app is checked the same way: download `Hive.dmg` beside `SHA256SUMS`
and the same line prints `Hive.dmg: OK`. Once `hive` is installed,
`hive update` (below) takes over.

## How a release is cut

```text
┌────────────────────────────────┐
│ cut-release.yml: the version,  │
│ a commit on main, the tag      │
└──────────────┬─────────────────┘
               │ starts release.yml for the tag
               ↓
┌────────────────────────────────┐ the macOS archives ┌────────────────┐
│ build: hive and hive-hand      │ ─────────────────→ │ app: Hive.dmg, │
│ for the four targets           │                    │ release.sh     │
└──────────────┬─────────────────┘                    └────────┬───────┘
               │ eight archives                       Hive.dmg │
               ↓                                               ↓
┌──────────────────────────────────────────────────────────────────────┐
│ publish: SHA256SUMS, a try with install.sh, the two formulae         │
│ written, the release on GitHub with its ten files                    │
└──────────────┬───────────────────────────────────────────────────────┘
               │ the formulae
               ↓
┌──────────────────────────────────────────────────────────────────────┐
│ tap: the formulae pushed to the Homebrew tap (HOMEBREW_TAP_TOKEN)    │
└──────────────┬───────────────────────────────────────────────────────┘
               │
               ↓
┌──────────────────────────────────────────────────────────────────────┐
│ check: release-check.sh reads what was published, and the tap        │
└──────────────────────────────────────────────────────────────────────┘
```

What one release holds, and what is not part of it:

| Part | Where it ends up | The job that makes it |
| --- | --- | --- |
| `hive-<tag>-<target>.tar.gz`, one for each of the four targets | the GitHub Release | `build` |
| `hand-<tag>-<target>.tar.gz`, one for each of the four targets | the GitHub Release | `build` |
| `Hive.dmg`, [the Mac app](#the-mac-app) | the GitHub Release | `app` |
| `SHA256SUMS`, one line for each of the nine files above | the GitHub Release | `publish` |
| `hivefleet.rb` and `hivefleet-hand.rb`, the Homebrew formulae | [the tap](#the-homebrew-tap), `lamplitlabs/homebrew-tap` | `publish` writes them, `tap` pushes them |
| The brain's container image | not part of a release: it is built by hand on the server, with `deploy/brain.sh build VERSION` ([security.md](security.md#a-brain-on-a-server-of-your-own-deploy)) | |
| The site, hivefleet.dev, and the `install.sh` it serves | not part of a release: `deploy-site.yml` deploys it on a push to `main` that changes the site, the docs or the installer | |

The last job, `check`, reads all of a release back
([Checking a release](#checking-a-release)).

Two workflows in `.github/workflows/`:

- **cut-release.yml** decides the version, writes it into `Cargo.toml`
  (`[workspace.package] version`), `Cargo.lock` and `web/hub/package.json`,
  commits `release: vX.Y.Z` on `main`, tags it and pushes. It runs every night
  at 03:00 UTC and does nothing when `main` has not moved since the last
  release tag. Run it by hand from the Actions tab (**Run workflow**) for a
  release now, picking `patch`, `minor` or `major`. The nightly run bumps the
  patch unless a pull request merged since the last tag carries the label
  `release: minor` or `release: major`. It looks only at merge commits, so
  the label counts on a pull request merged with a merge commit and not on
  one that was squashed or rebased.
- **release.yml** runs when a `vX.Y.Z` tag is pushed (cut-release starts it
  explicitly, since a push made with the workflow token starts no workflow on
  its own). For each of the four targets its job `build` builds `hive`
  with the console embedded, checks that the binary reports the tag in
  `hive version` and that the console is in it, builds `hive-hand`, checks
  that it carries none of the brain's brief text
  (`scripts/check-hand-deps.sh`), and packs each program in an archive of
  its own. The job `app` builds `Hive.dmg` around the macOS programs of
  those archives ([The Mac app](#the-mac-app)). The job `publish` then
  makes sure all eight archives and `Hive.dmg` are there, writes one
  `SHA256SUMS`, installs both programs from those files with
  `scripts/install.sh`, checks the ten files the way the last job will
  (`scripts/release-check.sh`), writes the two Homebrew formulae from the
  same `SHA256SUMS` (`scripts/brew-formula.sh`), and publishes a GitHub
  Release with the archives, `Hive.dmg`, `SHA256SUMS` and notes. The notes
  say how to install, whether Apple has checked the app, and which commits
  came since the previous tag. The job `tap` pushes the formulae to
  [the Homebrew tap](#the-homebrew-tap). The last job, `check`, downloads
  what was published and reads the tap
  ([Checking a release](#checking-a-release)): a run is green only when
  the release is whole.

What a release carries:

| Asset | Holds | Targets |
| --- | --- | --- |
| `hive-<tag>-<target>.tar.gz` | `hive-<tag>-<target>/hive` | [the four](#the-targets) |
| `hand-<tag>-<target>.tar.gz` | `hand-<tag>-<target>/hive-hand` | the same four |
| `Hive.dmg` | `Hive.app`, and a link to Applications to drag it onto | macOS, Apple silicon and Intel in one |
| `SHA256SUMS` | one `sha256sum` line for each archive above, and one for `Hive.dmg` | |

- **Only hive's archives start with `hive`.** When `hive update` finds no
  archive under the exact name, it takes the one asset that starts with
  `hive` and names its target, so no other asset may. That is why the
  Homebrew formulae are not assets: `hivefleet.rb` would be one.
  `Hive.dmg` starts with a capital and is no archive, so it is never taken
  for one, and the installer passes over its line in `SHA256SUMS`
  (`scripts/tests/install-test.sh` has the case).
- **Linux is built inside Debian 12**, natively on each architecture, on
  GitHub's `ubuntu-24.04` and `ubuntu-24.04-arm` runners in the
  `rust:1.95-bookworm` image. A binary linked against a newer C library
  than the one it finds does not start, and Debian 12 is also what the
  image in `deploy/` runs. A step fails the build when a binary asks for
  more than glibc 2.36; the installer names the same number when a
  program does not start on a Linux.
- **macOS** is built on the `macos-15` (Apple silicon) and
  `macos-15-intel` runners, and the app on `macos-26`. GitHub often has
  no `macos-15` Apple silicon machine to give, and a job that gets none
  within fifteen minutes is cancelled; the app is built for macOS 13.3
  and newer whichever macOS builds it.
- **A release goes out whole.** When one target does not build, or the
  app does not, nothing is published: no release lacks an archive the
  installer would ask for, or the `Hive.dmg` the site links to. When the
  cause has passed (GitHub had no runner to give, Apple's notary service
  did not answer), build the tag again, as below.
- **Rights.** To build and publish, the workflow needs no secret but its
  own token, and only the job that publishes may write to the repository.
  The other secrets are optional. Only the tap job reads
  `HOMEBREW_TAP_TOKEN`, which gives access to the tap repository alone.
  Only the app job reads the five `MACOS_` secrets
  ([The Mac app](#the-mac-app)).
- Releases cut before this workflow built Linux carry `hive` for macOS
  only. The installer says so when you ask one of them for another
  target.

By hand, a release is a tag:

```sh
git checkout main && git pull
git tag -a v0.2.0 -m "Hive v0.2.0" && git push origin v0.2.0
```

A tag you push yourself starts release.yml. To build a tag again, after a
run that failed for example, start it from the Actions tab or with
`gh workflow run release.yml -f tag=v0.2.0`. Two runs for one tag take
turns. A run for a release that is already published puts every file in
place of the one that is there. It leaves the notes as they are when
they already say of the app what is true of the one just built
(notarized, or not). Otherwise it writes the notes again, and what was
written into them by hand is lost.

A tag cut before a release carried the Mac app cannot be built again this
way. Its tree has no `apps/macos/scripts/release.sh`, so the job `app`
fails, says so, and nothing is published. The release that is there stays
as it is.

The version a binary prints comes from `crates/hive/build.rs`: an exact
release tag at HEAD gives `vX.Y.Z`; a later commit on `main` gives
`vX.Y.(Z+1)-0.<stamp>-<rev>`, which the update check and `hive version`
treat as newer than `vX.Y.Z` and older than the next release. The release
`vX.Y.Z` such a build follows is the nearest release tag the checkout
reaches or the version in `Cargo.toml`, whichever is higher. cut-release
writes that version in the commit it tags, so a checkout without the newer
tags still stamps its builds past the release they contain. The daemon
fetches a project's upstream with `--no-tags`, and one checkout held no tag
after `v0.1.6`: its build six commits past `v0.1.8` called itself
`v0.1.7-0.<stamp>-<rev>`, and `hive update --check` offered it `v0.1.8`.
Only a tag at HEAD makes a build read as the release itself: built at the
release commit without that tag, it reads as `vX.Y.(Z+1)-0.<stamp>-<rev>`
too. A tag at HEAD that is lower than the version in `Cargo.toml` is not
the version either: it counts as one more older tag, so no build is stamped
older than the version in `Cargo.toml`. Squashing `main` to a new root
orphans the release tags, and the version in `Cargo.toml` alone then gives
the base; `v0.0.0-<stamp>-<rev>` is left for a tree whose `Cargo.toml` names
no plain `X.Y.Z` either.

### The Mac app

Every release carries `Hive.dmg`: a disk image with `Hive.app`
([mac-app.md](mac-app.md)) for Apple silicon and Intel in one, for macOS
13.3 and newer. The file has no version in its name, so one address
always gives the newest app, and the site and the console link to it:

```text
https://github.com/lamplitlabs/hive/releases/latest/download/Hive.dmg
```

The app of one release is at
`https://github.com/lamplitlabs/hive/releases/download/vX.Y.Z/Hive.dmg`.
`SHA256SUMS` lists `Hive.dmg` beside the archives. The image is about
49 MB.

The app carries the `hive` and the `hive-hand` of its own release, under
`Contents/Helpers`. A Mac that has no Hive gets that `hive` from the app
([First launch](mac-app.md#first-launch)), the same program the installer
would bring, and `hive update` keeps it current from then on.

**How the app keeps itself current.** Hive.app looks for a newer app on its
own, apart from hive: at launch and once an hour while it runs, the same
timing as hive's look, it reads the latest release's `SHA256SUMS` and
compares the `Hive.dmg` release with its own version. A newer one is said
once, in the console's words (*Hive.app 0.2.0 is available*, **Update and
restart**), and installs only on the owner's yes, after a dialog that says
what happens to the work in progress: sessions of a console the app started
are put on hold and carried on by themselves under the new app's console; a
service's console and the runner's runs are not touched.
**Hive > Check for App Updates Automatically** turns the look off. The
details, and what the install checks, are in [Keeping the app
current](mac-app.md#keeping-the-app-current).

**What the job does.** The job `app` of `release.yml` runs on GitHub's
`macos-26` runner, after the four `build` jobs. It takes the four macOS
archives that run just made and calls one script:

```sh
apps/macos/scripts/release.sh --tag v0.2.0 --archives DIR --out DIR
```

The script:

1. stops unless `DIR` holds `hive-<tag>-<target>.tar.gz` and
   `hand-<tag>-<target>.tar.gz` for `aarch64-apple-darwin` and
   `x86_64-apple-darwin`;
2. unpacks them and stops unless `hive version` prints exactly the tag.
   A build past the tag prints a longer version, so an app never carries
   the `hive` of another release;
3. joins the two `hive` programs into one for both processors, and the
   two `hive-hand` programs likewise (`lipo -create`);
4. builds the app with `apps/macos/scripts/build.sh --universal --dmg`.
   The app's version is the tag's (`APP_VERSION`), not the one in
   `Cargo.toml`, so the two cannot disagree. The same step lays out the
   window the image opens: the app, an arrow and Applications
   ([The disk image's window](mac-app.md#the-disk-images-window));
5. opens the disk image it made and checks what a person gets. The window
   is laid out, picture included (`dmglayout --check --need-picture`: the
   image's `.DS_Store` is byte for byte the layout, and `.background.tiff`
   is there). The app inside: `hive` and `hive-hand` are there, they and
   the app each hold `arm64` and `x86_64`, the icon and the console's fonts
   are there, the signature is whole (`codesign --verify --deep --strict`),
   the app says the tag's version, and its `hive` still prints the tag;
6. leaves `Hive.dmg` in the `--out` folder.

A release without its app is not published. When the job fails for a
reason that has passed, build the tag again
([How a release is cut](#how-a-release-is-cut)).

`.github/workflows/mac-app-check.yml` runs on a pull request that changes
`apps/macos`, the console's fonts or that workflow. It runs the app's
tests, builds the app, and then runs `release.sh` with the macOS archives
of the newest published release, on the same kind of runner. A change
that breaks the app there is seen before a release depends on it. It
signs ad hoc: signing with a certificate and notarizing are tried by a
release alone. What a release does when Apple is slow, or says no, is
tried there all the same: the check runs `release.sh` twice more with a
stand-in for Apple's notary service
(`scripts/tests/mac-notarize-test.sh --release`), which sends nothing.

**Signed, or not.** macOS opens a downloaded app without complaint only
when the app is signed with a Developer ID Application certificate and
Apple has checked it (notarized). The job does both when these five
Actions secrets are set:

| Secret | What it holds |
| --- | --- |
| `MACOS_CERTIFICATE_P12` | the Developer ID Application certificate with its private key, a `.p12` file in base64 |
| `MACOS_CERTIFICATE_PASSWORD` | the password of that `.p12` file |
| `MACOS_NOTARY_KEY` | an App Store Connect API key: the text of its `.p8` file |
| `MACOS_NOTARY_KEY_ID` | the id of that key |
| `MACOS_NOTARY_ISSUER` | the issuer id of that key |

- **With all five**, the job puts the certificate in a keychain it makes
  for itself and removes at its end, signs the app and the disk image,
  sends the image to Apple and waits up to 2 hours for the answer
  (`NOTARY_TIMEOUT`), and attaches Apple's ticket to the image. The job
  fails when the certificate is no Developer ID Application certificate,
  when Apple turns the image down, or when Apple has not answered by
  then, and says which
  ([When Apple does not answer](#when-apple-does-not-answer)). The
  release notes then say that the app is signed with a Developer ID and
  notarized.
- **With none**, the job says so in a notice and signs ad hoc: a
  signature with no certificate behind it. The release goes out all the
  same. macOS will not open that app the first time. Whoever downloads it
  opens it once, closes the message, and chooses **Open Anyway** under
  **System Settings**, **Privacy & Security**. Right-click and **Open**
  no longer does this since macOS 15. The release notes say all of this.
- **With some of the five**, the job fails and names the ones that are
  missing. A release that was meant to be notarized does not go out as
  one that is not.

The notes of a release say which of the two its `Hive.dmg` is, from what
the job did. On a Mac,
`sh scripts/release-check.sh vX.Y.Z` says it too, from the file itself
([Checking a release](#checking-a-release)).

**From an app that is not notarized to one that is.** These steps are
done once, by whoever holds the Apple developer account:

1. **Join the Apple Developer Program**, if the account is not in it.
   Developer ID certificates are for its members.
2. **Make a Developer ID Application certificate.** Apple lets only the
   Account Holder of a team make one
   ([Signing Mac software with Developer ID](https://developer.apple.com/developer-id/)).
   In Xcode: **Settings**, **Accounts**, pick the team, **Manage
   Certificates**, the **+** button, **Developer ID Application**. Or on
   the web, under **Certificates, Identifiers & Profiles** of the
   developer account. It must be this kind. An *Apple Distribution* or
   *Apple Development* certificate, which is what Xcode makes for the App
   Store, cannot sign an app that people download, and the job refuses
   one. To see what a Mac holds:

   ```sh
   security find-identity -v -p codesigning
   ```

3. **Export it as a `.p12` file.** In Keychain Access, under **My
   Certificates** in the login keychain, select the certificate, then
   **File**, **Export Items**, and the format **Personal Information
   Exchange (.p12)**. Give it a password: that is
   `MACOS_CERTIFICATE_PASSWORD`. The file holds the private key. Whoever
   has it and the password can sign as you, so keep it nowhere else.
4. **Make an App Store Connect API key** for the notary service. In
   App Store Connect: **Users and Access**, **Integrations**, **Team
   Keys**, and generate a key
   ([Creating API keys](https://developer.apple.com/documentation/appstoreconnectapi/creating-api-keys-for-app-store-connect-api)).
   It must be a team key: the job gives the issuer id, and Apple's tool
   refuses that for an individual key. Apple's pages do not say which
   role notarizing needs. Pick Developer first: a key that may not
   notarize fails the job `app`, with Apple's own words in its log, and
   a key with the Admin role is then the one to try. Download the file
   `AuthKey_<key id>.p8`: Apple offers it once. Note the key's **Key ID**
   and the **Issuer ID**, which the same page shows.
5. **Set the five secrets** in the Hive repository. Each command reads
   the value from the file, or asks for it, so none of them lands in the
   shell's history:

   ```sh
   base64 -i Certificates.p12 | gh secret set MACOS_CERTIFICATE_P12 --repo lamplitlabs/hive
   gh secret set MACOS_CERTIFICATE_PASSWORD --repo lamplitlabs/hive
   gh secret set MACOS_NOTARY_KEY --repo lamplitlabs/hive < AuthKey_XXXXXXXXXX.p8
   gh secret set MACOS_NOTARY_KEY_ID --repo lamplitlabs/hive
   gh secret set MACOS_NOTARY_ISSUER --repo lamplitlabs/hive
   ```

   Or in the browser: **Settings**, **Secrets and variables**,
   **Actions**, **New repository secret**.
6. **Cut a release**, or build the newest tag again
   (`gh workflow run release.yml -f tag=vX.Y.Z`). The job `app` prints
   `Signing as Developer ID Application: …`, and the release notes say
   that the app is notarized. When the job fails with **Apple has not
   answered**, the five secrets are right and Apple is slow:
   [When Apple does not answer](#when-apple-does-not-answer).
7. **Check it** on a Mac:

   ```sh
   sh scripts/release-check.sh --notarized vX.Y.Z
   ```

   It fails unless Apple's ticket is on the published `Hive.dmg`.

The certificate has an end date, which Keychain Access shows. A release
cut after that day fails in the job `app`, and the answer is a new
certificate under the same two secret names.

**By hand.** The same script builds the same app on any Mac with Xcode,
from the archives of a published release:

```sh
gh release download v0.2.0 --repo lamplitlabs/hive --pattern '*apple-darwin*' --dir /tmp/hive-archives
apps/macos/scripts/release.sh --tag v0.2.0 --archives /tmp/hive-archives --out /tmp/hive-app
```

It builds in `apps/macos/build`, runs no `cargo`, and prints the path of
`Hive.dmg`. Without a certificate the app is signed ad hoc. With one in
the keychain, and a notary profile saved with
`xcrun notarytool store-credentials`, the same line signs and notarizes:

```sh
SIGN_IDENTITY="Developer ID Application: Name (TEAMID)" NOTARY_PROFILE=hive \
  apps/macos/scripts/release.sh --tag v0.2.0 --archives /tmp/hive-archives --out /tmp/hive-app
```

On Apple silicon the script asks the Intel `hive` for its version too,
which needs Rosetta. Without Rosetta it says that it could not ask, and
goes on with the answer of the other one.

### When Apple does not answer

The job sends the signed disk image to Apple's notary service and waits
up to 2 hours for the answer. Apple's documentation says the check
usually takes less than an hour. When the wait ends with no answer, the
job fails, the release is not published, and the run's page says **Apple
has not answered**.

Apple has then said neither yes nor no about the app, and the five
secrets work. The certificate signed the app, and Apple took the image
with the notary key: a key Apple does not know is refused before
anything is sent. Apple goes on checking the image without the job.

`apps/macos/scripts/notarize.sh` does this step, and tells three endings
apart. `build.sh` and `release.sh` end the way it does:

| It ends with | What happened | What to do |
| --- | --- | --- |
| 0 | Apple accepted the image, and its ticket is attached | nothing |
| 75 | Apple took the image and had not answered when the wait ended | build the tag again later |
| 1 | Apple turned the image down, and its reasons are printed | change what the reasons name, then cut a release |
| 1 | the image did not reach Apple, and `notarytool` says why | read its lines: a `MACOS_NOTARY_KEY`, `MACOS_NOTARY_KEY_ID` or `MACOS_NOTARY_ISSUER` that Apple does not know is refused here |

After a 75, the message on the run's page names the id Apple knows the
image by. Whoever holds the notary key can ask Apple how that image
stands, and see every image the account has sent:

```sh
xcrun notarytool info <id> --key AuthKey_XXXXXXXXXX.p8 --key-id <key id> --issuer <issuer id>
xcrun notarytool history --key AuthKey_XXXXXXXXXX.p8 --key-id <key id> --issuer <issuer id>
```

`In Progress` means Apple is still checking. Once `info` shows an answer,
Apple is answering again, and that is a good time to build the tag again
(`gh workflow run release.yml -f tag=vX.Y.Z`). The new run sends its own
image and waits for its own answer: the ticket of the first image is of
no use to it.

The first run that signed with a certificate, for `v0.1.15` on 2026-12-02,
ended this way. A release waited 30 minutes then, and the wait is 2 hours
since. Why Apple took longer that day is not known. Apple's status page
(<https://developer.apple.com/system-status/>, **Developer ID Notary
Service**) showed no fault that morning. On Apple's developer forums,
people with a new Developer ID write that their first images stayed
`In Progress` for more than a day
([one such thread](https://developer.apple.com/forums/thread/821552),
[another](https://developer.apple.com/forums/thread/821976)).

A nightly release that ends this way is not published either. Its tag
stays, with no release behind it, until it is built again: the next
night's run cuts a new version only when `main` has moved since, and
leaves the tag that failed as it is
([The release check](#the-release-check) says when a tag has no
release). The newest published release stays the one people get.

### The release check

A check automation, `.hive/automations/release-current.sh`, tells when a
release went out broken or not at all. Every six hours the runner reads,
with no login, the latest release (its `SHA256SUMS`, the four `hive` and
four `hand` archives, and `Hive.dmg`, which `release.yml` publishes
([The Mac app](#the-mac-app))), the
two formulae in the Homebrew tap, which must name that release, and this
repository's `main`: a tag no release was published for, or commits more
than 36 hours newer than the latest release tag, is a nightly release that
was not cut or not built. A new tag gets a grace period first:
`release.yml` can take about 2.5 hours to build one when Apple's notary
service is slow, so while the tag's commit is younger than 3 hours
(`RELEASE_GRACE_HOURS`) the check prints an `ok` line saying the release
may still be building and when the tag counts as not published, and is
not red for it.

The online check reads GitHub's public tags with `jq` and compares each
candidate's commit SHA (the peeled tag, not the tag object) with remote
`main`. It skips tags on other branches. It never runs `git fetch` or
changes local refs, so a missing local tag cannot trigger a new cut.

After the grace period, the check matches `release.yml` runs to the cut
commit. A queued or running build gets time to finish. If GitHub cannot
answer, or a manual run might be rebuilding that tag, the check reports
uncertainty rather than recommending a second build. For a confirmed
publication failure, the owner can rebuild the **existing tag** with
`gh workflow run release.yml -f tag=vX.Y.Z`. Do not cut another version.

A local `HIVE_RELEASE_BASE` folder selects local Git history and skips
GitHub's tag and workflow lookups. Point `HIVE_TAP_BASE` at a local tap
folder too for a fully offline check. `RELEASE_LOCAL_ONLY=1` selects local
history even with online downloads; it does not redirect those downloads.

With `scripts/release-check.sh` in the tree it reads the
release and the tap with `sh scripts/release-check.sh --quick latest`. It
is red only for what it read and found wrong; a server that does not
answer or a rate limit is a note. The steps that mend it are the owner's
(the secret `HOMEBREW_TAP_TOKEN`, `gh workflow run cut-release.yml -f
bump=patch`, `gh workflow run release.yml -f tag=vX.Y.Z`), so a red run
ends with one `owner-question:` line naming them, and the job it queues
asks the owner that question and changes nothing. Run it by hand from a
checkout of `lamplitlabs/hive`: `sh .hive/automations/release-current.sh`.
Its test, `scripts/tests/release-current-test.sh`, runs with the
project's check (`crates/hive/tests/release_current.rs`) and needs no
network.

### The Homebrew tap

`brew install lamplitlabs/tap/hivefleet` reads the formula from the
repository `lamplitlabs/homebrew-tap`, file `Formula/hivefleet.rb`. The
release workflow writes `hivefleet.rb` and `hivefleet-hand.rb` for every
release and pushes them there in its job `tap`, when the secret
`HOMEBREW_TAP_TOKEN` is set.

The tap is part of a release. `brew install` gives whatever release the
tap names, so a tap that nobody pushes to leaves people on an old `hive`,
and nothing in the release itself shows it. The tap stayed at v0.1.8
while releases went on to v0.1.14 for that reason. The last job of the
workflow, `check`, therefore reads the tap after every release
([Checking a release](#checking-a-release)). When the secret is missing
or has expired, that job is red and names the formulae.

To set the tap up, once:

1. Create the public repository `lamplitlabs/homebrew-tap`, with a README
   so that it has a first commit. For a repository of another name, set
   the Actions variable `HOMEBREW_TAP_REPOSITORY` to `OWNER/homebrew-NAME`;
   Homebrew calls that tap `OWNER/NAME`.
2. Make a fine-grained personal access token whose only repository is the
   tap, with the permission **Contents: Read and write**. GitHub makes
   one in the browser only, under **Settings**, **Developer settings**,
   **Personal access tokens**, **Fine-grained tokens**, **Generate new
   token**. This address opens that form with the name, the owner, the
   longest expiry GitHub offers and the permission filled in:

   ```text
   https://github.com/settings/personal-access-tokens/new?name=hive+homebrew+tap&target_name=lamplitlabs&expires_in=366&contents=write
   ```

   Under **Repository access** choose **Only select repositories** and
   pick the tap, then **Generate token** and copy it. It is shown once.
3. Save it in the Hive repository as the Actions secret
   `HOMEBREW_TAP_TOKEN`: `gh secret set HOMEBREW_TAP_TOKEN --repo
   lamplitlabs/hive`, which asks for the token, or **Settings**, **Secrets
   and variables**, **Actions**, **New repository secret**.

The token ends on the day you chose, a year on at most. Note the day: an
expired token fails the tap job and the job `check` after it, and the
answer is a new token under the same secret name.

What the job does and does not do:

- Without the secret it says so and ends green. The release is out all the
  same, and its notes leave Homebrew out. The two files are in the run's
  artifact `homebrew-formulae`, to commit to a tap by hand. The job
  `check` then ends red, because the tap does not name the release.
- A token that has expired fails the job, after the release is out, and
  the job `check` fails with it.
- A tag built again replaces that release's formulae, because its archives
  and so their digests are new. It does not take the tap back to an older
  release than the one the tap holds.
- A release cut before the tap existed is not in it. Build its tag again
  (`gh workflow run release.yml -f tag=v0.2.0`), or write the formulae from
  its checksums and commit them:

  ```sh
  curl -fsSLO https://github.com/lamplitlabs/hive/releases/download/v0.2.0/SHA256SUMS
  sh scripts/brew-formula.sh --tag v0.2.0 --sums SHA256SUMS --out Formula
  ```

A formula builds nothing. It names the release's four archives with their
SHA-256, puts the program in the formula's `libexec` with the marker
`hive.managed` beside it
([A hive a package manager installed](#a-hive-a-package-manager-installed)),
and links it into `bin`. `scripts/tests/brew-formula-test.sh` tests the
script with neither Homebrew nor network, and runs with the workspace's
tests: it holds the formulae to the archive names `release.yml` publishes
and to the marker the program reads. To try a formula in Homebrew itself
against a release in a folder (`releases/v0.2.0/` holding the eight
archives and their `SHA256SUMS`):

```sh
tap="$(brew --repository)/Library/Taps/you/homebrew-try"
sh scripts/brew-formula.sh --tag v0.2.0 --sums releases/v0.2.0/SHA256SUMS \
  --out "$tap/Formula" --base "file://$PWD/releases"
git -C "$tap" init -q && git -C "$tap" add -A && git -C "$tap" commit -qm try
brew style you/try
brew install you/try/hivefleet && brew test hivefleet
brew audit --strict --formula you/try/hivefleet
```

### Checking a release

`scripts/release-check.sh` says whether a published release is whole. It
installs nothing and runs nothing it downloads:

```sh
sh scripts/release-check.sh v0.2.0      # or: latest
```

It downloads `SHA256SUMS`, then every file a release holds, about 130 MB,
into a temporary folder that it removes. It checks that:

- `SHA256SUMS` lists the eight archives and `Hive.dmg`, each once, and
  nothing else;
- each of the nine is there to download, and is the file its SHA-256 was
  taken of;
- the two formulae in [the Homebrew tap](#the-homebrew-tap) name this
  release, with the SHA-256 that `SHA256SUMS` lists for each archive. A
  tap that holds a later release is right: the tap holds the newest
  release only.

On a Mac it also says whether Apple has checked `Hive.dmg` (notarized).
That is a note, and fails the check only with `--notarized`. For a whole
release it prints:

```text
Release v0.2.0 at https://github.com/lamplitlabs/hive/releases

ok       SHA256SUMS
ok       hive-v0.2.0-aarch64-apple-darwin.tar.gz
ok       hand-v0.2.0-aarch64-apple-darwin.tar.gz
ok       hive-v0.2.0-x86_64-apple-darwin.tar.gz
ok       hand-v0.2.0-x86_64-apple-darwin.tar.gz
ok       hive-v0.2.0-x86_64-unknown-linux-gnu.tar.gz
ok       hand-v0.2.0-x86_64-unknown-linux-gnu.tar.gz
ok       hive-v0.2.0-aarch64-unknown-linux-gnu.tar.gz
ok       hand-v0.2.0-aarch64-unknown-linux-gnu.tar.gz
ok       Hive.dmg
ok       Formula/hivefleet.rb: the Homebrew tap names v0.2.0, with the checksums SHA256SUMS lists
ok       Formula/hivefleet-hand.rb: the Homebrew tap names v0.2.0, with the checksums SHA256SUMS lists
note     Hive.dmg: Apple has checked it (notarized), so macOS opens the app as it does any app from the internet

Release v0.2.0 is whole: its 10 files are there, and each matches its SHA-256 in SHA256SUMS. The Homebrew tap installs it.
```

Each line starts with what was found:

| Word | Meaning |
| --- | --- |
| `ok` | the file is there and matches its checksum, or the formula names this release |
| `MISSING` | `SHA256SUMS` does not list the file, or the release or the tap does not hold it |
| `WRONG` | the file is not the one its checksum was taken of, or the formula names another release or another checksum |
| `TWICE` | `SHA256SUMS` lists the name more than once |
| `EXTRA` | `SHA256SUMS` lists a file that is no part of a release |
| `UNKNOWN` | a download failed for another reason than a file that is not there, after a second try. Nothing is known to be wrong |
| `note` | something to know that does not fail the check |

It ends with 0 when the release is whole, with 1 when something is
missing or wrong, and with 2 when the check could not be made: a line
says `UNKNOWN`, or the command was not understood.

| Option or variable | What it does |
| --- | --- |
| `--quick` | sees that each file is listed once and is there, and reads the tap. It downloads no file whole, so it compares none with its checksum |
| `--notarized` | fails when Apple has not checked `Hive.dmg`. Only a Mac can tell |
| `--no-tap` | leaves the Homebrew tap out |
| `HIVE_RELEASE_BASE` | where the releases are, in place of `https://github.com/lamplitlabs/hive/releases`. The installer reads the same variable. A folder is read without a network: the files are at `<base>/download/<tag>/` |
| `HIVE_TAP_BASE` | where the tap is, in place of `https://raw.githubusercontent.com/lamplitlabs/homebrew-tap/HEAD`. A folder, such as a clone of the tap, is read the same way: the formulae are at `<tap>/Formula/` |

GitHub may serve a file of the tap from a copy up to five minutes old.
Right after a release, name a clone of the tap in `HIVE_TAP_BASE`, or
wait.

**Where it runs.** `release.yml` runs it twice. The job `publish` runs it
on the ten files before it uploads them, with `--no-tap`. The last job,
`check`, runs it on what was published, after the job `tap`, against a
clone of the tap. That job shows each line that says `MISSING`, `WRONG`,
`TWICE`, `EXTRA` or `UNKNOWN` as an error on the run's page.

**When it fails:**

- **A file of the release is `MISSING`, `WRONG`, `TWICE` or `EXTRA`.**
  Build the tag again: `gh workflow run release.yml -f tag=vX.Y.Z`. The
  run builds everything, and puts every file in place of the one that is
  there.
- **A formula is `MISSING` or `WRONG`.** The tap was not pushed to: the
  secret `HOMEBREW_TAP_TOKEN` is not set, or has expired. Set it
  ([The Homebrew tap](#the-homebrew-tap)) and build the tag again.
- **A line says `UNKNOWN`.** Run the check again. In `release.yml`, run
  the job `check` again alone (**Re-run failed jobs**), which builds
  nothing.
- **The release has no `Hive.dmg` and lists none.** It was cut before a
  release carried the Mac app, as v0.1.14 and the releases before it
  were. Its tag cannot build the app, so the release cannot be made
  whole, and building it again does not bring its formulae to the tap
  either. The next release is whole, and the tap takes that one once
  `HOMEBREW_TAP_TOKEN` is set. To put an older release's formulae in the
  tap before then, write them by hand
  ([The Homebrew tap](#the-homebrew-tap)).

`scripts/tests/release-check-test.sh` tests the script against releases
and taps made up in a folder, with no network, and runs with the
workspace's tests (`crates/hive/tests/release_check.rs`). It also holds
the script to the file names `release.yml` publishes.

## Windows

Hive runs on Windows inside WSL, the Linux that Windows runs. There it is
the Linux release, installed by the same line, and nothing in it is
special to Windows ([Run Hive on Windows](how-to/windows.md) has the
steps):

```powershell
wsl --install        # once, in PowerShell as administrator; restart, then give the Linux a user name
wsl sh -c "curl -fsSL https://hivefleet.dev/install.sh | sh"
```

The second line is the install line, handed to the Linux from PowerShell.
Typed in the Linux itself it is the line as everywhere else.

What was tried there, and what to know:

- The console runs in the Linux and opens in a Windows browser, at
  `http://127.0.0.1:8765` or `http://localhost:8765`. `hive hub` cannot
  open the browser itself from inside the Linux, and prints the address.
- `hive service install` works where `systemd` is the Linux's process 1,
  as it is in the Ubuntu that `wsl --install` gives. The services are the
  Linux user's and start when the Linux does.
- Windows stops a Linux that no window uses, after about 15 seconds, and
  Hive with it. `instanceIdleTimeout=-1` under `[general]` in the Windows
  user's `.wslconfig` keeps it running: with that, the console still
  answered six minutes after the last window closed.
- WSL 2 is what was tried, on x86_64. GitHub's arm64 Windows machines
  cannot run WSL 2, so arm64 is untried.

There is no release for Windows itself, and the installer says so in a
Windows shell that is not WSL. The whole workspace compiles for Windows,
and the `hive.exe` that gives starts and serves the console, but it does
not run work yet: [windows-port.md](windows-port.md) says what is left.

## The two channels: `update.channel`

| Value | What happens |
| --- | --- |
| `auto` (default) | `source` when a brain project is registered and `cargo` is on PATH, `release` otherwise |
| `source` | the daemon rebuilds hive from the brain's checkout after each landing (`daemon.self_update`); `hive update` only reports (`--check`) |
| `release` | the daemon never builds from source; `hive update` installs the newest published release, and every command says once per release that one is out |

Set it with `hive settings set update.channel release`, or in the console
under **Settings → Other**.

## Where releases are found: `update.latest_url`

Both the look and `hive update` read the JSON document
`update.latest_url` names: a GitHub `releases/latest` answer
(`https://api.github.com/repos/OWNER/REPO/releases/latest`; for Hive's own
releases, `https://api.github.com/repos/lamplitlabs/hive/releases/latest`),
a GitHub releases list (drafts and pre-releases skipped), or a plain
document:

```json
{
  "version": "v1.2.3",
  "url": "https://example.test/releases/v1.2.3",
  "assets": [
    {"name": "hive-v1.2.3-aarch64-apple-darwin.tar.gz", "url": "https://example.test/hive-v1.2.3-aarch64-apple-darwin.tar.gz"},
    {"name": "SHA256SUMS", "url": "https://example.test/SHA256SUMS"}
  ]
}
```

GitHub's answer lists the same `assets` (`name`, `browser_download_url`,
and the API `url`).

**The default is Hive's own releases**
(`https://api.github.com/repos/lamplitlabs/hive/releases/latest`), so a
fresh install hears of a release with nothing set. Point the setting at
another document to follow a fork or a mirror.

**When Hive looks.** The runner and the console each look when they start,
and once an hour after that while they run. What was read is kept in the
store, and one row serves both: two that start together read once, and a
program that starts within five minutes of the last look does not read
again. A read that fails is tried again ten minutes later. The look is one
GET of that document with no account: it carries the user agent
`hive-update` and nothing of you, the machine or your projects, downloads
no archive and installs nothing. A console with no runner beside it -
Hive.app's own, or a `hive hub` in a terminal - looks all the same. Hive.app
looks for a newer app of its own on the same timing, at launch and once an
hour ([The Mac app](#the-mac-app)).

**Turning it off.** `hive settings set update.latest_url off` (or an
emptied field in **Settings → This machine → Updates**) stops the look:
Hive then makes no request for a release by itself, the banner goes, and
the console's **Update and restart** has nothing to install from. `hive
update` and `hive update --check`, run by hand while it is off, read
Hive's own releases for that one run and say so; the setting stays off.

**What installs with nobody asking wants your own word.** The default
address is for looking, and for an update you ask for yourself: `hive
update` at your terminal and the console's button. `hive update` under an
agent's name or inside a job, and `daemon.self_update release`, read only
an address you stored in the setting, never the default, and say so when
there is none.

**When GitHub turns the request away.** GitHub limits how many API calls
one address may make in an hour without an account, and it answers 404
for the releases of a repository that is not public, such as a fork you
keep to yourself. When an `api.github.com` address fails over HTTP and
`gh` is on PATH, Hive reads it again with `gh api` as the account gh is
signed in with, and downloads the assets through their API addresses the
same way. That holds for `hive update`, for the console's **Update and
restart**, and for the hourly look at an address you stored yourself. The
look at the default address uses no account: turned away, it waits and
tries again. Without `gh` the read fails: `hive update` says why, and the
look tries again ten minutes later. Hive never stores a token: the
setting refuses a URL that carries a credential, and gh keeps its own
login.

## The MCP registry index

The console's **Add a tool** search and `hive mcp search`
([`hive mcp`](board.md#connecting-the-outside-world-hive-mcp)) look in a
copy of the official MCP Registry (registry.modelcontextprotocol.io),
never in the registry itself. The registry asks for that: "The MCP
Registry is not intended to be directly consumed by host applications."
([its about page](https://github.com/modelcontextprotocol/registry/blob/main/docs/modelcontextprotocol-io/about.mdx)).
A copy also keeps the search on your machine: what you type is sent
nowhere. The setting `mcp.registry` names the copy's address.

**Where it is published.** On one GitHub prerelease of `lamplitlabs/hive`,
tagged `mcp-index`, as two files: `mcp-index.json`, the manifest (when the
index was built, how many servers it lists, and the name, size and SHA-256
of the data file), and the data, `mcp-index-<12 hex digits>.jsonl.gz`,
named after the start of its own SHA-256. Hive reads the manifest at
`https://github.com/lamplitlabs/hive/releases/download/mcp-index/mcp-index.json`
at most once a day, and only when someone searches; it fetches the data
file from the same folder and checks it against the manifest. The release
is never taken for a version of Hive: `scripts/install.sh`, `hive update`
and the Mac app read `releases/latest`, which never answers with a
prerelease, and `release.yml` builds only on a `vX.Y.Z` tag.

**The nightly job.** `.github/workflows/mcp-index.yml` runs
`scripts/mcp-index.sh` at 05:17 UTC, in `lamplitlabs/hive` only:

1. It installs the released `hive`, or builds one from the checkout when
   that is older than the index, and downloads the index published last.
2. `hive mcp registry build` reads what changed in the registry since, one
   request at a time. Once a week, and with no earlier index, it reads
   everything, a hundred servers a request. How long that takes on
   GitHub's machines is not measured yet: from one Mac on 2026-12-09 the
   first 40,000 servers took 400 requests and under six minutes, and more
   remained. The job may run for 60 minutes.
3. The script checks the data against the manifest (name, size, SHA-256).
   A mismatch publishes nothing.
4. It uploads the data first and the manifest second, so a manifest never
   names a file that is not there. Unchanged data is not uploaded again.
5. It deletes older data files and keeps yesterday's, for a Hive that
   still holds yesterday's manifest.

**When the registry is down, or answers under 1,000 servers or under half
of yesterday's,** `hive` writes no index: the registry is in preview and
warns of data resets. The run ends red and yesterday's index stays.

**By hand.** `gh workflow run mcp-index.yml` runs the job now (`-f
full=true` reads everything, `-f force=true` publishes a smaller index);
`gh workflow disable mcp-index.yml` switches it off. To check the index:

```sh
at=https://github.com/lamplitlabs/hive/releases/download/mcp-index
curl -fsSLO "$at/mcp-index.json"
file=$(sed -n 's/.*"file": *"\([^"]*\)".*/\1/p' mcp-index.json)
sum=$(sed -n 's/.*"sha256": *"\([^"]*\)".*/\1/p' mcp-index.json)
curl -fsSLO "$at/$file"
echo "$sum  $file" | shasum -a 256 -c    # on Linux: sha256sum -c
```

**A fork or a private mirror.** The job runs nowhere else, so its Hives
read the public index. Point `mcp.registry` at a manifest you publish
yourself (`hive settings set mcp.registry URL`), or set it to `off`.

## What a release must carry

For each target it ships, one archive named
`hive-vX.Y.Z-<target>.tar.gz` holding the `hive` binary at its top (or one
folder down), plus one `SHA256SUMS` file listing every archive in
`sha256sum` form (`<64 hex digits>  <file name>`). The targets Hive asks
for are `aarch64-apple-darwin` and `x86_64-apple-darwin` on macOS, and
`x86_64-unknown-linux-gnu` and `aarch64-unknown-linux-gnu` on Linux. The
binary inside must print the release's version from `hive version --json`;
a build at the exact tag does (`crates/hive/build.rs`), and
`HIVE_VERSION=vX.Y.Z cargo build --release -p hive --locked` forces it
elsewhere. `release.yml` above produces exactly this layout. `hive update`
does not read the `hand-` archives, and none of their names starts with
`hive`. The installer reads the same names and the same `SHA256SUMS`, so
a release that `hive update` can install is one the installer can
install.

That is what `hive update` and the installer need. A release of Hive
itself carries more, and all of it is held to:

- the `hive` archive and the `hand-` archive of each of the four targets;
- `Hive.dmg`, [the Mac app](#the-mac-app), which the site and the console
  link to by the address of the latest release;
- `SHA256SUMS`, with one line for each of those nine files and no other;
- the two formulae in [the Homebrew tap](#the-homebrew-tap), which must
  name that release with the same checksums. The tap is not in the
  release's own list of files, and it is still part of what the release
  must carry: `brew install` reads nothing else.

`scripts/release-check.sh` checks all four
([Checking a release](#checking-a-release)), and the release workflow
ends with it. A missing `HOMEBREW_TAP_TOKEN` therefore shows as a red
`check` job at the end of a release run, and no longer as a green run
with a notice in it.

## `hive update`

```
hive update [--check] [--json]
```

- `--check` says whether a newer release exists. It uses what the last
  look stored when that is under an hour old and reads the document
  otherwise; it downloads nothing.
- Without `--check` (channel `release` only) it reads the document, picks
  the archive for the running target (the exact name first, else the one
  `hive-*<target>*.tar.gz`), downloads it and `SHA256SUMS`, and refuses to
  go on when the release has no `SHA256SUMS`, lists no digest for the
  archive, or the digest differs. It then unpacks the archive, writes the
  binary beside the running one as `hive.new`, signs it on macOS (the same
  ad-hoc requirement the self-update gives every build) and smoke-tests
  it: `hive.new version --json` must print the release's version and
  `hive.new help` must exit 0. Then it copies the running binary to
  `hive.prev` and renames `hive.new` into its place. Any failure before
  the rename leaves the running binary as it was and removes `hive.new`.
- While `update.latest_url` is `off`, both forms look at Hive's own
  releases, `https://api.github.com/repos/lamplitlabs/hive/releases/latest`,
  for that one run, and say so. Nothing is written to the setting.
- Under an agent's name or inside a job it reads only an address you
  stored in `update.latest_url`, and refuses when there is none.
- The daemon sees its binary change on disk and restarts on it: as soon as
  nothing is in flight, and otherwise when the restart drain ends
  (`daemon.restart_drain_minutes`, 30 by default). A run whose harness is
  still at work then is asked to hold (`daemon.restart_hold`, `on` by
  default): the harness saves its conversation, and the next daemon
  carries the job on in the same clone. A run that is past its harness, in
  its check for one, runs to its end first.
- The hub looks at its binary every 30 seconds and restarts when no
  conversation is at work. Otherwise it waits for the turns in flight, for
  up to 30 minutes, and then stops them and restarts.
- That wait is what `hive update` in a terminal leaves you with. The
  console's **Update and restart** does not wait: it holds the work and
  restarts at once ([The console](#the-console)).
- The two services (`hive service install`) do this by themselves. A
  daemon you started by hand exits with code 3 and is yours to start
  again. A `hive hub` you started by hand keeps running the old program
  until you start it again, unless you gave it `--restart-on-change`.
- Roll back with `mv ~/.hive/bin/hive.prev ~/.hive/bin/hive`.
- An install writes the event `hive.update` (from, to, binary, asset,
  sha256).

On the `source` channel `hive update` refuses to install and says how to
switch; `hive update --check` still reports. A `hive` that a package
manager installed is left to that manager, on either channel (next
section).

## A hive a package manager installed

Hive replaces its own program file when it updates: `hive update`, the
console's **Update and restart** and both modes of `daemon.self_update` write a new
file over the one that runs. A file that a package manager installed is
that manager's to replace. It says so with a marker beside the program,
named after it: `hive.managed` beside `hive`, `hive-hand.managed` beside
`hive-hand`.

```
by=Homebrew
upgrade=brew upgrade hivefleet
path=/opt/homebrew/opt/hivefleet/bin/hive
```

| Line | What it says |
| --- | --- |
| `by` | who installed the program; Hive uses the name in what it prints |
| `upgrade` | the command that brings a newer version; Hive prints it and never runs it |
| `path` | the path that names the program from one version to the next, for a package manager that keeps every version in a directory of its own |

Each line is optional: the file being there is what counts. Hive reads it
beside the real file, symbolic links followed, once, when the program
starts. An upgrade removes the old version's files, the marker among them,
while a daemon started from them may still run, and that daemon goes on
knowing whose file it is. With a marker:

- `hive update` refuses before it reads anything, and names the `upgrade`
  command. `hive update --check` reports as always, and its second line is
  that command. With `--json` both carry `managed_by` and
  `upgrade_command`, and so does `hive version --json`.
- The console's banner shows the command and no **Update and restart**
  button, and `POST /api/v1/update/apply` answers 409 in the same words.
- `daemon.self_update` installs nothing in either mode and reads no
  release document. It says why once, in the daemon's log.
- The once-per-release line ends with the `upgrade` command, whatever
  `update.channel` says.
- `hive service install` writes `path` into the services' launchers while
  it leads to the program that runs, and the daemon and the console watch
  that path for the next version. It does not sign the file again on
  macOS.
- `hive-hand dial` starts its work by `path` too.

Whoever can write beside the program can replace the program, so the
marker gives nobody a right that directory had not given already. The
Homebrew formulae write it. A package for another system can do the same:
put the program where that system keeps it, write the three lines beside
it, and name the path people start it by.

## `daemon.self_update release`: a machine without source

A machine can run Hive without holding its source: one that got Hive from
the installer need not have a checkout of it, and the container image in
`deploy/` is built to hold none ([security.md](security.md)). The source
self-update has nothing to build there. `hive settings set
daemon.self_update release` makes the daemon do what `hive update` does,
on its own:

- once an hour it reads the document you named in `update.latest_url`.
  It installs with nobody asking, so it wants your own word for where
  releases come from: with the setting left at its default, or off, it
  says so once and installs nothing. For Hive's own releases:
  `hive settings set update.latest_url https://api.github.com/repos/lamplitlabs/hive/releases/latest`;
- when a newer release exists, it installs it exactly as above: the archive
  for the running target, its `SHA256SUMS` line, signed, smoke-tested,
  swapped in with the old binary kept as `hive.prev`;
- it then restarts the way `hive update` above describes, as the source
  self-update does (exit 3; the service or `deploy/entrypoint.sh` starts it
  again). A failed install leaves the running binary alone, says why in the
  daemon's log and is tried again after `daemon.self_update_retry_minutes`.

It never runs `cargo` and never reads the brain's checkout, and it works
whatever `update.channel` says. It installs nothing over a `hive` that a
package manager installed
([above](#a-hive-a-package-manager-installed)). With `brain.code none` the source mode
(`on`) stands down and points here. The test is
`release_update::tests::self_update_release_mode_installs_the_release_and_never_runs_cargo`
in `crates/hive-runner`.

**Linux needs a Linux archive.** A release cut by the workflow above
carries `x86_64-unknown-linux-gnu` and `aarch64-unknown-linux-gnu`, built
against the C library of Debian 12, which the image in `deploy/` runs. A
container started by `deploy/brain.sh` therefore finds an archive for its
target in such a release. A release cut before the workflow built Linux
carries none: the daemon says so and keeps the binary it has. Rebuild the
image (`deploy/brain.sh build vX.Y.Z`) to update it then.

## The once-per-release line

On the `release` channel, when the last look knows a newer release, the
owner's next command prints one line on stderr and then stays quiet until
the next release:

```
A newer Hive v1.2.3 is available - run: hive update
```

It reads the store only (no network). Commands run as an agent or inside a
job never print it, nor do read-only commands; the release it last named is
kept in the store's `meta` row `update.prompted`. `hive version` keeps
printing its own notice line every time. On a `hive` that a package manager
installed the line ends with that manager's command, as in
`A newer Hive v1.2.3 is available - run: brew upgrade hivefleet`, and it is
printed on the `source` channel too, since nothing is built over that file.

## The console

When the last look found a newer release, the console says so on every
page: a banner above the page, **Hive v1.2.3 is available**, with the
release link and a button that hides it until the next release. Sessions
fills its window and has no banner, so there the same news is one line at
the foot of the sidebar, with the same words; on a phone it is in the
**More** sheet, and a green dot on the **More** tab says there is
something in it.

On the `release` channel both offer **Update and restart**. It first shows
what it will do and how many runs and sessions are in progress, and does
nothing until you confirm. Then:

1. The hub installs the release the way `hive update` does
   (`POST /api/v1/update/apply`): the archive for this machine, checked
   against the release's `SHA256SUMS`, signed, tried once, the old program
   kept as `hive.prev`. Everything keeps running while it does, and the
   banner shows **Downloading and checking…** beside a turning mark; it
   cannot be hidden until the update is over. An install that fails says
   why, leaves the running program alone and restarts nothing.
2. Once the release is in place, Hive goes onto it at once instead of
   waiting for the work to end. The hub asks the runner to restart now, as
   **Restart now** with **Hold the runs and restart now instead** does
   ([runner.md](runner.md#services-and-self-update)): each run in flight
   saves where it is and is put on hold, and the new runner carries it on
   in the same clone, with the same agent. A run that cannot hold within
   `daemon.hold_seconds` (120) is stopped and its job goes back to the
   queue.
3. The service's console restarts a moment later. The sessions it stops
   carry on by themselves under the new console. The page reloads when the
   console is back and says **Hive is now on v1.2.3**.

A `hive hub` you started by hand in a terminal is not the service's: the
release goes in and the runner restarts, but that console keeps the old
program until you start it again, and the question and the banner say so.
Hive.app starts its own console again on the new program by itself.

The same holds for the runner. One that a service keeps (`hive service
install`, or the hosted brain's entrypoint) is started again at once. One
you started in a terminal with `hive daemon` exits with code 3 for the
restart and nothing starts it again: its runs stay on hold until you run
`hive daemon` once more, and then they carry on. The console knows which
of the two it is (`GET /api/v1/service`), and where no service keeps the
runner the question, the banner and the line after the restart say so
instead of promising that the work carries on by itself.

The hub refuses, and says why, on the `source` channel, while
`update.latest_url` is off and while an install is already running. Where
a package manager installed Hive there is no button on any channel: the
banner names that manager and shows its command.

The tests: `update_apply_installs_the_release_in_the_background_and_reports_it`
and `update_apply_restarts_nothing_unless_a_release_went_in` in
`crates/hive-hub/src/running.rs`, the look in
`crates/hive-runner/src/update_check.rs`, and the words of the banner and
the question in `web/hub/src/lib/update-state.test.mjs`.

Code: scripts/install.sh (the installer), scripts/tests/install-test.sh
(its test), scripts/brew-formula.sh (the Homebrew formulae),
scripts/tests/brew-formula-test.sh (its test),
.github/workflows/release.yml (what a release carries),
apps/macos/scripts/release.sh (the Hive.dmg of a release),
apps/macos/scripts/build.sh (the app: universal, signed, notarized),
apps/macos/scripts/notarize.sh (what Apple said of the disk image),
scripts/tests/mac-notarize-test.sh (its test),
crates/hive/tests/mac_notarize.rs (that test, with the workspace's),
.github/workflows/mac-app-check.yml (the app built on a pull request),
scripts/release-check.sh (whether a published release is whole),
scripts/tests/release-check-test.sh (its test),
crates/hive/tests/release_check.rs (that test, with the workspace's),
crates/hive-cli/src/update.rs (the pure parts: assets, checksums, channel,
the prompt), crates/hive-runner/src/release_update.rs (download, verify,
install, `hive update`), crates/hive-runner/src/update_check.rs (the look,
at a start and hourly), crates/hive-hub/src/running.rs (the console's
look, Update and restart), crates/hive-hand-core/src/managed.rs (the marker of a program a
package manager installed).
