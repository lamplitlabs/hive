"use client";

// Work's sessions, listed the way a chat program lists them: the projects
// first, each a folder that opens on its sessions, then the sessions that
// belong to no project under the day or the month they last moved. Every
// session is here, however old, finished or not, so the one from last spring
// opens where it was left; only archiving takes one off the list.
//
// Two faces of one list (lib/work-list.ts): WorkSidebarList is the sidebar's,
// WorkPageList is the Sessions page's on a phone, where there is no sidebar.

import Link from "next/link";
import { usePathname, useSearchParams } from "next/navigation";
import { useState } from "react";
import {
  AppWindowIcon,
  ArchiveIcon,
  CheckIcon,
  ChevronRightIcon,
  FolderIcon,
  FolderOpenIcon,
  LoaderCircleIcon,
  PlusIcon,
} from "lucide-react";
import { Button } from "@/components/ui/button";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { SkeletonRows } from "@/components/hive/panel";
import type { Conversation } from "@/lib/api";
import { hrefs } from "@/lib/nav";
import { cn } from "@/lib/utils";
import {
  MARK_WORD,
  PROJECTS_EMPTY,
  PROJECT_EMPTY,
  SESSIONS_EMPTY,
  SIDEBAR_PROJECT_ROWS,
  isOpen,
  movedAt,
  movedShort,
  projectHref,
  type ListRow,
  type ProjectGroup,
  type RowMark,
} from "@/lib/work-list";
import { WorkProjectDialog } from "./work-project-dialog";
import { useOpenProjects, useWorkSessions } from "./use-work-list";

const focusRing = "focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring";

// A spinner while the agent works, a marigold dot when it waits on you, a
// quiet tick once you finished it.
export function Mark({ mark, className }: { mark: RowMark; className?: string }) {
  if (!mark) return null;
  if (mark === "working")
    return (
      <LoaderCircleIcon
        className={cn("size-3.5 shrink-0 text-primary motion-safe:animate-spin", className)}
        role="img"
        aria-label={MARK_WORD.working}
      >
        <title>{MARK_WORD.working}</title>
      </LoaderCircleIcon>
    );
  if (mark === "finished")
    return (
      <CheckIcon className={cn("size-3.5 shrink-0 text-muted-foreground", className)} role="img" aria-label={MARK_WORD.finished}>
        <title>{MARK_WORD.finished}</title>
      </CheckIcon>
    );
  return (
    <span className={cn("inline-flex size-3.5 shrink-0 items-center justify-center", className)} role="img" aria-label={MARK_WORD.asks} title={MARK_WORD.asks}>
      <span className="size-2 rounded-full bg-you" />
    </span>
  );
}

// What is open now: a session (by ?id=) or a project's page (?project=).
function useHere(rows: Conversation[]) {
  const pathname = usePathname();
  const params = useSearchParams();
  const onChat = pathname === "/chat" || pathname.startsWith("/chat/");
  const id = onChat ? params.get("id") || "" : "";
  const project = onChat && !id ? params.get("project") || "" : "";
  return { id, project, session: id ? (rows.find((c) => c.id === id) ?? null) : null };
}

// ----- the sidebar ------------------------------------------------------------

const sideRow =
  "group relative flex h-8 min-w-0 items-center gap-2 rounded-md text-sm text-foreground/90 transition-colors duration-120 ease-out-soft hover:bg-muted hover:text-foreground motion-reduce:transition-none";
const sideOn = "bg-accent font-medium text-foreground hover:bg-accent";

