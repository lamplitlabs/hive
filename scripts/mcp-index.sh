#!/bin/sh
# Builds Hive's index of the official MCP Registry and publishes it.
#
#   sh scripts/mcp-index.sh              build the index and publish it
#   sh scripts/mcp-index.sh --dry-run    build and check it, publish nothing
#
# The index is what the console's "Add a tool" search and `hive mcp search`
# read. Hive does not ask the registry itself, because the registry asks
# apps not to: "The MCP Registry is not intended to be directly consumed by
# host applications."
# (https://github.com/modelcontextprotocol/registry/blob/main/docs/modelcontextprotocol-io/about.mdx)
# So this script reads it once a night, in one place, and every Hive
# downloads the result at most once a day and searches it on its own
# machine (docs/release.md, "The MCP registry index").
#
# The index is two files on one GitHub prerelease with the fixed tag
# `mcp-index`:
#
#   mcp-index.json                       the manifest: when it was built, how
#                                        many servers, and the name, size and
#                                        SHA-256 of the data file
#   mcp-index-<12 hex digits>.jsonl.gz   the data, named after the start of
#                                        its own SHA-256
#
# What the script does, in order:
#
#   1. finds a hive that knows `hive mcp registry build`; without one it
#      stops with exit status 3, before it has asked GitHub or the registry
#      anything
#   2. downloads the index the release holds now, if it holds one
#   3. has hive build the new index: with an earlier one at hand hive reads
#      only what changed since, without one it reads the whole registry
#   4. checks the data file against the manifest: name, size, SHA-256
#   5. creates the prerelease when it is missing, then uploads the data
#      file first and the manifest second, so a manifest always names a file
#      that is there. Data that did not change is not uploaded again; its
#      manifest is, because the dates in it move every night
#   6. deletes older data files, and keeps the one the earlier manifest
#      named for a Hive that still holds that manifest
#
# hive refuses to write an index when the registry cannot be read, or
# answers far fewer servers than before; the script then stops with hive's
# exit status and the index that is published stays as it is. Nothing is
# uploaded either when step 4 finds a mismatch, or when the new index lists
# under half the servers of a published one whose data could not be
# downloaded for hive to compare with (--force publishes it all the same).
#
# hive reads what anybody may publish to the registry, so it is started
# without the token gh publishes with (GH_TOKEN, GITHUB_TOKEN).
#
# .github/workflows/mcp-index.yml runs this every night.
# scripts/tests/mcp-index-test.sh is its test, with a `gh` and a `hive` of
# its own in place of the real ones, so it needs no network.
#
# Needs sh, gh, sed, grep, tr, wc, mktemp, and sha256sum or shasum.
set -eu

REPO=lamplitlabs/hive
TAG=mcp-index
TITLE="MCP registry index"
MANIFEST=mcp-index.json
# A data file's name, as an extended regular expression for a whole line.
DATA_NAME='mcp-index-[0-9a-f]{12}\.jsonl\.gz'

usage() {
  cat << 'EOF'
Build Hive's index of the official MCP Registry and publish it.

  sh scripts/mcp-index.sh [--hive PATH] [--repo OWNER/REPO] [--tag TAG]
                          [--work DIR] [--full] [--force] [--dry-run]

Options:
  --hive PATH        the hive to build with; without it $HOME/.hive/bin/hive,
                     and failing that the hive on PATH
  --repo OWNER/REPO  the repository whose release holds the index (default:
                     lamplitlabs/hive)
  --tag TAG          the tag of that release (default: mcp-index)
  --work DIR         a new or empty folder to work in, kept afterwards;
                     without it a temporary one, removed at the end
  --full             read the whole registry, not only what changed
  --force            write the index although it shrank
  --dry-run          build and check the index, publish nothing, and say
                     what a run without this would do
  --help             print this

Exit status: 0 published; 1 failed, and the release is as it was unless the
last lines say otherwise; 2 called wrongly; 3 no hive here knows
`hive mcp registry build`, and nobody was asked anything. Another status is
the one hive's build ended with (a 3 of its own is passed on as 1).
EOF
}

say() {
  printf 'mcp-index: %s\n' "$*"
}

fail() {
  printf 'mcp-index.sh: %s\n' "$*" >&2
  exit 1
}

