"use client";

import { useEffect, useState } from "react";
import { ChevronLeftIcon, ChevronRightIcon } from "lucide-react";
import { cn } from "@/lib/utils";
import { stripHidden, type StripBox } from "@/components/hive/strip-more-state";

// A row of tabs or chips that scrolls sideways (the scroll-strip utility)
// hides what doesn't fit, and a fade alone doesn't say how much is there.
// StripMore pins a small "+3 >" to the edge that has more: it names how many
// tabs or chips are out of sight and a tap scrolls them in. Put it beside the
// strip inside a `relative` box. It is for eyes and fingers only - every
// hidden tab is still in the strip for the keyboard and screen readers.
export function StripMore({ strip, className }: { strip: React.RefObject<HTMLElement | null>; className?: string }) {
  const [hidden, setHidden] = useState({ before: 0, after: 0 });
  useEffect(() => {
    const el = strip.current;
    if (!el) return;
    let frame = 0;
    // Measured a frame later, so a burst of scroll events costs one layout read.
    const measure = () => {
      cancelAnimationFrame(frame);
      frame = requestAnimationFrame(() => {
        const box = el.getBoundingClientRect();
        const items: StripBox[] = [...el.querySelectorAll<HTMLElement>('[role="tab"], button, a[href]')]
          .filter((i) => i.offsetParent !== null)
          .map((i) => {
            const r = i.getBoundingClientRect();
            return { left: r.left, right: r.right };
          });
        const next = stripHidden({ left: box.left, right: box.right }, items);
        setHidden((cur) => (cur.before === next.before && cur.after === next.after ? cur : next));
      });
    };
    measure();
    el.addEventListener("scroll", measure, { passive: true });
    const ro = new ResizeObserver(measure);
    ro.observe(el);
    for (const c of el.children) ro.observe(c);
    const mo = new MutationObserver(measure);
    mo.observe(el, { childList: true, subtree: true });
    return () => {
      cancelAnimationFrame(frame);
      el.removeEventListener("scroll", measure);
      ro.disconnect();
      mo.disconnect();
    };
  }, [strip]);
  const go = (dir: 1 | -1) => {
    const el = strip.current;
    if (el) el.scrollBy({ left: dir * Math.max(120, el.clientWidth * 0.7), behavior: "smooth" });
  };
  const pill =
    "absolute top-1/2 z-10 inline-flex h-7 -translate-y-1/2 items-center gap-0.5 rounded-full border bg-background/95 px-1.5 text-xs font-medium text-muted-foreground shadow-sm backdrop-blur tnum hover:text-foreground before:absolute before:-inset-x-1 before:-inset-y-1.5 before:content-['']";
  return (
    <>
      {hidden.before ? (
        <button type="button" tabIndex={-1} aria-hidden="true" data-slot="strip-more" data-side="before" title={hidden.before + " more to the left"} onClick={() => go(-1)} className={cn(pill, "left-0 pr-2", className)}>
          <ChevronLeftIcon className="size-3.5" />+{hidden.before}
        </button>
      ) : null}
      {hidden.after ? (
        <button type="button" tabIndex={-1} aria-hidden="true" data-slot="strip-more" data-side="after" title={hidden.after + " more to the right"} onClick={() => go(1)} className={cn(pill, "right-0 pl-2", className)}>
          +{hidden.after}
          <ChevronRightIcon className="size-3.5" />
        </button>
      ) : null}
    </>
  );
}
