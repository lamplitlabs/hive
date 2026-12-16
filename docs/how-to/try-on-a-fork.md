# Try a real task on a fork

Give Hive a broken importer. One agent changes the code, another checks the
pull request, and **you decide whether to merge**. The example uses Node.js
without dependencies. You will push two small files to a disposable GitHub
fork, not to the original project.

## 1. Check the setup

Use a fresh [Hive installation](install.md) with a [model connected](first-project.md).
You need Node.js 22 or newer, Git, the GitHub CLI and a GitHub account that can
push without a prompt. Model use may cost money. Hive coordinates work locally,
but your provider can receive code and GitHub will see the fork. Agents run as
your user in throwaway checkouts, not an operating-system sandbox. Use no private
material and review the checkout before starting.

```sh
node --version
gh auth status
hive settings get review.merge
hive settings set review.merge ask
```

Note the previous setting. **This changes merge policy for the whole Hive
installation.** Use a separate test installation if you already run other
projects. The reviewer will report its findings and wait for your decision.

## 2. Prepare the fork

[Create a fork of octocat/Hello-World](https://github.com/octocat/Hello-World/fork)
in your account. Name the new fork `hive-import-trial`. Clone **your** fork,
substituting your GitHub login for `YOUR-LOGIN`:

```sh
git clone https://github.com/YOUR-LOGIN/hive-import-trial.git
cd hive-import-trial
git remote -v
```

Both `origin` lines must name your fork. Stop if the folder has unexpected
files or the remote points to `octocat`. Add this deliberately broken importer
and its test in the new checkout:

```sh
cat > import.mjs <<'JS'
export function names(text) {
  return text.split('\n').map((row, index) => {
    if (!/^[A-Za-z]+$/.test(row)) throw Error(`Invalid row ${index + 1}`);
    return row;
  });
}
JS
cat > import.test.mjs <<'JS'
import test from 'node:test';
import assert from 'node:assert/strict';
import { names } from './import.mjs';

test('skip empty and whitespace-only lines', () => {
  assert.deepEqual(names('Ada\n   \nGrace\n'), ['Ada', 'Grace']);
});
test('report the original line number for a malformed name', () => {
  assert.throws(() => names('Ada\n\n42'), /Invalid row 3/);
});
JS
node --test import.test.mjs
```

Expect **two failures**. Commit this starting point to your fork so that the
runner can reproduce the issue. If the push fails or prompts for a password,
[set up unattended delivery](pull-requests.md) before continuing.

```sh
git add import.mjs import.test.mjs
git commit -m 'Reproduce blank-line import errors'
git push origin HEAD
```

## 3. Give Hive the task

In [Add project](first-project.md), choose **A folder I have**, select the
`hive-import-trial` checkout and enter `node --test import.test.mjs` as the
**Test command**. Start the runner. Check that Hive sees the GitHub upstream;
without one, work can land locally without a reviewed pull request.

[Give the project a task](tasks.md) with this brief:

```text
Fix blank lines in import.mjs. Change only the importer. Keep both tests intact.
Proof:
- Empty and whitespace-only rows are skipped without changing the order.
- Invalid nonblank rows still report the original one-based line number.
- node --test import.test.mjs passes both tests.
```

## 4. See what passed

Open the [pull request and review](pull-requests.md). Check that the target
is your fork, only `import.mjs` changed, and the reviewer ran the test command
on the latest commit. A patch that filters the input *before* numbering the
lines gets the error location wrong. If the evidence is missing, ask for
changes. Otherwise merge when you are ready. After the merge:

```sh
git pull --ff-only
node --test import.test.mjs
```

Expect **two passes**. Before your next task, restore your previous merge
policy if you changed it (for example `hive settings set review.merge auto`
only if it was previously `auto`).

For a real example of Hive improving its own code, see [PR #528](https://github.com/lamplitlabs/hive/pull/528).
It replaced a panic on a failed board read with a warning and added a regression
test. Its two score gains were measurements on that project's fixtures, not
predictions about your fork. The [self-improvement loop](self-improvement-loop.md)
is optional and is off by default.
