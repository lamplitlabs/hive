"use client";

// Settings -> Computer use (ADR-048, docs/design/computer-use.md): whether an
// agent in a session may see and work apps on this Mac, the helper that
// holds the two macOS permissions, the grants, and the apps picked per
// project. It reads GET /api/v1/computer, which starts nothing and answers
// from the hub's last check; POST computer/check asks the helper, once on
// the card's own when nothing was checked yet and on Check again. The mode
// and the apps are the settings owner.computer_use and
// owner.computer_use.allow, saved through the page's one save dialog.
//
// The apps: each project by its name, its apps as chips with their picture,
// and a picker (app-picker.tsx) that searches every app the hub lists for
// this Mac. Whatever is picked or taken away lands in a draft; nothing is
// written until Save and its confirm dialog, which lists the changes and,
// when the store refuses the list, says why. The words and the rules live
// in computer-state.ts so node --test can check them; this file only
// renders.
import { useEffect, useRef, useState, useSyncExternalStore } from "react";
import { AlertTriangleIcon, CheckIcon, CopyIcon, ListChecksIcon, Loader2Icon, PlusIcon, RefreshCwIcon, RotateCcwIcon, XIcon } from "lucide-react";
import { Button } from "@/components/ui/button";
import { DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuLabel, DropdownMenuTrigger } from "@/components/ui/dropdown-menu";
import { ProjectAvatar } from "@/components/hive/avatar";
import { showApiError } from "@/components/hive/confirm";
import { ErrorNotice, Notice } from "@/components/hive/panel";
import { ToneBadge } from "@/components/hive/who";
import { AppIcon, AppPicker } from "@/components/settings/app-picker";
import { RowMeta, SettingRow, SettingSaveDialog } from "@/components/settings/setting-row";
import {
  ALLOW_SETTING,
  APPS_HINT,
  ASK_NOTE,
  CHECKING,
  GRANTS,
  INTRO,
  MODES,
  MODE_SETTING,
  NO_APPS,
  NO_PROJECTS,
  NO_PROJECTS_LEFT,
  NO_PROJECTS_READ,
  NO_PROJECTS_YET,
  OFF_APPS,
  REFUSED_FIX,
  REFUSED_TITLE,
  REMOTE,
  SETTING_UP,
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
  askFailedLine,
  canCheck,
  cautionLine,
  checkFailedLine,
  checkFailure,
  checkedLine,
  consoleBrowser,
  grantRow,
  helperView,
  isRemote,
  modeNote,
  modeOf,
  needsFirstCheck,
  permissionsNote,
  projectFace,
  projectsToAdd,
  removeApp,
  removeProject,
  renderAllow,
  sameAsSaved,
  saveRefusal,
  saveWarning,
  togglePick,
  unsavedCount,
  unsavedLine,
  type AllowDraft,
  type AllowEntry,
  type AppFace,
  type ComputerApp,
  type ComputerPayload,
  type GrantKind,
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

// The card's own check went wrong, or saw nothing, since this page was
// loaded: it is not sent again when the card comes back (the section picker
// and the search unmount it), because each one starts the helper for up to
// 20 seconds. A check that lands clears it, and so does a reload of the page.
let ownCheckFailed = false;

export function ComputerUseCard({ canEdit, settings }: { canEdit: boolean; settings: Setting[] }) {
  const q = useApi<ComputerPayload>("computer", { refresh: 60000 });
  const now = useNow();
  // What Set up, Ask macOS or a check answered: the same object, newer than the last read.
  const [answered, setAnswered] = useState<{ data: ComputerPayload; at: number } | null>(null);
  const [busy, setBusy] = useState<"" | "setup" | "check" | GrantKind>("");
  // The line under the permission rows when a check or Ask macOS could not reach the helper.
  const [checkFailed, setCheckFailed] = useState("");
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

  const d = answered && answered.at >= q.updatedAt ? answered.data : q.data;
  const reload = q.reload;

  // Reading the card starts nothing on the Mac. A hub that has not asked the
  // helper since it started says so (checked_at: null), and the card then
  // asks once: one POST for as long as this card is on the page, whatever
  // it answers. After that it is the owner's Check again.
  const first = useRef(false);
  const shown = useRef(true);
  useEffect(() => {
    shown.current = true;
    return () => {
      shown.current = false;
    };
  }, []);
  const wantsFirst = canEdit && !busy && needsFirstCheck(d);
  useEffect(() => {
    if (!wantsFirst || first.current || ownCheckFailed) return;
    // Set before the write leaves, and never cleared: a second run of this
    // effect (React runs it twice in development) sends nothing.
    first.current = true;
    setBusy("check");
    writes
      .computerCheck()
      .then((data) => {
        ownCheckFailed = !data.checked_at;
        if (!shown.current) return;
        setAnswered({ data, at: Date.now() });
        setCheckFailed(checkFailedLine(checkFailure(d, data)));
        // The cache holds what was seen, so coming back to the page does not ask again.
        void reload();
      })
      .catch((e: unknown) => {
        ownCheckFailed = true;
        if (shown.current) setCheckFailed(checkFailedLine(errorText(e).error));
      })
      .finally(() => {
        if (shown.current) setBusy("");
      });
    // `d` is read once, when the check leaves: it is what the check is compared with.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [wantsFirst, reload]);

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
  const helper = helperView(d.helper);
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

  const run = async (what: "setup" | GrantKind) => {
    setBusy(what);
    try {
      const data = what === "setup" ? await writes.computerSetup() : await writes.computerRequest(what);
      setAnswered({ data, at: Date.now() });
      // Ask macOS that could not start the helper: the hub says why in the
      // helper's place, this once. Say it under the rows and read the card
      // again, so the helper's own block says what the helper is.
      const why = what === "setup" ? "" : checkFailure(d, data);
      setCheckFailed(askFailedLine(why));
      if (why) await q.reload();
    } catch (e) {
      showApiError(e, what === "setup" ? "Hive couldn't set up the helper. Try again." : "Hive couldn't ask macOS. Try again.");
    } finally {
      setBusy("");
    }
  };
  // Check again: Hive starts the helper and asks it what macOS granted and
  // which apps are open. While it may not start the helper (Off, or no
  // helper of this build), and in a console that may not change settings,
  // there is nothing to ask, so the card is read again.
  const check = async () => {
    setBusy("check");
    try {
      let failed = "";
      if (canEdit && canCheck(d)) {
        const data = await writes.computerCheck();
        setAnswered({ data, at: Date.now() });
        failed = checkFailedLine(checkFailure(d, data));
        if (data.checked_at) ownCheckFailed = false;
      }
      setCheckFailed(failed);
      await q.reload();
    } catch (e) {
      showApiError(e, "Hive couldn't check the permissions. Try again.");
    } finally {
      setBusy("");
    }
  };
  const checking = busy === "check";
  const asking = GRANTS.some((g) => grantRow(d, g.what).canAsk);
  const lastChecked = checkedLine(d.checked_at, d.checked_at ? rel(d.checked_at, now) : "");
  const permissions = permissionsNote(d);
  const noApps = appsNote(d, checking);

  return (
    <div className="grid min-w-0 gap-4">
      <div className="min-w-0 divide-y overflow-hidden rounded-lg border bg-card">
        <div className={blockClass}>
          <p className={hint}>{INTRO}</p>
        </div>

        {/* The mode is a setting like any other: the page's own row, its Save and its confirm. */}
        {modeRow ? <SettingRow s={modeRow} canEdit={canEdit} labels={MODE_LABELS} note={modeNote} /> : null}

        <section className={blockClass} aria-label="Helper">
          <div className="grid gap-3 md:grid-cols-[minmax(0,1fr)_auto] md:items-start md:gap-x-8">
            <div className="flex min-w-0 flex-col gap-1">
              <div className="flex min-w-0 flex-wrap items-center gap-2">
                <h3 className={heading}>Helper</h3>
                <ToneBadge tone={helper.tone}>{helper.status}</ToneBadge>
              </div>
              <p className={hint}>{helper.detail}</p>
            </div>
            {helper.action && canEdit ? (
              <Button type="button" size="sm" variant={d.helper?.state === "missing" ? "default" : "outline"} disabled={!!busy} onClick={() => void run("setup")} className="md:justify-self-end">
                {busy === "setup" ? <Loader2Icon className="animate-spin" aria-hidden /> : null}
                {helper.action}
              </Button>
            ) : null}
          </div>
          {busy === "setup" ? (
            <p className={hint} role="status">
              {SETTING_UP}
            </p>
          ) : null}
          {helper.command ? <CopyCommand command={helper.command} /> : null}
        </section>

        <section className={blockClass} aria-label="macOS permissions">
          <div className="flex min-w-0 flex-wrap items-center gap-2">
            <h3 className={cn(heading, "min-w-0 flex-1")}>macOS permissions</h3>
            {lastChecked && !checking ? (
              <span className="text-xs text-muted-foreground" title={d.checked_at ?? undefined} data-checked>
                {lastChecked}
              </span>
            ) : null}
            <Button type="button" variant="outline" size="sm" disabled={!!busy} onClick={() => void check()}>
              {checking ? <Loader2Icon className="animate-spin" aria-hidden /> : <RefreshCwIcon aria-hidden />}
              Check again
            </Button>
          </div>
          <ul className="grid min-w-0 divide-y rounded-lg border" role="list">
            {GRANTS.map((g) => {
              const v = grantRow(d, g.what, checking, !!checkFailed);
              return (
                <li key={g.what} className="grid min-w-0 gap-2 px-3 py-2.5 sm:grid-cols-[minmax(0,1fr)_auto] sm:items-center sm:gap-x-4">
                  <div className="grid min-w-0 gap-0.5">
                    <div className="flex min-w-0 flex-wrap items-center gap-2">
                      <span className="text-sm font-medium text-foreground">{g.title}</span>
                      <span className="text-[13px] text-muted-foreground">{g.purpose}</span>
                      <ToneBadge tone={v.tone}>{v.status}</ToneBadge>
                    </div>
                    {v.note ? <p className="text-[13px] leading-snug text-muted-foreground">{v.note}</p> : null}
                  </div>
                  {v.canAsk && canEdit ? (
                    <Button type="button" size="sm" variant="outline" disabled={!!busy} onClick={() => void run(g.what)} aria-label={"Ask macOS for " + g.title}>
                      {busy === g.what ? <Loader2Icon className="animate-spin" aria-hidden /> : null}
                      Ask macOS
                    </Button>
                  ) : null}
                </li>
              );
            })}
          </ul>
          {checking ? (
            <p className={hint} role="status">
              {CHECKING}
            </p>
          ) : checkFailed ? (
            <p className={hint} role="alert" data-check-failed>
              {checkFailed}
            </p>
          ) : null}
          {asking ? <p className={hint}>{ASK_NOTE}</p> : null}
          {/* What the two permissions are given to, and how to take them away: shown once a helper can hold them, also while Off. */}
          {permissions ? (
            <Notice tone="warn">
              <span data-permissions-note>{permissions}</span>
            </Notice>
          ) : null}
        </section>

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
