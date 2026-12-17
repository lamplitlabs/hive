import assert from "node:assert/strict";
import { test } from "node:test";
import { itemDraft, webLink } from "./items-state.ts";

const job = { title: "Writer", detail: "", url: "", done: false, status: "new" };
const other = { ...job, status: "applied" };
const list = { id: "a", revision: 2, updated_at: "now", title: "Jobs", kind: "tracker", html: "", items: [job, other] };
const target = { id: list.id, revision: list.revision, index: 1 };

test("editing or removing a filtered job uses its original position and only sends draft fields", () => {
  const changed = { ...other, status: "offer" };
  assert.deepEqual(itemDraft(list, target, changed), { title: "Jobs", kind: "tracker", html: "", items: [job, changed] });
  assert.deepEqual(itemDraft(list, target, null).items, [job]);
  assert.deepEqual(list.items, [job, other]);
});

test("a dialog for a previous revision or another list cannot edit, remove or append", () => {
  for (const latest of [{ ...list, revision: 3, items: [other, job] }, { ...list, id: "b" }]) {
    assert.equal(itemDraft(latest, target, job), null);
    assert.equal(itemDraft(latest, target, null), null);
    assert.equal(itemDraft(latest, { ...target, index: null }, job), null);
  }
});

test("checklist steps can be added up to 500 and still toggled at the limit", () => {
  const checklist = { ...list, kind: "checklist", items: Array(499).fill(job) };
  const add = { ...target, index: null };
  const full = { ...checklist, ...itemDraft(checklist, add, job) };
  assert.equal(full.items.length, 500);
  assert.equal(itemDraft(full, add, job), null);
  assert.equal(itemDraft(full, target, { ...job, done: true }).items[1].done, true);
  assert.equal(full.items[1].done, false);
});

test("links need HTTP or HTTPS and a valid host", () => {
  for (const link of ["https://example.org/?id=1", "http://localhost:3000/a@b"]) assert.equal(webLink(link), true);
  for (const link of ["", "/path", "javascript:void(0)", "http:///path", "https://host\\path", "https://a@host", "https://bad host"]) assert.equal(webLink(link), false);
});
