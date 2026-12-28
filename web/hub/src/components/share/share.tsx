"use client";

import dynamic from "next/dynamic";
import { createContext, useCallback, useContext, useEffect, useRef, useState, type ReactNode } from "react";
import { Share2Icon } from "lucide-react";
import { Button } from "@/components/ui/button";
import type { Target } from "./share-api";

const SharePanel = dynamic(() => import("./share-panel"));
const ShareContext = createContext<{ open: () => void; register: (target: Target) => () => void }>({
  open: () => {},
  register: () => () => {},
});

// Both launchers refer to the visible session or project. Only its identifiers
// reach Connect, never the private transcript, composer or working directory.
export function ShareProvider({ children }: { children: ReactNode }) {
  const current = useRef<Target>(undefined);
  const [panel, setPanel] = useState<{ target?: Target }>();
  const close = useCallback(() => setPanel(undefined), []);
  const register = useCallback((target: Target) => {
    current.current = target;
    return () => {
      if (current.current === target) {
        current.current = undefined;
        close();
      }
    };
  }, [close]);
  const open = useCallback(() => setPanel({ target: current.current }), []);
  return (
    <ShareContext.Provider value={{ register, open }}>
      {children}
      {panel && <SharePanel target={panel.target} onClose={close} />}
    </ShareContext.Provider>
  );
}

export function useShare() {
  return useContext(ShareContext).open;
}

export function ShareButton({ mode, source, sessionId }: Target) {
  const { open, register } = useContext(ShareContext);
  useEffect(() => register({ mode, source, sessionId }), [mode, source, sessionId, register]);
  return (
    <Button
      type="button" size={sessionId ? "sm" : "default"} variant="outline" title="Share in Hive Connect"
      aria-haspopup="dialog" onClick={open}
      className={sessionId ? "shrink-0 max-sm:size-9 max-sm:px-0" : "w-fit"}
    >
      <Share2Icon aria-hidden />
      <span className={sessionId ? "max-sm:sr-only" : undefined}>Share</span>
    </Button>
  );
}
