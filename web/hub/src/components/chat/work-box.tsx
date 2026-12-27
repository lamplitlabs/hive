"use client";

// Work mode's new-session box: what you need done, the folder the agent
// works in, and the tools it may use. One agent on a person's files - so no
// project, no team and no branch here; the box in chat.tsx (NewConversation)
// is Code's. Starting it is POST chat with mode "work" and the folder.

import Link from "next/link";
import { useCallback, useRef, useState, useSyncExternalStore } from "react";
import {
  AppWindowIcon,
  ArrowUpIcon,
  ChevronDownIcon,
  DatabaseIcon,
  FileSpreadsheetIcon,
  FileTextIcon,
  FolderOpenIcon,
  InfoIcon,
  LoaderCircleIcon,
  LockIcon,
  LockOpenIcon,
  PlugIcon,
  SlidersHorizontalIcon,
  TableIcon,
  XIcon,
  type LucideIcon,
} from "lucide-react";
import { Button } from "@/components/ui/button";
import { Switch } from "@/components/ui/switch";
import { Textarea } from "@/components/ui/textarea";
import { lockdownHint } from "@/components/chat/lockdown-state";
import { showApiError } from "@/components/hive/confirm";
import { useDictation } from "@/components/chat/mic";
import { EffortPicker, ModelPicker } from "@/components/chat/pickers";
import { FolderBrowser } from "@/components/project/project-dialogs";
import { useStartBlock } from "@/components/sessions/landing";
import {
  writes,
  type Conversation,
  type HarnessModelsResponse,
  type McpServersPayload,
  type WorkProject,
} from "@/lib/api";
import { plural } from "@/lib/format";
import { hrefs } from "@/lib/nav";
import { invalidate, useApi } from "@/lib/use-api";
import { cn } from "@/lib/utils";
import {
  FOLDER_KEY,
  WORK_PLACEHOLDER,
  WORK_STARTERS,
  folderChipHint,
  folderName,
  readLastFolder,
  toolsChip,
  workTools,
  writeLastFolder,
  type WorkIcon,
} from "@/lib/work";

const STARTER_ICON: Partial<Record<WorkIcon, LucideIcon>> = {
  sheet: FileSpreadsheetIcon,
  table: TableIcon,
  doc: FileTextIcon,
  data: DatabaseIcon,
};

// The folder is this browser's, remembered between sessions (lib/work.ts
// FOLDER_KEY): read as an external store, so the static export renders the
// box with none picked and the browser fills it in.
const folderListeners = new Set<() => void>();
let heldFolder: string | null = null;
function readFolder(): string {
  if (heldFolder !== null) return heldFolder;
  try {
    return readLastFolder(window.localStorage);
  } catch {
    return "";
  }
}
function onFolderStorage(e: StorageEvent) {
  if (e.key !== null && e.key !== FOLDER_KEY) return;
  heldFolder = null;
  folderListeners.forEach((l) => l());
}
function subscribeFolder(cb: () => void) {
  folderListeners.add(cb);
  if (folderListeners.size === 1) window.addEventListener("storage", onFolderStorage);
  return () => {
    folderListeners.delete(cb);
    if (!folderListeners.size) window.removeEventListener("storage", onFolderStorage);
  };
}
function useWorkFolder(): [string, (folder: string) => void] {
  const folder = useSyncExternalStore(subscribeFolder, readFolder, () => "");
  const set = useCallback((next: string) => {
    // Kept here too, so the choice holds for this page when storage refuses.
    heldFolder = next;
    try {
      writeLastFolder(window.localStorage, next);
    } catch {
      // private mode or storage disabled
    }
    folderListeners.forEach((l) => l());
  }, []);
  return [folder, set];
}

