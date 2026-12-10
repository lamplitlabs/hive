#!/bin/sh
# Tests scripts/mcp-index.sh with a `gh` and a `hive` of its own in place of
# the real ones. It needs no network, no GitHub and no registry.
#
#   sh scripts/tests/mcp-index-test.sh
#   HIVE_TEST_SHELL=/bin/dash sh scripts/tests/mcp-index-test.sh    the shell the script runs under (default: sh)
#
# The stand-ins are shell scripts written into the temporary directory and
# put first on PATH. The `gh` knows one release, kept as files; the `hive`
# writes an index as `hive mcp registry build` does, or fails the way the
# case asks. Both note what they were asked, and the cases read those notes:
# what was uploaded and in which order, what was deleted, and that a run
# that fails, or a dry run, leaves the release as it was.
#
# It also checks the script against what must agree with it elsewhere: the
# workflow that runs it, the address Hive reads by default
# (crates/hive-store/src/settings.rs), and the two reasons a release tagged
# `mcp-index` is never taken for a version of Hive (release.yml builds on
# vX.Y.Z tags only, and the installer reads releases/latest).
#
# Everything the test writes is under one temporary directory, removed at
# the end. It prints one line a case and a count, and stops at the first
# case that fails, with what was expected and what was seen.
set -u

here=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd) || exit 2
script="$here/../mcp-index.sh"
workflow="$here/../../.github/workflows/mcp-index.yml"
release_workflow="$here/../../.github/workflows/release.yml"
installer="$here/../install.sh"
settings="$here/../../crates/hive-store/src/settings.rs"
for file in "$script" "$workflow" "$release_workflow" "$installer" "$settings"; do
  if [ ! -f "$file" ]; then
    echo "mcp-index-test: no file at $file" >&2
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
      echo "mcp-index-test: no shell named $test_shell" >&2
      exit 2
    fi
    test_shell=$(command -v "$test_shell")
    ;;
esac

work=$(mktemp -d "${TMPDIR:-/tmp}/hive-mcp-index-test.XXXXXX") || exit 2
trap 'rm -rf "$work"' EXIT
trap 'exit 1' HUP INT TERM
work=$(CDPATH='' cd -- "$work" && pwd -P) || exit 2

# What the stand-ins keep: the release, and what they were asked.
fake="$work/state"
tools="$work/tools"
mkdir -p "$tools" "$work/gh" "$work/new" "$work/old" "$work/home" "$work/tmp"

# make-index OUT DATA STAMP MODE [COUNT]: writes into OUT what `hive mcp
# registry build` writes: the data file, named after the first 12 digits of
# its SHA-256, and the manifest, one line of JSON. The script never opens
# the data, so any bytes do. MODE ok writes a whole index; the others each
# get one thing wrong. COUNT is how many servers the manifest says.
cat > "$tools/make-index" << 'EOF'
#!/bin/sh
set -eu
out=$1
data=$2
stamp=$3
mode=$4
count=${5:-66412}
if command -v sha256sum > /dev/null 2>&1; then
  sum=$(sha256sum < "$data")
else
  sum=$(shasum -a 256 < "$data")
fi
sum=${sum%% *}
bytes=$(wc -c < "$data" | tr -d ' ')
hex=$(printf '%s\n' "$sum" | cut -c1-12)
name=mcp-index-$hex.jsonl.gz
named=$name
format=1
mkdir -p "$out"
case $mode in
  no-data) ;;
  wrong-name)
    name=mcp-index-0123456789ab.jsonl.gz
    named=$name
    cp "$data" "$out/$name"
    ;;
  *) cp "$data" "$out/$name" ;;
esac
case $mode in
  wrong-sha) sum=$hex$(printf '%052d' 0) ;;
  wrong-bytes) bytes=$((bytes + 1)) ;;
  path-name) named=../$name ;;
  format-2) format=2 ;;
esac
case $mode in
  no-manifest) ;;
  garbage) echo '<html><body>503 Service Unavailable</body></html>' > "$out/mcp-index.json" ;;
  pretty)
    cat > "$out/mcp-index.json" << MANIFEST
{
  "format": $format,
  "built_at": "$stamp",
  "source": "https://registry.modelcontextprotocol.io",
  "synced_through": "$stamp",
  "full_at": "2026-12-01T05:17:00Z",
  "count": $count,
  "file": "$named",
  "bytes": $bytes,
  "sha256": "$sum"
}
MANIFEST
    ;;
  *)
    printf '{"format":%s,"built_at":"%s","source":"https://registry.modelcontextprotocol.io","synced_through":"%s","full_at":"2026-12-01T05:17:00Z","count":%s,"file":"%s","bytes":%s,"sha256":"%s"}\n' \
      "$format" "$stamp" "$stamp" "$count" "$named" "$bytes" "$sum" > "$out/mcp-index.json"
    ;;
