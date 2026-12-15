"use client";

// From Ask into work. Ask answers and changes nothing; when an answer shows
// there is something to do, the strip over the question box starts a session
// or gives a task that begins with the Ask conversation. The form takes the
// box's place while it is open, so there is one thing to type into. The
// words, and the block the conversation travels in, are in lib/ask.ts.

import { useRouter } from "next/navigation";
import { useState } from "react";
import { BotMessageSquareIcon, ChevronRightIcon, ListPlusIcon, Loader2Icon, MessageSquarePlusIcon, MessagesSquareIcon, SparklesIcon } from "lucide-react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { Textarea } from "@/components/ui/textarea";
import { taskTitleOf } from "@/components/chat/task-groups";
import { ProjectAvatar } from "@/components/hive/avatar";
import { showApiError } from "@/components/hive/confirm";
import { Markdown } from "@/components/hive/markdown";
import { projectLabel, writes } from "@/lib/api";
import { ASK_STRIP, ASK_WORK, type AskMessage, type AskWork, askAnswers, askWorkLine, askWorkMissing, withAskContext } from "@/lib/ask";
import { hrefs } from "@/lib/nav";
import { invalidate } from "@/lib/use-api";

export interface AskWorkProject {
  slug: string;
  name?: string | null;
}

// A session may start with no project named: its agent picks one.
const AGENT_DECIDES = "__decide__";

// The two ways on, over the question box once Ask has answered.
export function AskWorkStrip({ onPick, disabled }: { onPick: (kind: AskWork) => void; disabled?: boolean }) {
  return (
    <div className="mb-2 flex flex-wrap items-center gap-1.5 text-[13px] text-muted-foreground" data-testid="ask-work-strip">
      <span className="mr-auto">{ASK_STRIP}</span>
      {/* The two buttons stay side by side: on a phone they take the line under the words together. */}
      <span className="flex items-center gap-1.5">
        <Button type="button" size="sm" variant="outline" disabled={disabled} onClick={() => onPick("session")}>
          <MessageSquarePlusIcon /> {ASK_WORK.session.open}
        </Button>
        <Button type="button" size="sm" variant="outline" disabled={disabled} onClick={() => onPick("task")}>
          <ListPlusIcon /> {ASK_WORK.task.open}
        </Button>
      </span>
    </div>
  );
}

