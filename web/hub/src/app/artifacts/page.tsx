"use client";

import { Suspense, useEffect, useState } from "react";
import { useRouter, useSearchParams } from "next/navigation";
import { ArrowLeftIcon, BriefcaseBusinessIcon, ListChecksIcon, PanelsTopLeftIcon, PlusIcon, SearchIcon } from "lucide-react";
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
import { Detail } from "@/components/artifacts/detail";
import { artifactLink, caption, filters } from "@/components/artifacts/library";
import type { Artifact, Draft, Summary } from "@/components/artifacts/types";
import { isReportKey, reportLink } from "@/components/reports/report-pages-state";

export default function ArtifactsPage() {
  return <Suspense fallback={<SkeletonPage rows={4} />}><ArtifactsScreen /></Suspense>;
}

const icons = { tracker: BriefcaseBusinessIcon, checklist: ListChecksIcon, app: PanelsTopLeftIcon };
const colors = {
  tracker: "bg-teal-500/15 text-teal-800 dark:text-teal-300",
  checklist: "bg-violet-500/10 text-violet-700 dark:text-violet-300",
  app: "bg-orange-500/15 text-orange-800 dark:text-orange-300",
};

// Reports were once listed here: a link copied then opens the report on Reports.
function ArtifactsScreen() {
  const router = useRouter();
  const id = useSearchParams().get("id") || "";
  const moved = isReportKey(id);
  useEffect(() => { if (moved) router.replace(reportLink(id)); }, [moved, id, router]);
  return moved ? <SkeletonPage rows={3} /> : <Workspace />;
}

function Workspace() {
  const router = useRouter();
  const id = useSearchParams().get("id") || "";
  const [filter, setFilter] = useState<keyof typeof filters>("all");
  const [query, setQuery] = useState("");
  const [creating, setCreating] = useState(false);
  const library = useApi<{ artifacts: Summary[] }>("artifact-library", { refresh: 5000 });
  const q = query.trim().toLowerCase();
  const entries = (library.data?.artifacts ?? []).filter(item => (filter === "all" || item.kind === filter) && item.title.toLowerCase().includes(q));
  const selected = library.data?.artifacts.find(item => item.id === id);
  useCrumbs(id ? [{ label: "Artifacts", href: "/artifacts/" }, { label: selected?.title ?? "Artifact" }] : null);
  const { loading, error } = library;
  const key = id || entries[0]?.id;
  const leave = () => router.replace("/artifacts/", { scroll: false });
  function reset() {
    if (id) leave();
  }
  const start = filter === "all" ? "tracker" : filter;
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
    {error && <p className="mb-4 text-sm text-status-failed" role="alert">{error} <Button variant="outline" size="sm" onClick={() => void library.reload()}>Retry</Button></p>}
    <div className="grid items-start gap-5 md:grid-cols-[minmax(230px,29%)_minmax(0,1fr)] lg:gap-7">
      <nav className={cn("min-w-0 space-y-1 md:max-h-[calc(100dvh-14rem)] md:overflow-y-auto md:pr-1", id && "max-md:hidden")} aria-label="Artifacts">
        {entries.map(item => {
          const Icon = icons[item.kind];
          const active = item.id === key;
          return <button key={item.id} type="button" aria-current={active ? "true" : undefined}
            className={cn("flex w-full items-center gap-3 rounded-xl p-3 text-left hover:bg-muted focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-inset", active && "md:bg-primary/10 md:hover:bg-primary/15")}
            onClick={() => router.push(artifactLink(item.id), { scroll: false })}>
            <span className={cn("grid size-10 shrink-0 place-items-center rounded-xl", colors[item.kind])}><Icon className="size-5" /></span>
            <span className="min-w-0"><span title={item.title} className="line-clamp-2 text-sm font-medium wrap-anywhere">{item.title}</span>
              <span className="mt-0.5 block truncate text-[13px] text-muted-foreground">{caption(item)}</span>
            </span>
          </button>;
        })}
        {!entries.length && !error && <p className="p-3 text-sm text-muted-foreground" role="status">{loading ? "Loading artifacts…" : q ? "Nothing matches this search." : "No artifacts here yet."}</p>}
      </nav>
      <section aria-label="Open artifact" className={cn("min-w-0 rounded-2xl border bg-card p-4 shadow-card lg:p-6", !id && "max-md:hidden")}>
        <Button size="sm" variant="ghost" className="-ml-2 mb-3 md:hidden" onClick={leave}><ArrowLeftIcon /> All artifacts</Button>
        {key ? <Detail key={key} id={key} revision={library.data?.artifacts.find(item => item.id === key)?.revision} refresh={library.reload} leave={leave} />
          : loading ? <SkeletonPage rows={3} />
          : <div className="py-8 text-center"><h2 className="font-medium">{q ? "Try another search" : "Keep work here between sessions"}</h2><p className="mt-1 text-sm text-muted-foreground">Create a job tracker, checklist or app, or ask a Work agent to make one.</p></div>}
      </section>
    </div>
    {creating && <Editor start={start} close={() => setCreating(false)} submit={async (draft: Draft) => {
      const created = await post<Artifact>("artifact-library", draft);
      await library.reload();
      setFilter("all"); setQuery("");
      router.push(artifactLink(created.id));
    }} />}
  </>;
}
