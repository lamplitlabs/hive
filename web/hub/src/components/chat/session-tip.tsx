"use client";

// The one-time explainer under the new-session box: three short points in
// one muted card, gone for good once dismissed (session-state.ts keeps the
// flag). Code and Work each have their own words and their own flag, so an
// owner who dismissed one still meets the other once.

import { useSyncExternalStore } from "react";
import {
  FolderOpenIcon,
  GitBranchIcon,
  ListChecksIcon,
  PlugIcon,
  ShieldCheckIcon,
  Undo2Icon,
  XIcon,
  type LucideIcon,
} from "lucide-react";
import { Button } from "@/components/ui/button";
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from "@/components/ui/tooltip";
import {
  TIP_KEY,
  WORK_TIP_KEY,
  dismissTip,
  tipDismissed,
} from "@/components/chat/session-state";
import { WORK_TIP } from "@/lib/work";

const NEW_SESSION_TIP: { icon: LucideIcon; title: string; body: string }[] = [
  {
    icon: GitBranchIcon,
    title: "Its own branch",
    body: "Each session works in a worktree on hive/chat-… so your checkout stays clean. Land it when you like.",
  },
  {
    icon: ShieldCheckIcon,
    title: "Asks when it must",
    body: "Questions and risky commands pause the agent until you answer here. Answer from your phone, too.",
  },
  {
    icon: ListChecksIcon,
    title: "Hands work on in view",
    body: "Big work fans out: the agent starts sub-sessions, or the project's team takes it as steps. Each shows under its session in the list, open to watch or steer.",
  },
];

const WORK_TIP_ICON: Record<string, LucideIcon> = {
  folder: FolderOpenIcon,
  undo: Undo2Icon,
  tools: PlugIcon,
};
const WORK_SESSION_TIP = WORK_TIP.map((t) => ({
  icon: WORK_TIP_ICON[t.icon] ?? FolderOpenIcon,
  title: t.title,
  body: t.body,
}));

// The dismissal is read as an external store: the static export renders
// it hidden (no window), the browser shows it until dismissTip ran here
// or in another tab (the storage event).
const tipListeners = new Set<() => void>();
function subscribeTip(cb: () => void) {
  tipListeners.add(cb);
  window.addEventListener("storage", cb);
  return () => {
    tipListeners.delete(cb);
    window.removeEventListener("storage", cb);
  };
}
function dismissTipHere(key: string) {
  dismissTip(undefined, key);
  for (const cb of tipListeners) cb();
}

export function NewSessionTip({ work = false }: { work?: boolean }) {
  const key = work ? WORK_TIP_KEY : TIP_KEY;
  const dismissed = useSyncExternalStore(
    subscribeTip,
    () => tipDismissed(undefined, key),
    () => true,
  );
  if (dismissed) return null;
  return (
    <aside
      className="enter relative grid gap-3 rounded-lg border bg-muted/50 px-4 py-3 pr-12 sm:grid-cols-3"
      aria-label={work ? "How Work sessions work" : "How sessions work"}
      data-testid="new-session-tip"
    >
      {(work ? WORK_SESSION_TIP : NEW_SESSION_TIP).map((f) => (
        <div key={f.title} className="grid gap-1">
          <span className="flex items-center gap-2 text-sm font-medium text-foreground">
            <f.icon className="size-4 text-muted-foreground" aria-hidden />{" "}
            {f.title}
          </span>
          <p className="text-[13px] leading-relaxed text-muted-foreground">
            {f.body}
          </p>
        </div>
      ))}
      <Tooltip>
        <TooltipTrigger asChild>
          <Button
            type="button"
            variant="ghost"
            size="icon-sm"
            className="absolute top-2 right-2 text-muted-foreground"
            aria-label="Dismiss tip"
            onClick={() => dismissTipHere(key)}
          >
            <XIcon />
          </Button>
        </TooltipTrigger>
        <TooltipContent>Dismiss tip</TooltipContent>
      </Tooltip>
    </aside>
  );
}
