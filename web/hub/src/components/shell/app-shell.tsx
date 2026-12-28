"use client";

import Link from "next/link";
import { usePathname, useSearchParams } from "next/navigation";
import { Fragment, Suspense, useCallback, useEffect, useRef, useState } from "react";
import {
  ChevronDownIcon,
  MessageSquarePlusIcon,
  MoreHorizontalIcon,
  PanelLeftCloseIcon,
  PanelLeftOpenIcon,
  PlusIcon,
  SearchIcon,
  UsersIcon,
} from "lucide-react";
import { Button } from "@/components/ui/button";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from "@/components/ui/tooltip";
import { AskHost } from "@/components/ask/ask-panel";
import { ProjectAvatar } from "@/components/hive/avatar";
import { useInbox } from "@/components/hive/inbox";
import {
  Kbd,
  ShortcutHelp,
  useGlobalShortcuts,
} from "@/components/hive/shortcut-help";
import { useSetupOpen } from "@/components/get-started/use-setup-open";
import { AddProjectDialog } from "@/components/project/project-dialogs";
import { NewTaskDialog } from "@/components/tasks/task-dialogs";
import { WorkSidebarList } from "@/components/work/work-list";
import { openAsk } from "@/components/ask/ask-panel";
import { COMMONS_HINT, projectLabel, type Org } from "@/lib/api";
import { hrefs } from "@/lib/nav";
import { useApi } from "@/lib/use-api";
import { useMode } from "@/lib/use-mode";
import { cn } from "@/lib/utils";
import { AwakeTheme } from "./awake";
import { BottomBar } from "./bottom-bar";
import { CommandPaletteHost, setPaletteOpen } from "./command-palette";
import { CrumbsProvider, useCodeQueue, useCurrentCrumbs } from "./crumbs";
import { ShareProvider } from "@/components/share/share";
import { documentTitle } from "./crumbs-state";
import { holdTitle } from "./hold-title";
import { ModeSwitch } from "./mode-switch";
import { NAV_ICON } from "./nav-icons";
import {
  GET_STARTED_ITEM,
  machineName,
  MORE_GROUPS,
  PRIMARY_ITEMS,
  shortcutWords,
  WORK_ITEMS,
  WORK_SIDE_ITEMS,
  type NavItem,
} from "./nav-items";
import { OwnerNotifier } from "./owner-notifier";
import { OwnerRow } from "./owner-row";
import { HiveMark } from "./hive-mark";
import { RailTip } from "./rail-tip";
import { sidebarToggleLabel } from "./sidebar-state";
import { SystemStatus } from "./system-status";
import { PhoneBar, TopBar, TOPBAR_H } from "./top-bar";
import { UpdateBanner, UpdateNotice } from "./update-banner";
import { HiveFooter } from "./hive-footer";
import { useMoreOpen } from "./use-more";
import { useSidebarCollapsed, useSidebarFolded, useSidebarRail } from "./use-sidebar";

const focusRing =
  "focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring";

// ----- header -----------------------------------------------------------------

// The one button that folds the sidebar to its rail and back.
function SidebarToggle() {
  const [collapsed, setCollapsed] = useSidebarCollapsed();
  // Folded for the side column and not by choice: the button has nothing to
  // do until the column closes, and says so.
  const held = useSidebarFolded() && !collapsed;
  const label = held ? "The sidebar opens again when you close the side column" : sidebarToggleLabel(collapsed);
  return (
    <Tooltip>
      <TooltipTrigger asChild>
        <Button
          variant="ghost"
          size="icon-sm"
          className="text-muted-foreground hover:text-foreground"
          aria-label={label}
          aria-expanded={!collapsed && !held}
          aria-controls="sidebar"
          aria-disabled={held || undefined}
          onClick={() => {
            if (!held) setCollapsed(!collapsed);
          }}
        >
          {/* Both icons render and CSS picks one, so a collapsed reload shows the right arrow before React hydrates. */}
          <PanelLeftCloseIcon aria-hidden className="size-4 collapsed:hidden" />
          <PanelLeftOpenIcon
            aria-hidden
            className="hidden size-4 collapsed:block"
          />
        </Button>
      </TooltipTrigger>
      <TooltipContent side={collapsed || held ? "right" : "bottom"} sideOffset={8}>
        {label}
      </TooltipContent>
    </Tooltip>
  );
}

