#!/bin/sh
# Checks the Mac app end to end: the package's tests (HiveKit, and the
# window of Hive.dmg), a release build, and a run
# of the built app against the console's mock (web/hub/mock/server.mjs) on a
# free port. The run goes to Records through the Go menu and to Tasks with a
# real mouse click on the sidebar (through AppKit's hit testing, so nothing
# native may sit over the page), right-clicks the sidebar's Tasks link and a
# bare patch of page (an app's menu must show, not a browser's), loses the
# console while it reloads, has to come back by itself, and clicks a web
# link (an https address: not the console's, and the mock cannot serve it)
# that must open in the browser panel beside the console, not in the
# default browser, before the panel is put away. Finally, notifications open
# a session and a task without reloading the console. In between it puts two
# frames in the page, the way a session's Browser tab frames the agent's dev
# server: a page served on another local port must be fetched (the page's own
# request log says so), and a site on the web must be refused. The app's own
# log and two snapshots are the evidence. The outage follows the app's own progress (the Tasks snapshot on
# disk, the failed reload in its log), not a clock, so a slow first launch
# cannot shift it onto the wrong step. The click asks to bring the app's
# window to the front for a moment, and lands whether or not macOS agrees.
# It never touches the live console on 8765, and a test run remembers
# nothing (-EphemeralRun). Needs Xcode or the command line tools, and Node
# for the mock (without Node only the tests and the build run).
#
# When the built app carries hive (HIVE_BIN=<path>, as a release's does), the
# first launch is checked too (docs/mac-app.md "First launch"): a copy of the
# app whose hive carries the download mark runs as a user with an empty home,
# the button is pressed, and hive must be at that home's ~/.hive/bin/hive,
# signed as hive, without the mark, serving the console the window shows.
# The press also puts hive on the terminal's PATH, which must be one line in
# that home's ~/.zprofile, and installs the services that keep Hive running.
# launchd's jobs belong to the person at this Mac and not to a pretend home,
# so a test run asks hive for the units and installs none: the run must have
# named both units, written neither, and left launchd's own Hive jobs as
# they were. The install itself is first-launch-check.sh's, on a Mac that
# has no Hive (the Mac app check on GitHub runs it).
#
#   apps/macos/scripts/check.sh            the evidence lands in a temporary folder it names
set -eu

here=$(cd "$(dirname "$0")/.." && pwd)
repo=$(cd "$here/../.." && pwd)
app="$here/build/Hive.app"
scratch=$(mktemp -d "${TMPDIR:-/tmp}/hive-mac-check.XXXXXX")
mock=""
pid=""
frames=""

say() { printf '%s\n' "$*" >&2; }
note() { printf '%s %s\n' "$(date '+%H:%M:%S')" "$*" >> "$scratch/check.log"; }
fail() { say "check.sh: $*"; note "FAIL: $*"; say "evidence: $scratch"; exit 1; }
cleanup() {
  [ -n "$pid" ] && kill "$pid" 2>/dev/null || true
  [ -n "$mock" ] && kill "$mock" 2>/dev/null || true
  [ -n "$frames" ] && kill "$frames" 2>/dev/null || true
}
trap cleanup EXIT

say "== tests"
swift test --package-path "$here" >&2

say "== build"
"$here/scripts/build.sh" >/dev/null

# The join screen's step against a stub brain, with the hive-hand the app
# carries (HandJoinTests ran with a stand-in above): a wrong code shows the
# brain's 403, a good one writes device.json. A hive-hand from before
# `hive-hand join` (ADR-070 step 2) is skipped, not failed.
helper="$app/Contents/Helpers/hive-hand"
if [ -x "$helper" ] && "$helper" --help 2>&1 | grep -q 'hive-hand join'; then
  say "== join with the bundled hive-hand"
  HIVE_HAND_BIN="$helper" swift test --package-path "$here" --filter HandJoinTests >&2
else
  say "== join with the bundled hive-hand: skipped (no hive-hand with join in the app)"
fi

