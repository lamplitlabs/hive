#!/bin/sh
# The first launch on a Mac that has no Hive, for real (docs/mac-app.md
# "First launch"). Hive.app's "Set up Hive on this Mac" is pressed as the
# person at this Mac, in their own home and under their own launchd, and
# the one press must leave Hive installed and kept running:
#
#   - hive at ~/.hive/bin/hive, signed as hive, without the download mark
#   - the store
#   - one line in the login profile of the person's shell, what was in the
#     profile before still there byte for byte, and a new login shell that
#     finds hive
#   - the two launchd services, hive.daemon and hive.hub, loaded and running
#   - the console's first page loaded in the window, from the service (the
#     app started no console of its own); a picture of the window is kept
#     when this Mac can draw one
#   - after the app has quit: the console still answering, the runner
#     alive, and the console itself saying that it is the service's and
#     that both services are present and loaded, which is what ticks "Keep
#     Hive running" on its first-steps card
#   - the app opened a second time: it shows that console again, sets
#     nothing up and starts no console of its own
#
# check.sh presses the same button as a pretend user and stops short of
# launchd, because launchd's jobs belong to the person at the Mac and not to
# a pretend home. This script is the other half, and it is not for a Mac
# anyone uses Hive on: IT INSTALLS HIVE ON THE MAC IT RUNS ON, and removes
# it again when it ends. So it runs only when told to, and only where there
# is nothing of Hive to disturb:
#
#   apps/macos/scripts/first-launch-check.sh --on-this-mac --dmg <Hive.dmg>
#   apps/macos/scripts/first-launch-check.sh --on-this-mac --app <Hive.app>
#     --evidence <dir>   keep the logs and the picture of the window there
#                        (a temporary folder it names when left out)
#
# It refuses with status 2, having changed nothing, when this Mac has a
# Hive home (~/.hive, ~/.pulse, HIVE_HOME), a hive where the app would find
# one, a unit file or a launchd job with one of Hive's names, something on
# port 8765, settings or stored pages of Hive.app, or a profile that names
# ~/.hive/bin already. Whatever of Hive is on the Mac when it ends is
# therefore what this run put there, and that is what it removes.
#
# The Mac app check on GitHub runs it on a runner, with the app the
# release's script built (.github/workflows/mac-app-check.yml).
set -eu

uid=$(id -u)
labels="hive.daemon hive.hub pulse.daemon pulse.hub"
port=8765
consent=0 dmg="" source_app="" evidence=""
started=0 pid="" mount="" work="" bundle_id="" profile_was="" profile_dir_was="" app_data="" saved_state=""

say() { printf '%s\n' "$*" >&2; }
usage() {
  say "usage: first-launch-check.sh --on-this-mac (--dmg <Hive.dmg> | --app <Hive.app>) [--evidence <dir>]"
  say "It installs Hive on this Mac for real and removes it again; it refuses on a Mac that has Hive."
  exit "${1:-2}"
}
# Before anything was touched.
refuse() {
  say "first-launch-check.sh: $*"
  say "Nothing was changed."
  exit 2
}

while [ $# -gt 0 ]; do
  case "$1" in
    --on-this-mac) consent=1 ;;
    --dmg) [ $# -ge 2 ] || usage; dmg=$2; shift ;;
    --app) [ $# -ge 2 ] || usage; source_app=$2; shift ;;
    --evidence) [ $# -ge 2 ] || usage; evidence=$2; shift ;;
    -h | --help) usage 0 ;;
    *) say "first-launch-check.sh: unknown argument $1"; usage ;;
  esac
  shift
done

[ "$(uname -s)" = Darwin ] || refuse "this is not a Mac."
[ "$consent" = 1 ] || refuse "this check installs Hive on the Mac it runs on and removes it again. Say --on-this-mac when that is what you want."
[ -n "${HOME:-}" ] && [ -d "$HOME" ] || refuse "HOME names no folder."
if [ -n "$dmg" ] && [ -n "$source_app" ]; then usage; fi
if [ -z "$dmg" ] && [ -z "$source_app" ]; then usage; fi
[ -z "$dmg" ] || [ -f "$dmg" ] || refuse "there is no disk image at $dmg."
[ -z "$source_app" ] || [ -d "$source_app" ] || refuse "there is no app at $source_app."

