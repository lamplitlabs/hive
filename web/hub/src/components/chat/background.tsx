"use client";

// Background sessions: the work the fleet does on its own - improving a
// project, reviewing a pull request, researching, a lead's sitting, a vote,
// the daily clean-up. Each is a job an agent runs, so each is a session:
// the Sessions page lists them under its own, by category, and opens one
// the way it opens a conversation - what was asked, what the agent did step
// by step (live while it works), and what it came to.
//
// The list is GET /api/v1/chat/background (one row per piece of work: the
// same job queued again folds into its newest), the open view GET
// /api/v1/chat/background/{job} plus the run's steps from
// /harness/sessions/{id}. The words and the order are in
// background-state.ts.

import Link from "next/link";
import { Fragment, useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  ArrowLeftIcon,
  ChevronDownIcon,
  ChevronRightIcon,
  ClockIcon,
  LoaderCircleIcon,
  MoreHorizontalIcon,
  PanelRightIcon,
} from "lucide-react";
import {
  Activity,
  SessionIdContext,
  TypingDots,
  lastStepWords,
} from "@/components/chat/activity";
import {
  BACKGROUND_CATEGORIES,
  askedBy,
  backgroundAt,
  backgroundFinished,
  backgroundFootnote,
  backgroundKindWord,
  backgroundMood,
  backgroundTitle,
  backgroundWorking,
  endedEarlyWords,
  foldKey,
  mergeBackground,
  olderFrom,
  outcomeOf,
  repeatWords,
  resultAddsWords,
  shownBackground,
  transcriptSteps,
  waitTime,
  workingWords,
} from "@/components/chat/background-state";
import { Canvas, useCanvas } from "@/components/chat/canvas";
import { CHIP, InboxHeading, InboxList } from "@/components/chat/inbox-list";
import { BackButton, Pane } from "@/components/chat/split";
import { TONE_TEXT, relShort } from "@/components/chat/task-groups";
import { useRunStepsState } from "@/components/chat/task-view";
import { useWorkPanel } from "@/components/chat/use-work-panel";
import { ProjectAvatar } from "@/components/hive/avatar";
import { FilterChip } from "@/components/hive/filter-chip";
import { JobStopButton } from "@/components/hive/job-stop";
import { machineName } from "@/components/hive/job-stop-state";
import { Markdown } from "@/components/hive/markdown";
import { HiveMascot } from "@/components/hive/mascots";
import { ErrorNotice, Kv, SkeletonRows } from "@/components/hive/panel";
import { StatusIcon } from "@/components/hive/status-badge";
import { Mono, ProjectLink, When } from "@/components/hive/who";
import { Button } from "@/components/ui/button";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import {
  api,
  enc,
  query,
  type BackgroundCategory,
  type BackgroundDetail,
  type BackgroundEarlier,
  type BackgroundListResponse,
  type BackgroundSession,
  type HarnessSession,
} from "@/lib/api";
import { makeTab } from "@/lib/canvas";
import { useFollowEnd } from "@/lib/follow-end";
import { num, plural, span } from "@/lib/format";
import { hrefs } from "@/lib/nav";
import { useApi, useNow } from "@/lib/use-api";
import { cn } from "@/lib/utils";
import { agentName, statusWord } from "@/lib/words";

// A brief and a result are written line by line (a card's "File:" and
// "Variable:" lines, a report's SUMMARY and FINDING lines): Markdown would
// run those together, so their paragraphs keep their line breaks.
// (The stylesheet's Markdown rules sit outside its layers, so taking the
// last paragraph's margin away needs the important mark.)
const LINES = "[&_p]:whitespace-pre-line [&_li]:whitespace-pre-line";

// An older hub has no such route (404) or no jobs table (503): the section
// is simply absent there, like every other part the hub cannot answer.
const UNAVAILABLE = /not available yet|not found|HTTP 404|HTTP 503/i;

// ----- the list ---------------------------------------------------------------

interface Older {
  category: string;
  rows: BackgroundSession[];
  next: string | null;
  loaded: boolean;
}
const NO_OLDER: Older = { category: "", rows: [], next: null, loaded: false };

