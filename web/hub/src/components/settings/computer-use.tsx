"use client";

// Settings -> Computer use (ADR-048, docs/design/computer-use.md): whether an
// agent in a session may see and work apps on this Mac, setting that up on
// the Mac (the helper and the two macOS permissions it holds), and the apps
// picked per project. It reads GET /api/v1/computer, which starts nothing
// and answers from the hub's last check. The mode and the apps are the
// settings owner.computer_use and owner.computer_use.allow, saved through
// the page's one save dialog.
//
// Setting up is one block and one button, whatever the mode. A press does
// what is left, in order (computer-state.ts runSetup): build the helper,
// ask macOS for Screen Recording, look every two seconds until the owner
// has switched it on in System Settings, then the same for Accessibility.
// It looks at once when the owner comes back to this window, and stops
// when the card goes away. One write is in flight at a time. With the mode
// not Off the card also checks once by itself when the hub has not checked
// since it started; while Off nothing starts until the owner presses.
//
// The apps: each project by its name, its apps as chips with their picture,
// and a picker (app-picker.tsx) that searches every app the hub lists for
// this Mac. Whatever is picked or taken away lands in a draft; nothing is
// written until Save and its confirm dialog, which lists the changes and,
// when the store refuses the list, says why. The words and the rules live
// in computer-state.ts so node --test can check them; this file only
// renders.
import { useEffect, useRef, useState, useSyncExternalStore } from "react";
import { AlertTriangleIcon, CheckCircle2Icon, CheckIcon, CircleDashedIcon, CircleIcon, CopyIcon, ExternalLinkIcon, ListChecksIcon, Loader2Icon, PlusIcon, RefreshCwIcon, RotateCcwIcon, XIcon } from "lucide-react";
import { Button } from "@/components/ui/button";
import { DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuLabel, DropdownMenuTrigger } from "@/components/ui/dropdown-menu";
import { ProjectAvatar } from "@/components/hive/avatar";
import { showApiError } from "@/components/hive/confirm";
import { Disclosure, ErrorNotice, Notice } from "@/components/hive/panel";
import { ToneBadge } from "@/components/hive/who";
import { AppIcon, AppPicker } from "@/components/settings/app-picker";
import { RowMeta, SettingRow, SettingSaveDialog } from "@/components/settings/setting-row";
import {
  ALLOW_SETTING,
  APPS_HINT,
  IDLE,
  INTRO,
  MODES,
  MODE_SETTING,
  NO_APPS,
  NO_PROJECTS,
  NO_PROJECTS_LEFT,
  NO_PROJECTS_READ,
  NO_PROJECTS_YET,
  OFF_APPS,
  PERMISSIONS_NOTE,
  PERMISSIONS_SUMMARY,
  REFUSED_FIX,
  REFUSED_TITLE,
  REMOTE,
  SETUP_HINT,
  SETUP_TITLE,
  UNSUPPORTED,
  addProject,
  allowChanges,
  allowEntries,
  draftNow,
  DRAFT_DROPPED,
  appFace,
  appLabel,
  applyPicks,
  appsNote,
  buildTrouble,
  canCheck,
  canPress,
  mayPressAgain,
  cardState,
  cautionLine,
  checkFailure,
  checkTrouble,
  checkedLine,
  consoleBrowser,
  gaveUpLine,
  hiveWarning,
  isRemote,
  modeNote,
  modeOf,
  needsFirstCheck,
  openLabel,
  projectFace,
  projectsToAdd,
  removeApp,
  removeProject,
  renderAllow,
  runSetup,
  sameAsSaved,
  saveRefusal,
  saveWarning,
  setupButton,
  setupDone,
  setupLine,
  setupSteps,
  togglePick,
  unsavedCount,
  unsavedLine,
  type AllowDraft,
  type AllowEntry,
  type AppFace,
  type ComputerApp,
  type ComputerPayload,
  type GrantKind,
  type SetupNow,
  type SetupStep,
  type SetupTrouble,
} from "@/components/settings/computer-state";
import { ApiError, errorText, writes, type Setting } from "@/lib/api";
import { rel } from "@/lib/format";
import { settingLabel } from "@/lib/setting-labels";
import { useApi, useNow } from "@/lib/use-api";
import { cn } from "@/lib/utils";

export const COMPUTER_SETTING_KEYS = [MODE_SETTING, ALLOW_SETTING];
export const isComputerSetting = (name: string) => COMPUTER_SETTING_KEYS.includes(name);

// The mode's three values as the owner reads them, in the select and in the confirm.
const MODE_LABELS = { choices: Object.fromEntries(MODES.map((m) => [m.value, m.label])) };

const blockClass = "grid gap-3 px-4 py-4 sm:px-5";
const heading = "text-sm font-medium leading-snug text-foreground";
const hint = "max-w-2xl text-[13px] leading-relaxed text-muted-foreground anywhere";