agents="$HOME/Library/LaunchAgents"
hive="$HOME/.hive/bin/hive"

# The shell the app goes by (HiveKit/ShellPath.swift userShell): SHELL, else
# the account's. Its login profile and the line are ShellPath's too.
shell=${SHELL:-}
[ -n "$shell" ] || shell=$(dscl . -read "/Users/$(id -un)" UserShell 2>/dev/null | awk '{print $2}')
[ -n "$shell" ] || shell=/bin/zsh
case "$(basename "$shell")" in
  bash)
    # A login bash reads the first of these that is there, and no other.
    profile="$HOME/.bash_profile"
    for name in .bash_profile .bash_login .profile; do
      if [ -e "$HOME/$name" ]; then profile="$HOME/$name"; break; fi
    done
    ;;
  fish) profile="$HOME/.config/fish/config.fish" ;;
  sh | dash | ksh) profile="$HOME/.profile" ;;
  *) profile="$HOME/.zprofile" ;;
esac
# Single quotes on purpose: the profile holds the words $HOME and $PATH.
# shellcheck disable=SC2016
case "$(basename "$shell")" in
  fish) line='fish_add_path "$HOME/.hive/bin"' ;;
  *) line='export PATH="$HOME/.hive/bin:$PATH"' ;;
esac

# Everything of Hive this Mac has, said together. Reads only.
found=""
has() {
  found="${found}  - $*
"
}
[ -z "${HIVE_HOME:-}" ] || has "HIVE_HOME is set ($HIVE_HOME)"
[ -z "${PULSE_HOME:-}" ] || has "PULSE_HOME is set ($PULSE_HOME)"
for dir in "$HOME/.hive" "$HOME/.pulse"; do
  if [ -e "$dir" ] || [ -L "$dir" ]; then has "$dir is there"; fi
done
# Where the app looks for a hive besides the home (HiveKit/Setup.swift defaultBinary).
for bin in "$HOME/.cargo/bin/hive" /opt/homebrew/bin/hive /usr/local/bin/hive; do
  if [ -e "$bin" ] || [ -L "$bin" ]; then has "$bin is there"; fi
done
for label in $labels; do
  if [ -e "$agents/$label.plist" ] || [ -L "$agents/$label.plist" ]; then has "$agents/$label.plist is there"; fi
  # 113 is launchd's "Could not find service". Anything else that is not a
  # yes is no answer, and no answer is not a no.
  code=0
  launchctl print "gui/$uid/$label" > /dev/null 2>&1 || code=$?
  case "$code" in
    113) ;;
    0) has "launchd runs $label" ;;
    *) has "launchd did not say whether it runs $label (launchctl print ended with $code)" ;;
  esac
done
if nc -z 127.0.0.1 "$port" > /dev/null 2>&1; then has "something answers on port $port"; fi
if [ -e "$profile" ] && grep -q '\.hive/bin' "$profile"; then has "$profile names ~/.hive/bin already"; fi
if [ -n "$found" ]; then
  say "first-launch-check.sh: this Mac is not one without Hive:"
  printf '%s' "$found" >&2
  refuse "this check is for a Mac that has never had Hive."
fi

