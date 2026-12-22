"use client";

import { useRef, useState, type ReactNode } from "react";
import { AppWindowIcon, LoaderCircleIcon, UploadIcon } from "lucide-react";
import { Button } from "@/components/ui/button";
import { cn } from "@/lib/utils";
import {
  CHAT_ATTACHMENT_LIMIT, CHAT_ATTACHMENTS_PER_MESSAGE,
  chatArtifactHref, chatUpload, writes,
  type ChatArtifact, type Conversation,
} from "@/lib/api";
import { sendDrop } from "./agent-drop";

export function AgentSwitch({ app, onChange }: { app: boolean; onChange: (app: boolean) => void }) {
  return (
    <div role="group" aria-label="Agent view" className="flex rounded-xl bg-muted p-1 max-sm:order-last max-sm:w-full">
      {[true, false].map((value) => (
        <Button
          key={String(value)} size="sm" type="button" className="flex-1"
          variant={app === value ? "outline" : "ghost"}
          aria-pressed={app === value} onClick={() => onChange(value)}
        >
          {value ? "My app" : "Chat"}
        </Button>
      ))}
    </div>
  );
}

export function AgentApp({ id, app, running, archived, stop, onSent, onChat }: {
  id: string;
  app?: ChatArtifact;
  running: boolean;
  archived: boolean;
  stop: ReactNode;
  onSent: (r: { conversation: Conversation }) => void;
  onChat: () => void;
}) {
  const picker = useRef<HTMLInputElement>(null);
  const [dragging, setDragging] = useState(false);
  const [uploading, setUploading] = useState(false);
  const [error, setError] = useState("");
  const disabled = uploading || archived;

  async function add(files: FileList | null) {
    if (!files?.length || disabled) return;
    setUploading(true);
    setError("");
    try {
      onSent(await sendDrop(
        Array.from(files),
        { count: CHAT_ATTACHMENTS_PER_MESSAGE, bytes: CHAT_ATTACHMENT_LIMIT },
        (file) => chatUpload(id, file),
        (names) => writes.chatSend(id, "", names),
      ));
    } catch (e) {
      setError(e instanceof Error ? e.message : "Could not send the files. Please try again.");
    } finally {
      setUploading(false);
    }
  }

  return (
    <div className="flex min-h-0 min-w-0 flex-col gap-3 lg:flex-1" data-testid="agent-app">
      {!archived && (
        <div
          className={cn(
            "flex items-center gap-2 rounded-2xl border border-dashed border-primary/55 bg-primary/5 p-3 sm:gap-3 sm:p-4",
            dragging && "border-primary bg-primary/15 ring-2 ring-primary/30",
          )}
          onDragOver={(event) => {
            event.preventDefault();
            if (event.dataTransfer.types.includes("Files")) setDragging(true);
          }}
          onDragLeave={() => setDragging(false)}
          onDrop={(event) => {
            event.preventDefault();
            setDragging(false);
            void add(event.dataTransfer.files);
          }}
        >
          <UploadIcon aria-hidden className="size-5 shrink-0 text-primary max-sm:hidden" />
          <div className="flex flex-1 flex-wrap items-baseline gap-x-3" role="status">
            <span className="text-sm font-semibold">{uploading ? "Sending files…" : running ? (app ? "Updating your app…" : "Building your app…") : "Drop files to update"}</span>
            <span className="text-[13px] text-muted-foreground max-md:hidden">
              {running ? "New files will be processed next." : "Your agent adapts the app to your files and instructions."}
            </span>
          </div>
          {running && stop}
          <input ref={picker} type="file" hidden multiple onChange={(event) => {
            void add(event.target.files);
            event.target.value = "";
          }} />
          <Button type="button" size="sm" disabled={disabled} onClick={() => picker.current?.click()}>
            {uploading && <LoaderCircleIcon className="animate-spin" aria-hidden />}Add files
          </Button>
        </div>
      )}
      {error && <p role="alert" className="text-sm text-destructive anywhere">{error}</p>}
      <div className="min-h-80 overflow-hidden rounded-2xl border bg-card shadow-card max-lg:h-[62svh] lg:min-h-0 lg:flex-1">
        {app ? (
          <iframe
            title="My app" sandbox="allow-scripts" referrerPolicy="no-referrer"
            src={`${chatArtifactHref(id, app.name)}?v=${encodeURIComponent(app.modified)}-${app.size}`}
            className="block h-full w-full"
          />
        ) : (
          <div className="flex h-full flex-col items-center justify-center gap-3 p-5 text-center">
            <AppWindowIcon aria-hidden className="size-8 text-primary" />
            <h2 className="text-lg font-semibold">{running ? "Making your first view" : "No app yet"}</h2>
            <p className="max-w-sm text-sm text-muted-foreground">
              {running ? "Your app will appear here. You can add files now or follow along in Chat." : "Open Chat to see what your agent needs before it can build the app."}
            </p>
            <Button type="button" variant="outline" onClick={onChat}>Open Chat</Button>
          </div>
        )}
      </div>
    </div>
  );
}
