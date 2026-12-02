#!/bin/sh
# Tests apps/macos/scripts/notarize.sh, the step that has Apple check the
# Mac app's disk image, against a stand-in for Apple. It needs no network,
# no Apple account and, for the first part, no Mac.
#
#   sh scripts/tests/mac-notarize-test.sh
#   HIVE_TEST_SHELL=/bin/dash sh scripts/tests/mac-notarize-test.sh    the shell the script runs under (default: sh)
#   sh scripts/tests/mac-notarize-test.sh --release v0.2.0 DIR         and the release's script, on a Mac with Xcode
#
# The script asks Apple through `xcrun notarytool` and attaches the ticket
# with `xcrun stapler`. Here an xcrun of the test's own stands first on the
# PATH. It prints what notarytool prints, in notarytool's own layout (the
# lines of the release run of 2026-12-02, which waited thirty minutes and
# got no answer, and the ones Apple's documentation shows for an image that
# is accepted or turned down), and writes down every call it gets. So each
# case says what Apple answered and reads back how the script ended, what
# it said, and whether it attached a ticket.
#
# What matters most is that three endings stay apart: Apple accepted the
# image (0), turned it down (1), or had not answered when the wait ended
# (75). A release that fails says which, and only the last one is cured by
# building the same tag again later.
#
# With --release TAG DIR it also runs apps/macos/scripts/release.sh for
# real, as .github/workflows/mac-app-check.yml does on a pull request that
# changes the app: DIR holds the four macOS archives of release TAG, the
# app is built and signed ad hoc, and only the notary is the stand-in. That
# proves the ending travels from notarize.sh through build.sh to
# release.sh, which is where a release's job reads it.
#
# Every run of the script gets an emptied environment, and everything the
# test writes is under one temporary directory, removed at the end (the
# --release part also writes apps/macos/build, as release.sh does). It
# prints one line a case and a count, and exits 1 when a case failed.
set -u

here=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd) || exit 2
script="$here/../../apps/macos/scripts/notarize.sh"
release="$here/../../apps/macos/scripts/release.sh"
if [ ! -f "$script" ]; then
  echo "mac-notarize-test: no script at $script" >&2
  exit 2
fi

release_tag=""
release_archives=""
case "${1:-}" in
  "") ;;
  --release)
    if [ $# -ne 3 ]; then
      echo "mac-notarize-test: --release takes a tag and the folder with its macOS archives" >&2
      exit 2
    fi
    release_tag=$2
    release_archives=$3
    ;;
  *)
    echo "mac-notarize-test: unknown option $1" >&2
    exit 2
    ;;
esac

has() {
  command -v "$1" > /dev/null 2>&1
}

