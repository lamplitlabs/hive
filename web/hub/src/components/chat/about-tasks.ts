// What the lead chat knows of the tasks its messages are about. The hub
// names them with the messages (`tasks` of GET /messages: id, title and
// status), so the chat titles each part and knows whether it still takes an
// answer without the project's task list, which holds every task ever
// finished. A task loaded whole (the open ones, the one a page shows) wins:
// it is the fresher read. Kept apart from the pane so the rules can be
// tested without a browser.

import type { MessageTask, Task } from "@/lib/api";

export type AboutTask = Pick<Task, "id" | "title" | "status">;

export function aboutTasks(named: readonly MessageTask[] | undefined, loaded: readonly (Task | undefined)[]): Map<string, AboutTask> {
  const out = new Map<string, AboutTask>();
  for (const t of named ?? []) out.set(t.id, t);
  for (const t of loaded) if (t) out.set(t.id, t);
  return out;
}

// Choices stay live while the task can still take the answer. Without the
// task at hand (an older hub names none) the answer is still offered: the
// lead asked, and a reply never hurts.
export const takesAnswer = (t?: Pick<Task, "status">) => !t || (t.status !== "done" && t.status !== "cancelled");

// What a session can be about: the open tasks in the hub's order, and the
// one picked even when it has finished since. Finished tasks do not fill
// the list.
export function pickableTasks(open: readonly Task[], about: ReadonlyMap<string, AboutTask>, picked: string | null | undefined): AboutTask[] {
  const rows: AboutTask[] = open.filter((t) => takesAnswer(t));
  if (!picked || rows.some((t) => t.id === picked)) return rows;
  const t = about.get(picked);
  return t ? [...rows, t] : rows;
}
