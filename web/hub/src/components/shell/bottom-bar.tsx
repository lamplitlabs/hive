"use client";

import Link from "next/link";
import { usePathname } from "next/navigation";
import { useState } from "react";
import { MenuIcon, PlusIcon, UsersIcon } from "lucide-react";
import { Sheet, SheetContent, SheetDescription, SheetHeader, SheetTitle } from "@/components/ui/sheet";
import { AddProjectDialog } from "@/components/project/project-dialogs";
import { useHardStops } from "@/components/sessions/hard-stops";
import { useInbox } from "@/components/hive/inbox";
import { projectLabel, type Org } from "@/lib/api";
import { hrefs } from "@/lib/nav";
import { useApi } from "@/lib/use-api";
import { useMode } from "@/lib/use-mode";
import { cn } from "@/lib/utils";
import { useCodeQueue } from "./crumbs";
import { ModeSwitch } from "./mode-switch";
import { NAV_ICON } from "./nav-icons";
import { activeIn, GET_STARTED_ITEM, moreGroups, primaryItems, SETTINGS_ITEM, type NavItem } from "./nav-items";
import { PresenceSwitch } from "./owner-row";
import { SystemStatus } from "./system-status";
import { UpdateNotice, useUpdateWaiting } from "./update-banner";
import { HiveFooter } from "./hive-footer";
import { LiveStatus } from "./top-bar";

const cell = "relative flex min-w-0 flex-col items-center justify-center gap-1 rounded-md px-1 py-1.5 text-xs font-medium leading-none text-muted-foreground transition-colors motion-reduce:transition-none focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring";

function Cell({ item, active, count }: { item: NavItem; active: boolean; count?: number }) {
  const Icon = NAV_ICON[item.icon];
  return (
    // Named by its words, in the order they are read: the page, then how many
    // wait ("For you 10 waiting"). The icon and its count are drawn first.
    <Link href={item.href} aria-current={active ? "page" : undefined} className={cn(cell, active && "text-link")}>
      <span className="truncate">{item.label}</span>{" "}
      <span className="relative order-first">
        <Icon aria-hidden className="size-[22px]" strokeWidth={active ? 2 : 1.75} />
        {count ? (
          <span className="tnum absolute -top-1.5 -right-2.5 flex h-4 min-w-4 items-center justify-center rounded-full bg-you px-1 text-xs font-semibold text-[oklch(0.3_0.06_60)]">
            {count > 99 ? "99+" : count}
            <span className="sr-only"> waiting</span>
          </span>
        ) : null}
      </span>
    </Link>
  );
}

// The projects on this machine, for the More sheet: below 1024 px the
// sidebar is gone, and without this only Search reached a project and nothing
// added one (TASK-149 item 21). Each row carries what waits on its lead's
// For you tab, like the sidebar's.
function MoreProjects({ onPick, onAdd }: { onPick: () => void; onAdd: () => void }) {
  const { data, error } = useApi<Org>("org");
  const inbox = useInbox();
  const projects = data?.projects ?? [];
  const commons = data?.commons;
  const row = "flex min-h-11 items-center gap-2.5 rounded-md px-2.5 text-sm font-medium text-foreground hover:bg-muted";
  return (
    <section aria-label="Projects">
      <div className="mb-1 flex items-center justify-between px-1">
        <p className="text-xs font-medium text-muted-foreground">Projects</p>
        <button type="button" onClick={onAdd} className="inline-flex min-h-9 items-center gap-1 rounded-md px-2 text-xs font-medium text-link hover:bg-muted">
          <PlusIcon aria-hidden className="size-3.5" /> Add a project
        </button>
      </div>
      {error && !data ? <p className="px-1 text-xs text-muted-foreground">Projects didn&apos;t load.</p> : null}
      {data && !projects.length ? <p className="px-1 text-xs text-muted-foreground">No projects yet.</p> : null}
      <ul className="grid grid-cols-2 gap-1">
        {projects.map((p) => {
          const n = inbox.forProject(p.slug).total;
          return (
            <li key={p.slug}>
              <Link href={hrefs.project(p.slug)} onClick={onPick} className={row}>
                <span className="inline-flex size-5 shrink-0 items-center justify-center rounded-md bg-muted text-[11px] font-semibold uppercase text-muted-foreground" aria-hidden>
                  {projectLabel(p).slice(0, 1)}
                </span>
                <span className="min-w-0 flex-1 truncate">{projectLabel(p)}</span>
                {n ? (
                  <span className="tnum rounded-full bg-you px-1.5 text-xs font-semibold text-[oklch(0.3_0.06_60)]">
                    {n > 99 ? "99+" : n}
                    <span className="sr-only"> waiting</span>
                  </span>
                ) : null}
              </Link>
            </li>
          );
        })}
        {commons ? (
          <li>
            <Link href={hrefs.project(commons.slug)} onClick={onPick} className={row}>
              <UsersIcon aria-hidden className="size-[18px] shrink-0 text-muted-foreground" strokeWidth={1.75} />
              <span className="min-w-0 flex-1 truncate">Shared board</span>
            </Link>
          </li>
        ) : null}
      </ul>
    </section>
  );
}

