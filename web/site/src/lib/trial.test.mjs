import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync, writeFileSync, mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { spawnSync } from 'node:child_process';

test('the fork walkthrough reproduces both failures and a fix can pass without changing its tests', (t) => {
  const guide = readFileSync(new URL('../../../../docs/how-to/try-on-a-fork.md', import.meta.url), 'utf8');
  const cwd = mkdtempSync(join(tmpdir(), 'hive-import-'));
  t.after(() => rmSync(cwd, { recursive: true, force: true }));
  for (const name of ['import.mjs', 'import.test.mjs']) {
    const source = guide.split(`cat > ${name} <<'JS'\n`)[1]?.split('\nJS\n')[0];
    assert.ok(source, `missing ${name}`);
    writeFileSync(join(cwd, name), source);
  }
  const run = () => spawnSync(process.execPath, ['--test', '--test-reporter=tap', 'import.test.mjs'], {
    cwd, encoding: 'utf8', env: { ...process.env, NODE_TEST_CONTEXT: undefined },
  });
  const before = run();
  assert.equal(before.status, 1, before.stderr);
  assert.match(before.stdout, /# fail 2\b/);
  writeFileSync(join(cwd, 'import.mjs'), `export function names(text) {
    return text.split('\\n').flatMap((row, i) => {
      if (!row.trim()) return [];
      if (!/^[A-Za-z]+$/.test(row)) throw Error('Invalid row ' + (i + 1));
      return [row];
    });
  }`);
  const after = run();
  assert.equal(after.status, 0, after.stdout + after.stderr);
  assert.match(after.stdout, /# pass 2\b/);
});
