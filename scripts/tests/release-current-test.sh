#!/bin/sh
# Tests .hive/automations/release-current.sh in a scratch repository, with
# made-up releases and taps in folders and a stand-in for curl first on
# PATH that serves them: what the check calls whole and current, red and
# "cannot tell", the one question it ends a red run with, and that it hands
# the release and the tap to scripts/release-check.sh when the tree has
# one. Nothing leaves the machine; it needs git and jq and takes some seconds.
#
#   sh scripts/tests/release-current-test.sh
#   HIVE_TEST_SHELL=/bin/dash sh scripts/tests/release-current-test.sh    the shell the script runs under (default: sh)
#
# It prints one line a case and a count, and exits 1 when a case failed.
set -u

here=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd) || exit 2
script="$here/../../.hive/automations/release-current.sh"
formula_script="$here/../brew-formula.sh"
for f in "$script" "$formula_script"; do
  if [ ! -f "$f" ]; then
    echo "release-current-test: no file at $f" >&2
    exit 2
  fi
done
test_shell=${HIVE_TEST_SHELL:-sh}

# Git must see the scratch repository alone: not the repository this test
# runs in (a commit hook exports GIT_DIR and GIT_INDEX_FILE), and not this
# machine's own git settings.
unset GIT_DIR GIT_WORK_TREE GIT_INDEX_FILE GIT_OBJECT_DIRECTORY GIT_ALTERNATE_OBJECT_DIRECTORIES \
  GIT_COMMON_DIR GIT_PREFIX GIT_NAMESPACE
GIT_CONFIG_GLOBAL=/dev/null
GIT_CONFIG_SYSTEM=/dev/null
GIT_CONFIG_NOSYSTEM=1
export GIT_CONFIG_GLOBAL GIT_CONFIG_SYSTEM GIT_CONFIG_NOSYSTEM

work=$(mktemp -d "${TMPDIR:-/tmp}/release-current-test.XXXXXX") || exit 2
work=$(CDPATH='' cd -- "$work" && pwd -P) || exit 2
trap 'rm -rf "$work"' EXIT
trap 'exit 130' INT TERM HUP

stub=$work/stub
bin=$work/bin
repo=$work/repo
web=$work/web
mkdir -p "$stub" "$bin"

# curl: https://releases.test/ serves $web/releases, https://tap.test/
# serves $web/tap. $stub/status, when it is there, is what every address
# answers instead (000: no answer). Each call is written to $stub/calls.
cat > "$bin/curl" << 'EOF'
#!/bin/sh
out= ; url=
while [ $# -gt 0 ]; do
  case "$1" in
    --output) out=$2; shift ;;
    --write-out | --max-time | --range) shift ;;
    -*) ;;
    *) url=$1 ;;
  esac
  shift
done
echo "curl $url" >> "$STUB/calls"
if [ -f "$STUB/status" ]; then
  printf '%s' "$(cat "$STUB/status")"
  exit 0
fi
case "$url" in
  https://releases.test/*) file="$WEB/releases/${url#https://releases.test/}" ;;
  https://tap.test/*) file="$WEB/tap/${url#https://tap.test/}" ;;
  https://api.github.com/repos/lamplitlabs/hive/*)
    file="$WEB/api/${url#https://api.github.com/repos/lamplitlabs/hive/}"
    file=${file%%\?*}
    if [ -f "$STUB/api-status" ]; then cat "$STUB/api-status"; exit 0; fi
    ;;
  *) printf 000; exit 0 ;;
esac
if [ -f "$file" ]; then
  cat "$file" > "${out:-/dev/stdout}"
  printf 200
else
  printf 404
fi
EOF
chmod +x "$bin/curl"

g() { git -C "$repo" -c user.name=test -c user.email=test@localhost -c commit.gpgsign=false "$@"; }

# Times: the release is cut at $t0; main's next commit is $1 hours later.
t0=1764590400
# commit HOURS MESSAGE: a commit on main HOURS after the release.
commit() {
  when=$((t0 + $1 * 3600))
  echo "$2" >> "$repo/log.txt"
  g add -A > /dev/null &&
    GIT_AUTHOR_DATE="@$when +0000" GIT_COMMITTER_DATE="@$when +0000" g commit --quiet -m "$2"
}

