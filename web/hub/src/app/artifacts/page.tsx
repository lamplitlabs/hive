"use client";

import { Suspense, useState } from "react";
import { useRouter, useSearchParams } from "next/navigation";
import { ArrowLeftIcon, BriefcaseBusinessIcon, FileTextIcon, ListChecksIcon, PanelsTopLeftIcon, PlusIcon, SearchIcon } from "lucide-react";
import { useCrumbs } from "@/components/shell/crumbs";
import { PageHeader } from "@/components/hive/page-header";
import { SkeletonPage } from "@/components/hive/panel";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Tabs, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { post } from "@/lib/api";
import { useApi } from "@/lib/use-api";
import { cn } from "@/lib/utils";
import { Editor } from "@/components/artifacts/editor";
import { Detail, ReportDetail, SeriesDetail } from "@/components/artifacts/detail";
import { artifactLink, caption, entryKey, filters, seriesPath, type Entry } from "@/components/artifacts/library";
import type { Artifact, Draft, Report, Summary } from "@/components/artifacts/types";

export default function ArtifactsPage() {
  return <Suspense fallback={<SkeletonPage rows={4} />}><Workspace /></Suspense>;
}

const icons = { tracker: BriefcaseBusinessIcon, checklist: ListChecksIcon, app: PanelsTopLeftIcon, report: FileTextIcon };
const colors = {
  tracker: "bg-teal-500/15 text-teal-800 dark:text-teal-300",
  checklist: "bg-violet-500/10 text-violet-700 dark:text-violet-300",
  app: "bg-orange-500/15 text-orange-800 dark:text-orange-300",
  report: "bg-blue-500/10 text-blue-700 dark:text-blue-300",
};

type Page = { reports: Report[]; more: boolean };
const size = 40;

