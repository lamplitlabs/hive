"use client";

import { useMemo, useState, useSyncExternalStore } from "react";
import { CirclePauseIcon, EraserIcon, EyeOffIcon, PlayIcon, RotateCcwIcon, ShieldAlertIcon } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { Switch } from "@/components/ui/switch";
import { Clamp } from "@/components/hive/clamp";
import { ConfirmDialog } from "@/components/hive/confirm";
import { DocText } from "@/components/hive/doc-text";
import { StatusBadge } from "@/components/hive/status-badge";
import { Mono, ToneBadge, When } from "@/components/hive/who";
import { cn } from "@/lib/utils";
import { writes, type Runner, type Setting } from "@/lib/api";
import { settingHelp, settingLabel } from "@/lib/setting-labels";
import { choiceWords } from "@/components/settings/settings-state";
import { useApi } from "@/lib/use-api";

// Radix refuses an empty item value: a choice setting that takes "" (the
// per-role reasoning efforts) shows and saves it through this stand-in.
export const EMPTY_CHOICE = "__empty__";

// What a value should look like, shown while the owner types.
export function hint(s: Setting): string {
  if (s.secret) return "Private: saved on this machine, never shown here, to agents or in the activity log.";
  // The store also sends "decimal", which the API type does not list yet.
  switch (s.kind as string) {
    case "count":
      return "A whole number" + (s.min ? ", at least " + s.min : "") + ".";
    case "count-or-none":
      return "A whole number, or none.";
    case "credits":
      return "A whole number, at least " + (s.min ?? 30) + ".";
    case "number":
    case "decimal":
      return "A number, decimals allowed" + (s.min !== undefined && s.min !== null ? ", at least " + s.min : "") + ".";
    case "fraction":
      return "A fraction such as 2/3.";
    case "command":
      return "A program name or path.";
    case "identifier":
      return "A name, id or path. Never a secret.";
    case "reference":
      return "Where the key lives (op://VAULT/ITEM/FIELD, keychain://SERVICE/ACCOUNT or file:///PATH), never the key itself.";
    default:
      return "";
  }
}

// Who changed a row, as the owner reads it: the console writes "human" or
// "owner" for you; anything else is an agent or a tool.
function changedBy(who: string): string {
  return who === "human" || who === "owner" ? "you" : who;
}

const HIVE_SETTING = "Type this name after hive setting set to change it from a terminal";

// The quiet last line of a row: who changed it and when (nothing while it
// was never changed), the default when the value differs from it, then the
// raw key, labelled, for people who use the terminal.
export function RowMeta({ s, className }: { s: Setting; className?: string }) {
  // "init" wrote the legacy rows at store creation: that is not a change either.
  const unset = s.updated_by === "default" || s.updated_by === "init" || !s.updated_at;
  const atDefault = s.value === s.default;
  return (
    <div className={cn("flex min-w-0 flex-wrap items-center gap-x-3 gap-y-1 text-xs leading-relaxed text-muted-foreground", className)}>
      {unset ? null : (
        <span>
          Changed by {changedBy(s.updated_by || "someone")}, <When d={s.updated_at} />
        </span>
      )}
      {!atDefault && !s.secret ? (
        <span>
          Default: <span className="font-mono text-xs text-foreground/75">{choiceWords(s.name)?.[s.default] ?? (s.default || "empty")}</span>
        </span>
      ) : null}
      <SettingKey name={s.name} />
    </div>
  );
}

// The raw key, labelled so it never reads as part of the sentence before it.
// The raw keys are for people who also use the terminal: hidden unless the
// viewer turns on "Show setting keys" at the top of Settings. A per-browser
// choice (localStorage), read through a tiny store so every row follows the
// switch at once; the search still finds a row by its key either way.
const KEYS_PREF = "hive.settings.show-keys";
const keyListeners = new Set<() => void>();

function readShowKeys(): boolean {
  try {
    return window.localStorage.getItem(KEYS_PREF) === "1";
  } catch {
    return false;
  }
}

export function setShowKeys(on: boolean) {
  try {
    if (on) window.localStorage.setItem(KEYS_PREF, "1");
    else window.localStorage.removeItem(KEYS_PREF);
  } catch {
    // Private windows may refuse storage; the switch still works until reload.
  }
  memoKeys = on;
  for (const f of keyListeners) f();
}

let memoKeys: boolean | null = null;

export function useShowKeys(): boolean {
  return useSyncExternalStore(
    (cb) => {
      keyListeners.add(cb);
      return () => keyListeners.delete(cb);
    },
    () => (memoKeys ??= readShowKeys()),
    () => false,
  );
}

export function SettingKey({ name, className }: { name: string; className?: string }) {
  const show = useShowKeys();
  if (!show) return null;
  return (
    <span className={cn("min-w-0 text-xs text-muted-foreground anywhere", className)} title={HIVE_SETTING}>
      Key: <code className="font-mono text-xs text-muted-foreground/90">{name}</code>
    </span>
  );
}

