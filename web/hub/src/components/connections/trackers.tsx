"use client";

// The "Issue trackers" section of the Connections page: the trackers Hive
// reads (Jira Cloud, Jira Data Center, GitHub, GitLab, Azure DevOps), each
// as a card with what it reads, its last read and how many tasks it has
// open; the panel beside the list with a tracker's issues and the tasks
// they became; and the dialog that adds or edits one. One way only: Hive
// files tasks, it never writes to the tracker.
//
// The words and the rules live in trackers-state.ts; every label,
// placeholder, default and help text of the form comes from the hub's
// GET trackers/options.

import Link from "next/link";
import { useEffect, useRef, useState } from "react";
import { CheckCircle2Icon, CheckIcon, CircleAlertIcon, CircleDashedIcon, ExternalLinkIcon, FlaskConicalIcon, ListChecksIcon, Loader2Icon, MoreHorizontalIcon, PauseIcon, PencilIcon, PlayIcon, PlusIcon, RefreshCwIcon, TicketIcon, Trash2Icon } from "lucide-react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuSeparator, DropdownMenuTrigger } from "@/components/ui/dropdown-menu";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { ProjectAvatar } from "@/components/hive/avatar";
import { Confirm, showApiError } from "@/components/hive/confirm";
import { CardGrid, ItemCard, ItemCardActions, ItemCardTitle } from "@/components/hive/item-card";
import { LogoTile } from "@/components/hive/logo";
import { Disclosure, EmptyState, ErrorNotice, Kv, Notice, SkeletonRows } from "@/components/hive/panel";
import { SectionHeading } from "@/components/hive/section-heading";
import { StatusBadge } from "@/components/hive/status-badge";
import { Mono, ProjectLink } from "@/components/hive/who";
import {
  SECRET_SHAPES,
  authOf,
  emptyTrackerForm,
  everyWords,
  formFromTracker,
  helpParts,
  inSentence,
  issueStatusText,
  kindOf,
  nextReadText,
  openTasksText,
  readsText,
  removeWords,
  removedText,
  sampleHeading,
  suggestedName,
  syncLine,
  syncToast,
  testToast,
  trackerInput,
  trackerLogo,
  trackerPatch,
  trackerState,
  trackersNote,
  validateTrackerForm,
  withKind,
  type TrackerForm,
} from "@/components/connections/trackers-state";
import { errorText, query, writes, type ProjectsPayload, type Tracker, type TrackerDetail, type TrackerIssue, type TrackerKind, type TrackerLink, type TrackerOptions, type TrackerTry, type TrackersPayload } from "@/lib/api";
import { PRIORITIES } from "@/lib/format";
import { hrefs } from "@/lib/nav";
import { invalidate, useApi, useNow } from "@/lib/use-api";
import { cn } from "@/lib/utils";
import { priorityWord } from "@/lib/words";

// A change to a tracker shows in its card, its issues, the activity feed
// and, after a read, in the tasks it filed.
export const refreshTrackers = () => invalidate((p) => p === "trackers" || p.startsWith("trackers?") || p.startsWith("trackers/") || p.startsWith("events") || p === "tasks" || p.startsWith("tasks?"));

// A paused tracker's card: the dashed edge of a switched-off tool on this
// page (connections.tsx OFF_CARD); the "Paused" chip says the state.
const PAUSED_CARD = "border-dashed bg-background shadow-none";

// The mark of a tracker's kind: Jira's or GitHub's, else a ticket.
function KindMark({ kind, title, size = 40, className }: { kind: string; title: string; size?: 28 | 40; className?: string }) {
  return <LogoTile id={trackerLogo(kind) || null} size={size} title={title} fallback={<TicketIcon className={size === 40 ? "size-5" : "size-4"} aria-hidden />} className={className} />;
}

// ----- the writes a card and the panel share ------------------------------------

function useTrackerWrites(t: Tracker) {
  const [busy, setBusy] = useState<"" | "sync" | "test" | "status">("");
  const paused = t.status === "disabled";
  const run = async (what: "sync" | "test" | "status", loading: string, failed: string, fn: () => Promise<void>) => {
    if (busy) return;
    setBusy(what);
    const id = toast.loading(loading);
    try {
      await fn();
    } catch (e) {
      showApiError(e, failed);
    } finally {
      toast.dismiss(id);
      setBusy("");
      refreshTrackers();
    }
  };
  const sync = () =>
    run("sync", "Reading " + t.name + "\u2026", "Hive couldn't read " + t.name, async () => {
      const said = syncToast(t.name, await writes.syncTracker(t.id));
      (said.ok ? toast.success : toast.error)(said.title, { description: said.description || undefined, duration: said.ok ? 6000 : 9000 });
    });
  const test = () =>
    run("test", "Testing " + t.name + "\u2026", "Hive couldn't test " + t.name, async () => {
      const said = testToast(t.name, await writes.testTracker(t.id));
      (said.ok ? toast.success : toast.error)(said.title, { description: said.description || undefined, duration: said.ok ? 6000 : 9000 });
    });
  const toggle = () =>
    run("status", paused ? "Resuming " + t.name + "\u2026" : "Pausing " + t.name + "\u2026", paused ? t.name + " wasn't resumed" : t.name + " wasn't paused", async () => {
      await writes.setTrackerStatus(t.id, paused ? "enabled" : "disabled");
      toast.success(paused ? t.name + " is on again." : t.name + " is paused.", { description: paused ? "Hive reads it again and files what matches." : "Hive stops reading it. The tasks it filed stay." });
    });
  return { busy, paused, sync, test, toggle };
}

