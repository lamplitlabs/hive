"use client";

// What stands beside a Work session read in plain words: how far the work
// is (the agent's plan as a ticked list, when it keeps one), the files it
// made or changed in the folder, and what it left to look at. One column to
// read from top to bottom - no tabs to open, and no terminal or web page
// coming forward by itself. A picture or the report the transcript points
// at shows here in the column's place until you go back.
//
// The technical view (chat.tsx's Canvas, with its terminal and tabs) is one
// switch away: "Show technical details" in the session's menu.

import type { ReactNode } from "react";
import { ArrowLeftIcon, DownloadIcon } from "lucide-react";
import { PlanList, Workbench, type Bench } from "@/components/chat/canvas";
import { ReportLink } from "@/components/chat/job-evidence";
import { hasReportPage, leftFiles, REPORT_PAGE, reportTip } from "@/components/chat/job-evidence-state";
import { stepInShell } from "@/components/chat/shell-state";
import { ArtifactBody, fileKind } from "@/components/chat/changes";
import { WorkFilesPanel } from "@/components/chat/work-files";
import { WorkArtifactRows } from "@/components/files/file-rows";
import { Button } from "@/components/ui/button";
import { chatArtifactHref, type ChatArtifact, type HarnessStep, type WorkFiles } from "@/lib/api";
import { cn } from "@/lib/utils";

export function WorkSide({
  id,
  label,
  files,
  onChanged,
  artifacts,
  plan,
  bench,
  viewing = "",
  onBack,
  children,
}: {
  id: string;
  label: string;
  files: WorkFiles;
  /** A file was put back: the session's files as the hub answered them. */
  onChanged: (files: WorkFiles) => void;
  artifacts: ChatArtifact[];
  /** The agent's latest plan step; absent hides the Progress list. */
  plan?: HarnessStep | null;
  /** The session's shared terminal: shown here while a step of the owner's waits in it. */
  bench?: Bench;
  /** A file of the session's artifacts to show in the column's place (a question's picture, the report); "" for the column itself. */
  viewing?: string;
  onBack?: () => void;
  /** More for the foot of the column (the session's sub-sessions, when it has some). */
  children?: ReactNode;
}) {
  const box = "enter flex min-h-0 min-w-0 flex-col overflow-hidden rounded-xl border bg-card shadow-card lg:h-full";
  if (viewing) {
    const shown = artifacts.find((a) => a.name === viewing);
    const kind = fileKind(viewing);
    const href = chatArtifactHref(id, viewing);
    return (
      <section className={box} aria-label={label} data-canvas data-testid="work-side">
        <div className="flex min-w-0 items-center gap-2 border-b px-2 py-1.5 text-xs">
          <Button type="button" size="xs" variant="ghost" onClick={onBack} data-testid="work-side-back">
            <ArrowLeftIcon /> Back to the files
          </Button>
          <span className="min-w-0 flex-1 truncate text-right font-medium text-foreground" title={viewing}>
            {viewing}
          </span>
          {shown ? (
            <Button asChild size="xs" variant="outline">
              <a href={href} download={viewing}>
                <DownloadIcon /> Download
              </a>
            </Button>
          ) : null}
        </div>
        {shown ? (
          <div
            tabIndex={0}
            role="group"
            aria-label={viewing}
            className={cn(
              "scroll-thin max-h-[60dvh] min-h-0 min-w-0 flex-1 overflow-auto bg-background/50 lg:max-h-none",
              kind === "html" || kind === "pdf" ? "p-0" : "p-3",
            )}
          >
            <ArtifactBody key={href} href={href} name={viewing} kind={kind} />
          </div>
        ) : (
          <p className="px-3 py-3 text-[13px] text-muted-foreground">{viewing} is not among this session&apos;s files any more.</p>
        )}
      </section>
    );
  }
  const left = leftFiles(artifacts);
  return (
    <section className={box} style={{ animationDelay: "60ms" }} aria-label={label} data-canvas data-testid="work-side">
      <div className="scroll-thin grid max-h-[70dvh] min-h-0 min-w-0 flex-1 content-start gap-4 overflow-y-auto px-3 py-3 lg:max-h-none">
        {plan ? <PlanList step={plan} title="Progress" /> : null}
        {bench && stepInShell(bench.step) ? (
          // Plain words keep the terminal away, except when a step of the
          // person's own waits in it: then it stands here to type in.
          <div className="min-w-0 overflow-hidden rounded-xl border" data-testid="work-side-shell">
            <Workbench bench={bench} entries={[]} plan={null} compact />
          </div>
        ) : null}
        <WorkFilesPanel id={id} files={files} onChanged={onChanged} />
        {hasReportPage(artifacts) ? <ReportLink href={chatArtifactHref(id, REPORT_PAGE)} tip={reportTip("session")} className="justify-self-start px-1 text-[13px]" /> : null}
        {left.length ? (
          <div className="grid min-w-0 gap-1.5">
            <p className="px-1 text-xs font-medium text-muted-foreground">Left for you to look at</p>
            <div className="min-w-0 rounded-lg border">
              <WorkArtifactRows id={id} artifacts={left.map((a) => ({ name: a.name, size: a.size, at: a.modified }))} />
            </div>
          </div>
        ) : null}
        {children}
      </div>
    </section>
  );
}
