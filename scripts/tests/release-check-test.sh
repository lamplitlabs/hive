#!/bin/sh
# Tests scripts/release-check.sh against releases made up on the spot. It
# needs no network.
#
#   sh scripts/tests/release-check-test.sh
#   HIVE_TEST_SHELL=/bin/dash sh scripts/tests/release-check-test.sh    the shell the script runs under (default: sh)
#
# It writes the ten files of a release into a folder laid out as GitHub
# serves one (<base>/download/<tag>/, and <base>/latest/download/SHA256SUMS),
# with SHA256SUMS written the way .github/workflows/release.yml writes it,
# and points the script at the folder through HIVE_RELEASE_BASE. Then it
# takes one thing away at a time: a whole release must pass, and a release
# with no Hive.dmg, with an archive gone, with a file that is not the one
# its checksum was taken of, or with a name listed twice must fail with a
# line that names the file.
#
# The Homebrew tap is a folder too, read through HIVE_TAP_BASE. Its two
# formulae are written by scripts/brew-formula.sh, the script a release
# writes them with, so this also proves that the check reads what that
# script writes. The tap of most cases holds the latest release, v9.9.9, as
# the real one does; other cases name a tap that is stale, empty, or holds
# the formulae of archives that were built again.
#
# The script is also read over http, from a python3 http.server on a port
# between 50000 and 59999 that is stopped at the end; that case is skipped
# where there is no python3 or no curl.
#
# Whether Apple has checked the Mac app is asked of two programs a Mac has
# (xcrun stapler, spctl). The script runs with a PATH that holds neither,
# and the cases about that answer put stand-ins for them on it, so the test
# says the same on a Mac and on Linux.
#
# Every run of the script gets an emptied environment, and everything the
# test writes is under one temporary directory, removed at the end. It
# prints one line a case and a count, and exits 1 when a case failed.
set -u

here=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd) || exit 2
script="$here/../release-check.sh"
installer="$here/../install.sh"
formulae="$here/../brew-formula.sh"
workflow="$here/../../.github/workflows/release.yml"
for file in "$script" "$formulae"; do
  if [ ! -f "$file" ]; then
    echo "release-check-test: no script at $file" >&2
    exit 2
  fi
done

has() {
  command -v "$1" > /dev/null 2>&1
}

