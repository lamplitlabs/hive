#!/bin/sh
# Checks that a published release of Hive is whole: every file a release
# holds is there to download, and is the file its checksum was taken of.
#
#   sh scripts/release-check.sh v0.2.0
#   sh scripts/release-check.sh latest
#   sh scripts/release-check.sh --quick v0.2.0        only that each file is listed and there
#   sh scripts/release-check.sh --notarized v0.2.0    and Apple must have checked the Mac app
#   sh scripts/release-check.sh --no-tap v0.2.0       leave the Homebrew tap out
#
# A release holds ten files (docs/release.md, "What one release holds"):
#
#   hive-<tag>-<target>.tar.gz    hive, for each of the four targets
#   hand-<tag>-<target>.tar.gz    hive-hand, for each of the four targets
#   Hive.dmg                      the Mac app
#   SHA256SUMS                    one line for each of the nine above
#
# This downloads SHA256SUMS, then every file it must list, and compares
# each with its line. It prints one line a file and ends with 0 only when
# nothing is missing, nothing is listed twice, nothing else is listed and
# every file matches. A release that fails is built again by running the
# release workflow for its tag (docs/release.md, "Checking a release").
#
# A file is called missing only when the place it was asked of said that
# there is no such file. A download that failed in any other way (no
# network, a server that answered with an error) is tried once more, and is
# then reported as UNKNOWN with what went wrong: the check ends with 2, and
# says nothing about that file.
#
# A release is also what `brew install lamplitlabs/tap/hivefleet` gives, so
# the two formulae in the Homebrew tap are read too (Formula/hivefleet.rb
# and Formula/hivefleet-hand.rb): each must name the four archives of this
# release with the checksums SHA256SUMS lists. A tap that still names an
# older release fails the check; one that names a later release is a note,
# because the tap holds the newest release only. The tap is read from
# HIVE_TAP_BASE: https://raw.githubusercontent.com/lamplitlabs/homebrew-tap/HEAD
# when it is not set. GitHub may serve that address from a copy up to five
# minutes old, so right after a release a clone of the tap, named as a
# folder, is the sure way to read it; the release workflow does that.
#
# The release is read from HIVE_RELEASE_BASE, the variable the installer
# reads too: https://github.com/lamplitlabs/hive/releases when it is not
# set. A folder on this machine, or a file:// address of one, is read
# without a network: its files are at <base>/download/<tag>/, and the
# latest release's SHA256SUMS at <base>/latest/download/. HIVE_TAP_BASE
# takes a folder the same way: the formulae are at <tap>/Formula/.
#
# It installs nothing and runs nothing it downloads. Its downloads go to a
# temporary folder that it removes. The names here are the ones
# .github/workflows/release.yml publishes; scripts/tests/release-check-test.sh
# checks the two files against each other, and needs no network.
set -u

REPO="https://github.com/lamplitlabs/hive"
TAP="https://raw.githubusercontent.com/lamplitlabs/homebrew-tap/HEAD"
CHECKSUMS="SHA256SUMS"
APP="Hive.dmg"
TARGETS="aarch64-apple-darwin x86_64-apple-darwin x86_64-unknown-linux-gnu aarch64-unknown-linux-gnu"
NEWLINE='
'

info() {
  printf '%s\n' "$*"
}

warn() {
  printf '%s\n' "$*" >&2
}

# Something that kept the check from being made: status 2, not the 1 of a
# release that was checked and is not whole.
stop() {
  warn "release-check.sh: $*"
  exit 2
}

has() {
  command -v "$1" > /dev/null 2>&1
}