esac
EOF

# The stand-in for gh. It answers as gh does where the script reads the
# answer ("release not found", a failed download), and anything the script
# is not meant to ask is noted in $state/odd, which fails the case.
cat > "$work/gh/gh" << 'EOF'
#!/bin/sh
set -u
state=$MCP_INDEX_TEST_STATE
args=$*
printf '%s\n' "$args" >> "$state/gh.log"
odd() {
  printf 'gh: %s (gh %s)\n' "$1" "$args" >> "$state/odd"
  printf 'the test gh: %s\n' "$1" >&2
  exit 64
}
if [ -z "${GH_TOKEN:-}" ]; then
  odd "called without GH_TOKEN"
fi
if [ $# -lt 3 ] || [ "$1" != release ]; then
  odd "not a release command"
fi
verb=$2
tag=$3
shift 3
repo=""
pattern=""
dir=""
notes=""
title=""
json=""
jq=""
file=""
prerelease=no
latest=""
clobber=no
yes=no
while [ $# -gt 0 ]; do
  case $1 in
    --repo | --pattern | --dir | --notes-file | --title | --json | --jq)
      if [ $# -lt 2 ]; then
        odd "$1 without a value"
      fi
      case $1 in
        --repo) repo=$2 ;;
        --pattern) pattern=$2 ;;
        --dir) dir=$2 ;;
        --notes-file) notes=$2 ;;
        --title) title=$2 ;;
        --json) json=$2 ;;
        --jq) jq=$2 ;;
      esac
      shift 2
      ;;
    --prerelease) prerelease=yes && shift ;;
    --latest=false) latest=false && shift ;;
    --clobber) clobber=yes && shift ;;
    --yes) yes=yes && shift ;;
    -*) odd "a flag the test does not know: $1" ;;
    *)
      if [ -n "$file" ]; then
        odd "two names where one is expected"
      fi
      file=$1
      shift
      ;;
  esac
done
if [ "$repo" != "$(cat "$state/repo")" ]; then
  odd "asked about the repository ${repo:-(none)}"
fi
if [ "$tag" != mcp-index ]; then
  odd "asked about the tag $tag"
fi
release="$state/release"
case $verb in
  view)
    echo "gh view" >> "$state/calls"
    if [ -f "$state/view-fails" ]; then
      echo "HTTP 502: Bad Gateway (https://api.github.com/repos/$repo/releases/tags/$tag)" >&2
      exit 1
    fi
    if [ ! -d "$release" ]; then
      echo "release not found" >&2
      exit 1
    fi
    if [ "$json" != isPrerelease,assets ] || [ "$jq" != '.isPrerelease, .assets[].name' ]; then
      odd "a view the test does not know"
    fi
    cat "$release/prerelease"
    ls "$release/assets"
    ;;
  download)
    echo "gh download $pattern" >> "$state/calls"
    if [ ! -d "$release" ]; then
      echo "release not found" >&2
      exit 1
    fi
    if [ -z "$pattern" ] || [ -z "$dir" ]; then
      odd "a download without --pattern or --dir"
    fi
    if [ ! -f "$release/assets/$pattern" ]; then
      echo "no assets match the file pattern" >&2
      exit 1
    fi
    mkdir -p "$dir"
    cp "$release/assets/$pattern" "$dir/"
    ;;
  create)
    if [ -d "$release" ]; then
      echo "a release with the same tag name already exists: $tag" >&2
      exit 1
    fi
    if [ ! -f "$notes" ]; then
      odd "a release created without notes"
    fi
    mkdir -p "$release/assets"
    if [ "$prerelease" = yes ]; then
      echo true > "$release/prerelease"
    else
      echo false > "$release/prerelease"
    fi
    printf '%s\n' "$latest" > "$release/latest"
    printf '%s\n' "$title" > "$release/title"
    cp "$notes" "$release/notes"
    echo "gh create" >> "$state/calls"
    ;;
  edit)
    if [ ! -d "$release" ]; then
      echo "release not found" >&2
      exit 1
    fi
    if [ "$prerelease" != yes ] || [ "$latest" != false ]; then
      odd "an edit that is not --prerelease --latest=false"
    fi
    echo true > "$release/prerelease"
    echo "gh edit" >> "$state/calls"
    ;;
  upload)
    if [ ! -d "$release" ]; then
      echo "release not found" >&2
      exit 1
    fi
    if [ ! -f "$file" ]; then
      odd "an upload of a file that is not there"
    fi
    name=${file##*/}
    if [ -f "$state/upload-fails" ] && [ "$(cat "$state/upload-fails")" = "$name" ]; then
      echo "HTTP 500: Internal Server Error (https://uploads.github.com/)" >&2
      exit 1
    fi
    if [ -f "$release/assets/$name" ] && [ "$clobber" != yes ]; then
      echo "asset under the same name already exists: [$name]" >&2
      exit 1
    fi
    cp "$file" "$release/assets/$name"
    echo "gh upload $name" >> "$state/calls"
    ;;
  delete-asset)
    if [ "$yes" != yes ]; then
      odd "delete-asset without --yes, which would wait for an answer"
    fi
    if [ ! -f "$release/assets/$file" ]; then
      echo "asset $file not found in release $tag" >&2
      exit 1
    fi
    rm "$release/assets/$file"
    echo "gh delete $file" >> "$state/calls"
    ;;
  *) odd "a release command the test does not know: $verb" ;;
