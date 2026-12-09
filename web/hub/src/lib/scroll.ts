// Scroll one box so a child shows, and only that box. The browser's
// scrollIntoView walks every overflowing ancestor as well, so a transcript
// following its last line or a canvas centring a file's line would also
// drag the column it sits in - and on the Chat page that column is shared
// with the conversations list, which must stay where the owner left it.

export type Block = "start" | "center" | "end" | "nearest";
export type Axis = "y" | "x";

// Where to put `child` (its offset and size inside the box's scrollable
// content) given the box's viewport (its scroll offset and inner size);
// null when `nearest` finds it already in view. Pure, so it has a test.
export function revealOffset(
  block: Block,
  child: { start: number; size: number },
  view: { scroll: number; size: number },
): number | null {
  const end = child.start + child.size;
  let target: number | null = null;
  switch (block) {
    case "start":
      target = child.start;
      break;
    case "center":
      target = child.start - (view.size - child.size) / 2;
      break;
    case "end":
      target = end - view.size;
      break;
    case "nearest":
      if (child.start < view.scroll) target = child.start;
      else if (end > view.scroll + view.size) target = end - view.size;
      break;
  }
  return target === null ? null : Math.max(0, target);
}

export function revealIn(
  box: HTMLElement,
  child: HTMLElement,
  block: Block = "nearest",
  behavior: ScrollBehavior = "auto",
  axis: Axis = "y",
): void {
  const b = box.getBoundingClientRect();
  const c = child.getBoundingClientRect();
  if (axis === "y") {
    const top = revealOffset(
      block,
      { start: c.top - b.top + box.scrollTop, size: c.height },
      { scroll: box.scrollTop, size: box.clientHeight },
    );
    if (top !== null) box.scrollTo({ top, behavior });
  } else {
    const left = revealOffset(
      block,
      { start: c.left - b.left + box.scrollLeft, size: c.width },
      { scroll: box.scrollLeft, size: box.clientWidth },
    );
    if (left !== null) box.scrollTo({ left, behavior });
  }
}

// Following the end of a log, like a terminal: the box stays pinned to its
// newest line while the reader sits there, and lets go when they scroll up
// to read. Only the reader's own move up lets go: a box that grows under a
// pinned reader (a picture loading, the canvas opening beside it and
// rewrapping the lines, a smooth scroll still on its way down) keeps
// following, so a page opens at its newest message whatever the window.
export const FOLLOW_SLACK = 80;

export type ScrollBox = {
  scrollTop: number;
  scrollHeight: number;
  clientHeight: number;
};

// How far the box's bottom edge is above the end of its content.
export function endGap(box: ScrollBox): number {
  return Math.max(0, box.scrollHeight - box.scrollTop - box.clientHeight);
}

// Whether to keep following after a scroll event: near the end always
// follows; a move up away from it lets go; anything else (a programmatic
// scroll down, a box clamping its offset) keeps what it was.
export function followAfterScroll(
  following: boolean,
  prevTop: number,
  box: ScrollBox,
): boolean {
  if (endGap(box) < FOLLOW_SLACK) return true;
  if (box.scrollTop < prevTop) return false;
  return following;
}

// A followed box shows a card that waits for an answer from its top: the
// question is what the reader needs first, and its choices (a picture
// each, when they are looks) can make the card taller than the box. This
// much of the box stays free above the card, clear of the fade at its edge.
export const PIN_MARGIN = 24;

// The waiting cards that are read from their top: a question, and an ask for
// access, whose two answers stack taller than a phone's box while what the
// agent asks for is the card's first line. An approval is short and is
// answered at its foot, so it leaves the box at its end.
export function readFromTop(kind: string | undefined): boolean {
  return kind === "question" || kind === "access";
}

// Where a followed box is pinned: at its end - or, when the newest thing is
// such a card (`cardTop` is its offset inside the box's content) and the
// card does not fit, at the card's top. A card that fits leaves the end.
export function pinTop(box: ScrollBox, cardTop: number | null): number {
  const end = Math.max(0, box.scrollHeight - box.clientHeight);
  if (cardTop === null) return end;
  return Math.max(0, Math.min(end, cardTop - PIN_MARGIN));
}

// After a scroll event of a box pinned to a card's top, short of its end:
// the reader's own move, up or down, is theirs to keep (the next resize
// must not pull the card back to its top), until they reach the end. A
// scroll event that reports the offset the pin itself set is not a move.
export function followAfterCardScroll(pinnedTop: number, box: ScrollBox): boolean {
  if (endGap(box) < FOLLOW_SLACK) return true;
  return Math.abs(box.scrollTop - pinnedTop) < 1;
}
