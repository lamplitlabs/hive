#!/bin/sh
# Has Apple check a signed disk image (notarizes it) and attaches Apple's
# ticket to it: the last step of build.sh --dmg when a notary key is named.
#
#   apps/macos/scripts/notarize.sh apps/macos/build/Hive.dmg
#
# Who asks is named as build.sh names it (build.sh --help): NOTARY_PROFILE,
# or NOTARY_KEY with NOTARY_KEY_ID and NOTARY_ISSUER. NOTARY_TIMEOUT is how
# long to wait for Apple's answer (30m when not set; 90s, 45m and 2h are
# durations).
#
# It sends the image (xcrun notarytool submit --wait) and goes by what Apple
# said of it. What to do next differs with the answer, so the script ends
# differently for each:
#
#   0    Apple accepted the image, and its ticket is attached (stapled).
#   1    Apple turned the image down, and its reasons are printed (xcrun
#        notarytool log). Or the image never reached Apple, or the ticket
#        could not be attached: the tool's own lines say why. Something has
#        to change before it is worth trying again.
#   75   Apple took the image and had not answered when the wait ended.
#        Apple has said neither yes nor no, and its check goes on without
#        this build: the same build is worth running again on a day Apple
#        answers sooner. 75 is what sysexits.h calls a temporary failure.
#   2    it was not called as above.
#
# notarytool's own exit status is not enough to tell these apart: it ends
# badly for an image Apple is still checking, and the answer itself is in
# what it prints (status: Accepted, Invalid, Rejected). So the answer is
# read from those lines, and Apple is asked once more (xcrun notarytool
# info) when the wait ended without one. When that cannot be read either,
# the ticket decides: there is one to attach only for an image Apple
# accepted.
#
# NOTARY_ID_FILE=<path> gets the submission's id, the name Apple knows this
# image by, as soon as Apple gives one: what a release's job quotes when it
# says that Apple has not answered (.github/workflows/release.yml).
#
# Everything it says goes to stderr, as build.sh's lines do: stdout is
# build.sh's, for the one path it prints.
#
# scripts/tests/mac-notarize-test.sh is its test. It puts a stand-in for
# xcrun on the PATH, so it needs neither a Mac nor Apple.
set -u

say() { printf '%s\n' "$*" >&2; }