// The left column of a settings row: the human name, one line of help
// (folded, with "More" when it runs longer - ADR-042 D5), then the quiet
// default/changed line with the key.
export function RowHead({ s, title, badge, children }: { s: Setting; title?: React.ReactNode; badge?: React.ReactNode; children?: React.ReactNode }) {
  // A documentation file the help names ("docs/security.md") is a link to its
  // page on the website. One node per text, so Clamp measures it once.
  const text = settingHelp(s.name, s.description);
  const help = useMemo(() => <DocText>{text}</DocText>, [text]);
  return (
    <div className="flex min-w-0 flex-col gap-1">
      <div className="flex min-w-0 flex-wrap items-center gap-x-2 gap-y-1">
        <span className="text-sm font-medium leading-snug text-foreground anywhere">{title ?? settingLabel(s.name)}</span>
        {s.secret ? (
          <ToneBadge tone="neutral" className="gap-1" title="Saved on this machine, never shown here or to agents">
            <EyeOffIcon className="size-3" aria-hidden /> Private
          </ToneBadge>
        ) : null}
        {badge}
      </div>
      {children ?? (
        <Clamp lines={2} className="text-[13px] text-muted-foreground">
          {help}
        </Clamp>
      )}
      <RowMeta s={s} className="mt-0.5" />
    </div>
  );
}

// One setting row, two columns from md up: what it is on the left, the
// editor for its kind with Save right next to it on the right; the hint for
// the kind appears while the owner types. On phones the editor stacks under
// the text. Saving is confirmed, then POST /api/v1/settings.
type SettingLabels = { on?: string; off?: string; choices?: Record<string, string> };

const INVALIDATES = (p: string) => p.startsWith("settings") || p.startsWith("harness") || p.startsWith("runner") || p.startsWith("compute") || p.startsWith("events") || p.startsWith("org");
const SAVED_NOTE = "Hive saves it right away and records that you changed it. The runner uses the new value from its next pass.";

// The one way a setting is saved (TASK-176): the owner changes the field,
// presses Save beside it (or Enter, or flips a switch), and this dialog
// says what changes before it writes. Every section of Settings, Harness
// included, goes through it. `pending` is the value to write; null keeps it
// closed. `change` is the sentence saying from what to what.
//
// `refused` is what the store answered when it would not take the value, said
// inside the dialog where the change is listed; `onError` hears a failed
// write and returns true when it has put the answer there (no toast then).
export function SettingSaveDialog({
  name,
  label,
  pending,
  onClose,
  change,
  warning,
  refused,
  onError,
}: {
  name: string;
  label: string;
  pending: string | null;
  onClose: () => void;
  change: React.ReactNode;
  warning?: string;
  refused?: React.ReactNode;
  onError?: (e: unknown) => boolean;
}) {
  return (
    <ConfirmDialog
      open={pending !== null}
      onOpenChange={(o) => !o && onClose()}
      title={<>Change &ldquo;{label}&rdquo;?</>}
      description={
        <span className="grid gap-2">
          <span className="block">{change}</span>
          {warning ? <span className="block text-warn">{warning}</span> : null}
          {refused ? (
            <span role="alert" data-save-refused className="block rounded-lg border border-bad/30 bg-bad/[0.06] px-3 py-2 text-foreground anywhere">
              {refused}
            </span>
          ) : null}
          <span className="block">{SAVED_NOTE}</span>
          <span className="block text-xs text-muted-foreground">
            Setting <span className="font-mono">{name}</span>
          </span>
        </span>
      }
      action="Save"
      success={label + " saved."}
      onConfirm={() => writes.setSetting(name, pending ?? "")}
      invalidates={INVALIDATES}
      onError={onError}
    />
  );
}