// ----- the section ------------------------------------------------------------------

export function TrackersSection({ project, openId, onOpen, className }: { project: string; openId: string | null; onOpen: (id: string | null) => void; className?: string }) {
  const trackers = useApi<TrackersPayload>("trackers" + query({ project }), { refresh: 30000 });
  const options = useApi<TrackerOptions>("trackers/options", { refresh: false });
  const [add, setAdd] = useState(false);
  const [edit, setEdit] = useState<Tracker | null>(null);
  const [remove, setRemove] = useState<Tracker | null>(null);
  const rows = trackers.data?.trackers ?? [];
  const addButton = (variant: "outline" | "default", size?: "sm") => (
    <Button size={size} variant={variant} onClick={() => setAdd(true)}>
      <PlusIcon /> Add tracker
    </Button>
  );
  // Asked at the foot of the tracker's own card (TrackerCard draws it there).
  const removeQuestion = (
    <Confirm
      open={!!remove}
      onOpenChange={(o) => (o ? null : setRemove(null))}
      title={"Remove " + (remove?.name ?? "this tracker") + "?"}
      description={remove ? removeWords(remove) : undefined}
      action="Remove tracker"
      dismiss="Keep it"
      destructive
      onConfirm={async () => {
        if (!remove) return null;
        const r = await writes.removeTracker(remove.id);
        if (openId === remove.id) onOpen(null);
        return r;
      }}
      success={(r) => removedText(remove?.name ?? "the tracker", (r as { tasks_kept?: number } | null)?.tasks_kept ?? 0)}
      invalidates={(p) => p === "trackers" || p.startsWith("trackers?") || p.startsWith("trackers/") || p.startsWith("events") || p === "tasks" || p.startsWith("tasks?")}
    />
  );

  return (
    <section aria-label="Issue trackers" id="trackers" className={className}>
      <SectionHeading count={trackers.data ? rows.length : undefined} note={trackersNote(rows) || undefined} action={addButton("outline", "sm")}>
        Issue trackers
      </SectionHeading>
      {trackers.error && !trackers.data ? (
        <ErrorNotice error={trackers.error} onRetry={() => void trackers.reload()} />
      ) : !trackers.data ? (
        <SkeletonRows n={2} />
      ) : rows.length === 0 ? (
        <EmptyState icon={<TicketIcon className="size-[18px]" />} title={project ? "No issue tracker files tasks in " + project + " yet" : "No issue tracker yet"} action={addButton("default")}>
          A tracker lets Hive read the open issues that match a filter in Jira, GitHub, GitLab or Azure DevOps and file each one as a task, without ever changing anything in the tracker.
        </EmptyState>
      ) : (
        <CardGrid cols={3}>
          {rows.map((t) => (
            <TrackerCard key={t.id} t={t} kind={kindOf(options.data, t.kind)} selected={t.id === openId} onOpen={() => onOpen(t.id)} onEdit={setEdit} onRemove={setRemove} question={remove?.id === t.id ? removeQuestion : null} />
          ))}
        </CardGrid>
      )}
      {rows.length ? (
        <div className="mt-3">
          <Disclosure summary="How issues become tasks" contentClassName="grid max-w-3xl gap-2 text-sm leading-relaxed text-muted-foreground anywhere">
            <p>
              Hive reads each tracker on its own schedule and files every open issue that matches as a task of the tracker&apos;s project, with the issue&apos;s key in front of the title. A task keeps a link back to its issue.
            </p>
            <p>
              When an issue is closed in the tracker before work started, Hive cancels its task; when it is closed while the task is in progress, Hive leaves a note on the task. Hive never writes to the tracker. From a terminal the same is <Mono>hive tracker</Mono>.
            </p>
          </Disclosure>
        </div>
      ) : null}

      <TrackerDialog open={add} onOpenChange={setAdd} options={options} project={project} />
      <TrackerDialog open={!!edit} onOpenChange={(o) => (o ? null : setEdit(null))} options={options} tracker={edit} project={project} />
    </section>
  );
}

// ----- one tracker as a card ------------------------------------------------------

// The last read, as an icon and a sentence. The sentence says "Could not
// read" itself; the colour only repeats it.
function SyncLine({ t, clamp }: { t: Tracker; clamp?: boolean }) {
  const now = useNow();
  const line = syncLine(t, now);
  const Icon = line.tone === "ok" ? CheckCircle2Icon : line.tone === "bad" ? CircleAlertIcon : t.status === "disabled" ? PauseIcon : CircleDashedIcon;
  return (
    <p className="flex min-w-0 items-start gap-2 text-[13px] leading-5" title={t.last_sync_note || undefined}>
      <Icon className={cn("mt-[3px] size-3.5 shrink-0", line.tone === "ok" ? "text-ok" : line.tone === "bad" ? "text-bad" : "text-muted-foreground/70")} aria-hidden />
      <span className={cn("min-w-0 anywhere", clamp && "line-clamp-3", line.tone === "bad" ? "font-medium text-bad" : line.tone === "ok" ? "text-foreground" : "text-muted-foreground")}>{line.text}</span>
    </p>
  );
}