# release TAG [names...]: a published release TAG in $web/releases with
# the four hive and four hand archives (or the names given) and their
# SHA256SUMS; it is the latest.
release() {
  tag=$1
  shift
  dir="$web/releases/download/$tag"
  mkdir -p "$dir" "$web/releases/latest/download"
  if [ $# -eq 0 ]; then
    for kind in hive hand; do
      for target in aarch64-apple-darwin x86_64-apple-darwin x86_64-unknown-linux-gnu aarch64-unknown-linux-gnu; do
        set -- "$@" "$kind-$tag-$target.tar.gz"
      done
    done
  fi
  : > "$dir/SHA256SUMS"
  for name in "$@"; do
    echo "$name of $tag" > "$dir/$name"
    sum=$(printf '%s' "$name" | cksum | awk '{ print $1 }')
    printf '%064d  %s\n' "$sum" "$name" >> "$dir/SHA256SUMS"
  done
  cp "$dir/SHA256SUMS" "$web/releases/latest/download/SHA256SUMS"
}

# tap TAG: the tap's two formulae, as release.yml writes them for TAG.
tap() {
  mkdir -p "$web/tap/Formula"
  sh "$formula_script" --tag "$1" --sums "$web/releases/download/$1/SHA256SUMS" \
    --out "$web/tap/Formula" > /dev/null || exit 2
}

# fresh: main at release v0.1.14 and a commit 2 hours later; the release
# and the tap whole and current, the curl stand-in answering.
fresh() {
  rm -rf "$repo" "$web" "$stub"
  mkdir -p "$stub" "$web"
  git init --quiet "$repo" || exit 2
  g checkout --quiet -b main || exit 2
  g remote add origin https://github.com/lamplitlabs/hive.git
  commit 0 "release: v0.1.14" || exit 2
  g tag v0.1.14
  commit 2 "a fix" || exit 2
  release v0.1.13
  release v0.1.14
  tap v0.1.14
}

out=
code=
# clock: what the check reads as now (RELEASE_NOW), in seconds since 1970;
# default to four days past the first release, independent of the real clock.
clock=
local_only=1
# run [ARGS]: runs the check in the scratch repository.
run() {
  out=$(cd "$repo" && unset RELEASE_REPOSITORY RELEASE_REMOTE RELEASE_ANY_REMOTE &&
    env PATH="$bin:$PATH" STUB="$stub" WEB="$web" \
      HIVE_RELEASE_BASE=https://releases.test HIVE_TAP_BASE=https://tap.test \
      RELEASE_RETRY_SECONDS=0 RELEASE_STALE_HOURS=36 RELEASE_GRACE_HOURS=3 \
      RELEASE_LOCAL_ONLY="$local_only" RELEASE_NOW="${clock:-$((t0 + 96 * 3600))}" \
      "$test_shell" "$script" "$@" 2>&1)
  code=$?
}

# question: the owner-question line of the last run, without its label.
question() { printf '%s\n' "$out" | sed -n 's/^owner-question: //p'; }
# summary: what the board shows of it, the words before the first " | ".
summary() { question | sed 's/ | .*//'; }

passed=0
failed=0
# check NAME WANT_CODE WANT_TEXT [CONDITION...]: the last run ended with
# WANT_CODE, said WANT_TEXT, and every CONDITION (a shell test) holds.
check() {
  name=$1
  want_code=$2
  want_text=$3
  shift 3
  ok=1
  [ "$code" = "$want_code" ] || ok=
  case "$out" in
    *"$want_text"*) ;;
    *) ok= ;;
  esac
  for cond in "$@"; do
    eval "$cond" || ok=
  done
  if [ -n "$ok" ]; then
    passed=$((passed + 1))
    echo "ok    $name"
  else
    failed=$((failed + 1))
    echo "FAIL  $name (exit $code, want $want_code and \"$want_text\")"
    printf '%s\n' "$out" | sed 's/^/      /'
  fi
}
no_question='[ -z "$(question)" ]'
asks_once='[ "$(printf "%s\n" "$out" | grep -c "^owner-question: ")" = 1 ]'
short_summary='[ "$(summary | wc -c)" -le 240 ]'
answers='question | grep -q " | Run them - .* | Not now - "'

