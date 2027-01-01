"use client";

import Link from "next/link";
import { useRouter } from "next/navigation";
import { useCallback, useMemo, useState } from "react";
import { ActivityIcon, ArrowRightIcon, BarChart3Icon, ChevronRightIcon, ListChecksIcon, BellIcon, CheckCircle2Icon, FileDiffIcon, FolderGit2Icon, FolderIcon, FunnelIcon, LayoutGridIcon, ListIcon, MessageCircleQuestionIcon, MessageSquareIcon, MessagesSquareIcon, PencilIcon, RadioIcon, ScaleIcon, SearchIcon, ServerIcon, SettingsIcon, TargetIcon, VoteIcon } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { Input } from "@/components/ui/input";
import { Tabs, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { ActivityChart } from "@/components/hive/charts";
import { FeedList, ProposalCard, QuestionCard, workingRows, workingSummary } from "@/components/hive/cards";
import { AmendmentCard, SuggestionCard } from "@/components/board/vote-cards";
import { HygienePanel } from "@/components/hive/hygiene";
import { Clamp } from "@/components/hive/clamp";
import { DataTable } from "@/components/hive/data-table";
import { AnswerPicker, DecideButtons } from "@/components/hive/decide-buttons";
import { DocRev, GateCard, SelfImprovementPanel } from "@/components/hive/evolve";
import { useInbox } from "@/components/hive/inbox";
import { KindTile } from "@/components/hive/kind-tile";
import { ListItem, ListRow, ListRows } from "@/components/hive/list-row";
import { ComputeDecide, ComputeInboxCard } from "@/components/compute/compute";
import { ProposedRecordCard } from "@/components/records/decide-record";
import { DraftCard, RecordDraftPanel } from "@/components/records/draft-panel";
import { GoalProposalCard, GoalProposalPanel } from "./goal-proposal";
import { isGoalProposal, withInboxGoals, withoutGoalProposals } from "./goal-proposal-state";
import { LiveFeed } from "@/components/hive/live-feed";
import { Markdown } from "@/components/hive/markdown";
import { GOAL_ANCHOR, GoalEditor } from "@/components/project/goal";
import { LeadsPanel } from "@/components/project/leads";
import { MachinesPanel } from "@/components/project/machines";
import { healthLines, openTaskRows, pageLines, topThreads } from "@/components/project/project-state";
import { PAGE_ICON } from "@/components/project/page-icons";
import { PagedTail, useDebounced, usePaged } from "@/components/project/board-pages";
import { BOARD_PAGE, boardListPath, cursorOf, finishedChips, hiddenLine, LIVE_SUGGESTIONS, liveChips, liveRows, matchesThread, threadChips, threadStatus, threadStatusLine, type ThreadStatus } from "@/components/project/board-state";
import { alertTone, FUNNEL_HINTS, funnelLine, funnelStages, heldGroups, missingRecordsLine, ruleLine, settledLine } from "@/components/project/funnel-state";
import { AGENTS_DECIDED_HINT, AGENTS_DECIDED_SUMMARY, settledLabel, splitQuestions, waitingNote, whoSettled } from "@/components/project/tabs-state";
import { ToolkitPanel } from "@/components/project/toolkit";
import { Count, Disclosure, EmptyState, ErrorNotice, Kpi, KpiGrid, Kv, Notice, Panel, SkeletonRows, Toolbar } from "@/components/hive/panel";
import { useViewMode, ViewToggle } from "@/components/hive/view-toggle";
import { Avatar, Mono, PostLink, ProjectLink, StatusBadge, ThreadLink, ToneBadge, When, Who } from "@/components/hive/who";
import { ThreadCards, ThreadParticipants, threadTitle } from "@/components/board/sheets";
import { ChatPane } from "@/components/chat/chat-pane";
import { aboutTasks, pickableTasks } from "@/components/chat/about-tasks";
import { CardGrid, ItemCard, ItemCardActions, ItemCardBody, ItemCardHeader, ItemCardKind, ItemCardTitle, SectionHeading } from "@/components/hive/item-card";
import { FinishedTail, useFinishedTasks } from "@/components/tasks/finished";
import { TaskCards } from "@/components/tasks/task-card";
import { NewTaskButton } from "@/components/tasks/task-dialogs";
import { SuggestedWorkPanel, WorkSuggestionCard } from "@/components/tasks/suggested-work";
import { TASK_COLUMNS } from "@/components/tasks/task-columns";
import { badgeStatus, closedWord, countOf, finishedScope, matchesStatus, matchesText, mergePages, sessionOf, stageCounts, stepsLine, taskHref } from "@/components/tasks/tasks-state";
import { kindLabel, RECORD_COLUMNS, RecordCards, RecordSheet } from "@/components/records/records";
import { hrefs, PROJECT_PAGES } from "@/lib/nav";
import { askTitle, questionAnswers } from "@/lib/owner-questions";
import { cn } from "@/lib/utils";
import { num, plural, rel, sentence } from "@/lib/format";
import { agentName, statusWord, threadName } from "@/lib/words";
import { codeDeliveryKpiState } from "@/lib/code-deliveries";
import { api, codeDeliveriesPath, type CodeDeliveriesPayload, type EvolutionArchivePage, isBaselineRow, projectPath, RECORD_KINDS, TASK_STATUSES, tasksPath, type Amendment, type Compute, type Constitution, type Evolution, type EvolutionArchiveRow, type EvolutionFunnel, type Message, type MessagesMeta, type Notices, type Overview, type OwnerQuestion, type ProjectGoalPayload, type ProjectInfo, type ProjectNeeds, type Proposal, type RecordRow, type RecordsPayload, type Suggestion, type SuggestionsPayload, type Task, type TasksPayload, type ThreadRow, type ThreadsPayload, type ClaimsPayload, type Timeline } from "@/lib/api";
import { MESSAGE_FEED, useApi, useFeed, type Loaded } from "@/lib/use-api";
import { showApiError } from "@/components/hive/confirm";
import { archivePagePath, archiveRows, archiveShown, archiveTally } from "@/components/project/evolution-state";

function Wait<T>({ q, rows = 5, children }: { q: Loaded<T>; rows?: number; children: (d: T) => React.ReactNode }) {
  if (q.error && !q.data) return <ErrorNotice error={q.error} onRetry={() => void q.reload()} />;
  if (q.data === undefined) return <SkeletonRows n={rows} />;
  return <>{children(q.data)}</>;
}

// A one-of filter as the segmented control /tasks uses: every choice is
// visible and one tap away, with its count inside. On a phone the row
// scrolls sideways. `you` marks a count that waits for the owner.
function Segments({ label, value, onChange, options, className }: { label: string; value: string; onChange: (v: string) => void; options: { id: string; label: string; n?: number; you?: boolean }[]; className?: string }) {
  return (
    <Tabs value={value} onValueChange={onChange} className={cn("min-w-0 max-w-full", className)}>
      <div className="scroll-strip min-w-0 max-w-full">
        <TabsList aria-label={label}>
          {options.map((o) => (
            <TabsTrigger key={o.id} value={o.id} className="flex-none px-2.5">
              {o.label}
              {o.n !== undefined ? <span className={cn("tnum min-w-4 rounded-full px-1.5 text-xs font-normal leading-5", o.you && o.n ? "bg-you-soft text-you-ink" : "bg-background/70 text-muted-foreground")}>{num(o.n)}</span> : null}
            </TabsTrigger>
          ))}
        </TabsList>
      </div>
    </Tabs>
  );
}

// A search box with its magnifier, like the one on /tasks.
function Search({ label, value, onChange, className }: { label: string; value: string; onChange: (v: string) => void; className?: string }) {
  return (
    <span className={cn("relative min-w-0", className)}>
      <SearchIcon className="pointer-events-none absolute top-1/2 left-2.5 size-4 -translate-y-1/2 text-muted-foreground" aria-hidden />
      <Input type="search" aria-label={label} placeholder={label} value={value} onChange={(e) => onChange(e.target.value)} className="h-9 pl-8" />
    </span>
  );
}

// A quiet "See all" link for a panel's title row.
function SeeAll({ href, children = "See all" }: { href: string; children?: React.ReactNode }) {
  return (
    <Link href={href} className="inline-flex items-center gap-1 font-medium text-primary underline-offset-2 hover:underline">
      {children}
      <ArrowRightIcon className="size-3.5" aria-hidden />
    </Link>
  );
}

// "Prefer the terminal?" - the CLI way, folded under the plain instruction.
function Terminal({ children }: { children: React.ReactNode }) {
  return (
    <Disclosure summary="Prefer the terminal?" className="mt-2 text-left" contentClassName="mt-1.5 text-[13px] leading-relaxed text-muted-foreground">
      {children}
    </Disclosure>
  );
}

const byNewest = <T,>(d: (x: T) => string) => (a: T, b: T) => (d(a) < d(b) ? 1 : d(a) > d(b) ? -1 : 0);
const isActiveTask = (x: Task) => x.status !== "done" && x.status !== "cancelled";
// One empty list for every render, so what is built from it is not rebuilt.
const NO_TASKS: Task[] = [];
const NONE: never[] = [];

// ----- overview -----------------------------------------------------------

// A project's home is one page with no tabs: on the left what needs you,
// who is working and the open tasks; on the right the goal and "In this
// project", the list that opens every other page (Work, Board, Leads and
// tools, Self-improvement, Rules and records, History). What used to be a
// tab each is a row there, so the page says one thing at a time. On a
// phone the list comes right after what needs you, so the way to the other
// pages is never under a long list. The shared board has no tasks, so its
// open threads stand where a project's open tasks do.
// `loop`, `stopped` and `evolution` come from the project's card (the org
// payload), which knows whether self-improvement is on, stopped or not set up.
export function OverviewTab({ slug, canDecide = true, loop, stopped, evolution }: { slug: string; canDecide?: boolean; loop?: string; stopped?: boolean; evolution?: boolean }) {
  const ov = useApi<Overview>(projectPath(slug, "overview"));
  // The open tasks, for who is working on what: finished ones stay with the hub.
  const tasks = useApi<TasksPayload>(tasksPath({ project: slug, status: "active" }));
  const inbox = useInbox();
  const commons = slug === "commons";
  const mine = inbox.forProject(slug);
  // A goal Hive drafted for this project (TASK-117) gets its own panel at the top.
  const goal = mine.proposals.find(isGoalProposal);
  return (
    <Wait q={ov} rows={8}>
      {(o) => {
        const open = (tasks.data?.tasks ?? []).filter(isActiveTask);
        const openTotal = Math.max(tasks.data?.total ?? 0, open.length);
        return (
          <div className="grid gap-x-6 gap-y-8 lg:grid-cols-12">
            <div className="grid min-w-0 content-start gap-8 max-lg:contents lg:col-span-8">
              {goal ? (
                <div className="min-w-0 max-lg:order-1">
                  <GoalProposalPanel slug={slug} g={goal.goal} canDecide={canDecide && goal.can_decide !== false} />
                </div>
              ) : null}
              <div className="min-w-0 max-lg:order-1">
                <NeedsYou slug={slug} mine={withoutGoalProposals(mine)} canDecide={canDecide} />
              </div>
              <section aria-label="Working now" className="min-w-0 max-lg:order-3">
                <SectionHeading icon={RadioIcon} count={o.claims_active || undefined} note={workingSummary(workingRows(o.active_claims, open, slug), o.claims_active)} as="h2">
                  Working now
                </SectionHeading>
                <WorkingRowsList claims={o.active_claims} slug={slug} tasks={open} />
                {o.stale_claims.length ? <StaleClaims claims={o.stale_claims} total={Math.max(o.claims_expired ?? 0, o.stale_claims.length)} slug={slug} /> : null}
              </section>
              {commons ? (
                // The shared board has no tasks: its threads are the work.
                <section aria-label="Open threads" className="min-w-0 max-lg:order-4">
                  <SectionHeading icon={MessagesSquareIcon} count={o.threads_open || undefined} action={<SeeAll href={hrefs.project(slug, "board")}>Open the board</SeeAll>} as="h2">
                    Open threads
                  </SectionHeading>
                  {o.open_threads.length ? (
                    <ThreadRows rows={topThreads(o.open_threads, 5)} slug={slug} />
                  ) : (
                    <p className="rounded-lg border border-dashed px-4 py-3 text-sm leading-relaxed text-muted-foreground">No thread is open. Agents open one when they pick up work or ask each other something.</p>
                  )}
                </section>
              ) : (
                <OpenTasks slug={slug} tasks={open} total={openTotal} loading={tasks.data === undefined && !tasks.error} />
              )}
            </div>
            <aside className="grid min-w-0 content-start gap-8 max-lg:contents lg:col-span-4" aria-label="About this project">
              {commons ? null : (
                <div className="min-w-0 max-lg:order-2">
                  <GoalPanel slug={slug} />
                </div>
              )}
              <ProjectPages slug={slug} commons={commons} openTasks={openTotal} openThreads={o.threads_open} loop={loop} stopped={stopped || mine.questions.some((x) => x.stop)} evolution={evolution} />
            </aside>
          </div>
        );
      }}
    </Wait>
  );
}

// The open tasks, five at most: the ones being worked on first. The Work
// page holds them all, with the sessions beside them.
function OpenTasks({ slug, tasks, total, loading }: { slug: string; tasks: Task[]; total: number; loading: boolean }) {
  const rows = openTaskRows(tasks, 5);
  return (
    <section aria-label="Open tasks" className="min-w-0 max-lg:order-4">
      <SectionHeading icon={ListChecksIcon} count={total || undefined} action={<SeeAll href={hrefs.project(slug, "work")}>All tasks</SeeAll>} as="h2">
        Open tasks
      </SectionHeading>
      {loading ? (
        <SkeletonRows n={3} />
      ) : rows.length ? (
        <ListRows ariaLabel="Open tasks">
          {rows.map((t) => {
            const steps = (t.jobs_total ?? 0) > 0 ? stepsLine(t.jobs_done ?? 0, t.jobs_total ?? 0) + " done" : null;
            return (
              <ListRow
                key={t.id}
                lead={<KindTile kind="task" size={28} title="Task" />}
                title={t.title}
                meta={<span className="rounded-md bg-muted px-1.5 py-px font-mono text-xs">{t.id}</span>}
                status={<StatusBadge status={badgeStatus(t)} size="sm" />}
                time={<When d={t.updated_at} />}
                href={taskHref(t)}
                ariaLabel={"Task " + t.title}
              >
                {steps}
              </ListRow>
            );
          })}
        </ListRows>
      ) : (
        <p className="rounded-lg border border-dashed px-4 py-3 text-sm leading-relaxed text-muted-foreground">No task is open. Say what you want done with New task, and the project&apos;s lead plans it.</p>
      )}
    </section>
  );
}

// "In this project": the pages a project has, one row each, with the line
// that says what is behind it and what is true there now - how many tasks
// and threads are open, whether self-improvement is on, when work was last
// merged. It stands where the tab strip and the Health panel stood.
function ProjectPages({ slug, commons, openTasks, openThreads, loop, stopped, evolution }: { slug: string; commons: boolean; openTasks: number; openThreads: number; loop?: string; stopped?: boolean; evolution?: boolean }) {
  const needs = useApi<ProjectNeeds>(commons ? null : "projects/" + encodeURIComponent(slug) + "/needs", { refresh: 60000 });
  const cd = useApi<CodeDeliveriesPayload>(commons ? null : codeDeliveriesPath({ project: slug, limit: 1 }), { refresh: 60000 });
  const last = cd.data?.deliveries?.[0]?.at ?? null;
  const fits = needs.data ? needs.data.machines.filter((m) => m.fits && m.status === "active").length : null;
  const lines = pageLines({ openTasks, openThreads, machines: commons ? null : fits, needsWords: !!needs.data?.needs, lastMerge: last ? rel(last) : null, loop: commons ? undefined : loop, stopped, evolution: commons ? undefined : evolution });
  return (
    <section aria-label="In this project" className="min-w-0 max-lg:order-2">
      <SectionHeading as="h2">{commons ? "On the shared board" : "In this project"}</SectionHeading>
      <ul className="grid gap-0 rounded-lg border bg-card">
        {PROJECT_PAGES.map((p) => {
          const Icon = PAGE_ICON[p.id];
          const l = lines[p.id];
          const note = l.note ?? p.note;
          return (
            <li key={p.id} className="border-b last:border-b-0">
              <Link
                href={hrefs.project(slug, p.id)}
                aria-label={p.label + ": " + note + (l.count ? ", " + num(l.count) + " open" : "") + (l.state ? ", " + l.state.toLowerCase() : "")}
                className="flex min-h-14 items-center gap-3 px-4 py-2.5 text-sm text-foreground transition-colors first:rounded-t-lg hover:bg-muted/60 focus-visible:bg-muted/60 focus-visible:outline-none"
              >
                <Icon className="size-4 shrink-0 text-muted-foreground" aria-hidden />
                <span className="grid min-w-0 flex-1 gap-px">
                  <span className="truncate font-medium">{p.label}</span>
                  {/* What is true now leads the line (Stopped, On), so a narrow column cuts the fixed words, never the news. */}
                  <span className="truncate text-[13px] leading-snug text-muted-foreground">
                    {l.state ? (
                      <>
                        <span className={l.warn ? "font-medium text-status-failed" : "text-foreground"}>{l.state}</span>
                        {" · "}
                      </>
                    ) : null}
                    <span className={l.warn && l.note ? "text-status-failed" : undefined}>{note}</span>
                  </span>
                </span>
                {l.count ? (
                  <span aria-hidden className="tnum inline-flex h-5 min-w-5 shrink-0 items-center justify-center rounded-full bg-muted px-1.5 text-xs font-semibold text-muted-foreground">
                    {num(l.count)}
                  </span>
                ) : null}
                <ChevronRightIcon className="size-4 shrink-0 text-muted-foreground" aria-hidden />
              </Link>
            </li>
          );
        })}
      </ul>
      {commons ? null : (
        <p className="mt-2 text-[13px] text-muted-foreground">
          <Link href={hrefs.harness({ project: slug, status: "failed" })} className="font-medium text-link underline-offset-2 hover:underline">
            Jobs that failed
          </Link>
          {" "}are on the Runs page.
        </p>
      )}
    </section>
  );
}

// The top three things that wait for the owner here, as rows the owner can
// act on in place; the For you page holds them all, and what was answered.
// Its link always shows (it reads "Answered" when nothing waits): the page
// had a tab of its own, and the Overview is the only way to it now. Every kind the inbox
// knows gets a row; the ones with a yes/no get their buttons.
function NeedsYou({ slug, mine, canDecide, limit = 3, heading = true }: { slug: string; mine: ReturnType<ReturnType<typeof useInbox>["forProject"]>; canDecide: boolean; limit?: number; heading?: boolean }) {
  const [openRecord, setOpenRecord] = useState<RecordRow | null>(null);
  const rows = inboxRows(slug, mine, canDecide, setOpenRecord);
  const shown = limit ? rows.slice(0, limit) : rows;
  const more = rows.length - shown.length;
  const nodes = shown.map((r) => <div key={r.key}>{r.node}</div>);
  return (
    <section aria-label="Needs you" className="min-w-0">
      {heading ? (
        <SectionHeading icon={ScaleIcon} count={mine.total || undefined} action={<SeeAll href={hrefs.project(slug, "for-you")}>{more > 0 ? "See all " + num(rows.length) : rows.length ? "See all" : "Answered"}</SeeAll>} note={mine.agentsDeciding ? plural(mine.agentsDeciding, "question") + " the agents answered themselves" : undefined} as="h2">
          Needs you
        </SectionHeading>
      ) : null}
      {shown.length ? (
        <ListRows ariaLabel="Needs you">{nodes}</ListRows>
      ) : (
        <p className="flex items-center gap-2 rounded-lg border border-dashed px-4 py-3 text-sm leading-relaxed text-muted-foreground">
          <CheckCircle2Icon className="size-4 shrink-0 text-status-done" aria-hidden /> Nothing waits for you here. Agents post a question or a proposal when they need your word.
        </p>
      )}
      <RecordSheet id={openRecord?.id ?? null} project={openRecord?.project} onClose={() => setOpenRecord(null)} />
    </section>
  );
}

// Each inbox item as a ListRow, in the two lines Home uses: the ask alone on
// the first, so it keeps its words; who asked, how long ago and the first
// line of the text on the second; the action that settles it in sight on the
// right. With `expand`, a row opens its full card underneath (the For you
// tab) instead of leaving the page.
type InboxRow = { key: string; node: React.ReactNode };
type Expand = { expanded: string | null; onExpand: (key: string | null) => void };

const TWO_LINES = "min-h-[calc(var(--row-h)+0.75rem)]";

// The second line: who or what, the age, then the text (it goes last, so it
// is what the ellipsis cuts), without its Markdown ticks and stars.
function SecondLine({ who, at, text }: { who: string; at?: string | null; text?: string | null }) {
  const line = (
    <>
      {who}
      {at ? (
        <>
          {" · "}
          <When d={at} />
        </>
      ) : null}
      {text ? " · " + text.replace(/`|\*\*/g, "") : null}
    </>
  );
  // The row's second line is one line that ends in an ellipsis; the reason is
  // what the owner answers on, so it gets three lines on a phone, two on a
  // wider screen, and its whole text as the tooltip.
  const plain = text ? text.replace(/`|\*\*/g, "") : "";
  return (
    <span className="line-clamp-3 whitespace-normal sm:line-clamp-2" title={plain || undefined}>
      {line}
    </span>
  );
}

// agentName() starts a sentence ("The runner", "You"); after "from" it reads
// in lower case.
const inSentence = (who: string) => (who === "The runner" || who === "You" ? who.toLowerCase() : who);

// The cue on a row that leads to an answer box: drawn as a button, but a
// span, since the row's title is the link or the opener.
function inboxRows(slug: string, mine: Omit<ReturnType<ReturnType<typeof useInbox>["forProject"]>, "total" | "agentsDeciding" | "machine" | "provider">, canDecide: boolean, openRecord: (r: RecordRow) => void, expand?: Expand): InboxRow[] {
  const rows: InboxRow[] = [];
  const opener = (key: string, href: string) => (expand ? { onOpen: () => expand.onExpand(expand.expanded === key ? null : key), selected: expand.expanded === key } : { href });
  for (const r of mine.decisions) {
    const key = "d" + r.id;
    rows.push({
      key,
      node: (
        <ListRow
          className={TWO_LINES}
          lead={<KindTile kind="record" waiting title="Record to adopt" />}
          title={r.title}
          status={<StatusBadge status={r.status} size="sm" />}
          onOpen={() => openRecord(r)}
          ariaLabel={"Record proposed: " + r.title}
        >
          <SecondLine who={kindLabel(r.kind) + " " + r.id} at={r.date} text="Open it to adopt or send it back." />
        </ListRow>
      ),
    });
  }
  for (const p of mine.proposals) {
    const key = "p" + p.id;
    const who = p.agent || p.name || p.session || "";
    rows.push({
      key,
      node: (
        <ListRow
          className={TWO_LINES}
          lead={<KindTile kind="proposal" waiting title="Proposal" />}
          title={p.summary}
          actionsVisible
          actions={canDecide && p.can_decide !== false && !isGoalProposal(p) ? <DecideButtons id={p.id} summary={p.summary} canDecide={canDecide} size="xs" className="w-auto justify-end" /> : undefined}
          {...opener(key, hrefs.post(p.slug || slug, p.id))}
          ariaLabel={"Proposal: " + p.summary}
        >
          <SecondLine who={isGoalProposal(p) ? "New project goal" : who ? "Proposal from " + inSentence(agentName(who)) : "Proposal"} at={p.date} text={firstLine(p.proposal_text)} />
        </ListRow>
      ),
    });
  }
  for (const q of mine.questions) {
    const key = "q" + q.id;
    const stop = q.stop === true;
    const who = q.agent || q.name || q.session || "";
    const answers = questionAnswers(q, stop);
    const title = stop ? "Self-improvement stopped. May it carry on?" : q.summary;
    const what = stop ? "Self-improvement paused" : askTitle(q.kind, who ? inSentence(agentName(who)) : "an agent");
    rows.push({
      key,
      node: (
        <ListRow
          className={TWO_LINES}
          lead={<KindTile kind="question" waiting title={stop ? "Self-improvement paused" : "Question for you"} />}
          title={title}
          actionsVisible
          actions={canDecide ? <AnswerPicker id={q.id} summary={title} answers={answers} stop={stop} canDecide={canDecide} size="xs" className="w-auto justify-end" /> : undefined}
          {...opener(key, hrefs.post(q.slug || slug, q.id))}
          ariaLabel={(stop ? "Self-improvement paused: " : "Question for you: ") + title}
        >
          <SecondLine who={q.stale ? what + " · older thread" : what} at={q.date} text={firstLine(q.body)} />
        </ListRow>
      ),
    });
  }
  for (const cr of mine.compute) {
    const key = "c" + cr.id;
    rows.push({
      key,
      node: (
        <ListRow
          className={TWO_LINES}
          lead={<KindTile kind="machine" waiting title="Machine request" />}
          title={"Extra machine for " + (cr.hours === 1 ? "1 hour" : cr.hours + " hours") + (cr.size ? " (" + cr.size + ")" : "")}
          actionsVisible
          actions={canDecide ? <ComputeDecide r={cr} size="xs" /> : undefined}
          {...opener(key, hrefs.compute())}
          ariaLabel={"Machine request: extra machine for " + (cr.hours === 1 ? "1 hour" : cr.hours + " hours") + (cr.size ? " (" + cr.size + ")" : "") + (cr.reason ? ". " + cr.reason : "")}
        >
          <SecondLine who={"Asked by " + inSentence(agentName(cr.requested_by))} at={cr.at} text={cr.reason} />
        </ListRow>
      ),
    });
  }
  for (const w of mine.work) {
    const key = "w" + w.id;
    rows.push({
      key,
      node: (
        <ListRow
          className={TWO_LINES}
          lead={<KindTile kind="work" waiting title="Suggested work" />}
          title={w.title}
          status={<StatusBadge status={w.status} size="sm" />}
          {...opener(key, hrefs.tasks({ project: slug }))}
          ariaLabel={"Suggested work: " + w.title}
        >
          <SecondLine who={"Suggested by " + (w.suggested_by === "human" ? "you" : inSentence(agentName(w.suggested_by)))} at={w.updated_at || w.created_at} text={w.verdict || "Your call: make it a task or let it go."} />
        </ListRow>
      ),
    });
  }
  for (const d of mine.drafts) {
    const key = "r" + d.r.id;
    const what = d.r.id.toLowerCase().includes("evaluator") ? "scoring rules" : "constitution";
    rows.push({
      key,
      node: (
        <ListRow
          className={TWO_LINES}
          lead={<KindTile kind="rule" waiting title="Draft to review" />}
          title={"A new " + what + " to review"}
          {...opener(key, hrefs.project(slug, "evolution"))}
          ariaLabel={"Draft to review: a new " + what + " to review (" + d.r.id + ")"}
        >
          <SecondLine who={d.r.draft?.author ? "Drafted by " + inSentence(agentName(d.r.draft.author)) : "Draft " + d.r.id} at={d.r.draft?.at} text="An agent drafted the project's own text; adopt it or keep the template." />
        </ListRow>
      ),
    });
  }
  for (const st of mine.steps) {
    const key = "s" + st.kind + st.slug;
    rows.push({
      key,
      node: (
        <ListRow
          className={TWO_LINES}
          lead={<KindTile kind="plan" waiting title="Setup step" />}
          title={st.title}
          {...opener(key, hrefs.project(slug, "evolution"))}
          ariaLabel={"Setup step: " + st.title}
        >
          <SecondLine who={st.label} text={st.body} />
        </ListRow>
      ),
    });
  }
  return rows;
}

const firstLine = (t: string | undefined | null): string => sentence((t || "").trim().split(/\r?\n/).find((l) => l.trim()) || "");

// Who is working here, one row per agent: a face, the task or the claim,
// a running badge and how long.
function WorkingRowsList({ claims, slug, tasks }: { claims: Overview["active_claims"]; slug: string; tasks: Task[] }) {
  const rows = workingRows(claims, tasks, slug);
  if (!rows.length) return <p className="rounded-lg border border-dashed px-4 py-3 text-sm leading-relaxed text-muted-foreground">Nobody is working right now. When an agent starts a job or picks up a thread, it shows up here.</p>;
  return (
    <ListRows ariaLabel="Working now">
      {rows.map((r) => {
        const s = r.slug || slug;
        const c = r.claims[0];
        const what = r.task ? r.task.t.title : c ? sentence(c.summary) : "working";
        const since = r.task ? r.task.w.since : c?.date || c?.expires;
        const extra = r.task ? r.claims.length : Math.max(0, r.claims.length - 1);
        return (
          <ListRow
            key={r.key}
            lead={<Avatar seed={r.agent} size={28} />}
            title={what}
            meta={extra ? <span className="tnum">{"+" + plural(extra, "more thing")}</span> : undefined}
            status={<StatusBadge status="running" label="Working" size="sm" />}
            time={since ? <When d={since} /> : undefined}
            href={r.task ? hrefs.task(r.task.t.id) : c ? hrefs.post(s, c.id) : undefined}
            ariaLabel={agentName(r.agent) + " is working on " + what}
          >
            {agentName(r.agent) + (r.task ? " on task " + r.task.t.id : c ? " on " + threadName(c.thread_key) : "")}
          </ListRow>
        );
      })}
    </ListRows>
  );
}

// Claims that outlived their agent: a quiet fold under "Working now" so the
// owner can tell "busy" from "stuck". Each names its thread. The overview
// carries the newest 20 and the count of them all; "Show older" pages the
// rest from GET claims (TASK-205).
function StaleClaims({ claims, total, slug }: { claims: Overview["stale_claims"]; total: number; slug: string }) {
  const first = useMemo(() => {
    const last = claims[claims.length - 1];
    const more = total > claims.length;
    return { rows: claims, total, has_more: more, next_before: more ? cursorOf(last as unknown as Record<string, unknown>, "expires", "id") : null };
  }, [claims, total]);
  const pathAfter = useCallback((before: string) => boardListPath(slug, "claims", { limit: BOARD_PAGE, before }), [slug]);
  const paged = usePaged<ClaimsPayload["claims"][number]>({ path: boardListPath(slug, "claims"), pathAfter, rowsKey: "claims", keyOf: claimId, first });
  return (
    <Disclosure className="mt-3 text-sm" summary={(total === 1 ? "1 thing was" : plural(total, "thing") + " were") + " picked up and then went quiet"}>
      <ul className="grid gap-2">
        {paged.rows.map((c) => (
          <li key={c.id} className="flex min-w-0 flex-wrap items-center gap-x-2 gap-y-1 text-[13px] text-muted-foreground">
            <Who row={c} compact />
            <span>on</span>
            <ThreadLink slug={slug} k={c.thread_key} />
            <span>
              , ran out <When d={c.expires} />
            </span>
          </li>
        ))}
      </ul>
      <PagedTail paged={paged} what="" />
    </Disclosure>
  );
}

const claimId = (c: { id: string }) => c.id;

// The goal in one paragraph (folded to two lines) and the Edit button; the
// full panel with its review lives behind "Edit".
function GoalPanel({ slug }: { slug: string }) {
  const q = useApi<ProjectGoalPayload>(projectPath(slug, "goal"), { refresh: 60000 });
  const [editing, setEditing] = useState(false);
  const goal = q.data?.goal;
  const canEdit = q.data?.can_edit === true;
  return (
    <section aria-label="Project goal" className="min-w-0" id={GOAL_ANCHOR}>
      <SectionHeading
        icon={TargetIcon}
        note={goal ? (goal.source === "owner" ? "Set by you" : "Written by Hive") : undefined}
        action={
          goal && canEdit ? (
            <Button size="sm" variant="outline" onClick={() => setEditing(true)}>
              <PencilIcon /> Edit
            </Button>
          ) : undefined
        }
        as="h2"
      >
        Goal
      </SectionHeading>
      <div className="rounded-lg border bg-card p-4">
        {q.error && !q.data ? (
          <ErrorNotice error={q.error} onRetry={() => void q.reload()} />
        ) : goal ? (
          <Clamp lines={2} className="[&>p]:text-sm [&>p]:text-foreground">{goal.text}</Clamp>
        ) : (
          <SkeletonRows n={2} />
        )}
      </div>
      {editing && goal && canEdit ? <GoalEditor slug={slug} goal={goal} onClose={() => setEditing(false)} /> : null}
    </section>
  );
}

// Three facts over the timeline: the repository and what was merged last,
// the machines that run the project, and the work merged in the window.
// They stood on the Overview as "Health"; they are history, so they lead it.
export function ProjectFacts({ slug }: { slug: string }) {
  const commons = slug === "commons";
  const info = useApi<ProjectInfo>(commons ? null : projectPath(slug, "project"), { refresh: 60000 });
  const needs = useApi<ProjectNeeds>(commons ? null : "projects/" + encodeURIComponent(slug) + "/needs", { refresh: 60000 });
  const cd = useApi<CodeDeliveriesPayload>(commons ? null : codeDeliveriesPath({ project: slug, limit: 100 }), { refresh: 60000 });
  if (commons) return null;
  const kpi = codeDeliveryKpiState(cd.data, cd.loading, cd.error);
  const last = cd.data?.deliveries?.[0]?.at ?? null;
  const fits = needs.data ? needs.data.machines.filter((m) => m.fits && m.status === "active").length : null;
  const lines = healthLines({ branch: info.data?.branch, lastLanded: last ? rel(last) : null, machines: fits, needsWords: !!needs.data?.needs, delivered: kpi.n });
  return (
    <section aria-label="Repository and merged work" className="min-w-0">
      <ul className="grid gap-0 rounded-lg border bg-card sm:grid-cols-3 sm:[&>li]:border-b-0 sm:[&>li]:border-r sm:[&>li:last-child]:border-r-0">
        <HealthLine icon={FolderGit2Icon} href={hrefs.codeDeliveries({ project: slug })} title={info.data?.head ? "At commit " + info.data.head.slice(0, 8) : undefined}>
          {info.data || info.error ? lines.repository : "Repository: checking"}
        </HealthLine>
        <HealthLine icon={ServerIcon} href={hrefs.compute()}>
          {lines.machines}
        </HealthLine>
        <HealthLine icon={FileDiffIcon} href={hrefs.codeDeliveries({ project: slug })} title={kpi.sub}>
          {lines.delivered}
        </HealthLine>
      </ul>
    </section>
  );
}

function HealthLine({ icon: Icon, href, title, children }: { icon: typeof ActivityIcon; href: string; title?: string; children: React.ReactNode }) {
  return (
    <li className="border-b last:border-b-0">
      <Link href={href} title={title} className="flex min-h-11 items-center gap-3 px-4 py-2 text-sm text-foreground transition-colors hover:bg-muted/60 focus-visible:bg-muted/60 focus-visible:outline-none">
        <Icon className="size-4 shrink-0 text-muted-foreground" aria-hidden />
        <span className="min-w-0 flex-1 truncate">{children}</span>
        <ArrowRightIcon className="size-3.5 shrink-0 text-muted-foreground" aria-hidden />
      </Link>
    </li>
  );
}

// Open threads as rows: the status icon, the title, the area chip, the
// participants, the post count and the last activity; the row opens the thread.
export function ThreadRows({ rows, slug, onOpen, activeKey }: { rows: ThreadRow[]; slug: string; onOpen?: (key: string) => void; activeKey?: string | null }) {
  return (
    <ListRows ariaLabel="Threads">
      {rows.map((t) => (
        <ListRow
          key={t.key}
          lead={<KindTile kind="session" title="Thread" />}
          title={threadTitle(t)}
          meta={
            <>
              <span className="rounded-md bg-muted px-1.5 py-px font-mono text-xs">{t.area}</span>
              <ThreadParticipants t={t} />
              <span className="tnum">{plural(t.posts, "post")}</span>
            </>
          }
          status={<StatusBadge status={t.status} size="sm" />}
          time={<When d={t.last} />}
          href={onOpen ? undefined : hrefs.thread(slug, t.key)}
          onOpen={onOpen ? () => onOpen(t.key) : undefined}
          selected={activeKey === t.key}
          ariaLabel={"Thread " + threadTitle(t)}
        >
          {t.summary ? sentence(t.summary) : t.last_by ? "Last by " + agentName(t.last_by) : null}
        </ListRow>
      ))}
    </ListRows>
  );
}

// ----- tasks ----------------------------------------------------------------

// The project's open tasks, newest change first, with the hub's count per
// status for the chips. Done, Cancelled and All ask the hub for the finished
// ones when picked, a page at a time (components/tasks/finished.tsx): they
// only pile up, so nothing loads them until then.
export function TasksTab({ slug, onOpen, activeId }: { slug: string; onOpen: (id: string) => void; activeId?: string | null }) {
  const q = useApi<TasksPayload>(tasksPath({ project: slug, status: "active" }), { refresh: 10000 });
  const [status, setStatus] = useState("active");
  const [text, setText] = useState("");
  const [view, setView] = useViewMode("project-tasks");
  const finished = useFinishedTasks({ project: slug, scope: finishedScope({ status, view: "list", shown: false, text }), text, limit: 30 });
  const open = q.data?.tasks ?? NONE;
  const counts = stageCounts(q.data);
  // A session's own task opens its session; any other is picked in the chat beside the list.
  const router = useRouter();
  const openTask = (t: Task) => (sessionOf(t) ? router.push(taskHref(t)) : onOpen(t.id));
  const rows = useMemo(() => {
    if (status === "done" || status === "cancelled") return finished.rows;
    const live = open.filter((x) => matchesText(x, text));
    if (status === "all") return mergePages([live, finished.rows]);
    return mergePages([live.filter((x) => matchesStatus(x, status))]);
  }, [open, finished.rows, status, text]);
  // Finished tasks on their way (or that failed to come) are not "no task".
  const pending = finished.asked && (finished.loading || Boolean(finished.error) || !finished.fresh);
  const chips = [
    { id: "active", label: "Open", n: countOf(counts, "active") },
    { id: "all", label: "All", n: countOf(counts, "all") },
    ...TASK_STATUSES.map((s) => ({ id: s, label: statusWord(s), n: countOf(counts, s), you: s === "review" })).filter((c) => c.n || c.id === status),
  ];
  const tail = <FinishedTail finished={finished} what={status === "all" ? closedWord(counts) : undefined} className="mt-3" />;
  return (
    <div>
      <SuggestedWorkPanel slug={slug} onOpenTask={onOpen} className="mb-6" />
      <Toolbar className="mb-4">
        <Segments label="Status" value={status} onChange={setStatus} options={chips} />
        <span className="flex min-w-0 flex-1 basis-56 items-center gap-2">
          <Search label="Search tasks" value={text} onChange={setText} className="flex-1 lg:max-w-64" />
          <ViewToggle value={view} onChange={setView} className="ml-auto shrink-0" />
        </span>
      </Toolbar>
      <Wait q={q}>
        {() => {
          const empty =
            status === "active" && !text ? (
              <>
                {slug} has no open task. Press <b>New task</b>, say what you want, and the lead agent starts on it. Its questions and progress show up in the chat.
              </>
            ) : (
              "No task matches. Try another word or status."
            );
          // Only the tail while the finished ones load: no "No task matches" in between.
          if (pending && !rows.length) return tail;
          if (view === "table")
            return rows.length ? (
              <>
                <div className="overflow-x-auto rounded-lg border bg-card">
                  <DataTable columns={TASK_COLUMNS(false)} rows={rows} rowKey={(t) => t.id} onRow={openTask} initialSort="updated" />
                </div>
                {tail}
              </>
            ) : (
              <EmptyState title="No tasks" action={status === "active" && !text ? <NewTaskButton project={slug} onCreated={(t: Task) => onOpen(t.id)} /> : undefined}>{empty}</EmptyState>
            );
          return (
            <>
              <TaskCards tasks={rows} onOpen={openTask} activeId={activeId} empty={empty} emptyTitle={status === "active" && !text ? "No open task" : undefined} emptyAction={status === "active" && !text ? <NewTaskButton project={slug} onCreated={(t: Task) => onOpen(t.id)} /> : undefined} />
              {tail}
            </>
          );
        }}
      </Wait>
    </div>
  );
}

// ----- chat -----------------------------------------------------------------

export function ChatTab({ slug, taskId, onPickTask }: { slug: string; taskId: string | null; onPickTask: (id: string | null) => void }) {
  // TASK-206: the latest 100 messages; a poll asks only for what came
  // since the newest one, and "Show earlier messages" adds the page before.
  const msgs = useFeed<Message, MessagesMeta>("messages?project=" + encodeURIComponent(slug) + (taskId ? "&task=" + encodeURIComponent(taskId) : ""), MESSAGE_FEED, { refresh: 8000 });
  // The open tasks, newest change first, for what the session can be about.
  // The hub names the tasks the messages are about beside them (their title
  // and where they stand), so the finished ones are never loaded for this.
  const tasks = useApi<TasksPayload>(tasksPath({ project: slug, status: "active" }));
  const open = tasks.data?.tasks ?? NO_TASKS;
  const named = msgs.data?.meta.tasks;
  const about = useMemo(() => aboutTasks(named, open), [named, open]);
  const lead = open.find((t) => t.lead)?.lead || slug + "-lead";
  const scoped = taskId ? about.get(taskId) : undefined;
  const pickable = pickableTasks(open, about, taskId);
  return (
    <div className="grid gap-3">
      <Toolbar className="mb-0">
        <span className="inline-flex min-w-0 items-center gap-2 text-sm">
          <Avatar seed={lead} size={24} />
          <span className="text-muted-foreground">Talking with</span>
          <span className="font-medium anywhere" title={lead}>
            {agentName(lead, slug)}
          </span>
        </span>
        <Select value={taskId || "__all"} onValueChange={(v) => onPickTask(v === "__all" ? null : v)}>
          <SelectTrigger aria-label="What the session is about" className="h-9 w-full sm:w-72">
            <SelectValue />
          </SelectTrigger>
          <SelectContent>
            <SelectItem value="__all">Whole project</SelectItem>
            {pickable.map((t) => (
              <SelectItem key={t.id} value={t.id}>
                {t.title + " (" + t.id + ")"}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
        {scoped ? (
          <Button asChild size="sm" variant="ghost">
            <Link href={hrefs.task(scoped.id)}>Open the task</Link>
          </Button>
        ) : null}
      </Toolbar>
      {msgs.error && !msgs.data ? <ErrorNotice error={msgs.error} onRetry={() => void msgs.reload()} /> : msgs.data === undefined ? <SkeletonRows n={6} /> : <ChatPane project={slug} taskId={taskId} messages={msgs.data.rows} tasks={open} about={named} lead={lead} leadWork={msgs.data.meta.lead_work} earlier={{ more: msgs.data.hasMore, busy: msgs.earlier, onMore: msgs.loadEarlier }} />}
    </div>
  );
}

// ----- threads --------------------------------------------------------------

// The board: this project's threads as a list (the status icon, the title,
// the area, who talks in it, how many posts, the last activity) with the
// cards one toggle away. The open ones come whole; the stale and the closed
// ones come from the hub a page at a time when their chip is picked, newest
// activity first (TASK-205). The view is remembered per screen.
export function ThreadsTab({ slug, onOpen, activeKey }: { slug: string; onOpen: (key: string) => void; activeKey?: string | null }) {
  const [status, setStatusRaw] = useState<ThreadStatus>("open");
  const setStatus = (v: string) => setStatusRaw(threadStatus(v));
  const [area, setArea] = useState("all");
  const [text, setText] = useState("");
  const words = useDebounced(text.trim(), 250);
  const [view, setView] = useViewMode("project-board", "table");
  // The open threads (and every count) always; the others when asked, with
  // the area and the words the hub narrows by.
  const open = useApi<ThreadsPayload>(boardListPath(slug, "threads"));
  const finished = status !== "open";
  const inArea = area === "all" ? "" : area;
  const path = finished ? boardListPath(slug, "threads", { status, in: inArea, q: words, limit: BOARD_PAGE }) : null;
  const pathAfter = useCallback((before: string) => boardListPath(slug, "threads", { status, in: inArea, q: words, limit: BOARD_PAGE, before }), [slug, status, inArea, words]);
  const paged = usePaged<ThreadRow>({ path, pathAfter, rowsKey: "threads", keyOf: threadKey });
  const head = (paged.head ?? open.data) as ThreadsPayload | undefined;
  const areas = head?.areas ?? NO_AREAS;
  // A hub from before TASK-205 answers every thread as a bare list.
  const source = finished ? paged.rows : Array.isArray(open.data) ? (open.data as ThreadRow[]).filter((t) => t.status === "open") : (open.data?.threads ?? NONE);
  const rows = useMemo(() => source.filter((x) => matchesThread(x, area, text)), [source, area, text]);
  const q: Loaded<unknown> = finished ? { data: paged.loading || paged.error ? undefined : paged.rows, error: paged.error, reload: async () => paged.reload(), loading: paged.loading, updatedAt: 0 } : open;
  const note = threadStatusLine(status, head?.stale_days);
  return (
    <div>
      <Toolbar className="mb-4">
        <Segments label="Status" value={status} onChange={setStatus} options={threadChips(head?.counts)} />
        {areas.length > 1 ? (
          <Select value={area} onValueChange={setArea}>
            <SelectTrigger aria-label="Area" className="h-9 w-40">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              <SelectItem value="all">All areas</SelectItem>
              {areas.map((a) => (
                <SelectItem key={a} value={a}>
                  {sentence(a)}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
        ) : null}
        <Search label="Search threads" value={text} onChange={setText} className="w-full sm:w-56" />
        <span className="ml-auto flex items-center gap-2">
          {text.trim() && !finished ? <Count>{plural(rows.length, "thread")}</Count> : null}
          <Tabs value={view === "cards" ? "cards" : "list"} onValueChange={(v) => setView(v === "cards" ? "cards" : "table")}>
            <TabsList variant="segmented" aria-label="Show threads as">
              <TabsTrigger value="list" aria-label="Show as a list">
                <ListIcon /> List
              </TabsTrigger>
              <TabsTrigger value="cards" aria-label="Show as cards">
                <LayoutGridIcon /> Cards
              </TabsTrigger>
            </TabsList>
          </Tabs>
        </span>
      </Toolbar>
      {note ? <p className="-mt-2 mb-3 text-[13px] text-muted-foreground">{note}</p> : null}
      <Wait q={q} rows={8}>
        {() => {
          const empty = text.trim() || area !== "all" ? "No thread matches. Try another word, status or area." : status === "stale" ? "No stale thread. Every open thread had a post in the last " + (head?.stale_days || 30) + " days." : status === "closed" ? "No closed thread yet." : (head?.counts?.stale ?? 0) + (head?.counts?.closed ?? 0) ? "No thread is open. The stale and the closed ones are under their chips." : "No threads yet. A thread starts when an agent picks up work, asks another agent something or makes a suggestion.";
          return (
            <>
              {view === "cards" ? <ThreadCards rows={rows} slug={slug} onOpen={onOpen} activeKey={activeKey} empty={empty} /> : rows.length ? <ThreadRows rows={rows} slug={slug} onOpen={onOpen} activeKey={activeKey} /> : <EmptyState>{empty}</EmptyState>}
              {finished ? <PagedTail paged={paged} what={status + " threads"} /> : null}
            </>
          );
        }}
      </Wait>
    </div>
  );
}

const threadKey = (t: ThreadRow) => t.key;
const NO_AREAS: string[] = [];

// ----- proposals ------------------------------------------------------------

// The project's inbox: every card the "N for you" count counts - proposed
// decisions, proposals, questions, compute requests, drafts and the gate
// step - each with its yes or no on it. "All" adds the proposals already
// decided, for the record.
// For you: everything that waits for the owner on this project as rows
// (the same row style Home uses), each with its action in place; a row
// opens to the full card underneath for the asks that need more than a yes
// or no (an answer in words, a machine's caps, a draft to read). Decided
// proposals stay one toggle away.
export function ForYouTab({ slug, canDecide }: { slug: string; canDecide: boolean }) {
  const q = useApi<Proposal[]>(projectPath(slug, "proposals"));
  // Questions addressed to the owner and the evolution loop's stop questions wait for a yes or no like a proposal does; an older hub has no such route.
  const qs = useApi<OwnerQuestion[]>(projectPath(slug, "questions"), { refresh: 60000 });
  const compute = useApi<Compute>("compute");
  const inbox = useInbox();
  const [show, setShow] = useState<"awaiting" | "all">("awaiting");
  const [openRecord, setOpenRecord] = useState<RecordRow | null>(null);
  const [expanded, setExpanded] = useState<string | null>(null);
  return (
    <Wait q={q}>
      {(all) => {
        const mine = inbox.forProject(slug);
        // The project's own routes are the source for proposals and questions; the shared inbox adds the rest.
        // Count only what the owner alone can decide: questions the lead answers while the owner is away, or that a setting answers, are the agents' to settle.
        const allQuestions = qs.data ?? mine.questions;
        const { questions, agentsDecided } = splitQuestions(allQuestions);
        // A goal Hive drafted (TASK-117) is known to the inbox, not the project's proposals route.
        const awaiting = withInboxGoals(all.filter((p) => p.status === "awaiting"), mine.proposals);
        const decided = all.filter((p) => p.status !== "awaiting");
        const waiting = mine.decisions.length + awaiting.length + questions.length + mine.compute.length + mine.work.length + mine.drafts.length + mine.steps.length;
        const items = { ...mine, proposals: awaiting, questions };
        const rows = inboxRows(slug, items, canDecide, setOpenRecord, { expanded, onExpand: setExpanded });
        const cards: Record<string, React.ReactNode> = {};
        for (const r of mine.decisions) cards["d" + r.id] = <ProposedRecordCard r={r} onOpen={setOpenRecord} />;
        for (const p of awaiting) cards["p" + p.id] = isGoalProposal(p) ? <GoalProposalCard slug={slug} g={p.goal} canDecide={canDecide && p.can_decide !== false} /> : <ProposalCard r={p} slug={slug} canDecide={canDecide} />;
        for (const x of questions) cards["q" + x.id] = <QuestionCard q={x} slug={slug} canDecide={canDecide} />;
        for (const cr of mine.compute) cards["c" + cr.id] = <ComputeInboxCard r={cr} caps={compute.data?.caps} />;
        for (const w of mine.work) cards["w" + w.id] = <WorkSuggestionCard s={w} slug={slug} />;
        for (const { r } of mine.drafts) cards["r" + r.id] = <DraftCard slug={slug} r={r} />;
        for (const st of mine.steps) cards["s" + st.kind + st.slug] = <GateCard step={st} />;
        return (
          <div className="grid gap-6">
            <section aria-label="Waiting for you" className="min-w-0">
              <SectionHeading icon={ScaleIcon} count={waiting || undefined} note={waitingNote(canDecide, agentsDecided.length)} as="h2">
                Waiting for you
              </SectionHeading>
              {waiting ? (
                <ListRows ariaLabel="Waiting for you">
                  {rows.map((row) => (
                    <ListItem key={row.key}>
                      {row.node}
                      {expanded === row.key && cards[row.key] ? (
                        <div className="bg-muted/20 px-3 py-3 sm:pl-14" data-row-details>
                          {cards[row.key]}
                        </div>
                      ) : null}
                    </ListItem>
                  ))}
                </ListRows>
              ) : (
                <EmptyState icon={<CheckCircle2Icon className="size-[18px]" />} title="Nothing waits for you">
                  {"You're all caught up on " + slug + ". When an agent needs your yes or no, it shows up here."}
                </EmptyState>
              )}
            </section>
            {decided.length || agentsDecided.length ? (
              <section aria-label="Answered" className="min-w-0">
                <SectionHeading
                  icon={CheckCircle2Icon}
                  count={decided.length + agentsDecided.length}
                  action={
                    <Button size="sm" variant="ghost" onClick={() => setShow(show === "all" ? "awaiting" : "all")} aria-expanded={show === "all"}>
                      {show === "all" ? "Hide" : "Show"}
                    </Button>
                  }
                  as="h2"
                >
                  Answered
                </SectionHeading>
                {show === "all" ? (
                  <div className="grid gap-4">
                    {agentsDecided.length ? <AgentsDecidedAudit questions={agentsDecided} slug={slug} /> : null}
                    {decided.length ? (
                      <CardGrid cols={2}>
                        {decided.map((p) => (
                          <ProposalCard key={p.id} r={p} slug={slug} canDecide={canDecide} />
                        ))}
                      </CardGrid>
                    ) : null}
                  </div>
                ) : null}
              </section>
            ) : null}
            <RecordSheet id={openRecord?.id ?? null} project={openRecord?.project} onClose={() => setOpenRecord(null)} />
          </div>
        );
      }}
    </Wait>
  );
}

// The questions the agents settle themselves - the lead answers them while
// the owner is away, or a setting answers them - kept out of every "N for
// you" count but auditable here, collapsed under a toggle so the audit never
// reads as more waiting work. The rows are read-only: the decision is already
// recorded, so there are no buttons - only a link to the thread with the
// answer. Which questions those are, and the words, live in tabs-state.ts.
export function AgentsDecidedAudit({ questions, slug }: { questions: OwnerQuestion[]; slug: string }) {
  const [open, setOpen] = useState(false);
  const hint = open ? null : <span>{AGENTS_DECIDED_HINT}</span>;
  return (
    <div className="mb-4" data-agents-decided="">
      <Disclosure summary={<span>{AGENTS_DECIDED_SUMMARY} · {num(questions.length)}</span>} hint={hint} open={open} onToggle={setOpen}>
        <CardGrid cols={2}>
          {questions.map((x) => (
            <ItemCard key={x.id} ariaLabel={settledLabel(x)}>
              <ItemCardHeader right={<When d={x.date} />}>
                <ItemCardKind icon={MessageCircleQuestionIcon}>Settled by {whoSettled(x.decider)}</ItemCardKind>
              </ItemCardHeader>
              <ItemCardTitle>{x.summary}</ItemCardTitle>
              <ItemCardBody clamp={3}>{sentence(x.body)}</ItemCardBody>
              <ItemCardActions>
                <Who row={x} />
                <span className="flex w-full flex-wrap justify-start gap-2 sm:ml-auto sm:w-auto sm:justify-end">
                  <Link href={hrefs.post(slug, x.id)} title={"Thread " + x.thread + ", post " + x.id} className="text-[13px] font-medium text-muted-foreground underline-offset-2 hover:text-foreground hover:underline">
                    See it on the board
                  </Link>
                </span>
              </ItemCardActions>
            </ItemCard>
          ))}
        </CardGrid>
      </Disclosure>
    </div>
  );
}

// ----- suggestions ---------------------------------------------------------

// The live suggestions (eligible, needs votes) come whole in the board's
// rank order; the finished ones (carded, built, tried, rejected, expired,
// closed) sit behind "Show finished" and come from the hub a page at a
// time, newest first (TASK-205). Every count is the hub's.
export function SuggestionsTab({ slug }: { slug: string }) {
  const q = useApi<SuggestionsPayload | Suggestion[]>(boardListPath(slug, "suggestions"));
  const ov = useApi<Overview>(projectPath(slug, "overview"));
  const [chip, setChip] = useState("live");
  const [shown, setShown] = useState(false);
  const [done, setDone] = useState("finished");
  const path = shown ? boardListPath(slug, "suggestions", { status: done, limit: BOARD_PAGE }) : null;
  const pathAfter = useCallback((before: string) => boardListPath(slug, "suggestions", { status: done, limit: BOARD_PAGE, before }), [slug, done]);
  const paged = usePaged<Suggestion>({ path, pathAfter, rowsKey: "suggestions", keyOf: suggestionId });
  return (
    <Wait q={q}>
      {(answer) => {
        const d = suggestionsOf(answer);
        const quorum = ov.data?.quorum ?? d.suggestions[0]?.quorum ?? 2;
        const rows = liveRows(d.suggestions, chip);
        return (
          <div className="grid gap-6">
            <section aria-label="Live suggestions" className="min-w-0">
              <Toolbar className="mb-4">
                <Segments label="Live suggestions" value={chip} onChange={setChip} options={liveChips(d.counts, d.live, statusWord)} />
              </Toolbar>
              {rows.length ? (
                <CardGrid cols={2}>
                  {rows.map((s) => (
                    <SuggestionCard key={s.id} s={s} quorum={quorum} slug={slug} />
                  ))}
                </CardGrid>
              ) : (
                <EmptyState icon={<VoteIcon className="size-[18px]" />} title="No live suggestions">
                  Agents post ideas here and vote on each other&apos;s. Once a suggestion has enough votes and passes the checks, it becomes a job.
                </EmptyState>
              )}
            </section>
            {d.finished ? (
              <section aria-label="Finished suggestions" className="min-w-0">
                <div className="flex min-w-0 flex-wrap items-center justify-between gap-x-3 gap-y-2 text-[13px] text-muted-foreground">
                  <span>{shown ? "Finished suggestions, newest first: built, tried, carded, rejected, expired or closed." : hiddenLine(d.finished)}</span>
                  <Button size="sm" variant="outline" onClick={() => setShown(!shown)} aria-expanded={shown}>
                    {shown ? "Hide finished" : "Show finished"}
                  </Button>
                </div>
                {shown ? (
                  <div className="mt-3">
                    <Toolbar className="mb-4">
                      <Segments label="Finished suggestions" value={done} onChange={setDone} options={finishedChips(d.counts, d.finished, statusWord)} />
                    </Toolbar>
                    {paged.error ? (
                      <ErrorNotice error={paged.error} onRetry={paged.reload} />
                    ) : paged.loading ? (
                      <SkeletonRows n={4} />
                    ) : (
                      <>
                        <CardGrid cols={2}>
                          {paged.rows.map((s) => (
                            <SuggestionCard key={s.id} s={s} quorum={quorum} slug={slug} />
                          ))}
                        </CardGrid>
                        <PagedTail paged={paged} what="finished suggestions" />
                      </>
                    )}
                  </div>
                ) : null}
              </section>
            ) : null}
          </div>
        );
      }}
    </Wait>
  );
}

const suggestionId = (s: Suggestion) => s.id;

// A hub from before TASK-205 answers every suggestion as a bare list; read
// it as the live ones and no finished ones rather than fail the tab.
function suggestionsOf(d: SuggestionsPayload | Suggestion[]): SuggestionsPayload {
  if (!Array.isArray(d)) return d;
  const live = d.filter((s) => LIVE_SUGGESTIONS.includes(s.status));
  const counts: Record<string, number> = {};
  for (const s of live) counts[s.status] = (counts[s.status] ?? 0) + 1;
  return { suggestions: live, counts, live: live.length, finished: 0, total: live.length, has_more: false, next_before: null };
}

// ----- amendments ----------------------------------------------------------

export function AmendmentsTab({ slug }: { slug: string }) {
  const q = useApi<Amendment[]>(projectPath(slug, "amendments"));
  return (
    <Wait q={q}>
      {(all) => (
        <div className="grid gap-6">
          {all.length ? (
            <CardGrid cols={2}>
              {all.map((a) => (
                <AmendmentCard key={a.id} a={a} slug={slug} />
              ))}
            </CardGrid>
          ) : (
            <EmptyState icon={<FileDiffIcon className="size-[18px]" />} title="No rule changes">
              Nobody has proposed a change to the rules. An agent proposes one on the board; it passes when enough agents vote for it.
            </EmptyState>
          )}
          <RulesLink slug={slug} />
        </div>
      )}
    </Wait>
  );
}

// Where the rules themselves are: printed once, on Rules and records. The
// pages that used to print them again (Rule changes, Self-improvement) say so.
function RulesLink({ slug, children = "The rules these proposals would change are on Rules and records." }: { slug: string; children?: React.ReactNode }) {
  return (
    <p className="flex flex-wrap items-center gap-x-2 gap-y-1 rounded-lg border border-dashed px-4 py-3 text-sm leading-relaxed text-muted-foreground">
      <span>{children}</span>
      <Link href={hrefs.project(slug, "rules")} className="inline-flex items-center gap-1 font-medium text-link underline-offset-2 hover:underline">
        Read the rules <ArrowRightIcon className="size-3.5" aria-hidden />
      </Link>
    </p>
  );
}

// The rules the project's self-improvement follows, with the rule changes made so far.
function ConstitutionPanel({ c, slug }: { c: Loaded<Constitution>; slug: string }) {
  return (
    <Panel title="The rules (constitution)" icon={FileDiffIcon} actions={c.data?.record ? <SeeAll href={hrefs.record(c.data.record.id, slug)}>Open the record</SeeAll> : null}>
      {c.error && !c.data && !noRecord(c.error) ? (
        <ErrorNotice error={c.error} onRetry={() => void c.reload()} />
      ) : c.data === undefined && !c.error ? (
        <SkeletonRows n={4} />
      ) : c.data?.body ? (
        <Markdown source={c.data.body} className="max-h-[60vh] overflow-y-auto" label="The rules (constitution)" />
      ) : (
        <p className="text-sm leading-relaxed text-muted-foreground">
          {slug} has no constitution yet. It holds the limits every agent works inside; Hive writes one from its template when the project is set up.
        </p>
      )}
      {c.data?.amendments?.length ? (
        <div className="mt-4 border-t pt-3">
          <div className="mb-2 text-[13px] font-semibold">Rule changes so far</div>
          <ul className="grid gap-2 text-[13px]">
            {c.data.amendments.map((a) => (
              <li key={a.id} className="flex flex-wrap items-center gap-2">
                <PostLink slug={slug} id={a.id} label={"Rule change by " + (a.id.replace(/^\d{8}T\d{6}Z-?/, "") || "an agent")} className="font-medium text-foreground" />
                <StatusBadge status={a.status} />
                <span className="tnum text-muted-foreground">{num(a.votes_up) + " for, " + num(a.votes_down) + " against, " + num(a.quorum) + " needed"}</span>
                {a.passed ? <ToneBadge tone="ok">Passed</ToneBadge> : null}
                {a.protected ? <ToneBadge tone="bad" title="This part of the rules only you can change">Protected section</ToneBadge> : null}
              </li>
            ))}
          </ul>
        </div>
      ) : null}
    </Panel>
  );
}

// The hub answers 404 "no such record" when a project has no constitution
// indexed; that is an empty state, not a failure.
function noRecord(err: string): boolean {
  return /no such record|not found|404/i.test(err);
}

// ----- evolution ------------------------------------------------------------

const kept = (r: EvolutionArchiveRow) => r.kept === 1 || r.kept === true;
const score = (n: number) => (Number.isFinite(n) ? n.toFixed(3).replace(/\.?0+$/, "") : "—");

// How many experiments the panel opens on.
const EXPERIMENTS_FIRST = 5;

// The archive's newest page comes with the tab; Show older reads the next
// page from evolution/archive (TASK-207), and the tallies count every row.
function ExperimentsPanel({ slug, archive }: { slug: string; archive: Evolution["archive"] | undefined }) {
  const first = archive?.rows ?? [];
  const [older, setOlder] = useState<{ rows: EvolutionArchiveRow[]; next: string | null } | null>(null);
  const [busy, setBusy] = useState(false);
  // The page opens on the newest five: a project that has run for months has
  // hundreds, each with a note of many lines. "Show all" opens what is
  // loaded; "Show older" then reads on.
  const [all, setAll] = useState(false);
  const loaded = archiveRows(first, older?.rows ?? []);
  const folded = !all && loaded.length > EXPERIMENTS_FIRST;
  const rows = folded ? loaded.slice(0, EXPERIMENTS_FIRST) : loaded;
  const next = older ? older.next : (archive?.next_before ?? null);
  const more = !folded && !!next;
  const tally = archiveTally(archive);
  const shown = archiveShown(rows.length, archive?.total ?? loaded.length);
  const showOlder = async () => {
    if (!next) return;
    setBusy(true);
    try {
      const page = await api<EvolutionArchivePage>(archivePagePath(slug, next));
      setOlder((cur) => ({ rows: [...(cur?.rows ?? []), ...page.rows], next: page.next_before }));
    } catch (err) {
      showApiError(err, "Couldn't read older experiments");
    } finally {
      setBusy(false);
    }
  };
  return (
    <Panel title="Experiments so far" icon={ActivityIcon} actions={<span>{tally.line}</span>} dense>
      {rows.length ? (
        <DataTable
          dense
          rows={rows}
          rowKey={(r) => r.id}
          columns={[
            { key: "at", label: "When", render: (r) => <When d={r.at} /> },
            // The daemon's baseline reads as what it is (ADR-031), never as a kept experiment.
            {
              key: "hypothesis",
              label: "What it tried",
              render: (r) =>
                isBaselineRow(r) ? (
                  <ToneBadge tone="info" title="The runner measured the project as it stood; every experiment is scored against this">
                    Starting score
                  </ToneBadge>
                ) : (
                  <span className="anywhere" title={r.id}>{r.hypothesis || "An experiment"}</span>
                ),
            },
            { key: "score", label: "Score", align: "right", render: (r) => <span className="tnum">{isBaselineRow(r) ? score(r.variant_score) : score(r.baseline_score) + " → " + score(r.variant_score)}</span> },
            { key: "kept", label: "Result", render: (r) => (isBaselineRow(r) ? <ToneBadge tone="neutral">Measured</ToneBadge> : <ToneBadge tone={kept(r) ? "ok" : "neutral"}>{kept(r) ? "Kept" : "Dropped"}</ToneBadge>) },
            { key: "branch", label: "Branch", render: (r) => (r.branch ? <Mono>{r.branch}</Mono> : "") },
            { key: "sandbox", label: "Where it ran", render: (r) => r.sandbox || "" },
            // A note runs to fifteen lines: two show, and "Show more" opens the rest in place (also by touch and by keyboard).
            { key: "note", label: "Note", render: (r) => (r.note ? <Clamp lines={2} className="min-w-48 [&>p]:text-[13px] [&>p]:leading-snug">{r.note}</Clamp> : "") },
          ]}
        />
      ) : (
        <EmptyState className="m-4">No experiments yet. The runner first measures a starting score; with self-improvement on, every experiment follows here with its score and whether it was kept.</EmptyState>
      )}
      {more || folded || shown ? (
        <div className="flex flex-wrap items-center justify-between gap-2 border-t px-4 py-2 text-[13px] text-muted-foreground">
          <span>{shown}</span>
          {folded ? (
            <Button size="sm" variant="outline" onClick={() => setAll(true)}>
              {next ? "Show more" : "Show all " + num(loaded.length)}
            </Button>
          ) : more ? (
            <Button size="sm" variant="outline" disabled={busy} onClick={() => void showOlder()}>
              Show older
            </Button>
          ) : null}
        </div>
      ) : null}
    </Panel>
  );
}

export function EvolutionTab({ slug, canDecide = true }: { slug: string; canDecide?: boolean }) {
  const q = useApi<Evolution>(projectPath(slug, "evolution"), { refresh: 60000 });
  return (
    <Wait q={q} rows={8}>
      {(e) => {
        // The daemon's baseline (ADR-031) is an archive row like any other; it is a measurement, not a cycle, so the tallies (archiveTally) leave it out.
        const rows = e.archive?.rows ?? [];
        const loop = e.loop ?? { loop: "", limits: "", tolerance: "", stop: "", heldout_present: false };
        const present = !!(e.constitution || e.evaluators || e.archive?.record || rows.length);
        const stopped = loop.stop === "1";
        // The gates and fixtures (ADR-029) show whenever the hub reports them, set up or not: they are what the owner asked about.
        const fixtures = e.fixtures ?? [];
        const gated = e.gates !== undefined || !!e.gates_error || fixtures.length > 0;
        // The loop's records (ADR-030): onboarding seeds them from the template; agents draft the project's own text and the owner adopts it (ADR-046).
        const docs = { constitution: e.constitution ?? null, evaluators: e.evaluators ?? null };
        const docWord = (doc: Evolution["constitution"]) =>
          !doc ? "" : !doc.seeded ? (doc.draft ? "Your own text, with a new draft to review" : doc.seeded_from ? "Your edited copy of the template" : "Your own text") : doc.draft ? "Template text, with a draft to review" : doc.draft_job ? "Template text; an agent is drafting your own" : "Template text";
        const empty = (
          <EmptyState icon={<ActivityIcon className="size-[18px]" />} title="Self-improvement isn't set up">
            Self-improvement lets agents try changes to {slug} on their own and keep only the ones that score better. It needs the project&apos;s rules and scoring rules. Hive adds both when it sets a project up; for an older project, add them from a terminal. Then turn it on in{" "}
            <Link href={hrefs.settings("evolve")} className="font-medium text-foreground underline underline-offset-2">
              Settings
            </Link>
            .
            <Terminal>
              For a project added before this existed, run <Mono>{"hive evolve seed --project " + slug}</Mono>.
            </Terminal>
          </EmptyState>
        );
        // The empty state is the whole tab only when there is nothing else: with the setup step or the funnel showing, that is the one call to action.
        if (!present && !gated && !e.funnel) return empty;
        return (
          <div className="grid gap-6">
            {e.funnel ? <FunnelPanel f={e.funnel} slug={slug} /> : null}
            {gated ? <SelfImprovementPanel gates={e.gates} error={e.gates_error} fixtures={fixtures} docs={docs} canDecide={canDecide} /> : null}
            {!present ? null : (
              <>
                {stopped ? <Notice tone="bad">Self-improvement is stopped. It stays stopped until you clear the stop in Settings.</Notice> : null}
                {/* With the setup step above, that card names what is missing and how to add it; this notice is for a project without one (TASK-176: the same missing record was named on six lines). */}
                {(!e.constitution || !e.evaluators) && !gated ? (
                  <Notice tone="warn">
                    {missingRecordsLine(!e.constitution, !e.evaluators)}
                    <Terminal>
                      Run <Mono>{"hive evolve seed --project " + slug}</Mono> to add what is missing, or write your own and add it with <Mono>hive record new evolution</Mono>.
                    </Terminal>
                  </Notice>
                ) : null}
                <ExperimentsPanel slug={slug} archive={e.archive} />
                <div className="grid items-start gap-4 lg:grid-cols-2">
                  {/* The rules are printed once, on Rules and records; here stand their revision, a draft that waits, and the way there. */}
                  <Panel title="The rules (constitution)" icon={FileDiffIcon} actions={e.constitution ? <DocRev doc={e.constitution} slug={slug} /> : undefined} footer={e.constitution ? <span>{docWord(e.constitution)}</span> : undefined}>
                    {e.constitution ? (
                      <>
                        <RecordDraftPanel r={{ id: e.constitution.record.id, rev: e.constitution.record.current_rev, seeded: e.constitution.seeded === true, seeded_from: e.constitution.seeded_from ?? "", draft: e.constitution.draft, draft_job: e.constitution.draft_job }} body={e.constitution.draft?.body} className="mb-3" />
                        <p className="text-sm leading-relaxed text-muted-foreground">
                          The limits every experiment stays inside.{" "}
                          <Link href={hrefs.project(slug, "rules")} className="inline-flex items-center gap-1 font-medium text-link underline-offset-2 hover:underline">
                            Read the rules <ArrowRightIcon className="size-3.5" aria-hidden />
                          </Link>
                        </p>
                      </>
                    ) : (
                      <p className="text-sm leading-relaxed text-muted-foreground">Not written yet. These are the limits experiments must stay inside: from the template, or in your own words.</p>
                    )}
                  </Panel>
                  <Panel title="Scoring rules" icon={CheckCircle2Icon} actions={e.evaluators ? <DocRev doc={e.evaluators} slug={slug} /> : undefined} footer={e.evaluators ? <span>{docWord(e.evaluators)}</span> : undefined}>
                    {e.evaluators ? (
                      <>
                        <RecordDraftPanel r={{ id: e.evaluators.record.id, rev: e.evaluators.record.current_rev, seeded: e.evaluators.seeded === true, seeded_from: e.evaluators.seeded_from ?? "", draft: e.evaluators.draft, draft_job: e.evaluators.draft_job }} body={e.evaluators.draft?.body} className="mb-3" />
                        <Markdown source={e.evaluators.body} compact className="max-h-[50vh] overflow-y-auto" label="Scoring rules" />
                      </>
                    ) : (
                      <p className="text-sm leading-relaxed text-muted-foreground">Not written yet. It describes the checks agents may see; the private tests stay on your machine.</p>
                    )}
                  </Panel>
                </div>
                <Disclosure variant="row" summary="Limits and older history" className="rounded-lg border bg-card px-3 py-1.5 text-sm sm:px-4" contentClassName="pb-3">
                  <Kv
                    rows={[
                      ["Allowed drop in score", loop.tolerance || "—"],
                      ["Limits", loop.limits || "None"],
                    ]}
                  />
                  {e.archive?.record && e.archive.body ? (
                    <div className="mt-4 border-t pt-3">
                      <div className="mb-2 flex flex-wrap items-center justify-between gap-2">
                        <span className="text-[13px] font-semibold">Older history</span>
                        <SeeAll href={hrefs.record(e.archive.record.id, slug)}>Open the record</SeeAll>
                      </div>
                      <Markdown source={e.archive.body} compact className="max-h-[50vh] overflow-y-auto" label="Older history" />
                    </div>
                  ) : null}
                </Disclosure>
              </>
            )}
          </div>
        );
      }}
    </Wait>
  );
}

// How the project's suggestions move from the board to a landed change: the
// stall alerts first (the backend words them), the stages as a strip, then
// what holds the agreed ones, what settled and the rule a suggestion follows.
// The suggested tile opens the board's suggestions; the in-progress tile the
// project's work.
function FunnelPanel({ f, slug }: { f: EvolutionFunnel; slug: string }) {
  const stages = funnelStages(f);
  const held = heldGroups(f.held);
  const settled = settledLine(f);
  const tileHref: Record<string, string | undefined> = {
    posted: hrefs.project(slug, "suggestions"),
    in_flight: hrefs.project(slug, "work"),
  };
  const tileTone = (key: string): "neutral" | "warn" | "ok" => (key === "in_flight" && f.blocked > 0 ? "warn" : key === "built" && f.built > 0 ? "ok" : "neutral");
  return (
    <Panel title="From suggestion to change" icon={FunnelIcon} actions={<span>{funnelLine(f)}</span>}>
      <div className="grid gap-4">
        {f.alerts?.length ? (
          <div className="grid gap-2">
            {f.alerts.map((a, i) => (
              <Notice key={a.code + i} tone={alertTone(a.code)}>
                {a.text}
              </Notice>
            ))}
          </div>
        ) : null}
        <KpiGrid className={cn("mb-0 grid-cols-2 sm:grid-cols-3", stages.length > 6 ? "md:grid-cols-7" : "md:grid-cols-6")}>
          {stages.map((s) => (
            <Kpi key={s.key} n={s.n} label={s.label} sub={s.sub} href={tileHref[s.key]} tone={tileTone(s.key)} />
          ))}
        </KpiGrid>
        <Kv
          rows={[
            ["Held", held || "—"],
            ["Settled", settled || "—"],
            ["Rule", ruleLine(f)],
          ]}
        />
        <Disclosure summary="What these mean" contentClassName="pt-1">
          <Kv rows={FUNNEL_HINTS.map((h) => [h.label, <span key={h.label} className="text-muted-foreground">{h.hint}</span>] as [string, React.ReactNode])} />
        </Disclosure>
      </div>
    </Panel>
  );
}

// ----- timeline -------------------------------------------------------------

// Everything that happened on the project, newest first.
export function TimelineTab({ slug }: { slug: string }) {
  return <LiveFeed project={slug} limit={60} height={640} title="Everything that happened" />;
}

// The posting activity that used to crowd the Overview: the board's latest
// posts and the posts-per-day chart, each under its own heading.
export function HistoryActivity({ slug }: { slug: string }) {
  const tl = useApi<Timeline>(projectPath(slug, "timeline"), { refresh: 60000 });
  // There is no per-project activity route; the overview's recent posts are
  // the board's latest and refresh with it.
  const ov = useApi<Overview>(projectPath(slug, "overview"), { refresh: 30000 });
  return (
    <>
      <section aria-label="Recent posts" className="min-w-0">
        <SectionHeading icon={MessageSquareIcon} count={ov.data?.recent_posts.length || undefined} action={<SeeAll href={hrefs.project(slug, "board")}>Open the board</SeeAll>} as="h2">
          Recent posts
        </SectionHeading>
        <div className="rounded-lg border bg-card">
          <Wait q={ov} rows={8}>
            {(o) => <FeedList rows={o.recent_posts} slug={slug} limit={30} />}
          </Wait>
        </div>
      </section>
      <section aria-label="Posts per day" className="min-w-0">
        <SectionHeading icon={BarChart3Icon} as="h2">
          Posts per day
        </SectionHeading>
        {tl.error && !tl.data ? <ErrorNotice error={tl.error} onRetry={() => void tl.reload()} /> : tl.data ? <ActivityChart tl={tl.data} bys={["total", "kind"]} height={220} title="Posts per day" /> : <SkeletonRows n={4} />}
      </section>
    </>
  );
}

// ----- notices --------------------------------------------------------------

export function NoticesTab({ slug }: { slug: string }) {
  const q = useApi<Notices>(projectPath(slug, "notices"));
  return (
    <Wait q={q}>
      {(n) => (
        <div className="grid gap-4">
          <NoticeStats n={n} slug={slug} />
          <Panel title="What agents vote on next" icon={BellIcon} dense>
            {n.ballot.length ? (
              <DataTable
                dense
                rows={n.ballot}
                rowKey={(b) => b.slug}
                columns={[
                  { key: "slug", label: "Project", render: (b) => <ProjectLink slug={b.slug} /> },
                  { key: "suggestions", label: "Suggestions", align: "right", render: (b) => num(b.suggestions) },
                  { key: "amendments", label: "Rule changes", align: "right", render: (b) => num(b.amendments) },
                  { key: "proposals", label: "Proposals", align: "right", render: (b) => num(b.proposals) },
                ]}
              />
            ) : (
              <EmptyState className="m-4">Nothing to vote on: no suggestion or rule change needs votes right now.</EmptyState>
            )}
          </Panel>
        </div>
      )}
    </Wait>
  );
}

// The notice numbers that are not zero; when all are, one sentence says so.
function NoticeStats({ n, slug }: { n: Notices; slug: string }) {
  const tiles = [
    n.votes_open ? <Kpi key="v" icon={VoteIcon} n={n.votes_open} label="Open votes" sub="Agents are voting" /> : null,
    n.proposals_awaiting ? <Kpi key="p" icon={MessagesSquareIcon} n={n.proposals_awaiting} label="Proposals for you" sub="Waiting for your answer" href={hrefs.project(slug, "for-you")} tone="you" /> : null,
    n.commons_questions ? <Kpi key="q" icon={MessageSquareIcon} n={n.commons_questions} label="Questions on the shared board" sub="Across all projects" href={hrefs.project("commons")} /> : null,
  ].filter(Boolean);
  if (!tiles.length) return <p className="text-sm text-muted-foreground">Nothing waits right now: no open votes, no proposals for you and no questions on the shared board.</p>;
  return <KpiGrid className={cn("mb-0", tiles.length === 3 ? "md:grid-cols-3" : tiles.length === 2 ? "md:grid-cols-2" : "grid-cols-1 md:grid-cols-1")}>{tiles}</KpiGrid>;
}

// ----- cleanup ----------------------------------------------------------------

// Routine housekeeping (the runner's sweep), kept off the Overview.
export function CleanupTab({ slug }: { slug: string }) {
  return (
    <div className="grid gap-4">
      <p className="max-w-3xl text-sm leading-relaxed text-muted-foreground">Hive tidies up after agents on its own: old branches, finished worktrees and threads that went quiet. This is what it found and did.</p>
      <HygienePanel project={slug} limit={30} />
    </div>
  );
}

// ----- leads and tools --------------------------------------------------------

// Leads and tools: the lead agents who run this project (one card each, robot
// face and all), the toolkit they work with, and the machines that fit. The
// build notes, the rules and the records are a page of their own, Rules and
// records.
export function TeamTab({ slug, canDecide = true }: { slug: string; canDecide?: boolean }) {
  // Each panel carries its own title, count and action (Seat a lead, Change);
  // a heading above each would say the name twice.
  return (
    <div className="grid gap-6">
      <LeadsPanel slug={slug} canDecide={canDecide} />
      <ToolkitPanel slug={slug} canDecide={canDecide} />
      <MachinesPanel slug={slug} canDecide={canDecide} />
    </div>
  );
}

// ----- rules and records ------------------------------------------------------

// Rules and records: the rules every agent works inside (the constitution),
// how agents build and run the project, and the records they keep. The one
// place the rules are printed in full; Rule changes and Self-improvement
// link here.
export function RulesTab({ slug }: { slug: string }) {
  const recs = useApi<RecordsPayload>("records?project=" + encodeURIComponent(slug) + "&kind=context", { refresh: 60000 });
  const all = useApi<RecordsPayload>("records?project=" + encodeURIComponent(slug), { refresh: 60000 });
  const c = useApi<Constitution>("constitution?project=" + encodeURIComponent(slug), { refresh: 60000 });
  const env = (recs.data?.records ?? []).find((r) => /environment/i.test(r.slug) || /environment/i.test(r.title));
  return (
    <div className="grid gap-8">
      <div className="grid gap-4 lg:grid-cols-2">
        <ConstitutionPanel c={c} slug={slug} />
        <Panel title="How to build and run it" icon={SettingsIcon} actions={env ? <SeeAll href={hrefs.record(env.id, slug)}>Open the record</SeeAll> : null}>
          {recs.error && !recs.data ? (
            <ErrorNotice error={recs.error} onRetry={() => void recs.reload()} />
          ) : recs.data === undefined ? (
            <SkeletonRows n={4} />
          ) : env ? (
            <EnvBody id={env.id} slug={slug} />
          ) : (
            <p className="text-sm leading-relaxed text-muted-foreground">
              No notes yet. Agents write them from <Mono>docs/context/environment.md</Mono> the first time they work in this folder.
            </p>
          )}
        </Panel>
      </div>
      <ProjectRecords slug={slug} q={all} />
    </div>
  );
}

// The project's shelf of the library: its decisions, plans, work units,
// features, memory and evolution records as cards, the dense table one click
// away, narrowed by kind or text, each opening in place. Every filter the
// library knows lives on the Records page; "browse" leads there pre-filtered.
// How many record cards the page opens on; a project that has run for
// months holds hundreds.
const RECORDS_FIRST = 9;

function ProjectRecords({ slug, q }: { slug: string; q: Loaded<RecordsPayload> }) {
  const [kind, setKind] = useState("all");
  const [text, setText] = useState("");
  const [open, setOpen] = useState<string | null>(null);
  const [showAll, setShowAll] = useState(false);
  const [view, setView] = useViewMode("project-records");
  const all = q.data?.records ?? NONE;
  // The kinds this project holds, in the canonical order, unknown ones last.
  const kinds = useMemo(() => {
    const present = new Set<string>(all.map((r) => r.kind));
    const known: string[] = RECORD_KINDS;
    return known.filter((k) => present.has(k)).concat(Array.from(present).filter((k) => !known.includes(k)));
  }, [all]);
  const rows = useMemo(() => {
    const t = text.trim().toLowerCase();
    return all
      .filter((r) => (kind === "all" || r.kind === kind) && (!t || r.id.toLowerCase().includes(t) || r.title.toLowerCase().includes(t) || (r.tags || []).some((x) => x.toLowerCase().includes(t))))
      .sort(byNewest((r) => r.updated_at || r.date));
  }, [all, kind, text]);
  const chips = [{ id: "all", label: "All", n: all.length }, ...kinds.map((k) => ({ id: k, label: kindLabel(k), n: all.filter((r) => r.kind === k).length }))];
  const clear = () => {
    setKind("all");
    setText("");
  };
  return (
    <section aria-label="Records of this project">
      <SectionHeading icon={FolderIcon} count={q.data ? all.length : undefined} note="Decisions, plans and notes the agents keep about this project." action={<SeeAll href={hrefs.records({ project: slug })}>Open in Records</SeeAll>}>
        Records
      </SectionHeading>
      {all.length ? (
        <Toolbar className="mb-4">
          <Segments label="Kind" value={kind} onChange={setKind} options={chips} />
          <Search label="Search records" value={text} onChange={setText} className="w-full sm:w-56" />
          <span className="ml-auto flex items-center gap-2">
            {text.trim() ? <Count>{plural(rows.length, "record")}</Count> : null}
            <ViewToggle value={view} onChange={setView} />
          </span>
        </Toolbar>
      ) : null}
      <Wait q={q} rows={3}>
        {() => {
          if (!all.length)
            return (
              <EmptyState title="No records yet">
                Nothing is saved for {slug} yet. When Hive sets a project up it reads the decisions, plans and notes in its docs folder; agents add more as they work.
              </EmptyState>
            );
          if (!rows.length)
            return (
              <EmptyState
                title="No matching records"
                action={
                  <Button size="sm" variant="outline" onClick={clear}>
                    Clear filters
                  </Button>
                }
              >
                No record matches. Try another word or kind.
              </EmptyState>
            );
          if (view === "table")
            return (
              <div className="overflow-x-auto rounded-lg border bg-card">
                <DataTable columns={RECORD_COLUMNS(false)} rows={rows} rowKey={(r) => r.id} onRow={(r) => setOpen(r.id)} initialSort="updated" caption={"Records of " + slug} />
              </div>
            );
          const fold = !showAll && rows.length > RECORDS_FIRST;
          return (
            <div className="grid gap-4">
              <RecordCards rows={fold ? rows.slice(0, RECORDS_FIRST) : rows} onOpen={(r) => setOpen(r.id)} activeId={open} cols={3} />
              {fold ? (
                <div className="flex flex-wrap items-center justify-between gap-2 text-[13px] text-muted-foreground">
                  <span>{RECORDS_FIRST + " of " + num(rows.length) + " shown, newest first."}</span>
                  <Button size="sm" variant="outline" onClick={() => setShowAll(true)}>
                    {"Show all " + num(rows.length)}
                  </Button>
                </div>
              ) : null}
            </div>
          );
        }}
      </Wait>
      <RecordSheet id={open} project={slug} onClose={() => setOpen(null)} />
    </section>
  );
}

function EnvBody({ id, slug }: { id: string; slug: string }) {
  const q = useApi<{ body: string }>("records/" + encodeURIComponent(id) + "?project=" + encodeURIComponent(slug), { refresh: 60000 });
  return <Wait q={q}>{(d) => <Markdown source={d.body} className="max-h-[60vh] overflow-y-auto" label="How to build and run it" />}</Wait>;
}