test_shell=${HIVE_TEST_SHELL:-sh}
case "$test_shell" in
  /*) ;;
  *)
    if ! has "$test_shell"; then
      echo "release-check-test: no shell named $test_shell" >&2
      exit 2
    fi
    test_shell=$(command -v "$test_shell")
    ;;
esac

work=$(mktemp -d "${TMPDIR:-/tmp}/hive-release-check-test.XXXXXX") || exit 2
work=$(CDPATH='' cd -- "$work" && pwd -P) || exit 2
server_pid=""

clean_up() {
  if [ -n "$server_pid" ]; then
    kill "$server_pid" 2> /dev/null
    wait "$server_pid" 2> /dev/null
  fi
  rm -rf "$work"
}
trap 'clean_up' EXIT
trap 'exit 1' HUP INT TERM

rel="$work/www/releases"
out="$work/stdout"
err="$work/stderr"
mkdir -p "$rel/latest/download" "$work/tmp" "$work/cwd" "$work/home"
: > "$out"
: > "$err"

passed=0
failed=0
skipped=0
status=0
case_name=""
why=""

targets="aarch64-apple-darwin x86_64-apple-darwin x86_64-unknown-linux-gnu aarch64-unknown-linux-gnu"

# ---- the made-up releases ------------------------------------------------------

sha256_files() {
  if has sha256sum; then
    sha256sum "$@"
  else
    shasum -a 256 "$@"
  fi
}

# make_release TAG: the eight archives and Hive.dmg of release TAG. The
# script never unpacks a file, so each holds one line that says what it is.
make_release() {
  mkdir -p "$rel/download/$1"
  for each in $targets; do
    echo "hive $1 $each" > "$rel/download/$1/hive-$1-$each.tar.gz"
    echo "hive-hand $1 $each" > "$rel/download/$1/hand-$1-$each.tar.gz"
  done
  echo "the Mac app of $1" > "$rel/download/$1/Hive.dmg"
}

# write_sums TAG: the release's SHA256SUMS, as the workflow writes it, of
# the files that are there.
write_sums() {
  (
    cd "$rel/download/$1" || exit 1
    if [ -f Hive.dmg ]; then
      sha256_files -- *.tar.gz Hive.dmg > SHA256SUMS
    else
      sha256_files -- *.tar.gz > SHA256SUMS
    fi
  )
}

# unlist TAG NAME: takes NAME's line out of the release's SHA256SUMS.
unlist() {
  grep -v " $2\$" "$rel/download/$1/SHA256SUMS" > "$work/sums.new"
  mv "$work/sums.new" "$rel/download/$1/SHA256SUMS"
}

mac_arm="hive-TAG-aarch64-apple-darwin.tar.gz"
linux_hand="hand-TAG-x86_64-unknown-linux-gnu.tar.gz"
# name_in TAG PATTERN: PATTERN with TAG in it.
name_in() {
  echo "$2" | sed "s/TAG/$1/"
}

# v9.9.9 is whole, and the latest.
make_release v9.9.9
write_sums v9.9.9
cp "$rel/download/v9.9.9/SHA256SUMS" "$rel/latest/download/SHA256SUMS"
# v9.8.0: the release as it was before the Mac app: no Hive.dmg at all.
make_release v9.8.0
rm "$rel/download/v9.8.0/Hive.dmg"
write_sums v9.8.0
# v9.7.0: Hive.dmg is listed and was never uploaded.
make_release v9.7.0
write_sums v9.7.0
rm "$rel/download/v9.7.0/Hive.dmg"
# v9.6.0: Hive.dmg was uploaded and is not listed.
make_release v9.6.0
write_sums v9.6.0
unlist v9.6.0 Hive.dmg
# v9.5.0: an archive is gone, from the list and from the release.
make_release v9.5.0
rm "$rel/download/v9.5.0/$(name_in v9.5.0 "$linux_hand")"
write_sums v9.5.0
# v9.4.0: an archive is listed and was never uploaded.
make_release v9.4.0
write_sums v9.4.0
rm "$rel/download/v9.4.0/$(name_in v9.4.0 "$linux_hand")"
# v9.3.0: an archive is not the one its checksum was taken of.
make_release v9.3.0
write_sums v9.3.0
echo "hive changed on the way" > "$rel/download/v9.3.0/$(name_in v9.3.0 "$mac_arm")"
# v9.2.0: Hive.dmg is not the one its checksum was taken of.
make_release v9.2.0
write_sums v9.2.0
echo "another app" > "$rel/download/v9.2.0/Hive.dmg"
# v9.1.0: Hive.dmg is listed twice, with one digest.
make_release v9.1.0
write_sums v9.1.0
grep ' Hive.dmg$' "$rel/download/v9.1.0/SHA256SUMS" >> "$rel/download/v9.1.0/SHA256SUMS"
# v9.0.0: an archive is listed twice, with two digests.
make_release v9.0.0
write_sums v9.0.0
printf '%064d  %s\n' 0 "$(name_in v9.0.0 "$mac_arm")" >> "$rel/download/v9.0.0/SHA256SUMS"
# v8.9.0: the checksums list a file that is no part of a release.
make_release v8.9.0
echo "class Hivefleet < Formula" > "$rel/download/v8.9.0/hivefleet.rb"
(cd "$rel/download/v8.9.0" && sha256_files -- *.tar.gz Hive.dmg hivefleet.rb > SHA256SUMS)
# v8.8.0: three things wrong at once.
make_release v8.8.0
rm "$rel/download/v8.8.0/Hive.dmg"
write_sums v8.8.0
echo "hive changed on the way" > "$rel/download/v8.8.0/$(name_in v8.8.0 "$mac_arm")"
grep " $(name_in v8.8.0 "$linux_hand")\$" "$rel/download/v8.8.0/SHA256SUMS" >> "$rel/download/v8.8.0/SHA256SUMS"
# v8.7.0: the checksums as `sha256sum -b` run from another folder writes
# them, in capitals, after a line that is no checksum, and with no newline
# at the end of the file. The installer reads such a file, so this does.
make_release v8.7.0
write_sums v8.7.0
odd=$(
  echo "not-a-digest  Hive.dmg"
  while read -r sum name; do
    printf '%s *./dist/%s\n' "$(echo "$sum" | tr 'abcdef' 'ABCDEF')" "$name"
  done < "$rel/download/v8.7.0/SHA256SUMS"
)
printf '%s' "$odd" > "$rel/download/v8.7.0/SHA256SUMS"
# v8.6.0: something answered in place of the checksums file.
make_release v8.6.0
echo '<html><body>Not Found</body></html>' > "$rel/download/v8.6.0/SHA256SUMS"

# ---- the made-up taps ----------------------------------------------------------

taps="$work/www/taps"

# make_tap NAME TAG [SUMS]: the tap NAME, holding the two formulae that
# scripts/brew-formula.sh writes for release TAG from its SHA256SUMS, or
# from the file SUMS.
make_tap() {
  mkdir -p "$taps/$1/Formula"
  if ! sh "$formulae" --tag "$2" --sums "${3:-$rel/download/$2/SHA256SUMS}" --out "$taps/$1/Formula" > "$work/formulae.log" 2>&1; then
    echo "release-check-test: scripts/brew-formula.sh did not write the formulae of $2:" >&2
    cat "$work/formulae.log" >&2
    exit 2
  fi
}

# The tap as it is after a release: it holds the latest one.
make_tap latest v9.9.9
# The tap nobody pushed to since an older release, and one older still.
make_tap stale v9.8.0
make_tap older v9.3.0
# A tap with no formula in it, and one with hive's alone.
mkdir -p "$taps/empty/Formula"
make_tap half v9.9.9
rm "$taps/half/Formula/hivefleet-hand.rb"
# The tap of a tag that was built again: the formulae name v9.9.9, with the
# checksum one archive had before.
sed "s/^[0-9a-f]*\(  hand-v9.9.9-x86_64-unknown-linux-gnu.tar.gz\)\$/$(printf '%064d' 0)\1/" \
  "$rel/download/v9.9.9/SHA256SUMS" > "$work/sums.before"
make_tap rebuilt v9.9.9 "$work/sums.before"
# A tap where something answered in place of a formula.
make_tap page v9.9.9
echo '<html><body>Not Found</body></html>' > "$taps/page/Formula/hivefleet.rb"
# A tap whose formula lacks the archive of one machine.
make_tap short v9.9.9
grep -v -- '-x86_64-apple-darwin.tar.gz"$' "$taps/short/Formula/hivefleet.rb" > "$work/formula.new"
mv "$work/formula.new" "$taps/short/Formula/hivefleet.rb"

# ---- the PATH the script runs with ---------------------------------------------

# The tools the script needs, and nothing that tells whether Apple has
# checked an app.
mkdir -p "$work/bin"
for tool in awk mktemp cp mv rm tr sort cat head tail grep sleep sha256sum shasum; do
  at=$(command -v "$tool" 2> /dev/null) || continue
  case "$at" in
    /*) ln -s "$at" "$work/bin/$tool" ;;
  esac
done

# stand_in DIR NAME BODY: a program NAME in DIR that runs BODY.
stand_in() {
  mkdir -p "$1"
  printf '#!/bin/sh\n%s\n' "$3" > "$1/$2"
  chmod 755 "$1/$2"
}

# A Mac whose stapler finds Apple's ticket on the image.
stand_in "$work/bin-stapled" xcrun 'if [ "$1 $2" = "stapler validate" ] && [ "${3##*/}" = Hive.dmg ]; then echo "The validate action worked!"; exit 0; fi; exit 64'
# A Mac that finds no ticket and whose Gatekeeper turns the image down.
stand_in "$work/bin-refused" xcrun 'echo "Hive.dmg does not have a ticket stapled to it."; exit 65'
stand_in "$work/bin-refused" spctl 'echo "$6: rejected" >&2; echo "source=no usable signature" >&2; exit 3'
# A Mac that finds no ticket on the image and whose Gatekeeper knows of one.
stand_in "$work/bin-known" xcrun 'echo "Hive.dmg does not have a ticket stapled to it."; exit 65'
stand_in "$work/bin-known" spctl 'echo "$6: accepted" >&2; echo "source=Notarized Developer ID" >&2; exit 0'