esac
EOF

# The stand-in for a hive that has `hive mcp registry build`. What the build
# does is in $state/mode: ok and the modes of make-index write files; down
# and shrank refuse as hive does (shrank writes after all with --force);
# exit-3 and exit-7 end with that status.
cat > "$work/new/hive" << 'EOF'
#!/bin/sh
set -u
state=$MCP_INDEX_TEST_STATE
tools=$MCP_INDEX_TEST_TOOLS
args=$*
odd() {
  printf 'hive: %s (hive %s)\n' "$1" "$args" >> "$state/odd"
  printf 'the test hive: %s\n' "$1" >&2
  exit 64
}
if [ -n "${GH_TOKEN+set}" ] || [ -n "${GITHUB_TOKEN+set}" ]; then
  printf 'hive %s\n' "$args" >> "$state/token-seen-by-hive"
fi
if [ "$args" = "help mcp" ]; then
  echo "hive help" >> "$state/calls"
  cat << 'HELP'
hive mcp  MCP servers agents can call: add, list, show, update, enable, disable, login, logout, connect, tools, call, resources, read, search, registry

Usage: hive mcp add --name N --transport stdio|http|sse (--command CMD [--arg A]... | --url U)
hive mcp list [--project P] [--json]
hive mcp search WORDS... [--limit N] [--json]
hive mcp registry build --out DIR [--previous DIR] [--source URL] [--full] [--force] [--json]
HELP
  exit 0
fi
if [ $# -lt 3 ] || [ "$1" != --home ]; then
  odd "called without --home"
fi
home=$2
shift 2
if [ "$*" = "init --store-only" ]; then
  mkdir -p "$home"
  : > "$home/store"
  echo "hive init" >> "$state/calls"
  echo "store ready at $home"
  exit 0
fi
if [ $# -lt 3 ] || [ "$1 $2 $3" != "mcp registry build" ]; then
  odd "a command the test does not know"
fi
shift 3
if [ ! -f "$home/store" ]; then
  echo "hive: no store at $home" >&2
  echo "  fix: hive init --store-only" >&2
  exit 1
fi
out=""
previous=""
flags=""
while [ $# -gt 0 ]; do
  case $1 in
    --out | --previous)
      if [ $# -lt 2 ]; then
        odd "$1 without a value"
      fi
      case $1 in
        --out) out=$2 ;;
        --previous) previous=$2 ;;
      esac
      flags="$flags $1"
      shift 2
      ;;
    --full | --force)
      flags="$flags $1"
      shift
      ;;
    *) odd "an option the command does not have: $1" ;;
  esac
done
if [ -z "$out" ]; then
  odd "a build without --out"
fi
echo "hive build$flags" >> "$state/calls"
# Whether --previous held a whole earlier index: the manifest and the data
# file it names.
seen=none
if [ -n "$previous" ]; then
  seen=broken
  if [ -f "$previous/mcp-index.json" ]; then
    named=$(sed -n 's/.*"file":"\([^"]*\)".*/\1/p' "$previous/mcp-index.json")
    if [ -n "$named" ] && [ -f "$previous/$named" ]; then
      seen="whole $named"
    fi
  fi
fi
echo "$seen" > "$state/previous-seen"
mode=$(cat "$state/mode")
case $mode in
  shrank)
    case $flags in
      *--force*) mode=ok ;;
    esac
    ;;
esac
case $mode in
  down)
    echo "hive: the registry could not be read: https://registry.modelcontextprotocol.io answered 503" >&2
    echo "  why: without an answer there is nothing to build from, and the earlier index stays" >&2
    echo "  fix: run it again later" >&2
    exit 1
    ;;
  shrank)
    echo "hive: the registry answered 412 servers, under half the 66412 of the earlier index" >&2
    echo "  why: the registry is in preview and warns of data resets; a broken answer must not replace a good index" >&2
    echo "  fix: look at the registry, and pass --force when the smaller index is the right one" >&2
    exit 1
    ;;
  exit-3) exit 3 ;;
  exit-7) exit 7 ;;
esac
count=66412
if [ -f "$state/count" ]; then
  count=$(cat "$state/count")
