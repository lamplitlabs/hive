"use client"

import * as React from "react"
import { cn } from "@/lib/utils"
import { Dialog as DialogPrimitive } from "radix-ui"

import { Button } from "@/components/ui/button"
import { DockRoom, PanelClose, PanelDepth, PanelFocusGuard, PanelSlot, dockFrame, inQuestion, panelFrame, useFocusReturn } from "@/components/ui/panel"
import type { DockSize } from "@/lib/dock"
import { XIcon } from "lucide-react"

// A dialog is a form in the side column (ui/panel.tsx): from 1024px up it
// docks at the window's right edge, top to bottom, and the page moves over
// for it, so nothing lies on top of what you were reading. Below that there
// is no room for a column and it is a card under the header. Either way it
// is not modal: the page stays readable, scrollable and clickable, and the
// form stays open while you look around, until Cancel, the X, Escape or the
// action itself closes it (`stay`).
//
// `placement="float"` is the search palette: centred near the top, closed by
// a click outside (`stay={false}`), and it closes nothing else.
function Dialog({
  modal = false,
  onOpenChange,
  ...props
}: React.ComponentProps<typeof DialogPrimitive.Root>) {
  const close = React.useMemo(() => (onOpenChange ? () => onOpenChange(false) : null), [onOpenChange])
  return (
    <PanelClose.Provider value={close}>
      <DialogPrimitive.Root data-slot="dialog" modal={modal} onOpenChange={onOpenChange} {...props} />
    </PanelClose.Provider>
  )
}

function DialogTrigger({
  ...props
}: React.ComponentProps<typeof DialogPrimitive.Trigger>) {
  return <DialogPrimitive.Trigger data-slot="dialog-trigger" {...props} />
}

function DialogPortal({
  ...props
}: React.ComponentProps<typeof DialogPrimitive.Portal>) {
  return <DialogPrimitive.Portal data-slot="dialog-portal" {...props} />
}

function DialogClose({
  ...props
}: React.ComponentProps<typeof DialogPrimitive.Close>) {
  return <DialogPrimitive.Close data-slot="dialog-close" {...props} />
}

// How the content is laid out. stack: a header that stays at the top, the
// fields under it in one scrolling column, a footer that stays at the bottom
// (DialogHeader and DialogFooter read this). frame: the caller lays out its
// own header, scrolling body and footer (a wizard, a picker).
const DialogLayout = React.createContext<"stack" | "frame">("frame")

// The card's width below 1024px, where there is no column.
const CARD_WIDTH: Record<DockSize, string> = {
  detail: "sm:max-w-lg",
  run: "sm:max-w-xl",
  reading: "sm:max-w-2xl",
}

