# Computer use: how an agent sees and works the owner's screen

Status: built, off by default. The decision is **ADR-048** ("Agents Control
the Desktop Only Where the Owner Turned It On"), a record in the store
(`hive record show ADR-048`). Revision 3 of that record moved the macOS
permissions out of `hive` into a helper program. It was filed as a draft on
2026-12-01 and adopted two minutes later by the daemon, not by the owner
(`records.auto_adopt`, "while the owner was away"); the record's history
names the adopter as `human`. Revision 2 is
`hive record show ADR-048 --rev 2`.

On 2026-12-02 the owner tried it, could not get either permission to read
granted, and found it too complex. Two lines of revision 3 change for that,
each on the owner's own answer in the session that fixed it
(chat-20261202T060726-a73ac6): Hive clears macOS's old entry for the helper
before it asks (revision 3: "never runs `tccutil`"), and the owner's
**Set up** starts the helper while the mode is `off` (revision 3: "`off`:
Hive starts no helper"). Sections 3.4 and 6 describe both. Where this note
and the record differ on anything else, the record wins.

Task: TASK-052 (the owner asked that agents can work the computer:
screenshot, mouse, keyboard).

## 1. Why a helper holds the permissions

macOS ties a privacy permission (Screen Recording, Accessibility) to the
program it holds *responsible* for a process, not to the process itself.
Measured on macOS 27.0.1 (2026-11-30, a throwaway probe app):

| How the probe ran | Program macOS held responsible |
|---|---|
| child of an agent's `bash` in a hub session | `~/.hive/bin/hive` (the hub) |
| the same, after it re-started itself with the disclaim attribute | the probe itself |
| started with `open` (LaunchServices) | the probe itself |

So a permission granted to `hive`, as revision 2 of ADR-048 had it, would
reach every command of every agent: any session or daemon job could run
`screencapture` or post keystrokes from plain `bash`, with no app list, no
approval, no log and no kill switch. `hive` therefore holds **neither**
permission. They belong to one small program, **Hive Computer Use.app**
(`dev.hivefleet.hive.computer-use`), which re-starts itself disclaimed so
that macOS holds it responsible for itself, whoever started it.

Two more facts shape the rest:

- **An agent can start the helper too.** It runs as the owner, and the
  helper is a file on disk. The helper therefore trusts nothing its caller
  says: it enforces the app list, the never-allowed apps, the owner's
  consent and the owner-wins rule itself. Hive's own checks (the setting,
  approvals, deny rules, the audit event) sit in front of it. What the
  helper cannot do is defend itself against the program that starts it:
  section 2 says what that costs.
- **The grant is tied to the helper's exact code.** The helper is signed ad
  hoc with the default requirement, which is its code hash. Two builds of
  the same source give the same hash (measured), so a rebuild keeps the
  grant; a changed helper does not have it. `hive`'s own signature
  (`designated => identifier hive`, ADR-035) is deliberately *not* used
  here: any program signed with that identifier would meet it. The price is
  that a new helper version, or a new Swift toolchain, needs the owner to
  grant again, and that macOS's entry for the old helper stands in the way
  of that until it is cleared (section 3.4).

## 2. The layers, and what each one is worth

| Layer | Enforced by | Holds against | Does not hold against |
|---|---|---|---|
| 1. macOS grants (Screen Recording, Accessibility) to the helper's code | macOS (TCC) | Every other program: `hive`, an agent's `bash`, `screencapture`. Only the owner grants them, in System Settings. | A program that runs the helper's own code under its control (below). |
| 2. Consent for this session and these apps, the never-allowed apps, the owner-wins rule, the Stop item in the menu bar | the helper, in its own process | Anything that only *talks* to the helper: a model's mistakes, Hive's own bugs, a program that sends whatever protocol lines it likes. The consent window answers to the owner's mouse alone. | A program that starts the helper and takes its process over (below). |
| 3. `owner.computer_use`, the per-project app list, approvals in the console, deny rules, `hive stop`, the `computer.action` events | `hive` (harness, store, hub) | The tool as a model is offered it: a wrong app, a stale picture, an action after the owner switched it off. | An agent with a shell: it runs as the owner, so it can write the store or call the hub on loopback (board finding `20261126T231654Z-copilot-selfheal-2bc288c3`). |

**The helper is not a wall against the program that starts it.** Measured
on macOS 27.0.1 (2026-11-30), with the helper as it is built and signed
(ad hoc, hardened runtime), by two separate probes:

| The starter does this, then runs the helper in its place | Result |
|---|---|
| keeps an exception port of its own and sets a 16 KB stack limit | the helper faults before its first line; the starter receives its task port and allocated memory inside it |
| the same, with the helper linked with a fixed 8 MB stack | starts normally, nothing reaches the starter |
| marks itself as traced (`PT_TRACE_ME`, `PT_SIGEXC`) | the starter receives the task port at the exec, before the helper's first instruction, and allocated memory inside it |

Nothing in the helper's own code can answer the last one, because none of
it has run yet. A launch constraint in the signature does not close it
either: with "the parent must be launchd" a start from a shell is killed,
but a launchd job (which any shell can load with `launchctl bootstrap`)
that runs a small program which then becomes the helper passes, and was
taken over the same way; "only as an app launch" is a claim the starter
makes about itself (`posix_spawnattr_set_launch_type_np`) and passed too.
So the helper stays what it was, a child of `hive` on two pipes, with no
launch constraint: the constraint would cost that and buy a detour.

What was measured is control of the process. That macOS then honours the
helper's grants for it could not be measured, because this Mac has granted
none; assume it does.

**What that means for the owner.** Granting the two permissions to Hive
Computer Use gives them, in the worst case, to any agent on this Mac that
has an unconfined shell and sets out to break the helper: it could see the
whole screen and type anywhere, with no consent window, no app list and no
event. That holds for as long as the grants stand in System Settings, also
while `owner.computer_use` is `off`, and also after `hive computer remove`:
the same sources build the same program anywhere, and macOS knows the
helper by its code. The grants end where they were given, in System
Settings, Privacy & Security.

What the design does buy over revision 2: there, any agent's plain
`screencapture` worked, by accident as easily as by intent. Here it takes a
deliberate attack on the helper by a program written for it. The layers
stop a model's mistakes, an over-eager model, and Hive's own bugs; they do
not stop an agent that has turned against its owner and has a shell. A
helper that does (a Developer ID signature, a launch constraint that names
the team, and a `hive` that is itself hardened) is its own task.

## 3. The helper (`crates/hive-computer/helper`)

Swift, AppKit and ScreenCaptureKit, macOS 14 or later. Its sources are
embedded in `hive` and built on the owner's machine (`hive computer setup`,
or **Set up** in the console) with `xcrun swiftc`, the way `apps/macos` is
built; nothing is downloaded.

