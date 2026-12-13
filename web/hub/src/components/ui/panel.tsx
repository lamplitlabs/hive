"use client"

import * as React from "react"

import { dockClose, dockOpen, type DockSize } from "@/lib/dock"

// Nothing in the console lies over the page. What used to pop up has two
// places instead:
//
// - A question (Cancel this task? Remove this key?) is asked by the card or
//   row it is about, in the page (components/hive/confirm.tsx).
// - A form, a wizard or a thing opened to read takes the side column: it
//   docks at the right edge of the window and the page moves over to make
//   room (lib/dock.ts), so both stay readable and clickable. Under 1024px
//   there is no room for a column: a form is a card under the header and a
//   thing opened to read a sheet.
//
// The column holds one thing at a time: opening another closes the first. Two
// exceptions keep work from being lost: a panel opened from inside a panel
// lies over it, and a wizard keeps its place (`keep`) when something else is
// opened - closing that shows the wizard again, as it was left. What still
// floats is small and passing: menus, tooltips, notices and the search
// palette; those close nothing.

export const PanelDepth = React.createContext(0)

// The nearest Dialog/Sheet root's `onOpenChange(false)`; null when the root
// is uncontrolled and cannot be closed from outside.
export const PanelClose = React.createContext<(() => void) | null>(null)

interface Slot {
  token: object
  close: () => void
  keep: boolean
}

// The top-level panels that are open, oldest first.
const slots: Slot[] = []

// `nested`: opened from inside a panel (or a palette over the page); it closes
// nothing and nothing closes it. `keep`: stays open under whatever opens
// after it. Escape always goes to the panel opened last (Radix's own order).
export function usePanelSlot(close: (() => void) | null, nested: boolean, keep = false) {
  // Mounted only while its panel is open (see PanelSlot), so a closed dialog
  // that merely renders on the page never claims the slot.
  const token = React.useRef<object>({})
  const closeRef = React.useRef(close)
  // The latest close function, so the slot never calls a stale one.
  React.useEffect(() => {
    closeRef.current = close
  }, [close])
  React.useEffect(() => {
    if (nested) return
    const me = token.current
    for (const s of [...slots]) if (s.token !== me && !s.keep) s.close()
    slots.push({ token: me, close: () => closeRef.current?.(), keep })
    return () => {
      const i = slots.findIndex((s) => s.token === me)
      if (i >= 0) slots.splice(i, 1)
    }
  }, [nested, keep])
}

// Rendered inside the Radix content, which exists only while the panel is
// open (or animating out). Claiming the slot from the content wrapper itself
// ran for every closed dialog on the page too, and the first one to render
// after an open sheet - a card's Cancel confirm, say - closed that sheet:
// a sheet opened from a link (?id=, ?task=) shut as soon as the list loaded.
export function PanelSlot({ nested, keep }: { nested: boolean; keep?: boolean }) {
  usePanelSlot(React.useContext(PanelClose), nested, keep)
  return null
}

// Rendered inside a panel's content: the panel keeps the keyboard it was
// given. A form opened from a menu's item got the focus and lost it a moment
// later: the closing menu took the focus back (the pointer "left" its item as
// it faded) and then went away with it, so typing went nowhere. For a short
// while after the panel opens, and only until the person does something,
// focus that lands outside is brought back to where it was in the panel, and
// so is focus that fell to the page because what held it was removed.
export function PanelFocusGuard() {
  const mark = React.useRef<HTMLSpanElement>(null)
  React.useEffect(() => {
    const panel = mark.current?.closest<HTMLElement>("[role=dialog]")
    if (!panel) return
    let last: HTMLElement | null = panel.contains(document.activeElement) ? (document.activeElement as HTMLElement) : null
    let guarding = true
    const back = () => {
      const to = last && last.isConnected ? last : (panel.querySelector<HTMLElement>("[autofocus],input:not([type=hidden]),textarea,select,button:not([data-slot=dialog-close])") ?? panel)
      to.focus({ preventScroll: true })
    }
    const onFocusIn = (e: FocusEvent) => {
      const t = e.target
      if (!(t instanceof HTMLElement)) return
      if (panel.contains(t)) {
        last = t
        return
      }
      // Another panel opened from this one may take it.
      if (!guarding || t.closest("[role=dialog]")) return
      back()
    }
    // What held the focus was removed (the menu, once it had faded): no event says so.
    const lost = () => {
      const active = document.activeElement
      if (guarding && (!active || active === document.body)) back()
    }
    const checks = [120, 300, 600].map((ms) => window.setTimeout(lost, ms))
    const stop = () => {
      guarding = false
    }
    const timer = window.setTimeout(stop, 650)
    document.addEventListener("focusin", onFocusIn)
    document.addEventListener("pointerdown", stop, true)
    document.addEventListener("keydown", stop, true)
    return () => {
      checks.forEach((c) => window.clearTimeout(c))
      window.clearTimeout(timer)
      document.removeEventListener("focusin", onFocusIn)
      document.removeEventListener("pointerdown", stop, true)
      document.removeEventListener("keydown", stop, true)
    }
  }, [])
  return <span ref={mark} hidden />
}