// The Sessions page's Background section: how much runs right now, a chip
// per kind of work with its count of the last day, and the sessions - the
// ones still going first, then the newest finished. Nothing at all on a
// machine where the fleet has not worked on its own yet.
export function BackgroundSessions({ onOpen }: { onOpen: (job: string) => void }) {
  const now = useNow(15000);
  const [category, setCategory] = useState<BackgroundCategory | "">("");
  const [all, setAll] = useState(false);
  const [older, setOlder] = useState<Older>(NO_OLDER);
  const [busy, setBusy] = useState(false);
  // The unfiltered list carries the chips' numbers (the hub never narrows
  // them by category), so they stay put while a picked category loads; a
  // picked category is one more read of the same route.
  const everything = useApi<BackgroundListResponse>("chat/background", { refresh: 10000 });
  const picked = useApi<BackgroundListResponse>(
    category ? "chat/background" + query({ category }) : null,
    { refresh: 10000 },
  );
  const list = category ? picked : everything;
  const counts = everything.data?.counts;
  const working = everything.data?.working ?? 0;

  const pages = older.category === category ? older : NO_OLDER;
  const rows = useMemo(
    () => mergeBackground(list.data?.sessions ?? [], pages.rows),
    [list.data, pages.rows],
  );
  const { going, finished, hidden } = shownBackground(rows, all);
  const olderAt = olderFrom(finished, now);
  const next = pages.loaded ? pages.next : list.data?.has_more ? list.data.next_before : null;

  const pick = (c: BackgroundCategory | "") => {
    setCategory(c);
    setAll(false);
  };
  const more = useCallback(async () => {
    if (!next || busy) return;
    setBusy(true);
    try {
      const page = await api<BackgroundListResponse>(
        "chat/background" + query({ category: category || undefined, before: next }),
      );
      setOlder((cur) => ({
        category,
        rows: [...(cur.category === category ? cur.rows : []), ...page.sessions],
        next: page.has_more ? page.next_before : null,
        loaded: true,
      }));
    } catch {
      // The button stays; the next press asks again.
    } finally {
      setBusy(false);
    }
  }, [next, busy, category]);

  if (everything.error && !everything.data) {
    if (everything.status === 404 || everything.status === 503 || UNAVAILABLE.test(everything.error)) return null;
    return (
      <section className="grid min-w-0 gap-2.5" aria-labelledby="inbox-background">
        <InboxHeading id="inbox-background">Background</InboxHeading>
        <ErrorNotice error={everything.error} what="background sessions" onRetry={() => void everything.reload()} />
      </section>
    );
  }
  // Nothing has ever run on its own here: no heading for an empty list.
  if (!counts || (!category && !rows.length)) return null;

  const label = BACKGROUND_CATEGORIES.find((c) => c.id === category)?.label ?? "";
  return (
    <section className="grid min-w-0 gap-2.5" aria-labelledby="inbox-background">
      <div className="flex min-w-0 flex-wrap items-baseline justify-between gap-x-3 gap-y-0.5">
        <InboxHeading id="inbox-background">Background</InboxHeading>
        <p className="min-w-0 text-xs text-muted-foreground" aria-live="polite">
          <span className={cn(working > 0 && "font-medium text-primary")}>{workingWords(working)}</span>
          <span aria-hidden> · </span>
          {num(counts.all)} in the last day
        </p>
      </div>
      {/* Seven chips wrap to three ragged lines on a phone: there they are
          one line that scrolls sideways, the cut chip at the edge saying so. */}
      <div
        className="flex min-w-0 flex-wrap gap-1.5 max-sm:-mx-4 max-sm:flex-nowrap max-sm:overflow-x-auto max-sm:px-4 max-sm:[scrollbar-width:none] max-sm:[&>*]:shrink-0"
        role="group"
        aria-label="Kind of background work"
      >
        <FilterChip active={!category} count={counts.all} onClick={() => pick("")} title="Everything agents do on their own">
          All
        </FilterChip>
        {BACKGROUND_CATEGORIES.map((c) => (
          <FilterChip key={c.id} active={category === c.id} count={counts[c.id] ?? 0} onClick={() => pick(c.id)} title={c.hint}>
            {c.label}
          </FilterChip>
        ))}
      </div>
      {!list.data ? (
        <SkeletonRows n={3} />
      ) : rows.length ? (
        <InboxList>
          {going.map((s) => (
            <BackgroundRow key={foldKey(s)} s={s} now={now} onOpen={onOpen} />
          ))}
          {finished.map((s, i) => (
            <Fragment key={foldKey(s)}>
              {/* The numbers above count the last day; these rows are from before it. */}
              {i === olderAt ? (
                <li className="bg-muted/40 px-4 py-1.5 text-xs font-medium text-muted-foreground" data-testid="background-older">
                  Older than a day
                </li>
              ) : null}
              <BackgroundRow s={s} now={now} onOpen={onOpen} />
            </Fragment>
          ))}
        </InboxList>
      ) : (
        <p className="rounded-xl border border-dashed px-4 py-5 text-center text-sm text-muted-foreground">
          {"No " + label.toLowerCase() + " sessions yet."}
        </p>
      )}
      {hidden > 0 ? (
        <button
          type="button"
          className="justify-self-start text-xs text-link underline-offset-4 hover:underline"
          onClick={() => setAll(true)}
        >
          Show {num(hidden)} more
        </button>
      ) : next ? (
        <button
          type="button"
          className="inline-flex items-center gap-1.5 justify-self-start text-xs text-link underline-offset-4 hover:underline disabled:opacity-60"
          disabled={busy}
          onClick={() => void more()}
        >
          {busy ? <LoaderCircleIcon className="size-3 animate-spin" aria-hidden /> : null}
          Show older
        </button>
      ) : null}
    </section>
  );
}