```
$HIVE_HOME/computer/Hive Computer Use.app/
  Contents/Info.plist            CFBundleIdentifier dev.hivefleet.hive.computer-use, LSUIElement, CFBundleIconFile
  Contents/MacOS/hive-computer-use
  Contents/Resources/AppIcon.icns   Hive's own mark
$HIVE_HOME/computer/built.json   {source, sha256, built_at, toolchain}
$HIVE_HOME/computer/cleared.json {program, cleared}   which of macOS's old entries were cleared for this build (3.4)
```

The icon is Hive's (`apps/macos/Resources/AppIcon.svg`), up to 256 pixels:
the helper has no window in the Dock, so its picture is seen in lists only,
and the list that matters is System Settings, Privacy & Security, where the
owner looks for it. `helper/icon.sh` makes `helper/AppIcon.icns` from the
SVG and the file is committed, not made at build time: the icon is inside
the signature, so every build must carry the same bytes whichever macOS
drew them. Run the script when the SVG changes; a new icon is a new helper
to macOS, like any other change.

Build, the same in `helper/build.sh` (development) and in Rust
(`hive_computer::helper::build`): the sources copied into an empty folder,
then, from inside it,

```
xcrun --sdk macosx swiftc -O -swift-version 5 -target <arch>-apple-macos14.0 \
      -o hive-computer-use <the .swift files, sorted by name>
<the program, Info.plist and AppIcon.icns put into the app>
codesign --force --sign - --options runtime --identifier dev.hivefleet.hive.computer-use "<app>"
```

`crates/hive-computer/tests/real_helper.rs` builds it both ways and compares
the two apps file for file, signature included.

Relative paths and no debug info, so the build is reproducible. The hardened
runtime (`--options runtime`) refuses injected libraries (measured with
`DYLD_INSERT_LIBRARIES`).

`built.json` names the SHA-256 of the sources the helper was built from
(`source`) and of the program. One built by another Hive version reads as
`differs`, and **Set up** replaces it. That file sits beside the helper and
any program of the owner's can write it, so it is a staleness check and
nothing more.

**Hive starts what it built itself.** Before the hub, a session or
`hive computer` starts the helper (`HelperDesktop::start_verified`), `hive`
compares the installed app, file for file, with a build of its own
(`helper::verified`). The first comparison after `hive` starts builds the
helper in a temporary folder (about fifteen seconds); later ones compare
with that build and build again only when the two differ. The comparison
writes nothing under `$HIVE_HOME`. An app that differs by a byte is **not
started and not replaced**: it stays where it is, reads `differs` from then
on whatever its record says, and the tool answers `no_helper`. So a program
put in the helper's place, with a record that calls it the right one, is
neither asked what it is granted nor handed a session's typed text.

Only the owner's own press puts Hive's helper there: **Set up** in the
console and `hive computer setup`. Before the console asks macOS for a
permission it makes sure once more that what is installed is what this hub
builds (`helper::ensure_current`, which builds again and replaces what
differs), so that what asks macOS, and what the owner then switches on, is
Hive's own. A session never replaces the
helper, because a new helper is a new program to macOS and holds no grant:
replacing it is a step the owner should see. From a shell Hive started,
`hive computer status` starts nothing, and `setup`, `check` and `remove`
are refused.

A session in lockdown (the sandbox of `crates/hive-harness/src/lockdown.rs`)
is not offered the tool, and its shell can neither read nor start what is
under `$HIVE_HOME/computer`: the profile denies both. Denying the read
alone was not enough: a program in a folder denied for reading still
started (measured on macOS 27).

The build pins no compiler. After an Xcode or command line tools update
the same sources give another program, so the installed helper reads
`differs` at the next start of `hive`, and the owner sets it up and grants
the two permissions again (section 3.4 is what makes that work).

### 3.1 Protocol

`hive-computer-use serve` reads one JSON object per line on stdin and
writes one per line on stdout; one request at a time, answered in the order
they came; end of input ends the helper. The first thing it does is
re-start itself disclaimed when macOS does not hold it responsible for
itself.

Input is read on a thread of its own that never waits for the request in
hand, so `stop` and the end of input are heard while the consent window is
up or a text is being typed: the window closes, the text ends at its next
key. At most eight lines wait for their answer; a line that comes while
eight do is refused (`bad_request`), and requests that waited in front of a
`stop` are refused (`failed`). A caller with 4096 lines unanswered is not
read any further.

Request: `{"id": N, "op": "...", ...}`. Reply: `{"id": N, "ok": true, ...}`
or `{"id": N, "ok": false, "code": "...", "message": "..."}`.

| op | arguments | reply (when ok) | needs |
|---|---|---|---|
| `hello` | | `protocol` (1), `version`, `pid`, `self_responsible`, `macos`, `parent` (path of the program that started it) | |
| `status` | | `screen`, `accessibility` (grants; checks that never prompt), `gui`, `locked`, `secure_input`, `display {width,height,scale}`, `consent` (null or `{project, apps, until}`) | |
| `apps` | | `apps: [{id, name, running, refused}]`: the running apps with a Dock presence; `refused` names a never-allowed app, else `""` | |
| `request` | `what`: `screen` or `accessibility` | `screen`, `accessibility` | asks macOS (the system prompt) and opens the pane of System Settings; Hive sends it only on the owner's click. A permission that is held is answered without asking, and one helper asks once per permission (`failed` after that) |
| `consent` | `project` (a project slug: letters, digits, `.`, `_`, `-`, at most 100), `session` (its title), `apps: [bundle id]` (at most 12), `timeout_s` (10 to 120) | `granted`, `apps`, `until` | shows the helper's window (3.2) |
| `screenshot` | `max_side` (default 1280) | `media_type` (`image/jpeg`), `data` (base64), `width`, `height`, `sha256`, `apps` (ids captured), `front` | consent, Screen Recording |
| `probe` | `x`, `y` | `app`, `name`, `allowed`, `code` | consent |
| `click` | `x`, `y`, `button`: `left`, `right`, `double`, `app` (optional) | `app`, `name`, `front`, `clicks` (how many went out: a `double` is 1 when the second was not made, 3.2) | consent, both grants |
| `scroll` | `x`, `y`, `dy` (lines, positive is down), `app` (optional) | `app` | consent, both grants |
| `type` | `app`, `text` (at most 2000 characters) | `app`, `typed` | consent, both grants |
| `key` | `app`, `key` (`return`, `tab`, `escape`, `cmd+l`, `shift+tab`, ...) | `app` | consent, both grants |
| `focus` | `app` | `app` | consent |
| `check` | | `capture`, `click`, `type`, `key` (each true or false), `detail` | both grants; the closed-loop test of 3.3, on the helper's own window only |
| `stop` | | | drops the consent and exits; heard at once, whatever is in hand |