function TrackerCard({ t, kind, selected, onOpen, onEdit, onRemove, question }: { t: Tracker; kind?: TrackerKind; selected: boolean; onOpen: () => void; onEdit: (t: Tracker) => void; onRemove: (t: Tracker) => void; question?: React.ReactNode }) {
  const w = useTrackerWrites(t);
  const state = trackerState(t);
  const open = openTasksText(t);
  return (
    <ItemCard onOpen={onOpen} active={selected} ariaLabel={"Open " + t.name + " and its issues"} className={cn("gap-3 rounded-lg p-4 sm:p-4", w.paused && PAUSED_CARD)}>
      <div className="flex min-w-0 items-start gap-3">
        <KindMark kind={t.kind} title={t.kind_title} className={cn(w.paused && "grayscale")} />
        <div className="min-w-0 flex-1">
          <ItemCardTitle className="text-base font-semibold leading-6 tracking-tight">
            <span title={"Id " + t.id}>{t.name}</span>
          </ItemCardTitle>
          <div className="mt-0.5 flex min-w-0 flex-wrap items-center gap-x-2 gap-y-1 text-[13px] text-muted-foreground">
            <StatusBadge status={state.status} label={state.label} size="sm" />
            <span>{t.kind_title}</span>
          </div>
        </div>
        <DropdownMenu>
          <Tooltip>
            <TooltipTrigger asChild>
              <DropdownMenuTrigger asChild>
                <Button variant="ghost" size="icon-sm" className="-my-1 -mr-2 shrink-0" aria-label={"More for " + t.name}>
                  <MoreHorizontalIcon />
                </Button>
              </DropdownMenuTrigger>
            </TooltipTrigger>
            <TooltipContent>More</TooltipContent>
          </Tooltip>
          <DropdownMenuContent align="end">
            <DropdownMenuItem onSelect={() => void w.sync()} disabled={!!w.busy}>
              <RefreshCwIcon /> Sync now
            </DropdownMenuItem>
            <DropdownMenuItem onSelect={() => void w.test()} disabled={!!w.busy}>
              <FlaskConicalIcon /> Test
            </DropdownMenuItem>
            <DropdownMenuItem onSelect={() => void w.toggle()} disabled={!!w.busy}>
              {w.paused ? <PlayIcon /> : <PauseIcon />} {w.paused ? "Resume" : "Pause"}
            </DropdownMenuItem>
            <DropdownMenuItem onSelect={() => onEdit(t)}>
              <PencilIcon /> Edit
            </DropdownMenuItem>
            <DropdownMenuSeparator />
            <DropdownMenuItem variant="destructive" onSelect={() => onRemove(t)}>
              <Trash2Icon /> Remove
            </DropdownMenuItem>
          </DropdownMenuContent>
        </DropdownMenu>
      </div>
      <div className="grid min-w-0 gap-1.5">
        <p className="flex min-w-0 flex-wrap items-center gap-x-1.5 gap-y-1 text-[13px] leading-5 text-muted-foreground">
          <span>Files tasks in</span>
          <span className="inline-flex min-w-0 items-center gap-1.5">
            <span className="pointer-events-none inline-flex shrink-0" aria-hidden>
              <ProjectAvatar slug={t.project} size={20} />
            </span>
            <ProjectLink slug={t.project} className="min-w-0 truncate" />
          </span>
        </p>
        <p className="line-clamp-2 text-[13px] leading-5 text-muted-foreground anywhere" title={readsText(t, kind)}>
          {readsText(t, kind) + "."}
        </p>
      </div>
      <SyncLine t={t} clamp />
      <p className={cn("tnum text-[13px] leading-5 text-muted-foreground", open.full && "font-medium text-foreground")}>
        {open.text + ". Read " + everyWords(t.every_minutes) + "."}
      </p>
      <ItemCardActions className="pt-1">
        {w.paused ? (
          <Button size="sm" variant="outline" onClick={() => void w.toggle()} disabled={!!w.busy}>
            {w.busy === "status" ? <Loader2Icon className="animate-spin" /> : <PlayIcon />} Resume
          </Button>
        ) : (
          <Button size="sm" variant="outline" onClick={() => void w.sync()} disabled={!!w.busy}>
            {w.busy === "sync" ? <Loader2Icon className="animate-spin" /> : <RefreshCwIcon />} Sync now
          </Button>
        )}
        <Button size="sm" variant="ghost" onClick={onOpen} aria-label={(t.linked === 1 ? "1 issue" : t.linked + " issues") + " of " + t.name + ": show them"}>
          <ListChecksIcon /> {t.linked === 1 ? "1 issue" : t.linked + " issues"}
        </Button>
      </ItemCardActions>
      {question}
    </ItemCard>
  );
}

// ----- the panel beside the list: one tracker and its issues -------------------

export function TrackerPanelLead({ t }: { t: Tracker | null }) {
  return t ? <KindMark kind={t.kind} title={t.kind_title} size={28} /> : null;
}

