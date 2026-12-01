"use client";

import { useState } from "react";
import { Button } from "@/components/ui/button";
import { ErrorNotice, SkeletonRows } from "@/components/hive/panel";
import { api, type ComputePastPage, type ComputeRequest } from "@/lib/api";
import { useApi } from "@/lib/use-api";
import { ComputeRequestRow } from "./compute";
import { pastPath, pastRows, pastShownLine } from "./compute-state";

// TASK-204: the settled requests of the Machines page's "Past requests" fold. Nothing is
// fetched until the fold is opened; then the newest page comes (and follows the event stream
// like any compute path), and "Show older" appends the next page by its cursor.
export function PastRequests({ total }: { total: number }) {
  const first = useApi<ComputePastPage>(pastPath());
  const [older, setOlder] = useState<ComputePastPage[]>([]);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const pages = first.data ? [first.data, ...older] : [];
  const last = pages[pages.length - 1];
  const rows: ComputeRequest[] = pastRows(pages);
  const count = first.data?.past_total ?? total;
  const cursor = last?.next_before ?? null;
  const showOlder = async () => {
    if (!cursor) return;
    setBusy(true);
    setError("");
    try {
      const page = await api<ComputePastPage>(pastPath(cursor));
      setOlder((cur) => [...cur, page]);
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  };
  if (first.error && !first.data) return <ErrorNotice error={first.error} onRetry={() => void first.reload()} />;
  if (!first.data) return <SkeletonRows n={3} />;
  if (!rows.length) return <p className="text-sm text-muted-foreground">Nothing here yet. Requests you deny, and machines whose time is up, move here.</p>;
  const shown = pastShownLine(rows.length, count);
  return (
    <div className="grid gap-2">
      <ul className="grid gap-2">
        {rows.map((r) => (
          <ComputeRequestRow key={r.id} r={r} />
        ))}
      </ul>
      {error ? <ErrorNotice error={error} onRetry={() => void showOlder()} /> : null}
      {last?.has_more || shown ? (
        <div className="flex flex-wrap items-center gap-3">
          {last?.has_more ? (
            <Button variant="ghost" size="sm" disabled={busy} onClick={() => void showOlder()}>
              {busy ? "Loading…" : "Show older"}
            </Button>
          ) : null}
          {shown ? <span className="text-xs text-muted-foreground">{shown}</span> : null}
        </div>
      ) : null}
    </div>
  );
}
