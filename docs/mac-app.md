# The Mac app

`apps/macos` builds **Hive.app**: the console in its own window, with its own
Dock icon, menus and shortcuts. It is the same console the browser shows - the
pages come from the hub, unchanged - and the window paints the console's own
colours under its title bar (the sidebar's over the sidebar, the page's over
the rest, following the console's light or dark theme), so it reads as the
console with traffic lights rather than a browser around it.

Each release carries the app as
[`Hive.dmg`](https://github.com/lamplitlabs/hive/releases/latest/download/Hive.dmg):
open the disk image, drag Hive onto Applications and open it
([the window it opens](#the-disk-images-window) shows the two with an arrow
between them). A Mac that has
never had Hive needs nothing else ([First launch](#first-launch)). The app is
optional: `hive` is the program that does the work, and
[Install Hive](how-to/install.md) installs that first and the app after it.
From a checkout, build it yourself:

```bash
apps/macos/scripts/build.sh --install   # builds Hive.app into /Applications (~/Applications when that is not writable)
open -a Hive
```

It needs macOS 13.3 or later to run, and Xcode or the command line tools
(Swift 6) to build. It runs the `hive` on this Mac (`~/.hive/bin/hive`, or the
one the `hive.hub` service names) and never the copy inside itself, so
self-update keeps the console current exactly as before. A release's app
carries two programs under `Contents/Helpers`: `hive`, which it copies to
`~/.hive/bin/hive` when you ask it to on a Mac that has none, and
`hive-hand`, for [joining a brain](#joining-a-brain) as one of its machines.

What the app does on its own:

- **Finds the console.** After `hive service install` it opens the console
  the `hive.hub` service serves (the port in `~/.hive/bin/hive-hub.sh`, 8765
  by default). When launchd has the service stopped or unloaded it starts it
  (`launchctl kickstart` / `bootstrap`), and it waits out a restart - a
  self-update restarts the console several times a day - for up to 90 seconds
  before it says the console did not start, with the end of
  `~/.hive/logs/hub.log` and **Restart the Console** under it. It never starts
  a second console next to the service's. Without a service it uses a `hive
  hub` already serving on 8765, or starts one itself (`hive hub --port 8765
  --no-browser`, its output in `~/.hive/logs/hub-app.log`, run as its own
  process so macOS asks about folders on behalf of hive, as for the service).
  That console stops when you quit the app, a small watchdog stops it if the
  app ever crashes, a new hive binary restarts it, and the console's **Keep
  Hive running** hands it over to the service as it does from a terminal. A
  machine with no store yet shows **Add your first project**: the folder you
  choose is registered as `hive init` registers it, and the console starts.
- **Rides out restarts.** A page that is up keeps showing while the console
  restarts (its own *Reconnecting* dot says so, and it reloads itself after an
  update). A page that cannot load shows *Reconnecting to Hive…* and comes back
  by itself, on the same page, the moment the console answers; after sleep the
  app checks again.
- **Keeps links where they belong.** Console pages open in the window, or in a
  new tab for ⌘-click and the console's own new-tab links. Any other web link
  you click - a pull request, docs, the **Open** of a Page tab, the page an
  agent drove on a dev server - opens in the **browser panel** beside the
  console, the way the Copilot app opens a page beside its chat: a small
  browser of its own with back, forward, reload, an address you can type in
  (`localhost:3000` and `127.0.0.1:…` get `http://`, the rest `https://`),
  **Open in Browser** to hand the page to your default browser, and ✕ to put
  it away; ⇧⌘B shows or hides it, dragging the divider sizes it, and a
  console link clicked in it comes back to the console. A ⌘-click, and what
  a page opens on its own (window.open, a script's redirect) - a provider's
  or MCP server's sign-in page - still goes to your default browser, which is
  where those sign-ins finish. `mailto:` links open your mail app, links to
  other apps ask first, and a file or script never replaces the console (a
  file dropped outside the chat composer is ignored). A right-click shows an
  app's menu, not a browser's: the text and image commands, and for the link
  under the pointer **Open in New Tab** (a console page) or **Open in
  Browser** (anything else, in your default browser) with **Copy Link** - no
  Open Link, Download Linked File, Back, Forward or Reload, and nothing at all
  on a bare patch of page.
- **Shows a session's dev server in its Browser tab.** A frame inside the
  console holds the console's own files (an artifact in the chat's viewer) or
  a page served on this Mac - `localhost`, `127.0.0.1` or a `*.localhost`
  name, on any port, the hosts the hub's own frame policy names - which is
  what a session's
  [Browser tab](console.md) frames: the agent's dev server. That page may
  move on to other local pages and frame them. A site on the web never loads
  in a frame, and a sandboxed file an agent wrote frames only the console's
  files, never a server on this Mac. An app from before this rule cancelled
  every frame that was not the console's own, so the Browser tab stayed an
  empty white box; the console now says so there, and a newer app is the fix.
- **Handles files.** The chat's paperclip opens a file panel, files dropped on
  the composer attach as in Safari, and downloads (chat artifacts, run
  transcripts) land in `~/Downloads` under a name not yet taken, with a note
  to show them in Finder.
- **Menus.** Go has ⌘1-⌘7 for Sessions, Tasks, Votes, Records, Runs,
  Machines and Connections (through the sidebar's own links, so the page keeps
  its data and live stream), Decisions Only You Can Make (the hard-stop strip
  on Sessions), Merged Work, ⌘[ and ⌘] for back and
  forward, and ⌘K / ⌘J for search and Ask, which the page itself answers
  first. ⌘, opens Settings. Edit has the usual text commands and find in page
  (⌘F, ⌘G, ⇧⌘G, ⌘E). View has reload (⌘R), zoom (⌘+, ⌘-, ⌘0), Appearance -
  the console's own light/dark/system switch, which the window follows - and
  **Show/Hide Browser Panel** (⇧⌘B). File
  has new windows and tabs (⌘N, ⌘T), **Open in Browser** (⇧⌘O), **Copy Link to
  This Page** (⇧⌘C) and Print (⌘P). The last page you had open comes back at
  the next launch.

Settings for unusual set-ups, all optional (`defaults write
dev.hivefleet.hive <key> <value>`):

| Key | What it does |
| --- | --- |
| `HiveHome` | another HIVE_HOME; a service that serves a different home is then not used |
| `HiveBinary` | another `hive` (**Choose hive…** on the first screen of a Mac with no Hive sets it) |
| `HubURL` | a console to show instead, never started or stopped by the app (the mock on 8787, say) |
| `HubPort` | the port for a console the app starts itself (a service's console stays on its own port) |
| `HiveHandHome` | another home for the hand (`device.json`, keys, work folder), as HIVE_HAND_HOME; `~/.hive-hand` by default |
| `HiveHandBinary` | another `hive-hand` than the one inside the app |
| `DeveloperExtras` | `-bool YES` lets Safari's Develop menu inspect the app's pages |

The app was `io.github.manishtiwari25.pulse` before the rename to Hive, then
`io.github.manishtiwari25.hive` before the move to hivefleet.dev; it is
`dev.hivefleet.hive` now. Its first launch under the new identifier copies both
old domains' settings (the keys above, the last page, the window frames) into
the new one - the more recent domain's key wins over the older one's, and any
key the new domain already holds is kept - and marks it done with
`MigratedFromLegacyBundleID` so a setting you delete later does not come back;
the old domains are left as they were (`HiveKit/DefaultsMigration.swift`, tested
in `DefaultsMigrationTests`). The `PulseHome`/`PulseBinary` keys, PULSE_HOME and
`~/.pulse` are still read.

The app keeps its own copy of the console's browser storage (theme, view
toggles, *seen* marks), separate from your browser's. It logs to the unified
log under `dev.hivefleet.hive` (`/usr/bin/log show --predicate
'subsystem == "dev.hivefleet.hive"'`; the path, because zsh has a
`log` builtin of its own); **Help → Show Console Log** opens the console's own
log. There is no Dock badge for the **For you** count yet: that count is
worked out in the page, which stops refreshing while its window is hidden.

The console's notifications ([Settings → Notifications](console.md#notifications))
are Mac notifications in the app: the page decides what is news and hands
it to the app (the `hiveNotify` message handler, which answers only the
console's own origin in the main frame), and the app posts it through
Notification Center with the Mac's notification sound. macOS asks once,
when you turn a switch on, whether Hive may notify you; **System Settings →
Notifications → Hive** decides after that, and the card in the console says
what macOS allows. A click opens the page it is about in the window in front
and brings Hive forward. While a Hive window has focus the page shows its
own note and the app adds only the sound. When macOS does not let Hive
notify, the page plays its own chime instead. **Help → Send Test
Notification** posts one through the same path, banner and sound even while
Hive is in front, so you can see what macOS does with a real one (a click
opens Settings → Notifications); when macOS does not let Hive notify, it
says why instead. A copy run outside Hive.app
(`swift run`) has no bundle for Notification Center, so it only gets the
notes on the page. The request's parsing (and the rule that a click only
opens a console path) is `HiveKit/Notify.swift`, tested in `NotifyTests`.

## First launch

On a Mac where the app finds no `hive`, the first screen of a release's app
is **Welcome to Hive** with two choices: **Set up Hive on this Mac**, and
under it **Or join a Hive on another machine**
([Joining a brain](#joining-a-brain)). Nothing is put on the Mac before you
choose.

**Set up Hive on this Mac** copies the `hive` inside the app to
`~/.hive/bin/hive` (`<HiveHome>/bin/hive` when a home is set), the place the
app looks first and the place the installer uses. Then it makes Hive's store
(`hive init --store-only`) and starts the console, which opens on its own
first steps: connect a model provider, add a project, keep Hive running. The
screen says **Setting up Hive…** while it works.

- **The copy is a plain file of its own.** The app writes the program's bytes
  to a new file, so the copy does not carry the mark macOS puts on a download
  and checks before it lets a program run (`com.apple.quarantine`).
- **It is signed as hive.** The copy gets the signature the installer gives
  hive on a Mac (`codesign --force --sign - --identifier hive --requirements
  '=designated => identifier "hive"'`, ADR-035), so macOS keeps its folder
  and microphone answers when hive is updated. If signing fails the app says
  so in one line and carries on.
- **It is tried before it is installed.** The copy is written beside its
  destination, run once (`hive version`) and only then renamed into place. A
  copy that does not start is removed, and the screen says why.
- **It never replaces a hive.** The app installs only when nothing is at the
  destination. A hive that is there is run as it is, whatever its version;
  updating it is [`hive update`](release.md#hive-update)'s work.
- **It changes your shell only when you ask.** `~/.hive/bin` is not put on
  the PATH of your terminal by itself. The app runs hive by its full path, so
  this only matters for typing `hive` yourself. **Hive > Add hive to the
  Terminal…** shows the line and, on **Add the Line**, appends it to the login
  profile of your shell (`~/.zprofile` for zsh, `~/.bash_profile` for bash,
  `config.fish` for fish); it says so instead when a terminal finds hive
  already. By hand it is this line, then a new terminal:

  ```bash
  export PATH="$HOME/.hive/bin:$PATH"
  ```

  The console's third first step, **Keep Hive running** (the launchd service
  that starts Hive at login), is also in the Hive menu: **Keep Hive
  Running…** opens it in the window.

The app can be opened straight from the disk image: it finds its copy of hive
from wherever it is running and writes nothing inside itself.

When a set-up fails, the screen is **Hive could not be set up** with the
reason (the folder cannot be written, the disk is full) and **Try Again**.
When the home already holds a store and only the program is gone, the screen
says **The hive program is missing** and the same button puts it back; the
store is left as it is.

An app built from a checkout without `HIVE_BIN` carries no hive. Its first
screen is **Hive is not on this Mac**: it names where the app looked and the
install line, `curl -fsSL https://hivefleet.dev/install.sh | sh`, with **Try
Again** and **Choose hive…** (which points the app at a hive kept somewhere
else). The app also offers nothing when `HiveBinary` names another place: it
installs only where it looks by default.

The copy is `HiveKit/HiveInstall.swift`, tested in `HiveInstallTests` in
temporary folders (a missing hive is installed and runs, one that is there is
kept, the download mark does not come along, the signature reads back as
`designated => identifier hive`). What the app offers and does is
`HubSupervisor.setUpHive`, tested in `FirstLaunchTests`; the PATH line is
`HiveKit/ShellPath.swift`, tested in `ShellPathTests` in a temporary home. `-SetUpHive YES` on
the app's command line presses the button, for a picture or a check.

## Joining a brain

A Mac can join a Hive that runs on another machine, and joining needs no
`hive` on this Mac. Taking work does: an agent runs on the harness, which is
in `hive`, so a joined Mac also needs `hive` on its PATH and a model login
of its own before it is given a job
([Enrolling a hand](machines.md#enrolling-a-hand)). When the app finds no
`hive` on this Mac, joining is the second choice on its
[first screen](#first-launch), **Or join a Hive on another machine**: on the
brain's **Machines** page choose **Add a machine → Run one command on it**,
then type the brain's address and the six-word join code. The code can be
typed with spaces, dashes or any case, and pasting the page's whole command
(`hive-hand join --brain https://… word-word-…`) fills in both fields. A Mac
that has Hive reaches the same form through **Hive → Join a Brain…**.

**Join** runs the bundled `hive-hand join --brain URL CODE` with
`HIVE_HAND_HOME` set (`~/.hive-hand` unless `HiveHandHome` says otherwise)
and `HIVE_HAND_JOIN_ONLY=1`, so it enrols and returns instead of dialling in
itself - the same `/api/v1/hands/join` call the command line makes, with the
same device keys. A code the brain refuses keeps the form open with the
brain's own words under it in red (a code it never issued: *That join code is
not one this brain issued…*; a used or expired one says so), and no
`device.json` is written (the hand's keys stay for the next try). A good code leaves `device.json` in the hand's home and the screen
says **This Mac joined <brain>**, with the name it works under and its work
folder.

Then the app keeps `hive-hand dial` running: it copies the hand to
`<hand home>/bin/hive-hand` (so moving or updating Hive.app does not pull
it from under launchd) and installs the launchd agent `hive.hand`
(`~/Library/LaunchAgents/hive.hand.plist`: run at load and at login, kept
alive unless the brain released the machine - `dial`'s exit 3 - and its log
in `<hand home>/dial.log`), loaded with `launchctl bootout` + `bootstrap`. A
relaunch of a joined Mac shows **This Mac works for <brain>** with **Open the
Brain**, **Join Another Brain…** and **Set up Hive on this Mac** (**Try
Again** when the app carries no hive). To leave a brain, remove
the machine on its Machines page; `launchctl bootout gui/$(id -u)/hive.hand`
and deleting the plist stop the agent here.

`build.sh` puts the hand in the app: `HIVE_HAND_BIN=<path>` bundles that
binary, otherwise it runs `cargo build --release -p hive-hand` (a
`--universal` build needs `HIVE_HAND_BIN` pointing at a universal hand), and
signs it with the app. `HIVE_BIN=<path>` bundles hive itself for the
[first launch](#first-launch); it is never built there, and a release names
its own. The parsing, the hand lookup, the join call and the
agent's plist are `HiveKit/HandJoin.swift`, tested in `HandJoinTests`: a stub
brain on a free port answers the join, a wrong code must show the 403's
message and write nothing, a good one must write `device.json`, and the
agent's plist and launchctl calls go through a fake launchctl. The tests use a
stand-in hand script; `HIVE_HAND_BIN=<real hive-hand> swift test --filter
HandJoinTests` runs them against the real one, which `check.sh` does with the
hand bundled in the app when that hand knows `join`.

## Keeping the app current

hive keeps itself current ([`hive update`](release.md#hive-update), or the
runner); the app keeps itself current on its own, from the same releases.

- **It looks once a day.** At launch, when a day has passed since it last
  looked, the app reads the newest release's `SHA256SUMS` - the file
  `scripts/install.sh` reads, at
  `https://github.com/lamplitlabs/hive/releases/latest/download/SHA256SUMS`.
  The release names itself in its hive archives, and the file lists
  `Hive.dmg`. The look downloads nothing else and sends nothing about you.
- **It says so once per release.** When that release is newer than the app
  (its `CFBundleShortVersionString`, compared as hive compares versions), one
  quiet line shows at the bottom of the window - *Hive.app 0.2.0 is out (this
  one is 0.1.15). Hive > Update Hive.app… installs it.* - with an **Update…**
  button, and goes away by itself. It is not said again for that release; the
  Hive menu's **Update Hive.app…** stays until the app is current. With no
  newer app known, the same item reads **Check for Hive.app Update…** and
  looks at once.
- **It installs only on your yes.** **Update and Relaunch** downloads
  `Hive.dmg` of that release and refuses it unless:
  - its SHA-256 matches the release's line for `Hive.dmg` in `SHA256SUMS`;
  - the app inside is newer than the running one (an older or equal app is
    never put in place, whatever the release calls itself);
  - the app inside meets the running app's designated requirement: the same
    Developer ID, or for an ad hoc build the same `designated => identifier
    "dev.hivefleet.hive"` (see [Building and checking](#building-and-checking)
    for what that proves).

  The new app is copied out of the disk image into a hidden folder beside the
  running one (`.Hive.app.update-…`, on the same disk), and only then are the
  two swapped in one atomic rename. The app quits and the new one opens; its
  launch removes the old app from the hidden folder. A download, a check or a
  copy that is interrupted leaves the old app as it was (the next launch
  removes a half-made copy); once the swap is done the new app is whole. The
  console keeps running through it when it is a service.
- **Where it cannot.** An app opened straight from the disk image, or from a
  folder you cannot write, says to drag Hive onto Applications first. A
  build run with `swift run` has no app to replace.
- **Turning it off.** **Hive > Check for App Updates Automatically** turns the
  daily look off (the setting `AppUpdateCheck`; `defaults write
  dev.hivefleet.hive AppUpdateCheck -bool NO` does the same). **Update
  Hive.app…** still looks when you choose it. Downloading `Hive.dmg` from the
  release page and dragging it onto Applications always works too.

The app uses no updater framework: the check, the swap and the signature test
are `HiveKit/AppUpdate.swift` (Security.framework's
`SecStaticCodeCheckValidity` against the running app's requirement,
`hdiutil` and `ditto` for the image, `renamex_np` for the swap), tested in
`AppUpdateTests` against a made-up release in a temporary folder: a newer
app is found and an older or equal one ignored, a wrong checksum and an app
signed otherwise are refused, and an install stopped after each step leaves a
working app. `-AppReleaseBase <folder or URL>` points the app at another
release folder, laid out as GitHub serves one (`latest/download/SHA256SUMS`,
`download/<tag>/Hive.dmg`), for a check.

## Building and checking

`build.sh` signs ad hoc with a requirement every build meets (`designated =>
identifier "dev.hivefleet.hive"`), the idea hive's own signature
follows (ADR-035), so macOS keeps the app's answers across rebuilds, and it
links against the installed SDK rather than the deployment target. Like
hive's, that requirement names no team: any program signed ad hoc with the
same identifier meets it. A Developer ID signature ties it to you. A copy for
another Mac needs a Developer ID Application certificate and notarization:
`SIGN_IDENTITY="Developer ID Application: …" NOTARY_PROFILE=<notarytool
profile> apps/macos/scripts/build.sh --dmg` signs with the hardened runtime,
makes `Hive.dmg`, notarizes and staples it.

### The disk image's window

Opening `Hive.dmg` shows one small window: Hive on the left, the
Applications folder on the right, and an arrow from the one to the other.
Drag Hive along the arrow. The window is 660 by 400 points, in icon view,
with no sidebar and no toolbar; the icons are 128 points and stay where they
are put.

`build.sh --dmg` makes it, on any Mac and on a runner with no screen:

- **The layout.** Finder keeps a folder's window in the folder's `.DS_Store`:
  the window's frame, the view, each icon's place and the picture behind
  them. `dmglayout`, a small program of the same Swift package
  (`Sources/DiskImageLayout`), writes that file into the folder the image is
  made from, before `hdiutil` makes the image. Nothing is mounted and Finder
  is not asked, so no window opens on the Mac that builds, and the same
  layout always gives the same file. Finder finds the picture by the
  volume's name and the picture's name at the volume's root, which is why
  the file can be written before the image exists: the record that points
  at the picture carries no file number and no date. Some tools write a
  bookmark beside that record. This one writes none: images that carried
  one opened without their picture on macOS 26.2 (dmgbuild's issue 273),
  and Finder follows the record without it.
- **The picture.** `Resources/DiskImage.svg`, drawn by `scripts/brand.py`
  as the icon is: the console's light paper, the honeycomb in two corners,
  and the arrow in the brand's three colours. `build.sh` renders it with
  `sips` at the window's size and at twice that for a Retina screen, and
  `tiffutil` puts the two into `.background.tiff` at the volume's root. It
  is light on purpose: over a picture Finder writes the names under the
  icons in dark ink, also on a Mac in the dark appearance (measured on
  macOS 27.0: 1.1 to 1 on a navy as dark as the icon's field, 14 to 1 on
  this paper).
- **Where the icons sit.** `DiskImageLayout.hiveApp` and `hiveApplications`
  (180 and 480 points across, 168 down), and `DMG_APP` and
  `DMG_APPLICATIONS` in `scripts/brand.py`, which places the arrow between
  them. Change both, run `python3 scripts/brand.py`, and the test
  `thePictureIsDrawnForThePlacesFinderIsGiven` says whether they agree.

Two hidden files make the window, `.DS_Store` and `.background.tiff`. A
Finder set to show hidden files shows them too, so they are given places
below the window's lower edge. When `sips`
cannot draw the picture, `build.sh` says so and the image keeps its two
icons in place on Finder's own background; a release refuses such an image
(below).

`DiskImageLayoutTests` read the file back with a reader of their own and with
Foundation's: the blocks do not overlap, the records come in the order
Finder looks them up in, the record that points at the picture is byte for
byte one Finder followed, and the layout comes out of `hdiutil create` as it
went in. `dmglayout --check FOLDER` says whether a folder, or a mounted
image, carries exactly this layout; `release.sh` runs it on the image it
hands over with `--need-picture`. What no test here does is look at the
window: after a change to the picture or the places, open the built
`apps/macos/build/Hive.dmg` and look. Screen captures of the window on
macOS 27.0, in the dark appearance, show the picture with the names in dark
ink; no other macOS has been tried. A Finder that does not find the picture
still puts the two icons in their places, on its own background. Finder
goes by the volume's name alone: while another volume named Hive is open
and holds a `.background.tiff`, the window shows that volume's picture.

`apps/macos/scripts/check.sh` is the app's check: the HiveKit tests (reading
the setup, the hub's output and exits, the link policy, launchd's answers,
and the connection itself against a fake launchd, port and clock - restart
windows, a handover, a console that keeps stopping, quitting) and those of
[the disk image's window](#the-disk-images-window), a release
build, and a run of the built app against the mock console that goes to Tasks,
loses the console in the middle of a reload and has to come back on its own,
then clicks a web link that must open in the browser panel beside the console
(never the default browser) and puts the panel away. On the way it puts two
frames in the page, as a session's Browser tab does: a page on another local
port must be fetched (that page's own request log is the evidence) and a
site on the web must be refused. Then the app
[updates itself](#keeping-the-app-current): a copy made 0.0.1 runs from an
Applications folder of the check's own, as a user with an empty home, against
the mock on its free port, with releases in a folder whose newest carries a
`Hive.dmg` of 0.0.2. It must say the line, and on the second run install 0.0.2
in place, open it again and leave nothing beside it - never touching
`~/.hive` or port 8765. Between the build and
that run, the join tests run again with the app's bundled `hive-hand`
against the stub brain, and when the app carries hive (`HIVE_BIN=<path>
apps/macos/scripts/check.sh`) the [first launch](#first-launch) runs for
real: a copy of the app whose hive carries the download mark, a user with an
empty home and a free port. Hive must end up at that home's
`~/.hive/bin/hive`, signed as hive and without the mark, and the window must
show its console. The mock serves the console's static export, so on a
fresh clone without `web/hub/out` the check runs `npm run build` in `web/hub`
first (or, without `node_modules`, stops and says to run it) instead of timing
out on the way to Tasks.
