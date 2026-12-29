"use client";

import { useState } from "react";
import { BroomIcon, HardDriveIcon, MemoryStickIcon } from "lucide-react";
import { toast } from "sonner";
import { Confirm } from "@/components/hive/confirm";
import { Button } from "@/components/ui/button";
import { writes, type MachineResources, type SweepNote, type UpdatePayload } from "@/lib/api";
import { copyText } from "@/lib/clipboard";
import { UPDATE_POLL_IDLE_MS, versionLabel } from "@/lib/update-state";
import { useApi } from "@/lib/use-api";
import { cn } from "@/lib/utils";
import { resourceWarnings, sweepSummary } from "./hive-footer-state";
import { HiveMark } from "./hive-mark";
import { RailTip } from "./rail-tip";

export function HiveFooter({ phone = false }: { phone?: boolean }) {
  const { data } = useApi<UpdatePayload>("update", { refresh: UPDATE_POLL_IDLE_MS });
  const resources = useApi<MachineResources>("resources");
  const [confirming, setConfirming] = useState(false);
  const running = data?.running?.trim();
  // A dev build's commit stays available on hover and copy, not half-clipped
  // between the name and Sweep on the narrow desktop sidebar.
  const label = versionLabel(running);
  const warnings = resourceWarnings(resources.error ? undefined : resources.data);
  const hint = warnings.map(({ label, value }) => [label, value].filter(Boolean).join(": ")).join(". ");

  return (
    <div className={cn("grid min-w-0 gap-2", !phone && "collapsed:justify-items-center")}>
      <div className={cn("flex min-w-0 items-center gap-2 px-1", !phone && "collapsed:px-0")}>
        <button
          type="button"
          disabled={!running}
          data-testid="running-version"
          title={running ? `Hive ${running} · Copy version` : undefined}
          aria-label={running ? `Copy Hive version ${running}` : "Hive"}
          onClick={() => running && void copyText(running).then(
            () => toast.success("Hive version copied"),
            () => toast.error("Couldn't copy the version", { description: running }),
          )}
          className={cn("flex min-h-8 min-w-0 items-center gap-1.5 rounded-md text-[13px] font-medium hover:text-link focus-visible:ring-2 focus-visible:ring-ring", !phone && "text-muted-foreground collapsed:hidden")}
        >
          {phone ? <HiveMark className="size-5 rounded-md" /> : null}
          Hive
          <span className="tnum truncate text-xs text-muted-foreground">{phone ? label : label.split(" · ")[0]}</span>
        </button>
        <RailTip label="Sweep unused files" hint={[running && `Hive ${running}`, hint].filter(Boolean).join(". ")}>
          <Button
            variant={phone ? "outline" : "ghost"}
            size="xs"
            aria-label="Sweep unused files"
            aria-expanded={confirming}
            onClick={() => setConfirming(true)}
            className={cn("relative ml-auto h-8 shrink-0 rounded-lg px-2.5", !phone && "text-muted-foreground collapsed:size-9 collapsed:px-0")}
          >
            <BroomIcon aria-hidden className="size-4" />
            <span className={phone ? undefined : "collapsed:hidden"}>Sweep</span>
            {!phone && hint ? <span aria-hidden className="absolute -top-0.5 -right-0.5 hidden size-2 rounded-full bg-warn collapsed:block" /> : null}
          </Button>
        </RailTip>
      </div>
      {warnings.length > 0 ? (
        <div role="status" className={cn("rounded-lg bg-warn/10 px-2.5 py-1 text-[13px] text-warn", !phone && "collapsed:sr-only")}>
          {warnings.map(({ label, value }) => {
            const Icon = label === "Storage low" ? HardDriveIcon : MemoryStickIcon;
            return (
              <div key={label} className="flex flex-wrap items-center gap-x-1.5 py-1">
                <Icon aria-hidden className="size-4" />
                {label}
                <span className="tnum ml-auto font-medium">{value}</span>
              </div>
            );
          })}
        </div>
      ) : null}
      <Confirm
        place={phone ? "here" : "column"}
        open={confirming}
        onOpenChange={setConfirming}
        title="Sweep unused files?"
        description="Hive removes expired logs, old branches, temporary workspaces and unused build files across projects. It keeps active work and follows your usual cleanup settings. This frees disk space, not memory."
        action="Run sweep"
        onConfirm={writes.sweep}
        success={(result) => sweepSummary(result as SweepNote)}
        invalidates={(p) => ["resources", "hygiene", "runner"].includes(p)}
      />
    </div>
  );
}