bad_usage() {
  printf 'mcp-index.sh: %s\n' "$*" >&2
  printf 'Try: sh scripts/mcp-index.sh --help\n' >&2
  exit 2
}

# The one status the workflow reads: it then builds hive from the checkout.
no_hive() {
  printf 'mcp-index.sh: %s. Build hive from this checkout (HIVE_HUB_SKIP_BUILD=1 cargo build --release -p hive) and pass --hive target/release/hive.\n' "$*" >&2
  exit 3
}

has() {
  command -v "$1" > /dev/null 2>&1
}

# Starts hive without the token gh publishes with. hive reads what anybody
# may publish to the registry, and it publishes nothing itself.
run_hive() {
  (
    unset GH_TOKEN GITHUB_TOKEN
    exec "$hive" "$@"
  )
}

hive=""
repo=$REPO
tag=$TAG
work=""
full=no
force=no
dry_run=no
while [ $# -gt 0 ]; do
  case $1 in
    --hive | --repo | --tag | --work)
      if [ $# -lt 2 ]; then
        bad_usage "$1 needs a value"
      fi
      case $1 in
        --hive) hive=$2 ;;
        --repo) repo=$2 ;;
        --tag) tag=$2 ;;
        --work) work=$2 ;;
      esac
      shift 2
      ;;
    --full)
      full=yes
      shift
      ;;
    --force)
      force=yes
      shift
      ;;
    --dry-run)
      dry_run=yes
      shift
      ;;
    --help | -h)
      usage
      exit 0
      ;;
    *)
      bad_usage "unknown option $1"
      ;;
  esac
done

if ! printf '%s\n' "$repo" | grep -Eqx '[A-Za-z0-9._-]+/[A-Za-z0-9._-]+'; then
  bad_usage "--repo $repo is not OWNER/REPO"
fi
if ! printf '%s\n' "$tag" | grep -Eqx '[A-Za-z0-9][A-Za-z0-9._-]*'; then
  bad_usage "--tag $tag is not a tag name"
fi
# A release tagged vX.Y.Z is a release of Hive: release.yml builds on such
# a tag, and the installer and `hive update` read such a release.
if printf '%s\n' "$tag" | grep -Eqx 'v[0-9]+\.[0-9]+\.[0-9]+.*'; then
  bad_usage "--tag $tag is the name of a release of Hive; the index needs a tag of its own"
fi

# 1. A hive that can build the index.
if [ -n "$hive" ]; then
  case $hive in
    */*) ;;
    *) hive=./$hive ;;
  esac
  if [ ! -f "$hive" ] || [ ! -x "$hive" ]; then
    bad_usage "--hive $hive is not a program"
  fi
elif [ -x "${HOME:-}/.hive/bin/hive" ]; then
  hive=$HOME/.hive/bin/hive
elif has hive; then
  hive=$(command -v hive)
else
  no_hive "found no hive, neither at \$HOME/.hive/bin/hive nor on PATH"
fi
if ! run_hive help mcp 2> /dev/null | grep -q 'registry build'; then
  no_hive "$hive does not know \`hive mcp registry build\`: it is older than the index"
fi

if ! has gh; then
  fail "found no gh, and the index is read from and published to a GitHub release with it. Install it (https://cli.github.com) and run this again."
fi
if has sha256sum; then
  hasher=sha256sum
elif has shasum; then
  hasher=shasum
else
  fail "found neither sha256sum nor shasum, so the index could not be checked. Install one of them and run this again."
fi

# Prints the SHA-256 of FILE in lowercase hex.
sha256_of() {
  case $hasher in
    sha256sum) digest=$(sha256sum < "$1") || return 1 ;;
    shasum) digest=$(shasum -a 256 < "$1") || return 1 ;;
  esac
  printf '%s\n' "${digest%% *}" | tr 'ABCDEF' 'abcdef'
}

# The value of the manifest's field NAME, from $flat: a string without its
# quotes, or a whole number. The manifest is one flat object that hive
# writes, so two sed lines read it and no JSON program is needed.
text_of() {
  printf '%s\n' "$flat" | sed -n 's/.*"'"$1"'" *: *"\([^"]*\)".*/\1/p'
}

