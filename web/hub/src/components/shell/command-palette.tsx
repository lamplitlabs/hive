"use client";

import { useRouter } from "next/navigation";
import {
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  useSyncExternalStore,
} from "react";
import {
  ArrowDownIcon,
  ArrowUpIcon,
  BookOpenIcon,
  PanelsTopLeftIcon,
  BotMessageSquareIcon,
  BrainIcon,
  CalendarClockIcon,
  ChartLineIcon,
  ClipboardCheckIcon,
  CornerDownLeftIcon,
  FilesIcon,
  FolderIcon,
  GavelIcon,
  HistoryIcon,
  HomeIcon,
  InboxIcon,
  MessageSquareIcon,
  ListTodoIcon,
  MessagesSquareIcon,
  PlugIcon,
  PlugZapIcon,
  RocketIcon,
  CirclePauseIcon,
  MessageSquarePlusIcon,
  ScrollTextIcon,
  SearchIcon,
  ServerIcon,
  SettingsIcon,
  SparklesIcon,
  UsersIcon,
  VoteIcon,
} from "lucide-react";
import { openAsk } from "@/components/ask/ask-panel";
import { Button } from "@/components/ui/button";
import {
  CommandDialog,
  CommandEmpty,
  CommandGroup,
  CommandInput,
  CommandItem,
  CommandList,
  CommandSeparator,
  CommandShortcut,
} from "@/components/ui/command";
import { hrefs, PROJECT_TABS, type ProjectCanonicalTab } from "@/lib/nav";
import { CONNECT_PROVIDER_EVENT } from "@/lib/providers";
import { useApi } from "@/lib/use-api";
import { useDebounced } from "@/lib/use-debounced";
import { modeLabel, otherMode, switchWords } from "@/lib/mode";
import { MODE_ICON, useSwitchMode } from "./mode-switch";
import { FILES_ITEM } from "./nav-items";
import { paletteRecords, paletteTasks, PALETTE_FOUND } from "./palette-state";
import { recordKindWord } from "@/lib/words";
import { cn } from "@/lib/utils";
import { projectLabel, tasksPath, type Org, type RecordsPayload, type TasksPayload } from "@/lib/api";

const itemIcon = "size-4 text-muted-foreground";
const groupStyle =
  "**:[[cmdk-group-heading]]:font-medium **:[[cmdk-group-heading]]:normal-case";
const itemStyle = "min-h-10 gap-3 rounded-lg px-2.5 py-2";
const shortcutStyle = "max-w-24 shrink-0 truncate tracking-normal sm:max-w-36";
const keyStyle =
  "inline-flex h-5 min-w-5 items-center justify-center rounded border border-border/70 bg-background px-1 font-mono text-xs";
const projectTabIcon: Record<ProjectCanonicalTab, typeof HomeIcon> = {
  overview: HomeIcon,
  "for-you": InboxIcon,
  work: ListTodoIcon,
  board: MessagesSquareIcon,
  evolution: SparklesIcon,
  team: UsersIcon,
  rules: GavelIcon,
  history: HistoryIcon,
};
const projectTabs = PROJECT_TABS as {
  id: ProjectCanonicalTab;
  label: string;
}[];

// One palette per page. The host (mounted once by the shell) owns the dialog;
// any number of triggers - the sidebar's search row, the phone header's
// magnifier - open it. The ⌘K / Ctrl-K shortcut lives in the shell's
// useGlobalShortcuts, which calls togglePalette(), so one key press reaches
// one listener.
const listeners = new Set<() => void>();
let isOpen = false;
let opener: HTMLElement | null = null;
export function setPaletteOpen(open: boolean, from?: HTMLElement | null) {
  if (open && !isOpen)
    opener =
      from ??
      (document.activeElement instanceof HTMLElement &&
      document.activeElement !== document.body
        ? document.activeElement
        : null);
  isOpen = open;
  listeners.forEach((l) => l());
}
function subscribe(cb: () => void) {
  listeners.add(cb);
  return () => {
    listeners.delete(cb);
  };
}
export function togglePalette() {
  setPaletteOpen(!isOpen);
}
const usePaletteOpen = () =>
  useSyncExternalStore(
    subscribe,
    () => isOpen,
    () => false,
  );