function SideSession({ r, current, indent, now }: { r: ListRow<Conversation>; current: boolean; indent?: boolean; now: number }) {
  const title = r.c.title || "Untitled";
  return (
    <li className="min-w-0">
      <Link
        href={hrefs.conversations(r.c.id)}
        aria-current={current ? "page" : undefined}
        title={title}
        className={cn(sideRow, focusRing, indent ? "pr-2 pl-[2.375rem]" : "px-2.5", current && sideOn)}
        data-testid="work-side-session"
      >
        {r.c.reusable_agent && <AppWindowIcon className="size-4 shrink-0 text-primary" aria-label="Reusable agent" />}
        <span className={cn("min-w-0 flex-1 truncate", r.mark === "finished" && !current && "text-muted-foreground")}>{title}</span>
        {r.mark ? (
          <Mark mark={r.mark} />
        ) : (
          <span className="hidden shrink-0 text-xs tabular-nums text-muted-foreground group-hover:inline">{movedShort(movedAt(r.c), now)}</span>
        )}
      </Link>
    </li>
  );
}

function SideProject({
  g,
  open,
  current,
  sessionId,
  now,
  onToggle,
}: {
  g: ProjectGroup<Conversation>;
  open: boolean;
  current: boolean;
  sessionId: string;
  now: number;
  onToggle: () => void;
}) {
  const [all, setAll] = useState(false);
  const Icon = open ? FolderOpenIcon : FolderIcon;
  // The open session always shows, even past the first few.
  const cut = all ? g.rows.length : Math.max(SIDEBAR_PROJECT_ROWS, g.rows.findIndex((r) => r.c.id === sessionId) + 1);
  const shown = g.rows.slice(0, cut);
  const left = g.rows.length - shown.length;
  const panel = "work-project-" + g.project.id;
  return (
    <li className="min-w-0" data-testid="work-side-project">
      <div className={cn(sideRow, "pr-2 pl-1 font-medium", current && sideOn)}>
        <button
          type="button"
          aria-expanded={open}
          aria-controls={panel}
          aria-label={(open ? "Fold " : "Unfold ") + g.project.name}
          onClick={onToggle}
          className={cn("inline-flex size-6 shrink-0 items-center justify-center rounded text-muted-foreground hover:text-foreground", focusRing)}
        >
          <ChevronRightIcon aria-hidden className={cn("size-3.5 transition-transform motion-reduce:transition-none", open && "rotate-90")} />
        </button>
        <Link
          href={projectHref(g.project.id)}
          aria-current={current ? "page" : undefined}
          title={g.project.name}
          className={cn("flex h-full min-w-0 flex-1 items-center gap-2 rounded", focusRing)}
        >
          <Icon aria-hidden className="size-4 shrink-0 text-muted-foreground" strokeWidth={1.75} />
          <span className="min-w-0 flex-1 truncate">{g.project.name}</span>
          {!open && g.mark ? <Mark mark={g.mark} /> : <span className="shrink-0 text-xs font-normal tabular-nums text-muted-foreground">{g.rows.length}</span>}
        </Link>
      </div>
      {open ? (
        <ul id={panel} className="grid gap-0.5 pt-0.5" role="list">
          {shown.map((r) => (
            <SideSession key={r.c.id} r={r} current={r.c.id === sessionId} indent now={now} />
          ))}
          {left ? (
            <li>
              <button
                type="button"
                onClick={() => setAll(true)}
                className={cn("flex h-7 w-full items-center rounded-md pr-2 pl-[2.375rem] text-left text-xs text-muted-foreground hover:bg-muted hover:text-foreground", focusRing)}
              >
                {left} more
              </button>
            </li>
          ) : null}
          {!g.rows.length ? <li className="py-1 pr-2 pl-[2.375rem] text-xs text-muted-foreground">{PROJECT_EMPTY}</li> : null}
        </ul>
      ) : null}
    </li>
  );
}

const sideHeading = "px-2.5 text-xs font-medium text-muted-foreground";

