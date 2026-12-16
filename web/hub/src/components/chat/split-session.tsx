"use client";

// Split a session: the header's button, the panel it opens and the two
// lines a split leaves in the transcripts. A split is a new top-level
// session that starts with this one's conversation (POST chat with
// `split_from`); unlike a sub-session it shares nothing else with this one
// and does not report back. The words and the write are in lib/split.ts.

import Link from "next/link";
import { useRouter } from "next/navigation";
import { useRef, useState, type RefObject } from "react";
import { Loader2Icon, MessagesSquareIcon, SparklesIcon, SplitIcon } from "lucide-react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { Label } from "@/components/ui/label";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { Textarea } from "@/components/ui/textarea";
import { ProjectAvatar } from "@/components/hive/avatar";
import { showApiError } from "@/components/hive/confirm";
import { useSessionsState } from "@/components/sessions/use-sessions-state";
import { projectLabel, writes, type Conversation, type ConversationMessage, type ProjectsPayload } from "@/lib/api";
import { modeOf } from "@/lib/mode";
import { hrefs } from "@/lib/nav";
import { SPLIT_CARRY_CHARS, carriedChars, carriedCount, carryLines, splitAbout, splitBlock, splitFromWords, splitInput, splitProjectGone, type SplitFrom, type SplitTo } from "@/lib/split";
import { invalidate } from "@/lib/use-api";
import { folderName } from "@/lib/work";

export const SPLIT_HINT = "Start a new session that carries this conversation";

// The source has no project: the new session's agent picks one, as it did here.
const AGENT_DECIDES = "__decide__";

// The header's button. On a phone the header has no room for it: there the
// same thing is the first line of the session's More menu.
export function SplitButton({ onOpen, disabled }: { onOpen: () => void; disabled?: boolean }) {
  return (
    <Button type="button" size="sm" variant="outline" className="shrink-0 max-sm:hidden" onClick={onOpen} disabled={disabled} title={SPLIT_HINT} data-testid="split-open">
      <SplitIcon />
      Split
    </Button>
  );
}

export function SplitDialog({
  open,
  onOpenChange,
  c,
  messages,
  projects,
}: {
  open: boolean;
  onOpenChange: (o: boolean) => void;
  c: Conversation;
  messages: ConversationMessage[];
  projects?: ProjectsPayload;
}) {
  // A write on its way keeps the panel: closing it would lose where the answer goes.
  const saving = useRef(false);
  return (
    <Dialog open={open} onOpenChange={(o) => (o || !saving.current) && onOpenChange(o)}>
      <DialogContent size="detail">{open ? <SplitForm c={c} messages={messages} projects={projects} onOpenChange={onOpenChange} savingRef={saving} /> : null}</DialogContent>
    </Dialog>
  );
}

