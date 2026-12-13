"use client";

// The rows of a Work session's files: what it made or changed in its folder
// (new, changed, removed; how big; when), each with Open, Show in folder,
// Download and - when Hive kept the original - Put back. The session's Files
// tab (components/chat/work-files.tsx) and the Files page (files.tsx) show
// the same rows, so a file reads and acts the same in both.

import { useState } from "react";
import {
  DownloadIcon,
  FileIcon,
  FileSpreadsheetIcon,
  FileTextIcon,
  FolderSearchIcon,
  ImageIcon,
  LoaderCircleIcon,
  PresentationIcon,
  SquareArrowOutUpRightIcon,
  TableIcon,
  Undo2Icon,
  type LucideIcon,
} from "lucide-react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { Confirm, showApiError } from "@/components/hive/confirm";
import { When } from "@/components/hive/who";
import {
  chatArtifactHref,
  chatFileHref,
  downloadable,
  writes,
  type WorkArtifact,
  type WorkFile,
  type WorkFiles,
} from "@/lib/api";
import { sizeText } from "@/lib/format";
import {
  canOpen,
  canPutBack,
  fileKind,
  fileStateTone,
  fileStateWord,
  openedWords,
  putBackWords,
  splitPath,
  type FileKind,
  type FileTone,
} from "@/lib/work";
import { cn } from "@/lib/utils";

const KIND_ICON: Record<FileKind, LucideIcon> = {
  sheet: FileSpreadsheetIcon,
  doc: FileTextIcon,
  slides: PresentationIcon,
  pdf: FileTextIcon,
  data: TableIcon,
  image: ImageIcon,
  text: FileTextIcon,
  file: FileIcon,
};

const STATE_CHIP: Record<FileTone, string> = {
  good: "bg-ok/10 text-ok",
  info: "bg-primary/10 text-primary",
  bad: "bg-bad/10 text-bad",
};

// Open a file (or, with path "", the folder) with its app on the machine
// Hive runs on, or show it in its folder. The hub refuses when the console is
// open on another machine, and says so in its own words.
export function useFileOpener(id: string) {
  const [busy, setBusy] = useState("");
  const open = async (path: string, reveal = false) => {
    const key = (reveal ? "reveal:" : "open:") + path;
    setBusy(key);
    try {
      const r = await writes.chatOpen(id, path, reveal);
      toast.success(openedWords({ reveal, folder: path === "" && !reveal }, r));
    } catch (e) {
      showApiError(e, "Hive could not open that.");
    } finally {
      setBusy("");
    }
  };
  return { busy, open };
}

// A download the hub may refuse (the console is on another machine, the
// file or the folder is gone): ask first, so the refusal shows in the hub's
// own words and the browser never saves it as the file.
async function download(href: string, name: string) {
  try {
    await downloadable(href);
  } catch (e) {
    showApiError(e, "Hive could not download that.");
    return;
  }
  const a = document.createElement("a");
  a.href = href;
  a.download = name;
  document.body.appendChild(a);
  a.click();
  a.remove();
}

// The link keeps its address (copy it, open it in a tab); a click goes
// through the check above.
const checked = (href: string, name: string) => ({
  href,
  download: name,
  onClick: (e: { preventDefault: () => void }) => {
    e.preventDefault();
    void download(href, name);
  },
});

const iconButton = "text-muted-foreground hover:text-foreground";