// The sidebar's list. On the folded rail it is not shown: the rail keeps a
// Sessions icon, and the list needs the room.
export function WorkSidebarList() {
  const w = useWorkSessions();
  const here = useHere(w.rows);
  const [openIds, setOpen] = useOpenProjects();
  const [adding, setAdding] = useState(false);
  return (
    <div className="grid min-w-0 gap-4 collapsed:hidden" data-testid="work-side-list">
      <nav aria-label="Projects" className="grid min-w-0 gap-1">
        <div className="flex items-center justify-between pr-1">
          <p className={sideHeading}>Projects</p>
          <Tooltip>
            <TooltipTrigger asChild>
              <Button
                variant="ghost"
                size="icon-xs"
                className="text-muted-foreground hover:text-foreground"
                aria-label="New project"
                onClick={() => setAdding(true)}
                data-testid="work-new-project"
              >
                <PlusIcon aria-hidden className="size-3.5" />
              </Button>
            </TooltipTrigger>
            <TooltipContent side="right">New project</TooltipContent>
          </Tooltip>
        </div>
        {w.view.projects.length ? (
          <ul className="grid gap-0.5" role="list">
            {w.view.projects.map((g) => {
              const open = isOpen(openIds, g.project.id, here);
              return (
                <SideProject
                  key={g.project.id}
                  g={g}
                  open={open}
                  current={here.project === g.project.id}
                  sessionId={here.id}
                  now={w.now}
                  onToggle={() => setOpen(g.project.id, !open)}
                />
              );
            })}
          </ul>
        ) : w.loading ? null : (
          <p className="px-2.5 py-1 text-xs leading-relaxed text-muted-foreground">
            {PROJECTS_EMPTY}{" "}
            <button type="button" className="font-medium text-link underline-offset-2 hover:underline" onClick={() => setAdding(true)}>
              New project
            </button>
          </p>
        )}
      </nav>
      <nav aria-label="Sessions" className="grid min-w-0 gap-3">
        {w.loading ? <SkeletonRows n={4} className="px-2.5" /> : null}
        {w.error ? <p className="px-2.5 text-xs text-muted-foreground">Sessions didn&apos;t load.</p> : null}
        {w.view.dated.map((d) => (
          <section key={d.heading} aria-label={d.heading} className="grid min-w-0 gap-1">
            <p className={sideHeading}>{d.heading}</p>
            <ul className="grid gap-0.5" role="list">
              {d.rows.map((r) => (
                <SideSession key={r.c.id} r={r} current={r.c.id === here.id} now={w.now} />
              ))}
            </ul>
          </section>
        ))}
        {!w.loading && !w.error && !w.view.total ? <p className="px-2.5 text-xs leading-relaxed text-muted-foreground">{SESSIONS_EMPTY}</p> : null}
        {w.hasMore ? (
          <button
            type="button"
            onClick={w.more}
            disabled={w.busy}
            className={cn("flex h-8 items-center gap-2 rounded-md px-2.5 text-left text-xs font-medium text-muted-foreground hover:bg-muted hover:text-foreground", focusRing)}
          >
            {w.busy ? <LoaderCircleIcon className="size-3 animate-spin" aria-hidden /> : null}
            Show older
          </button>
        ) : null}
        {w.archived ? (
          <Link
            href={hrefs.conversations() + "?archived=1"}
            className={cn("flex h-8 items-center gap-2 rounded-md px-2.5 text-xs text-muted-foreground hover:bg-muted hover:text-foreground", focusRing)}
          >
            <ArchiveIcon aria-hidden className="size-3.5" />
            Archived ({w.archived})
          </Link>
        ) : null}
      </nav>
      <WorkProjectDialog open={adding} onOpenChange={setAdding} projects={w.projects} />
    </div>
  );
}

// ----- the page (a phone has no sidebar) --------------------------------------

const pageRow =
  "group flex w-full min-w-0 items-center gap-3 px-4 py-3 text-left transition-colors duration-120 ease-out-soft hover:bg-muted/50 focus-visible:bg-muted/50 focus-visible:outline-none motion-reduce:transition-none";
const pageCard = "grid min-w-0 divide-y divide-border overflow-hidden rounded-xl border bg-card shadow-card";
const pageHeading = "px-1 text-[13px] font-medium text-muted-foreground";

