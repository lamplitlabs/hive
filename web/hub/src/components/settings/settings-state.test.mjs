import { test } from "node:test";
import assert from "node:assert/strict";
import { choiceWords, contextChip, groupIcon, HARNESS_TOGGLES, modelFamily, settingsNamed } from "./settings-state.ts";

test("groupIcon names a lucide icon per settings group", () => {
  assert.equal(groupIcon("general"), "Settings2");
  assert.equal(groupIcon("appearance"), "Palette");
  assert.equal(groupIcon("harness"), "Cpu");
  assert.equal(groupIcon("daemon"), "Play");
  assert.equal(groupIcon("notify"), "Bell");
  assert.equal(groupIcon("credential"), "KeyRound");
  assert.equal(groupIcon("compute"), "Cloud");
  assert.equal(groupIcon("git"), "GitBranch");
  assert.equal(groupIcon("stop"), "ShieldAlert");
  assert.equal(groupIcon("computer"), "MousePointerClick");
  assert.equal(groupIcon("nonsense"), "SlidersHorizontal");
});

test("modelFamily reads the family word out of a model id", () => {
  assert.equal(modelFamily("claude-opus-5-5"), "Opus");
  assert.equal(modelFamily("claude-sonnet-5-5"), "Sonnet");
  assert.equal(modelFamily("claude-haiku-4"), "Haiku");
  assert.equal(modelFamily("gpt-5.1"), "GPT");
  assert.equal(modelFamily("o3-mini"), "GPT");
  assert.equal(modelFamily("gemini-3-pro"), "Gemini");
  assert.equal(modelFamily("llama4:16x17b"), "Llama");
  assert.equal(modelFamily("qwen3-coder:30b"), "Other");
  assert.equal(modelFamily(""), "Other");
  assert.equal(modelFamily(undefined), "Other");
});

test("contextChip shortens tokens to k or M", () => {
  assert.equal(contextChip(200000), "200k");
  assert.equal(contextChip(1000000), "1M");
  assert.equal(contextChip(262144), "262k");
  assert.equal(contextChip(128000), "128k");
  assert.equal(contextChip(1500000), "1.5M");
  assert.equal(contextChip(0), "");
  assert.equal(contextChip(undefined), "");
  assert.equal(contextChip(null), "");
});

test("owner.mode's choices read as a person would pick them", () => {
  assert.deepEqual(choiceWords("owner.mode"), { last: "Where I left off", code: "Code", work: "Work" });
  // Every value the catalogue allows has words.
  for (const v of ["last", "code", "work"]) assert.ok(choiceWords("owner.mode")[v]);
  assert.equal(choiceWords("owner.name"), undefined, "a setting without words of its own shows the catalogue's");
});

test("the Harness card's switches hold work.learn right after the memory switch", () => {
  const at = HARNESS_TOGGLES.indexOf("work.learn");
  assert.ok(at > 0);
  assert.equal(HARNESS_TOGGLES[at - 1], "harness.memory");
  assert.equal(new Set(HARNESS_TOGGLES).size, HARNESS_TOGGLES.length);
  assert.ok(HARNESS_TOGGLES.includes("harness.teach"));
  // A session's shared browser is one of the tools an agent may use.
  assert.ok(HARNESS_TOGGLES.includes("harness.browser"));
});

test("a switch shows from whichever list carries it, the card's own first", () => {
  const harness = [
    { name: "harness.memory", value: "on" },
    { name: "harness.teach", value: "off" },
  ];
  const catalogue = [
    { name: "harness.memory", value: "off" },
    { name: "work.learn", value: "on" },
    { name: "owner.mode", value: "last" },
  ];
  assert.deepEqual(
    settingsNamed(["harness.memory", "work.learn", "harness.teach"], harness, catalogue),
    [
      { name: "harness.memory", value: "on" },
      { name: "work.learn", value: "on" },
      { name: "harness.teach", value: "off" },
    ],
    "in the order asked for; the first list wins",
  );
  // The catalogue is still loading, or the hub is older and has no work.learn.
  assert.deepEqual(settingsNamed(["harness.memory", "work.learn"], harness, undefined).map((s) => s.name), ["harness.memory"]);
  assert.deepEqual(settingsNamed(["work.learn"], undefined, null), []);
  assert.deepEqual(settingsNamed(HARNESS_TOGGLES, harness, catalogue).map((s) => s.name), ["harness.memory", "work.learn", "harness.teach"]);
});
