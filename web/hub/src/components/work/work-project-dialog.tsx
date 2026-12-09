"use client";

// A Work project's form: its name, what it is about (every session in it
// reads that first) and the folder its sessions work in. One dialog makes a
// project and edits one; removing it is a second step in the same dialog.

import { useRouter } from "next/navigation";
import { useState } from "react";
import { FolderOpenIcon, Loader2Icon, XIcon } from "lucide-react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Textarea } from "@/components/ui/textarea";
import { showApiError } from "@/components/hive/confirm";
import { FolderBrowser } from "@/components/project/project-dialogs";
import { writes, type WorkProject } from "@/lib/api";
import { plural } from "@/lib/format";
import { hrefs } from "@/lib/nav";
import { folderName } from "@/lib/work";
import { PROJECT_ABOUT_PLACEHOLDER, PROJECT_NAME_MAX, PROJECT_SHARES, projectHref, projectNameProblem } from "@/lib/work-list";
import { refreshWork } from "./use-work-list";

export function WorkProjectDialog({
  open,
  onOpenChange,
  projects,
  project,
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  // Every project, so a name already taken is said before the hub refuses it.
  projects: WorkProject[];
  // The project to edit; without one the dialog makes a new project.
  project?: WorkProject;
}) {
  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="sm:max-w-lg">
        {/* The form lives only while the dialog is open, so each opening starts clean. */}
        {open ? <Form key={project?.id ?? "new"} projects={projects} project={project} onClose={() => onOpenChange(false)} /> : null}
      </DialogContent>
    </Dialog>
  );
}