// One background session, in the row every session has: its state, the
// title, one quiet line saying where it runs, what kind of work it is and
// who does it, its word, and when it last moved.
function BackgroundRow({
  s,
  now,
  onOpen,
}: {
  s: BackgroundSession;
  now: number;
  onOpen: (job: string) => void;
}) {
  const m = backgroundMood(s);
  const until = s.job_status === "waiting" ? waitTime(s.wait_until, now) : "";
  const agent = agentName(s.agent, s.project);
  // How often it ran stands before the agent: on a phone the line is cut at
  // its end, and "ran 505 times" says more than who ran the last one.
  const meta = [s.project, backgroundKindWord(s.kind), repeatWords(s.runs), agent].filter(Boolean);
  const title = backgroundTitle(s.title, s.kind);
  return (
    <li className="min-w-0">
      <button
        type="button"
        onClick={() => onOpen(s.job)}
        className="group flex w-full min-w-0 items-center gap-3 px-4 py-3 text-left transition-colors duration-120 ease-out-soft hover:bg-muted/50 focus-visible:bg-muted/50 focus-visible:outline-none motion-reduce:transition-none"
        data-background={s.category}
      >
        <StatusIcon status={m.icon} label={m.word} className="size-[18px]" />
        <span className="grid min-w-0 flex-1 gap-0.5">
          <span className="truncate text-[15px] font-medium leading-5 text-foreground" title={s.title || title}>
            {title}
          </span>
          <span className="flex min-w-0 items-center gap-1.5 text-[13px] leading-5 text-muted-foreground">
            {s.project ? <ProjectAvatar slug={s.project} name={s.project} size={20} /> : null}
            {until ? (
              <>
                <time dateTime={s.wait_until} className="shrink-0 font-medium text-foreground">Until {until}</time>
                <span aria-hidden>·</span>
              </>
            ) : null}
            <span className="truncate">{meta.join(" · ")}</span>
          </span>
        </span>
        <span className={cn("hidden shrink-0 rounded-full px-2 py-0.5 text-xs font-medium sm:inline-flex", CHIP[m.tone])}>
          {m.word}
        </span>
        <span className="w-8 shrink-0 text-right text-xs tabular-nums text-muted-foreground">
          {relShort(backgroundAt(s), now)}
        </span>
        <ChevronRightIcon
          aria-hidden
          className="size-4 shrink-0 text-muted-foreground/60 transition-transform group-hover:translate-x-0.5 group-hover:text-foreground motion-reduce:transition-none"
        />
      </button>
    </li>
  );
}

// ----- one session, open ------------------------------------------------------

const GONE = /^No job\b|\bnot found\b|HTTP 404/i;