usage() {
  cat << 'EOF'
Check that a published release of Hive is whole.

  sh scripts/release-check.sh [--quick] [--notarized] [--no-tap] TAG

TAG is a release, such as v0.2.0, or the word latest.

Options:
  --quick       only see that each file is listed once in SHA256SUMS and is
                there to download; no file is downloaded whole, so no file
                is compared with its checksum
  --notarized   fail when Apple has not checked (notarized) Hive.dmg; without
                this the answer is a note. It can be told on a Mac only.
  --no-tap      do not read the Homebrew tap, for a release whose formulae
                are not pushed yet
  --help        print this

Other variables:
  HIVE_RELEASE_BASE   where the releases are, in place of
                      https://github.com/lamplitlabs/hive/releases; a folder
                      on this machine or a file:// address of one is read
                      without a network
  HIVE_TAP_BASE       where the Homebrew tap is, in place of
                      https://raw.githubusercontent.com/lamplitlabs/homebrew-tap/HEAD;
                      a folder (a clone of the tap) is read the same way

It ends with 0 when the release is whole, with 1 when it is not, and with
2 when the check could not be made: a download that failed for another
reason than a file that is not there is UNKNOWN, not MISSING.
EOF
}

quick=0
want_notarized=0
read_tap=1
asked=""
while [ $# -gt 0 ]; do
  case "$1" in
    --quick) quick=1 ;;
    --notarized) want_notarized=1 ;;
    --no-tap) read_tap=0 ;;
    -h | --help)
      usage
      exit 0
      ;;
    -*)
      stop "unknown option '$1'. Run it with --help to see the options."
      ;;
    *)
      if [ -n "$asked" ]; then
        stop "one release at a time: got '$asked' and '$1'"
      fi
      asked=$1
      ;;
  esac
  shift
done
if [ -z "$asked" ]; then
  stop "say which release to check: a tag, such as v0.2.0, or latest"
fi
if [ "$quick" -eq 1 ] && [ "$want_notarized" -eq 1 ]; then
  stop "--notarized reads $APP itself, and --quick downloads no file. Give one of the two."
fi

case "$asked" in
  latest) tag="" ;;
  [0123456789]*) tag="v$asked" ;;
  *) tag=$asked ;;
esac

# A tag goes into an address, so it may hold nothing but what a version does.
check_tag() {
  case "$1" in
    v[0123456789]*) ;;
    *) stop "'$1' is not a release tag. A tag looks like v0.2.0." ;;
  esac
  case "$1" in
    *[!0123456789abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ._+-]*)
      stop "'$1' is not a release tag. A tag looks like v0.2.0."
      ;;
  esac
}
if [ -n "$tag" ]; then
  check_tag "$tag"
fi

base=${HIVE_RELEASE_BASE:-$REPO/releases}
base=${base%/}
tap=${HIVE_TAP_BASE:-$TAP}
tap=${tap%/}

# on_this_machine ADDRESS: prints the path of ADDRESS when it is a file or
# a folder of this machine, and nothing when it is on the web.
on_this_machine() {
  case "$1" in
    [Hh][Tt][Tt][Pp]://* | [Hh][Tt][Tt][Pp][Ss]://*) ;;
    file://*) info "${1#file://}" ;;
    *) info "$1" ;;
  esac
}

# What is read from the web needs a program that downloads; a folder must
# be there.
fetcher=""
wget_no_hsts=""
from_web=0
folder=$(on_this_machine "$base")
if [ -z "$folder" ]; then
  from_web=1
elif [ ! -d "$folder" ]; then
  stop "there is no folder $folder (HIVE_RELEASE_BASE=$base)"
fi
if [ "$read_tap" -eq 1 ]; then
  folder=$(on_this_machine "$tap")
  if [ -z "$folder" ]; then
    from_web=1
  elif [ ! -d "$folder" ]; then
    stop "there is no folder $folder (HIVE_TAP_BASE=$tap). Name a clone of the tap, or give --no-tap."
  fi
fi
if [ "$from_web" -eq 1 ]; then
  if has curl; then
    fetcher=curl
  elif has wget; then
    fetcher=wget
    # GNU wget notes the sites it met in a file in HOME; where it has a
    # switch for that, this leaves no such file behind.
    case "$(wget --help 2>&1 || true)" in
      *--no-hsts*) wget_no_hsts=--no-hsts ;;
    esac
  else
    stop "this needs curl or wget to download. Install one of them and run it again."
  fi
