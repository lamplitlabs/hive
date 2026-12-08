// Lockdown (sandbox) mode on the Chat page: the words and the rules, kept
// apart from the components so they can be tested without a browser.
//
// A conversation in lockdown runs its agent with every outside thing
// blocked: no network (localhost stays, for a dev server or a test), writes
// confined to its worktree and the temp/build folders, no fetch, web_search
// or MCP tool, credentials unreadable, nothing pushed or landed from inside.
// Only work inside the sandbox is possible. The page says so with the vault
// theme (`lockdown-*` classes in globals.css) wherever the conversation shows.

import type { Conversation, ConversationLive } from "@/lib/api";

// Whether the conversation is in lockdown now: the live state is the
// session's own word (it follows a flip at once); the row is the fallback
// for a list entry or an older hub without `live`.
export function lockdownOf(
  c: Pick<Conversation, "lockdown">,
  live?: Pick<ConversationLive, "lockdown"> | null,
): boolean {
  if (live && typeof live.lockdown === "boolean") return live.lockdown;
  return !!c.lockdown;
}

// The one-line explanation beside the switch, on the New conversation form
// and in a conversation's composer. A Work session has a folder, not a
// worktree, and its tools are MCP servers: in lockdown it works with the
// harness's own file tools alone, and the line says so.
export function lockdownHint(on: boolean, work = false): string {
  if (!on) return "Works as usual: reaches the web and the tools you connected.";
  return work
    ? "Sandboxed: no network, writes stay in its folder, no fetch or web search, none of the tools you connected, no credentials. Only work inside."
    : "Sandboxed: no network, writes stay in its worktree, no fetch, web search or MCP, no credentials. Only work inside.";
}

// What the header's bar says while the sandbox holds. A Work session lands
// nothing: its files are in its folder already.
export function lockdownBar(work = false): string {
  return work
    ? "Lockdown: this agent works in a sandbox. Nothing reaches outside this machine - no network, no credentials, none of the tools you connected - and its files stay in the session's folder."
    : "Lockdown: this agent works in a sandbox. Nothing reaches outside this machine - no network, no pushes, no credentials - and its files stay in the worktree. Landing is yours, from here.";
}
export const LOCKDOWN_BAR = lockdownBar();

// The toast after a flip. A session restarts inside (or outside) the
// sandbox on its next turn; a turn that is running finishes the way it
// started.
export function lockdownFlipMessage(on: boolean, running: boolean): string {
  const when = running
    ? "from the next turn (this one finishes as it started)"
    : "from the next turn";
  return on
    ? `Lockdown on ${when}: the agent's session restarts inside the sandbox.`
    : `Lockdown off ${when}: the agent's session restarts with the outside open again.`;
}

// The badge's label where the conversation is listed.
export const LOCKDOWN_BADGE = "in lockdown (sandbox)";