fi
"$tools/make-index" "$out" "$state/data" "$(cat "$state/stamp")" "$mode" "$count"
echo "wrote an index of $count servers to $out"
EOF

# The stand-in for a hive released before the index: its help names no
# `registry build`, and it must be asked nothing else.
cat > "$work/old/hive" << 'EOF'
#!/bin/sh
set -u
state=$MCP_INDEX_TEST_STATE
if [ "$*" = "help mcp" ]; then
  echo "old hive help" >> "$state/calls"
  echo "hive mcp  MCP servers agents can call: add, list, show, update, enable, disable, login, logout, connect, tools, call, resources, read"
  echo
  echo "Usage: hive mcp add --name N --transport stdio|http|sse (--command CMD [--arg A]... | --url U)"
  exit 0
fi
printf 'the old hive was asked more than its help (hive %s)\n' "$*" >> "$state/odd"
echo "hive: unknown mcp command" >&2
exit 2
EOF
chmod +x "$tools/make-index" "$work/gh/gh" "$work/new/hive" "$work/old/hive"

repo=example/hive
new_path="$work/gh:$work/new:$PATH"
old_path="$work/gh:$work/old:$PATH"
t_path=$new_path
t_home="$work/home"

# The real gh must never be reached: with the test's PATH, `gh` and `hive`
# are the stand-ins.
if [ "$(PATH=$new_path command -v gh)" != "$work/gh/gh" ] || [ "$(PATH=$new_path command -v hive)" != "$work/new/hive" ]; then
  echo "mcp-index-test: the stand-ins for gh and hive are not the first on PATH" >&2
  exit 2
fi

passed=0
case_name=""
ran=no
status=0

begin() {
  case_name=$1
}

ok() {
  passed=$((passed + 1))
  printf 'ok    %s\n' "$case_name"
}

indented() {
  sed 's/^/          /'
}

# die WHAT EXPECTED SEEN: the first case that fails ends the test.
die() {
  printf 'FAIL  %s\n' "$case_name"
  printf '        %s\n' "$1"
  printf '        expected:\n'
  printf '%s\n' "$2" | indented
  printf '        seen:\n'
  printf '%s\n' "$3" | indented
  if [ "$ran" = yes ]; then
    printf '        the script said (exit %s):\n' "$status"
    indented < "$work/said"
    printf '        gh and hive were asked:\n'
    calls | indented
  fi
  printf '\n%s passed, 1 failed (the script ran under %s)\n' "$passed" "$test_shell"
  exit 1
}

same() {
  if [ "$2" != "$3" ]; then
    die "$1" "$2" "$3"
  fi
}

# Starts a case from nothing: no release, nothing asked yet.
fresh() {
  rm -rf "$fake"
  mkdir -p "$fake"
  echo "$repo" > "$fake/repo"
  echo ok > "$fake/mode"
  t_path=$new_path
  t_home="$work/home"
  ran=no
}

# Runs the script with the given options, in an emptied environment; what
# it said goes to $work/said and its exit status to $status.
run() {
  env -i PATH="$t_path" HOME="$t_home" TMPDIR="$work/tmp" GH_TOKEN=a-token GITHUB_TOKEN=a-token \
    MCP_INDEX_TEST_STATE="$fake" MCP_INDEX_TEST_TOOLS="$tools" \
    "$test_shell" "$script" "$@" > "$work/said" 2>&1
  status=$?
  ran=yes
  if [ -f "$fake/odd" ]; then
    die "gh or hive was asked something the script is not meant to ask" "nothing of the kind" "$(cat "$fake/odd")"
  fi
}

# The same against the test's repository.
publish() {
  run --repo "$repo" "$@"
}

# What gh and hive were asked, in order, one line each.
calls() {
  if [ -f "$fake/calls" ]; then
    cat "$fake/calls"
  fi
}

# What was changed in the release, in order: create, edit, upload NAME,
# delete NAME.
changes() {
  calls | grep -E '^gh (create|edit|upload|delete)' | sed 's/^gh //' || true
}

assets() {
  if [ -d "$fake/release/assets" ]; then
    ls "$fake/release/assets"
  fi
}

# Every file of the release with a checksum: equal before and after means
# the release was not touched.
snapshot() {
  if [ ! -d "$fake/release" ]; then
    echo "no release"
    return 0
  fi
  (
    cd "$fake/release" || exit 1
    find . -type f | sort | while IFS= read -r each; do
      printf '%s %s\n' "$each" "$(cksum < "$each")"
    done
  )
}

want_status() {
  same "the exit status" "$1" "$status"
}

want_said() {
  if ! grep -qF -- "$1" "$work/said"; then
    die "what the script said" "a line with: $1" "none"
  fi
}