fresh
run
check "whole and current: green" 0 "v0.1.14 is whole, the Homebrew tap installs it" "$no_question" \
  'printf "%s\n" "$out" | grep -q "^ok .*Formula/hivefleet-hand.rb"' \
  '! printf "%s\n" "$out" | grep -q "^WRONG"'

fresh
rm -rf "$web/tap"
release v0.1.8
tap v0.1.8
release v0.1.14
run
check "a stale tap is red and names the formula and both tags" 1 \
  "Formula/hivefleet.rb: the Homebrew tap names v0.1.8, not v0.1.14" \
  'printf "%s\n" "$out" | grep -q "Formula/hivefleet-hand.rb: the Homebrew tap names v0.1.8, not v0.1.14"' \
  "$asks_once" "$short_summary" "$answers" \
  'summary | grep -q "^Hard stop: credentials - .*brew installs v0.1.8, not v0.1.14"' \
  'question | grep -q "HOMEBREW_TAP_TOKEN.*gh workflow run release.yml -f tag=v0.1.14"'

fresh
rm -rf "$web/tap/Formula/hivefleet-hand.rb"
run
check "a tap without a formula is red" 1 "Formula/hivefleet-hand.rb: the Homebrew tap does not hold it" \
  "$asks_once" 'summary | grep -q "brew does not install v0.1.14"'

fresh
sed 's/sha256 "0/sha256 "f/' "$web/tap/Formula/hivefleet.rb" > "$work/f" && mv "$work/f" "$web/tap/Formula/hivefleet.rb"
run
check "a formula with another checksum is red" 1 "so brew refuses the download" "$asks_once"

fresh
rm -rf "$web/tap"
release v0.1.15
tap v0.1.15
release v0.1.14
run
check "a tap a release ahead is a note" 0 "names v0.1.15, a later release than v0.1.14" "$no_question"

fresh
commit 40 "forty hours on"
run
check "a release 40 hours older than main is red and names the command that cuts one" 1 \
  "main: 2 commits since v0.1.14, the newest 40 hours after it, and no release was cut" \
  'printf "%s\n" "$out" | grep -q "^WRONG .*Cut one: gh workflow run cut-release.yml -f bump=patch"' \
  "$asks_once" "$short_summary" "$answers" \
  'summary | grep -q "^Hard stop: publication - .*no release cut though main moved 40 hours after v0.1.14"' \
  'question | grep -q "Run them - \`gh workflow run cut-release.yml -f bump=patch\`"'

fresh
commit 30 "thirty hours on"
run
check "30 hours is not yet late" 0 "the newest 30 hours after it; a release is due after 36 hours" "$no_question"

fresh
g tag -d v0.1.14 > /dev/null
commit 39 "release: v0.1.1"
commit 40 "forty hours on"
run
check "without the tag, the commit cut-release writes tells where the release is" 1 \
  "the newest 40 hours after it" "$asks_once"

fresh
commit 30 "release: v0.1.15" && g tag v0.1.15
commit 40 "ten hours after v0.1.15"
run
check "a tag on main that was not published is red and names the build" 1 \
  "tag v0.1.15: main holds it, but the latest release is v0.1.14" \
  'question | grep -q "Run them - \`gh workflow run release.yml -f tag=v0.1.15\`"' \
  'printf "%s\n" "$out" | grep -q "^ok .*main: 1 commits since v0.1.15, the newest 10 hours after it"'

# release.yml builds a tag for up to about 2.5 hours: inside the grace
# period (RELEASE_GRACE_HOURS, 3) a tag with no release is a note.
fresh
commit 30 "release: v0.1.15" && g tag v0.1.15
clock=$((t0 + 31 * 3600))
run
check "a tag on main 1 hour old with no release may still be building: not red" 0 \
  "tag v0.1.15: main holds it and the latest release is v0.1.14; its commit is 60 minutes old, so release.yml may still be building it" \
  "$no_question" \
  'printf "%s\n" "$out" | grep -q "^ok .*It counts as not published 3 hours after its commit, in 120 minutes"' \
  'printf "%s\n" "$out" | grep -q "the release of v0.1.15 may still be building"' \
  '! printf "%s\n" "$out" | grep -q "^WRONG"'