// Phones (spec "Phone"): Sessions, Tasks and More along the
// bottom, safe-area padded; More opens a sheet with the Code | Work switch,
// the projects (and Add a project), the Knowledge and System pages, Get
// started, Settings, Here/Away and the status card. In Work the bar is
// Sessions, Files, Tools and More, and the sheet keeps the switch, Settings
// and the status: Work has no projects and no other pages.
export function BottomBar() {
  const pathname = usePathname();
  const [mode] = useMode();
  const work = mode === "work";
  const hardStops = useHardStops().rows.length;
  // The asks at a hard stop are the fleet's: Work's Sessions does not count them.
  const queue = useCodeQueue();
  const total = work || queue ? 0 : hardStops;
  const [more, setMore] = useState(false);
  const [adding, setAdding] = useState(false);
  const primary = primaryItems(mode);
  const active = activeIn(mode, pathname);
  const underMore = !!active && !primary.includes(active);
  // A release waits inside the sheet: a dot says so on the tab that opens it.
  const update = useUpdateWaiting();
  return (
    <nav aria-label="Main" className="fixed inset-x-0 bottom-0 z-40 border-t bg-background/95 backdrop-blur pb-[env(safe-area-inset-bottom)] lg:hidden">
      <div className="grid h-16 grid-cols-4 items-stretch px-1 pt-0.5">
        {primary.map((item) => (
          <Cell key={item.href} item={item} active={active === item} count={item.icon === "sessions" ? total : undefined} />
        ))}
        <button type="button" className={cn(cell, underMore && "text-link")} aria-haspopup="dialog" aria-expanded={more} onClick={() => setMore(true)}>
          <span className="relative">
            <MenuIcon aria-hidden className="size-[22px]" strokeWidth={underMore ? 2 : 1.75} />
            {update ? <span data-testid="update-dot" aria-hidden className="absolute -top-0.5 -right-1.5 size-2 rounded-full bg-ok ring-2 ring-background" /> : null}
          </span>
          <span>
            More{update ? <span className="sr-only">, a Hive update is available</span> : null}
          </span>
        </button>
      </div>
      <Sheet modal open={more} onOpenChange={setMore}>
        <SheetContent side="bottom" dim className="max-h-[85dvh] overflow-y-auto rounded-t-xl pb-[max(env(safe-area-inset-bottom),1rem)]">
          <SheetHeader className="pb-1">
            <SheetTitle>More</SheetTitle>
            <SheetDescription className="sr-only">Every other page, settings and the status of this machine.</SheetDescription>
          </SheetHeader>
          <div className="grid gap-4 px-4">
            <section aria-label="Mode" className="grid gap-1.5">
              <ModeSwitch rail={false} className="[&_button]:h-10" />
              <p className="px-1 text-xs text-muted-foreground">
                {work ? "An agent works on your files, in a folder you pick." : "Agents build and fix your software projects."}
              </p>
            </section>
            {work ? null : (
              <MoreProjects
                onPick={() => setMore(false)}
                onAdd={() => {
                  setMore(false);
                  setAdding(true);
                }}
              />
            )}
            {moreGroups(mode).map((g, i) => (
              <section key={g.label ?? "group-" + i} aria-label={g.label ?? undefined}>
                {g.label ? <p className="mb-1 px-1 text-xs font-medium text-muted-foreground">{g.label}</p> : null}
                <ul className="grid grid-cols-2 gap-1">
                  {g.items.map((item) => {
                    const Icon = NAV_ICON[item.icon];
                    const on = active === item;
                    return (
                      <li key={item.href}>
                        <Link
                          href={item.href}
                          onClick={() => setMore(false)}
                          aria-current={on ? "page" : undefined}
                          className={cn("flex min-h-11 items-center gap-2.5 rounded-md px-2.5 text-sm font-medium text-foreground hover:bg-muted", on && "bg-accent text-link")}
                        >
                          <Icon aria-hidden className={cn("size-[18px] shrink-0", on ? "text-link" : "text-muted-foreground")} strokeWidth={1.75} />
                          <span className="truncate">{item.label}</span>
                        </Link>
                      </li>
                    );
                  })}
                </ul>
              </section>
            ))}
            {/* Get started sets up projects and their agents: Code's. */}
            {work ? null : (
              <section aria-label="Help">
                <Link
                  href={GET_STARTED_ITEM.href}
                  onClick={() => setMore(false)}
                  aria-current={active === GET_STARTED_ITEM ? "page" : undefined}
                  className={cn("flex min-h-11 items-center gap-2.5 rounded-md px-2.5 text-sm font-medium text-foreground hover:bg-muted", active === GET_STARTED_ITEM && "bg-accent text-link")}
                >
                  <NAV_ICON.start aria-hidden className={cn("size-[18px] shrink-0", active === GET_STARTED_ITEM ? "text-link" : "text-muted-foreground")} strokeWidth={1.75} />
                  <span className="truncate">{GET_STARTED_ITEM.label}</span>
                </Link>
              </section>
            )}
            <section aria-label="You">
              <div className="flex items-center justify-between gap-3 rounded-md border px-3 py-2">
                <Link href={SETTINGS_ITEM.href} onClick={() => setMore(false)} className="flex min-h-9 items-center gap-2.5 text-sm font-medium">
                  <NAV_ICON.settings aria-hidden className="size-[18px] text-muted-foreground" strokeWidth={1.75} />
                  Settings
                </Link>
                <PresenceSwitch />
              </div>
            </section>
            <section aria-label="Status" className="grid gap-2">
              <UpdateNotice />
              <SystemStatus />
              <LiveStatus className="justify-center" />
              <HiveFooter phone />
            </section>
          </div>
        </SheetContent>
      </Sheet>
      <AddProjectDialog open={adding} onOpenChange={setAdding} />
    </nav>
  );
}
