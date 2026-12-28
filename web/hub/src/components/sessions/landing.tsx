"use client";

import { AttentionStrip, retryInputs } from "@/components/sessions/attention-strip";
import { SetupCard } from "@/components/sessions/setup-card";
import { useSessionsState } from "@/components/sessions/use-sessions-state";
import { HiveMascot } from "@/components/hive/mascots";
import { WORK_GREETING } from "@/lib/work";

// What Sessions shows besides the conversations, now that the console opens
// on it (TASK-129: Home and For you went). Over the new-session box, only
// when there is something: the broken-strip (the runner is not running, no
// model provider, an input that did not load) and, on a new machine, the
// card that sets Hive up. Each is absent when nothing is wrong or nothing is
// left to set up.
//
// In Work the hub itself runs the one agent, on the owner's files: the
// runner, the projects and the fleet's inputs are Code's, so only a missing
// model provider and an expired sign-in of a Work tool are said here, and
// there is no project to set up.
export function SessionsAlerts({ work = false }: { work?: boolean }) {
  const { attention, service, setup, firstRun, harness, daemon } = useSessionsState();
  if (work) return <AttentionStrip rows={attention.filter((r) => r.work)} service={service} onRetry={retryInputs} />;
  return (
    <>
      <AttentionStrip compact={!firstRun} rows={attention} service={service} onRetry={retryInputs} />
      {firstRun ? <SetupCard snapshot={setup} harness={harness.data} service={service} daemon={daemon} /> : null}
    </>
  );
}

// The landing's title: Pip and one friendly line. A new machine is welcomed
// to Hive and pointed at the setup steps; an owner coming back is greeted by
// name. The page's one h1 (the top bar's crumb still says Sessions).
export function SessionsGreeting({ work = false }: { work?: boolean }) {
  const { org, firstRun } = useSessionsState();
  const name = (org.data?.owner_name || "").trim();
  // Work needs no project, so its landing has no steps to finish first.
  const first = firstRun && !work;
  const title = !org.data ? "Sessions" : first ? "Welcome to Hive" : name ? "Welcome back, " + name : "Welcome back";
  const sub = work
    ? WORK_GREETING
    : first
      ? "Finish the steps below, then tell an agent what you need."
      : "Tell an agent what you need. It works on its own branch and reports back here.";
  return (
    <header className="flex min-w-0 items-center gap-4 pt-6 pb-1 sm:pt-8">
      <HiveMascot mood="happy" size={56} decorative className="float shrink-0" />
      <div className="min-w-0">
        <h1 className="truncate text-2xl font-semibold leading-8 tracking-tight sm:text-[28px] sm:leading-9">{title}</h1>
        <p className="mt-0.5 text-sm leading-5 text-muted-foreground sm:text-[15px]">{sub}</p>
      </div>
    </header>
  );
}

// Why the new-session box can't start anything yet, or "" when it can: with
// no model provider signed in, an agent has nothing to think with, so the
// box says so and points at the step that fixes it instead of letting a new
// owner press Start into an error. Unknown (the harness still loading, or a
// hub that can't say) never blocks.
export function useStartBlock(work = false): string {
  const { setup } = useSessionsState();
  const p = setup.provider;
  if (!p) return "";
  if (p.expired) return work ? p.label + " sign-in expired. Sign in again above, then start." : "Sign in above, then start.";
  // Work shows no setup steps: the line above the box has the Connect button.
  if (!p.loggedIn) return work ? "Connect a model provider first (above): an agent needs one to think with." : "Connect a model provider first (step 1 above): agents need one to think with.";
  return "";
}