# ---- running the script ---------------------------------------------------------

begin() {
  case_name=$1
  why=""
  t_path="$work/bin"
  t_base=$rel
  t_tap="$taps/latest"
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
    } >&2
  fi
}

skip() {
  skipped=$((skipped + 1))
  printf 'skip  %s (%s)\n' "$case_name" "$1"
}

# run_check ARGS...: runs the script with nothing of the caller's
# environment. Leaves stdout in $out, stderr in $err, the status in $status.
run_check() {
  (
    cd "$work/cwd" || exit 97
    env -i PATH="$t_path" HOME="$work/home" TMPDIR="$work/tmp" \
      ${t_base:+"HIVE_RELEASE_BASE=$t_base"} \
      ${t_tap:+"HIVE_TAP_BASE=$t_tap"} \
      "$test_shell" "$script" "$@"
  ) > "$out" 2> "$err"
  status=$?
}

want_status() {
  if [ "$status" -ne "$1" ]; then
    wrong "the script ended with status $status, not $1"
  fi
}

want_out() {
  if ! grep -qF -- "$1" "$out"; then
    wrong "stdout does not say: $1"
  fi
}

want_no_out() {
  if grep -qF -- "$1" "$out"; then
    wrong "stdout says: $1"
  fi
}

want_err() {
  if ! grep -qF -- "$1" "$err"; then
    wrong "stderr does not say: $1"
  fi
}

want_quiet_err() {
  if [ -s "$err" ]; then
    wrong "stderr is not empty"
  fi
}

# want_lines WORD COUNT: COUNT lines of the report start with WORD.
want_lines() {
  got=$(grep -c "^$1 " "$out")
  if [ "$got" -ne "$2" ]; then
    wrong "stdout has $got lines that start with $1, not $2"
  fi
}

# want_files_ok COUNT: COUNT files of the release are reported as right.
# The lines of the tap's two formulae are not counted here.
want_files_ok() {
  got=$(grep '^ok ' "$out" | grep -vc '^ok  *Formula/')
  if [ "$got" -ne "$1" ]; then
    wrong "stdout calls $got files of the release right, not $1"
  fi
}

# want_tap_ok TAG: both formulae of the tap are reported as right for TAG.
want_tap_ok() {
  want_out "ok       Formula/hivefleet.rb: the Homebrew tap names $1, with the checksums SHA256SUMS lists"
  want_out "ok       Formula/hivefleet-hand.rb: the Homebrew tap names $1, with the checksums SHA256SUMS lists"
}

# want_whole TAG: the report of a whole release.
want_whole() {
  want_status 0
  want_files_ok 10
  want_out "ok       SHA256SUMS"
  want_out "ok       Hive.dmg"
  for each in $targets; do
    want_out "ok       hive-$1-$each.tar.gz"
    want_out "ok       hand-$1-$each.tar.gz"
  done
  want_out "is whole: its 10 files are there, and each matches its SHA-256 in SHA256SUMS."
  want_no_out "not whole"
  want_quiet_err
}

# want_broken TAG: the end of the report of a release that is not whole,
# and that building its tag again makes whole.
want_broken() {
  want_status 1
  want_out "Release $1 is not whole"
  want_out "  gh workflow run release.yml -f tag=$1"
  want_no_out "is whole"
  want_no_out "before a release carried the Mac app"
  want_quiet_err
}

# want_before_app TAG: the end of the report of a release that was cut
# before a release carried the Mac app. Building its tag again does not
# help, so the command for that is not printed.
want_before_app() {
  want_status 1
  want_out "Release $1 is not whole"
  want_out "It has no Hive.dmg and lists none, so it was cut before a release carried the Mac app."
  want_out "next release is whole."
  want_no_out "gh workflow run"
  want_no_out "is whole:"
  want_quiet_err
}

