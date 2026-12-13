// The side column: the one place a form, a wizard or a detail panel opens.
// It docks at the right edge of the window and the page moves over, so
// nothing lies on top of what you were reading (ui/panel.tsx draws it, the
// shell and globals.css make the room).
//
// The room is a fact about the whole window, not about one component: the
// shell's padding, the notices' place and the `docked:` variant all read
// <html data-dock="..."> and its --dock-size. Panels say they are open here;
// the widest open one decides the column's width, so a panel opened from
// inside another lies exactly over it.

export type DockSize = "detail" | "run" | "reading";

// Narrowest first.
export const DOCK_SIZES: readonly DockSize[] = ["detail", "run", "reading"];

// How wide a panel of each size is when the window has the room (globals.css
// caps it, so the page beside it keeps the width it has in the narrowest
// desktop window and is never a squeezed layout).
export const DOCK_WIDTH: Record<DockSize, string> = { detail: "480px", run: "560px", reading: "640px" };

// The size the column takes while these panels are open; null when none is.
export function widestDock(sizes: Iterable<DockSize>): DockSize | null {
  let best = -1;
  for (const s of sizes) best = Math.max(best, DOCK_SIZES.indexOf(s));
  return best < 0 ? null : DOCK_SIZES[best];
}

// The windows in which the sidebar folds to its rail while the column is open:
// wide enough for the page to move over, too narrow for the wide sidebar, the
// page and the column side by side. globals.css has the same two widths (the
// `collapsed` variant and --side-w), so the fold itself is CSS; this is for
// what React draws differently on a rail (its tooltips).
export const DOCK_FOLDS = "(min-width: 1280px) and (max-width: 1663.98px)";

const open = new Map<object, DockSize>();
const listeners = new Set<() => void>();

function apply() {
  listeners.forEach((l) => l());
  if (typeof document === "undefined") return;
  const size = widestDock(open.values());
  const root = document.documentElement;
  if (size) {
    root.dataset.dock = size;
    root.style?.setProperty("--dock-size", DOCK_WIDTH[size]);
  } else {
    delete root.dataset.dock;
    root.style?.removeProperty("--dock-size");
  }
}

// `token` is the panel's own object: the same one opens, resizes and closes it.
export function dockOpen(token: object, size: DockSize): void {
  open.set(token, size);
  apply();
}

export function dockClose(token: object): void {
  if (open.delete(token)) apply();
}

// Whether anything is open in the column, and a way to hear when that changes.
export function dockIsOpen(): boolean {
  return open.size > 0;
}

export function dockSubscribe(cb: () => void): () => void {
  listeners.add(cb);
  return () => {
    listeners.delete(cb);
  };
}
