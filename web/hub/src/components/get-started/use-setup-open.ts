"use client";

import { useSessionsState } from "@/components/sessions/use-sessions-state";
import type { ServicePayload } from "@/lib/api";
import { useApi } from "@/lib/use-api";
import { setupOpen } from "./get-started-state";

// Whether this machine is still being set up, for the sidebar and the
// phone's More sheet: true puts Get started with Sessions and Tasks, false
// leaves it at the foot of More. Undefined until the inputs are read. Reads
// what the shell already fetched (useApi's shared cache): no request of its own.
export function useSetupOpen(): boolean | undefined {
  const { org, setup } = useSessionsState();
  const service = useApi<ServicePayload>("service", { refresh: 60000 });
  const known = !!org.data && setup.provider !== undefined && (!!service.data || !!service.error);
  return setupOpen(setup, known);
}