// The open tracker's row, from the list the section already holds.
export function useOpenTracker(project: string, id: string | null): Tracker | null {
  const trackers = useApi<TrackersPayload>("trackers" + query({ project }), { refresh: 30000 });
  return id ? (trackers.data?.trackers.find((t) => t.id === id) ?? null) : null;
}

export function TrackerDetails({ t, onClose }: { t: Tracker; onClose: () => void }) {
  const w = useTrackerWrites(t);
  const now = useNow();
  const options = useApi<TrackerOptions>("trackers/options", { refresh: false });
  const detail = useApi<TrackerDetail>("trackers/" + encodeURIComponent(t.id), { refresh: 30000 });
  const [edit, setEdit] = useState(false);
  const [remove, setRemove] = useState(false);
  const kind = kindOf(options.data, t.kind);
  const auth = authOf(kind, t.auth);
  const state = trackerState(t);
  const next = nextReadText(t, now);
  const open = openTasksText(t);
  const links = detail.data?.links ?? [];
  return (
    <div className="grid min-w-0 gap-5 text-sm">
      <div className="flex min-w-0 flex-wrap items-center gap-2">
        <StatusBadge status={state.status} label={state.label} />
        <span className="min-w-0 text-[13px] text-muted-foreground anywhere">{t.kind_title + ", read " + everyWords(t.every_minutes)}</span>
      </div>
      <div className="flex flex-wrap gap-2">
        <Button size="sm" variant="outline" onClick={() => void w.sync()} disabled={!!w.busy}>
          {w.busy === "sync" ? <Loader2Icon className="animate-spin" /> : <RefreshCwIcon />} Sync now
        </Button>
        <Button size="sm" variant="ghost" onClick={() => void w.test()} disabled={!!w.busy}>
          {w.busy === "test" ? <Loader2Icon className="animate-spin" /> : <FlaskConicalIcon />} Test
        </Button>
        <Button size="sm" variant="ghost" onClick={() => void w.toggle()} disabled={!!w.busy}>
          {w.paused ? <PlayIcon /> : <PauseIcon />} {w.paused ? "Resume" : "Pause"}
        </Button>
        <Button size="sm" variant="ghost" onClick={() => setEdit(true)}>
          <PencilIcon /> Edit
        </Button>
      </div>

      <section className="grid min-w-0 gap-1.5">
        <SectionHeading as="h3" className="mb-0.5">
          Last read
        </SectionHeading>
        <SyncLine t={t} />
        <p className="pl-[22px] text-[13px] leading-5 text-muted-foreground">{[next, open.text.charAt(0).toUpperCase() + open.text.slice(1)].filter(Boolean).join(". ") + "."}</p>
      </section>

      <section className="min-w-0" aria-label="Issues">
        <SectionHeading as="h3" className="mb-2" count={detail.data ? links.length : undefined}>
          Issues
        </SectionHeading>
        {links.length ? <p className="mb-2 text-[13px] leading-relaxed text-muted-foreground">The issues Hive filed, newest first, and the task each one became.</p> : null}
        {detail.error && !detail.data ? (
          <ErrorNotice error={detail.error} onRetry={() => void detail.reload()} />
        ) : !detail.data ? (
          <SkeletonRows n={3} />
        ) : links.length === 0 ? (
          <p className="text-[13px] leading-relaxed text-muted-foreground">{t.last_sync_ok === null ? "Nothing filed yet. Hive files the open issues that match at its first read." : "No issue has matched yet. Hive files the first one that does."}</p>
        ) : (
          <ul className="grid min-w-0 grid-cols-[minmax(0,1fr)_auto_auto] divide-y rounded-lg border bg-card">
            {links.map((l) => (
              <IssueRow key={l.external_id || l.key} l={l} kindTitle={t.kind_title} />
            ))}
          </ul>
        )}
      </section>

      <section className="min-w-0">
        <SectionHeading as="h3" className="mb-2">
          What it reads
        </SectionHeading>
        <Kv
          className="text-[13px]"
          rows={[
            ["Files tasks in", <ProjectLink key="p" slug={t.project} />],
            [kind?.url.label ?? "Address", <Mono key="u">{t.url}</Mono>],
            [kind?.scope.label ?? "Scope", t.scope ? <Mono key="s">{t.scope}</Mono> : <span key="s" className="text-muted-foreground">every one the filter matches</span>],
            [kind?.filter.label ?? "Filter", t.filter ? <Mono key="f">{t.filter}</Mono> : <span key="f" className="text-muted-foreground">every open issue</span>],
            ["Sign-in", (auth?.label ?? t.auth) + (t.auth_user ? ", as " + t.auth_user : "") + (t.secret_ref ? ", secret from " + t.secret_ref : "")],
            ["Open tasks", "At most " + t.max_open + " at once"],
            ["Priority", priorityWord(t.priority)],
            ["Id", <Mono key="i">{t.id}</Mono>],
          ]}
        />
      </section>

      {/* Removing stands apart at the foot: four actions fit one row of the panel, a fifth wrapped alone under them. */}
      <div className="border-t pt-3">
        <Button size="sm" variant="ghost" className="-ml-2 text-bad hover:text-bad" onClick={() => setRemove(true)}>
          <Trash2Icon /> Remove tracker
        </Button>
      </div>

      {edit ? <TrackerDialog open onOpenChange={(o) => (o ? null : setEdit(false))} options={options} tracker={t} project={t.project} /> : null}
      <Confirm
        open={remove}
        onOpenChange={setRemove}
        title={"Remove " + t.name + "?"}
        description={removeWords(t)}
        action="Remove tracker"
        dismiss="Keep it"
        destructive
        onConfirm={async () => {
          const r = await writes.removeTracker(t.id);
          onClose();
          return r;
        }}
        success={(r) => removedText(t.name, (r as { tasks_kept?: number } | null)?.tasks_kept ?? 0)}
        invalidates={(p) => p === "trackers" || p.startsWith("trackers?") || p.startsWith("trackers/") || p.startsWith("events") || p === "tasks" || p.startsWith("tasks?")}
      />
    </div>
  );
}