export function SettingRow({ s, canEdit, labels, title, warn, note }: { s: Setting; canEdit: boolean; labels?: SettingLabels; title?: React.ReactNode; warn?: (value: string) => string; note?: (value: string) => string }) {
  const [draftState, setDraftState] = useState({ name: s.name, value: s.value, draft: s.value });
  const [pending, setPending] = useState<string | null>(null);
  let draft = draftState.draft;
  if (draftState.name !== s.name || draftState.value !== s.value) {
    draft = s.value;
    setDraftState({ name: s.name, value: s.value, draft: s.value });
  }
  const setDraft = (value: string) => setDraftState({ name: s.name, value: s.value, draft: value });
  const dirty = draft !== s.value;
  const isSwitch = s.kind === "switch";
  const isChoice = s.kind === "choice";
  const isOn = s.value === "1";
  const isStop = s.name === "stop";
  const secret = !!s.secret;
  const kind = s.kind as string;
  const numeric = kind === "count" || kind === "count-or-none" || kind === "credits" || kind === "number" || kind === "decimal";
  const wide = s.kind === "command" || s.kind === "text" || s.kind === "identifier" || s.kind === "reference";
  const label = title ?? settingLabel(s.name);
  const named = typeof label === "string" ? label : settingLabel(s.name);
  const h = hint(s);
  const show = (v: string) => labels?.choices?.[v] ?? choiceWords(s.name)?.[v] ?? (v || "empty");
  // A value that stops work today (jobs_per_day at or under today's count)
  // says so under the editor - for the draft while the owner types, for the
  // saved value otherwise - and again in the confirm dialog.
  const warning = warn ? warn(dirty ? draft : s.value) : "";
  // What the value means, beside the field at all times (TASK-165: "0 - Hive rents nothing").
  const meaning = note ? note(dirty ? draft : s.value) : "";
  // A limit that may be lifted offers "No limit" as its own choice, not a word to know.
  const lifted = kind === "count-or-none" && /^(none|off|unlimited)$/i.test(s.value.trim());
  const pendingWarning = warn && pending !== null ? warn(pending) : "";
  return (
    <div className="grid gap-3 px-4 py-3 sm:px-5 md:grid-cols-[minmax(0,1fr)_auto] md:items-start md:gap-x-8">
      <RowHead s={s} title={label} />
      <div className="flex min-w-0 flex-col gap-1.5 md:max-w-[22rem] md:items-end">
        <div className="flex min-w-0 flex-wrap items-center gap-2 md:justify-end">
          {isSwitch ? (
            <div className="flex min-h-9 items-center gap-2.5">
              <Switch id={"sw-" + s.name} checked={isOn} disabled={!canEdit} onCheckedChange={(v) => setPending(v ? "1" : "0")} aria-label={named} />
              <label htmlFor={"sw-" + s.name} className={cn("text-sm", isOn ? (isStop ? "font-semibold text-bad" : "font-medium text-foreground") : "text-muted-foreground")}>
                {isOn ? labels?.on ?? "On" : labels?.off ?? "Off"}
              </label>
            </div>
          ) : (
            <>
              {isChoice ? (
                <Select value={draft || EMPTY_CHOICE} onValueChange={(v) => setDraft(v === EMPTY_CHOICE ? "" : v)} disabled={!canEdit}>
                  <SelectTrigger aria-label={named} className="h-9 w-64 max-w-full">
                    <SelectValue />
                  </SelectTrigger>
                  <SelectContent>
                    {(s.choices || []).map((c) => (
                      <SelectItem key={c || EMPTY_CHOICE} value={c || EMPTY_CHOICE}>
                        {show(c)}
                      </SelectItem>
                    ))}
                  </SelectContent>
                </Select>
              ) : (
                <Input
                  type={secret ? "password" : "text"}
                  inputMode={s.kind === "count" || s.kind === "credits" ? "numeric" : kind === "number" || kind === "decimal" ? "decimal" : undefined}
                  aria-label={named}
                  value={secret && !dirty ? "" : draft}
                  disabled={!canEdit}
                  placeholder={secret ? (s.value ? "Set (never shown)" : "Not set") : s.default || "Empty"}
                  onChange={(e) => setDraft(e.target.value)}
                  onKeyDown={(e) => {
                    // preventDefault: the dialog focuses its button at once and the same keypress would activate it.
                    if (e.key === "Enter" && dirty && canEdit) {
                      e.preventDefault();
                      setPending(draft);
                    }
                    if (e.key === "Escape") setDraft(s.value);
                  }}
                  className={cn("h-9", numeric ? "w-28 shrink-0 tnum" : wide ? "w-64 max-w-full" : "w-32 shrink-0")}
                />
              )}
              <Button size="sm" className="h-9" variant={dirty ? "default" : "outline"} disabled={!canEdit || !dirty} onClick={() => setPending(draft)}>
                Save
              </Button>
              {kind === "count-or-none" ? (
                <Button size="sm" className="h-9" variant={lifted ? "secondary" : "outline"} aria-pressed={lifted} disabled={!canEdit || lifted} onClick={() => setPending("none")}>
                  No limit
                </Button>
              ) : null}
              {dirty ? (
                <Button size="sm" className="h-9" variant="ghost" onClick={() => setDraft(s.value)} aria-label={"Undo the change to " + named}>
                  <RotateCcwIcon /> Undo
                </Button>
              ) : null}
              {secret && s.value && !dirty && canEdit ? (
                <Button size="sm" className="h-9" variant="ghost" onClick={() => setPending("")} aria-label={"Clear " + named}>
                  <EraserIcon /> Clear
                </Button>
              ) : null}
            </>
          )}
        </div>
        {h && (dirty || secret) ? <p className="text-xs leading-snug text-muted-foreground anywhere md:text-right">{h}</p> : null}
        {meaning ? <p className="text-xs leading-snug text-muted-foreground anywhere md:text-right">{meaning}</p> : null}
        {warning ? (
          <p role="status" className="text-xs leading-snug text-warn anywhere md:text-right">
            {warning}
          </p>
        ) : null}
      </div>
      <SettingSaveDialog
        name={s.name}
        label={named}
        pending={pending}
        onClose={() => setPending(null)}
        change={
          isSwitch ? (
            <>Turn it {pending === "1" ? "on" : "off"}{(pending === "1" ? labels?.on : labels?.off) ? <>: {pending === "1" ? labels?.on : labels?.off}</> : null}.</>
          ) : secret ? (
            pending ? (s.value ? "Replace the private value. It is never shown here." : "Set the private value. It is never shown here.") : "Clear the private value."
          ) : (
            <>
              From <Mono>{show(s.value)}</Mono> to <Mono>{show(pending ?? "")}</Mono>.
            </>
          )
        }
        warning={pendingWarning}
      />
    </div>
  );
}

