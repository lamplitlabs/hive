import type { Artifact, Draft, Item } from "./types";

export const itemLimit = 500;

export function webLink(url: string): boolean {
  const server = /^https?:\/\/([^/?#]+)/i.exec(url)?.[1];
  return !!server && !server.includes("@") && !/[\\\s\p{Cc}]/u.test(url) && URL.canParse(url);
}

// Rows are addressed by position in the *unfiltered* list. A newer revision
// could have another row in the same position, even with the same title.
export type Target = Pick<Artifact, "id" | "revision"> & { index: number | null };

export function current(artifact: Artifact, target: Target) {
  return artifact.id === target.id && artifact.revision === target.revision;
}

// A null index appends; a null item removes. Never send server-owned fields.
export function itemDraft(artifact: Artifact, target: Target, item: Item | null): Draft | null {
  if (!current(artifact, target)) return null;
  const { title, kind, html } = artifact;
  const items = artifact.items.slice();
  const index = target.index;
  if (index === null) {
    if (!item || items.length >= itemLimit) return null;
    items.push(item);
  } else if (!items[index]) return null;
  else if (item) items[index] = item;
  else items.splice(index, 1);
  return { title, kind, items, html };
}