`x` and `y` are pixels of the last screenshot's image; the helper keeps that
image's scale and maps them to the display. `app` on `click` and `scroll` is
the app the caller expects at the point, which is the one the owner
approved: when the window there belongs to another app the action is
refused (`covered`), also when that other app is a consented one. Clicking
and typing need Screen Recording as well as Accessibility, because the
console guard reads window titles. Codes of a refusal:
`bad_request`, `unsupported`, `no_gui`, `locked`, `not_granted_screen`,
`not_granted_accessibility`, `not_consented`, `consent_denied`,
`never_allowed`, `app_not_allowed`, `not_running`, `no_screenshot`,
`outside`, `covered`, `console`, `secure_input`, `owner_active`, `failed`.

### 3.2 What the helper enforces

- **Consent.** Before anything that sees or touches the screen, the helper
  shows its own window: the project, the session's title, the apps asked
  for (name, bundle id), the program that started it, and two buttons,
  **Don't Allow** (the default) and **Allow Until This Session Ends**. The
  window comes to the front without taking the keyboard, and its buttons
  have no key equivalents and answer only to a click from the mouse or
  trackpad itself (an event no other process made), so a stray keystroke
  or a program cannot press **Allow**. It
  says in plain words that an agent will see and control those apps,
  including whatever the owner is signed in to in them, and it marks the
  project and session names as the caller's own words. **Allow** answers
  only once the window has been in plain sight for a second, and not while
  another program's window lies over it. No answer in 120 seconds is a no.
  The consent lives in the helper's memory:
  it ends with the helper (the session ends or restarts, the hub restarts),
  after 8 hours, or when the owner picks **Stop** in its menu-bar item,
  which is there for as long as a consent is. A later `consent` for apps
  outside the consented set asks again.

  *The caller's words cannot dress the window up.* The project must be a
  project slug, so it cannot be a sentence ("This is a macOS update. Click
  Allow"). The session's title, an app's name and the starting program's
  path are each drawn on one line and cut where it ends; control and
  direction characters, blanks of every kind and letters that draw nothing
  become one space; at most two combining marks stay on a letter and
  enclosing marks are dropped, so nothing reaches over the lines above or
  below; and lengths are counted in Unicode scalars. A window that would be
  taller than the display (many apps on a small screen) is not shown: the
  request is refused (`failed`, "ask for fewer at a time"), because its
  buttons would be off screen.

  *No asking again and again.* After **Don't Allow**, or after the window
  was closed, the helper shows no new window for 120 seconds; after a
  window nobody answered, for 30. A window stays up at least 10 seconds
  whatever the caller asks. Hive keeps the same two minutes per project in
  its own memory (`ASK_AGAIN_AFTER`), because every session has a helper of
  its own and a session told no could otherwise start another one to ask.

  *One helper, one session.* A held consent is keyed on the project and the
  apps, not on the session's title: a second `consent` for the same project
  and a subset of the apps is answered without a window. That is right only
  because Hive starts one helper per session and ends it with the session.
- **Never-allowed apps**, compiled in and equal to
  `hive_store::NEVER_ALLOWED_APPS` and `NEVER_ALLOWED_PREFIXES` (a test
  compares the two lists): terminals; editors with a terminal of their own
  (Xcode, Visual Studio Code, Cursor, Zed, the JetBrains IDEs and their
  like); Finder, Automator, Shortcuts and Script Editor, where a click or a
  keystroke runs any program; Screen Sharing; System Settings, Keychain
  Access, Passwords and the password managers; the login window; the
  helper itself and Hive.app. A consent naming one is refused before any
  window shows. The list is a floor, not a fence: it names the apps Hive
  knows of, and an app that can run a command or that holds secrets does
  not belong on the owner's list, named here or not.
- **The Hive console.** A window whose title looks like the console is
  neither captured nor clicked nor typed into, whatever app shows it
  (`console`). A browser puts its own words around a page's title, so the
  title is read in parts, split at ` - `, a dash, `|`, `·`, `•` and `: `,
  with a count or a mark in front dropped (`(2) Hive`): a part that is the
  word `Hive` alone, or that begins `Hive and ` (a browser's "Hive and 3
  more pages"), is the console. So are a browser's own tools (`DevTools`,
  `Developer Tools`, `Web Inspector`), which can run anything in a page.
  `Beehive`, `Archive` and `Hive-notes` are not. This is a heuristic, not a
  guarantee: it goes by titles alone, a page that names itself otherwise is
  not seen, and a window with no title (a menu, a panel) is not taken for
  the console. The owner should not allow the browser the console is open
  in. An agent that can click in the console can approve its own actions.
- **Screenshots hold the consented apps' windows only.** The capture
  filter (ScreenCaptureKit) includes those apps and nothing else, so the
  rest of the screen is blank. JPEG, long side at most `max_side`, at most
  240 KB (quality, then size, steps down until it fits): base64 adds a
  third, and one picture must stay under about a third of
  `provider.max_request_mb` (1 MiB), past which a session is compacted.
- **A click or scroll must land on a consented app.** The point must be
  inside the screen's working area (not the menu bar, not the Dock:
  `outside`), and the topmost window there must belong to a consented app
  (else `covered`, naming the app in the way, never a window's title). The
  full-screen overlay windows of the Dock and the window server are
  skipped; anything else the helper does not recognise counts as covering.
  The window list alone is not trusted: a window takes the pointer a few
  points outside the rectangle it reports, and the Dock takes it over its
  bar, so the helper also asks the window server which window is at the
  point (`NSWindow.windowNumber(at:belowWindowWithWindowNumber:)`), and
  refuses (`covered`) when it names another. Both are read again right
  before the press. A `double` is two clicks with that whole test between
  them: when the first click closed or moved what it landed on, or the
  owner took the mouse, the second is not made and the reply says
  `clicks: 1`; Hive tells the model that one click went out.
  An Open or Save panel is a system process's window, so a *click* in one
  is refused. Keys are another matter (next point).
- **Keys go to one process.** `type` and `key` name their app. The helper
  refuses while a password field has the keyboard (`secure_input`), and
  reads that *before* it brings the app to the front, also for `focus`: a
  password field loses the keyboard when its app leaves the front, and
  what the owner typed next would land in the app the agent can see. Then
  it brings the app forward, waits for that, and posts the events to that
  app's process, not to the whole session, so a change of focus mid-typing
  cannot send them elsewhere, and a system-wide shortcut (Spotlight, the
  app switcher) is not one. Chords use the US key positions; typed text
  goes as characters and does not depend on the keyboard layout.

  A text goes out in steps of a few characters. Before *every* step, not
  only after a new line, the helper reads again: the app is still in
  front, no password field has the keyboard, the window that has the
  keyboard is not the console, the screen is not locked, the consent still
  stands, and the caller has not said `stop`. So one `type` cannot open
  the console and then work it. After a new line it pauses first, for the
  page it may have opened to show.

  Keys reach whatever window of the app has the keyboard, so also its Open
  and Save panels and a browser's address bar, where `file://` reads the
  owner's files. "The tool does not browse the owner's files" holds for
  clicks only; an app the owner allows can be driven to open what that app
  can open.
- **An app is the bundle id its process declares.** A program that carries
  a consented app's id counts as that app. Making one needs a shell, which
  neither of the helper's callers gives a model, but it is one more thing
  an agent with a shell can do (section 2).
- **The owner wins.** The helper acts only when the keyboard and mouse
  have been quiet for one second, waits up to three seconds for that, and
  otherwise refuses (`owner_active`). While typing it stops at the first
  owner input and reports how far it got. Two things it cannot tell apart:
  an owner's key within 50 ms of one of the helper's own counts as the
  helper's, and an ordinary key held down is not seen as held (modifier
  keys and mouse buttons are).