# ---- the cases -------------------------------------------------------------------

begin "a whole release passes, and every file is named"
run_check v9.9.9
want_whole v9.9.9
want_out "Release v9.9.9 at $rel"
want_tap_ok v9.9.9
want_out "each matches its SHA-256 in SHA256SUMS. The Homebrew tap installs it."
finish

begin "a file:// address of the folder reads the same"
t_base="file://$rel"
run_check v9.9.9
want_whole v9.9.9
finish

begin "latest is the release its checksums name"
run_check latest
want_whole v9.9.9
want_out "Release v9.9.9 (the latest) is whole"
finish

begin "a version without its v is the tag"
run_check 9.9.9
want_whole v9.9.9
finish

begin "a release with no Hive.dmg fails, and the line names Hive.dmg"
run_check v9.8.0
want_before_app v9.8.0
want_out "MISSING  Hive.dmg: SHA256SUMS does not list it, and the release does not hold it"
want_files_ok 9
want_lines MISSING 1
want_out "1 of the lines above says what is wrong"
finish

begin "a Hive.dmg that is listed and was never uploaded fails"
run_check v9.7.0
want_broken v9.7.0
want_out "MISSING  Hive.dmg: SHA256SUMS lists it and the release does not hold it: there is no $rel/download/v9.7.0/Hive.dmg"
want_files_ok 9
finish

begin "a Hive.dmg that was uploaded and is not listed fails"
run_check v9.6.0
want_broken v9.6.0
want_out "MISSING  Hive.dmg: SHA256SUMS does not list it. The release holds a file of that name, and nothing says what it must be."
want_files_ok 9
finish

begin "a missing archive fails, and the line names the archive"
run_check v9.5.0
want_broken v9.5.0
want_out "MISSING  hand-v9.5.0-x86_64-unknown-linux-gnu.tar.gz: SHA256SUMS does not list it, and the release does not hold it"
want_files_ok 9
want_lines MISSING 1
finish

begin "an archive that is listed and was never uploaded fails"
run_check v9.4.0
want_broken v9.4.0
want_out "MISSING  hand-v9.4.0-x86_64-unknown-linux-gnu.tar.gz: SHA256SUMS lists it and the release does not hold it"
want_files_ok 9
finish

begin "an archive that does not match its checksum fails, with both digests"
run_check v9.3.0
want_broken v9.3.0
listed=$(sed -n "s/^\([0-9a-f]*\)  hive-v9.3.0-aarch64-apple-darwin.tar.gz\$/\1/p" "$rel/download/v9.3.0/SHA256SUMS")
actual=$(sha256_files "$rel/download/v9.3.0/hive-v9.3.0-aarch64-apple-darwin.tar.gz")
want_out "WRONG    hive-v9.3.0-aarch64-apple-darwin.tar.gz: it does not match its SHA-256 in SHA256SUMS (expected $listed, got ${actual%% *})"
want_files_ok 9
want_lines WRONG 1
finish

begin "a Hive.dmg that does not match its checksum fails"
run_check v9.2.0
want_broken v9.2.0
want_out "WRONG    Hive.dmg: it does not match its SHA-256 in SHA256SUMS"
want_files_ok 9
want_no_out "Apple has"
finish

begin "a name listed twice fails, and the line names it"
run_check v9.1.0
want_broken v9.1.0
want_out "TWICE    Hive.dmg: SHA256SUMS lists it 2 times."
want_files_ok 9
want_lines TWICE 1
finish

begin "an archive listed twice with two digests fails, though one of them is right"
run_check v9.0.0
want_broken v9.0.0
want_out "TWICE    hive-v9.0.0-aarch64-apple-darwin.tar.gz: SHA256SUMS lists it 2 times."
want_files_ok 9
finish

begin "a file that is no part of a release fails when the checksums list it"
run_check v8.9.0
want_broken v8.9.0
want_out "EXTRA    hivefleet.rb: SHA256SUMS lists it, and it is no file of a release"
want_files_ok 10
finish

begin "everything that is wrong is named in one run"
run_check v8.8.0
want_before_app v8.8.0
want_out "MISSING  Hive.dmg:"
want_out "WRONG    hive-v8.8.0-aarch64-apple-darwin.tar.gz:"
want_out "TWICE    hand-v8.8.0-x86_64-unknown-linux-gnu.tar.gz:"
want_files_ok 7
want_out "3 of the lines above say what is wrong"
finish

begin "it reads SHA256SUMS in the forms the installer reads"
run_check v8.7.0
want_whole v8.7.0
finish

begin "a release with no SHA256SUMS fails, and the line names SHA256SUMS"
run_check v1.0.0
want_broken v1.0.0
want_out "MISSING  SHA256SUMS: there is no $rel/download/v1.0.0/SHA256SUMS. Is v1.0.0 a published release?"
want_files_ok 0
finish

begin "a page in place of SHA256SUMS fails"
run_check v8.6.0
want_broken v8.6.0
want_out "WRONG    SHA256SUMS: $rel/download/v8.6.0/SHA256SUMS lists no checksum"
finish

begin "--quick passes a whole release and says that it compared nothing"
run_check --quick v9.9.9
want_status 0
want_files_ok 10
want_out "ok       Hive.dmg: listed and there (not downloaded, so not compared with its checksum)"
want_out "is whole as far as --quick looks: each of its 10 files is listed once and there. No file was compared with its checksum."
want_no_out "Apple has"
want_quiet_err
finish