// The mark, the machine's name and the fold button. On the rail the name goes
// and the button drops under the mark.
function SidebarHeader() {
  const { data: org } = useApi<Org>("org");
  const name = machineName(org?.host);
  return (
    <div className="mx-3 mt-3 mb-2 flex shrink-0 items-center gap-1 collapsed:mx-2 collapsed:flex-col collapsed:items-stretch collapsed:gap-1">
      <Link
        href="/"
        className={cn(
          "brand-link flex h-10 min-w-0 flex-1 items-center gap-2.5 rounded-md px-1.5 collapsed:justify-center collapsed:px-0",
          focusRing,
        )}
        // The name holds the two lines the link shows, in their order
        // (WCAG 2.5.3), then where it leads.
        aria-label={"Hive, " + name + ": home"}
      >
        <HiveMark />
        <span className="min-w-0 collapsed:sr-only">
          <span className="block truncate text-base font-semibold leading-tight tracking-tight">
            Hive
          </span>{" "}
          <span
            className="block truncate text-xs leading-tight text-muted-foreground"
            title={org?.host || undefined}
          >
            {name}
          </span>
        </span>
      </Link>
      <div className="flex shrink-0 justify-center">
        <SidebarToggle />
      </div>
    </div>
  );
}

// ----- New -----------------------------------------------------------------

// The one ink button: start a session, give a task, add a project. In Work
// there are no tasks, so it starts a session and that is all (a Work project
// is made from the Projects heading under it).
function NewMenu({ onAddProject }: { onAddProject: () => void }) {
  const [task, setTask] = useState(false);
  const pathname = usePathname();
  const params = useSearchParams();
  const [mode] = useMode();
  const project = pathname.startsWith("/project")
    ? params.get("slug") || undefined
    : undefined;
  if (mode === "work")
    return (
      <RailTip label="New session" hint="Ask an agent to work on your files">
        <Button
          asChild
          className="h-9 w-full justify-start gap-2 px-3 collapsed:w-9 collapsed:justify-center collapsed:px-0"
        >
          <Link href={hrefs.conversations()} aria-label="New session">
            <PlusIcon aria-hidden className="size-4" strokeWidth={2.25} />
            <span className="collapsed:sr-only">New session</span>
          </Link>
        </Button>
      </RailTip>
    );
  return (
    <>
      <DropdownMenu>
        <RailTip label="New" hint="A session, a task or a project">
          <DropdownMenuTrigger asChild>
            <Button
              className="h-9 w-full justify-start gap-2 px-3 collapsed:w-9 collapsed:justify-center collapsed:px-0"
              aria-label="New"
            >
              <PlusIcon aria-hidden className="size-4" strokeWidth={2.25} />
              <span className="collapsed:sr-only">New</span>
            </Button>
          </DropdownMenuTrigger>
        </RailTip>
        <DropdownMenuContent align="start" className="w-60 p-1.5">
          <DropdownMenuItem asChild className="min-h-10 gap-2.5 rounded-md">
            <Link href={hrefs.conversations() + "?new=1"}>
              <MessageSquarePlusIcon
                aria-hidden
                className="size-4 text-muted-foreground"
              />
              <span className="min-w-0">
                <span className="block font-medium">New session</span>
                <span className="block truncate text-xs text-muted-foreground">
                  Ask an agent to do something
                </span>
              </span>
            </Link>
          </DropdownMenuItem>
          <DropdownMenuItem
            className="min-h-10 gap-2.5 rounded-md"
            onSelect={() => setTask(true)}
          >
            <NAV_ICON.tasks
              aria-hidden
              className="size-4 text-muted-foreground"
            />
            <span className="min-w-0">
              <span className="block font-medium">New task</span>
              <span className="block truncate text-xs text-muted-foreground">
                Work for a project&apos;s lead to plan
              </span>
            </span>
          </DropdownMenuItem>
          <DropdownMenuSeparator />
          <DropdownMenuItem
            className="min-h-10 gap-2.5 rounded-md"
            onSelect={onAddProject}
          >
            <PlusIcon aria-hidden className="size-4 text-muted-foreground" />
            <span className="min-w-0">
              <span className="block font-medium">Add project</span>
              <span className="block truncate text-xs text-muted-foreground">
                A folder you have, or a new one
              </span>
            </span>
          </DropdownMenuItem>
        </DropdownMenuContent>
      </DropdownMenu>
      <NewTaskDialog open={task} onOpenChange={setTask} project={project} />
    </>
  );
}

