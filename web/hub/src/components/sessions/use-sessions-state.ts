"use client";

import { attentionRows, isFirstRun, type AttentionDaemon, type SetupSnapshot } from "@/components/sessions/sessions-state";
import { useInbox } from "@/components/hive/inbox";
import { registeredProjects, type HarnessStatus, type Org, type ServicePayload } from "@/lib/api";
import { hrefs } from "@/lib/nav";
import { useApi } from "@/lib/use-api";

// The model behind what Sessions shows besides the conversations (landing.tsx),
// read through useApi's shared cache: two callers on one screen cost no
// second request. The Get started page and the sidebar read the same model,
// so they and the setup card never disagree. It is a module of its own, with
// no component in it, so the shell can ask whether the machine is set up
// without loading the setup card and its wizard on every page.
export function useSessionsState() {
  const org = useApi<Org>("org");
  const service = useApi<ServicePayload>("service", { refresh: 60000 });
  // The setup card needs the whole harness status to open the provider wizard.
  const harness = useApi<HarnessStatus>("harness", { refresh: 60000 });
  // The runner's state and the inputs that failed: the same model the bell reads.
  const inbox = useInbox();
  const o = org.data;
  const projects = registeredProjects(o);
  const daemon: AttentionDaemon = {
    label: inbox.daemon.label,
    pause: inbox.daemon.pause,
    canResume: inbox.daemon.canResume && !!o?.can_decide,
    setup: inbox.daemon.setup,
  };
  // The provider's sign-in as the setup card reads it: undefined while the
  // harness loads (so the card doesn't flash), null when the hub can't say.
  const hp = harness.data?.provider;
  const setup: SetupSnapshot = {
    provider: harness.data
      ? hp
        ? { label: hp.label, loggedIn: !!hp.login?.logged_in, expired: !!inbox.provider?.expired }
        : null
      : harness.error
        ? null
        : undefined,
    projects: projects.length,
    daemon,
  };
  // Before the org arrives nothing counts as a first run.
  const firstRun = !!o && isFirstRun(setup);
  // In a first run the provider and the runner are steps of the setup card,
  // not problems in the strip; the strip keeps only inputs that failed.
  const attention = o
    ? attentionRows(
        { machine: inbox.machine, provider: inbox.provider, signIns: inbox.signIns, down: inbox.down, downWhy: inbox.downWhy },
        daemon,
        {
          settings: hrefs.settings,
          connect: (name) => "/settings/?connect=" + encodeURIComponent(name) + "#harness",
          signIn: (id) => hrefs.connections({ signIn: id }),
        },
      ).filter((row) => !firstRun || row.fix.kind === "retry")
    : [];
  return { org, service: service.data, harness, inbox, daemon, setup, firstRun, attention };
}
