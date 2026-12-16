import assert from "node:assert/strict";
import { register } from "node:module";
import { test } from "node:test";

register("../project/tsx-test-loader.mjs", import.meta.url);
const { resourceWarnings, sweepSummary } = await import("./hive-footer-state.ts");
const healthy = { storage_low: false, memory_low: false, storage_free_mb: 8000, memory_free_mb: 820 };

test("the footer stays quiet without readings or a low signal", () => {
  assert.deepEqual(resourceWarnings(), []);
  assert.deepEqual(resourceWarnings(healthy), []);
});

test("only low resources show, in disk then memory order, including a full disk", () => {
  const storage = { label: "Storage low", value: "7.8 GiB free" };
  const memory = { label: "Memory low", value: "820 MiB free" };
  assert.deepEqual(resourceWarnings({ ...healthy, storage_low: true }), [storage]);
  assert.deepEqual(resourceWarnings({ ...healthy, memory_low: true }), [memory]);
  assert.deepEqual(resourceWarnings({ ...healthy, storage_low: true, memory_low: true }), [storage, memory]);
  assert.equal(resourceWarnings({ ...healthy, storage_low: true, storage_free_mb: 0 })[0].value, "0 MiB free");
  assert.deepEqual(resourceWarnings({ ...healthy, memory_low: true, memory_free_mb: null }), [{ ...memory, value: "" }]);
});

test("sweep distinguishes no work, counted removals and partial errors", () => {
  const empty = { removed: {}, held: { branch: 1 }, bytes: 0, errors: 0 };
  assert.equal(sweepSummary(empty), "Nothing to sweep.");
  const note = { ...empty, removed: { scratch: 2, clone: 1 }, bytes: 2097152 };
  assert.equal(sweepSummary(note), "Removed 3 items. Freed 2.0 MB.");
  assert.match(sweepSummary({ ...note, errors: 1 }), /1 error during cleanup/);
  assert.equal(sweepSummary({ ...empty, errors: 2 }), "No files removed. 2 errors during cleanup.");
});