// A muted row that opens the command palette.
function SearchRow() {
  return (
    <RailTip label="Search Hive" hint="⌘K">
      <button
        type="button"
        data-palette-trigger=""
        onClick={(e) => setPaletteOpen(true, e.currentTarget)}
        // The shortcut is in aria-keyshortcuts; the hint beside the word is visual.
        aria-haspopup="dialog"
        aria-keyshortcuts="Control+k Meta+k"
        className={cn(
          "flex h-9 w-full items-center gap-2 rounded-md border border-input bg-background px-2.5 text-sm text-muted-foreground transition-colors hover:bg-muted hover:text-foreground motion-reduce:transition-none collapsed:w-9 collapsed:justify-center collapsed:border-0 collapsed:bg-transparent collapsed:px-0",
          focusRing,
        )}
      >
        <SearchIcon
          aria-hidden
          className="size-4 shrink-0"
          strokeWidth={1.75}
        />
        <span className="min-w-0 flex-1 truncate text-left collapsed:sr-only">
          Search Hive
        </span>
        <Kbd className="collapsed:hidden" aria-hidden>
          ⌘K
        </Kbd>
      </button>
    </RailTip>
  );
}

// ----- nav ------------------------------------------------------------------

// The bell or queue already shows the number; a project only needs a dot.
function Waiting({ n }: { n: number }) {
  return (
    <span
      className="size-2 shrink-0 rounded-full bg-you collapsed:absolute collapsed:top-1.5 collapsed:right-1.5 collapsed:size-1.5"
      aria-label={n + " waiting"}
      role="img"
    />
  );
}

const navRow =
  "group relative flex h-8 items-center gap-3 rounded-md px-2.5 text-sm font-medium text-muted-foreground transition-colors duration-120 ease-out-soft hover:bg-muted hover:text-foreground motion-reduce:transition-none collapsed:w-9 collapsed:justify-center collapsed:px-0";
const navOn = "bg-accent text-foreground hover:bg-accent";

function NavLink({
  item,
  active,
}: {
  item: NavItem;
  active: boolean;
}) {
  const collapsed = useSidebarRail();
  const Icon = NAV_ICON[item.icon];
  const words = shortcutWords(item);
  return (
    <RailTip
      label={item.label}
      hint={words ? item.hint + " · " + words : item.hint}
    >
      <Link
        href={item.href}
        aria-current={active ? "page" : undefined}
        title={
          collapsed
            ? undefined
            : words
              ? item.hint + " (" + words + ")"
              : item.hint
        }
        className={cn(navRow, focusRing, active && navOn)}
      >
        {active ? (
          <span aria-hidden className="brand-bar absolute inset-y-1.5 left-0" />
        ) : null}
        <Icon
          aria-hidden
          className={cn(
            "size-[18px] shrink-0",
            active
              ? "text-link"
              : "text-muted-foreground group-hover:text-foreground",
          )}
          strokeWidth={1.75}
        />
        <span className="min-w-0 flex-1 truncate collapsed:sr-only">
          {item.label}
        </span>
      </Link>
    </RailTip>
  );
}

