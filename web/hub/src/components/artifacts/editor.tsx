import { useRef, useState } from "react";
import { UploadIcon } from "lucide-react";
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { Label } from "@/components/ui/label";
import { Input } from "@/components/ui/input";
import { Textarea } from "@/components/ui/textarea";
import { Button } from "@/components/ui/button";
import { cn } from "@/lib/utils";
import { draftOf, names } from "./library";
import { Workspace } from "./app-workspace";
import type { Artifact, Draft } from "./types";

export function Editor({ initial, remove, start, submit, close }: {
  initial?: Artifact; remove?: boolean; start?: Draft["kind"];
  submit: (draft: Draft) => Promise<void>; close: () => void;
}) {
  // Keep the revision fixed, even when an agent saves a new one behind us.
  const [draft, setDraft] = useState<Draft>(() => initial ? draftOf(initial) : { title: "", kind: start ?? "tracker", html: "", items: [] });
  const [mode, setMode] = useState<"zip" | "paste" | "workspace">(initial ? "workspace" : "zip");
  const [generation, setGeneration] = useState(0);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [dragging, setDragging] = useState(false);
  const picker = useRef<HTMLInputElement>(null);
  const app = draft.kind === "app";
  const canImport = !remove && (!initial || app);
  const workspace = app && !remove && mode === "workspace";
  const title = remove ? "Delete artifact?" : workspace ? draft.title || "New app" : initial ? "Edit artifact" : "New artifact";
  async function task(action: () => Promise<void>) {
    if (busy) return;
    setError(""); setBusy(true);
    try { await action(); }
    catch (e) { setError(e instanceof Error ? e.message : "Could not complete this action."); }
    finally { setBusy(false); }
  }
  function upload(file?: File) {
    if (!file || !canImport || busy) return;
    task(async () => {
      const { readAppZip } = await import("./app-zip");
      const { appSources } = await import("./app-files");
      const contents = await appSources(await readAppZip(file));
      setDraft({ ...draft, ...contents, kind: "app", title: draft.title.trim() || file.name.replace(/\.zip$/i, "").slice(0, 160) });
      setGeneration(generation + 1);
      setMode("workspace");
    });
  }
  const choose = () => picker.current?.click();
  const save = () => task(async () => {
    if (app && !remove) {
      const { bundleApp } = await import("./app-bundle");
      bundleApp(draft.html, draft.files);
    }
    await submit({ ...draft, title: draft.title.trim(), html: app ? draft.html : "", files: app ? draft.files : undefined });
    close();
  });
  return (
    <Dialog open onOpenChange={open => { if (!open && !busy) close(); }}>
      <DialogContent showCloseButton={!busy} placement={workspace ? "float" : "panel"}
        className={cn(workspace && "top-[4dvh] max-h-[92dvh] grid-cols-1 sm:max-w-6xl sm:p-6", dragging && "ring-2 ring-primary")}
        onDragOver={event => { if (canImport && event.dataTransfer.types.includes("Files")) { event.preventDefault(); setDragging(true); } }}
        onDragLeave={e => { if (!e.currentTarget.contains(e.relatedTarget as Node | null)) setDragging(false); }}
        onDrop={event => { event.preventDefault(); setDragging(false); upload(event.dataTransfer.files[0]); }}>
        <DialogHeader>
          <DialogTitle className="truncate">{title}</DialogTitle>
          <DialogDescription className="wrap-anywhere">{remove ? `“${draft.title}” will be removed for everyone on this Hive. This can’t be undone.` : workspace ? "Only run apps you trust. The preview runs offline and resets each time." : "Saved on this Hive. People and agents with local access can edit it."}</DialogDescription>
        </DialogHeader>
        {canImport && <input hidden ref={picker} type="file" accept=".zip,application/zip" onChange={e => { upload(e.target.files?.[0]); e.target.value = ""; }} />}
        <form className="contents" onSubmit={event => { event.preventDefault(); if (!workspace && (!app || mode === "paste")) save(); }}>
          <div className="min-w-0 space-y-4">
            {!initial && !workspace && <fieldset className="flex flex-wrap gap-1.5">
              <legend className="mb-2 text-sm font-medium">Type</legend>
              {(["tracker", "checklist", "app"] as const).map(kind => (
                <Button type="button" key={kind} variant="outline" disabled={busy} aria-pressed={kind === draft.kind}
                  className={cn(kind === draft.kind && "border-primary bg-primary/10 text-primary")}
                  onClick={() => setDraft({ ...draft, kind })}>{names[kind]}</Button>
              ))}
            </fieldset>}
            {!remove && <div className={cn("flex gap-3", workspace ? "flex-wrap items-end" : "flex-col")}>
              <div className="min-w-0 flex-1 space-y-2">
                <Label htmlFor="artifact-title">Title</Label>
                <Input id="artifact-title" required maxLength={160} disabled={busy} value={draft.title}
                  placeholder={app ? "Savings calculator" : draft.kind === "tracker" ? "Job search" : "Launch checklist"}
                  onChange={event => setDraft({ ...draft, title: event.target.value })} />
              </div>
              {workspace && <div className="flex flex-wrap gap-2">
                <Button type="button" variant="outline" disabled={busy} onClick={() => task(async () => {
                  const { sourceZip, download } = await import("./app-files");
                  download(await sourceZip(draft), draft.title, "zip");
                })}>Export ZIP</Button>
                <Button type="button" variant="outline" disabled={busy} onClick={choose}>Replace ZIP</Button>
              </div>}
            </div>}
            {!app && canImport && <Button type="button" variant="outline" disabled={busy} onClick={choose}><UploadIcon /> Drop or choose an app ZIP</Button>}
            {app && !remove && !workspace && <div className="space-y-3 text-sm">
              <div className="flex gap-5 border-b">
                {(["zip", "paste"] as const).map(key => <button key={key} type="button" aria-pressed={key === mode} disabled={busy}
                  className="border-b-2 border-transparent pb-2 font-medium text-muted-foreground aria-pressed:border-primary aria-pressed:text-primary"
                  onClick={() => setMode(key)}>{key === "zip" ? "Upload ZIP" : "Paste HTML"}</button>)}
              </div>
              {mode === "zip" ? <>
                <button type="button" disabled={busy} onClick={choose} className="w-full rounded-xl border border-dashed border-primary bg-primary/5 p-5 hover:bg-primary/10">
                  <UploadIcon className="mx-auto mb-2 text-primary" />
                  <span className="block font-medium">{busy ? "Reading ZIP…" : "Drop your app ZIP here"}</span>
                  or <span className="text-primary underline">choose a file</span>
                </button>
                <div className="flex items-center justify-between gap-2"><b className="font-medium">ZIP structure</b>
                  <a className="text-primary underline" href="/orbit-example.zip" download="Orbit.zip">Download example</a></div>
                <pre className="rounded-lg bg-muted p-3 text-xs leading-5">index.html     <span className="text-muted-foreground">Required entry page</span>{"\nstyles.css\napp.js\nimages/\n└─ logo.png"}</pre>
                <p className="text-muted-foreground">Zip the built site, up to 100 MB and 500 files. Link local CSS, bundled JS and images from index.html. No server, network or install step.</p>
              </> : <>
                <Label htmlFor="artifact-html">HTML</Label>
                <p className="text-muted-foreground">Paste a self-contained page with inline styles and scripts. No external resources.</p>
                <Textarea id="artifact-html" value={draft.html} required spellCheck={false} disabled={busy} className="max-h-[45dvh] min-h-48 font-mono text-sm" onChange={event => setDraft({ ...draft, html: event.target.value })} />
                <Button type="button" variant="outline" disabled={!draft.html.trim() || busy} onClick={() => setMode("workspace")}>Open in editor</Button>
              </>}
            </div>}
          </div>
        </form>
        {workspace && <Workspace key={generation} draft={draft} update={setDraft} artifact={draft.html !== initial?.html || draft.files !== initial?.files || draft.title !== initial?.title ? undefined : initial} busy={busy} task={task} />}
        {error && <p role="alert" className="wrap-anywhere text-sm text-status-failed">{error}</p>}
        <DialogFooter>
          <Button type="button" variant="outline" onClick={close} disabled={busy}>Cancel</Button>
          <Button type="button" onClick={save} variant={remove ? "destructive" : "default"} disabled={busy || (!remove && (!draft.title.trim() || (app && (mode === "zip" || !draft.html.trim()))))}>
            {remove ? "Delete" : initial ? "Save changes" : "Create artifact"}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
