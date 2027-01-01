"use client";

import { Suspense, useCallback, useEffect, useMemo, useState } from "react";
import { usePathname, useRouter, useSearchParams } from "next/navigation";
import { ColumnsIcon, ListIcon, PlusIcon, RouteIcon, SearchIcon } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { Tabs, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { ProjectAvatar } from "@/components/hive/avatar";
import { DataTable } from "@/components/hive/data-table";
import { PageHeader } from "@/components/hive/page-header";
import { SidePanel, useOpenItem } from "@/components/hive/side-panel";
import { TrackerDetails, TrackerPanelLead, useOpenTracker } from "@/components/connections/trackers";
import { TrackerStrip } from "@/components/tasks/tracker-strip";
import { EmptyState, ErrorNotice, SkeletonPage, SkeletonRows } from "@/components/hive/panel";
import { SectionHeading } from "@/components/hive/section-heading";
import { useViewMode } from "@/components/hive/view-toggle";
import { PhasesView } from "@/components/tasks/lifecycle";
import { FinishedTail, useFinishedTasks, type Finished } from "@/components/tasks/finished";
import { TaskCard } from "@/components/tasks/task-card";
import { NewTaskDialog } from "@/components/tasks/task-dialogs";
import { TASK_COLUMNS } from "@/components/tasks/task-columns";
import { asksYou, closedWord, COLUMN_LABEL, countOf, finishedScope, groupByColumn, hiddenLine, matchesStatus, matchesText, mergePages, stageCounts, TASK_COLUMNS_ORDER, taskHref, wantsNewTask, workedOn, type TaskColumn } from "@/components/tasks/tasks-state";
import { projectLabel, registeredProjects, TASK_STATUSES, tasksPath, type Org, type Task, type TasksPayload } from "@/lib/api";
import { andList, plural } from "@/lib/format";
import { hrefs } from "@/lib/nav";
import { statusWord } from "@/lib/words";
import { useApi } from "@/lib/use-api";
import { cn } from "@/lib/utils";

export default function TasksPage() {
  return (
    <Suspense fallback={<SkeletonPage rows={3} />}>
      <TasksScreen />
    </Suspense>
  );
}

const NONE: Task[] = [];

// How many finished tasks one request brings: ten under Open, where they
// sit beside the live work (Show finished, a search), thirty once the
// filter is Done, Cancelled or All. Show older asks for as many again.
const finishedPage = (status: string) => (status === "active" ? 10 : 30);

// The status filter keeps today's `status` search param (hrefs.tasks), so
// links from the palette and other pages work unchanged: no param means
// "active" (anything not closed); a status name; or "all". The board shows
// every column whatever the filter; the list narrows to it. The page loads
// the open tasks; done and cancelled ones come from the hub only when the
// owner asks for them (tasks-state.ts finishedScope), newest first, a page
// at a time.
const STATUS_FILTERS: [string, string][] = [
  ["active", "Open"],
  ["review", statusWord("review")],
  ...TASK_STATUSES.filter((s) => s !== "review").map((s): [string, string] => [s, statusWord(s)]),
  ["all", "All"],
];

type View = "board" | "list" | "phases";

// Board or List, remembered per browser under the shared view-mode key
// ("cards" is the board, "table" the list); the board is the default.
// Phases (a project's tasks by lifecycle phase, TASK-141) rides in the URL
// as ?view=phases, so a link can open it.
function useView(phases: boolean, setPhases: (on: boolean) => void): [View, (v: View) => void] {
  const [mode, setMode] = useViewMode("tasks", "cards");
  const set = useCallback(
    (v: View) => {
      if (v === "phases") return setPhases(true);
      setMode(v === "list" ? "table" : "cards");
      if (phases) setPhases(false);
    },
    [setMode, phases, setPhases],
  );
  return [phases ? "phases" : mode === "table" ? "list" : "board", set];
}

// One sentence on the list in view: how many are open and what needs you.
// `active` is the open tasks; `any` says whether the project has a task at all.
function summary(active: Task[], any: boolean): string {
  if (!any) return "";
  if (!active.length) return "No open task right now. Everything you gave the agents is done or cancelled.";
  const review = active.filter(asksYou).length;
  const working = active.filter(workedOn).length;
  const bits = [review ? (review === 1 ? "1 waits for your decision" : review + " wait for your decision") : "", working ? (working === 1 ? "agents are working on 1 right now" : "agents are working on " + working + " right now") : ""].filter(Boolean);
  return plural(active.length, "open task") + (bits.length ? ": " + andList(bits) + "." : ".");
}

// A board column: its heading with the count, then the cards. "Asked you"
// cards carry their marigold edge; the column itself stays quiet. `count`
// is the column's own number when its cards are not all here (Done);
// `empty` stands in for the "Nothing here." line (null leaves it out) and
// `tail` follows the cards.
function BoardColumn({ column, tasks, count, action, empty, tail, showProject, onOpen }: { column: TaskColumn; tasks: Task[]; count?: number; action?: React.ReactNode; empty?: React.ReactNode; tail?: React.ReactNode; showProject: boolean; onOpen: (t: Task) => void }) {
  return (
    <section aria-labelledby={"col-" + column} className="flex min-w-0 flex-col gap-3">
      <SectionHeading as="h2" id={"col-" + column} count={count ?? tasks.length} className="mb-0" action={action}>
        {COLUMN_LABEL[column]}
      </SectionHeading>
      {tasks.length ? (
        <div className="grid min-w-0 gap-3">
          {tasks.map((t) => (
            <TaskCard key={t.id} t={t} showProject={showProject} onOpen={onOpen} compact={column === "done"} />
          ))}
        </div>
      ) : empty !== undefined ? (
        empty
      ) : (
        <p className="rounded-lg border border-dashed px-3 py-4 text-center text-[13px] text-muted-foreground">{column === "review" ? "Nothing waits for you." : "Nothing here."}</p>
      )}
      {tail}
    </section>
  );
}

// The Done column as the page opens: finished tasks only pile up, so they
// stay with the hub until the owner asks for them.
function FinishedHidden({ n, onShow }: { n: number; onShow: () => void }) {
  return (
    <div className="grid justify-items-center gap-2.5 rounded-lg border border-dashed px-3 py-4 text-center text-[13px] text-muted-foreground">
      <p>{hiddenLine(n)}</p>
      <Button size="sm" variant="outline" onClick={onShow}>
        Show finished
      </Button>
    </div>
  );
}

// The quiet button beside a heading that folds the finished tasks away again.
function HideFinished({ onHide }: { onHide: () => void }) {
  return (
    <button type="button" onClick={onHide} aria-label="Hide finished tasks" className="rounded-sm text-[13px] text-link hover:underline focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring/50">
      Hide
    </button>
  );
}

// The Done column of the board: what the hub counts, the finished tasks
// asked for so far, and the way to the older ones.
function doneColumn({ status, counts, finished, searching, onShow, onHide }: { status: string; counts: ReturnType<typeof stageCounts>; finished: Finished; searching: boolean; onShow: () => void; onHide?: () => void }): { count?: number; action?: React.ReactNode; empty?: React.ReactNode; tail?: React.ReactNode } {
  if (finished.asked) {
    const scope = status === "all" ? "closed" : status === "cancelled" ? "cancelled" : "done";
    return {
      // The hub's number; while a search is on its way, the cards that are here.
      count: finished.loading || finished.error ? countOf(counts, scope) : finished.fresh ? finished.total : undefined,
      action: onHide ? <HideFinished onHide={onHide} /> : undefined,
      // While they load, or failed to, the tail says so in the cards' place.
      empty: finished.loading || finished.error ? null : undefined,
      tail: <FinishedTail finished={finished} />,
    };
  }
  // A narrower status (Planned, Asked you...) leaves the column empty, as it reads.
  if (status !== "active" || searching) return {};
  const n = countOf(counts, "done");
  return n ? { count: n, empty: <FinishedHidden n={n} onShow={onShow} /> } : {};
}

function TasksScreen() {
  const sp = useSearchParams();
  const router = useRouter();
  const pathname = usePathname();
  const project = sp.get("project") || "";
  const status = sp.get("status") || "active";
  // A task opens as its conversation on the Chat page; this page only lists.
  // Opening a task means its page on the Sessions page; a session's task opens the session itself.
  const openTask = useCallback((t: Pick<Task, "id" | "origin">) => router.push(taskHref(t)), [router]);
  // The issue tracker open beside the page (?tracker=TRK-001), from the trackers of the page's project filter:
  // one of another project is not open here.
  const [trackerId, setTrackerId] = useOpenItem("tracker");
  const openTracker = useOpenTracker(project, trackerId);
  // Older links opened the task here (`?task=`): send them on.
  const stale = sp.get("task");
  useEffect(() => {
    if (stale) router.replace(hrefs.task(stale));
  }, [stale, router]);
  const [text, setText] = useState("");
  const setParams = useCallback(
    (patch: Record<string, string | null | undefined>) => {
      const q = new URLSearchParams(sp.toString());
      for (const [k, v] of Object.entries(patch)) {
        if (v === null || v === undefined || v === "") q.delete(k);
        else q.set(k, v);
      }
      const s = q.toString();
      router.push(pathname + (s ? "?" + s : ""), { scroll: false });
    },
    [sp, router, pathname],
  );
  const setPhases = useCallback((on: boolean) => setParams({ view: on ? "phases" : null }), [setParams]);
  const [view, setView] = useView(sp.get("view") === "phases", setPhases);
  // /tasks/?new=1 opens the New task dialog on load (other pages link here
  // for it); closing it drops the param so a reload does not reopen it.
  const [creating, setCreating] = useState(false);
  const newParam = sp.get("new");
  // The dismissal holds until the URL has dropped the param (derived state,
  // reset during render), so a later ?new=1 on this same page opens it again.
  const [dismissedNew, setDismissedNew] = useState(false);
  if (dismissedNew && !wantsNewTask(newParam)) setDismissedNew(false);
  const wantsNew = wantsNewTask(newParam) && !dismissedNew;
  const onCreatingChange = (o: boolean) => {
    setCreating(o);
    if (!o && wantsNew) {
      setDismissedNew(true);
      setParams({ new: null });
    }
  };
  // The open tasks of the project in view, newest change first, with the
  // hub's count per status: all the page needs until finished ones are asked for.
  const q = useApi<TasksPayload>(tasksPath({ project, status: "active" }), { refresh: 10000 });
  const org = useApi<Org>("org", { refresh: 60000 });
  // Show finished on the board and in Phases; folded again on Hide.
  const [shown, setShown] = useState(false);
  const finished = useFinishedTasks({ project, scope: finishedScope({ status, view, shown, text }), text, limit: finishedPage(status) });
  const projects = useMemo(() => (org.data ? registeredProjects(org.data).map((p) => ({ slug: p.slug, name: p.name })) : Array.from(new Set((q.data?.tasks ?? []).map((t) => t.project))).map((slug) => ({ slug, name: "" }))), [org.data, q.data]);
  const open = q.data?.tasks ?? NONE;
  // Counts in the filter and the summary follow the project filter, so they
  // describe the list the owner is looking at rather than the whole org.
  const counts = stageCounts(q.data);
  const any = countOf(counts, "all") > 0;
  const searched = useMemo(() => open.filter((x) => matchesText(x, text)), [open, text]);
  // The open tasks and the finished ones asked for, as one list, newest first.
  const withFinished = useMemo(() => mergePages([searched, finished.rows]), [searched, finished.rows]);
  const rows = useMemo(() => {
    if (status === "done" || status === "cancelled") return finished.rows;
    if (status === "all") return withFinished;
    return searched.filter((x) => matchesStatus(x, status));
  }, [status, searched, finished.rows, withFinished]);
  // The board: "active" (the default) shows the four columns with every
  // open task, and in Done the finished ones once asked for; a narrower
  // status shows the same columns with only what matches, so the filter
  // still means something.
  const board = useMemo(() => groupByColumn(status === "active" ? withFinished : rows), [withFinished, rows, status]);
  const by = (s: string) => countOf(counts, s);
  const searching = Boolean(text.trim());
  const filtered = status !== "active" || searching;
  // Finished tasks on their way (or that failed to come) are not "no task".
  const pending = finished.asked && (finished.loading || Boolean(finished.error) || !finished.fresh);
  const done = doneColumn({ status, counts, finished, searching, onShow: () => setShown(true), onHide: shown && status === "active" && !searching ? () => setShown(false) : undefined });
  // How many tasks the filter stands for, the finished ones not loaded yet included.
  const matching = (status === "active" ? withFinished.length : rows.length) + (finished.asked ? Math.max(0, finished.total - finished.rows.length) : 0);
  const empty = any ? (
    filtered ? (
      <>No task matches. Clear the search or pick another status.</>
    ) : (
      <>Every task you gave is done or cancelled. Give the agents a new one.</>
    )
  ) : (
    <>Nothing yet. Give the agents a task: pick the project and say what you want done. The project&apos;s lead agent splits it into steps and reports back in its session.</>
  );
  const emptyTitle = any ? (filtered ? "No task matches" : "No open task") : "No tasks yet";
  const emptyAction =
    any && filtered ? undefined : (
      <Button size="sm" onClick={() => setCreating(true)}>
        <PlusIcon /> New task
      </Button>
    );
  const line = q.data ? summary(open, any) : "The work you gave your agents";
  const projectName = project ? projects.find((p) => p.slug === project) : undefined;
  return (
    // The page's column, and the panel of an open issue tracker. The panel takes the side column (ui/panel.tsx):
    // the shell moves the page over for it and keeps its padding, so the column asks for no room of its own.
    <div className="flex min-w-0 items-start gap-0 lg:-mb-14">
      <div className="min-w-0 flex-1 lg:pb-14">
      <PageHeader
        title="Tasks"
        subtitle={line}
        action={
          <Button onClick={() => setCreating(true)}>
            <PlusIcon /> New task
          </Button>
        }
      />
      <NewTaskDialog open={creating || wantsNew} onOpenChange={onCreatingChange} project={project || undefined} onCreated={openTask} />
      {/* The issue trackers Hive reads into this list: one quiet row; a chip opens its tracker beside the page. */}
      <TrackerStrip project={project} openId={openTracker?.id ?? null} onOpen={setTrackerId} className="mb-4" />
      {/* On a phone the view switch shows its icons alone (the names stay for screen readers and in the tooltip) and the search shares its row, so the filters take two rows, not three. */}
      <div className="mb-5 flex min-w-0 flex-wrap items-center gap-2">
        <Tabs value={view} onValueChange={(v) => setView(v as View)} className="shrink-0">
          <TabsList variant="segmented" aria-label="View">
            <TabsTrigger value="board" title="Board">
              <ColumnsIcon data-icon="inline-start" aria-hidden /> <span className="max-sm:sr-only">Board</span>
            </TabsTrigger>
            <TabsTrigger value="list" title="List">
              <ListIcon data-icon="inline-start" aria-hidden /> <span className="max-sm:sr-only">List</span>
            </TabsTrigger>
            <TabsTrigger value="phases" title="A project's tasks by lifecycle phase">
              <RouteIcon data-icon="inline-start" aria-hidden /> <span className="max-sm:sr-only">Phases</span>
            </TabsTrigger>
          </TabsList>
        </Tabs>
        <Select value={project || "__all"} onValueChange={(v) => setParams({ project: v === "__all" ? null : v })}>
          <SelectTrigger aria-label="Project" className="w-auto max-w-56 max-sm:order-2">
            <SelectValue placeholder="Every project">
              {project ? (
                <>
                  <ProjectAvatar slug={project} name={projectName?.name} size={20} />
                  <span className="truncate">{projectName ? projectLabel(projectName) : project}</span>
                </>
              ) : (
                "Every project"
              )}
            </SelectValue>
          </SelectTrigger>
          <SelectContent>
            <SelectItem value="__all">Every project</SelectItem>
            {projects.map((p) => (
              <SelectItem key={p.slug} value={p.slug}>
                <ProjectAvatar slug={p.slug} name={p.name} size={20} />
                <span className="truncate">{projectLabel(p)}</span>
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
        <Select value={status} onValueChange={(v) => setParams({ status: v === "active" ? null : v })}>
          <SelectTrigger aria-label="Status" className="w-auto max-sm:order-2">
            <SelectValue />
          </SelectTrigger>
          <SelectContent>
            {STATUS_FILTERS.filter(([s]) => s === "active" || s === "all" || s === status || by(s) > 0).map(([s, word]) => (
              <SelectItem key={s} value={s}>
                <span>{word}</span>
                {q.data ? <span className="tnum text-xs text-muted-foreground">{by(s)}</span> : null}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
        <span className="relative min-w-0 flex-1 basis-56 max-sm:basis-40 sm:max-w-xs">
          <SearchIcon className="pointer-events-none absolute top-1/2 left-2.5 size-4 -translate-y-1/2 text-muted-foreground" aria-hidden />
          <Input type="search" aria-label="Search tasks" placeholder="Search tasks" value={text} onChange={(e) => setText(e.target.value)} className="pl-8" />
        </span>
        {q.data && filtered && !pending ? (
          <span className="ml-auto shrink-0 text-[13px] text-muted-foreground tnum max-sm:order-2" aria-live="polite">
            {plural(matching, "task")}
          </span>
        ) : null}
      </div>
      {q.error && !q.data ? (
        <ErrorNotice error={q.error} what="task list" onRetry={() => void q.reload()} />
      ) : !q.data ? (
        <SkeletonRows n={8} />
      ) : view === "phases" ? (
        <PhasesView
          project={project}
          tasks={status === "active" ? withFinished : rows}
          projects={projects.map((p) => ({ slug: p.slug, label: projectLabel(p) }))}
          onPick={(slug) => setParams({ project: slug })}
          finished={finished}
          finishedWord={status === "done" || status === "cancelled" ? undefined : closedWord(counts)}
          whole={searching ? undefined : status === "active" || status === "all" ? ["done", "cancelled"] : status === "done" || status === "cancelled" ? [status] : undefined}
          onShowFinished={status === "active" && !searching ? () => setShown(true) : undefined}
          onHideFinished={shown && status === "active" && !searching ? () => setShown(false) : undefined}
        />
      ) : !rows.length && !pending && !(view === "board" && status === "active" && (withFinished.length || done.empty)) ? (
        <EmptyState icon={<ListIcon className="size-[18px]" />} title={emptyTitle} action={emptyAction}>
          {empty}
        </EmptyState>
      ) : view === "list" ? (
        <div className="grid min-w-0 gap-3">
          {rows.length ? <DataTable columns={TASK_COLUMNS(!project)} rows={rows} rowKey={(t) => t.id} onRow={openTask} initialSort="updated" caption="Tasks" className={cn("rounded-lg", "[&_td]:py-2 [&_tr]:h-11")} /> : null}
          <FinishedTail finished={finished} what={status === "all" ? closedWord(counts) : undefined} />
        </div>
      ) : (
        // `xl:` asks for a window wide enough for the board and the side column (globals.css): beside an open
        // tracker or form the board shows two columns, not four.
        <div className="grid min-w-0 grid-cols-1 gap-5 sm:grid-cols-2 xl:grid-cols-4" aria-label="Task board">
          {TASK_COLUMNS_ORDER.map((c) => (
            <BoardColumn key={c} column={c} tasks={board[c]} showProject={!project} onOpen={openTask} {...(c === "done" ? done : {})} />
          ))}
        </div>
      )}
      </div>
      <SidePanel open={!!openTracker} onClose={() => setTrackerId(null)} width="detail" title={openTracker?.name ?? "Issue tracker"} subtitle={openTracker ? "Files tasks in " + openTracker.project : undefined} lead={<TrackerPanelLead t={openTracker} />}>
        {openTracker ? <TrackerDetails t={openTracker} onClose={() => setTrackerId(null)} /> : null}
      </SidePanel>
    </div>
  );
}
