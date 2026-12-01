#!/bin/sh
# Tests that the pre-commit gate (scripts/verify-check.sh with
# HIVE_VERIFY_BASE set) runs the site's tests when a commit touches web/site:
# `--scope` prints a `site:` line for such a change and none for any other,
# and the check itself runs `npm --prefix web/site test` before cargo and
# refuses the commit when it fails, or when there is no npm to run it. Before
# this a broken site test was first seen by the deploy-site CI after the
# merge. The check runs in a scratch tree against fake `npm` and `cargo`
# scripts that write down how they were called (cargo always fails, so the
# check stops at its first cargo step): it takes seconds and builds nothing;
# it needs git on PATH.
#
#   sh scripts/tests/verify-check-site-test.sh
#   HIVE_TEST_SHELL=/bin/dash sh scripts/tests/verify-check-site-test.sh
set -u

here=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd) || exit 2
script="$here/../verify-check.sh"
if [ ! -f "$script" ]; then
  echo "verify-check-site-test: no file at $script" >&2
  exit 2
fi

test_shell=${HIVE_TEST_SHELL:-sh}
case "$test_shell" in
  /*) ;;
  *)
    if ! command -v "$test_shell" > /dev/null 2>&1; then
      echo "verify-check-site-test: no shell named $test_shell" >&2
      exit 2
    fi
    test_shell=$(command -v "$test_shell")
    ;;
esac
if ! command -v git > /dev/null 2>&1; then
  echo "verify-check-site-test: needs git on PATH" >&2
  exit 1
fi

passed=0
failed=0
scratch=$(mktemp -d "${TMPDIR:-/tmp}/verify-check-site-test.XXXXXX") || exit 2
trap 'rm -rf "$scratch"' EXIT

# Fake npm and cargo: each appends its arguments to $scratch/<name>.log.
# npm exits with $FAKE_NPM_EXIT (default 0); cargo always exits 1, so the
# check never goes past its first cargo step.
fake=$scratch/bin
mkdir -p "$fake"
cat > "$fake/npm" << EOF
#!/bin/sh
echo "\$*" >> "$scratch/npm.log"
exit \${FAKE_NPM_EXIT:-0}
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
) > /dev/null 2>&1 || echo "verify-check-site-test: could not make the scratch tree" >&2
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

# site_line WANT NAME EDIT...: with the tree EDITed from base, the line of
# `--scope` that names the site is WANT (empty: there is none).
site_line() {
  want=$1
  name=$2
  shift 2
  edit "$@"
  said=$(cd "$ws" && env HIVE_VERIFY_BASE="$base" PATH="$fake:$PATH" "$test_shell" "$script" --scope 2> /dev/null)
  status=$?
  line=$(printf '%s\n' "$said" | grep '^site:' || true)
  if [ "$status" -eq 0 ] && [ "$line" = "$want" ]; then
    ok "$name"
  else
    bad "$name" "exit $status, said [$said], want site line [$want]"
  fi
}

site_line "site: npm --prefix web/site test (web/site/src/page.test.mjs changed)" \
  "a changed site test file names the site's tests" web/site/src/page.test.mjs
site_line "site: npm --prefix web/site test (web/site/src/new.mjs changed)" \
  "a new site file names the site's tests" web/site/src/new.mjs
site_line "site: npm --prefix web/site test (web/site/package.json changed)" \
  "a site change beside a console change names the site's tests" web/hub/src/page.tsx web/site/package.json
site_line "" "a console change runs no site tests" web/hub/src/page.tsx
site_line "" "a crate change runs no site tests" crates/d/src/lib.rs
site_line "" "a docs change runs no site tests" docs/x.md

# A site change committed since the base, nothing left in the working tree:
# the hook's base is the job's base, not HEAD.
edit web/site/src/page.test.mjs
git -C "$ws" commit -q -am site > /dev/null 2>&1
said=$(cd "$ws" && env HIVE_VERIFY_BASE="$base" "$test_shell" "$script" --scope 2> /dev/null)
case "$said" in
  *"site: npm --prefix web/site test (web/site/src/page.test.mjs changed)"*) ok "a site change committed since the base names the site's tests" ;;
  *) bad "a site change committed since the base names the site's tests" "said [$said]" ;;
esac
said=$(cd "$ws" && env -u HIVE_VERIFY_BASE "$test_shell" "$script" --scope 2> /dev/null)
case "$said" in
  *site:*) bad "without HIVE_VERIFY_BASE the site is left to its CI" "said [$said]" ;;
  *) ok "without HIVE_VERIFY_BASE the site is left to its CI" ;;
esac
git -C "$ws" reset -q --hard "$base" > /dev/null 2>&1

# check NAME NPM_EXIT PATH EDIT...: run the check itself with the tree
# EDITed from base; sets status, err, npm_log and cargo_log.
check() {
  name=$1
  npm_exit=$2
  path=$3
  shift 3
  edit "$@"
  rm -f "$scratch/npm.log" "$scratch/cargo.log"
  : > "$scratch/npm.log"
  : > "$scratch/cargo.log"
  err=$(cd "$ws" && env HIVE_VERIFY_BASE="$base" FAKE_NPM_EXIT="$npm_exit" \
    CARGO_TARGET_DIR="$scratch/target" PATH="$path" "$test_shell" "$script" 2>&1 > /dev/null)
  status=$?
  npm_log=$(cat "$scratch/npm.log")
  cargo_log=$(cat "$scratch/cargo.log")
}

name="a commit that breaks a site test is refused before cargo runs"
check "$name" 1 "$fake:$PATH" web/site/src/page.test.mjs
if [ "$status" -ne 0 ] && [ "$npm_log" = "--prefix web/site test" ] && [ -z "$cargo_log" ]; then
  case "$err" in
    *"the site's tests failed"*) ok "$name" ;;
    *) bad "$name" "stderr does not name the site's tests: [$err]" ;;
  esac
else
  bad "$name" "exit $status, npm [$npm_log], cargo [$cargo_log]"
fi

name="a site change whose tests pass goes on to cargo"
check "$name" 0 "$fake:$PATH" web/site/src/page.test.mjs
if [ "$npm_log" = "--prefix web/site test" ] && [ "$(printf '%s\n' "$cargo_log" | head -n 1)" = "fmt --all --check" ]; then
  ok "$name"
else
  bad "$name" "exit $status, npm [$npm_log], cargo [$cargo_log]"
fi

name="a commit without a site change runs no site tests"
check "$name" 1 "$fake:$PATH" docs/x.md
if [ -z "$npm_log" ] && [ "$(printf '%s\n' "$cargo_log" | head -n 1)" = "fmt --all --check" ]; then
  ok "$name"
else
  bad "$name" "exit $status, npm [$npm_log], cargo [$cargo_log]"
fi

name="a site change with no npm on PATH is refused, not waved through"
# Only the fake cargo goes first: the fake npm stays out of PATH too.
mkdir -p "$scratch/cargo-only"
ln -sf "$fake/cargo" "$scratch/cargo-only/cargo"
check "$name" 0 "$scratch/cargo-only:$no_npm" web/site/src/page.test.mjs
if [ "$status" -ne 0 ] && [ -z "$cargo_log" ]; then
  case "$err" in
    *"no npm on PATH"*) ok "$name" ;;
    *) bad "$name" "stderr does not say npm is missing: [$err]" ;;
  esac
else
  bad "$name" "exit $status, cargo [$cargo_log]"
fi

printf '\n%s passed, %s failed (the script ran under %s)\n' "$passed" "$failed" "$test_shell"
if [ "$failed" -ne 0 ]; then
  exit 1
fi
