"use client";

// A task, open on the Chat page the way a conversation is: its header, the
// conversation and the composer in the middle; the canvas beside it with the
// steps the lead planned, the brief with its history and facts, and - while
// a step runs - the file its agent edits, its terminal, the pages it reads
// and its plan, opened by themselves (chat/canvas.tsx). The conversation is
// the task's whole feed (tasks/task-activity.tsx): what you asked and said,
// the lead's words with their answers, and every run as it happens, so a
// task reads like a conversation that shows its work.

import Link from "next/link";
import { useRouter } from "next/navigation";
import { useEffect, useMemo, useRef, useState } from "react";
import {
  ArrowLeftIcon,
  ArrowUpIcon,
  BanIcon,
  CircleCheckIcon,
  CircleDashedIcon,
  ListChecksIcon,
  LoaderCircleIcon,
  MessageCircleQuestionIcon,
  MoreHorizontalIcon,
  PanelRightIcon,
  PencilIcon,
} from "lucide-react";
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
import { Textarea } from "@/components/ui/textarea";
import { Canvas, revealCanvas, useCanvas } from "@/components/chat/canvas";
import { useSeen } from "@/components/chat/chat-pane";
import { JobEvidence } from "@/components/chat/job-evidence";
import {
  jobEvidenceTab,
  REPORT_PAGE,
  REPORT_WORD,
  reportJob,
} from "@/components/chat/job-evidence-state";
import { useDictation } from "@/components/chat/mic";
import { BackButton, Pane, PHONE_DOCK } from "@/components/chat/split";
import { useWorkPanel } from "@/components/chat/use-work-panel";
import {
  TONE_TEXT,
  jobWaitingForPr,
  relShort,
  stepWords,
  taskMoodOf,
} from "@/components/chat/task-groups";
import { waitTime } from "@/components/chat/background-state";
import { mergeSteps } from "@/components/harness/harness";
import { Confirm, showApiError } from "@/components/hive/confirm";
import { AnswerButton } from "@/components/hive/decide-buttons";
import { Markdown } from "@/components/hive/markdown";
import { HiveMascot } from "@/components/hive/mascots";
import {
  Disclosure,
  ErrorNotice,
  Kv,
  Notice,
  SkeletonRows,
} from "@/components/hive/panel";
import { JobStopButton } from "@/components/hive/job-stop";
import { Avatar, Mono, ProjectLink, When } from "@/components/hive/who";
import { ExternalChip } from "@/components/tasks/external-chip";
import { LifecyclePanel } from "@/components/tasks/lifecycle";
import { TaskActivityPane } from "@/components/tasks/task-activity";
import {
  CancelTaskDialog,
  TaskProgressBar,
} from "@/components/tasks/task-card";
import { AmendTaskDialog } from "@/components/tasks/task-dialogs";
import { sessionOf } from "@/components/tasks/tasks-state";
import {
  Ago,
  TaskDeliveryLine,
  TaskWorkerInline,
  idleLine,
} from "@/components/tasks/task-work";
import {
  api,
  enc,
  jobArtifactHref,
  query,
  taskProgress,
  writes,
  type HarnessSessionResponse,
  type HarnessStep,
  type Message,
  type MessageChoice,
  type Task,
  type TaskDetail,
  type TaskJob,
  type TaskRevision,
} from "@/lib/api";
import { makeTab } from "@/lib/canvas";
import { plural, sentence } from "@/lib/format";
import { hrefs } from "@/lib/nav";
import { choiceLook, orderChoices } from "@/lib/message-choices";
import { taskDecision } from "@/lib/task-message-status";
import { invalidate, useApi, useNow } from "@/lib/use-api";
import { cn } from "@/lib/utils";
import { agentName, priorityWord } from "@/lib/words";

const isClosed = (t: Task) => t.status === "done" || t.status === "cancelled";

// The hub answers a task that is not there with "No task …" (400) and an
// older one with "not found" (404); either way the page goes back to the
// list rather than retrying forever.
const GONE = /^No task\b|\bnot found\b|HTTP 404/i;

