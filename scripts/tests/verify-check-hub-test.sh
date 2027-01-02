#!/bin/sh
# Tests that the pre-commit gate (scripts/verify-check.sh with
# HIVE_VERIFY_BASE set) runs the console's lint and tests when a commit
# touches web/hub: `--scope` prints a `hub:` line for such a change and none
# for any other, and the check itself runs both before cargo and refuses the
# commit when one fails, or when there is no npm to run them. The check runs
# in a scratch tree against fake `npm` and `cargo` scripts that write down how
# they were called (cargo always fails, so the check stops at its first cargo
# step): it takes seconds and builds nothing; it needs git on PATH. Which
# crates a console change checks is scripts/tests/verify-check-hub-scope-test.sh's.
#
#   sh scripts/tests/verify-check-hub-test.sh
#   HIVE_TEST_SHELL=/bin/dash sh scripts/tests/verify-check-hub-test.sh
set -u

here=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd) || exit 2
script="$here/../verify-check.sh"
if [ ! -f "$script" ]; then
  echo "verify-check-hub-test: no file at $script" >&2
  exit 2
fi

test_shell=${HIVE_TEST_SHELL:-sh}
case "$test_shell" in
  /*) ;;
  *)
    if ! command -v "$test_shell" > /dev/null 2>&1; then
      echo "verify-check-hub-test: no shell named $test_shell" >&2
      exit 2
    fi
    test_shell=$(command -v "$test_shell")
    ;;
esac
if ! command -v git > /dev/null 2>&1; then
  echo "verify-check-hub-test: needs git on PATH" >&2
  exit 1
fi

passed=0
failed=0
scratch=$(mktemp -d "${TMPDIR:-/tmp}/verify-check-hub-test.XXXXXX") || exit 2
trap 'rm -rf "$scratch"' EXIT

# Fake npm and cargo: each appends its arguments to $scratch/<name>.log.
# npm exits 1 when its arguments start with $FAKE_NPM_FAILS; cargo always
# exits 1, so the check never goes past its first cargo step.
fake=$scratch/bin
mkdir -p "$fake"
cat > "$fake/npm" << EOF
#!/bin/sh
echo "\$*" >> "$scratch/npm.log"
case "\$*" in
  "\${FAKE_NPM_FAILS:-none}"*) exit 1 ;;
esac
EOF
cat > "$fake/cargo" << EOF
#!/bin/sh
echo "\$*" >> "$scratch/cargo.log"
exit 1
EOF
chmod +x "$fake/npm" "$fake/cargo"

# PATH without any npm: every directory that holds one is left out.
no_npm=
old_ifs=$IFS
IFS=:
for dir in $PATH; do
  if [ -n "$dir" ] && [ ! -x "$dir/npm" ]; then
    no_npm=${no_npm:+$no_npm:}$dir
  fi
done
IFS=$old_ifs

# A committed tree with a site, a console and a crate.
ws=$scratch/ws
mkdir -p "$ws/web/site/src" "$ws/web/hub/src" "$ws/crates/d/src" "$ws/docs"
echo '{}' > "$ws/web/site/package.json"
echo '{}' > "$ws/web/hub/package-lock.json"
echo 'node_modules/' > "$ws/.gitignore"
echo 'export {}' > "$ws/web/site/src/page.test.mjs"
echo 'export {}' > "$ws/web/hub/src/page.tsx"
echo '' > "$ws/crates/d/src/lib.rs"
echo '# docs' > "$ws/docs/x.md"
(
  cd "$ws" &&
    git init -q -b main &&
    git config user.email t@example.com &&
    git config user.name t &&
    git config commit.gpgsign false &&
    git add -A &&
    git commit -q -m base
) > /dev/null 2>&1 || echo "verify-check-hub-test: could not make the scratch tree" >&2
base=$(git -C "$ws" rev-parse HEAD 2> /dev/null)

ok() {
  passed=$((passed + 1))
  printf 'ok    %s\n' "$1"
}

bad() {
  failed=$((failed + 1))
  printf 'FAIL  %s\n        %s\n' "$1" "$2"
}

# edit EDIT...: reset the tree to base, then append to (or create) each file.
edit() {
  git -C "$ws" checkout -q -f "$base" 2> /dev/null
  git -C "$ws" clean -qfd 2> /dev/null
  for f in "$@"; do
    case "$f" in
      */*) mkdir -p "$ws/${f%/*}" ;;
    esac
    echo '// changed' >> "$ws/$f"
  done
}

# installed WHEN: the tree's console packages are newer than the lockfile
# (fresh), older (stale), or not there (none). node_modules is git-ignored, so
# edit leaves it alone.
installed() {
  rm -rf "$ws/web/hub/node_modules"
  [ "$1" = none ] && return 0
  mkdir -p "$ws/web/hub/node_modules"
  echo '{}' > "$ws/web/hub/node_modules/.package-lock.json"
  if [ "$1" = fresh ]; then
    touch -t 203801010000 "$ws/web/hub/node_modules/.package-lock.json"
  else
    touch -t 200001010000 "$ws/web/hub/node_modules/.package-lock.json"
  fi
}