// An issue's key as a link to it in its tracker, in a new tab.
function IssueKey({ issue }: { issue: Pick<TrackerIssue, "key" | "url"> }) {
  if (!issue.url) return <span className="font-mono text-xs font-medium">{issue.key}</span>;
  return (
    <a href={issue.url} target="_blank" rel="noreferrer" className="tap-target inline-flex shrink-0 items-center gap-1 rounded-sm font-mono text-xs font-medium text-foreground underline decoration-border underline-offset-2 hover:decoration-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring">
      {issue.key}
      <ExternalLinkIcon className="size-3 text-muted-foreground" aria-hidden />
      <span className="sr-only">(opens in a new tab)</span>
    </a>
  );
}

// One imported issue: its key linking out, its title, the tracker's word
// for its status, and the Hive task it became with that task's status.
function IssueRow({ l, kindTitle }: { l: TrackerLink; kindTitle: string }) {
  // The row shares the list's three columns (the tracker's word, the task, the task's status), so the tasks line up.
  return (
    <li className="col-span-3 grid min-w-0 grid-cols-subgrid items-center gap-x-2 gap-y-1 px-3 py-2.5">
      <p className="col-span-3 flex min-w-0 items-baseline gap-2 text-[13px] leading-5">
        <IssueKey issue={l} />
        <span className="min-w-0 text-foreground anywhere">{l.title}</span>
      </p>
      <span className="min-w-0 text-xs text-muted-foreground anywhere">{issueStatusText(l, kindTitle)}</span>
      <Link href={hrefs.task(l.task_id)} className="tap-target rounded-sm text-xs font-medium text-foreground underline decoration-border underline-offset-2 hover:decoration-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring" aria-label={"Open the task " + l.task_id}>
        {l.task_id}
      </Link>
      <StatusBadge status={l.task_status} size="sm" className="justify-self-start" />
    </li>
  );
}

// ----- add or edit a tracker -----------------------------------------------------

type Loaded<T> = { data?: T; error?: string; reload: () => Promise<unknown> | void };

export function TrackerDialog({ open, onOpenChange, options, tracker, project }: { open: boolean; onOpenChange: (o: boolean) => void; options: Loaded<TrackerOptions>; tracker?: Tracker | null; project?: string }) {
  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent size="reading">
        {!open ? null : options.data ? (
          <TrackerFormBody key={tracker?.id ?? "new"} options={options.data} tracker={tracker ?? null} project={project ?? ""} close={() => onOpenChange(false)} />
        ) : (
          <>
            <DialogHeader>
              <DialogTitle>{tracker ? "Edit " + tracker.name : "Add an issue tracker"}</DialogTitle>
              <DialogDescription>Hive is asking which trackers it can read.</DialogDescription>
            </DialogHeader>
            {options.error ? <ErrorNotice error={options.error} onRetry={() => void options.reload()} /> : <SkeletonRows n={4} />}
          </>
        )}
      </DialogContent>
    </Dialog>
  );
}

// A help text under a field; the web addresses in it are links.
function Help({ text, id }: { text: string; id?: string }) {
  if (!text) return null;
  return (
    <p id={id} className="text-xs leading-relaxed text-muted-foreground anywhere">
      {helpParts(text).map((p, i) =>
        p.href ? (
          <a key={i} href={p.href} target="_blank" rel="noreferrer" className="underline underline-offset-2 hover:text-foreground">
            {p.text}
          </a>
        ) : (
          <span key={i}>{p.text}</span>
        ),
      )}
    </p>
  );
}

// What the hub said when it refused a write: what, why and what to do.
function Refusal({ e }: { e: { error: string; why: string; fix: string } }) {
  return (
    <div role="alert">
      <Notice tone="bad">
        <p className="font-medium">{e.error}</p>
        {e.why ? <p>{e.why}</p> : null}
        {e.fix ? <p>{"What to do: " + e.fix}</p> : null}
      </Notice>
    </div>
  );
}