fail() {
  say "first-launch-check.sh: $*"
  exit 1
}
# What the run left, kept for whoever reads the result: Hive's logs, the
# app's own log and what launchd says of the two services.
collect() {
  for name in setup.log hub.log daemon.log hub-app.log; do
    if [ -f "$HOME/.hive/logs/$name" ]; then cp "$HOME/.hive/logs/$name" "$evidence/$name" 2> /dev/null || true; fi
  done
  if [ -n "$bundle_id" ] && [ ! -s "$evidence/app.log" ]; then
    /usr/bin/log show --last 15m --predicate "subsystem == \"$bundle_id\"" --style compact \
      > "$evidence/app.log" 2> /dev/null || true
  fi
  for label in hive.daemon hive.hub; do
    launchctl print "gui/$uid/$label" > "$evidence/launchd-$label.txt" 2>&1 || true
  done
}
# Hive was not on this Mac when the check began (it refuses otherwise), so
# everything of Hive's here now is what this run put here.
remove_hive() {
  say "== Removing Hive from this Mac again"
  if [ -x "$hive" ]; then
    "$hive" service uninstall >> "$evidence/remove.log" 2>&1 || true
  fi
  for label in $labels; do
    launchctl bootout "gui/$uid/$label" >> "$evidence/remove.log" 2>&1 || true
    rm -f "$agents/$label.plist"
  done
  # launchd may still be stopping a service when bootout returns, and a
  # runner that is stopping still writes into its home: wait until launchd
  # knows neither before the home is removed.
  i=0
  while [ $i -lt 45 ]; do
    busy=""
    for label in $labels; do
      if launchctl print "gui/$uid/$label" > /dev/null 2>&1; then busy="$busy $label"; fi
    done
    [ -n "$busy" ] || break
    i=$((i + 1))
    sleep 1
  done
  rm -rf "${HOME:?}/.hive" || true
  if [ -e "$HOME/.hive" ]; then
    sleep 3
    rm -rf "${HOME:?}/.hive" || true
  fi
  # The profile as it was: its bytes written back into the same file (a link
  # stays a link), or the file gone when the run made it.
  if [ "$profile_was" = there ]; then
    cat "$work/profile.before" > "$profile" || say "first-launch-check.sh: could not write $profile back; the line Hive.app added is still at its end"
  elif [ "$profile_was" = missing ]; then
    rm -f "$profile"
    # The folder the app made for it (fish keeps its file in one), when empty.
    if [ "$profile_dir_was" = missing ]; then rmdir "$(dirname "$profile")" 2> /dev/null || true; fi
  fi
  if [ -n "$bundle_id" ]; then
    defaults delete "$bundle_id" > /dev/null 2>&1 || true
    for kept in $app_data; do rm -rf "${HOME:?}/$kept" || true; done
    if [ -n "$saved_state" ]; then rm -rf "$saved_state" || true; fi
  fi
  left=""
  for label in $labels; do
    if launchctl print "gui/$uid/$label" > /dev/null 2>&1; then left="$left launchd still runs $label;"; fi
    if [ -e "$agents/$label.plist" ]; then left="$left $agents/$label.plist is still there;"; fi
  done
  if [ -e "$HOME/.hive" ]; then left="$left $HOME/.hive is still there;"; fi
  if [ -f "$profile" ] && grep -q '\.hive/bin' "$profile"; then left="$left $profile still names ~/.hive/bin;"; fi
  if [ -n "$left" ]; then
    say "first-launch-check.sh: Hive could not be removed whole:$left"
    return 1
  fi
  say "  ok: the services, the program, the store, the line in the profile, and the app's settings and stored pages are gone"
}
finish() {
  code=$?
  trap - EXIT
  if [ -n "$pid" ]; then kill "$pid" 2> /dev/null || true; fi
  if [ -n "$mount" ]; then
    hdiutil detach "$mount" > /dev/null 2>&1 || hdiutil detach -force "$mount" > /dev/null 2>&1 || true
  fi
  if [ "$started" = 1 ]; then
    collect
    remove_hive || code=1
    say "evidence: $evidence"
  fi
  if [ -n "$work" ]; then rm -rf "$work"; fi
  exit "$code"
}
trap finish EXIT
trap 'exit 1' HUP INT TERM

work=$(mktemp -d "${TMPDIR:-/tmp}/hive-first-launch.XXXXXX")
if [ -z "$evidence" ]; then evidence=$(mktemp -d "${TMPDIR:-/tmp}/hive-first-launch-evidence.XXXXXX"); fi
mkdir -p "$evidence"
evidence=$(cd "$evidence" && pwd)

# The app, copied off its disk image as dragging it onto Applications does.
if [ -n "$dmg" ]; then
  mkdir "$work/image"
  hdiutil attach "$dmg" -readonly -nobrowse -noautoopen -mountpoint "$work/image" > /dev/null ||
    fail "could not open $dmg"
  mount="$work/image"
  source_app="$mount/Hive.app"
  [ -d "$source_app" ] || fail "$dmg holds no Hive.app"
