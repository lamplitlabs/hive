"use client";

// What an open Work session shows of its project: the project's name in the
// header (a link to the project's page), the menu that moves the session
// into a project or out of one, the note the transcript shows when the
// session kept a fact, and the way back for a session that was archived.

import Link from "next/link";
import { useState } from "react";
import { ArchiveRestoreIcon, BrainIcon, CheckIcon, FolderIcon, FolderInputIcon, PlusIcon } from "lucide-react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import {
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuSub,
  DropdownMenuSubContent,
  DropdownMenuSubTrigger,
} from "@/components/ui/dropdown-menu";
import { showApiError } from "@/components/hive/confirm";
import { writes, type Conversation } from "@/lib/api";
import { hrefs } from "@/lib/nav";
import { NO_PROJECT, projectHref } from "@/lib/work-list";
import { rememberedOf, rememberedWhere } from "@/lib/work-memory";
import { WorkProjectDialog } from "./work-project-dialog";
import { refreshWork, useWorkSessions } from "./use-work-list";

// The project's name beside the session's folder; nothing for a session on
// its own or while the projects are still loading.
export function SessionProjectLink({ c }: { c: Pick<Conversation, "work_project"> }) {
  const { projects } = useWorkSessions();
  const p = c.work_project ? projects.find((x) => x.id === c.work_project) : undefined;
  if (!p) return null;
  return (
    <>
      <Link
        href={projectHref(p.id)}
        className="inline-flex min-w-0 items-center gap-1 font-medium text-foreground underline-offset-4 hover:underline"
        title={"Part of the project " + p.name + ": its sessions share one memory"}
        data-testid="work-session-project"
      >
        <FolderIcon className="size-3.5 shrink-0 text-muted-foreground" aria-hidden />
        <span className="truncate">{p.name}</span>
      </Link>
      {/* On a phone the folder wraps to a line of its own, so no dot is left hanging after the project. */}
      <span aria-hidden className="max-sm:hidden">·</span>
    </>
  );
}

// "Move to project" in the session's menu: the projects, "No project", and
// a new one. The session's next message reads the new project's memory.
export function MoveToProject({ c, onMoved }: { c: Pick<Conversation, "id" | "work_project">; onMoved: (r: { conversation: Conversation }) => void }) {
  const { projects } = useWorkSessions();
  const [adding, setAdding] = useState(false);
  const current = c.work_project || "";
  const move = async (to: string) => {
    if (to === current) return;
    try {
      const r = await writes.chatSetWorkProject(c.id, to);
      const name = projects.find((p) => p.id === to)?.name;
      toast.success(name ? "Moved to " + name + ". From its next message it reads what that project remembers." : "Moved out of the project. It keeps everything said in it.");
      refreshWork();
      onMoved(r);
    } catch (e) {
      showApiError(e, "The session was not moved.");
    }
  };
  return (
    <>
      <DropdownMenuSub>
        <DropdownMenuSubTrigger data-testid="work-move">
          <FolderInputIcon /> Move to project
        </DropdownMenuSubTrigger>
        <DropdownMenuSubContent className="max-h-80 w-60 overflow-y-auto p-1.5">
          {projects.map((p) => (
            <DropdownMenuItem key={p.id} onSelect={() => void move(p.id)}>
              <FolderIcon /> <span className="min-w-0 flex-1 truncate">{p.name}</span>
              {current === p.id ? <CheckIcon className="text-primary" aria-label="This session is in it" /> : null}
            </DropdownMenuItem>
          ))}
          {projects.length ? <DropdownMenuSeparator /> : null}
          {current ? <DropdownMenuItem onSelect={() => void move("")}>{NO_PROJECT}</DropdownMenuItem> : null}
          <DropdownMenuItem onSelect={() => setAdding(true)}>
            <PlusIcon /> New project
          </DropdownMenuItem>
        </DropdownMenuSubContent>
      </DropdownMenuSub>
      <WorkProjectDialog open={adding} onOpenChange={setAdding} projects={projects} />
    </>
  );
}

// A fact the session kept by itself, as the transcript shows it: what it
// remembered, where, and the way to the page that lets the owner forget it.
export function RememberedNote({ extra, content }: { extra: Record<string, unknown> | null | undefined; content: string }) {
  const { projects } = useWorkSessions();
  const r = rememberedOf(extra);
  if (!r) return null;
  return (
    <span className="min-w-0 anywhere" data-testid="work-remembered">
      <span className="text-foreground">{r.text || content.replace(/^Remembered:\s*/, "")}</span>{" "}
      <Link href={hrefs.memory({ key: r.key })} className="whitespace-nowrap text-link underline-offset-4 hover:underline">
        {rememberedWhere(r, projects)}
      </Link>
    </span>
  );
}

export function RememberedIcon({ className }: { className?: string }) {
  return <BrainIcon className={className} aria-label="Remembered" />;
}

// An archived Work session comes back as it was left.
export function BringBack({ id, onDone }: { id: string; onDone: (r: { conversation: Conversation }) => void }) {
  const [busy, setBusy] = useState(false);
  return (
    <Button
      type="button"
      size="sm"
      variant="outline"
      disabled={busy}
      data-testid="work-bring-back"
      onClick={async () => {
        setBusy(true);
        try {
          const r = await writes.chatUnarchive(id);
          toast.success("It is back in your list. Carry on where you left it.");
          refreshWork();
          onDone(r);
        } catch (e) {
          showApiError(e, "The session did not come back.");
        } finally {
          setBusy(false);
        }
      }}
    >
      <ArchiveRestoreIcon aria-hidden /> Bring back
    </Button>
  );
}