// What "Try it" found: the tracker's answer and the first issues Hive would
// file, or why it could not be read. Nothing is saved and nothing is filed.
function TryResult({ r }: { r: TrackerTry }) {
  const heading = sampleHeading(r);
  return (
    <div role="status" aria-live="polite" data-try={r.ok ? "ok" : "failed"}>
      {r.ok ? (
        <Notice tone="ok">
          <p className="font-medium">It answers. Nothing is saved or filed yet.</p>
          <p>{r.note}</p>
          {heading ? <p className="mt-2 text-[13px] font-medium">{heading}</p> : null}
          {r.sample.length ? (
            // One key column for the whole list, so the titles start on one line whatever the keys' lengths.
            <ul className="mt-1 grid grid-cols-[auto_minmax(0,1fr)] gap-x-2 gap-y-1">
              {r.sample.map((s) => (
                <li key={s.key} className="col-span-2 grid min-w-0 grid-cols-subgrid items-baseline text-[13px] leading-5">
                  <IssueKey issue={s} />
                  <span className="min-w-0 anywhere">
                    {s.title}
                    {s.status ? <span className="whitespace-nowrap text-xs text-muted-foreground">{" \u00b7 " + s.status}</span> : null}
                  </span>
                </li>
              ))}
            </ul>
          ) : null}
        </Notice>
      ) : (
        <Notice tone="bad">
          <p className="font-medium">Hive could not read it.</p>
          <p>{r.note}</p>
        </Notice>
      )}
    </div>
  );
}