// The trigger: `sidebar` is the full-width search field in the desktop
// sidebar; `icon` is the magnifier in the phone header. Extra props reach the
// button, so a tooltip (the sidebar's rail) can wrap it.
export function CommandPalette({
  variant = "sidebar",
  className,
  ...props
}: Omit<React.ComponentProps<typeof Button>, "variant" | "size"> & {
  variant?: "sidebar" | "icon";
}) {
  const open = usePaletteOpen();
  return (
    <Button
      {...props}
      data-palette-trigger=""
      variant={variant === "icon" ? "ghost" : "outline"}
      size={variant === "icon" ? "icon" : "default"}
      className={cn(
        variant === "icon"
          ? "size-10 text-muted-foreground"
          : "h-9 w-full justify-start gap-2 px-2.5 font-normal text-muted-foreground collapsed:justify-center collapsed:px-0",
        className,
      )}
      onClick={(event) => {
        props.onClick?.(event);
        setPaletteOpen(true, event.currentTarget);
      }}
      aria-label="Search (Control or Command K)"
      aria-haspopup="dialog"
      aria-expanded={open}
      aria-keyshortcuts="Control+k Meta+k"
    >
      <SearchIcon aria-hidden="true" className="size-4" />
      {variant === "sidebar" ? (
        <>
          <span className="collapsed:sr-only">Search</span>
          <kbd
            aria-hidden="true"
            className="pointer-events-none ml-auto inline-flex shrink-0 items-center rounded border bg-muted px-1.5 py-0.5 font-mono text-xs text-muted-foreground collapsed:hidden"
          >
            ⌘K
          </kbd>
        </>
      ) : null}
    </Button>
  );
}

