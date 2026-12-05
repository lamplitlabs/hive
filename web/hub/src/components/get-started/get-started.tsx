"use client";

import Link from "next/link";
import { useSyncExternalStore } from "react";
import { AppWindowMacIcon, BookOpenIcon, CircleCheckIcon, ClipboardCheckIcon, DownloadIcon, GlobeIcon, InboxIcon, type LucideIcon, RocketIcon, ServerIcon } from "lucide-react";
import { Button } from "@/components/ui/button";
import { ErrorCard, SkeletonPage } from "@/components/hive/panel";
import { PageHeader } from "@/components/hive/page-header";
import { Mono } from "@/components/hive/who";
import { useSessionsState } from "@/components/sessions/use-sessions-state";
import { SetupProgress, SetupStepList } from "@/components/sessions/setup-card";
import { appNotifier } from "@/components/shell/owner-notifier";
import { tasksPath, type ChatListResponse, type Compute, type SettingsPayload, type TasksPayload } from "@/lib/api";
import { useApi, type Loaded } from "@/lib/use-api";
import { cn } from "@/lib/utils";
import { frontOrigin, getStarted, otherMachines, placeOf, sessionCount, taskCount, type GuideLink, type GuideStep, type Known, type Place } from "./get-started-state";

// Get started (/get-started/): the whole path of a new owner, kept for good.
// On a new machine it is the setup card's three steps and the first piece of
// work, each with the button that does it; once those are done it reads as a
// map: what is in place, what an owner can add when they want (another
// machine, the console from anywhere, the Mac app) and where they come back
// to every day. Every state is read from an answer the console already
// fetches (get-started-state.ts says which); nothing here writes anything
// the setup card does not.

const ICON: Record<string, LucideIcon> = {
  machine: ServerIcon,
  anywhere: GlobeIcon,
  "mac-app": AppWindowMacIcon,
  "needs-you": InboxIcon,
  "pull-requests": ClipboardCheckIcon,
};

// A count read from a loaded answer: the number, undefined while it loads,
// null when the read failed and nothing is cached.
function known<T>(l: Loaded<T>, read: (d: T | undefined) => number | undefined): Known {
  return l.data ? read(l.data) : l.error ? null : undefined;
}

// Where the page is shown. The static export renders "other" (no Mac app
// offered); the browser says the rest after hydration.
const noChange = () => () => {};
function usePlace(): Place {
  return useSyncExternalStore(
    noChange,
    () => placeOf({ userAgent: navigator.userAgent, touchPoints: navigator.maxTouchPoints, app: !!appNotifier() }),
    () => "other" as Place,
  );
}

function Action({ link, variant }: { link: GuideLink; variant: "default" | "outline" | "ghost" }) {
  return (
    <Button size="sm" variant={variant} asChild>
      {link.external ? (
        <a href={link.href} target="_blank" rel="noreferrer">
          {link.download ? <DownloadIcon aria-hidden /> : null}
          {link.label}
        </a>
      ) : (
        <Link href={link.href}>{link.label}</Link>
      )}
    </Button>
  );
}

function GuideAnchor({ link, className }: { link: GuideLink; className?: string }) {
  return (
    <a href={link.href} target="_blank" rel="noreferrer" title="Opens on hivefleet.dev" className={cn("inline-flex shrink-0 items-center gap-1 text-[13px] font-medium text-link hover:underline", className)}>
      <BookOpenIcon className="size-3.5" aria-hidden /> {link.label}
    </a>
  );
}

// One step outside the setup card's three: its mark (a tick once done, its
// number while it is a step to do, else its own glyph), what it is, and its
// buttons. On a phone the buttons sit under the words.
function StepRow({ step, number, next }: { step: GuideStep; number?: number; next?: boolean }) {
  const Icon = ICON[step.id];
  const done = step.state === "done";
  return (
    <li
      aria-label={step.title + (done ? ": done" : "")}
      className={cn("flex min-w-0 items-start gap-3 rounded-xl px-2 py-2.5 sm:items-center", next && "bg-accent/60")}
    >
      {done ? (
        <CircleCheckIcon className="size-7 shrink-0 text-ok" strokeWidth={1.75} aria-hidden />
      ) : (
        <span
          aria-hidden
          className={cn(
            "flex size-7 shrink-0 items-center justify-center rounded-full text-[13px] font-semibold tabular-nums",
            next ? "bg-link text-background" : "border border-border text-muted-foreground",
          )}
        >
          {number ?? (Icon ? <Icon className="size-3.5" strokeWidth={1.75} /> : null)}
        </span>
      )}
      <div className="flex min-w-0 flex-1 flex-col gap-2 sm:flex-row sm:items-center sm:gap-3">
        <div className="min-w-0 flex-1">
          <p className="text-sm font-medium text-foreground">{step.title}</p>
          <p className="text-[13px] leading-snug text-muted-foreground anywhere">{step.note}</p>
        </div>
        <div className="flex min-w-0 shrink-0 flex-wrap items-center gap-x-3 gap-y-2">
          {step.actions.map((a, i) => (
            <Action key={a.href} link={a} variant={done ? "ghost" : next && i === 0 ? "default" : "outline"} />
          ))}
          {step.guide ? <GuideAnchor link={step.guide} /> : null}
        </div>
      </div>
    </li>
  );
}

