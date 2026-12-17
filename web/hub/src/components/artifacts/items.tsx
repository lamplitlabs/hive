"use client";

import { useId, useState } from "react";
import { ChevronDownIcon, ExternalLinkIcon, PencilIcon, PlusIcon } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Tabs, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { Textarea } from "@/components/ui/textarea";
import { cn } from "@/lib/utils";
import { current, itemDraft, itemLimit, webLink, type Target } from "./items-state";
import type { Artifact, Draft, Item } from "./types";

type Status = Item["status"];
type Filter = Status | "all";
type Editor = Target & { item: Item; removing?: string };

const statuses = { new: "New", applied: "Applied", interview: "Interview", offer: "Offer", closed: "Closed" };
const filters = { all: "All jobs", ...statuses };
const colors: Record<Status, string> = {
  new: "bg-status-neutral-soft text-status-neutral",
  applied: "bg-status-info-soft text-status-info",
  interview: "bg-status-warning-soft text-status-warning",
  offer: "bg-status-done-soft text-status-done",
  closed: "bg-muted text-muted-foreground",
};

// Use the platform picker in rows: even a full tracker can have 500 of them.
function StatusPicker({ value, label, disabled, onChange }: {
  value: Status; label: string; disabled: boolean; onChange: (status: Status) => void;
}) {
  return (
    <span className={cn("relative inline-flex rounded-md", colors[value])}>
      <select aria-label={label} disabled={disabled} value={value} onChange={e => onChange(e.target.value as Status)}
        className="h-8 appearance-none rounded-md bg-transparent pr-7 pl-2.5 text-xs font-medium hover:ring-1 hover:ring-current/30 focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none disabled:opacity-60 pointer-coarse:h-10">
        {Object.entries(statuses).map(([key, text]) => <option className="bg-card text-foreground" key={key} value={key}>{text}</option>)}
      </select>
      <ChevronDownIcon aria-hidden className="pointer-events-none absolute top-1/2 right-2 size-3.5 -translate-y-1/2" />
    </span>
  );
}