begin "--quick still names a file that is gone, a missing Hive.dmg and a name listed twice"
run_check --quick v9.4.0
want_broken v9.4.0
want_out "MISSING  hand-v9.4.0-x86_64-unknown-linux-gnu.tar.gz: SHA256SUMS lists it and the release does not hold it"
run_check --quick v9.8.0
want_before_app v9.8.0
want_out "MISSING  Hive.dmg: SHA256SUMS does not list it, and the release does not hold it"
run_check --quick v9.1.0
want_broken v9.1.0
want_out "TWICE    Hive.dmg:"
finish

begin "--quick does not see a file that is not the one its checksum was taken of"
run_check --quick v9.3.0
want_status 0
want_out "No file was compared with its checksum."
finish

# ---- the Homebrew tap -----------------------------------------------------------

begin "a tap that still names an older release fails, and both formulae are named"
t_tap="$taps/stale"
run_check v9.9.9
want_broken v9.9.9
want_out "WRONG    Formula/hivefleet.rb: the Homebrew tap names v9.8.0, not v9.9.9, so brew installs hive v9.8.0."
want_out "WRONG    Formula/hivefleet-hand.rb: the Homebrew tap names v9.8.0, not v9.9.9, so brew installs hive-hand v9.8.0."
want_out "the secret HOMEBREW_TAP_TOKEN is set and still good: docs/release.md, \"The Homebrew tap\"."
want_files_ok 10
want_lines WRONG 2
want_out "2 of the lines above say what is wrong"
want_out "For the Homebrew tap, set the secret HOMEBREW_TAP_TOKEN first"
finish

begin "a release from before the Mac app with a stale tap is told what the next release needs"
t_tap="$taps/older"
run_check v9.8.0
want_before_app v9.8.0
want_out "WRONG    Formula/hivefleet.rb: the Homebrew tap names v9.3.0, not v9.8.0"
want_out "For the Homebrew tap, set the secret HOMEBREW_TAP_TOKEN before that release is cut."
want_out "3 of the lines above say what is wrong"
finish

begin "a tap with no formula fails, and both formulae are named"
t_tap="$taps/empty"
run_check v9.9.9
want_broken v9.9.9
want_out "MISSING  Formula/hivefleet.rb: the Homebrew tap does not hold it (there is no $taps/empty/Formula/hivefleet.rb), so brew cannot install hive."
want_out "MISSING  Formula/hivefleet-hand.rb: the Homebrew tap does not hold it"
want_out "docs/release.md, \"The Homebrew tap\"."
want_files_ok 10
want_lines MISSING 2
finish

begin "a tap with one formula of the two fails, and names the other"
t_tap="$taps/half"
run_check v9.9.9
want_broken v9.9.9
want_out "ok       Formula/hivefleet.rb: the Homebrew tap names v9.9.9"
want_out "MISSING  Formula/hivefleet-hand.rb: the Homebrew tap does not hold it"
want_lines MISSING 1
finish

begin "a tap left as it was when the tag was built again fails, with both checksums"
t_tap="$taps/rebuilt"
run_check v9.9.9
want_broken v9.9.9
listed=$(sed -n "s/^\([0-9a-f]*\)  hand-v9.9.9-x86_64-unknown-linux-gnu.tar.gz\$/\1/p" "$rel/download/v9.9.9/SHA256SUMS")
want_out "WRONG    Formula/hivefleet-hand.rb: the Homebrew tap gives hand-v9.9.9-x86_64-unknown-linux-gnu.tar.gz the SHA-256 $(printf '%064d' 0) and SHA256SUMS lists $listed, so brew refuses the download."
want_out "ok       Formula/hivefleet.rb: the Homebrew tap names v9.9.9"
want_lines WRONG 1
finish

begin "a page in place of a formula fails"
t_tap="$taps/page"
run_check v9.9.9
want_broken v9.9.9
want_out "WRONG    Formula/hivefleet.rb: $taps/page/Formula/hivefleet.rb names no archive of hive with its SHA-256"
want_lines WRONG 1
finish

begin "a formula that lacks the archive of one machine fails, and names the archive"
t_tap="$taps/short"
run_check v9.9.9
want_broken v9.9.9
want_out "WRONG    Formula/hivefleet.rb: the Homebrew tap names v9.9.9 and no hive-v9.9.9-x86_64-apple-darwin.tar.gz"
want_lines WRONG 1
finish

begin "a tap that holds a later release is a note: it holds the newest one only"
run_check v8.7.0
want_whole v8.7.0
want_out "note     Formula/hivefleet.rb: the Homebrew tap holds a later release, v9.9.9."
want_out "note     Formula/hivefleet-hand.rb: the Homebrew tap holds a later release, v9.9.9."
want_out "each matches its SHA-256 in SHA256SUMS. The Homebrew tap holds a later release."
finish

begin "--quick reads the tap all the same"
run_check --quick v9.9.9
want_status 0
want_tap_ok v9.9.9
t_tap="$taps/stale"
run_check --quick v9.9.9
want_broken v9.9.9
want_out "WRONG    Formula/hivefleet.rb: the Homebrew tap names v9.8.0, not v9.9.9"
finish

