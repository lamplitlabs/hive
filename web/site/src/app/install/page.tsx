import type { Metadata } from "next";
import { DownloadIcon } from "lucide-react";
import Link from "@/components/link";
import { Frame } from "@/components/chrome";
import { CodeBlock, CopyLine } from "@/components/code";
import { Article, H2, PageCrumbs, PageHero } from "@/components/page-hero";
import { GUIDES_DIR, optionalDoc } from "@/lib/docs";
import { pageMetadata } from "@/lib/seo";
import { INSTALL, PAGES, repoFile, SITE } from "@/lib/site";

export const metadata: Metadata = pageMetadata(PAGES.install);

/**
 * The ways to get `hive`, in the order the page takes them. Each is a
 * section of step 1 (its `id`), a card of the overview that opens the step,
 * and a line under "1. Install hive" in the list down the side.
 */
const WAYS: readonly { id: string; name: string; when: string; later: string; laterIsCommand: boolean; most?: boolean }[] = [
  {
    id: "script",
    name: "The install line",
    when: "You are on macOS, Linux or WSL and have no reason to pick another.",
    later: "hive update",
    laterIsCommand: true,
    most: true,
  },
  {
    id: "homebrew",
    name: "Homebrew",
    when: "You keep your programs in Homebrew and want it to keep this one too.",
    later: "brew upgrade hivefleet",
    laterIsCommand: true,
  },
  {
    id: "archive",
    name: "A release archive, by hand",
    when: "You want to download the file and check it yourself, or the machine may not run a script from the web.",
    later: "hive update",
    laterIsCommand: true,
  },
  {
    id: "from-source",
    name: "From source",
    when: "No release runs on your machine, or you want to build what you can read.",
    later: "the same line again",
    laterIsCommand: false,
  },
];

const SECTIONS = [
  { id: "need", title: "Before you start" },
  { id: "install", title: "1. Install hive" },
  ...WAYS.map((w) => ({ id: w.id, title: w.name, sub: true })),
  { id: "windows", title: "On Windows", sub: true },
  { id: "server", title: "On a server", sub: true },
  { id: "console", title: "2. Check it, open the console" },
  { id: "mac-app", title: "3. Add the Mac app (optional)" },
  { id: "update", title: "4. Keep it current" },
  { id: "first-task", title: "Your first task" },
  { id: "next", title: "Where to go next" },
];

/** The archive of a release, taken by hand: the lines of docs/how-to/install.md. */
const ARCHIVE = [
  "target=aarch64-apple-darwin      # yours, from the list above",
  "latest=https://github.com/lamplitlabs/hive/releases/latest/download",
  'curl -fsSLO "$latest/SHA256SUMS"',
  'archive=$(grep -o "hive-v[^ ]*-$target\\.tar\\.gz" SHA256SUMS)',
  'curl -fsSLO "$latest/$archive"',
  "shasum -a 256 -c SHA256SUMS --ignore-missing    # on Linux: sha256sum -c SHA256SUMS --ignore-missing",
  'tar -xzf "$archive"',
  'mkdir -p ~/.hive/bin && install -m 755 "${archive%.tar.gz}/hive" ~/.hive/bin/hive',
].join("\n");

const CARD = "rounded-card border border-border bg-card p-5 shadow-card";
const LABEL = "font-mono text-xs font-medium tracking-[0.14em] uppercase";

