"use client";

// Finished tasks, loaded only when asked for (tasks-state.ts finishedScope):
// the hub lists them newest first a page at a time, and Show older adds the
// next page under the ones on screen. Shared by the Tasks page and a
// project's Tasks tab.

import { useCallback, useMemo, useState } from "react";
import { Button } from "@/components/ui/button";
import { ErrorNotice, SkeletonRows } from "@/components/hive/panel";
import { api, errorText, tasksPath, type Task, type TasksPayload } from "@/lib/api";
import { useApi } from "@/lib/use-api";
import { useDebounced } from "@/lib/use-debounced";
import { cn } from "@/lib/utils";
import { matchesText, mergePages, shownLine, type FinishedScope } from "./tasks-state";

export interface Finished {
  // Whether the view asked for finished tasks at all.
  asked: boolean;
  // The ones loaded so far, newest first, narrowed to the words typed.
  rows: Task[];
  // How many the hub holds for this project, scope and search.
  total: number;
  hasMore: boolean;
  // The first page is on its way and there is nothing to show yet.
  loading: boolean;
  // The rows answer the words typed: false while a search is on its way and
  // the rows of the answer before stand in, narrowed.
  fresh: boolean;
  error: string;
  reload: () => void;
  older: { loading: boolean; error: string; show: () => void };
}

interface Older {
  key: string;
  pages: TasksPayload[];
  loading: boolean;
  error: string;
}

const NO_OLDER: Older = { key: "", pages: [], loading: false, error: "" };
const NO_ROWS: Task[] = [];

// The finished tasks of `project` ("" for every project) in `scope`, or
// nothing while `scope` is null. `text` is the page's search: the hub looks
// for it once the typing pauses, and the rows already here narrow to it at
// once. `limit` is the size of a page.
export function useFinishedTasks({ project, scope, text = "", limit }: { project: string; scope: FinishedScope | null; text?: string; limit: number }): Finished {
  const typed = text.trim();
  const paused = useDebounced(typed, 250);
  const words = typed ? paused : "";
  // No request while the words are still being typed: the page keeps what
  // it has, narrowed, and asks once.
  const path = scope && words === typed ? tasksPath({ project, status: scope, q: words, limit }) : null;
  const first = useApi<TasksPayload>(path, { refresh: 30000 });
  // The last answer for this project and scope stays on screen while a new
  // search is on its way (state derived during render), so typing does not
  // blank the list between two answers.
  const scopeKey = scope ? project + "\n" + scope : "";
  const [kept, setKept] = useState<{ key: string; data: TasksPayload } | null>(null);
  if (first.data && scopeKey && (kept?.data !== first.data || kept.key !== scopeKey)) setKept({ key: scopeKey, data: first.data });
  const head = first.data ?? (scopeKey && kept?.key === scopeKey ? kept.data : undefined);

  const [olderState, setOlder] = useState<Older>(NO_OLDER);
  // Folded away (Hide, or the filter moved on), the older pages go too: the
  // next Show finished starts at the newest again.
  if (!scope && olderState !== NO_OLDER) setOlder(NO_OLDER);
  const older = path && olderState.key === path ? olderState : NO_OLDER;
  const last = older.pages.length ? older.pages[older.pages.length - 1] : head;
  // Older pages follow a fresh answer only: the one kept through a new
  // search belongs to other words, and its cursor with it.
  const before = first.data && last?.has_more ? last.next_before : null;
  const show = useCallback(() => {
    if (!path || !scope || !head || !before) return;
    const key = path;
    // The page on screen goes in first: a task that finishes later pushes
    // its last row off the hub's first page, and the row must not vanish
    // from between two pages.
    setOlder((cur) => (cur.key === key ? (cur.loading ? cur : { ...cur, loading: true, error: "" }) : { key, pages: [head], loading: true, error: "" }));
    api<TasksPayload>(tasksPath({ project, status: scope, q: words, limit, before }))
      .then((page) => setOlder((cur) => (cur.key === key ? { ...cur, pages: [...cur.pages, page], loading: false, error: "" } : cur)))
      .catch((e: unknown) => {
        const t = errorText(e);
        setOlder((cur) => (cur.key === key ? { ...cur, loading: false, error: [t.error, t.why, t.fix].filter(Boolean).join(" ") } : cur));
      });
  }, [path, scope, head, before, project, words, limit]);

  const rows = useMemo(() => {
    if (!scope || !head) return NO_ROWS;
    return mergePages([head.tasks, ...older.pages.map((p) => p.tasks)]).filter((t) => matchesText(t, typed));
  }, [scope, head, older.pages, typed]);
  const reload = first.reload;
  return useMemo(
    () => ({
      asked: !!scope,
      rows,
      total: scope && head ? head.total : 0,
      hasMore: !!scope && !!before,
      loading: !!scope && !head && !first.error,
      fresh: !scope || !!first.data,
      error: scope && !head ? first.error : "",
      reload: () => void reload(),
      older: { loading: older.loading, error: older.error, show },
    }),
    [scope, rows, head, before, first.data, first.error, reload, older.loading, older.error, show],
  );
}

// What stands under the finished tasks on screen: the rows still loading,
// why they did not load, or how many of them show and the button for the
// next page. Nothing once every one of them is here.
// `what` names the rows where the place does not ("finished tasks" under a
// list that also holds open ones).
export function FinishedTail({ finished, what, className }: { finished: Finished; what?: string; className?: string }) {
  if (!finished.asked) return null;
  if (finished.error) return <ErrorNotice error={finished.error} what="finished tasks" onRetry={finished.reload} />;
  if (finished.loading) return <SkeletonRows n={3} className={className} />;
  if (!finished.hasMore && !finished.older.error) return null;
  return (
    <div className={cn("flex min-w-0 flex-wrap items-center justify-between gap-x-3 gap-y-1.5 text-[13px] text-muted-foreground", className)}>
      <span className="tnum" aria-live="polite">
        {shownLine(finished.rows.length, finished.total, what)}
      </span>
      {finished.hasMore ? (
        <Button size="sm" variant="outline" onClick={finished.older.show} disabled={finished.older.loading}>
          {finished.older.loading ? "Loading…" : "Show older"}
        </Button>
      ) : null}
      {finished.older.error ? (
        <p role="alert" className="basis-full text-bad">
          {"Could not load older tasks. " + finished.older.error}
        </p>
      ) : null}
    </div>
  );
}