export function BackgroundView({
  job,
  onBack,
  onGone,
  onOpen,
}: {
  job: string;
  onBack: () => void;
  onGone: () => void;
  onOpen: (job: string) => void;
}) {
  const detail = useApi<BackgroundDetail>("chat/background/" + enc(job), { refresh: 10000 });
  const working = !!detail.data && !backgroundFinished(detail.data.session);
  // The poll is the net; while an agent is at it the view asks more often.
  const reload = detail.reload;
  useEffect(() => {
    if (!working) return;
    const timer = setInterval(() => {
      if (typeof document === "undefined" || !document.hidden) void reload();
    }, 3000);
    return () => clearInterval(timer);
  }, [working, reload]);
  const goneRef = useRef(onGone);
  useEffect(() => {
    goneRef.current = onGone;
  }, [onGone]);
  const gone = !!detail.error && !detail.data && (detail.status === 404 || GONE.test(detail.error));
  useEffect(() => {
    if (gone) goneRef.current();
  }, [gone]);

  if (!detail.data)
    return (
      <Pane
        main={
          <div className="grid gap-3">
            <BackButton onBack={onBack} />
            {detail.error ? (
              <ErrorNotice error={detail.error} what="session" onRetry={() => void detail.reload()} />
            ) : (
              <SkeletonRows n={6} />
            )}
          </div>
        }
      />
    );
  return <BackgroundBody d={detail.data} onBack={onBack} onOpen={onOpen} reload={detail.reload} />;
}