want_not_said() {
  if grep -qF -- "$1" "$work/said"; then
    die "what the script said" "no line with: $1" "$(grep -F -- "$1" "$work/said")"
  fi
}

# Each of the given words is said, and in this order.
want_said_in_order() {
  last=0
  for words in "$@"; do
    line=$(grep -nF -- "$words" "$work/said" | sed -n '1s/:.*//p')
    if [ -z "$line" ]; then
      die "what the script said" "a line with: $words" "none"
    fi
    if [ "$line" -le "$last" ]; then
      die "the order of what the script said" "after the line before it: $words" "line $line, not after line $last"
    fi
    last=$line
  done
}

want_called() {
  if ! calls | grep -qFx -- "$1"; then
    die "what gh and hive were asked" "$1" "$(calls)"
  fi
}

want_not_called() {
  if calls | grep -qF -- "$1"; then
    die "what gh and hive were asked" "nothing with: $1" "$(calls)"
  fi
}

day_data() {
  printf 'the servers of day %s\n' "$1"
}

stamp_of() {
  printf '2026-12-%02dT05:17:00Z\n' "$1"
}

# index_of DAY [STAMP]: writes into $work/index what hive builds for DAY.
index_of() {
  rm -rf "$work/index"
  day_data "$1" > "$work/index-data"
  "$tools/make-index" "$work/index" "$work/index-data" "${2:-$(stamp_of "$1")}" ok
}

# The name of the data file of DAY.
name_of() {
  index_of "$1"
  (cd "$work/index" && ls mcp-index-*.jsonl.gz)
}

# seed MANIFEST DAY...: the release is there, a prerelease, and holds the
# data of each DAY and the manifest of the day MANIFEST.
seed() {
  manifest_day=$1
  shift
  mkdir -p "$fake/release/assets"
  echo true > "$fake/release/prerelease"
  for day in "$@"; do
    index_of "$day"
    cp "$work/index"/mcp-index-*.jsonl.gz "$fake/release/assets/"
  done
  index_of "$manifest_day"
  cp "$work/index/mcp-index.json" "$fake/release/assets/"
}

# next DAY [MODE [STAMP]]: what the next `hive mcp registry build` writes.
next() {
  day_data "$1" > "$fake/data"
  echo "${2:-ok}" > "$fake/mode"
  echo "${3:-$(stamp_of "$1")}" > "$fake/stamp"
}

d1=$(name_of 1)
d2=$(name_of 2)
d3=$(name_of 3)
if ! printf '%s\n' "$d1" | grep -Eqx 'mcp-index-[0-9a-f]{12}\.jsonl\.gz' || [ "$d1" = "$d2" ] || [ "$d2" = "$d3" ]; then
  echo "mcp-index-test: could not make three different indexes ($d1, $d2, $d3)" >&2
  exit 2
fi

# --- how it is called ---

begin "--help prints the options and asks nobody anything"
fresh
run --help
want_status 0
want_said "--dry-run"
want_said "--hive PATH"
same "what gh and hive were asked" "" "$(calls)"
ok

begin "an unknown option is refused (exit 2)"
fresh
run --publish
want_status 2
want_said "unknown option --publish"
same "what gh and hive were asked" "" "$(calls)"
ok

begin "a tag that names a version of Hive is refused (exit 2)"
fresh
publish --tag v0.2.0
want_status 2
want_said "the index needs a tag of its own"
same "what gh and hive were asked" "" "$(calls)"
ok

# --- which hive ---

begin "a hive without \`registry build\` ends with exit 3, before gh is asked anything"
fresh
publish --hive "$work/old/hive"
want_status 3
want_said "does not know \`hive mcp registry build\`"
want_said "--hive target/release/hive"
same "what gh and hive were asked" "old hive help" "$(calls)"
ok

begin "the hive on PATH is used when \$HOME/.hive/bin has none, and an old one there ends with exit 3"
fresh
t_path=$old_path
publish
want_status 3
same "what gh and hive were asked" "old hive help" "$(calls)"
ok

begin "\$HOME/.hive/bin/hive is used before the hive on PATH"
fresh
mkdir -p "$work/home-hive/.hive/bin"
cp "$work/new/hive" "$work/home-hive/.hive/bin/hive"
t_path=$old_path
t_home="$work/home-hive"
next 1
publish --dry-run
want_status 0
want_called "hive build --out"
want_not_called "old hive"
ok

# --- no release yet ---

begin "with no release yet the whole registry is read: the build gets no --previous"
fresh
next 1
publish
want_status 0
want_said "has no release mcp-index yet"
same "what gh and hive were asked" "hive help
gh view
hive init
hive build --out
gh create
gh upload $d1
gh upload mcp-index.json" "$(calls)"
same "the earlier index the build was handed" "none" "$(cat "$fake/previous-seen")"
ok

