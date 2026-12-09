"use client";

// What a session still has running, above its message box: the commands
// its agent started in the background and the sub-sessions at work. A turn
// that is over says nothing about these, so without the card a session with
// a twenty-minute check running read as idle. Each command shows what the
// agent called it, the command, how long it has run and what becomes of it;
// each sub-session its word and a link. The rules and the words are in
// session-state.ts.

import { useState } from "react";
import Link from "next/link";
import {
  BellRingIcon,
  ChevronDownIcon,
  CornerDownRightIcon,
  LoaderCircleIcon,
  TerminalIcon,
} from "lucide-react";
import {
  carriedHeading,
  carriedLine,
  commandHint,
  commandName,
  type Carried,
} from "@/components/chat/session-state";
import { hrefs } from "@/lib/nav";
import { span } from "@/lib/format";
import { useNow } from "@/lib/use-api";
import { cn } from "@/lib/utils";

export interface RunningSub {
  id: string;
  title: string;
  // Its word as the list says it ("Working", "1 command running").
  word: string;
  // When its running turn began; empty when its turn is over too.
  since: string;
}

// How long something has run, in words, counted here between polls.
function Elapsed({ since }: { since: string }) {
  const now = useNow(1000);
  const t = Date.parse(since);
  if (!Number.isFinite(t)) return null;
  return (
    <span className="tnum shrink-0 text-xs text-muted-foreground">
      {span(Math.max(0, Math.round((now - t) / 1000)))}
    </span>
  );
}

export function StillRunning({
  on,
  subs,
  over,
  plain = false,
}: {
  on: Carried<unknown>;
  subs: RunningSub[];
  /** The session's own turn has ended: the card is why it is not idle. */
  over: boolean;
  /** A Work session read in everyday words: no command line. */
  plain?: boolean;
}) {
  // On a phone the card sits in the dock with the message box, over the
  // transcript: there it is its heading until tapped, so three commands do
  // not take half the screen. On a wide screen the list is always open.
  const [open, setOpen] = useState(false);
  const heading = carriedHeading(on, over);
  if (!heading) return null;
  return (
    <section
      aria-labelledby="still-running-title"
      className="enter min-w-0 shrink-0 overflow-hidden rounded-xl border bg-card shadow-card"
      data-testid="still-running"
    >
      <h2
        id="still-running-title"
        className={cn(
          "relative flex min-w-0 items-center gap-2 bg-primary/5 px-3 py-2 text-[13px] font-medium text-foreground lg:border-b",
          open && "border-b",
        )}
      >
        <LoaderCircleIcon
          className="size-3.5 shrink-0 text-primary motion-safe:animate-spin"
          aria-hidden
        />
        <span className="min-w-0 truncate">{heading}</span>
        {over ? (
          <span className="min-w-0 truncate font-normal text-muted-foreground max-sm:hidden">
            {carriedLine(on)}
          </span>
        ) : null}
        <ChevronDownIcon
          className={cn(
            "ml-auto size-4 shrink-0 text-muted-foreground transition-transform lg:hidden",
            open && "rotate-180",
          )}
          aria-hidden
        />
        <button
          type="button"
          className="absolute inset-0 rounded-t-xl focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-ring lg:hidden"
          aria-expanded={open}
          aria-controls="still-running-list"
          aria-label={open ? "Hide what is running" : "Show what is running"}
          onClick={() => setOpen((o) => !o)}
        />
      </h2>
      {/* Eight commands and their sub-sessions must not push the message box off a phone. */}
      <ul
        id="still-running-list"
        role="list"
        className={cn(
          "grid max-h-56 min-w-0 divide-y divide-border overflow-y-auto max-lg:max-h-48",
          !open && "max-lg:hidden",
        )}
      >
        {on.commands.map((p) => {
          const name = commandName(p, plain);
          return (
            <li
              key={p.id + ":" + p.pid}
              className="flex min-w-0 items-start gap-2.5 px-3 py-2 text-[13px]"
            >
              <TerminalIcon
                className="mt-0.5 size-3.5 shrink-0 text-muted-foreground"
                aria-hidden
              />
              <span className="grid min-w-0 flex-1 gap-0.5">
                <span className="truncate font-medium text-foreground" title={name}>
                  {name}
                </span>
                {p.title.trim() && !plain ? (
                  <code
                    className="truncate font-mono text-xs text-muted-foreground"
                    title={p.command}
                  >
                    {p.command}
                  </code>
                ) : null}
                <span className="flex min-w-0 items-center gap-1 text-xs text-muted-foreground">
                  {p.kept ? <BellRingIcon className="size-3 shrink-0" aria-hidden /> : null}
                  <span className="min-w-0">{commandHint(p)}</span>
                </span>
              </span>
              <Elapsed since={p.started_at} />
            </li>
          );
        })}
        {subs.map((k) => (
          <li key={k.id} className="flex min-w-0 items-center gap-2.5 px-3 py-2 text-[13px]">
            <CornerDownRightIcon className="size-3.5 shrink-0 text-muted-foreground" aria-hidden />
            <Link
              href={hrefs.conversations(k.id)}
              className="min-w-0 flex-1 truncate font-medium text-foreground underline-offset-4 hover:underline"
              title="Open the sub-session"
            >
              {k.title || "Untitled"}
            </Link>
            <span className="shrink-0 text-xs font-medium text-primary">{k.word}</span>
            {k.since ? <Elapsed since={k.since} /> : null}
          </li>
        ))}
      </ul>
    </section>
  );
}