function CopyCommand({ command }: { command: string }) {
  const [copied, setCopied] = useState(false);
  return (
    <div className="flex min-w-0 flex-wrap items-center gap-2">
      <code className="min-w-0 rounded-md border bg-muted/40 px-2.5 py-1.5 font-mono text-[13px] text-foreground select-all anywhere">{command}</code>
      <Button
        type="button"
        variant="outline"
        size="sm"
        onClick={() => {
          void navigator.clipboard?.writeText(command).then(() => {
            setCopied(true);
            setTimeout(() => setCopied(false), 1500);
          });
        }}
      >
        {copied ? <CheckIcon aria-hidden /> : <CopyIcon aria-hidden />}
        {copied ? "Copied" : "Copy the command"}
      </Button>
    </div>
  );
}

// The browser this console is open in, as a bundle id ("" when it cannot be
// told), so the card can mark that app: an agent that can click in the
// console can approve its own actions. It is what the browser says of
// itself, read once in the browser and never while the page is prerendered.
const never = () => () => {};
function readBrowser(): string {
  const said = (navigator as Navigator & { userAgentData?: { brands?: { brand?: string }[] } }).userAgentData?.brands ?? [];
  return consoleBrowser(navigator.userAgent, said.map((b) => b.brand ?? ""));
}

// One allowed app: its picture and its name. The bundle id is in the
// tooltip and in the picker, and on the chip itself only where it says
// something the name does not: another listed app has the same name, or
// no name is known or trusted.
function AppChip({ face, label, project, canEdit, onRemove }: { face: AppFace; label: string; project: string; canEdit: boolean; onRemove: () => void }) {
  return (
    <li className={cn("flex min-w-0 max-w-full items-center gap-2 rounded-lg border bg-card py-1 pl-2", canEdit ? "pr-1" : "pr-2.5", face.warning && "border-warn/40 bg-warn/[0.07]")} title={face.title} data-app={face.id}>
      <AppIcon path={face.icon} size={20} />
      <span className="grid min-w-0 gap-px">
        <span className="flex min-w-0 flex-wrap items-baseline gap-x-1.5">
          {/* Whole, on as many lines as it takes: an id cut short reads like another one that differs only at its end. */}
          <span className={cn("min-w-0 text-[13px] leading-tight text-foreground anywhere", face.name === face.id ? "font-mono" : "font-medium")}>{face.name}</span>
          {face.twin ? <span className="min-w-0 font-mono text-xs leading-tight text-foreground anywhere">{face.twin}</span> : null}
        </span>
        {face.note ? <span className="text-xs leading-tight text-muted-foreground anywhere">{face.note}</span> : null}
        {face.warning ? (
          <span className="flex min-w-0 items-center gap-1 text-xs leading-tight font-medium text-warn" data-own-browser>
            <AlertTriangleIcon className="size-3 shrink-0" aria-hidden />
            <span className="min-w-0 anywhere">{face.warning}</span>
          </span>
        ) : null}
      </span>
      {canEdit ? (
        <Button type="button" variant="ghost" size="icon-xs" className="shrink-0 rounded-full text-muted-foreground hover:text-foreground" onClick={onRemove} aria-label={"Remove " + label + " from " + project}>
          <XIcon aria-hidden />
        </Button>
      ) : null}
    </li>
  );
}

// One project's apps: the project by its name, its apps as chips that can
// be taken away, and the button that opens the picker for it.
function ProjectApps({
  entry,
  names,
  apps,
  browser,
  canEdit,
  onRemoveApp,
  onRemoveProject,
  onChoose,
}: {
  entry: AllowEntry;
  names: Record<string, string> | undefined;
  apps: ComputerApp[];
  browser: string;
  canEdit: boolean;
  onRemoveApp: (id: string) => void;
  onRemoveProject: () => void;
  onChoose: () => void;
}) {
  const face = projectFace(names, entry.project);
  return (
    <li className="grid min-w-0 gap-2.5 rounded-lg border bg-background/40 p-3" aria-label={"Apps for " + face.name} data-project={entry.project}>
      <div className="flex min-w-0 flex-wrap items-center gap-2">
        <ProjectAvatar slug={entry.project} name={face.name} size={20} />
        <span className="flex min-w-0 flex-1 flex-wrap items-baseline gap-x-2">
          <span className="min-w-0 text-sm font-medium text-foreground anywhere">{face.name}</span>
          {/* The slug only where it is not the name. */}
          {face.slug ? <span className="min-w-0 font-mono text-xs text-muted-foreground anywhere">{face.slug}</span> : null}
        </span>
        {canEdit ? (
          <Button type="button" variant="ghost" size="sm" className="text-muted-foreground" onClick={onRemoveProject} aria-label={"Remove " + face.name + " from computer use"}>
            Remove project
          </Button>
        ) : null}
      </div>
      {entry.apps.length ? (
        <ul className="flex min-w-0 flex-wrap gap-1.5" role="list">
          {entry.apps.map((id) => (
            <AppChip key={id} face={appFace(apps, id, browser)} label={appLabel(apps, id)} project={face.name} canEdit={canEdit} onRemove={() => onRemoveApp(id)} />
          ))}
        </ul>
      ) : (
        <p className={hint} data-no-apps>
          {NO_APPS}
        </p>
      )}
      {canEdit ? (
        <div>
          <Button type="button" variant={entry.apps.length ? "outline" : "default"} size="sm" onClick={onChoose} aria-label={"Choose the apps for " + face.name} data-choose-apps>
            <ListChecksIcon aria-hidden /> Choose apps
          </Button>
        </div>
      ) : null}
    </li>
  );
}

