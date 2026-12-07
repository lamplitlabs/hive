"use client";

// The card a session shows while its agent waits on a question (TASK-149
// item 13): two to six choices, the recommended one first, answered with one
// pick. When the choices are looks - the agent drew two to four takes of a
// screen before building one - each choice comes with a picture from the
// session's artifacts, and the card shows the takes side by side, each with
// its own button, instead of listing them.
import { createContext, useContext, useState } from "react";
import {
  ArrowUpIcon,
  CheckIcon,
  LoaderCircleIcon,
  Maximize2Icon,
  ShieldQuestionIcon,
  StarIcon,
} from "lucide-react";

import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import {
  chatArtifactHref,
  writes,
  type ChatPendingQuestion,
  type Conversation,
} from "@/lib/api";
import {
  pendingChoices,
  type PendingChoice,
  type PendingQuestionLike,
} from "@/lib/pending-question";
import { cn } from "@/lib/utils";

type Act = (
  what: string,
  run: () => Promise<{ conversation: Conversation }>,
  done?: string,
) => Promise<void>;

/**
 * Opens a picture of the session's artifacts large, beside the transcript.
 * Without one (a transcript shown outside a session's page) a picture is a
 * link to its file.
 */
export const ShowPictureContext = createContext<
  ((name: string) => void) | null
>(null);

// How many takes sit in a row, by the room the card has and not the
// window's (the canvas opening beside the transcript halves it): one on a
// phone, pairs in a narrow column, and with room threes - or pairs still,
// when there are two or four.
function columns(n: number): string {
  if (n === 1) return "";
  return n === 2 || n === 4
    ? "@sm/takes:grid-cols-2"
    : "@sm/takes:grid-cols-2 @xl/takes:grid-cols-3";
}

export function QuestionCard({
  id,
  pending,
  busy,
  act,
}: {
  id: string;
  pending: ChatPendingQuestion;
  busy: string;
  act: Act;
}) {
  const [text, setText] = useState("");
  const asked = pendingChoices(pending);
  const pick = (ch: PendingChoice) =>
    void act("answer", () => writes.chatAnswer(id, ch.answer));
  // The takes are shown; a choice without a picture (none of these, do it
  // another way) stays a line under them.
  const takes = asked.choices.filter((c) => c.picture);
  const worded = asked.choices.filter((c) => !c.picture);
  return (
    <div className="mx-auto mt-4 w-full max-w-3xl min-w-0">
      <div
        className="pop surface-you grid min-w-0 gap-3 rounded-lg border-2 px-4 py-3 shadow-card"
        role="group"
        aria-label="The agent asked a question"
      >
        <div className="flex items-start gap-2">
          <ShieldQuestionIcon className="mt-0.5 size-4 shrink-0 text-you-ink" />
          <p className="min-w-0 text-sm leading-relaxed font-medium whitespace-pre-wrap text-foreground anywhere">
            {pending.question}
          </p>
        </div>
        {takes.length ? (
          <div className="@container/takes min-w-0">
          <div
            className={cn("grid min-w-0 gap-2.5", columns(takes.length))}
            role="group"
            aria-label="Takes to pick from"
            data-takes
          >
            {takes.map((ch) => (
              <figure
                key={ch.answer}
                className={cn(
                  "row-span-3 grid min-w-0 grid-rows-subgrid gap-2 rounded-lg border bg-card p-2",
                  ch.recommended ? "border-primary/50" : "border-border",
                )}
              >
                <Picture
                  id={id}
                  ch={ch}
                  className="grid place-items-center"
                  imgClassName="max-h-72 object-contain"
                />
                <figcaption className="grid min-w-0 content-start gap-1 px-1">
                  <span className="flex min-w-0 flex-wrap items-center gap-x-2 gap-y-1 text-sm font-medium text-foreground">
                    <span className="min-w-0 anywhere">{ch.label}</span>
                    {ch.recommended ? (
                      <Tag>
                        <StarIcon className="size-3" aria-hidden /> Recommended
                      </Tag>
                    ) : null}
                  </span>
                  {ch.effect ? (
                    <span className="text-[13px] leading-snug text-muted-foreground anywhere">
                      {ch.effect}
                    </span>
                  ) : null}
                </figcaption>
                <Button
                  type="button"
                  size="sm"
                  variant={ch.recommended ? "default" : "outline"}
                  disabled={!!busy}
                  aria-label={
                    "Pick " + ch.label + (ch.recommended ? " (recommended)" : "")
                  }
                  onClick={() => pick(ch)}
                  className="pop w-full min-w-0"
                >
                  <span className="truncate">Pick {ch.label}</span>
                </Button>
              </figure>
            ))}
          </div>
          </div>
        ) : null}
        {worded.length ? (
          <div className="grid min-w-0 gap-1.5" role="group" aria-label="Choices">
            {worded.map((ch) => (
              <Button
                key={ch.answer}
                type="button"
                size="sm"
                variant={ch.recommended ? "default" : "outline"}
                disabled={!!busy}
                aria-label={ch.label + (ch.recommended ? " (recommended)" : "")}
                onClick={() => pick(ch)}
                className="pop h-auto min-h-8 w-full min-w-0 justify-start py-1.5 text-left whitespace-normal anywhere"
              >
                {ch.recommended ? <StarIcon aria-hidden /> : null}
                <span className="min-w-0">
                  <span className="font-medium">{ch.label}</span>
                  {ch.effect ? (
                    <span className="font-normal opacity-80">
                      {" - "}
                      {ch.effect}
                    </span>
                  ) : null}
                  {ch.recommended ? (
                    <span className="ml-1.5 text-xs font-normal opacity-80">
                      Recommended
                    </span>
                  ) : null}
                </span>
              </Button>
            ))}
          </div>
        ) : null}
        {asked.typed ? (
          <form
            className="flex min-w-0 gap-2"
            onSubmit={(e) => {
              e.preventDefault();
              const t = text.trim();
              if (!t) return;
              void act("answer", () => writes.chatAnswer(id, t)).then(() =>
                setText(""),
              );
            }}
          >
            <Input
              value={text}
              onChange={(e) => setText(e.target.value)}
              placeholder="Your answer…"
              aria-label="Your answer"
              autoFocus
            />
            <Button
              type="submit"
              size="default"
              disabled={!text.trim() || !!busy}
            >
              {busy === "answer" ? (
                <LoaderCircleIcon className="animate-spin" />
              ) : (
                <ArrowUpIcon />
              )}{" "}
              Answer
            </Button>
          </form>
        ) : null}
      </div>
    </div>
  );
}

