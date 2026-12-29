"use client";

import { useState } from "react";
import { useRouter } from "next/navigation";
import { toast } from "sonner";
import { ArrowLeftIcon, FileTextIcon, LinkIcon, SearchIcon } from "lucide-react";
import { useCrumbs } from "@/components/shell/crumbs";
import { SkeletonPage } from "@/components/hive/panel";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { apiHref } from "@/lib/api";
import { copyText } from "@/lib/clipboard";
import { rel } from "@/lib/format";
import { useApi } from "@/lib/use-api";
import { cn } from "@/lib/utils";
import { reportCaption, reportKey, reportLink, reportPagesPath, seriesPath, type Report, type ReportPage } from "./report-pages-state";

const size = 40;

// The page each finished session and job left, and the latest run of each
// schedule: a list beside the page that is open.
export function ReportPages({ id, project }: { id: string; project: string }) {
  const router = useRouter();
  const [query, setQuery] = useState("");
  const [offset, setOffset] = useState(0);
  const q = query.trim();
  const list = useApi<ReportPage>(reportPagesPath({ project, q, offset, limit: size }), { refresh: 30000 });
  const reports = list.data?.reports ?? [];
  const selected = reports.find((r) => reportKey(r) === id);
  // A shared link can point to an older page, outside the current search.
  const missing = !selected && /^(jobs|chat):.+/.test(id);
  const lookup = useApi<ReportPage>(missing ? reportPagesPath({ q: id.slice(id.indexOf(":") + 1) }) : null, { refresh: false });
  const report = selected ?? lookup.data?.reports.find((r) => reportKey(r) === id) ?? (id ? undefined : reports[0]);
  const key = id || (report && reportKey(report));
  useCrumbs(id ? [{ label: "Reports", href: reportLink("", project) }, { label: report?.title ?? "Report" }] : null);
  const leave = () => router.replace(reportLink("", project), { scroll: false });
  function go(next: number) {
    setOffset(next);
    if (id) leave();
  }
  return (
    <>
      <div className={cn("relative mb-4 max-w-sm", id && "max-md:hidden")}>
        <SearchIcon className="pointer-events-none absolute top-1/2 left-3 size-4 -translate-y-1/2 text-muted-foreground" aria-hidden />
        <Input type="search" aria-label="Search report pages" placeholder="Search report pages" className="pl-9" value={query} maxLength={160} onChange={(e) => { setQuery(e.target.value); go(0); }} />
      </div>
      {list.error ? <p className="mb-4 text-sm text-status-failed" role="alert">{list.error} <Button variant="outline" size="sm" onClick={() => void list.reload()}>Retry</Button></p> : null}
      <div className="grid items-start gap-5 md:grid-cols-[minmax(230px,29%)_minmax(0,1fr)] lg:gap-7">
        <nav className={cn("min-w-0 space-y-1 md:max-h-[calc(100dvh-14rem)] md:overflow-y-auto md:pr-1", id && "max-md:hidden")} aria-label="Report pages">
          {reports.map((r) => {
            const active = reportKey(r) === key;
            return (
              <button
                key={reportKey(r)}
                type="button"
                aria-current={active ? "true" : undefined}
                className={cn("flex w-full items-center gap-3 rounded-xl p-3 text-left hover:bg-muted focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-inset", active && "md:bg-primary/10 md:hover:bg-primary/15")}
                onClick={() => router.push(reportLink(reportKey(r), project), { scroll: false })}
              >
                <span className="grid size-10 shrink-0 place-items-center rounded-xl bg-blue-500/10 text-blue-700 dark:text-blue-300"><FileTextIcon className="size-5" aria-hidden /></span>
                <span className="min-w-0">
                  <span title={r.title} className="line-clamp-2 text-sm font-medium wrap-anywhere">{r.title}</span>
                  <span className="mt-0.5 block truncate text-[13px] text-muted-foreground">{reportCaption(r)}</span>
                </span>
              </button>
            );
          })}
          {offset > 0 || list.data?.more ? (
            <div className="flex flex-wrap gap-2 py-2">
              {offset > 0 ? <Button size="sm" variant="outline" onClick={() => go(offset - size)}>Newer</Button> : null}
              {list.data?.more ? <Button size="sm" variant="outline" onClick={() => go(offset + size)}>Show older</Button> : null}
            </div>
          ) : null}
          {!reports.length && !list.error ? <p className="p-3 text-sm text-muted-foreground" role="status">{list.loading ? "Loading reports…" : q ? "Nothing matches this search." : "Reports appear here when sessions or jobs finish."}</p> : null}
        </nav>
        {key || list.loading ? (
          <section aria-label="Open report" className={cn("min-w-0 rounded-2xl border bg-card p-4 shadow-card lg:p-6", !id && "max-md:hidden")}>
            <Button size="sm" variant="ghost" className="-ml-2 mb-3 md:hidden" onClick={leave}><ArrowLeftIcon /> All reports</Button>
            {key && seriesPath(key) ? <SeriesDetail id={key} key={key} />
              : report ? <ReportDetail report={report} />
              : missing ? <p>{lookup.error || (lookup.loading ? "Loading report…" : "Report not found.")}</p>
              : id ? <p>Report not found.</p>
              : <SkeletonPage rows={3} />}
          </section>
        ) : null}
      </div>
    </>
  );
}