# The first launch on a Mac with no Hive, with the hive the app carries. The
# user is a pretend one (HOME and CFFIXED_USER_HOME name an empty folder) in
# a clean environment, so neither this Mac's hive nor a HIVE_HOME of the
# caller's is seen; the port is one where nothing listens. Only the copy's
# bundled hive is marked as downloaded: the app copies that file and never
# runs it, so macOS has nothing to ask about.
# launchd's Hive jobs and the unit file each was loaded from; a label
# launchd does not know has no file.
hive_jobs() {
  for label in hive.daemon hive.hub pulse.daemon pulse.hub; do
    printf '%s: %s\n' "$label" "$(launchctl print "gui/$(id -u)/$label" 2>/dev/null | sed -n 's/^	path = //p' | head -n 1)"
  done
}
first_launch() {
  fhome="$scratch/first-home"
  fport=18931
  while nc -z 127.0.0.1 "$fport" >/dev/null 2>&1; do fport=$((fport + 1)); done
  mkdir -p "$fhome"
  jobs_before=$(hive_jobs)
  cp -R "$app" "$scratch/Hive.app"
  xattr -w com.apple.quarantine "0081;00000000;Safari;" "$scratch/Hive.app/Contents/Helpers/hive"
  env -i HOME="$fhome" CFFIXED_USER_HOME="$fhome" USER="$(id -un)" LOGNAME="$(id -un)" SHELL=/bin/zsh \
    PATH=/usr/bin:/bin:/usr/sbin:/sbin TMPDIR="$scratch/" LANG=en_US.UTF-8 \
    "$scratch/Hive.app/Contents/MacOS/Hive" -EphemeralRun YES -HubPort "$fport" -SetUpHive YES \
    -SnapshotPath "$scratch/first-launch.png" -QuitAfterSnapshot YES -QuitAfter 120 >/dev/null 2>&1 &
  pid=$!
  note "first launch: app started (pid $pid, port $fport)"
  i=0
  while kill -0 "$pid" 2>/dev/null; do
    i=$((i + 1)); [ $i -lt 280 ] || fail "first launch: the app did not quit"; sleep 0.5
  done
  wait "$pid" && code=0 || code=$?
  pid=""
  [ "$code" = 0 ] || fail "first launch: the app exited with $code"
  installed="$fhome/.hive/bin/hive"
  [ -x "$installed" ] || fail "first launch: no hive at $installed"
  say "  ok: hive is at ~/.hive/bin/hive of the new home"
  codesign -d -r- "$installed" 2>&1 | tr -d '"' | grep -q 'designated => identifier hive' ||
    fail "first launch: $installed is not signed as hive (ADR-035)"
  say "  ok: signed as hive"
  if xattr -p com.apple.quarantine "$installed" >/dev/null 2>&1; then
    fail "first launch: $installed carries the download mark"
  fi
  say "  ok: no download mark"
  grep -q "Serving on http://127.0.0.1:$fport " "$fhome/.hive/logs/hub-app.log" 2>/dev/null ||
    fail "first launch: hive did not serve the console on $fport (see first-home/.hive/logs/hub-app.log)"
  size=$(wc -c < "$scratch/first-launch.png" 2>/dev/null || echo 0)
  [ "$size" -gt 20000 ] || fail "first launch: the console's first page was never shown (first-launch.png: $size bytes)"
  say "  ok: the console opened on port $fport"
  setup_log="$fhome/.hive/logs/setup.log"
  # Single quotes on purpose: the profile holds the words $HOME and $PATH.
  # shellcheck disable=SC2016
  grep -qxF 'export PATH="$HOME/.hive/bin:$PATH"' "$fhome/.zprofile" 2>/dev/null ||
    fail "first launch: the new home's ~/.zprofile does not put ~/.hive/bin on the PATH (see first-home/.hive/logs/setup.log)"
  [ "$(grep -c 'hive/bin' "$fhome/.zprofile")" = 1 ] ||
    fail "first launch: the new home's ~/.zprofile names ~/.hive/bin more than once"
  say "  ok: one line in ~/.zprofile puts hive on the terminal's PATH"
  grep -qF "a test run: the services were shown and not installed" "$setup_log" 2>/dev/null ||
    fail "first launch: the set-up did not get as far as the services (see first-home/.hive/logs/setup.log)"
  for unit in hive.daemon hive.hub; do
    grep -qF "launchd service file: $fhome/Library/LaunchAgents/$unit.plist" "$setup_log" ||
      fail "first launch: hive did not name the unit $unit for the new home (see first-home/.hive/logs/setup.log)"
    [ ! -e "$fhome/Library/LaunchAgents/$unit.plist" ] ||
      fail "first launch: a test run wrote the launchd unit $fhome/Library/LaunchAgents/$unit.plist"
  done
  grep -qF -- "--port $fport " "$setup_log" ||
    fail "first launch: the console's service was not asked for on port $fport (see first-home/.hive/logs/setup.log)"
  [ "$(hive_jobs)" = "$jobs_before" ] ||
    fail "first launch: launchd's Hive jobs changed during a test run. Before: $jobs_before. Now: $(hive_jobs)"
  say "  ok: the services were shown for the new home and none was installed; launchd's Hive jobs are as they were"
  # Tens of megabytes each: the evidence is the log and the snapshot.
  rm -rf "$scratch/Hive.app"
  rm -f "$installed"
}
if [ -x "$app/Contents/Helpers/hive" ]; then
  say "== first launch with the bundled hive"
  first_launch