number_of() {
  printf '%s\n' "$flat" | sed -n 's/.*"'"$1"'" *: *\([0-9][0-9]*\) *[,}].*/\1/p'
}

# Reads the manifest FILE into m_format, m_count, m_file, m_bytes and m_sha.
# Fails, with the reason in m_why, when it is not a manifest this script
# knows: the fields it needs, and a data file name that is a plain name and
# starts its own SHA-256. It reads one line as well as many.
read_manifest() {
  m_why=""
  m_file=""
  if [ ! -f "$1" ]; then
    m_why="there is no $MANIFEST"
    return 1
  fi
  flat=$({
    tr '\n\r\t' '   ' < "$1"
    echo
  } | sed 's/^ *//; s/ *$//')
  case $flat in
    "{"*"}") ;;
    *)
      m_why="$MANIFEST is not one JSON object"
      return 1
      ;;
  esac
  m_format=$(number_of format)
  m_count=$(number_of count)
  m_bytes=$(number_of bytes)
  m_file=$(text_of file)
  m_sha=$(text_of sha256)
  if [ "$m_format" != 1 ]; then
    m_why="$MANIFEST has the format ${m_format:-(none)}, and this script reads format 1"
    m_file=""
    return 1
  fi
  if ! printf '%s\n' "$m_file" | grep -Eqx "$DATA_NAME"; then
    m_why="$MANIFEST names the data file ${m_file:-(none)}, which is not mcp-index-<12 hex digits>.jsonl.gz"
    m_file=""
    return 1
  fi
  if ! printf '%s\n' "$m_sha" | grep -Eqx '[0-9a-f]{64}'; then
    m_why="$MANIFEST gives the SHA-256 ${m_sha:-(none)}, which is not one"
    return 1
  fi
  if [ -z "$m_bytes" ] || ! printf '%s\n' "$m_count" | grep -Eqx '0|[1-9][0-9]{0,8}'; then
    m_why="$MANIFEST does not say how many bytes or how many servers"
    return 1
  fi
  m_hex=${m_file#mcp-index-}
  m_hex=${m_hex%.jsonl.gz}
  case $m_sha in
    "$m_hex"*) ;;
    *)
      m_why="$m_file is not named after the SHA-256 $MANIFEST gives ($m_sha)"
      return 1
      ;;
  esac
}

# Checks the data file in DIR against the manifest read last: it is there,
# and its size and SHA-256 are the ones the manifest gives.
check_data() {
  if [ ! -f "$1/$m_file" ]; then
    m_why="the data file $m_file is not there"
    return 1
  fi
  size=$(wc -c < "$1/$m_file" | tr -d ' ')
  if [ "$size" != "$m_bytes" ]; then
    m_why="$m_file is $size bytes and $MANIFEST says $m_bytes"
    return 1
  fi
  if ! sum=$(sha256_of "$1/$m_file"); then
    m_why="$hasher could not read $m_file"
    return 1
  fi
  if [ "$sum" != "$m_sha" ]; then
    m_why="$m_file has the SHA-256 $sum and $MANIFEST says $m_sha"
    return 1
  fi
}

if [ -z "$work" ]; then
  tmpbase=${RUNNER_TEMP:-${TMPDIR:-/tmp}}
  work=$(mktemp -d "${tmpbase%/}/hive-mcp-index.XXXXXX") || fail "could not make a folder to work in under $tmpbase"
  trap 'rm -rf "$work"' EXIT
  trap 'exit 130' HUP INT TERM
else
  mkdir -p "$work" || fail "could not make the folder $work"
  if [ -n "$(ls -A "$work")" ]; then
    bad_usage "--work $work is not empty; name a new folder"
  fi
fi
work=$(CDPATH='' cd -- "$work" && pwd)
mkdir "$work/previous" "$work/out"

if [ "$dry_run" = yes ]; then
  say "a dry run: the release is read and the index is built and checked, and nothing is published"
fi

# step WORDS COMMAND...: says what is done and does it. With --dry-run it
# says what would be done and does nothing. Everything that changes the
# release goes through here.
step() {
  words=$1
  shift
  if [ "$dry_run" = yes ]; then
    say "would $words"
    return 0
  fi
  say "$words"
  "$@"
}

