// The local owner endpoint is separate from /api/v1 and from the guest listener.
// Never send credentials, a guest token, or a private session with an invite.
export type Project = { mode: "code" | "work" | "home"; source: string; name: string };
export type Target = Pick<Project, "mode" | "source"> & { sessionId?: string };
export type Listing = { projects: Project[]; rooms: (Project & { id: string })[]; origin: string };
export type Role = "viewer" | "collaborator" | "manager";
export type Person = { id: string; name: string; role: Role | "owner"; pending: boolean };
export type Folder = Project & {
  id: string;
  origin: string;
  people: Person[];
  files: { id: string; name: string; by: string; size: number }[];
  messages: { id: string; name: string; kind: string; text: string; at: string }[];
};

export async function connect<T>(body: Record<string, unknown>): Promise<T> {
  let response: Response;
  try {
    response = await fetch("/connect/api", {
      method: "POST", credentials: "omit", redirect: "error",
      headers: { "Content-Type": "application/json", "X-Hive-Connect": "1" },
      body: JSON.stringify(body),
    });
  } catch {
    throw new Error("Can’t reach Hive Connect. Check that Hive is running and try again.");
  }
  if (response.status === 403) throw new Error("Open Hive on the owner’s machine to manage sharing.");
  const data = await response.json().catch(() => null);
  if (!response.ok || !data) throw new Error(data?.error || "Hive Connect is unavailable. Try again from the local hub.");
  return data;
}

// A Work id and Code slug can coincide. Never pick the newest of several
// matches: the owner must choose which set of people should see a share.
export function destination(list: Listing, target?: Target): Project & { id?: string } | undefined {
  if (!target?.source) return;
  const matches = (item: Project) => item.mode === target.mode && item.source === target.source;
  const folders = list.rooms.filter(matches);
  if (folders.length === 1) return folders[0];
  if (!folders.length) return list.projects.find(matches);
}