function BackgroundBody({
  d,
  onBack,
  onOpen,
  reload,
}: {
  d: BackgroundDetail;
  onBack: () => void;
  onOpen: (job: string) => void;
  reload: () => Promise<void>;
}) {
  const s = d.session;
  const mood = backgroundMood(s);
  const working = backgroundWorking(s);
  const finished = backgroundFinished(s);
  // The run the view follows: the job's latest. Earlier ones (a run put on
  // hold for an update, a retry) fold above it.
  const run = d.runs.length ? d.runs[d.runs.length - 1] : null;
  const before = d.runs.slice(0, -1);
  const sid = run?.id ?? "";
  const { steps, loaded } = useRunStepsState(sid, working);
  const shown = useMemo(() => transcriptSteps(steps), [steps]);
  const ctl = useCanvas({ session: sid, steps, live: working, initial: [makeTab("brief")] });
  const [showWork, setShowWork] = useWorkPanel();
  const texts = useMemo(
    () => [s.brief, ...steps.filter((st) => st.kind === "fetch").map((st) => st.content)],
    [s.brief, steps],
  );
  const { box, content, away, onScroll, jump } = useFollowEnd(shown.length + ":" + s.job_status + ":" + sid);
  const agent = agentName(s.agent || run?.agent, s.project);
  const last = shown.length ? shown[shown.length - 1] : null;

  const section = (
    <section className="flex min-h-0 min-w-0 flex-col gap-3 lg:flex-1">
      {/* The same quiet header as a session: back, Pip, the title, one line
          of where it stands, the work panel and a menu for the rest. */}
      {/* On a phone the title and its line take the first row whole and the
          buttons the second: beside Show work (and Stop while it runs) the
          line had room for "Failed · demo-app · E…" and no more. */}
      <header className="enter flex min-w-0 items-center gap-3 max-sm:flex-wrap max-sm:gap-y-2">
        <Tooltip>
          <TooltipTrigger asChild>
            <Button
              type="button"
              variant="ghost"
              size="icon-sm"
              className="-ml-1.5 hidden shrink-0 text-muted-foreground hover:text-foreground lg:inline-flex"
              onClick={onBack}
              aria-label="All sessions"
            >
              <ArrowLeftIcon />
            </Button>
          </TooltipTrigger>
          <TooltipContent>All sessions</TooltipContent>
        </Tooltip>
        <HiveMascot mood={mood.pip} size={36} className={cn("shrink-0 max-sm:hidden", working && "float")} title={mood.word} />
        <div className="grid min-w-0 flex-1 gap-0.5 max-sm:basis-full">
          <h1
            className="line-clamp-2 text-base font-semibold leading-6 tracking-tight text-foreground anywhere sm:line-clamp-1 sm:text-lg"
            title={s.title}
          >
            {backgroundTitle(s.title, s.kind)}
          </h1>
          <p className="flex min-w-0 items-center gap-x-2 overflow-hidden text-[13px] text-muted-foreground">
            <span className={cn("inline-flex shrink-0 items-center gap-1.5 font-medium", TONE_TEXT[mood.tone])}>
              {working ? (
                <LoaderCircleIcon className="size-3.5 animate-spin motion-reduce:animate-none" />
              ) : (
                <span className={cn("live-dot size-2 rounded-full", mood.dot)} aria-hidden />
              )}
              {mood.word}
            </span>
            <span aria-hidden>·</span>
            <span className="min-w-0 truncate">
              <ProjectLink slug={s.project} />
            </span>
            <span aria-hidden>·</span>
            <span className="shrink-0">{backgroundKindWord(s.kind)}</span>
            {agent ? (
              <>
                <span aria-hidden>·</span>
                <span className="min-w-0 truncate">{agent}</span>
              </>
            ) : null}
          </p>
        </div>
        <JobStopButton job={s.job} status={s.job_status} executor={run?.executor} title={s.title} onDone={reload} />
        <Button
          type="button"
          size="sm"
          variant={showWork ? "secondary" : "outline"}
          className="shrink-0"
          aria-pressed={showWork}
          onClick={() => setShowWork(!showWork)}
          title={showWork ? "Hide the brief, terminal and files" : "Show the brief, terminal and files"}
        >
          <PanelRightIcon />
          {showWork ? "Hide work" : "Show work"}
        </Button>
        <DropdownMenu>
          <DropdownMenuTrigger asChild>
            <Button
              type="button"
              size="icon-sm"
              variant="ghost"
              className="shrink-0 text-muted-foreground hover:text-foreground"
              aria-label="More for this session"
            >
              <MoreHorizontalIcon />
            </Button>
          </DropdownMenuTrigger>
          <DropdownMenuContent align="end" className="w-64 p-1.5">
            <DropdownMenuLabel className="grid gap-0.5 text-xs font-normal text-muted-foreground">
              <span className="truncate">Agents started this on their own</span>
              <span className="truncate" title={s.job}>
                {s.job}
              </span>
            </DropdownMenuLabel>
            {sid ? (
              <>
                <DropdownMenuSeparator />
                <DropdownMenuItem asChild>
                  <Link href={hrefs.harness({ id: sid })}>Open on the Runs page</Link>
                </DropdownMenuItem>
              </>
            ) : null}
          </DropdownMenuContent>
        </DropdownMenu>
      </header>

      <div className="relative flex min-h-0 min-w-0 flex-col overflow-hidden rounded-xl border bg-card shadow-card lg:flex-1">
        <div
          ref={box}
          onScroll={onScroll}
          // On a phone the header is a row taller (the buttons sit under
          // the title): the box gives that row back, so the latest step
          // stays above the tab bar.
          className="relative max-h-[calc(100dvh-14rem)] min-h-[20rem] min-w-0 flex-1 overflow-y-auto px-3 py-5 max-sm:max-h-[calc(100dvh-17rem)] sm:px-6 sm:py-6 lg:max-h-none lg:min-h-0"
          role="log"
          aria-live="polite"
          aria-label="Transcript"
        >
          <div ref={content} className="mx-auto grid w-full max-w-3xl min-w-0 gap-6">
            <BriefBubble s={s} />
            {before.map((r, i) => (
              <EarlierRun key={r.id} run={r} n={i + 1} />
            ))}
            {sid && !loaded ? <SkeletonRows n={4} /> : null}
            {shown.length ? (
              // A job's run keeps no screenshots of a conversation's folder.
              <SessionIdContext.Provider value="">
                <Activity steps={shown} live={working} />
              </SessionIdContext.Provider>
            ) : null}
            {working ? (
              <div className="flex min-w-0 items-center gap-2.5 px-1.5 text-[13px] text-muted-foreground">
                <TypingDots className="shrink-0 text-primary" />
                <span className="min-w-0 truncate">{last ? lastStepWords(last) : "Starting up…"}</span>
                {run ? <RunClock since={run.started_at} /> : null}
              </div>
            ) : finished ? (
              <Ending s={s} run={run} empty={loaded && !shown.length} adds={!sid || (loaded && resultAddsWords(s.result, shown))} />
            ) : (
              <Waiting s={s} />
            )}
            {d.earlier_total > 0 ? <EarlierJobs rows={d.earlier} total={d.earlier_total} onOpen={onOpen} /> : null}
          </div>
        </div>
        {away ? (
          <button
            type="button"
            onClick={jump}
            className="pop absolute bottom-3 left-1/2 -translate-x-1/2 rounded-full border bg-card px-3 py-1 text-xs font-medium shadow-pop hover:bg-muted/60"
          >
            <ChevronDownIcon className="mr-1 inline size-3" aria-hidden /> Jump to the latest
          </button>
        ) : null}
      </div>
      <p className="px-1 text-xs text-muted-foreground">
        {backgroundFootnote(s)}
      </p>
    </section>
  );

  const canvas = (
    <Canvas
      ctl={ctl}
      label="Work of this session"
      session={sid}
      steps={steps}
      live={working}
      texts={texts}
      menu={["terminal", "plan", "brief", "links"]}
      panels={{ brief: <BriefPanel s={s} run={run} runs={d.runs.length} /> }}
    />
  );

  return <Pane main={section} wide={ctl.wide} panel={showWork ? canvas : undefined} />;
}