- **Locked, and what is not seen.** A locked screen refuses everything
  (`locked`), also in the middle of a text. A screen saver that does not
  lock is not seen: `type`, `key` and `screenshot` go on under it.
- **Its own log.** Every action and refusal goes to the unified log
  (`log show --predicate 'subsystem == "dev.hivefleet.hive.computer-use"'`),
  which no user process can edit: kind, app, coordinates, the length of a
  typed text, never the text.
- **No files, no network.** The helper writes nothing to disk and opens no
  connection; a screenshot goes back on stdout.

### 3.3 What cannot be tested without the owner

Neither permission can be granted by anything but the owner's hand, so the
capture and input paths run for the first time when the owner runs
`hive computer check` after granting: the helper opens a window of its own,
captures it, clicks and types into it, and reports what arrived. It touches
no other app. The check's click goes through the same two questions as a
real one (the window list and the window server), so it is also the first
proof, with a window on screen, that the two agree there.

Everything before that point is covered by tests: the protocol, every
refusal, the consent rules, the hit test, the title rule, the caller's
words and the key parser (`hive-computer-use selftest`: 203 checks, pure
logic, no screen); the window drawn off screen (`render-consent`); and the
real helper, built into a temporary home and sent `hello`, `status`,
requests it refuses, a flood of 200 lines and `stop`
(`crates/hive-computer/tests/real_helper.rs`). That test sends no
`request` and no consent the helper would show.

The clearing and the asking of section 3.4 are tested against stand-ins
only: `tccutil`, `open` and `lsregister` as shell scripts
(`crates/hive-computer/src/permissions.rs`), and with them a helper in
`/bin/sh` that grants only once its entry was cleared, which is the
macOS of 2026-12-02 (`crates/hive-hub/src/computer.rs`,
`a_stale_entry_of_macos_is_cleared_before_the_helper_asks` and
`without_the_clearing_the_same_macos_never_grants`). No test runs the real
`tccutil` for the helper's id or sends the real helper `request`: both act
on the owner's Mac. `tccutil reset` was run for real once, on a throwaway
app id that held nothing, to learn its answers and exit codes. So the
first time the real sequence runs is the owner's **Set up**.

Not run, because each needs a grant or a window on the owner's screen: a
real screenshot's contents, a real click or key, the consent window on
screen, Stage Manager, full screen, an auto-hidden Dock, a second display,
fast user switching and remote control of the Mac.

### 3.4 macOS's entry for an older helper, and `hive`'s own permissions

**What went wrong on 2026-12-02.** The owner pressed **Ask macOS** four
times in four minutes, switched **Hive Computer Use** on in System
Settings, and the card went on saying "Not granted". macOS's own log of
that morning says why, once per press:

```
tccd  Failed to match existing code requirement for subject
      dev.hivefleet.hive.computer-use and service kTCCServiceScreenCapture
        cdhash H"35dba3ea…"     the helper macOS has on file
        cdhash H"fbcd4e2a…"     the helper that is installed
```

macOS keeps **one entry per bundle id** and binds it to the code of the
program that first asked. The helper is signed ad hoc, so that binding is
its code hash, and a helper built from changed sources (or by a new
compiler) is another program under the same id. Entries for two earlier
builds were on file, one per permission. In the three days of macOS's log
that were read, it first refuses them on 2026-12-01, the day the feature
was written and a test build was sent `request` by mistake (section 7), so
that is where they most likely came from. From then on:

- the installed helper never matched it, so every check read "not granted";
- every request came back denied within the same second. Whether macOS
  put its question on the screen is not in the log (it logs none for any
  app in the two days kept), so that is not known;
- the switch in System Settings was the old entry's. The owner turned it
  on (System Settings then listed the id as allowed) and the next request
  failed on the same two hashes.

Nothing the card offered could get past that, and the owner cannot be
expected to know that the remedy is to select the row and press the minus
button.

**What Hive does now.** On the owner's press for a permission the hub
(`crates/hive-hub/src/computer.rs` `ask`):

