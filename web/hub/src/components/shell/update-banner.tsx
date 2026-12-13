"use client";

import Link from "next/link";
import { useCallback, useEffect, useState, useSyncExternalStore } from "react";
import { ArrowUpCircleIcon, CircleCheckIcon, DownloadIcon, ExternalLinkIcon, Loader2Icon, XIcon } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Confirm } from "@/components/hive/confirm";
import { daemonUpdateText, pendingUpdate } from "@/components/hive/daemon-control-state";
import { errorText, writes, type ChatListResponse, type Runner, type RunningPayload, type ServicePayload, type UpdatePayload } from "@/lib/api";
import { hrefs } from "@/lib/nav";
import { cn } from "@/lib/utils";
import {
  UPDATE_DONE_KEY,
  UPDATE_POLL_IDLE_MS,
  UPDATE_POLL_INSTALLING_MS,
  askedNote,
  readDismissed,
  updateApplyView,
  updateBanner,
  updateConfirm,
  updateNotice,
  runnerLeft,
  updateSettled,
  updatedDetail,
  updatedLine,
  versionLabel,
  writeDismissed,
  type UpdateStorage,
} from "@/lib/update-state";
import { useApi, useNow } from "@/lib/use-api";
import { RailTip } from "./rail-tip";

// "Hive vX is available" over every page (TASK-087), when a look for a
// release found one newer than this build. Hive looks when it starts and
// once an hour after that (setting update.latest_url: Hive's own releases
// unless it is off, and then nothing is ever shown). Dismissing hides it
// for that release in this browser; the next release shows again.
// On update.channel release it offers "Update and restart" (TASK-093): a
// dialog first says what is put on hold and that it carries on; on yes the hub
// installs the release the way `hive update` does, then restarts Hive on it
// at once, the runs in flight on hold. The page reloads by itself on the
// new console (use-api.ts) and one line says the update worked. The words
// and the rules live in lib/update-state.ts.
const listeners = new Set<() => void>();
function storage(): UpdateStorage | null {
  try {
    return window.localStorage;
  } catch {
    return null;
  }
}
function subscribe(cb: () => void) {
  listeners.add(cb);
  window.addEventListener("storage", cb);
  return () => {
    listeners.delete(cb);
    window.removeEventListener("storage", cb);
  };
}
const snapshot = () => readDismissed(storage()) ?? "";
// The release this browser asked Hive to install, until the new console
// has said so (or the install failed).
const askedSnapshot = () => {
  try {
    return storage()?.getItem(UPDATE_DONE_KEY) ?? "";
  } catch {
    return "";
  }
};
function writeAsked(latest: string) {
  try {
    if (latest) storage()?.setItem(UPDATE_DONE_KEY, latest);
    else (storage() as Storage | null)?.removeItem(UPDATE_DONE_KEY);
  } catch {
    // private mode or storage disabled: the new console just says nothing
  }
  for (const l of listeners) l();
}

const noChange = () => () => {};
// Hive.app gives its pages a message handler; a browser has none.
const inApp = () => !!(window as unknown as { webkit?: { messageHandlers?: { hiveNotify?: unknown } } }).webkit?.messageHandlers?.hiveNotify;

const TONE = { info: "text-muted-foreground", ok: "text-ok", bad: "text-bad" } as const;

