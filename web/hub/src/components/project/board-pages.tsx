"use client";

// One of a project's Board lists a page at a time (board-state.ts): the
// first page comes from useApi and refreshes like the rest of the page;
// "Show older" asks the hub for the page after the last one on screen and
// adds it underneath. A new path (another chip, area or search) starts at
// the newest row again.

import { useCallback, useEffect, useMemo, useState } from "react";
import { Button } from "@/components/ui/button";
import { api, errorText } from "@/lib/api";
import { useApi } from "@/lib/use-api";
import { cn } from "@/lib/utils";
import { mergePages, shownLine, type Page } from "./board-state";

export interface Paged<T> {
  // The first page's whole answer (its counts and the like), once here.
  head: Record<string, unknown> | undefined;
  rows: T[];
  total: number;
  hasMore: boolean;
  loading: boolean;
  error: string;
  reload: () => void;
  older: { loading: boolean; error: string; show: () => void };
}

interface Older<T> {
  key: string;
  pages: Page<T>[];
  loading: boolean;
  error: string;
}

const NO_ROWS: never[] = [];

// `value` once it has held still for `ms`: the hub is asked once the typing
// pauses, not on every key.
export function useDebounced<T>(value: T, ms: number): T {
  const [held, setHeld] = useState(value);
  useEffect(() => {
    const t = setTimeout(() => setHeld(value), ms);
    return () => clearTimeout(t);
  }, [value, ms]);
  return held;
}

// `path` is the first page (null: nothing asked for); `pathAfter(cursor)` is
// the page after a cursor; `rowsKey` names the rows in the answer and `keyOf`
// one row. `first` stands in for the first page when the caller already holds
// it (the overview's stale claims); `path` is then not fetched.
export function usePaged<T>({
  path,
  pathAfter,
  rowsKey,
  keyOf,
  first,
}: {
  path: string | null;
  pathAfter: (cursor: string) => string;
  rowsKey: string;
  keyOf: (row: T) => string;
  first?: Page<T> | null;
}): Paged<T> {
  const q = useApi<Record<string, unknown>>(first ? null : path, { refresh: 30000 });
  const head: Page<T> | undefined = useMemo(() => {
    if (first) return first;
    const d = q.data;
    if (!d) return undefined;
    return { rows: (d[rowsKey] as T[]) ?? NO_ROWS, total: Number(d.total ?? 0), has_more: !!d.has_more, next_before: (d.next_before as string | null) ?? null };
  }, [first, q.data, rowsKey]);

  const key = path ?? "";
  const [state, setState] = useState<Older<T>>({ key: "", pages: [], loading: false, error: "" });
  const older = state.key === key ? state : { key, pages: [] as Page<T>[], loading: false, error: "" };
  const last = older.pages.length ? older.pages[older.pages.length - 1] : head;
  const before = last?.has_more ? last.next_before : null;
  const show = useCallback(() => {
    if (!path || !before) return;
    setState((cur) => (cur.key === path ? (cur.loading ? cur : { ...cur, loading: true, error: "" }) : { key: path, pages: [], loading: true, error: "" }));
    api<Record<string, unknown>>(pathAfter(before))
      .then((d) => {
        const page: Page<T> = { rows: (d[rowsKey] as T[]) ?? NO_ROWS, total: Number(d.total ?? 0), has_more: !!d.has_more, next_before: (d.next_before as string | null) ?? null };
        setState((cur) => (cur.key === path ? { ...cur, pages: [...cur.pages, page], loading: false, error: "" } : cur));
      })
      .catch((e: unknown) => {
        const t = errorText(e);
        setState((cur) => (cur.key === path ? { ...cur, loading: false, error: [t.error, t.why, t.fix].filter(Boolean).join(" ") } : cur));
      });
  }, [path, before, pathAfter, rowsKey]);

  const rows = useMemo(() => (head ? mergePages([head.rows, ...older.pages.map((p) => p.rows)], keyOf) : NO_ROWS), [head, older.pages, keyOf]);
  const reload = q.reload;
  return {
    head: first ? undefined : q.data,
    rows,
    total: head ? Math.max(head.total, rows.length) : 0,
    hasMore: !!before,
    loading: !!path && !head && !q.error,
    error: !head ? q.error : "",
    reload: () => void reload(),
    older: { loading: older.loading, error: older.error, show },
  };
}

// What stands under a paged list: how many of its rows show and the button
// for the next page, or why that page did not load. Nothing once every row
// is here.
export function PagedTail<T>({ paged, what, className }: { paged: Paged<T>; what: string; className?: string }) {
  const line = shownLine(paged.rows.length, paged.total, what);
  if (!line && !paged.hasMore && !paged.older.error) return null;
  return (
    <div className={cn("mt-3 flex min-w-0 flex-wrap items-center justify-between gap-x-3 gap-y-1.5 text-[13px] text-muted-foreground", className)}>
      <span className="tnum" aria-live="polite">
        {line}
      </span>
      {paged.hasMore ? (
        <Button size="sm" variant="outline" onClick={paged.older.show} disabled={paged.older.loading}>
          {paged.older.loading ? "Loading…" : "Show older"}
        </Button>
      ) : null}
      {paged.older.error ? (
        <p role="alert" className="basis-full text-bad">
          {"Could not load older " + what + ". " + paged.older.error}
        </p>
      ) : null}
    </div>
  );
}