export function WorkBox({
  onCreated,
  busyElsewhere,
  project,
}: {
  onCreated: (c: Conversation) => void;
  busyElsewhere: number;
  // The Work project the session starts in (its own page): the session
  // reads the project's memory and works in the project's folder unless
  // another one is picked here.
  project?: WorkProject;
}) {
  const [agent, setAgent] = useState(false);
  // Never turn a one-off request into standing instructions on a mode switch.
  const [taskText, setTaskText] = useState("");
  const [job, setJob] = useState("");
  const text = agent ? job : taskText;
  const setText = agent ? setJob : setTaskText;
  // In a project the folder starts as the project's and a change holds for
  // this box only; on its own the box remembers the last folder picked.
  const [lastFolder, setLastFolder] = useWorkFolder();
  const [picked, setPicked] = useState<string | null>(null);
  // Repeated imports belong to this agent, never a remembered folder.
  const folder = agent ? "" : project ? (picked ?? project.folder) : lastFolder;
  const setFolder = project ? setPicked : setLastFolder;
  const [browsing, setBrowsing] = useState(false);
  const [model, setModel] = useState("");
  const [reasoning, setReasoning] = useState("");
  const [taskAuto, setTaskAuto] = useState(true);
  // Ongoing imports may contain untrusted documents. Ask before risky steps
  // unless the owner explicitly enables automatic approval for this agent.
  const [agentAuto, setAgentAuto] = useState(false);
  const auto = agent ? agentAuto : taskAuto;
  const setAuto = agent ? setAgentAuto : setTaskAuto;
  const [lockdown, setLockdown] = useState(false);
  const [options, setOptions] = useState(false);
  const [busy, setBusy] = useState(false);
  const textarea = useRef<HTMLTextAreaElement | null>(null);
  const mic = useDictation(textarea, setText, agent ? "agent" : "task");
  const models = useApi<HarnessModelsResponse>("harness/models", { refresh: 60000 });
  // The tools a Work session starts with: connected for Work (or both), switched on.
  const mcp = useApi<McpServersPayload>("mcp", { refresh: 30000 });
  const tools = workTools(mcp.data?.servers ?? []);
  const chip = toolsChip(tools.map((t) => t.name));
  const blocked = useStartBlock(true);
  const canStart = !mic.active && !!text.trim() && !busy && !blocked;

  const start = async () => {
    const t = text.trim();
    if (!canStart) return;
    setBusy(true);
    try {
      const r = await writes.chatCreate({
        text: t,
        mode: "work",
        ...(agent ? { reusable_agent: true } : {}),
        ...(folder ? { folder } : {}),
        ...(project ? { work_project: project.id } : {}),
        auto_approve: auto,
        lockdown,
        model,
        reasoning,
      });
      invalidate((p) => p.startsWith("chat") || p.startsWith("work/"));
      onCreated(r.conversation);
    } catch (e) {
      // The hub says what is wrong with a folder (it is not there, it is a
      // project's code, it is the whole home folder) in its own words.
      showApiError(e, "The session did not start.");
    } finally {
      setBusy(false);
    }
  };

  const changed = [!!model, !!reasoning, auto === agent, lockdown].filter(Boolean).length;

  return (
    <div className="enter grid min-w-0 gap-3">
      {!project && (
        <div role="group" aria-label="Kind of work" className="flex w-fit rounded-xl bg-muted p-1">
          {[false, true].map((repeat) => (
            <Button
              key={String(repeat)} type="button" size="sm" variant={agent === repeat ? "outline" : "ghost"}
              aria-pressed={agent === repeat} disabled={busy || mic.active}
              onClick={() => { setAgent(repeat); setBrowsing(false); textarea.current?.focus(); }}
            >
              {repeat && <AppWindowIcon aria-hidden />}
              {repeat ? "Reusable agent" : "One-time task"}
            </Button>
          ))}
        </div>
      )}
      <section
        className={cn(
          "relative min-w-0 rounded-2xl border bg-card shadow-card transition-[border-color,box-shadow] duration-150 ease-out-soft focus-within:border-ring focus-within:ring-3 focus-within:ring-ring/20 motion-reduce:transition-none",
          lockdown && "lockdown-surface border-lock",
        )}
      >
        <Textarea
          ref={textarea}
          value={text}
          onChange={(e) => setText(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) {
              e.preventDefault();
              void start();
            }
          }}
          placeholder={agent ? "What do you want your agent to do? Describe the result you want in your own words." : project ? "What do you need done in " + project.name + "?" : WORK_PLACEHOLDER}
          className="min-h-32 resize-none rounded-2xl border-0 bg-transparent px-5 pt-4 pb-2 text-base shadow-none hover:border-0 focus-visible:ring-0 md:text-base dark:bg-transparent"
          autoFocus
          aria-label="What do you need done"
          data-testid="work-text"
        />
        {mic.strip(busy)}
        <div className="flex min-w-0 flex-wrap items-center gap-1.5 px-3 pb-3">
          {/* The folder, in the place Code keeps the project. */}
          {!agent && <span className="inline-flex min-w-0 max-w-full items-center">
            <Button
              type="button"
              variant="outline"
              size="sm"
              className={cn("min-w-0 max-w-56 rounded-full font-normal", folder && "rounded-r-none border-r-0 pr-2")}
              aria-expanded={browsing}
              aria-controls="work-folder-browser"
              onClick={() => setBrowsing((v) => !v)}
              title={folderChipHint(folder)}
              data-testid="work-folder"
            >
              <FolderOpenIcon aria-hidden className={folder ? "text-primary" : undefined} />
              <span className="truncate">{folder ? folderName(folder) : "Pick a folder"}</span>
              {folder ? null : <ChevronDownIcon className="text-muted-foreground" aria-hidden />}
            </Button>
            {folder ? (
              <Button
                type="button"
                variant="outline"
                size="sm"
                className="rounded-full rounded-l-none px-2 text-muted-foreground hover:text-foreground"
                aria-label={"Clear the folder " + folderName(folder)}
                title="Clear the folder: the session gets a folder of its own"
                onClick={() => {
                  setFolder("");
                  setBrowsing(false);
                }}
              >
                <XIcon aria-hidden />
              </Button>
            ) : null}
          </span>}
          {/* The tools the agent may use, with the way to Tools. */}
          <Button asChild variant="ghost" size="sm" className="min-w-0 max-w-full rounded-full font-normal text-muted-foreground hover:text-foreground">
            <Link href={hrefs.connections()} title={chip.title} data-testid="work-tools">
              <PlugIcon aria-hidden />
              <span className="truncate">{chip.text}</span>
              {chip.more ? <span className="tnum text-xs">+{chip.more}</span> : null}
              {tools.length || !mcp.data ? null : <span className="font-medium text-link">Add tools</span>}
            </Link>
          </Button>
          <Button
            type="button"
            variant="ghost"
            size="sm"
            className="rounded-full text-muted-foreground hover:text-foreground"
            aria-expanded={options}
            aria-controls="work-session-options"
            onClick={() => setOptions((v) => !v)}
          >
            <SlidersHorizontalIcon aria-hidden />
            <span className="max-sm:sr-only">Options</span>
            {changed ? (
              <span className="tnum inline-flex h-4 min-w-4 items-center justify-center rounded-full bg-primary px-1 text-[11px] font-semibold text-primary-foreground">{changed}</span>
            ) : null}
          </Button>
          <div className="ml-auto flex items-center gap-1.5">
            {mic.button(busy)}
            <Button type="button" className="rounded-full" data-testid="new-start" onClick={() => void start()} disabled={!canStart} title={agent ? "Create agent (⌘↵)" : "Start (⌘↵)"}>
              {busy ? <LoaderCircleIcon className="animate-spin" /> : <ArrowUpIcon />} {agent ? "Create agent" : "Start"}
            </Button>
          </div>
        </div>
        {folder ? null : (
          <p className="px-5 pb-3 text-xs text-muted-foreground" data-testid="work-own-folder">
            {agent ? "Hive builds an app around your goal. Drop files to update it, or use Chat to change how it works." : "No folder picked: the session gets a folder of its own. Pick one to work on files you already have."}
          </p>
        )}
        {browsing ? (
          <div className="border-t px-3 py-3">
            <FolderBrowser
              id="work-folder-browser"
              mode="work"
              start={folder || "~"}
              onPick={(p) => {
                setFolder(p);
                setBrowsing(false);
                textarea.current?.focus();
              }}
              onClose={() => setBrowsing(false)}
            />
          </div>
        ) : null}
        {options ? (
          <div id="work-session-options" className="grid min-w-0 gap-4 border-t px-5 py-4">
            <div className="flex flex-wrap items-center gap-2">
              <ModelPicker value={model} onChange={setModel} models={models.data?.models ?? []} label="Model for this session" />
              <EffortPicker value={reasoning} onChange={setReasoning} label="Reasoning effort for this session" />
            </div>
            <div className="grid min-w-0 gap-1 sm:grid-cols-2">
              <label className="flex items-center gap-2 rounded-xl border border-transparent py-1.5 text-sm text-foreground">
                <Switch checked={auto} onCheckedChange={setAuto} aria-label="Approve tool calls automatically" />
                <span className="grid">
                  <span className="font-medium">Approve tools automatically</span>
                  <span className="text-xs text-muted-foreground">
                    {auto ? "Changes files and runs its tools without stopping to ask." : "Stops before each risky step and waits for your yes."}
                  </span>
                </span>
              </label>
              <label className="flex items-center gap-2 rounded-xl border border-transparent py-1.5 text-sm text-foreground" data-testid="new-lockdown">
                <Switch checked={lockdown} onCheckedChange={setLockdown} aria-label="Lockdown (sandbox) mode" />
                <span className="grid">
                  <span className="flex items-center gap-1.5 font-medium">
                    {lockdown ? <LockIcon className="lockdown-mark size-3.5 text-lock" aria-hidden /> : <LockOpenIcon className="size-3.5 text-muted-foreground" aria-hidden />}
                    Lockdown (sandbox)
                  </span>
                  <span className="max-w-xs text-xs text-muted-foreground">{lockdownHint(lockdown, true)}</span>
                </span>
              </label>
            </div>
          </div>
        ) : null}
      </section>
      {/* grid would grow to the widest chip; flex-wrap keeps them on a phone's width. */}
      {!agent && <div className="flex min-w-0 flex-wrap items-center gap-1.5 px-1">
        <span className="mr-0.5 text-xs text-muted-foreground">Try</span>
        {WORK_STARTERS.map((s) => {
          const Icon = STARTER_ICON[s.icon] ?? FileTextIcon;
          return (
            <Button
              key={s.label}
              type="button"
              variant="outline"
              size="xs"
              onClick={() => {
                setText(s.text);
                textarea.current?.focus();
              }}
              title={s.text}
              className="max-w-full rounded-full font-normal text-muted-foreground hover:text-foreground"
            >
              <Icon aria-hidden />
              <span className="truncate">{s.label}</span>
            </Button>
          );
        })}
      </div>}
      {blocked ? (
        <p className="flex items-start gap-1.5 px-1 text-[13px] text-you-ink" role="status" data-testid="start-blocked">
          <InfoIcon className="mt-0.5 size-3.5 shrink-0" aria-hidden />
          {blocked}
        </p>
      ) : null}
      {busyElsewhere ? (
        <p className="px-1 text-xs text-muted-foreground">
          {plural(busyElsewhere, "other session")} {busyElsewhere === 1 ? "is" : "are"} working right now.
        </p>
      ) : null}
    </div>
  );
}