function Card({ id, title, note, icon: Icon, children }: { id: string; title: string; note: string; icon?: LucideIcon; children: React.ReactNode }) {
  return (
    <section aria-labelledby={id} className="min-w-0 rounded-2xl border bg-card p-4 shadow-card sm:p-5">
      <h2 id={id} className="flex items-center gap-2 text-[17px] font-semibold tracking-tight text-foreground">
        {Icon ? <Icon aria-hidden className="size-[18px] text-link" strokeWidth={1.75} /> : null}
        {title}
      </h2>
      <p className="mt-0.5 text-[13px] text-muted-foreground">{note}</p>
      {children}
    </section>
  );
}

// The page's title and the line under it. The line wraps (the page header's
// own subtitle is cut to one line, which a phone would cut mid-sentence).
function Head({ lead }: { lead: string }) {
  return (
    <div className="min-w-0">
      <PageHeader title="Get started" className="mb-0 sm:mb-0" />
      <p className="mt-1 text-sm leading-5 text-muted-foreground">{lead}</p>
    </div>
  );
}

const LEAD = "From a new machine to agents at work, and what Hive can do next.";

export function GetStartedPageClient() {
  const { org, service, harness, daemon, setup } = useSessionsState();
  const chat = useApi<ChatListResponse>("chat");
  const tasks = useApi<TasksPayload>(tasksPath({ status: "active", limit: 1 }));
  const compute = useApi<Compute>("compute");
  const settings = useApi<SettingsPayload>("settings");
  const place = usePlace();

  if (!org.data && org.error)
    return (
      <div className="mx-auto grid w-full min-w-0 max-w-[48rem] gap-6">
        <Head lead={LEAD} />
        <ErrorCard title="The steps didn't load" why={org.error} onRetry={() => void org.reload()} />
      </div>
    );
  // Wait for the sign-in too, so a step that is done never shows as open first.
  if (!org.data || setup.provider === undefined)
    return (
      <div className="mx-auto grid w-full min-w-0 max-w-[48rem]">
        <Head lead={LEAD} />
        <SkeletonPage rows={3} />
      </div>
    );

  const g = getStarted({
    setup,
    sessions: known(chat, sessionCount),
    tasks: known(tasks, taskCount),
    machines: known(compute, otherMachines),
    front: frontOrigin(settings.data),
    place,
  });
  return (
    <div className="mx-auto grid w-full min-w-0 max-w-[48rem] gap-6 pb-12">
      <Head lead={g.lead} />

      <Card id="get-started-setup" title="Set up Hive" note={g.complete ? "Every step is done." : g.done + " of " + g.total + " done. Each takes about a minute."} icon={RocketIcon}>
        <SetupProgress done={g.done} total={g.total} className="mt-3" />
        <SetupStepList steps={g.setup} harness={harness.data} service={service} daemon={daemon} lasting className="mt-4" />
        <ol start={g.setup.length + 1} className="mt-1 grid gap-1" aria-label="First work">
          <StepRow step={g.work} number={g.setup.length + 1} next={g.next === g.work.id} />
        </ol>
      </Card>

      <Card id="get-started-more" title="When you want" note="Nothing here is needed for agents to work.">
        <ul className="mt-3 grid gap-1">
          {g.optional.map((s) => (
            <StepRow key={s.id} step={s} />
          ))}
        </ul>
      </Card>

      <Card id="get-started-daily" title="Every day" note="Where you come back to once agents are at work.">
        <ul className="mt-3 grid gap-1">
          {g.daily.map((s) => (
            <StepRow key={s.id} step={s} />
          ))}
        </ul>
      </Card>

      <footer className="grid gap-3 px-2 text-[13px] leading-relaxed text-muted-foreground">
        <p className="flex flex-wrap items-center gap-x-4 gap-y-1">
          <span className="font-medium text-foreground">Read more</span>
          {g.read.map((r) => (
            <GuideAnchor key={r.href} link={r} />
          ))}
        </p>
        <p>
          <span className="font-medium text-foreground">Keeping Hive current.</span> Hive looks for a newer release when it starts and once an hour. When one is out, a banner at the top of the page says so, and its{" "}
          <span className="font-medium text-foreground">Update and restart</span> installs it and restarts Hive on it at once; work in progress is put on hold and carries on afterwards.
          From a terminal, <Mono>hive update --check</Mono> says whether one is out and <Mono>hive update</Mono> installs it on a machine that follows releases. <GuideAnchor link={g.updates} className="align-baseline" />
        </p>
      </footer>
    </div>
  );
}
