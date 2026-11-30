// What the command palette lists under Tasks and Records, without its
// markup, so node --test can read it. The palette shows a few dozen rows of
// each and filters what it shows by the words typed, so which rows it is
// given decides what can be found at all.

// How many rows of each kind the palette renders.
export const PALETTE_TASKS = 40;
export const PALETTE_RECORDS = 60;
// How many tasks the hub is asked for when words are typed.
export const PALETTE_FOUND = 20;

// The tasks to list: the open ones as the hub gives them (newest change
// first), then the ones the hub found for the typed words that are not
// among them - finished tasks, or an open one past the cut - each task once.
export function paletteTasks<T extends { id: string; project: string }>(open: T[] | undefined, found: T[] | undefined): T[] {
  const key = (t: T) => t.project + ":" + t.id;
  const head = (open ?? []).slice(0, PALETTE_TASKS);
  const listed = new Set(head.map(key));
  return [...head, ...(found ?? []).filter((t) => !listed.has(key(t))).slice(0, PALETTE_FOUND)];
}

// The records to list: newest change first, and with words typed the ones
// that hold them (in the id, the title, the project or the kind) ahead of
// the rest, so a record is found however old it is.
export function paletteRecords<R extends { id: string; title: string; project: string; kind: string; updated_at?: string; date?: string }>(records: R[] | undefined, typed: string): R[] {
  const when = (r: R) => r.updated_at || r.date || "";
  const sorted = [...(records ?? [])].sort((a, b) => (when(a) < when(b) ? 1 : when(a) > when(b) ? -1 : 0));
  const words = typed.trim().toLowerCase();
  if (!words) return sorted.slice(0, PALETTE_RECORDS);
  const hit = (r: R) => (r.id + " " + r.title + " " + r.project + " " + r.kind).toLowerCase().includes(words);
  return [...sorted.filter(hit), ...sorted.filter((r) => !hit(r))].slice(0, PALETTE_RECORDS);
}