begin "the release is created as a prerelease, never the latest, with notes that say what it is"
same "prerelease" "true" "$(cat "$fake/release/prerelease")"
same "--latest" "false" "$(cat "$fake/release/latest")"
same "the title" "MCP registry index" "$(cat "$fake/release/title")"
for words in "official MCP Registry" "https://registry.modelcontextprotocol.io" "CC0 1.0" "every night" "mcp-index.json" "not a version of Hive" "mcp.registry"; do
  if ! grep -qF -- "$words" "$fake/release/notes"; then
    die "the notes of the release" "a line with: $words" "$(cat "$fake/release/notes")"
  fi
done
ok

begin "the data file is uploaded before the manifest, and both are what hive wrote"
same "what was changed in the release" "create
upload $d1
upload mcp-index.json" "$(changes)"
same "the files of the release" "$d1
mcp-index.json" "$(assets)"
index_of 1
if ! cmp -s "$work/index/mcp-index.json" "$fake/release/assets/mcp-index.json" || ! cmp -s "$work/index/$d1" "$fake/release/assets/$d1"; then
  die "the files of the release" "the manifest and the data hive wrote" "$(cat "$fake/release/assets/mcp-index.json")"
fi
want_said "published: 66412 servers at https://github.com/$repo/releases/download/mcp-index/mcp-index.json"
ok

begin "hive is started without the token gh publishes with, every time"
if [ -f "$fake/token-seen-by-hive" ]; then
  die "the environment hive is started in" "no GH_TOKEN and no GITHUB_TOKEN" "one of them was set for: $(cat "$fake/token-seen-by-hive")"
fi
same "how often hive was started" "3" "$(calls | grep -c '^hive ')"
ok

# --- a release with an earlier index ---

begin "with an earlier index the build gets --previous, a folder with the manifest and its data"
fresh
seed 1 1
next 2
publish
want_status 0
want_said "only what changed since is read"
want_called "hive build --out --previous"
same "the earlier index the build was handed" "whole $d1" "$(cat "$fake/previous-seen")"
ok

begin "the new data goes up before the new manifest, and yesterday's data stays"
same "what was changed in the release" "upload $d2
upload mcp-index.json" "$(changes)"
same "the files of the release" "$(printf '%s\n' "$d1" "$d2" mcp-index.json | sort)" "$(assets | sort)"
if ! grep -qF "\"file\":\"$d2\"" "$fake/release/assets/mcp-index.json"; then
  die "the manifest of the release" "one that names $d2" "$(cat "$fake/release/assets/mcp-index.json")"
fi
ok

begin "data older than yesterday's is deleted, after the uploads; nothing else is"
fresh
seed 2 1 2
echo "kept by hand" > "$fake/release/assets/README.txt"
next 3
publish
want_status 0
same "what was changed in the release" "upload $d3
upload mcp-index.json
delete $d1" "$(changes)"
same "the files of the release" "$(printf '%s\n' README.txt "$d2" "$d3" mcp-index.json | sort)" "$(assets | sort)"
ok

begin "data that did not change is not uploaded again, and its manifest is"
fresh
seed 3 2 3
next 3 ok "$(stamp_of 4)"
publish
want_status 0
want_said "data unchanged, manifest refreshed"
same "what was changed in the release" "upload mcp-index.json
delete $d2" "$(changes)"
if ! grep -qF "\"synced_through\":\"$(stamp_of 4)\"" "$fake/release/assets/mcp-index.json"; then
  die "the manifest of the release" "tonight's, synced through $(stamp_of 4)" "$(cat "$fake/release/assets/mcp-index.json")"
fi
ok

begin "--full and --force are handed on to hive"
fresh
seed 1 1
next 2
publish --full --force
want_status 0
want_called "hive build --out --previous --full --force"
ok

begin "a manifest written on several lines is read like one on one line"
fresh
seed 1 1
next 2 pretty
publish
want_status 0
same "what was changed in the release" "upload $d2
upload mcp-index.json" "$(changes)"
ok

# --- an earlier index that cannot be used ---

begin "an earlier manifest whose data is gone means a whole read, and older data is still tidied"
fresh
seed 2 1
next 3
publish
want_status 0
want_said "gave no $d2"
want_called "hive build --out"
same "what was changed in the release" "upload $d3
upload mcp-index.json
delete $d1" "$(changes)"
ok

begin "an earlier index that does not match its manifest means a whole read, and its data stays"
fresh
seed 2 1 2
echo "cut off" > "$fake/release/assets/$d2"
next 3
publish
want_status 0
want_said "does not agree with itself"
want_called "hive build --out"
same "what was changed in the release" "upload $d3
upload mcp-index.json
delete $d1" "$(changes)"
ok