fi
if has sha256sum; then
  hasher=sha256sum
elif has shasum; then
  hasher=shasum
else
  stop "found neither sha256sum nor shasum, so no file could be checked. Install one of them and run this again."
fi
for tool in awk mktemp; do
  has "$tool" || stop "this needs $tool. Install it and run this again."
done

tmp=$(mktemp -d "${TMPDIR:-/tmp}/hive-release-check.XXXXXX") || stop "could not make a temporary directory in ${TMPDIR:-/tmp}"
trap 'rm -rf "$tmp"' EXIT
trap 'exit 2' HUP INT TERM

# address NAME: where the file NAME of the release is.
address() {
  info "$base/download/$tag/$1"
}

# Why the last fetch or there failed: "absent" when the place that was
# asked said there is no such file, and else what went wrong, in words.
why_not=""

# web ADDRESS FILE PART: asks the web for ADDRESS. PART is `whole` to put it
# in FILE, or `first` to see that it is there without taking all of it:
# curl asks for its first byte, wget for its headers.
web() {
  from=$1
  into=$2
  part=$3
  why_not=""
  : > "$tmp/err"
  case "$fetcher" in
    curl)
      set -- -fsSL --retry 3 -w '%{http_code}'
      case "$from" in
        https://*) set -- "$@" --proto '=https' --tlsv1.2 ;;
      esac
      if [ "$part" = first ]; then
        set -- "$@" -r 0-0 -o /dev/null
      else
        set -- "$@" -o "$into"
      fi
      code=$(curl "$@" "$from" 2> "$tmp/err") && return 0
      case "$code" in
        404 | 410) why_not=absent ;;
        "" | 000) why_not=$(head -n 1 "$tmp/err") ;;
        *) why_not="the server answered $code" ;;
      esac
      ;;
    wget)
      # -nv and not -q: what the server answered is in what wget prints.
      if [ "$part" = first ]; then
        wget -nv ${wget_no_hsts:+"$wget_no_hsts"} --spider "$from" 2> "$tmp/err" && return 0
      else
        wget -nv ${wget_no_hsts:+"$wget_no_hsts"} -O "$into" "$from" 2> "$tmp/err" && return 0
      fi
      if grep -Eq '(ERROR|HTTP/[0-9.]+) (404|410)' "$tmp/err"; then
        why_not=absent
      else
        why_not=$(tail -n 1 "$tmp/err")
      fi
      ;;
  esac
  if [ -z "$why_not" ]; then
    why_not="$fetcher did not say why"
  fi
  return 1
}

# get ADDRESS FILE PART: as web, for an address on this machine too, and
# with a second try after a moment when the first did not get an answer.
get() {
  path=$(on_this_machine "$1")
  if [ -n "$path" ]; then
    why_not=""
    if [ ! -f "$path" ]; then
      why_not=absent
      return 1
    fi
    if [ "$3" = first ] || cp "$path" "$2" 2> "$tmp/err"; then
      return 0
    fi
    why_not=$(head -n 1 "$tmp/err")
    return 1
  fi
  if web "$1" "$2" "$3"; then
    return 0
  fi
  if [ "$why_not" = absent ]; then
    return 1
  fi
  sleep 2
  web "$1" "$2" "$3"
}

# fetch ADDRESS FILE: succeeds when FILE holds what ADDRESS serves.
fetch() {
  get "$1" "$2" whole
}

# there ADDRESS: succeeds when ADDRESS serves a file.
there() {
  get "$1" "" first
}

# Prints the SHA-256 of FILE in lowercase hex.
sha256_of() {
  case "$hasher" in
    sha256sum) digest=$(sha256sum < "$1") || return 1 ;;
    shasum) digest=$(shasum -a 256 < "$1") || return 1 ;;
  esac
  info "${digest%% *}" | tr 'ABCDEF' 'abcdef'
}

