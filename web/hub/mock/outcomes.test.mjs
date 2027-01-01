import assert from "node:assert/strict";
import { test } from "node:test";
import { sampleOutcomes, updateOutcome } from "./outcomes.mjs";
import checkout from "./api/tasks/TASK-005.json" with { type: "json" };

test("edit invalidates old evidence, rejects stale edits and resumes a blocked verification only once", () => {
  const items = sampleOutcomes([{ ...checkout.task, _detail: checkout }], [], Date.now());
  const [item] = items;
  assert.equal(item.number, 228);
  assert.equal(item.state, "blocked");
  assert.ok(item.evidence[0]);
  const at = new Date().toISOString();
  const edit = { id: item.id, revision: item.revision, action: "edit", checks: ["Checkout shows tomorrow."] };
  assert.equal(updateOutcome(items, edit, at), true);
  assert.deepEqual(item.evidence, [""]);
  assert.equal(updateOutcome(items, edit, at), false);
  const resume = () => updateOutcome(items, { id: item.id, revision: item.revision, action: "resume" }, at);
  assert.equal(resume(), true);
  assert.equal(item.state, "verifying");
  assert.equal(resume(), false);
});
