// How many tabs or chips of a sideways strip are out of sight on each side
// (strip-more.tsx). Pure, so node --test can check it. An item counts as
// hidden when less than its own last 12 px shows - one cut off mid-word by
// the edge fade counts, one that only lost its padding does not.

export type StripBox = { left: number; right: number };

const SLACK = 12;

export function stripHidden(box: StripBox, items: StripBox[]): { before: number; after: number } {
  let before = 0;
  let after = 0;
  for (const i of items) {
    if (i.right - i.left <= 0) continue;
    if (i.right > box.right + SLACK) after++;
    else if (i.left < box.left - SLACK) before++;
  }
  return { before, after };
}