/**
 * The takes of an answered question, small, in the transcript: the row keeps
 * what was shown, with the one that was picked marked. Nothing when the
 * question was asked in words.
 */
export function QuestionTakes({
  id,
  asked,
  picked,
}: {
  id: string;
  asked: PendingQuestionLike;
  /** The answer that followed, as it was sent; empty while none has. */
  picked: string;
}) {
  const takes = pendingChoices(asked).choices.filter((c) => c.picture);
  if (!takes.length) return null;
  const answer = picked.trim();
  return (
    <span
      className="mt-2 grid grid-cols-2 gap-2 sm:grid-cols-3"
      role="group"
      aria-label="The takes that were shown"
      data-takes
    >
      {takes.map((ch) => {
        const was = !!answer && ch.answer.trim() === answer;
        return (
          <span key={ch.answer} className="grid min-w-0 content-start gap-1">
            <Picture
              id={id}
              ch={ch}
              className={cn(
                "grid h-24 place-items-center",
                was && "border-primary ring-2 ring-primary/30",
              )}
              imgClassName="max-h-24 object-contain"
            />
            <span className="flex min-w-0 flex-wrap items-center gap-x-1.5 gap-y-0.5 text-xs text-muted-foreground">
              <span className="min-w-0 font-medium text-foreground anywhere">
                {ch.label}
              </span>
              {was ? (
                <Tag>
                  <CheckIcon className="size-3" aria-hidden /> Picked
                </Tag>
              ) : null}
            </span>
          </span>
        );
      })}
    </span>
  );
}

function Tag({ children }: { children: React.ReactNode }) {
  return (
    <span className="inline-flex shrink-0 items-center gap-1 rounded-full bg-primary/10 px-1.5 py-0.5 text-[11px] font-medium text-primary">
      {children}
    </span>
  );
}

// One take's picture. A click opens it large beside the transcript; where
// nothing can (no canvas), it is a link to the file.
function Picture({
  id,
  ch,
  className,
  imgClassName,
}: {
  id: string;
  ch: PendingChoice;
  className?: string;
  imgClassName?: string;
}) {
  const show = useContext(ShowPictureContext);
  const href = chatArtifactHref(id, ch.picture);
  const box = cn(
    "group/pic relative block min-w-0 overflow-hidden rounded-md border border-border bg-muted focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none",
    className,
  );
  const label = "Open the picture of " + ch.label + " large";
  const inner = (
    <>
      {/* plain img: the hub serves the file itself, no next/image loader involved */}
      {/* eslint-disable-next-line @next/next/no-img-element */}
      <img
        src={href}
        alt={"What " + ch.label + " looks like"}
        className={cn("block w-full", imgClassName)}
      />
      <span
        aria-hidden
        className="absolute right-1.5 bottom-1.5 grid size-6 place-items-center rounded-md bg-background/90 text-foreground opacity-0 shadow-card transition-opacity group-hover/pic:opacity-100 group-focus-visible/pic:opacity-100 motion-reduce:transition-none"
      >
        <Maximize2Icon className="size-3.5" />
      </span>
    </>
  );
  return show ? (
    <button
      type="button"
      onClick={() => show(ch.picture)}
      title="Open it large"
      aria-label={label}
      className={box}
    >
      {inner}
    </button>
  ) : (
    <a
      href={href}
      target="_blank"
      rel="noreferrer"
      title="Open it large"
      aria-label={label}
      className={box}
    >
      {inner}
    </a>
  );
}
