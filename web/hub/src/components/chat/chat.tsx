"use client";

// Conversations: the window where the owner asks an agent to work and watches
// it go - like the Copilot or Claude Code apps, inside the hub. The hub runs
// the agent (`/api/v1/chat`); this file only shows what it says, answers what
// it asks, and keeps the transcript growing without a reload.

import Link from "next/link";
import {
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useRef,
  useState,
  type ReactNode,
} from "react";
import { usePathname, useRouter, useSearchParams } from "next/navigation";
import {
  ArchiveIcon,
  ArrowLeftIcon,
  ArrowUpIcon,
  BriefcaseBusinessIcon,
  BugIcon,
  CheckIcon,
  ChevronDownIcon,
  ChevronRightIcon,
  CircleAlertIcon,
  CircleCheckIcon,
  CirclePauseIcon,
  CircleStopIcon,
  CornerDownRightIcon,
  FileTextIcon,
  FolderGitIcon,
  HandIcon,
  FolderOpenIcon,
  GitBranchIcon,
  GitPullRequestIcon,
  InfoIcon,
  ListEndIcon,
  LoaderCircleIcon,
  LockIcon,
  LockOpenIcon,
  MessageSquareIcon,
  MessageSquarePlusIcon,
  MoreHorizontalIcon,
  MousePointerClickIcon,
  PanelRightIcon,
  SquareTerminalIcon,
  PaperclipIcon,
  PencilIcon,
  RefreshCwIcon,
  RotateCcwIcon,
  SearchIcon,
  ShieldCheckIcon,
  ShieldQuestionIcon,
  SlidersHorizontalIcon,
  SparklesIcon,
  SplitIcon,
  SquareDashedMousePointerIcon,
  Undo2Icon,
  UsersIcon,
  XIcon,
  ZapIcon,
  type LucideIcon,
} from "lucide-react";
import { toast } from "sonner";
import { FOLDER_WORDS, openFolder } from "@/lib/open-folder";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { Switch } from "@/components/ui/switch";
import { Textarea } from "@/components/ui/textarea";
import {
  Canvas,
  PlanList,
  revealCanvas,
  useCanvas,
  type Bench,
  type CanvasControl,
} from "@/components/chat/canvas";
import { StepWaitContext, type StepWait } from "@/components/chat/checklist";
import {
  STEP_WORDS,
  hidesStepRow,
  planItems,
  shellView,
  stepInShell,
  stepNote,
  stepRow,
  type PlanItem,
  type ShellViewName,
} from "@/components/chat/shell-state";
import { StepCard } from "@/components/chat/step-card";
import {
  ArtifactList,
  ChangeList,
  ReviewAllButton,
  bytesWord,
  fileIcon,
  fileKind,
  useChatDiff,
  type ChatDiff,
  type ChatView,
} from "@/components/chat/changes";
import {
  mergeSteps,
} from "@/components/harness/harness";
import { AskHere, Confirm, showApiError } from "@/components/hive/confirm";
import { Markdown, MarkdownFiles } from "@/components/hive/markdown";
import { useFileOpener } from "@/components/files/file-rows";
import { chatFileLink } from "./chat-file-link";
import { HiveMascot } from "@/components/hive/mascots";
import {
  EmptyState,
  ErrorNotice,
  Notice,
  SkeletonRows,
} from "@/components/hive/panel";
import { Avatar, Mono, ProjectLink, When } from "@/components/hive/who";
import { ProjectAvatar } from "@/components/hive/avatar";
import { StatusIcon } from "@/components/hive/status-badge";
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from "@/components/ui/tooltip";
import { useFollowEnd } from "@/lib/follow-end";
import { BackButton, Pane, PHONE_DOCK, Split } from "@/components/chat/split";
import { useWorkDetails, useWorkPanel } from "@/components/chat/use-work-panel";
import { WorkSide } from "@/components/chat/work-side";
import {
  DETAILS_HINT,
  DETAILS_OFF,
  DETAILS_ON,
  plainKeysHint,
  plainLive,
  plainPlaceholder,
  plainSend,
  sideButton,
} from "@/components/chat/work-steps";
import { holdTitle } from "@/components/shell/hold-title";
import { useDictation } from "@/components/chat/mic";
import { EffortPicker, ModelPicker, effortName } from "@/components/chat/pickers";
import { NewSessionTip } from "@/components/chat/session-tip";
import { WorkBox } from "@/components/chat/work-box";
import { AgentApp, AgentSwitch } from "@/components/chat/agent-app";
import { SPLIT_HINT, SplitButton, SplitDialog, SplitNote } from "@/components/chat/split-session";
import { splitFromOf, splitToOf } from "@/lib/split";
import { AskCarried } from "@/components/ask/ask-work";
import { splitAskContext } from "@/lib/ask";
import { BringBack, MoveToProject, RememberedIcon, RememberedNote, SessionProjectLink } from "@/components/work/session-project";
import { WorkPageList } from "@/components/work/work-list";
import { WorkProjectPage } from "@/components/work/work-project-page";
import { WORK_SESSIONS_STAY, movedShort, relAgo } from "@/lib/work-list";
import { pickUpLine, rememberedOf } from "@/lib/work-memory";
import { WorkFilesPanel } from "@/components/chat/work-files";
import { modeOf, type Mode } from "@/lib/mode";
import { ShareButton } from "@/components/share/share";
import { setConsoleMode, useMode } from "@/lib/use-mode";
import { chatListPath, folderWords, workNoteKind } from "@/lib/work";
import {
  QuestionCard,
  QuestionTakes,
  ShowPictureContext,
} from "@/components/chat/question-card";
import {
  answerAfter,
  pendingChoices,
  type PendingQuestionLike,
} from "@/lib/pending-question";
import { TaskView } from "@/components/chat/task-view";
import {
  Activity,
  PlainStepsContext,
  SessionIdContext,
  TypingDots,
  lastStepWords,
} from "@/components/chat/activity";
import { CHIP, InboxHeading, InboxList } from "@/components/chat/inbox-list";
import {
  BackgroundSessions,
  BackgroundView,
} from "@/components/chat/background";
import {
  LOCKDOWN_BADGE,
  lockdownBar,
  lockdownFlipMessage,
  lockdownHint,
  lockdownOf,
} from "@/components/chat/lockdown-state";
import {
  RESTART_NOTE,
  SESSION_STATE_WORD,
  atWork,
  carried,
  carriedWord,
  carriesOn,
  prAsks,
  sessionState,
  unfinished,
  type SessionState,
} from "@/components/chat/session-state";
import { StillRunning } from "@/components/chat/still-running";
import {
  QUEUE_LABEL,
  QUEUE_TITLE,
  SEND_LABEL,
  SEND_TITLE,
  STEERED_HINT,
  STEER_LABEL,
  STEER_TITLE,
  blindModel,
  CHOOSE_CHANGES,
  IMPLEMENT_ALL,
  canDraftDecision,
  composeKeysHint,
  composeMode,
  composePlaceholder,
  sentLabel,
  showsNow,
  steeredOf,
  turnOpen,
  unseenImagesWarning,
  type ComposeMode,
} from "@/components/chat/compose-mode";
import type {
  ChatArtifact,
  ChatAttachment,
  ChatChanges,
  WorkFiles,
  ChatListResponse,
  ChatPending,
  ChatShowResponse,
  ChatTask,
  Conversation,
  ConversationLive,
  ConversationMessage,
  HarnessModel,
  HarnessModelsResponse,
  HarnessSessionResponse,
  HarnessStep,
  PrState,
  ProjectsPayload,
} from "@/lib/api";
import {
  ApiError,
  CHAT_ATTACHMENTS_PER_MESSAGE,
  CHAT_ATTACHMENT_LIMIT,
  api,
  chatArtifactHref,
  chatAttachmentHref,
  chatAttachments,
  chatFileHref,
  chatReport,
  chatUpload,
  enc,
  errorText,
  isChatImage,
  projectLabel,
  query,
  writes,
} from "@/lib/api";
import {
  alwaysLabel,
  approvalHeading,
  canAnswerHere,
  imageCaption,
  isComputerApproval,
  LOCAL_ONLY,
  markPosition,
  mustAskNote,
} from "@/components/chat/computer-words";
import { AccessCard } from "@/components/chat/access-card";
import { readFromTop } from "@/lib/scroll";
import { accessRow } from "@/components/chat/access-state";
import { ReportLink } from "@/components/chat/job-evidence";
import {
  hasReportPage,
  REPORT_PAGE,
  REPORT_WORD,
  reportTip,
} from "@/components/chat/job-evidence-state";
import { num, plural, rel, span } from "@/lib/format";
import { messageStatus, type MessageStatus } from "@/lib/message-status";
import {
  queuedBesides,
  reconcileSent,
  sentMessage,
  sentShowsNow,
  type SentMessage,
} from "@/lib/sent-messages";
import { hrefs } from "@/lib/nav";
import {
  PR_NEEDS_OWNER,
  TONE_TEXT,
  WAITING_FOR_PR,
  entryGroup,
  listEntries,
  prMood,
  prWaitLine,
  relShort,
  reportVerb,
  sessionPrMood,
  taskFinished,
  taskMood,
  taskOwnerTurn,
  taskTitleOf,
  type ListEntry,
  type Mood,
  type Tone,
} from "@/components/chat/task-groups";
import { latestPlanStep, makeTab } from "@/lib/canvas";
import {
  pickLabel,
  pickPlace,
  splitPicks,
  withPicks,
  type ElementPick,
} from "@/lib/pick";
import {
  streamTail,
} from "@/lib/transcript";
import { invalidate, useApi, useNow } from "@/lib/use-api";
import { addListPage, closedLeft, noPages, unionById } from "@/lib/feed";
import { ReferencePicker } from "@/components/reference-picker";
import { HardStops } from "@/components/sessions/hard-stops";
import { SessionsAlerts, SessionsGreeting, useStartBlock } from "@/components/sessions/landing";
import { cn } from "@/lib/utils";

// ----- words ----------------------------------------------------------------

// A Work session the owner started stays open for good: nothing finishes
// it, and it can only be put away (archived) and brought back.
function staysOpen(c: Conversation): boolean {
  return modeOf(c) === "work" && !c.parent;
}

// One sentence per state, the same on the list, the header and the tab title.
// `subs` are the session's sub-sessions where the caller has them: with the
// turn over, one still at work (or a command the agent left running) is the
// session's word, so it never reads Idle or Done while something runs.
function moodOf(
  c: Conversation,
  live?: ConversationLive | null,
  subs: Conversation[] = [],
): Mood {
  const l = live ?? c.live;
  const status = l?.status || c.status;
  const pending = l?.pending ?? null;
  const me = { ...c, live: l };
  // The owner's Merge on the conversation's pull request comes first while
  // nobody is moving its branch: the reviewer handed the pull request over
  // and nothing moves until the owner decides. Once the owner writes again
  // the agent is at work on that branch, and the row says so; a branch that
  // moved past the commit handed over reads "Updating the pull request"
  // until the new commits are pushed and reviewed (session-state.ts prAsks).
  const pr = sessionPrMood(me, subs);
  if (pr && prAsks(me, subs)) return pr;
  // A step of the plan that is the owner's to do: the agent waits on them.
  if (status === "waiting" && pending?.kind === "step")
    return {
      word: STEP_WORDS.mood,
      tone: "wait",
      pip: "waiting",
      dot: "bg-warn",
    };
  if (
    status === "waiting" &&
    (pending?.kind === "approval" || pending?.kind === "access")
  )
    return {
      word: "Needs a yes",
      tone: "wait",
      pip: "waiting",
      dot: "bg-warn",
    };
  if (status === "decision")
    return { word: "Ready to decide", tone: "wait", pip: "waiting", dot: "bg-warn" };
  if (status === "waiting")
    return { word: "Asked you", tone: "wait", pip: "waiting", dot: "bg-warn" };
  if (status === "running")
    return { word: "Working", tone: "run", pip: "busy", dot: "bg-primary" };
  if (status === "archived")
    return {
      word: "Archived",
      tone: "neutral",
      pip: "asleep",
      dot: "bg-muted-foreground/40",
    };
  if (carriesOn(me, subs))
    return {
      word: carriedWord(carried(me, subs)),
      tone: "run",
      pip: "busy",
      dot: "bg-primary",
    };
  // Nobody at it: the pull request opened from its branch says where the
  // work stands; without one, commits main lacks wait for the daemon to open
  // it (task-groups.ts groupOf puts both in the In review section).
  if (pr) return pr;
  if (c.waiting_to_land && !c.pr) return WAITING_FOR_PR;
  if (status === "closed" && !staysOpen(c))
    return { word: "Done", tone: "neutral", pip: "happy", dot: "bg-ok/50" };
  if (status === "ended")
    return {
      word: "Session ended",
      tone: "neutral",
      pip: "curious",
      dot: "bg-muted-foreground/60",
    };
  // Hive stopped the turn to restart and nothing carried it on: it waits
  // for a message ("continue" is enough), so it is the owner's turn.
  if (status === "idle" && c.note === RESTART_NOTE)
    return {
      word: SESSION_STATE_WORD.stopped,
      tone: "wait",
      pip: "waiting",
      dot: "bg-warn",
    };
  return {
    word: c.turns ? "Idle" : "New",
    tone: "ok",
    pip: "happy",
    dot: "bg-ok",
  };
}

// The state a list row leads with (spec "Sessions"): the spinner while it
// works, a marigold dot when it asks you, a tick when it is done, and the
// quiet speech bubble otherwise. The word rides in the icon's label.
function SessionStateIcon({
  state,
  className,
}: {
  state: SessionState;
  className?: string;
}) {
  if (state === "open")
    return (
      <MessageSquareIcon
        className={cn("size-4 shrink-0 text-muted-foreground", className)}
        strokeWidth={1.75}
        role="img"
        aria-label={SESSION_STATE_WORD.open}
      >
        <title>{SESSION_STATE_WORD.open}</title>
      </MessageSquareIcon>
    );
  if (state === "stopped")
    return (
      <CirclePauseIcon
        className={cn("size-4 shrink-0 text-warn", className)}
        strokeWidth={1.75}
        role="img"
        aria-label={SESSION_STATE_WORD.stopped}
      >
        <title>{SESSION_STATE_WORD.stopped}</title>
      </CirclePauseIcon>
    );
  return (
    <StatusIcon
      status={
        state === "working" ? "running" : state === "asks" ? "waiting" : "done"
      }
      className={className}
    />
  );
}

// A task's state in the list's vocabulary: its mood tone says whose turn.
function taskState(t: ChatTask): SessionState {
  const m = taskMood(t);
  if (m.tone === "wait") return "asks";
  if (taskFinished(t)) return "done";
  if (m.tone === "run" || t.sessions.some((s) => s.status === "running"))
    return "working";
  return "open";
}

const LET_AGENT_DECIDE = "__decide__";

// The way out of a session whose memory holds something the provider
// refuses (a reply cut mid-stream that left a broken tool call behind),
// without restarting the hub: the session ends, the next message loads
// the conversation back from its saved transcript and repairs it.
const RESTART_SESSION_HINT =
  "Start the agent's session over from the saved transcript. Keeps the transcript and the workspace; the next message reloads the session from the transcript, repairing anything the provider refused.";

function stepRange(
  m: ConversationMessage,
): { session: string; from: number; to: number } | null {
  const session = typeof m.extra?.session === "string" ? m.extra.session : "";
  const r = m.extra?.steps;
  if (!session || !Array.isArray(r) || r.length !== 2) return null;
  const from = Number(r[0]);
  const to = Number(r[1]);
  if (!Number.isFinite(from) || !Number.isFinite(to) || to < 0) return null;
  return { session, from, to };
}

// Steps worth showing under a reply: what the agent wrote along the way,
// the tools it used and what it noted - not the run's exit, and not the
// question it asked (the transcript carries that as its own row). The reply
// itself is the message; its step stays only for the time it took to write.
function turnSteps(
  all: HarnessStep[],
  from: number,
  to: number | null,
  reply: string,
): HarnessStep[] {
  return all
    .filter((s) => {
      if (s.n <= from || (to !== null && s.n > to)) return false;
      if (s.kind === "exit" && !(s.depth ?? 0)) return false;
      if (isQuestionStep(s)) return false;
      return true;
    })
    .map((s) =>
      s.kind === "assistant" && reply && s.content.trim() === reply.trim()
        ? { ...s, content: "" }
        : s,
    );
}

// The question tool leaves a note step behind ("question: ... | choices");
// the transcript shows the question itself, so the note would be a repeat.
function isQuestionStep(s: HarnessStep): boolean {
  return (
    s.kind === "note" &&
    (s.command === "question" || /^question:/i.test(s.content.trimStart()))
  );
}

// The checklist the agent keeps with its plan tool: todo, doing, done.
function maxN(rows: { n: number }[]): number {
  return rows.reduce((m, s) => Math.max(m, s.n), -1);
}

function fail(e: unknown, what: string) {
  const t = errorText(e);
  toast.error(what, {
    description: [t.why, t.fix].filter(Boolean).join(" ") || t.error,
  });
}

// ----- attachments ----------------------------------------------------------

// Files picked for the next message, before they are uploaded.
interface Picked {
  key: string;
  file: File;
}

// Adds files to the pick, honouring the hub's limits; says why one was left out.
function pickFiles(
  cur: Picked[],
  incoming: FileList | File[] | null | undefined,
): Picked[] {
  if (!incoming) return cur;
  const next = [...cur];
  const tooBig: string[] = [];
  let full = false;
  for (const f of Array.from(incoming)) {
    if (!f || !f.name) continue;
    if (f.size > CHAT_ATTACHMENT_LIMIT) {
      tooBig.push(f.name);
      continue;
    }
    if (next.length >= CHAT_ATTACHMENTS_PER_MESSAGE) {
      full = true;
      break;
    }
    if (next.some((p) => p.file.name === f.name && p.file.size === f.size))
      continue;
    next.push({
      key:
        f.name +
        ":" +
        f.size +
        ":" +
        f.lastModified +
        ":" +
        Math.random().toString(36).slice(2, 7),
      file: f,
    });
  }
  if (tooBig.length)
    toast.error(
      tooBig.length === 1
        ? tooBig[0] + " is over 8 MB"
        : plural(tooBig.length, "file") + " are over 8 MB",
      {
        description:
          "Attachments go up to 8 MB each. Put a bigger file in the project and name its path instead.",
      },
    );
  if (full)
    toast.error("That is enough for one message", {
      description:
        "Up to " +
        CHAT_ATTACHMENTS_PER_MESSAGE +
        " files go with a message. Send these, then attach the rest.",
    });
  return next;
}

