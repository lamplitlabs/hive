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
# script. Main and its tags come from the public GitHub API (jq): runner
# worktrees can have the cut commit but no local tag. No refs are fetched
# into the checkout. With a release folder or RELEASE_LOCAL_ONLY=1, read
# tags and history here instead (the latter still checks the configured
# release and tap addresses): the tag, or the commit `release: vX.Y.Z`
# that cut-release.yml writes (a checkout that has not fetched a tag still
# holds that commit, so a cut is never taken for none).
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
        bad "Hive.dmg: release $tag has none: it was cut before release.yml published the Mac app, so the next release brings it"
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

# Both readers return the newest cut on main and the commits since it.
# The local reader reads the newest cut from this checkout's tags and from
# the commits `release: vX.Y.Z` cut-release.yml writes, so a checkout
# without the tag does not take a cut that was not published for one that
# was never cut. The remote reader asks GitHub for the pushed tags instead.
local_main() {
  since=$tag
  since_commit=$tag_commit
  latest_local=$({
    git tag --merged HEAD --list 'v[0-9]*' 2> /dev/null
    git log --format=%s --extended-regexp --grep='^release: v[0-9]+\.[0-9]+\.[0-9]+$' HEAD 2> /dev/null |
      sed -n 's/^release: //p'
  } |
    grep -E '^v[0-9]+\.[0-9]+\.[0-9]+$' | sed 's/^v//' |
    sort -t . -k 1,1n -k 2,2n -k 3,3n | tail -n 1)
  if [ -n "$latest_local" ] && later "v$latest_local" "$tag"; then
    since=v$latest_local
    since_commit=$(cut_commit "$since")
  fi
  why_not="this checkout knows no tag $since and no commit \"release: $since\""
  [ -n "$since_commit" ] || return 1
  why_not="this checkout's HEAD does not hold $since"
  git merge-base --is-ancestor "$since_commit" HEAD 2> /dev/null || return 1
  since_time=$(git log -1 --format=%ct "$since_commit") || return 1
  count=$(git rev-list --count "$since_commit..HEAD") || return 1
  newest=$(git log --format=%ct "$since_commit..HEAD" | sort -n | tail -n 1)
}

api="https://api.github.com/repos/${repository#github.com/}"
remote_main() {
  why_not="jq is needed to read GitHub's main and release tags"
  command -v jq > /dev/null || return 1
  # The tags endpoint returns commit SHAs even for annotated tags. Require
  # the published tag as a marker: a partial/stale list is not 'no cut'.
  fetch "$api/tags?per_page=100" "$tmp/tags" || return 1
  why_not="GitHub's recent tags are unreadable or do not include $tag"
  jq -er --arg tag "$tag" '
    if type != "array" or any(.[]; (.name | type) != "string") then error("tags") else . end |
    map(select(.name | test("^v[0-9]+\\.[0-9]+\\.[0-9]+$"))) |
    sort_by(.name[1:] | split(".") | map(tonumber)) | reverse |
    if any(.[]; .name == $tag) then .[] else error("no marker") end |
    if .commit.sha | test("^[0-9a-f]{40}$") then [.name, .commit.sha] | @tsv else error("sha") end
  ' "$tmp/tags" > "$tmp/candidates" 2>/dev/null || return 1
  while read -r since since_commit; do
    # A higher version on another branch is not a cut on main. Compare
    # with the remote, not HEAD: a runner worktree can itself be behind.
    fetch "$api/compare/$since_commit...main" "$tmp/compare" || return 1
    why_not="could not compare GitHub's tag $since with main"
    comparison=$(jq -er --arg sha "$since_commit" '
      if .base_commit.sha != $sha then error("wrong base")
      elif .status == "diverged" or .status == "behind" then "off-main"
      elif .status == "ahead" or .status == "identical" then
        (.base_commit.commit.committer.date | fromdateiso8601) as $time |
        if .ahead_by == 0 and .status == "identical" then [0, $time, $time]
        elif (.ahead_by | type) == "number" and .ahead_by > 0 and .status == "ahead" then
          [.ahead_by, $time, (.commits[-1].commit.committer.date | fromdateiso8601)]
        else error("count") end | @tsv
      else error("status") end
    ' "$tmp/compare" 2>/dev/null) || return 1
    if [ "$comparison" = off-main ]; then
      [ "$since" != "$tag" ] || return 1
      continue
    fi
    read -r count since_time newest <<EOF
$comparison
EOF
    return 0
  done < "$tmp/candidates"
  return 1
}

# cut-release.yml dispatches release.yml on main immediately after pushing
# the cut. Match the SHA, not just the latest workflow run. A manual rebuild
# can have a later HEAD; GitHub does not expose its tag input here, so do
# not recommend a competing dispatch while one could be in flight.
release_run() {
  fetch "$api/actions/workflows/release.yml/runs?per_page=100" "$tmp/runs" || return 1
  why_not="could not read release.yml runs for $since"
  run_state=$(jq -er --arg sha "$since_commit" '
    .workflow_runs |
    if type != "array" or any(.[]; (.head_sha | type) != "string" or (.status | type) != "string") then error("runs")
    elif any(.[]; .head_sha == $sha and .status != "completed") then "building"
    elif any(.[]; .event == "workflow_dispatch" and .status != "completed") then "ambiguous"
    else map(select(.head_sha == $sha)) | first |
      if . == null then "no matching run"
      elif .conclusion | test("^[a-z_]+$") then .conclusion else error("conclusion") end
    end
  ' "$tmp/runs" 2>/dev/null) || return 1
  case "$run_state" in
    ambiguous) why_not="another release.yml dispatch is active; cannot tell whether it is for $since" ;;
    success) why_not="release.yml reports success for the cut commit; check whether the latest download has caught up" ;;
    *) return 0 ;;
  esac
  return 1
}