# Reads a checksums file as sha256sum and shasum write it (64 hex digits,
# blanks, an optional *, the file name) and prints "digest name" for every
# line of that shape, the way the installer and `hive update` read it: a
# directory in front of the name is dropped and any other line is skipped.
read_checksums() {
  cr=$(printf '\r')
  while read -r sum name || [ -n "$sum" ]; do
    name=${name%"$cr"}
    name=${name#\*}
    name=${name##*/}
    if [ -z "$name" ] || [ "${#sum}" -ne 64 ]; then
      continue
    fi
    case "$sum" in
      *[!0123456789abcdefABCDEF]*) continue ;;
    esac
    info "$(info "$sum" | tr 'ABCDEF' 'abcdef') $name"
  done < "$1"
}

# times_listed NAME: how many lines of the checksums name NAME.
times_listed() {
  awk -v name="$1" '$2 == name { n++ } END { print n + 0 }' "$tmp/sums"
}

wrong=0
# How many of those lines are about the Homebrew tap, and whether the
# release is one from before a release carried the Mac app.
tap_wrong=0
before_app=0
# What the verdict of a whole release says about the Homebrew tap.
tap_says=""
# said WORD NAME [WHY]: one line of the report.
said() {
  if [ $# -gt 2 ]; then
    printf '%-8s %s: %s\n' "$1" "$2" "$3"
  else
    printf '%-8s %s\n' "$1" "$2"
  fi
}
bad() {
  wrong=$((wrong + 1))
  said "$@"
}
# What could not be read, so that nothing can be said of it.
unknown=0
unsure() {
  unknown=$((unknown + 1))
  said UNKNOWN "$@"
}

# The verdict, and what to do about a release that is not whole.
verdict() {
  info ""
  if [ "$wrong" -eq 0 ] && [ "$unknown" -gt 0 ]; then
    info "Release $shown could not be checked to the end: $unknown of the lines above $([ "$unknown" -eq 1 ] && info says || info say) what could not be read."
    info "Nothing that was read is wrong. Run this again."
    exit 2
  fi
  if [ "$wrong" -eq 0 ]; then
    if [ "$quick" -eq 1 ]; then
      info "Release $shown is whole as far as --quick looks: each of its 10 files is listed once and there. No file was compared with its checksum.$tap_says"
    else
      info "Release $shown is whole: its 10 files are there, and each matches its SHA-256 in $CHECKSUMS.$tap_says"
    fi
    exit 0
  fi
  info "Release $shown is not whole: $wrong of the lines above $([ "$wrong" -eq 1 ] && info says || info say) what is wrong."
  if [ "$unknown" -gt 0 ]; then
    info "$unknown more $([ "$unknown" -eq 1 ] && info says || info say) what could not be read."
  fi
  if [ -z "$tag" ]; then
    exit 1
  fi
  if [ "$before_app" -eq 1 ]; then
    # The release workflow lists Hive.dmg in every SHA256SUMS it writes, so
    # a release that neither lists nor holds one was cut before it did.
    info "It has no $APP and lists none, so it was cut before a release carried the Mac app."
    info "Its tag cannot build the app, so building it again does not make it whole: the"
    info "next release is whole."
    if [ "$tap_wrong" -gt 0 ]; then
      info "For the Homebrew tap, set the secret HOMEBREW_TAP_TOKEN before that release is cut."
    fi
  else
    if [ "$tap_wrong" -gt 0 ]; then
      info "For the Homebrew tap, set the secret HOMEBREW_TAP_TOKEN first: the run pushes the"
      info "formulae of the tag it builds."
    fi
    info "To build it again, run the release workflow for the tag:"
    info ""
    info "  gh workflow run release.yml -f tag=$tag"
  fi
  info ""
  info "docs/release.md, \"Checking a release\", says more."
  exit 1
}

# ---- the checksums file -------------------------------------------------------

if [ -n "$tag" ]; then
  sums_at=$(address "$CHECKSUMS")
  shown=$tag
else
  sums_at="$base/latest/download/$CHECKSUMS"
  shown="latest"
fi
info "Release $shown at $base"
info ""
if ! fetch "$sums_at" "$tmp/sums.raw"; then
  if [ "$why_not" = absent ]; then
    bad MISSING "$CHECKSUMS" "there is no $sums_at. Is $shown a published release?"
  else
    unsure "$CHECKSUMS" "could not download $sums_at: $why_not. Is this machine online?"
  fi
  verdict
fi
read_checksums "$tmp/sums.raw" > "$tmp/sums"
if [ ! -s "$tmp/sums" ]; then
  bad WRONG "$CHECKSUMS" "$sums_at lists no checksum, so no file of the release can be checked"
  verdict
fi

# The latest release names itself in the archives it lists.
if [ -z "$tag" ]; then
  tags=$(
    for target in $TARGETS; do
      awk -v target="$target" '
        {
          tail = "-" target ".tar.gz"
          if (substr($2, 1, 5) != "hive-" && substr($2, 1, 5) != "hand-") next
          if (length($2) <= length(tail) + 5) next
          if (substr($2, length($2) - length(tail) + 1) != tail) next
          print substr($2, 6, length($2) - length(tail) - 5)
        }' "$tmp/sums"
    done | sort -u
  )
  case "$tags" in
    "")
      bad WRONG "$CHECKSUMS" "the latest release lists no archive of hive or hive-hand, so it does not say which release it is"
      verdict
      ;;
    *"$NEWLINE"*)
      bad WRONG "$CHECKSUMS" "the latest release lists archives of more than one release: $(info "$tags" | tr '\n' ' ')"
      verdict
      ;;
  esac
  tag=$tags
  check_tag "$tag"
  shown="$tag (the latest)"