// The sidebar keeps to what a new owner needs: Sessions and Tasks, then the
// projects (rendered live from the org, passed in as `projects`), then one
// "More" fold holding every other page (Knowledge and System). The fold
// opens by itself on a page that lives in it, and remembers the owner's
// choice; on the rail it is a menu. Get started joins Sessions and Tasks
// while the machine is being set up, and is the last row of More afterwards
// (and while the setup is still being read, so the rows do not jump).
//
// In Work the sidebar reads like a chat program's: Files, Tools and Memory
// (WORK_SIDE_ITEMS), then the Work projects as folders and every session
// under the day or month it last moved (WorkSidebarList). The list is the
// sessions, so Sessions has no row there; the folded rail has no room for a
// list and keeps the Sessions icon instead. Both navigations are in the
// first markup and CSS shows the one <html data-mode> names, so a reload in
// Work never paints Code's rows for a frame; once the mode is read the
// other one is not rendered.
function NavGroups({
  pathname,
  projects,
}: {
  pathname: string;
  projects: React.ReactNode;
}) {
  const [mode] = useMode();
  return (
    <>
      <nav aria-label="Your work" className="in-code:hidden">
        <ul className="grid gap-0.5">
          {/* The rail's way to the sessions; the open sidebar lists them below. */}
          <li className="hidden collapsed:block">
            <NavLink item={WORK_ITEMS[0]} active={WORK_ITEMS[0].match(pathname)} />
          </li>
          {WORK_SIDE_ITEMS.map((n) => (
            <li key={n.href}>
              <NavLink item={n} active={n.match(pathname)} />
            </li>
          ))}
        </ul>
      </nav>
      {mode === "work" ? (
        <div className="contents in-code:hidden">
          <Suspense fallback={null}>
            <WorkSidebarList />
          </Suspense>
        </div>
      ) : null}
      {mode === "code" ? (
        <div className="contents in-work:hidden">
          <CodeNav pathname={pathname} projects={projects} />
        </div>
      ) : null}
    </>
  );
}

function CodeNav({
  pathname,
  projects,
}: {
  pathname: string;
  projects: React.ReactNode;
}) {
  const queue = useCodeQueue();
  const [task, setTask] = useState(false);
  const settingUp = useSetupOpen() === true;
  return (
    <>
      <nav aria-label="Your work">
        <ul className="grid gap-0.5">
          {PRIMARY_ITEMS.map((n) => (
            <li key={n.href} className="relative">
              <NavLink
                item={n}
                active={n.match(pathname)}
              />
              {!queue && n.icon === "sessions" ? (
                <Button asChild variant="ghost" size="icon-sm" className="absolute inset-y-0 right-0 text-muted-foreground collapsed:hidden">
                  <Link aria-label="New session" title="New session" href={hrefs.conversations() + "?new=1"}>
                    <PlusIcon aria-hidden className="size-4" />
                  </Link>
                </Button>
              ) : null}
              {n.icon === "tasks" ? (
                <Button
                  variant="ghost"
                  size="icon-sm"
                  aria-label="New task"
                  title="New task"
                  className="absolute inset-y-0 right-0 text-muted-foreground collapsed:hidden"
                  onClick={() => setTask(true)}
                >
                  <PlusIcon aria-hidden className="size-4" />
                </Button>
              ) : null}
            </li>
          ))}
          {settingUp ? (
            <li>
              <NavLink item={GET_STARTED_ITEM} active={GET_STARTED_ITEM.match(pathname)} />
            </li>
          ) : null}
        </ul>
      </nav>
      <NewTaskDialog open={task} onOpenChange={setTask} />
      {projects}
      <MoreNav pathname={pathname} withGetStarted={!settingUp} />
    </>
  );
}

const MORE_ITEMS = MORE_GROUPS.flatMap((g) => g.items);

