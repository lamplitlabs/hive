import { useEffect, useState } from "react";
import { CopyIcon, DownloadIcon, LinkIcon, PencilIcon, Trash2Icon } from "lucide-react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { api, ApiError } from "@/lib/api";
import { rel } from "@/lib/format";
import { useApi } from "@/lib/use-api";
import { Items } from "./items";
import { Editor } from "./editor";
import { artifactLink, automationRequest, caption, preview, standalone } from "./library";
import type { Artifact, Draft } from "./types";

async function copy(text: string, message: string) {
  try {
    await navigator.clipboard.writeText(text);
    toast.success(message);
  } catch {
    toast.error("Couldn’t copy. Allow clipboard access and try again.");
  }
}

function LinkButton({ id }: { id: string }) {
  return <Button variant="ghost" size="sm" title="Only works on this Hive" onClick={() => copy(new URL(artifactLink(id), location.origin).href, "Copied link for this Hive")}><LinkIcon /> Copy link</Button>;
}

function Player({ app }: { app: Artifact }) {
  const [src, setSrc] = useState("");
  const [busy, setBusy] = useState(false);
  async function play(exporting = false) {
    setBusy(true);
    try {
      const { bundleApp } = await import("./app-bundle");
      const html = bundleApp(app.html, app.files);
      if (!exporting) setSrc(preview(html));
      else {
        const { download } = await import("./app-files");
        download(new Blob([standalone(html)], { type: "text/html;charset=utf-8" }), app.title, "html");
      }
    } catch (e) {
      toast.error(e instanceof Error ? e.message : "Could not open app");
    } finally { setBusy(false); }
  }
  return <div className="mt-4 space-y-3">
    <div className="flex flex-wrap gap-2">
      <Button size="sm" disabled={busy} onClick={() => src ? setSrc("") : play()}>{src ? "Stop app" : "Run app"}</Button>
      <Button size="sm" variant="outline" disabled={busy} onClick={() => play(true)}><DownloadIcon /> Export HTML</Button>
    </div>
    {src ? <iframe className="h-[55dvh] w-full rounded-lg border bg-white" sandbox="allow-scripts" title={app.title} srcDoc={src} />
      : <p className="rounded-lg border bg-muted/30 p-5 text-sm text-muted-foreground">Run this version here or send someone an HTML copy. Only run apps you trust. Inputs reset when the app closes.</p>}
  </div>;
}

export function Detail({ id, revision, refresh, leave }: { id: string; revision?: number; refresh: () => Promise<void>; leave: () => void }) {
  const path = `artifact-library/${encodeURIComponent(id)}`;
  const { data: artifact, error, reload } = useApi<Artifact>(path, { refresh: revision ? false : 5000 });
  // Poll the small library summary, not a potentially 100 MB project.
  useEffect(() => {
    if (revision && artifact && revision > artifact.revision) void reload();
  }, [revision, artifact, reload]);
  const [busy, setBusy] = useState(false);
  const [edit, setEdit] = useState<{ initial: Artifact; remove?: boolean }>();
  if (error) return <div role="alert" className="text-sm">{error} <Button size="sm" variant="outline" onClick={reload}>Try again</Button></div>;
  if (!artifact) return <p role="status">Loading artifact…</p>;

  async function change(revision: number, draft?: Draft) {
    setBusy(true);
    try {
      await api(path, { method: draft ? "PATCH" : "DELETE", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ revision, draft }) });
      if (!draft) leave();
    } catch (e) {
      if (e instanceof ApiError && e.status === 409) throw new Error("This artifact changed. Close the editor and review the latest version before trying again.");
      throw e;
    } finally {
      await Promise.all([refresh(), reload()]);
      setBusy(false);
    }
  }
  const app = artifact.kind === "app";
  return <>
    <header className="flex flex-wrap items-center justify-between gap-x-3 gap-y-2">
      <div className="min-w-0 flex-1 basis-56">
        <h2 className="text-lg font-semibold tracking-tight wrap-anywhere">{artifact.title}</h2>
        <p className="mt-0.5 text-[13px] text-muted-foreground">{caption(artifact)} · Updated {rel(artifact.updated_at)}</p>
      </div>
      <div className="flex items-center text-muted-foreground">
        <LinkButton id={id} />
        <Button size="sm" variant="ghost" disabled={busy} onClick={() => setEdit({ initial: artifact })}><PencilIcon /> Edit</Button>
        <Button size="icon-sm" variant="ghost" aria-label="Delete artifact" disabled={busy} onClick={() => setEdit({ initial: artifact, remove: true })}><Trash2Icon /></Button>
      </div>
    </header>
    {app ? <Player key={artifact.revision} app={artifact} /> : <Items artifact={artifact} busy={busy} save={async draft => {
      try {
        await change(artifact.revision, draft);
        return true;
      } catch (e) {
        toast.error(e instanceof Error ? e.message : "Couldn’t save changes.");
        return false;
      }
    }} />}
    <details className="mt-5 border-t pt-3 text-[13px] text-muted-foreground">
      <summary className="w-fit cursor-pointer font-medium">{artifact.kind === "tracker" ? "Ask a Work agent to update this daily" : "Update with a Work agent"}</summary>
      <p className="mt-3">Paste this request in a Work session. {artifact.kind === "tracker" && "Confirm the schedule there. Copying this does not start an automation."}</p>
      <p className="my-2 rounded-lg bg-muted/60 p-3 text-foreground wrap-anywhere">{automationRequest(artifact)}</p>
      <Button size="sm" variant="outline" onClick={() => copy(automationRequest(artifact), "Copied request for Work")}><CopyIcon /> Copy request</Button>
    </details>
    {edit && <Editor {...edit} close={() => setEdit(undefined)} submit={draft => change(edit.initial.revision, edit.remove ? undefined : draft)} />}
  </>;
}
