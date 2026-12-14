#!/bin/sh
# Tests .hive/automations/prs-from-collaborators.sh with a stand-in for gh
# first on PATH that serves made-up accounts from a folder: that it sets a
# repository that takes pull requests from anyone (`all`) and reads it
# back, leaves an archived one and a set one alone, sends GitHub one field
# and nothing else, stays green on a machine without gh, signed out or
# without admin rights, and is red, naming the repository and GitHub's
# answer, only when a repository could not be set. Nothing leaves the
# machine and nothing is installed; it takes a second or two.
#
#   sh scripts/tests/prs-from-collaborators-test.sh
#   HIVE_TEST_SHELL=/bin/dash sh scripts/tests/prs-from-collaborators-test.sh    the shell the script runs under (default: sh)
#
# It prints one line a case and a count, and exits 1 when a case failed.
set -u

here=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd) || exit 2
script="$here/../../.hive/automations/prs-from-collaborators.sh"
if [ ! -f "$script" ]; then
  echo "prs-from-collaborators-test: $script is missing" >&2
  exit 2
fi
test_shell=${HIVE_TEST_SHELL:-sh}
# By its path: one case runs the check with a PATH that has no gh.
test_shell=$(command -v "$test_shell") || {
  echo "prs-from-collaborators-test: no shell ${HIVE_TEST_SHELL:-sh}" >&2
  exit 2
}

tmp=$(mktemp -d "${TMPDIR:-/tmp}/prs-from-collaborators-test.XXXXXX") || exit 2
trap 'rm -rf "$tmp"' EXIT
trap 'exit 2' HUP INT TERM
bin="$tmp/bin"
gh_dir="$tmp/gh"
mkdir -p "$bin"

# The stand-in for gh. It answers only the calls the check is meant to
# make, word for word, and fails loudly on any other, so a check that asks
# GitHub for more, or sends it another field, fails here. $GH holds:
#   login                 the signed-in login (missing: not signed in)
#   list/<account>        `owner/name archived permission` lines
#   unlisted/<account>    what gh says when the account cannot be listed
#   policy/<owner>__<name>   the repository's pull_request_creation_policy
#   refuse/<owner>__<name>   GitHub's answer to a PATCH it refuses
#   stuck/<owner>__<name>    the PATCH answers but changes nothing
#   calls                 one line a call, the arguments as given
cat > "$bin/gh" << 'EOF'
#!/bin/sh
echo "$*" >> "$GH/calls"
key() { printf '%s' "$1" | sed 's#^repos/##; s#/#__#'; }
case "$*" in
  "api user --jq .login")
    [ -f "$GH/login" ] || { echo "gh: To get started with GitHub CLI, please run:  gh auth login" >&2; exit 4; }
    cat "$GH/login"
    ;;
  "repo list "*" --limit 1000 --json nameWithOwner,isArchived,viewerPermission --jq "*)
    account=$3
    if [ -f "$GH/unlisted/$account" ]; then
      cat "$GH/unlisted/$account" >&2
      exit 1
    fi
    cat "$GH/list/$account" 2> /dev/null
    ;;
  "api repos/"*" --jq .pull_request_creation_policy")
    k=$(key "$2")
    [ -f "$GH/policy/$k" ] || { echo "gh: Not Found (HTTP 404)" >&2; exit 1; }
    cat "$GH/policy/$k"
    ;;
  "api -X PATCH repos/"*" -f pull_request_creation_policy=collaborators_only --jq .pull_request_creation_policy")
    k=$(key "$4")
    if [ -f "$GH/refuse/$k" ]; then
      cat "$GH/refuse/$k" >&2
      exit 1
    fi
    [ -f "$GH/stuck/$k" ] || echo collaborators_only > "$GH/policy/$k"
    cat "$GH/policy/$k"
    ;;
  *)
    echo "gh stand-in: a call the check should not make: gh $*" >&2
    echo "UNEXPECTED $*" >> "$GH/unexpected"
    exit 99
    ;;
esac
EOF
chmod +x "$bin/gh"

# fresh: manishtiwari25 signed in, admin of everything; three accounts, one
# repository taking pull requests from anyone, one set, one archived.
fresh() {
  rm -rf "$gh_dir"
  mkdir -p "$gh_dir/list" "$gh_dir/unlisted" "$gh_dir/policy" "$gh_dir/refuse" "$gh_dir/stuck"
  : > "$gh_dir/calls"
  echo manishtiwari25 > "$gh_dir/login"
  printf 'lamplitlabs/hive false ADMIN\nlamplitlabs/homebrew-tap false ADMIN\nlamplitlabs/old-thing true ADMIN\n' > "$gh_dir/list/lamplitlabs"
  printf 'manishtiwari25/notes false ADMIN\n' > "$gh_dir/list/manishtiwari25"
  printf 'leben-in-deutschland/app false ADMIN\n' > "$gh_dir/list/leben-in-deutschland"
  echo collaborators_only > "$gh_dir/policy/lamplitlabs__hive"
  echo all > "$gh_dir/policy/lamplitlabs__homebrew-tap"
  echo all > "$gh_dir/policy/lamplitlabs__old-thing"
  echo collaborators_only > "$gh_dir/policy/manishtiwari25__notes"
  echo collaborators_only > "$gh_dir/policy/leben-in-deutschland__app"
}

