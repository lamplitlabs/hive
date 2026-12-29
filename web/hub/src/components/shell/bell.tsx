"use client";

import Link from "next/link";
import { BellIcon } from "lucide-react";
import { Button } from "@/components/ui/button";
import { DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuLabel, DropdownMenuSeparator, DropdownMenuTrigger } from "@/components/ui/dropdown-menu";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { KindTile } from "@/components/hive/kind-tile";
import { useInbox } from "@/components/hive/inbox";
import { When } from "@/components/hive/who";
import { bellView, forYouRows, waitingWords } from "@/components/sessions/asks-state";
import { rowHref } from "@/components/sessions/row-href";
import { projectLabel, type Org } from "@/lib/api";
import { hrefs } from "@/lib/nav";
import { useApi } from "@/lib/use-api";
import { useMode } from "@/lib/use-mode";
import { cn } from "@/lib/utils";
import { bellLeadsTo, bellWords } from "@/lib/work";
import { EMPTY_LOG, LOG_EVENT, NOTIFY_LOG_KEY, markRead, readLog, unreadCount, writeLog, type NotifyLog } from "@/lib/notify-log";
import { useEffect, useState } from "react";

// The notifications this browser showed (lib/notify-log.ts), kept in step
// with this tab's deliveries and other tabs' storage writes.
function useNotifyLog(): NotifyLog {
  const [log, setLog] = useState<NotifyLog>(EMPTY_LOG);
  useEffect(() => {
    const load = () => setLog(readLog(localStorage));
    const onStorage = (e: StorageEvent) => {
      if (e.key === NOTIFY_LOG_KEY) load();
    };
    load();
    window.addEventListener(LOG_EVENT, load);
    window.addEventListener("storage", onStorage);
    return () => {
      window.removeEventListener(LOG_EVENT, load);
      window.removeEventListener("storage", onStorage);
    };
  }, []);
  return log;
}

