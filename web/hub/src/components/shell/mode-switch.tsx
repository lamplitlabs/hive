"use client";

import { usePathname, useRouter, useSearchParams } from "next/navigation";
import { useCallback, useRef } from "react";
import { BriefcaseBusinessIcon, CodeXmlIcon, UsersIcon, type LucideIcon } from "lucide-react";
import { MODES, modeForKey, pageAfterSwitch, type Mode } from "@/lib/mode";
import { useMode } from "@/lib/use-mode";
import { cn } from "@/lib/utils";
import { RailTip } from "./rail-tip";
import { useShare } from "@/components/share/share";

export const MODE_ICON: Record<Mode, LucideIcon> = {
  code: CodeXmlIcon,
  work: BriefcaseBusinessIcon,
};

// Flip the console and leave a page the new mode does not have: an open
// session belongs to one mode, and Work has no Tasks, projects or More pages
// (lib/mode.ts pageAfterSwitch). The sidebar's switch, the phone's and the
// command palette all go through here.
export function useSwitchMode(): [Mode, (next: Mode) => void] {
  const [mode, setMode] = useMode();
  const router = useRouter();
  const pathname = usePathname();
  const params = useSearchParams();
  // A Work project's page (?project=) is one mode's too, like an open session.
  const sessionOpen = !!(params.get("id") || params.get("task") || params.get("job") || params.get("project"));
  const flip = useCallback(
    (next: Mode) => {
      if (next === mode) return;
      setMode(next);
      const to = pageAfterSwitch(pathname, sessionOpen, next);
      if (to) router.push(to);
    },
    [mode, setMode, pathname, sessionOpen, router],
  );
  return [mode, flip];
}

// The two-way switch for the whole console: Code | Work. A radiogroup: Tab
// reaches the chosen side, the arrows move to the other and choose it. On
// the folded sidebar it stands as two icons, one above the other. Which side
// looks chosen is CSS on <html data-mode> (the `in-work:` / `in-code:`
// variants), so the first paint after a reload is already right.
export function ModeSwitch({ className, rail = true, showConnect = true }: { className?: string; rail?: boolean; showConnect?: boolean }) {
  const [mode, flip] = useSwitchMode();
  const share = useShare();
  const box = useRef<HTMLDivElement | null>(null);
  const onKeyDown = (e: React.KeyboardEvent) => {
    const next = modeForKey(e.key, mode);
    if (!next) return;
    e.preventDefault();
    flip(next);
    box.current?.querySelector<HTMLElement>(`[data-mode-side="${next}"]`)?.focus();
  };
  return (
    <div className={cn("flex flex-col gap-1", className)}>
      {showConnect ? (
        <RailTip label="Hive Connect">
          <button type="button" aria-haspopup="dialog" onClick={share} className="flex min-h-9 items-center gap-2 rounded-lg px-2 text-sm font-medium hover:bg-accent">
            <UsersIcon className="size-4 shrink-0" aria-hidden />
            <span className={cn(rail && "collapsed:sr-only")}>Hive Connect</span>
          </button>
        </RailTip>
      ) : null}
      <div
        ref={box}
        role="radiogroup"
        aria-label="What Hive works on"
        onKeyDown={onKeyDown}
        className={cn("flex rounded-lg bg-muted p-0.5", rail && "collapsed:flex-col")}
      >
        {MODES.map((m) => {
          const Icon = MODE_ICON[m.id];
          const on = m.id === mode;
          return (
            <RailTip key={m.id} label={m.label} hint={m.hint}>
              <button
                type="button"
                role="radio"
                aria-checked={on}
                aria-label={m.label}
                title={m.hint}
                tabIndex={on ? 0 : -1}
                data-mode-side={m.id}
                onClick={() => flip(m.id)}
                className={cn(
                  "inline-flex h-8 min-w-0 flex-1 items-center justify-center gap-1.5 rounded-md text-sm font-medium text-muted-foreground transition-colors hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring motion-reduce:transition-none",
                  rail && "collapsed:size-9 collapsed:flex-none",
                  m.id === "work"
                    ? "in-work:bg-card in-work:text-foreground in-work:shadow-sm"
                    : "in-code:bg-card in-code:text-foreground in-code:shadow-sm",
                )}
              >
                <Icon aria-hidden className="size-4 shrink-0" />
                <span className={cn(rail && "collapsed:sr-only")}>{m.label}</span>
              </button>
            </RailTip>
          );
        })}
      </div>
    </div>
  );
}