export function WorkFileRows({
  id,
  files,
  onRestored,
}: {
  id: string;
  files: WorkFile[];
  /** The session's list after a file was put back. */
  onRestored?: (files: WorkFiles) => void;
}) {
  const { busy, open } = useFileOpener(id);
  const [asking, setAsking] = useState<WorkFile | null>(null);
  const words = asking ? putBackWords(asking) : null;
  // Asked under the file's own row, not under the whole list.
  const question = (
    <Confirm
      open={!!asking}
      onOpenChange={(o) => {
        if (!o) setAsking(null);
      }}
      title={words?.title ?? ""}
      description={words?.description}
      action="Put back"
      destructive={asking?.state !== "removed"}
      dismiss="Keep it as it is"
      onConfirm={async () => {
        if (!asking) return;
        const r = await writes.chatRestore(id, asking.path);
        onRestored?.(r.files);
      }}
      success={words?.done ?? "Put back."}
      invalidates={(p) => p.startsWith("chat") || p.startsWith("work/files")}
    >
      {asking ? (
        <p className="flex flex-wrap gap-x-4 gap-y-1 text-[13px]">
          {canOpen(asking) ? (
            <a className="text-link underline-offset-4 hover:underline" {...checked(chatFileHref(id, asking.path), splitPath(asking.path).name)}>
              Download the file as it is now
            </a>
          ) : null}
          <a className="text-link underline-offset-4 hover:underline" {...checked(chatFileHref(id, asking.path, true), "original-" + splitPath(asking.path).name)}>
            Download the original
          </a>
        </p>
      ) : null}
    </Confirm>
  );
  return (
    <>
      <ul className="grid min-w-0 divide-y divide-border" role="list" aria-label="Files made or changed">
        {files.map((f) => {
          const { name, dir } = splitPath(f.path);
          const Icon = KIND_ICON[fileKind(f.path)];
          const openable = canOpen(f);
          return (
            <li key={f.path} className="flex min-w-0 flex-wrap items-center gap-x-3 gap-y-1 px-3 py-2" data-testid="work-file">
              <Icon aria-hidden className={cn("size-[18px] shrink-0", openable ? "text-muted-foreground" : "text-muted-foreground/50")} strokeWidth={1.75} />
              <span className="grid min-w-0 flex-[1_1_9rem] gap-0.5">
                <span className="flex min-w-0 items-center gap-2">
                  <span className={cn("truncate text-sm font-medium text-foreground", !openable && "text-muted-foreground line-through")} title={f.path}>
                    {name}
                  </span>
                  <span className={cn("shrink-0 rounded-full px-1.5 py-px text-[11px] font-medium", STATE_CHIP[fileStateTone(f.state)])}>{fileStateWord(f.state)}</span>
                </span>
                <span className="flex min-w-0 items-center gap-1.5 text-xs text-muted-foreground">
                  {dir ? (
                    <span className="min-w-0 truncate" title={dir}>
                      {dir}
                    </span>
                  ) : null}
                  {dir && openable ? <span aria-hidden>·</span> : null}
                  {openable ? <span className="shrink-0 tnum">{sizeText(f.size)}</span> : null}
                  {f.at ? (
                    <>
                      <span aria-hidden>·</span>
                      <When d={f.at} className="shrink-0" />
                    </>
                  ) : null}
                </span>
              </span>
              <span className="ml-auto flex shrink-0 items-center gap-0.5">
                {openable ? (
                  <>
                    <Button type="button" size="icon-xs" variant="ghost" className={iconButton} aria-label={"Open " + name} title="Open" disabled={!!busy} onClick={() => void open(f.path)}>
                      {busy === "open:" + f.path ? <LoaderCircleIcon className="animate-spin" /> : <SquareArrowOutUpRightIcon />}
                    </Button>
                    <Button type="button" size="icon-xs" variant="ghost" className={iconButton} aria-label={"Show " + name + " in its folder"} title="Show in folder" disabled={!!busy} onClick={() => void open(f.path, true)}>
                      {busy === "reveal:" + f.path ? <LoaderCircleIcon className="animate-spin" /> : <FolderSearchIcon />}
                    </Button>
                    <Button asChild size="icon-xs" variant="ghost" className={iconButton}>
                      <a {...checked(chatFileHref(id, f.path), name)} aria-label={"Download " + name} title="Download">
                        <DownloadIcon />
                      </a>
                    </Button>
                  </>
                ) : null}
                {canPutBack(f) ? (
                  <Button type="button" size="xs" variant="outline" className="ml-1" onClick={() => setAsking(f)} title="Put the file back as it was when the session started">
                    <Undo2Icon /> Put back
                  </Button>
                ) : null}
              </span>
              {asking?.path === f.path ? question : null}
            </li>
          );
        })}
      </ul>
    </>
  );
}

// The files the agent left beside a Work session (a report, a preview): not
// in the folder, so they open in the browser or download.
export function WorkArtifactRows({ id, artifacts }: { id: string; artifacts: WorkArtifact[] }) {
  return (
    <ul className="grid min-w-0 divide-y divide-border" role="list" aria-label="Files the agent left for you">
      {artifacts.map((a) => {
        const Icon = KIND_ICON[fileKind(a.name)];
        return (
          <li key={a.name} className="flex min-w-0 items-center gap-3 px-3 py-2" data-testid="work-artifact">
            <Icon aria-hidden className="size-[18px] shrink-0 text-muted-foreground" strokeWidth={1.75} />
            <span className="grid min-w-0 flex-1 gap-0.5">
              <span className="truncate text-sm font-medium text-foreground" title={a.name}>
                {a.name}
              </span>
              <span className="flex min-w-0 items-center gap-1.5 text-xs text-muted-foreground">
                <span className="shrink-0 tnum">{sizeText(a.size)}</span>
                {a.at ? (
                  <>
                    <span aria-hidden>·</span>
                    <When d={a.at} className="shrink-0" />
                  </>
                ) : null}
              </span>
            </span>
            <span className="flex shrink-0 items-center gap-0.5">
              <Button asChild size="icon-xs" variant="ghost" className={iconButton}>
                <a href={chatArtifactHref(id, a.name)} target="_blank" rel="noreferrer" aria-label={"Open " + a.name + " in a new tab"} title="Open in a new tab">
                  <SquareArrowOutUpRightIcon />
                </a>
              </Button>
              <Button asChild size="icon-xs" variant="ghost" className={iconButton}>
                <a href={chatArtifactHref(id, a.name)} download={a.name} aria-label={"Download " + a.name} title="Download">
                  <DownloadIcon />
                </a>
              </Button>
            </span>
          </li>
        );
      })}
    </ul>
  );
}
