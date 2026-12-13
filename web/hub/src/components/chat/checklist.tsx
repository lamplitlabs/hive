"use client";

// The plan as a checklist two work through: each line says whose it is (a
// marigold "You" on the owner's, a quiet "Agent" on the others), and the
// owner's line that waits has a real checkbox - ticking it is the same as
// the card's "Done - carry on". Drawn wherever a plan with a step of the
// owner's shows: the workbench over the shell, the Plan tab, the transcript,
// a Work session's side, the Runs page. A plan with no step of the owner's
// keeps the look it always had (PlanList, PlanCard). The rules are
// shell-state.ts.

import { createContext, useContext, useState } from "react";
import { CircleCheckIcon, CircleIcon, LoaderCircleIcon, SquareIcon } from "lucide-react";
import { stepLine, type PlanItem, type PlanWho } from "@/components/chat/shell-state";
import { cn } from "@/lib/utils";

// What a checklist needs to know of the session it is drawn in: which plan
// step is the newest (only its lines are live; older ones in the transcript
// are how the plan stood then), the step that waits for the owner when one
// does, and what "done" does. Absent outside a session (the Runs page).
export interface StepWait {
  /** The `n` of the newest plan step, null without a plan. */
  plan: number | null;
  /** The step that waits for the owner, as its card words it; null when none does. */
  step: string | null;
  busy: boolean;
  done: () => void;
}
export const StepWaitContext = createContext<StepWait | null>(null);

export function Who({ who }: { who: PlanWho }) {
  return who === "you" ? (
    // Marigold is a light fill in both themes: its words are dark on it.
    <span className="shrink-0 rounded-full bg-you px-2 py-px text-[11px] font-semibold text-[oklch(0.3_0.06_60)]">You</span>
  ) : (
    <span className="shrink-0 rounded-full border bg-background px-2 py-px text-[11px] text-muted-foreground">Agent</span>
  );
}

export function Checklist({
  items,
  plan = null,
  className,
}: {
  items: readonly PlanItem[];
  /** The `n` of the plan step these lines are of; the newest one gets the checkbox. */
  plan?: number | null;
  className?: string;
}) {
  const wait = useContext(StepWaitContext);
  // The box shows its tick while the answer is on its way; a write that
  // failed leaves it empty again.
  const [ticked, setTicked] = useState(false);
  // Whether these lines are the plan as it stands in the session on screen
  // (not an earlier one, and not a run read on its own page).
  const current = !!wait && wait.plan === plan;
  // The line the waiting card is about.
  const waits = wait && wait.step !== null && current ? stepLine(items, wait.step) : -1;
  return (
    <ol className={cn("grid min-w-0 gap-0.5 text-[13px] leading-snug", className)} aria-label="Checklist">
      {items.map((it, i) => {
        const yours = it.who === "you" && it.status !== "done";
        const ticks = i === waits;
        // Marigold for the line that waits for the owner now, and for no other.
        const now = ticks || (yours && current && it.status === "doing");
        return (
          <li
            key={i}
            className={cn(
              "flex min-w-0 items-start gap-2 rounded-md px-2 py-1.5",
              now && "bg-background ring-1 ring-you",
            )}
            data-who={it.who}
            data-status={it.status}
          >
            {ticks && wait ? (
              <input
                type="checkbox"
                checked={ticked && wait.busy}
                disabled={wait.busy}
                onChange={() => {
                  setTicked(true);
                  wait.done();
                }}
                aria-label={"Done: " + it.text + ". Tick it and the agent carries on."}
                className="mt-0.5 size-3.5 shrink-0 cursor-pointer accent-[var(--you)] pointer-coarse:-my-0.5 pointer-coarse:size-5 disabled:cursor-default"
              />
            ) : it.status === "done" ? (
              <CircleCheckIcon className="mt-0.5 size-3.5 shrink-0 text-ok" aria-label="done" />
            ) : yours ? (
              <SquareIcon className={cn("mt-0.5 size-3.5 shrink-0", now ? "text-you-ink" : "text-muted-foreground/60")} aria-label={now ? "yours, waiting" : "yours, to do"} />
            ) : it.status === "doing" ? (
              <LoaderCircleIcon className="mt-0.5 size-3.5 shrink-0 animate-spin text-primary" aria-label="in progress" />
            ) : (
              <CircleIcon className="mt-0.5 size-3.5 shrink-0 text-muted-foreground/60" aria-label="to do" />
            )}
            <span
              className={cn(
                "min-w-0 flex-1 anywhere",
                it.status === "done" && "text-muted-foreground",
                it.status === "doing" && "font-medium text-foreground",
              )}
            >
              {it.text}
            </span>
            <Who who={it.who} />
          </li>
        );
      })}
    </ol>
  );
}

// The plan's lines as they always read: a tick, a spinner or a ring before
// each, no names. For a plan with no step of the owner's.
export function PlainLines({ items }: { items: readonly PlanItem[] }) {
  return (
    <ul className="grid gap-1 text-[13px] leading-snug">
      {items.map((it, i) => (
        <li key={i} className="flex min-w-0 items-start gap-2">
          {it.status === "done" ? (
            <CircleCheckIcon className="mt-0.5 size-3.5 shrink-0 text-ok" aria-label="done" />
          ) : it.status === "doing" ? (
            <LoaderCircleIcon className="mt-0.5 size-3.5 shrink-0 animate-spin text-primary" aria-label="in progress" />
          ) : (
            <CircleIcon className="mt-0.5 size-3.5 shrink-0 text-muted-foreground/60" aria-label="to do" />
          )}
          <span
            className={cn(
              "min-w-0 anywhere",
              it.status === "done" && "text-muted-foreground line-through",
              it.status === "doing" && "font-medium text-foreground",
            )}
          >
            {it.text}
          </span>
        </li>
      ))}
    </ul>
  );
}