clock=$((t0 + 33 * 3600 + 60))
run
check "the same tag past the grace period is red and names the build" 1 \
  "tag v0.1.15: main holds it, but the latest release is v0.1.14, so release.yml did not publish it" \
  "$asks_once" "$answers" \
  'question | grep -q "Run them - \`gh workflow run release.yml -f tag=v0.1.15\`"'
clock=

# A checkout need not have fetched the tags cut-release.yml pushes: then
# the commit `release: vX.Y.Z` it writes on main says a release was cut.
# On 15 December main held "release: v0.1.27" and "release: v0.1.28"
# without their tags, and the check called it "no release was cut".
fresh
commit 30 "release: v0.1.15"
clock=$((t0 + 31 * 3600))
run
check "a cut without its tag in the checkout, 1 hour old: may still be building, not red" 0 \
  "tag v0.1.15: main holds it and the latest release is v0.1.14; its commit is 60 minutes old" \
  "$no_question" \
  '! printf "%s\n" "$out" | grep -q "no release was cut"' \
  'printf "%s\n" "$out" | grep -q "^ok .*main: nothing after v0.1.15"'
commit 31 "a fix after the cut"
clock=$((t0 + 40 * 3600))
run
check "the same cut past the grace period is red and names the build, not a cut" 1 \
  "tag v0.1.15: main holds it, but the latest release is v0.1.14, so release.yml did not publish it" \
  "$asks_once" \
  '! printf "%s\n" "$out" | grep -q "no release was cut"' \
  'question | grep -q "Run them - \`gh workflow run release.yml -f tag=v0.1.15\`"'
clock=

# A runner can see a cut commit but no local tag. Simulate SCHED-027:
# v0.1.27 failed, although main moved far enough to suggest another cut.
fresh
g tag -d v0.1.14 > /dev/null
commit 40 'release: v0.1.27'
commit 80 'another change'
release v0.1.26
tap v0.1.26
published=3f04081a00000000000000000000000000000000
cut=1787cb9d00000000000000000000000000000000
other=aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa
api=$web/api
runs=$api/actions/workflows/release.yml/runs
mkdir -p "$api/compare" "$(dirname "$runs")"
cat > "$api/tags" <<EOF
[{"name":"v0.1.26","commit":{"sha":"$published"}},
 {"name":"v0.1.27","commit":{"sha":"$cut"}},
 {"name":"v0.1.99","commit":{"sha":"$other"}}]
EOF
echo "{\"base_commit\":{\"sha\":\"$other\"},\"status\":\"diverged\"}" > "$api/compare/$other...main"
comparison() {
  cat > "$api/compare/$1...main" <<EOF
{"base_commit":{"sha":"$1","commit":{"committer":{"date":"$2"}}},
 "status":"ahead","ahead_by":1,
 "commits":[{"commit":{"committer":{"date":"2025-12-04T20:00:00Z"}}}]}
EOF
}
comparison "$cut" 2025-12-03T04:00:00Z
comparison "$published" 2025-12-01T12:00:00Z
local_only=0
clock=$((t0 + 41 * 3600))
run
check 'a fresh remote cut has grace with no local tags' 0 'release.yml may still be building' \
  "$no_question" '! grep -q /runs "$stub/calls"'
clock=
echo "{\"workflow_runs\":[{\"head_sha\":\"$cut\",\"status\":\"queued\"}]}" > "$runs"
run
check 'release.yml still waiting past grace is not a missing cut' 0 'queued or in progress' "$no_question"
cat > "$runs" <<EOF
{"workflow_runs":[{"head_sha":"$other","status":"completed","conclusion":"success"},
                  {"head_sha":"$cut","status":"completed","conclusion":"failure"}]}
