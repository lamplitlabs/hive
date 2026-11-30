import assert from "node:assert/strict";
import { register } from "node:module";
import { test } from "node:test";

// The Experiments so far panel (TASK-207): the tallies come from the hub's
// counts of every archive row, the rows from the newest page plus the older
// pages read so far.
register("./tsx-test-loader.mjs", import.meta.url);

const { archivePagePath, archiveRows, archiveShown, archiveTally } = await import("./evolution-state.ts");

const row = (id, at, extra = {}) => ({ id, project: "demo", hypothesis: "try " + id, at, kept: 0, variant_score: 0.5, baseline_score: 0.4, ...extra });
const BASE = row("b", "2026-01-01T00:00:00Z", { hypothesis: "baseline", variant_score: 0.25 });

test("the tallies count every row, not the page", () => {
  const t = archiveTally({ rows: [row("x", "2026-02-01T00:00:00Z", { kept: 1 })], total: 120, baselines: 4, kept: 17, baseline: BASE, next_before: "2026-02-01T00:00:00Z|x" });
  assert.equal(t.experiments, 116);
  assert.equal(t.kept, 17);
  assert.equal(t.line, "116 experiments, 17 kept, starting score 0.25");
});

test("an older hub without counts is tallied from its rows", () => {
  const t = archiveTally({ rows: [row("x", "2026-02-01T00:00:00Z", { kept: true }), row("y", "2026-02-02T00:00:00Z"), BASE] });
  assert.equal(t.line, "2 experiments, 1 kept, starting score 0.25");
  assert.equal(archiveTally(undefined).line, "0 experiments");
});

test("older pages append without a row twice and the line says how many show", () => {
  const first = [row("c", "3"), row("b", "2")];
  const older = [row("b", "2"), row("a", "1")];
  assert.deepEqual(archiveRows(first, older).map((r) => r.id), ["c", "b", "a"]);
  assert.equal(archiveShown(30, 120), "30 of 120 shown, newest first.");
  assert.equal(archiveShown(12, 12), "");
  assert.equal(archiveShown(12, undefined), "");
  assert.equal(archivePagePath("demo app", "2026-02-01T00:00:00Z|EVO-1"), "projects/demo%20app/evolution/archive?before=2026-02-01T00%3A00%3A00Z%7CEVO-1");
});
