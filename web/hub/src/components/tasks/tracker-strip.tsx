"use client";

// The issue trackers on the Tasks page: one quiet row of chips between the
// page's header and its filters. A chip is a tracker Hive reads (Jira,
// GitHub, GitLab, Azure DevOps) with how many of its issues are open tasks
// here; a click opens it in the panel beside the page (the page owns the
// panel and the `?tracker=` it keeps). The Connections page holds the same
// trackers as cards; the words of a chip are chipState's (trackers-state.ts).

import { useState } from "react";
import { CircleAlertIcon, PlusIcon, TicketIcon } from "lucide-react";
import { Button } from "@/components/ui/button";
import { BrandLogo } from "@/components/hive/logo";
import { TrackerDialog } from "@/components/connections/trackers";
import { chipState, trackerLogo } from "@/components/connections/trackers-state";
import { query, type Tracker, type TrackerOptions, type TrackersPayload } from "@/lib/api";
import { useApi } from "@/lib/use-api";
import { cn } from "@/lib/utils";

const NONE = "None yet. Hive can read the open issues of Jira, GitHub, GitLab or Azure DevOps and file each one as a task here.";

function Chip({ t, selected, onOpen }: { t: Tracker; selected: boolean; onOpen: () => void }) {
  const state = chipState(t);
  const logo = trackerLogo(t.kind);
  return (
    <button
      type="button"
      onClick={onOpen}
      aria-pressed={selected}
      aria-label={state.label}
      title={t.kind_title + " \u00b7 files tasks in " + t.project}
      className={cn(
        "inline-flex h-7 max-w-full min-w-0 shrink-0 items-center gap-1.5 rounded-md border bg-card px-2 text-xs outline-none transition-colors hover:bg-accent focus-visible:ring-2 focus-visible:ring-ring/50",
        state.tone === "paused" && "border-dashed bg-background",
        selected && "border-primary/60 bg-accent",
      )}
    >
      {logo ? <BrandLogo id={logo} size={16} title={t.kind_title} className="size-3.5" /> : <TicketIcon className="size-3.5 shrink-0" aria-hidden />}
      <span className="truncate font-medium">{t.name}</span>
      {state.tone === "ok" ? (
        <span className="tnum shrink-0 text-muted-foreground">{state.words}</span>
      ) : state.tone === "bad" ? (
        <span className="inline-flex shrink-0 items-center gap-1 text-bad">
          <CircleAlertIcon className="size-3" aria-hidden /> {state.words}
        </span>
      ) : (
        <span className="shrink-0 text-muted-foreground">{state.words}</span>
      )}
    </button>
  );
}

// `openId` is the tracker open in the page's panel; a click on its chip
// closes it. While the list loads the row keeps its height, so the filters
// and the board below do not jump when it arrives.
export function TrackerStrip({ project, openId, onOpen, className }: { project: string; openId: string | null; onOpen: (id: string | null) => void; className?: string }) {
  const trackers = useApi<TrackersPayload>("trackers" + query({ project }), { refresh: 30000 });
  const options = useApi<TrackerOptions>("trackers/options", { refresh: false });
  const [adding, setAdding] = useState(false);
  if (!trackers.data) return <div className={cn("h-7", className)} aria-hidden />;
  const rows = trackers.data.trackers;
  return (
    <div className={cn("flex min-h-7 min-w-0 flex-wrap items-center gap-2", className)} role="group" aria-label="Issue trackers">
      <span className="mr-1 inline-flex shrink-0 items-center gap-1.5 text-xs font-medium text-muted-foreground">
        <TicketIcon className="size-3.5" aria-hidden /> Issue trackers
      </span>
      {rows.length ? (
        <>
          {rows.map((t) => (
            <Chip key={t.id} t={t} selected={openId === t.id} onOpen={() => onOpen(openId === t.id ? null : t.id)} />
          ))}
          <Button variant="ghost" size="xs" className="text-muted-foreground" onClick={() => setAdding(true)}>
            <PlusIcon /> Connect a tracker
          </Button>
        </>
      ) : (
        <>
          <span className="min-w-0 text-[13px] text-muted-foreground">{NONE}</span>
          <Button variant="outline" size="xs" onClick={() => setAdding(true)}>
            <PlusIcon /> Connect a tracker
          </Button>
        </>
      )}
      <TrackerDialog open={adding} onOpenChange={setAdding} options={options} project={project} />
    </div>
  );
}