// One line of the set-up block: a mark for its state, what it is, and the state in a word.
function StepLine({ step }: { step: SetupStep }) {
  const Mark = step.state === "done" ? CheckCircle2Icon : step.state === "now" ? Loader2Icon : step.state === "stuck" ? AlertTriangleIcon : step.state === "unknown" ? CircleDashedIcon : CircleIcon;
  const ink = step.state === "done" ? "text-ok" : step.state === "now" ? "animate-spin text-info" : step.state === "stuck" ? (step.tone === "bad" ? "text-bad" : "text-warn") : "text-muted-foreground/70";
  return (
    <li className="flex min-w-0 items-start gap-2.5 px-3 py-2.5" data-step={step.key} data-state={step.state}>
      <Mark className={cn("mt-0.5 size-4 shrink-0", ink)} aria-hidden />
      <div className="grid min-w-0 flex-1 gap-1.5">
        <div className="flex min-w-0 flex-wrap items-center gap-x-2 gap-y-1">
          <span className="text-sm font-medium text-foreground">{step.title}</span>
          {step.purpose ? <span className="text-[13px] text-muted-foreground">{step.purpose}</span> : null}
          <ToneBadge tone={step.tone}>{step.status}</ToneBadge>
        </div>
        {step.note ? <p className="max-w-2xl text-[13px] leading-snug text-muted-foreground anywhere">{step.note}</p> : null}
        {step.command ? <CopyCommand command={step.command} /> : null}
      </div>
    </li>
  );
}

// The card's own check went wrong, or saw nothing, since this page was
// loaded: it is not sent again when the card comes back (the section picker
// and the search unmount it), because each one starts the helper for up to
// 20 seconds. A check that lands clears it, and so does a reload of the page.
let ownCheckFailed = false;

// The writes of the set-up leave one after another, never two at once: each
// starts the helper on the Mac, and an answer must not be overtaken by an
// older one. Shared by the card wherever it is mounted.
let lane: Promise<unknown> = Promise.resolve();
function inTurn<T>(write: () => Promise<T>): Promise<T> {
  const mine = lane.then(write, write);
  lane = mine.catch(() => undefined);
  return mine;
}

// One press of the button while it runs: `alive` goes false when the card
// leaves the page or the button is pressed again, `wake` cuts the pause
// between two looks short, `waiting` is when it became the owner's turn in
// System Settings (0 before that): the only time the button can be pressed
// again.
interface Press {
  alive: boolean;
  wake: (() => void) | null;
  waiting: number;
}

