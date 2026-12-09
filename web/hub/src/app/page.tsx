"use client";

import { useEffect } from "react";
import { SkeletonPage } from "@/components/hive/panel";
import { api, type Org } from "@/lib/api";
import { startModeWithin } from "@/lib/mode";
import { openInStartMode } from "@/lib/use-mode";

// The console opens on Sessions (TASK-129: Home and For you went). The
// export is static, so "/" forwards in the browser to /chat/, keeping the
// query and the hash (an old "/#for-you" link lands on the hard-stop strip).
// What Home showed and is still needed sits on Sessions: the broken-strip
// and the hard-stop asks over the page, the set-up card and the agents at
// work under the new-session box.
//
// Before it forwards, the page asks the hub which mode the owner wants the
// console to open in (the setting owner.mode): "code" or "work" puts this
// browser in that mode, "last" leaves it where it was. The wait is short
// and bounded; a hub that is slow, down or older forwards as before.
export default function HomePage() {
  useEffect(() => {
    const stop = new AbortController();
    let live = true;
    void startModeWithin(api<Org>("org", { signal: stop.signal })).then((owner) => {
      if (!live) return;
      stop.abort();
      openInStartMode(owner);
      const hash = window.location.hash === "#for-you" ? "#hard-stops" : window.location.hash;
      window.location.replace("/chat/" + window.location.search + hash);
    });
    return () => {
      live = false;
      stop.abort();
    };
  }, []);
  return <SkeletonPage rows={3} />;
}