// The chips under a message: what was attached, each a link to the file.
// Images (a pasted screenshot, a picked photo) show a thumbnail that opens
// the full file in a new tab; every other file keeps the download chip.
function AttachmentChips({
  id,
  list,
  onUser,
}: {
  id: string;
  list: ChatAttachment[];
  onUser?: boolean;
}) {
  if (!list.length) return null;
  const images = list.filter(isChatImage);
  const files = list.filter((a) => !isChatImage(a));
  return (
    <div className={cn("grid min-w-0 gap-1.5", onUser && "justify-items-end")}>
      {images.length ? (
        <ul
          className={cn(
            "flex min-w-0 flex-wrap gap-1.5",
            onUser && "justify-end",
          )}
          aria-label={plural(images.length, "image")}
        >
          {images.map((a) => (
            <li key={a.name} className="min-w-0">
              <a
                href={chatAttachmentHref(id, a.name)}
                target="_blank"
                rel="noreferrer"
                className={cn(
                  "block overflow-hidden rounded-lg border transition-colors",
                  onUser
                    ? "border-primary-foreground/25 hover:border-primary-foreground/50"
                    : "border-border hover:border-foreground/40",
                )}
                title={a.name + " (" + bytesWord(a.size) + ")"}
              >
                {/* plain img: the hub serves the file itself, no next/image loader involved */}
                {/* eslint-disable-next-line @next/next/no-img-element */}
                <img
                  src={chatAttachmentHref(id, a.name)}
                  alt={a.name}
                  loading="lazy"
                  className="h-28 w-auto max-w-56 object-cover"
                />
              </a>
            </li>
          ))}
        </ul>
      ) : null}
      {files.length ? (
        <ul
          className={cn(
            "flex min-w-0 flex-wrap gap-1.5",
            onUser && "justify-end",
          )}
          aria-label={plural(files.length, "attachment")}
        >
          {files.map((a) => {
            const Icon = fileIcon(a.name);
            return (
              <li key={a.name} className="min-w-0">
                <a
                  href={chatAttachmentHref(id, a.name)}
                  target="_blank"
                  rel="noreferrer"
                  className={cn(
                    "flex min-w-0 max-w-64 items-center gap-1.5 rounded-lg border px-2 py-1 text-xs transition-colors",
                    onUser
                      ? "border-primary-foreground/25 bg-primary-foreground/10 text-primary-foreground hover:bg-primary-foreground/20"
                      : "border-border bg-card text-foreground hover:bg-muted/60",
                  )}
                  title={a.name + " (" + bytesWord(a.size) + ")"}
                >
                  <Icon className="size-3.5 shrink-0 opacity-80" aria-hidden />
                  <span className="min-w-0 truncate font-medium">{a.name}</span>
                  <span
                    className={cn(
                      "shrink-0 tnum",
                      onUser ? "opacity-75" : "text-muted-foreground",
                    )}
                  >
                    {bytesWord(a.size)}
                  </span>
                </a>
              </li>
            );
          })}
        </ul>
      ) : null}
    </div>
  );
}

// ----- page -----------------------------------------------------------------

// The pages of closed or archived sessions the owner asked for on the
// Sessions page (TASK-206): each `more` adds the next page, 50 at a time,
// newest first; the pages stay until the page is left.
//
// The pages are one mode's (Code or Work): when the console flips, the ones
// held are the other mode's sessions and are dropped.
function useListPages(kind: "closed" | "archived", mode: Mode) {
  const [held, setHeld] = useState(() => ({ mode, pages: noPages<Conversation, ChatTask>() }));
  const [busy, setBusy] = useState(false);
  const flight = useRef(false);
  if (held.mode !== mode) setHeld({ mode, pages: noPages<Conversation, ChatTask>() });
  const pages = held.mode === mode ? held.pages : noPages<Conversation, ChatTask>();
  const more = useCallback(async () => {
    if (flight.current) return;
    flight.current = true;
    setBusy(true);
    try {
      const path = chatListPath(mode, kind + "=1" + (pages.nextBefore ? "&before=" + encodeURIComponent(pages.nextBefore) : ""));
      const page = await api<ChatListResponse>(path);
      // A page that comes back after the console flipped is the other mode's.
      setHeld((h) => (h.mode === mode ? { mode, pages: addListPage(h.pages, page) } : h));
    } catch (e) {
      showApiError(e);
    } finally {
      flight.current = false;
      setBusy(false);
    }
  }, [kind, mode, pages.nextBefore]);
  return { pages, busy, more };
}

export function ChatPageClient() {
  const sp = useSearchParams();
  const router = useRouter();
  const pathname = usePathname();
  const id = sp.get("id") || "";
  // A task opens in place like a conversation and stays in the address, so a
  // link to it from a report or another window lands on the same view. One
  // thing is open at a time: opening either clears the other.
  const task = sp.get("task") || "";
  // A background session - a job the fleet runs on its own - opens the same
  // way, under ?job=.
  const job = id || task ? "" : sp.get("job") || "";
  // Work: a project's own page, under ?project=, and the sessions the owner
  // put away, under ?archived=1.
  const workProject = id || task || job ? "" : sp.get("project") || "";
  const archivedAsked = sp.get("archived") === "1";
  // Code or Work: the list, the new-session box and the words are the
  // console's mode's. An open session shows as what it is, whichever mode
  // the console is in (ConversationView flips the console to match it).
  const [mode] = useMode();
  const work = mode === "work";
  const [archivedIn, setArchivedIn] = useState<Mode | null>(null);
  // Work's sidebar links to the sessions put away ("Archived (2)", ?archived=1).
  const showArchived = archivedIn === mode || (work && archivedAsked);
  // TASK-206: the poll is the default list - every open session and the
  // ones closed in the last week. "Show older" and "Show archived" fetch
  // pages and ADD them to it; the list never swaps for another one.
  const list = useApi<ChatListResponse>(chatListPath(mode), { refresh: 5000 });
  const older = useListPages("closed", mode);
  const archived = useListPages("archived", mode);
  const toggleArchived = () => {
    if (!showArchived && !archived.pages.loaded) void archived.more();
    setArchivedIn(showArchived ? null : mode);
  };
  // Asked for by the address: fetch the first page of them once.
  const wantArchived = work && archivedAsked && !archived.pages.loaded;
  const moreArchived = archived.more;
  useEffect(() => {
    if (wantArchived) void moreArchived();
  }, [wantArchived, moreArchived]);
  const projects = useApi<ProjectsPayload>("projects", { refresh: 60000 });

  const open = useCallback(
    (next: string | null) => {
      router.replace(pathname + query({ id: next || undefined }), {
        scroll: false,
      });
    },
    [router, pathname],
  );
  const openTask = useCallback(
    (next: string | null) => {
      router.replace(pathname + query({ task: next || undefined }), {
        scroll: false,
      });
    },
    [router, pathname],
  );
  const openJob = useCallback(
    (next: string | null) => {
      router.replace(pathname + query({ job: next || undefined }), {
        scroll: false,
      });
    },
    [router, pathname],
  );

  const rows = useMemo(() => {
    const paged = [
      ...older.pages.conversations,
      ...(showArchived ? archived.pages.conversations : []),
    ];
    const all = unionById(list.data?.conversations ?? [], paged, (c) => c.id);
    return all.sort((a, b) =>
      (b.last_at || b.created_at).localeCompare(a.last_at || a.created_at),
    );
  }, [list.data, older.pages, archived.pages, showArchived]);
  const tasks = useMemo(() => {
    const all = unionById(list.data?.tasks ?? [], older.pages.tasks, (t) => t.id);
    return all.sort((a, b) =>
      (b.last_at || b.created_at).localeCompare(a.last_at || a.created_at),
    );
  }, [list.data, older.pages]);
  // How many closed sessions are still on the server only: the first
  // "Show older" asks from the week's edge, the next from the last page.
  const olderLeft = older.pages.loaded
    ? older.pages.hasMore
      ? Math.max(1, closedLeft(list.data?.done_total, rows))
      : 0
    : closedLeft(list.data?.done_total, rows);
  const current = rows.find((c) => c.id === id);
  const attention =
    rows.filter((c) => ["waiting", "decision"].includes(c.live?.status || c.status)).length +
    tasks.filter(taskOwnerTurn).length;

  // The tab says when an agent waits on you, even from another window
  // (the shell names the page; this only adds the count).
  useEffect(() => {
    const base = "Sessions · Hive";
    return holdTitle(attention ? `(${attention}) ${base}` : base, [base]);
  }, [attention]);

  // An older hub has no /chat routes (404) or no conversations table (503).
  const unavailable =
    !!list.error &&
    !list.data &&
    /not available yet|not found|HTTP 404|HTTP 503/i.test(list.error);

  const opened = !!(id || task || job);
  const notices = unavailable ? (
    <Notice tone="warn">
      Conversations need a hub built with this feature. Update Hive (
      <Mono>hive update</Mono>) and restart the hub.
    </Notice>
  ) : list.error && !list.data ? (
    <ErrorNotice error={list.error} what="session list" onRetry={() => void list.reload()} />
  ) : null;

  // An open conversation or task takes the whole page: no list column
  // beside it ("All sessions" goes back), the transcript at a reading width
  // and its work panel only when shown. The window's height is its own, so
  // the composer stays on screen: the window less the top bar and the
  // page's bottom padding, so nothing runs past it (TASK-171).
  if (opened)
    return (
      <div className="grid min-w-0 gap-4 pt-3 lg:flex lg:h-[calc(100dvh-var(--topbar-h)-1rem)] lg:min-h-[34rem] lg:flex-col">
        {notices}
        <Split list={null} fill>
          {task ? (
            <TaskView
              key={task}
              id={task}
              onBack={() => openTask(null)}
              onGone={() => openTask(null)}
            />
          ) : job ? (
            <BackgroundView
              key={job}
              job={job}
              onBack={() => openJob(null)}
              onGone={() => openJob(null)}
              onOpen={openJob}
            />
          ) : (
            <ConversationView
              key={id}
              id={id}
              seed={current}
              projects={projects.data}
              onBack={() => open(null)}
              onGone={() => open(null)}
            />
          )}
        </Split>
      </div>
    );

  // Work: a project's own page - what it is about, what it remembers, a box
  // that starts a session in it, and its sessions.
  if (work && workProject)
    return (
      <>
        {notices}
        <WorkProjectPage id={workProject} onOpen={(c) => open(c.id)} />
      </>
    );

  // The console opens here ("/" forwards to /chat/, TASK-129): one column,
  // read top to bottom. What is broken (and, on a new machine, the setup
  // steps), the new-session box, then the sessions themselves - what waits
  // on you first (the decisions only you can make fold to a line there),
  // what is in progress, and what is done folded away.
  return (
    <div className="mx-auto grid w-full min-w-0 max-w-[48rem] gap-6 pb-12">
      <SessionsGreeting work={work} />
      {notices}
      <SessionsAlerts work={work} />
      {work ? (
        <WorkBox
          onCreated={(c) => open(c.id)}
          busyElsewhere={rows.filter(atWork).length}
        />
      ) : (
        <NewConversation
          projects={projects.data}
          onCreated={(c) => open(c.id)}
          onTaskCreated={(t) => openTask(t)}
          busyElsewhere={rows.filter(atWork).length}
        />
      )}
      {work ? (
        // Work lists every session there is, the way a chat program does:
        // in the sidebar on a wide window, here where there is none. The
        // sections below (waiting, in progress, done) are Code's.
        <WorkLanding
          archived={showArchived ? archived.pages.conversations : null}
          archivedBusy={archived.busy}
          archivedMore={archived.pages.hasMore}
          onArchivedMore={() => void archived.more()}
          onBack={() => void list.reload()}
        />
      ) : (
      <SessionInbox
        rows={rows}
        tasks={tasks}
        loading={list.loading && !list.data}
        onOpen={open}
        onOpenTask={openTask}
        showArchived={showArchived}
        onToggleArchived={toggleArchived}
        olderLeft={olderLeft}
        olderBusy={older.busy || (showArchived && archived.busy)}
        onOlder={() => void older.more()}
        archivedMore={showArchived && archived.pages.hasMore}
        onArchivedMore={() => void archived.more()}
        // The asks at a hard stop and the background sessions are the
        // fleet's: Work has one agent per session and no fleet.
        decisions={work ? null : <HardStops />}
        background={work ? null : <BackgroundSessions onOpen={openJob} />}
      />
      )}
      {/* The explainer is for a new owner: it goes once there is a session. */}
      {list.data && !rows.length && !tasks.length ? <NewSessionTip work={work} /> : null}
    </div>
  );
}

// Work's landing under the new-session box. The sidebar lists every session
// on a wide window, so the page shows the list only where there is no
// sidebar (a phone, a narrow window) and otherwise one line that says where
// the sessions are. The sessions the owner put away show here when asked
// for, each with the way back.
function WorkLanding({
  archived,
  archivedBusy,
  archivedMore,
  onArchivedMore,
  onBack,
}: {
  /** The archived sessions held, or null while they are not asked for. */
  archived: Conversation[] | null;
  archivedBusy: boolean;
  archivedMore: boolean;
  onArchivedMore: () => void;
  onBack: () => void;
}) {
  const now = useNow(60000);
  const put = archived?.filter((c) => !c.parent) ?? null;
  return (
    <>
      {/* The sidebar folded to its rail has no room for the list: the page shows it then too. */}
      <WorkPageList className="lg:hidden collapsed:grid" />
      <p className="hidden px-1 text-[13px] text-muted-foreground lg:block collapsed:hidden" data-testid="work-where">
        {WORK_SESSIONS_STAY}
      </p>
      {put ? (
        <section aria-labelledby="work-archived" className="grid min-w-0 gap-2" data-testid="work-archived">
          <h2 id="work-archived" className="px-1 text-[13px] font-medium text-muted-foreground">
            Archived
          </h2>
          {put.length ? (
            <ul className="grid min-w-0 divide-y divide-border overflow-hidden rounded-xl border bg-card shadow-card" role="list">
              {put.map((c) => (
                <li key={c.id} className="flex min-w-0 items-center gap-3 px-4 py-2.5">
                  <Link href={hrefs.conversations(c.id)} className="grid min-w-0 flex-1 gap-0.5 underline-offset-4 hover:underline">
                    <span className="truncate text-[15px] font-medium leading-5 text-foreground" title={c.title}>
                      {c.title || "Untitled"}
                    </span>
                    <span className="truncate text-[13px] leading-5 text-muted-foreground">
                      {folderWords(c)} · last touched {movedShort(c.last_at || c.created_at, now)}
                      {relAgo(c.last_at || c.created_at, now)}
                    </span>
                  </Link>
                  <BringBack id={c.id} onDone={onBack} />
                </li>
              ))}
            </ul>
          ) : archivedBusy ? (
            <SkeletonRows n={2} />
          ) : (
            <p className="rounded-xl border border-dashed px-4 py-4 text-sm text-muted-foreground">Nothing is archived.</p>
          )}
          {archivedMore ? (
            <Button type="button" variant="outline" size="sm" className="justify-self-start" onClick={onArchivedMore} disabled={archivedBusy}>
              {archivedBusy ? <LoaderCircleIcon className="animate-spin" aria-hidden /> : null}
              Show more
            </Button>
          ) : null}
        </section>
      ) : null}
    </>
  );
}

// ----- the list -------------------------------------------------------------

// The landing's sessions in three plain sections: what waits on you (the
// decisions only you can make sit at its top, folded to one line), what is
// in progress, and what is done (folded until asked). Tasks and
// conversations share one row - the state, the title, where it runs and
// how far along, and its word - and open full-page. A task's steps and a
// session's sub-sessions show inside it, not here.
type Bucket = "you" | "active" | "done";

function bucketOf(e: ListEntry<Conversation>): Bucket {
  const g = entryGroup(e);
  if (g === "needs_review") return "you";
  if (e.kind === "task") {
    if (taskState(e.task) === "asks") return "you";
  } else if (
    [
      sessionState(e.family.c, e.family.children),
      ...e.family.children.map((k) => sessionState(k)),
    ].some((st) => st === "asks" || st === "stopped")
  )
    return "you";
  if (g === "finished" || g === "archived") return "done";
  return "active";
}

const DONE_SHOWN = 5;
const ACTIVE_SHOWN = 8;
// A search box joins the list once it is long enough to need one.
const SEARCH_FROM = 10;

function entryText(e: ListEntry<Conversation>): string {
  return e.kind === "task"
    ? [e.task.title, e.task.id, e.task.project].join(" ")
    : [e.family.c.title, e.family.c.project, e.family.c.folder || "", ...e.family.children.map((k) => k.title)].join(" ");
}

function SessionInbox({
  rows,
  tasks,
  loading,
  onOpen,
  onOpenTask,
  showArchived,
  onToggleArchived,
  olderLeft,
  olderBusy,
  onOlder,
  archivedMore,
  onArchivedMore,
  decisions,
  background,
}: {
  rows: Conversation[];
  tasks: ChatTask[];
  loading: boolean;
  onOpen: (id: string) => void;
  onOpenTask: (id: string) => void;
  showArchived: boolean;
  onToggleArchived: () => void;
  /** Closed sessions older than the list holds; "Show older" adds a page of them. */
  olderLeft: number;
  olderBusy: boolean;
  onOlder: () => void;
  /** More archived sessions than the pages held. */
  archivedMore: boolean;
  onArchivedMore: () => void;
  /** The hard-stop strip: it renders nothing when nothing waits. */
  decisions: ReactNode;
  /** What the fleet does on its own, under the owner's sessions; nothing when it has done nothing. */
  background: ReactNode;
}) {
  const now = useNow(15000);
  const [showDone, setShowDone] = useState(false);
  const [allDone, setAllDone] = useState(false);
  const [allActive, setAllActive] = useState(false);
  const [query, setQuery] = useState("");
  const entries = useMemo(() => listEntries(rows, tasks), [rows, tasks]);
  // A search looks through every section, done ones too, and shows every match.
  const q = query.trim().toLowerCase();
  const found = q ? entries.filter((e) => entryText(e).toLowerCase().includes(q)) : entries;
  const by = (k: Bucket) => found.filter((e) => bucketOf(e) === k);
  const you = by("you");
  const active = by("active");
  const done = by("done");
  const doneOpen = showDone || (!!q && done.length > 0);
  const activeShown = allActive || q ? active : active.slice(0, ACTIVE_SHOWN);
  const row = (e: ListEntry<Conversation>) => (
    <InboxRow
      key={e.kind === "task" ? "t:" + e.task.id : "c:" + e.family.c.id}
      e={e}
      now={now}
      onOpen={onOpen}
      onOpenTask={onOpenTask}
    />
  );
  return (
    <div className="grid min-w-0 gap-6">
      <section className="grid min-w-0 gap-2.5" aria-labelledby="inbox-you">
        {/* No count here: the sidebar's number is the decisions card's,
            and the rows under it count themselves. Two numbers for "what
            waits for you" read as a contradiction. */}
        {you.length ? (
          <InboxHeading id="inbox-you">Needs you</InboxHeading>
        ) : (
          <h2 id="inbox-you" className="sr-only">
            Needs you
          </h2>
        )}
        {decisions}
        {you.length ? <InboxList>{you.map(row)}</InboxList> : null}
      </section>
      <section className="grid min-w-0 gap-2.5" aria-labelledby="inbox-active">
        <div className="flex min-w-0 items-center gap-3">
          <InboxHeading id="inbox-active" count={active.length || undefined}>
            Your sessions
          </InboxHeading>
          {entries.length >= SEARCH_FROM ? (
            <div className="relative ml-auto w-full max-w-56">
              <SearchIcon
                className="pointer-events-none absolute top-1/2 left-2.5 size-3.5 -translate-y-1/2 text-muted-foreground"
                aria-hidden
              />
              <Input
                type="search"
                value={query}
                onChange={(ev) => setQuery(ev.target.value)}
                onKeyDown={(ev) => {
                  if (ev.key === "Escape") setQuery("");
                }}
                placeholder="Find a session"
                aria-label="Find a session or task"
                className="h-8 rounded-full bg-card pl-8 text-sm"
              />
            </div>
          ) : null}
        </div>
        {loading ? (
          <SkeletonRows n={4} />
        ) : active.length ? (
          <>
            <InboxList>{activeShown.map(row)}</InboxList>
            {activeShown.length < active.length ? (
              <button
                type="button"
                className="justify-self-start text-xs text-link underline-offset-4 hover:underline"
                onClick={() => setAllActive(true)}
              >
                Show {active.length - activeShown.length} more
              </button>
            ) : null}
          </>
        ) : q ? (
          <p className="rounded-xl border border-dashed px-4 py-5 text-center text-sm text-muted-foreground">
            {you.length || done.length
              ? "Nothing in progress matches; see above and under Done."
              : "No session or task matches \u201c" + query.trim() + "\u201d."}
          </p>
        ) : (
          <p className="rounded-xl border border-dashed px-4 py-5 text-center text-sm text-muted-foreground">
            {entries.length
              ? "Nothing in progress. Start something above."
              : "No sessions yet. What you start above shows up here."}
          </p>
        )}
      </section>
      {/* What the fleet does on its own sits under the owner's sessions and
          over the done ones: it is work in progress too. A search is for the
          owner's own sessions, so it steps aside while one is typed. */}
      {q ? null : background}
      {!loading && (done.length || showArchived || olderLeft) ? (
        <section className="grid min-w-0 gap-2.5" aria-labelledby="inbox-done">
          <div className="flex min-w-0 items-center gap-3">
            <button
              type="button"
              id="inbox-done"
              aria-expanded={doneOpen}
              onClick={() => setShowDone(!doneOpen)}
              className="tap-target inline-flex items-center gap-1.5 rounded-md text-sm font-medium text-muted-foreground hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
            >
              <ChevronRightIcon
                aria-hidden
                className={cn(
                  "size-4 transition-transform motion-reduce:transition-none",
                  doneOpen && "rotate-90",
                )}
              />
              Done
              <span className="tnum text-xs">{done.length}</span>
            </button>
            {doneOpen ? (
              <button
                type="button"
                className="tap-target ml-auto text-xs text-muted-foreground underline-offset-4 hover:text-foreground hover:underline"
                onClick={onToggleArchived}
              >
                {showArchived ? "Hide archived" : "Show archived"}
              </button>
            ) : null}
          </div>
          {doneOpen && done.length ? (
            <>
              <InboxList>
                {(allDone || q ? done : done.slice(0, DONE_SHOWN)).map(row)}
              </InboxList>
              {!allDone && !q && done.length > DONE_SHOWN ? (
                <button
                  type="button"
                  className="justify-self-start text-xs text-link underline-offset-4 hover:underline"
                  onClick={() => setAllDone(true)}
                >
                  Show {done.length - DONE_SHOWN} more
                </button>
              ) : null}
            </>
          ) : null}
          {doneOpen && (olderLeft || archivedMore) ? (
            <button
              type="button"
              className="inline-flex items-center gap-1.5 justify-self-start text-xs text-link underline-offset-4 hover:underline disabled:opacity-60"
              disabled={olderBusy}
              onClick={() => {
                // The page lands under what is shown: show it all.
                setAllDone(true);
                if (olderLeft) onOlder();
                else onArchivedMore();
              }}
            >
              {olderBusy ? <LoaderCircleIcon className="size-3 animate-spin" aria-hidden /> : null}
              {olderLeft ? "Show older (" + num(olderLeft) + " closed)" : "Show more archived"}
            </button>
          ) : null}
        </section>
      ) : null}
    </div>
  );
}

