#!/bin/sh
# A check: Hive's latest release is whole, Homebrew installs it, and a
# release was cut after main moved.
#
# Nothing else watches Hive's own releases. The Homebrew tap held v0.1.8
# for a week while releases went on to v0.1.14 (the secret
# HOMEBREW_TAP_TOKEN was not set), and on 1 December no nightly release
# was cut although main had moved by more than 70 commits. Every six hours
# (release-current.yaml) the runner reads, with no login:
#
#   the release   the latest one: its SHA256SUMS, the four hive and the
#                 four hand archives it must list and hold, and Hive.dmg
#                 when it lists one or when the release.yml of its tag
#                 publishes one (docs/release.md, "What a release must
#                 carry");
#   the tap       Formula/hivefleet.rb and Formula/hivefleet-hand.rb in
#                 lamplitlabs/homebrew-tap must name the latest release,
#                 with the checksums its SHA256SUMS lists;
#   main          a tag on main that no release was published for (once
#                 its commit is 3 hours old: before that release.yml may
#                 still be building it, which takes up to about 2.5 hours
#                 when Apple's notary service is slow, and the line is an
#                 ok that says so), and commits more than 36 hours newer
#                 than the latest release's tag: the nightly
#                 cut-release.yml did not cut one (docs/release.md, "How a
#                 release is cut").
#
# When the tree has scripts/release-check.sh, the release and the tap are
# read by `sh scripts/release-check.sh --quick latest`; without it, by this
# script. Main is read from this checkout's history: the tag, or the commit
# `release: vX.Y.Z` that cut-release.yml writes (a checkout that has not
# fetched a tag still holds that commit, so a cut is never taken for none).
#
#   whole and current   exit 0.
#   cannot tell         a server did not answer, answered with an error or
#                       a rate limit, or this checkout does not know the
#                       tag. A note, exit 0: no commit can fix that, and the
#                       next run reads again.
#   red                 something that was read is wrong. Exit 1, with one
#                       line a problem naming what and the step that mends
#                       it, and a last line `owner-question: ...`.
#
# The steps that mend a release are the owner's (a secret, starting a
# workflow on GitHub); no commit makes this check green. A red run queues
# one job (one open job per schedule), and the brief in release-current.yaml
# has that job change nothing and end with the owner-question line as its
# QUESTION: the runner posts it for the owner, and an open question with
# the same words is not posted twice.
#
# It is for one repository: on a checkout whose remote is not
# github.com/lamplitlabs/hive it says so and does nothing.
#
#   sh .hive/automations/release-current.sh
#
# Knobs, for the test and for a person: HIVE_RELEASE_BASE (the releases,
# https://github.com/lamplitlabs/hive/releases; a folder, or a file://
# address of one, holds <base>/latest/download/SHA256SUMS and
# <base>/download/<tag>/<file>), HIVE_TAP_BASE (the tap,
# https://raw.githubusercontent.com/lamplitlabs/homebrew-tap/HEAD; a folder
# holds Formula/), RELEASE_REPOSITORY, RELEASE_REMOTE (origin),
# RELEASE_ANY_REMOTE (set: read from a checkout of
# another remote, or of none, all the same), RELEASE_STALE_HOURS (36),
# RELEASE_GRACE_HOURS (3, how long a new tag may wait for its release
# before it counts as not published), RELEASE_NOW (the time the check
# reads as now, in seconds since 1970; the clock's by default) and
# RELEASE_RETRY_SECONDS (10, the pause before the one retry of a download
# that failed).
set -u

case "${1:-}" in
  '') ;;
  *)
    echo "release-current: unknown option $1 (it takes none)" >&2
    exit 2
    ;;
esac

say() { echo "release-current: $*"; }