test_shell=${HIVE_TEST_SHELL:-sh}
case "$test_shell" in
  /*) ;;
  *)
    if ! has "$test_shell"; then
      echo "mac-notarize-test: no shell named $test_shell" >&2
      exit 2
    fi
    test_shell=$(command -v "$test_shell")
    ;;
esac

work=$(mktemp -d "${TMPDIR:-/tmp}/hive-mac-notarize-test.XXXXXX") || exit 2
work=$(CDPATH='' cd -- "$work" && pwd -P) || exit 2
trap 'rm -rf "$work"' EXIT
trap 'exit 1' HUP INT TERM

out="$work/stdout"
err="$work/stderr"
mkdir -p "$work/tmp" "$work/cwd" "$work/home" "$work/bin"
: > "$out"
: > "$err"

passed=0
failed=0
skipped=0
status=0
case_name=""
why=""

# The tools the script and the stand-in need, and no xcrun: each case names
# its own.
for tool in mktemp rm tr sed head tail tee cat dirname grep; do
  at=$(command -v "$tool" 2> /dev/null) || continue
  case "$at" in
    /*) ln -s "$at" "$work/bin/$tool" ;;
  esac
done

# The image, and the key that asks. Neither is read: the stand-in takes
# their paths and looks no further.
image="$work/Hive.dmg"
echo "a disk image, as far as this test goes" > "$image"
key="$work/AuthKey_TESTKEY123.p8"
echo "-----BEGIN PRIVATE KEY-----" > "$key"
# The id of the release run of 2026-12-02, and words no log should carry.
id=37039663-d142-42ab-a2ea-549ba88fd94d
key_id=KEYIDSECRET
issuer=issuer-secret-0000

# ---- the stand-in for Apple ------------------------------------------------------

# An xcrun that answers from the files beside it and appends each call to
# `calls`:
#   submit.out   what `notarytool submit` prints
#   info.out     what `notarytool info` prints; without it that call fails,
#                as it does when Apple cannot be reached
#   log.out      what `notarytool log` prints; without it that call fails
#   staple.no    when there, `stapler staple` fails
#   real         the path of the real xcrun, which gets every other call
#                (the --release part builds the app, and that needs it)
new_apple() {
  apple="$work/apple-$1"
  mkdir -p "$apple"
  cat > "$apple/xcrun" << 'STAND_IN'
#!/bin/sh
dir=$(dirname "$0")
printf '%s\n' "$*" >> "$dir/calls"
case "${1:-} ${2:-}" in
  "notarytool submit")
    cat "$dir/submit.out"
    # notarytool ends badly when its wait ends with no answer.
    if grep -q '^ *status: ' "$dir/submit.out"; then exit 0; fi
    exit 1
    ;;
  "notarytool info")
    if [ -f "$dir/info.out" ]; then cat "$dir/info.out"; exit 0; fi
    echo "Error: The network connection was lost." >&2
    exit 1
    ;;
  "notarytool log")
    if [ -f "$dir/log.out" ]; then cat "$dir/log.out"; exit 0; fi
    echo "Error: The network connection was lost." >&2
    exit 1
    ;;
  "stapler staple")
    if [ -f "$dir/staple.no" ]; then
      echo "CloudKit query for Hive.dmg failed due to \"Record not found\"."
      echo "The staple and validate action failed! Error 65."
      exit 65
    fi
    echo "Processing: $3"
    echo "The staple and validate action worked!"
    exit 0
    ;;
esac
if [ -f "$dir/real" ]; then
  exec "$(cat "$dir/real")" "$@"
fi
echo "the stand-in xcrun was asked for something it does not know: $*" >&2
exit 64
STAND_IN
  chmod 755 "$apple/xcrun"
  : > "$apple/calls"
}

# The first lines of every submission Apple takes.
sent_lines() {
  cat << SENT
Conducting pre-submission checks for Hive.dmg and initiating connection to the Apple notary service...
Submission ID received
  id: $id
Successfully uploaded file
  id: $id
  path: $image
Waiting for processing to complete. Wait timeout is set to 1800.0 second(s).

SENT
}

# answered WORD: Apple gave its answer WORD inside the wait. The progress
# line is redrawn in place, as on a terminal, and ends on the answer.
answered() {
  sent_lines
  printf 'Current status: In Progress.\rCurrent status: In Progress..\rCurrent status: %s...Processing complete\n' "$1"
  printf '  id: %s\n  status: %s\n\n' "$id" "$1"
}

# The wait ended with no answer: the lines of the run of 2026-12-02, where
# each redraw of the progress line came out as a line of its own.
not_answered() {
  sent_lines
  printf 'Current status: In Progress.\nCurrent status: In Progress..\n'
  printf 'Current status: In Progress...Timeout of 1800 second(s) was reached before processing completed.\n'
  printf '  id: %s\n\n' "$id"
}

# info WORD: what Apple says of the submission when asked for it.
info() {
  cat << INFO
Successfully received submission info
  createdDate: 2026-12-02T05:22:14.077Z
  id: $id
  name: Hive.dmg
  status: $1
INFO
}

# Apple's reasons for an image it turned down, as its documentation shows.
reasons() {
  cat << REASONS
{
  "logFormatVersion": 1,
  "jobId": "$id",
  "status": "Invalid",
  "statusSummary": "Archive contains critical validation errors",
  "archiveFilename": "Hive.dmg",
  "issues": [
    {
      "severity": "error",
      "path": "Hive.dmg/Hive.app/Contents/Helpers/hive",
      "message": "The signature of the binary is invalid."
    }
  ]
}
REASONS
}

# ---- running the script ---------------------------------------------------------

# begin NAME: a new case, with an Apple of its own and an API key to ask
# with. A case changes the t_ values before it runs the script.
cases=0
begin() {
  case_name=$1
  why=""
  cases=$((cases + 1))
  new_apple "$cases"
  t_profile=""
  t_key=$key
  t_key_id=$key_id
  t_issuer=$issuer
  t_timeout=""
  t_id_file=""
}

# The first thing that went wrong in a case is the one reported.
wrong() {
  if [ -z "$why" ]; then
    why=$1
  fi
}

finish() {
  left=$(ls -A "$work/tmp")
  if [ -n "$left" ]; then
    wrong "the script left this in its temporary directory: $left"
    rm -rf "$work/tmp"
    mkdir -p "$work/tmp"
  fi
  if [ -z "$why" ]; then
    passed=$((passed + 1))
    printf 'ok    %s\n' "$case_name"
  else
    failed=$((failed + 1))
    printf 'FAIL  %s\n' "$case_name"
    {
      printf '      %s\n' "$why"
      printf '      the last run of the script ended with status %s and printed:\n' "$status"
      sed 's/^/      out| /' "$out"
      sed 's/^/      err| /' "$err"
      printf '      and the stand-in for Apple was called with:\n'
      sed 's/^/      xcrun| /' "$apple/calls"
    } >&2
  fi
}

skip() {
  skipped=$((skipped + 1))
  printf 'skip  %s (%s)\n' "$case_name" "$1"
}

# run_script ARGS...: runs notarize.sh with nothing of the caller's
# environment. Leaves stdout in $out, stderr in $err, the status in $status.
run_script() {
  (
    cd "$work/cwd" || exit 97
    env -i PATH="$apple:$work/bin" HOME="$work/home" TMPDIR="$work/tmp" \
      ${t_profile:+"NOTARY_PROFILE=$t_profile"} \
      ${t_key:+"NOTARY_KEY=$t_key"} \
      ${t_key_id:+"NOTARY_KEY_ID=$t_key_id"} \
      ${t_issuer:+"NOTARY_ISSUER=$t_issuer"} \
      ${t_timeout:+"NOTARY_TIMEOUT=$t_timeout"} \
      ${t_id_file:+"NOTARY_ID_FILE=$t_id_file"} \
      "$test_shell" "$script" "$@"
  ) > "$out" 2> "$err"
  status=$?
}

want_status() {
  if [ "$status" -ne "$1" ]; then
    wrong "the script ended with status $status, not $1"
  fi
}

want_err() {
  if ! grep -qF -- "$1" "$err"; then
    wrong "stderr does not say: $1"
  fi
}

want_no_err() {
  if grep -qF -- "$1" "$err"; then
    wrong "stderr says: $1"
  fi
}

# stdout is build.sh's, for the one path it prints.
want_quiet_out() {
  if [ -s "$out" ]; then
    wrong "stdout is not empty"
  fi
}

# want_call WORDS: Apple was asked for exactly this (the start of a call).
want_call() {
  if ! grep -q -- "^$1" "$apple/calls"; then
    wrong "xcrun was not called with: $1"
  fi
}

want_no_call() {
  if grep -q -- "^$1" "$apple/calls"; then
    wrong "xcrun was called with: $1"
  fi
}

# want_calls COUNT: Apple was asked COUNT times in all.
want_calls() {
  got=$(grep -c '' "$apple/calls")
  if [ "$got" -ne "$1" ]; then
    wrong "xcrun was called $got times, not $1"
  fi
}

# Neither the key's id nor its issuer belongs in a log.
want_no_secret() {
  for word in "$key_id" "$issuer"; do
    if grep -qF -- "$word" "$err" "$out"; then
      wrong "the script printed $word"
    fi
  done
}

# ---- the cases -------------------------------------------------------------------

begin "an image Apple accepts gets its ticket, and the script ends well"
answered Accepted > "$apple/submit.out"
t_id_file="$work/id-accepted"
run_script "$image"
want_status 0
want_err "Notarizing Hive.dmg (Apple usually answers within a few minutes; this waits 30m at most)"
want_err "Apple accepted Hive.dmg ($id), and its ticket is attached"
want_call "notarytool submit $image --wait --timeout 30m --key $key --key-id $key_id --issuer $issuer"
want_call "stapler staple $image"
want_no_call "notarytool info"
want_no_call "notarytool log"
want_calls 2
if [ "$(cat "$t_id_file" 2> /dev/null)" != "$id" ]; then
  wrong "NOTARY_ID_FILE does not hold the submission's id"
fi
want_quiet_out
want_no_secret
finish

begin "what notarytool prints is passed on as it comes"
answered Accepted > "$apple/submit.out"
run_script "$image"
want_err "Submission ID received"
want_err "Successfully uploaded file"
want_err "  status: Accepted"
want_quiet_out
finish

begin "an image Apple has not answered for ends with 75 and says nothing was turned down"
not_answered > "$apple/submit.out"
info "In Progress" > "$apple/info.out"
t_id_file="$work/id-waiting"
run_script "$image"
want_status 75
want_err "Timeout of 1800 second(s) was reached before processing completed."
want_err "Asked Apple once more about $id: In Progress"
want_err "notarize.sh: Apple has Hive.dmg and has not answered (this waited 30m at most): it still says In Progress, so the image carries no ticket."
want_err "Nothing was turned down: Apple has said neither yes nor no."
want_err "    xcrun notarytool info $id --key AuthKey_XXXXXXXXXX.p8 --key-id <the key's id> --issuer <the issuer id>"
want_err "    xcrun notarytool history --key AuthKey_XXXXXXXXXX.p8 --key-id <the key's id> --issuer <the issuer id>"
want_err "Build again when Apple answers sooner."
want_no_err "turned Hive.dmg down"
want_no_err "accepted"
want_call "notarytool info $id --key $key --key-id $key_id --issuer $issuer"
want_no_call "stapler"
want_no_call "notarytool log"
want_calls 2
if [ "$(cat "$t_id_file" 2> /dev/null)" != "$id" ]; then
  wrong "NOTARY_ID_FILE does not hold the submission's id"
fi
want_quiet_out
want_no_secret
finish

begin "an answer that came just after the wait ended is taken"
not_answered > "$apple/submit.out"
info Accepted > "$apple/info.out"
run_script "$image"
want_status 0
want_err "Asked Apple once more about $id: Accepted"
want_err "Apple accepted Hive.dmg ($id), and its ticket is attached"
want_call "stapler staple $image"
want_calls 3
want_quiet_out
finish

begin "a wait that ended while Apple could not be asked again ends with 75 too"
not_answered > "$apple/submit.out"
: > "$apple/staple.no"
run_script "$image"
want_status 75
want_err "Apple could not be asked again about $id. Trying to attach a ticket"
want_err "notarize.sh: Apple has Hive.dmg, the wait (30m at most) ended with no answer, Apple could not be asked again, and there was no ticket to attach, so the image carries none."
want_err "Apple had said neither yes nor no when the wait ended, and what it says now is not known."
want_err "    xcrun notarytool info $id "
want_no_err "Asked Apple once more"
want_no_err "its ticket is attached"
want_no_err "Nothing was turned down"
want_call "notarytool info $id "
want_call "stapler staple $image"
want_calls 3
want_quiet_out
finish

begin "when Apple cannot be asked again, a ticket that is there settles it"
not_answered > "$apple/submit.out"
run_script "$image"
want_status 0
want_err "Apple could not be asked again about $id. Trying to attach a ticket"
want_err "Apple accepted Hive.dmg ($id), and its ticket is attached"
want_no_err "has not answered"
want_call "stapler staple $image"
want_calls 3
want_quiet_out
finish

begin "an image Apple turns down ends with 1 and prints Apple's reasons"
answered Invalid > "$apple/submit.out"
reasons > "$apple/log.out"
run_script "$image"
want_status 1
want_err "notarize.sh: Apple turned Hive.dmg down ($id, status Invalid). Its reasons:"
want_err "\"message\": \"The signature of the binary is invalid.\""
want_err "\"path\": \"Hive.dmg/Hive.app/Contents/Helpers/hive\""
want_no_err "has not answered"
want_no_err "Nothing was turned down"
want_call "notarytool log $id --key $key --key-id $key_id --issuer $issuer"
want_no_call "stapler"
want_no_call "notarytool info"
want_quiet_out
want_no_secret
finish

begin "an image Apple turned down after the wait ended is not called slow"
not_answered > "$apple/submit.out"
info Rejected > "$apple/info.out"
reasons > "$apple/log.out"
run_script "$image"
want_status 1
want_err "notarize.sh: Apple turned Hive.dmg down ($id, status Rejected). Its reasons:"
want_no_err "Nothing was turned down"
want_no_call "stapler"
want_quiet_out
finish

begin "reasons that cannot be fetched leave the command that asks for them"
answered Invalid > "$apple/submit.out"
run_script "$image"
want_status 1
want_err "notarize.sh: Apple's reasons could not be fetched. Ask for them with: xcrun notarytool log $id --key AuthKey_XXXXXXXXXX.p8 --key-id <the key's id> --issuer <the issuer id>"
want_quiet_out
want_no_secret
finish

begin "an image that never reached Apple ends with 1 and is not called slow"
cat > "$apple/submit.out" << 'REFUSED'
Conducting pre-submission checks for Hive.dmg and initiating connection to the Apple notary service...
Error: HTTP status code: 401. Unable to authenticate. Invalid session. Ensure that all authentication arguments are correct.
REFUSED
t_id_file="$work/id-refused"
run_script "$image"
want_status 1
want_err "Error: HTTP status code: 401."
want_err "notarize.sh: Hive.dmg did not reach Apple: notarytool gave no submission id"
want_no_err "has not answered"
want_no_call "notarytool info"
want_no_call "stapler"
want_calls 1
if [ -e "$t_id_file" ]; then
  wrong "NOTARY_ID_FILE was written with no submission to name"
fi
want_quiet_out
finish

begin "a ticket that cannot be attached ends with 1"
answered Accepted > "$apple/submit.out"
: > "$apple/staple.no"
run_script "$image"
want_status 1
want_err "The staple and validate action failed! Error 65."
want_err "notarize.sh: Apple accepted Hive.dmg ($id), and its ticket could not be attached"
want_no_err "its ticket is attached"
want_quiet_out
finish

begin "a keychain profile asks in place of the key"
answered Accepted > "$apple/submit.out"
t_profile=hive
t_key=""
t_key_id=""
t_issuer=""
run_script "$image"
want_status 0
want_call "notarytool submit $image --wait --timeout 30m --keychain-profile hive\$"
want_quiet_out
finish

begin "a keychain profile is named in the commands a slow answer leaves"
not_answered > "$apple/submit.out"
info "In Progress" > "$apple/info.out"
t_profile=hive
t_key=""
t_key_id=""
t_issuer=""
run_script "$image"
want_status 75
want_call "notarytool info $id --keychain-profile hive\$"
want_err "    xcrun notarytool info $id --keychain-profile hive"
want_err "    xcrun notarytool history --keychain-profile hive"
want_quiet_out
finish

begin "NOTARY_TIMEOUT is the wait, and is named when it ends"
not_answered > "$apple/submit.out"
info "In Progress" > "$apple/info.out"
t_timeout=2h
run_script "$image"
want_status 75
want_call "notarytool submit $image --wait --timeout 2h "
want_err "this waits 2h at most"
want_err "has not answered (this waited 2h at most)"
want_quiet_out
finish

begin "called with no file, it says how it is called"
: > "$apple/submit.out"
run_script
want_status 2
want_err "notarize.sh: give the one file to notarize"
want_calls 0
want_quiet_out
finish

begin "a file that is not there is named before Apple is asked"
: > "$apple/submit.out"
run_script "$work/no-such.dmg"
want_status 2
want_err "notarize.sh: $work/no-such.dmg is not a file"
want_calls 0
want_quiet_out
finish

begin "with nobody named to ask, it says who can be"
: > "$apple/submit.out"
t_key=""
t_key_id=""
t_issuer=""
run_script "$image"
want_status 2
want_err "notarize.sh: name who asks Apple: NOTARY_PROFILE, or NOTARY_KEY with NOTARY_KEY_ID and NOTARY_ISSUER"
want_calls 0
want_quiet_out
finish

begin "a key with no issuer beside it is refused before Apple is asked"
: > "$apple/submit.out"
t_issuer=""
run_script "$image"
want_status 2
want_err "notarize.sh: NOTARY_KEY needs NOTARY_KEY_ID and NOTARY_ISSUER beside it"
want_calls 0
want_quiet_out
want_no_secret
finish

begin "a key that is not a file is named before Apple is asked"
: > "$apple/submit.out"
t_key="$work/no-such-key.p8"
run_script "$image"
want_status 2
want_err "notarize.sh: NOTARY_KEY $work/no-such-key.p8 is not a file"
want_calls 0
want_quiet_out
finish

# ---- the release's script, for real ---------------------------------------------

# run_release: runs release.sh for $release_tag with this case's Apple
# first on the PATH and the caller's environment behind it (the build
# needs Xcode). The signature is ad hoc: `-` is the identity codesign
# takes for that, and it lets build.sh reach the notary step. The build's
# own temporary files are not this test's to count, so they get a folder
# of their own.
run_release() {
  rm -rf "$work/out"
  mkdir -p "$work/release-tmp"
  env PATH="$apple:$PATH" SIGN_IDENTITY=- NOTARY_KEY="$key" NOTARY_KEY_ID="$key_id" NOTARY_ISSUER="$issuer" \
    NOTARY_TIMEOUT=1s NOTARY_ID_FILE="$work/id-release" TMPDIR="$work/release-tmp" \
    "$release" --tag "$release_tag" --archives "$release_archives" --out "$work/out" > "$out" 2> "$err"
  status=$?
}

begin "release.sh ends with 75 when Apple has not answered, and hands over no image"
if [ -z "$release_tag" ]; then
  skip "give --release TAG DIR, on a Mac with Xcode"
elif ! real=$(command -v xcrun); then
  skip "this machine has no xcrun"
else
  printf '%s\n' "$real" > "$apple/real"
  not_answered > "$apple/submit.out"
  info "In Progress" > "$apple/info.out"
  rm -f "$work/id-release"
  run_release
  want_status 75
  want_err "notarize.sh: Apple has Hive.dmg and has not answered (this waited 1s at most)"
  want_err "build.sh: $(CDPATH='' cd -- "$here/../../apps/macos" && pwd)/build/Hive.dmg is built and signed, and not notarized"
  want_err "Apple had not answered when the wait ended, so there is no notarized Hive.dmg"
  want_err "Apple had said neither yes nor no by then: run this again when Apple answers sooner."
  want_no_err "build.sh did not finish"
  want_call "notarytool submit "
  want_no_call "stapler"
  if [ "$(cat "$work/id-release" 2> /dev/null)" != "$id" ]; then
    wrong "NOTARY_ID_FILE does not hold the submission's id"
  fi
  if [ -e "$work/out/Hive.dmg" ]; then
    wrong "release.sh handed over a Hive.dmg that is not notarized"
  fi
  want_quiet_out
  want_no_secret
  finish
fi

begin "release.sh ends with 1 when Apple turns the image down"
if [ -z "$release_tag" ]; then
  skip "give --release TAG DIR, on a Mac with Xcode"
elif ! real=$(command -v xcrun); then
  skip "this machine has no xcrun"
else
  printf '%s\n' "$real" > "$apple/real"
  answered Invalid > "$apple/submit.out"
  reasons > "$apple/log.out"
  run_release
  want_status 1
  want_err "notarize.sh: Apple turned Hive.dmg down ($id, status Invalid). Its reasons:"
  want_err "The signature of the binary is invalid."
  want_err "release.sh: build.sh did not finish (its own lines above say why)"
  want_no_err "neither yes nor no"
  want_no_call "stapler"
  if [ -e "$work/out/Hive.dmg" ]; then
    wrong "release.sh handed over a Hive.dmg Apple turned down"
  fi
  want_quiet_out
  finish
fi

printf '%s of %s cases passed' "$passed" "$((passed + failed))"
if [ "$skipped" -gt 0 ]; then
  printf ', %s skipped' "$skipped"
fi
printf ' (the script ran under %s)\n' "$test_shell"
# No `exit 0` after this: the last status is already 0, and shellcheck
# takes an EXIT trap behind a closing `exit` for one that never runs.
if [ "$failed" -gt 0 ]; then
  exit 1
fi