out=
code=
# path: what PATH the check runs with; the stand-in first by default.
path=
# run [ARGS]: runs the check with the stand-in.
run() {
  out=$(unset PRS_GH && env PATH="${path:-$bin:$PATH}" GH="$gh_dir" \
    PRS_ACCOUNTS="manishtiwari25 leben-in-deutschland lamplitlabs" \
    "$test_shell" "$script" "$@" 2>&1)
  code=$?
}

calls() { cat "$gh_dir/calls"; }
patches() { grep -c -- '-X PATCH' "$gh_dir/calls"; }
policy() { cat "$gh_dir/policy/$1"; }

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
  [ ! -f "$gh_dir/unexpected" ] || ok=
  if [ -n "$ok" ]; then
    passed=$((passed + 1))
    echo "ok    $name"
  else
    failed=$((failed + 1))
    echo "FAIL  $name (exit $code, want $want_code and \"$want_text\")"
    printf '%s\n' "$out" | sed 's/^/      /'
    if [ -f "$gh_dir/unexpected" ]; then
      sed 's/^/      /' "$gh_dir/unexpected"
    fi
  fi
}
no_question='! printf "%s\n" "$out" | grep -q "^owner-question: "'

fresh
run
check "an 'all' repository is set and read back; an archived one is left alone" 0 \
  "set        lamplitlabs/homebrew-tap (was all)" "$no_question" \
  '[ "$(policy lamplitlabs__homebrew-tap)" = collaborators_only ]' \
  '[ "$(policy lamplitlabs__old-thing)" = all ]' \
  '! calls | grep -q "old-thing"' \
  '[ "$(patches)" = 1 ]' \
  '[ "$(calls | grep -c "^api repos/lamplitlabs/homebrew-tap --jq")" = 2 ]' \
  'printf "%s\n" "$out" | grep -q "5 repositories, 1 archived (left alone), 3 set already, 1 set now"'

fresh
run
run
check "a second run sets nothing" 0 "0 set now" "$no_question" '[ "$(patches)" = 1 ]' \
  '! printf "%s\n" "$out" | grep -q "^set "'

fresh
run --plan
check "--plan names what it would set and sets nothing" 0 "would set  lamplitlabs/homebrew-tap (now all)" \
  "$no_question" '[ "$(patches)" = 0 ]' '[ "$(policy lamplitlabs__homebrew-tap)" = all ]' \
  'printf "%s\n" "$out" | grep -q "Nothing was set (--plan)"'

fresh
printf 'Repository was archived so is read-only. (HTTP 403)\n' > "$gh_dir/refuse/lamplitlabs__homebrew-tap"
echo all > "$gh_dir/policy/manishtiwari25__notes"
run
check "a repository GitHub refuses is red with its name and GitHub's answer" 1 \
  "FAILED     lamplitlabs/homebrew-tap: Repository was archived so is read-only. (HTTP 403)" \
  'printf "%s\n" "$out" | grep -q "^set        manishtiwari25/notes (was all)"' \
  '[ "$(printf "%s\n" "$out" | grep -c "^owner-question: ")" = 1 ]' \
  'printf "%s\n" "$out" | grep -q "^owner-question: GitHub refused collaborators-only pull requests for lamplitlabs/homebrew-tap | Set it by hand - .* | Leave it - "'

fresh
touch "$gh_dir/stuck/lamplitlabs__homebrew-tap"
run
check "a change that does not hold is red" 1 \
  "FAILED     lamplitlabs/homebrew-tap: GitHub took the change but still reads all"

fresh
rm "$gh_dir/login"
run
check "signed out: green, one line, nothing read" 0 "is not signed in" \
  '[ "$(printf "%s\n" "$out" | wc -l | tr -d " ")" = 1 ]' '[ "$(calls)" = "api user --jq .login" ]'

fresh
# The tools the check needs before it looks for gh, and no gh.
mkdir -p "$tmp/nogh"
path="$tmp/nogh:/usr/bin:/bin"
[ ! -x /usr/bin/gh ] && [ ! -x /bin/gh ] || path="$tmp/nogh"
run
path=
check "no gh: green, one line" 0 "this machine has no gh" \
  '[ "$(printf "%s\n" "$out" | wc -l | tr -d " ")" = 1 ]' '[ ! -s "$gh_dir/calls" ]'

fresh
printf 'lamplitlabs/hive false ADMIN\nlamplitlabs/homebrew-tap false WRITE\n' > "$gh_dir/list/lamplitlabs"
run
check "no admin rights: green, the repository left as it is" 0 \
  "manishtiwari25 is not admin of lamplitlabs/homebrew-tap, so that is left as it is (1 repositories)" \
  "$no_question" '[ "$(patches)" = 0 ]' '[ "$(policy lamplitlabs__homebrew-tap)" = all ]'

fresh
echo "GraphQL: Could not resolve to a User with the login of 'leben-in-deutschland'." > "$gh_dir/unlisted/leben-in-deutschland"
run
check "an account that cannot be listed is a note, the others are still set" 0 \
  "unlisted   leben-in-deutschland: GraphQL: Could not resolve" "$no_question" \
  '[ "$(policy lamplitlabs__homebrew-tap)" = collaborators_only ]'

fresh
run --nope
check "an unknown option is refused" 2 "unknown option" '[ ! -s "$gh_dir/calls" ]'

echo "prs-from-collaborators-test: $passed passed, $failed failed"
[ "$failed" -eq 0 ]
