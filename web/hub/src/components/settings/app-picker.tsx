"use client";

// Settings -> Computer use: an app's picture, and the picker of the apps a
// project's agents may use. The picker is a search over every app the hub
// lists for this Mac (GET /api/v1/computer `apps`): the apps open now
// first, then the rest by name; a tick picks or takes back, several in one
// go, and each tick lands in the card's draft at once, so nothing is lost
// whichever way the picker closes. A never-allowed app shows only when the
// search finds it, with why; the browser this console is open in is marked.
// What is listed and how the search matches live in computer-state.ts
// (pickerGroups), where node --test checks them; this file only renders.
import { useRef, useState } from "react";
import { AlertTriangleIcon, AppWindowIcon, BanIcon, CheckIcon, PlusIcon, SearchIcon } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Command, CommandGroup, CommandInput, CommandItem, CommandList } from "@/components/ui/command";
import { Dialog, DialogContent, DialogDescription, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { ProjectAvatar } from "@/components/hive/avatar";
import { aimsWith, browserWarning, enterTicks, isBrowser, pickedLine, pickerEmpty, pickerGroups, pickerSub, projectFace, type ComputerApp, type PickerRow } from "@/components/settings/computer-state";
import { apiHref } from "@/lib/api";
import { cn } from "@/lib/utils";

const ICON_BOX = { 20: "size-5", 28: "size-7" } as const;

/**
 * An app's picture (GET /api/v1/computer/icon?id=), or the plain glyph when
 * the hub has none (`path` is "") or the picture did not load. Nothing is
 * asked of the hub for an app without a picture.
 */
export function AppIcon({ path, size = 20, className }: { path: string; size?: 20 | 28; className?: string }) {
  // The path whose picture did not load; another path is tried afresh.
  const [failed, setFailed] = useState("");
  if (!path || failed === path)
    return (
      <span className={cn("inline-flex shrink-0 items-center justify-center rounded-[5px] border bg-muted/60 text-muted-foreground", ICON_BOX[size], className)} data-app-icon="glyph" aria-hidden>
        <AppWindowIcon className={size === 28 ? "size-4" : "size-3"} />
      </span>
    );
  return (
    // eslint-disable-next-line @next/next/no-img-element -- static export; the hub serves the app's own picture
    <img src={apiHref(path)} alt="" width={size} height={size} loading="lazy" decoding="async" draggable={false} onError={() => setFailed(path)} className={cn("shrink-0 object-contain", ICON_BOX[size], className)} data-app-icon="picture" />
  );
}

function Row({ row, onToggle }: { row: PickerRow; onToggle: (id: string) => void }) {
  const sub = pickerSub(row);
  return (
    <CommandItem
      value={(row.typed ? "typed " : "") + row.id}
      disabled={row.disabled}
      onSelect={() => onToggle(row.id)}
      aria-checked={row.disabled ? undefined : row.checked}
      data-app={row.id}
      data-typed={row.typed || undefined}
      // A never-allowed app is listed to be read, so it is not faded like other disabled rows. The row draws its own tick box, so the part's own check mark is not shown.
      className="items-start gap-3 px-2 py-2 data-[disabled=true]:opacity-100 [&>svg:last-child]:hidden"
    >
      {row.typed ? (
        <span className="inline-flex size-7 shrink-0 items-center justify-center rounded-md border border-dashed text-muted-foreground" aria-hidden>
          <PlusIcon className="size-4" />
        </span>
      ) : (
        <AppIcon path={row.icon} size={28} className={row.disabled ? "opacity-50 grayscale" : undefined} />
      )}
      <span className="grid min-w-0 flex-1 gap-0.5">
        <span className="flex min-w-0 flex-wrap items-baseline gap-x-2">
          <span className={cn("min-w-0 text-sm leading-tight font-medium anywhere", row.disabled ? "text-muted-foreground" : "text-foreground", row.name === row.id && "font-mono text-[13px]")}>{row.name}</span>
          {/* Another listed app has this name: the id tells the two apart, so it is on the main line. */}
          {row.twin ? <span className="min-w-0 font-mono text-[13px] leading-tight text-foreground anywhere">{row.twin}</span> : null}
        </span>
        {row.reason ? (
          <span className="text-xs leading-snug whitespace-normal text-muted-foreground anywhere">{row.reason}</span>
        ) : sub.id || sub.note ? (
          <span className="text-xs leading-snug text-muted-foreground anywhere">
            {sub.id ? <span className="font-mono">{sub.id}</span> : null}
            {sub.id && sub.note ? " · " : null}
            {sub.note}
          </span>
        ) : null}
        {row.warning ? (
          <span className="flex min-w-0 items-center gap-1 text-xs leading-snug font-medium text-warn" data-own-browser>
            <AlertTriangleIcon className="size-3.5!" aria-hidden />
            {row.warning}
          </span>
        ) : null}
      </span>
      {/* The tick: a box that fills when the app is picked; a never-allowed app has none to tick. */}
      {row.disabled ? (
        <BanIcon className="mt-1.5 size-4! text-muted-foreground/70" aria-hidden />
      ) : (
        <span className={cn("mt-1 inline-flex size-[18px] shrink-0 items-center justify-center rounded-[5px] border", row.checked ? "border-primary bg-primary text-primary-foreground" : "border-input bg-card")} data-tick={row.checked ? "on" : "off"} aria-hidden>
          {row.checked ? <CheckIcon className="size-3.5!" strokeWidth={3} /> : null}
        </span>
      )}
    </CommandItem>
  );
}

export function AppPicker({
  open,
  project,
  names,
  apps,
  picked,
  query,
  browser,
  onQuery,
  onToggle,
  onClose,
}: {
  open: boolean;
  /** The project whose apps are picked: its slug. */
  project: string;
  names?: Record<string, string> | null;
  apps: readonly ComputerApp[];
  /** The project's apps as the draft stands. */
  picked: readonly string[];
  query: string;
  /** The bundle id of the browser this console is open in; "" when it cannot be told. */
  browser: string;
  onQuery: (query: string) => void;
  onToggle: (id: string) => void;
  onClose: () => void;
}) {
  const face = projectFace(names, project);
  // Whether the owner has typed, moved with the arrow keys or pointed at a row since the picker opened
  // (computer-state.ts enterTicks): until then Enter ticks nothing.
  const aimed = useRef(false);
  const groups = pickerGroups(apps, { query, picked, browser });
  const empty = pickerEmpty(query);
  const warning = picked.some((id) => isBrowser(browser, id)) ? browserWarning(apps, browser) : "";
  return (
    <Dialog open={open} onOpenChange={(o) => !o && onClose()}>
      <DialogContent
        placement="float"
        stay={false}
        className="flex flex-col gap-0 overflow-hidden rounded-xl! p-0 sm:max-w-xl"
        data-app-picker={project}
        onOpenAutoFocus={() => {
          aimed.current = false;
        }}
        onCloseAutoFocus={(e) => {
          // Closed by a click on something that took the focus: it stays where the owner put it.
          const active = document.activeElement;
          const lost = !active || active === document.body || !!active.closest("[data-app-picker]");
          // Opened from the Add a project menu, the picker has no button of its own to give focus back to: the project's button takes it, or the menu's.
          const back = lost ? (document.querySelector<HTMLElement>('[data-project="' + CSS.escape(project) + '"] [data-choose-apps]') ?? document.querySelector<HTMLElement>("[data-add-project]")) : null;
          if (lost && !back) return;
          e.preventDefault();
          back?.focus({ preventScroll: true });
        }}
      >
        <DialogHeader className="gap-1 border-b px-4 py-3 pr-12">
          <DialogTitle className="flex min-w-0 items-center gap-2 text-base font-semibold tracking-tight">
            <ProjectAvatar slug={project} name={face.name} size={20} />
            <span className="min-w-0 anywhere">Apps for {face.name}</span>
          </DialogTitle>
          <DialogDescription className="text-[13px] leading-snug">Tick the apps agents may see and control in this project.</DialogDescription>
        </DialogHeader>
        {/* The list is worked out in computer-state.ts, so cmdk does not filter or sort it again. */}
        <Command
          shouldFilter={false}
          label={"Apps for " + face.name}
          className="h-auto rounded-none! border-0 p-0 shadow-none"
          onPointerMove={() => {
            aimed.current = true;
          }}
          onKeyDown={(e) => {
            if (aimsWith(e.key, e.ctrlKey)) aimed.current = true;
            // cmdk runs this before its own keys and leaves a prevented one alone.
            else if (e.key === "Enter" && !enterTicks(aimed.current)) e.preventDefault();
          }}
        >
          <CommandInput
            aria-label="Search the apps on this Mac"
            placeholder="Search apps…"
            autoComplete="off"
            autoCorrect="off"
            autoCapitalize="off"
            spellCheck={false}
            value={query}
            onValueChange={(text) => {
              aimed.current = true;
              onQuery(text);
            }}
          />
          {/* cmdk names its list from `label`. It marks the row the arrow keys are on with aria-selected, so a tick is said by aria-checked on the row, and the list is not called multi-select. */}
          <CommandList label="Apps on this Mac" className="scroll-thin max-h-[min(26rem,50dvh)] scroll-py-2 px-1 pb-1">
            {groups.length ? (
              groups.map((g) => (
                <CommandGroup key={g.key} heading={g.heading} data-picker-group={g.key}>
                  {g.rows.map((row) => (
                    <Row key={(row.typed ? "typed " : "") + row.id} row={row} onToggle={onToggle} />
                  ))}
                </CommandGroup>
              ))
            ) : (
              <div className="px-6 py-8 text-center" role="status" data-picker-empty>
                <SearchIcon aria-hidden className="mx-auto mb-3 size-6 text-muted-foreground/60" />
                <p className="text-sm font-medium text-foreground anywhere">{empty.title}</p>
                <p className="mt-1 text-xs leading-relaxed text-muted-foreground">{empty.hint}</p>
              </div>
            )}
          </CommandList>
        </Command>
        {warning ? (
          <p className="flex min-w-0 items-start gap-2 border-t bg-warn/[0.08] px-4 py-2.5 text-[13px] leading-snug text-foreground" role="status" data-picker-warning>
            <AlertTriangleIcon className="mt-0.5 size-4 shrink-0 text-warn" aria-hidden />
            <span className="min-w-0 anywhere">{warning}</span>
          </p>
        ) : null}
        <div className="flex min-w-0 flex-wrap items-center gap-x-3 gap-y-2 border-t bg-muted/50 px-4 py-3">
          <p className="min-w-0 flex-1 text-[13px] leading-snug text-muted-foreground" role="status" aria-live="polite" data-picked-count={picked.length}>
            {pickedLine(picked.length)}
          </p>
          <Button type="button" size="sm" onClick={onClose}>
            Done
          </Button>
        </div>
      </DialogContent>
    </Dialog>
  );
}