// One session on the page: its title, when it last moved, and its mark.
export function PageSession({ r, now, sub }: { r: ListRow<Conversation>; now: number; sub?: string }) {
  const title = r.c.title || "Untitled";
  return (
    <li className="min-w-0">
      <Link href={hrefs.conversations(r.c.id)} className={pageRow} data-testid="work-page-session">
        {r.c.reusable_agent && <AppWindowIcon className="size-4 shrink-0 text-primary" aria-label="Reusable agent" />}
        <span className="grid min-w-0 flex-1 gap-0.5">
          <span className={cn("truncate text-[15px] font-medium leading-5", r.mark === "finished" ? "text-muted-foreground" : "text-foreground")} title={title}>
            {title}
          </span>
          {sub ? <span className="truncate text-[13px] leading-5 text-muted-foreground">{sub}</span> : null}
        </span>
        <Mark mark={r.mark} className="size-4" />
        <span className="shrink-0 text-right text-xs tabular-nums text-muted-foreground">{movedShort(movedAt(r.c), now)}</span>
        <ChevronRightIcon aria-hidden className="size-4 shrink-0 text-muted-foreground/60" />
      </Link>
    </li>
  );
}

export function PageSessions({ rows, now }: { rows: ListRow<Conversation>[]; now: number }) {
  return (
    <ul className={pageCard} role="list">
      {rows.map((r) => (
        <PageSession key={r.c.id} r={r} now={now} />
      ))}
    </ul>
  );
}

// The Sessions page's list below the new-session box. The sidebar holds the
// same list on a wide window, so this one shows where there is no sidebar.
export function WorkPageList({ className }: { className?: string }) {
  const w = useWorkSessions();
  const [adding, setAdding] = useState(false);
  return (
    <div className={cn("grid min-w-0 gap-6", className)} data-testid="work-page-list">
      <section aria-label="Projects" className="grid min-w-0 gap-2">
        <div className="flex items-center justify-between">
          <h2 className={pageHeading}>Projects</h2>
          <button type="button" onClick={() => setAdding(true)} className="inline-flex min-h-9 items-center gap-1 rounded-md px-2 text-xs font-medium text-link hover:bg-muted">
            <PlusIcon aria-hidden className="size-3.5" /> New project
          </button>
        </div>
        {w.view.projects.length ? (
          <ul className={pageCard} role="list">
            {w.view.projects.map((g) => (
              <li key={g.project.id} className="min-w-0">
                <Link href={projectHref(g.project.id)} className={pageRow} data-testid="work-page-project">
                  <FolderIcon aria-hidden className="size-[18px] shrink-0 text-muted-foreground" strokeWidth={1.75} />
                  <span className="min-w-0 flex-1 truncate text-[15px] font-medium leading-5 text-foreground">{g.project.name}</span>
                  <Mark mark={g.mark} className="size-4" />
                  <span className="shrink-0 text-xs tabular-nums text-muted-foreground">{g.rows.length}</span>
                  <ChevronRightIcon aria-hidden className="size-4 shrink-0 text-muted-foreground/60" />
                </Link>
              </li>
            ))}
          </ul>
        ) : w.loading ? null : (
          <p className="rounded-xl border border-dashed px-4 py-4 text-sm text-muted-foreground">{PROJECTS_EMPTY}</p>
        )}
      </section>
      {w.loading ? <SkeletonRows n={4} /> : null}
      {w.view.dated.map((d) => (
        <section key={d.heading} aria-label={d.heading} className="grid min-w-0 gap-2">
          <h2 className={pageHeading}>{d.heading}</h2>
          <PageSessions rows={d.rows} now={w.now} />
        </section>
      ))}
      {w.hasMore ? (
        <Button type="button" variant="outline" size="sm" className="justify-self-start" onClick={w.more} disabled={w.busy}>
          {w.busy ? <LoaderCircleIcon className="animate-spin" aria-hidden /> : null}
          Show older
        </Button>
      ) : null}
      <WorkProjectDialog open={adding} onOpenChange={setAdding} projects={w.projects} />
    </div>
  );
}