repository=$(printf '%s' "${RELEASE_REPOSITORY:-github.com/lamplitlabs/hive}" | tr '[:upper:]' '[:lower:]')
remote=${RELEASE_REMOTE:-origin}
base=${HIVE_RELEASE_BASE:-https://github.com/lamplitlabs/hive/releases}
base=${base%/}
tap=${HIVE_TAP_BASE:-https://raw.githubusercontent.com/lamplitlabs/homebrew-tap/HEAD}
tap=${tap%/}
stale_hours=${RELEASE_STALE_HOURS:-36}
grace_hours=${RELEASE_GRACE_HOURS:-3}
now=${RELEASE_NOW:-$(date +%s)}
retry_seconds=${RELEASE_RETRY_SECONDS:-10}
TARGETS="aarch64-apple-darwin x86_64-apple-darwin x86_64-unknown-linux-gnu aarch64-unknown-linux-gnu"
CUT="gh workflow run cut-release.yml -f bump=patch"
TOKEN_STEP="set the secret HOMEBREW_TAP_TOKEN (docs/release.md, \"The Homebrew tap\")"
case "$stale_hours" in
  '' | *[!0-9]*)
    say "RELEASE_STALE_HOURS is not a number of hours: $stale_hours"
    exit 2
    ;;
esac
case "$grace_hours" in
  '' | *[!0-9]*)
    say "RELEASE_GRACE_HOURS is not a number of hours: $grace_hours"
    exit 2
    ;;
esac
case "$now" in
  '' | *[!0-9]*)
    say "RELEASE_NOW is not a time in seconds since 1970: $now"
    exit 2
    ;;
esac

root=$(git rev-parse --show-toplevel 2> /dev/null) || {
  say "not inside a git checkout"
  exit 2
}
cd "$root" || exit 2

# The remote's address as host/owner/name, whichever way it is written.
url=$(git remote get-url "$remote" 2> /dev/null | tr '[:upper:]' '[:lower:]')
url=${url%/}
url=${url%.git}
case "$url" in
  *://*) url=${url#*://} ;;
esac
case "$url" in
  *@*) url=${url##*@} ;;
esac
case "$url" in
  /* | */*:*) ;;
  *:*) url="${url%%:*}/${url#*:}" ;;
esac
if [ "$url" != "$repository" ] && [ -z "${RELEASE_ANY_REMOTE:-}" ]; then
  say "the remote $remote (${url:-none}) is not $repository, whose releases this check reads. Nothing to do here."
  exit 0
fi

tmp=$(mktemp -d "${TMPDIR:-/tmp}/release-current.XXXXXX") || exit 2
trap 'rm -rf "$tmp"' EXIT
trap 'exit 2' HUP INT TERM

wrong=0
unknown=0
# What was wrong, for the question at the end.
tap_bad=
tap_named=
files_bad=
publish_bad=
cut_bad=
cut_hours=
app_later=
line() { printf '%-8s %s\n' "$1" "$2"; }
bad() {
  wrong=$((wrong + 1))
  line WRONG "$1"
}
unsure() {
  unknown=$((unknown + 1))
  line UNKNOWN "$1"
}

# local_path ADDRESS: the folder or file a local address names; nothing for
# an address on the web.
local_path() {
  case "$1" in
    file://*) printf '%s' "${1#file://}" ;;
    *://*) ;;
    *) printf '%s' "$1" ;;
  esac
}

# fetch ADDRESS OUT [first-byte]: 0 when it was read, 1 when the place said
# there is no such file, 2 when it could not be told; why_not says why.
# With first-byte only the first byte of a file on the web is read.
why_not=
fetch() {
  path=$(local_path "$1")
  if [ -n "$path" ]; then
    if [ -f "$path" ]; then
      cp "$path" "$2" && return 0
      why_not="$path could not be read"
      return 2
    fi
    why_not="there is no file $path"
    return 1
  fi
  tries=0
  while :; do
    tries=$((tries + 1))
    if [ -n "${3:-}" ]; then
      code=$(curl --silent --location --max-time 30 --range 0-0 --output "$2" --write-out '%{http_code}' "$1" 2> /dev/null)
    else
      code=$(curl --silent --location --max-time 30 --output "$2" --write-out '%{http_code}' "$1" 2> /dev/null)
    fi
    case "$code" in
      200 | 206) return 0 ;;
      404 | 410)
        why_not="$1 answers $code"
        return 1
        ;;
      '' | 000) why_not="$1 did not answer" ;;
      403 | 429) why_not="$1 answers $code, a refusal or a rate limit" ;;
      *) why_not="$1 answers $code" ;;
    esac
    [ "$tries" -ge 2 ] && return 2
    sleep "$retry_seconds"
  done
}

