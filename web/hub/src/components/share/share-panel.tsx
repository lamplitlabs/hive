"use client";

import { useCallback, useEffect, useRef, useState } from "react";
import { ChevronRightIcon, ExternalLinkIcon, FolderIcon, FolderPlusIcon, Share2Icon, Trash2Icon } from "lucide-react";
import { AskHere, Confirm } from "@/components/hive/confirm";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogDescription, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { connect, destination, type Folder, type Listing, type Project, type Target } from "./share-api";
import { People } from "./people";
import { SharedContent } from "./shared-content";

type Choice = Project & { id?: string };
// The control that opened this view is gone with the last one: put keyboard and
// screen reader on its heading. Stable, so it runs only when the view appears.
function arrive(heading: HTMLElement | null) { heading?.focus(); }
const home: Project = { name: "Home", mode: "home", source: "" };
const modes = { code: "Code", work: "Work", home: "Home" };

function Folders({ list, choose, target }: { list: Listing; choose: (folder: Choice) => void; target?: Target }) {
  const projects = [home, ...list.projects];
  const initial = projects.find(p => p.mode === target?.mode && p.source === target.source) ?? home;
  const [project, setProject] = useState(initial);
  const [name, setName] = useState("");
  const matches = (p: Project) => p.mode === target?.mode && p.source === target.source;
  const rooms = [...list.rooms].sort((a, b) => Number(matches(b)) - Number(matches(a)));
  return (
    <div className="space-y-5">
      <div className="space-y-2">
        <h2 ref={arrive} tabIndex={-1} className="text-lg font-semibold">Shared folders</h2>
        <p className="text-[13px] leading-5 text-muted-foreground">Each folder has its own people, files and conversation.</p>
        <ul className="divide-y">
          {rooms.map(room => (
            <li key={room.id}>
              <button type="button" className="flex w-full items-center gap-3 rounded-lg px-1 py-3 text-left hover:bg-accent" onClick={() => choose(room)}>
                <FolderIcon className="size-5 shrink-0" />
                <span className="anywhere min-w-0 flex-1 font-medium">{room.name}
                  <span className="block text-xs font-normal text-muted-foreground">{modes[room.mode]}{room.source && ` · ${room.source}`}</span>
                </span>
                <ChevronRightIcon className="size-4 shrink-0" />
              </button>
            </li>
          ))}
        </ul>
      </div>
      <form className="space-y-3 border-t pt-4" onSubmit={event => {
        event.preventDefault();
        if (name.trim()) choose({ ...project, name: name.trim() });
      }}>
        <h3 className="font-semibold">Share a new folder</h3>
        <select aria-label="Space or project" className="h-9 w-full rounded-lg border bg-card px-2" value={projects.indexOf(project)} onChange={e => setProject(projects[Number(e.target.value)])}>
          {projects.map((p, index) => <option key={index} value={index}>{p.source ? `${modes[p.mode]} · ${p.name}` : p.name}</option>)}
        </select>
        <Input required maxLength={160} aria-label="Folder name" placeholder="Folder name" value={name} onChange={e => setName(e.target.value)} />
        <Button type="submit" disabled={!name.trim()}><FolderPlusIcon /> Choose people</Button>
      </form>
    </div>
  );
}

function DeleteFolder({ folder, onDeleted }: { folder: Folder; onDeleted: () => void }) {
  const [asking, setAsking] = useState(false);
  return (
    <section className="border-t pt-5">
      <AskHere className="mt-3">
        <h3 className="font-semibold">Delete folder</h3>
        <p className="mt-1 text-[13px] leading-5 text-muted-foreground">Deletes the folder and everything in it, for everyone.</p>
        {!asking && <Button type="button" variant="destructive" className="mt-3" onClick={() => setAsking(true)}><Trash2Icon /> Delete</Button>}
        <Confirm
          open={asking} onOpenChange={setAsking} destructive
          title={`Delete “${folder.name}”?`} action="Delete folder" success="Folder deleted."
          description="Its conversation, files, tasks and memories are deleted for everyone, and its links stop working. You can’t undo this. Copies people downloaded and older backups may still hold it."
          onConfirm={async () => { await connect({ op: "delete", room: folder.id }); onDeleted(); }}
        />
      </AskHere>
    </section>
  );
}