EOF
run
check 'a remote cut failed past grace: ask only for the existing tag, even after 40 more hours' 1 \
  'release.yml: failure' "$asks_once" "$answers" \
  'question | grep -q "gh workflow run release.yml -f tag=v0.1.27"' \
  '! printf "%s\n" "$out" | grep -q cut-release.yml' '[ -z "$(g tag)" ]'
echo "{\"workflow_runs\":[{\"head_sha\":\"$other\",\"event\":\"workflow_dispatch\",\"status\":\"in_progress\"}]}" > "$runs"
run
check 'an active manual rebuild cannot be attributed by HEAD alone' 0 'cannot tell' "$no_question"
echo "{\"workflow_runs\":[{\"head_sha\":\"$cut\",\"status\":\"completed\",\"conclusion\":\"success\"}]}" > "$runs"
run
check 'a successful run and stale latest download do not trigger another build' 0 'reports success' "$no_question"
rm "$runs"
run
check 'unavailable workflow status is not a failed run' 0 'cannot tell' "$no_question"
rm "$api/compare/$cut...main"
run
check 'unreadable remote ancestry is not a missing cut' 0 'cannot tell' "$no_question"
echo "[{\"name\":\"v0.1.26\",\"commit\":{\"sha\":\"$published\"}}]" > "$api/tags"
run
check 'remote main advanced without a newer tag: only now request a cut' 1 'no release was cut' \
  "$asks_once" 'question | grep -q "gh workflow run cut-release.yml"'

cat > "$api/compare/$published...main" <<EOF
{"base_commit":{"sha":"$published","commit":{"committer":{"date":"2025-12-01T12:00:00Z"}}},
 "status":"identical","ahead_by":0,"commits":[]}
EOF
run
check 'published tag at remote main is current despite a different checkout' 0 'main: nothing after v0.1.26' "$no_question"
echo '[]' > "$api/tags"
run
check 'absence of even the published tag is not evidence that no newer tag exists' 0 'cannot tell' "$no_question"

fresh
commit 48 'old enough to cut locally'
echo 429 > "$stub/api-status"
run
check 'rate-limited tag lookup does not fall back to stale local history' 0 'a refusal or a rate limit' "$no_question"
rm "$stub/api-status" "$stub/calls"
local_only=1
run
check 'local-only explicitly uses checkout tags and never asks GitHub' 1 'no release was cut' \
  '! grep -q api.github.com "$stub/calls"'

fresh
rm "$web/releases/download/v0.1.14/hand-v0.1.14-x86_64-apple-darwin.tar.gz"
run
check "an archive the release lists and does not hold is red" 1 \
  "hand-v0.1.14-x86_64-apple-darwin.tar.gz: release v0.1.14 lists it and does not hold it" \
  'summary | grep -q "^Hard stop: publication - .*release v0.1.14 is not whole"' \
  'question | grep -q "gh workflow run release.yml -f tag=v0.1.14"'

fresh
release v0.1.14 hive-v0.1.14-aarch64-apple-darwin.tar.gz
tap v0.1.13
release v0.1.14 hive-v0.1.14-aarch64-apple-darwin.tar.gz
run
check "an archive SHA256SUMS does not list is red" 1 \
  "hive-v0.1.14-x86_64-apple-darwin.tar.gz: SHA256SUMS of v0.1.14 does not list it"

fresh
mkdir -p "$repo/.github/workflows"
echo "# publishes Hive.dmg" > "$repo/.github/workflows/release.yml"
commit 3 "release.yml publishes the Mac app"
run
check "a release cut before release.yml published the Mac app is red; the next release mends it" 1 \
  "Hive.dmg: release v0.1.14 has none" \
  'question | grep -q "gh workflow run cut-release.yml -f bump=patch"'

fresh
names=
for kind in hive hand; do
  for target in aarch64-apple-darwin x86_64-apple-darwin x86_64-unknown-linux-gnu aarch64-unknown-linux-gnu; do
    names="$names $kind-v0.1.14-$target.tar.gz"
  done
done
# shellcheck disable=SC2086
release v0.1.14 $names Hive.dmg
tap v0.1.14
run
check "a release with its Mac app is green" 0 "lists and holds its 9 files" "$no_question"
rm "$web/releases/download/v0.1.14/Hive.dmg"
run
check "and red when it lists the app and does not hold it" 1 "Hive.dmg: release v0.1.14 lists it and does not hold it"

