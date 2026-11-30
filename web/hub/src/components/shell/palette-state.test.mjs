import test from "node:test";
import assert from "node:assert/strict";
import { PALETTE_FOUND, PALETTE_RECORDS, PALETTE_TASKS, paletteRecords, paletteTasks } from "./palette-state.ts";

const task = (n, project = "demo") => ({ id: "TASK-" + String(n).padStart(3, "0"), project });

test("the palette lists the open tasks in the hub's order, then what the hub found", () => {
  const open = [task(9), task(7)];
  assert.deepEqual(paletteTasks(open, undefined).map((t) => t.id), ["TASK-009", "TASK-007"]);
  // A finished task the hub found for the typed words follows the open ones;
  // one that is open already is not listed twice.
  const found = [task(7), task(2)];
  assert.deepEqual(paletteTasks(open, found).map((t) => t.id), ["TASK-009", "TASK-007", "TASK-002"]);
  assert.deepEqual(paletteTasks(undefined, undefined), []);
  // The same id in two projects is two tasks.
  assert.equal(paletteTasks([task(1, "a")], [task(1, "b")]).length, 2);
});

test("a found task is listed even when the open ones fill the list", () => {
  const open = Array.from({ length: PALETTE_TASKS + 5 }, (_, i) => task(500 - i));
  const past = open[PALETTE_TASKS + 2];
  const rows = paletteTasks(open, [past, task(1)]);
  assert.equal(rows.length, PALETTE_TASKS + 2);
  assert.deepEqual(rows.slice(-2).map((t) => t.id), [past.id, "TASK-001"]);
  const many = Array.from({ length: PALETTE_FOUND + 9 }, (_, i) => task(i + 1));
  assert.equal(paletteTasks([], many).length, PALETTE_FOUND);
});

test("the palette lists records newest change first, the ones holding the typed words ahead", () => {
  const rec = (id, title, updated_at, kind = "adr") => ({ id, title, project: "demo", kind, updated_at });
  const rows = [rec("ADR-001", "Use SQLite", "2026-09-01T00:00:00Z"), rec("ADR-900", "Ship weekly", "2026-11-01T00:00:00Z"), rec("PLAN-002", "Search rework", "2026-10-01T00:00:00Z", "plan")];
  assert.deepEqual(paletteRecords(rows, "").map((r) => r.id), ["ADR-900", "PLAN-002", "ADR-001"]);
  assert.deepEqual(paletteRecords(rows, " sqlite ").map((r) => r.id), ["ADR-001", "ADR-900", "PLAN-002"]);
  assert.deepEqual(paletteRecords(rows, "plan").map((r) => r.id), ["PLAN-002", "ADR-900", "ADR-001"]);
  assert.deepEqual(paletteRecords(undefined, "x"), []);
  // An old record is found past the cut once its words are typed.
  const old = rec("ADR-000", "The very first decision", "2020-01-01T00:00:00Z");
  const many = [...Array.from({ length: PALETTE_RECORDS + 10 }, (_, i) => rec("ADR-" + (100 + i), "Filler " + i, "2026-01-" + String((i % 28) + 1).padStart(2, "0") + "T00:00:00Z")), old];
  assert.equal(paletteRecords(many, "").some((r) => r.id === "ADR-000"), false);
  assert.equal(paletteRecords(many, "very first")[0].id, "ADR-000");
  assert.equal(paletteRecords(many, "very first").length, PALETTE_RECORDS);
  // A record without updated_at goes by its date.
  assert.deepEqual(paletteRecords([{ id: "A", title: "a", project: "p", kind: "adr", date: "2026-01-01" }, { id: "B", title: "b", project: "p", kind: "adr", date: "2026-02-01" }], "").map((r) => r.id), ["B", "A"]);
});
