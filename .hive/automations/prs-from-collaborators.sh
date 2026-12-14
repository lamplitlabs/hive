#!/bin/sh
# A check: in the owner's GitHub accounts only collaborators may open pull
# requests, also in a repository made since the last run.
#
# GitHub keeps this per repository (Settings > General > Pull requests >
# "Collaborators only"; the REST field pull_request_creation_policy, `all`
# or `collaborators_only`). No account or organisation has a default for
# it, and a new repository starts as `all`: lamplitlabs/homebrew-tap, made
# on 2026-11-24, took pull requests from anyone until 2026-12-14. Once a
# day (prs-from-collaborators.yaml) the runner lists every repository of
# the accounts below with gh and, for each one that is not archived and is
# not `collaborators_only` yet, sets that one field and reads it back. It
# touches no other setting: pull requests stay switched on.
#
#   all set             exit 0; the repositories it set, one line each.
#   nothing to do here  exit 0, one line: gh is missing or not signed in,
#                       an account could not be listed, or the login is not
#                       admin of a repository (that one is left as it is).
#                       No commit can change that.
#   red                 a repository could not be set, or still reads
#                       otherwise after the change. Exit 1, one line a
#                       repository with GitHub's answer, and a last line
#                       `owner-question: ...`.
#
# Archived repositories are left alone: GitHub refuses the change there
# ("Repository was archived so is read-only"), and nobody can open a pull
# request in one anyway.
#
#   sh .hive/automations/prs-from-collaborators.sh          the check (it sets what is not set)
#   sh .hive/automations/prs-from-collaborators.sh --plan   say what a run would set, and set nothing
#
# Knobs, for the test and for a person: PRS_ACCOUNTS (the accounts, words
# separated by spaces; the list below by default) and PRS_GH (the gh
# command, gh). Its test, scripts/tests/prs-from-collaborators-test.sh,
# puts a stand-in for gh first on PATH; docs/development.md ("Pull
# requests from collaborators only") says the rest.
set -u

# The owner's accounts: another one is one more word here.
ACCOUNTS="manishtiwari25 leben-in-deutschland lamplitlabs"
WANT=collaborators_only

plan=
case "${1:-}" in
  '') ;;
  --plan) plan=1 ;;
  *)
    echo "prs-from-collaborators: unknown option $1 (use --plan, or nothing)" >&2
    exit 2
    ;;
esac

say() { echo "prs-from-collaborators: $*"; }
# one_line TEXT: TEXT on one line, at most 300 characters.
one_line() { printf '%s' "$1" | tr '\n\r\t' '   ' | sed 's/  */ /g; s/^ //; s/ $//' | cut -c 1-300; }

accounts=${PRS_ACCOUNTS:-$ACCOUNTS}
gh=${PRS_GH:-gh}

if ! command -v "$gh" > /dev/null 2>&1; then
  say "this machine has no gh (GitHub CLI), so nothing is read or set here."
  exit 0
fi
login=$("$gh" api user --jq .login 2> /dev/null) || login=
login=$(one_line "$login")
if [ -z "$login" ]; then
  say "gh on this machine is not signed in (gh auth login), so nothing is read or set here."
  exit 0
fi

tmp=$(mktemp -d "${TMPDIR:-/tmp}/prs-from-collaborators.XXXXXX") || exit 2
trap 'rm -rf "$tmp"' EXIT
trap 'exit 2' HUP INT TERM

: > "$tmp/set"
: > "$tmp/failed"
: > "$tmp/not-admin"
: > "$tmp/unlisted"
: > "$tmp/unread"
total=0
archived=0
already=0

