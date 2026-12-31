"use client";

import { useRef, useState, useCallback } from "react";
import { LinkIcon, LockKeyholeIcon, XIcon } from "lucide-react";
import { AskHere, Confirm } from "@/components/hive/confirm";
import { CopyButton } from "@/components/hive/copy";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { connect, type Folder, type Role } from "./share-api";
import { GuestConnection } from "./guest-connection";

const permissions = {
  viewer: "Can read shared messages and download files.",
  collaborator: "Can also post, upload files, ask the agent and add tasks and memories.",
  manager: "Can also remove files and memories and manage viewers and collaborators.",
};

function RoleSelect({ value, label, disabled, change }: {
  value: Role; label: string; disabled: boolean; change: (role: Role) => void;
}) {
  return (
    <Select value={value} disabled={disabled} onValueChange={change}>
      <SelectTrigger aria-label={label}><SelectValue /></SelectTrigger>
      <SelectContent>
        <SelectItem value="viewer">Viewer</SelectItem>
        <SelectItem value="collaborator">Collaborator</SelectItem>
        <SelectItem value="manager">Manager</SelectItem>
      </SelectContent>
    </Select>
  );
}

export function People({ folder, ensureFolder, refresh }: {
  folder: Folder; ensureFolder: () => Promise<string>; refresh: () => void;
}) {
  const [name, setName] = useState("");
  const [role, setRole] = useState<Role>("viewer");
  const [manage, setManage] = useState(false);
  // Only on the way back from the connection view: a tab switch keeps its focus.
  const returned = useRef(false);
  const arrive = useCallback((heading: HTMLElement | null) => {
    if (heading && returned.current) { returned.current = false; heading.focus(); }
  }, []);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [removing, setRemoving] = useState("");
  const [invite, setInvite] = useState<{ link: string; name: string; origin: string }>();
  const link = useRef<HTMLParagraphElement>(null);
  const local = folder.origin.startsWith("http:");

  async function update(action: () => Promise<void>) {
    setBusy(true);
    setError("");
    try {
      await action();
    } catch (e) {
      setError(e instanceof Error ? e.message : "Couldn’t update access. Try again.");
    } finally {
      setBusy(false);
      refresh();
    }
  }

  if (manage) return <GuestConnection onBack={() => { returned.current = true; refresh(); setManage(false); }} />;

  return (
    <div className="space-y-5">
      <form className="space-y-3" onSubmit={(e) => {
        e.preventDefault();
        if (!folder.origin) { setManage(true); return; }
        if (!name.trim() || busy) return;
        void update(async () => {
          const room = await ensureFolder();
          const result = await connect<{ link: string }>({ op: "invite", room, name: name.trim(), role });
          setInvite({ ...result, name: name.trim(), origin: folder.origin });
          setName("");
          setRole("viewer");
        });
      }}>
        <h3 ref={arrive} tabIndex={-1} className="font-semibold">Add people</h3>
        <div className="flex items-center gap-2">
          <Input aria-label="Name" placeholder="Name" autoComplete="off" value={name} maxLength={80} disabled={busy} onChange={(e) => setName(e.target.value)} />
          <RoleSelect label="Invite role" value={role} change={setRole} disabled={busy} />
        </div>
        <p className="text-[13px] leading-5 text-muted-foreground">{permissions[role]}</p>
        {local && <p className="text-[13px] font-medium">Local preview · Links work only on this machine.</p>}
        <Button type="submit" className="w-full" disabled={busy || (!!folder.origin && !name.trim())}>
          <LinkIcon /> {folder.origin ? "Create invite link" : "Connect to invite"}
        </Button>
        {invite && invite.origin === folder.origin && folder.people.some(p => p.name === invite.name && p.pending) && (
          <div role="status" className="space-y-2 rounded-lg bg-muted p-3 text-[13px]">
            <p className="anywhere">Send this link privately to <strong>{invite.name}</strong>. It works once and expires in 24 hours.</p>
            <p className="anywhere select-all text-xs text-muted-foreground" ref={link}>{invite.link}</p>
            <CopyButton text={invite.link} label="Copy invite link" name="Copy invite link" done="Invite link copied." exact from={link} />
          </div>
        )}
        {error && <p className="anywhere text-destructive" role="alert">{error}</p>}
      </form>
      <section className="space-y-3 border-t pt-5">
        <h3 className="font-semibold">People with access</h3>
        <ul className="space-y-3">
          {folder.people.map(person => {
            const owner = person.role === "owner";
            const remove = person.pending ? "Cancel invite" : "Remove access";
            return (
              <li key={person.id}>
                <AskHere>
                  <div className="flex items-center gap-2">
                    <span className="grid size-8 shrink-0 place-items-center rounded-full bg-accent font-medium text-primary" aria-hidden>{owner ? "Y" : Array.from(person.name)[0]}</span>
                    <div className="anywhere min-w-0 flex-1">
                      {owner ? "You" : person.name}
                      {person.pending && <p className="text-xs text-muted-foreground">Invite pending</p>}
                    </div>
                    {person.role === "owner" ? <span className="text-[13px] text-muted-foreground">Owner</span> : (
                      <>
                        <RoleSelect value={person.role} label={`Access for ${person.name}`} disabled={busy} change={next => void update(async () => {
                          await connect({ op: "role", room: folder.id, id: person.id, role: next });
                        })} />
                        <Button type="button" size="icon-sm" variant="ghost" disabled={busy} aria-label={`${remove}: ${person.name}`} title={remove} onClick={() => setRemoving(person.id)}><XIcon /></Button>
                      </>
                    )}
                  </div>
                  {removing === person.id && (
                    <Confirm open destructive title={`${remove}?`} action={remove} success={person.pending ? "Invite canceled." : "Access removed."}
                      description={`${person.name} will no longer have access to this folder.`}
                      onOpenChange={open => { if (!open) setRemoving(""); }}
                      onConfirm={async () => {
                        await connect({ op: "revoke", room: folder.id, id: person.id });
                        if (person.name === invite?.name) setInvite(undefined);
                        refresh();
                      }} />
                  )}
                </AskHere>
              </li>
            );
          })}
        </ul>
      </section>
      <p className="flex gap-2 text-[13px] leading-5 text-muted-foreground"><LockKeyholeIcon className="mt-0.5 size-4 shrink-0" />Each invite link works once. Send it only to the person you want to invite.</p>
      {folder.origin && <Button type="button" variant="link" size="sm" className="px-0" onClick={() => { setInvite(undefined); setManage(true); }}>Manage connection</Button>}
    </div>
  );
}