else
  say "== first launch with the bundled hive: skipped (the app carries none; build with HIVE_BIN=<path>)"
fi

if ! command -v node >/dev/null 2>&1; then
  say "== run: skipped (no node for the mock console)"
  exit 0
fi

# The mock serves the console's static export (MOCK_STATIC=out), which is a
# build product nobody commits: on a fresh clone web/hub/out is missing, every
# page is a 404 and the app would only time out on its way to Tasks. Build it
# here when it is missing, or say what to run.
hub="$repo/web/hub"
if [ ! -f "$hub/out/index.html" ]; then
  if [ ! -d "$hub/node_modules" ] || ! command -v npm >/dev/null 2>&1; then
    fail "web/hub/out/index.html is missing: run npm ci && npm run build in web/hub"
  fi
  say "== console export (web/hub/out is missing: npm run build)"
  (cd "$hub" && npm run build) > "$scratch/console-build.log" 2>&1 ||
    fail "npm run build in web/hub failed (see console-build.log)"
  [ -f "$hub/out/index.html" ] ||
    fail "npm run build in web/hub wrote no out/index.html (see console-build.log)"
fi

port=$(node -e 'const s=require("net").createServer();s.listen(0,"127.0.0.1",()=>{console.log(s.address().port);s.close()})')
console="http://127.0.0.1:$port/"
# The app logs under its bundle identifier (AppIdentity.bundleID): read it
# from the build, so the log query and the message match below cannot drift
# from what build.sh stamped.
bundle_id=$(/usr/libexec/PlistBuddy -c 'Print :CFBundleIdentifier' "$app/Contents/Info.plist") ||
  fail "no CFBundleIdentifier in $app/Contents/Info.plist"
subsystem="subsystem == \"$bundle_id\""
start_mock() {
  (cd "$repo/web/hub" && exec env MOCK_STATIC=out HIVE_HUB_PORT="$port" node mock/server.mjs) >> "$scratch/mock.log" 2>&1 &
  mock=$!
  i=0
  until curl -fs -o /dev/null "${console}api/v1/health"; do
    i=$((i + 1)); [ $i -lt 80 ] || fail "the mock console did not start (see mock.log)"; sleep 0.25
  done
  note "mock up (pid $mock)"
}
stop_mock() {
  kill "$mock"; wait "$mock" 2>/dev/null || true; mock=""
  i=0
  while curl -s -o /dev/null "${console}api/v1/health"; do
    i=$((i + 1)); [ $i -lt 40 ] || fail "the mock console still answers after being stopped"; sleep 0.25
  done
  note "mock down"
}
# Waits up to $2 seconds for the app to have logged $1 (the unified log lags
# a little behind the app).
wait_logged() {
  i=0
  until /usr/bin/log show --start "$since" --predicate "$subsystem" --style compact 2>/dev/null | grep -qF "$1"; do
    i=$((i + 1)); [ $i -lt "$2" ] || return 1; sleep 1
  done
}

# A web link for the panel: https on the mock's port is not the console
# (the console is http), so it opens beside; the mock speaks no TLS, so the
# panel reports the page did not load - the route is what is checked.
beside="https://127.0.0.1:$port/"

# A page on another local port, for a frame: what a session's Browser tab
# shows is the agent's dev server, which is never the console's own port.
# Every request it gets is written down; a frame the app cancels asks for
# nothing. The web address is a reserved name (.test never resolves): the
# app must refuse it before anything is looked up.
frame_port=$(node -e 'const s=require("net").createServer();s.listen(0,"127.0.0.1",()=>{console.log(s.address().port);s.close()})')
framed="http://127.0.0.1:$frame_port/"
web_frame="https://example.test/"
node -e '
  const { createServer } = require("http");
  const { appendFileSync } = require("fs");
  const [port, log] = process.argv.slice(1);
  createServer((req, res) => {
    appendFileSync(log, req.method + " " + req.url + "\n");
    res.writeHead(200, { "content-type": "text/html; charset=utf-8" });
    res.end("<!doctype html><title>framed</title><p>A page on another local port.</p>");
  }).listen(Number(port), "127.0.0.1");
