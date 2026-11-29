import assert from "node:assert/strict";
import { test } from "node:test";
import { stripHidden } from "./strip-more-state.ts";

const box = { left: 16, right: 374 };

test("stripHidden counts the tabs past the right edge", () => {
  // The project tabs on a 390 px phone: five show, the last two are out of sight.
  const items = [
    { left: 16, right: 120 },
    { left: 120, right: 220 },
    { left: 220, right: 300 },
    { left: 300, right: 370 },
    { left: 370, right: 480 },
    { left: 480, right: 610 },
    { left: 610, right: 700 },
  ];
  assert.deepEqual(stripHidden(box, items), { before: 0, after: 3 });
});

test("stripHidden counts both sides once the strip has scrolled", () => {
  const items = [
    { left: -200, right: -100 },
    { left: -100, right: 10 },
    { left: 10, right: 200 },
    { left: 200, right: 390 },
  ];
  assert.deepEqual(stripHidden(box, items), { before: 2, after: 1 });
});

test("stripHidden lets a tab lose its padding to the edge without counting it", () => {
  assert.deepEqual(stripHidden(box, [{ left: 8, right: 100 }, { left: 300, right: 384 }]), { before: 0, after: 0 });
});

test("stripHidden finds nothing in a strip that fits or is empty", () => {
  assert.deepEqual(stripHidden(box, [{ left: 20, right: 100 }]), { before: 0, after: 0 });
  assert.deepEqual(stripHidden(box, []), { before: 0, after: 0 });
  assert.deepEqual(stripHidden(box, [{ left: 500, right: 500 }]), { before: 0, after: 0 });
});
