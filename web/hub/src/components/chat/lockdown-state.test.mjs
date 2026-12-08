import assert from "node:assert/strict";
import { test } from "node:test";
import { LOCKDOWN_BADGE, LOCKDOWN_BAR, lockdownBar, lockdownFlipMessage, lockdownHint, lockdownOf } from "./lockdown-state.ts";

test("the live state's word wins over the row, and the row is the fallback", () => {
  assert.equal(lockdownOf({ lockdown: false }, { lockdown: true }), true);
  assert.equal(lockdownOf({ lockdown: true }, { lockdown: false }), false);
  assert.equal(lockdownOf({ lockdown: true }, null), true);
  assert.equal(lockdownOf({ lockdown: true }), true);
  assert.equal(lockdownOf({ lockdown: false }), false);
  // An older hub's live state has no lockdown field: the row decides.
  assert.equal(lockdownOf({ lockdown: true }, {}), true);
  // A row an older hub wrote without the field reads as off.
  assert.equal(lockdownOf({}), false);
});

test("the words say what the sandbox binds, in plain words", () => {
  assert.match(lockdownHint(true), /no network/i);
  assert.match(lockdownHint(true), /worktree/);
  assert.match(lockdownHint(true), /credentials/);
  assert.match(lockdownHint(false), /as usual/);
  assert.match(LOCKDOWN_BAR, /sandbox/);
  assert.match(LOCKDOWN_BAR, /Landing is yours/);
  assert.equal(LOCKDOWN_BADGE, "in lockdown (sandbox)");
});

test("a Work session's sandbox is its folder: no worktree, nothing to land, and the tools named as the owner knows them", () => {
  const hint = lockdownHint(true, true);
  assert.match(hint, /writes stay in its folder/);
  assert.match(hint, /none of the tools you connected/);
  assert.match(hint, /no network/);
  assert.doesNotMatch(hint, /worktree|MCP/);
  // Off reads the same in both modes.
  assert.equal(lockdownHint(false, true), lockdownHint(false));
  const bar = lockdownBar(true);
  assert.match(bar, /sandbox/);
  assert.match(bar, /stay in the session's folder/);
  assert.doesNotMatch(bar, /worktree|Landing|pushes/);
  // Code keeps its words.
  assert.equal(lockdownBar(), LOCKDOWN_BAR);
  assert.equal(lockdownBar(false), LOCKDOWN_BAR);
});

test("a flip says the session restarts and whether the running turn finishes first", () => {
  assert.match(lockdownFlipMessage(true, false), /^Lockdown on from the next turn:/);
  assert.match(lockdownFlipMessage(true, true), /this one finishes as it started/);
  assert.match(lockdownFlipMessage(false, false), /^Lockdown off/);
  assert.match(lockdownFlipMessage(false, false), /outside open again/);
});