' "$frame_port" "$scratch/frame-requests.log" >> "$scratch/frame-server.log" 2>&1 &
frames=$!
i=0
until curl -fs -o /dev/null "${framed}up"; do
  i=$((i + 1)); [ $i -lt 40 ] || fail "the page for the frame did not start (see frame-server.log)"; sleep 0.25
done

say "== run against the mock on $console"
start_mock
since=$(date '+%Y-%m-%d %H:%M:%S')
chat_id=chat-20261018T100200-b9c0de
# The clock starts when the first page loads. Allow for the first menu to
# close after the snapshot, and for log show to catch up before the restart.
"$app/Contents/MacOS/Hive" -EphemeralRun YES -HubURL "$console" -QuitAfter 60 \
  -Commands "1:go /records/;2:clicklink /tasks/;3:snapshot $scratch/tasks.png;4:rightclicklink /tasks/;8:rightclick 1100 700;10:reload;\
30:snapshot $scratch/back.png;30.4:addframe $framed;30.7:addframe $web_frame;31:addlink $beside blank;32:clicklink $beside;35:beside;\
36:notification /chat/?id=$chat_id;38:notification /chat/?task=TASK-002;40:quit" >/dev/null 2>&1 &
pid=$!
note "app started (pid $pid)"
i=0
until [ -s "$scratch/tasks.png" ]; do
  kill -0 "$pid" 2>/dev/null || fail "the app ended before it reached Tasks"
  i=$((i + 1)); [ $i -lt 120 ] || fail "the app did not reach Tasks in 30 s"; sleep 0.25
done
note "tasks.png written"
stop_mock                                                 # the console goes away before the reload...
wait_logged "load failed" 20 || fail "the reload did not fail while the console was down"
note "the reload failed"
start_mock                                                # ...and comes back
i=0
while kill -0 "$pid" 2>/dev/null; do
  i=$((i + 1)); [ $i -lt 150 ] || fail "the app did not quit"; sleep 0.5
done
wait "$pid" && code=0 || code=$?
pid=""
note "app ended with $code"
[ "$code" = 0 ] || fail "the app exited with $code"
wait_logged "test hook: quit" 10 || true
/usr/bin/log show --start "$since" --predicate "$subsystem" --style compact \
  > "$scratch/app.log" 2>/dev/null || true

# Each message must appear, in this order: the whole message (expect) or its
# beginning (expect_prefix); a message is what follows the app's category.
match() {
  awk -v want="$2" -v how="$1" -v id="$bundle_id" '
    BEGIN { gsub(/\./, "\\.", id); head = "^.*\\] \\[" id ":[a-z]+\\] " }
    found { print; next }
    {
      message = $0
      sub(head, "", message)
      if ((how == "whole" && message == want) || (how == "prefix" && index(message, want) == 1)) found = 1
    }
    END { exit found ? 0 : 1 }' "$scratch/remaining.log" > "$scratch/rest.log" || fail "never logged: $2"
  mv "$scratch/rest.log" "$scratch/remaining.log"
  say "  ok: $2"
}
expect() { match whole "$1"; }
expect_prefix() { match prefix "$1"; }
cp "$scratch/app.log" "$scratch/remaining.log"
expect "state: ready($console)"
expect "showing $console"
expect "page /records"
expect "test hook: click lands on ConsoleWebView"
expect "page /tasks"
expect "snapshot written to $scratch/tasks.png"
expect "test hook: right-click lands on ConsoleWebView"
expect_prefix "context menu: Open in New Tab | Copy Link"
expect "test hook: right-click lands on ConsoleWebView"
expect "context menu: (none)"
expect_prefix "load failed"
expect_prefix "state: reconnecting($console"
expect "state: ready($console)"
expect "showing ${console}tasks/"
expect "snapshot written to $scratch/back.png"
expect "test hook: click lands on ConsoleWebView"
expect "beside $beside"
expect_prefix "load failed"
expect "beside away"
# The task has no sidebar link. Both notifications must land in the same
# document: page logs a route change, showing logs a document commit.
if grep -qF "showing $console" "$scratch/remaining.log"; then
  fail "a notification reloaded the console"
fi
expect "page /chat?id=$chat_id"
expect "page /chat?task=TASK-002"

for shot in tasks back; do
  size=$(wc -c < "$scratch/$shot.png" 2>/dev/null || echo 0)
  [ "$size" -gt 20000 ] || fail "$shot.png is missing or blank ($size bytes)"