fi
said ok "$CHECKSUMS"

# ---- the files it must list ---------------------------------------------------

wanted=""
for target in $TARGETS; do
  wanted="$wanted hive-$tag-$target.tar.gz hand-$tag-$target.tar.gz"
done
wanted="$wanted $APP"

app_file=""
for name in $wanted; do
  listed=$(times_listed "$name")
  if [ "$listed" -eq 0 ]; then
    if there "$(address "$name")"; then
      bad MISSING "$name" "$CHECKSUMS does not list it. The release holds a file of that name, and nothing says what it must be."
    elif [ "$why_not" = absent ]; then
      bad MISSING "$name" "$CHECKSUMS does not list it, and the release does not hold it"
      if [ "$name" = "$APP" ]; then
        before_app=1
      fi
    else
      bad MISSING "$name" "$CHECKSUMS does not list it. Whether the release holds a file of that name could not be told: $why_not."
    fi
    continue
  fi
  if [ "$listed" -gt 1 ]; then
    bad TWICE "$name" "$CHECKSUMS lists it $listed times. One line a file: a second line is a second answer to what the file must be."
    continue
  fi
  if [ "$quick" -eq 1 ]; then
    if there "$(address "$name")"; then
      said ok "$name" "listed and there (not downloaded, so not compared with its checksum)"
    elif [ "$why_not" = absent ]; then
      bad MISSING "$name" "$CHECKSUMS lists it and the release does not hold it: there is no $(address "$name")"
    else
      unsure "$name" "could not reach $(address "$name"): $why_not"
    fi
    continue
  fi
  if ! fetch "$(address "$name")" "$tmp/file"; then
    rm -f "$tmp/file"
    if [ "$why_not" = absent ]; then
      bad MISSING "$name" "$CHECKSUMS lists it and the release does not hold it: there is no $(address "$name")"
    else
      unsure "$name" "could not download $(address "$name"): $why_not"
    fi
    continue
  fi
  want=$(awk -v name="$name" '$2 == name { print $1 }' "$tmp/sums")
  got=$(sha256_of "$tmp/file") || stop "could not work out the SHA-256 of $name with $hasher"
  if [ "$got" != "$want" ]; then
    rm -f "$tmp/file"
    bad WRONG "$name" "it does not match its SHA-256 in $CHECKSUMS (expected $want, got $got)"
    continue
  fi
  said ok "$name"
  if [ "$name" = "$APP" ]; then
    app_file="$tmp/$APP"
    mv "$tmp/file" "$app_file"
  else
    rm -f "$tmp/file"
  fi