export default function InstallPage() {
  const commands = optionalDoc("commands");
  const settings = optionalDoc("settings");
  const guide = (name: string) => optionalDoc(`${GUIDES_DIR}/${name}`);
  const guides = optionalDoc(GUIDES_DIR);
  const installGuide = guide("install");
  const firstProject = guide("first-project");
  const daily = [guide("tasks"), guide("pull-requests"), guide("what-needs-you")].filter((d) => d !== undefined);
  const trouble = guide("troubleshooting");
  return (
    <Frame current={PAGES.install.path}>
      <PageCrumbs page={PAGES.install} />
      <PageHero
        eyebrow="Install"
        title="Install Hive: the program first, the Mac app after."
        lead="Hive is one program, hive. The runner, the console and the store are all inside it, so it is the one thing you must install. There are four ways to do that. On a Mac you can then add the app: the same console in a window of its own."
      >
        <div className="mt-8 max-w-xl">
          <CopyLine command={INSTALL.script} what="the install command" />
        </div>
        <p className="mt-4 max-w-xl text-sm text-pretty text-muted-foreground">
          This line is the way most people want, on macOS, Linux and WSL. The others:{" "}
          <a href="#homebrew" className="link whitespace-nowrap">
            Homebrew
          </a>
          ,{" "}
          <a href="#archive" className="link whitespace-nowrap">
            a release archive
          </a>
          ,{" "}
          <a href="#from-source" className="link whitespace-nowrap">
            from source
          </a>
          . Then, on a Mac:{" "}
          <a href="#mac-app" className="link whitespace-nowrap">
            add the app
          </a>
          .
        </p>
      </PageHero>

      <Article sections={SECTIONS}>
        <H2 id="need">Before you start</H2>
        <p>There are two things with the name Hive. Only the first is needed.</p>
        <div className="grid gap-4 sm:grid-cols-2">
          <div className={CARD}>
            <p className={`${LABEL} text-teal`}>Needed</p>
            <p className="mt-2 text-lg font-semibold tracking-tight">
              <code>hive</code>, the program
            </p>
            <p className="mt-2 text-[15px] leading-relaxed text-muted-foreground">
              The runner that starts agents, the console you open in your browser and the store that keeps everything, in one file. For macOS, Linux, and
              Windows inside WSL.
            </p>
            <p className="mt-3 text-sm">
              <a href="#install">Step 1: install it</a>
            </p>
          </div>
          <div className={CARD}>
            <p className={`${LABEL} text-muted-foreground`}>Optional · Mac only</p>
            <p className="mt-2 text-lg font-semibold tracking-tight">Hive.app, the Mac app</p>
            <p className="mt-2 text-[15px] leading-relaxed text-muted-foreground">
              The same console in a window of its own, with a Dock icon and Mac notifications. Add it after <code>hive</code>, or let it install{" "}
              <code>hive</code> for you.
            </p>
            <p className="mt-3 text-sm">
              <a href="#mac-app">Step 3: add the app</a>
            </p>
          </div>
        </div>
        <p>The install itself needs a terminal and nothing else. To do work, Hive needs two more things, and both can wait until it is installed:</p>
        <ul>
          <li>A model: a GitHub Copilot seat, an API key for another model provider, or a local model server.</li>
          <li>
            To deliver work as pull requests: <code>git</code>, and the GitHub CLI (<code>gh</code>) logged in as a GitHub user who can see the repository.
            Hive opens, reads and merges pull requests through <code>gh</code>.
          </li>
        </ul>
        <p>There is no other agent tool to install or keep logged in.</p>

        <H2 id="install">1. Install hive</H2>
        <p>Every way gives you the same program. Take one. You do not need two.</p>
        <div className="grid gap-4 sm:grid-cols-2">
          {WAYS.map((w) => (
            <div key={w.id} className={CARD}>
              <p className="flex flex-wrap items-baseline justify-between gap-x-3 gap-y-1 font-semibold tracking-tight">
                <a href={`#${w.id}`}>{w.name}</a>
                {w.most && <span className={`${LABEL} text-teal`}>Most people</span>}
              </p>
              <p className="mt-2 text-[15px] leading-relaxed text-muted-foreground">{w.when}</p>
              <p className="mt-3 text-sm text-muted-foreground">
                A newer version later: {w.laterIsCommand ? <code className="whitespace-nowrap">{w.later}</code> : w.later}
              </p>
            </div>
          ))}
        </div>
        <p>
          Two cases are not a fifth way. <a href="#windows">On Windows</a> you first get WSL, then take any way above inside it. On a Mac, with no terminal
          at all, <a href="#mac-app">the app</a> can install <code>hive</code> for you: go straight to step 3.
        </p>

        <h3 id="script">The install line</h3>
        <CodeBlock code={INSTALL.blocks.script} title="macOS, Linux and WSL" copy={INSTALL.script} copyWhat="the install command" />
        <p>
          It finds the release for your machine, checks the download against the release&apos;s checksums, runs the program once to see that it starts, and
          puts it at <code>~/.hive/bin/hive</code>. It never asks for <code>sudo</code> and never edits your shell profile. It ends by saying where the
          program is and which line puts it on your path; step 2 has that line.
        </p>
        <p>
          The installer is one shell script. It is{" "}
          <a href={repoFile("scripts/install.sh")} rel="noopener noreferrer">
            <code>scripts/install.sh</code>
          </a>{" "}
          in the repository, and this site serves the same file, so you can read it before you run it. Four things you can change:
        </p>
        <CodeBlock
          code={[
            `${INSTALL.script} -s -- --version v0.1.16   # that release, not the latest`,
            `${INSTALL.script} -s -- --dir ~/bin         # another folder`,
            `${INSTALL.script} -s -- --service         # also start the console for good`,
            "wget -qO- https://hivefleet.dev/install.sh | sh                            # a machine with wget and no curl",
          ].join("\n")}
        />

        <h3 id="homebrew">Homebrew</h3>
        <CodeBlock code={INSTALL.blocks.brew} title="With Homebrew" copy={INSTALL.brew} copyWhat="the Homebrew command" />
        <p>
          The formula is called <code>hivefleet</code> because Homebrew has another <code>hive</code>. The program it installs is still <code>hive</code>
          , and Homebrew puts it on your path itself. It works on macOS, on Linux and inside WSL.
        </p>
        <p>
          Homebrew owns the file it installed, so a newer release comes with <code>brew upgrade hivefleet</code>, and <code>hive update</code> says so
          and installs nothing. <Link href="/docs/release/#homebrew">Homebrew</Link> has the rest.
        </p>

        <h3 id="archive">A release archive, by hand</h3>
        <p>
          Each release carries one archive for each kind of machine and one file of checksums, <code>SHA256SUMS</code>. <code>uname -sm</code> says which
          machine you have:
        </p>
        <ul>
          <li>
            <code>Darwin arm64</code>: your target is <code>aarch64-apple-darwin</code>
          </li>
          <li>
            <code>Darwin x86_64</code>: <code>x86_64-apple-darwin</code>
          </li>
          <li>
            <code>Linux x86_64</code>: <code>x86_64-unknown-linux-gnu</code>
          </li>
          <li>
            <code>Linux aarch64</code>: <code>aarch64-unknown-linux-gnu</code>
          </li>
        </ul>
        <p>Then download, check, unpack and put the program in place:</p>
        <CodeBlock code={ARCHIVE} title="Download, check, unpack, install" copy={ARCHIVE} copyWhat="the lines that install a release archive" />
        <p>
          The check must print the archive&apos;s name and <code>OK</code>. If it does not, stop and download again. The same files are on the{" "}
          <a href={`${SITE.repo}/releases/latest`} rel="noopener noreferrer">
            latest release
          </a>{" "}
          page, if you would rather click. On a Mac, first clear the mark macOS puts on what a browser downloads, or the program will not start. In the
          folder you downloaded to: <code>xattr -dr com.apple.quarantine hive-v*</code>.
        </p>

        <h3 id="from-source">From source</h3>
        <p>
          For a machine no release runs on: a Linux with musl, such as Alpine, a Linux too old for the release, another processor. You need Rust 1.95 or
          newer and Node.js 22 or newer. Node.js is there because the build makes the console and puts it inside the program.
        </p>
        <CodeBlock code={INSTALL.blocks.source} title="From source" copy={INSTALL.source} copyWhat="the command that builds from source" />
        <p>
          It builds the newest commit of the repository and puts the program at <code>~/.hive/bin/hive</code>, the place the install line uses. On a
          12-core Mac the build took four minutes. A build from source names itself by its commit, so <code>hive version</code> prints more than a release
          number. That is expected.
        </p>

        <h3 id="windows">On Windows</h3>
        <p>
          Hive does not run on Windows itself yet. It runs inside WSL, the Linux that Windows runs. Get WSL once, in PowerShell opened as administrator,
          and restart when it asks:
        </p>
        <CodeBlock code="wsl --install" lang="powershell" title="In PowerShell" />
        <p>
          Then open the Linux it set up, and take any way above in it. The install line is the usual choice. The console opens in your Windows browser at
          the same address. <Link href="/docs/how-to/windows/">Run Hive on Windows</Link> has every step, and how to keep Hive running once the window is
          closed.
        </p>

        <h3 id="server">On a server</h3>
        <p>
          A Linux server is a Linux machine: the install line and the archive work there over SSH as they do on a laptop. Two things differ. The console
          listens on the server&apos;s own <code>127.0.0.1</code> and on nothing else, so you reach it through an SSH tunnel from your own machine. And{" "}
          <code>systemd</code> stops a user&apos;s services when that user logs out, unless lingering is on for the user:
        </p>
        <CodeBlock
          code={[
            "ssh -L 8765:127.0.0.1:8765 you@your-server    # on your own machine; then open http://127.0.0.1:8765 there",
            "loginctl enable-linger                        # on the server: keep your services running after you log out",
          ].join("\n")}
        />
        <p>
          The repository also holds a Dockerfile and scripts for a brain in a container. You build that image yourself, it runs without your
          projects&apos; code, and it is not finished: <Link href="/docs/security/#a-brain-on-a-server-of-your-own-deploy">A brain on a server of your own</Link>{" "}
          says what it does and what it cannot do yet.
        </p>

        <H2 id="console">2. Check it and open the console</H2>
        <p>Whichever way you took, put the program on your path, check it and start the console. With Homebrew, skip the first line: it is done.</p>
        <CodeBlock code={INSTALL.blocks.after} title="Then" />
        <p>
          The first line lasts until you close the terminal. To keep it, add it to your shell profile once, then open a new terminal.{" "}
          <code>echo $SHELL</code> says which shell you have:
        </p>
        <CodeBlock
          code={[
            `echo 'export PATH="$HOME/.hive/bin:$PATH"' >> ~/.zshrc     # zsh, the shell of a Mac`,
            `echo 'export PATH="$HOME/.hive/bin:$PATH"' >> ~/.bashrc    # bash, the shell of most Linux systems`,
          ].join("\n")}
        />
        <p>
          <code>hive version</code> prints the version, such as <code>v0.1.17</code>. <code>hive hub</code> serves the console at{" "}
          <code>http://127.0.0.1:8765</code> and opens it in your browser. Only this computer can reach it. The first <code>hive hub</code> on a machine
          makes the store, <code>~/.hive/hive.sqlite</code>, and says so in one line. <code>hive init --store-only</code> makes one without starting the
          console, for a service or a script.
        </p>
        <p>
          On a new machine the page says <strong>Welcome to Hive</strong> and shows the card <strong>Set up Hive</strong> with three steps, in this
          order: <strong>Connect a model provider</strong>, <strong>Add a project</strong> and <strong>Keep Hive running</strong>. Hive is installed.{" "}
          <a href="#first-task">Your first task</a>, below, takes those three steps with you.
        </p>
        <p>
          <code>hive hub</code> serves the console and nothing more: the runner, which plans jobs and starts agents, is started separately, by the third
          step of the card. <Link href="/docs/console/">The console</Link> describes every page, and its page <strong>Get started</strong> keeps these
          steps, with what is done and what comes next.
        </p>

        <H2 id="mac-app">3. Add the Mac app (optional)</H2>
        <p>
          You can stop after step 2: the app is extra. It shows the same console in a window of its own, with a Dock icon and Mac notifications. Every release carries it as{" "}
          <code>Hive.dmg</code>, one file for Apple silicon and Intel, with that release&apos;s <code>hive</code> inside. It needs macOS 13.3 or later.
        </p>
        <p>
          <a href={INSTALL.app} className="btn btn-primary" rel="noopener noreferrer">
            <DownloadIcon className="size-4" aria-hidden="true" /> Download Hive for Mac
          </a>
        </p>
        <ol>
          <li>
            Open <code>Hive.dmg</code> and drag <strong>Hive</strong> onto <strong>Applications</strong>.
          </li>
          <li>Open Hive from Applications.</li>
        </ol>
        <p>What happens next depends on the Mac:</p>
        <ul>
          <li>
            <strong>
              <code>hive</code> is installed already
            </strong>{" "}
            (steps 1 and 2). The app finds it and opens its console. It never replaces a <code>hive</code> that is there.
          </li>
          <li>
            <strong>
              There is no <code>hive</code> on this Mac.
            </strong>{" "}
            The first screen is <strong>Welcome to Hive</strong>, and it names what its one button puts on the Mac. Choose{" "}
            <strong>Set up Hive on this Mac</strong>: the app copies the <code>hive</code> it carries to <code>~/.hive/bin/hive</code>, makes the store, adds
            one line to your shell&apos;s profile so a new terminal finds <code>hive</code>, installs the two services that keep Hive running in the
            background, and shows the console. That is steps 1 and 2 done for you, and <strong>Keep Hive running</strong>, the third step of the
            console&apos;s card, with them. From then on Hive starts when you log in and goes on when you quit the app.{" "}
            <code>hive service uninstall</code> removes the two services.
          </li>
        </ul>
        <p>
          When macOS will not open the app because it cannot check it, Apple has not checked that release: its notes on GitHub say whether it has. Then open{" "}
          <strong>System Settings</strong>, <strong>Privacy &amp; Security</strong>, and choose <strong>Open Anyway</strong>.{" "}
          <Link href="/docs/mac-app/">The Mac app</Link> has the rest.
        </p>

        <H2 id="update">4. Keep it current</H2>
        <p>How you installed Hive decides how you update it:</p>
        <ul>
          <li>
            <strong>The install line, or an archive:</strong> <code>hive update</code>. It checks the download against the release&apos;s checksums, tries
            the new binary, and keeps the old one beside it as <code>hive.prev</code>.
          </li>
          <li>
            <strong>Homebrew:</strong> <code>brew upgrade hivefleet</code>.
          </li>
          <li>
            <strong>Source:</strong> the <code>cargo install</code> line again.
          </li>
          <li>
            <strong>The Mac app itself:</strong> it looks for a newer app when it starts and once an hour after that, says{" "}
            <em>Hive.app … is available</em> and offers <strong>Update and restart</strong> (also under <strong>Hive</strong>,{" "}
            <strong>Update and Restart Hive.app…</strong>). Before it restarts it says what happens to the work in progress:
            sessions of the console it started are put on hold and carry on by themselves; runs are the runner&apos;s and
            are not touched.
          </li>
        </ul>
        <p>
          You need not ask. Hive looks at its releases on GitHub when it starts and once an hour after that, and the console then says a newer
          version is out, with <strong>Update and restart</strong>: it installs the release and restarts Hive on it at once. Work in progress is put
          on hold and carries on after the restart. <code>hive update --check</code> says the same in a terminal and installs nothing.
          The look sends nothing about you; this turns it off:
        </p>
        <CodeBlock code="hive settings set update.latest_url off" />
        <p>
          <Link href="/docs/release/">Releases and hive update</Link> has the details, and{" "}
          <Link href="/docs/how-to/operations/">Keep Hive running, updated and backed up</Link> says how to remove Hive.
        </p>

        <H2 id="first-task">Your first task</H2>
        <p>
          Hive is installed and its console is open. Five steps take it from there to work delivered: the first three are the card <strong>Set up Hive</strong>,
          in its order, and this page gives the command for a terminal as well.
        </p>

        <h3 id="model">1. Connect a model</h3>
        <p>
          Agents need a model. GitHub Copilot is the default. In the console, <strong>Connect a model provider</strong> on the card opens the same dialog
          as <strong>Settings → Harness → Connect GitHub Copilot</strong>. For GitHub Copilot it starts GitHub&apos;s device login: it shows a code, you
          enter it on github.com, and every agent on this machine runs with that login from then on. From a terminal:
        </p>
        <CodeBlock
          code={[
            "hive harness login                     # GitHub's device flow: open the address, type the code",
            "hive harness status                    # the provider, the login, the models and limits in force",
          ].join("\n")}
        />
        <p>Another provider takes a key instead. Choose it, then hand it the key on standard input:</p>
        <CodeBlock
          code={[
            "hive settings set provider anthropic",
            "hive harness login --provider anthropic --with-token   # reads the key on stdin",
          ].join("\n")}
        />
        <p>
          A key is kept under <code>~/.hive/private/providers/</code>, readable by you alone, and is never echoed.{" "}
          <Link href={`${PAGES.harness.path}#providers`}>Every provider Hive knows</Link> is on the harness page.
        </p>

        <h3 id="project">2. Add a project</h3>
        <p>
          <strong>Add a project</strong> on the card takes the path of a checkout and a test command, such as <code>npm test</code> or{" "}
          <code>cargo test</code>. The test command is optional: when one is set, it must pass before anything is delivered. Left empty, the project
          takes the check its onboarding suggests, and with neither no end check runs. Adding the project queues its onboarding: an agent reads the
          repository, runs that check, posts its first findings and writes down the environment a fresh machine needs. From a terminal, in the checkout:
        </p>
        <CodeBlock code="hive init --name my-app --verify 'npm test'" />

        <h3 id="runner">3. Keep Hive running</h3>
        <p>
          The runner is the part of Hive that plans jobs and starts agents. Until it runs, a task waits in the queue. <strong>Keep Hive running</strong>,
          the third step of the card, installs the runner and the console as user services (launchd on macOS, <code>systemd --user</code> on Linux), so
          neither ends with your terminal. From a terminal:
        </p>
        <CodeBlock
          code={[
            "hive service install     # the runner and the console as user services",
            "hive daemon              # or: the runner alone, in a second terminal, installing nothing",
          ].join("\n")}
        />
        <p>
          The button in the console hands the console over to the service by itself. After <code>hive service install</code> in a terminal, stop the{" "}
          <code>hive hub</code> you started by hand: the service&apos;s console cannot take the address while the first one holds it, and tries again
          every 30 seconds. When the card is gone, Sessions shows a notice with a button: <strong>Start runner</strong> while no runner runs,{" "}
          <strong>Keep Hive running</strong> while one runs in a terminal only.
        </p>
        <p>
          <Link href="/docs/runner/">The runner</Link> covers the services, self-update, backups and what happens when a run stalls.
        </p>

        <h3 id="task">4. Give the lead a task</h3>
        <p>
          <strong>New task</strong> asks for a title, what you want, and a priority. With the runner running, the project&apos;s lead agent picks the task
          up: it cuts the steps and the agents begin. Open the task and watch every command, every file and every word as it happens, and type into the
          box when you want to steer.
        </p>
        <CodeBlock
          code={["hive task new --project my-app \\", "  --title 'Rate-limit the public API' \\", "  --brief 'Per key, 600 a minute, with the usual headers.'"].join(
            "\n",
          )}
        />

        <h3 id="decide">5. Say yes or no</h3>
        <p>
          What needs your yes or no waits on its project&apos;s <strong>For you</strong> tab: a question, a proposal, a request for more
          machines, a hard stop. The hard stops (money, what cannot be undone, credentials, publication) also wait on <strong>Sessions</strong>. Every question shows its answers as buttons, the recommended one first, with the agents&apos;
          reasoning beside them. Each waits for your answer, and everything else carries on. There is one exception: when the self-improvement loop pauses
          because its fixtures tell nothing apart and a day passes with no answer, it answers that one question itself (
          <Link href={`${PAGES.rsi.path}#stops`}>Hard stops and the kill switch</Link>).
        </p>
        <p>
          The work reaches GitHub as pull requests. A review agent merges the ones the agents may decide on, and the console shows you the rest under{" "}
          <strong>Needs your review</strong>, on the task and on the Sessions page. Set <code>review.merge</code> to <code>ask</code> in Settings to see every one.{" "}
          <Link href="/docs/landing/">Delivery</Link> and <Link href="/docs/review/">the reviewer</Link> say how.
        </p>

        <H2 id="next">Where to go next</H2>
        <ul>
          {installGuide && (
            <li>
              <Link href={installGuide.path}>{installGuide.title}</Link>: this page&apos;s four install steps again, slower, with what each way prints
              and what to do when one fails.
            </li>
          )}
          {firstProject && (
            <li>
              <Link href={firstProject.path}>{firstProject.title}</Link>: the first three steps of the first task again, slower, with what you see at
              each step and what to do when one does not work.
            </li>
          )}
          {daily.length > 0 && (
            <li>
              The guides for every day:{" "}
              {daily.map((d, i) => (
                <span key={d.path}>
                  {i > 0 && (i === daily.length - 1 ? " and " : ", ")}
                  <Link href={d.path}>{d.title}</Link>
                </span>
              ))}
              .{" "}
              {guides && (
                <>
                  <Link href={guides.path}>{guides.label}</Link> lists the rest.
                </>
              )}
            </li>
          )}
          {trouble && (
            <li>
              <Link href={trouble.path}>{trouble.title}</Link>: where to look when something does not do what you expected.
            </li>
          )}
          <li>
            <Link href={PAGES.harness.path}>The harness</Link>: how an agent runs, and how you limit it.
          </li>
          <li>
            <Link href={PAGES.rsi.path}>Self-improvement</Link>: the loop, and the constitution it runs under.
          </li>
          <li>
            <Link href={PAGES.machines.path}>Machines</Link>: pair a second machine when the work needs one.
          </li>
          <li>
            <Link href={PAGES.docs.path}>The documentation</Link>
            {commands && (
              <>
                , with <Link href={commands.path}>every command</Link>
              </>
            )}
            {settings && (
              <>
                {" "}
                and <Link href={settings.path}>every setting</Link>
              </>
            )}
            .
          </li>
        </ul>
        <p>
          The store is one SQLite file, <code>~/.hive/hive.sqlite</code>. Once a month, rows older than 90 days that nothing reads back move to{" "}
          <code>hive-archive.sqlite</code> beside it. Set <code>HIVE_HOME</code> to keep both in another folder.
        </p>
      </Article>
    </Frame>
  );
}