# later A B: succeeds when release A (vX.Y.Z) is a later one than B.
later() {
  awk -v a="$1" -v b="$2" 'BEGIN {
    sub(/^v/, "", a); sub(/^v/, "", b)
    if (a !~ /^[0-9]+\.[0-9]+\.[0-9]+$/ || b !~ /^[0-9]+\.[0-9]+\.[0-9]+$/) exit 1
    split(a, x, "."); split(b, y, ".")
    for (i = 1; i <= 3; i++) {
      if (x[i] + 0 > y[i] + 0) exit 0
      if (x[i] + 0 < y[i] + 0) exit 1
    }
    exit 1
  }'
}

# ---- the latest release --------------------------------------------------------

tag=
sums_at="$base/latest/download/SHA256SUMS"
fetch "$sums_at" "$tmp/sums"
case $? in
  0)
    tag=$(awk '{ print $2 }' "$tmp/sums" | sed -n \
      -e 's/^hive-\(v[0-9][0-9]*\.[0-9][0-9]*\.[0-9][0-9]*\)-.*\.tar\.gz$/\1/p' \
      -e 's/^hand-\(v[0-9][0-9]*\.[0-9][0-9]*\.[0-9][0-9]*\)-.*\.tar\.gz$/\1/p' | sort -u)
    case "$tag" in
      '')
        bad "SHA256SUMS: the latest release lists no archive of hive or hive-hand, so it does not say which release it is ($sums_at)"
        files_bad=1
        ;;
      *"
"*)
        bad "SHA256SUMS: the latest release lists archives of more than one release: $(printf '%s' "$tag" | tr '\n' ' ')"
        files_bad=1
        tag=
        ;;
    esac
    ;;
  1)
    bad "SHA256SUMS: the latest release has none ($why_not), so neither the installer nor hive update can install it"
    files_bad=1
    ;;
  *) unsure "SHA256SUMS: the latest release could not be read: $why_not" ;;
esac

# cut_commit TAG: where main holds release TAG: the tag itself, or the
# commit `release: TAG` cut-release.yml writes for it (a checkout need not
# have fetched the tag); nothing when it holds neither.
cut_commit() {
  found=$(git rev-parse --verify --quiet "refs/tags/$1^{commit}" 2> /dev/null)
  if [ -z "$found" ]; then
    pattern=$(printf '%s' "$1" | sed 's/\./\\./g')
    found=$(git log -1 --format=%H --extended-regexp --grep="^release: $pattern\$" HEAD 2> /dev/null)
  fi
  printf '%s' "$found"
}
tag_commit=
[ -n "$tag" ] && tag_commit=$(cut_commit "$tag")

# ---- its files and the tap -----------------------------------------------------

if [ -n "$tag" ] && [ -f scripts/release-check.sh ]; then
  HIVE_RELEASE_BASE=$base
  HIVE_TAP_BASE=$tap
  export HIVE_RELEASE_BASE HIVE_TAP_BASE
  sh scripts/release-check.sh --quick latest > "$tmp/release-check" 2>&1
  rc=$?
  sed 's/^/    /' "$tmp/release-check"
  case $rc in
    0) line ok "release $tag and the Homebrew tap: scripts/release-check.sh --quick latest says whole" ;;
    1)
      if grep -Eq '^(WRONG|MISSING)[[:space:]]+Formula/' "$tmp/release-check"; then
        tap_bad=1
        tap_named=$(sed -n 's/.*the Homebrew tap names \(v[0-9][0-9.]*[0-9]\), not .*/\1/p' "$tmp/release-check" | head -n 1)
        bad "the Homebrew tap: scripts/release-check.sh --quick latest says it does not install $tag (the lines above)"
      fi
      if grep -E '^(WRONG|MISSING)[[:space:]]' "$tmp/release-check" | grep -qv '^[A-Z]*[[:space:]]*Formula/' ||
        [ -z "$tap_bad" ]; then
        files_bad=1
        bad "release $tag: scripts/release-check.sh --quick latest says it is not whole (the lines above)"
        # Cut before releases carried the Mac app: only the next release
        # is whole.
        grep -q 'cut before a release carried the Mac app' "$tmp/release-check" && app_later=1
      fi
      ;;
    *) unsure "release $tag: scripts/release-check.sh --quick latest could not tell (exit $rc, the lines above)" ;;
  esac