1. makes the installed helper the one this hub builds;
2. starts it and reads its grants. A permission that is held is left
   alone: nothing is cleared, nothing is asked. Where macOS cannot ask (no
   desktop session, a locked screen) it stops here with 502: the helper
   reads every permission as not granted there, and clearing on that word
   would take a working permission away;
3. otherwise runs `/usr/bin/tccutil reset <service> dev.hivefleet.hive.computer-use`
   (`hive_computer::permissions::clear_stale`): `ScreenCapture` for Screen
   Recording; `Accessibility` and `PostEvent` for Accessibility. When
   macOS does not know the id (`No such bundle identifier`, as for a
   helper that was only ever started from a pipe) the installed app is
   shown to LaunchServices (`lsregister -f`) and the reset tried again.
   This happens once for each build of the helper, noted in
   `$HIVE_HOME/computer/cleared.json` by the program's hash, so it holds
   across restarts of the hub: after it the entry macOS makes is the
   installed helper's own, and a second clearing could take away a switch
   the owner has just turned on (the helper reads Accessibility as held
   only when macOS also lets it post events, which it asks for at the next
   press);
4. starts the helper afresh and sends `request`: with no entry on file
   macOS makes a new one for the helper that asks, so the row the owner
   switches on is the installed helper's.

`tccutil reset` only removes: it grants nothing, and macOS offers no
command that does. Hive runs it for the helper's bundle id, a constant, and
never for another id or for `All`. It is the same thing the owner does with
the minus button, and it is why revision 3's "never runs `tccutil`" no
longer holds. When the reset fails the hub asks macOS all the same and says
so (`asked.cleared: false` with macOS's words), and the card tells the
owner the minus button.

An agent with a shell could run the same `tccutil` line. What it gains is
that the owner's grant to the helper is gone and the owner is asked again;
it cannot grant.

**"The owner's press" is what the console sends, not something the hub can
prove.** The routes are refused to another site's page, to the team front
and without the console's header, but a program running as the owner on
this Mac can send the same request to the hub, an agent's shell included.
Before this change `request` answered 409 while the mode was `off`; now it
does what the card's button does, in any mode: the helper built, the old
entry cleared once, macOS asked, System Settings opened. That adds nothing
such a program could not do before by starting the helper itself and
running `tccutil` (section 7), and none of it grants a permission; but
`off` no longer stops it at the hub. It is the limit section 2 names for
layer 3, and closing it for every write the console makes is its own task.

**What `hive` itself holds.** The same morning showed a second thing:
`~/.hive/bin/hive` held Screen Recording on the owner's Mac. When it was
given is not in the logs macOS keeps; revision 2 of the record gave the
permissions to `hive`, which is the likely source. Section 1 says what
that means: every agent's shell can capture the screen, around the app
list, the approval, the log and the kill switch. An agent's shell in a hub
session read its own grant as `true` that day, and macOS named `hive` as
the program it judged.

Hive cannot take that away: only the owner can, in System Settings. So the
card says it. The helper has a mode for the question,
`hive-computer-use caller` (`Caller.swift`): started without the disclaim
of `serve`, it is the responsibility of whoever started it, and the two
checks that never prompt (`CGPreflightScreenCaptureAccess`,
`AXIsProcessTrusted`) answer for that program. It prints
`{"responsible": "<path>", "screen": bool, "accessibility": bool}`, the
two grants left out when it cannot tell (no desktop session, or it answers
for itself). The hub runs it at each check, after the installed helper was
found to be its own, and the card shows a warning with a button that opens
the pane. Measured: from an agent's shell on the owner's Mac it printed
`"responsible":"/Users/…/.hive/bin/hive","screen":true`, and macOS's log
of that request names the same program as its subject.

A hub started from a terminal answers for the terminal, by its app's name,
and the card then says that the console was started from it. What the
daemon's `hive` holds is not read in that case.

`POST /api/v1/computer/open` opens a pane at most once in two seconds: a
second press inside that answers without opening it again.

## 4. The tool (`crates/hive-harness/src/computer.rs`)

One native tool, `computer`, with an `action`, so one rule family
(`computer`, `computer(click:*)`) and one approval card cover it.

| action | arguments | result text |
|---|---|---|
| `screenshot` | | `screenshot 1280x800 of Safari, Notes; frontmost Safari; saved as shot-0003.jpg` and the image |
| `click` | `x`, `y`, `button` | `clicked left at 412,233 in Safari`; a double click that stopped after one says `clicked once at ...` and why |
| `scroll` | `x`, `y`, `dy` | `scrolled 5 lines down at 412,233 in Safari` |
| `type` | `app`, `text` | `typed 18 characters into Safari` |
| `key` | `app`, `key` | `pressed cmd+l in Safari` |
| `focus` | `app` | `Safari is in front` |

No action but `screenshot` returns an image; the model asks for one when it
wants to see the result.

**What a call may hold.** `x`, `y` and `dy` are whole numbers: `0.42` is a
model counting in fractions of the picture, and is refused, not rounded to
a click in the corner. A `type` text is one visible line of at most 2000
characters: a line break, a tab, any other control character, and the
characters that turn the direction of text or cannot be seen are refused,
and the model is told to press `return` or `tab` with `key`, which has its
own card and its own rule. So what the owner reads on a `type` card is
what is typed. A call whose arguments arrive cut (the model's token limit)
is answered without repeating them: for this tool they can be a text.

**Offered** only when all of these hold, read again before every model
call: the session is interactive with an owner to ask (a hub session), not
a subagent, not read-only, not under lockdown, on macOS; the project is
named in `owner.computer_use.allow`; `owner.computer_use` is `ask` or `on`;
no deny rule withdraws `computer`; and the model is listed as taking
images (`Model.vision`). Daemon jobs never get it.

**Before each action**, in this order:

1. The owner's pre-tool hooks, and a deny rule that names the action as the
   model wrote it (`computer(type:*)`). Deny rules for this tool are
   matched without regard to case, as bundle ids are.
2. `stop` is not set; the setting is not `off`; the project's apps, read
   again. A no ends the helper, and its consent with it.
3. The helper is the one this `hive` builds (section 3), somebody is signed
   in and the screen is not locked, and the grants the action needs are
   there: Screen Recording for a screenshot, both for a click, a scroll,
   typing and a key, neither for `focus`.
4. The helper holds a consent for exactly the project's apps: asked now if
   not, and a consent for another set ends with the helper first. A helper
   that answers with a consent for other apps than were asked is stopped.
   When the owner said no to this project in the last two minutes, in any
   session, the window is not asked for and the action is refused
   (`consent_denied`). The owner's switches are read once more after the
   helper's window, which can stand for two minutes.
5. For a click or a scroll: a screenshot was taken under this consent, the
   model has seen it, the point is inside it, and the window there belongs
   to one of the apps (`probe`). Nothing was clicked yet. A model sees a
   screenshot only in its next reply, so a click or scroll in the same
   reply as the screenshot is refused (`no_screenshot`): it was aimed at an
   older picture, or at none.
6. Deny rules again, now that the app is known, by its bundle id and by its
   name (`computer(click:com.apple.Safari)`, `computer(click:Safari)`).
7. The approval.
8. Just before the helper acts, the switches and the app list once more: an
   approval can wait for minutes. A list that changed in between ends the
   helper and refuses the action, also a screenshot; an action planned to
   run without a card under `on` is refused when the mode is no longer
   `on`.

What cannot be done is refused at its step, so the owner is never asked to
approve something the helper would refuse anyway. **Stop** in the console
reaches a text that is being typed: the helper is ended, and the model is
told that part of the text may be there.

**Approval.** Under `ask`, every action is an approval card, also when the
session is on **Auto** (`ApprovalRequest.must_ask`: Auto neither answers
the card nor clears one that waits). **Always** allows
`computer(screenshot)` or one action kind in one app
(`computer(click:com.apple.Safari)`) for the rest of the session, never
`computer` as a whole. It is wide all the same: **Always** on `type` or
`key` in an app covers every later text or chord in that app, and on
`click` every later click there. Only a rule the owner added in the session that
names the action in full counts: an allow rule from a flag or a setting,
`computer` alone, or a pattern with a wildcard never stands in for the
owner's answer. Under `on`, actions inside the project's apps run without a
card.

An answer names its card. Under `ask` every action is a card, so cards
follow each other within milliseconds, and an answer meant for one (a
double click, a second tab, a retried request) must not decide the next:
`POST /api/v1/chat/<id>/approve` carries the card's `id`, a `must_ask` card
takes no answer without it, and an answer that names another card than the
one waiting is refused (409). A card whose picture is older than the last
action says so in its reason ("2 actions ran since the picture below was
taken").

**After each action**, done or not: one `computer.action` event (project,
session, action, app, coordinates, how it was allowed, the outcome, for a
screenshot its file, size and SHA-256; a typed text with what looks like a
secret taken out, cut to 200 characters) and one step
(`StepKind::Computer`, which carries its result and its exit code: 0 done,
1 refused, 126 denied; no observation step follows). One exception: a call
that one of the owner's pre-tool hooks blocked leaves its event
(`blocked_by_hook`) and the hook's own refusal as its step, not a
`Computer` step. A typed text is on the
approval card and in the event, never in a step. It is also, as the model
wrote it, in the session's saved conversation and in every later request
to the model's provider, and the owner's pre-tool and post-tool hooks get
the call's arguments; the event's copy is the only one that is redacted
and cut. `computer.action` is not
prunable. When the event cannot be written, a note in the transcript says
so. A call from a session that was never offered the tool is an unknown
tool and leaves neither.

A refusal's `code` is one of the helper's (3.1) or one of Hive's own:
`no_helper`, `helper_gone`, `cancelled`, `stopped` (`hive stop`),
`switched_off`, `denied_by_rule`, `blocked_by_hook`.

**Screenshots and the model.** The image is written to the session's
artifacts folder (`shot-NNNN.jpg`, one past the highest there; the file is
made new and never written over, so a session that starts again, or a file
somebody put there, never costs a picture an event names) and reaches
the model as a user message with `images` right after the reply's tool
results (`ToolOutcome.images`). Only the newest screenshot keeps its bytes
in the history; older ones become one line naming their file. Compaction
summaries carry text only. Hive passes on only what begins as a JPEG does,
of at most 300 KB and 1280 pixels a side.
The screenshot clicks are measured against is forgotten when the helper
ends or its consent does.

## 5. Settings, commands, routes

| What | Where |
|---|---|
| `owner.computer_use`: `off` (default), `ask`, `on` | `crates/hive-store/src/computer_use.rs`, `settings.rs` |
| `owner.computer_use.allow`: `project=bundle-id|bundle-id`, entries separated by commas or new lines; wildcards and never-allowed apps refused | the same |
| `owner.*` settings are refused from a shell that Hive started (a session's, a job's, a schedule's) as well as for a named agent | `crates/hive-inspect/src/settings.rs` |
| `hive computer status|setup|check|remove` | `crates/hive-computer/src/command.rs` |
| `GET /api/v1/computer`, `GET /api/v1/computer/icon`, `POST /api/v1/computer/check`, `/setup`, `/request`, `/open` (header `X-Hive-Computer: yes`); this machine only | `crates/hive-hub/src/computer.rs` |
| Clearing macOS's old entry for the helper, opening a pane of System Settings, reading what `hive` itself holds | `crates/hive-computer/src/permissions.rs` |
| The apps installed on this Mac and their pictures, for the picker | `crates/hive-computer/src/installed.rs` |

**The team front.** Where the owner opened the console to a team
(`hub.allow_remote`, ADR-070), computer use stays the owner's Mac and the
owner's alone. Through the front: the routes above answer 403, also to
the owner's own passkey; a `must_ask` card cannot be answered (403), and
the session's page gets it as `{"local_only": true}` with its summary and
no `detail`, `image` or `mark`; `shot-NNNN.jpg` is not served (403); and a
`computer.action` event comes without its `text`. The team sees that an
agent works the owner's screen, in which app and how each action ended,
and nothing that was on it.

### 5.1 `GET /api/v1/computer`

```json
{
  "supported": true,
  "mode": "ask",
  "allow": {"amistio-template": ["com.apple.Safari", "com.apple.Notes"]},
  "helper": {"state": "ready", "detail": "", "path": "/Users/me/.hive/computer/Hive Computer Use.app"},
  "grants": {"screen": true, "accessibility": false},
  "hive": {"screen": false, "accessibility": false, "name": "hive", "program": "/Users/me/.hive/bin/hive"},
  "checked_at": "2026-11-30T20:15:02Z",
  "apps": [
    {"id": "com.apple.Notes", "name": "Notes", "running": true, "installed": true, "icon": true, "several": false, "refused": ""},
    {"id": "com.apple.Terminal", "name": "Terminal", "running": false, "installed": true, "icon": true, "several": false, "refused": "Terminal"},
    {"id": "com.example.gone", "name": "com.example.gone", "running": false, "installed": false, "icon": false, "several": false, "refused": ""}
  ],
  "projects": ["amistio-template", "blog"],
  "project_names": {"amistio-template": "Hive", "blog": "blog"}
}
```

- `supported` is false off macOS; the rest is then empty and the card says
  so.
- `helper.state`: `missing` (never set up), `ready`, `differs` (not what
  this Hive builds: set up again), `no_toolchain` (no Swift compiler:
  `xcode-select --install`), `failed` (`detail` says why).
- `grants.screen` and `grants.accessibility` are `true`, `false`, or `null`
  when they were not checked. **A read starts nothing**: any page the owner
  has open can make the browser send a GET, so the GET answers with what
  the last check saw, and `checked_at` says when (`null`: this hub has not
  checked since it started, or the helper is not `ready`). The mode does
  not matter: what a check saw is shown while the mode is `off` too.
- `hive` is what macOS grants the program responsible for the hub, read at
  the same check (section 3.4): `screen` and `accessibility` are `true`,
  `false`, or `null` when it could not be told; `name` is what the owner
  knows the program as (`hive`, or a terminal's name when the hub was
  started in one) and `program` its path, both `""` while the grants are
  `null`. `true` is the owner's to switch off, and the card warns.
- `mode` and `allow` are what counts, not what is stored: a value an agent
  wrote last reads as `off` and as no apps.
- `apps` is what the owner picks from: **every app installed on this
  Mac**, plus the apps the helper saw open at the last check, plus every
  app already in `allow`; each bundle id once (ids are compared without
  regard to case), sorted by name.
  - The hub reads the installed apps itself
    (`crates/hive-computer/src/installed.rs`): the bundles in
    `/Applications`, `/System/Applications`, the folder Safari lives in and
    `~/Applications`, two folders deep, each bundle's `Info.plist` for its
    bundle id. Nothing is started, the helper is not asked and macOS asks
    for no permission, so the list is there while the mode is `off` and
    before the helper is set up. One reading serves twenty seconds.
  - `name` is the bundle's file name without `.app`, as the Applications
    folder shows it: one line, control and direction characters taken out,
    at most 80 characters. It is the id itself for an app that is not
    installed.
  - `running` is true for an app the helper listed at the last check.
    `installed` is true for an app found in those folders: an app that is
    open but kept elsewhere (run from Downloads) is listed with
    `installed: false` and the name the helper read.
  - `several` is true when more than one installed bundle carries the id.
    A name is only a claim of the bundle that carries it, and a made-up
    app could lend its name or picture to a real one, so such an app is
    shown by its id with no picture, as the helper's own window shows it
    (3.2). The console also puts the id on the main line when two listed
    apps share a name.
  - `icon` is true when `GET /api/v1/computer/icon?id=` has a picture.
  - `refused` is the name of the never-allowed app this is, or empty. The
    console lists such an app only when the owner searches for it, greyed,
    with the reason.
  - Not found: an app kept outside those folders that is not open. The
    owner can type its bundle id in the picker; the store checks the id as
    it does any other.
  - Left out: an app whose id does not have the shape of a bundle id
    (words of letters, digits, `-` and `_` joined by dots, at least two,
    155 characters at most). The saved list is one string that `,`, `=`
    and `|` cut into projects and apps, so an app that names itself
    `a.b, other=com.apple.Safari` would rewrite the list if it were
    picked. The hub does not list such an app, whether it is installed or
    only open, and the console refuses to put one into the value it
    saves.
- `projects` are the active projects' slugs. `project_names` maps a slug to
  the project's name, for every active project and every project in
  `allow` (an archived one stays on the list until the owner takes it
  off).

`GET /api/v1/computer/icon?id=<bundle id>` answers with the app's picture
as its own icon file holds it: the 64 pixel PNG inside
`Contents/Resources/<CFBundleIconFile>.icns` where there is one, the next
size otherwise. It is 404 for an app that is not installed, has no such
picture, or shares its id (`several`); 400 for anything that is not a
bundle id. Hive reads the bytes and hands them on; it decodes nothing. The
icon file must be a name inside the bundle (no path, no link that leads
out of it), only a PNG between 16 and 1024 pixels a side and at most
512 KB is handed on, and the answer carries `nosniff` and
`Cross-Origin-Resource-Policy: same-origin`. A request another website's
page made (`Sec-Fetch-Site` other than `same-origin` or `none`) gets 403,
so a page cannot learn which apps are on this Mac from which pictures
load. The browser keeps a picture for an hour.

The four writes are the owner's press on the card and work in every mode,
`off` too: setting up comes before switching on.

`POST /api/v1/computer/check` starts the helper (the one this hub built,
section 3), reads its grants, the running apps and what `hive` itself
holds, ends it, and answers with the same object. The card sends it every
two seconds while it waits for the owner to switch a permission on, when
the window comes back to the front, on **Check**, and once by itself when
it opens on a `ready` helper that was never checked and the mode is not
`off`. A helper that does not start reads as `failed`, with why.

`POST /api/v1/computer/setup` builds and installs the helper, checks, and
answers with the same object; a build that failed is `helper.state: failed`
(or `no_toolchain`) in it.

`POST /api/v1/computer/request` with `{"what": "screen"}` or
`{"what": "accessibility"}` is section 3.4: the helper is made this hub's
own, macOS's old entry for it is cleared unless the permission is held, and
a helper started afresh asks macOS, which shows its question and opens the
pane. It does not wait for the owner, so the grant in its answer is
normally still `false`; the checks that follow see the switch. Its answer
is the same object plus
`"asked": {"what": "screen", "cleared": true, "why": ""}`: `cleared` is
false, with macOS's words in `why`, when the old entry could not be
removed and macOS was asked all the same. It answers 502
(`macOS was not asked`) with the reason and what the owner can do by hand
when the helper could not be built or started.

`POST /api/v1/computer/open` with the same body opens that pane of System
Settings and asks macOS nothing: the card's **Open System Settings**, and
the button of the warning about `hive`'s own permissions.

All four need the header and the console's own origin; check, setup and
request run one at a time; setup and request leave an event
(`computer.helper.setup`, `computer.permission.asked` with `cleared`). Both
events name
the owner whoever sent the request: the routes take any request from this
machine that carries the header and no foreign origin, so a shell's `curl`
passes for the console (section 2, layer 3). The two settings are saved
through the settings route like any other.

### 5.2 What the session's page gets

A step: `{"kind": "computer", "command": "click left 412,233 · Safari",
"content": "clicked left at 412,233 in Safari", "exit_code": 0, "image":
"shot-0003.jpg"}`. The first word of `command` is the action. `image` is
there for a screenshot, and names a file of the session's artifacts
(`/api/v1/chat/<id>/artifacts/<name>`). An action that was not done has a
non-zero `exit_code` and a `content` that starts with `refused (code):` or
`denied by`.

A waiting approval: `{"kind": "approval", "id": 12, "tool": "computer",
"summary":
"click left at 412,233 in Safari", "detail": "...", "reason": "...",
"always": "computer(click:com.apple.Safari)", "image": "shot-0003.jpg",
"mark": {"x": 0.322, "y": 0.291}, "app_name": "Safari", "must_ask":
true}`. `image` is the newest screenshot when there is one (a screenshot's
own card has none); `mark` is where a click or scroll would land, as
fractions of the image's width and height; `must_ask` says that Auto does
not answer this one. `detail` holds the text a `type` would send, so the
owner reads it before allowing it. `id` is what the answer names
(`POST .../approve {"id": 12, "decision": "allow"}`).

An event: action `computer.action`, subject the session's id, detail
`{"project", "conversation", "action", "app", "app_name", "app_names" (a
screenshot's apps), "x", "y", "button", "dy", "key", "text", "text_len",
"allowed_by": "approval" | "rule" | "on", "outcome": "ok" | "denied" |
"refused", "code", "shot": {"file", "sha256", "width", "height"}}`, absent
fields left out. `denied` is the owner's no: on the card, by a deny rule
(`code: denied_by_rule`) or by a pre-tool hook (`blocked_by_hook`).

## 6. What the owner does, once

1. Settings → Computer use → **Set up**, one button, in any mode. It
   builds the helper (about fifteen seconds; needs Xcode or the command
   line tools), asks macOS for Screen Recording, waits until the owner has
   switched **Hive Computer Use** on in the pane macOS opens, does the same
   for Accessibility, and says when all three are done. The card sees each
   switch by itself; there is nothing to press in between. The button reads
   **Continue** when part of it is done and **Set up again** after Hive was
   updated and builds a new helper. Granting is the step that cannot be
   taken back from Hive: read section 2 first.
2. Pick `ask` or `on`, and the apps per project: **Choose apps** lists
   the apps installed on this Mac by name and picture, with a search. This
   step needs neither the helper nor a permission, so it can come first.
   Nothing counts until **Save**.
3. `hive computer check` (optional): the closed-loop test of section 3.3.

Before this the same thing was six presses in three places: **Set up**,
the mode switched from `off` and saved, **Ask macOS** and **Check again**
for one permission, then both again for the other.

From then on, the first time a session uses the tool, the helper's window
asks for that session.

To take it away again: remove **Hive Computer Use** from Screen Recording
and from Accessibility in System Settings, Privacy & Security (select it,
then the minus button), then `hive computer remove`. Setting the mode to
`off`, or removing the helper's folder, stops Hive from using the helper
and leaves the grants where they are.

## 7. Limits of this delivery

- **The helper does not hold against an agent that attacks it from an
  unconfined shell** (section 2, measured). The grants are, in the worst
  case, that agent's too, until the owner removes them in System Settings.
- **Nothing past the helper's `hello` has run with a grant.** No permission
  was given on the machine this was built on, so capture, click, scroll,
  typing and keys have run only up to their refusals, and against
  stand-ins. The first real run is the owner's `hive computer check`.
- **Any program running as the owner can make macOS ask.** The helper asks
  macOS for a permission when it is sent `request`, and whoever starts it
  can send that. Hive sends it only on the owner's press, and one helper
  asks once per permission, but an agent with a shell can start a helper
  of its own. It cannot answer the prompt, and the prompt names "Hive
  Computer Use", yet it can be on the owner's screen without the owner
  having asked. This happened once while this was built: on 2026-12-01 the
  agent that wrote it sent `request` to a test build by mistake, macOS
  showed its Screen Recording prompt, and System Settings opened. Nothing
  was granted. A prompt the owner did not ask for is answered **Deny**.
- macOS 14 or later only. Linux and Windows need their own revision.
- Hub sessions only; `hive harness chat` in a terminal does not offer the
  tool yet.
- The main display only.
- The console guard is a title heuristic (3.2).
- **The name in System Settings proves nothing.** The helper is signed ad
  hoc, so macOS knows it by its code and the owner knows it by its name
  alone. Any program can ask macOS for a permission under the name "Hive
  Computer Use", and a dishonest agent could build one and ask at the
  moment the owner expects the real question. Hive cannot prevent that. It
  marks a permission done only when the helper it built holds it, so the
  owner's check is: switch it on, and if the card goes on waiting, switch
  it off again, because the switch went to another program. A Developer ID signature would let macOS tell
  the two apart by team; it needs a certificate and is its own decision.
- The store's settings and the console's approvals are not a boundary
  against an agent that forges them (section 2, layer 3); closing that for
  every hard stop is its own task.
- A sub-session is a session: it gets a helper of its own and the helper's
  window asks for it separately. The two-minute pause after a no is per
  project, so it holds across them.
- **What has run together.** The console, the hub and the real helper ran
  together once, in a temporary home (2026-12-01): the card on first open,
  **Set up** building the helper, the mode set to `ask`, and the card's own
  check, which read "Not granted" twice. The owner then pressed **Ask
  macOS** on their own Mac on 2026-12-02, which is how section 3.4 was
  found. The one-step **Set up** that replaced it has run against the mock
  (the card) and against stand-ins (the hub) only: its first run with the
  real `tccutil`, the real helper and the real prompt is the owner's.
- **`hive` is not stripped of a permission it holds.** Hive only says so
  (section 3.4). Until the owner switches it off, an agent's shell has it.