// A question asked in the page (components/hive/confirm.tsx) takes Escape
// itself while the keyboard is in it, so the panel around it stays open.
export function inQuestion(target: EventTarget | null): boolean {
  return target instanceof Element && target.closest("[data-confirm]") !== null
}

// Rendered inside a panel's content, like PanelSlot: while the panel is open
// the page makes room for a column of this size.
export function DockRoom({ size }: { size: DockSize }) {
  const token = React.useRef<object>({})
  // Before the first paint: the column's width is the room the page made.
  React.useLayoutEffect(() => {
    const me = token.current
    dockOpen(me, size)
    return () => dockClose(me)
  }, [size])
  return null
}

// A window wide enough for the side column (Tailwind's lg). Below it a form
// is a card under the header and a thing opened to read a sheet.
const DESKTOP = "(min-width: 1024px)"
function subscribeDesktop(cb: () => void) {
  const mq = window.matchMedia(DESKTOP)
  mq.addEventListener("change", cb)
  return () => mq.removeEventListener("change", cb)
}
export function useDesktop(): boolean {
  return React.useSyncExternalStore(
    subscribeDesktop,
    () => typeof window !== "undefined" && !!window.matchMedia && window.matchMedia(DESKTOP).matches,
    () => true,
  )
}

// Focus goes back where it came from. Most panels open from state, not from a
// Radix Trigger, so Radix has no trigger to return focus to and it fell to
// <body>. The opener is whatever had focus when the panel opened; `self`
// focuses the panel itself on open (a reading sheet), so no ring lands on its
// close button. Caller handlers still run first and may preventDefault.
// A field with autoFocus (a confirm's words box) takes focus while the panel
// mounts, and Radix then skips its open event altogether, so the opener is
// also read off the first focus that enters the panel from outside
// (onFocusCapture): the row Y or N was pressed on, say.
// What to give the focus back to. A menu's item is gone by the time the panel
// closes, so a panel opened from a menu returns to the button that opened
// the menu (Radix names it in the menu's aria-labelledby).
export function openerOf(el: Element | null): HTMLElement | null {
  if (!(el instanceof HTMLElement) || el === document.body) return null
  const menu = el.closest("[role=menu]")
  const button = menu ? document.getElementById(menu.getAttribute("aria-labelledby") ?? "") : null
  return button ?? el
}

export function useFocusReturn(onOpenAutoFocus?: (e: Event) => void, onCloseAutoFocus?: (e: Event) => void, self = false) {
  const opener = React.useRef<HTMLElement | null>(null)
  return {
    onFocusCapture: (e: React.FocusEvent<HTMLElement>) => {
      const from = e.relatedTarget
      if (from instanceof HTMLElement && from !== document.body && !e.currentTarget.contains(from)) opener.current = openerOf(from)
    },
    onOpenAutoFocus: (e: Event) => {
      opener.current = openerOf(document.activeElement)
      onOpenAutoFocus?.(e)
      if (self && !e.defaultPrevented) {
        const panel = (e.currentTarget ?? e.target) as HTMLElement | null
        if (panel && typeof panel.focus === "function") {
          e.preventDefault()
          panel.focus({ preventScroll: true })
        }
      }
    },
    onCloseAutoFocus: (e: Event) => {
      onCloseAutoFocus?.(e)
      if (e.defaultPrevented) return
      const el = opener.current
      opener.current = null
      if (el && el.isConnected) {
        e.preventDefault()
        el.focus({ preventScroll: true })
      }
    },
  }
}

// What still floats: the search palette (centred near the top) and the
// phone's sheets. Under the phone header; the desktop has no header.
export const panelTop = "top-[calc(3.5rem+1px+env(safe-area-inset-top))] lg:top-3"
export const panelFrame =
  "fixed z-50 border bg-popover bg-clip-padding text-sm text-popover-foreground shadow-pop outline-none " +
  "data-open:animate-in data-open:fade-in-0 data-open:slide-in-from-right-4 data-closed:animate-out data-closed:fade-out-0 data-closed:slide-out-to-right-4 duration-150"

// The side column's own look, from 1024px up: the window's right edge from
// top to bottom, as wide as the room the page made for it (--dock-w,
// globals.css), a line on its left and no shadow, because it lies on nothing.
// Every class wins over a caller's phone sizes (sm:max-w-*, max-h-*).
export const dockFrame =
  "lg:top-0 lg:right-0 lg:bottom-0 lg:left-auto lg:h-auto lg:max-h-none lg:w-(--dock-w) lg:max-w-none lg:rounded-none lg:border-y-0 lg:border-r-0 lg:border-l lg:bg-card lg:text-card-foreground lg:shadow-none " +
  "lg:duration-200 lg:data-open:slide-in-from-right-6 lg:data-closed:slide-out-to-right-6 motion-reduce:animate-none"
