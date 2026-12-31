"use client";

import { useEffect, useRef, useState } from "react";
import { DownloadIcon, FileIcon, LockKeyholeIcon, PlusIcon, QuoteIcon, SendIcon, Trash2Icon, UploadIcon } from "lucide-react";
import { AskHere, Confirm } from "@/components/hive/confirm";
import { Button } from "@/components/ui/button";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { Textarea } from "@/components/ui/textarea";
import { rel, sizeText } from "@/lib/format";
import { connect, type Folder } from "./share-api";

type ContentProps = { folder: Folder; sessionId?: string; refresh: () => void; ensureFolder: () => Promise<string> };

export function SharedContent({ tab, ...props }: ContentProps & { tab: "files" | "conversation" }) {
  return tab === "files" ? <Files {...props} /> : <Conversation {...props} />;
}

function useAction() {
  const [busy, setBusy] = useState("");
  const [error, setError] = useState("");
  async function run(action: string, perform: () => Promise<void>) {
    setBusy(action);
    setError("");
    try {
      await perform();
    } catch (e) {
      setError(e instanceof Error ? e.message : "Couldn’t reach Hive. Try again.");
    } finally {
      setBusy("");
    }
  }
  return { busy, error, run, clearError: () => setError("") };
}

function fileData(file: File) {
  return new Promise<string>((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => resolve(String(reader.result).split(",")[1]);
    reader.onerror = () => reject(new Error("Couldn’t read this file. Choose it again."));
    reader.readAsDataURL(file);
  });
}

