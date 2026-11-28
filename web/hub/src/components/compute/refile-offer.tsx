"use client";

import { useState } from "react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { Notice } from "@/components/hive/panel";
import { writes, type Compute } from "@/lib/api";
import { invalidate, useApi } from "@/lib/use-api";
import { agentName } from "@/lib/words";
import { refileLine, refileOffer, refileResult } from "./compute-state";

// TASK-165 item 2: after a limit change, the requests a limit refused today are offered again -
// Rent them now (as the owner's own, which no limit refuses) or leave them. Nothing shows when
// none was refused today. TASK-184 item e: the offer lists each machine, its hours and who
// asked, Rent them now files exactly those, and the answer says what was filed and what not.
export function RefileOffer({ canEdit }: { canEdit: boolean }) {
  const q = useApi<Compute>("compute", { refresh: 30000 });
  const [busy, setBusy] = useState(false);
  const ids = q.data?.refused_today ?? [];
  const rows = ids.map((id) => q.data?.requests.find((r) => r.id === id)).filter((r) => !!r);
  const words = refileOffer(ids.length);
  if (!words) return null;
  const rent = async () => {
    setBusy(true);
    try {
      const said = refileResult(await writes.refileToday(ids));
      if (said.ok) toast.success(said.ok);
      if (said.failed) toast.error(said.failed);
      invalidate("compute");
    } catch (e) {
      toast.error(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  };
  return (
    <div className="px-4 pt-4 sm:px-5">
      <Notice tone="info">
        <span className="grid gap-2">
          <span>{words}</span>
          {rows.length ? (
            <ul className="grid gap-0.5 text-sm">
              {rows.map((r) => (
                <li key={r.id}>{refileLine(r, (a) => agentName(a), (p) => p)}</li>
              ))}
            </ul>
          ) : null}
          <span>
            <Button size="sm" disabled={!canEdit || busy} onClick={() => void rent()}>
              {ids.length === 1 ? "Rent it now" : "Rent them now"}
            </Button>
          </span>
        </span>
      </Notice>
    </div>
  );
}
