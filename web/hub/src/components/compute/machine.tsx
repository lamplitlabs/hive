"use client";

import Link from "next/link";
import { useState } from "react";
import { BanIcon, ServerIcon } from "lucide-react";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { ProjectAvatar } from "@/components/hive/avatar";
import { AskProvider, AskSlot, Confirm, askCard, useAskHost } from "@/components/hive/confirm";
import { LogoTile } from "@/components/hive/logo";
import { StatusBadge } from "@/components/hive/status-badge";
import { When } from "@/components/hive/who";
import { cn } from "@/lib/utils";
import { plural, statusTone } from "@/lib/format";
import { agentName, statusWord } from "@/lib/words";
import { hrefs } from "@/lib/nav";
import { writes, type Executor, type HandDevice, type HarnessSession } from "@/lib/api";
import { JobStopButton } from "@/components/hive/job-stop";
import { machineJobMeta, machineJobs, machineJobsHeading, machineJobsLabel, moreJobsLabel, shownJobs } from "./machine-jobs-state";
import { machineLabels, machineLogoKey, machineProjects, slotsMeter, thisMachineOs } from "./compute-state";
import { Meter } from "./meter";



// What kind of machine a row is, as a person would say it.
function kindWord(e: Executor): string {
  const k = (e.kind || "").toLowerCase();
  if (k === "local" || e.name === "local") return "This machine";
  if (k === "ssh") return "Over SSH";
  if (k === "dial") return "Dials in";
  if (/cloud|azure|aws|gcp|hetzner|vm/.test(k)) return "Cloud machine";
  return statusWord(k) || "Machine";
}

// The words on a machine card: its kind, where it is reached, and how it
// is doing - for the card's tooltip.
function cardTip(e: Executor): string {
  return [e.address && "Address: " + e.address, e.workdir && "Folder: " + e.workdir, "Kind: " + e.kind, "Status: " + e.status, e.errors ? "Errors: " + e.errors + (e.backoff_minutes ? ", next try in " + e.backoff_minutes + " min" : "") : "", e.status !== "active" && e.probe_note?.trim() ? "Why: " + e.probe_note.trim() : ""].filter(Boolean).join("\n");
}

// One machine as a card in the "All machines" grid (spec "Machines"): the
// system's or cloud provider's mark, its name and state, a slots meter,
// its labels as chips and the projects it serves as a stack of avatars.
// `provider` is the cloud the runner provisions on (caps.provider), so a
// requested machine shows that provider's mark. `host` is this machine's
// name, so the local card wears the same mark as the "This machine" card.
// `action` holds a Remove menu. `device` is the key a dial machine enrolled
// with (ADR-070 step 2): the card says when it last called and, while the
// key is live, offers Revoke. `runs` are the runs in flight on every
// machine (GET harness/sessions?status=running); the card lists the jobs
// running on this one, each with the console's Stop.
export function MachineCard({ e, provider, host, action, device, runs, onStopped, className }: { e: Executor; provider?: string | null; host?: string | null; action?: React.ReactNode; device?: HandDevice; runs?: HarnessSession[] | null; onStopped?: () => unknown; className?: string }) {
  const local = e.kind === "local" || e.name === "local";
  const localOs = local ? thisMachineOs(e, host, typeof navigator !== "undefined" ? navigator.userAgent : "") : null;
  const logoKey = machineLogoKey(e, provider) ?? (localOs === "macos" || localOs === "linux" ? localOs : null);
  const slots = slotsMeter(e);
  const labels = machineLabels(e.offers);
  const projects = machineProjects(e.projects);
  const reserved = Boolean(e.reserved) || /\(reserved\)/.test(e.offers || "");
  const why = e.status !== "active" ? e.probe_note?.trim() : "";
  const ask = useAskHost("card");
  return (
    // A question about the machine (Revoke its key?) is asked at the card's foot.
    <AskProvider value={ask.host}>
    <article className={cn("enter flex min-w-0 flex-col gap-3 rounded-lg border bg-card p-4 text-sm", askCard, className)} aria-label={"Machine " + e.name} title={cardTip(e)}>
      <div className="flex min-w-0 items-start gap-3">
        <LogoTile name={logoKey} size={40} title={kindWord(e)} fallback={<ServerIcon className="size-5" strokeWidth={1.75} aria-hidden />} />
        <div className="min-w-0 flex-1">
          <div className="flex min-w-0 items-center gap-2">
            <h3 className="min-w-0 truncate text-base font-semibold leading-6 tracking-tight">{e.name}</h3>
            {action ? <span className="-my-1 ml-auto shrink-0">{action}</span> : null}
          </div>
          <div className="mt-0.5 flex min-w-0 flex-wrap items-center gap-x-2 gap-y-1 text-[13px] text-muted-foreground">
            <StatusBadge status={e.status} size="sm" title={e.probe_note || undefined} />
            <span>{kindWord(e)}</span>
            {device ? (
              <span className="inline-flex items-center gap-1">
                <span aria-hidden>·</span>
                {device.revoked_at ? (
                  <>
                    <span className="text-bad">Revoked</span> <When d={device.revoked_at} />
                  </>
                ) : device.last_seen_at ? (
                  <>
                    <span>Last call</span> <When d={device.last_seen_at} />
                  </>
                ) : (
                  <span>Not called yet</span>
                )}
              </span>
            ) : e.last_probe_at ? (
              <span className="inline-flex items-center gap-1">
                <span aria-hidden>·</span>
                <span>Checked</span> <When d={e.last_probe_at} />
              </span>
            ) : null}
          </div>
        </div>
      </div>
      <Meter label="Slots" pct={slots.pct} text={slots.text} title={slots.total ? plural(slots.used, "slot") + " in use of " + slots.total : "This machine has no agent slots"} />
      <MachineJobs name={e.name} kind={e.kind} runs={runs} onStopped={onStopped} />
      {labels.length || reserved ? (
        <ul className="flex min-w-0 flex-wrap gap-1" aria-label="Offers" title="What this machine offers; a project asks for these words in its .hive/hive.yaml needs:">
          {labels.map((l) => (
            <li key={l}>
              <Badge variant="secondary" shape="chip">
                {l}
              </Badge>
            </li>
          ))}
          {reserved ? (
            <li>
              <Badge variant="outline" shape="chip" title="Takes only the jobs that need something it offers">
                Reserved
              </Badge>
            </li>
          ) : null}
        </ul>
      ) : null}
      <div className="mt-auto flex min-w-0 flex-wrap items-center gap-x-3 gap-y-1 text-[13px] text-muted-foreground">
        {projects.length ? (
          <span className="inline-flex items-center gap-1.5" aria-label={"Only " + projects.join(", ")}>
            <span className="flex -space-x-1">
              {projects.slice(0, 5).map((p) => (
                <Tooltip key={p}>
                  <TooltipTrigger asChild>
                    <span className="inline-flex rounded-[5px] ring-2 ring-card" role="img" aria-label={"Project " + p}>
                      <ProjectAvatar slug={p} size={20} />
                    </span>
                  </TooltipTrigger>
                  <TooltipContent>{p}</TooltipContent>
                </Tooltip>
              ))}
            </span>
            {projects.length > 5 ? <span>{"+" + (projects.length - 5)}</span> : null}
            <span>{projects.length === 1 ? "Only " + projects[0] : "Only " + plural(projects.length, "project")}</span>
          </span>
        ) : (
          <span>All projects</span>
        )}
        {local ? (
          <Link href={hrefs.settings("daemon")} className="ml-auto underline-offset-2 hover:text-foreground hover:underline" title="Settings → This machine: what it offers, and whether it is reserved for the work that needs it">
            Change what it offers
          </Link>
        ) : null}
      </div>
      {why ? <p className={cn("text-[13px] leading-snug anywhere", statusTone(e.status) === "bad" ? "text-bad" : "text-muted-foreground")}>{"Why: " + why}</p> : null}
      <AskSlot slotRef={ask.slotRef} />
    </article>
    </AskProvider>
  );
}