function Workspace() {
  const router = useRouter();
  const id = useSearchParams().get("id") || "";
  const [filter, setFilter] = useState<keyof typeof filters>("all");
  const [query, setQuery] = useState("");
  const [offset, setOffset] = useState(0);
  const [creating, setCreating] = useState(false);
  const library = useApi<{ artifacts: Summary[] }>("artifact-library", { refresh: 5000 });
  const q = query.trim().toLowerCase();
  const showReports = filter === "all" || filter === "report";
  const reports = useApi<Page>(showReports ? `artifact-reports?offset=${offset}&limit=${size}&q=${encodeURIComponent(q)}` : null, { refresh: 30000 });
  const live = (library.data?.artifacts ?? []).filter(item => (filter === "all" || item.kind === filter) && item.title.toLowerCase().includes(q));
  const entries: Entry[] = [...live, ...reports.data?.reports ?? []];
  const selected = entries.find(entry => entryKey(entry) === id);
  // A shared report link can point to an older page, outside the current search.
  const missingReport = !selected && /^(jobs|chat):.+/.test(id);
  const lookup = useApi<Page>(missingReport ? `artifact-reports?q=${encodeURIComponent(id.slice(id.indexOf(":") + 1))}` : null, { refresh: false });
  const report = selected?.kind === "report" ? selected : lookup.data?.reports.find(item => entryKey(item) === id);
  useCrumbs(id ? [{ label: "Artifacts", href: "/artifacts/" }, { label: selected?.title ?? report?.title ?? "Artifact" }] : null);
  const loading = library.loading || reports.loading;
  const error = library.error || reports.error;
  const first = !id && library.data ? entries[0] : undefined;
  const key = id || (first && entryKey(first));
  const currentReport = report || (first?.kind === "report" ? first : undefined);
  const leave = () => router.replace("/artifacts/", { scroll: false });
  function reset() {
    setOffset(0);
    if (id) leave();
  }
  const start = filter === "report" || filter === "all" ? "tracker" : filter;
  const add = <Button onClick={() => setCreating(true)}><PlusIcon /> New artifact</Button>;
  return <>
    <PageHeader title="Artifacts" action={add} />
    <div className={cn("mb-5 flex flex-wrap-reverse items-center justify-between gap-x-5 gap-y-2 border-b", id && "max-md:hidden")}>
      <Tabs value={filter} onValueChange={value => { setFilter(value as keyof typeof filters); reset(); }} className="min-w-0 overflow-x-auto">
        <TabsList aria-label="Filter artifacts" className="gap-3 border-0 sm:gap-5">
          {Object.entries(filters).map(([value, label]) => <TabsTrigger key={value} value={value} className="px-0 text-[13px] sm:text-sm">{label}</TabsTrigger>)}
        </TabsList>
      </Tabs>
      <div className="relative mb-1 w-full sm:w-60">
        <SearchIcon className="absolute top-1/2 left-3 size-4 -translate-y-1/2 text-muted-foreground" />
        <Input type="search" aria-label="Search artifacts" placeholder="Search artifacts" className="pl-9" value={query} maxLength={160} onChange={e => { setQuery(e.target.value); reset(); }} />
      </div>
    </div>
    {error && <p className="mb-4 text-sm text-status-failed" role="alert">{error} <Button variant="outline" size="sm" onClick={() => { void library.reload(); void reports.reload(); }}>Retry</Button></p>}
    <div className="grid items-start gap-5 md:grid-cols-[minmax(230px,29%)_minmax(0,1fr)] lg:gap-7">
      <nav className={cn("min-w-0 space-y-1 md:max-h-[calc(100dvh-14rem)] md:overflow-y-auto md:pr-1", id && "max-md:hidden")} aria-label="Artifacts">
        {entries.map(item => {
          const Icon = icons[item.kind];
          const active = entryKey(item) === key;
          return <button key={entryKey(item)} type="button" aria-current={active ? "true" : undefined}
            className={cn("flex w-full items-center gap-3 rounded-xl p-3 text-left hover:bg-muted focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-inset", active && "md:bg-primary/10 md:hover:bg-primary/15")}
            onClick={() => router.push(artifactLink(entryKey(item)), { scroll: false })}>
            <span className={cn("grid size-10 shrink-0 place-items-center rounded-xl", colors[item.kind])}><Icon className="size-5" /></span>
            <span className="min-w-0"><span title={item.title} className="line-clamp-2 text-sm font-medium wrap-anywhere">{item.title}</span>
              <span className="mt-0.5 block truncate text-[13px] text-muted-foreground">{caption(item)}</span>
            </span>
          </button>;
        })}
        {showReports && (offset > 0 || reports.data?.more) && <div className="flex flex-wrap gap-2 py-2">
          {offset > 0 && <Button size="sm" variant="outline" onClick={() => { leave(); setOffset(offset - size); }}>Newer reports</Button>}
          {reports.data?.more && <Button size="sm" variant="outline" onClick={() => { leave(); setOffset(offset + size); }}>Older reports</Button>}
        </div>}
        {!entries.length && !error && <p className="p-3 text-sm text-muted-foreground" role="status">{loading ? "Loading artifacts…" : q ? "Nothing matches this search." : filter === "report" ? "Reports appear here when sessions or jobs finish." : "No artifacts here yet."}</p>}
      </nav>
      <section aria-label="Open artifact" className={cn("min-w-0 rounded-2xl border bg-card p-4 shadow-card lg:p-6", !id && "max-md:hidden")}>
        <Button size="sm" variant="ghost" className="-ml-2 mb-3 md:hidden" onClick={leave}><ArrowLeftIcon /> All artifacts</Button>
        {key && seriesPath(key) ? <SeriesDetail id={key} key={key} /> : currentReport ? <ReportDetail report={currentReport} /> : missingReport ? <p>{lookup.error || (lookup.loading ? "Loading report…" : "Report not found.")}</p>
          : key ? <Detail key={key} id={key} revision={library.data?.artifacts.find(item => item.id === key)?.revision} refresh={library.reload} leave={leave} />
          : loading ? <SkeletonPage rows={3} />
          : <div className="py-8 text-center"><h2 className="font-medium">{q ? "Try another search" : "Keep work here between sessions"}</h2><p className="mt-1 text-sm text-muted-foreground">Create a job tracker, checklist or app, or ask a Work agent to make one.</p></div>}
      </section>
    </div>
    {creating && <Editor start={start} close={() => setCreating(false)} submit={async (draft: Draft) => {
      const created = await post<Artifact>("artifact-library", draft);
      await library.reload();
      setFilter("all"); setOffset(0); setQuery("");
      router.push(artifactLink(created.id));
    }} />}
  </>;
}
