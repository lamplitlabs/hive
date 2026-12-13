"use client";

// A step of the plan that is the owner's to do: the agent got as far as it
// can (npm asks for a one-time code, a prompt wants a password) and waits.
// The card says whose turn it is and which step of how many, what to do and
// why, where to do it (the shared terminal, one press away) and what
// happens after; "Done - carry on" hands the work back, "I can't do this"
// tells the agent why not. The words and rules are shell-state.ts; the same
// "done" is the tick on the checklist and "Give it back" over the shell.

import { useEffect, useRef, useState } from "react";
import { CheckIcon, HandIcon, SquareTerminalIcon } from "lucide-react";
import { STEP_WORDS, stepHead, stepWhere, type PlanItem } from "@/components/chat/shell-state";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { writes, type ChatPendingStep, type Conversation } from "@/lib/api";

export function StepCard({
  id,
  pending,
  items,
  busy,
  act,
  shown,
  onShow,
}: {
  id: string;
  pending: ChatPendingStep;
  /** The lines of the newest plan, for "step 3 of 5". */
  items: readonly PlanItem[];
  busy: string;
  act: (what: string, run: () => Promise<{ conversation: Conversation }>, done?: string) => Promise<void>;
  /** The shared terminal is on screen (the work panel on the Terminal tab's Shell view). */
  shown: boolean;
  /** Opens it there and puts the keyboard in it. */
  onShow: () => void;
}) {
  const [cant, setCant] = useState(false);
  const [reason, setReason] = useState("");
  const where = stepWhere(pending);
  // Whether the work panel stands beside the conversation or under it (a
  // phone, a narrow window): the card says where to look, and under it the
  // terminal is a scroll away, so the button that goes there stays.
  const card = useRef<HTMLDivElement | null>(null);
  const [beside, setBeside] = useState(true);
  useEffect(() => {
    const me = card.current;
    if (!me || !shown) return;
    const look = () => {
      const panel = document.querySelector("[data-canvas]");
      if (panel) setBeside(panel.getBoundingClientRect().left >= me.getBoundingClientRect().right - 1);
    };
    const watch = new ResizeObserver(look);
    watch.observe(me);
    window.addEventListener("resize", look);
    return () => {
      watch.disconnect();
      window.removeEventListener("resize", look);
    };
  }, [shown]);
  return (
    <div className="mx-auto mt-4 w-full max-w-3xl min-w-0">
      <div ref={card} className="pop surface-you grid min-w-0 gap-3 rounded-lg border-2 px-4 py-3 shadow-card" role="group" aria-label="A step that is yours to do" data-step-card>
        <div className="flex min-w-0 items-start gap-2">
          <HandIcon className="mt-0.5 size-4 shrink-0 text-you-ink" aria-hidden />
          <div className="grid min-w-0 gap-1">
            <p className="text-xs font-medium text-you-ink">{stepHead(items, pending.step)}</p>
            <p className="text-[15px] leading-snug font-semibold text-foreground anywhere">{pending.step}</p>
            {pending.why ? <p className="text-[13px] leading-relaxed text-muted-foreground anywhere">{pending.why}</p> : null}
            <p className="text-[13px] leading-relaxed text-muted-foreground">
              {where.terminal ? (
                shown ? (
                  "It waits in the terminal " + (beside ? "beside this" : "below") + ". "
                ) : (
                  "It waits in the shared terminal. "
                )
              ) : null}
              {where.then}
            </p>
          </div>
        </div>
        {cant ? (
          <form
            className="flex min-w-0 flex-wrap gap-2"
            onSubmit={(e) => {
              e.preventDefault();
              void act("step", () => writes.chatStep(id, pending.id, "cant", reason.trim()));
            }}
          >
            <Input
              value={reason}
              onChange={(e) => setReason(e.target.value)}
              placeholder={STEP_WORDS.reason}
              aria-label="Why you can't do this step"
              className="min-w-40 flex-1"
              autoFocus
            />
            <Button type="submit" disabled={!!busy}>
              {STEP_WORDS.tell}
            </Button>
            <Button type="button" variant="ghost" onClick={() => setCant(false)}>
              {STEP_WORDS.back}
            </Button>
          </form>
        ) : (
          <div className="flex min-w-0 flex-wrap items-center gap-2">
            <Button type="button" size="sm" disabled={!!busy} onClick={() => void act("step", () => writes.chatStep(id, pending.id, "done"))}>
              <CheckIcon /> {STEP_WORDS.done}
            </Button>
            {where.terminal ? (
              // Beside the card the terminal needs no button; hidden, or
              // under the conversation, it is one press away.
              shown && beside ? null : (
                <Button type="button" size="sm" variant="outline" onClick={onShow} data-show-terminal>
                  <SquareTerminalIcon /> {shown ? STEP_WORDS.go : STEP_WORDS.show}
                </Button>
              )
            ) : null}
            <Button type="button" size="sm" variant="ghost" disabled={!!busy} onClick={() => setCant(true)} className="text-muted-foreground">
              {STEP_WORDS.cant}
            </Button>
          </div>
        )}
      </div>
    </div>
  );
}