# 2. The index the release holds now. Whether the release is there is asked
# first, and an answer that is neither yes nor "release not found" stops
# the script here: a crawl of the registry whose result could not be
# published would be hundreds of requests for nothing.
#
# A release that lost its prerelease mark gets it back before anything
# else, and whether or not an index is built tonight. Unmarked, it can
# become what releases/latest answers, and the installer and `hive update`
# would then find an index where they look for Hive.
if seen=$(gh release view "$tag" --repo "$repo" --json isPrerelease,assets --jq '.isPrerelease, .assets[].name' 2> "$work/gh.err"); then
  release=there
  assets=$(printf '%s\n' "$seen" | sed '1d')
  if [ "$(printf '%s\n' "$seen" | sed -n '1p')" != true ]; then
    step "mark the release $tag a prerelease again: it had lost the mark" \
      gh release edit "$tag" --repo "$repo" --prerelease --latest=false ||
      fail "could not mark the release $tag of $repo a prerelease, so nothing was built. By hand: gh release edit $tag --repo $repo --prerelease --latest=false"
  fi
elif grep -qi 'release not found' "$work/gh.err"; then
  release=missing
  assets=""
else
  fail "could not read the release $tag of $repo, so nothing was built: $(tr '\n' ' ' < "$work/gh.err")"
fi

previous=no
prev_file=""
prev_sha=""
prev_count=""
if [ "$release" = missing ]; then
  say "$repo has no release $tag yet: the whole registry is read"
elif ! gh release download "$tag" --repo "$repo" --pattern "$MANIFEST" --dir "$work/previous" 2> "$work/gh.err"; then
  say "the release $tag gave no $MANIFEST ($(tr '\n' ' ' < "$work/gh.err")): the whole registry is read"
elif ! read_manifest "$work/previous/$MANIFEST"; then
  say "the release $tag holds an index this script cannot use ($m_why): the whole registry is read"
else
  # Kept through the tidying below whether or not it downloads now: a Hive
  # may hold the manifest that names it.
  prev_file=$m_file
  prev_count=$m_count
  if ! gh release download "$tag" --repo "$repo" --pattern "$prev_file" --dir "$work/previous" 2> "$work/gh.err"; then
    say "the release $tag gave no $prev_file ($(tr '\n' ' ' < "$work/gh.err")): the whole registry is read"
  elif ! check_data "$work/previous"; then
    say "the release $tag holds an index that does not agree with itself ($m_why): the whole registry is read"
  else
    previous=yes
    prev_sha=$m_sha
    say "the release $tag holds an index of $m_count servers ($prev_file): only what changed since is read"
  fi
fi
if [ "$previous" = no ]; then
  # hive is handed a whole earlier index or none.
  rm -f "$work/previous/$MANIFEST"
  if [ -n "$prev_file" ]; then
    rm -f "$work/previous/$prev_file"
  fi
fi

# 3. Build. `hive mcp` needs a store, so it gets an empty one of its own.
if ! run_hive --home "$work/home" init --store-only > "$work/init.out" 2>&1; then
  fail "$hive init --store-only failed, so nothing was built: $(tr '\n' ' ' < "$work/init.out")"
fi
set -- --out "$work/out"
if [ "$previous" = yes ]; then
  set -- "$@" --previous "$work/previous"
fi
if [ "$full" = yes ]; then
  set -- "$@" --full
fi
if [ "$force" = yes ]; then
  set -- "$@" --force
fi
built=0
run_hive --home "$work/home" mcp registry build "$@" || built=$?
if [ "$built" -ne 0 ]; then
  printf 'mcp-index.sh: hive wrote no index (exit %s). Nothing was published; the release %s is as it was.\n' "$built" "$tag" >&2
  # 3 is this script's word for "no hive that can build", and the workflow
  # answers it by building one: hive's own failure must not read as that.
  if [ "$built" -eq 3 ]; then
    built=1
  fi
  exit "$built"
fi

# 4. What hive wrote, before anybody is sent it.
if ! read_manifest "$work/out/$MANIFEST" || ! check_data "$work/out"; then
  fail "the index hive wrote does not agree with itself: $m_why. Nothing was published; the release $tag is as it was."
fi
say "built an index of $m_count servers: $m_file, $m_bytes bytes"

