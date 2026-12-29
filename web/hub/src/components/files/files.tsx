"use client";

// Files (Work mode): what every Work session made or changed, session by
// session, newest first. Each group is one session - its title, the folder
// it works in, when it last did something - with the files it changed in
// that folder and the files it left beside the session, and the same
// actions as the session's own Files tab (file-rows.tsx).

import Link from "next/link";
import { useMemo, useState } from "react";
import { useRouter } from "next/navigation";
import { FilesIcon, FolderOpenIcon, FolderXIcon, LoaderCircleIcon, PlusIcon, SearchIcon, XIcon } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { PageHeader } from "@/components/hive/page-header";
import { EmptyState, ErrorNotice, SkeletonRows } from "@/components/hive/panel";
import { StatusBadge } from "@/components/hive/status-badge";
import { When } from "@/components/hive/who";
import { ReportLink } from "@/components/chat/job-evidence";
import { hasReportPage, leftFiles, REPORT_PAGE, reportTip } from "@/components/chat/job-evidence-state";
import { SESSION_STATE_ICON, SESSION_STATE_WORD, sessionState } from "@/components/chat/session-state";
import { chatArtifactHref, type WorkFiles, type WorkFilesResponse, type WorkFilesSession } from "@/lib/api";
import { hrefs } from "@/lib/nav";
import { useApi } from "@/lib/use-api";
import { useMode } from "@/lib/use-mode";
import { FOLDER_GONE, NOTHING_CHANGED, OWN_FOLDER, changedSummary, filesPageSummary, filterWorkSessions, folderGone, folderName, originalsWords, sessionFileCount } from "@/lib/work";
import { WorkArtifactRows, WorkFileRows, useFileOpener } from "./file-rows";

// A session can change a file at any moment: read the list again every 15 s.
const FILES_REFRESH_MS = 15000;

export function FilesPageClient() {
  const q = useApi<WorkFilesResponse>("work/files", { refresh: FILES_REFRESH_MS });
  const [search, setSearch] = useState("");
  const [, setMode] = useMode();
  const router = useRouter();

  // A session's report is no file of its work: it gets a link, not a row.
  const sessions = useMemo(() => (q.data?.sessions ?? []).map((s) => ({ ...s, artifacts: leftFiles(s.artifacts ?? []), report: hasReportPage(s.artifacts) })), [q.data]);
  const shown = useMemo(() => filterWorkSessions(sessions, search), [sessions, search]);

  // A new session from here is a Work one, whatever the console shows now.
  const startSession = () => {
    setMode("work");
    router.push(hrefs.conversations());
  };
  const newSession = (
    <Button onClick={startSession}>
      <PlusIcon /> New session
    </Button>
  );

  return (
    <div className="min-w-0">
      <PageHeader title="Files" subtitle="What your sessions made and changed" action={sessions.length ? newSession : undefined} />
      {q.error && !q.data ? <ErrorNotice error={q.error} what="files" onRetry={() => void q.reload()} /> : null}
      {!q.data ? (
        q.error ? null : (
          <SkeletonRows n={4} />
        )
      ) : sessions.length === 0 ? (
        <EmptyState title="No files yet" icon={<FilesIcon />} action={newSession}>
          Start a session and tell an agent what you need done with your files. What it makes and what it changes shows here: open a file, download it, or put the original back.
        </EmptyState>
      ) : (
        <div className="grid min-w-0 gap-4">
          <div className="flex min-w-0 flex-wrap items-center gap-x-4 gap-y-2">
            <span className="relative min-w-0 flex-1 sm:max-w-sm">
              <SearchIcon className="pointer-events-none absolute top-1/2 left-2.5 size-4 -translate-y-1/2 text-muted-foreground" aria-hidden />
              <Input type="search" aria-label="Filter the files" placeholder="Filter by file, folder or session…" value={search} onChange={(e) => setSearch(e.target.value)} className="h-9 pl-8" />
            </span>
            <span className="text-sm text-muted-foreground" data-testid="files-count">
              {filesPageSummary(shown)}
            </span>
          </div>
          {shown.length === 0 ? (
            <EmptyState
              compact
              title="No file matches"
              icon={<SearchIcon />}
              action={
                <Button size="sm" variant="outline" onClick={() => setSearch("")}>
                  <XIcon /> Clear the filter
                </Button>
              }
            >
              Try other words; every word you type must be in the file&apos;s name, its folder or the session&apos;s title.
            </EmptyState>
          ) : (
            shown.map((s) => <SessionFiles key={s.id} session={s} onChanged={() => void q.reload()} />)
          )}
        </div>
      )}
    </div>
  );
}

