import { useState } from "react";
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { Label } from "@/components/ui/label";
import { Input } from "@/components/ui/input";
import { Textarea } from "@/components/ui/textarea";
import { Button } from "@/components/ui/button";
import { cn } from "@/lib/utils";
import { draftOf, names } from "./library";
import type { Artifact, Draft } from "./types";

export function Editor({ initial, remove, start, submit, close }: {
  initial?: Artifact; remove?: boolean; start?: Draft["kind"];
  submit: (draft: Draft) => Promise<void>; close: () => void;
}) {
  // Keep both the editor and the revision it was opened on fixed across refreshes.
  const [draft, setDraft] = useState<Draft>(() => initial ? draftOf(initial) : { title: "", kind: start ?? "tracker", html: "", items: [] });
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const app = draft.kind === "app";
  const title = remove ? "Delete artifact?" : initial ? "Edit artifact" : "New artifact";
  return (
    <Dialog open onOpenChange={open => { if (!open && !busy) close(); }}>
      <DialogContent showCloseButton={!busy}>
        <DialogHeader>
          <DialogTitle>{title}</DialogTitle>
          <DialogDescription className="wrap-anywhere">{remove ? `“${draft.title}” will be removed for everyone on this Hive. This can’t be undone.` : "Saved on this Hive. People and agents with local access can edit it."}</DialogDescription>
        </DialogHeader>
        <form className="contents" onSubmit={async event => {
          event.preventDefault();
          if (busy) return;
          setBusy(true);
          setError("");
          try {
            await submit({ ...draft, title: draft.title.trim(), html: app ? draft.html : "" });
            close();
          } catch (e) {
            setError(e instanceof Error ? e.message : "Could not save changes.");
            setBusy(false);
          }
        }}>
          <div className="space-y-5">
            {!initial && <fieldset className="flex flex-wrap gap-1.5">
              <legend className="mb-2 text-sm font-medium">Type</legend>
              {(["tracker", "checklist", "app"] as const).map(kind => (
                <Button type="button" key={kind} variant="outline" disabled={busy} aria-pressed={kind === draft.kind}
                  className={cn(kind === draft.kind && "border-primary bg-primary/10 text-primary")}
                  onClick={() => setDraft({ ...draft, kind })}>{names[kind]}</Button>
              ))}
            </fieldset>}
            {!remove && <div className="space-y-2">
              <Label htmlFor="artifact-title">Title</Label>
              <Input id="artifact-title" required maxLength={160} disabled={busy} value={draft.title}
                placeholder={app ? "Savings calculator" : draft.kind === "tracker" ? "Job search" : "Launch checklist"}
                onChange={event => setDraft({ ...draft, title: event.target.value })} />
            </div>}
            {app && !remove && <div className="space-y-2">
              <Label htmlFor="artifact-html">HTML</Label>
              <p className="text-sm text-muted-foreground">Paste one self-contained page with inline styles and scripts, up to 400 KB. No external resources. Running it again resets its inputs.</p>
              <Textarea id="artifact-html" value={draft.html} required maxLength={400000} spellCheck={false} disabled={busy}
                className="max-h-[45dvh] min-h-48 font-mono text-sm" onChange={event => setDraft({ ...draft, html: event.target.value })} />
            </div>}
            {error && <p role="alert" className="text-sm text-status-failed">{error}</p>}
          </div>
          <DialogFooter>
            <Button type="button" variant="outline" onClick={close} disabled={busy}>Cancel</Button>
            <Button type="submit" variant={remove ? "destructive" : "default"} disabled={busy || (!remove && (!draft.title.trim() || (app && !draft.html.trim())))}>
              {remove ? "Delete" : initial ? "Save changes" : "Create artifact"}
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  );
}