// The top bar's bell (spec "Top bar"): the count of the decisions only you
// can make in marigold - the hard-stop strip's rows, the same number the
// sidebar's Sessions item shows - and, opened, the first five in the strip's
// order (money first, then urgent, then newest), each a link to where it is
// answered, with "See all" to the strip on Sessions (For you went with
// TASK-129). A broken runner is the attention strip's, not the bell's.
//
// Every one of these decisions is about a project, so in Work the bell says
// "in Code" and a click on a row (or See all) switches the console to Code,
// where the row's page and the strip are (lib/work.ts bellWords, bellLeadsTo).
export function Bell({ className, showCount = true }: { className?: string; showCount?: boolean }) {
  const [mode, setMode] = useMode();
  const words = (n: number) => bellWords(mode, waitingWords(n));
  const lead = () => {
    const to = bellLeadsTo(mode);
    if (to) setMode(to);
  };
  const inbox = useInbox();
  const log = useNotifyLog();
  const unread = unreadCount(log);
  const recent = log.items.slice(0, 5);
  const { data: org } = useApi<Org>("org");
  // The bell counts what the hard-stop strip lists (docs/console.md); the
  // routine asks are their leads' and wait on each project's For you tab.
  const { count: n, latest: five } = bellView(forYouRows({ ...inbox, brain: org?.totals.brain || "", machineWhy: inbox.downWhy[0] }));
  const name = (slug: string) => {
    const p = [...(org?.projects ?? []), ...(org?.commons ? [org.commons] : [])].find((x) => x.slug === slug);
    return p ? projectLabel(p) : slug;
  };
  return (
    <DropdownMenu onOpenChange={(open) => (!open && unread > 0 ? writeLog(localStorage, markRead(log, Date.now())) : undefined)}>
      <Tooltip>
        <TooltipTrigger asChild>
          <DropdownMenuTrigger asChild>
            <Button variant="ghost" size="icon-sm" className={cn("relative text-muted-foreground hover:text-foreground", className)} aria-label={words(n) + (unread > 0 ? ", " + unread + " unread notification" + (unread === 1 ? "" : "s") : "") + ". Open the latest."}>
              <BellIcon aria-hidden className="size-[18px]" strokeWidth={1.75} />
              {showCount && n > 0 ? (
                <span aria-hidden className="absolute -top-0.5 -right-0.5 flex h-4 min-w-4 items-center justify-center rounded-full bg-you px-1 text-xs font-semibold leading-none text-[oklch(0.3_0.06_60)] tnum">
                  {n > 99 ? "99+" : n}
                </span>
              ) : unread > 0 ? (
                <span aria-hidden className="absolute top-1 right-1 size-2 rounded-full bg-link ring-2 ring-background" />
              ) : null}
            </Button>
          </DropdownMenuTrigger>
        </TooltipTrigger>
        <TooltipContent side="bottom">{words(n) + (unread > 0 ? " · " + unread + " unread notification" + (unread === 1 ? "" : "s") : "")}</TooltipContent>
      </Tooltip>
      <DropdownMenuContent align="end" className="w-80 p-1.5">
        <DropdownMenuLabel className="flex items-center justify-between px-2 py-1.5 text-xs font-medium text-muted-foreground">
          <span>{mode === "work" ? "Only you can decide, in Code" : "Only you can decide"}</span>
          {n > 0 ? <span className="tnum">{n}</span> : null}
        </DropdownMenuLabel>
        {five.length ? (
          five.map((r) => (
            <DropdownMenuItem key={r.key} asChild className="items-start gap-2.5 rounded-md px-2 py-2">
              <Link href={rowHref(r)} onClick={lead}>
                <KindTile kind={r.kind} size={28} waiting={r.urgent} />
                <span className="flex min-w-0 flex-1 flex-col gap-0.5">
                  <span className="truncate text-[13px] font-medium leading-5 text-foreground">{r.title}</span>
                  <span className="flex min-w-0 items-center gap-1.5 truncate text-xs text-muted-foreground">
                    {r.project ? <span className="truncate">{r.projectWord || name(r.project)}</span> : <span>This machine</span>}
                    {r.at ? (
                      <>
                        <span aria-hidden>·</span>
                        <When d={r.at} />
                      </>
                    ) : null}
                  </span>
                </span>
              </Link>
            </DropdownMenuItem>
          ))
        ) : (
          <div className="px-2 py-4 text-center text-[13px] text-muted-foreground">{inbox.ready ? "Nothing waits on you. The leads decide the rest." : "Checking…"}</div>
        )}
        {recent.length ? (
          <>
            <DropdownMenuSeparator />
            <DropdownMenuLabel className="px-2 py-1.5 text-xs font-medium text-muted-foreground">Recent notifications</DropdownMenuLabel>
            {recent.map((x) => (
              <DropdownMenuItem key={x.tag + x.at} asChild className="items-start gap-2.5 rounded-md px-2 py-1.5">
                <Link href={x.href}>
                  <span aria-hidden className={cn("mt-1.5 size-1.5 shrink-0 rounded-full", x.at > log.readAt ? "bg-link" : "bg-transparent")} />
                  <span className="flex min-w-0 flex-1 flex-col gap-0.5">
                    <span className="truncate text-[13px] font-medium leading-5 text-foreground">{x.title}</span>
                    <span className="flex min-w-0 items-center gap-1.5 text-xs text-muted-foreground">
                      <span className="truncate">{x.body}</span>
                      <span aria-hidden>·</span>
                      <span className="shrink-0"><When d={new Date(x.at).toISOString()} /></span>
                    </span>
                  </span>
                </Link>
              </DropdownMenuItem>
            ))}
          </>
        ) : null}
        <DropdownMenuSeparator />
        <DropdownMenuItem asChild className="justify-center rounded-md text-[13px] font-medium text-link focus:text-link">
          <Link href={hrefs.hardStops()} onClick={lead}>
            {mode === "work" ? "See all in Code" : "See all"}
          </Link>
        </DropdownMenuItem>
      </DropdownMenuContent>
    </DropdownMenu>
  );
}