// One session or task: its state icon, the title, one quiet line saying
// where it runs and what it holds, its word as a chip, and when it moved.
// A pull request the owner has to merge keeps its Merge row under it - a
// session's while nobody is moving its branch, since the Merge is for the
// commit the review read.
function InboxRow({
  e,
  now,
  onOpen,
  onOpenTask,
}: {
  e: ListEntry<Conversation>;
  now: number;
  onOpen: (id: string) => void;
  onOpenTask: (id: string) => void;
}) {
  const task = e.kind === "task" ? e.task : null;
  const c = e.kind === "conversation" ? e.family.c : null;
  const subs = e.kind === "conversation" ? e.family.children : [];
  const m = task ? taskMood(task) : moodOf(c!, undefined, subs);
  const state = task ? taskState(task) : sessionState(c!, subs);
  const project = task ? task.project : c!.project;
  const title = (task ? task.title || task.id : c!.title) || "Untitled";
  const at = task ? task.last_at || task.created_at : c!.last_at || c!.created_at;
  const sealed = c ? lockdownOf(c, c.live) : false;
  const pr = task ? task.pr : c!.pr;
  const meta = [
    // A Work session has no project: it is named by the folder it works in.
    c && modeOf(c) === "work" ? folderWords(c) : project || "No project yet",
    task ? (task.sessions.length ? plural(task.sessions.length, "step") + " with the team" : "With the team") : "",
    subs.length ? plural(subs.length, "sub-session") : "",
    pr ? "PR #" + pr.number : "",
  ].filter(Boolean);
  return (
    <li className="min-w-0">
      <button
        type="button"
        onClick={() => (task ? onOpenTask(task.id) : onOpen(c!.id))}
        className={cn(
          "group flex w-full min-w-0 items-center gap-3 px-4 py-3 text-left transition-colors duration-120 ease-out-soft hover:bg-muted/50 focus-visible:bg-muted/50 focus-visible:outline-none motion-reduce:transition-none",
          sealed && "lockdown-surface",
        )}
        data-lockdown={sealed || undefined}
      >
        <SessionStateIcon state={state} className="size-[18px]" />
        <span className="grid min-w-0 flex-1 gap-0.5">
          <span className="truncate text-[15px] font-medium leading-5 text-foreground" title={title}>
            {title}
          </span>
          <span className="flex min-w-0 items-center gap-1.5 text-[13px] leading-5 text-muted-foreground">
            {project ? <ProjectAvatar slug={project} name={project} size={20} /> : null}
            <span className="truncate">
              {(c?.live?.status || c?.status) === "decision" ? <span className="font-medium text-you-ink sm:hidden">{m.word} · </span> : null}
              {meta.join(" · ")}
            </span>
            {sealed ? (
              <LockIcon className="lockdown-mark size-3.5 shrink-0 text-lock" aria-label={LOCKDOWN_BADGE} />
            ) : null}
          </span>
        </span>
        <span
          className={cn(
            "hidden shrink-0 rounded-full px-2 py-0.5 text-xs font-medium sm:inline-flex",
            CHIP[m.tone],
          )}
        >
          {m.word}
        </span>
        <span className="w-8 shrink-0 text-right text-xs tabular-nums text-muted-foreground">
          {relShort(at, now)}
        </span>
        <ChevronRightIcon
          aria-hidden
          className="size-4 shrink-0 text-muted-foreground/60 transition-transform group-hover:translate-x-0.5 group-hover:text-foreground motion-reduce:transition-none"
        />
      </button>
      {pr && (task ? PR_NEEDS_OWNER.has(pr.state) : prAsks(c!, subs)) ? (
        <PrRow pr={pr} project={project} />
      ) : null}
    </li>
  );
}

// The pull request under a card: its number as a link to the forge, where
// its review stands, and - when the reviewer handed it to the owner or its
// review failed - the Merge the owner presses. The hub records the ask and
// the daemon merges on GitHub as the owner on its next pass, so the row
// reads "Merging" after the click rather than "Merged". A row of its own
// because the card is one button and a link cannot sit inside a button.
function PrRow({ pr, project }: { pr: PrState; project: string }) {
  const [merge, setMerge] = useState(false);
  const m = prMood(pr.state);
  const word = m ? m.word : pr.state === "merged" ? "Merged" : pr.state === "closed" ? "Closed" : "";
  const waits = prWaitLine(pr.state, pr.note);
  const tone: Tone = m ? m.tone : pr.state === "merged" ? "ok" : "neutral";
  const name = "PR #" + pr.number;
  return (
    // The Merge question is asked on a line of its own under the row, as wide as the card.
    <div className="border-t bg-muted/20">
    <AskHere className="px-3 pb-2.5">
    <div
      className="flex min-w-0 items-center gap-2 px-3 py-1.5 text-xs"
      data-testid="list-pr"
    >
      <GitPullRequestIcon
        className="size-3.5 shrink-0 text-muted-foreground"
        aria-hidden
      />
      <a
        href={pr.url}
        target="_blank"
        rel="noreferrer"
        className="shrink-0 font-medium text-foreground underline-offset-2 hover:underline"
        title={pr.title ? pr.title + " - open on GitHub" : "Open on GitHub"}
      >
        {name}
      </a>
      <span
        className={cn("min-w-0 truncate", TONE_TEXT[tone])}
        title={waits || undefined}
        data-testid={waits ? "list-pr-wait" : undefined}
      >
        {word}
        {waits ? <span className="text-muted-foreground">{" \u00b7 " + waits}</span> : null}
      </span>
      {pr.can_merge && project ? (
        <>
          <Button
            type="button"
            size="xs"
            className="ml-auto"
            onClick={() => setMerge(true)}
          >
            Merge
          </Button>
          <Confirm
            open={merge}
            onOpenChange={setMerge}
            title={"Merge " + name + " into " + (pr.base || "the default branch") + "?"}
            description={
              <>
                {pr.title ? (
                  <span className="block font-medium text-foreground anywhere">
                    {pr.title}
                  </span>
                ) : null}
                <span className="mt-2 block">
                  {pr.sha
                    ? "The daemon merges commit " + pr.sha.slice(0, 12) + " on GitHub as you - only that commit: if a newer one reaches the pull request first, nothing is merged and you are asked again."
                    : "The daemon merges it on GitHub as you."}
                </span>
              </>
            }
            action="Merge"
            onConfirm={() => writes.mergeProjectPr(project, pr.number, pr.sha)}
            success={"Merging " + name + "\u2026"}
            invalidates={(p) =>
              p.startsWith("chat") || p.startsWith("tasks") || p.startsWith("events") || p.startsWith("projects")
            }
          />
        </>
      ) : null}
    </div>
    </AskHere>
    </div>
  );
}

// ----- new conversation -----------------------------------------------------

// Short starters under the box: the chip shows a few words, a click puts
// the whole request in the box to edit or send.
const STARTERS: { icon: LucideIcon; label: string; text: string }[] = [
  {
    icon: SearchIcon,
    label: "Pick the next task",
    text: "Look through the open tasks and pick the most useful one to do next.",
  },
  {
    icon: BugIcon,
    label: "Fix a failing check",
    text: "Read the latest failing check and fix it.",
  },
  {
    icon: FileTextIcon,
    label: "Write a contributor guide",
    text: "Write a short guide for a new contributor and put it in docs/.",
  },
  {
    icon: SparklesIcon,
    label: "Review this week",
    text: "Review what merged this week and tell me what looks risky.",
  },
];

// Who takes the request: one agent in a conversation here, or the project's
// team - a task the lead agent plans and splits into steps, each a
// conversation of its own under the task in the list.
type Who = "agent" | "team";