function MoreNav({ pathname, withGetStarted }: { pathname: string; withGetStarted: boolean }) {
  const [stored, setOpen] = useMoreOpen();
  const items = withGetStarted ? [...MORE_ITEMS, GET_STARTED_ITEM] : MORE_ITEMS;
  const here = items.some((n) => n.match(pathname));
  const open = stored || here;
  return (
    <nav aria-label="More">
      {/* Open sidebar: a fold. */}
      <button
        type="button"
        aria-expanded={open}
        aria-controls="sidebar-more"
        onClick={() => setOpen(!open)}
        className={cn(
          "flex h-8 w-full items-center gap-3 rounded-md px-2.5 text-sm font-medium text-muted-foreground transition-colors hover:bg-muted hover:text-foreground motion-reduce:transition-none collapsed:hidden",
          focusRing,
        )}
      >
        <MoreHorizontalIcon
          aria-hidden
          className="size-[18px] shrink-0"
          strokeWidth={1.75}
        />
        <span className="min-w-0 flex-1 truncate text-left">More</span>
        <ChevronDownIcon
          aria-hidden
          className={cn(
            "size-4 shrink-0 transition-transform motion-reduce:transition-none",
            open ? "rotate-0" : "-rotate-90",
          )}
        />
      </button>
      {open ? (
        <ul id="sidebar-more" className="mt-0.5 grid gap-0.5 collapsed:hidden">
          {items.map((n) => (
            <li key={n.href}>
              <NavLink item={n} active={n.match(pathname)} />
            </li>
          ))}
        </ul>
      ) : null}
      {/* The rail: one button with every other page in a menu. */}
      <div aria-hidden className="mx-2 mb-2 hidden border-t collapsed:block" />
      <DropdownMenu>
        <RailTip label="More" hint="Records, runs, machines and the rest">
          <DropdownMenuTrigger asChild>
            <button
              type="button"
              aria-label="More pages"
              className={cn(navRow, focusRing, "hidden collapsed:flex", here && navOn)}
            >
              <MoreHorizontalIcon
                aria-hidden
                className={cn("size-[18px] shrink-0", here ? "text-link" : "")}
                strokeWidth={1.75}
              />
            </button>
          </DropdownMenuTrigger>
        </RailTip>
        <DropdownMenuContent side="right" align="start" className="w-56 p-1.5">
          {MORE_GROUPS.map((g, gi) => (
            <Fragment key={g.label}>
              {gi > 0 ? <DropdownMenuSeparator /> : null}
              {g.items.map((n) => {
                const Icon = NAV_ICON[n.icon];
                return (
                  <DropdownMenuItem key={n.href} asChild className="gap-2.5">
                    <Link href={n.href} aria-current={n.match(pathname) ? "page" : undefined}>
                      <Icon aria-hidden className="size-4 text-muted-foreground" />
                      {n.label}
                    </Link>
                  </DropdownMenuItem>
                );
              })}
            </Fragment>
          ))}
          {withGetStarted ? (
            <>
              <DropdownMenuSeparator />
              <DropdownMenuItem asChild className="gap-2.5">
                <Link href={GET_STARTED_ITEM.href} aria-current={GET_STARTED_ITEM.match(pathname) ? "page" : undefined}>
                  <NAV_ICON.start aria-hidden className="size-4 text-muted-foreground" />
                  {GET_STARTED_ITEM.label}
                </Link>
              </DropdownMenuItem>
            </>
          ) : null}
        </DropdownMenuContent>
      </DropdownMenu>
    </nav>
  );
}

// ----- projects -----------------------------------------------------------

function ProjectRow({
  slug,
  name,
  current,
  waiting,
}: {
  slug: string;
  name: string;
  current: boolean;
  waiting: number;
}) {
  const [task, setTask] = useState(false);
  return (
    <li>
      <div
        className={cn(
          "group relative flex h-8 items-center rounded-md text-sm text-muted-foreground transition-colors hover:bg-muted hover:text-foreground motion-reduce:transition-none collapsed:w-9 collapsed:justify-center",
          current && navOn,
        )}
      >
        {current ? (
          <span aria-hidden className="brand-bar absolute inset-y-1.5 left-0" />
        ) : null}
        <RailTip
          label={name}
          hint={waiting ? waiting + " waiting for you" : undefined}
        >
          <Link
            href={hrefs.project(slug)}
            aria-current={current ? "page" : undefined}
            title={name !== slug ? slug : undefined}
            className={cn(
              "flex h-8 min-w-0 flex-1 items-center gap-2.5 rounded-md px-2.5 collapsed:justify-center collapsed:px-0",
              focusRing,
            )}
          >
            <ProjectAvatar slug={slug} name={name} size={20} />
            <span className="min-w-0 flex-1 truncate collapsed:sr-only">
              {name}
            </span>
            {waiting ? <Waiting n={waiting} /> : null}
          </Link>
        </RailTip>
        <DropdownMenu>
          <DropdownMenuTrigger asChild>
            <Button
              variant="ghost"
              size="icon-xs"
              className="mr-1 shrink-0 text-muted-foreground opacity-0 transition-opacity group-hover:opacity-100 group-focus-within:opacity-100 data-[state=open]:opacity-100 collapsed:hidden"
              aria-label={"More for " + name}
            >
              <MoreHorizontalIcon aria-hidden className="size-4" />
            </Button>
          </DropdownMenuTrigger>
          <DropdownMenuContent align="start" className="w-48 p-1.5">
            <DropdownMenuItem onSelect={() => setTask(true)}>
              New task
            </DropdownMenuItem>
            <DropdownMenuItem asChild>
              <Link href={hrefs.project(slug, "board")}>Open board</Link>
            </DropdownMenuItem>
            <DropdownMenuItem asChild>
              <Link href={hrefs.project(slug, "team")}>Project settings</Link>
            </DropdownMenuItem>
          </DropdownMenuContent>
        </DropdownMenu>
      </div>
      <NewTaskDialog open={task} onOpenChange={setTask} project={slug} />
    </li>
  );
}