// One session's group: the head names the session and its folder, the body
// lists what it changed there and what it left beside the session.
function SessionFiles({ session: row, onChanged }: { session: WorkFilesSession & { report: boolean }; onChanged: () => void }) {
  // A file put back answers with the session's files as they stand now:
  // shown at once, until the next read of the page brings its own.
  const [put, setPut] = useState<{ over: WorkFilesSession; files: WorkFiles } | null>(null);
  const s = put && put.over === row ? { ...row, ...put.files } : row;
  const gone = folderGone(s);
  const { busy, open } = useFileOpener(s.id);
  const state = sessionState(s);
  const kind = SESSION_STATE_ICON[state];
  const count = sessionFileCount(s);
  return (
    <section className="min-w-0 overflow-hidden rounded-xl border bg-card" aria-label={s.title} data-testid="files-session">
      <header className="flex min-w-0 flex-wrap items-center gap-x-3 gap-y-2 px-4 py-3">
        <span className="grid min-w-0 flex-1 gap-0.5">
          <span className="flex min-w-0 items-center gap-2">
            <Link href={hrefs.conversations(s.id)} className="min-w-0 truncate text-sm font-semibold text-foreground underline-offset-4 hover:underline" title={s.title}>
              {s.title}
            </Link>
            {kind ? <StatusBadge size="sm" status={kind} label={SESSION_STATE_WORD[state]} /> : null}
          </span>
          <span className="flex min-w-0 items-center gap-1.5 text-xs text-muted-foreground">
            {s.own ? (
              <span className="min-w-0 truncate">{OWN_FOLDER}</span>
            ) : (
              <span className="min-w-0 truncate font-mono" title={s.folder}>
                {/* On a phone the folder's name: the end of a path says more than its start. */}
                <span className="sm:hidden">{folderName(s.folder)}</span>
                <span className="max-sm:hidden">{s.folder}</span>
              </span>
            )}
            {s.last_at ? (
              <>
                <span aria-hidden>·</span>
                <When d={s.last_at} className="shrink-0" />
              </>
            ) : null}
          </span>
        </span>
        {row.report ? <ReportLink href={chatArtifactHref(s.id, REPORT_PAGE)} tip={reportTip("session")} className="text-[13px]" /> : null}
        {gone ? null : (
          <Button type="button" size="sm" variant="outline" disabled={!!busy} onClick={() => void open("")} title="Open the folder on the machine Hive runs on">
            {busy === "open:" ? <LoaderCircleIcon className="animate-spin" /> : <FolderOpenIcon />}
            {/* On a phone the icon alone, so the session's title keeps its room. */}
            <span className="max-sm:sr-only">Open folder</span>
          </Button>
        )}
      </header>
      {gone ? (
        <p className="flex items-start gap-2 border-t px-4 py-3 text-sm text-muted-foreground" data-testid="files-folder-gone">
          <FolderXIcon aria-hidden className="mt-0.5 size-4 shrink-0" /> {FOLDER_GONE}
        </p>
      ) : null}
      {count === 0 ? (
        gone ? null : <p className="border-t px-4 py-3 text-sm text-muted-foreground">{NOTHING_CHANGED}</p>
      ) : (
        <>
          {s.changed.length ? (
            <div className="min-w-0 border-t">
              <p className="px-4 pt-2.5 pb-1 text-xs font-medium text-muted-foreground">{changedSummary(s.changed)}</p>
              <WorkFileRows
                id={s.id}
                files={s.changed}
                onRestored={(files) => {
                  setPut({ over: row, files });
                  onChanged();
                }}
              />
            </div>
          ) : null}
          {s.artifacts.length ? (
            <div className="min-w-0 border-t">
              <p className="px-4 pt-2.5 pb-1 text-xs font-medium text-muted-foreground">Left for you to look at</p>
              <WorkArtifactRows id={s.id} artifacts={s.artifacts} />
            </div>
          ) : null}
        </>
      )}
      {gone ? null : (
        <p className="border-t bg-muted/40 px-4 py-2 text-xs leading-relaxed text-muted-foreground">
          {s.truncated ? "More files changed than are listed here. Open the folder to see them all. " : ""}
          {originalsWords(s)}
        </p>
      )}
    </section>
  );
}