begin "an earlier manifest that cannot be read means a whole read, and nothing is deleted that night"
fresh
seed 2 1 2
echo "<html>not a manifest</html>" > "$fake/release/assets/mcp-index.json"
next 3
publish
want_status 0
want_said "no older data file is deleted this time"
want_called "hive build --out"
same "what was changed in the release" "upload $d3
upload mcp-index.json" "$(changes)"
ok

begin "a release that lost its prerelease mark gets it back before anything is built"
fresh
seed 1 1
echo false > "$fake/release/prerelease"
next 2
publish
want_status 0
same "prerelease" "true" "$(cat "$fake/release/prerelease")"
same "what gh and hive were asked" "hive help
gh view
gh edit
gh download mcp-index.json
gh download $d1
hive init
hive build --out --previous
gh upload $d2
gh upload mcp-index.json" "$(calls)"
ok

# --- failures: nothing is published ---

# After a run that failed: the exit status, and the release as it was.
want_untouched() {
  want_status "$1"
  same "what was changed in the release" "" "$(changes)"
  same "the release" "$before" "$(snapshot)"
}

begin "a build that fails (exit 1) publishes nothing and ends with exit 1"
fresh
seed 2 1 2
next 3 down
before=$(snapshot)
publish
want_untouched 1
want_said "the registry could not be read"
want_said "Nothing was published"
ok

begin "a build that ends with another status ends the script with it"
fresh
seed 2 1 2
next 3 exit-7
before=$(snapshot)
publish
want_untouched 7
ok

begin "a build that ends with 3 is not passed on as \"no hive\": exit 1"
fresh
seed 2 1 2
next 3 exit-3
before=$(snapshot)
publish
want_untouched 1
ok

begin "an index hive refuses because it shrank publishes nothing; --force publishes it"
fresh
seed 2 1 2
next 3 shrank
before=$(snapshot)
publish
want_untouched 1
want_said "under half"
publish --force
want_status 0
same "what was changed in the release" "upload $d3
upload mcp-index.json
delete $d1" "$(changes)"
ok

begin "with yesterday's data gone, an index under half of yesterday's count publishes nothing; --force publishes it"
fresh
seed 2 1
next 3
echo 30000 > "$fake/count"
before=$(snapshot)
publish
want_untouched 1
want_called "hive build --out"
want_said "lists 30000 servers, under half the 66412"
want_said "Nothing was published"
publish --force
want_status 0
same "what was changed in the release" "upload $d3
upload mcp-index.json
delete $d1" "$(changes)"
ok

begin "with yesterday's data gone, an index of more than half of yesterday's count is published"
fresh
seed 2 1
next 3
echo 40000 > "$fake/count"
publish
want_status 0
want_said "published: 40000 servers"
ok

# MODE WORDS: an index that does not agree with itself, and what the
# script says is wrong with it.
mismatch() {
  begin "a build with $1 publishes nothing ($2)"
  fresh
  seed 2 1 2
  next 3 "$1"
  before=$(snapshot)
  publish
  want_untouched 1
  want_said "$2"
  want_said "Nothing was published"
  ok
}

mismatch wrong-sha "has the SHA-256"
mismatch wrong-bytes "bytes and mcp-index.json says"
mismatch no-data "is not there"
mismatch wrong-name "is not named after the SHA-256"
mismatch path-name "which is not mcp-index-<12 hex digits>.jsonl.gz"
mismatch format-2 "has the format 2"
mismatch garbage "is not one JSON object"
mismatch no-manifest "there is no mcp-index.json"

begin "a release that cannot be read stops the script before anything is built"
fresh
seed 1 1
: > "$fake/view-fails"
next 2
before=$(snapshot)
publish
want_untouched 1
want_said "could not read the release"
same "what gh and hive were asked" "hive help
gh view" "$(calls)"
ok

begin "when the data cannot be uploaded the manifest is not touched"
fresh
seed 1 1
next 2
echo "$d2" > "$fake/upload-fails"
before=$(snapshot)
publish
want_untouched 1
want_said "could not upload $d2"
ok

begin "when the manifest cannot be uploaded the old one still names data that is there, and nothing is deleted"
fresh
seed 2 1 2
next 3
echo mcp-index.json > "$fake/upload-fails"
publish
want_status 1
want_said "could not upload mcp-index.json"
same "what was changed in the release" "upload $d3" "$(changes)"
same "the files of the release" "$(printf '%s\n' "$d1" "$d2" "$d3" mcp-index.json | sort)" "$(assets | sort)"
if ! grep -qF "\"file\":\"$d2\"" "$fake/release/assets/mcp-index.json"; then
  die "the manifest of the release" "yesterday's, which names $d2" "$(cat "$fake/release/assets/mcp-index.json")"
fi
ok

# --- --dry-run ---

