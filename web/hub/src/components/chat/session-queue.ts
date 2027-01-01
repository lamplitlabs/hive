// The queue shows a task or session family once, even if a child is asking.
// Decisions in the review strip are a separate fleet-wide feed, not a row count.
import type { ChatTask, Conversation } from "@/lib/api";
import { sessionState } from "./session-state";
import { entryGroup, entryId, listEntries, taskMood, type ListEntry } from "./task-groups";
import { matchesOutcome, results, type Outcome } from "./outcomes";

export const QUEUE_VIEWS = {
  overview: "Overview",
  active: "In progress",
  done: "Done",
  archived: "Archived",
} as const;
export type QueueView = keyof typeof QUEUE_VIEWS;
type Entry = ListEntry<Conversation>;
type Bucket = "you" | Exclude<QueueView, "overview">;

function bucketOf(entry: Entry, outcome?: Outcome): Bucket {
  const group = entryGroup(entry);
  if (group === "archived") return "archived";
  if (group === "needs_review") return "you";
  if (entry.kind === "task") {
    if (taskMood(entry.task).tone === "wait") return "you";
  } else {
    const { c, children } = entry.family;
    const states = [sessionState(c, children), ...children.map((k) => sessionState(k))];
    if (states.some((state) => state === "asks" || state === "stopped")) return "you";
  }
  if (outcome) {
    if (results[outcome.state].tone === "wait") return "you";
    if (results[outcome.state].tone === "run" || outcome.state === "unknown") return "active";
  }
  return group === "finished" ? "done" : "active";
}

function searchable(entry: Entry): string {
  if (entry.kind === "task") {
    const { title, id, project } = entry.task;
    return [title, id, project].join(" ");
  }
  const { c, children } = entry.family;
  return [c.title, c.project, c.folder, ...children.map((k) => k.title)].join(" ");
}

// Keep the list's most-recent-first order within each bucket. Search on
// Overview includes completed work too. Archives are fetched only on request.
export function sessionQueue(rows: Conversation[], tasks: ChatTask[], query: string, outcomes?: ReadonlyMap<string, Outcome>) {
  const groups: Record<Bucket, Entry[]> = { you: [], active: [], done: [], archived: [] };
  const term = query.trim().toLowerCase();
  // Partition before grouping. An archived child of a live session must be
  // independently findable, not absorbed by a family on another tab.
  const current: Conversation[] = [];
  const archived: Conversation[] = [];
  for (const row of rows) {
    ((row.live?.status || row.status) === "archived" ? archived : current).push(row);
  }
  for (const entry of listEntries(current, tasks)) {
    const outcome = outcomes?.get(entryId(entry));
    if (term && !searchable(entry).toLowerCase().includes(term) && !(outcome && matchesOutcome(outcome, term))) continue;
    groups[bucketOf(entry, outcome)].push(entry);
  }
  for (const entry of listEntries(archived, [])) {
    if (!term || searchable(entry).toLowerCase().includes(term)) groups.archived.push(entry);
  }
  return groups;
}