// The projects on this machine, each with its share of what waits for you.
function SidebarProjects({ onAdd, showCounts }: { onAdd: () => void; showCounts: boolean }) {
  const params = useSearchParams();
  const pathname = usePathname();
  const current = pathname.startsWith("/project")
    ? params.get("slug") || ""
    : "";
  const { data, error } = useApi<Org>("org");
  const inbox = useInbox();
  const projects = data?.projects ?? [];
  const commons = data?.commons;
  return (
    <nav aria-label="Projects">
      <div className="mb-1 flex items-center justify-between pr-1 pl-2.5 collapsed:sr-only">
        <p className="text-xs font-medium text-muted-foreground">Projects</p>
        <Tooltip>
          <TooltipTrigger asChild>
            <Button
              variant="ghost"
              size="icon-xs"
              className="text-muted-foreground hover:text-foreground"
              aria-label="Add a project"
              onClick={onAdd}
            >
              <PlusIcon aria-hidden className="size-3.5" />
            </Button>
          </TooltipTrigger>
          <TooltipContent side="right">Add a project</TooltipContent>
        </Tooltip>
      </div>
      <div aria-hidden className="mx-2 mb-2 hidden border-t collapsed:block" />
      {error && !data ? (
        <div className="px-2.5 py-1.5 text-xs text-muted-foreground collapsed:hidden">
          Projects didn&apos;t load.
        </div>
      ) : null}
      {data && !projects.length ? (
        <div className="px-2.5 py-1.5 text-xs text-muted-foreground collapsed:hidden">
          No projects yet.{" "}
          <button
            type="button"
            className="font-medium text-link underline-offset-2 hover:underline"
            onClick={onAdd}
          >
            Add one
          </button>
        </div>
      ) : null}
      <ul className="grid gap-0.5">
        {projects.map((p) => (
          <ProjectRow
            key={p.slug}
            slug={p.slug}
            name={projectLabel(p)}
            current={current === p.slug}
            waiting={showCounts ? inbox.forProject(p.slug).total : 0}
          />
        ))}
        {commons ? (
          <li>
            <RailTip label="Shared board" hint={COMMONS_HINT}>
              <Link
                href={hrefs.project(commons.slug)}
                aria-current={current === commons.slug ? "page" : undefined}
                title={COMMONS_HINT}
                className={cn(
                  "group relative flex h-8 items-center gap-2.5 rounded-md px-2.5 text-sm text-muted-foreground transition-colors hover:bg-muted hover:text-foreground motion-reduce:transition-none collapsed:w-9 collapsed:justify-center collapsed:px-0",
                  focusRing,
                  current === commons.slug && navOn,
                )}
              >
                {current === commons.slug ? (
                  <span
                    aria-hidden
                    className="brand-bar absolute inset-y-1.5 left-0"
                  />
                ) : null}
                <span
                  aria-hidden
                  className="inline-flex size-5 shrink-0 items-center justify-center rounded-md bg-muted text-muted-foreground"
                >
                  <UsersIcon className="size-3" />
                </span>
                <span className="min-w-0 flex-1 truncate collapsed:sr-only">
                  Shared board
                </span>
                {commons.questions_open ? (
                  <Waiting n={commons.questions_open} />
                ) : null}
              </Link>
            </RailTip>
          </li>
        ) : null}
      </ul>
    </nav>
  );
}