// Everything the banner and the sidebar's line know about the update, and
// the dialog both open. Each caller holds its own dialog; the data under
// them is shared (use-api), so the two always say the same.
// `place`: where "Update now?" is asked. The page's banner asks under its own
// line; the sidebar's and the phone sheet's notice have no room for a
// question, so theirs opens in the side column.
function useUpdate(place: "here" | "column" = "here") {
  const [posting, setPosting] = useState(false);
  const [postError, setPostError] = useState("");
  const [fast, setFast] = useState(false);
  const [confirming, setConfirming] = useState(false);
  const { data, reload } = useApi<UpdatePayload>("update", { refresh: fast ? UPDATE_POLL_INSTALLING_MS : UPDATE_POLL_IDLE_MS });
  const installed = data?.apply?.state === "installed";
  // Once the release is in place, the runner's own words say what it waits for.
  const running = useApi<RunningPayload>(installed ? "running" : null, { refresh: 30000 });
  // What the dialog names as in progress: read only while it is open.
  const runner = useApi<Runner>(confirming || installed ? "runner" : null, { refresh: 30000 });
  const chats = useApi<ChatListResponse>(confirming ? "chat" : null, { refresh: 30000 });
  // Whether a service keeps the runner: asked only where this console is
  // not the service's own, since that one's runner is kept the same way.
  const service = useApi<ServicePayload>((confirming || installed) && data?.service === false ? "service" : null, { refresh: 60000 });
  const runnerBack = data?.service === false && service.data ? service.data.service.installed : undefined;
  const dismissed = useSyncExternalStore(subscribe, snapshot, () => "");
  const asked = useSyncExternalStore(subscribe, askedSnapshot, () => "");
  const dismiss = useCallback((latest: string) => {
    writeDismissed(storage(), latest);
    for (const l of listeners) l();
  }, []);
  const daemon = running.data?.daemon;
  const waitText = daemon ? daemonUpdateText(pendingUpdate(daemon)) : "";
  const alive = runner.data ? ["running", "alive"].includes(runner.data.daemon.state) : undefined;
  // Inside Hive.app the app starts its own console again on a new program.
  const app = useSyncExternalStore(noChange, inApp, () => false);
  // The runner's last word, which outlives it where nothing starts another.
  const left = runner.data ? runnerLeft(runner.data.daemon.note) : undefined;
  const view = updateApplyView(data, { posting, postError, waitText, runner: alive, app, runnerBack, runnerLeft: left });
  // Ask every two seconds while the hub installs and while Hive restarts
  // on the release, every 15 minutes otherwise (state adjusted while
  // rendering, React's pattern for derived state).
  const soon = view.installing || view.restarting;
  if (soon !== fast) setFast(soon);
  const now = useNow(60000);
  // An install that failed, or found nothing newer, will say nothing later.
  const settled = updateSettled(data, asked || null, now);
  useEffect(() => {
    if (settled) writeAsked("");
  }, [settled]);
  const apply = useCallback(async () => {
    setPosting(true);
    setPostError("");
    try {
      const started = await writes.applyUpdate();
      writeAsked(askedNote(started.latest ?? "", Date.now()));
      // The button stays busy until the page has read what the hub says
      // now. Over a slow link that read takes a moment, and without this
      // the banner offered the update again for as long.
      void reload().finally(() => setPosting(false));
    } catch (e) {
      const t = errorText(e);
      setPostError(t.why || t.error);
      setPosting(false);
      void reload();
      throw e;
    }
  }, [reload]);
  const confirm = updateConfirm(data, {
    runs: runner.data?.jobs.running ?? 0,
    sessions: (chats.data?.conversations ?? []).filter((c) => c.status === "running").length,
    app,
    runner: alive,
    runnerBack,
  });
  const dialog = (
    <Confirm
      place={place}
      open={confirming}
      onOpenChange={setConfirming}
      title={confirm.title}
      description={
        <span data-testid="update-confirm" className="grid gap-2">
          {confirm.lines.map((line) => (
            <span key={line}>{line}</span>
          ))}
        </span>
      }
      action={confirm.action}
      dismiss={confirm.dismiss}
      success={confirm.success}
      onConfirm={apply}
      // The refusal is said beside the button that asked, not in a toast.
      onError={() => {
        setConfirming(false);
        return true;
      }}
      invalidates={(p) => ["update", "running", "runner"].some((path) => p === path || p.startsWith(path + "?") || p.startsWith(path + "/"))}
    />
  );
  // The console this page reloaded onto runs the release it asked for.
  const done = updatedLine(data, asked || null, now);
  // What happens to the work that was on hold: by itself, or once the
  // owner starts a runner nothing keeps.
  const doneDetail = updatedDetail({ runnerLeft: left, runnerBack });
  return { data, view, dismissed, dismiss, done, doneDetail, hideDone: () => writeAsked(""), ask: () => setConfirming(true), dialog };
}

