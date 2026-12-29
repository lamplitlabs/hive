"use client";

import Link from "next/link";
import { ChevronDownIcon, TriangleAlertIcon } from "lucide-react";
import { useState } from "react";
import { Button } from "@/components/ui/button";
import { Confirm } from "@/components/hive/confirm";
import { ListRow, ListRows } from "@/components/hive/list-row";
import { ServiceDialog } from "@/components/hive/service";
import { StatusIcon } from "@/components/hive/status-badge";
import { Mono } from "@/components/hive/who";
import { writes, type ServicePayload } from "@/lib/api";
import { hrefs } from "@/lib/nav";
import { invalidate } from "@/lib/use-api";
import { cn } from "@/lib/utils";
import { queueIssues, type AttentionFix, type AttentionRow } from "./sessions-state";

// Code leads with the fix for starting a session. Work and setup keep all
// their rows visible; both layouts use the same controls and dialogs.
export function AttentionStrip({ rows, service, onRetry, compact = false }: { rows: AttentionRow[]; service: ServicePayload | undefined; onRetry: () => void; compact?: boolean }) {
  const [expanded, setExpanded] = useState(false);
  if (!rows.length) return null;
  const { primary, others } = queueIssues(rows);
  const details = compact ? others : rows;
  const failed = details.find((r) => r.tone === "failed");
  return (
    <section aria-label="Needs attention" className="grid min-w-0 gap-2">
      {compact ? (
        <div className="flex min-h-11 flex-wrap items-center gap-x-3 gap-y-0 rounded-lg border border-you/40 bg-you-soft px-3 py-1 text-[13px] text-you-ink sm:px-4">
          <div className="flex min-w-0 flex-auto items-center gap-2.5 py-1">
            <TriangleAlertIcon aria-hidden className={cn("size-[17px] shrink-0", primary.tone === "failed" && "text-status-failed")} />
            {primary.startHint && primary.fix.kind === "link" ? (
              <Link href={primary.fix.href} title={primary.text} className="font-medium underline decoration-you-ink/40 underline-offset-4 [overflow-wrap:anywhere] hover:decoration-current">
                {primary.startHint}
              </Link>
            ) : (
              <>
                <div className="min-w-0 flex-1 [overflow-wrap:anywhere]">
                  <p className="font-medium">{primary.text}</p>
                  {primary.why ? <p className="text-xs">{primary.why}</p> : null}
                </div>
                <FixButton key={primary.id} fix={primary.fix} label={primary.action} why={primary.why} service={service} onRetry={onRetry} size="xs" />
              </>
            )}
          </div>
          {others.length ? (
            <button type="button" aria-expanded={expanded} onClick={() => setExpanded(!expanded)} title={failed?.text} className="ml-auto flex min-h-8 items-center gap-1.5 rounded font-medium hover:underline focus-visible:outline-2 focus-visible:outline-ring">
              {failed ? (
                <span className="flex items-center text-status-failed">
                  <TriangleAlertIcon aria-hidden className="size-3.5" />
                  <span className="sr-only">{failed.text}. </span>
                </span>
              ) : null}
              {others.length === 1 ? "1 other issue" : others.length + " other issues"}
              <ChevronDownIcon aria-hidden className={cn("size-4", expanded && "rotate-180")} />
            </button>
          ) : null}
        </div>
      ) : null}
      {details.length && (!compact || expanded) ? (
        <ListRows ariaLabel="Problems and their fixes" className={failed ? "border-status-failed/30" : "border-status-warning/30"}>
          {details.map((row) => (
            // Keep the fix in the always-visible status slot, not a hover action.
            <ListRow
              key={row.id}
              lead={<StatusIcon status={row.tone} className="size-5" />}
              title={<span title={row.why || undefined}>{row.text}</span>}
              status={<FixButton fix={row.fix} label={row.action} why={row.why} service={service} onRetry={onRetry} />}
              ariaLabel={row.text + ". " + row.action}
              className={cn("py-2", row.tone === "failed" ? "bg-status-failed-soft/40" : "bg-status-warning-soft/40")}
            >
              {row.why || undefined}
            </ListRow>
          ))}
        </ListRows>
      ) : null}
    </section>
  );
}

// The button that applies one fix, with the dialog it needs. The fixes reuse
// the writes the runner controls make: Resume is the same confirm as
// Settings' (stop = 0), Start runner opens the service dialog that installs
// or starts the background service, Retry reloads the inputs that failed,
// and the rest are links. The setup card's "Keep Hive running" step uses
// the same button.
export function FixButton({ fix, label, why, service, onRetry, size = "sm", variant }: { fix: AttentionFix; label: string; why?: string; service: ServicePayload | undefined; onRetry?: () => void; size?: "xs" | "sm" | "default"; variant?: "default" | "outline" }) {
  const [open, setOpen] = useState(false);
  if (fix.kind === "resume") {
    return (
      <>
        <Button size={size} variant={variant} disabled={!fix.enabled} title={why || undefined} onClick={() => setOpen(true)}>
          {label}
        </Button>
        <Confirm
          open={open}
          onOpenChange={setOpen}
          title="Resume the runner?"
          description={
            <>
              Agents can start new work again. This is the same as <Mono>hive start</Mono>. It doesn&apos;t start a runner that isn&apos;t running or remove any STOP file, and your limits, project stops and approvals still apply.
            </>
          }
          action="Resume"
          success="Resumed. The runner picks this up on its next check-in."
          onConfirm={() => writes.setSetting("stop", "0")}
          invalidates={(p) => ["settings", "runner", "service", "running", "compute", "org", "events"].some((path) => p === path || p.startsWith(path + "?"))}
        />
      </>
    );
  }
  if (fix.kind === "service") {
    if (!service)
      return (
        <Button size={size} variant={variant ?? "outline"} asChild>
          <Link href={hrefs.settings("daemon")}>{label}</Link>
        </Button>
      );
    return (
      <>
        <Button size={size} variant={variant} onClick={() => setOpen(true)}>
          {label}
        </Button>
        <ServiceDialog open={open} onOpenChange={setOpen} payload={service} action={fix.action} />
      </>
    );
  }
  if (fix.kind === "retry") {
    return (
      <Button size={size} variant={variant ?? "outline"} onClick={onRetry ?? retryInputs}>
        {label}
      </Button>
    );
  }
  return (
    <Button size={size} variant={variant} asChild>
      <Link href={fix.href}>{label}</Link>
    </Button>
  );
}

// The page's Retry: every input the inbox reads, reloaded together.
export function retryInputs() {
  invalidate();
}