done

# The frames, apart from the order above (a snapshot may be written a moment
# after the frame that follows it): the local page was asked for by the app,
# and the site on the web was refused.
grep -qx 'GET /' "$scratch/frame-requests.log" 2>/dev/null ||
  fail "a frame to a page on another local port ($framed) was never fetched: a session's Browser tab would stay empty (see frame-requests.log)"
say "  ok: a frame fetched $framed"
grep -qF "refused a frame's navigation to $web_frame" "$scratch/app.log" ||
  fail "a frame to a site on the web ($web_frame) was not refused"
say "  ok: refused a frame's navigation to $web_frame"

# The app keeps itself current (docs/mac-app.md "Keeping the app current"):
# a copy of the app, made 0.0.1, runs from an Applications folder of the
# scratch as a pretend user (HOME and CFFIXED_USER_HOME name an empty folder)
# against the mock on the free port, so neither ~/.hive nor port 8765 is
# touched. Its releases are a folder laid out as GitHub serves them
# (-AppReleaseBase), whose newest release carries a Hive.dmg of 0.0.2 signed
# as build.sh signs the app. The first run must find it and say the quiet
# line; the second presses Update (-AppUpdateInstall YES) and must leave
# 0.0.2 in place, opened again, with the old app removed by its next launch.
update_app() {
  upd="$scratch/update"
  uhome="$upd/home"
  mkdir -p "$uhome" "$upd/Applications" "$upd/build"
  version_as() { # app version
    /usr/libexec/PlistBuddy -c "Set :CFBundleShortVersionString $2" "$1/Contents/Info.plist"
    codesign --force --sign - --identifier "$bundle_id" --requirements "=designated => identifier \"$bundle_id\"" \
      --options runtime --entitlements "$here/Resources/Hive.entitlements" "$1" 2>/dev/null ||
      fail "update: could not sign $1 again"
  }
  ditto "$app" "$upd/Applications/Hive.app"
  version_as "$upd/Applications/Hive.app" 0.0.1
  ditto "$app" "$upd/build/Hive.app"
  version_as "$upd/build/Hive.app" 0.0.2
  releases="$upd/releases"
  mkdir -p "$releases/download/v0.0.2" "$releases/latest/download"
  hdiutil create -quiet -srcfolder "$upd/build/Hive.app" -volname Hive -format UDZO -ov "$releases/download/v0.0.2/Hive.dmg" ||
    fail "update: hdiutil could not make the release's Hive.dmg"
  rm -rf "$upd/build"
  {
    printf '%s  hive-v0.0.2-aarch64-apple-darwin.tar.gz\n' "$(printf a | shasum -a 256 | cut -d ' ' -f 1)"
    printf '%s  Hive.dmg\n' "$(shasum -a 256 < "$releases/download/v0.0.2/Hive.dmg" | cut -d ' ' -f 1)"
  } > "$releases/latest/download/SHA256SUMS"
  cp "$releases/latest/download/SHA256SUMS" "$releases/download/v0.0.2/"

  run_copy() { # name extra-arguments...
    name=$1; shift
    env -i HOME="$uhome" CFFIXED_USER_HOME="$uhome" USER="$(id -un)" LOGNAME="$(id -un)" SHELL=/bin/zsh \
      PATH=/usr/bin:/bin:/usr/sbin:/sbin TMPDIR="$upd/" LANG=en_US.UTF-8 \
      "$upd/Applications/Hive.app/Contents/MacOS/Hive" -EphemeralRun YES -HubURL "$console" \
      -AppReleaseBase "$releases" "$@" >/dev/null 2>&1 &
    pid=$!
    note "update: $name started (pid $pid)"
  }
  wait_gone() { # pid what
    i=0
    while kill -0 "$1" 2>/dev/null; do
      i=$((i + 1)); [ $i -lt 180 ] || fail "update: $2 did not quit"; sleep 0.5
    done
  }

  since=$(date '+%Y-%m-%d %H:%M:%S')
  # -AppUpdateEvery 4 stands in for the hour, so the look while the app
  # runs comes round inside the run.
  run_copy "the look" -QuitAfter 30 -AppUpdateEvery 4 \
    -Commands "1:snapshot $scratch/update-line.png;3:menusnapshot $scratch/update-menu.png;5:updatedialog $scratch/update-dialog.png;9:quit"
  wait_gone "$pid" "the app that looked"
  wait "$pid" 2>/dev/null || true
  pid=""
  wait_logged "test hook: quit" 10 || true
  /usr/bin/log show --start "$since" --predicate "$subsystem" --style compact > "$scratch/update-look.log" 2>/dev/null || true
  cp "$scratch/update-look.log" "$scratch/remaining.log"
  expect_prefix "launched: Hive.app 0.0.1 (pid "
  expect "app update: found v0.0.2 (running 0.0.1)"
  expect "app update: said Hive.app 0.0.2 is available; this one is 0.0.1."
  expect "menu snapshot written to $scratch/update-menu.png"
  expect_prefix "app update: asked Update Hive.app to 0.0.2 and restart? First Hive downloads Hive.dmg of v0.0.2"
  expect "dialog snapshot written to $scratch/update-dialog.png"
  grep -qF "app update: the hourly look" "$scratch/update-look.log" ||
    fail "update: the app did not look again while it ran"
  say "  ok: app update: the hourly look"
  [ "$(grep -c 'app update: said Hive.app 0.0.2 is available' "$scratch/update-look.log")" = 1 ] ||
    fail "update: the line was said more than once for one release"
  say "  ok: the line was said once"
  [ "$(/usr/libexec/PlistBuddy -c 'Print :CFBundleShortVersionString' "$upd/Applications/Hive.app/Contents/Info.plist")" = 0.0.1 ] ||
    fail "update: the app changed without being asked"

  since=$(date '+%Y-%m-%d %H:%M:%S')
  run_copy "the update" -QuitAfter 40 -AppUpdateInstall YES -Commands "2:snapshot $scratch/update-done.png"
  wait_gone "$pid" "the app that updated"
  wait "$pid" 2>/dev/null || true
  pid=""
  # The new app is not this script's child: find it in the log, wait for it.
  i=0
  until /usr/bin/log show --start "$since" --predicate "$subsystem" --style compact 2>/dev/null | grep -q 'launched: Hive.app 0.0.2 (pid'; do
    i=$((i + 1)); [ $i -lt 30 ] || fail "update: the new app was never opened"; sleep 1
  done
  newpid=$(/usr/bin/log show --start "$since" --predicate "$subsystem" --style compact 2>/dev/null |
    grep -o 'launched: Hive.app 0.0.2 (pid [0-9]*' | head -1 | sed 's/.*pid //')
  pid=$newpid
  wait_gone "$newpid" "the new app"
  pid=""
  /usr/bin/log show --start "$since" --predicate "$subsystem" --style compact > "$scratch/update-install.log" 2>/dev/null || true
  cp "$scratch/update-install.log" "$scratch/remaining.log"
  expect "app update: found v0.0.2 (running 0.0.1)"
  expect "test hook: Update Hive.app"
  expect_prefix "app update: installed 0.0.2 at "
  expect "app update: relaunching"
  expect "launched: Hive.app 0.0.2 (pid $newpid)"
  expect_prefix "app update: removed .Hive.app.update-"
  expect "app update: updated from 0.0.1"
  expect "app update: up to date (v0.0.2, running 0.0.2)"
  placed="$upd/Applications/Hive.app"
  [ "$(/usr/libexec/PlistBuddy -c 'Print :CFBundleShortVersionString' "$placed/Contents/Info.plist")" = 0.0.2 ] ||
    fail "update: Applications/Hive.app is not 0.0.2"
  codesign --verify --strict "$placed" || fail "update: the app put in place does not pass codesign --verify"
  say "  ok: Hive.app 0.0.2 is in place, signed as the app it replaced"
  leftover=$(find "$upd/Applications" -maxdepth 1 -name '.Hive.app.update-*' | head -1)
  [ -z "$leftover" ] || fail "update: $leftover was left beside the app"
  [ ! -e "$uhome/.hive" ] || fail "update: the pretend home got a .hive"
  say "  ok: nothing left beside it, no ~/.hive written"
  rm -rf "$upd/Applications" "$releases"
}
say "== the app updates itself from a release in a folder"
update_app
grep -qF "app update: said Hive.app is now on 0.0.2." "$scratch/update-install.log" ||
  fail "update: the new app did not say it is now on 0.0.2"
say "  ok: app update: said Hive.app is now on 0.0.2."
for shot in update-line update-menu update-dialog update-done; do
  size=$(wc -c < "$scratch/$shot.png" 2>/dev/null || echo 0)
  [ "$size" -gt 5000 ] || fail "$shot.png is missing or blank ($size bytes)"
done
say "Hive.app check passed (snapshots in $scratch)"
