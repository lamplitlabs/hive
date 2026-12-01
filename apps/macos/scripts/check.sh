#!/bin/sh
# Checks the Mac app end to end: the HiveKit tests, a release build, and a run
# of the built app against the console's mock (web/hub/mock/server.mjs) on a
# free port. The run goes to Records through the Go menu and to Tasks with a
# real mouse click on the sidebar (through AppKit's hit testing, so nothing
# native may sit over the page), right-clicks the sidebar's Tasks link and a
# bare patch of page (an app's menu must show, not a browser's), loses the
# console while it reloads, has to come back by itself, and clicks a web
# link (an https address: not the console's, and the mock cannot serve it)
# that must open in the browser panel beside the console, not in the
# default browser, before the panel is put away; the app's own log and two
# snapshots are the evidence. The outage follows the app's own progress (the Tasks snapshot on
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
#
#   apps/macos/scripts/check.sh            the evidence lands in a temporary folder it names
set -eu

here=$(cd "$(dirname "$0")/.." && pwd)
repo=$(cd "$here/../.." && pwd)
app="$here/build/Hive.app"
scratch=$(mktemp -d "${TMPDIR:-/tmp}/hive-mac-check.XXXXXX")
mock=""
pid=""

say() { printf '%s\n' "$*" >&2; }
note() { printf '%s %s\n' "$(date '+%H:%M:%S')" "$*" >> "$scratch/check.log"; }
fail() { say "check.sh: $*"; note "FAIL: $*"; say "evidence: $scratch"; exit 1; }
cleanup() {
  [ -n "$pid" ] && kill "$pid" 2>/dev/null || true
  [ -n "$mock" ] && kill "$mock" 2>/dev/null || true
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
first_launch() {
  fhome="$scratch/first-home"
  fport=18931
  while nc -z 127.0.0.1 "$fport" >/dev/null 2>&1; do fport=$((fport + 1)); done
  mkdir -p "$fhome"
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

say "== run against the mock on $console"
start_mock
since=$(date '+%Y-%m-%d %H:%M:%S')
# The commands' clock starts when the first page has loaded.
"$app/Contents/MacOS/Hive" -EphemeralRun YES -HubURL "$console" -QuitAfter 60 \
  -Commands "1:go /records/;2:clicklink /tasks/;3:snapshot $scratch/tasks.png;4:rightclicklink /tasks/;6:rightclick 700 500;8:reload;16:snapshot $scratch/back.png;17:addlink $beside blank;18:clicklink $beside;21:beside;23:quit" >/dev/null 2>&1 &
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

for shot in tasks back; do
  size=$(wc -c < "$scratch/$shot.png" 2>/dev/null || echo 0)
  [ "$size" -gt 20000 ] || fail "$shot.png is missing or blank ($size bytes)"
done
say "Hive.app check passed (snapshots in $scratch)"
