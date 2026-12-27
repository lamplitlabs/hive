"use client";

// A Work project's own page (`/chat/?project=WP-001`): what it is about,
// what it remembers, a box that starts a session in it, and its sessions.
// Sessions of a project share one memory and each new one is told what the
// others did, so this page is where a piece of work that spans months lives.

import Link from "next/link";
import { useState } from "react";
import { BrainIcon, FolderIcon, FolderOpenIcon, PencilIcon } from "lucide-react";
import { Button } from "@/components/ui/button";
import { WorkBox } from "@/components/chat/work-box";
import { EmptyState, ErrorNotice, SkeletonRows } from "@/components/hive/panel";
import { SessionsAlerts } from "@/components/sessions/landing";
import { useCrumbs } from "@/components/shell/crumbs";
import type { Conversation } from "@/lib/api";
import { hrefs } from "@/lib/nav";
import { PROJECT_EMPTY, PROJECT_SHARES, projectCount, remembersWords } from "@/lib/work-list";
import { PageSessions } from "./work-list";
import { WorkProjectDialog } from "./work-project-dialog";
import { useWorkSessions } from "./use-work-list";

export function WorkProjectPage({ id, onOpen }: { id: string; onOpen: (c: Conversation) => void }) {
  const w = useWorkSessions();
  const [editing, setEditing] = useState(false);
  const group = w.view.projects.find((g) => g.project.id === id);
  const project = group?.project;
  useCrumbs([{ label: "Sessions", href: hrefs.conversations() }, { label: project?.name ?? "Project" }]);

  if (!project)
    return (
      <div className="mx-auto grid w-full min-w-0 max-w-[48rem] gap-6 pt-8 pb-12">
        {w.loading ? (
          <SkeletonRows n={4} />
        ) : w.error ? (
          <ErrorNotice error={w.error} what="project" />
        ) : (
          <EmptyState
            title="This project is not here any more"
            action={
              <Button asChild variant="outline" size="sm">
                <Link href={hrefs.conversations()}>All sessions</Link>
              </Button>
            }
          >
            It was removed. Its sessions are still in your list.
          </EmptyState>
        )}
      </div>
    );

  const rows = group.rows;
  const working = rows.filter((r) => r.mark === "working").length;
  return (
    <div className="mx-auto grid w-full min-w-0 max-w-[48rem] gap-6 pb-12" data-testid="work-project-page">
      <header className="grid min-w-0 gap-3 pt-6 sm:pt-8">
        <div className="flex min-w-0 items-start gap-3">
          <span aria-hidden className="mt-0.5 inline-flex size-10 shrink-0 items-center justify-center rounded-xl bg-accent text-primary">
            <FolderOpenIcon className="size-5" strokeWidth={1.75} />
          </span>
          <div className="min-w-0 flex-1">
            <h1 className="truncate text-2xl font-semibold leading-8 tracking-tight sm:text-[28px] sm:leading-9" title={project.name}>
              {project.name}
            </h1>
            <p className="mt-0.5 text-sm leading-5 text-muted-foreground">{PROJECT_SHARES}</p>
          </div>
          <Button type="button" variant="outline" size="sm" className="shrink-0" onClick={() => setEditing(true)} data-testid="work-project-edit">
            <PencilIcon aria-hidden /> Edit
          </Button>
        </div>
        <a className="w-fit rounded-lg border bg-card px-3 py-2 text-sm font-medium text-primary hover:bg-accent" href={`/connect/?mode=work&source=${encodeURIComponent(project.id)}`}>Share in Hive Connect</a>
        {project.note ? (
          <p className="whitespace-pre-wrap rounded-xl border bg-card px-4 py-3 text-sm leading-relaxed text-foreground anywhere" data-testid="work-project-note-shown">
            {project.note}
          </p>
        ) : (
          <button
            type="button"
            onClick={() => setEditing(true)}
            className="rounded-xl border border-dashed px-4 py-3 text-left text-sm text-muted-foreground hover:border-foreground/30 hover:text-foreground"
          >
            Say what this project is about. Every session in it reads that first.
          </button>
        )}
        <div className="flex min-w-0 flex-wrap items-center gap-x-4 gap-y-1.5 text-[13px] text-muted-foreground">
          <Link
            href={hrefs.memory({ key: project.memory_key })}
            className="inline-flex items-center gap-1.5 font-medium text-link underline-offset-4 hover:underline"
            data-testid="work-project-memory"
          >
            <BrainIcon aria-hidden className="size-3.5" />
            {remembersWords(project.memories)}
          </Link>
          <span className="inline-flex min-w-0 items-center gap-1.5" title={project.folder || undefined}>
            <FolderIcon aria-hidden className="size-3.5 shrink-0" />
            <span className="truncate">{project.folder || "No folder: each session picks its own"}</span>
          </span>
          <span>{projectCount(rows.length)}</span>
        </div>
      </header>
      {/* What is broken (a sign-in that expired), as the Sessions landing says it over its box. */}
      <SessionsAlerts work />
      <WorkBox key={project.id} project={project} onCreated={onOpen} busyElsewhere={working} />
      <section aria-label="Sessions in this project" className="grid min-w-0 gap-2">
        <h2 className="px-1 text-[13px] font-medium text-muted-foreground">Sessions</h2>
        {rows.length ? (
          <PageSessions rows={rows} now={w.now} />
        ) : (
          <p className="rounded-xl border border-dashed px-4 py-5 text-center text-sm text-muted-foreground">{PROJECT_EMPTY} Start one above.</p>
        )}
      </section>
      <WorkProjectDialog open={editing} onOpenChange={setEditing} projects={w.projects} project={project} />
    </div>
  );
}
