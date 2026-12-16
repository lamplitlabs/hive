"use client";

// The elements the owner picked on a page, as the Browser tab lists them
// under its toolbar until the next message takes them along. Both faces of
// the tab show the same strip: the frame on a local page (browser.tsx) and
// the session's shared browser (browser-live.tsx).

import { SquareDashedMousePointerIcon, XIcon } from "lucide-react";
import { pickLabel, pickPlace, type ElementPick } from "@/lib/pick";

/** What the composer offers the Browser tab: the picks it holds. */
export interface PickSink {
  picks: ElementPick[];
  add: (p: ElementPick) => void;
  remove: (key: string) => void;
}

export function PickedList({ sink }: { sink?: PickSink }) {
  const picks = sink?.picks ?? [];
  if (!picks.length || !sink) return null;
  return (
    <ul
      className="flex min-w-0 flex-wrap items-center gap-1.5 border-b bg-primary/[0.04] px-3 py-1.5"
      aria-label="Picked elements"
    >
      {picks.map((p) => (
        <li
          key={p.key}
          className="pop flex min-w-0 max-w-72 items-center gap-1.5 rounded-lg border border-primary/30 bg-card py-0.5 pr-0.5 pl-2 text-xs"
          title={p.selector + "\n" + p.url}
        >
          <SquareDashedMousePointerIcon
            className="size-3.5 shrink-0 text-primary"
            aria-hidden
          />
          <span className="min-w-0 truncate font-mono text-foreground">
            {pickLabel(p)}
          </span>
          <span className="hidden shrink-0 text-muted-foreground sm:inline">
            {pickPlace(p.url)}
          </span>
          <button
            type="button"
            onClick={() => sink.remove(p.key)}
            className="rounded-md p-0.5 text-muted-foreground hover:bg-muted hover:text-foreground"
            aria-label={"Remove " + pickLabel(p)}
          >
            <XIcon className="size-3" />
          </button>
        </li>
      ))}
      <li className="text-xs text-muted-foreground">
        In your next message.
      </li>
    </ul>
  );
}
