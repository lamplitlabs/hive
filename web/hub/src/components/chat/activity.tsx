"use client";

// How a run's steps read in a session: what the agent said as text, its plan
// as a checklist, and each stretch of tool calls as one "Worked" line that
// opens to its rows. Moved out of chat.tsx so a background session
// (background.tsx) draws its steps the way a conversation does.

import {
  createContext,
  useContext,
  useMemo,
  useState,
  type ReactNode,
} from "react";
import {
  BotIcon,
  ChevronRightIcon,
  CircleAlertIcon,
  CircleCheckIcon,
  CircleDashedIcon,
  FilePenIcon,
  FileTextIcon,
  GlobeIcon,
  InfoIcon,
  ListIcon,
  MousePointerClickIcon,
  SearchIcon,
  StickyNoteIcon,
  Table2Icon,
  SquareTerminalIcon,
  TerminalIcon,
  WrenchIcon,
  type LucideIcon,
} from "lucide-react";
import { PlanList } from "@/components/chat/canvas";
import { browserStep } from "@/components/chat/browser-words";
import { computerStep } from "@/components/chat/computer-words";
import { terminalExit, terminalStep } from "@/components/chat/shell-state";
import {
  groupToolCalls,
  toolDuration,
  toolGroupLabel,
  toolIcon,
  type ToolIconName,
} from "@/components/chat/session-state";
import {
  plainCount,
  plainRows,
  type PlainIcon,
  type PlainRow,
} from "@/components/chat/work-steps";
import { STEP_ICON, STEP_LABEL, exitWords } from "@/components/harness/harness";
import { RanCommand } from "@/components/hive/copy";
import { Markdown } from "@/components/hive/markdown";
import { StatusIcon } from "@/components/hive/status-badge";
import type { HarnessStep } from "@/lib/api";
import { chatArtifactHref } from "@/lib/api";
import { num, plural, sentence, span } from "@/lib/format";
import {
  ACTION_KINDS,
  beatsOf,
  brief,
  countWords,
  groupNotes,
} from "@/lib/transcript";
import type { ActionItem } from "@/lib/transcript";
import { cn } from "@/lib/utils";

// The folds behind the transcript - ACTION_KINDS, beatsOf, groupNotes,
// thoughtSeconds, streamTail, brief, ActionItem and Beat - live in
// @/lib/transcript, plain TypeScript the node test suite imports directly.

// The session whose transcript is drawn: a computer step's screenshot is a
// file of that session's artifacts, and the rows sit too deep to be handed
// the id one prop at a time.
export const SessionIdContext = createContext("");

// Whether the steps read in plain words. A Code session shows every tool
// call as its own row, with its request, its output and how long it took.
// A Work session is for a person and their files, not for the machinery
// (work-steps.ts): a finished run folds to "6 steps" and opens to one short
// line of everyday words each, a running one shows nothing here - the line
// under the turn says what is going on - and the plan stands beside the
// transcript as the session's progress, not in it.
export const PlainStepsContext = createContext(false);

// A row's two parts: what the agent did in plain words (for a command, the
// description it gave the bash tool) and the exact request, dimmed after.
function actionWords(s: HarnessStep): { words: string; detail: string } {
  switch (s.kind) {
    case "computer": {
      const c = computerStep(s);
      return { words: c.label, detail: c.request };
    }
    // The session's shared browser: what the agent did on the page, then
    // the action as it wrote it (`click e12`).
    case "browser": {
      const b = browserStep(s);
      return { words: b.label, detail: b.request };
    }
    case "command":
      return {
        words: (s.title ?? "").trim() || "Ran a command",
        detail: s.command || firstLine(s.content),
      };
    // The shared terminal: what the agent did there in plain words (its own
    // sentence when it gave one), then what it typed or the key it pressed.
    case "terminal": {
      const t = terminalStep(s.command || s.content);
      return { words: (s.title ?? "").trim() || t.words, detail: t.subject };
    }
    case "subagent":
      return {
        words: STEP_LABEL.subagent,
        detail: [s.command, firstLine(s.content)].filter(Boolean).join(": "),
      };
    case "exit":
      return {
        words:
          s.content === "submitted"
            ? "The helper reported back."
            : "The helper stopped: " + (s.content || "unknown") + ".",
        detail: "",
      };
    case "note":
      return { words: firstLine(sentence(s.content)), detail: "" };
    case "error":
      return { words: "Something went wrong", detail: firstLine(s.content) };
    default:
      return {
        words: STEP_LABEL[s.kind] ?? s.kind,
        detail: firstLine(s.content) || s.command,
      };
  }
}