elif [ -n "$tag" ]; then
  # The Mac app: wanted when the release lists it, or once the release.yml
  # on main publishes one. A release whose own tag did not publish it is
  # mended by the next release, not by building its tag again.
  names=
  for kind in hive hand; do
    for target in $TARGETS; do
      names="$names $kind-$tag-$target.tar.gz"
    done
  done
  publishes_app() { git show "$1:.github/workflows/release.yml" 2> /dev/null | grep -q 'Hive\.dmg'; }
  if awk '$2 == "Hive.dmg"' "$tmp/sums" | grep -q . || publishes_app HEAD; then
    names="$names Hive.dmg"
    if ! awk '$2 == "Hive.dmg"' "$tmp/sums" | grep -q . &&
      { [ -z "$tag_commit" ] || ! publishes_app "$tag_commit"; }; then
      app_later=1
    fi
  fi
  missing=0
  for name in $names; do
    listed=$(awk -v n="$name" '$2 == n' "$tmp/sums" | wc -l | tr -d ' ')
    if [ "$listed" -eq 0 ]; then
      if [ "$name" = Hive.dmg ] && [ -n "$app_later" ]; then
        bad "Hive.dmg: release $tag has none: it was cut before release.yml published the Mac app, so the next release brings it. Cut one: $CUT"
      else
        bad "$name: SHA256SUMS of $tag does not list it"
      fi
      missing=$((missing + 1))
      continue
    fi
    fetch "$base/download/$tag/$name" "$tmp/one" first-byte
    case $? in
      0) ;;
      1)
        bad "$name: release $tag lists it and does not hold it ($why_not)"
        missing=$((missing + 1))
        ;;
      *) unsure "$name: could not be read: $why_not" ;;
    esac
  done
  rm -f "$tmp/one"
  if [ "$missing" -gt 0 ]; then
    files_bad=1
  else
    line ok "release $tag lists and holds its $(printf '%s\n' $names | wc -l | tr -d ' ') files (not compared with their checksums)"
  fi

  for pair in hivefleet.rb:hive hivefleet-hand.rb:hand; do
    formula=${pair%%:*}
    kind=${pair#*:}
    at="$tap/Formula/$formula"
    fetch "$at" "$tmp/formula"
    case $? in
      0) ;;
      1)
        bad "Formula/$formula: the Homebrew tap does not hold it ($why_not), so brew cannot install it"
        tap_bad=1
        continue
        ;;
      *)
        unsure "Formula/$formula: could not be read: $why_not"
        continue
        ;;
    esac
    # Each archive the formula names, with the sha256 that follows its url.
    awk '/url "/ { u = $0; sub(/.*url "/, "", u); sub(/".*/, "", u); n = split(u, p, "/"); name = p[n]; next }
      /sha256 "/ && name != "" { s = $0; sub(/.*sha256 "/, "", s); sub(/".*/, "", s); print name, tolower(s); name = "" }' \
      "$tmp/formula" > "$tmp/pairs"
    named=$(awk -v k="$kind-" '{ print $1 }' "$tmp/pairs" | sed -n \
      "s/^$kind-\(v[0-9][0-9]*\.[0-9][0-9]*\.[0-9][0-9]*\)-.*\.tar\.gz\$/\1/p" | sort -u)
    case "$named" in
      '')
        bad "Formula/$formula: it names no $kind archive with its sha256, so it is not a formula a release wrote"
        tap_bad=1
        continue
        ;;
      *"
