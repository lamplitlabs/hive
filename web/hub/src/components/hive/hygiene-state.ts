// The Cleanup panel's words about agents, kept apart from the component so
// node --test can check them. GET /hygiene lists only the agents that left
// something behind (TASK-207: listing every agent made the payload 246 KB for
// the few rows the panel names); `agent_runs` and `agent_count` count every
// run that ended in the window, tidy or not. An older hub without the totals
// still sends every agent, so the sums fall back to the list.
import { num, plural, sizeText } from "../../lib/format";
import type { AgentHygiene } from "../../lib/api";

export interface AgentsInput {
  agents: AgentHygiene[];
  agent_days: number;
  agent_runs?: number;
  agent_count?: number;
}

// The agents that left something behind, most first as the hub sends them.
export function messyAgents(h: AgentsInput): AgentHygiene[] {
  return h.agents.filter((a) => a.left > 0);
}

// How many runs ended in the window: the hub's total, else the list's sum.
export function agentRuns(h: AgentsInput): number {
  return typeof h.agent_runs === "number" ? h.agent_runs : h.agents.reduce((n, a) => n + a.runs, 0);
}

// The leftovers the runner could not remove.
export function stuckLeftovers(h: AgentsInput): number {
  return messyAgents(h).reduce((n, a) => n + Math.max(0, a.left - a.removed), 0);
}

// "31 runs ended in the last 30 days. aurora left 2 worktrees behind (…)."
export function agentsText(h: AgentsInput): string {
  const runs = agentRuns(h);
  const days = plural(h.agent_days, "day");
  if (!runs) return "No run has ended in the last " + days + ".";
  const messy = messyAgents(h);
  return (
    plural(runs, "run") +
    " ended in the last " +
    days +
    ". " +
    (messy.length ? messy.map((a) => a.agent + " left " + plural(a.left, "worktree") + " behind" + (a.removed ? " (the runner removed " + num(a.removed) + (a.bytes ? ", " + sizeText(a.bytes) : "") + ")" : "")).join("; ") + "." : "Every agent cleaned up after itself.")
  );
}