function firstLine(t: string): string {
  return (t || "").split("\n").find((l) => l.trim()) ?? "";
}

export function Activity({
  steps,
  live = false,
}: {
  steps: HarnessStep[];
  live?: boolean;
}) {
  const plain = useContext(PlainStepsContext);
  // In plain words the plan shows beside the transcript, so it does not cut
  // a run of steps in two either: the steps around it fold as one.
  const beats = useMemo(
    () => beatsOf(plain ? steps.filter((s) => s.kind !== "plan") : steps),
    [steps, plain],
  );
  if (!beats.length) return null;
  return (
    <div className="grid min-w-0 gap-3">
      {beats.map((b, i) => {
        const last = i === beats.length - 1;
        if (b.kind === "said") {
          return (
            <div
              key={b.step.n}
              className="min-w-0 max-w-[72ch] text-sm leading-relaxed text-foreground"
            >
              <Markdown
                source={b.step.content}
                className="[&_pre]:whitespace-pre-wrap"
              />
            </div>
          );
        }
        if (b.kind === "plan") return <PlanList key={b.step.n} step={b.step} />;
        if (plain)
          return live && last ? null : (
            <PlainRun key={"a" + b.items[0].step.n} items={b.items} />
          );
        return (
          <ActionRun
            key={"a" + b.items[0].step.n}
            items={b.items}
            running={live && last}
          />
        );
      })}
    </div>
  );
}

// ----- a Work session's steps ---------------------------------------------------

const PLAIN_ICON: Record<PlainIcon, LucideIcon> = {
  file: FileTextIcon,
  pen: FilePenIcon,
  search: SearchIcon,
  globe: GlobeIcon,
  table: Table2Icon,
  step: CircleCheckIcon,
  helper: BotIcon,
  pointer: MousePointerClickIcon,
  note: StickyNoteIcon,
  alert: CircleAlertIcon,
};

// A finished run of steps the way a Work session shows it (work-steps.ts):
// one pill, "6 steps", that opens to one short line each in everyday words
// - no tool id, no command line, no timing and nothing more to unfold.
function PlainRun({ items }: { items: ActionItem[] }) {
  const rows = useMemo(() => plainRows(items), [items]);
  if (!rows.length) return null;
  return (
    <details className="group/work min-w-0" data-testid="plain-steps">
      <summary className="flex w-fit min-h-8 max-w-full cursor-pointer list-none items-center gap-2 rounded-full border border-border/70 bg-muted/40 px-3 text-[13px] leading-snug text-muted-foreground select-none hover:bg-muted hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring [&::-webkit-details-marker]:hidden">
        <ListIcon className="size-3.5 shrink-0" aria-hidden />
        <span className="min-w-0 truncate">{plainCount(rows.length)}</span>
        <ChevronRightIcon
          className="size-3.5 shrink-0 transition-transform duration-150 group-open/work:rotate-90 motion-reduce:transition-none"
          aria-hidden
        />
      </summary>
      <ol
        className="mt-1.5 grid min-w-0 border-l border-border/70 pl-2"
        role="list"
      >
        {rows.map((r) => (
          <PlainRowLine key={r.n} row={r} />
        ))}
      </ol>
    </details>
  );
}