// The form lives only while the panel is open, so each opening starts clean.
function SplitForm({
  c,
  messages,
  projects,
  onOpenChange,
  savingRef,
}: {
  c: Conversation;
  messages: ConversationMessage[];
  projects?: ProjectsPayload;
  onOpenChange: (o: boolean) => void;
  savingRef: RefObject<boolean>;
}) {
  const router = useRouter();
  const work = modeOf(c) === "work";
  const list = (projects?.projects ?? []).filter((p) => p.status !== "inactive");
  const [text, setText] = useState("");
  const [project, setProject] = useState(c.project || AGENT_DECIDES);
  const [busy, setBusy] = useState(false);
  const blocked = splitBlock(useSessionsState().setup.provider);
  const carry = carryLines(carriedCount(messages), work, work ? folderName(c.folder) : "", carriedChars(messages) > SPLIT_CARRY_CHARS);
  // The session's own project, removed or switched off since: the hub would
  // refuse the new session there, so the panel asks for another one first.
  const gone = project === c.project ? splitProjectGone(c.project, projects?.projects ? list.map((p) => p.slug) : null) : "";
  const missing = blocked || gone || (text.trim() ? "" : "Say what the new session should do.");
  const can = !missing && !busy;

  const start = async () => {
    if (!can) return;
    setBusy(true);
    savingRef.current = true;
    try {
      // The source's own project goes unnamed: the hub takes it from the source.
      const r = await writes.chatCreate(splitInput(c.id, text, work || project === AGENT_DECIDES || project === c.project ? "" : project));
      toast.success("Split into a new session.", { description: r.conversation.title || undefined });
      invalidate("chat");
      savingRef.current = false;
      onOpenChange(false);
      router.replace(hrefs.conversations(r.conversation.id), { scroll: false });
    } catch (e) {
      showApiError(e, "The session did not start");
    } finally {
      savingRef.current = false;
      setBusy(false);
    }
  };

  return (
    <>
      <DialogHeader>
        <DialogTitle>Split into a new session</DialogTitle>
        <DialogDescription>{splitAbout(work)}</DialogDescription>
      </DialogHeader>
      <div className="grid gap-1.5">
        <Label htmlFor="split-text">What should the new session do?</Label>
        <Textarea
          id="split-text"
          value={text}
          onChange={(e) => setText(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) {
              e.preventDefault();
              void start();
            }
          }}
          rows={4}
          placeholder="For example: Try the other way we talked about, and show me both."
          autoFocus
        />
      </div>
      <div className="grid gap-1.5">
        <p className="text-sm leading-none font-medium">It starts with</p>
        <div className="flex items-start gap-2.5 rounded-lg border bg-muted/40 px-3 py-2.5 text-sm" data-testid="split-carry">
          <MessagesSquareIcon className="mt-0.5 size-4 shrink-0 text-muted-foreground" aria-hidden />
          <span className="min-w-0">
            <span className="font-medium">{carry.title}</span>
            <span className="block text-xs leading-relaxed text-muted-foreground anywhere">{carry.detail}</span>
          </span>
        </div>
      </div>
      {work ? null : (
        <div className="grid gap-1.5">
          <Label htmlFor="split-project">Project</Label>
          <Select value={project} onValueChange={(v) => v && setProject(v)}>
            <SelectTrigger id="split-project" className="w-full">
              <SelectValue placeholder="Pick a project" />
            </SelectTrigger>
            <SelectContent>
              {c.project ? null : (
                <SelectItem value={AGENT_DECIDES}>
                  <SparklesIcon className="size-4 text-primary" aria-hidden /> Let the agent decide
                </SelectItem>
              )}
              {c.project && !list.some((p) => p.slug === c.project) ? (
                <SelectItem value={c.project}>
                  <ProjectAvatar slug={c.project} size={20} />
                  <span className="truncate">{c.project}</span>
                </SelectItem>
              ) : null}
              {list.map((p) => (
                <SelectItem key={p.slug} value={p.slug}>
                  <ProjectAvatar slug={p.slug} name={p.name} size={20} />
                  <span className="truncate">{projectLabel(p)}</span>
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
        </div>
      )}
      <DialogFooter className="sm:items-center">
        {missing ? (
          <span data-slot="form-why" aria-live="polite" className="min-w-0 text-[13px] leading-snug text-muted-foreground max-sm:order-last sm:mr-auto sm:flex-1">
            {missing}
          </span>
        ) : null}
        <Button variant="ghost" onClick={() => onOpenChange(false)} disabled={busy}>
          Cancel
        </Button>
        <Button onClick={() => void start()} disabled={!can} data-testid="split-start">
          {busy ? <Loader2Icon className="animate-spin" /> : <SplitIcon />}
          Start session
        </Button>
      </DialogFooter>
    </>
  );
}

// The line a split leaves in a transcript: in the new session where it came
// from and how much it carries, in the first one the session split off it.
export function SplitNote({ from, to }: { from: SplitFrom | null; to: SplitTo | null }) {
  const id = from?.id ?? to?.id ?? "";
  if (!id) return null;
  return (
    <div className="flex min-w-0 items-start gap-2.5 px-1.5 text-[13px] leading-relaxed text-muted-foreground" data-testid={from ? "split-from" : "split-to"}>
      <SplitIcon className="mt-0.5 size-3.5 shrink-0 text-primary" aria-hidden />
      <span className="min-w-0 anywhere">
        {from ? "Split from " : "Split off a new session: "}
        <Link href={hrefs.conversations(id)} className="font-medium text-primary underline-offset-4 hover:underline">
          {from?.title || to?.title || id}
        </Link>
        {from ? splitFromWords(from) : null}
      </span>
    </div>
  );
}
