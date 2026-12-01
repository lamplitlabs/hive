"use client";

// "Show earlier" above a feed that reads oldest to newest (TASK-206): it
// adds the page before the oldest row held and keeps the reader on the row
// they were reading - the box that scrolls moves down by exactly the height
// the new rows took above. Only that box scrolls, never the page or a
// column it shares (lib/scroll.ts).

import { useLayoutEffect, useRef, type ReactNode } from "react";
import { Loader2Icon } from "lucide-react";
import { Button } from "@/components/ui/button";
import { keptScrollTop } from "@/lib/feed";
import { cn } from "@/lib/utils";

function scrollBoxOf(el: HTMLElement | null): HTMLElement | null {
  for (let p = el?.parentElement ?? null; p; p = p.parentElement) {
    const y = getComputedStyle(p).overflowY;
    if ((y === "auto" || y === "scroll") && p.scrollHeight > p.clientHeight) return p;
  }
  return null;
}

export function ShowEarlier({
  more,
  busy,
  onMore,
  rows,
  children,
  className,
}: {
  more: boolean; // older rows are left on the server
  busy: boolean;
  onMore: () => Promise<void>;
  rows: number; // how many rows the feed holds: the place is kept when it grows
  children: ReactNode; // the words: "Show earlier messages"
  className?: string;
}) {
  const self = useRef<HTMLDivElement>(null);
  const kept = useRef<{ box: HTMLElement; top: number; height: number; rows: number } | null>(null);
  useLayoutEffect(() => {
    const k = kept.current;
    if (!k || rows === k.rows) return;
    kept.current = null;
    k.box.scrollTop = keptScrollTop(k.top, k.height, k.box.scrollHeight);
  }, [rows]);
  if (!more) return null;
  return (
    <div ref={self} className={cn("mb-4 flex justify-center", className)}>
      <Button
        type="button"
        size="sm"
        variant="outline"
        className="rounded-full"
        disabled={busy}
        onClick={() => {
          const box = scrollBoxOf(self.current);
          kept.current = box ? { box, top: box.scrollTop, height: box.scrollHeight, rows } : null;
          void onMore();
        }}
      >
        {busy ? <Loader2Icon className="size-3.5 animate-spin" aria-hidden /> : null}
        {children}
      </Button>
    </div>
  );
}