function PlainRowLine({ row: r }: { row: PlainRow }) {
  const Icon = PLAIN_ICON[r.failed ? "alert" : r.icon];
  return (
    <li className="flex min-h-8 min-w-0 items-center gap-2.5 px-1.5 text-[13px] leading-snug">
      <Icon
        className={cn(
          "size-4 shrink-0",
          r.failed ? "text-warn" : "text-muted-foreground",
        )}
        aria-hidden
      />
      <span className="flex min-w-0 items-baseline gap-1.5">
        <span className="min-w-0 truncate text-foreground/90">{r.words}</span>
        {r.subject ? (
          <span className="min-w-0 shrink truncate text-muted-foreground">
            {r.subject}
          </span>
        ) : null}
        {r.failed && r.icon !== "alert" ? (
          <span className="shrink-0 text-xs text-warn">did not work</span>
        ) : null}
      </span>
    </li>
  );
}

const SHOW_LAST = 8;

function NoteFold({ items }: { items: ActionItem[] }) {
  const depth = Math.min(items[0].step.depth ?? 0, 3);
  const first = actionWords(items[0].step).words;
  return (
    <li
      className="min-w-0"
      style={depth ? { marginLeft: depth * 20 } : undefined}
    >
      <details className="group/notes min-w-0">
        <summary className="flex min-w-0 cursor-pointer list-none items-center gap-2.5 rounded-md px-1.5 py-1 text-[13px] leading-snug text-muted-foreground select-none hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring [&::-webkit-details-marker]:hidden">
          <InfoIcon
            className="size-3.5 shrink-0 text-muted-foreground/70"
            aria-hidden
          />
          <span className="shrink-0">
            {plural(items.length, "note")} from Hive
          </span>
          <span
            className="min-w-0 flex-1 truncate text-muted-foreground/60 group-open/notes:hidden"
            title={first}
          >
            {first}
          </span>
        </summary>
        <ol className="grid min-w-0" role="list">
          {items.map((it) => (
            <ActionRow
              key={it.step.n + ":" + (it.step.depth ?? 0)}
              item={it}
              running={false}
            />
          ))}
        </ol>
      </details>
    </li>
  );
}

// A run of tool calls. Once it is over it folds to one line - "Worked ·
// 3 edits, 2 commands" - so a finished turn reads as what the agent said,
// with its work one click away; while it runs it stays open, newest rows
// in view.
function ActionRun({
  items,
  running,
}: {
  items: ActionItem[];
  running: boolean;
}) {
  if (running) return <ActionRunRows items={items} running />;
  return (
    <details className="group/work min-w-0">
      <summary className="flex w-fit min-h-8 max-w-full cursor-pointer list-none items-center gap-2 rounded-full border border-border/70 bg-muted/40 px-3 text-[13px] leading-snug text-muted-foreground select-none hover:bg-muted hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring [&::-webkit-details-marker]:hidden">
        <WrenchIcon className="size-3.5 shrink-0" aria-hidden />
        <span className="min-w-0 truncate">Worked · {countWords(items)}</span>
        <ChevronRightIcon
          className="size-3.5 shrink-0 transition-transform duration-150 group-open/work:rotate-90 motion-reduce:transition-none"
          aria-hidden
        />
      </summary>
      <div className="mt-1.5 min-w-0 border-l border-border/70 pl-2">
        <ActionRunRows items={items} running={false} />
      </div>
    </details>
  );
}