export function Items({ artifact, save, busy }: {
  artifact: Artifact; save: (draft: Draft) => Promise<boolean>; busy: boolean;
}) {
  const [filter, setFilter] = useState<Filter>("all");
  const [editor, setEditor] = useState<Editor | null>(null);
  const form = useId();
  const { id, revision, kind, items } = artifact;
  const tracker = kind === "tracker";
  const noun = tracker ? "job" : "step";
  const add = `Add ${noun}`;
  const full = items.length >= itemLimit;
  const locked = busy || !!editor;
  const rows = items.map((item, index) => ({ item, index }))
    .filter(({ item }) => !tracker || filter === "all" || item.status === filter);

  function open(index: number | null) {
    const item: Item = index !== null ? items[index] : {
      title: "", detail: "", url: "", done: false, status: filter === "all" ? "new" : filter,
    };
    setEditor({ id, revision, index, item });
  }

  async function update(target: Target, item: Item | null) {
    const draft = itemDraft(artifact, target, item);
    if (!draft || busy || !(await save(draft))) return;
    setEditor(null);
    if (item && target.index === null && filter !== "all" && item.status !== filter) setFilter("all");
  }

  const stale = editor && !current(artifact, editor);
  const invalidLink = editor && !!editor.item.url.trim() && !webLink(editor.item.url.trim());
  const creating = editor?.index === null;
  const blocked = busy || !!stale;

  return (
    <div className="@container/items min-w-0">
      <div className="flex items-center justify-between gap-2 border-b py-3">
        {tracker ? (
          <>
            <Tabs value={filter} onValueChange={value => setFilter(value as Filter)} className="hidden @[36rem]/items:flex">
              <TabsList variant="segmented" aria-label="Filter jobs by status">
                {Object.entries(filters).map(([key, text]) => <TabsTrigger className="text-[13px]" key={key} value={key}>{text}</TabsTrigger>)}
              </TabsList>
            </Tabs>
            <select aria-label="Filter jobs by status" value={filter} onChange={e => setFilter(e.target.value as Filter)}
              className="h-9 min-w-0 rounded-md border border-input bg-card px-2 text-sm font-medium focus-visible:ring-2 focus-visible:ring-ring @[36rem]/items:hidden">
              {Object.entries(filters).map(([key, text]) => <option key={key} value={key}>{text}</option>)}
            </select>
          </>
        ) : <span className="text-sm font-medium">Steps</span>}
        <Button size="sm" disabled={locked || full} onClick={() => open(null)}><PlusIcon aria-hidden />{add}</Button>
      </div>
      {full && <p role="status" className="pt-3 text-sm text-muted-foreground">Remove a {noun} before adding another. The limit is {itemLimit}.</p>}
      {rows.length ? (
        <ul aria-label={tracker ? "Jobs" : "Steps"} className="divide-y" aria-busy={busy}>
          {rows.map(({ item, index }) => (
            <li key={index} className="flex items-center gap-2 py-3 text-sm @[30rem]/items:gap-4">
              {!tracker && (
                <label className="flex size-8 shrink-0 items-center justify-center pointer-coarse:size-10">
                  <input type="checkbox" className="size-4 accent-primary" checked={item.done} aria-label={item.title} disabled={locked}
                    onChange={() => update({ id, revision, index }, { ...item, done: !item.done })} />
                </label>
              )}
              <div className={cn("anywhere grid min-w-0 flex-1 gap-1", tracker && "@[30rem]/items:grid-cols-2 @[30rem]/items:items-center @[30rem]/items:gap-4")}>
                <span className={cn("font-medium", !tracker && item.done && "text-muted-foreground line-through")}>
                  {webLink(item.url) ? (
                    <a href={item.url} target="_blank" rel="noopener noreferrer" className="text-link underline-offset-4 hover:underline">
                      {item.title}<ExternalLinkIcon className="ml-1 inline size-3.5" aria-hidden /><span className="sr-only"> (opens in a new tab)</span>
                    </a>
                  ) : item.title}
                </span>
                {item.detail && <span className="text-[13px] whitespace-pre-wrap text-muted-foreground">{item.detail}</span>}
              </div>
              {tracker && <StatusPicker label={`Status for ${item.title}`} value={item.status} disabled={locked}
                onChange={status => update({ id, revision, index }, { ...item, status })} />}
              <Button variant="ghost" size="icon-sm" className="text-muted-foreground" disabled={locked} aria-label={`Edit ${noun}: ${item.title}`} title={`Edit ${noun}`} onClick={() => open(index)}>
                <PencilIcon aria-hidden />
              </Button>
            </li>
          ))}
        </ul>
      ) : (
        <div role="status" className="py-10 text-center text-sm text-muted-foreground">
          {items.length ? (
            <><p>No jobs with status “{filters[filter]}”.</p><Button variant="link" onClick={() => setFilter("all")}>Show all jobs</Button></>
          ) : <p>{tracker ? "Add a job to start tracking your applications." : "Add a step to start your checklist."}</p>}
        </div>
      )}
      {editor && (
        <Dialog open onOpenChange={open => { if (!open && !busy) setEditor(null); }}>
          <DialogContent showCloseButton={!busy}>
            <DialogHeader>
              <DialogTitle>{editor.removing ? `Remove ${noun}?` : creating ? add : `Edit ${noun}`}</DialogTitle>
              <DialogDescription className="anywhere">{editor.removing && !stale ? `“${editor.removing}” will be removed from ${artifact.title}.` : artifact.title}</DialogDescription>
            </DialogHeader>
            {stale && <p role="alert" className="text-sm text-destructive">This list has changed. Close this panel and reopen the {noun} before making changes.</p>}
            {!editor.removing && (
              <form id={form} className="grid gap-4" onSubmit={event => {
                event.preventDefault();
                const { title, detail, url } = editor.item;
                if (!blocked && !invalidLink && title.trim()) void update(editor, { ...editor.item, title: title.trim(), detail: detail.trim(), url: url.trim() });
              }}>
                <div className="grid gap-2">
                  <Label htmlFor={`${form}-title`}>{tracker ? "Role" : "Step"}</Label>
                  <Input id={`${form}-title`} maxLength={200} required value={editor.item.title} readOnly={blocked}
                    onChange={e => setEditor({ ...editor, item: { ...editor.item, title: e.target.value } })} />
                </div>
                <div className="grid gap-2">
                  <Label htmlFor={`${form}-detail`}>{tracker ? "Company or notes" : "Notes"} (optional)</Label>
                  <Textarea id={`${form}-detail`} maxLength={500} value={editor.item.detail} readOnly={blocked}
                    onChange={e => setEditor({ ...editor, item: { ...editor.item, detail: e.target.value } })} />
                </div>
                <div className="grid gap-2">
                  <Label htmlFor={`${form}-url`}>Link (optional)</Label>
                  <Input id={`${form}-url`} type="url" maxLength={2048} value={editor.item.url} readOnly={blocked} placeholder="https://"
                    aria-invalid={invalidLink || undefined} aria-describedby={invalidLink ? `${form}-error` : undefined}
                    onChange={e => setEditor({ ...editor, item: { ...editor.item, url: e.target.value } })} />
                  {invalidLink && <p id={`${form}-error`} className="text-sm text-destructive">Enter a link starting with http:// or https://.</p>}
                </div>
                {tracker && <div className="flex items-center gap-3 text-sm font-medium">Status
                  <StatusPicker value={editor.item.status} label="Status" disabled={blocked} onChange={status => setEditor({ ...editor, item: { ...editor.item, status } })} />
                </div>}
              </form>
            )}
            <DialogFooter>
              {editor.index !== null && !editor.removing && <Button variant="ghost" className="text-destructive sm:mr-auto" disabled={blocked} onClick={() => setEditor({ ...editor, removing: items[editor.index!].title })}>Remove {noun}</Button>}
              <Button variant="outline" disabled={busy} onClick={() => setEditor(editor.removing && !stale ? { ...editor, removing: undefined } : null)}>Cancel</Button>
              {editor.removing ? (
                <Button variant="destructive" disabled={blocked} onClick={() => update(editor, null)}>Remove {noun}</Button>
              ) : (
                <Button type="submit" form={form} disabled={blocked || !editor.item.title.trim() || !!invalidLink}>{creating ? add : "Save changes"}</Button>
              )}
            </DialogFooter>
          </DialogContent>
        </Dialog>
      )}
    </div>
  );
}
