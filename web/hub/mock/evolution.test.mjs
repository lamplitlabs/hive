import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { test } from "node:test";
import { archivePage, archiveView, ARCHIVE_PAGE } from "./evolution.mjs";

const fixture = JSON.parse(await readFile(new URL("./api/projects/demo-app/evolution.json", import.meta.url), "utf8"));
const all = fixture.archive.rows;

test("the mock evolution payload carries the newest page and counts every row", () => {
  assert.ok(all.length > ARCHIVE_PAGE, "the fixture has more than one page");
  const v = archiveView(fixture.archive);
  assert.equal(v.rows.length, ARCHIVE_PAGE);
  assert.equal(v.total, all.length);
  assert.equal(v.baselines, 1);
  assert.equal(v.kept, all.filter((r) => r.hypothesis !== "baseline" && r.kept === 1).length);
  assert.equal(v.baseline.hypothesis, "baseline");
  const at = v.rows.map((r) => r.at);
  assert.deepEqual(at, [...at].sort().reverse(), "newest first");
  assert.equal(v.next_before, v.rows.at(-1).at + "|" + v.rows.at(-1).id);
});

test("older pages walk the rest without a row twice, and a bad cursor is refused", () => {
  const seen = new Set();
  let before = "";
  for (;;) {
    const p = archivePage(all, before, 10);
    for (const r of p.rows) {
      assert.ok(!seen.has(r.id), r.id);
      seen.add(r.id);
    }
    if (!p.next_before) break;
    before = p.next_before;
  }
  assert.equal(seen.size, all.length);
  assert.equal(archivePage(all, "nocursor"), null);
  assert.deepEqual(archiveView({ rows: [] }), { rows: [], total: 0, baselines: 0, kept: 0, baseline: null });
});
