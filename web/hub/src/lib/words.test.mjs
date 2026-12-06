import assert from "node:assert/strict";
import { test } from "node:test";
import { agentName } from "./words.ts";

test("role leads read as their role, project leads as the project's lead", () => {
  assert.equal(agentName("demo-app-lead-security"), "Security lead");
  assert.equal(agentName("demo-app-lead-rsi"), "Self-improvement lead");
  assert.equal(agentName("demo-app-lead-quality"), "Code quality lead");
  // A seat from before the rename keeps its agent name and reads the same.
  assert.equal(agentName("demo-app-lead-tidy"), "Code quality lead");
  assert.equal(agentName("demo-app-lead-perf", "demo-app"), "Performance lead");
  assert.equal(agentName("demo-app-lead-release-notes"), "Release notes lead");
  assert.equal(agentName("demo-app-lead-security", "demo-lib"), "Security lead of demo-app");
  assert.equal(agentName("demo-app-lead"), "demo-app lead");
  assert.equal(agentName("demo-app-lead", "demo-app"), "Project lead");
});

test("workers read as their model and number; codenames, you and the runner as people say them", () => {
  assert.equal(agentName("fable-worker-1"), "Fable worker 1");
  assert.equal(agentName("hub-worker"), "Hub worker");
  assert.equal(agentName("cinder"), "cinder");
  assert.equal(agentName("human"), "You");
  assert.equal(agentName("daemon"), "The runner");
  assert.equal(agentName(""), "");
  assert.equal(agentName(undefined), "");
});

test("a failed load reads one way everywhere (TASK-176)", async () => {
  const { loadFailed } = await import("./words.ts");
  assert.equal(loadFailed("HTTP 502", "task list"), "The task list didn't load (HTTP 502). Check that Hive is running, then try again.");
  assert.equal(loadFailed("timed out."), "This didn't load (timed out). Check that Hive is running, then try again.");
  assert.equal(loadFailed("", "session list"), "The session list didn't load. Check that Hive is running, then try again.");
});