// What the agent was asked, where a conversation shows what the owner
// wrote: on the right, with who asked. A job's brief is long (the runner
// writes the whole of it), so it opens folded to its first lines.
function BriefBubble({ s }: { s: BackgroundDetail["session"] }) {
  const [open, setOpen] = useState(false);
  const long = s.brief.length > 600 || s.brief.split("\n").length > 9;
  return (
    <div className="grid min-w-0 justify-items-end gap-1">
      <p className="flex min-w-0 items-center gap-x-2 px-1 text-xs text-muted-foreground">
        <span className="font-medium text-foreground">{askedBy(s.created_by, (id) => agentName(id, s.project))}</span>
        <When d={s.created_at} />
      </p>
      <div className="grid min-w-0 max-w-[72ch] gap-2 rounded-lg bg-muted px-4 py-3 text-sm leading-relaxed text-foreground">
        <div className={cn("relative min-w-0", long && !open && "max-h-44 overflow-hidden")}>
          {s.brief.trim() ? (
            <Markdown source={s.brief} compact className={cn(LINES, "[&_pre]:whitespace-pre-wrap [&>:last-child]:mb-0!")} />
          ) : (
            <p className="font-medium anywhere">{s.title}</p>
          )}
          {long && !open ? (
            <span aria-hidden className="pointer-events-none absolute inset-x-0 bottom-0 h-12 bg-gradient-to-b from-transparent to-muted" />
          ) : null}
        </div>
        {long ? (
          <button
            type="button"
            className="justify-self-start text-xs font-medium text-link underline-offset-4 hover:underline"
            aria-expanded={open}
            onClick={() => setOpen((v) => !v)}
          >
            {open ? "Show less" : "Show the whole brief"}
          </button>
        ) : null}
      </div>
    </div>
  );
}

// A run of this job before the one shown: Hive put it on hold for an
// update, or it stopped and the job was run again. Its steps load when it
// is opened.
function EarlierRun({ run, n }: { run: HarnessSession; n: number }) {
  const [open, setOpen] = useState(false);
  return (
    <details className="group/run min-w-0" onToggle={(e) => setOpen(e.currentTarget.open)}>
      <summary className="flex w-fit min-h-8 max-w-full cursor-pointer list-none items-center gap-2 rounded-full border border-border/70 bg-muted/40 px-3 text-[13px] leading-snug text-muted-foreground select-none hover:bg-muted hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring [&::-webkit-details-marker]:hidden">
        <ClockIcon className="size-3.5 shrink-0" aria-hidden />
        <span className="min-w-0 truncate">
          {"Earlier run " + n + " · " + statusWord(run.status) + " · " + plural(run.steps, "step")}
        </span>
        <ChevronRightIcon className="size-3.5 shrink-0 transition-transform duration-150 group-open/run:rotate-90 motion-reduce:transition-none" aria-hidden />
      </summary>
      {open ? <EarlierRunSteps id={run.id} /> : null}
    </details>
  );
}

function EarlierRunSteps({ id }: { id: string }) {
  const { steps, loaded } = useRunStepsState(id, false);
  const shown = useMemo(() => transcriptSteps(steps), [steps]);
  return (
    <div className="mt-3 min-w-0 border-l border-border/70 pl-3">
      {!loaded ? (
        <SkeletonRows n={3} />
      ) : shown.length ? (
        <SessionIdContext.Provider value="">
          <Activity steps={shown} />
        </SessionIdContext.Provider>
      ) : (
        <p className="text-[13px] text-muted-foreground">Its steps are no longer kept.</p>
      )}
    </div>
  );
}

function RunClock({ since }: { since: string }) {
  const now = useNow(1000);
  const t = Date.parse(since);
  if (!Number.isFinite(t)) return null;
  return <span className="tnum shrink-0 text-muted-foreground">{span(Math.max(0, Math.round((now - t) / 1000)))}</span>;
}