begin "--no-tap leaves the tap out, and the verdict says so"
t_tap="$taps/stale"
run_check --no-tap v9.9.9
want_whole v9.9.9
want_no_out "Formula/"
want_out "each matches its SHA-256 in SHA256SUMS. The Homebrew tap was not read (--no-tap)."
t_tap="$work/no-such-tap"
run_check --no-tap v9.9.9
want_whole v9.9.9
finish

begin "a tap folder that is not there is no answer: status 2"
t_tap="$work/no-such-tap"
run_check v9.9.9
want_status 2
want_err "release-check.sh: there is no folder $work/no-such-tap (HIVE_TAP_BASE=$work/no-such-tap). Name a clone of the tap, or give --no-tap."
if [ -s "$out" ]; then
  wrong "a run that could not check printed a report"
fi
finish

# ---- whether Apple has checked the Mac app ----------------------------------------

begin "with no Mac tools it says that Apple's check could not be told"
run_check v9.9.9
want_whole v9.9.9
want_out "note     Hive.dmg: whether Apple has checked it (notarized) can be told on a Mac only, and was not"
finish

begin "a Hive.dmg with Apple's ticket is said to be notarized"
t_path="$work/bin-stapled:$work/bin"
run_check v9.9.9
want_whole v9.9.9
want_out "note     Hive.dmg: Apple has checked it (notarized)"
run_check --notarized v9.9.9
want_whole v9.9.9
finish

begin "a Hive.dmg Gatekeeper knows a ticket of is said to be notarized"
t_path="$work/bin-known:$work/bin"
run_check --notarized v9.9.9
want_whole v9.9.9
want_out "note     Hive.dmg: Apple has checked it (notarized)"
finish

begin "a Hive.dmg without a ticket is a note, and says how to open the app"
t_path="$work/bin-refused:$work/bin"
run_check v9.9.9
want_whole v9.9.9
want_out "note     Hive.dmg: Apple has not checked it (not notarized). macOS will not open the app at first: System Settings > Privacy & Security > Open Anyway."
finish

begin "--notarized fails a Hive.dmg without a ticket"
t_path="$work/bin-refused:$work/bin"
run_check --notarized v9.9.9
want_broken v9.9.9
want_out "WRONG    Hive.dmg: Apple has not checked it (not notarized), and --notarized asks for that."
want_files_ok 10
finish

begin "--notarized where it cannot be told is no answer: status 2"
run_check --notarized v9.9.9
want_status 2
want_err "release-check.sh: whether Apple has checked Hive.dmg can be told on a Mac only"
run_check --notarized --quick v9.9.9
want_status 2
want_err "release-check.sh: --notarized reads Hive.dmg itself, and --quick downloads no file."
finish

begin "what is not a release, or not an option, is refused with status 2"
run_check
want_status 2
want_err "release-check.sh: say which release to check: a tag, such as v0.2.0, or latest"
run_check v9.9.9 v9.8.0
want_status 2
want_err "release-check.sh: one release at a time: got 'v9.9.9' and 'v9.8.0'"
run_check 'v9.9.9/../v9.8.0'
want_status 2
want_err "is not a release tag. A tag looks like v0.2.0."
run_check newest
want_status 2
want_err "release-check.sh: 'newest' is not a release tag. A tag looks like v0.2.0."
run_check --fast v9.9.9
want_status 2
want_err "release-check.sh: unknown option '--fast'. Run it with --help to see the options."
t_base="$work/no-such-place"
run_check v9.9.9
want_status 2
want_err "release-check.sh: there is no folder $work/no-such-place"
if [ -s "$out" ]; then
  wrong "a run that could not check printed a report"
fi
finish

begin "--help prints the options and checks nothing"
run_check --help
want_status 0
want_out "  --quick "
want_out "  --notarized "
want_out "  HIVE_RELEASE_BASE "
want_no_out "Release "
want_quiet_err
finish

# ---- over http --------------------------------------------------------------------

probe() {
  curl -fsS -o /dev/null "$1" 2> /dev/null
}

nap() {
  sleep 0.1 2> /dev/null || sleep 1
}

# Serves the releases over http on 127.0.0.1 and sets http_base. The file
# it is asked for first is one only this run has, so a server another test
# left on the port is not taken for this one.
http_base=""
start_server() {
  has python3 || return 1
  echo "$$" > "$work/www/this-is-$$"
  port=$((50000 + $$ % 10000))
  tries=0
  while [ "$tries" -lt 20 ]; do
    (cd "$work/www" && exec python3 -m http.server "$port" --bind 127.0.0.1 > "$work/server.log" 2>&1) &
    server_pid=$!
    waited=0
    while [ "$waited" -lt 50 ] && kill -0 "$server_pid" 2> /dev/null; do
      if probe "http://127.0.0.1:$port/this-is-$$"; then
        http_base="http://127.0.0.1:$port/releases"
        return 0
      fi
      nap
      waited=$((waited + 1))
    done
    kill "$server_pid" 2> /dev/null
    wait "$server_pid" 2> /dev/null
    server_pid=""
    port=$((port + 1))
    if [ "$port" -gt 59999 ]; then
      port=50000
    fi
    tries=$((tries + 1))
  done
  return 1
}

begin "over http it downloads each file, and names what is not there"
if ! has curl; then
  skip "there is no curl"
elif ! start_server; then
  skip "no python3 to serve the releases, or no free port"