// ⌘K / Ctrl-K: jump to a project (and its tabs), a task, a record, or a page.
export function CommandPaletteHost() {
  const open = usePaletteOpen();
  const setOpen = useCallback((o: boolean) => setPaletteOpen(o), []);
  const router = useRouter();
  // What is typed, so "Ask" can take the words as the question; forgotten on close.
  const [query, setQuery] = useState("");
  const [wasOpenFor, setWasOpenFor] = useState(open);
  if (open !== wasOpenFor) {
    setWasOpenFor(open);
    if (!open) setQuery("");
  }
  const {
    data: org,
    error: orgError,
    loading: orgLoading,
  } = useApi<Org>("org", { refresh: 60000 });
  const {
    data: records,
    error: recordsError,
    loading: recordsLoading,
  } = useApi<RecordsPayload>(open ? "records" : null, { refresh: false });
  // The open tasks, newest change first: what a jump is most often to.
  // Finished ones are not loaded; typed words look them up at the hub.
  const {
    data: tasks,
    error: tasksError,
    loading: tasksLoading,
  } = useApi<TasksPayload>(open ? tasksPath({ status: "active" }) : null, {
    refresh: false,
  });
  const typed = query.trim();
  const paused = useDebounced(typed, 200);
  const { data: found } = useApi<TasksPayload>(
    open && typed.length >= 2 && paused === typed
      ? tasksPath({ q: typed, limit: PALETTE_FOUND })
      : null,
    { refresh: false },
  );
  const taskRows = useMemo(
    () => paletteTasks(tasks?.tasks, found?.tasks),
    [tasks, found],
  );
  // The hub also looks in a task's brief, which the list below does not
  // show: what it found for the typed words stays listed whatever the
  // palette's own filter makes of the title.
  const foundKeys = useMemo(
    () => new Set((found?.tasks ?? []).map((t) => t.project + ":" + t.id)),
    [found],
  );
  const recordRows = useMemo(
    () => paletteRecords(records?.records, typed),
    [records, typed],
  );

  // On close, back to whatever opened it, or to the trigger that is on screen.
  const wasOpen = useRef(false);
  useEffect(() => {
    if (open) {
      wasOpen.current = true;
      return;
    }
    if (!wasOpen.current) return;
    wasOpen.current = false;
    const target = opener;
    opener = null;
    const visibleTrigger = [
      ...document.querySelectorAll<HTMLElement>("[data-palette-trigger]"),
    ].find((el) => el.offsetParent !== null);
    (target?.isConnected ? target : visibleTrigger)?.focus({
      preventScroll: true,
    });
  }, [open]);

  const projects = useMemo(
    () => [...(org?.projects ?? []), ...(org?.commons ? [org.commons] : [])],
    [org],
  );
  const loading = orgLoading || recordsLoading || tasksLoading;
  const errors = [
    { source: "Projects", error: orgError },
    { source: "Tasks", error: tasksError },
    { source: "Records", error: recordsError },
  ].filter((source) => source.error);
  const go = (href: string) => {
    setOpen(false);
    router.push(href);
  };
  // Code or Work: the palette flips the console the way the sidebar's switch does.
  const [mode, flipMode] = useSwitchMode();
  const OtherModeIcon = MODE_ICON[otherMode(mode)];
  const ask = () => {
    const question = query.trim();
    setOpen(false);
    openAsk(question);
  };

  return (
    <>
      <CommandDialog
        open={open}
        onOpenChange={setOpen}
        title="Search"
        description="Find a project, task, record or page, or ask a question. Use the arrow keys to choose and Enter to open."
        showCloseButton
        className="rounded-xl! shadow-pop sm:max-w-2xl [&_[data-slot=command-input-wrapper]]:pr-14"
      >
        <CommandInput
          aria-label="Search projects, tasks, records and pages"
          placeholder="Search projects, tasks, records and pages…"
          autoComplete="off"
          spellCheck={false}
          value={query}
          onValueChange={setQuery}
        />
        <CommandList
          aria-label="Search results"
          className="scroll-thin max-h-[min(28rem,55dvh)] scroll-py-2 p-1"
        >
          <CommandEmpty className="px-6 py-10">
            <SearchIcon
              aria-hidden="true"
              className="mx-auto mb-3 size-6 text-muted-foreground/60"
            />
            <p className="font-medium">
              {loading ? "Looking…" : "Nothing matches that"}
            </p>
            <p className="mt-1 text-xs text-muted-foreground">
              {loading
                ? "Results appear as they arrive."
                : errors.length
                  ? "Some results couldn't load. See below."
                  : "Try a project name, a task like TASK-002, a record like ADR-004, or a page."}
            </p>
          </CommandEmpty>
          <CommandGroup heading="Ask" className={groupStyle}>
            <CommandItem
              value={"ask a question " + query}
              keywords={["chat", "session", "answer", "help"]}
              className={itemStyle}
              onSelect={ask}
            >
              <BotMessageSquareIcon aria-hidden="true" className={itemIcon} />
              <span className="truncate">
                {query.trim()
                  ? "Ask: “" + query.trim() + "”"
                  : "Ask"}
              </span>
              <CommandShortcut className={shortcutStyle}>⌘J</CommandShortcut>
            </CommandItem>
          </CommandGroup>
          <CommandSeparator />
          <CommandGroup heading="Do" className={groupStyle}>
            <CommandItem
              value="new session start an agent chat"
              keywords={["create", "agent", "work"]}
              className={itemStyle}
              onSelect={() => go(mode === "code" ? hrefs.conversations() + "?new=1" : hrefs.conversations())}
            >
              <MessageSquarePlusIcon aria-hidden="true" className={itemIcon} /> Start a session
            </CommandItem>
            <CommandItem
              value={"switch to " + modeLabel(otherMode(mode)).toLowerCase() + " mode"}
              keywords={["code", "work", "mode", "files", "projects", "desk"]}
              className={itemStyle}
              onSelect={() => {
                setOpen(false);
                flipMode(otherMode(mode));
              }}
            >
              <OtherModeIcon aria-hidden="true" className={itemIcon} /> {switchWords(mode)}
              <CommandShortcut className={shortcutStyle}>
                {mode === "work" ? "Your software projects" : "Your files"}
              </CommandShortcut>
            </CommandItem>
            <CommandItem
              value="connect a model provider sign in api key anthropic claude openai gemini copilot ollama models"
              keywords={["provider", "login", "key", "oauth"]}
              className={itemStyle}
              onSelect={() => {
                if (window.location.pathname.startsWith("/settings")) {
                  setOpen(false);
                  window.location.hash = "harness";
                  window.dispatchEvent(new CustomEvent(CONNECT_PROVIDER_EVENT));
                } else go("/settings/?connect=1#harness");
              }}
            >
              <PlugZapIcon aria-hidden="true" className={itemIcon} /> Connect a model provider
            </CommandItem>
            <CommandItem
              value="pause all work stop kill switch resume"
              className={itemStyle}
              onSelect={() => go(hrefs.settings("stop"))}
            >
              <CirclePauseIcon aria-hidden="true" className={itemIcon} /> Pause or resume all work
            </CommandItem>
          </CommandGroup>
          <CommandSeparator />
          <CommandGroup heading="Pages" className={groupStyle}>
            <CommandItem
              value="page sessions home for you inbox waiting decisions questions hard stops"
              className={itemStyle}
              onSelect={() => go(hrefs.conversations())}
            >
              <MessageSquareIcon aria-hidden="true" className={itemIcon} /> Sessions
            </CommandItem>
            <CommandItem
              value="page tasks all projects"
              className={itemStyle}
              onSelect={() => go(hrefs.tasks())}
            >
              <ListTodoIcon aria-hidden="true" className={itemIcon} /> Tasks
            </CommandItem>
            <CommandItem
              value="page votes"
              className={itemStyle}
              onSelect={() => go(hrefs.votes())}
            >
              <VoteIcon aria-hidden="true" className={itemIcon} /> Votes
            </CommandItem>
            <CommandItem
              value="page records"
              className={itemStyle}
              onSelect={() => go(hrefs.records())}
            >
              <BookOpenIcon aria-hidden="true" className={itemIcon} /> Records
            </CommandItem>
            <CommandItem
              value="page artifacts apps checklists trackers reports"
              className={itemStyle}
              onSelect={() => go("/artifacts/")}
            >
              <PanelsTopLeftIcon aria-hidden="true" className={itemIcon} /> Artifacts
            </CommandItem>
            <CommandItem
              value="page reports work reports done tasks evidence releases"
              className={itemStyle}
              onSelect={() => go(hrefs.reports())}
            >
              <ClipboardCheckIcon aria-hidden="true" className={itemIcon} /> Reports
            </CommandItem>
          </CommandGroup>
          <CommandSeparator />
          <CommandGroup heading="Behind the scenes" className={groupStyle}>
            <CommandItem
              value="page runs harness transcripts"
              className={itemStyle}
              onSelect={() => go(hrefs.harness())}
            >
              <ScrollTextIcon aria-hidden="true" className={itemIcon} /> Runs
            </CommandItem>
            <CommandItem
              value="page machines compute executors"
              className={itemStyle}
              onSelect={() => go(hrefs.compute())}
            >
              <ServerIcon aria-hidden="true" className={itemIcon} /> Machines
            </CommandItem>
            <CommandItem
              value="page connections tools mcp servers skills issue trackers jira github gitlab azure devops"
              className={itemStyle}
              onSelect={() => go(hrefs.connections())}
            >
              <PlugIcon aria-hidden="true" className={itemIcon} /> {mode === "work" ? "Tools" : "Connections"}
            </CommandItem>
            {mode === "work" ? (
              <CommandItem
                value="page files changed made spreadsheets documents slides"
                className={itemStyle}
                onSelect={() => go(FILES_ITEM.href)}
              >
                <FilesIcon aria-hidden="true" className={itemIcon} /> Files
              </CommandItem>
            ) : null}
            <CommandItem
              value="page automations schedules standing jobs hive.yaml"
              className={itemStyle}
              onSelect={() => go(hrefs.automations())}
            >
              <CalendarClockIcon aria-hidden="true" className={itemIcon} />{" "}
              Automations
            </CommandItem>
            <CommandItem
              value="page memory remembered facts notes"
              className={itemStyle}
              onSelect={() => go(hrefs.memory())}
            >
              <BrainIcon aria-hidden="true" className={itemIcon} /> Memory
            </CommandItem>
            <CommandItem
              value="page insights metrics over time kpis charts"
              className={itemStyle}
              onSelect={() => go(hrefs.insights())}
            >
              <ChartLineIcon aria-hidden="true" className={itemIcon} /> Insights
            </CommandItem>
            <CommandItem
              value="page settings"
              className={itemStyle}
              onSelect={() => go(hrefs.settings())}
            >
              <SettingsIcon aria-hidden="true" className={itemIcon} /> Settings
            </CommandItem>
            <CommandItem
              value="page get started setup set up first steps onboarding mac app download"
              className={itemStyle}
              onSelect={() => go(hrefs.getStarted())}
            >
              <RocketIcon aria-hidden="true" className={itemIcon} /> Get started
            </CommandItem>
          </CommandGroup>
          {projects.length ? (
            <>
              <CommandSeparator />
              <CommandGroup heading="Projects" className={groupStyle}>
                {projects.map((p) => (
                  <CommandItem
                    key={p.slug}
                    value={"project " + p.slug + " " + projectLabel(p)}
                    keywords={
                      p.slug === org?.commons?.slug
                        ? ["commons", "shared board"]
                        : undefined
                    }
                    className={itemStyle}
                    onSelect={() => go(hrefs.project(p.slug))}
                  >
                    <FolderIcon aria-hidden="true" className={itemIcon} />{" "}
                    <span className="truncate">
                      {p.slug === org?.commons?.slug ? p.slug : projectLabel(p)}
                    </span>
                    <CommandShortcut className={shortcutStyle}>
                      {p.slug === org?.commons?.slug
                        ? "Shared board"
                        : projectLabel(p) !== p.slug
                          ? p.slug
                          : "Project"}
                    </CommandShortcut>
                  </CommandItem>
                ))}
              </CommandGroup>
              <CommandSeparator />
              <CommandGroup heading="Project tabs" className={groupStyle}>
                {projects.map((p) =>
                  projectTabs.map((t) => {
                    const Icon = projectTabIcon[t.id];
                    return (
                      <CommandItem
                        key={p.slug + t.id}
                        value={p.slug + " " + projectLabel(p) + " " + t.label}
                        className={itemStyle}
                        onSelect={() => go(hrefs.project(p.slug, t.id))}
                      >
                        <Icon aria-hidden="true" className={itemIcon} />{" "}
                        <span className="truncate">
                          {(p.slug === org?.commons?.slug
                            ? "Shared board"
                            : projectLabel(p)) +
                            ": " +
                            t.label}
                        </span>
                      </CommandItem>
                    );
                  }),
                )}
              </CommandGroup>
            </>
          ) : null}
          {taskRows.length ? (
            <>
              <CommandSeparator />
              <CommandGroup heading="Tasks" className={groupStyle}>
                {taskRows.map((t) => (
                  <CommandItem
                    key={t.project + ":" + t.id}
                    value={t.id + " " + t.title + " " + t.project}
                    keywords={
                      foundKeys.has(t.project + ":" + t.id) ? [typed] : undefined
                    }
                    className={itemStyle}
                    onSelect={() => go(hrefs.task(t.id))}
                  >
                    <ListTodoIcon aria-hidden="true" className={itemIcon} />{" "}
                    <span className="truncate">{t.title}</span>{" "}
                    <span className="shrink-0 font-mono text-xs text-muted-foreground">
                      {t.id}
                    </span>
                    <CommandShortcut className={shortcutStyle}>
                      {t.project}
                    </CommandShortcut>
                  </CommandItem>
                ))}
              </CommandGroup>
            </>
          ) : null}
          {recordRows.length ? (
            <>
              <CommandSeparator />
              <CommandGroup heading="Records" className={groupStyle}>
                {recordRows.map((r) => (
                  <CommandItem
                    key={r.project + ":" + r.kind + ":" + r.id}
                    value={
                      r.id + " " + r.title + " " + r.project + " " + r.kind
                    }
                    className={itemStyle}
                    onSelect={() => go(hrefs.record(r.id, r.project))}
                  >
                    <BookOpenIcon aria-hidden="true" className={itemIcon} />{" "}
                    <span className="truncate">{r.title}</span>{" "}
                    <span className="shrink-0 font-mono text-xs text-muted-foreground">
                      {r.id}
                    </span>
                    <CommandShortcut className={shortcutStyle}>
                      {recordKindWord(r.kind)}
                    </CommandShortcut>
                  </CommandItem>
                ))}
              </CommandGroup>
            </>
          ) : null}
        </CommandList>
        {errors.length ? (
          <div
            role="status"
            className="max-h-24 shrink-0 overflow-y-auto border-t border-border/50 px-4 py-2 text-xs break-words text-destructive"
          >
            {errors.map(({ source, error }) => (
              <p key={source}>
                {source}: {error}
              </p>
            ))}
          </div>
        ) : loading ? (
          <p
            role="status"
            className="shrink-0 border-t border-border/50 px-4 py-2 text-xs text-muted-foreground"
          >
            Loading projects, tasks and records…
          </p>
        ) : null}
        <div className="flex shrink-0 flex-wrap items-center gap-x-4 gap-y-2 border-t border-border/50 px-4 py-3 text-xs text-muted-foreground">
          <span className="inline-flex items-center gap-1.5">
            <kbd className={keyStyle}>
              <ArrowUpIcon aria-hidden="true" className="size-3" />
              <ArrowDownIcon aria-hidden="true" className="size-3" />
              <span className="sr-only">Arrow keys</span>
            </kbd>{" "}
            Navigate
          </span>
          <span className="inline-flex items-center gap-1.5">
            <kbd className={keyStyle}>
              <CornerDownLeftIcon aria-hidden="true" className="size-3" />
              <span className="sr-only">Enter</span>
            </kbd>{" "}
            Open
          </span>
          <span className="ml-auto inline-flex items-center gap-1.5">
            <kbd className={keyStyle}>Esc</kbd> Close
          </span>
        </div>
      </CommandDialog>
    </>
  );
}
