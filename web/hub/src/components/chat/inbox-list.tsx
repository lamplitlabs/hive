"use client";

// The pieces every section of the Sessions list is made of: its heading
// with a count, the card that holds its rows, and the colour of a row's
// word. Shared by the owner's sessions (chat.tsx) and the background ones
// (background.tsx).

import type { ReactNode } from "react";
import type { Tone } from "@/components/chat/task-groups";

export function InboxHeading({
  id,
  count,
  children,
}: {
  id: string;
  count?: number;
  children: ReactNode;
}) {
  return (
    <h2
      id={id}
      className="flex items-center gap-2 text-[15px] font-semibold tracking-tight text-foreground"
    >
      {children}
      {count ? (
        <span className="tnum inline-flex h-5 min-w-5 items-center justify-center rounded-full bg-muted px-1.5 text-xs font-semibold text-muted-foreground">
          {count}
        </span>
      ) : null}
    </h2>
  );
}

export function InboxList({ children }: { children: ReactNode }) {
  return (
    <ul
      className="grid min-w-0 divide-y divide-border overflow-hidden rounded-xl border bg-card shadow-card"
      role="list"
    >
      {children}
    </ul>
  );
}

export const CHIP: Record<Tone, string> = {
  wait: "bg-you/20 text-you-ink",
  run: "bg-primary/10 text-primary",
  bad: "bg-bad/10 text-bad",
  ok: "bg-muted text-muted-foreground",
  neutral: "bg-muted text-muted-foreground",
};