else
  mkdir -p "$work/bin-curl"
  ln -s "$(command -v curl)" "$work/bin-curl/curl"
  t_path="$work/bin-curl:$work/bin"
  t_base=$http_base
  t_tap="${http_base%/releases}/taps/latest"
  run_check v9.9.9
  want_whole v9.9.9
  want_out "Release v9.9.9 at $http_base"
  want_tap_ok v9.9.9
  t_tap="${http_base%/releases}/taps/stale"
  run_check v9.9.9
  want_broken v9.9.9
  want_out "WRONG    Formula/hivefleet.rb: the Homebrew tap names v9.8.0, not v9.9.9"
  t_tap="${http_base%/releases}/taps/empty"
  run_check --quick v9.9.9
  want_broken v9.9.9
  want_out "MISSING  Formula/hivefleet.rb: the Homebrew tap does not hold it (there is no ${http_base%/releases}/taps/empty/Formula/hivefleet.rb)"
  t_tap="${http_base%/releases}/taps/latest"
  run_check latest
  want_whole v9.9.9
  run_check v9.8.0
  want_before_app v9.8.0
  want_out "MISSING  Hive.dmg: SHA256SUMS does not list it, and the release does not hold it"
  run_check v9.7.0
  want_broken v9.7.0
  want_out "MISSING  Hive.dmg: SHA256SUMS lists it and the release does not hold it: there is no $http_base/download/v9.7.0/Hive.dmg"
  run_check v9.6.0
  want_broken v9.6.0
  want_out "MISSING  Hive.dmg: SHA256SUMS does not list it. The release holds a file of that name"
  run_check v9.3.0
  want_broken v9.3.0
  want_out "WRONG    hive-v9.3.0-aarch64-apple-darwin.tar.gz: it does not match its SHA-256 in SHA256SUMS"
  run_check --quick v9.9.9
  want_status 0
  want_files_ok 10
  run_check --quick v9.4.0
  want_broken v9.4.0
  want_out "MISSING  hand-v9.4.0-x86_64-unknown-linux-gnu.tar.gz: SHA256SUMS lists it and the release does not hold it: there is no $http_base/download/v9.4.0/hand-v9.4.0-x86_64-unknown-linux-gnu.tar.gz"
  run_check v1.0.0
  want_broken v1.0.0
  want_out "MISSING  SHA256SUMS: there is no $http_base/download/v1.0.0/SHA256SUMS. Is v1.0.0 a published release?"
  finish
fi

# A download can fail though the file is there: no network, a server that
# answers with an error. That is no proof that the release lacks the file,
# so the script must not say MISSING. It tries once more, and then says
# UNKNOWN and ends with 2. The stand-ins below are a curl that turns away
# what its case names and hands everything else to the real curl.
real_curl=$(command -v curl 2> /dev/null || true)
# curl_that DIR BODY: a curl in DIR that runs BODY with the address it was
# asked for in $address, and then the real curl.
curl_that() {
  mkdir -p "$1"
  {
    printf '#!/bin/sh\n'
    printf 'for address in "$@"; do :; done\n'
    printf '%s\n' "$2"
    printf 'exec "%s" "$@"\n' "$real_curl"
  } > "$1/curl"
  chmod 755 "$1/curl"
}

begin "a server that does not answer is UNKNOWN, not MISSING, and ends with 2"
if [ -z "$http_base" ]; then
  skip "there is no curl, or no python3 to serve the releases"
else
  t_path="$work/bin-curl:$work/bin"
  t_base=http://127.0.0.1:9/releases
  run_check --no-tap v9.9.9
  want_status 2
  want_out "UNKNOWN  SHA256SUMS: could not download http://127.0.0.1:9/releases/download/v9.9.9/SHA256SUMS: curl: (7)"
  want_out "Release v9.9.9 could not be checked to the end: 1 of the lines above says what could not be read."
  want_no_out "MISSING"
  want_no_out "not whole"
  want_no_out "is whole"
  want_quiet_err
  finish
fi

begin "a file the server fails to send is UNKNOWN, and the files after it are still checked"
if [ -z "$http_base" ]; then
  skip "there is no curl, or no python3 to serve the releases"
else
  # shellcheck disable=SC2016 # the stand-in's own text
  curl_that "$work/bin-503" 'case "$address" in *hand-v9.9.9-x86_64-apple-darwin.tar.gz) printf 503; echo "curl: (22) The requested URL returned error: 503" >&2; exit 22 ;; esac'
  t_path="$work/bin-503:$work/bin"
  t_base=$http_base
  t_tap="${http_base%/releases}/taps/latest"
  run_check v9.9.9
  want_status 2
  want_out "UNKNOWN  hand-v9.9.9-x86_64-apple-darwin.tar.gz: could not download $http_base/download/v9.9.9/hand-v9.9.9-x86_64-apple-darwin.tar.gz: the server answered 503"
  want_files_ok 9
  want_out "ok       Hive.dmg"
  want_tap_ok v9.9.9
  want_out "Nothing that was read is wrong. Run this again."
  want_no_out "MISSING"
  want_no_out "not whole"
  want_no_out "is whole"
  run_check --quick v9.9.9
  want_status 2
  want_out "UNKNOWN  hand-v9.9.9-x86_64-apple-darwin.tar.gz: could not reach $http_base/download/v9.9.9/hand-v9.9.9-x86_64-apple-darwin.tar.gz: the server answered 503"
  # What is wrong is still wrong, and counts for more than what is not known.
  run_check v9.8.0
  want_status 1
  want_out "MISSING  Hive.dmg: SHA256SUMS does not list it, and the release does not hold it"
  finish