if [ $# -ne 1 ]; then
  say "notarize.sh: give the one file to notarize, as in: apps/macos/scripts/notarize.sh apps/macos/build/Hive.dmg"
  exit 2
fi
file=$1
name=${file##*/}
[ -f "$file" ] || { say "notarize.sh: $file is not a file"; exit 2; }

# How Apple is asked, and the same in words a person can paste. The key's id
# and issuer are left out of those words: a log is no place for them.
if [ -n "${NOTARY_PROFILE:-}" ]; then
  how="--keychain-profile $NOTARY_PROFILE"
elif [ -n "${NOTARY_KEY:-}" ]; then
  [ -f "$NOTARY_KEY" ] || { say "notarize.sh: NOTARY_KEY $NOTARY_KEY is not a file"; exit 2; }
  if [ -z "${NOTARY_KEY_ID:-}" ] || [ -z "${NOTARY_ISSUER:-}" ]; then
    say "notarize.sh: NOTARY_KEY needs NOTARY_KEY_ID and NOTARY_ISSUER beside it"
    exit 2
  fi
  how="--key AuthKey_XXXXXXXXXX.p8 --key-id <the key's id> --issuer <the issuer id>"
else
  say "notarize.sh: name who asks Apple: NOTARY_PROFILE, or NOTARY_KEY with NOTARY_KEY_ID and NOTARY_ISSUER"
  exit 2
fi
timeout=${NOTARY_TIMEOUT:-30m}

# notary WORDS...: xcrun notarytool WORDS, asked as the one named above.
notary() {
  if [ -n "${NOTARY_PROFILE:-}" ]; then
    xcrun notarytool "$@" --keychain-profile "$NOTARY_PROFILE"
  else
    xcrun notarytool "$@" --key "$NOTARY_KEY" --key-id "$NOTARY_KEY_ID" --issuer "$NOTARY_ISSUER"
  fi
}

work=$(mktemp -d "${TMPDIR:-/tmp}/hive-notarize.XXXXXX") || { say "notarize.sh: could not make a temporary folder in ${TMPDIR:-/tmp}"; exit 1; }
trap 'rm -rf "$work"' EXIT
trap 'exit 1' HUP INT TERM

# answer_in FILE: the last `status:` line of what notarytool printed into
# FILE, or nothing. Its progress line (Current status: In Progress....) is
# redrawn in place and starts with another word, so it is not one of them.
answer_in() {
  tr '\r' '\n' < "$1" | sed -n 's/^ *status: *\(.*[^ ]\) *$/\1/p' | tail -n 1
}

say "Notarizing $name (Apple usually answers within a few minutes; this waits $timeout at most)"
notary submit "$file" --wait --timeout "$timeout" 2>&1 | tee "$work/sent" >&2

id=$(tr '\r' '\n' < "$work/sent" | sed -n 's/^ *id: *\([0-9A-Fa-f]\{8\}-[0-9A-Fa-f-]\{27\}\) *$/\1/p' | head -n 1)
if [ -z "$id" ]; then
  say "notarize.sh: $name did not reach Apple: notarytool gave no submission id, and its lines above say why (a key, key id or issuer Apple does not know is refused here)"
  exit 1
fi
if [ -n "${NOTARY_ID_FILE:-}" ]; then
  printf '%s\n' "$id" > "$NOTARY_ID_FILE" || say "notarize.sh: could not write the submission id to $NOTARY_ID_FILE"
fi

answer=$(answer_in "$work/sent")
stapled=0
if [ -z "$answer" ]; then
  # The wait ended with no answer. Apple may have given one since.
  if notary info "$id" > "$work/asked" 2>&1; then
    answer=$(answer_in "$work/asked")
  fi
  if [ -n "$answer" ]; then
    say "Asked Apple once more about $id: $answer"
  else
    # Apple could not be asked, or what it said could not be read. There is
    # a ticket to attach only for an image Apple accepted, so try.
    say "Apple could not be asked again about $id. Trying to attach a ticket, which there is only if Apple accepted the image:"
    if xcrun stapler staple "$file" >&2; then
      answer=Accepted
      stapled=1
    fi
  fi
fi

case "$answer" in
  Accepted)
    if [ "$stapled" -eq 0 ] && ! xcrun stapler staple "$file" >&2; then
      say "notarize.sh: Apple accepted $name ($id), and its ticket could not be attached: xcrun stapler staple said why, above"
      exit 1
    fi
    say "Apple accepted $name ($id), and its ticket is attached"
    ;;
  "In Progress" | "")
    if [ -n "$answer" ]; then
      say "notarize.sh: Apple has $name and has not answered (this waited $timeout at most): it still says In Progress, so the image carries no ticket."
      say "  Nothing was turned down: Apple has said neither yes nor no. It took the image with this key and goes on checking it without this build."
    else
      say "notarize.sh: Apple has $name, the wait ($timeout at most) ended with no answer, Apple could not be asked again, and there was no ticket to attach, so the image carries none."
      say "  Apple had said neither yes nor no when the wait ended, and what it says now is not known. It took the image with this key and goes on checking it without this build."
    fi
    say "  Apple knows the image as $id. How it stands, and every image this account has sent:"
    say "    xcrun notarytool info $id $how"
    say "    xcrun notarytool history $how"
    say "  The next build sends its own image and waits for its own answer. Build again when Apple answers sooner."
    exit 75
    ;;
  *)
    say "notarize.sh: Apple turned $name down ($id, status $answer). Its reasons:"
    if ! notary log "$id" >&2; then
      say "notarize.sh: Apple's reasons could not be fetched. Ask for them with: xcrun notarytool log $id $how"
    fi
    exit 1
    ;;
esac