done

# Anything else the checksums name. `hive update` takes a lone asset that
# starts with `hive` for the archive when the exact name is not there, so a
# release carries nothing but what is listed above.
awk '{ print $2 }' "$tmp/sums" | sort -u > "$tmp/names"
while read -r name; do
  case " $wanted " in
    *" $name "*) ;;
    *) bad EXTRA "$name" "$CHECKSUMS lists it, and it is no file of a release" ;;
  esac
done < "$tmp/names"

# ---- the Homebrew tap ---------------------------------------------------------

# later A B: succeeds when release A is a later one than release B. Both
# are vX.Y.Z; a tag of another shape is never later.
later() {
  awk -v a="${1#v}" -v b="${2#v}" 'BEGIN {
    if (a !~ /^[0-9]+\.[0-9]+\.[0-9]+$/ || b !~ /^[0-9]+\.[0-9]+\.[0-9]+$/) exit 1
    split(a, x, ".")
    split(b, y, ".")
    for (i = 1; i <= 3; i++) {
      if (x[i] + 0 > y[i] + 0) exit 0
      if (x[i] + 0 < y[i] + 0) exit 1
    }
    exit 1
  }'
}

# formula_pairs FILE: "ARCHIVE DIGEST" for every url of a formula that has
# a sha256 after it, as scripts/brew-formula.sh writes them.
formula_pairs() {
  awk '
    /^ *url "/ { url = $2; gsub(/"/, "", url); n = split(url, part, "/"); name = part[n]; next }
    /^ *sha256 "/ { sum = $2; gsub(/"/, "", sum); if (name != "") print name, sum; name = "" }
  ' "$1"
}

tap_fix="The release workflow pushes the formulae when the secret HOMEBREW_TAP_TOKEN is set and still good: docs/release.md, \"The Homebrew tap\"."
tap_later=0

# check_formula FILE KIND PROGRAM: the formula FILE of the tap must name the
# four KIND archives of this release, with the checksums the release lists.
check_formula() {
  shown_as="Formula/$1"
  at="$tap/Formula/$1"
  if ! fetch "$at" "$tmp/formula"; then
    rm -f "$tmp/formula"
    if [ "$why_not" = absent ]; then
      bad MISSING "$shown_as" "the Homebrew tap does not hold it (there is no $at), so brew cannot install $3. $tap_fix"
    else
      unsure "$shown_as" "could not download $at: $why_not"
    fi
    return
  fi
  formula_pairs "$tmp/formula" > "$tmp/pairs"
  rm -f "$tmp/formula"
  # The releases whose archives it names: what stands between KIND- and
  # -TARGET.tar.gz in each name.
  named=$(
    awk -v kind="$2" -v targets="$TARGETS" '
      {
        n = split(targets, target, " ")
        head = kind "-"
        for (i = 1; i <= n; i++) {
          tail = "-" target[i] ".tar.gz"
          if (substr($1, 1, length(head)) != head) continue
          if (length($1) <= length(head) + length(tail)) continue
          if (substr($1, length($1) - length(tail) + 1) != tail) continue
          print substr($1, length(head) + 1, length($1) - length(head) - length(tail))
        }
      }' "$tmp/pairs" | sort -u
  )
  case "$named" in
    "")
      bad WRONG "$shown_as" "$at names no archive of $3 with its SHA-256, so it is not a formula the release wrote. $tap_fix"
      return
      ;;
    *"$NEWLINE"*)
      bad WRONG "$shown_as" "the Homebrew tap names archives of more than one release: $(info "$named" | tr '\n' ' '). $tap_fix"
      return
      ;;
  esac
  if [ "$named" != "$tag" ]; then
    if later "$named" "$tag"; then
      tap_later=1
      said note "$shown_as" "the Homebrew tap holds a later release, $named. It holds the newest release only, so brew installs $named."
    else
      bad WRONG "$shown_as" "the Homebrew tap names $named, not $tag, so brew installs $3 $named. $tap_fix"
    fi
    return
  fi
  # The same release: every archive, and the digest the release lists now.
  # A tag built again has new archives, and a tap left as it was would have
  # Homebrew refuse the download.
  for target in $TARGETS; do
    name="$2-$tag-$target.tar.gz"
    theirs=$(awk -v name="$name" '$1 == name { print $2 }' "$tmp/pairs" | tr 'ABCDEF' 'abcdef')
    ours=$(awk -v name="$name" '$2 == name { print $1 }' "$tmp/sums")
    case "$theirs" in
      "")
        bad WRONG "$shown_as" "the Homebrew tap names $tag and no $name, so brew cannot install $3 on that machine. $tap_fix"
        return
        ;;
      *"$NEWLINE"*)
        bad WRONG "$shown_as" "the Homebrew tap names $name more than once. $tap_fix"
        return
        ;;
    esac
    # An archive the release does not list once is named above already.
    case "$ours" in
      "" | *"$NEWLINE"*) continue ;;
    esac
    if [ "$theirs" != "$ours" ]; then
      bad WRONG "$shown_as" "the Homebrew tap gives $name the SHA-256 $theirs and $CHECKSUMS lists $ours, so brew refuses the download. The tag was built again and the tap was not. $tap_fix"
      return
    fi
  done
  said ok "$shown_as" "the Homebrew tap names $tag, with the checksums $CHECKSUMS lists"
}