export function UpdateBanner() {
  const { data, view, dismissed, dismiss, done, doneDetail, hideDone, ask, dialog } = useUpdate();
  const b = updateBanner(data, dismissed || null);
  const working = view.installing || view.restarting;
  if (!b) {
    if (!done) return null;
    return (
      <div role="status" data-testid="update-done" className="mb-4 flex items-center gap-x-3 rounded-lg border bg-card px-3 py-1.5 text-[13px] text-foreground">
        <CircleCheckIcon aria-hidden className="size-4 shrink-0 text-ok" />
        <span className="min-w-0 flex-1 anywhere">
          <span className="font-medium">{done}</span> <span className="text-muted-foreground">{doneDetail.line}</span>
        </span>
        <Button size="icon-xs" variant="ghost" aria-label="Hide this line" title="Hide" onClick={hideDone}>
          <XIcon aria-hidden />
        </Button>
      </div>
    );
  }
  return (
    // One quiet line, not a coloured box: an update is good news, never an
    // alarm. The build this machine runs is in the tooltip, for whoever wants it.
    <div role="status" data-testid="update-banner" className="mb-4 flex flex-wrap items-center gap-x-3 gap-y-1.5 rounded-lg border bg-card px-3 py-1.5 text-[13px] text-foreground">
      {/* While Hive installs or restarts the mark turns, so the line reads as work going on and not as news still waiting. */}
      {working ? <Loader2Icon aria-hidden data-testid="update-working" className="size-4 shrink-0 animate-spin text-ok" /> : <ArrowUpCircleIcon aria-hidden className="size-4 shrink-0 text-ok" />}
      {/* The words keep a line's worth of room: on a wider screen the buttons wrap under them instead of squeezing them to a word a line. On a phone the banner keeps to one row so the page's list starts high: the title links to the release notes and the running version waits in its tooltip. */}
      <span className="min-w-0 flex-1 anywhere sm:basis-56" title={b.detail}>
        {b.href ? (
          <a href={b.href} target="_blank" rel="noreferrer noopener" className="font-medium underline underline-offset-2 sm:hidden">
            {view.headline ?? b.title}
          </a>
        ) : null}
        <span className={cn("font-medium", b.href && "max-sm:hidden")}>{view.headline ?? b.title}</span> <span className="sr-only">{b.detail}</span>
        {view.line ? (
          <span data-testid="update-apply-line" className={cn("block leading-snug", view.tone ? TONE[view.tone] : "text-muted-foreground")}>
            {view.line}
          </span>
        ) : null}
      </span>
      {view.button ? (
        <Button size="xs" data-testid="update-apply" disabled={view.busy} title={view.buttonTitle} aria-label={view.button} onClick={ask}>
          <DownloadIcon aria-hidden data-icon="inline-start" />
          {/* A phone's banner keeps to one row: one word there, and the dialog says the rest. */}
          <span className="sm:hidden">{view.buttonShort ?? view.button}</span>
          <span className="max-sm:hidden">{view.button}</span>
        </Button>
      ) : null}
      {b.href ? (
        <Button asChild size="xs" variant="ghost" className="text-muted-foreground max-sm:hidden">
          <a href={b.href} target="_blank" rel="noreferrer noopener">
            Release notes
            <ExternalLinkIcon aria-hidden data-icon="inline-end" />
          </a>
        </Button>
      ) : null}
      {/* Nothing to hide while Hive works on it: this line is the only word on how it goes. */}
      {working ? null : (
        <Button size="icon-xs" variant="ghost" aria-label={`Hide until the next release after ${b.latest}`} title="Hide until the next release" onClick={() => dismiss(b.latest)}>
          <XIcon aria-hidden />
        </Button>
      )}
      {dialog}
    </div>
  );
}

