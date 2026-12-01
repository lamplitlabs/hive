"use client";

// Settings -> Computer use (ADR-048, docs/design/computer-use.md): whether an
// agent in a session may see and work apps on this Mac, the helper that
// holds the two macOS permissions, the grants, and the apps picked per
// project. It reads GET /api/v1/computer, which starts nothing and answers
// from the hub's last check; POST computer/check asks the helper, once on
// the card's own when nothing was checked yet and on Check again. The mode
// and the apps are the settings owner.computer_use and
// owner.computer_use.allow, saved through the page's one save dialog. The
// words and the rules live in computer-state.ts so node --test can check
// them; this file only renders.
import { useEffect, useRef, useState } from "react";
import { AppWindowIcon, CheckIcon, CopyIcon, Loader2Icon, PlusIcon, RefreshCwIcon, RotateCcwIcon, XIcon } from "lucide-react";
import { Button } from "@/components/ui/button";
import { DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuLabel, DropdownMenuTrigger } from "@/components/ui/dropdown-menu";
import { showApiError } from "@/components/hive/confirm";
import { ErrorNotice, Notice } from "@/components/hive/panel";
import { ToneBadge } from "@/components/hive/who";
import { RowMeta, SettingRow, SettingSaveDialog } from "@/components/settings/setting-row";
import {
  ALLOW_SETTING,
  ASK_NOTE,
  CAUTION,
  CHECKING,
  GRANTS,
  INTRO,
  MODES,
  MODE_SETTING,
  REMOTE,
  SETTING_UP,
  UNSUPPORTED,
  addApp,
  addProject,
  allowChanges,
  allowEntries,
  appChoices,
  appName,
  appsNote,
  askFailedLine,
  canCheck,
  checkFailedLine,
  checkFailure,
  checkedLine,
  grantRow,
  helperView,
  isRemote,
  modeNote,
  modeOf,
  needsFirstCheck,
  permissionsNote,
  projectsToAdd,
  removeApp,
  removeProject,
  renderAllow,
  type AllowEntry,
  type ComputerApp,
  type ComputerPayload,
  type GrantKind,
} from "@/components/settings/computer-state";
import { errorText, writes, type Setting } from "@/lib/api";
import { rel } from "@/lib/format";
import { settingLabel } from "@/lib/setting-labels";
import { useApi, useNow } from "@/lib/use-api";
import { cn } from "@/lib/utils";

export const COMPUTER_SETTING_KEYS = [MODE_SETTING, ALLOW_SETTING];
export const isComputerSetting = (name: string) => COMPUTER_SETTING_KEYS.includes(name);

// The mode's three values as the owner reads them, in the select and in the confirm.
const MODE_LABELS = { choices: Object.fromEntries(MODES.map((m) => [m.value, m.label])) };

const block = "grid gap-3 px-4 py-4 sm:px-5";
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

