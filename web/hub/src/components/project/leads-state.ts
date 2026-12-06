// The words and the rules of the Leads panel that need no browser to test
// (node --test loads this file as is: only type imports, no runtime ones).
//
// Some leads are seated on every project without being asked: the roles the
// lead.default_roles setting names, out of the box the self-improvement
// (RSI) lead and the test lead. The hub marks those roles (`default`) and
// lists the ones the runner's next pass seats here (`defaults_pending`).

import type { Lead, LeadGap, LeadRole, PendingLeadSeat } from "@/lib/api";

// The chip on a seated lead whose role every project gets, and its tooltip.
export const DEFAULT_CHIP = "Default";
export const DEFAULT_TIP = "Every project gets this lead. Settings, Limits, Lead agents says which leads are seated on every project.";

// The role words every project gets a lead for.
export function defaultRoles(roles: Pick<LeadRole, "role" | "default">[] | undefined): Set<string> {
  return new Set((roles ?? []).filter((r) => r.default).map((r) => r.role));
}

// "RSI lead", "RSI lead and Test lead", "A, B and C".
export function listWords(names: string[]): string {
  if (names.length <= 1) return names[0] ?? "";
  return names.slice(0, -1).join(", ") + " and " + names[names.length - 1];
}

// What the panel says about the default seats the runner has not made yet:
// a headline and one line under it. Null when there is none.
export function pendingWords(pending: Pick<PendingLeadSeat, "title">[] | undefined): { title: string; note: string } | null {
  const names = (pending ?? []).map((p) => p.title).filter(Boolean);
  if (!names.length) return null;
  const one = names.length === 1;
  return {
    title: "On " + (one ? "its" : "their") + " way: " + listWords(names),
    note:
      "Every project gets " +
      (one ? "this lead" : "these leads") +
      ". The runner seats " +
      (one ? "it" : "them") +
      " on its next pass and the first sitting starts then. You can pause or end " +
      (one ? "it" : names.length === 2 ? "either one" : "any of them") +
      " afterwards.",
  };
}

// The count beside the panel's title: who sits, what is on its way, what
// Hive suggests. Undefined when there is nothing to count.
export function leadsSummary(leads: Pick<Lead, "id">[], suggestions: Pick<LeadGap, "role">[], pending: Pick<PendingLeadSeat, "role">[] | undefined): string | undefined {
  const count = (n: number, one: string, many: string) => n + " " + (n === 1 ? one : many);
  const parts: string[] = [];
  if (leads.length) parts.push(count(leads.length, "lead", "leads") + " seated");
  if (pending?.length) parts.push(pending.length + " on " + (pending.length === 1 ? "its" : "their") + " way");
  if (suggestions.length) parts.push(leads.length || pending?.length ? count(suggestions.length, "suggestion", "suggestions") : count(suggestions.length, "suggested seat", "suggested seats"));
  return parts.length ? parts.join(", ") : undefined;
}