// Whether a release waits for the owner: the dot on the phone's More tab,
// where the line below sits out of sight until the sheet is opened.
export function useUpdateWaiting(): boolean {
  const { data } = useApi<UpdatePayload>("update", { refresh: UPDATE_POLL_IDLE_MS });
  const dismissed = useSyncExternalStore(subscribe, snapshot, () => "");
  return !!updateBanner(data, dismissed || null);
}

// The same news at the foot of the sidebar and in the phone's More sheet.
// Sessions fills the window and carries no banner, so without this line a
// person who lives there would never hear of a release. One click opens
// the same dialog; where this machine cannot install by itself (a source
// build, a package manager's program) it leads to the page whose banner
// says what to do.
export function UpdateNotice({ className }: { className?: string }) {
  const { data, view, dismissed, done, doneDetail, hideDone, ask, dialog } = useUpdate("column");
  const n = updateNotice(data, dismissed || null, view);
  const row = "group flex w-full min-w-0 items-center gap-2.5 rounded-lg border bg-card px-2 py-1.5 text-left transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring collapsed:justify-center collapsed:border-0 collapsed:bg-transparent collapsed:px-0";
  if (!n) {
    // The console this page reloaded onto runs the release it asked for:
    // said here too, for whoever pressed Update on Sessions. A click hides it.
    if (!done) return null;
    return (
      <RailTip label={done} hint={doneDetail.line}>
        <button type="button" data-testid="update-notice-done" title="Hide" onClick={hideDone} className={cn(row, "hover:bg-muted", className)}>
          <span aria-hidden className="relative inline-flex size-7 shrink-0 items-center justify-center rounded-md bg-muted text-ok">
            <CircleCheckIcon className="size-4" strokeWidth={1.75} />
          </span>
          <span className="min-w-0 flex-1 collapsed:sr-only">
            <span className="block truncate text-[13px] font-medium leading-tight text-foreground">{done}</span>{" "}
            <span className="block truncate text-xs leading-tight text-muted-foreground">{doneDetail.short}</span>
          </span>
        </button>
      </RailTip>
    );
  }
  const inside = (
    <>
      <span aria-hidden className="relative inline-flex size-7 shrink-0 items-center justify-center rounded-md bg-muted text-ok">
        {n.action === "none" ? <Loader2Icon className="size-4 animate-spin" strokeWidth={1.75} /> : <ArrowUpCircleIcon className="size-4" strokeWidth={1.75} />}
      </span>
      <span className="min-w-0 flex-1 collapsed:sr-only">
        <span className="block truncate text-[13px] font-medium leading-tight text-foreground">{n.label}</span>{" "}
        <span className={cn("block truncate text-xs leading-tight", n.action === "none" ? "text-muted-foreground" : "text-link")}>{n.sub}</span>
      </span>
    </>
  );
  return (
    <>
      <RailTip label={n.label} hint={n.sub}>
        {n.action === "confirm" ? (
          <button type="button" data-testid="update-notice" title={view.buttonTitle} onClick={ask} className={cn(row, "hover:bg-muted", className)}>
            {inside}
          </button>
        ) : n.action === "page" ? (
          <Link href={hrefs.settings("daemon")} data-testid="update-notice" className={cn(row, "hover:bg-muted", className)}>
            {inside}
          </Link>
        ) : (
          <div role="status" data-testid="update-notice" className={cn(row, className)}>
            {inside}
          </div>
        )}
      </RailTip>
      {dialog}
    </>
  );
}

// The Hive this console talks to, as one quiet line (the full string on hover).
export function RunningVersion({ className }: { className?: string }) {
  const { data } = useApi<UpdatePayload>("update", { refresh: UPDATE_POLL_IDLE_MS });
  const label = versionLabel(data?.running);
  if (!label) return null;
  return (
    <p data-testid="running-version" title={`Hive ${data?.running}`} className={cn("tnum truncate px-1 text-[11px] leading-tight text-muted-foreground collapsed:sr-only", className)}>
      Hive {label}
    </p>
  );
}