for account in $accounts; do
  # One line a repository: owner/name, archived (true/false), the login's
  # permission (ADMIN, MAINTAIN, WRITE, ...).
  if ! "$gh" repo list "$account" --limit 1000 \
    --json nameWithOwner,isArchived,viewerPermission \
    --jq '.[] | "\(.nameWithOwner) \(.isArchived) \(.viewerPermission)"' \
    > "$tmp/list" 2> "$tmp/err"; then
    echo "$account: $(one_line "$(cat "$tmp/err")")" >> "$tmp/unlisted"
    continue
  fi
  # gh reads no stdin inside the loop (< /dev/null): the list is its stdin.
  while read -r repo is_archived permission; do
    [ -n "$repo" ] || continue
    total=$((total + 1))
    if [ "$is_archived" = true ]; then
      archived=$((archived + 1))
      continue
    fi
    if [ "$permission" != ADMIN ]; then
      echo "$repo" >> "$tmp/not-admin"
      continue
    fi
    if ! policy=$("$gh" api "repos/$repo" --jq .pull_request_creation_policy < /dev/null 2> "$tmp/err"); then
      echo "$repo: $(one_line "$(cat "$tmp/err")")" >> "$tmp/unread"
      continue
    fi
    policy=$(one_line "$policy")
    case "$policy" in
      "$WANT")
        already=$((already + 1))
        continue
        ;;
      '' | null)
        echo "$repo: GitHub's answer has no pull_request_creation_policy" >> "$tmp/unread"
        continue
        ;;
    esac
    if [ -n "$plan" ]; then
      echo "$repo (now $policy)" >> "$tmp/set"
      continue
    fi
    # The one field, and nothing else.
    if ! answer=$("$gh" api -X PATCH "repos/$repo" -f "pull_request_creation_policy=$WANT" \
      --jq .pull_request_creation_policy < /dev/null 2>&1); then
      echo "$repo: $(one_line "$answer")" >> "$tmp/failed"
      continue
    fi
    if ! now=$("$gh" api "repos/$repo" --jq .pull_request_creation_policy < /dev/null 2>&1); then
      echo "$repo: set, but it could not be read back: $(one_line "$now")" >> "$tmp/failed"
      continue
    fi
    now=$(one_line "$now")
    if [ "$now" != "$WANT" ]; then
      echo "$repo: GitHub took the change but still reads ${now:-nothing} (it answered $(one_line "$answer"))" >> "$tmp/failed"
      continue
    fi
    echo "$repo (was $policy)" >> "$tmp/set"
  done < "$tmp/list"
done

# The lines, one a repository.
if [ -n "$plan" ]; then
  sed 's/^/would set  /' "$tmp/set"
else
  sed 's/^/set        /' "$tmp/set"
fi
sed 's/^/FAILED     /' "$tmp/failed"
sed 's/^/unread     /' "$tmp/unread"
sed 's/^/unlisted   /' "$tmp/unlisted"

n_set=$(wc -l < "$tmp/set" | tr -d ' ')
n_failed=$(wc -l < "$tmp/failed" | tr -d ' ')
n_not_admin=$(wc -l < "$tmp/not-admin" | tr -d ' ')

if [ "$n_not_admin" -gt 0 ]; then
  say "$login is not admin of $(one_line "$(cat "$tmp/not-admin")" | sed 's/ /, /g'), so that is left as it is ($n_not_admin repositories)."
fi
if [ -s "$tmp/unlisted" ] || [ -s "$tmp/unread" ]; then
  say "some of it could not be read (the lines above); the next run reads again."
fi

if [ "$n_failed" -gt 0 ]; then
  say "$n_failed of them could not be set to take pull requests from collaborators only (the FAILED lines above)."
  names=$(sed 's/:.*//' "$tmp/failed" | tr '\n' ' ' | sed 's/ $//; s/ /, /g')
  echo "owner-question: GitHub refused collaborators-only pull requests for $(one_line "$names") | Set it by hand - Settings > General > Pull requests > Collaborators only on github.com, signed in as an admin; the next daily run is green | Leave it - anyone may open pull requests there and the check stays red"
  exit 1
fi

if [ -n "$plan" ]; then
  say "as $login: $total repositories, $archived archived, $already set already; a run would set $n_set. Nothing was set (--plan)."
else
  say "as $login: $total repositories, $archived archived (left alone), $already set already, $n_set set now."
fi
exit 0