# hub_line WANT NAME: the line of `--scope` that names the console is WANT
# (empty: there is none) in the tree as it stands.
hub_line() {
  said=$(cd "$ws" && "$test_shell" "$script" --scope 2> /dev/null)
  status=$?
  line=$(printf '%s\n' "$said" | grep '^hub:' || true)
  if [ "$status" -eq 0 ] && [ "$line" = "$1" ]; then
    ok "$2"
  else
    bad "$2" "exit $status, said [$said], want hub line [$1]"
  fi
}

export HIVE_VERIFY_BASE="$base"
edit web/hub/src/page.tsx
hub_line "hub: npm --prefix web/hub run lint and test (web/hub/src/page.tsx changed)" \
  "a changed console file names the console's lint and tests"
edit web/hub/src/new.ts
hub_line "hub: npm --prefix web/hub run lint and test (web/hub/src/new.ts changed)" \
  "a new console file names the console's lint and tests"
edit web/site/src/page.test.mjs
hub_line "" "a site change runs no console lint or tests"
edit crates/d/src/lib.rs
hub_line "" "a crate change runs no console lint or tests"
# Committed since the base, nothing left in the working tree: the hook's base
# is the job's base, not HEAD.
edit web/hub/src/page.tsx
git -C "$ws" commit -q -am console > /dev/null 2>&1
hub_line "hub: npm --prefix web/hub run lint and test (web/hub/src/page.tsx changed)" \
  "a console change committed since the base names the console's lint and tests"
unset HIVE_VERIFY_BASE
hub_line "" "without HIVE_VERIFY_BASE the console's lint and tests are not named"

ci="--prefix web/hub ci --no-audit --no-fund --prefer-offline"
lint="--prefix web/hub run lint -- --max-warnings 0"
tests="--prefix web/hub test"

# check NAME FAILS PATH NPM_WANT SAYS EDIT...: the check itself, with the tree
# EDITed from base and the npm call that starts with FAILS failing, calls npm
# as NPM_WANT (one call a line). With SAYS it is refused before cargo with
# SAYS on stderr; without, it goes on to cargo.
check() {
  name=$1
  fails=$2
  path=$3
  npm_want=$4
  says=$5
  shift 5
  edit "$@"
  : > "$scratch/npm.log"
  : > "$scratch/cargo.log"
  err=$(cd "$ws" && env HIVE_VERIFY_BASE="$base" FAKE_NPM_FAILS="$fails" \
    CARGO_TARGET_DIR="$scratch/target" PATH="$path" "$test_shell" "$script" 2>&1 > /dev/null)
  status=$?
  npm_log=$(cat "$scratch/npm.log")
  cargo_log=$(head -n 1 "$scratch/cargo.log")
  cargo_want="fmt --all --check"
  [ -n "$says" ] && cargo_want=
  case "$err" in
    *"$says"*) said=yes ;;
    *) said=no ;;
  esac
  if [ "$status" -ne 0 ] && [ "$npm_log" = "$npm_want" ] && [ "$cargo_log" = "$cargo_want" ] && [ "$said" = yes ]; then
    ok "$name"
  else
    bad "$name" "exit $status, npm [$npm_log], cargo [$cargo_log], stderr [$err]"
  fi
}

installed fresh
check "a console change runs the lint and the tests, then cargo" none "$fake:$PATH" \
  "$lint
$tests" "" web/hub/src/page.tsx
check "a commit without a console change runs neither" "--prefix" "$fake:$PATH" \
  "" "" docs/x.md
check "a commit that fails the console's lint is refused before cargo runs" "$lint" "$fake:$PATH" \
  "$lint" "the console's lint failed" web/hub/src/page.tsx
check "a commit that breaks a console test is refused before cargo runs" "$tests" "$fake:$PATH" \
  "$lint
$tests" "the console's tests failed" web/hub/src/page.tsx
# Only the fake cargo goes first: the fake npm stays out of PATH too.
mkdir -p "$scratch/cargo-only"
ln -sf "$fake/cargo" "$scratch/cargo-only/cargo"
check "a console change with no npm on PATH is refused, not waved through" none "$scratch/cargo-only:$no_npm" \
  "" "no npm on PATH" web/hub/src/page.tsx
installed none
check "a tree without the console's packages installs them first" none "$fake:$PATH" \
  "$ci
$lint
$tests" "" web/hub/src/page.tsx
installed stale
check "an install older than the lockfile is refreshed first" none "$fake:$PATH" \
  "$ci
$lint
$tests" "" web/hub/src/page.tsx
check "a failed install is refused before the lint" "$ci" "$fake:$PATH" \
  "$ci" "the console's package install failed" web/hub/src/page.tsx

printf '\n%s passed, %s failed (the script ran under %s)\n' "$passed" "$failed" "$test_shell"
if [ "$failed" -ne 0 ]; then
  exit 1
fi