// How it ended: the word the list shows, how long it took, and - when the
// transcript does not already end with them - the words the job was closed
// with (the runner's verdict on a run whose work did not pass, a stop).
function Ending({
  s,
  run,
  empty,
  adds,
}: {
  s: BackgroundDetail["session"];
  run: HarnessSession | null;
  empty: boolean;
  adds: boolean;
}) {
  const mood = backgroundMood(s);
  const took = run && run.ended_at ? (Date.parse(run.ended_at) - Date.parse(run.started_at)) / 1000 : NaN;
  const facts = [
    run && run.steps ? plural(run.steps, "step") : "",
    Number.isFinite(took) && took > 0 ? span(took) : "",
  ].filter(Boolean);
  // How the run itself stopped, when that is not "it finished": a limit, a
  // provider error, a cancel.
  const said = outcomeOf(s.result).text;
  const stopped = endedEarlyWords({
    word: run && run.status !== "submitted" && run.status !== "running" ? statusWord(run.status) : "",
    error: run?.error ?? "",
    moodWord: mood.word,
    result: s.result,
    resultShown: adds && !!said,
  });
  return (
    <div
      className={cn(
        "grid min-w-0 gap-2 rounded-lg border px-3.5 py-3 text-sm",
        mood.tone === "bad" ? "border-bad/30 bg-bad/[0.06]" : "bg-muted/30",
      )}
    >
      <p className="flex min-w-0 flex-wrap items-center gap-x-2 gap-y-0.5">
        <StatusIcon status={mood.icon} label={mood.word} />
        <span className="font-medium text-foreground">{mood.word}</span>
        {facts.length ? <span className="text-muted-foreground">{"· " + facts.join(" · ")}</span> : null}
        {/* When it ended stands at the right, as on a row of the list: no
            dot to be left alone at a line's start when a phone wraps it. */}
        <When d={backgroundAt(s)} className="ml-auto whitespace-nowrap text-muted-foreground" />
      </p>
      {stopped ? <p className="text-[13px] text-muted-foreground anywhere">{stopped}</p> : null}
      {empty ? <p className="text-[13px] text-muted-foreground">The steps of this run are no longer kept; what it came to is below.</p> : null}
      {adds && said ? <Markdown source={said} compact className={cn(LINES, "min-w-0 [&_pre]:whitespace-pre-wrap [&>:last-child]:mb-0!")} /> : null}
    </div>
  );
}

// Not started yet: queued behind other work, or held back by something it
// needs.
function Waiting({ s }: { s: BackgroundDetail["session"] }) {
  const now = useNow(15000);
  if (s.job_status === "waiting") {
    const until = waitTime(s.wait_until, now);
    return (
      <div className="flex min-w-0 items-center gap-2.5 px-1.5 text-[13px] text-muted-foreground">
        <ClockIcon className="size-3.5 shrink-0" aria-hidden />
        <span className="min-w-0 break-words">
          {until ? <>Waiting until <time dateTime={s.wait_until}>{until}</time>.</> : "Waiting."}{s.result ? ` ${s.result}` : ""}
        </span>
      </div>
    );
  }
  return (
    <div className="flex min-w-0 items-center gap-2.5 px-1.5 text-[13px] text-muted-foreground">
      <ClockIcon className="size-3.5 shrink-0" aria-hidden />
      <span className="min-w-0">
        {s.job_status === "blocked"
          ? "Held back until what it needs is there."
          : "Waiting for a free agent. It starts by itself."}{" "}
        Queued <When d={s.created_at} />.
      </span>
    </div>
  );
}