// The shared link follows the schedule, not a particular job. Pin an older
// run while reading it, even if a new report arrives during the next refresh.
function SeriesDetail({ id }: { id: string }) {
  const [offset, setOffset] = useState(0);
  const [pinned, setPinned] = useState<Report>();
  const { data, error } = useApi<ReportPage>(seriesPath(id, offset), { refresh: pinned || offset ? false : 15000 });
  const report = pinned ?? data?.reports[0];
  if (error) return <p role="alert">{error}</p>;
  if (!data) return <p role="status">Loading runs…</p>;
  if (!report) return <p>No reports found for this schedule.</p>;
  function page(next: number) { setPinned(undefined); setOffset(next); }
  return <>
    <div className="mb-4 flex flex-wrap items-center gap-2 text-sm">
      <label htmlFor="report-run" className="font-medium">Run</label>
      <select id="report-run" value={pinned?.id ?? ""} className="h-9 max-w-full rounded-md border bg-card px-2"
        onChange={e => setPinned(data.reports.find(item => item.id === e.target.value))}>
        <option value="">{offset ? "First on this page" : "Latest run"}</option>
        {data.reports.map(item => <option key={item.id} value={item.id}>{new Date(item.updated_at).toLocaleString()}</option>)}
      </select>
      {offset > 0 && <Button variant="outline" size="sm" onClick={() => page(offset - 40)}>Newer</Button>}
      {data.more && <Button variant="outline" size="sm" onClick={() => page(offset + 40)}>Older</Button>}
    </div>
    <ReportDetail report={report} link={id} />
  </>;
}

async function copy(href: string) {
  try {
    await copyText(new URL(href, location.origin).href);
    toast.success("Copied link for this Hive");
  } catch {
    toast.error("Couldn’t copy. Allow clipboard access and try again.");
  }
}

function ReportDetail({ report, link }: { report: Report; link?: string }) {
  const path = apiHref(`${report.source}/${encodeURIComponent(report.id)}/artifacts/report.html`);
  const href = reportLink(link ?? reportKey(report));
  return <>
    <header className="mb-4 flex flex-wrap items-center justify-between gap-2">
      <div className="min-w-0 flex-1 basis-52">
        <h2 className="text-lg font-semibold wrap-anywhere">{report.title}</h2>
        <p className="text-sm text-muted-foreground">{reportCaption(report)} · {rel(report.updated_at)}</p>
      </div>
      <Button variant="ghost" size="sm" title="Only works on this Hive" onClick={() => void copy(href)}><LinkIcon /> Copy link</Button>
    </header>
    <iframe title={report.title} src={path} sandbox="allow-scripts" className="h-[65dvh] w-full rounded-lg border bg-white" />
  </>;
}