fi
[ -x "$source_app/Contents/MacOS/Hive" ] || fail "$source_app is not Hive.app"
[ -x "$source_app/Contents/Helpers/hive" ] ||
  fail "$source_app carries no hive, so it has nothing to set up (a release's app does; build with HIVE_BIN=<path>)"
bundle_id=$(/usr/libexec/PlistBuddy -c 'Print :CFBundleIdentifier' "$source_app/Contents/Info.plist") ||
  fail "no CFBundleIdentifier in $source_app/Contents/Info.plist"
# The identifier names folders that are removed at the end: it must be one.
case "$bundle_id" in
  "" | */* | .* | *" "*) fail "the app's CFBundleIdentifier is '$bundle_id', which is not an identifier" ;;
  *.*) ;;
  *) fail "the app's CFBundleIdentifier is '$bundle_id', which is not an identifier" ;;
esac
if defaults read "$bundle_id" > /dev/null 2>&1; then
  refuse "Hive.app has settings on this Mac (defaults read $bundle_id), so the app was used here before."
fi
# What macOS keeps for an app that showed pages, by the app's identifier.
app_data="Library/Caches/$bundle_id Library/WebKit/$bundle_id Library/HTTPStorages/$bundle_id Library/HTTPStorages/$bundle_id.binarycookies"
saved_state="$HOME/Library/Saved Application State/$bundle_id.savedState"
for kept in $app_data; do
  if [ -e "$HOME/$kept" ]; then
    refuse "$HOME/$kept is there, so Hive.app was used on this Mac before."
  fi
done
if [ -e "$saved_state" ]; then
  refuse "$saved_state is there, so Hive.app was used on this Mac before."
fi
mkdir "$work/Applications"
cp -R "$source_app" "$work/Applications/Hive.app" || fail "could not copy the app"
app="$work/Applications/Hive.app"
if [ -n "$mount" ]; then
  hdiutil detach "$mount" > /dev/null 2>&1 || hdiutil detach -force "$mount" > /dev/null 2>&1 || true
  mount=""
fi
# The hive a download carries is marked by macOS. Only that file is marked
# here: the app copies it and never runs it, so macOS has nothing to ask.
xattr -w com.apple.quarantine "0081;00000000;Safari;" "$app/Contents/Helpers/hive"

if [ -e "$profile" ]; then
  cp "$profile" "$work/profile.before" || fail "could not read $profile"
  profile_was=there
else
  profile_was=missing
fi
if [ -d "$(dirname "$profile")" ]; then profile_dir_was=there; else profile_dir_was=missing; fi

# Asked once more, now that the app is copied: what is removed at the end is
# removed because it was not here when the launch began.
if [ -e "$HOME/.hive" ] || [ -L "$HOME/.hive" ]; then
  refuse "$HOME/.hive appeared while the app was being copied."
fi
for label in $labels; do
  if [ -e "$agents/$label.plist" ] || [ -L "$agents/$label.plist" ]; then
    refuse "$agents/$label.plist appeared while the app was being copied."
  fi
done

say "== First launch on this Mac (home $HOME, shell $shell)"
# From here on Hive is being put on this Mac, and finish takes it off again.
started=1
# The button is pressed once the welcome shows. The app runs its commands
# only from the moment the console's first page has loaded in its window:
# 20 seconds later it takes a picture of the window, so the runner has had
# the time to say it is alive, and 4 seconds after that it quits. An app
# whose window never gets a page quits after five minutes instead, and
# leaves a picture of the screen it was on.
"$app/Contents/MacOS/Hive" -SetUpHive YES -AppUpdateCheck NO \
  -Commands "20:snapshot $evidence/first-launch.png;24:quit" \
  -QuitAfter 300 -FinalSnapshotPath "$evidence/last-screen.png" > "$evidence/app.out" 2>&1 &
pid=$!
began=$(date +%s)
i=0
while kill -0 "$pid" 2> /dev/null; do
  i=$((i + 1))
  [ $i -lt 680 ] || fail "the app was still open after 340 seconds"
  sleep 0.5
done
code=0
wait "$pid" || code=$?
pid=""
took=$(($(date +%s) - began))
[ "$code" = 0 ] || fail "the app ended with $code"
if [ -e "$evidence/last-screen.png" ] || [ "$took" -ge 295 ]; then
  fail "the console's first page never loaded in the window: the app quit by its five-minute limit, $took seconds after the press (last-screen.png shows where it was, when this Mac could draw it)"
fi
size=$(wc -c < "$evidence/first-launch.png" 2> /dev/null || echo 0)
if [ "$size" -gt 20000 ]; then
  say "  ok: the console's first page loaded in the window, about $((took - 24)) seconds after the app was opened (first-launch.png is the window 20 seconds later)"
else
  say "  ok: the console's first page loaded in the window, about $((took - 24)) seconds after the app was opened"
  say "  note: this Mac drew no picture of the window (first-launch.png: $size bytes), so there is none to look at"
fi

[ -x "$hive" ] || fail "no hive at $hive"
codesign -d -r- "$hive" 2>&1 | tr -d '"' | grep -q 'designated => identifier hive' ||
  fail "$hive is not signed as hive (ADR-035)"
if xattr -p com.apple.quarantine "$hive" > /dev/null 2>&1; then
  fail "$hive carries the download mark"
fi
[ -f "$HOME/.hive/hive.sqlite" ] || fail "no store at $HOME/.hive/hive.sqlite"
say "  ok: hive is at ~/.hive/bin/hive, signed as hive, without the download mark, and the store is made"

[ -f "$profile" ] || fail "there is no $profile"
[ "$(grep -cxF "$line" "$profile")" = 1 ] || fail "$profile does not hold the line once: $line"
if [ "$profile_was" = there ]; then
  before=$(wc -c < "$work/profile.before" | tr -d ' ')
  head -c "$before" "$profile" | cmp -s - "$work/profile.before" ||
    fail "what $profile held before the press is not what it starts with now"
fi
found_hive=$("$shell" -l -c 'command -v hive' 2> /dev/null | tail -n 1) || found_hive=""
[ "$found_hive" = "$hive" ] ||
  fail "a new login shell ($shell -l) finds '$found_hive' when asked for hive, not $hive"
say "  ok: one line in $profile, what was there kept, and a new login shell finds hive"

grep -qF "installed the services that keep Hive running" "$HOME/.hive/logs/setup.log" 2> /dev/null ||
  fail "the set-up did not install the services (see setup.log)"
for label in hive.daemon hive.hub; do
  [ -f "$agents/$label.plist" ] || fail "no unit at $agents/$label.plist"
  launchctl print "gui/$uid/$label" > "$work/job.txt" 2>&1 || fail "launchd does not know $label"
  grep -q '^	state = running' "$work/job.txt" || fail "launchd has $label and it is not running"
done
say "  ok: launchd runs hive.daemon and hive.hub"
# The page the window loaded came from the service: the app started no
# console, and its own log names the address it showed (the unified log lags
# a little behind the app, so it is asked for a few times).
[ ! -e "$HOME/.hive/logs/hub-app.log" ] ||
  fail "the app started a console of its own (hub-app.log), so the page in its window was not the service's"
i=0
until /usr/bin/log show --last 15m --predicate "subsystem == \"$bundle_id\"" --style compact \
  > "$evidence/app.log" 2> /dev/null && grep -qF "showing http://127.0.0.1:$port/" "$evidence/app.log"; do
  i=$((i + 1))
  [ $i -lt 10 ] || break
  sleep 1
done
if ! grep -qF "state: " "$evidence/app.log" 2> /dev/null; then
  # A Mac whose log hands out nothing of the app's has nothing to say here.
  # The page, the services and the missing hub-app.log above stand alone.
  say "  ok: the app started no console of its own"
  say "  note: this Mac's log gave none of the app's own lines, so the app's account of the launch was not read"
else
  grep -qF "showing http://127.0.0.1:$port/" "$evidence/app.log" ||
    fail "the app's own log does not say that its window showed http://127.0.0.1:$port/ (see app.log)"
  grep -qF "set-up: installed the services that keep Hive running" "$evidence/app.log" ||
    fail "the app's own log does not say that it installed the services (see app.log)"
  say "  ok: the app started no console of its own, and its log says the window showed the service's console on port $port"
fi

# The app has quit. Hive must still be there.
i=0
until curl -fs -m 5 "http://127.0.0.1:$port/api/v1/health" 2> /dev/null | grep -Eq '"ok": ?true'; do
  i=$((i + 1))
  [ $i -lt 30 ] || fail "with the app quit, no Hive console answers on port $port"
  sleep 1
done
say "  ok: with the app quit, the console still answers on port $port"
i=0
until "$hive" status 2> /dev/null | grep -q '^daemon  *alive'; do
  i=$((i + 1))
  [ $i -lt 90 ] || fail "with the app quit, the runner is not alive (hive status says: $("$hive" status 2>&1 | grep '^daemon' | head -n 1))"
  sleep 2
done
say "  ok: with the app quit, the runner is alive"
# What the console's card goes by for its third step, "Keep Hive running"
# (web/hub/src/components/hive/daemon-control-state.ts serviceSetupAction):
# the console that answers is the service's, and both units are present and
# loaded. Then the step asks for nothing.
curl -fs -m 5 "http://127.0.0.1:$port/api/v1/service" > "$evidence/service.json" ||
  fail "the console did not answer /api/v1/service"
read_json() { plutil -extract "$1" raw -o - "$evidence/service.json" 2> /dev/null || true; }
[ "$(read_json hub_is_service)" = true ] ||
  fail "the console that answers does not say it is the service's (see service.json)"
seen=""
for n in 0 1; do
  name=$(read_json "service.units.$n.name")
  for field in present loaded; do
    [ "$(read_json "service.units.$n.$field")" = true ] ||
      fail "the console says the service '$name' is not $field (see service.json)"
  done
  seen="$seen $name"
done
case "$seen" in
  " daemon hub" | " hub daemon") ;;
  *) fail "the console lists the services '$seen', not the runner and the console (see service.json)" ;;
esac
say "  ok: the console says it is the service's and both services are present and loaded, so its card's step Keep Hive running asks for nothing"

# The app, opened again: this Mac has Hive now. The window must show the
# service's console, with nothing set up a second time and no console of the
# app's own. The picture is taken with the runner alive, so it shows the
# console as the person finds it after the first launch.
steps_before=$(wc -l < "$HOME/.hive/logs/setup.log" | tr -d ' ')
"$app/Contents/MacOS/Hive" -AppUpdateCheck NO \
  -Commands "8:snapshot $evidence/console.png;11:quit" \
  -QuitAfter 120 -FinalSnapshotPath "$evidence/second-last-screen.png" > "$evidence/app-second.out" 2>&1 &
pid=$!
began=$(date +%s)
i=0
while kill -0 "$pid" 2> /dev/null; do
  i=$((i + 1))
  [ $i -lt 300 ] || fail "opened a second time, the app was still open after 150 seconds"
  sleep 0.5
done
code=0
wait "$pid" || code=$?
pid=""
took=$(($(date +%s) - began))
[ "$code" = 0 ] || fail "opened a second time, the app ended with $code"
if [ -e "$evidence/second-last-screen.png" ] || [ "$took" -ge 115 ]; then
  fail "opened a second time, the app never loaded the console: it quit by its two-minute limit (second-last-screen.png shows where it was, when this Mac could draw it)"
fi
[ "$(wc -l < "$HOME/.hive/logs/setup.log" | tr -d ' ')" = "$steps_before" ] ||
  fail "opened a second time, the app set Hive up again (setup.log grew)"
[ ! -e "$HOME/.hive/logs/hub-app.log" ] ||
  fail "opened a second time, the app started a console of its own (hub-app.log)"
for label in hive.daemon hive.hub; do
  launchctl print "gui/$uid/$label" 2> /dev/null | grep -q '^	state = running' ||
    fail "after the app was opened a second time, launchd no longer runs $label"
done
size=$(wc -c < "$evidence/console.png" 2> /dev/null || echo 0)
if [ "$size" -gt 20000 ]; then
  say "  ok: opened again, the app showed the service's console and set nothing up (console.png is that window)"
else
  say "  ok: opened again, the app loaded the service's console and set nothing up"
  say "  note: this Mac drew no picture of the window (console.png: $size bytes)"
fi
say "The first launch set Hive up and keeps it running."