// The same work, queued before: what each earlier time came to, newest
// first, each opening as its own session.
function EarlierJobs({
  rows,
  total,
  onOpen,
}: {
  rows: BackgroundEarlier[];
  total: number;
  onOpen: (job: string) => void;
}) {
  const now = useNow(30000);
  return (
    <details className="group/earlier min-w-0">
      <summary className="flex w-fit min-h-8 max-w-full cursor-pointer list-none items-center gap-2 rounded-md px-1.5 text-[13px] text-muted-foreground select-none hover:bg-muted/50 hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring [&::-webkit-details-marker]:hidden">
        <ChevronRightIcon className="size-3.5 shrink-0 transition-transform duration-150 group-open/earlier:rotate-90 motion-reduce:transition-none" aria-hidden />
        {"The same work ran " + plural(total, "time") + " before"}
      </summary>
      <ul className="mt-2 grid min-w-0 divide-y divide-border overflow-hidden rounded-lg border" role="list">
        {rows.map((e) => {
          const m = backgroundMood({ job_status: e.job_status, status: "", result: e.result });
          const said = outcomeOf(e.result).text;
          return (
            <li key={e.job} className="min-w-0">
              <button
                type="button"
                onClick={() => onOpen(e.job)}
                className="group flex w-full min-w-0 items-center gap-2.5 px-3 py-2 text-left text-[13px] hover:bg-muted/50 focus-visible:bg-muted/50 focus-visible:outline-none"
              >
                <StatusIcon status={m.icon} label={m.word} className="size-3.5" />
                <span className="min-w-0 flex-1 truncate text-foreground" title={said || m.word}>
                  {said || m.word}
                </span>
                <span className="hidden shrink-0 text-muted-foreground sm:inline">{agentName(e.agent)}</span>
                <span className="w-8 shrink-0 text-right text-xs tabular-nums text-muted-foreground">{relShort(e.at, now)}</span>
              </button>
            </li>
          );
        })}
      </ul>
      {total > rows.length ? (
        <p className="mt-1.5 px-1 text-xs text-muted-foreground">{"The " + num(rows.length) + " latest are listed."}</p>
      ) : null}
    </details>
  );
}

// The Brief tab of the work panel: the whole brief and the facts of the
// job and its run, ids included, for whoever needs them.
function BriefPanel({
  s,
  run,
  runs,
}: {
  s: BackgroundDetail["session"];
  run: HarnessSession | null;
  runs: number;
}) {
  const rows: [React.ReactNode, React.ReactNode][] = [
    ["Kind", backgroundKindWord(s.kind)],
    ["Asked by", askedBy(s.created_by, (id) => agentName(id, s.project)).replace(/ asked$/, "")],
    ["Agent", agentName(s.agent || run?.agent, s.project) || "Not taken yet"],
  ];
  if (run?.model) rows.push(["Model", run.model]);
  if (run) rows.push(["Machine", machineName(run.executor)]);
  rows.push(["Queued", <When key="q" d={s.created_at} exact />]);
  if (run) rows.push(["Started", <When key="s" d={run.started_at} exact />]);
  if (s.ended_at) rows.push(["Ended", <When key="e" d={s.ended_at} exact />]);
  if (runs > 1) rows.push(["Runs", num(runs)]);
  if (s.branch) rows.push(["Branch", <Mono key="b">{s.branch}</Mono>]);
  rows.push(["Job", <Mono key="j">{s.job}</Mono>]);
  if (run) rows.push(["Run", <Mono key="r">{run.id}</Mono>]);
  if (s.source) rows.push(["Source", <Mono key="src">{s.source}</Mono>]);
  return (
    <>
      <section className="grid min-w-0 gap-1.5" aria-label="What was asked">
        <h3 className="px-1 text-xs font-semibold tracking-wide text-muted-foreground uppercase">What was asked</h3>
        <div className="scroll-thin max-h-[28rem] min-w-0 overflow-y-auto rounded-lg border bg-muted/20 px-3 py-2 text-[13px] leading-relaxed">
          <Markdown source={s.brief || s.title} compact className={cn(LINES, "[&>:last-child]:mb-0!")} />
        </div>
      </section>
      {s.result.trim() ? (
        <section className="grid min-w-0 gap-1.5" aria-label="What it came to">
          <h3 className="px-1 text-xs font-semibold tracking-wide text-muted-foreground uppercase">What it came to</h3>
          <div className="scroll-thin max-h-72 min-w-0 overflow-y-auto rounded-lg border bg-muted/20 px-3 py-2 text-[13px] leading-relaxed">
            <Markdown source={s.result} compact className={cn(LINES, "[&_pre]:whitespace-pre-wrap [&>:last-child]:mb-0!")} />
          </div>
        </section>
      ) : null}
      <section className="grid min-w-0 gap-1.5" aria-label="Details">
        <h3 className="px-1 text-xs font-semibold tracking-wide text-muted-foreground uppercase">Details</h3>
        <Kv className="px-1 text-[13px]" rows={rows} />
      </section>
    </>
  );
}