// One project's apps: chips that can be taken away, and a picker of the
// running apps. A never-allowed app is listed in the picker with its reason
// and cannot be picked.
function ProjectApps({ entry, entries, apps, canEdit, onChange }: { entry: AllowEntry; entries: AllowEntry[]; apps: ComputerApp[]; canEdit: boolean; onChange: (next: AllowEntry[]) => void }) {
  const choices = appChoices(entries, apps, entry.project);
  return (
    <li className="grid min-w-0 gap-2 rounded-lg border bg-background/40 p-3" aria-label={"Apps for " + entry.project}>
      <div className="flex min-w-0 flex-wrap items-center gap-2">
        <span className="min-w-0 flex-1 truncate font-mono text-[13px] font-medium text-foreground" title={entry.project}>
          {entry.project}
        </span>
        {canEdit ? (
          <Button type="button" variant="ghost" size="sm" className="text-muted-foreground" onClick={() => onChange(removeProject(entries, entry.project))} aria-label={"Remove " + entry.project + " from computer use"}>
            Remove project
          </Button>
        ) : null}
      </div>
      {entry.apps.length ? (
        <ul className="flex min-w-0 flex-wrap gap-1.5" role="list">
          {entry.apps.map((id) => {
            const name = appName(apps, id);
            return (
              <li key={id} className="flex min-w-0 max-w-full items-center gap-2 rounded-lg border bg-card py-1 pr-1 pl-2.5">
                <span className="grid min-w-0">
                  <span className="truncate text-[13px] font-medium leading-tight text-foreground">{name}</span>
                  {name !== id ? <span className="truncate font-mono text-xs leading-tight text-muted-foreground">{id}</span> : null}
                </span>
                {canEdit ? (
                  <Button type="button" variant="ghost" size="icon-xs" className="shrink-0 rounded-full text-muted-foreground hover:text-foreground" onClick={() => onChange(removeApp(entries, entry.project, id))} aria-label={"Remove " + name + " from " + entry.project}>
                    <XIcon aria-hidden />
                  </Button>
                ) : null}
              </li>
            );
          })}
        </ul>
      ) : (
        <p className={hint}>No apps yet. A project without apps gets no computer use, and is left out when you save.</p>
      )}
      {canEdit ? (
        <div>
          <DropdownMenu>
            <DropdownMenuTrigger asChild>
              <Button type="button" variant="outline" size="sm" disabled={!choices.length} aria-label={"Add an app to " + entry.project}>
                <PlusIcon aria-hidden /> Add an app
              </Button>
            </DropdownMenuTrigger>
            <DropdownMenuContent align="start" className="w-80 max-w-[calc(100vw-1.5rem)]">
              <DropdownMenuLabel>Apps open on this Mac</DropdownMenuLabel>
              {choices.map((c) => (
                <DropdownMenuItem key={c.id} disabled={c.disabled} onSelect={() => onChange(addApp(entries, apps, entry.project, c.id))} className="items-start gap-2 py-1.5 data-disabled:opacity-100">
                  <AppWindowIcon className={cn("mt-0.5 size-4", c.disabled ? "text-muted-foreground/60" : "text-muted-foreground")} aria-hidden />
                  <span className="grid min-w-0 gap-0.5">
                    <span className={cn("text-sm leading-tight", c.disabled ? "text-muted-foreground" : "text-foreground")}>{c.name}</span>
                    <span className={cn("text-xs leading-snug whitespace-normal text-muted-foreground anywhere", !c.disabled && "font-mono")}>{c.note}</span>
                  </span>
                </DropdownMenuItem>
              ))}
            </DropdownMenuContent>
          </DropdownMenu>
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
  const [pendingAllow, setPendingAllow] = useState<string | null>(null);
  const [draft, setDraft] = useState<{ base: string; entries: AllowEntry[] } | null>(null);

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
  // The draft follows the saved list until the owner changes it, and again once a save lands.
  const entries = draft && draft.base === savedValue ? draft.entries : saved;
  const value = renderAllow(entries);
  const dirty = value !== savedValue;
  const changes = allowChanges(saved, entries, apps);
  const toAdd = projectsToAdd(d.projects ?? [], entries);
  const change = (next: AllowEntry[]) => setDraft({ base: savedValue, entries: next });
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
        <div className={block}>
          <p className={hint}>{INTRO}</p>
        </div>

        {/* The mode is a setting like any other: the page's own row, its Save and its confirm. */}
        {modeRow ? <SettingRow s={modeRow} canEdit={canEdit} labels={MODE_LABELS} note={modeNote} /> : null}

        <section className={block} aria-label="Helper">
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

        <section className={block} aria-label="macOS permissions">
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

        <section className={block} aria-label={settingLabel(ALLOW_SETTING)}>
          <div className="flex min-w-0 flex-col gap-1">
            <h3 className={heading}>{settingLabel(ALLOW_SETTING)}</h3>
            <p className={hint}>Picked for each project: an agent sees and controls these apps and nothing else on the screen. A project that is not listed gets no computer use.</p>
            {allowRow ? <RowMeta s={allowRow} className="mt-0.5" /> : null}
          </div>
          {/* Where the apps are picked, so it is read before the browser is. */}
          {mode !== "off" ? <Notice tone="warn">{CAUTION}</Notice> : null}
          {entries.length ? (
            <ul className="grid min-w-0 gap-2" role="list">
              {entries.map((e) => (
                <ProjectApps key={e.project} entry={e} entries={entries} apps={apps} canEdit={canEdit} onChange={change} />
              ))}
            </ul>
          ) : (
            <p className={hint}>No project has apps yet.</p>
          )}
          {noApps ? <p className={hint}>{noApps}</p> : null}
          {canEdit ? (
            <div className="flex min-w-0 flex-wrap items-center gap-2">
              <DropdownMenu>
                <DropdownMenuTrigger asChild>
                  <Button type="button" variant="outline" size="sm" disabled={!toAdd.length}>
                    <PlusIcon aria-hidden /> Add a project
                  </Button>
                </DropdownMenuTrigger>
                <DropdownMenuContent align="start" className="max-w-[calc(100vw-1.5rem)]">
                  <DropdownMenuLabel>Projects without apps</DropdownMenuLabel>
                  {toAdd.map((p) => (
                    <DropdownMenuItem key={p} onSelect={() => change(addProject(entries, p))} className="font-mono text-[13px]">
                      {p}
                    </DropdownMenuItem>
                  ))}
                </DropdownMenuContent>
              </DropdownMenu>
              <span className="min-w-0 flex-1" />
              {dirty ? (
                <Button type="button" size="sm" variant="ghost" onClick={() => setDraft(null)} aria-label={"Undo the change to " + settingLabel(ALLOW_SETTING)}>
                  <RotateCcwIcon aria-hidden /> Undo
                </Button>
              ) : null}
              <Button type="button" size="sm" variant={dirty ? "default" : "outline"} disabled={!dirty} onClick={() => setPendingAllow(value)}>
                Save
              </Button>
            </div>
          ) : null}
        </section>
      </div>

      <SettingSaveDialog
        name={ALLOW_SETTING}
        label={settingLabel(ALLOW_SETTING)}
        pending={pendingAllow}
        onClose={() => setPendingAllow(null)}
        change={
          <span className="grid gap-1">
            {changes.map((line) => (
              <span key={line} className="block">
                {line}
              </span>
            ))}
          </span>
        }
      />
    </div>
  );
}