# hive refuses an index under half of the earlier one, and it can only when
# it was handed that index. On a night when the earlier data could not be
# had, the earlier manifest still says how many servers it listed, and the
# same rule is kept here: a download that failed must not be what lets a
# broken answer of the registry through.
if [ "$previous" = no ] && [ -n "$prev_count" ] && [ "$force" = no ] && [ $((m_count * 2)) -lt "$prev_count" ]; then
  fail "the new index lists $m_count servers, under half the $prev_count of the one published now, whose data could not be read to compare. Nothing was published; the release $tag is as it was. Run it again, or with --force when the smaller index is the right one."
fi

# 5. Publish. The release is made a prerelease and never the latest one:
# releases/latest, which the installer and `hive update` read, then never
# answers with it.
if [ "$release" = missing ]; then
  cat > "$work/notes.md" << EOF
This is not a version of Hive. It holds the index that Hive's **Add a tool** search and \`hive mcp search\` read: a compact list of the servers in the official MCP Registry (https://registry.modelcontextprotocol.io).

| File | What it is |
| --- | --- |
| \`$MANIFEST\` | the manifest: when the index was built, how many servers it lists, and the name, size and SHA-256 of the data file |
| \`mcp-index-<12 hex digits>.jsonl.gz\` | the data: one server a line, gzip-compressed, in a file named after the start of its own SHA-256 |

A job in this repository (\`.github/workflows/mcp-index.yml\`) builds the index again every night. Each Hive downloads it at most once a day and searches it on its own machine, so what is typed into the search never leaves that machine. The setting \`mcp.registry\` names the address Hive reads; set to \`off\`, no copy is fetched.

The data comes from the official MCP Registry, whose terms dedicate it to the public domain under CC0 1.0 Universal (https://modelcontextprotocol.io/registry/terms-of-service). The registry asks apps not to read it directly, which is why Hive keeps this copy.

\`docs/release.md\`, "The MCP registry index", says more.
EOF
  step "create the prerelease $tag in $repo" \
    gh release create "$tag" --repo "$repo" --prerelease --latest=false --title "$TITLE" --notes-file "$work/notes.md" ||
    fail "could not create the release $tag in $repo. Nothing was published."
fi

# The data first and the manifest second: a Hive that reads the manifest
# then always finds the file it names. Data the release holds already, and
# that step 2 downloaded and checked, is not sent again. Its manifest is:
# the dates in it move every night, and the next run reads only what
# changed since them.
unchanged=no
if [ "$previous" = yes ] && [ "$m_sha" = "$prev_sha" ]; then
  unchanged=yes
fi
if [ "$unchanged" = no ]; then
  step "upload the data file $m_file" \
    gh release upload "$tag" "$work/out/$m_file" --repo "$repo" --clobber ||
    fail "could not upload $m_file. The manifest was not touched, so the release $tag still serves the index it had."
fi
step "upload the manifest $MANIFEST" \
  gh release upload "$tag" "$work/out/$MANIFEST" --repo "$repo" --clobber ||
  fail "could not upload $MANIFEST. Look at the release $tag: if it has no $MANIFEST now, run this again."

# 6. Tidy: data files other than the new one and the one the earlier
# manifest named. Nothing else is ever deleted, the manifest least of all.
# When the earlier manifest could not be read, nobody can say which file it
# named, so nothing is deleted this time; the next run reads the manifest
# just uploaded and tidies then. A file that will not go is tried again by
# the next run too.
old=$(printf '%s\n' "$assets" | grep -Ex "$DATA_NAME" | grep -Fvx "$m_file" || true)
if [ -n "$old" ] && [ -z "$prev_file" ]; then
  say "the earlier manifest could not be read, so no older data file is deleted this time"
  old=""
fi
for name in $old; do
  if [ "$name" = "$prev_file" ]; then
    continue
  fi
  if ! step "delete the older data file $name" gh release delete-asset "$tag" "$name" --repo "$repo" --yes; then
    say "could not delete $name; the next run tries again"
  fi
done

address="https://github.com/$repo/releases/download/$tag/$MANIFEST"
if [ "$dry_run" = yes ]; then
  say "dry run done: the release $tag of $repo was not touched"
elif [ "$unchanged" = yes ]; then
  say "data unchanged, manifest refreshed: $m_count servers at $address"
else
  say "published: $m_count servers at $address"
fi
