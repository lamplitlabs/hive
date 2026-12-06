"use client";

// The chip of a task an issue tracker filed: the issue's key and its
// tracker ("SHOP-42 · Jira Cloud"), linking to the issue in a new tab. When
// the issue is closed there, or no longer matches the tracker's filter, the
// words beside the chip say so; the chip's colour does not change.

import { ExternalLinkIcon, TicketIcon } from "lucide-react";
import { BrandLogo } from "@/components/hive/logo";
import { externalChip, trackerLogo } from "@/components/connections/trackers-state";
import type { TaskExternal } from "@/lib/api";
import { cn } from "@/lib/utils";

const CHIP = "inline-flex min-w-0 max-w-full items-center gap-1 rounded-md border bg-background px-1.5 py-0.5 text-xs font-medium text-foreground";

export function ExternalChip({ external, className }: { external: TaskExternal; className?: string }) {
  const c = externalChip(external);
  const logo = trackerLogo(external.kind);
  const inner = (
    <>
      {logo ? <BrandLogo id={logo} size={16} title={external.kind_title} className="size-3" /> : <TicketIcon className="size-3 shrink-0 text-muted-foreground" aria-hidden />}
      {/* The key, then where it lives. In an open task's header narrower than 11rem (its work shown beside it on a
          small window) the place is left out, so the key stays whole and the chip stays as small as its words; the
          logo still says where. Anywhere else a chip too long for its box ends in an ellipsis. */}
      <span className="min-w-0 truncate" data-chip-text>
        {external.key}
        <span className="@max-[11rem]/task-head:hidden">{" \u00b7 " + c.place}</span>
      </span>
    </>
  );
  return (
    <span className={cn("flex min-w-0 max-w-full flex-wrap items-center gap-x-1.5 gap-y-1 text-xs", className)} data-external={external.state}>
      {c.href ? (
        <a href={c.href} target="_blank" rel="noreferrer" title={c.title} className={cn(CHIP, "hover:bg-muted focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring")}>
          {inner}
          <ExternalLinkIcon className="size-3 shrink-0 text-muted-foreground" aria-hidden />
          <span className="sr-only">(opens in a new tab)</span>
        </a>
      ) : (
        <span title={c.title} className={CHIP}>
          {inner}
        </span>
      )}
      {c.state ? <span className="min-w-0 text-muted-foreground anywhere">{c.state}</span> : null}
    </span>
  );
}