function TrackerFormBody({ options, tracker, project, close }: { options: TrackerOptions; tracker: Tracker | null; project: string; close: () => void }) {
  const projects = useApi<ProjectsPayload>("projects", { refresh: false });
  const all = useApi<TrackersPayload>("trackers", { refresh: false });
  const slugs = (projects.data?.projects ?? []).filter((p) => p.status === "active").map((p) => p.slug);
  const taken = (all.data?.trackers ?? []).filter((t) => t.id !== tracker?.id).map((t) => t.name);
  const [f, setF] = useState<TrackerForm>(() => (tracker ? formFromTracker(tracker) : emptyTrackerForm(options, project)));
  // A new tracker's name follows what it reads until the person writes their own.
  const [named, setNamed] = useState(!!tracker);
  const [touched, setTouched] = useState<"" | "try" | "save">("");
  const [busy, setBusy] = useState<"" | "try" | "save">("");
  const [tried, setTried] = useState<TrackerTry | null>(null);
  const [refused, setRefused] = useState<{ error: string; why: string; fix: string } | null>(null);
  const end = useRef<HTMLDivElement>(null);

  const kind = kindOf(options, f.kind);
  const auth = authOf(kind, f.auth);
  // The name shown: the person's own, or the suggestion for what is read.
  const name = named ? f.name : suggestedName(f.kind, f.scope, taken);
  // With one project there is nothing to pick.
  const form: TrackerForm = { ...f, name, project: f.project || (slugs.length === 1 ? slugs[0] : "") };
  const errors = touched ? validateTrackerForm(form, options, { saving: touched === "save", taken }) : [];
  const projectChoices = form.project && !slugs.includes(form.project) ? [form.project, ...slugs] : slugs;
  const priorities: [number, string][] = PRIORITIES.some(([p]) => String(p) === f.priority) || f.priority === "" ? PRIORITIES : [...PRIORITIES, [Number(f.priority), priorityWord(Number(f.priority)).toLowerCase() + " (" + f.priority + ")"]];

  // A change to what is read makes the last answer stale.
  const set = <K extends keyof TrackerForm>(k: K, v: TrackerForm[K]) => {
    setF((cur) => ({ ...cur, [k]: v }));
    setRefused(null);
    if (k !== "name" && k !== "project" && k !== "every_minutes" && k !== "max_open" && k !== "priority") setTried(null);
  };
  const pickKind = (k: string) => {
    setF((cur) => withKind(cur, k, options));
    setTried(null);
    setRefused(null);
  };

  // The answer of a try, or a refusal, comes into view at the foot of the dialog.
  useEffect(() => {
    if (!tried && !refused) return;
    const box = end.current?.closest<HTMLElement>('[data-slot="dialog-content"]');
    box?.scrollTo({ top: box.scrollHeight });
  }, [tried, refused]);

  const tryIt = async () => {
    setTouched((cur) => cur || "try");
    setRefused(null);
    if (validateTrackerForm(form, options, { saving: false }).length) return;
    setBusy("try");
    try {
      setTried(await writes.tryTracker(trackerInput(form, options)));
    } catch (e) {
      setTried(null);
      setRefused(errorText(e));
    } finally {
      setBusy("");
    }
  };

  const save = async () => {
    setTouched("save");
    setRefused(null);
    if (validateTrackerForm(form, options, { saving: true, taken }).length) return;
    setBusy("save");
    try {
      if (tracker) {
        const patch = trackerPatch(tracker, form, options);
        if (Object.keys(patch).length) await writes.updateTracker(tracker.id, patch);
        toast.success("Saved " + form.name + ".", { description: Object.keys(patch).length ? "Hive uses the new settings from its next read." : "Nothing had changed." });
      } else {
        await writes.addTracker(trackerInput(form, options));
        toast.success("Added " + form.name + ".", { description: "Hive reads it within a few minutes and files what matches as tasks of " + form.project + "." });
      }
      refreshTrackers();
      close();
    } catch (e) {
      setRefused(errorText(e));
    } finally {
      setBusy("");
    }
  };

  const optionsHint = [everyWords(Number(f.every_minutes) || options.defaults.every_minutes), (f.max_open || options.defaults.max_open) + " open tasks at most", priorityWord(Number(f.priority)).toLowerCase() + " priority"].join(", ");

  return (
    <>
      <DialogHeader>
        <DialogTitle>{tracker ? "Edit " + tracker.name : "Add an issue tracker"}</DialogTitle>
        <DialogDescription>Hive reads the open issues that match and files each one as a task of the project you pick. It only reads: nothing changes in the tracker.</DialogDescription>
      </DialogHeader>

      <form
        className="grid min-w-0 gap-4"
        onSubmit={(e) => {
          e.preventDefault();
          void save();
        }}
      >
        <fieldset className="-mb-2 grid min-w-0 gap-2">
          <legend className="mb-1.5 text-sm font-medium">Which tracker</legend>
          {/* Each card spans two rows of this grid (title, description) and shares them with its neighbours,
              so a title that wraps does not push its description below the others'. */}
          <div className="grid min-w-0 grid-cols-2 gap-x-2 sm:grid-cols-3">
            {options.kinds.map((k) => (
              <label
                key={k.kind}
                className={cn(
                  "row-span-2 mb-2 grid min-w-0 cursor-pointer grid-rows-subgrid gap-y-1 rounded-lg border bg-card px-3 py-2.5 text-left transition-colors hover:bg-muted/50",
                  "has-[:checked]:border-primary/60 has-[:checked]:bg-primary/5 has-[:focus-visible]:ring-2 has-[:focus-visible]:ring-ring",
                )}
              >
                <span className="flex min-w-0 items-start gap-2">
                  <input type="radio" name="tracker-kind" value={k.kind} checked={f.kind === k.kind} onChange={() => pickKind(k.kind)} className="mt-[3px] size-3.5 shrink-0 accent-primary" />
                  <span className="min-w-0 text-sm font-medium leading-5 anywhere">{k.title}</span>
                </span>
                <span className="block text-xs leading-snug text-muted-foreground anywhere">{k.about}</span>
              </label>
            ))}
          </div>
        </fieldset>

        {kind ? (
          <div className="grid min-w-0 gap-x-3 gap-y-4 sm:grid-cols-2">
            <div className="grid min-w-0 content-start gap-1.5">
              <Label htmlFor="tracker-url">{kind.url.label}</Label>
              <Input id="tracker-url" type="url" inputMode="url" value={f.url} onChange={(e) => set("url", e.target.value)} placeholder={kind.url.placeholder} spellCheck={false} autoComplete="off" aria-describedby="tracker-url-help" className="font-mono text-[13px]" />
              <Help id="tracker-url-help" text={kind.url.help} />
            </div>
            <div className="grid min-w-0 content-start gap-1.5">
              <Label htmlFor="tracker-scope">
                {kind.scope.label}
                {kind.scope.required ? null : <span className="font-normal text-muted-foreground">(optional)</span>}
              </Label>
              <Input id="tracker-scope" value={f.scope} onChange={(e) => set("scope", e.target.value)} placeholder={kind.scope.placeholder} spellCheck={false} autoComplete="off" aria-describedby="tracker-scope-help" className="font-mono text-[13px]" />
              <Help id="tracker-scope-help" text={kind.scope.help} />
            </div>
            <div className="grid min-w-0 content-start gap-1.5">
              <Label htmlFor="tracker-filter">{kind.filter.label}</Label>
              <Input id="tracker-filter" value={f.filter} onChange={(e) => set("filter", e.target.value)} placeholder={kind.filter.placeholder} spellCheck={false} autoComplete="off" aria-describedby="tracker-filter-help" className="font-mono text-[13px]" />
              <Help id="tracker-filter-help" text={kind.filter.help} />
            </div>
            <div className="grid min-w-0 content-start gap-1.5">
              <Label htmlFor="tracker-auth">How Hive signs in</Label>
              {/* Another kind brings other sign-ins: the select is made anew for it, and takes only one of the kind's own
                  (while its choices change it reports "" for a value it does not list yet). */}
              <Select key={kind.kind} value={f.auth} onValueChange={(v) => (kind.auths.some((a) => a.name === v) ? set("auth", v) : undefined)}>
                <SelectTrigger id="tracker-auth" className="w-full" aria-describedby="tracker-auth-help">
                  <SelectValue />
                </SelectTrigger>
                <SelectContent>
                  {kind.auths.map((a) => (
                    <SelectItem key={a.name} value={a.name}>
                      {a.label}
                    </SelectItem>
                  ))}
                </SelectContent>
              </Select>
              <Help id="tracker-auth-help" text={auth?.help ?? ""} />
            </div>
            {auth?.user_label ? (
              <div className="grid min-w-0 content-start gap-1.5">
                <Label htmlFor="tracker-user">{auth.user_label}</Label>
                <Input id="tracker-user" value={f.auth_user} onChange={(e) => set("auth_user", e.target.value)} placeholder={auth.user_placeholder} spellCheck={false} autoComplete="off" />
              </div>
            ) : null}
            {auth?.secret_label ? (
              <div className={cn("grid min-w-0 content-start gap-1.5", !auth.user_label && "sm:col-span-2")}>
                <Label htmlFor="tracker-secret">{"Where the " + inSentence(auth.secret_label) + " is kept"}</Label>
                <Input id="tracker-secret" value={f.secret_ref} onChange={(e) => set("secret_ref", e.target.value)} placeholder={"e.g. op://Hive/" + (name || "tracker") + "/token"} spellCheck={false} autoComplete="off" aria-describedby="tracker-secret-help" className="font-mono text-[13px]" />
                <p id="tracker-secret-help" className="text-xs leading-relaxed text-muted-foreground anywhere">
                  Where to find it, never the secret itself: <span className="font-mono text-xs">{SECRET_SHAPES}</span>. {"The saved item holds the " + inSentence(auth.secret_label) + " itself."} The 1Password token saved in{" "}
                  <Link href={hrefs.settings("runner")} className="underline underline-offset-2">
                    Settings
                  </Link>{" "}
                  also unlocks op:// references here.
                </p>
              </div>
            ) : null}
            <div className="grid min-w-0 content-start gap-1.5">
              <Label htmlFor="tracker-project">Hive project</Label>
              <Select value={form.project || undefined} onValueChange={(v) => (v ? set("project", v) : undefined)}>
                <SelectTrigger id="tracker-project" className="w-full" aria-describedby="tracker-project-help">
                  <SelectValue placeholder={projects.data ? "Pick a project" : "Loading\u2026"} />
                </SelectTrigger>
                <SelectContent>
                  {projectChoices.map((p) => (
                    <SelectItem key={p} value={p}>
                      {p}
                    </SelectItem>
                  ))}
                </SelectContent>
              </Select>
              <p id="tracker-project-help" className="text-xs leading-relaxed text-muted-foreground">
                The issues become tasks of this project.
              </p>
            </div>
            <div className="grid min-w-0 content-start gap-1.5">
              <Label htmlFor="tracker-name">Name</Label>
              <Input
                id="tracker-name"
                value={name}
                onChange={(e) => {
                  setNamed(true);
                  set("name", e.target.value);
                }}
                placeholder="shop-jira"
                spellCheck={false}
                autoComplete="off"
                aria-describedby="tracker-name-help"
                className="font-mono text-[13px]"
              />
              <p id="tracker-name-help" className="text-xs leading-relaxed text-muted-foreground">
                What this tracker is called in Hive: lowercase letters, digits and dashes.
              </p>
            </div>
          </div>
        ) : null}

        <Disclosure summary={<span className="whitespace-nowrap">Options</span>} hint={<span className="hidden sm:inline">{optionsHint}</span>} contentClassName="grid gap-x-3 gap-y-4 sm:grid-cols-3">
          <div className="grid min-w-0 content-start gap-1.5">
            <Label htmlFor="tracker-every">How often, in minutes</Label>
            <Input id="tracker-every" type="number" inputMode="numeric" min={options.limits.every_minutes[0]} max={options.limits.every_minutes[1]} step={1} value={f.every_minutes} onChange={(e) => set("every_minutes", e.target.value)} aria-describedby="tracker-every-help" className="tnum" />
            <p id="tracker-every-help" className="text-xs leading-relaxed text-muted-foreground">
              {"Hive reads the tracker this often: " + options.limits.every_minutes[0] + " to " + options.limits.every_minutes[1] + " minutes."}
            </p>
          </div>
          <div className="grid min-w-0 content-start gap-1.5">
            <Label htmlFor="tracker-max">Most open tasks at once</Label>
            <Input id="tracker-max" type="number" inputMode="numeric" min={options.limits.max_open[0]} max={options.limits.max_open[1]} step={1} value={f.max_open} onChange={(e) => set("max_open", e.target.value)} aria-describedby="tracker-max-help" className="tnum" />
            <p id="tracker-max-help" className="text-xs leading-relaxed text-muted-foreground">
              When this many of its tasks are open, the other issues wait for room.
            </p>
          </div>
          <div className="grid min-w-0 content-start gap-1.5">
            <Label htmlFor="tracker-priority">Priority of its tasks</Label>
            <Select value={f.priority} onValueChange={(v) => (v ? set("priority", v) : undefined)}>
              <SelectTrigger id="tracker-priority" className="w-full">
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                {priorities.map(([p, label]) => (
                  <SelectItem key={p} value={String(p)}>
                    {label}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
          </div>
        </Disclosure>

        {errors.length ? (
          <div role="alert">
            <Notice tone="warn">
              <ul className="list-disc pl-4">
                {errors.map((e) => (
                  <li key={e}>{e}</li>
                ))}
              </ul>
            </Notice>
          </div>
        ) : null}
        {tried ? <TryResult r={tried} /> : null}
        {refused ? <Refusal e={refused} /> : null}
        <div ref={end} />

        {/* The form is taller than a phone's screen: its buttons stay in view at the foot of the dialog, in one row. */}
        <DialogFooter className="flex-row flex-wrap items-center justify-between gap-2 sm:justify-between">
          <Button type="button" variant="outline" onClick={() => void tryIt()} disabled={!!busy}>
            {busy === "try" ? <Loader2Icon className="animate-spin" /> : <FlaskConicalIcon />}
            Try it
          </Button>
          <span className="flex items-center gap-2">
            <Button type="button" variant="ghost" onClick={close} disabled={busy === "save"}>
              Cancel
            </Button>
            <Button type="submit" disabled={!!busy}>
              {busy === "save" ? <Loader2Icon className="animate-spin" /> : tracker ? <CheckIcon /> : <PlusIcon />}
              {tracker ? "Save" : "Add tracker"}
            </Button>
          </span>
        </DialogFooter>
      </form>
    </>
  );
}