function Form({ projects, project, onClose }: { projects: WorkProject[]; project?: WorkProject; onClose: () => void }) {
  const router = useRouter();
  const [name, setName] = useState(project?.name ?? "");
  const [note, setNote] = useState(project?.note ?? "");
  const [folder, setFolder] = useState(project?.folder ?? "");
  const [browsing, setBrowsing] = useState(false);
  const [busy, setBusy] = useState(false);
  const [removing, setRemoving] = useState(false);
  const problem = projectNameProblem(name, projects, project?.id);
  const changed = !project || name.trim() !== project.name || note.trim() !== project.note || folder !== project.folder;

  const save = async () => {
    if (problem || busy) return;
    setBusy(true);
    try {
      const input = { name: name.replace(/\s+/g, " ").trim(), note: note.trim(), folder };
      if (project) {
        await writes.updateWorkProject(project.id, input);
        toast.success("Saved. Sessions in " + input.name + " read it from their next message on.");
      } else {
        const r = await writes.createWorkProject(input);
        toast.success(input.name + " is ready. Start its first session.");
        router.push(projectHref(r.project.id));
      }
      refreshWork();
      onClose();
    } catch (e) {
      showApiError(e, project ? "The project was not saved." : "The project was not made.");
    } finally {
      setBusy(false);
    }
  };

  const remove = async () => {
    if (!project || busy) return;
    setBusy(true);
    try {
      const r = await writes.removeWorkProject(project.id);
      toast.success(
        project.name + " is removed." + (r.sessions ? " Its " + plural(r.sessions, "session") + " " + (r.sessions === 1 ? "stays" : "stay") + " in your list." : ""),
      );
      refreshWork();
      onClose();
      router.push(hrefs.conversations());
    } catch (e) {
      showApiError(e, "The project was not removed.");
    } finally {
      setBusy(false);
    }
  };

  if (project && removing)
    return (
      <>
        <DialogHeader>
          <DialogTitle>Remove {project.name}?</DialogTitle>
          <DialogDescription>
            {project.sessions ? "Its " + plural(project.sessions, "session") + " " + (project.sessions === 1 ? "stays" : "stay") + " in your list, on " + (project.sessions === 1 ? "its" : "their") + " own, with everything said in " + (project.sessions === 1 ? "it" : "them") + "." : "It has no sessions."}{" "}
            {project.memories ? "What the project remembers (" + plural(project.memories, "thing") + ") goes with it." : ""} No file in any folder is touched.
          </DialogDescription>
        </DialogHeader>
        <DialogFooter className="gap-2">
          <Button variant="ghost" onClick={() => setRemoving(false)} disabled={busy}>
            Keep the project
          </Button>
          <Button variant="destructive" onClick={() => void remove()} disabled={busy} data-testid="work-project-remove-yes">
            {busy ? <Loader2Icon className="animate-spin" /> : null}
            Remove the project
          </Button>
        </DialogFooter>
      </>
    );

  return (
    <>
      <DialogHeader>
        <DialogTitle>{project ? "Edit the project" : "New project"}</DialogTitle>
        <DialogDescription>{PROJECT_SHARES}</DialogDescription>
      </DialogHeader>
      <form
        className="grid gap-4"
        onSubmit={(e) => {
          e.preventDefault();
          void save();
        }}
      >
        <div className="grid gap-1.5">
          <Label htmlFor="wp-name">Name</Label>
          <Input
            id="wp-name"
            value={name}
            onChange={(e) => setName(e.target.value)}
            placeholder="For example: Tax return 2026"
            maxLength={PROJECT_NAME_MAX}
            autoFocus
            data-testid="work-project-name"
          />
          {name.trim() && problem ? (
            <p className="text-xs text-you-ink" role="status">
              {problem}
            </p>
          ) : null}
        </div>
        <div className="grid gap-1.5">
          <Label htmlFor="wp-note">What is it about?</Label>
          <Textarea
            id="wp-note"
            value={note}
            onChange={(e) => setNote(e.target.value)}
            rows={3}
            placeholder={PROJECT_ABOUT_PLACEHOLDER}
            className="min-h-20 text-sm leading-relaxed"
            maxLength={2000}
            data-testid="work-project-note"
          />
          <p className="text-xs text-muted-foreground">Optional. Every session in the project reads this before your first message.</p>
        </div>
        <div className="grid gap-1.5">
          <Label htmlFor="wp-folder">Folder</Label>
          <div className="flex min-w-0 items-center gap-1.5">
            <Button
              id="wp-folder"
              type="button"
              variant="outline"
              size="sm"
              className="min-w-0 max-w-full font-normal"
              aria-expanded={browsing}
              aria-controls="wp-folder-browser"
              onClick={() => setBrowsing((v) => !v)}
              title={folder || undefined}
            >
              <FolderOpenIcon aria-hidden className={folder ? "text-primary" : undefined} />
              <span className="truncate">{folder ? folderName(folder) : "Pick a folder"}</span>
            </Button>
            {folder ? (
              <Button
                type="button"
                variant="ghost"
                size="icon-sm"
                className="text-muted-foreground hover:text-foreground"
                aria-label={"Clear the folder " + folderName(folder)}
                onClick={() => {
                  setFolder("");
                  setBrowsing(false);
                }}
              >
                <XIcon aria-hidden />
              </Button>
            ) : null}
          </div>
          <p className="text-xs text-muted-foreground">
            {folder ? "New sessions of the project work in " + folder + "." : "Optional. Without one, each session picks its folder or gets one of its own."}
          </p>
          {browsing ? (
            <div className="rounded-lg border px-3 py-3">
              <FolderBrowser
                id="wp-folder-browser"
                mode="work"
                start={folder || "~"}
                onPick={(p) => {
                  setFolder(p);
                  setBrowsing(false);
                }}
                onClose={() => setBrowsing(false)}
              />
            </div>
          ) : null}
        </div>
        <DialogFooter className="items-center gap-2">
          {project ? (
            <Button type="button" variant="ghost" className="mr-auto text-bad hover:text-bad" onClick={() => setRemoving(true)} disabled={busy} data-testid="work-project-remove">
              Remove
            </Button>
          ) : null}
          <Button type="button" variant="ghost" onClick={onClose} disabled={busy}>
            Cancel
          </Button>
          <Button type="submit" disabled={busy || !!problem || !changed} data-testid="work-project-save">
            {busy ? <Loader2Icon className="animate-spin" /> : null}
            {project ? "Save" : "Make the project"}
          </Button>
        </DialogFooter>
      </form>
    </>
  );
}
