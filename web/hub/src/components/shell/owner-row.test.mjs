import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";

// Here / Away is one press from every page: the desktop sidebar's owner row
// and the phone's More sheet both hold the switch, next to Settings. It was
// folded into Settings once (2026-11-28, "make it simple") and the owner
// asked for it back (2026-12-12): flipping it is a thing done on the way
// out, not a setting looked up. A component under node --test cannot reach
// the @/ imports, so this reads the two files as they are written.
const source = (name) => readFileSync(new URL("./" + name, import.meta.url), "utf8");

test("the sidebar's owner row holds the Here / Away switch, between the name and Settings", () => {
  const file = source("owner-row.tsx");
  const row = file.slice(file.indexOf("export function OwnerRow"));
  const at = (needle) => {
    const i = row.indexOf(needle);
    assert.ok(i >= 0, "the owner row has " + needle);
    return i;
  };
  const name = at("<OwnerAvatar");
  const presence = at("<PresenceSwitch");
  const settings = at("href={SETTINGS_ITEM.href}");
  assert.ok(name < presence && presence < settings, "name, switch, Settings");
  // The rail has no room for its words: there the row is the face and Settings.
  assert.match(row, /<PresenceSwitch className="[^"]*collapsed:hidden[^"]*"/);
});

test("the switch writes owner.presence, and is the same one on the phone's More sheet", () => {
  const file = source("owner-row.tsx");
  const body = file.slice(file.indexOf("export function PresenceSwitch"), file.indexOf("export function OwnerRow"));
  assert.match(body, /writes\.setSetting\("owner\.presence", present \? "present" : "away"\)/);
  assert.match(body, /org\?\.owner_presence !== "away"/);
  const bar = source("bottom-bar.tsx");
  assert.match(bar, /import \{ PresenceSwitch \} from "\.\/owner-row";/);
  assert.match(bar, /<PresenceSwitch \/>/);
});