begin "--dry-run with no release builds and checks, creates nothing, and says what it would do"
fresh
next 1
publish --dry-run
want_status 0
same "the release" "no release" "$(snapshot)"
same "what gh and hive were asked" "hive help
gh view
hive init
hive build --out" "$(calls)"
want_said_in_order "would create the prerelease mcp-index" "would upload the data file $d1" "would upload the manifest mcp-index.json" "was not touched"
ok

begin "--dry-run with a release uploads nothing and deletes nothing, and says what it would do"
fresh
seed 2 1 2
next 3
before=$(snapshot)
publish --dry-run
want_untouched 0
want_called "hive build --out --previous"
want_said_in_order "would upload the data file $d3" "would upload the manifest mcp-index.json" "would delete the older data file $d1" "was not touched"
want_not_said "delete the older data file $d2"
ok

begin "--dry-run on a release that lost its prerelease mark says so and leaves it unmarked"
fresh
seed 1 1
echo false > "$fake/release/prerelease"
next 2
before=$(snapshot)
publish --dry-run
want_untouched 0
want_said "would mark the release mcp-index a prerelease again"
ok

begin "--dry-run still stops on an index that does not agree with itself"
fresh
seed 2 1 2
next 3 wrong-sha
before=$(snapshot)
publish --dry-run
want_untouched 1
ok

# --- defaults, and what is left behind ---

begin "without --repo and --tag it is the release mcp-index of lamplitlabs/hive"
fresh
echo lamplitlabs/hive > "$fake/repo"
next 1
run --dry-run
want_status 0
same "the first thing gh was asked" "release view mcp-index --repo lamplitlabs/hive --json isPrerelease,assets --jq .isPrerelease, .assets[].name" "$(sed -n '1p' "$fake/gh.log")"
ok

begin "--work keeps what was built, and a folder that is not empty is refused"
fresh
next 1
publish --dry-run --work "$work/kept"
want_status 0
if [ ! -f "$work/kept/out/mcp-index.json" ] || [ ! -f "$work/kept/out/$d1" ]; then
  die "the folder --work names" "out/mcp-index.json and out/$d1" "$(find "$work/kept" -type f)"
fi
publish --dry-run --work "$work/kept"
want_status 2
want_said "is not empty"
ok

begin "no run left anything in the temporary folder"
ran=no
same "what is in the temporary folder" "" "$(ls -A "$work/tmp")"
ok

# --- what must agree with the script elsewhere ---

begin "the workflow runs this script, only in lamplitlabs/hive, one run at a time, and falls back to a hive built here"
ran=no
for words in "sh scripts/mcp-index.sh" "if: github.repository == 'lamplitlabs/hive'" "cancel-in-progress: false" "contents: write" "sh scripts/install.sh" "--hive target/release/hive" "workflow_dispatch:" 'GH_TOKEN: ${{ github.token }}' '--repo "$GITHUB_REPOSITORY"' '"$@" --full' '"$@" --force'; do
  if ! grep -qF -- "$words" "$workflow"; then
    die ".github/workflows/mcp-index.yml" "a line with: $words" "none"
  fi
done
cron=$(sed -n 's/^ *- cron: *"\(.*\)" *$/\1/p' "$workflow")
if [ -z "$cron" ] || [ "$cron" = "0 3 * * *" ]; then
  die "the schedule of .github/workflows/mcp-index.yml" "one nightly time that is not cut-release's 0 3 * * *" "${cron:-(none)}"
fi
ok

begin "Hive's default address is where the script publishes"
script_repo=$(sed -n 's/^REPO=//p' "$script")
script_tag=$(sed -n 's/^TAG=//p' "$script")
address="https://github.com/$script_repo/releases/download/$script_tag/mcp-index.json"
same "the address the script publishes at" "https://github.com/lamplitlabs/hive/releases/download/mcp-index/mcp-index.json" "$address"
if ! grep -qF -- "\"$address\"" "$settings"; then
  die "crates/hive-store/src/settings.rs" "the address $address as the default of mcp.registry" "none"
fi
ok

begin "a release tagged mcp-index is never taken for a version of Hive"
# release.yml builds on vX.Y.Z tags only, and the installer reads
# releases/latest, which never answers with a prerelease.
if ! grep -qF 'tags: ["v[0-9]+.[0-9]+.[0-9]+"]' "$release_workflow"; then
  die ".github/workflows/release.yml" 'tags: ["v[0-9]+.[0-9]+.[0-9]+"] and no other tag' "$(grep -n 'tags:' "$release_workflow")"
fi
if ! grep -qF '$base/latest/download/$CHECKSUMS' "$installer"; then
  die "scripts/install.sh" 'the latest release read at $base/latest/download/$CHECKSUMS' "none"
fi
ok

printf '\n%s passed, 0 failed (the script ran under %s)\n' "$passed" "$test_shell"
