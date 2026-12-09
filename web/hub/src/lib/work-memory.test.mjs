import assert from "node:assert/strict";
import { test } from "node:test";
import { WORK_MEMORY_KEY, awayWords, pickUpLine, projectOfKey, rememberedOf, rememberedWhere } from "./work-memory.ts";

const NOW = Date.parse("2026-12-09T15:00:00Z");
const ago = (days) => new Date(NOW - days * 86_400_000).toISOString();

test("a note that kept a fact is told from any other note", () => {
  assert.equal(rememberedOf(null), null);
  assert.equal(rememberedOf({}), null);
  assert.equal(rememberedOf({ remembered: "yes" }), null);
  assert.equal(rememberedOf({ remembered: { text: "no key" } }), null);
  assert.deepEqual(rememberedOf({ remembered: { key: "work-project-wp-002", scope: "project", text: " One page. " } }), { key: "work-project-wp-002", scope: "project", text: "One page." });
  assert.deepEqual(rememberedOf({ remembered: { key: "work-sessions", scope: "work", text: "Dates as 9.12.2026" } }), { key: "work-sessions", scope: "work", text: "Dates as 9.12.2026" });
  assert.equal(rememberedOf({ remembered: { key: "work-sessions", scope: "odd" } })?.scope, "project", "an unknown scope reads as the project's");
});

test("a memory key names its Work project", () => {
  assert.equal(projectOfKey("work-project-wp-001"), "WP-001");
  assert.equal(projectOfKey(" Work-Project-WP-012 "), "WP-012");
  assert.equal(projectOfKey("work-sessions"), "");
  assert.equal(projectOfKey("user"), "");
  assert.equal(WORK_MEMORY_KEY, "work-sessions");
});

test("the link under a kept fact says whom it was kept for", () => {
  const projects = [{ id: "WP-002", name: "Board pack Q3" }];
  const r = (key, scope = "project") => ({ key, scope, text: "x" });
  assert.equal(rememberedWhere(r("work-project-wp-002"), projects), "Kept for Board pack Q3");
  assert.equal(rememberedWhere(r("work-project-wp-009"), projects), "Kept for this project", "a project that is gone, or not loaded yet");
  assert.equal(rememberedWhere(r("work-sessions", "work"), projects), "Kept for every Work session");
  assert.equal(rememberedWhere(r("user"), projects), "Kept in memory");
});

test("a session left for a while says how long, and that it is still open", () => {
  assert.equal(awayWords(ago(0), NOW), "");
  assert.equal(awayWords(ago(13), NOW), "", "two weeks is not worth a line");
  assert.equal(awayWords(ago(14), NOW), "2 weeks");
  assert.equal(awayWords(ago(45), NOW), "6 weeks");
  assert.equal(awayWords(ago(60), NOW), "2 months");
  assert.equal(awayWords(ago(190), NOW), "6 months");
  assert.equal(awayWords(ago(364), NOW), "12 months");
  assert.equal(awayWords(ago(400), NOW), "over a year");
  assert.equal(awayWords(ago(800), NOW), "over 2 years");
  assert.equal(awayWords("", NOW), "");
  assert.equal(awayWords(null, NOW), "");
  assert.equal(pickUpLine(ago(3), NOW), "");
  assert.equal(pickUpLine(ago(190), NOW), "You left this 6 months ago. It is still open: write, and the agent carries on with everything said here.");
});