function NewConversation({
  projects,
  onCreated,
  onTaskCreated,
  busyElsewhere,
}: {
  projects?: ProjectsPayload;
  onCreated: (c: Conversation) => void;
  onTaskCreated: (id: string) => void;
  busyElsewhere: number;
}) {
  const [text, setText] = useState("");
  const [project, setProject] = useState(LET_AGENT_DECIDE);
  const [who, setWho] = useState<Who>("agent");
  const [model, setModel] = useState("");
  const [reasoning, setReasoning] = useState("");
  const [auto, setAuto] = useState(true);
  const [lockdown, setLockdown] = useState(false);
  const [references, setReferences] = useState<string[]>([]);
  const [options, setOptions] = useState(false);
  const [busy, setBusy] = useState(false);
  const textarea = useRef<HTMLTextAreaElement | null>(null);
  const mic = useDictation(textarea, setText);
  const list = (projects?.projects ?? []).filter(
    (p) => p.status !== "inactive",
  );
  const models = useApi<HarnessModelsResponse>("harness/models", {
    refresh: 60000,
  });
  const team = who === "team";
  // A task belongs to a project from the start: the lead is the project's.
  const needsProject = team && project === LET_AGENT_DECIDE;
  const blocked = useStartBlock();
  const canStart = !mic.active && !!text.trim() && !busy && !needsProject && !blocked;

  const start = async () => {
    const t = text.trim();
    if (!canStart) return;
    setBusy(true);
    if (team) {
      const id = toast.loading("Starting…");
      try {
        const r = await writes.newTask({
          project,
          title: taskTitleOf(t),
          brief: t,
          priority: 10,
          references,
        });
        toast.success(
          `Started. The ${project} lead agent is on it now and replies in the session.`,
          { id, description: r.task.id },
        );
        invalidate(
          (p) =>
            p.startsWith("chat") ||
            p.startsWith("tasks") ||
            p.startsWith("events") ||
            p.startsWith("projects/"),
        );
        onTaskCreated(r.task.id);
      } catch (e) {
        toast.dismiss(id);
        fail(e, "The session did not start");
      } finally {
        setBusy(false);
      }
      return;
    }
    try {
      const r = await writes.chatCreate({
        text: t,
        project: project === LET_AGENT_DECIDE ? "" : project,
        auto_approve: auto,
        lockdown,
        model,
        reasoning,
        references,
      });
      invalidate("chat");
      onCreated(r.conversation);
    } catch (e) {
      fail(e, "The session did not start");
    } finally {
      setBusy(false);
    }
  };

  // Everything past the request and its project folds under Options; the
  // button says how many of those differ from the defaults, so nothing
  // changed stays out of sight unnoticed.
  const changed = [
    team,
    !!model,
    !!reasoning,
    !auto,
    lockdown,
    references.length > 0,
  ].filter(Boolean).length;

  return (
    <div className="enter grid min-w-0 gap-3">
      <section
        className={cn(
          "relative min-w-0 rounded-2xl border bg-card shadow-card transition-[border-color,box-shadow] duration-150 ease-out-soft focus-within:border-ring focus-within:ring-3 focus-within:ring-ring/20 motion-reduce:transition-none",
          lockdown && "lockdown-surface border-lock",
        )}
      >
        <Textarea
          ref={textarea}
          value={text}
          onChange={(e) => setText(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) {
              e.preventDefault();
              void start();
            }
          }}
          placeholder="What should your agents work on? For example: add a dark mode toggle to the settings page."
          className="min-h-32 resize-none rounded-2xl border-0 bg-transparent px-5 pt-4 pb-2 text-base shadow-none hover:border-0 focus-visible:ring-0 md:text-base dark:bg-transparent"
          autoFocus
          aria-label="What should the agent do"
        />
        {mic.strip(busy)}
        <div className="flex min-w-0 flex-wrap items-center gap-1.5 px-3 pb-3">
          <Select value={project} onValueChange={setProject}>
            <SelectTrigger
              size="sm"
              className={cn(
                "w-auto max-w-40 rounded-full sm:max-w-56",
                needsProject && "border-warn/60",
              )}
              aria-label="Project"
              aria-invalid={needsProject || undefined}
            >
              <SelectValue placeholder="Pick a project" />
            </SelectTrigger>
            <SelectContent>
              {team ? null : (
                <SelectItem value={LET_AGENT_DECIDE}>
                  <SparklesIcon className="size-4 text-primary" aria-hidden />{" "}
                  Let the agent decide
                </SelectItem>
              )}
              {list.map((p) => (
                <SelectItem key={p.slug} value={p.slug}>
                  <ProjectAvatar slug={p.slug} name={p.name} size={20} />{" "}
                  <span className="truncate">{projectLabel(p)}</span>
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
          <Button
            type="button"
            variant="ghost"
            size="sm"
            className="rounded-full text-muted-foreground hover:text-foreground"
            aria-expanded={options}
            aria-controls="new-session-options"
            onClick={() => setOptions((v) => !v)}
          >
            <SlidersHorizontalIcon aria-hidden />
            <span className="max-sm:sr-only">Options</span>
            {changed ? (
              <span className="tnum inline-flex h-4 min-w-4 items-center justify-center rounded-full bg-primary px-1 text-[11px] font-semibold text-primary-foreground">
                {changed}
              </span>
            ) : null}
          </Button>
          <div className="ml-auto flex items-center gap-1.5">
            {mic.button(busy)}
            <Button
              type="button"
              className="rounded-full"
              data-testid="new-start"
              onClick={() => void start()}
              disabled={!canStart}
              title="Start (⌘↵)"
            >
              {busy ? (
                <LoaderCircleIcon className="animate-spin" />
              ) : (
                <ArrowUpIcon />
              )}{" "}
              Start
            </Button>
          </div>
        </div>
        {options ? (
          <div
            id="new-session-options"
            className="grid min-w-0 gap-4 border-t px-5 py-4"
          >
            <div className="flex flex-wrap items-center gap-2">
              <Select value={who} onValueChange={(v) => setWho(v as Who)}>
                <SelectTrigger
                  className="w-auto min-w-40"
                  aria-label="Who does it"
                  data-testid="new-who"
                >
                  <SelectValue />
                </SelectTrigger>
                <SelectContent>
                  <SelectItem value="agent">
                    <Avatar seed="agent" size={16} /> One agent
                  </SelectItem>
                  <SelectItem value="team">
                    <UsersIcon
                      className="size-4 text-muted-foreground"
                      aria-hidden
                    />{" "}
                    The project&apos;s team
                  </SelectItem>
                </SelectContent>
              </Select>
              {team ? null : (
                <>
                  <ModelPicker
                    value={model}
                    onChange={setModel}
                    models={models.data?.models ?? []}
                    label="Model for this session"
                  />
                  <EffortPicker
                    value={reasoning}
                    onChange={setReasoning}
                    label="Reasoning effort for this session"
                  />
                </>
              )}
            </div>
            {team ? (
              <p className="text-xs leading-relaxed text-muted-foreground">
                {needsProject
                  ? "Pick the project: its lead agent plans the steps and hands each to an agent."
                  : "The project's lead agent plans the steps and hands each to an agent; they show under it in the list. The team uses the project's own settings."}
              </p>
            ) : (
              <div className="grid min-w-0 gap-1 sm:grid-cols-2">
                <label className="flex items-center gap-2 rounded-xl border border-transparent py-1.5 text-sm text-foreground">
                  <Switch
                    checked={auto}
                    onCheckedChange={setAuto}
                    aria-label="Approve tool calls automatically"
                  />
                  <span className="grid">
                    <span className="font-medium">
                      Approve tools automatically
                    </span>
                    <span className="text-xs text-muted-foreground">
                      {auto
                        ? "Runs commands and edits files without stopping to ask."
                        : "Stops before each risky command and waits for your yes."}
                    </span>
                  </span>
                </label>
                <label
                  className="flex items-center gap-2 rounded-xl border border-transparent py-1.5 text-sm text-foreground"
                  data-testid="new-lockdown"
                >
                  <Switch
                    checked={lockdown}
                    onCheckedChange={setLockdown}
                    aria-label="Lockdown (sandbox) mode"
                  />
                  <span className="grid">
                    <span className="flex items-center gap-1.5 font-medium">
                      {lockdown ? (
                        <LockIcon
                          className="lockdown-mark size-3.5 text-lock"
                          aria-hidden
                        />
                      ) : (
                        <LockOpenIcon
                          className="size-3.5 text-muted-foreground"
                          aria-hidden
                        />
                      )}
                      Lockdown (sandbox)
                    </span>
                    <span className="max-w-xs text-xs text-muted-foreground">
                      {lockdownHint(lockdown)}
                    </span>
                  </span>
                </label>
              </div>
            )}
            <ReferencePicker value={references} onChange={setReferences} />
          </div>
        ) : null}
      </section>
      {/* grid would grow to the widest chip; flex-wrap keeps them on a phone's width. */}
      <div className="flex min-w-0 flex-wrap items-center gap-1.5 px-1">
        <span className="mr-0.5 text-xs text-muted-foreground">Try</span>
        {STARTERS.map((s) => (
          <Button
            key={s.label}
            type="button"
            variant="outline"
            size="xs"
            onClick={() => {
              setText(s.text);
              textarea.current?.focus();
            }}
            title={s.text}
            className="max-w-full rounded-full font-normal text-muted-foreground hover:text-foreground"
          >
            <s.icon aria-hidden />
            <span className="truncate">{s.label}</span>
          </Button>
        ))}
      </div>
      {blocked ? (
        <p
          className="flex items-start gap-1.5 px-1 text-[13px] text-you-ink"
          role="status"
          data-testid="start-blocked"
        >
          <InfoIcon className="mt-0.5 size-3.5 shrink-0" aria-hidden />
          {blocked}
        </p>
      ) : null}
      {busyElsewhere ? (
        <p className="px-1 text-xs text-muted-foreground">
          {plural(busyElsewhere, "other session")}{" "}
          {busyElsewhere === 1 ? "is" : "are"} working right now.
        </p>
      ) : null}
    </div>
  );
}

// ----- one conversation -----------------------------------------------------

interface Loaded {
  conversation: Conversation;
  live: ConversationLive;
  sessionId: string;
  messages: ConversationMessage[];
  // What the owner sent that the transcript does not hold yet: shown at
  // once, taken out when its row arrives (sent-messages.ts).
  sent: SentMessage[];
  steps: Record<string, HarnessStep[]>;
  artifacts: ChatArtifact[];
  changes: ChatChanges | null;
  // What a Work session made or changed in its folder; null for a Code one.
  files: WorkFiles | null;
  // The conversation this one is a sub-conversation of, by title (empty
  // for a top-level one), and its own sub-conversations.
  parentTitle: string;
  children: Conversation[];
}

function ConversationView({
  id,
  seed,
  projects,
  onBack,
  onGone,
}: {
  id: string;
  seed?: Conversation;
  projects?: ProjectsPayload;
  onBack: () => void;
  onGone: () => void;
}) {
  const [d, setD] = useState<Loaded | null>(null);
  const [error, setError] = useState("");
  const dRef = useRef<Loaded | null>(null);
  const inflight = useRef(false);
  // A session opened from a link or a notification may be the other mode's:
  // the console goes to the session's mode, once, when it has loaded (the
  // switch itself leaves an open session, so the two never pull against
  // each other).
  const sessionMode = d ? modeOf(d.conversation) : null;
  useEffect(() => {
    if (sessionMode) setConsoleMode(sessionMode);
  }, [sessionMode]);
  const timer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const goneRef = useRef(onGone);
  useEffect(() => {
    goneRef.current = onGone;
  }, [onGone]);

  // One incremental fetch: messages past what we hold, steps past the last
  // one we hold for the current session. A session change starts the steps
  // over (the rebuilt agent writes a new harness session).
  const pull = useCallback(async () => {
    if (inflight.current) return;
    inflight.current = true;
    try {
      const cur = dRef.current;
      const requestedAt = Date.now();
      const since = cur ? Math.max(0, maxN(cur.messages)) : 0;
      const after =
        cur && cur.sessionId ? maxN(cur.steps[cur.sessionId] ?? []) : -1;
      let r = await api<ChatShowResponse>(
        "chat/" + enc(id) + query({ since, after }),
      );
      if (
        cur &&
        r.session_id &&
        r.session_id !== cur.sessionId &&
        !cur.steps[r.session_id]?.length
      ) {
        r = await api<ChatShowResponse>(
          "chat/" + enc(id) + query({ since, after: -1 }),
        );
      }
      const prev = dRef.current;
      const messages = mergeMessages(prev?.messages ?? [], r.messages);
      const sent = reconcileSent(
        prev?.sent ?? [],
        r.messages,
        r.live,
        requestedAt,
      );
      const steps = { ...(prev?.steps ?? {}) };
      if (r.session_id)
        steps[r.session_id] = mergeSteps(steps[r.session_id] ?? [], r.steps);
      const next: Loaded = {
        conversation: r.conversation,
        live: r.live,
        sessionId: r.session_id,
        messages,
        sent,
        steps,
        artifacts: r.artifacts,
        changes: r.changes,
        files: r.files ?? null,
        parentTitle: r.parent_title ?? "",
        children: r.children ?? [],
      };
      dRef.current = next;
      setD(next);
      setError("");
    } catch (e) {
      const t = errorText(e);
      setError(t.error || "The session did not load.");
      if (e instanceof ApiError && e.status === 404) goneRef.current();
    } finally {
      inflight.current = false;
    }
  }, [id]);

  // Steps of an older session arrive on demand, when a past turn is opened.
  const loadSession = useCallback(async (sid: string) => {
    const cur = dRef.current;
    if (!cur || cur.steps[sid]?.length) return;
    try {
      const r = await api<HarnessSessionResponse>(
        "harness/sessions/" + enc(sid),
      );
      const now = dRef.current;
      if (!now) return;
      const next = { ...now, steps: { ...now.steps, [sid]: r.steps } };
      dRef.current = next;
      setD(next);
    } catch {
      // The transcript stays readable without the old steps.
    }
  }, []);

  const status =
    d?.live.status ||
    d?.conversation.status ||
    seed?.live?.status ||
    seed?.status ||
    "";
  const fast = status === "running" || status === "waiting";
  useEffect(() => {
    let stopped = false;
    const tick = async () => {
      if (stopped) return;
      if (typeof document === "undefined" || !document.hidden) await pull();
      if (stopped) return;
      const s = dRef.current?.live.status || "";
      // A working agent streams; a second apart is what the eye follows.
      timer.current = setTimeout(
        () => void tick(),
        s === "running" || s === "waiting" ? 1000 : 5000,
      );
    };
    void tick();
    const onVis = () => {
      if (!document.hidden) void pull();
    };
    document.addEventListener("visibilitychange", onVis);
    return () => {
      stopped = true;
      if (timer.current) clearTimeout(timer.current);
      document.removeEventListener("visibilitychange", onVis);
    };
  }, [pull, fast]);

  // Any write answers with the row; take it and pull right away. A send
  // also names what was sent, so the transcript shows it now rather than
  // when the poll brings its row: until then the page showed the old
  // transcript and a bare "Working…", as if the message had gone nowhere.
  const apply = useCallback(
    (r: { conversation: Conversation }, sent?: SentMessage) => {
      const cur = dRef.current;
      if (cur) {
        const live = r.conversation.live ?? cur.live;
        const next = {
          ...cur,
          conversation: r.conversation,
          live,
          sent: sent ? [...cur.sent, sent] : cur.sent,
        };
        dRef.current = next;
        setD(next);
      }
      invalidate("chat");
      void pull();
    },
    [pull],
  );

  // A file put back answers with the session's files as they stand: show
  // them now, then pull for the note the hub wrote into the transcript.
  const setFiles = useCallback(
    (files: WorkFiles) => {
      const cur = dRef.current;
      if (cur) {
        const next = { ...cur, files };
        dRef.current = next;
        setD(next);
      }
      void pull();
    },
    [pull],
  );

  if (error && !d) {
    return (
      <Pane
        main={
          <div className="grid gap-3">
            <BackButton onBack={onBack} />
            <ErrorNotice error={error} what="session" onRetry={() => void pull()} />
          </div>
        }
      />
    );
  }
  if (!d) {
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
    <ConversationBody
      d={d}
      projects={projects}
      onBack={onBack}
      apply={apply}
      pull={pull}
      loadSession={loadSession}
      setFiles={setFiles}
      error={error}
    />
  );
}

function mergeMessages(
  cur: ConversationMessage[],
  next: ConversationMessage[],
): ConversationMessage[] {
  if (!next.length) return cur;
  const seen = new Set(cur.map((m) => m.n));
  const add = next.filter((m) => !seen.has(m.n));
  if (!add.length) return cur;
  return [...cur, ...add].sort((a, b) => a.n - b.n);
}

function ConversationBody({
  d,
  projects,
  onBack,
  apply,
  pull,
  loadSession,
  setFiles,
  error,
}: {
  d: Loaded;
  projects?: ProjectsPayload;
  onBack: () => void;
  apply: (r: { conversation: Conversation }, sent?: SentMessage) => void;
  pull: () => Promise<void>;
  loadSession: (sid: string) => Promise<void>;
  /** A Work session's files, as a write answered them. */
  setFiles: (files: WorkFiles) => void;
  error: string;
}) {
  const c = d.conversation;
  const live = d.live;
  const mood = moodOf(c, live, d.children);
  const running = live.status === "running";
  // What goes on whatever the turn does: the commands the agent left
  // running and the sub-sessions at work. With the turn over they are why
  // the session is not idle, so the header spins and names them.
  const me = { ...c, live };
  const on = carried(me, d.children);
  const carrying = carriesOn(me, d.children);
  const waiting = live.status === "waiting" && !!live.pending;
  // What waits behind the turn, less what the transcript already shows as
  // just sent.
  const queued = queuedBesides(live.queued, d.sent);
  // What was steered into the running turn and not taken up yet: its row
  // is in the transcript already, so this is a hint under it, less what
  // the page still shows as just sent.
  const steered = queuedBesides(steeredOf(live), d.sent);
  const archived = c.status === "archived";
  // Lockdown (sandbox) mode: the live word follows a flip at once.
  const sealed = lockdownOf(c, live);
  // Finished by the agent or the owner; the composer stays open since a
  // message reopens it. A Work session of the owner's is never finished: one
  // an older hub closed reads as open, like every other.
  const closed = live.status === "closed" && !staysOpen(c);
  const closedBy = closed
    ? [...d.messages]
        .reverse()
        .find((m) => m.role === "note" && typeof m.extra.closed === "string")
        ?.extra.closed
    : undefined;
  // Sub-sessions still at it, asking, or stopped by a restart once this one
  // is finished: the banner names them, since the list's tick hides them.
  const left = unfinished(d.children);
  const [busy, setBusy] = useState("");
  const [editing, setEditing] = useState(false);
  // The panel that splits this session into a new one (split-session.tsx).
  const [splitting, setSplitting] = useState(false);
  const [title, setTitle] = useState(c.title);
  const [showWork, setShowWork] = useWorkPanel();
  // A Work session left for weeks or months says so, and that it is still
  // open: the agent has everything said in it.
  const now = useNow(60000);
  const pickUp = pickUpLine(c.last_at || c.created_at, now);
  const models = useApi<HarnessModelsResponse>("harness/models", {
    refresh: 60000,
  });

  // The canvas beside the transcript: the file the agent edits, its
  // terminal, the pages it reads and its plan open there by themselves; the
  // branch's changes, the artifacts, the project and the sub-conversations
  // are a "+" away. A file from the Changes list or an artifact opens there
  // too, so the transcript never leaves the main area.
  //
  // A Work session has no branch and no project: Files stands where Changes
  // does, with what the agent made or changed in its folder.
  const workSession = modeOf(c) === "work";
  const agent = workSession && c.reusable_agent;
  const app = agent ? d.artifacts.find((a) => a.name === "app.html") : undefined;
  const [preferApp, setPreferApp] = useState(true);
  // Never cover a permission, question or other step the owner must answer.
  const showApp = agent && preferApp && !waiting;
  const lastMessage = d.messages.at(-1);
  const updateFailed = live.status === "ended" || (lastMessage?.role === "note" && lastMessage.content.startsWith("The turn failed:"));
  // A Work session reads in plain words (work-steps.ts) unless this browser
  // asked for the technical details: no tool calls, no terminal.
  const [technical, setTechnical] = useWorkDetails();
  const plain = workSession && !technical;
  const diff = useChatDiff(c.id, d.changes);
  const steps = useMemo(
    () => d.steps[d.sessionId] ?? [],
    [d.steps, d.sessionId],
  );
  const ctl = useCanvas({
    session: d.sessionId,
    steps,
    live: running,
    initial: workSession
      ? [
          makeTab("files"),
          ...(d.artifacts.length ? [makeTab("artifacts")] : []),
          ...(d.children.length ? [makeTab("subs")] : []),
        ]
      : [
          ...(d.changes ? [makeTab("changes")] : []),
          ...(d.artifacts.length ? [makeTab("artifacts")] : []),
          ...(d.children.length ? [makeTab("subs")] : []),
          makeTab("project"),
        ],
    ensure: workSession ? [makeTab("files")] : d.changes ? [makeTab("changes")] : [],
    auto: !plain,
    browserOf: c.id,
  });
  // A finished session shows its report (Hive builds it as the session is
  // shown finished): it opens in the canvas on the way in and the moment the
  // session is done.
  const reportReady = (closed || archived || live.status === "decision") && hasReportPage(d.artifacts);
  const openCanvas = ctl.open;
  const shownReport = useRef(false);
  useEffect(() => {
    if (!reportReady || shownReport.current) return;
    shownReport.current = true;
    openCanvas("artifact", REPORT_PAGE);
  }, [reportReady, openCanvas]);
  // A take of a question opens large in the canvas, like any other file
  // the agent saved for the owner.
  const showPicture = (name: string) => {
    setShowWork(true);
    openCanvas("artifact", name);
    revealCanvas();
  };
  const { open: openFile } = useFileOpener(c.id);
  const resolveFile = (url: string) => {
    const file = chatFileLink(url, c.id, d.artifacts, d.files);
    if (!file) return;
    if ("path" in file) {
      return { href: chatFileHref(c.id, file.path), open: () => openFile(file.path) };
    }
    const href = chatArtifactHref(c.id, file.artifact);
    const kind = fileKind(file.artifact);
    // Don't leave a blank frame behind when the browser downloads the PDF.
    if (kind === "other" || (kind === "pdf" && typeof navigator !== "undefined" && navigator.pdfViewerEnabled === false)) {
      return { href, download: file.artifact };
    }
    return { href, open: () => showPicture(file.artifact) };
  };
  // Working together: the step that waits for the owner (its card, the tick
  // on the checklist and "Give it back" over the shell all say the same
  // "done"), and the session's shared terminal on the Terminal tab.
  const step = waiting && live.pending?.kind === "step" ? live.pending : null;
  const planStep = useMemo(() => latestPlanStep(steps), [steps]);
  const planLines = useMemo(() => planItems(planStep?.content ?? ""), [planStep]);
  // The Terminal tab's view the owner picked (Shell or Commands); until
  // then it follows the session (shell-state.ts shellView).
  const [shellPicked, setShellPicked] = useState<ShellViewName | null>(null);
  // "Show the terminal" was pressed: the shell takes the keyboard once it shows.
  const [shellFocus, setShellFocus] = useState(false);
  const shellFocused = useCallback(() => setShellFocus(false), []);
  const texts = useMemo(
    () => [
      ...d.messages.map((m) => m.content),
      ...steps.filter((st) => st.kind === "fetch").map((st) => st.content),
    ],
    [d.messages, steps],
  );

  // Pick & Polish: elements picked in the canvas's Browser tab wait in the
  // composer as chips and go with the next message, so "make this teal"
  // names exactly which this. The Browser tab can also put words into the
  // composer (its ask for the pick helper); `asked.n` makes each ask new.
  const [picks, setPicks] = useState<ElementPick[]>([]);
  const [asked, setAsked] = useState({ text: "", n: 0 });
  const pickSink = {
    picks,
    add: (p: ElementPick) =>
      setPicks((cur) =>
        cur.some((x) => x.url === p.url && x.selector === p.selector)
          ? cur
          : [...cur, p],
      ),
    remove: (key: string) =>
      setPicks((cur) => cur.filter((x) => x.key !== key)),
  };

  // Follow the transcript while the reader sits at the bottom; stop when
  // they scroll up to read something, like a terminal. A message just sent
  // counts too, so it comes into view at once.
  const lastKey =
    (d.messages.length ? d.messages[d.messages.length - 1].n : 0) +
    ":" +
    d.sent.length +
    ":" +
    live.stream.length +
    ":" +
    (live.pending?.id ?? 0) +
    ":" +
    (d.steps[d.sessionId]?.length ?? 0);
  // The transcript's own box scrolls, not the page: scrollIntoView on an
  // end marker would also pull every overflowing ancestor along. It also
  // follows the box resizing and the lines rewrapping (the canvas opening
  // beside it), so the session opens at its newest message (TASK-171).
  const { box: followBox, content: followContent, card: followCard, away, onScroll: onFollowScroll, jump } = useFollowEnd(lastKey);

  const act = async (
    what: string,
    run: () => Promise<{ conversation: Conversation }>,
    done?: string,
  ) => {
    if (busy) return;
    setBusy(what);
    try {
      apply(await run());
      if (done) toast.success(done);
    } catch (e) {
      fail(e, "That did not go through");
    } finally {
      setBusy("");
    }
  };

  const finishSession = () =>
    void act(
      "close",
      () => writes.chatClose(c.id),
      running || waiting
        ? "Finished; the turn was stopped. Write again to reopen it."
        : "Finished. Write again to reopen it.",
    );

  const stepId = step?.id ?? null;
  const stepDone = () => {
    if (stepId !== null) void act("step", () => writes.chatStep(c.id, stepId, "done"));
  };
  const stepWait: StepWait = {
    plan: planStep?.n ?? null,
    step: step?.step ?? null,
    busy: !!busy,
    done: stepDone,
  };
  const bench: Bench = {
    id: c.id,
    terminal: live.terminal,
    step,
    busy: !!busy,
    onDone: stepDone,
    view: shellPicked,
    onView: setShellPicked,
    focus: shellFocus,
    onFocused: shellFocused,
  };
  // Whether the shared terminal is on screen: the work panel open on the
  // Terminal tab's Shell view (in plain words, the side shows it while a
  // step waits in it).
  const shellShown =
    showWork &&
    (plain
      ? stepInShell(step)
      : ctl.tabs.find((t) => t.id === ctl.active)?.kind === "terminal" &&
        shellView({ terminal: live.terminal, pending: live.pending, picked: shellPicked }) === "shell");
  const showShell = () => {
    setShowWork(true);
    if (!plain) openCanvas("terminal");
    setShellPicked("shell");
    setShellFocus(true);
    revealCanvas();
  };

  const saveTitle = () => {
    const t = title.trim();
    setEditing(false);
    if (!t || t === c.title) {
      setTitle(c.title);
      return;
    }
    void act("title", () => writes.chatTitle(c.id, t));
  };

  const changeModel = (model: string) => {
    if (model === (c.model || "")) return;
    void act(
      "model",
      () => writes.chatModel(c.id, model),
      model
        ? "Switched to " +
            (models.data?.models.find((m) => m.id === model)?.name || model) +
            ". It takes effect on the next turn."
        : "Back to the provider's default model on the next turn.",
    );
  };

  const changeReasoning = (reasoning: string) => {
    if (reasoning === (c.reasoning || "")) return;
    void act(
      "reasoning",
      () => writes.chatReasoning(c.id, reasoning),
      reasoning
        ? effortName(reasoning) + " effort from the next turn."
        : "Back to the effort from Settings on the next turn.",
    );
  };

  const modelName = c.model
    ? models.data?.models.find((m) => m.id === c.model)?.name || c.model
    : "";
  const changeCount = workSession
    ? (d.files?.changed.length ?? 0)
    : d.changes
      ? d.changes.commits + d.changes.dirty.length
      : 0;

  // The model, the auto switch and Stop sit in the composer's bottom row,
  // where the Copilot app keeps them; the header is the title and the state.
  const tools = (
    <>
      <ModelPicker
        value={c.model || ""}
        onChange={changeModel}
        models={models.data?.models ?? []}
        disabled={archived || busy === "model"}
        compact
        label={
          modelName
            ? "Model: " + modelName + " - change it for the next turn"
            : "Model: provider default - pick one for the next turn"
        }
      />
      <EffortPicker
        value={c.reasoning || ""}
        onChange={changeReasoning}
        disabled={archived || busy === "reasoning"}
        compact
        label={
          c.reasoning
            ? "Effort: " +
              effortName(c.reasoning) +
              " - change it for the next turn"
            : "Effort: from Settings - pick one for the next turn"
        }
      />
      <label
        className="tap-target flex h-7 shrink-0 items-center gap-1.5 rounded-full border border-border/70 bg-background/60 px-2.5 text-xs text-muted-foreground"
        title={
          live.auto_approve
            ? "Tools run without asking"
            : "Risky tools wait for your yes"
        }
      >
        <Switch
          size="sm"
          checked={live.auto_approve}
          disabled={archived || !!busy}
          onCheckedChange={(on) =>
            void act(
              "auto",
              () => writes.chatAuto(c.id, on),
              on
                ? "Tools now run without asking."
                : "The agent will ask before risky tools.",
            )
          }
          aria-label="Approve tools automatically"
        />
        Auto
      </label>
      <label
        className={cn(
          "tap-target flex h-7 shrink-0 items-center gap-1.5 rounded-full border px-2.5 text-xs transition-colors",
          sealed
            ? "border-lock bg-lock/10 text-lock"
            : "border-border/70 bg-background/60 text-muted-foreground",
        )}
        title={
          sealed
            ? "Lockdown (sandbox) is on: " + lockdownHint(true, workSession)
            : "Lockdown (sandbox) is off: " + lockdownHint(false, workSession)
        }
        data-testid="lockdown-toggle"
      >
        <Switch
          size="sm"
          checked={sealed}
          disabled={archived || !!busy}
          onCheckedChange={(on) =>
            void act(
              "lockdown",
              () => writes.chatLockdown(c.id, on),
              lockdownFlipMessage(on, running || waiting),
            )
          }
          aria-label="Lockdown (sandbox) mode"
        />
        {sealed ? (
          <LockIcon className="lockdown-mark size-3" aria-hidden />
        ) : (
          <LockOpenIcon className="size-3" aria-hidden />
        )}
        Lockdown
      </label>
    </>
  );
  // Stop stays in sight beside the box while a turn runs; the rest above
  // waits under the composer's Options.
  const stop =
    running || waiting ? (
      <Button
        type="button"
        size="sm"
        variant="outline"
        className="h-8 shrink-0 rounded-full"
        onClick={() => void act("cancel", () => writes.chatCancel(c.id))}
        disabled={!!busy}
      >
        <CircleStopIcon className="text-bad" /> Stop
      </Button>
    ) : null;
  // How many of the turn's settings differ from the defaults, for the
  // Options button: auto-approve off, lockdown on, a model or effort picked.
  const optionsChanged = [
    !live.auto_approve,
    sealed,
    !!c.model,
    !!c.reasoning,
  ].filter(Boolean).length;

  const details = [
    c.branch || "",
    c.turns ? plural(c.turns, "turn") : "",
    c.cost ? num(Math.round(c.cost * 100) / 100) + " credits" : "",
  ].filter(Boolean);
  const section = (
    <section className="flex min-h-0 min-w-0 flex-col gap-3 lg:flex-1">
      {/* One quiet header: back, Pip, the title, one line of where it
          stands, and two buttons - the work panel and a menu for the rest
          (rename, finish, restart, archive, and the branch and credits). */}
      <header
        className={cn("enter flex min-w-0 items-center gap-3", agent && "max-sm:flex-wrap max-sm:gap-2")}
        data-lockdown={sealed || undefined}
      >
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
        <span className={cn("shrink-0 max-sm:hidden", sealed && "lockdown-ring")} aria-hidden={sealed || undefined}>
          <HiveMascot
            mood={mood.pip}
            size={36}
            className={cn("shrink-0", (running || carrying) && "float")}
            title={mood.word}
          />
        </span>
        <div className="grid min-w-0 flex-1 gap-0.5">
          {editing ? (
            <form
              className="flex min-w-0 items-center gap-1.5"
              onSubmit={(e) => {
                e.preventDefault();
                saveTitle();
              }}
            >
              <Input
                value={title}
                onChange={(e) => setTitle(e.target.value)}
                onBlur={saveTitle}
                autoFocus
                aria-label="Session title"
                className="h-8 max-w-md"
                maxLength={120}
              />
              <Button
                type="submit"
                size="xs"
                variant="ghost"
                aria-label="Save title"
              >
                <CheckIcon />
              </Button>
            </form>
          ) : (
            <h1
              className="line-clamp-2 text-base font-semibold leading-6 tracking-tight text-foreground anywhere sm:line-clamp-1 sm:text-lg"
              title={c.title}
            >
              {c.title || "Untitled"}
            </h1>
          )}
          <p
            className={cn(
              "flex min-w-0 items-center gap-x-2 overflow-hidden text-[13px] text-muted-foreground",
              // On a phone a Work session's folder takes a line of its own
              // rather than being cut to a letter beside the clock.
              workSession && "max-sm:flex-wrap",
            )}
          >
            <span
              className={cn(
                "inline-flex shrink-0 items-center gap-1.5 font-medium",
                mood.tone === "wait" ? "text-you-ink" : TONE_TEXT[mood.tone],
              )}
            >
              {running || carrying ? (
                <LoaderCircleIcon className="size-3.5 animate-spin" />
              ) : (
                <span
                  className={cn("live-dot size-2 rounded-full", mood.dot)}
                  aria-hidden
                />
              )}
              {app && mood.tone === "ok" ? "Ready" : mood.word}
              {running ? <TurnClock since={live.turn_started_at} /> : null}
            </span>
            <span aria-hidden className={cn(workSession && "max-sm:hidden")}>·</span>
            {workSession ? <SessionProjectLink c={c} /> : null}
            {agent ? (
              <span className="truncate">
                <span className={cn(app && "max-sm:sr-only")}>Reusable agent</span>
                {app && <><span className="max-sm:hidden"> · </span>Updated {rel(app.modified, now)}</>}
              </span>
            ) : workSession ? (
              // A Work session is named by its mark and the folder it works in.
              <span
                className="inline-flex min-w-0 items-center gap-1.5 overflow-hidden"
                title={c.folder ? "Works in " + c.folder : "Works in a folder of its own"}
                data-testid="work-mark"
              >
                {/* On a phone the folder alone, so its name keeps its room. */}
                <BriefcaseBusinessIcon className="size-3.5 shrink-0 max-sm:hidden" aria-hidden />
                <span className="sr-only">Work session</span>
                <span aria-hidden className="shrink-0 font-medium text-foreground max-sm:hidden">
                  Work
                </span>
                <span aria-hidden className="max-sm:hidden">·</span>
                <FolderOpenIcon className="size-3.5 shrink-0" aria-hidden />
                <span className="min-w-0 truncate">{folderWords(c)}</span>
              </span>
            ) : c.project ? (
              <span className="min-w-0 truncate">
                <ProjectLink slug={c.project} />
              </span>
            ) : (
              <span className="truncate">no project yet</span>
            )}
            {c.parent ? (
              <>
                <span aria-hidden>·</span>
                <Link
                  href={hrefs.conversations(c.parent)}
                  className="inline-flex min-w-0 items-center gap-1 truncate underline-offset-4 hover:text-foreground hover:underline"
                  title="Open the session this one is part of"
                >
                  <CornerDownRightIcon className="size-3 shrink-0" aria-hidden />
                  <span className="truncate">{d.parentTitle || c.parent}</span>
                </Link>
              </>
            ) : null}
            {sealed ? (
              <span
                className="lockdown-badge shrink-0"
                title={lockdownBar(workSession)}
                data-testid="lockdown-bar"
              >
                <LockIcon className="size-3" aria-hidden />
                <span className="sr-only">{lockdownBar(workSession)}</span>
                {/* On a phone the lock alone, so the project keeps its room. */}
                <span aria-hidden className="max-sm:hidden">Lockdown</span>
              </span>
            ) : null}
          </p>
        </div>
        <ShareButton mode={modeOf(c)} source={(workSession ? c.work_project : c.project) || ""} sessionId={c.id} />
        {/* A new session that starts with this conversation; any session can
            be split, also a finished or an archived one. On a phone it is
            the first line of the menu beside it. */}
        {agent ? (
          !waiting && <AgentSwitch app={!!showApp} onChange={setPreferApp} />
        ) : <SplitButton onOpen={() => setSplitting(true)} disabled={!!busy} />}
        <Button
          type="button"
          size="sm"
          variant={showWork ? "secondary" : "outline"}
          className="shrink-0"
          aria-pressed={showWork}
          onClick={() => setShowWork(!showWork)}
          title={
            plain
              ? sideButton(showWork).title
              : workSession
                ? showWork ? "Hide the files and the terminal" : "Show the files it changed and the terminal"
                : showWork ? "Hide the changes, terminal and files" : "Show the changes, terminal and files"
          }
        >
          <PanelRightIcon />
          {plain ? sideButton(showWork).label : showWork ? "Hide work" : "Show work"}
          {!showWork && changeCount ? (
            <span className="tnum inline-flex h-4 min-w-4 items-center justify-center rounded-full bg-primary px-1 text-[11px] font-semibold text-primary-foreground">
              {changeCount}
            </span>
          ) : null}
        </Button>
        <DropdownMenu>
          <DropdownMenuTrigger asChild>
            <Button
              type="button"
              size="icon-sm"
              variant="ghost"
              className="shrink-0 text-muted-foreground hover:text-foreground"
              aria-label="More for this session"
              disabled={!!busy}
            >
              <MoreHorizontalIcon />
            </Button>
          </DropdownMenuTrigger>
          <DropdownMenuContent align="end" className="w-64 p-1.5">
            {details.length ? (
              <>
                <DropdownMenuLabel className="grid gap-0.5 font-normal">
                  {c.branch ? (
                    <code className="truncate font-mono text-xs text-foreground" title={c.branch}>
                      {c.branch}
                    </code>
                  ) : null}
                  <span className="text-xs text-muted-foreground">
                    {details.filter((x) => x !== c.branch).join(" · ")}
                  </span>
                </DropdownMenuLabel>
                <DropdownMenuSeparator />
              </>
            ) : null}
            <DropdownMenuItem
              className={agent ? undefined : "sm:hidden"}
              onSelect={() => setSplitting(true)}
              title={SPLIT_HINT}
              data-testid="split-open-menu"
            >
              <SplitIcon /> Split into a new session
            </DropdownMenuItem>
            <DropdownMenuItem onSelect={() => void openFolder(() => writes.chatOpenFolder(c.id))} data-testid="open-folder">
              <FolderOpenIcon /> {FOLDER_WORDS}
            </DropdownMenuItem>
            <DropdownMenuItem onSelect={() => void openFolder(() => writes.chatOpenFolder(c.id, "artifacts"))}>
              <FolderOpenIcon /> Open artifacts folder
            </DropdownMenuItem>
            {!archived ? (
              <DropdownMenuItem onSelect={() => setEditing(true)}>
                <PencilIcon /> Rename
              </DropdownMenuItem>
            ) : null}
            {workSession ? (
              <DropdownMenuItem
                onSelect={() => setTechnical(!technical)}
                title={DETAILS_HINT}
                data-testid="work-details"
              >
                <SquareTerminalIcon /> {technical ? DETAILS_OFF : DETAILS_ON}
              </DropdownMenuItem>
            ) : null}
            {workSession && !archived && !c.parent ? <MoveToProject c={c} onMoved={apply} /> : null}
            {/* A Work session stays open: there is nothing to finish, only to put away. */}
            {!archived && !closed && !staysOpen(c) ? (
              <DropdownMenuItem onSelect={finishSession}>
                <CircleCheckIcon /> Finish
              </DropdownMenuItem>
            ) : null}
            {!archived ? (
              <DropdownMenuItem
                disabled={running || waiting}
                title={
                  running || waiting
                    ? "Stop the turn first; then the session can be restarted from the saved transcript"
                    : RESTART_SESSION_HINT
                }
                onSelect={() =>
                  void act(
                    "restart",
                    () => writes.chatRestart(c.id),
                    "Session restarted. Your next message reloads the session from the saved transcript.",
                  )
                }
              >
                <RotateCcwIcon /> Restart session
              </DropdownMenuItem>
            ) : null}
            {!archived ? (
              <>
                <DropdownMenuSeparator />
                <DropdownMenuItem
                  onSelect={() =>
                    void act(
                      "archive",
                      () => writes.chatArchive(c.id),
                      workSession
                        ? "Archived. Its files stay where they are, and Bring back returns it."
                        : "Archived. The branch stays until you land or delete it.",
                    )
                  }
                >
                  <ArchiveIcon /> Archive
                </DropdownMenuItem>
              </>
            ) : null}
          </DropdownMenuContent>
        </DropdownMenu>
      </header>
      <SplitDialog
        open={splitting}
        onOpenChange={setSplitting}
        c={c}
        messages={d.messages}
        projects={projects}
      />
      {error ? (
        <Notice tone="warn">{"Live updates paused: " + error}</Notice>
      ) : null}
      {archived && workSession ? (
        <Notice tone="info">
          <span className="flex flex-wrap items-center justify-between gap-x-4 gap-y-2">
            <span>You archived this session. Everything said in it and its files are kept; bring it back to carry on where you left it.</span>
            <BringBack id={c.id} onDone={apply} />
          </span>
        </Notice>
      ) : archived ? (
        <Notice tone="info">
          This session is archived. Its branch and files stay where they
          were; start a new conversation to carry on.
        </Notice>
      ) : null}
      {workSession && !showApp && !archived && !running && !waiting && pickUp ? (
        <p className="px-1 text-[13px] text-muted-foreground" data-testid="work-pick-up">
          {pickUp}
        </p>
      ) : null}
      {closed && !archived ? (
        <Notice tone="info">
          {closedBy === "owner"
            ? "You finished this session."
            : (closedBy === "hive" ? "Hive" : "The agent") +
              " finished this session" +
              (c.note ? ": " + c.note.replace(/[.\s]*$/, "") + "." : ".")}{" "}
          Write below to reopen it, or archive it to put it away.
          {reportReady ? (
            <span className="mt-1 flex flex-wrap items-center gap-x-3 gap-y-1">
              <button
                type="button"
                className="font-medium text-link underline-offset-2 hover:underline"
                onClick={() => {
                  setShowWork(true);
                  ctl.open("artifact", REPORT_PAGE);
                  revealCanvas();
                }}
                data-report-link
              >
                {REPORT_WORD}
              </button>
              <a
                href={chatArtifactHref(c.id, REPORT_PAGE)}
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
      {(closed || archived) && left.length ? (
        <Notice tone="warn">
          {left.length === 1
            ? "A sub-session didn't finish: "
            : plural(left.length, "sub-session") + " didn't finish: "}
          {left.map((k, i) => {
            const ks = sessionState(k);
            return (
              <span key={k.id}>
                {i ? "; " : ""}
                <Link
                  href={hrefs.conversations(k.id)}
                  className="font-medium underline underline-offset-2"
                >
                  {k.title || "Untitled"}
                </Link>{" "}
                {ks === "stopped"
                  ? "(stopped by a restart; open it and send \u201ccontinue\u201d)"
                  : ks === "asks"
                    ? "(waits for your answer)"
                    : "(still working)"}
              </span>
            );
          })}
          . {left.length === 1 ? "Its" : "Their"} work isn&apos;t in this
          session&apos;s pull request.
        </Notice>
      ) : null}

      {showApp && !running && updateFailed && (
        <Notice tone="warn">
          The last update didn’t finish. <button type="button" className="font-medium underline" onClick={() => setPreferApp(false)}>See why in Chat</button>
        </Notice>
      )}
      {agent && (
        <div className={showApp ? "contents" : "hidden"}>
          <AgentApp id={c.id} app={app} running={running} archived={archived}
            stop={stop} onSent={apply} onChat={() => setPreferApp(false)} />
        </div>
      )}
      <div
        className={cn(
          "relative flex min-h-0 min-w-0 flex-col overflow-hidden rounded-xl border bg-card shadow-card lg:flex-1",
          showApp && "hidden",
          sealed && "border-lock",
        )}
      >
        <div
          aria-hidden
          className="pointer-events-none absolute inset-x-0 top-0 z-10 h-8 bg-gradient-to-b from-card to-transparent"
        />
        <div
          ref={followBox}
          onScroll={onFollowScroll}
          className={cn(
            "relative max-h-[calc(100dvh-24rem)] min-h-[20rem] min-w-0 flex-1 overflow-y-auto px-3 py-5 sm:px-6 sm:py-6 lg:max-h-none lg:min-h-0",
            sealed && "lockdown-field",
          )}
          role="log"
          aria-live="polite"
          aria-label="Transcript"
        >
          <div ref={followContent} className="min-w-0">
          <ShowPictureContext.Provider value={showPicture}>
          <SessionIdContext.Provider value={c.id}>
          <PlainStepsContext.Provider value={plain}>
            <MarkdownFiles.Provider value={resolveFile}>
              <Transcript d={d} loadSession={loadSession} />
              {running || live.status === "waiting" ? (
                <LiveTurn d={d} waiting={waiting} />
              ) : null}
            </MarkdownFiles.Provider>
          </PlainStepsContext.Provider>
          </SessionIdContext.Provider>
          {waiting && live.pending ? (
            // A question is read from its top: with a picture per choice
            // it can be taller than this box, which then opens at the
            // question and not at the last choice. An access card too: on
            // a phone its two answers are taller than the box, and what
            // the agent asks for is its first line.
            <div
              key={live.pending.id}
              ref={readFromTop(live.pending.kind) ? followCard : undefined}
              className="min-w-0"
            >
              <PendingCard
                id={c.id}
                pending={live.pending}
                auto={live.auto_approve}
                busy={busy}
                act={act}
                plan={planLines}
                shellShown={shellShown}
                onShowShell={showShell}
              />
            </div>
          ) : null}
          </ShowPictureContext.Provider>
          {steered.length ? (
            <ul
              className="mx-auto mt-3 grid w-full max-w-3xl gap-1"
              aria-label="Steered messages"
            >
              {steered.map((q, i) => (
                <li
                  key={i}
                  className="flex min-w-0 items-center gap-2 rounded-lg border border-dashed border-primary/40 px-2.5 py-1.5 text-xs text-muted-foreground"
                  title={STEERED_HINT}
                >
                  <ZapIcon className="size-3 shrink-0 text-primary" aria-hidden />{" "}
                  <span className="shrink-0">{plain ? "Sent:" : "Steered:"}</span>{" "}
                  <span className="min-w-0 truncate text-foreground">{q}</span>
                  <span className="ml-auto hidden shrink-0 sm:inline">
                    {STEERED_HINT}
                  </span>
                </li>
              ))}
            </ul>
          ) : null}
          {queued.length ? (
            <ul
              className="mx-auto mt-3 grid w-full max-w-3xl gap-1"
              aria-label="Queued messages"
            >
              {queued.map((q, i) => (
                <li
                  key={i}
                  className="flex min-w-0 items-center gap-2 rounded-lg border border-dashed px-2.5 py-1.5 text-xs text-muted-foreground"
                >
                  <LoaderCircleIcon className="size-3 shrink-0 animate-spin" />{" "}
                  <span className="shrink-0">{plain ? "Sends when it is done:" : "Queued:"}</span>{" "}
                  <span className="min-w-0 truncate text-foreground">{q}</span>
                </li>
              ))}
            </ul>
          ) : null}
          </div>
        </div>
        {away ? (
          <button
            type="button"
            onClick={jump}
            className="pop absolute bottom-3 left-1/2 -translate-x-1/2 rounded-full border bg-card px-3 py-1 text-xs font-medium shadow-pop hover:bg-muted/60"
          >
            <ChevronDownIcon className="mr-1 inline size-3" aria-hidden /> Jump
            to the latest
          </button>
        ) : null}
      </div>

      {/* On a phone what still runs is docked with the box, in view over the transcript. */}
      <div className={cn("grid min-w-0 shrink-0 gap-3 max-lg:gap-2", PHONE_DOCK, showApp && "hidden")}>
      <StillRunning
        on={on}
        subs={on.subs.map((k) => ({
          id: k.id,
          title: k.title,
          word: moodOf(k).word,
          since:
            (k.live?.status || k.status) === "running"
              ? k.live?.turn_started_at || ""
              : "",
        }))}
        over={!turnOpen(live.status)}
        plain={plain}
      />
      <Composer
        conversation={c}
        live={live}
        disabled={archived}
        onDone={live.status === "decision" && !archived && !staysOpen(c) ? finishSession : undefined}
        closing={busy === "close"}
        closed={closed}
        plain={plain}
        tools={stop}
        options={tools}
        optionsChanged={optionsChanged}
        models={models.data?.models ?? []}
        picks={picks}
        onRemovePick={pickSink.remove}
        insert={asked}
        onSent={(r, sent) => {
          setPicks([]);
          apply(r, sent);
        }}
      />
      </div>
    </section>
  );

  const canvas = (
    <Canvas
      ctl={ctl}
      label="Work of this session"
      session={d.sessionId}
      steps={steps}
      live={running}
      diff={diff}
      changes={d.changes}
      chatId={c.id}
      artifacts={d.artifacts}
      texts={texts}
      picks={archived ? undefined : pickSink}
      onAsk={(text) => setAsked((a) => ({ text, n: a.n + 1 }))}
      bench={bench}
      menu={
        workSession
          ? ["terminal", "browser", "plan", "files", "artifacts", "subs", "links"]
          : [
              "terminal",
              "browser",
              "plan",
              "changes",
              "artifacts",
              "subs",
              "project",
              "links",
            ]
      }
      counts={{
        changes: workSession ? 0 : changeCount,
        files: workSession ? changeCount : 0,
        artifacts: d.artifacts.length,
        subs: d.children.length,
      }}
      panels={{
        files: workSession ? (
          <WorkFilesPanel
            id={c.id}
            files={
              d.files ?? {
                folder: c.folder || "",
                own: !c.folder,
                originals: "none",
                truncated: false,
                changed: [],
              }
            }
            onChanged={setFiles}
          />
        ) : undefined,
        changes: (
          <ChangesPanel
            d={d}
            diff={diff}
            ctl={ctl}
            busy={busy}
            setBusy={setBusy}
            apply={apply}
          />
        ),
        artifacts: <ArtifactsPanel d={d} ctl={ctl} pull={pull} />,
        subs: (
          <SubConversations d={d} busy={busy} setBusy={setBusy} pull={pull} />
        ),
        project: (
          <ProjectPanel
            d={d}
            projects={projects}
            apply={apply}
            busy={busy}
            setBusy={setBusy}
          />
        ),
      }}
    />
  );

  // Read in plain words, what stands beside the transcript is one column:
  // how far the work is, the files, what the agent left to look at. Nothing
  // to open and nothing that opens by itself; a picture or the report the
  // transcript points at shows in its place until you go back.
  const front = ctl.tabs.find((t) => t.id === ctl.active);
  const side = plain ? (
    <WorkSide
      id={c.id}
      label="Progress and files of this session"
      files={
        d.files ?? {
          folder: c.folder || "",
          own: !c.folder,
          originals: "none",
          truncated: false,
          changed: [],
        }
      }
      onChanged={setFiles}
      artifacts={d.artifacts}
      plan={planStep}
      bench={bench}
      viewing={front?.kind === "artifact" ? front.key : ""}
      onBack={() => front && ctl.close(front.id)}
    >
      {d.children.length ? (
        <SubConversations d={d} busy={busy} setBusy={setBusy} pull={pull} />
      ) : null}
    </WorkSide>
  ) : null;

  return (
    // The checklist's lines read the step that waits from here, in the
    // transcript and in the panel beside it alike.
    <StepWaitContext.Provider value={stepWait}>
      <Pane
        main={section}
        // The column grows for a picture or a page shown in it, and only then.
        wide={side ? front?.kind === "artifact" : ctl.wide}
        panel={showWork ? (side ?? canvas) : undefined}
      />
    </StepWaitContext.Provider>
  );
}

function TurnClock({ since }: { since: string }) {
  const now = useNow(1000);
  const t = Date.parse(since);
  if (!Number.isFinite(t)) return null;
  return (
    <span className="tnum text-muted-foreground">
      {span(Math.max(0, Math.round((now - t) / 1000)))}
    </span>
  );
}

// ----- transcript -----------------------------------------------------------

function Transcript({
  d,
  loadSession,
}: {
  d: Loaded;
  loadSession: (sid: string) => Promise<void>;
}) {
  if (!d.messages.length && !d.sent.length) {
    return (
      <EmptyState
        icon={<LoaderCircleIcon className="size-[18px] animate-spin motion-reduce:animate-none" />}
        hint="The first reply appears here."
      >
        Starting up…
      </EmptyState>
    );
  }
  // While a question waits, its card below carries the words; the transcript
  // row for it comes back with the answer.
  const last = d.messages[d.messages.length - 1];
  const pending = d.live.pending;
  const shown =
    last &&
    pending?.kind === "question" &&
    last.role === "question" &&
    last.content === pending.question
      ? d.messages.slice(0, -1)
      : d.messages;
  // A Work session stays open, so the "finished this session" line an older
  // hub wrote into one is left out: it would say something that is not so.
  const kept = staysOpen(d.conversation)
    ? shown.filter((m) => !(m.role === "note" && typeof m.extra?.closed === "string"))
    : shown;
  // A step asked of the owner: while its card waits below, the card says it.
  const rows = pending?.kind === "step" ? kept.filter((m) => !hidesStepRow(stepNote(m.extra), pending)) : kept;
  return (
    <ol className="mx-auto grid w-full max-w-3xl min-w-0 gap-6" role="list">
      {rows.map((m, i) => (
        <MessageRow
          key={m.n}
          m={m}
          status={messageStatus(m, rows.slice(i + 1))}
          answered={answerAfter(rows, i)}
          d={d}
          loadSession={loadSession}
        />
      ))}
      {d.sent.map((s) => (
        <SentRow key={s.key} s={s} id={d.conversation.id} />
      ))}
    </ol>
  );
}

// What the owner just sent, in its place at the end of the transcript
// until the poll brings its row (then MessageRow takes over). Same bubble
// as a user row; the line under it says the hub has it.
function SentRow({ s, id }: { s: SentMessage; id: string }) {
  const plain = useContext(PlainStepsContext);
  const said = splitPicks(s.text);
  return (
    <li
      className="enter group/msg grid min-w-0 justify-items-end gap-1"
      aria-label={
        s.steered ? "Steered, reaching the agent" : "Sent, awaiting the agent"
      }
    >
      <div className="grid min-w-0 max-w-[72ch] gap-2 rounded-lg bg-muted px-4 py-3 text-sm leading-relaxed text-foreground">
        <div className="whitespace-pre-wrap anywhere">{said.text}</div>
        <PickChips picks={said.picks} />
        <AttachmentChips id={id} list={s.attachments} onUser={false} />
      </div>
      <p className="flex items-center gap-1 text-xs text-muted-foreground">
        {s.steered && !plain ? (
          <ZapIcon className="size-3 text-primary" aria-hidden />
        ) : null}
        {sentLabel("sent", !!s.steered && !plain)}
      </p>
    </li>
  );
}

// The elements a message picked on a page (Pick & Polish), as chips under
// the words: the element's name and what it said, the page on hover.
function PickChips({
  picks,
}: {
  picks: { url: string; element: string; text: string; selector: string }[];
}) {
  if (!picks.length) return null;
  return (
    <ul className="flex min-w-0 flex-wrap gap-1.5" aria-label="Picked elements">
      {picks.map((p, i) => (
        <li
          key={i}
          className="flex min-w-0 max-w-72 items-center gap-1.5 rounded-lg border border-primary/30 bg-card/70 px-2 py-0.5 text-xs"
          title={[p.selector, pickPlace(p.url)].filter(Boolean).join("\n")}
        >
          <SquareDashedMousePointerIcon
            className="size-3.5 shrink-0 text-primary"
            aria-hidden
          />
          <span className="min-w-0 truncate font-mono">{p.element}</span>
          {p.text ? (
            <span className="min-w-0 truncate text-muted-foreground">
              “{p.text.length > 40 ? p.text.slice(0, 39) + "…" : p.text}”
            </span>
          ) : null}
        </li>
      ))}
    </ul>
  );
}

// The transcript reads like the Copilot app's: what you wrote on the right
// in a quiet bubble, what the agent did and said on the left as plain text
// and one line per tool call - no cards, no avatars, the time on hover.
function MessageRow({
  m,
  status,
  answered,
  d,
  loadSession,
}: {
  m: ConversationMessage;
  status: MessageStatus;
  /** For a question: the answer that followed it, as it was sent; else empty. */
  answered: string;
  d: Loaded;
  loadSession: (sid: string) => Promise<void>;
}) {
  const role = m.role;
  const plain = useContext(PlainStepsContext);
  const when = (
    <span className="text-xs text-muted-foreground opacity-0 transition-opacity group-hover/msg:opacity-100 motion-reduce:transition-none">
      <When d={m.at} />
    </span>
  );
  if (role === "user" || role === "answer") {
    const files = chatAttachments(m);
    // Steered in mid-turn (the composer's Steer while the agent ran): the
    // agent read it before its next step rather than starting a turn on it.
    const steered = m.extra?.steered === true;
    // Picks made in the Browser tab travel as blocks in the text; the
    // row shows them as the chips they were.
    const said = splitPicks(m.content);
    // A session started from Ask carries that conversation under the
    // owner's words; the row shows the words and folds the rest.
    const asked = splitAskContext(said.text);
    return (
      <li className="enter group/msg grid min-w-0 justify-items-end gap-1">
        <div
          className={cn(
            "grid min-w-0 max-w-[72ch] gap-2 rounded-lg px-4 py-3 text-sm leading-relaxed",
            role === "answer"
              ? "border border-primary/30 bg-primary/[0.06] text-foreground"
              : "bg-muted text-foreground",
          )}
        >
          <div className="whitespace-pre-wrap anywhere">
            {role === "answer" ? (
              <span className="mr-1 text-xs font-medium text-primary">
                You answered:
              </span>
            ) : null}
            {asked.text}
          </div>
          <AskCarried ask={asked.ask} answers={asked.answers} />
          <PickChips picks={said.picks} />
          <AttachmentChips id={d.conversation.id} list={files} onUser={false} />
        </div>
        {when}
        <p className="flex items-center gap-1 text-xs text-muted-foreground">
          {steered && !plain ? (
            <ZapIcon className="size-3 text-primary" aria-hidden />
          ) : null}
          {sentLabel(status, steered && !plain)}
        </p>
      </li>
    );
  }
  if (role === "assistant") {
    return (
      <li className="enter group/msg grid min-w-0 gap-3">
        <TurnSteps m={m} d={d} loadSession={loadSession} />
        <div className="min-w-0 max-w-[72ch] text-sm leading-relaxed">
          <Markdown
            source={m.content}
            className="[&_pre]:whitespace-pre-wrap"
          />
        </div>
        {when}
      </li>
    );
  }
  if (role === "question") {
    const all = Array.isArray(m.extra?.choices)
      ? (m.extra.choices as string[])
      : [];
    // A question that showed its choices keeps the pictures in the row, the
    // picked one marked; only the choices without one are listed in words.
    const asked: PendingQuestionLike = {
      choices: all,
      pictures: Array.isArray(m.extra?.pictures)
        ? (m.extra.pictures as string[])
        : [],
    };
    const choices = pendingChoices(asked)
      .choices.filter((c) => !c.picture)
      .map((c) => c.answer);
    return (
      <li className="enter grid min-w-0 gap-3">
        <TurnSteps m={m} d={d} loadSession={loadSession} />
        <div className="surface-you max-w-[72ch] rounded-lg border px-4 py-3 text-sm leading-relaxed">
          <span className="mr-1 text-xs font-semibold text-you-ink">
            Asked you:
          </span>
          <span className="whitespace-pre-wrap anywhere">{m.content}</span>
          <QuestionTakes
            id={d.conversation.id}
            asked={asked}
            picked={answered}
          />
          {choices.length ? (
            <span className="mt-1 block text-xs text-muted-foreground">
              {choices.length < all.length ? "Also offered" : "Choices"}:{" "}
              {choices.join(" / ")}
            </span>
          ) : null}
        </div>
      </li>
    );
  }
  if (role === "approval") {
    // An answered access card reads in words: what was handed over or
    // opened, or the owner's "not now" with its reason, which is the
    // owner's own sentence and so wraps rather than being cut short.
    const access = accessRow(m.content, m.extra);
    if (access)
      return (
        <li
          className="enter flex min-w-0 items-start gap-2.5 px-1.5 text-[13px] text-muted-foreground"
          data-access-row
        >
          {access.ok ? (
            <ShieldCheckIcon className="mt-0.5 size-3.5 shrink-0 text-ok" />
          ) : (
            <CircleAlertIcon className="mt-0.5 size-3.5 shrink-0 text-bad" />
          )}
          <span className="min-w-0 anywhere">
            <span className="font-medium text-foreground">
              {access.strong}
            </span>
            {access.rest}
            {access.reason ? <span> - {access.reason}</span> : null}
          </span>
        </li>
      );
    const decision = String(m.extra?.decision ?? "");
    const ok = decision === "allow" || decision === "always";
    return (
      <li className="enter flex min-w-0 items-center gap-2.5 px-1.5 text-[13px] text-muted-foreground">
        {ok ? (
          <ShieldCheckIcon className="size-3.5 shrink-0 text-ok" />
        ) : (
          <CircleAlertIcon className="size-3.5 shrink-0 text-bad" />
        )}
        <span className="min-w-0 truncate">
          <span className="font-medium text-foreground">
            {ok
              ? decision === "always"
                ? "Allowed, always"
                : "Allowed"
              : "Denied"}
          </span>{" "}
          <code className="rounded bg-muted px-1 font-mono text-xs">
            {String(m.extra?.tool ?? "")}
          </code>{" "}
          {m.content}
          {m.extra?.reason ? <span> - {String(m.extra.reason)}</span> : null}
        </span>
      </li>
    );
  }
  // A step of the plan that was the owner's: one plain line for when it was
  // asked and one for how it ended (they did it, could not, or the program
  // in the shared terminal ended and the agent carried on).
  const step = role === "note" ? stepNote(m.extra) : null;
  if (step) {
    const row = stepRow(step);
    return (
      <li className="enter grid min-w-0 gap-3" data-step-row={step.state}>
        <TurnSteps m={m} d={d} loadSession={loadSession} />
        <div className="flex min-w-0 items-start gap-2.5 px-1.5 text-[13px] leading-relaxed text-muted-foreground">
          {row.tone === "done" ? (
            <CircleCheckIcon className="mt-0.5 size-3.5 shrink-0 text-ok" aria-hidden />
          ) : row.tone === "cant" ? (
            <CircleAlertIcon className="mt-0.5 size-3.5 shrink-0 text-bad" aria-hidden />
          ) : (
            <HandIcon className="mt-0.5 size-3.5 shrink-0" aria-hidden />
          )}
          <span className="min-w-0 anywhere">
            <span className="font-medium text-foreground">{row.lead}:</span> {row.step}
            {row.reason ? <span> - {row.reason}</span> : null}
          </span>
        </div>
      </li>
    );
  }
  // Reports and peer updates both name and open the agent that sent
  // them. A peer isn't a child and its note isn't a reply to the parent.
  const peer = typeof m.extra?.peer === "string" ? m.extra.peer : "";
  const report = chatReport(m);
  if (report || peer) {
    const sender = report?.child || peer;
    const title = report
      ? report.title || d.children.find((k) => k.id === sender)?.title
      : String(m.extra?.title || sender);
    return (
      <li className="enter group/msg grid min-w-0 gap-3">
        <TurnSteps m={m} d={d} loadSession={loadSession} />
        <div className="grid min-w-0 max-w-[72ch] gap-1 rounded-lg border border-border/70 bg-muted/40 px-4 py-3 text-sm leading-relaxed">
          <Link
            href={hrefs.conversations(sender)}
            className="inline-flex min-w-0 items-center gap-1 text-xs font-semibold text-primary underline-offset-4 hover:underline"
            title="Open the sub-session"
          >
            <CornerDownRightIcon className="size-3 shrink-0" aria-hidden />
            <span className="min-w-0 truncate">
              {title || "Sub-session"}
            </span>
            <span className="shrink-0 font-medium text-muted-foreground">
              · {report ? reportVerb(report.kind) : "Peer update"}
            </span>
          </Link>
          <Markdown
            source={m.content}
            className="[&_pre]:whitespace-pre-wrap"
          />
        </div>
        {when}
      </li>
    );
  }
  // A message from the conversation that started this one (its agent
  // steering this sub-conversation): on the right like the owner's, named.
  const from = typeof m.extra?.from === "string" ? m.extra.from : "";
  if (from) {
    return (
      <li className="enter group/msg grid min-w-0 justify-items-end gap-1">
        <div className="grid min-w-0 max-w-[72ch] gap-1 rounded-lg border border-border/70 bg-muted/60 px-4 py-3 text-sm leading-relaxed text-foreground">
          <Link
            href={hrefs.conversations(from)}
            className="inline-flex items-center gap-1 text-xs font-medium text-muted-foreground underline-offset-4 hover:text-foreground hover:underline"
            title="Open the session this one is part of"
          >
            <CornerDownRightIcon
              className="size-3 shrink-0 -scale-x-100"
              aria-hidden
            />
            From {d.parentTitle || "the session this one is part of"}
          </Link>
          <div className="whitespace-pre-wrap anywhere">{m.content}</div>
        </div>
        {when}
      </li>
    );
  }
  // The start of a sub-conversation: one line that opens it.
  const child = typeof m.extra?.child === "string" ? m.extra.child : "";
  if (child) {
    const k = d.children.find((x) => x.id === child);
    const km = k ? moodOf(k) : null;
    return (
      <li className="enter grid min-w-0 gap-3">
        <TurnSteps m={m} d={d} loadSession={loadSession} />
        <div className="flex min-w-0 items-start gap-2.5 px-1.5 text-[13px] leading-relaxed text-muted-foreground">
          <CornerDownRightIcon
            className="mt-0.5 size-3.5 shrink-0 text-primary"
            aria-hidden
          />
          <span className="min-w-0 anywhere">
            Started sub-session{" "}
            <Link
              href={hrefs.conversations(child)}
              className="font-medium text-primary underline-offset-4 hover:underline"
            >
              {String(m.extra?.title ?? "") || k?.title || child}
            </Link>
            {km ? (
              <span className={cn("ml-2 font-medium", TONE_TEXT[km.tone])}>
                {km.word}
              </span>
            ) : null}
          </span>
        </div>
      </li>
    );
  }
  // A split: in the new session where it came from, in the first one the
  // session that was split off it. Either line opens the other session.
  const splitFrom = splitFromOf(m.extra);
  const splitTo = splitFrom ? null : splitToOf(m.extra);
  if (splitFrom || splitTo) {
    return (
      <li className="enter grid min-w-0 gap-3">
        <TurnSteps m={m} d={d} loadSession={loadSession} />
        <SplitNote from={splitFrom} to={splitTo} />
      </li>
    );
  }
  // A note: the hub's own voice (session ended, moved into a project,
  // stopped; in a Work session what it kept of the folder, and a file the
  // owner put back).
  const moved = m.extra?.project ? String(m.extra.project) : "";
  const workNote = workNoteKind(m.extra);
  const remembered = rememberedOf(m.extra);
  return (
    <li className="enter grid min-w-0 gap-3">
      <TurnSteps m={m} d={d} loadSession={loadSession} />
      <div className="flex min-w-0 items-start gap-2.5 px-1.5 text-[13px] leading-relaxed text-muted-foreground">
        {remembered ? (
          <RememberedIcon className="mt-0.5 size-3.5 shrink-0 text-primary" />
        ) : moved ? (
          <FolderGitIcon className="mt-0.5 size-3.5 shrink-0 text-primary" />
        ) : workNote === "kept" ? (
          <ShieldCheckIcon className="mt-0.5 size-3.5 shrink-0 text-ok" />
        ) : workNote === "put back" ? (
          <Undo2Icon className="mt-0.5 size-3.5 shrink-0" />
        ) : (
          <CircleAlertIcon className="mt-0.5 size-3.5 shrink-0" />
        )}
        {remembered ? (
          <span className="min-w-0">
            <span className="font-medium text-foreground">Remembered</span> <RememberedNote extra={m.extra} content={m.content} />
          </span>
        ) : (
        <span className="min-w-0 whitespace-pre-wrap anywhere">
          {m.content}
          {moved ? (
            <>
              {" "}
              <Link
                href={hrefs.project(moved)}
                className="text-primary underline-offset-4 hover:underline"
              >
                Open {moved}
              </Link>
            </>
          ) : null}
        </span>
        )}
      </div>
    </li>
  );
}

// What the agent did on the way to this message, in the transcript itself.
// The steps of the session the conversation runs in are already here; an
// older session's load on request, one line until they do.
function TurnSteps({
  m,
  d,
  loadSession,
}: {
  m: ConversationMessage;
  d: Loaded;
  loadSession: (sid: string) => Promise<void>;
}) {
  const r = stepRange(m);
  const [asked, setAsked] = useState(false);
  if (!r) return null;
  const all = d.steps[r.session];
  if (!all) {
    if (asked) return <SkeletonRows n={2} />;
    return (
      <button
        type="button"
        onClick={() => {
          setAsked(true);
          void loadSession(r.session);
        }}
        className="flex w-fit items-center gap-2.5 rounded-md px-1.5 py-1 text-[13px] text-muted-foreground hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
      >
        <ChevronRightIcon className="size-3.5 shrink-0" aria-hidden /> Show what
        it did
      </button>
    );
  }
  const steps = turnSteps(
    all,
    r.from,
    r.to,
    m.role === "assistant" ? m.content : "",
  );
  if (!steps.length) return null;
  return <Activity steps={steps} />;
}

// The running turn, in the order it happens: what the agent wrote, the
// tools it ran (one line each), more words - and last the text still being
// written, with a caret. When it waits on a question, the card below
// carries the question itself.
function LiveTurn({ d, waiting }: { d: Loaded; waiting: boolean }) {
  const live = d.live;
  const all = d.steps[d.sessionId];
  const question =
    waiting && live.pending?.kind === "question" ? live.pending.question : "";
  // A step of the plan waits for the owner: the line says whose turn it is.
  const yourStep = waiting && live.pending?.kind === "step";
  const steps = useMemo(() => {
    const base = turnSteps(all ?? [], live.turn_from, null, "");
    if (!question) return base;
    // The words that led to the question often repeat it; the card below
    // carries the question, so the last segment is cut where it starts.
    for (let i = base.length - 1; i >= 0; i--) {
      const s = base[i];
      if (s.kind !== "assistant" || !s.content.trim()) continue;
      const cut = beforeQuestion(s.content, question);
      if (cut === s.content) break;
      const copy = base.slice();
      copy[i] = { ...s, content: cut };
      return copy;
    }
    return base;
  }, [all, live.turn_from, question]);
  const last = steps.length ? steps[steps.length - 1] : null;
  // In plain words the running steps do not list here: this line says what
  // is going on, and the plan stands above it as the progress while the
  // column beside the transcript (where it lives otherwise) is closed.
  const plain = useContext(PlainStepsContext);
  const [sideOpen] = useWorkPanel();
  const plan = plain && !sideOpen ? latestPlanStep(all ?? []) : null;
  const tail = streamTail(live.stream, steps);
  const stream = question ? beforeQuestion(tail, question) : tail;
  return (
    <div className="enter mx-auto mt-6 grid w-full max-w-3xl min-w-0 gap-3">
      {steps.length ? <Activity steps={steps} live={!waiting} /> : null}
      {stream.trim() ? (
        <div className="min-w-0 max-w-[72ch] text-sm leading-relaxed">
          <Markdown source={stream} className="[&_pre]:whitespace-pre-wrap" />
          {waiting ? null : (
            <span
              className="ml-0.5 inline-block h-4 w-1.5 translate-y-0.5 animate-pulse rounded-sm bg-primary/70"
              aria-hidden
            />
          )}
        </div>
      ) : null}
      {plan ? <PlanList step={plan} title="Progress" /> : null}
      <div
        className={cn(
          "flex min-w-0 items-center gap-2.5 px-1.5 text-[13px]",
          waiting ? "text-you-ink" : "text-muted-foreground",
        )}
        data-testid="live-line"
      >
        {waiting ? (
          yourStep ? (
            <HandIcon className="size-3.5 shrink-0" />
          ) : (
            <ShieldQuestionIcon className="size-3.5 shrink-0" />
          )
        ) : (
          <TypingDots className="shrink-0 text-primary" />
        )}
        <span className="min-w-0 truncate">
          {waiting
            ? yourStep
              ? STEP_WORDS.paused
              : "Paused - it needs you (below)"
            : plain
              ? stream.trim()
                ? "Writing…"
                : plainLive(last)
              : last && !stream.trim()
                ? lastStepWords(last)
                : "Working…"}
        </span>
        <TurnClock since={live.turn_started_at} />
      </div>
    </div>
  );
}

// What the model said before it asked: a reply that repeats the question
// (and lists the choices after it) would show twice beside the card, so
// the stream is cut where the question starts.
function beforeQuestion(stream: string, question: string): string {
  const q = question.trim();
  if (!q) return stream;
  const i = stream.indexOf(q);
  if (i >= 0) return stream.slice(0, i).trimEnd();
  const first = q.split(/(?<=[.?!])\s/)[0];
  if (first && first.length >= 24) {
    const j = stream.indexOf(first);
    if (j >= 0) return stream.slice(0, j).trimEnd();
  }
  return stream;
}

// ----- the agent waits ------------------------------------------------------

function PendingCard({
  id,
  pending,
  auto,
  busy,
  act,
  plan,
  shellShown,
  onShowShell,
}: {
  id: string;
  pending: ChatPending;
  /** The session's Auto switch: a card that waits all the same says why. */
  auto: boolean;
  busy: string;
  act: (
    what: string,
    run: () => Promise<{ conversation: Conversation }>,
    done?: string,
  ) => Promise<void>;
  /** The lines of the newest plan: a step card names its place in it. */
  plan: readonly PlanItem[];
  /** The shared terminal is on screen; `onShowShell` opens it there. */
  shellShown: boolean;
  onShowShell: () => void;
}) {
  const [reason, setReason] = useState("");
  const [denying, setDenying] = useState(false);
  if (pending.kind === "question")
    return (
      <QuestionCard id={id} pending={pending} busy={busy} act={act} />
    );
  // A step of the plan that is the owner's: a card of its own, new for each
  // step, so a reason typed on one never shows on the next.
  if (pending.kind === "step")
    return (
      <StepCard
        key={id + ":" + pending.id}
        id={id}
        pending={pending}
        items={plan}
        busy={busy}
        act={act}
        shown={shellShown}
        onShow={onShowShell}
      />
    );
  // A folder macOS keeps from the agent, or 1Password: a card of its own,
  // new for each card of each session, so nothing typed or said on one
  // shows on the next.
  if (pending.kind === "access")
    return (
      <AccessCard
        key={id + ":" + pending.id}
        id={id}
        pending={pending}
        busy={busy}
        act={act}
      />
    );
  // The computer tool (ADR-048): the action in plain words as the heading,
  // and the newest screenshot with a ring where a click or scroll would
  // land, so the owner sees it before saying yes.
  const computer = isComputerApproval(pending);
  // Through the team's address the hub sends the summary alone: no picture,
  // no detail, and the answer is given on the Mac that runs Hive.
  const here = canAnswerHere(pending);
  const mark = computer && here ? markPosition(pending.mark) : null;
  const shot =
    computer && here && pending.image
      ? chatArtifactHref(id, pending.image)
      : "";
  const always = computer ? alwaysLabel(pending) : "Always allow";
  const asksAnyway = mustAskNote(pending, auto);
  return (
    <div className="mx-auto mt-4 w-full max-w-3xl min-w-0">
      <div
        className="pop surface-you grid min-w-0 gap-3 rounded-lg border-2 px-4 py-3 shadow-card"
        role="group"
        aria-label="The agent needs an approval"
      >
        <div className="flex items-start gap-2">
          {computer ? (
            <MousePointerClickIcon className="mt-0.5 size-4 shrink-0 text-you-ink" />
          ) : (
            <ShieldCheckIcon className="mt-0.5 size-4 shrink-0 text-you-ink" />
          )}
          {computer ? (
            <div className="grid min-w-0 gap-1">
              <p className="text-[13px] leading-snug text-muted-foreground">
                {here
                  ? "The agent wants to use your computer. May it?"
                  : "The agent wants to use your computer."}
              </p>
              <p className="text-sm leading-relaxed font-medium text-foreground anywhere">
                {approvalHeading(pending.summary)}
              </p>
              {pending.reason ? (
                <p className="text-[13px] text-muted-foreground">
                  {pending.reason}
                </p>
              ) : null}
              {asksAnyway ? (
                <p className="text-[13px] text-muted-foreground" data-must-ask>
                  {asksAnyway}
                </p>
              ) : null}
            </div>
          ) : (
            <div className="grid min-w-0 gap-1">
              <p className="text-sm leading-relaxed font-medium text-foreground">
                May it run{" "}
                <code className="rounded bg-muted px-1 font-mono text-[13px]">
                  {pending.tool}
                </code>
                ?
              </p>
              <p className="text-sm leading-relaxed whitespace-pre-wrap text-foreground anywhere">
                {pending.summary}
              </p>
              {pending.reason ? (
                <p className="text-[13px] text-muted-foreground">
                  {pending.reason}
                </p>
              ) : null}
              {asksAnyway ? (
                <p className="text-[13px] text-muted-foreground" data-must-ask>
                  {asksAnyway}
                </p>
              ) : null}
            </div>
          )}
        </div>
        {shot ? (
          <figure className="grid min-w-0 gap-1.5">
            <a
              href={shot}
              target="_blank"
              rel="noreferrer"
              className="relative block w-full max-w-xl overflow-hidden rounded-lg border border-border bg-muted focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
              title="Open the full picture"
            >
              {/* plain img: the hub serves the file itself, no next/image loader involved */}
              {/* eslint-disable-next-line @next/next/no-img-element */}
              <img
                src={shot}
                alt="The newest screenshot of the apps the agent may use"
                className="block h-auto w-full"
              />
              {mark ? (
                <span
                  aria-hidden
                  data-mark
                  className="pointer-events-none absolute size-9 -translate-x-1/2 -translate-y-1/2 rounded-full border-[3px] border-rose-600 bg-rose-500/15 shadow-[0_0_0_2px_white,0_1px_6px_rgb(0_0_0/0.45)]"
                  style={mark}
                >
                  <span className="absolute top-1/2 left-1/2 size-1.5 -translate-x-1/2 -translate-y-1/2 rounded-full bg-rose-600 shadow-[0_0_0_1.5px_white]" />
                </span>
              ) : null}
            </a>
            <figcaption className="text-xs text-muted-foreground">
              {imageCaption(!!mark)}
            </figcaption>
          </figure>
        ) : null}
        {pending.detail ? (
          computer ? (
            <p className="min-w-0 text-[13px] leading-relaxed whitespace-pre-wrap text-muted-foreground anywhere">
              {pending.detail}
            </p>
          ) : (
            <pre className="max-h-56 min-w-0 overflow-auto rounded-xl bg-zinc-950 px-3 py-2.5 font-mono text-[13px] leading-relaxed whitespace-pre-wrap text-zinc-100 anywhere dark:bg-black">
              {pending.detail}
            </pre>
          )
        ) : null}
        {!here ? (
          <div
            className="grid min-w-0 gap-1 rounded-lg border border-border bg-background/60 px-3 py-2.5"
            role="note"
            data-local-only
          >
            <p className="text-sm font-medium text-foreground">
              {LOCAL_ONLY.title}
            </p>
            <p className="text-[13px] leading-relaxed text-muted-foreground">
              {LOCAL_ONLY.body}
            </p>
          </div>
        ) : denying ? (
          <form
            className="flex min-w-0 gap-2"
            onSubmit={(e) => {
              e.preventDefault();
              void act("approve", () =>
                writes.chatApprove(id, pending.id, "deny", reason.trim()),
              ).then(() => {
                setDenying(false);
                setReason("");
              });
            }}
          >
            <Input
              value={reason}
              onChange={(e) => setReason(e.target.value)}
              placeholder="Why not? (the agent reads this)"
              aria-label="Reason"
              autoFocus
            />
            <Button type="submit" variant="destructive" disabled={!!busy}>
              Deny
            </Button>
            <Button
              type="button"
              variant="ghost"
              onClick={() => setDenying(false)}
            >
              Back
            </Button>
          </form>
        ) : (
          <div className="flex flex-wrap items-center gap-2">
            <Button
              type="button"
              disabled={!!busy}
              onClick={() =>
                void act("approve", () =>
                  writes.chatApprove(id, pending.id, "allow"),
                )
              }
            >
              <CheckIcon /> Allow once
            </Button>
            {pending.always && always ? (
              <Button
                type="button"
                variant="outline"
                disabled={!!busy}
                onClick={() =>
                  void act(
                    "approve",
                    () => writes.chatApprove(id, pending.id, "always"),
                    "Allowed for the rest of this session.",
                  )
                }
                title={pending.always}
                className="h-auto min-h-9 py-1.5 whitespace-normal"
              >
                {always}
              </Button>
            ) : null}
            <Button
              type="button"
              variant="ghost"
              disabled={!!busy}
              onClick={() => setDenying(true)}
              className="text-bad hover:text-bad"
            >
              <XIcon /> Deny
            </Button>
          </div>
        )}
      </div>
    </div>
  );
}

// ----- composer -------------------------------------------------------------

// Composer: the text on top, the tools underneath - attach, dictate, the
// model, the auto switch and Stop on the left, send on the right - as the
// Copilot app lays it out.
function Composer({
  conversation,
  live,
  disabled,
  onDone,
  closing,
  closed = false,
  plain = false,
  tools,
  options,
  optionsChanged = 0,
  models = [],
  picks = [],
  onRemovePick,
  insert,
  onSent,
}: {
  conversation: Conversation;
  live: ConversationLive;
  disabled: boolean;
  onDone?: () => void;
  closing?: boolean;
  closed?: boolean;
  /** A Work session read in plain words: the box says "write to the agent", not "steer" and "queue". */
  plain?: boolean;
  /** Always in sight beside the box (Stop, while a turn runs). */
  tools?: ReactNode;
  /** The turn's settings (model, effort, auto-approve, lockdown), folded under Options. */
  options?: ReactNode;
  /** How many of those differ from the defaults, shown on the Options button. */
  optionsChanged?: number;
  /** The provider's models (harness/models), to warn when the conversation's cannot see images. */
  models?: HarnessModel[];
  /** Elements picked in the Browser tab, sent with the next message. */
  picks?: ElementPick[];
  onRemovePick?: (key: string) => void;
  /** Words another part of the page puts into the box; a new `n` is a new insertion. */
  insert?: { text: string; n: number };
  onSent: (r: { conversation: Conversation }, sent?: SentMessage) => void;
}) {
  const [text, setText] = useState("");
  const [picked, setPicked] = useState<Picked[]>([]);
  const [busy, setBusy] = useState("");
  // Which way the message in flight goes, so the right button spins.
  const [sending, setSending] = useState<ComposeMode | "">("");
  const [over, setOver] = useState(false);
  const [showOptions, setShowOptions] = useState(false);
  const fileInput = useRef<HTMLInputElement | null>(null);
  const textarea = useRef<HTMLTextAreaElement | null>(null);
  const running = turnOpen(live.status);
  const sealed = lockdownOf(conversation, live);
  // Images attached for a model that cannot see them: say so before the
  // owner sends, not after the agent answers without having looked.
  const unseen = unseenImagesWarning(
    blindModel(conversation.model, models),
    picked
      .map((p) => p.file.name)
      .filter((name) => isChatImage({ name, size: 0, path: "" })),
  );
  // These are drafts, never submissions. Only switch between untouched
  // presets; a reply the owner has written must never be overwritten.
  const canDraft = !busy && !closing && canDraftDecision(text);
  const draft = (reply: string) => {
    setText(reply);
    textarea.current?.focus();
  };
  const mic = useDictation(textarea, setText, conversation.id);
  const canSend = !mic.active &&
    (!!text.trim() || picked.length > 0 || picks.length > 0) &&
    (!onDone || text.trim() !== CHOOSE_CHANGES.trim()) &&
    !busy && !closing &&
    !disabled;

  // Words put in from outside (the Browser tab's ask for its helper) join
  // what is there, and the box takes focus so Enter sends them.
  const [inserted, setInserted] = useState(0);
  if (insert && insert.n !== inserted) {
    setInserted(insert.n);
    if (insert.text)
      setText((cur) => (cur.trim() ? cur.replace(/\s*$/, "\n\n") : "") + insert.text);
  }
  useEffect(() => {
    if (insert?.n) textarea.current?.focus();
  }, [insert?.n]);

  const addFiles = (files: FileList | File[] | null | undefined) => {
    if (disabled) return;
    setPicked((cur) => pickFiles(cur, files));
  };

  // Files go up one at a time, then the message names what the hub kept
  // (a name the hub renumbered comes back renumbered). The sent message
  // goes up with the answer so the transcript shows it at once.
  //
  // With a turn open the message goes one of two ways (compose-mode.ts):
  // steer puts it into the running turn, where the agent reads it before
  // its next step; queue holds it for after. Idle, there is only send.
  const send = async (mode: ComposeMode = composeMode(live.status, false)) => {
    if (!canSend) return;
    // The picked elements ride inside the text as blocks the agent reads
    // and the transcript folds back into chips (lib/pick.ts).
    const t = withPicks(text.trim(), picks);
    const files = picked;
    setSending(mode);
    setBusy(files.length ? "upload" : mode);
    try {
      const kept: ChatAttachment[] = [];
      for (let i = 0; i < files.length; i++) {
        setBusy("upload " + (i + 1) + "/" + files.length);
        kept.push(await chatUpload(conversation.id, files[i].file));
      }
      setBusy(mode);
      const sentAt = Date.now();
      const names = kept.map((a) => a.name);
      const r =
        mode === "steer"
          ? await writes.chatSteer(conversation.id, t, names)
          : await writes.chatSend(conversation.id, t, names);
      setText("");
      setPicked([]);
      // A steer's row is in the transcript already, so the page shows it
      // now (unless the hub had to queue it after all, which its answer
      // says). Behind a running turn a queued message is listed as such;
      // sent to an idle agent it has no place yet, so the transcript
      // shows it.
      const shown = sentMessage(t, kept, sentAt, mode === "steer");
      onSent(
        r,
        showsNow(mode, live.status, r.conversation.live, shown.text)
          ? shown
          : undefined,
      );
    } catch (e) {
      fail(
        e,
        mode === "steer"
          ? "The message did not reach the agent"
          : "The message did not send",
      );
    } finally {
      setBusy("");
      setSending("");
    }
  };

  const uploading = busy.startsWith("upload");
  return (
    <form
      className="grid min-w-0 gap-1.5"
      onSubmit={(e) => {
        e.preventDefault();
        void send();
      }}
      onDragOver={(e) => {
        if (disabled || !e.dataTransfer.types.includes("Files")) return;
        e.preventDefault();
        setOver(true);
      }}
      onDragLeave={() => setOver(false)}
      onDrop={(e) => {
        if (disabled || !e.dataTransfer.files.length) return;
        e.preventDefault();
        setOver(false);
        addFiles(e.dataTransfer.files);
      }}
    >
      {onDone ? (
        <div className="mb-1 flex min-w-0 flex-wrap items-center gap-2 rounded-xl border bg-card px-3 py-2 sm:px-4 sm:py-3" role="group" aria-label="Ready to decide">
          <div className="min-w-0 flex-1 basis-56">
            <p className="text-sm font-semibold">Ready to decide</p>
            <p className="text-[13px] text-muted-foreground">Pick a reply to edit before sending.</p>
          </div>
          <div className="flex flex-wrap items-center gap-1 sm:gap-2 max-sm:[&>button]:px-2">
            <Button type="button" size="sm" disabled={!canDraft} onClick={() => draft(IMPLEMENT_ALL)}>Implement all</Button>
            <Button type="button" size="sm" variant="outline" disabled={!canDraft} onClick={() => draft(CHOOSE_CHANGES)}>Choose changes</Button>
            <Button type="button" size="sm" variant="ghost" className="text-muted-foreground" disabled={!!busy || closing} onClick={onDone}>Mark done</Button>
          </div>
        </div>
      ) : null}
      <div
        className={cn(
          "grid min-w-0 gap-2 rounded-lg border bg-card p-2 shadow-card transition-colors focus-within:border-ring focus-within:ring-3 focus-within:ring-ring/25",
          over && "border-primary ring-3 ring-primary/25",
          sealed &&
            "border-lock focus-within:border-lock focus-within:ring-lock/20",
        )}
      >
        {picks.length ? (
          <ul
            className="flex min-w-0 flex-wrap items-center gap-1.5 px-1 pt-1"
            aria-label="Picked elements"
          >
            {picks.map((p) => (
              <li
                key={p.key}
                className="pop flex min-w-0 max-w-72 items-center gap-1.5 rounded-lg border border-primary/30 bg-primary/[0.06] py-1 pr-1 pl-2 text-xs"
                title={[p.selector, pickPlace(p.url)].filter(Boolean).join("\n")}
              >
                <SquareDashedMousePointerIcon
                  className="size-3.5 shrink-0 text-primary"
                  aria-hidden
                />
                <span className="min-w-0 truncate font-mono text-foreground">
                  {pickLabel(p)}
                </span>
                <button
                  type="button"
                  onClick={() => onRemovePick?.(p.key)}
                  disabled={!!busy}
                  className="rounded-md p-0.5 text-muted-foreground hover:bg-muted hover:text-foreground"
                  aria-label={"Remove " + pickLabel(p)}
                >
                  <XIcon className="size-3" />
                </button>
              </li>
            ))}
          </ul>
        ) : null}
        {picked.length ? (
          <ul
            className="flex min-w-0 flex-wrap gap-1.5 px-1 pt-1"
            aria-label="Files to attach"
          >
            {picked.map((p) => {
              const Icon = fileIcon(p.file.name);
              return (
                <li
                  key={p.key}
                  className="pop flex min-w-0 max-w-64 items-center gap-1.5 rounded-lg border bg-muted/40 py-1 pr-1 pl-2 text-xs"
                >
                  <Icon
                    className="size-3.5 shrink-0 text-muted-foreground"
                    aria-hidden
                  />
                  <span
                    className="min-w-0 truncate font-medium text-foreground"
                    title={p.file.name}
                  >
                    {p.file.name}
                  </span>
                  <span className="shrink-0 text-muted-foreground tnum">
                    {bytesWord(p.file.size)}
                  </span>
                  <button
                    type="button"
                    onClick={() =>
                      setPicked((cur) => cur.filter((x) => x.key !== p.key))
                    }
                    disabled={!!busy}
                    className="rounded-md p-0.5 text-muted-foreground hover:bg-muted hover:text-foreground"
                    aria-label={"Remove " + p.file.name}
                  >
                    <XIcon className="size-3" />
                  </button>
                </li>
              );
            })}
          </ul>
        ) : null}
        {unseen ? (
          <p
            role="status"
            className="flex min-w-0 items-start gap-1.5 px-1 text-xs text-warn"
          >
            <CircleAlertIcon className="mt-0.5 size-3.5 shrink-0" aria-hidden />
            <span className="min-w-0">{unseen}</span>
          </p>
        ) : null}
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
              // Idle: Enter sends. With a turn open: Enter steers it,
              // ⌘/Ctrl+Enter queues for after.
              void send(composeMode(live.status, e.metaKey || e.ctrlKey));
            }
          }}
          onPaste={(e) => {
            const files = Array.from(e.clipboardData?.files ?? []);
            if (!files.length) return;
            e.preventDefault();
            addFiles(files);
          }}
          placeholder={
            disabled
              ? "This session is archived."
              : running
                ? plain ? plainPlaceholder(true) : composePlaceholder(true)
                : closed
                  ? "Write to reopen this session…"
                  : picks.length
                    ? "Say what to change about what you picked, or just send it."
                    : picked.length
                      ? "Say what to do with the files, or just send them."
                      : onDone
                        ? "Tell Hive which changes to make, or ask a follow-up…"
                        : composePlaceholder(false)
          }
          disabled={disabled}
          rows={1}
          className="min-h-9 max-h-48 resize-none border-0 bg-transparent px-2.5 py-2 text-sm shadow-none focus-visible:ring-0 dark:bg-transparent"
          aria-label="Message"
        />
        {mic.strip(disabled || !!busy)}
        {options && showOptions ? (
          <div
            id={"options-" + conversation.id}
            className="flex min-w-0 flex-wrap items-center gap-1.5 border-t px-1 pt-2"
          >
            {options}
          </div>
        ) : null}
        <div className="flex min-w-0 items-center gap-1.5">
          <input
            ref={fileInput}
            type="file"
            multiple
            className="sr-only"
            tabIndex={-1}
            aria-hidden
            onChange={(e) => {
              addFiles(e.target.files);
              e.target.value = "";
            }}
          />
          <Tooltip>
            <TooltipTrigger asChild>
              <Button
                type="button"
                size="icon"
                variant="ghost"
                onClick={() => fileInput.current?.click()}
                disabled={disabled || !!busy}
                aria-label="Attach files"
                className="shrink-0 text-muted-foreground hover:text-foreground"
              >
                <PaperclipIcon />
              </Button>
            </TooltipTrigger>
            <TooltipContent>
              Attach files (up to 8 MB each). You can also drop or paste them.
            </TooltipContent>
          </Tooltip>
          {mic.button(disabled || !!busy)}
          {options ? (
            <Button
              type="button"
              variant="ghost"
              size="sm"
              className="shrink-0 rounded-full text-muted-foreground hover:text-foreground"
              aria-expanded={showOptions}
              aria-controls={"options-" + conversation.id}
              onClick={() => setShowOptions((v) => !v)}
              title="Model, effort, auto-approve and lockdown for the next turn"
            >
              <SlidersHorizontalIcon aria-hidden />
              <span className="max-sm:sr-only">Options</span>
              {optionsChanged ? (
                <span className="tnum inline-flex h-4 min-w-4 items-center justify-center rounded-full bg-primary px-1 text-[11px] font-semibold text-primary-foreground">
                  {optionsChanged}
                </span>
              ) : null}
            </Button>
          ) : null}
          <div className="flex min-w-0 flex-1 flex-wrap items-center justify-end gap-1.5">
            {tools}
          </div>
          {running ? (
            <Tooltip>
              <TooltipTrigger asChild>
                <Button
                  type="button"
                  size="icon"
                  variant="outline"
                  onClick={() => void send("queue")}
                  disabled={!canSend}
                  aria-label={plain ? plainSend("later").label : QUEUE_LABEL}
                  className="shrink-0"
                >
                  {sending === "queue" ? (
                    <LoaderCircleIcon className="animate-spin" />
                  ) : (
                    <ListEndIcon />
                  )}
                </Button>
              </TooltipTrigger>
              <TooltipContent>{plain ? plainSend("later").title : QUEUE_TITLE}</TooltipContent>
            </Tooltip>
          ) : null}
          <Tooltip>
            <TooltipTrigger asChild>
              <Button
                type="submit"
                size="icon"
                disabled={!canSend}
                aria-label={running ? (plain ? plainSend("now").label : STEER_LABEL) : SEND_LABEL}
                className="shrink-0"
              >
                {sending && sending !== "queue" ? (
                  <LoaderCircleIcon className="animate-spin" />
                ) : running && !plain ? (
                  <ZapIcon />
                ) : (
                  <ArrowUpIcon />
                )}
              </Button>
            </TooltipTrigger>
            <TooltipContent className="max-w-72">
              {running ? (plain ? plainSend("now").title : STEER_TITLE) : SEND_TITLE}
              <span className="mt-1 block text-background/70">
                {plain ? plainKeysHint(running) : composeKeysHint(running)} Drop or paste files to attach them.
              </span>
            </TooltipContent>
          </Tooltip>
        </div>
      </div>
      {/* The keys and the drop hint live in the send button's tooltip and
          the box's placeholder; this line speaks only while it has news. */}
      {uploading || over ? (
        <p className="px-2 text-xs text-primary" role="status">
          {uploading
            ? "Uploading " + (busy.slice("upload ".length) || "…")
            : "Drop to attach"}
        </p>
      ) : null}
    </form>
  );
}

// ----- side panel: project, changes, artifacts ------------------------------

// The conversation's sub-conversations: the ones its agent started with the
// chat tool, or the owner here. Each opens on its own page; a new one takes
// the brief typed here and works in this conversation's workspace,
// reporting back into this transcript.
function SubConversations({
  d,
  busy,
  setBusy,
  pull,
}: {
  d: Loaded;
  busy: string;
  setBusy: (s: string) => void;
  pull: () => Promise<void>;
}) {
  const c = d.conversation;
  const router = useRouter();
  const now = useNow(15000);
  const [open, setOpen] = useState(false);
  const [title, setTitle] = useState("");
  const [text, setText] = useState("");
  const brief = useRef<HTMLTextAreaElement | null>(null);
  const mic = useDictation(brief, setText, c.id + open);
  const archived = c.status === "archived";
  const kids = d.children;
  if (!kids.length && archived) return null;

  const start = async () => {
    const brief = text.trim();
    if (!brief || busy || mic.active) return;
    setBusy("sub");
    try {
      const r = await writes.chatCreate({
        text: brief,
        title: title.trim(),
        parent: c.id,
      });
      toast.success(
        "Started " +
          (r.conversation.title || "the sub-session") +
          ". Its replies come back here.",
      );
      setText("");
      setTitle("");
      setOpen(false);
      invalidate("chat");
      void pull();
      router.replace(hrefs.conversations(r.conversation.id), { scroll: false });
    } catch (e) {
      fail(e, "Could not start a sub-session");
    } finally {
      setBusy("");
    }
  };

  return (
    <section className="grid min-w-0 gap-1.5" aria-label="Sub-sessions">
      <h3 className="flex items-center gap-1.5 px-1 text-xs font-semibold tracking-wide text-muted-foreground uppercase">
        <CornerDownRightIcon className="size-3" aria-hidden />
        Sub-sessions
        {kids.length ? (
          <span className="tnum font-normal">{kids.length}</span>
        ) : null}
        {!archived ? (
          <button
            type="button"
            className="ml-auto font-normal normal-case tracking-normal underline-offset-4 hover:text-foreground hover:underline"
            onClick={() => setOpen((v) => !v)}
            aria-expanded={open}
          >
            {open ? "Cancel" : "Start one"}
          </button>
        ) : null}
      </h3>
      {kids.length ? (
        <ul
          className="grid min-w-0 gap-px rounded-lg border bg-muted/20 py-1"
          role="list"
        >
          {kids.map((k) => {
            const km = moodOf(k);
            return (
              <li key={k.id} className="min-w-0">
                <Link
                  href={hrefs.conversations(k.id)}
                  className="flex w-full min-w-0 items-center gap-2 px-2.5 py-1.5 text-left text-xs transition-colors hover:bg-muted/50"
                  title={k.note || k.title}
                >
                  <span
                    className={cn(
                      "live-dot size-1.5 shrink-0 rounded-full",
                      km.dot,
                    )}
                    data-live={sessionState(k) === "working"}
                    aria-hidden
                  />
                  <span className="min-w-0 flex-1 truncate text-foreground">
                    {k.title || "Untitled"}
                  </span>
                  <span
                    className={cn("shrink-0 font-medium", TONE_TEXT[km.tone])}
                  >
                    {km.word}
                  </span>
                  <span className="shrink-0 tnum text-muted-foreground">
                    {relShort(k.last_at || k.created_at, now)}
                  </span>
                </Link>
              </li>
            );
          })}
        </ul>
      ) : !open && c.status !== "closed" ? (
        <p className="px-1 text-xs leading-relaxed text-muted-foreground">
          None yet. The agent starts one for a part of the work it wants watched
          on its own page; you can start one here too. Its replies come back
          into this session.
        </p>
      ) : null}
      {open ? (
        <form
          className="grid min-w-0 gap-1.5 px-0.5"
          onSubmit={(e) => {
            e.preventDefault();
            void start();
          }}
        >
          <Input
            value={title}
            onChange={(e) => setTitle(e.target.value)}
            placeholder="Title (optional)"
            aria-label="Sub-session title"
            maxLength={120}
            className="h-8"
          />
          <Textarea
            ref={brief}
            value={text}
            onChange={(e) => setText(e.target.value)}
            placeholder="What should it do? It works in this session's workspace and reports back here."
            aria-label="Sub-session brief"
            rows={3}
            className="min-h-16 text-[13px]"
          />
          {mic.strip(!!busy)}
          <div className="flex items-center gap-1.5">
            {mic.button(!!busy)}
            <Button
              type="submit"
              size="sm"
              disabled={!text.trim() || !!busy || mic.active}
              className="ml-auto"
            >
              {busy === "sub" ? (
                <LoaderCircleIcon className="animate-spin" />
              ) : (
                <MessageSquarePlusIcon />
              )}{" "}
              Start
            </Button>
          </div>
        </form>
      ) : null}
    </section>
  );
}

// What is open on the canvas, as the Changes and Artifacts lists see it:
// the file whose tab is in front, the whole diff, or the artifact.
function canvasView(ctl: CanvasControl, diff: ChatDiff): ChatView | null {
  const t = ctl.tabs.find((x) => x.id === ctl.active);
  if (!t) return null;
  if (t.kind === "diff") return { kind: "changes" };
  if (t.kind === "artifact") return { kind: "artifact", name: t.key };
  if (t.kind === "file") {
    const i = diff.files?.findIndex((f) => f.path === t.key) ?? -1;
    return i >= 0 ? { kind: "changes", file: i } : null;
  }
  return null;
}

function ChangesPanel({
  d,
  diff,
  ctl,
  busy,
  setBusy,
  apply,
}: {
  d: Loaded;
  diff: ChatDiff;
  ctl: CanvasControl;
  busy: string;
  setBusy: (s: string) => void;
  apply: (r: { conversation: Conversation }, sent?: SentMessage) => void;
}) {
  const c = d.conversation;
  const ch = d.changes;
  const archived = c.status === "archived";
  const view = canvasView(ctl, diff);
  const onView = (v: ChatView) => {
    if (v.kind === "artifact") return ctl.open("artifact", v.name);
    const path = v.file === undefined ? "" : diff.files?.[v.file]?.path || "";
    return path ? ctl.open("file", path) : ctl.open("diff");
  };

  const askToLand = async () => {
    if (!ch || busy) return;
    setBusy("land");
    try {
      const text =
        "Please propose this branch for review: commit what is left, run the project's check, then run `hive land --project " +
        ch.project +
        " --branch " +
        ch.branch +
        " --propose` (it pushes the branch and opens a pull request; the review lead reviews and merges it). Tell me the pull request url.";
      const sentAt = Date.now();
      const shows = sentShowsNow(d.live.status);
      apply(
        await writes.chatSend(c.id, text),
        shows ? sentMessage(text, [], sentAt) : undefined,
      );
      toast.success("Asked the agent to open a pull request for review.");
    } catch (e) {
      fail(e, "The request did not send");
    } finally {
      setBusy("");
    }
  };

  if (!ch)
    return (
      <p className="px-1 text-[13px] leading-relaxed text-muted-foreground">
        Changes appear once the session has a project and a branch.
      </p>
    );
  return (
    <>
      <div className="flex min-w-0 flex-wrap items-center gap-x-2 gap-y-1 px-1 text-xs text-muted-foreground">
        <code
          className="min-w-0 truncate rounded bg-muted px-1 py-px font-mono text-xs text-foreground"
          title={ch.branch}
        >
          {ch.branch}
        </code>
        <span>
          {ch.commits ? plural(ch.commits, "commit") : "no commits yet"}
        </span>
        {ch.dirty.length ? (
          <span className="font-medium text-you-ink">
            {plural(ch.dirty.length, "file")} not committed
          </span>
        ) : null}
      </div>
      {!ch.commits && !ch.dirty.length ? (
        <EmptyState
          icon={<GitBranchIcon className="size-[18px]" />}
          hint="The agent's edits and commits on its branch show up here, file by file; pick one to read it."
        >
          Nothing changed yet
        </EmptyState>
      ) : (
        <ChangeList diff={diff} view={view} onView={onView} />
      )}
      {(ch.commits || ch.dirty.length) && !archived ? (
        <div className="flex flex-wrap items-center gap-1.5">
          <ReviewAllButton
            active={view?.kind === "changes" && view.file === undefined}
            onClick={() => ctl.open("diff")}
          />
          {ch.commits ? (
            <Button
              type="button"
              size="sm"
              onClick={() => void askToLand()}
              disabled={!!busy}
              title={
                "Asks the agent to run hive land --project " +
                ch.project +
                " --branch " +
                ch.branch +
                " --propose: a pull request the review lead merges"
              }
            >
              {busy === "land" ? (
                <LoaderCircleIcon className="animate-spin" />
              ) : (
                <CheckIcon />
              )}{" "}
              Open PR for review
            </Button>
          ) : null}
        </div>
      ) : null}
    </>
  );
}

function ArtifactsPanel({
  d,
  ctl,
  pull,
}: {
  d: Loaded;
  ctl: CanvasControl;
  pull: () => Promise<void>;
}) {
  const t = ctl.tabs.find((x) => x.id === ctl.active);
  const view: ChatView | null =
    t?.kind === "artifact" ? { kind: "artifact", name: t.key } : null;
  return (
    <>
      {hasReportPage(d.artifacts) ? (
        <ReportLink
          href={chatArtifactHref(d.conversation.id, REPORT_PAGE)}
          tip={reportTip("session")}
          className="justify-self-start px-1 text-[13px]"
        />
      ) : null}
      {d.artifacts.length ? (
        <ArtifactList
          id={d.conversation.id}
          artifacts={d.artifacts}
          view={view}
          onView={(v) =>
            v.kind === "artifact"
              ? ctl.open("artifact", v.name)
              : ctl.open("diff")
          }
        />
      ) : (
        <EmptyState
          icon={<PaperclipIcon className="size-[18px]" />}
          hint="It knows the folder as $HIVE_ARTIFACTS."
        >
          Files the agent saves for you - screenshots, reports, pages - show up
          here.
        </EmptyState>
      )}
      <button
        type="button"
        onClick={() => void pull()}
        className="flex items-center gap-1 justify-self-start px-1 text-xs text-muted-foreground underline-offset-4 hover:underline"
      >
        <RefreshCwIcon className="size-3" /> Refresh
      </button>
    </>
  );
}

function ProjectPanel({
  d,
  projects,
  apply,
  busy,
  setBusy,
}: {
  d: Loaded;
  projects?: ProjectsPayload;
  apply: (r: { conversation: Conversation }) => void;
  busy: string;
  setBusy: (s: string) => void;
}) {
  const c = d.conversation;
  const [attachTo, setAttachTo] = useState("");
  const list = (projects?.projects ?? []).filter(
    (p) => p.status !== "inactive",
  );
  const archived = c.status === "archived";

  const attach = async () => {
    if (!attachTo || busy) return;
    setBusy("attach");
    try {
      const r = await writes.chatAttach(c.id, attachTo);
      apply({ conversation: r.conversation });
      toast.success(
        r.attached.created
          ? "Attached. The agent moves into " + attachTo + " after this turn."
          : "Attached to " + attachTo + ".",
      );
      setAttachTo("");
    } catch (e) {
      fail(e, "Could not attach the project");
    } finally {
      setBusy("");
    }
  };

  if (c.project) {
    return (
      <div className="grid gap-1.5 px-1 text-sm">
        <ProjectLink slug={c.project} />
        {c.branch ? (
          <span className="flex min-w-0 items-center gap-1.5 text-xs text-muted-foreground">
            <GitBranchIcon className="size-3.5 shrink-0" />{" "}
            <code className="truncate font-mono">{c.branch}</code>
          </span>
        ) : null}
        {c.cwd ? (
          <span
            className="truncate text-xs text-muted-foreground"
            title={c.cwd}
          >
            {c.cwd}
          </span>
        ) : null}
        <span className="text-xs text-muted-foreground">
          Model:{" "}
          <span className="text-foreground">
            {c.model || "provider default"}
          </span>
        </span>
      </div>
    );
  }
  return (
    <div className="grid gap-2 px-1">
      <p className="text-[13px] leading-relaxed text-muted-foreground">
        No project yet. The agent reads your projects and attaches one itself,
        or pick it here.
      </p>
      {!archived ? (
        <div className="flex min-w-0 gap-1.5">
          <Select value={attachTo || undefined} onValueChange={setAttachTo}>
            <SelectTrigger
              className="min-w-0 flex-1"
              aria-label="Project to attach"
            >
              <SelectValue placeholder="Pick a project" />
            </SelectTrigger>
            <SelectContent>
              {list.map((p) => (
                <SelectItem key={p.slug} value={p.slug}>
                  {projectLabel(p)}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
          <Button
            type="button"
            size="default"
            variant="outline"
            disabled={!attachTo || !!busy}
            onClick={() => void attach()}
          >
            {busy === "attach" ? (
              <LoaderCircleIcon className="animate-spin" />
            ) : (
              "Attach"
            )}
          </Button>
        </div>
      ) : null}
    </div>
  );
}