// The jobs running on the machine now, longest-running first: each row
// opens its run and carries the console's Stop (JobStopButton, the same
// confirm and POST jobs/{id}/stop the Runs page uses), which names this
// machine and can requeue the job. Nothing running, nothing shown.
function MachineJobs({ name, kind, runs, onStopped }: { name: string; kind: string; runs?: HarnessSession[] | null; onStopped?: () => unknown }) {
  const jobs = machineJobs(runs, { name, kind });
  if (!jobs.length) return null;
  const { shown, more } = shownJobs(jobs);
  return (
    <div className="min-w-0">
      <p className="mb-1 text-[13px] font-medium text-muted-foreground">{machineJobsHeading(jobs.length)}</p>
      <ul className="grid min-w-0 divide-y rounded-md border" aria-label={machineJobsLabel(name)}>
        {shown.map((j) => {
          const meta = machineJobMeta(j, (a) => agentName(a));
          return (
            <li key={j.job} className="flex min-w-0 items-center gap-2 py-1.5 pl-2.5 pr-1">
              <div className="min-w-0 flex-1">
                <Link href={hrefs.harness({ id: j.session })} className="block min-w-0 truncate text-[13px] font-medium leading-5 text-foreground underline-offset-2 hover:underline" title={j.title}>
                  {j.title}
                </Link>
                <div className="flex min-w-0 items-center gap-1.5 text-xs text-muted-foreground">
                  {meta ? <span className="min-w-0 truncate">{meta}</span> : null}
                  {meta && j.since ? <span aria-hidden>·</span> : null}
                  {j.stopping ? <span className="shrink-0 text-warn">Stopping</span> : j.since ? <When d={j.since} className="shrink-0" /> : null}
                </div>
              </div>
              <JobStopButton job={j.job} status="running" executor={j.executor} title={j.title} onDone={onStopped} iconOnly className="shrink-0" />
            </li>
          );
        })}
      </ul>
      {more ? (
        <Link href={hrefs.harness({ status: "running" })} className="mt-1 inline-block text-xs text-muted-foreground underline-offset-2 hover:text-foreground hover:underline">
          {moreJobsLabel(more)}
        </Link>
      ) : null}
    </div>
  );
}

// Revoke a dial machine's device key: the brain forgets the key and its
// sessions and removes the machine; the hand's next call is refused, and
// joining again takes a new code.
export function RevokeDeviceButton({ device, name }: { device: HandDevice; name: string }) {
  const [open, setOpen] = useState(false);
  return (
    <>
      <Tooltip>
        <TooltipTrigger asChild>
          <Button variant="ghost" size="icon-xs" aria-label={"Revoke " + name} className="text-muted-foreground hover:text-destructive" onClick={() => setOpen(true)}>
            <BanIcon />
          </Button>
        </TooltipTrigger>
        <TooltipContent>Revoke its key…</TooltipContent>
      </Tooltip>
      <Confirm
        open={open}
        onOpenChange={setOpen}
        title={<>Revoke {name}?</>}
        description="Hive forgets this machine's key and stops sending it work. Its next call is refused; to bring it back, add it again with a new join code. Work on it now is not stopped."
        action="Revoke"
        destructive
        success={name + " is revoked."}
        onConfirm={() => writes.revokeDevice(device.id)}
        invalidates={(p) => p === "compute" || p === "runner" || p.startsWith("events")}
      />
    </>
  );
}
