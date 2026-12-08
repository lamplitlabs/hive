"use client";

// A Work session's Files tab, in the place of Code's Changes: the folder it
// works in, what it made or changed there, and what Hive holds of the folder
// as it was. A Work session has no branch and no pull request - this list is
// what the owner looks over.

import { FilesIcon, FolderOpenIcon, FolderXIcon, LoaderCircleIcon } from "lucide-react";
import { Button } from "@/components/ui/button";
import { WorkFileRows, useFileOpener } from "@/components/files/file-rows";
import { EmptyState } from "@/components/hive/panel";
import type { WorkFiles } from "@/lib/api";
import { FOLDER_GONE, NOTHING_CHANGED, OWN_FOLDER, changedSummary, filesView, originalsWords } from "@/lib/work";

export function WorkFilesPanel({
  id,
  files,
  onChanged,
}: {
  id: string;
  files: WorkFiles;
  /** A file was put back: the session's files as the hub answered them. */
  onChanged: (files: WorkFiles) => void;
}) {
  const { busy, open } = useFileOpener(id);
  const view = filesView(files);
  return (
    <div className="grid min-w-0 gap-3" data-testid="work-files">
      <div className="flex min-w-0 flex-wrap items-center gap-x-3 gap-y-2">
        <span className="grid min-w-0 flex-1 gap-0.5">
          <span className="text-xs font-medium text-muted-foreground">{files.own ? "Works in" : "Works in your folder"}</span>
          <span className="truncate font-mono text-xs text-foreground" title={files.folder}>
            {files.folder || OWN_FOLDER}
          </span>
        </span>
        {view === "gone" ? null : (
          <Button type="button" size="sm" variant="outline" disabled={!!busy} onClick={() => void open("")} title="Open the folder on the machine Hive runs on">
            {busy === "open:" ? <LoaderCircleIcon className="animate-spin" /> : <FolderOpenIcon />} Open folder
          </Button>
        )}
      </div>
      {view === "gone" ? (
        // The folder was moved, renamed or is on a disk that is not
        // connected: nothing is listed, and nothing can be opened or put back.
        <EmptyState compact icon={<FolderXIcon className="size-[18px]" />}>
          <span data-testid="work-folder-gone">{FOLDER_GONE}</span>
        </EmptyState>
      ) : view === "list" ? (
        <>
          <p className="text-xs text-muted-foreground">{changedSummary(files.changed)}</p>
          <div className="min-w-0 overflow-hidden rounded-lg border bg-card">
            <WorkFileRows id={id} files={files.changed} onRestored={onChanged} />
          </div>
          {files.truncated ? <p className="text-xs text-muted-foreground">More files changed than are listed here. Open the folder to see them all.</p> : null}
        </>
      ) : (
        <EmptyState compact icon={<FilesIcon className="size-[18px]" />}>
          {NOTHING_CHANGED}
        </EmptyState>
      )}
      {view === "gone" ? null : (
        <p className="text-xs leading-relaxed text-muted-foreground" data-testid="work-originals">
          {originalsWords(files)}
        </p>
      )}
    </div>
  );
}