// The emergency brake (the `stop` key), as the Danger zone card at the top
// of General: a heading row, one sentence on what is happening now, a
// status word and one button that does the opposite. Same write as the
// switch it replaces - setSetting("stop", "1"|"0") behind a confirm.
export function PauseCard({ s, canEdit }: { s: Setting; canEdit: boolean }) {
  const [pending, setPending] = useState<string | null>(null);
  const paused = s.value === "1";
  // "Working normally" only while the runner checks in; with the runner off
  // (or not known yet) nothing is paused, but nothing is working either.
  const runner = useApi<Runner>("runner", { refresh: 30000 });
  const state = runner.data?.available ? runner.data.daemon.state : "";
  const live = state === "running" || state === "alive";
  const off = !!runner.data && !live;
  return (
    <div className="grid min-w-0 gap-3 rounded-lg border border-status-failed/40 bg-status-failed-soft/30 p-4 sm:p-5">
      <h3 className="flex items-center gap-2 text-sm font-semibold leading-snug text-foreground">
        <ShieldAlertIcon className="size-4 shrink-0 text-status-failed" aria-hidden />
        Danger zone
      </h3>
      <div className="flex min-w-0 flex-wrap items-start gap-x-4 gap-y-3 sm:items-center">
        <div className="min-w-0 flex-1 basis-60">
          <p className="text-sm font-medium leading-snug text-foreground">{paused ? "All work is paused" : live ? "Agents are working normally" : "Nothing is paused"}</p>
          <p className="mt-0.5 max-w-2xl text-[13px] leading-relaxed text-muted-foreground">
            {paused
              ? "No new agent work starts on this machine until you resume. Nothing is lost while it waits."
              : off
                ? "The runner is off, so agents can't start new work right now anyway. Pausing keeps them from starting once it runs again."
                : "Your emergency brake. Pausing stops agents from starting new work on this machine; runs already going finish first."}
          </p>
          <RowMeta s={s} className="mt-1" />
        </div>
        <div className="flex w-full flex-wrap items-center gap-3 sm:w-auto">
          {/* The chip says what the brake is set to, so it never claims work runs while the runner is off. */}
          {paused ? <StatusBadge status="warning" label="Paused" /> : live ? <StatusBadge status="done" label="Running" /> : <StatusBadge status="neutral" label="Not paused" />}
          {paused ? (
            <Button className="flex-1 sm:flex-none" disabled={!canEdit} onClick={() => setPending("0")}>
              <PlayIcon /> Resume work
            </Button>
          ) : (
            <Button variant="outline" className="flex-1 text-bad hover:text-bad sm:flex-none" disabled={!canEdit} onClick={() => setPending("1")}>
              <CirclePauseIcon /> Pause all work
            </Button>
          )}
        </div>
      </div>
      <ConfirmDialog
        open={pending !== null}
        onOpenChange={(o) => !o && setPending(null)}
        title={pending === "1" ? "Pause all work?" : "Resume work?"}
        description={
          <span className="grid gap-2">
            <span className="block">{pending === "1" ? "Agents stop starting new work on this machine. Runs already going finish first. You can resume at any time." : "Agents start picking up work again on their next pass."}</span>
            <span className="block text-xs text-muted-foreground">
              Setting <span className="font-mono">{s.name}</span> to {pending === "1" ? "1" : "0"}
            </span>
          </span>
        }
        action={pending === "1" ? "Pause all work" : "Resume work"}
        destructive={pending === "1"}
        success={pending === "1" ? "All work paused. Runs already going will finish." : "Work resumed."}
        onConfirm={() => writes.setSetting(s.name, pending ?? "")}
        invalidates={INVALIDATES}
      />
    </div>
  );
}