fresh
echo 000 > "$stub/status"
run
check "a server that does not answer: cannot tell, not red" 0 "cannot tell" "$no_question" \
  'printf "%s\n" "$out" | grep -q "^UNKNOWN .*did not answer"' \
  '[ "$(grep -c "latest/download/SHA256SUMS" "$stub/calls" 2> /dev/null)" = 2 ]'

fresh
echo 429 > "$stub/status"
run
check "a rate limit: cannot tell, not red" 0 "cannot tell" "$no_question" \
  'printf "%s\n" "$out" | grep -q "a refusal or a rate limit"'

fresh
rm -rf "$web/tap"
run
check "a tap that is gone is red, not cannot tell" 1 "Formula/hivefleet.rb: the Homebrew tap does not hold it"

fresh
rm -rf "$web/releases/latest"
run
check "no latest release at all is red" 1 "SHA256SUMS: the latest release has none"

fresh
g remote set-url origin https://github.com/someone/fork.git
run
check "another repository's checkout: nothing to do" 0 "is not github.com/lamplitlabs/hive" \
  '[ ! -f "$stub/calls" ]'
g remote set-url origin git@github.com:LamplitLabs/hive.git
run
check "the same repository written as host:path: read" 0 "is whole"

fresh
rm -rf "$web/releases" "$web/tap"
mkdir -p "$work/folder"
release v0.1.14
tap v0.1.14
out=$(cd "$repo" && unset RELEASE_REPOSITORY RELEASE_REMOTE RELEASE_ANY_REMOTE &&
  env PATH="$bin:$PATH" STUB="$stub" WEB="$web" \
    HIVE_RELEASE_BASE="file://$web/releases" HIVE_TAP_BASE="$web/tap" RELEASE_RETRY_SECONDS=0 \
    "$test_shell" "$script" 2>&1)
code=$?
check "folders are read without the network" 0 "is whole" '[ ! -f "$stub/calls" ]'

# With scripts/release-check.sh in the tree, the release and the tap are
# its to read: a stand-in says what $stub/rc-out holds and exits with
# $stub/rc.
with_release_check() {
  mkdir -p "$repo/scripts"
  cat > "$repo/scripts/release-check.sh" << 'EOF'
#!/bin/sh
echo "release-check $* base=$HIVE_RELEASE_BASE tap=$HIVE_TAP_BASE" >> "$STUB/calls"
cat "$STUB/rc-out"
exit "$(cat "$STUB/rc")"
EOF
  commit 3 "scripts/release-check.sh"
}
fresh
with_release_check
printf 'ok       hive-v0.1.14-aarch64-apple-darwin.tar.gz\n\nRelease v0.1.14 (the latest) is whole.\n' > "$stub/rc-out"
echo 0 > "$stub/rc"
run
check "scripts/release-check.sh, when the tree has it, reads the release and the tap" 0 "is whole" \
  'grep -q "^release-check --quick latest base=https://releases.test tap=https://tap.test$" "$stub/calls"' \
  '! grep -q "Formula/" "$stub/calls"'

fresh
with_release_check
printf 'WRONG    Formula/hivefleet.rb: the Homebrew tap names v0.1.8, not v0.1.14, so brew installs hive v0.1.8.\n' > "$stub/rc-out"
echo 1 > "$stub/rc"
run
check "its stale tap is red, with the same question" 1 "the Homebrew tap: scripts/release-check.sh --quick latest says" \
  "$asks_once" 'summary | grep -q "brew installs v0.1.8, not v0.1.14"' \
  '! summary | grep -q "is not whole"'

fresh
with_release_check
printf 'UNKNOWN  Hive.dmg: could not download it\n' > "$stub/rc-out"
echo 2 > "$stub/rc"
run
check "its cannot tell is a note" 0 "cannot tell" "$no_question"

fresh
run --nope
check "an unknown option is refused" 2 "unknown option" "$no_question"

echo "release-current-test: $passed passed, $failed failed"
[ "$failed" -eq 0 ]
