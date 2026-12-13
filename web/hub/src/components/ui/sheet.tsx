"use client"

import * as React from "react"
import { cn } from "@/lib/utils"
import { Dialog as SheetPrimitive } from "radix-ui"

import { Button } from "@/components/ui/button"
import { DockRoom, PanelClose, PanelDepth, PanelSlot, dockFrame, inQuestion, panelFrame, panelTop, useDesktop, useFocusReturn } from "@/components/ui/panel"
import type { DockSize } from "@/lib/dock"
import { XIcon } from "lucide-react"

// A sheet is the reading panel: a report, a record, an answer. From the right
// it takes the side column (ui/panel.tsx): from 1024px up it docks at the
// window's right edge and the page moves over, so it lies on nothing and
// stays open while you click around the page; Escape or the X closes it.
// Below that it lies over the page's right part, and a click on the page
// closes it too. A menu sheet (the phone's More) is the exception: `modal`
// on the Sheet and `dim` on its content shade the page so what sits behind
// the sheet's edge doesn't read as part of it.
function Sheet({
  modal = false,
  onOpenChange,
  ...props
}: React.ComponentProps<typeof SheetPrimitive.Root>) {
  const close = React.useMemo(() => (onOpenChange ? () => onOpenChange(false) : null), [onOpenChange])
  return (
    <PanelClose.Provider value={close}>
      <SheetPrimitive.Root data-slot="sheet" modal={modal} onOpenChange={onOpenChange} {...props} />
    </PanelClose.Provider>
  )
}

function SheetTrigger({
  ...props
}: React.ComponentProps<typeof SheetPrimitive.Trigger>) {
  return <SheetPrimitive.Trigger data-slot="sheet-trigger" {...props} />
}

function SheetClose({
  ...props
}: React.ComponentProps<typeof SheetPrimitive.Close>) {
  return <SheetPrimitive.Close data-slot="sheet-close" {...props} />
}

function SheetPortal({
  ...props
}: React.ComponentProps<typeof SheetPrimitive.Portal>) {
  return <SheetPrimitive.Portal data-slot="sheet-portal" {...props} />
}

function SheetContent({
  className,
  children,
  side = "right",
  showCloseButton = true,
  dim = false,
  size = "reading",
  onOpenAutoFocus,
  onCloseAutoFocus,
  onFocusCapture,
  onInteractOutside,
  onEscapeKeyDown,
  ...props
}: React.ComponentProps<typeof SheetPrimitive.Content> & {
  side?: "top" | "right" | "bottom" | "left"
  showCloseButton?: boolean
  /** Dim the page behind (a menu over the page, like the phone's More sheet). Needs a modal Sheet. */
  dim?: boolean
  /** A right sheet's width as the side column: 480px (detail), 560px (run) or 640px (reading). */
  size?: DockSize
}) {
  const depth = React.useContext(PanelDepth)
  const desktop = useDesktop()
  const column = side === "right"
  // A sheet is for reading: it takes focus itself, keyboard users tab on from there.
  const focus = useFocusReturn(onOpenAutoFocus, onCloseAutoFocus, true)
  return (
    <SheetPortal>
      {dim ? (
        <SheetPrimitive.Overlay
          data-slot="sheet-overlay"
          className="fixed inset-0 z-50 bg-[oklch(0.22_0.03_262/.32)] data-open:animate-in data-open:fade-in-0 data-closed:animate-out data-closed:fade-out-0 dark:bg-[oklch(0_0_0/.5)]"
        />
      ) : null}
      <PanelDepth.Provider value={depth + 1}>
        <SheetPrimitive.Content
          data-slot="sheet-content"
          data-side={side}
          tabIndex={-1}
          onOpenAutoFocus={focus.onOpenAutoFocus}
          onCloseAutoFocus={focus.onCloseAutoFocus}
          onFocusCapture={(e) => {
            focus.onFocusCapture(e)
            onFocusCapture?.(e)
          }}
          onInteractOutside={(e) => {
            onInteractOutside?.(e)
            // Docked, it covers nothing: a click on the page is a click on the page.
            if (column && desktop) e.preventDefault()
          }}
          onEscapeKeyDown={(e) => {
            onEscapeKeyDown?.(e)
            // A question asked inside the sheet takes Escape itself.
            if (inQuestion(e.target)) e.preventDefault()
          }}
          className={cn(
            panelFrame,
            "flex flex-col gap-4 data-[side=bottom]:inset-x-0 data-[side=bottom]:bottom-0 data-[side=bottom]:h-auto data-[side=bottom]:rounded-t-xl data-[side=bottom]:border-t data-[side=left]:bottom-0 data-[side=left]:left-0 data-[side=left]:w-3/4 data-[side=left]:rounded-r-xl data-[side=left]:border-r data-[side=top]:inset-x-0 data-[side=top]:top-0 data-[side=top]:h-auto data-[side=top]:rounded-b-xl data-[side=top]:border-b data-[side=left]:sm:max-w-sm",
            side === "left" && panelTop,
            column && cn("max-lg:top-[calc(3.5rem+1px+env(safe-area-inset-top))] right-0 bottom-0 w-full rounded-l-xl border-l", SHEET_WIDTH[size], dockFrame),
            className
          )}
          {...props}
        >
          <PanelSlot nested={depth > 0} />
          {column ? <DockRoom size={size} /> : null}
          {children}
          {showCloseButton && (
            <SheetPrimitive.Close data-slot="sheet-close" asChild>
              <Button
                variant="ghost"
                className="absolute top-3 right-3"
                size="icon-sm"
              >
                <XIcon
                />
                <span className="sr-only">Close</span>
              </Button>
            </SheetPrimitive.Close>
          )}
        </SheetPrimitive.Content>
      </PanelDepth.Provider>
    </SheetPortal>
  )
}

// A right sheet's width below 1024px, where it lies over the page.
const SHEET_WIDTH: Record<DockSize, string> = {
  detail: "sm:max-w-lg",
  run: "sm:max-w-xl",
  reading: "sm:max-w-2xl",
}

function SheetHeader({ className, ...props }: React.ComponentProps<"div">) {
  return (
    <div
      data-slot="sheet-header"
      className={cn("flex flex-col gap-0.5 p-4", className)}
      {...props}
    />
  )
}

function SheetFooter({ className, ...props }: React.ComponentProps<"div">) {
  return (
    <div
      data-slot="sheet-footer"
      className={cn("mt-auto flex flex-col gap-2 p-4", className)}
      {...props}
    />
  )
}

function SheetTitle({
  className,
  ...props
}: React.ComponentProps<typeof SheetPrimitive.Title>) {
  return (
    <SheetPrimitive.Title
      data-slot="sheet-title"
      className={cn(
        "font-heading text-lg leading-snug font-semibold tracking-tight text-foreground",
        className
      )}
      {...props}
    />
  )
}

function SheetDescription({
  className,
  ...props
}: React.ComponentProps<typeof SheetPrimitive.Description>) {
  return (
    <SheetPrimitive.Description
      data-slot="sheet-description"
      className={cn("text-sm text-muted-foreground", className)}
      {...props}
    />
  )
}

export {
  Sheet,
  SheetTrigger,
  SheetClose,
  SheetContent,
  SheetHeader,
  SheetFooter,
  SheetTitle,
  SheetDescription,
}