// The rows of a run: a long run folds its earlier rows under one line
// rather than filling the screen. Inside, two or more plain tool calls in
// a row fold under one "N tool calls · Xs" row (groupToolCalls); the run's
// tail stays open while it is running.
function ActionRunRows({
  items,
  running,
}: {
  items: ActionItem[];
  running: boolean;
}) {
  const rows = (list: ActionItem[], tailRunning: boolean) => {
    const groups = groupNotes(list);
    const row = (g: (typeof groups)[number], i: number) =>
      Array.isArray(g) ? (
        <NoteFold key={"notes" + g[0].step.n} items={g} />
      ) : (
        <ActionRow
          key={g.step.n + ":" + (g.step.depth ?? 0)}
          item={g}
          running={
            tailRunning &&
            i === groups.length - 1 &&
            ACTION_KINDS.has(g.step.kind) &&
            // A computer or browser step is written once the action is over
            // and holds its own result: there is no observation to wait for.
            g.step.kind !== "computer" &&
            g.step.kind !== "browser" &&
            !g.result
          }
        />
      );
    // Each entry carries its group and index; a note fold is never a tool
    // call (its first step is a note), so it always stands alone.
    const folded = groupToolCalls(
      groups.map((g, i) => {
        const one = Array.isArray(g) ? g[0] : g;
        return { g, i, step: one.step, result: one.result, thought: one.thought };
      }),
    );
    return (
      <ol className="grid min-w-0" role="list">
        {folded.map((f) =>
          f.kind === "one" ? (
            row(f.item.g, f.item.i)
          ) : (
            <ToolCallGroup
              key={"calls" + f.items[0].step.n}
              n={f.items.length}
              ms={f.ms}
              open={tailRunning && f.items[f.items.length - 1].i === groups.length - 1}
            >
              {f.items.map((e) => row(e.g, e.i))}
            </ToolCallGroup>
          ),
        )}
      </ol>
    );
  };
  if (items.length <= SHOW_LAST) return rows(items, running);
  const earlier = items.slice(0, items.length - SHOW_LAST);
  return (
    <div className="grid min-w-0">
      <details className="group/more min-w-0">
        <summary className="flex w-fit min-h-8 cursor-pointer list-none items-center gap-2.5 rounded-md px-1.5 text-[13px] leading-snug text-muted-foreground select-none hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring [&::-webkit-details-marker]:hidden">
          <ChevronRightIcon
            className="size-4 shrink-0 transition-transform duration-150 group-open/more:rotate-90 motion-reduce:transition-none"
            aria-hidden
          />
          {plural(earlier.length, "earlier step")} - {countWords(earlier)}
        </summary>
        {rows(earlier, false)}
      </details>
      {rows(items.slice(-SHOW_LAST), running)}
    </div>
  );
}

// "3 tool calls · 4.2s": consecutive tool calls under one 32 px row that
// unfolds to the list. Open while the run is live so the newest call shows.
function ToolCallGroup({
  n,
  ms,
  open: open0,
  children,
}: {
  n: number;
  ms: number;
  open: boolean;
  children: ReactNode;
}) {
  const [open] = useState(open0);
  return (
    <li className="min-w-0">
      <details className="group/calls min-w-0" open={open || undefined}>
        <summary className="flex min-h-8 min-w-0 cursor-pointer list-none items-center gap-2.5 rounded-md px-1.5 text-[13px] leading-snug text-muted-foreground select-none hover:bg-muted/50 hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring [&::-webkit-details-marker]:hidden">
          <WrenchIcon className="size-4 shrink-0" aria-hidden />
          <span className="min-w-0 truncate tnum">{toolGroupLabel(n, ms)}</span>
          <ChevronRightIcon
            className="ml-auto size-4 shrink-0 transition-transform duration-150 group-open/calls:rotate-90 motion-reduce:transition-none"
            aria-hidden
          />
        </summary>
        <ol className="grid min-w-0 border-l border-border/70 pl-1.5" role="list">
          {children}
        </ol>
      </details>
    </li>
  );
}

const OUTPUT_LINES = 60;

// The lucide icon behind a tool call row's icon name (session-state.ts
// decides the name; a step's kind maps straight onto a tool).
const TOOL_ICON: Record<ToolIconName, LucideIcon> = {
  Terminal: TerminalIcon,
  SquareTerminal: SquareTerminalIcon,
  FilePen: FilePenIcon,
  FileText: FileTextIcon,
  Globe: GlobeIcon,
  Search: SearchIcon,
  Bot: BotIcon,
  MousePointerClick: MousePointerClickIcon,
  Wrench: WrenchIcon,
};