export function ComputerUseCard({ canEdit, settings }: { canEdit: boolean; settings: Setting[] }) {
  const q = useApi<ComputerPayload>("computer", { refresh: 60000 });
  const now = useNow();
  // What a write of the set-up answered: the same object, newer than the last read.
  const [answered, setAnswered] = useState<{ data: ComputerPayload; at: number } | null>(null);
  // What is happening on the Mac right now, for the three lines and the line under them.
  const [doing, setDoing] = useState<SetupNow>(IDLE);
  // The button's word when it was pressed: it stays when a press has nothing known to name the button by.
  const [pressed, setPressed] = useState("");
  // What stopped a press or a check, said in the block until the next one.
  const [trouble, setTrouble] = useState<SetupTrouble | null>(null);
  // The permission the card stopped waiting for after five minutes.
  const [gaveUp, setGaveUp] = useState<GrantKind | null>(null);
  // The hub could not clear macOS's old entry for the helper before asking: said until the next press of the button.
  const [uncleared, setUncleared] = useState("");
  // The pane of System Settings being opened.
  const [opening, setOpening] = useState<"" | GrantKind>("");
  // The save dialog of the apps is open: the saved list it was opened over, null while closed. It saves the draft as it stands when Save is pressed in it, not as it stood when it opened.
  const [saving, setSaving] = useState<string | null>(null);
  const [draft, setDraft] = useState<AllowDraft | null>(null);
  // The owner's unsaved changes were dropped because the list was changed somewhere else; said until their next change.
  const [dropped, setDropped] = useState(false);
  // The app picker: the project it is open for and what is typed in its search. It stays mounted, so it can close with its own motion.
  const [picker, setPicker] = useState({ open: false, project: "", query: "" });
  // What the store answered when it refused the list, and the list it refused; said in the save dialog until the list changes.
  const [refused, setRefused] = useState<{ value: string; why: string } | null>(null);
  // The project just chosen from the Add a project menu: the picker opens for it once the menu is gone.
  const picking = useRef("");
  // The apps block, to put the keyboard back in it after a button that was pressed is gone.
  const block = useRef<HTMLElement>(null);
  const browser = useSyncExternalStore(never, readBrowser, () => "");

  const d = cardState(q.data, q.updatedAt, answered);
  const reload = q.reload;

  const shown = useRef(true);
  // The press that is running, if any.
  const press = useRef<Press | null>(null);
  // The owner was sent to System Settings to switch something off: look once when they are back.
  const lookWhenBack = useRef(false);
  // When coming back to the window last cut a pause short: focus and visibility both tell of one return.
  const cameBack = useRef(0);
  const take = (data: ComputerPayload) => {
    setAnswered({ data, at: Date.now() });
    if (data.checked_at) ownCheckFailed = false;
  };

  // Check: Hive starts the helper and reads what macOS grants it, and what
  // it grants hive itself. In a console that may not change settings, and
  // without a helper of this build, there is nothing to ask, so the card
  // is read again. `own` is the card's one check of its own.
  const look = async (own = false) => {
    if (press.current || doing.doing) return;
    setTrouble(null);
    setGaveUp(null);
    setDoing({ doing: "checking", what: null });
    try {
      if (canEdit && canCheck(d)) {
        const data = await inTurn(writes.computerCheck);
        if (own) ownCheckFailed = !data.checked_at;
        if (!shown.current) return;
        // A check that could not start the helper says why in the helper's place, this once: said, not shown as the helper's state.
        const why = checkFailure(d, data);
        if (why) setTrouble(checkTrouble(why, d));
        else take(data);
        // The cache holds what was seen, so coming back to the page does not ask again.
        void reload();
      } else await reload();
    } catch (e) {
      if (own) ownCheckFailed = true;
      if (shown.current) setTrouble(checkTrouble(errorText(e).error, d));
    } finally {
      if (shown.current) setDoing(IDLE);
    }
  };

  // The one button: what is left of the set-up, in order (computer-state.ts runSetup).
  const setUp = async (word: string) => {
    const old = press.current;
    if (!d || !canPress(doing) || (old && !mayPressAgain(old.waiting, Date.now()))) return;
    // Pressed again while the card waits for the owner: that wait ends here and the press starts over.
    if (old) {
      old.alive = false;
      old.wake?.();
    }
    const mine: Press = { alive: true, wake: null, waiting: 0 };
    press.current = mine;
    setPressed(word);
    setTrouble(null);
    setGaveUp(null);
    setUncleared("");
    const end = await runSetup(d, {
      setup: () => inTurn(writes.computerSetup),
      check: () => inTurn(writes.computerCheck),
      request: (what) => inTurn(() => writes.computerRequest(what)),
      // Two seconds, or until the owner is back in this window.
      sleep: (ms) =>
        new Promise<void>((ok) => {
          const id = setTimeout(() => mine.wake?.(), ms);
          mine.wake = () => {
            clearTimeout(id);
            mine.wake = null;
            ok();
          };
        }),
      clock: () => Date.now(),
      alive: () => mine.alive,
      say: (now) => {
        mine.waiting = now.doing === "waiting" ? mine.waiting || Date.now() : 0;
        setDoing(now);
      },
      warn: setUncleared,
      take,
    });
    if (press.current === mine) press.current = null;
    if (end.end === "gone") return;
    setDoing(IDLE);
    setPressed("");
    if (end.end === "stopped") setTrouble(end.trouble);
    if (end.end === "gave_up") setGaveUp(end.what);
    // Everything is on, so the switch stayed on: the advice for when it does not is over.
    if (end.end === "done") setUncleared("");
    void reload();
  };

  // That pane of System Settings, with no new question from macOS.
  const openPane = async (what: GrantKind, thenLook = false) => {
    setOpening(what);
    try {
      const data = await inTurn(() => writes.computerOpen(what));
      if (!shown.current) return;
      take(data);
      if (thenLook) lookWhenBack.current = true;
    } catch (e) {
      showApiError(e, "Hive couldn't open System Settings. Open it yourself, under Privacy & Security.");
    } finally {
      if (shown.current) setOpening("");
    }
  };

  // The newest of the above for the two effects below, which are set up once.
  const act = useRef({ look });
  useEffect(() => {
    act.current = { look };
  });

  // The card leaves the page: the press ends, and nothing more is sent or said.
  useEffect(() => {
    shown.current = true;
    return () => {
      shown.current = false;
      const mine = press.current;
      press.current = null;
      if (mine) {
        mine.alive = false;
        mine.wake?.();
      }
    };
  }, []);

  // The owner comes back from System Settings: look at once. Timers in a
  // window that is not in front are slowed down, so the two seconds alone
  // would not do.
  useEffect(() => {
    const back = () => {
      if (document.hidden) return;
      if (press.current) {
        // One look per return: each one starts the helper.
        if (Date.now() - cameBack.current < 1000) return;
        cameBack.current = Date.now();
        press.current.wake?.();
      } else if (lookWhenBack.current) {
        lookWhenBack.current = false;
        void act.current.look();
      }
    };
    window.addEventListener("focus", back);
    document.addEventListener("visibilitychange", back);
    return () => {
      window.removeEventListener("focus", back);
      document.removeEventListener("visibilitychange", back);
    };
  }, []);

  // Reading the card starts nothing on the Mac. A hub that has not asked the
  // helper since it started says so (checked_at: null), and with the mode
  // not Off the card then asks once: one POST for as long as this card is
  // on the page, whatever it answers. After that it is the owner's Check.
  const first = useRef(false);
  const wantsFirst = canEdit && !doing.doing && needsFirstCheck(d);
  useEffect(() => {
    if (!wantsFirst || first.current || ownCheckFailed) return;
    // Set before the write leaves, and never cleared: a second run of this
    // effect (React runs it twice in development) sends nothing.
    first.current = true;
    void act.current.look(true);
  }, [wantsFirst]);

  // Through the team's address the hub refuses the card (403): say where it is set up, not that Hive is out of reach.
  if (isRemote(q.status))
    return (
      <div className="grid min-w-0 gap-2 rounded-lg border bg-card p-4" data-computer-remote>
        <p className={hint}>{INTRO}</p>
        <p className="text-sm leading-relaxed font-medium text-foreground">{REMOTE.title}</p>
        <p className={hint}>{REMOTE.body}</p>
      </div>
    );
  if (q.error && !d) return <ErrorNotice error={q.error} what="computer use settings" onRetry={() => void q.reload()} />;
  if (!d) return <div className="rounded-lg border bg-card p-4 text-[13px] leading-relaxed text-muted-foreground">Loading computer use…</div>;

  if (!d.supported)
    return (
      <div className="grid min-w-0 gap-2 rounded-lg border bg-card p-4">
        <p className={hint}>{INTRO}</p>
        <p className="text-sm leading-relaxed text-foreground">{UNSUPPORTED}</p>
      </div>
    );

  const mode = modeOf(d.mode);
  const apps = d.apps ?? [];
  const saved = allowEntries(d.allow);
  const savedValue = renderAllow(saved);
  // The draft stands while the saved list is the one it was made over (computer-state.ts draftNow).
  // Once it is another list the draft is forgotten here, while rendering, so it cannot come back
  // when the list later returns to the old value.
  const standing = draftNow(draft, saved);
  if (standing.forget) {
    setDraft(null);
    setSaving(null);
    // The owner's own save landing loses nothing; a change from somewhere else does, and is said.
    if (standing.lost) {
      setDropped(true);
      setPicker((p) => (p.open ? { ...p, open: false } : p));
    }
  }
  const entries = standing.entries ?? saved;
  const value = renderAllow(entries);
  // How many apps a save adds and takes away. Another order of the same apps is nothing to save.
  const unsaved = unsavedCount(saved, entries);
  const dirty = unsaved > 0;
  const changes = allowChanges(saved, entries, apps);
  const names = d.project_names;
  const toAdd = projectsToAdd(d.projects ?? [], entries);
  const change = (next: AllowEntry[]) => {
    setDropped(false);
    // A draft that says what is saved is no draft: the saved list shows again, in its order.
    setDraft(sameAsSaved(saved, next) ? null : { base: savedValue, entries: next });
    // Nothing left to save: the save dialog closes with it, and does not come back by itself at the next change.
    if (!unsavedCount(saved, next)) setSaving(null);
  };
  // The pressed button is gone once the list is drawn again; the keyboard goes to the nearest thing that is still there.
  const focusAfter = (selector: string) =>
    requestAnimationFrame(() => (block.current?.querySelector<HTMLElement>(selector) ?? block.current?.querySelector<HTMLElement>("[data-add-project]") ?? block.current)?.focus({ preventScroll: true }));
  const undo = () => {
    setDraft(null);
    setSaving(null);
    setDropped(false);
    focusAfter("[data-add-project]");
  };
  const picked = entries.find((e) => e.project === picker.project)?.apps ?? [];
  const choose = (project: string) => setPicker({ open: true, project, query: "" });
  // With no project listed: what that means, and what to do about it.
  const none = !canEdit ? NO_PROJECTS_READ : saved.length ? NO_PROJECTS_LEFT : (d.projects ?? []).length ? NO_PROJECTS : NO_PROJECTS_YET;
  const row = (name: string) => settings.find((s) => s.name === name);
  const modeRow = row(MODE_SETTING);
  const allowRow = row(ALLOW_SETTING);

  const busy = doing.doing !== "";
  const checking = doing.doing === "checking";
  const waiting = doing.doing === "waiting" ? doing.what : null;
  const steps = setupSteps(d, doing);
  // Nothing left: the block is one line.
  const done = setupDone(d);
  // The one button, in a console that may set up; Check where there is a helper and nothing known to go on with.
  const word = canEdit ? setupButton(d) || pressed : "";
  const offerCheck = !word && canCheck(d);
  const line = setupLine(doing) || (gaveUp ? gaveUpLine(gaveUp) : "");
  // Why the last press or check stopped, or why the build failed before this page was opened.
  const problem = trouble ?? (busy ? null : buildTrouble(d));
  const hive = hiveWarning(d);
  const lastChecked = checkedLine(d.checked_at, d.checked_at ? rel(d.checked_at, now) : "");
  const noApps = appsNote(d, checking);
  const checkButton = (
    <Button type="button" variant={done ? "outline" : "default"} size="sm" disabled={busy} onClick={() => void look()} data-check>
      {checking ? <Loader2Icon className="animate-spin" aria-hidden /> : <RefreshCwIcon aria-hidden />}
      Check
    </Button>
  );

  return (
    <div className="grid min-w-0 gap-4">
      <div className="min-w-0 divide-y overflow-hidden rounded-lg border bg-card">
        <div className={blockClass}>
          <p className={hint}>{INTRO}</p>
        </div>

        {/* Setting up on this Mac: the helper and the two permissions, one button. It does not wait for the mode. */}
        <section className={blockClass} aria-label={SETUP_TITLE} data-setup={done ? "done" : "open"}>
          {done ? (
            <div className="flex min-w-0 flex-wrap items-center gap-x-3 gap-y-2">
              <div className="flex min-w-0 flex-1 items-center gap-2">
                <CheckCircle2Icon className="size-4 shrink-0 text-ok" aria-hidden />
                <h3 className={heading}>{SETUP_TITLE}</h3>
                <span className="sr-only">Done</span>
              </div>
              {/* The time moves by itself, so it is not a live region; that a check runs is said in one beside it. */}
              {lastChecked && !checking ? (
                <span className="text-xs text-muted-foreground" title={d.checked_at ?? undefined} data-checked>
                  {lastChecked}
                </span>
              ) : null}
              <span className="text-xs text-muted-foreground" role="status">
                {checking ? "Checking…" : ""}
              </span>
              {checkButton}
            </div>
          ) : (
            <>
              <div className="grid gap-3 md:grid-cols-[minmax(0,1fr)_auto] md:items-start md:gap-x-8">
                <div className="flex min-w-0 flex-col gap-1">
                  <h3 className={heading}>{SETUP_TITLE}</h3>
                  <p className={hint}>{SETUP_HINT}</p>
                </div>
                {word ? (
                  <Button type="button" size="sm" disabled={!canPress(doing)} onClick={() => void setUp(word)} className="justify-self-start md:justify-self-end" data-set-up>
                    {canPress(doing) ? null : <Loader2Icon className="animate-spin" aria-hidden />}
                    {word}
                  </Button>
                ) : offerCheck ? (
                  <div className="justify-self-start md:justify-self-end">{checkButton}</div>
                ) : null}
              </div>
              <div className="grid min-w-0">
                <ol className="grid min-w-0 divide-y rounded-lg border" role="list">
                  {steps.map((step) => (
                    <StepLine key={step.key} step={step} />
                  ))}
                </ol>
                {/* What is happening on the Mac, in one line; it stays in the page so a screen reader hears it change. */}
                <div className={cn("flex min-w-0 flex-wrap items-center gap-x-3 gap-y-2", line && "mt-3")}>
                  <p className={cn(hint, "min-w-0 flex-1 basis-64")} role="status" data-setup-line>
                    {line}
                  </p>
                  {waiting && canEdit ? (
                    <Button type="button" variant="outline" size="sm" disabled={!!opening} onClick={() => void openPane(waiting)} data-open-settings>
                      {opening === waiting ? <Loader2Icon className="animate-spin" aria-hidden /> : <ExternalLinkIcon aria-hidden />}
                      {openLabel(waiting)}
                    </Button>
                  ) : null}
                </div>
                {/* macOS kept its old entry for the helper: the switch may not stay on, and what to do then. */}
                {uncleared ? (
                  <Notice tone="warn" className="mt-3">
                    <span className="block text-pretty" data-uncleared>
                      {uncleared}
                    </span>
                  </Notice>
                ) : null}
              </div>
            </>
          )}
          {/* Why a press or a check stopped: what happened, why, and what to do by hand. */}
          {problem ? (
            <div role="alert" className="min-w-0" data-setup-trouble>
              <Notice tone="bad">
                <span className="block font-medium">{problem.title}</span>
                {problem.why ? <span className="block">{problem.why}</span> : null}
                {problem.fix ? <span className="block text-pretty text-muted-foreground">{problem.fix}</span> : null}
              </Notice>
            </div>
          ) : null}
          {/* macOS grants a permission to the program that runs the agents itself: every agent's shell has it, around this card's rules. */}
          {hive ? (
            <Notice tone="warn">
              <div className="grid min-w-0 gap-2.5" data-hive-holds>
                <div className="grid min-w-0 gap-0.5">
                  <span className="font-medium">{hive.title}</span>
                  <span className="text-pretty">{hive.body}</span>
                  {hive.program ? <span className="font-mono text-xs text-muted-foreground anywhere">{hive.program}</span> : null}
                </div>
                {canEdit ? (
                  <div className="flex min-w-0 flex-wrap gap-2">
                    {hive.kinds.map((what) => (
                      <Button key={what} type="button" variant="outline" size="sm" disabled={!!opening} onClick={() => void openPane(what, true)} data-open-hive={what}>
                        {opening === what ? <Loader2Icon className="animate-spin" aria-hidden /> : <ExternalLinkIcon aria-hidden />}
                        {openLabel(what, hive.kinds.length === 1)}
                      </Button>
                    ))}
                  </div>
                ) : null}
              </div>
            </Notice>
          ) : null}
          {/* What the two permissions are given to, and how to take them away: there before they are granted and after, also while Off. */}
          <Disclosure summary={PERMISSIONS_SUMMARY}>
            <div className="grid min-w-0 gap-2">
              {/* Why there is a helper is said over the three lines; once they are folded away it is kept here. */}
              {done ? <p className={hint}>{SETUP_HINT}</p> : null}
              <p className={hint} data-permissions-note>
                {PERMISSIONS_NOTE}
              </p>
            </div>
          </Disclosure>
        </section>

        {/* The mode is a setting like any other: the page's own row, its Save and its confirm. */}
        {modeRow ? <SettingRow s={modeRow} canEdit={canEdit} labels={MODE_LABELS} note={modeNote} /> : null}

        <section className={blockClass} aria-label={settingLabel(ALLOW_SETTING)} ref={block} tabIndex={-1}>
          <div className="flex min-w-0 flex-col gap-1">
            <h3 className={heading}>{settingLabel(ALLOW_SETTING)}</h3>
            <p className={hint}>{APPS_HINT}</p>
            {allowRow ? <RowMeta s={allowRow} className="mt-0.5" /> : null}
          </div>
          {/* The list was changed in another window or from a terminal while the owner had changes of their own: said, not dropped in silence. */}
          {dropped ? (
            <Notice tone="warn">
              <span role="status" data-draft-dropped>
                {DRAFT_DROPPED}
              </span>
            </Notice>
          ) : null}
          {/* Where the apps are picked, so it is read before the browser is. Not over an empty list while Off: there the first thing to read is how to start. */}
          {mode !== "off" || entries.length ? (
            <Notice tone="warn">
              <span data-caution>{cautionLine(apps, browser)}</span>
            </Notice>
          ) : null}
          {entries.length ? (
            <ul className="grid min-w-0 gap-2" role="list">
              {entries.map((e) => (
                <ProjectApps
                  key={e.project}
                  entry={e}
                  names={names}
                  apps={apps}
                  browser={browser}
                  canEdit={canEdit}
                  onRemoveApp={(id) => {
                    change(removeApp(entries, e.project, id));
                    focusAfter('[data-project="' + e.project + '"] [data-choose-apps]');
                  }}
                  onRemoveProject={() => {
                    change(removeProject(entries, e.project));
                    focusAfter("[data-add-project]");
                  }}
                  onChoose={() => choose(e.project)}
                />
              ))}
            </ul>
          ) : (
            <p className="max-w-2xl text-sm leading-relaxed text-foreground anywhere" data-no-projects>
              {none}
            </p>
          )}
          {noApps ? <p className={hint}>{noApps}</p> : null}
          {mode === "off" && entries.some((e) => e.apps.length) ? (
            <p className={hint} data-off-apps>
              {OFF_APPS}
            </p>
          ) : null}
          {canEdit ? (
            <div className="flex min-w-0 flex-wrap items-center gap-2">
              <DropdownMenu>
                <DropdownMenuTrigger asChild>
                  <Button type="button" variant={entries.length ? "outline" : "default"} size="sm" disabled={!toAdd.length} data-add-project>
                    <PlusIcon aria-hidden /> Add a project
                  </Button>
                </DropdownMenuTrigger>
                <DropdownMenuContent
                  align="start"
                  className="max-w-[calc(100vw-1.5rem)]"
                  onCloseAutoFocus={(e) => {
                    // A closing menu holds the focus until it is gone, and a picker that loses the focus closes. So the picker opens here, when the menu has left, and the focus goes to its search and not back to the button.
                    const project = picking.current;
                    if (!project) return;
                    picking.current = "";
                    e.preventDefault();
                    choose(project);
                  }}
                >
                  <DropdownMenuLabel>Projects without apps</DropdownMenuLabel>
                  {toAdd.map((p) => {
                    const face = projectFace(names, p);
                    return (
                      <DropdownMenuItem
                        key={p}
                        data-project-choice={p}
                        className="gap-2"
                        onSelect={() => {
                          // Choosing a project leads straight to its apps (onCloseAutoFocus above opens them).
                          picking.current = p;
                          change(addProject(entries, p));
                        }}
                      >
                        <ProjectAvatar slug={p} name={face.name} size={20} />
                        <span className="min-w-0 truncate text-sm text-foreground">{face.name}</span>
                        {face.slug ? <span className="min-w-0 truncate font-mono text-xs text-muted-foreground">{face.slug}</span> : null}
                      </DropdownMenuItem>
                    );
                  })}
                </DropdownMenuContent>
              </DropdownMenu>
              {/* What is not saved, Undo and Save stay together: on a phone they go under Add a project as one line, at the right. */}
              <div className="ml-auto flex min-w-0 flex-wrap items-center justify-end gap-2">
                {dirty ? (
                  <span className="inline-flex min-w-0 items-center gap-1.5 text-[13px] leading-snug font-medium text-foreground" role="status" data-unsaved={unsaved}>
                    <span className="size-1.5 shrink-0 rounded-full bg-warn" aria-hidden />
                    {unsavedLine(unsaved)}
                  </span>
                ) : null}
                {dirty ? (
                  <Button type="button" size="sm" variant="ghost" onClick={undo} aria-label={"Undo the change to " + settingLabel(ALLOW_SETTING)}>
                    <RotateCcwIcon aria-hidden /> Undo
                  </Button>
                ) : null}
                {/* Nothing listed and nothing changed: there is nothing to save, and the one button is Add a project. */}
                {dirty || entries.length ? (
                  <Button type="button" size="sm" variant={dirty ? "default" : "outline"} disabled={!dirty} onClick={() => setSaving(savedValue)}>
                    Save
                  </Button>
                ) : null}
              </div>
            </div>
          ) : null}
        </section>
      </div>

      <AppPicker
        open={picker.open}
        project={picker.project}
        names={names}
        apps={apps}
        picked={picked}
        query={picker.query}
        browser={browser}
        onQuery={(query) => setPicker((p) => ({ ...p, query }))}
        // Each tick lands in the draft at once, so the picker keeps what was picked whichever way it closes.
        onToggle={(id) => change(applyPicks(entries, picker.project, togglePick(picked, apps, id)))}
        onClose={() => setPicker((p) => ({ ...p, open: false }))}
      />

      <SettingSaveDialog
        name={ALLOW_SETTING}
        label={settingLabel(ALLOW_SETTING)}
        // The page stays clickable beside the dialog, so the list can change while it is open: what it lists is what it saves, and with nothing left to save it closes.
        pending={saving === savedValue && dirty ? value : null}
        onClose={() => {
          setSaving(null);
          setRefused(null);
        }}
        warning={saveWarning(saved, entries, apps, browser)}
        // The store reads the list before it keeps it: a never-allowed app, a wildcard or what is no bundle id is refused, and it says which.
        onError={(e) => {
          const why = e instanceof ApiError ? saveRefusal(e.status, e.message) : "";
          setRefused(why ? { value, why } : null);
          return !!why;
        }}
        refused={
          refused && refused.value === value ? (
            <>
              <span className="block font-medium">{REFUSED_TITLE}</span>
              <span className="block">{refused.why}</span>
              <span className="block text-muted-foreground">{REFUSED_FIX}</span>
            </>
          ) : undefined
        }
        change={
          <span className="grid gap-1.5">
            {changes.map((c) => {
              const face = projectFace(names, c.project);
              return (
                <span key={c.project} className="flex min-w-0 items-start gap-2" data-change={c.project}>
                  <ProjectAvatar slug={c.project} name={face.name} size={20} />
                  <span className="min-w-0 anywhere">
                    <span className="font-medium text-foreground">{face.name}</span>
                    {face.slug ? <span className="font-mono text-xs"> {face.slug}</span> : null}: {c.text}
                  </span>
                </span>
              );
            })}
          </span>
        }
      />
    </div>
  );
}