function DialogContent({
  className,
  children,
  showCloseButton = true,
  placement = "panel",
  size = "detail",
  layout = "stack",
  stay = true,
  keep = false,
  onInteractOutside,
  onEscapeKeyDown,
  onOpenAutoFocus,
  onCloseAutoFocus,
  onFocusCapture,
  ...props
}: React.ComponentProps<typeof DialogPrimitive.Content> & {
  showCloseButton?: boolean
  // panel: the side column; float: centred near the top (the search palette).
  placement?: "panel" | "float"
  // How wide the column is: 480px (detail), 560px (run) or 640px (reading), less in a narrow window.
  size?: DockSize
  layout?: "stack" | "frame"
  // Keep the dialog open when the page behind it is clicked or focused.
  stay?: boolean
  // Stay open under whatever opens after it (a wizard: a half-done setup is not lost).
  keep?: boolean
}) {
  const depth = React.useContext(PanelDepth)
  const focus = useFocusReturn(onOpenAutoFocus, onCloseAutoFocus)
  const column = placement === "panel"
  const stack = column && layout === "stack"
  return (
    <DialogPortal>
      <PanelDepth.Provider value={depth + 1}>
        <DialogLayout.Provider value={stack ? "stack" : "frame"}>
          <DialogPrimitive.Content
            data-slot="dialog-content"
            data-placement={placement}
            onOpenAutoFocus={focus.onOpenAutoFocus}
            onCloseAutoFocus={focus.onCloseAutoFocus}
            onFocusCapture={(e) => {
              focus.onFocusCapture(e)
              onFocusCapture?.(e)
            }}
            onInteractOutside={(e) => {
              onInteractOutside?.(e)
              if (stay) e.preventDefault()
            }}
            onEscapeKeyDown={(e) => {
              onEscapeKeyDown?.(e)
              // A question asked inside the panel takes Escape itself.
              if (inQuestion(e.target)) e.preventDefault()
            }}
            className={cn(
              panelFrame,
              "rounded-xl",
              column &&
                cn(
                  "flex flex-col overflow-hidden",
                  "max-lg:top-[calc(3.5rem+1px+env(safe-area-inset-top))] max-lg:max-h-[calc(100dvh-3.5rem-1px-1rem)] inset-x-2 sm:inset-x-auto sm:right-3 sm:w-full",
                  CARD_WIDTH[size],
                  dockFrame
                ),
              column && !stack && className,
              !column &&
                cn(
                  "scroll-thin grid gap-4 overflow-y-auto p-4",
                  "top-[10dvh] left-1/2 w-[calc(100%-1rem)] max-h-[80dvh] -translate-x-1/2 data-open:slide-in-from-right-0 data-closed:slide-out-to-right-0 data-open:zoom-in-95 data-closed:zoom-out-95 sm:max-w-lg",
                  className
                )
            )}
            {...props}
          >
            <PanelSlot nested={depth > 0 || !column} keep={keep} />
            {column ? <DockRoom size={size} /> : null}
            <PanelFocusGuard />
            {stack ? (
              // No padding at the top or bottom edge: the header and footer that stay put lie flush on them.
              // A form around the fields and the footer is taken out of the layout, so the footer is the column's.
              <div
                data-slot="dialog-scroll"
                className={cn(
                  "scroll-thin flex min-h-0 flex-1 flex-col gap-4 overflow-y-auto bg-inherit px-4 *:shrink-0 [&>form]:contents",
                  "after:shrink-0 after:content-[''] has-[[data-slot=dialog-footer]]:after:hidden",
                  className
                )}
              >
                {children}
              </div>
            ) : (
              children
            )}
            {showCloseButton && (
              <DialogPrimitive.Close data-slot="dialog-close" asChild>
                <Button
                  variant="ghost"
                  className="absolute top-2 right-2 z-20"
                  size="icon-sm"
                >
                  <XIcon
                  />
                  <span className="sr-only">Close</span>
                </Button>
              </DialogPrimitive.Close>
            )}
          </DialogPrimitive.Content>
        </DialogLayout.Provider>
      </PanelDepth.Provider>
    </DialogPortal>
  )
}

// In a stack the header stays at the top of the column while the fields
// scroll under it, with the line the side panel's header has.
function DialogHeader({ className, ...props }: React.ComponentProps<"div">) {
  const stack = React.useContext(DialogLayout) === "stack"
  return (
    <div
      data-slot="dialog-header"
      className={cn(
        "flex flex-col gap-2 pr-8",
        stack && "sticky top-0 z-10 -mx-4 gap-1 border-b bg-inherit px-4 pt-3.5 pb-3 pr-12",
        className
      )}
      {...props}
    />
  )
}

// In a stack the footer stays at the bottom of the column: under a short
// form it sits at the column's foot, under a long one the fields scroll
// behind it, so the buttons are always in reach.
function DialogFooter({
  className,
  showCloseButton = false,
  children,
  ...props
}: React.ComponentProps<"div"> & {
  showCloseButton?: boolean
}) {
  const stack = React.useContext(DialogLayout) === "stack"
  return (
    <div
      data-slot="dialog-footer"
      className={cn(
        "-mx-4 flex flex-col-reverse gap-2 border-t bg-muted/50 px-4 py-3 sm:flex-row sm:justify-end",
        stack ? "sticky bottom-0 z-10 mt-auto bg-[color-mix(in_oklab,var(--muted)_50%,var(--card))]" : "-mb-4 rounded-b-xl lg:rounded-none",
        className
      )}
      {...props}
    >
      {children}
      {showCloseButton && (
        <DialogPrimitive.Close asChild>
          <Button variant="outline">Close</Button>
        </DialogPrimitive.Close>
      )}
    </div>
  )
}

function DialogTitle({
  className,
  ...props
}: React.ComponentProps<typeof DialogPrimitive.Title>) {
  return (
    <DialogPrimitive.Title
      data-slot="dialog-title"
      className={cn(
        "font-heading text-base leading-snug font-semibold tracking-tight",
        className
      )}
      {...props}
    />
  )
}

function DialogDescription({
  className,
  ...props
}: React.ComponentProps<typeof DialogPrimitive.Description>) {
  return (
    <DialogPrimitive.Description
      data-slot="dialog-description"
      className={cn(
        "text-sm leading-relaxed text-muted-foreground *:[a]:underline *:[a]:underline-offset-3 *:[a]:hover:text-foreground",
        className
      )}
      {...props}
    />
  )
}

export {
  Dialog,
  DialogClose,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogPortal,
  DialogTitle,
  DialogTrigger,
}
