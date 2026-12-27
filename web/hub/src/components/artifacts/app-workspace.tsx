import { useState } from "react";
import { PlusIcon, Trash2Icon } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Textarea } from "@/components/ui/textarea";
import { AppPreview, pointPreview } from "./app-preview";
import { imagePreview } from "./app-files";
import type { Draft, Artifact } from "./types";

const entry = "index.html";

export function Workspace({ draft, update, artifact, busy, task }: {
  draft: Draft; update: (draft: Draft) => void; artifact?: Artifact; busy: boolean;
  task: (action: () => Promise<void>) => void;
}) {
  const [selected, select] = useState(entry);
  const [adding, add] = useState(false);
  const [path, setPath] = useState("");
  const [run, setRun] = useState<{ id: number; src: string; draft: Draft }>();
  // A ZIP replacement remounts this workspace. Only original image assets,
  // never text typed into an editor, are candidates for an inline preview.
  const [original] = useState(draft.files);
  const files = draft.files ?? {};
  const paths = [entry, ...Object.keys(files)];
  const value = selected === entry ? draft.html : files[selected];
  const asset = original?.[selected];
  const image = asset && asset === value ? imagePreview(selected, asset) : null;
  const valid = path.trim() && !/[\\:%?#\p{Cc}]/u.test(path) && !path.split("/").some(p => !p || p === "." || p === "..") &&
    !paths.some(p => p.normalize().toLowerCase() === path.normalize().toLowerCase());
  function saveFile(text: string, name = selected) {
    update(name === entry ? { ...draft, html: text } : { ...draft, files: { ...files, [name]: text } });
  }
  function onRun() {
    task(async () => {
      const { bundleApp } = await import("./app-bundle");
      const src = await pointPreview(bundleApp(draft.html, files));
      setRun({ id: (run?.id ?? 0) + 1, src, draft });
    });
  }
  return <div className="grid min-w-0 gap-5 md:grid-cols-2">
    <div className="min-w-0 space-y-3">
      <div className="flex items-center gap-1 border-b pb-1">
        <div className="flex min-w-0 flex-1 overflow-x-auto" aria-label="App files">
          {paths.map(name => <Button type="button" key={name} size="sm" variant="ghost" aria-pressed={selected === name}
            className="max-w-56 shrink-0 aria-pressed:bg-primary/10 aria-pressed:text-primary" title={name} onClick={() => select(name)}><span className="truncate">{name}</span></Button>)}
        </div>
        <Button type="button" variant="ghost" size="sm" disabled={busy || paths.length >= 500} onClick={() => add(!adding)}><PlusIcon /> Add file</Button>
      </div>
      {adding && <div className="flex gap-2">
        <Input aria-label="Relative file path" placeholder="assets/styles.css" value={path} onChange={e => setPath(e.target.value)} />
        <Button type="button" disabled={!valid || busy} onClick={() => { saveFile("", path); select(path); add(false); setPath(""); }}>Add</Button>
      </div>}
      {image ? <div className="grid h-60 place-items-center rounded-lg border bg-muted/30">
        {/* Preview the exact uploaded bytes without sending them to an image optimizer. */}
        {/* eslint-disable-next-line @next/next/no-img-element */}
        <img src={image} alt={selected} className="max-h-56 max-w-full object-contain" />
      </div> : value.length > 2_000_000 ? <p className="text-sm text-muted-foreground">Large file. Export the ZIP to edit this file outside Hive.</p> :
        <Textarea key={selected} aria-label={selected} spellCheck={false} disabled={busy} value={value} onChange={e => saveFile(e.target.value)}
          className="h-[32dvh] resize-y font-mono text-sm md:h-[45dvh] md:min-h-72" />}
      <div className="flex items-center justify-between gap-2 text-xs text-muted-foreground">
        <span className="truncate">{selected} · {paths.length} {paths.length === 1 ? "file" : "files"}</span>
        {selected !== entry && <Button type="button" size="sm" variant="ghost" disabled={busy} onClick={() => {
          const rest = { ...files }; delete rest[selected]; update({ ...draft, files: rest }); select(entry);
        }}><Trash2Icon /> Remove file</Button>}
      </div>
    </div>
    <div className="min-w-0">
      <AppPreview key={run?.id} srcDoc={run?.src} artifact={run?.draft === draft ? artifact : undefined} onRun={onRun} busy={busy} />
      {run && run.draft !== draft && <p className="mt-2 text-sm text-muted-foreground">Your source changed. Run again to refresh.</p>}
    </div>
  </div>;
}