function FolderView({ choice, origin, sessionId, onAll }: {
  choice: Choice; origin: string; sessionId?: string; onAll: () => void;
}) {
  const [data, setData] = useState<Folder>();
  const [error, setError] = useState("");
  const [guestOrigin, setGuestOrigin] = useState(origin);
  const id = useRef(choice.id);
  const pending = useRef<Promise<string> | undefined>(undefined);
  const revision = useRef(0);

  const refresh = useCallback(async () => {
    const request = ++revision.current;
    try {
      if (id.current) {
        const next = await connect<Folder>({ op: "read", room: id.current });
        if (request === revision.current) setData(next);
      } else {
        const next = await connect<{ origin: string }>({ op: "state" });
        if (request === revision.current) setGuestOrigin(next.origin);
      }
      if (request === revision.current) setError("");
    } catch (e) {
      if (request === revision.current) setError((e as Error).message);
    }
  }, []);

  useEffect(() => {
    if (id.current) void refresh();
    const timer = setInterval(() => { if (!document.hidden) void refresh(); }, 4000);
    return () => clearInterval(timer);
  }, [refresh]);

  // Opening a panel is read-only. Create on the first explicit action, and
  // reuse that id even if two tabs act before the first refresh finishes.
  function ensureFolder() {
    if (id.current) return Promise.resolve(id.current);
    pending.current ??= connect<{ id: string }>({ op: "create", ...choice }).then(result => {
      id.current = result.id;
      void refresh();
      return result.id;
    }).finally(() => { pending.current = undefined; });
    return pending.current;
  }

  const folder = data ?? {
    ...choice, id: "", origin: guestOrigin, messages: [], files: [],
    people: [{ id: "owner", name: "Owner", role: "owner" as const, pending: false }],
  };
  const content = { folder, ensureFolder, refresh };
  return (
    <div className="min-w-0 space-y-5">
      <div>
        <div className="flex items-center gap-2.5">
          <FolderIcon className="size-5 shrink-0" />
          <h2 ref={arrive} tabIndex={-1} className="anywhere min-w-0 flex-1 text-lg font-semibold tracking-tight">{choice.name}</h2>
          <Button type="button" variant="link" size="sm" onClick={onAll}>All folders</Button>
        </div>
        <p className="mt-2 text-[13px] leading-5 text-muted-foreground">{choice.source ? "Shared folder for this project." : "Shared folder in Home."} Your chat and files stay private unless you add them here.</p>
      </div>
      {error && <p role="alert" className="anywhere text-destructive">{error} <Button size="sm" variant="link" onClick={refresh}>Retry</Button></p>}
      {!data && choice.id ? (!error && <p role="status">Opening folder…</p>) : (
        <Tabs defaultValue="people" className="gap-5">
          <TabsList aria-label="Shared folder" className="w-full justify-start gap-3 sm:gap-4 [&>button]:flex-none">
            <TabsTrigger value="people">People</TabsTrigger>
            <TabsTrigger value="files">Files</TabsTrigger>
            <TabsTrigger value="conversation">Conversation</TabsTrigger>
            {data && <TabsTrigger value="more">More</TabsTrigger>}
          </TabsList>
          <TabsContent value="people"><People {...content} /></TabsContent>
          <TabsContent value="files"><SharedContent {...content} tab="files" /></TabsContent>
          <TabsContent value="conversation"><SharedContent {...content} sessionId={sessionId} tab="conversation" /></TabsContent>
          {data && <TabsContent value="more" className="space-y-5">
            <div className="space-y-3">
              <p>Manage shared tasks, memory and agent access in the full folder view.</p>
              <Button variant="outline" asChild><a target="_blank" rel="noopener noreferrer" href={`/connect/?room=${encodeURIComponent(data.id)}`}>Open folder in new tab <ExternalLinkIcon /></a></Button>
            </div>
            <DeleteFolder folder={data} onDeleted={onAll} />
          </TabsContent>}
        </Tabs>
      )}
    </div>
  );
}

export default function SharePanel({ target, onClose }: { target?: Target; onClose: () => void }) {
  const [list, setList] = useState<Listing>();
  const [choice, choose] = useState<Choice>();
  const [error, setError] = useState("");
  const [page, setPage] = useState({ all: false });
  useEffect(() => {
    let current = true;
    connect<Listing>({ op: "list" }).then(result => {
      if (!current) return;
      setError("");
      setList(result);
      choose(page.all ? undefined : destination(result, target));
    }).catch(e => { if (current) setError(e.message); });
    return () => { current = false; };
  }, [target, page]);

  return (
    <Dialog open onOpenChange={open => { if (!open) onClose(); }}>
      <DialogContent className="text-sm">
        <DialogHeader>
          <DialogTitle className="flex items-center gap-2.5"><Share2Icon className="size-[18px]" /> Share <span className="text-[13px] font-normal tracking-normal text-muted-foreground">· &nbsp;Hive Connect</span></DialogTitle>
          <DialogDescription className="sr-only">Share a Hive folder with people you invite.</DialogDescription>
        </DialogHeader>
        {error ? <p role="alert">{error} <Button size="sm" variant="link" onClick={() => { setError(""); setPage({ ...page }); }}>Retry</Button></p>
          : !list ? <p role="status">Loading folders…</p>
          : choice ? <FolderView choice={choice} origin={list.origin} sessionId={target?.sessionId} onAll={() => { setList(undefined); setPage({ all: true }); }} />
          : <Folders list={list} target={target} choose={choose} />}
      </DialogContent>
    </Dialog>
  );
}