// ----- title ----------------------------------------------------------------

// Each page names itself in the browser tab ("Tasks · Hive", "demo-app · Hive")
// from its crumbs, so tabs, history and screen readers can tell pages apart.
function DocumentTitle() {
  const crumbs = useCurrentCrumbs();
  const wanted = documentTitle(crumbs);
  // On a fresh load Next writes the layout's metadata title ("Hive") into
  // <title> just after this effect ran, and the tab kept saying "Hive";
  // holdTitle puts the page's name back.
  useEffect(() => holdTitle(wanted), [wanted]);
  return null;
}

// ----- shell ----------------------------------------------------------------

function Sidebar({ pathname }: { pathname: string }) {
  const [adding, setAdding] = useState(false);
  const settingsActive = pathname.startsWith("/settings");
  // The pages that fill the window and so have no banner above them.
  const chat = pathname === "/chat" || pathname === "/" || pathname.startsWith("/chat/");
  const onAdd = useCallback(() => setAdding(true), []);
  const sp = useSearchParams();
  const slug = sp.get("slug") || "";
  // The Sessions landing carries its own broken-strip with the fix buttons;
  // the sidebar's line would only say it twice there.
  const landing =
    (pathname === "/chat" || pathname === "/chat/" || pathname === "/") &&
    !sp.get("id") &&
    !sp.get("task");
  const [mode] = useMode();
  const rail = useSidebarRail();
  const navBox = useRef<HTMLDivElement>(null);
  // On a short window the list scrolls; keep the page you are on in sight,
  // so Automations or Insights don't open with their own item below the
  // fold. The projects arrive after the first paint and push System down,
  // so it looks again as the list fills in - for a few seconds, and never
  // once the owner has scrolled it. The list scrolls itself, never the page.
  useEffect(() => {
    const box = navBox.current;
    if (!box) return;
    let touched = false;
    const reveal = () => {
      const on = box.querySelector<HTMLElement>('[aria-current="page"]');
      if (touched || !on) return;
      const b = box.getBoundingClientRect();
      const r = on.getBoundingClientRect();
      if (r.top < b.top) box.scrollTop -= b.top - r.top + 12;
      else if (r.bottom > b.bottom) box.scrollTop += r.bottom - b.bottom + 12;
    };
    const touch = () => {
      touched = true;
    };
    reveal();
    const mo = new MutationObserver(reveal);
    mo.observe(box, { childList: true, subtree: true });
    const stop = window.setTimeout(() => mo.disconnect(), 4000);
    box.addEventListener("wheel", touch, { passive: true });
    box.addEventListener("touchmove", touch, { passive: true });
    return () => {
      mo.disconnect();
      window.clearTimeout(stop);
      box.removeEventListener("wheel", touch);
      box.removeEventListener("touchmove", touch);
    };
  }, [pathname, slug]);
  return (
    <aside
      id="sidebar"
      aria-label="Sidebar"
      className="fixed inset-y-0 left-0 z-40 hidden w-[264px] flex-col border-r border-sidebar-border bg-sidebar pt-[env(safe-area-inset-top)] transition-[width] duration-200 ease-out-soft motion-reduce:transition-none lg:flex collapsed:w-16"
    >
      <SidebarHeader />
      {/* Code | Work, for the whole console: what the pages below are about. */}
      <Suspense fallback={<div className="mx-3 mb-3 h-9 rounded-lg bg-muted collapsed:mx-auto collapsed:h-[76px] collapsed:w-10" />}>
        <ModeSwitch className="mx-3 mb-3 collapsed:mx-auto" showConnect={mode === "work"} />
      </Suspense>
      <div className="grid gap-2 px-3 pb-3 collapsed:justify-items-center collapsed:px-2">
        <Suspense
          fallback={
            <div className="h-9 rounded-md bg-primary/80 collapsed:w-9" />
          }
        >
          {mode === "work" || rail ? <NewMenu onAddProject={onAdd} /> : null}
        </Suspense>
        <SearchRow />
      </div>
      <div ref={navBox} className="scroll-thin scroll-shade-y flex min-h-0 flex-1 flex-col gap-4 overflow-y-auto px-3 pt-1 pb-4 collapsed:items-center collapsed:gap-3 collapsed:px-2">
        <NavGroups
          pathname={pathname}
          projects={
            <Suspense fallback={null}>
              <SidebarProjects onAdd={onAdd} showCounts={!chat} />
            </Suspense>
          }
        />
      </div>
      <div className="grid shrink-0 gap-2 border-t border-sidebar-border px-3 pt-3 pb-2.5 collapsed:justify-items-center collapsed:px-2">
        {landing ? null : <SystemStatus problemsOnly />}
        {/* Sessions carries no banner over its page: the release is said here. */}
        {chat ? <UpdateNotice /> : null}
        <OwnerRow active={settingsActive} />
        <HiveFooter />
      </div>
      <AddProjectDialog open={adding} onOpenChange={setAdding} />
    </aside>
  );
}