export function AskWorkForm({
  kind,
  messages,
  scope,
  project,
  projects,
  signedOut,
  initial,
  onClose,
  onStarted,
}: {
  kind: AskWork;
  messages: AskMessage[];
  // What Ask was asked about, in words ("all projects", a project's name).
  scope: string;
  // The project Ask was asked about, when work can start in it; else "".
  project: string;
  projects: AskWorkProject[];
  signedOut: boolean;
  // What was typed in the question box already: it becomes the first words.
  initial: string;
  onClose: () => void;
  // The work started: the panel closes and the page goes to it.
  onStarted: () => void;
}) {
  const router = useRouter();
  const w = ASK_WORK[kind];
  const [text, setText] = useState(initial);
  const [slug, setSlug] = useState(project || (kind === "session" ? AGENT_DECIDES : ""));
  const [busy, setBusy] = useState(false);
  const chosen = slug === AGENT_DECIDES ? "" : slug;
  const name = taskTitleOf(text);
  const missing = signedOut ? "No model is signed in. Sign in on the Runs page first: an agent needs one to think with." : askWorkMissing(kind, text, chosen, name);
  const Icon = kind === "session" ? MessageSquarePlusIcon : ListPlusIcon;

  const start = async () => {
    if (missing || busy) return;
    setBusy(true);
    const body = withAskContext(text, messages, scope);
    try {
      if (kind === "task") {
        const r = await writes.newTask({ project: chosen, title: name, brief: body, priority: 10 });
        toast.success("Task given. The " + chosen + " lead agent is starting on it now and replies in its chat.", { description: r.task.id });
        invalidate((p) => p.startsWith("chat") || p.startsWith("tasks") || p.startsWith("events") || p.startsWith("projects/"));
        onStarted();
        router.push(hrefs.task(r.task.id));
      } else {
        const r = await writes.chatCreate({ text: body, project: chosen });
        toast.success("Session started.", { description: r.conversation.title || undefined });
        invalidate("chat");
        onStarted();
        router.push(hrefs.conversations(r.conversation.id));
      }
    } catch (e) {
      showApiError(e, w.failed);
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="grid gap-2" data-testid="ask-work-form" data-kind={kind}>
      <p className="flex items-center gap-2 text-[13px] font-medium">
        <Icon className="size-4 text-primary" aria-hidden />
        {w.open}
      </p>
      <Textarea
        value={text}
        onChange={(e) => setText(e.target.value)}
        onKeyDown={(e) => {
          if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) {
            e.preventDefault();
            void start();
          }
        }}
        rows={3}
        placeholder={w.ask}
        aria-label={w.ask}
        className="max-h-40 min-h-16 resize-none text-sm"
        disabled={busy}
        autoFocus
      />
      <p className="flex items-start gap-1.5 text-xs leading-relaxed text-muted-foreground">
        <MessagesSquareIcon className="mt-0.5 size-3.5 shrink-0" aria-hidden />
        <span className="min-w-0">{askWorkLine(kind, askAnswers(messages))}</span>
      </p>
      <div className="flex flex-wrap items-center gap-1.5">
        <Select value={slug} onValueChange={(v) => v && setSlug(v)} disabled={busy}>
          <SelectTrigger size="sm" className="w-auto min-w-36 max-w-56" aria-label="Project">
            <SelectValue placeholder="Pick a project" />
          </SelectTrigger>
          <SelectContent>
            {kind === "session" ? (
              <SelectItem value={AGENT_DECIDES}>
                <SparklesIcon className="size-4 text-primary" aria-hidden /> Let the agent decide
              </SelectItem>
            ) : null}
            {projects.map((p) => (
              <SelectItem key={p.slug} value={p.slug}>
                <ProjectAvatar slug={p.slug} name={p.name ?? undefined} size={20} />
                <span className="truncate">{projectLabel(p)}</span>
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
        <span className="ml-auto flex items-center gap-1.5">
          <Button type="button" size="sm" variant="ghost" onClick={onClose} disabled={busy}>
            Cancel
          </Button>
          <Button type="button" size="sm" onClick={() => void start()} disabled={!!missing || busy} data-testid="ask-work-go">
            {busy ? <Loader2Icon className="animate-spin" /> : null}
            {w.go}
          </Button>
        </span>
      </div>
      {missing ? (
        <p aria-live="polite" className="text-xs leading-relaxed text-muted-foreground">
          {missing}
        </p>
      ) : null}
    </div>
  );
}

// In a session's transcript: the Ask conversation a first message carried,
// folded under the owner's own words (lib/ask.ts `splitAskContext`).
export function AskCarried({ ask, answers }: { ask: string; answers: number }) {
  if (!ask) return null;
  return (
    <details className="group/ask min-w-0" data-testid="ask-carried">
      <summary className="flex min-w-0 cursor-pointer list-none items-center gap-1.5 text-xs text-muted-foreground select-none hover:text-foreground [&::-webkit-details-marker]:hidden">
        <BotMessageSquareIcon className="size-3.5 shrink-0 text-primary" aria-hidden />
        <span className="min-w-0 truncate">
          From Ask{answers ? " · " + answers + (answers === 1 ? " answer" : " answers") : ""}
        </span>
        <ChevronRightIcon className="size-3 shrink-0 transition-transform group-open/ask:rotate-90 motion-reduce:transition-none" aria-hidden />
      </summary>
      <Markdown source={ask} className="mt-2 border-t border-border/70 pt-2 text-[13px]" />
    </details>
  );
}