export function TaskView({
  id,
  onBack,
  onGone,
}: {
  id: string;
  onBack: () => void;
  onGone: () => void;
}) {
  // Live events already refresh `tasks/*`; the poll is the net under them,
  // closer while agents are at the steps.
  const detail = useApi<TaskDetail>("tasks/" + enc(id), { refresh: 10000 });
  const t = detail.data?.task;
  const working =
    !!t &&
    (taskProgress(t).working.length > 0 ||
      (detail.data?.jobs ?? []).some((j) => j.status === "leased") ||
      detail.data?.lead_work?.state === "running");
  const reload = detail.reload;
  useEffect(() => {
    if (!working) return;
    const tick = () => {
      if (typeof document === "undefined" || !document.hidden) void reload();
    };
    const timer = setInterval(tick, 3000);
    return () => clearInterval(timer);
  }, [working, reload]);
  const goneRef = useRef(onGone);
  useEffect(() => {
    goneRef.current = onGone;
  }, [onGone]);
  const gone = !!detail.error && !detail.data && GONE.test(detail.error);
  useEffect(() => {
    if (gone) goneRef.current();
  }, [gone]);
  // A session's own task has no page of its own: the session is the work.
  // An old link to it (`?task=`) goes on to the session.
  const router = useRouter();
  const session = sessionOf(t);
  useEffect(() => {
    if (session) router.replace(hrefs.conversations(session));
  }, [session, router]);

  if (detail.error && !detail.data) {
    return (
      <Pane
        main={
          <div className="grid gap-3">
            <BackButton onBack={onBack} />
            <ErrorNotice
              error={detail.error}
              what="task"
              onRetry={() => void detail.reload()}
            />
          </div>
        }
      />
    );
  }
  if (!detail.data || session) {
    return (
      <Pane
        main={
          <div className="grid gap-3">
            <BackButton onBack={onBack} />
            <SkeletonRows n={6} />
          </div>
        }
      />
    );
  }
  return (
    <TaskBody
      d={detail.data}
      onBack={onBack}
      error={detail.error}
      reload={detail.reload}
    />
  );
}

// Every write lands in the task's own rows and in the Chat list; the
// project's Work tab reads the same messages.
const refreshTask = () =>
  invalidate(
    (p) =>
      p.startsWith("tasks") ||
      p.startsWith("messages") ||
      p.startsWith("chat") ||
      p.startsWith("events"),
  );