// One line of the transcript, the way the Copilot app lists a tool call: a
// 32 px row with the tool's icon, what the agent did in plain words, the
// exact request in mono after it, how long it took at the right and a
// chevron. A click (or Enter) folds the request and its output open.
function ActionRow({ item, running }: { item: ActionItem; running: boolean }) {
  const sessionId = useContext(SessionIdContext);
  const { step: s, result } = item;
  const depth = Math.min(s.depth ?? 0, 3);
  const indent = depth ? { marginLeft: depth * 20 } : undefined;
  if (item.thought) {
    return (
      <li
        className="flex min-h-8 min-w-0 items-center gap-2.5 px-1.5 text-[13px] leading-snug text-muted-foreground"
        style={indent}
      >
        <CircleDashedIcon
          className="size-4 shrink-0 text-muted-foreground/70"
          aria-hidden
        />
        <span>Thought for {brief(item.thought)}</span>
      </li>
    );
  }
  const quiet = !ACTION_KINDS.has(s.kind);
  const Icon =
    s.kind === "exit"
      ? CircleCheckIcon
      : quiet
        ? (STEP_ICON[s.kind] ?? InfoIcon)
        : TOOL_ICON[toolIcon(s.kind)];
  const { words, detail } = actionWords(s);
  // A terminal step's exit says whether the call was refused, never how the
  // program typed there ended: a live shell does not tell.
  const exit = !result ? null : s.kind === "terminal" ? terminalExit(result.exit_code) : exitWords(result.exit_code);
  const outLines = result?.content ? result.content.split("\n") : [];
  // A computer step (ADR-048) and a step in the session's shared browser
  // hold their request, their result and, for a
  // screenshot, the picture's file name in the session's artifacts.
  const own = s.kind === "computer" ? computerStep(s) : s.kind === "browser" ? browserStep(s) : null;
  const shot =
    own?.image && sessionId
      ? chatArtifactHref(sessionId, own.image)
      : "";
  const bad = !!exit?.bad || s.kind === "error" || !!own?.bad;
  const took = quiet ? "" : toolDuration(result?.duration_ms || s.duration_ms);
  const foldable = !quiet || (s.content || "").trim().length > words.length;
  const head = (
    <>
      <Icon
        className={cn(
          "size-4 shrink-0",
          bad
            ? "text-status-failed"
            : quiet
              ? "text-muted-foreground/70"
              : "text-muted-foreground",
        )}
        aria-hidden
      />
      <span
        className={cn(
          "min-w-0 truncate",
          quiet ? "text-muted-foreground" : "text-foreground",
        )}
        title={words}
      >
        {words}
      </span>
      {detail ? (
        <span
          className="min-w-0 flex-1 truncate font-mono text-xs text-muted-foreground/70"
          title={detail}
        >
          {detail}
        </span>
      ) : null}
      {running ? (
        <StatusIcon status="running" className="ml-auto size-3.5" />
      ) : bad ? (
        <span
          className="ml-auto flex shrink-0 items-center gap-1 text-xs text-status-failed"
          title={
            own
              ? own.result
              : result
                ? exitWords(result.exit_code)?.text
                : undefined
          }
        >
          <CircleAlertIcon className="size-3.5" aria-hidden />{" "}
          {own ? "Not done" : "Failed"}
        </span>
      ) : took ? (
        <span className="ml-auto shrink-0 text-xs text-muted-foreground tnum">
          {took}
        </span>
      ) : null}
      {foldable ? (
        <ChevronRightIcon
          className={cn(
            "size-4 shrink-0 text-muted-foreground transition-transform duration-150 group-open/row:rotate-90 motion-reduce:transition-none",
            !running && !bad && !took && "ml-auto",
          )}
          aria-hidden
        />
      ) : null}
    </>
  );
  if (!foldable) {
    return (
      <li
        className="flex min-h-8 min-w-0 items-center gap-2.5 px-1.5 text-[13px] leading-snug"
        style={indent}
      >
        {head}
      </li>
    );
  }
  return (
    <li className="min-w-0" style={indent}>
      <details className="group/row min-w-0">
        <summary className="flex min-h-8 min-w-0 cursor-pointer list-none items-center gap-2.5 rounded-md px-1.5 text-[13px] leading-snug select-none hover:bg-muted/50 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring [&::-webkit-details-marker]:hidden">
          {head}
        </summary>
        <div className="mt-1 mb-2 ml-6 grid min-w-0 gap-1.5">
          {own ? (
            <>
              <pre className="min-w-0 rounded-lg border bg-muted/30 px-3 py-2 font-mono text-xs leading-relaxed whitespace-pre-wrap text-foreground/90 anywhere">
                {own.request}
              </pre>
              {own.result ? (
                <pre
                  className={cn(
                    "max-h-72 min-w-0 overflow-auto rounded-lg border bg-background/60 px-3 py-2 font-mono text-xs leading-relaxed whitespace-pre-wrap anywhere",
                    own.bad ? "text-status-failed" : "text-foreground/80",
                  )}
                >
                  {own.result}
                </pre>
              ) : null}
            </>
          ) : s.kind === "command" ? (
            <RanCommand command={s.command} />
          ) : (s.content || s.command) && !quiet ? (
            <pre className="min-w-0 rounded-lg border bg-muted/30 px-3 py-2 font-mono text-xs leading-relaxed whitespace-pre-wrap text-foreground/90 anywhere">
              {s.content || s.command}
            </pre>
          ) : quiet ? (
            <p className="min-w-0 text-[13px] leading-relaxed whitespace-pre-wrap text-muted-foreground anywhere">
              {s.content}
            </p>
          ) : null}
          {result ? (
            <pre className="max-h-72 min-w-0 overflow-auto rounded-lg border bg-background/60 px-3 py-2 font-mono text-xs leading-relaxed whitespace-pre-wrap text-foreground/80 anywhere">
              {outLines.length
                ? outLines.slice(0, OUTPUT_LINES).join("\n")
                : "(no output)"}
              {outLines.length > OUTPUT_LINES
                ? "\n… " +
                  num(outLines.length - OUTPUT_LINES) +
                  " more lines (the Runs page has them all)"
                : ""}
            </pre>
          ) : null}
          {result && (exit || result.duration_ms >= 1000) ? (
            <p className="text-xs text-muted-foreground tnum">
              {[
                exit?.text,
                result.duration_ms >= 1000
                  ? span(result.duration_ms / 1000)
                  : "",
              ]
                .filter(Boolean)
                .join(" · ")}
            </p>
          ) : null}
        </div>
      </details>
      {shot && own ? (
        // What the agent saw stays in view without unfolding the row; a
        // click opens the full picture in a new tab, like an attachment.
        <a
          href={shot}
          target="_blank"
          rel="noreferrer"
          className="mt-1 mb-2 ml-6 block w-fit overflow-hidden rounded-lg border border-border transition-colors hover:border-foreground/40 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
          title={"Open " + own.image}
        >
          {/* plain img: the hub serves the file itself, no next/image loader involved */}
          {/* eslint-disable-next-line @next/next/no-img-element */}
          <img
            src={shot}
            alt={"Screenshot " + own.image}
            loading="lazy"
            className="h-28 w-auto max-w-56 object-cover"
          />
        </a>
      ) : null}
    </li>
  );
}