if [ "$read_tap" -eq 1 ]; then
  before=$wrong
  check_formula hivefleet.rb hive hive
  check_formula hivefleet-hand.rb hand hive-hand
  tap_wrong=$((wrong - before))
  if [ "$tap_wrong" -eq 0 ] && [ "$unknown" -eq 0 ]; then
    if [ "$tap_later" -eq 1 ]; then
      tap_says=" The Homebrew tap holds a later release."
    else
      tap_says=" The Homebrew tap installs it."
    fi
  fi
else
  tap_says=" The Homebrew tap was not read (--no-tap)."
fi

# ---- whether Apple has checked the Mac app ------------------------------------

# A notarized disk image carries Apple's ticket (stapler), or Gatekeeper
# knows of one (spctl). Both tools are a Mac's.
if [ -n "$app_file" ]; then
  if has xcrun || has spctl; then
    notarized=0
    if has xcrun && xcrun stapler validate "$app_file" > /dev/null 2>&1; then
      notarized=1
    elif has spctl; then
      case "$(spctl -a -t open --context context:primary-signature -v "$app_file" 2>&1 || true)" in
        *"source=Notarized Developer ID"*) notarized=1 ;;
      esac
    fi
    if [ "$notarized" -eq 1 ]; then
      said note "$APP" "Apple has checked it (notarized), so macOS opens the app as it does any app from the internet"
    elif [ "$want_notarized" -eq 1 ]; then
      bad WRONG "$APP" "Apple has not checked it (not notarized), and --notarized asks for that. docs/release.md, \"The Mac app\", says what the release needs."
    else
      said note "$APP" "Apple has not checked it (not notarized). macOS will not open the app at first: System Settings > Privacy & Security > Open Anyway."
    fi
  elif [ "$want_notarized" -eq 1 ]; then
    stop "whether Apple has checked $APP can be told on a Mac only (xcrun stapler, spctl), and this machine has neither"
  else
    said note "$APP" "whether Apple has checked it (notarized) can be told on a Mac only, and was not"
  fi
elif [ "$want_notarized" -eq 1 ]; then
  bad WRONG "$APP" "there is no $APP to ask Apple's ticket of, and --notarized asks for one"
fi

verdict
