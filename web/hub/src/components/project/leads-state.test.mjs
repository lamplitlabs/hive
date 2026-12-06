import assert from "node:assert/strict";
import { test } from "node:test";
import { defaultRoles, leadsSummary, listWords, pendingWords } from "./leads-state.ts";

test("the roles every project gets are the ones the hub marks", () => {
  const roles = [{ role: "rsi", default: true }, { role: "docs" }, { role: "tests", default: true }, { role: "quality", default: false }];
  assert.deepEqual([...defaultRoles(roles)], ["rsi", "tests"]);
  // An older hub sends no mark, and no list at all while loading.
  assert.equal(defaultRoles([{ role: "rsi" }]).size, 0);
  assert.equal(defaultRoles(undefined).size, 0);
});

test("names read as a sentence would list them", () => {
  assert.equal(listWords([]), "");
  assert.equal(listWords(["RSI lead"]), "RSI lead");
  assert.equal(listWords(["RSI lead", "Test lead"]), "RSI lead and Test lead");
  assert.equal(listWords(["A", "B", "C"]), "A, B and C");
});

test("default seats the runner has not made yet are said as on their way", () => {
  assert.equal(pendingWords(undefined), null);
  assert.equal(pendingWords([]), null);
  const two = pendingWords([{ title: "RSI lead" }, { title: "Test lead" }]);
  assert.equal(two.title, "On their way: RSI lead and Test lead");
  assert.equal(two.note, "Every project gets these leads. The runner seats them on its next pass and the first sitting starts then. You can pause or end either one afterwards.");
  const three = pendingWords([{ title: "RSI lead" }, { title: "Test lead" }, { title: "Code quality lead" }]);
  assert.equal(three.title, "On their way: RSI lead, Test lead and Code quality lead");
  assert.match(three.note, /You can pause or end any of them afterwards\.$/);
  const one = pendingWords([{ title: "Test lead" }]);
  assert.equal(one.title, "On its way: Test lead");
  assert.equal(one.note, "Every project gets this lead. The runner seats it on its next pass and the first sitting starts then. You can pause or end it afterwards.");
});

test("the panel's count says who sits, what is coming and what is suggested", () => {
  const lead = (id) => ({ id });
  const gap = (role) => ({ role });
  assert.equal(leadsSummary([], [], []), undefined);
  assert.equal(leadsSummary([], [], undefined), undefined);
  assert.equal(leadsSummary([lead("LEAD-001")], [], []), "1 lead seated");
  assert.equal(leadsSummary([lead("a"), lead("b"), lead("c")], [gap("quality")], []), "3 leads seated, 1 suggestion");
  assert.equal(leadsSummary([], [gap("docs"), gap("monitor")], undefined), "2 suggested seats");
  assert.equal(leadsSummary([], [], [gap("rsi"), gap("tests")]), "2 on their way");
  assert.equal(leadsSummary([lead("a")], [gap("docs")], [gap("tests")]), "1 lead seated, 1 on its way, 1 suggestion");
});