function Files({ folder, refresh, ensureFolder }: ContentProps) {
  const input = useRef<HTMLInputElement>(null);
  const [picked, setPicked] = useState<File>();
  const [removing, setRemoving] = useState("");
  const { busy, error, run, clearError } = useAction();
  const room = folder.id;
  const used = folder.files.reduce((total, file) => total + file.size, 0);
  let problem = "";
  if (picked) {
    if (!picked.name.trim() || Array.from(picked.name.trim()).length > 240 || /[/\\\p{Cc}]/u.test(picked.name)) {
      problem = "Choose a file with a name of up to 240 characters and no slashes or control characters.";
    } else if (picked.size > 5 * 1024 * 1024) {
      problem = "Choose a file up to 5 MB.";
    } else if (used + picked.size > 100 * 1024 * 1024 || folder.files.length >= 500) {
      problem = "Remove a file first. This folder holds up to 100 MB or 500 files.";
    }
  }

  function upload(file: File) {
    void run("upload", async () => {
      await connect({ op: "upload", room: await ensureFolder(), name: file.name, data: await fileData(file) });
      setPicked(undefined);
      refresh();
    });
  }

  function download(file: Folder["files"][number]) {
    void run(file.id, async () => {
      const { data } = await connect<{ data: string }>({ op: "download", room, id: file.id });
      const bytes = Uint8Array.from(atob(data), (c) => c.charCodeAt(0));
      const link = document.createElement("a");
      link.href = URL.createObjectURL(new Blob([bytes], { type: "application/octet-stream" }));
      link.download = file.name;
      link.click();
      setTimeout(() => URL.revokeObjectURL(link.href), 30000);
    });
  }

  return (
    <div className="min-w-0 space-y-3 text-sm">
      <p className="text-[13px] leading-5 text-muted-foreground">
        Everyone in this folder can download the files you add. Changes on your device won’t sync.
      </p>
      <input
        hidden type="file" ref={input} aria-label="Choose a file"
        onChange={(e) => {
          clearError();
          setPicked(e.target.files?.[0]);
          e.target.value = "";
        }}
      />
      {picked ? (
        <div className="space-y-2 rounded-lg border p-3">
          <p className="anywhere font-medium">{picked.name} <span className="text-xs text-muted-foreground">{sizeText(picked.size)}</span></p>
          {problem && <p role="alert" className="text-[13px] text-destructive">{problem}</p>}
          <div className="flex flex-wrap justify-end gap-2">
            <Button type="button" size="sm" variant="ghost" disabled={!!busy} onClick={() => { clearError(); setPicked(undefined); }}>Cancel</Button>
            <Button type="button" size="sm" disabled={!!busy || !!problem} onClick={() => upload(picked)}>
              <UploadIcon /> {busy === "upload" ? "Sharing…" : "Share file"}
            </Button>
          </div>
        </div>
      ) : (
        <div className="flex flex-wrap items-center gap-3">
          <Button type="button" size="sm" disabled={!!busy} onClick={() => input.current?.click()}><PlusIcon /> Add file</Button>
          <span className="text-xs text-muted-foreground">Up to 5 MB per file</span>
        </div>
      )}
      {error && <p role="alert" className="anywhere text-[13px] text-destructive">{error}</p>}
      {!folder.files.length ? (
        <p className="border-t pt-4 text-[13px] text-muted-foreground">No files shared yet.</p>
      ) : (
        <ul aria-label="Shared files" className="divide-y border-t">
          {[...folder.files].reverse().map((file) => (
            <li key={file.id} className="py-3">
              <AskHere className="mt-2">
                <div className="flex items-center gap-1">
                  <FileIcon className="mr-1 size-4 shrink-0 text-muted-foreground" />
                  <div className="anywhere min-w-0 flex-1">
                    <p className="font-medium">{file.name}</p>
                    <p className="text-xs text-muted-foreground">{sizeText(file.size)} · {file.by}</p>
                  </div>
                  <Button type="button" size="icon-sm" variant="ghost" disabled={!!busy} title="Download" aria-label={`Download ${file.name}`} onClick={() => download(file)}><DownloadIcon /></Button>
                  <Button type="button" size="icon-sm" variant="ghost" disabled={!!busy} title="Remove" aria-label={`Remove ${file.name}`} onClick={() => setRemoving(file.id)}><Trash2Icon /></Button>
                </div>
                {removing === file.id && (
                  <Confirm
                    open destructive title="Remove this file?" action="Remove file" success="File removed."
                    description="This removes it for everyone in the folder. Copies already downloaded won’t change."
                    onOpenChange={(open) => { if (!open) setRemoving(""); }}
                    onConfirm={async () => { await connect({ op: "remove_file", room, id: file.id }); refresh(); }}
                  />
                )}
              </AskHere>
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}

function Messages({ messages }: Pick<Folder, "messages">) {
  const log = useRef<HTMLDivElement>(null);
  const follow = useRef(true);
  useEffect(() => {
    const el = log.current;
    if (el && follow.current) el.scrollTop = el.scrollHeight;
  }, [messages.length]);
  if (!messages.length) return <p className="text-sm font-medium">No shared messages yet.</p>;
  return (
    <div
      ref={log} role="log" aria-label="Shared conversation" tabIndex={0}
      className="max-h-[38dvh] overflow-y-auto border-b pb-3"
      onScroll={({ currentTarget: el }) => { follow.current = el.scrollHeight - el.clientHeight - el.scrollTop < 24; }}
    >
      <ol className="space-y-4">{messages.map((message) => (
        <li key={message.id} className="anywhere space-y-1">
          <div className="flex flex-wrap items-baseline gap-x-2 text-xs text-muted-foreground">
            <span className="text-[13px] font-medium text-foreground">{message.name}</span>
            {message.kind === "history" && <span>Excerpt</span>}
            <time dateTime={message.at} title={message.at}>{rel(message.at)}</time>
          </div>
          <p className="whitespace-pre-wrap text-sm leading-relaxed">{message.text}</p>
        </li>
      ))}</ol>
    </div>
  );
}

type Session = { id: string; title: string };
type PrivateMessage = { role: string; text: string };

function Conversation({ folder, sessionId, refresh, ensureFolder }: ContentProps) {
  const [message, setMessage] = useState("");
  const [review, setReview] = useState(false);
  const [excerpt, setExcerpt] = useState("");
  const [sessions, setSessions] = useState<Session[]>([]);
  const [session, setSession] = useState("");
  const [history, setHistory] = useState<PrivateMessage[]>();
  const { busy, error, run, clearError } = useAction();
  const text = (review ? excerpt : message).trim();
  const limit = review ? 64000 : 4000;
  const excess = Array.from(text).length - limit;

  // Listing chats, reading a private chat and sharing edited text are separate
  // gestures. Neither polling nor choosing a chat may fetch its messages.
  function startReview() {
    setReview(true);
    if (folder.mode === "home") return;
    void run("list", async () => {
      const { sessions } = await connect<{ sessions: Session[] }>({ op: "history", room: await ensureFolder() });
      setSessions(sessions);
      setSession(sessions.find((s) => s.id === sessionId)?.id ?? "");
    });
  }

  function loadMessages() {
    void run("load", async () => {
      const { messages } = await connect<{ messages: PrivateMessage[] }>({ op: "history", room: await ensureFolder(), session });
      setHistory(messages.filter((m) => m.text.trim()));
    });
  }

  function stopReview() {
    clearError();
    setReview(false);
    setExcerpt("");
    setSessions([]);
    setSession("");
    setHistory(undefined);
  }

  function send() {
    void run("send", async () => {
      await connect({ op: review ? "import" : "message", room: await ensureFolder(), text });
      if (review) stopReview();
      else setMessage("");
      refresh();
    });
  }

  return (
    <div className="min-w-0 space-y-3">
      <p className="text-[13px] leading-5 text-muted-foreground">
        Everyone in this folder can read what you send here. Your private chat and drafts stay private.
      </p>
      {!review && <Messages messages={folder.messages} />}
      {review && (
        <div className="space-y-2">
          <p className="flex items-center gap-1.5 text-sm font-medium"><LockKeyholeIcon className="size-4" /> Review privately</p>
          <p className="text-[13px] leading-5 text-muted-foreground">Paste text or add a full message. Review and edit the text below before sharing it with everyone in this folder.</p>
          {busy === "list" ? <p role="status" className="text-xs text-muted-foreground">Finding chats…</p> : sessions.length > 0 ? (
            <div className="flex items-center gap-2">
              <Select value={session} disabled={!!busy} onValueChange={(id) => { if (id) { setSession(id); setHistory(undefined); clearError(); } }}>
                <SelectTrigger size="sm" className="min-w-0 flex-1" aria-label="Private chat"><SelectValue placeholder="Choose a chat" /></SelectTrigger>
                <SelectContent position="popper" className="max-w-[var(--radix-select-trigger-width)]">
                  {sessions.map((s) => <SelectItem key={s.id} value={s.id}>{s.title || "Untitled chat"}{s.id === sessionId ? " (current)" : ""}</SelectItem>)}
                </SelectContent>
              </Select>
              <Button type="button" variant="outline" size="sm" disabled={!session || !!busy} onClick={loadMessages}>{busy === "load" ? "Loading…" : "Load messages"}</Button>
            </div>
          ) : !error && <p className="text-xs text-muted-foreground">No chats available. Paste text below.</p>}
          {history && (history.length ? (
            <ul aria-label="Private messages" className="max-h-[26dvh] divide-y overflow-y-auto rounded-lg border px-3">
              {[...history].reverse().map((m, i) => (
                <li key={i} className="flex items-center gap-2 py-2">
                  <div className="anywhere min-w-0 flex-1">
                    <p className="text-xs font-medium text-muted-foreground">{m.role === "user" ? "You" : "Hive"}</p>
                    <p className="line-clamp-3 whitespace-pre-wrap text-[13px]">{m.text}</p>
                  </div>
                  <Button type="button" size="xs" variant="outline" disabled={!!busy} onClick={() => setExcerpt((old) => old ? `${old}\n\n${m.text}` : m.text)}><PlusIcon /> Add full text</Button>
                </li>
              ))}
            </ul>
          ) : <p className="text-xs text-muted-foreground">This chat has no messages yet.</p>)}
        </div>
      )}
      <Textarea
        aria-label={review ? "Excerpt to share" : "Message to everyone in this folder"}
        placeholder={review ? "Paste or edit your excerpt…" : "Message everyone in this folder…"}
        className={review ? "min-h-32 max-h-[35dvh]" : "max-h-[28dvh]"}
        value={review ? excerpt : message} disabled={busy === "send"} aria-invalid={excess > 0}
        onChange={(e) => (review ? setExcerpt : setMessage)(e.target.value)}
      />
      {excess > 0 && <p role="alert" className="text-[13px] text-destructive">Remove {excess.toLocaleString()} more {excess === 1 ? "character" : "characters"} before sharing.</p>}
      {error && <p role="alert" className="anywhere text-[13px] text-destructive">{error}</p>}
      <div className="flex flex-wrap items-center justify-between gap-2">
        {review ? (
          <Button type="button" size="sm" variant="ghost" disabled={!!busy} onClick={stopReview}>Cancel</Button>
        ) : (
          <Button type="button" size="sm" variant="outline" disabled={!!busy} onClick={startReview}><QuoteIcon /> Add excerpt</Button>
        )}
        <Button type="button" size="sm" disabled={!!busy || !text || excess > 0} onClick={send}>
          <SendIcon /> {busy === "send" ? "Sending…" : review ? "Share excerpt" : "Send"}
        </Button>
      </div>
    </div>
  );
}