export function AppShell({ children }: { children: React.ReactNode }) {
  const pathname = usePathname();
  const [help, setHelp] = useState(false);
  const onSearch = useCallback(() => setPaletteOpen(true), []);
  const onAsk = useCallback(() => openAsk(), []);
  const onHelp = useCallback(() => setHelp(true), []);
  useGlobalShortcuts({ onSearch, onAsk, onHelp });
  const chat = pathname === "/chat" || pathname.startsWith("/chat/");
  return (
    <CrumbsProvider>
      {/* The whole page, top bar included, moves over for the side column (a form, a wizard, a thing opened to read: ui/panel.tsx), so nothing lies on top of it. --dock-w is 0 while the column is closed. */}
      <ShareProvider>
      <div
        className="flex min-h-dvh min-w-0 flex-1 flex-col pl-[env(safe-area-inset-left)] pr-[env(safe-area-inset-right)] lg:pr-0 lg:pl-[264px] lg:transition-[padding] lg:duration-200 lg:ease-out-soft motion-reduce:transition-none collapsed:lg:pl-16 min-[80rem]:pr-(--dock-w)"
        style={{ "--topbar-h": TOPBAR_H } as React.CSSProperties}
      >
        <Suspense fallback={null}>
          <CommandPaletteHost />
          <AskHost />
          <DocumentTitle />
          <AwakeTheme />
          <OwnerNotifier />
        </Suspense>
        <a
          href="#main"
          className="sr-only focus:not-sr-only focus:fixed focus:top-3 focus:left-3 focus:z-[60] focus:rounded-md focus:bg-primary focus:px-4 focus:py-3 focus:text-primary-foreground focus:shadow-pop"
        >
          Skip to content
        </a>

        <Suspense fallback={null}>
          <Sidebar pathname={pathname} />
        </Suspense>

        <Suspense fallback={<div className="hidden h-(--topbar-h) lg:block" />}>
          <TopBar onHelp={onHelp} />
          <PhoneBar />
        </Suspense>

        {/* Chat reads like an app, not a page: a transcript between two side columns wants the room (tighter margins, a wider cap), and it fits the window. */}
        <main
          id="main"
          tabIndex={-1}
          className={cn(
            "mx-auto w-full min-w-0 flex-1 px-4 pb-[calc(6rem+env(safe-area-inset-bottom))] outline-none sm:px-6 lg:px-10 lg:pb-14 docked:min-[80rem]:px-6",
            chat ? "max-w-[1680px] lg:px-6 lg:pb-4" : "max-w-[1240px]",
          )}
        >
          {/* A newer Hive release, when the daily check found one (update.latest_url). Chat fits the window, so it goes without. */}
          {chat ? null : <UpdateBanner />}
          {children}
        </main>

        <Suspense fallback={null}>
          <BottomBar />
        </Suspense>
        <ShortcutHelp open={help} onOpenChange={setHelp} />
      </div>
      </ShareProvider>
    </CrumbsProvider>
  );
}