function TaskBody({
  d,
  onBack,
  error,
  reload,
}: {
  d: TaskDetail;
  onBack: () => void;
  error: string;
  reload: () => Promise<void>;
}) {
  const t = d.task;
  const progress = taskProgress(t);
  const closed = isClosed(t);
  const messages = useMemo(
    () => [...d.messages].sort((a, b) => a.at.localeCompare(b.at)),
    [d.messages],
  );
  // Unlike the paged activity log, task detail holds the question even
  // after hundreds of newer steps. A worker report isn't an answer.
  const decision = taskDecision(t.status, messages);
  // While Hive checks the merged change nothing here waits for an answer.
  const needsAnswer = !t.checking && (t.status === "review" || !!decision);
  const working =
    progress.working.length > 0 || d.jobs.some((j) => j.status === "leased");
  const mood = taskMoodOf({
    status: t.status,
    lead: t.lead,
    needs_you: needsAnswer,
    checking: t.checking,
    working,
    waiting_for_pr: d.jobs.some((j) => jobWaitingForPr(j.status, j.branch)),
    pr: d.delivery?.state,
  });
  // The run the canvas follows: the step being worked on now, else the
  // latest one that ran.
  const run =
    progress.working.find((w) => w.harness_session)?.harness_session ||
    latestRun(d.jobs);
  const runSteps = useRunSteps(run, working);
  const ctl = useCanvas({
    session: run,
    steps: runSteps,
    live: working,
    initial: [makeTab("steps"), makeTab("lifecycle"), makeTab("brief")],
  });
  // A done task shows its report: the step that did the work opens on its
  // page in the canvas (Hive builds it), on the way in and the moment the
  // task is done.
  const reportStep = t.status === "done" ? reportJob(d.jobs) : undefined;
  const reportTab = reportStep ? jobEvidenceTab(reportStep) : null;
  const openTab = ctl.openTab;
  const shownReport = useRef("");
  useEffect(() => {
    if (!reportTab || shownReport.current === reportTab.id) return;
    shownReport.current = reportTab.id;
    openTab(reportTab);
  }, [reportTab, openTab]);
  const leadName = leadWords(t.lead, t.project);
  const [amend, setAmend] = useState(false);
  const [cancel, setCancel] = useState(false);
  const [finish, setFinish] = useState(false);
  const [busy, setBusy] = useState("");
  const [showWork, setShowWork] = useWorkPanel();
  const texts = useMemo(
    () => [
      t.brief,
      ...messages.map((m) => m.body),
      ...runSteps.filter((st) => st.kind === "fetch").map((st) => st.content),
    ],
    [t.brief, messages, runSteps],
  );
  // A typed message jumps to the end. A pick in the pinned panel leaves
  // readers who scrolled up at their place in the log.
  const [jump, setJump] = useState(0);

  // The same mark the board's chat keeps for this task, so a message read
  // there is not new here; the "New" line sits before the first one unseen.
  const latest = messages.length ? messages[messages.length - 1].id : undefined;
  const [seen, markSeen] = useSeen(t.project + ":" + t.id, latest);
  useEffect(() => {
    if (!latest || seen === latest) return;
    const id = setTimeout(markSeen, 1500);
    return () => clearTimeout(id);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [latest, seen]);
  const newBefore = useMemo(() => {
    if (!seen) return null;
    const i = messages.findIndex((m) => m.id === seen);
    return i >= 0 && i + 1 < messages.length ? messages[i + 1].id : null;
  }, [messages, seen]);

  // One tap answers: a reply goes to the lead as the owner's words (and by
  // itself ends a review), "done" closes the task with them, "amend" opens
  // the brief - the same three moves the board's chat offers.
  const pick = async (c: MessageChoice) => {
    if (busy) return;
    if (c.action === "amend") {
      setAmend(true);
      return;
    }
    setBusy("pick");
    try {
      if (c.action === "done")
        await writes.setTaskStatus(t.id, "done", c.label);
      else await writes.sendMessage(t.project, c.label, t.id);
      refreshTask();
      await reload();
    } catch (e) {
      showApiError(
        e,
        c.action === "done"
          ? "The task wasn't closed"
          : "Your answer wasn't sent",
      );
    } finally {
      setBusy("");
    }
  };

  // Shown work opens a tab and brings the panel up with it.
  const openWork = (tab: Parameters<typeof ctl.openTab>[0]) => {
    setShowWork(true);
    ctl.openTab(tab);
  };
  const details = [
    t.lead ? "Lead: " + agentName(t.lead, t.project) : closed ? "No lead agent worked on it" : "No lead agent yet",
    d.jobs.length ? plural(d.jobs.length, "step") : "",
    t.id,
  ].filter(Boolean);
  const section = (
    <section className="flex min-h-0 min-w-0 flex-col gap-3 lg:flex-1">
      {/* The same quiet header as a session: back, Pip, the title, one line
          of where it stands, the work panel and a menu for the rest. */}
      <header className="enter flex min-w-0 items-center gap-3">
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
        <HiveMascot
          mood={mood.pip}
          size={36}
          className={cn("shrink-0 max-sm:hidden", working && "float")}
          title={mood.word}
        />
        {/* A named container: the issue chip below leaves its place out when this column is narrow (external-chip.tsx). */}
        <div className="@container/task-head grid min-w-0 flex-1 gap-0.5">
          <h1
            className="line-clamp-2 text-base font-semibold leading-6 tracking-tight text-foreground anywhere sm:line-clamp-1 sm:text-lg"
            title={t.title}
          >
            {t.title}
          </h1>
          <p className="flex min-w-0 items-center gap-x-2 overflow-hidden text-[13px] text-muted-foreground">
            <span
              className={cn(
                "inline-flex shrink-0 items-center gap-1.5 font-medium",
                mood.tone === "wait" ? "text-you-ink" : TONE_TEXT[mood.tone],
              )}
            >
              {working ? (
                <LoaderCircleIcon className="size-3.5 animate-spin" />
              ) : (
                <span
                  className={cn("live-dot size-2 rounded-full", mood.dot)}
                  aria-hidden
                />
              )}
              {mood.word}
            </span>
            <span aria-hidden>·</span>
            <span className="min-w-0 truncate">
              <ProjectLink slug={t.project} />
            </span>
            {t.priority >= 30 ? (
              <>
                <span aria-hidden>·</span>
                <span
                  className={cn(
                    "shrink-0 font-medium",
                    t.priority >= 50 && "text-bad",
                  )}
                >
                  {priorityWord(t.priority).toLowerCase() + " priority"}
                </span>
              </>
            ) : null}
          </p>
          {/* A task an issue tracker filed: its issue, linking out, and what became of it there. */}
          {t.external ? <ExternalChip external={t.external} className="mt-0.5" /> : null}
        </div>
        <Button
          type="button"
          size="sm"
          variant={showWork ? "secondary" : "outline"}
          className="shrink-0"
          aria-pressed={showWork}
          onClick={() => setShowWork(!showWork)}
          title={showWork ? "Hide the steps, brief and files" : "Show the steps, brief and files"}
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
              aria-label="More for this task"
              disabled={!!busy}
            >
              <MoreHorizontalIcon />
            </Button>
          </DropdownMenuTrigger>
          <DropdownMenuContent align="end" className="w-64 p-1.5">
            <DropdownMenuLabel className="grid gap-0.5 text-xs font-normal text-muted-foreground">
              {details.map((x) => (
                <span key={x} className="truncate" title={x === t.id && t.job_id ? "Planning job " + t.job_id : undefined}>
                  {x}
                </span>
              ))}
            </DropdownMenuLabel>
            {!closed ? (
              <>
                <DropdownMenuSeparator />
                <DropdownMenuItem onSelect={() => setAmend(true)}>
                  <PencilIcon /> Edit the task
                </DropdownMenuItem>
                <DropdownMenuItem onSelect={() => setFinish(true)}>
                  <CircleCheckIcon /> Finish
                </DropdownMenuItem>
                <DropdownMenuSeparator />
                <DropdownMenuItem variant="destructive" onSelect={() => setCancel(true)}>
                  <BanIcon /> Cancel the task
                </DropdownMenuItem>
              </>
            ) : null}
          </DropdownMenuContent>
        </DropdownMenu>
      </header>
      {/* Finish and Cancel are asked here, right under the menu that offered them, above the conversation. */}
      <CancelTaskDialog t={t} open={cancel} onOpenChange={setCancel} />
      <Confirm
        open={finish}
        onOpenChange={setFinish}
        title="Finish this task?"
        description={
          <>
            <span className="block font-medium text-foreground anywhere">
              {t.title}
            </span>
            <span className="mt-2 block">
              {"It is marked done and " +
                leadName +
                " stops working on it. A step already running finishes first; nothing it made is thrown away."}
            </span>
          </>
        }
        action="Finish the task"
        dismiss="Keep it going"
        words={{
          label: "A word for the lead agent (optional)",
          placeholder:
            "For example: good enough, thanks - or what to leave for later",
        }}
        success="Task finished. The lead agent has been told."
        onConfirm={(words) =>
          writes.setTaskStatus(t.id, "done", words || undefined)
        }
        invalidates={(p) =>
          p.startsWith("tasks") ||
          p.startsWith("chat") ||
          p.startsWith("messages") ||
          p.startsWith("events")
        }
      />
      {error ? (
        <Notice tone="warn">{"Live updates paused: " + error}</Notice>
      ) : null}
      {needsAnswer ? (
        <TaskDecision
          key={decision?.id}
          message={decision}
          leadName={leadName}
          busy={!!busy}
          pick={pick}
        />
      ) : null}
      <TaskDeliveryLine delivery={d.delivery} taskId={t.id} className="mt-0" />
      {closed ? (
        <Notice tone="info">
          {t.status === "done"
            ? "This task is done" +
              (reportTab ? ", and Hive wrote its report" : "") +
              ". The session stays here to read; give a new task to carry on."
            : "This task was cancelled. The session stays here to read; give a new task to carry on."}
          {reportTab && reportStep ? (
            <span className="mt-1 flex flex-wrap items-center gap-x-3 gap-y-1">
              <button
                type="button"
                className="font-medium text-link underline-offset-2 hover:underline"
                onClick={() => {
                  openWork(reportTab);
                  revealCanvas();
                }}
                data-report-link
              >
                {REPORT_WORD}
              </button>
              <a
                href={jobArtifactHref(reportStep.id, REPORT_PAGE)}
                target="_blank"
                rel="noreferrer"
                className="text-muted-foreground underline-offset-2 hover:text-foreground hover:underline"
              >
                Open it in a new tab
              </a>
            </span>
          ) : null}
        </Notice>
      ) : null}

      <div className="flex min-h-0 min-w-0 flex-col overflow-hidden rounded-xl border bg-card shadow-card lg:flex-1">
        <TaskActivityPane
          task={t}
          chat={{
            messages,
            jobs: d.jobs,
            lead: d.lead_work,
            decisionId: decision?.id,
            newBefore,
            onEvidence: (j) => openWork(jobEvidenceTab(j)),
          }}
          className="max-h-[calc(100dvh-24rem)] min-h-[20rem] lg:max-h-none lg:min-h-0"
          jumpOn={jump}
          footer={
            progress.working.length ? (
              <div
                className="mx-auto grid w-full max-w-3xl gap-1 text-[13px] leading-relaxed text-muted-foreground"
                role="status"
              >
                {progress.working.map((w, i) => (
                  <p key={w.job + i} className="flex min-w-0 items-start gap-2">
                    <LoaderCircleIcon
                      className="mt-1 size-3.5 shrink-0 animate-spin text-primary"
                      aria-hidden
                    />
                    <TaskWorkerInline t={t} w={w} />
                  </p>
                ))}
              </div>
            ) : null
          }
        />
      </div>

      <TaskComposer
        t={t}
        review={needsAnswer}
        closed={closed}
        onSent={() => {
          setJump((n) => n + 1);
          refreshTask();
          void reload();
        }}
      />

      {amend ? (
        <AmendTaskDialog task={t} open={amend} onOpenChange={setAmend} />
      ) : null}
    </section>
  );

  const canvas = (
    <Canvas
      ctl={ctl}
      label="Work of this task"
      session={run}
      steps={runSteps}
      live={working}
      texts={texts}
      jobs={d.jobs}
      menu={["terminal", "browser", "plan", "steps", "lifecycle", "brief", "links"]}
      counts={{ steps: d.jobs.length }}
      panels={{
        steps: (
          <StepsPanel
            d={d}
            progress={progress}
            closed={closed}
            run={run}
            onEvidence={(j) => ctl.openTab(jobEvidenceTab(j))}
          />
        ),
        lifecycle: <LifecyclePanel id={t.id} />,
        brief: (
          <BriefPanel d={d} closed={closed} onEdit={() => setAmend(true)} />
        ),
      }}
    />
  );

  return (
    <Pane main={section} wide={ctl.wide} panel={showWork ? canvas : undefined} />
  );
}

function TaskDecision({
  message,
  leadName,
  busy,
  pick,
}: {
  message?: Message;
  leadName: string;
  busy: boolean;
  pick: (choice: MessageChoice) => Promise<void>;
}) {
  const choices = orderChoices(message?.choices);
  return (
    <section
      aria-label="Your decision"
      className="surface-you flex min-w-0 shrink-0 items-start gap-2 rounded-xl border px-3.5 py-3 text-sm leading-relaxed text-foreground max-lg:sticky max-lg:top-14 max-lg:z-20 max-lg:bg-[linear-gradient(var(--you-soft),var(--you-soft))] max-lg:bg-background!"
    >
      <MessageCircleQuestionIcon
        className="mt-0.5 size-4 shrink-0 text-you-ink"
        aria-hidden
      />
      <div className="min-w-0 flex-1">
        <h2 className="font-semibold anywhere">
          {sentence(leadName)} needs your decision
        </h2>
        {message?.body ? (
          <Markdown
            source={message.body}
            compact
            label="Question from the lead"
            className="scroll-thin mt-0.5 max-h-[16dvh] overflow-y-auto [&>:last-child]:mb-0"
          />
        ) : null}
        {choices.length ? (
          <div
            className="scroll-thin -mx-1 mt-1.5 flex max-h-[22dvh] flex-wrap gap-1.5 overflow-y-auto p-1"
            role="group"
            aria-label="Answers to pick"
          >
            {choices.map((c) => {
              const look = choiceLook(choices, c);
              return (
                <AnswerButton
                  key={c.label}
                  label={c.label}
                  recommended={look === "recommended"}
                  filled={look === "default"}
                  effect={c.note}
                  size="sm"
                  className="h-auto min-h-9 max-w-full rounded-2xl py-1.5 whitespace-normal anywhere lg:min-h-8"
                  disabled={busy}
                  onClick={() => void pick(c)}
                />
              );
            })}
          </div>
        ) : (
          <p>Write your answer below.</p>
        )}
      </div>
    </section>
  );
}

// The job that ran last among those with a run: by when it finished or
// was taken, newest first.
function latestRun(jobs: TaskJob[]): string {
  let best = "";
  let at = "";
  for (const j of jobs) {
    if (!j.harness_session) continue;
    const t =
      j.finished_at || j.leased_at || j.updated_at || j.created_at || "";
    if (!best || t > at) {
      best = j.harness_session;
      at = t;
    }
  }
  return best;
}

// The steps of the run the canvas follows, fetched once and then only past
// the last one held while the step is being worked on. A new run starts
// the list over.
export function useRunSteps(sid: string, live: boolean): HarnessStep[] {
  return useRunStepsState(sid, live).steps;
}

// The same, with whether the run's steps have been read at least once: a
// view that says "no steps" must not say it while the first read is out.
export function useRunStepsState(
  sid: string,
  live: boolean,
): { steps: HarnessStep[]; loaded: boolean } {
  const [held, setHeld] = useState<{ sid: string; steps: HarnessStep[] }>({
    sid: "",
    steps: [],
  });
  const last = useRef({ sid: "", n: -1 });
  useEffect(() => {
    if (!sid) return;
    let stopped = false;
    const tick = async () => {
      const after = last.current.sid === sid ? last.current.n : -1;
      try {
        const r = await api<HarnessSessionResponse>(
          "harness/sessions/" + enc(sid) + (after >= 0 ? query({ after }) : ""),
        );
        if (stopped) return;
        const n = r.steps.reduce((m, s) => Math.max(m, s.n), after);
        last.current = { sid, n };
        setHeld((p) => ({
          sid,
          steps:
            p.sid === sid && after >= 0
              ? mergeSteps(p.steps, r.steps)
              : r.steps,
        }));
      } catch {
        // The canvas keeps what it has; the next tick tries again.
      }
    };
    void tick();
    if (!live)
      return () => {
        stopped = true;
      };
    const timer = setInterval(() => {
      if (typeof document === "undefined" || !document.hidden) void tick();
    }, 3000);
    return () => {
      stopped = true;
      clearInterval(timer);
    };
  }, [sid, live]);
  const loaded = !!sid && held.sid === sid;
  return useMemo(
    () => ({ steps: loaded ? held.steps : EMPTY_STEPS, loaded }),
    [loaded, held.steps],
  );
}

const EMPTY_STEPS: HarnessStep[] = [];

// ----- composer -------------------------------------------------------------

// Your word to the lead agent: it is pinned to this task and wakes the lead.
// A finished task keeps the conversation to read; the composer rests.
function TaskComposer({
  t,
  review,
  closed,
  onSent,
}: {
  t: Task;
  review: boolean;
  closed: boolean;
  onSent: () => void;
}) {
  const [text, setText] = useState("");
  const [busy, setBusy] = useState(false);
  const textarea = useRef<HTMLTextAreaElement | null>(null);
  const mic = useDictation(textarea, setText, t.id);
  const leadName = leadWords(t.lead, t.project);
  const canSend = !mic.active && !!text.trim() && !busy && !closed;
  const send = async () => {
    if (!canSend) return;
    setBusy(true);
    try {
      await writes.sendMessage(t.project, text.trim(), t.id);
      setText("");
      onSent();
    } catch (e) {
      showApiError(e, "The message did not send");
    } finally {
      setBusy(false);
    }
  };
  return (
    <form
      className={cn("grid min-w-0 shrink-0 gap-1.5", PHONE_DOCK)}
      onSubmit={(e) => {
        e.preventDefault();
        void send();
      }}
    >
      <div
        className={cn(
          "grid min-w-0 gap-2 rounded-xl border bg-card p-2 shadow-card transition-colors focus-within:border-ring focus-within:ring-3 focus-within:ring-ring/25",
          closed && "opacity-70",
        )}
      >
        <Textarea
          ref={textarea}
          value={text}
          onChange={(e) => setText(e.target.value)}
          onKeyDown={(e) => {
            if (
              e.key === "Enter" &&
              !e.shiftKey &&
              !e.nativeEvent.isComposing
            ) {
              e.preventDefault();
              void send();
            }
          }}
          placeholder={
            closed
              ? "This task is finished. Give a new task to carry on."
              : review
                ? "Answer " + leadName + "…"
                : "Ask how it is going, or steer the work…"
          }
          disabled={closed}
          rows={1}
          className="min-h-10 max-h-48 resize-none border-0 bg-transparent px-2.5 py-2 text-sm shadow-none focus-visible:ring-0 dark:bg-transparent"
          aria-label={"Message " + leadName + " about " + t.id}
        />
        {mic.strip(closed || busy)}
        <div className="flex min-w-0 items-center gap-1.5">
          {mic.button(closed || busy)}
          <span className="min-w-0 flex-1" />
          <Button
            type="submit"
            size="icon"
            disabled={!canSend}
            aria-label="Send"
            className="shrink-0 rounded-xl"
            title={
              (t.lead
                ? "To " + t.lead + ", the lead agent of this task"
                : "To the lead agent, once one is woken for this task") +
              ". Enter sends, Shift+Enter for a new line; the lead agent reads it on its next turn."
            }
          >
            {busy ? (
              <LoaderCircleIcon className="animate-spin" />
            ) : (
              <ArrowUpIcon />
            )}
          </Button>
        </div>
      </div>
    </form>
  );
}

// ----- canvas panels: the steps; the brief with the facts -------------------

function StepsPanel({
  d,
  progress,
  closed,
  run,
  onEvidence,
}: {
  d: TaskDetail;
  progress: ReturnType<typeof taskProgress>;
  closed: boolean;
  run: string;
  onEvidence: (j: TaskJob) => void;
}) {
  const t = d.task;
  const idle = idleLine(t);
  return (
    <>
      <StepList
        jobs={d.jobs}
        t={t}
        progress={progress}
        closed={closed}
        run={run}
        pr={d.delivery?.state}
        onEvidence={onEvidence}
      />
      {progress.total ? <TaskProgressBar t={t} className="px-1" /> : null}
      {idle ? (
        <p className="px-1 text-xs leading-relaxed text-muted-foreground">
          {idle}
        </p>
      ) : null}
    </>
  );
}

function BriefPanel({
  d,
  closed,
  onEdit,
}: {
  d: TaskDetail;
  closed: boolean;
  onEdit: () => void;
}) {
  const t = d.task;
  const by = (a: string) => (a === "human" || a === "owner" ? "you" : a);
  return (
    <>
      <section className="grid min-w-0 gap-1.5" aria-label="What you asked">
        <h3 className="flex items-center gap-1.5 px-1 text-xs font-semibold tracking-wide text-muted-foreground uppercase">
          What you asked
          <span className="tnum font-normal">
            {d.revisions.length > 1 ? "v" + t.current_rev : null}
          </span>
          {!closed ? (
            <button
              type="button"
              className="ml-auto font-normal normal-case tracking-normal underline-offset-4 hover:text-foreground hover:underline"
              onClick={onEdit}
            >
              Edit
            </button>
          ) : null}
        </h3>
        <div className="scroll-thin max-h-72 min-w-0 overflow-y-auto rounded-lg border bg-muted/20 px-3 py-2 text-[13px] leading-relaxed">
          <Markdown source={t.brief} className="[&>:last-child]:mb-0" />
        </div>
      </section>

      <section className="grid min-w-0 gap-1.5" aria-label="Details">
        <h3 className="px-1 text-xs font-semibold tracking-wide text-muted-foreground uppercase">
          Details
        </h3>
        <Kv
          className="px-1 text-[13px]"
          rows={[
            ["Task", <Mono key="id">{t.id}</Mono>],
            ...(t.external
              ? ([["Issue", <ExternalChip key="issue" external={t.external} />]] as [React.ReactNode, React.ReactNode][])
              : []),
            ["Priority", priorityWord(t.priority)],
            [
              "Lead agent",
              t.lead ? (
                <span key="lead" className="inline-flex items-center gap-1.5">
                  <Avatar seed={t.lead} size={16} />
                  {t.lead}
                </span>
              ) : (
                <span key="lead" className="text-muted-foreground">
                  none yet
                </span>
              ),
            ],
            [
              "Given",
              <span key="given">
                {"by " + by(t.created_by) + ", "}
                <Ago d={t.created_at} />
              </span>,
            ],
            ["Updated", <Ago key="updated" d={t.updated_at} />],
            [
              "Versions",
              d.revisions.length > 1
                ? plural(d.revisions.length, "version") +
                  ", latest " +
                  t.current_rev
                : "not changed since you gave it",
            ],
          ]}
        />
      </section>

      {d.revisions.length > 1 ? (
        <History revisions={d.revisions} current={t.current_rev} />
      ) : null}
    </>
  );
}

// Every version of the brief, newest first: who changed it, the note they
// left, and the words it replaced.
function History({
  revisions,
  current,
}: {
  revisions: TaskRevision[];
  current: number;
}) {
  const by = (a: string) => (a === "human" || a === "owner" ? "you" : a);
  return (
    <section className="grid min-w-0 gap-1.5" aria-label="History">
      <h3 className="px-1 text-xs font-semibold tracking-wide text-muted-foreground uppercase">
        History
      </h3>
      <ol
        className="grid min-w-0 gap-px rounded-lg border bg-muted/20 py-1 text-[13px]"
        role="list"
      >
        {[...revisions].reverse().map((r, i, all) => {
          const prev = all[i + 1];
          return (
            <li key={r.rev} className="grid min-w-0 gap-1 px-2.5 py-1.5">
              <p className="flex min-w-0 flex-wrap items-baseline gap-x-2 text-xs text-muted-foreground">
                <span className="font-medium text-foreground">
                  {"v" + r.rev}
                </span>
                {r.rev === current ? (
                  <span className="text-primary">current</span>
                ) : null}
                <span>{"by " + by(r.author)}</span>
                <When d={r.at} />
              </p>
              {prev && prev.title !== r.title ? (
                <p className="min-w-0 text-foreground anywhere">
                  <span className="text-muted-foreground">Titled: </span>
                  {r.title}
                </p>
              ) : null}
              {r.note ? (
                <p className="min-w-0 leading-relaxed text-foreground anywhere">
                  {r.note}
                </p>
              ) : null}
              {prev && prev.brief !== r.brief ? (
                <Disclosure
                  summary={
                    <span className="text-xs text-muted-foreground">
                      What it replaced
                    </span>
                  }
                  contentClassName="mt-1"
                >
                  <div className="scroll-thin max-h-48 overflow-y-auto rounded-md bg-muted/40 px-2.5 py-1.5 text-xs leading-relaxed">
                    <Markdown
                      source={prev.brief}
                      className="[&>:last-child]:mb-0"
                    />
                  </div>
                </Disclosure>
              ) : null}
            </li>
          );
        })}
      </ol>
    </section>
  );
}

// The steps the lead planned, each one a row like a sub-conversation's: who
// is on it, its word, when it moved; a step with a run opens it. A step
// that left files (screenshots, reports) shows how many; that opens them
// on the canvas as its evidence.
function StepList({
  jobs,
  t,
  progress,
  closed,
  run: shown,
  pr,
  onEvidence,
}: {
  jobs: TaskJob[];
  t: Task;
  progress: ReturnType<typeof taskProgress>;
  closed: boolean;
  run: string;
  // Where the task's pull request stands: a done step still on its branch
  // reads it instead of waiting for one.
  pr?: string;
  onEvidence: (j: TaskJob) => void;
}) {
  const now = useNow(15000);
  return (
    <section className="grid min-w-0 gap-1.5" aria-label="Steps">
      <h3 className="flex items-center gap-1.5 px-1 text-xs font-semibold tracking-wide text-muted-foreground uppercase">
        <ListChecksIcon className="size-3" aria-hidden />
        Steps
        {jobs.length ? (
          <span className="tnum font-normal">{jobs.length}</span>
        ) : null}
      </h3>
      {jobs.length ? (
        <ul
          className="grid min-w-0 gap-px rounded-lg border bg-muted/20 py-1"
          role="list"
        >
          {jobs.map((j) => {
            const w = progress.working.find((x) => x.job === j.id);
            const s = stepWords(j.status, !!w, j.branch, pr, closed);
            const until = j.status === "waiting" ? waitTime(j.wait_until, now) : "";
            const at =
              j.finished_at ||
              j.leased_at ||
              j.updated_at ||
              j.created_at ||
              "";
            const needs = (j.needs ?? "").split(",").filter(Boolean).join(", ");
            const tip = [
              "Job " + j.id,
              j.kind ? "kind: " + j.kind : "",
              j.branch ? "branch " + j.branch : "",
              j.executor ? "machine " + j.executor : "",
              needs ? "needs " + needs : "",
            ]
              .filter(Boolean)
              .join(", ");
            const run = w?.harness_session || j.harness_session || "";
            const row = (
              <>
                <span
                  className={cn(
                    "live-dot size-1.5 shrink-0 rounded-full",
                    s.tone === "run"
                      ? "bg-primary"
                      : s.tone === "ok"
                        ? "bg-ok"
                        : s.tone === "bad"
                          ? "bg-bad"
                          : s.tone === "wait"
                            ? "bg-warn"
                            : "bg-muted-foreground/40",
                  )}
                  data-live={!!w}
                  aria-hidden
                />
                {j.agent || w?.agent ? (
                  <Avatar
                    seed={w?.agent || j.agent}
                    size={14}
                    className="shrink-0"
                  />
                ) : (
                  <CircleDashedIcon
                    className="size-3.5 shrink-0 text-muted-foreground"
                    aria-hidden
                  />
                )}
                <span className="min-w-0 flex-1 truncate text-foreground">
                  {sentence(j.title) || "A step"}
                </span>
                <span className={cn("shrink-0 font-medium", TONE_TEXT[s.tone])}>
                  {until ? <time dateTime={j.wait_until}>Waiting until {until}</time> : s.word}
                </span>
                {!until && at ? (
                  <span className="shrink-0 tnum text-muted-foreground">
                    {relShort(at, now)}
                  </span>
                ) : null}
              </>
            );
            const cls =
              "flex min-w-0 flex-1 items-center gap-2 px-2.5 py-1.5 text-left text-xs";
            // The evidence control sits beside the row, not inside its
            // link: a button inside an anchor is not a thing.
            return (
              <li
                key={j.id}
                className={cn(
                  "flex min-w-0 items-center",
                  run === shown && "bg-primary/[0.06]",
                )}
              >
                {run ? (
                  <Link
                    href={hrefs.harness({ id: run })}
                    className={cn(cls, "transition-colors hover:bg-muted/50")}
                    title={
                      tip +
                      (run === shown
                        ? ". Its work is on the canvas; open the whole run"
                        : ". Open the run")
                    }
                  >
                    {row}
                  </Link>
                ) : (
                  <div className={cls} title={tip}>
                    {row}
                  </div>
                )}
                <JobEvidence job={j} onOpen={onEvidence} className="mr-1.5" />
                <JobStopButton job={j.id} status={j.status} executor={j.executor} title={j.title} iconOnly className="mr-1.5" />
              </li>
            );
          })}
        </ul>
      ) : (
        <p className="px-1 text-xs leading-relaxed text-muted-foreground">
          {t.status === "cancelled"
            ? "Cancelled before the lead agent split it into steps."
            : closed
              ? "Finished without separate steps."
              : t.lead
                ? "None yet. " +
                  t.lead +
                  " splits the task into steps; each one shows here with who is on it."
                : "None yet. When the lead agent splits the task into steps, each one shows here with who is on it."}
        </p>
      )}
    </section>
  );
}

// The lead as a sentence says it: "the project lead" (agentName's role
// word, lowered after "the"), another agent by its name, and "the lead
// agent" before one is woken. sentence() capitalises it to open a line.
function leadWords(lead: string, project: string): string {
  if (!lead) return "the lead agent";
  const name = agentName(lead, project);
  return name.endsWith(" lead")
    ? "the " + name.charAt(0).toLowerCase() + name.slice(1)
    : name;
}