main_reader=remote_main
if [ -n "$(local_path "$base")" ] || [ "${RELEASE_LOCAL_ONLY:-}" = 1 ]; then
  main_reader=local_main
fi
building=
main_unknown=
if [ -z "$tag" ]; then
  :
elif ! "$main_reader"; then
  unsure "main: $why_not; whether a release is due cannot be told"
  main_unknown=1
else
  if [ "$since" != "$tag" ]; then
    age=$((now - since_time))
    [ "$age" -lt 0 ] && age=0
    run_state=
    if [ "$age" -lt $((grace_hours * 3600)) ]; then
      left=$(((grace_hours * 3600 - age + 59) / 60))
      line ok "tag $since: main holds it and the latest release is $tag; its commit is $((age / 60)) minutes old, so release.yml may still be building it. It counts as not published $grace_hours hours after its commit, in $left minutes"
      building=$since
    elif [ "$main_reader" = remote_main ] && ! release_run; then
      unsure "tag $since: main holds it but the latest release is $tag; $why_not"
      main_unknown=1
    elif [ "$run_state" = building ]; then
      line ok "tag $since: release.yml is still queued or in progress past the $grace_hours hour grace period; the latest release is $tag"
      building=$since
    else
      bad "tag $since: main holds it, but the latest release is $tag, so release.yml did not publish it${run_state:+ as latest (release.yml: $run_state)}. Build it: gh workflow run release.yml -f tag=$since (docs/release.md, \"How a release is cut\")"
      publish_bad=$since
    fi
  fi
  if [ "$count" -eq 0 ]; then
    line ok "main: nothing after $since"
  else
    gap=$((newest - since_time))
    hours=$((gap / 3600))
    # Resolve an outstanding build first, even if main moved again.
    if [ "$since" != "$tag" ]; then
      line ok "main: $count commits since $since, the newest $hours hours after it; check publication of $since before another cut"
    elif [ "$gap" -gt $((stale_hours * 3600)) ]; then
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
if [ -n "$publish_bad" ]; then
  add_step "\`gh workflow run release.yml -f tag=$publish_bad\`"
elif [ -n "$building" ]; then
  add_step "wait for release.yml for $building and check again"
elif [ -n "$main_unknown" ]; then
  add_step "check GitHub's main and release.yml again before starting a workflow"
elif [ -n "$cut_bad$app_later" ]; then
  add_step "\`$CUT\`"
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
