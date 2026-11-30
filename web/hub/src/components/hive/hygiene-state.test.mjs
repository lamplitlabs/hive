import assert from "node:assert/strict";
import { register } from "node:module";
import { test } from "node:test";

// hygiene-state.ts imports lib/format extensionless, the way Next resolves
// it; the hub's test loader resolves that for node.
register("../project/tsx-test-loader.mjs", import.meta.url);

const { agentRuns, agentsText, messyAgents, stuckLeftovers } = await import("./hygiene-state.ts");

const aurora = { agent: "aurora", runs: 14, last_at: "2026-09-11T08:41:10Z", left: 2, removed: 1, bytes: 4096 };

test("agents: the hub's totals count the tidy agents it no longer lists", () => {
  const h = { agents: [aurora], agent_runs: 31, agent_count: 3, agent_days: 30 };
  assert.equal(agentRuns(h), 31);
  assert.deepEqual(messyAgents(h), [aurora]);
  assert.equal(stuckLeftovers(h), 1);
  assert.equal(agentsText(h), "31 runs ended in the last 30 days. aurora left 2 worktrees behind (the runner removed 1, 4 KB).");
});

test("agents: every agent tidy reads as such, with the runs still counted", () => {
  const h = { agents: [], agent_runs: 17, agent_count: 4, agent_days: 30 };
  assert.equal(agentsText(h), "17 runs ended in the last 30 days. Every agent cleaned up after itself.");
  assert.equal(stuckLeftovers(h), 0);
});

test("agents: no run at all, and an older hub that lists every agent", () => {
  assert.equal(agentsText({ agents: [], agent_runs: 0, agent_days: 30 }), "No run has ended in the last 30 days.");
  const old = { agents: [aurora, { ...aurora, agent: "borealis", runs: 11, left: 0, removed: 0, bytes: 0 }], agent_days: 30 };
  assert.equal(agentRuns(old), 25);
  assert.deepEqual(messyAgents(old).map((a) => a.agent), ["aurora"]);
});