"*)
        bad "Formula/$formula: it names archives of more than one release: $(printf '%s' "$named" | tr '\n' ' ')"
        tap_bad=1
        continue
        ;;
    esac
    if [ "$named" != "$tag" ]; then
      if later "$named" "$tag"; then
        line note "Formula/$formula: the Homebrew tap names $named, a later release than $tag"
      else
        bad "Formula/$formula: the Homebrew tap names $named, not $tag, the latest release, so brew installs $named"
        tap_bad=1
        tap_named=$named
      fi
      continue
    fi
    differs=
    for target in $TARGETS; do
      name="$kind-$tag-$target.tar.gz"
      theirs=$(awk -v n="$name" '$1 == n { print $2; exit }' "$tmp/pairs")
      ours=$(awk -v n="$name" '$2 == n { print tolower($1); exit }' "$tmp/sums")
      if [ -z "$theirs" ]; then
        differs="it names $tag and no $name"
        break
      fi
      if [ -n "$ours" ] && [ "$theirs" != "$ours" ]; then
        differs="it gives $name the sha256 $theirs and SHA256SUMS lists $ours, so brew refuses the download"
        break
      fi
    done
    if [ -n "$differs" ]; then
      bad "Formula/$formula: $differs"
      tap_bad=1
    else
      line ok "Formula/$formula: the Homebrew tap names $tag, with the checksums SHA256SUMS lists"
    fi
  done
  rm -f "$tmp/formula" "$tmp/pairs"
fi

# ---- main ----------------------------------------------------------------------

# A tag on main that is later than the latest release: cut, not published.
# release.yml builds a tag for up to about 2.5 hours (Apple's notary
# service is the slow part), so while the tag's commit is younger than
# the grace period the release may still be building: a note, not red.
# The newest release main holds is read from its tags and from the commits
# `release: vX.Y.Z` cut-release.yml writes, so a checkout without the tag
# does not take a cut that was not published for one that was never cut.
newest_tag=$({
  git tag --merged HEAD --list 'v[0-9]*' 2> /dev/null
  git log --format=%s --extended-regexp --grep='^release: v[0-9]+\.[0-9]+\.[0-9]+$' HEAD 2> /dev/null |
    sed -n 's/^release: //p'
} |
  grep -E '^v[0-9]+\.[0-9]+\.[0-9]+$' | sed 's/^v//' |
  sort -t . -k 1,1n -k 2,2n -k 3,3n | tail -n 1)
newest_tag=${newest_tag:+v$newest_tag}
building=
if [ -n "$tag" ] && [ -n "$newest_tag" ] && later "$newest_tag" "$tag"; then
  newest_commit=$(cut_commit "$newest_tag")
  tag_time=
  [ -n "$newest_commit" ] && tag_time=$(git log -1 --format=%ct "$newest_commit" 2> /dev/null)
  age=$((now - ${tag_time:-0}))
  [ "$age" -lt 0 ] && age=0
  if [ -n "$tag_time" ] && [ "$age" -lt $((grace_hours * 3600)) ]; then
    left=$(((grace_hours * 3600 - age + 59) / 60))
    line ok "tag $newest_tag: main holds it and the latest release is $tag; its commit is $((age / 60)) minutes old, so release.yml may still be building it. It counts as not published $grace_hours hours after its commit, in $left minutes"
    building=$newest_tag
  else
    bad "tag $newest_tag: main holds it, but the latest release is $tag, so release.yml did not publish it. Build it: gh workflow run release.yml -f tag=$newest_tag (docs/release.md, \"How a release is cut\")"
    publish_bad=$newest_tag
  fi
fi

# How long main has moved past the newest release tag it holds: the
# latest release's, or a later one that was cut and not published or is
# still building (then cut-release.yml did its part, and the build is what
# is missing or pending).
since=$tag
since_commit=$tag_commit
if [ -n "$publish_bad$building" ]; then
  since=${publish_bad:-$building}
  since_commit=$(cut_commit "$since")