// Three dots that breathe, for "the agent is thinking".
export function TypingDots({ className }: { className?: string }) {
  return (
    <span
      className={cn("inline-flex items-center gap-0.5", className)}
      aria-hidden
    >
      <span className="typing-dot size-1.5 rounded-full bg-current" />
      <span className="typing-dot size-1.5 rounded-full bg-current" />
      <span className="typing-dot size-1.5 rounded-full bg-current" />
    </span>
  );
}

export function lastStepWords(s: HarnessStep): string {
  switch (s.kind) {
    case "command":
      return "Running: " + ((s.title ?? "").trim() || s.command || s.content);
    case "observation":
      return "Reading the result…";
    case "plan":
      return "Planning: " + ((s.content || "").split("\n")[0] || "");
    case "subagent":
      return "Asked a helper: " + (s.command || s.content);
    case "computer":
      return "Using the computer: " + (s.command || s.content);
    case "browser": {
      const b = browserStep(s);
      return b.subject ? b.label + ": " + b.subject : b.label;
    }
    case "terminal": {
      const t = terminalStep(s.command || s.content);
      return t.subject ? t.words + ": " + t.subject : t.words;
    }
    case "assistant":
      return "Thinking…";
    case "note":
      return s.content;
    default:
      return (s.kind + ": " + (s.command || s.content)).slice(0, 160);
  }
}