fi

begin "a formula the server fails to send is UNKNOWN, not a tap without it"
if [ -z "$http_base" ]; then
  skip "there is no curl, or no python3 to serve the releases"
else
  # shellcheck disable=SC2016 # the stand-in's own text
  curl_that "$work/bin-tap-500" 'case "$address" in */Formula/hivefleet.rb) printf 500; echo "curl: (22) The requested URL returned error: 500" >&2; exit 22 ;; esac'
  t_path="$work/bin-tap-500:$work/bin"
  t_base=$http_base
  t_tap="${http_base%/releases}/taps/latest"
  run_check v9.9.9
  want_status 2
  want_out "UNKNOWN  Formula/hivefleet.rb: could not download ${http_base%/releases}/taps/latest/Formula/hivefleet.rb: the server answered 500"
  want_out "ok       Formula/hivefleet-hand.rb"
  want_files_ok 10
  want_no_out "The Homebrew tap installs it."
  finish
fi

begin "a download that fails once and then works is tried again, and the release passes"
if [ -z "$http_base" ]; then
  skip "there is no curl, or no python3 to serve the releases"
else
  curl_that "$work/bin-once" "case \"\$address\" in *hive-v9.9.9-x86_64-unknown-linux-gnu.tar.gz) if [ ! -f '$work/failed-once' ]; then : > '$work/failed-once'; printf 000; echo 'curl: (56) Recv failure: Connection reset by peer' >&2; exit 56; fi ;; esac"
  t_path="$work/bin-once:$work/bin"
  t_base=$http_base
  t_tap="${http_base%/releases}/taps/latest"
  run_check v9.9.9
  want_whole v9.9.9
  if [ ! -f "$work/failed-once" ]; then
    wrong "the stand-in was never asked for the archive, so nothing was tried again"
  fi
  finish
fi

begin "with neither curl nor wget it says that it needs one"
t_base=http://127.0.0.1:9/releases
run_check v9.9.9
want_status 2
want_err "release-check.sh: this needs curl or wget to download."
# A release in a folder and a tap on the web needs one too.
t_base=$rel
t_tap=http://127.0.0.1:9/tap
run_check v9.9.9
want_status 2
want_err "release-check.sh: this needs curl or wget to download."
run_check --no-tap v9.9.9
want_whole v9.9.9
finish

# ---- the names, here and elsewhere -------------------------------------------------

# The files this script asks a release for are the ones the release workflow
# publishes, and it reads them from where the installer does: a file renamed
# in one place must fail here.
begin "the check, the release workflow and the installer name the same things"
if [ ! -f "$workflow" ] || [ ! -f "$installer" ]; then
  skip "no release.yml or no install.sh beside this copy"
else
  status=0
  : > "$out"
  : > "$err"
  for triple in $targets; do
    if ! grep -qF "hive-\$TAG-$triple.tar.gz" "$workflow" || ! grep -qF "hand-\$TAG-$triple.tar.gz" "$workflow"; then
      wrong "the workflow does not ask for the hive and hand archives of $triple"
    fi
  done
  # shellcheck disable=SC2016 # $TAG is the workflow's own text, looked for as it is written there
  built=$(grep -oE '"(hive|hand)-\$TAG-[a-z0-9_-]+\.tar\.gz"' "$workflow" | sort -u | wc -l | tr -d ' ')
  if [ "$built" -ne 8 ]; then
    wrong "the workflow names $built archives, and this checks 8"
  fi
  if ! grep -qF 'sha256sum -- *.tar.gz Hive.dmg > SHA256SUMS' "$workflow"; then
    wrong "the workflow does not write SHA256SUMS of the archives and Hive.dmg"
  fi
  if ! grep -qF 'APP="Hive.dmg"' "$script" || ! grep -qF 'CHECKSUMS="SHA256SUMS"' "$script"; then
    wrong "the script no longer names Hive.dmg and SHA256SUMS"
  fi
  if ! grep -qF 'sh scripts/release-check.sh "$TAG"' "$workflow"; then
    wrong "the workflow does not check the release it publishes with this script"
  fi
  # The tap this reads when it is told no other is the one the workflow
  # pushes to when it is told no other.
  ours=$(sed -n 's/^TAP="https:\/\/raw\.githubusercontent\.com\/\(.*\)\/HEAD"$/\1/p' "$script")
  theirs=$(sed -n "s/^ *TAP_REPOSITORY: .*|| '\([^']*\)' }}\$/\1/p" "$workflow" | sort -u)
  if [ -z "$ours" ] || [ "$ours" != "$theirs" ]; then
    wrong "the script reads the tap '$ours' and the workflow pushes to '$theirs'"
  fi
  ours=$(sed -n 's/^REPO="\([^"]*\)"$/\1/p' "$script")
  theirs=$(sed -n 's/^ *REPO="\([^"]*\)"$/\1/p' "$installer")
  if [ -z "$ours" ] || [ "$ours" != "$theirs" ]; then
    wrong "the script reads releases of '$ours' and the installer of '$theirs'"
  fi
  if ! grep -qF 'HIVE_RELEASE_BASE:-$REPO/releases' "$script" || ! grep -qF 'HIVE_RELEASE_BASE:-$REPO/releases' "$installer"; then
    wrong "the script and the installer do not both read HIVE_RELEASE_BASE"
  fi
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