fi
if [ -z "$since" ]; then
  :
elif [ -z "$since_commit" ]; then
  unsure "main: this checkout knows no tag $since and no commit \"release: $since\", so whether a release is due cannot be told"
elif ! git merge-base --is-ancestor "$since_commit" HEAD 2> /dev/null; then
  unsure "main: it does not hold $since ($(printf '%.12s' "$since_commit")), so whether a release is due cannot be told"
else
  since_time=$(git log -1 --format=%ct "$since_commit")
  count=$(git rev-list --count "$since_commit..HEAD")
  if [ "$count" -eq 0 ]; then
    line ok "main: nothing after $since"
  else
    newest=$(git log --format=%ct "$since_commit..HEAD" | sort -n | tail -n 1)
    gap=$((newest - since_time))
    hours=$((gap / 3600))
    if [ "$gap" -gt $((stale_hours * 3600)) ]; then
      bad "main: $count commits since $since, the newest $hours hours after it, and no release was cut: the nightly cut-release.yml did not cut one. Cut one: $CUT (docs/release.md, \"How a release is cut\")"
      cut_bad=1
      cut_hours=$hours
    else
      line ok "main: $count commits since $since, the newest $hours hours after it; a release is due after $stale_hours hours"
    fi
  fi
fi

# ---- the verdict ---------------------------------------------------------------

echo
if [ "$wrong" -eq 0 ] && [ "$unknown" -gt 0 ]; then
  say "cannot tell: $unknown of the lines above could not be read. Nothing that was read is wrong; the next run reads again."
  exit 0
fi
if [ "$wrong" -eq 0 ] && [ -n "$building" ]; then
  say "$tag is whole and the Homebrew tap installs it; the release of $building may still be building, and the next run reads again."
  exit 0
fi
if [ "$wrong" -eq 0 ]; then
  say "$tag is whole, the Homebrew tap installs it, and main holds nothing a release is due for."
  exit 0
fi

# One question for the owner: what is wrong in a few words, and the steps
# in the order that mends it. Cutting a release mends the files and, with
# the token set, the tap too; building a tag again mends that release. The
# words before the first " | " are the question's summary on the board (240
# characters at most), and an open question with the same summary, numbers
# aside, is not asked again.
what=
steps=
add_what() { what="${what:+$what; }$1"; }
add_step() { steps="${steps:+$steps, then }$1"; }
if [ -n "$tap_bad" ]; then
  if [ -n "$tap_named" ]; then
    add_what "brew installs $tap_named, not $tag"
  else
    add_what "brew does not install $tag"
  fi
fi
[ -n "$files_bad" ] && add_what "release ${tag:-latest} is not whole"
[ -n "$publish_bad" ] && add_what "tag $publish_bad was not published"
[ -n "$cut_bad" ] && add_what "no release cut though main moved $cut_hours hours after $since"
[ -n "$tap_bad" ] && add_step "$TOKEN_STEP"
if [ -n "$cut_bad" ] || [ -n "$app_later" ]; then
  add_step "\`$CUT\`"
elif [ -n "$publish_bad" ]; then
  add_step "\`gh workflow run release.yml -f tag=$publish_bad\`"
elif [ -n "$tag" ]; then
  add_step "\`gh workflow run release.yml -f tag=$tag\`"
fi
if [ -n "$files_bad$publish_bad$cut_bad" ]; then
  stop=publication
else
  stop=credentials
fi
say "red: $wrong of the lines above $([ "$wrong" -eq 1 ] && echo says || echo say) what is wrong. The steps are the owner's; the job this queues asks once:"
question=$(printf 'Hard stop: %s - release check red: %s. Run the steps docs/release.md names?' "$stop" "$what" | cut -c 1-230)
echo "owner-question: $question | Run them - ${steps:-the steps docs/release.md names}; the next run of the check is green | Not now - nothing changes; brew and hive update keep what they install today"
exit 1
