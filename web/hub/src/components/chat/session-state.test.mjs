import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import {
  HELD_HINT,
  KEPT_HINT,
  PLAIN_COMMAND,
  RESTART_NOTE,
  SESSION_STATE_ICON,
  TIP_KEY,
  atWork,
  backgroundOf,
  carried,
  carriedHeading,
  carriedLine,
  carriedWord,
  carriesOn,
  commandHint,
  commandName,
  dismissTip,
  fileIcon,
  groupToolCalls,
  isToolCall,
  prAsks,
  sessionState,
  subSession,
  tipDismissed,
  toolDuration,
  toolGroupLabel,
  toolIcon,
  toolSummary,
  unfinished,
} from "./session-state.ts";

const conv = (over = {}) => ({ status: "idle", live: null, pr: null, ...over });

test("an assessment needs the owner without keeping an agent working", () => {
  const c = conv({ status: "decision" });
  assert.equal(sessionState(c), "asks");
  assert.equal(atWork(c), false);
  assert.equal(sessionState({ ...c, live: { status: "running" } }), "working");
  assert.equal(sessionState({ ...c, live: { status: "closed" } }), sessionState(conv({ status: "closed" })));
});

test("a session's state: the live status wins, a waiting pull request asks", () => {
  assert.equal(sessionState(conv({ status: "running" })), "working");
  assert.equal(sessionState(conv({ status: "idle", live: { status: "running" } })), "working");
  assert.equal(sessionState(conv({ status: "waiting" })), "asks");
  assert.equal(sessionState(conv({ status: "running", live: { status: "waiting" } })), "asks");
  assert.equal(sessionState(conv({ status: "idle", pr: { state: "needs_owner" } })), "asks");
  assert.equal(sessionState(conv({ status: "closed", pr: { state: "review_failed" } })), "asks");
  assert.equal(sessionState(conv({ status: "running", pr: { state: "open" } })), "working");
  assert.equal(sessionState(conv({ status: "closed" })), "done");
  assert.equal(sessionState(conv({ status: "archived" })), "done");
  assert.equal(sessionState(conv({ status: "idle" })), "open");
  assert.equal(sessionState(conv({ status: "ended" })), "open");
  assert.equal(sessionState(conv({ status: "idle", live: undefined })), "open");
});

test("each state names a status icon kind, open none", () => {
  assert.equal(SESSION_STATE_ICON.working, "running");
  assert.equal(SESSION_STATE_ICON.asks, "waiting");
  assert.equal(SESSION_STATE_ICON.stopped, "paused");
  assert.equal(SESSION_STATE_ICON.done, "done");
  assert.equal(SESSION_STATE_ICON.open, null);
});

test("a turn Hive stopped to restart, with nothing carrying it on, reads as stopped", () => {
  assert.equal(sessionState(conv({ status: "idle", note: RESTART_NOTE })), "stopped");
  // The next turn clears the note; until then a live turn still wins.
  assert.equal(sessionState(conv({ status: "idle", note: RESTART_NOTE, live: { status: "running" } })), "working");
  assert.equal(sessionState(conv({ status: "closed", note: RESTART_NOTE })), "done");
  assert.equal(sessionState(conv({ status: "idle", note: "waiting on the reviewer" })), "open");
});

test("a finished session's unfinished sub-sessions: working, asking or stopped", () => {
  const subs = [
    conv({ id: "a", status: "closed" }),
    conv({ id: "b", status: "idle", note: RESTART_NOTE }),
    conv({ id: "c", status: "running" }),
    conv({ id: "d", status: "waiting" }),
    conv({ id: "e", status: "idle" }),
  ];
  assert.deepEqual(
    unfinished(subs).map((k) => k.id),
    ["b", "c", "d"],
  );
  assert.deepEqual(unfinished([]), []);
});

test("the tip stays until dismissed, in the injected storage under its key", () => {
  const store = new Map();
  const storage = {
    getItem: (k) => (store.has(k) ? store.get(k) : null),
    setItem: (k, v) => store.set(k, v),
  };
  assert.equal(tipDismissed(storage), false);
  dismissTip(storage);
  assert.equal(tipDismissed(storage), true);
  assert.equal(store.get(TIP_KEY), "1");
  assert.equal(TIP_KEY, "hive.hub.tip.new-session");
  // No storage at all (no window): shown, and dismissing is a no-op.
  assert.equal(tipDismissed(null), false);
  assert.doesNotThrow(() => dismissTip(null));
  // A storage that throws (private mode) neither shows as dismissed nor breaks.
  const broken = {
    getItem: () => {
      throw new Error("denied");
    },
    setItem: () => {
      throw new Error("denied");
    },
  };
  assert.equal(tipDismissed(broken), false);
  assert.doesNotThrow(() => dismissTip(broken));
});

test("a tool call's icon follows its kind or its tool name", () => {
  assert.equal(toolIcon("bash"), "Terminal");
  assert.equal(toolIcon("shell"), "Terminal");
  assert.equal(toolIcon("command"), "Terminal");
  assert.equal(toolIcon("edit"), "FilePen");
  assert.equal(toolIcon("write"), "FilePen");
  assert.equal(toolIcon("read"), "FileText");
  assert.equal(toolIcon("fetch"), "Globe");
  assert.equal(toolIcon("web_search"), "Globe");
  assert.equal(toolIcon("browser"), "Globe");
  assert.equal(toolIcon("grep"), "Search");
  assert.equal(toolIcon("glob"), "Search");
  assert.equal(toolIcon("subagent"), "Bot");
  assert.equal(toolIcon("chat"), "Bot");
  assert.equal(toolIcon("mcp"), "Wrench");
  assert.equal(toolIcon("Bash"), "Terminal");
  assert.equal(toolIcon(""), "Wrench");
  assert.equal(toolIcon(null), "Wrench");
  // The computer tool (ADR-048) has its own icon.
  assert.equal(toolIcon("computer"), "MousePointerClick");
});

test("a tool call's summary is the command, the path, or the first line", () => {
  assert.equal(toolSummary({ kind: "command", command: "ls -la\n", content: "out" }), "ls -la");
  assert.equal(toolSummary({ kind: "command", command: "", content: "", title: "List files" }), "List files");
  assert.equal(toolSummary({ kind: "read", command: "src/a.ts", content: "" }), "src/a.ts");
  assert.equal(toolSummary({ kind: "mcp", command: "", content: "\n\n  first line\nsecond" }), "first line");
  assert.equal(toolSummary({ kind: "mcp", command: "", content: "" }), "");
});

test("durations print compactly and skip the trivial", () => {
  assert.equal(toolDuration(0), "");
  assert.equal(toolDuration(80), "");
  assert.equal(toolDuration(340), "340ms");
  assert.equal(toolDuration(1200), "1.2s");
  assert.equal(toolDuration(12400), "12s");
  assert.equal(toolDuration(65000), "1m 5s");
  assert.equal(toolDuration(120000), "2m");
  assert.equal(toolDuration(null), "");
});

const call = (kind, ms = 0, over = {}) => ({ step: { kind, duration_ms: ms }, result: null, ...over });

test("consecutive tool calls fold into one group; thoughts and notes stand alone", () => {
  const items = [
    call("command", 1000),
    call("read", 200, { result: { duration_ms: 500 } }),
    call("note"),
    call("edit", 100),
    call("assistant", 0, { thought: 3 }),
    call("grep", 50),
    call("glob", 50),
    call("fetch", 400),
  ];
  const g = groupToolCalls(items);
  assert.deepEqual(
    g.map((x) => (x.kind === "many" ? ["many", x.items.length, x.ms] : ["one", x.item.step.kind])),
    [["many", 2, 1500], ["one", "note"], ["one", "edit"], ["one", "assistant"], ["many", 3, 500]],
  );
  // The result's duration is the call's when it has one.
  assert.equal(g[0].ms, 1500);
  // A single call is never a group; an empty list folds to nothing.
  assert.deepEqual(groupToolCalls([call("command", 5)]).map((x) => x.kind), ["one"]);
  assert.deepEqual(groupToolCalls([]), []);
  // Computer steps are tool calls too: a run of them folds like any other.
  assert.deepEqual(groupToolCalls([call("computer", 200), call("computer", 300), call("command", 100)]).map((x) => (x.kind === "many" ? x.items.length : 1)), [3]);
});

test("the group row says how many and how long", () => {
  assert.equal(toolGroupLabel(3, 4200), "3 tool calls · 4.2s");
  assert.equal(toolGroupLabel(1, 0), "1 tool call");
  assert.equal(toolGroupLabel(2, 50), "2 tool calls");
});

test("a changed file's icon follows its extension", () => {
  assert.equal(fileIcon("src/a.ts"), "FileCode");
  assert.equal(fileIcon("src/a.tsx"), "FileCode");
  assert.equal(fileIcon("crates/x/src/lib.rs"), "FileCode");
  assert.equal(fileIcon("a.js"), "FileCode");
  assert.equal(fileIcon("a.mjs"), "FileCode");
  assert.equal(fileIcon("a.py"), "FileCode");
  assert.equal(fileIcon("a.go"), "FileCode");
  assert.equal(fileIcon("package.json"), "FileJson");
  assert.equal(fileIcon("README.md"), "FileText");
  assert.equal(fileIcon("notes.txt"), "FileText");
  assert.equal(fileIcon("logo.png"), "Image");
  assert.equal(fileIcon("photo.JPG"), "Image");
  assert.equal(fileIcon("icon.svg"), "Image");
  assert.equal(fileIcon("Makefile"), "File");
  assert.equal(fileIcon("dir.v2/LICENSE"), "File");
  assert.equal(fileIcon(""), "File");
  assert.equal(fileIcon(null), "File");
});

// ----- what carries on after the turn ----------------------------------------

const command = (over = {}) => ({ id: "bg-1", title: "Start the dev server", command: "npm run dev", pid: 4242, started_at: "2026-10-18T10:02:30Z", kept: false, ...over });

test("a session whose turn is over is working while a command it started still runs", () => {
  const idle = conv({ status: "idle", live: { status: "idle", background: [command()] } });
  assert.equal(sessionState(idle), "working");
  assert.equal(carriesOn(idle), true);
  // Finished by the agent or the owner, the command goes on all the same.
  assert.equal(sessionState(conv({ status: "closed", live: { status: "closed", background: [command()] } })), "working");
  assert.equal(sessionState(conv({ status: "ended", live: { status: "ended", background: [command()] } })), "working");
  // Nothing running: as before, and an older hub's live state has no list.
  assert.equal(sessionState(conv({ status: "idle", live: { status: "idle", background: [] } })), "open");
  assert.equal(sessionState(conv({ status: "idle", live: { status: "idle" } })), "open");
  assert.equal(sessionState(conv({ status: "closed", live: { status: "closed", background: null } })), "done");
  assert.deepEqual(backgroundOf(null), []);
  assert.deepEqual(backgroundOf({ background: null }), []);
});

test("a session counts as at work for its own turn or a command it left running, once", () => {
  const bg = [command()];
  assert.equal(atWork(conv({ status: "running", live: { status: "running", background: [] } })), true);
  assert.equal(atWork(conv({ status: "idle", live: { status: "idle", background: bg } })), true);
  assert.equal(atWork(conv({ status: "closed", live: { status: "closed", background: bg } })), true);
  // A question with a command behind it still has the command running.
  assert.equal(atWork(conv({ status: "waiting", live: { status: "waiting", background: bg } })), true);
  assert.equal(atWork(conv({ status: "idle", live: { status: "idle", background: [] } })), false);
  assert.equal(atWork(conv({ status: "idle", live: null })), false);
  assert.equal(atWork(conv({ status: "archived", live: { status: "archived", background: bg } })), false);
  // A parent whose only work is a sub-session is not counted: the sub-session is a row of its own.
  const rows = [
    conv({ status: "idle", live: { status: "idle", background: [] } }),
    conv({ status: "running", live: { status: "running", background: [] } }),
  ];
  assert.equal(rows.filter(atWork).length, 1);
});

// The owner wrote again in a session whose pull request the reviewer had
// handed over: the row stayed on "Needs your review" through the whole turn
// and after it, though the agent was reworking the very branch (2026-12-09).
test("a pull request handed to you asks only while nobody is moving its branch", () => {
  for (const state of ["needs_owner", "review_failed", "held_for_owner"]) {
    const pr = { state };
    // At rest on the commit the review read: your turn.
    for (const status of ["idle", "closed", "ended", "archived"]) {
      assert.equal(prAsks(conv({ status, pr })), true, state + " " + status);
      assert.equal(sessionState(conv({ status, pr })), "asks", state + " " + status);
    }
    // You wrote again: the agent is at work on that branch, or asks you something itself.
    assert.equal(prAsks(conv({ status: "idle", live: { status: "running" }, pr })), false, state);
    assert.equal(sessionState(conv({ status: "idle", live: { status: "running" }, pr })), "working", state);
    assert.equal(prAsks(conv({ status: "waiting", pr })), false, state);
    assert.equal(sessionState(conv({ status: "waiting", pr })), "asks", "its own question, not the pull request's: " + state);
    // The turn is over and the branch holds commits the pull request has not got.
    const behind = { state, behind: true };
    assert.equal(prAsks(conv({ status: "idle", pr: behind })), false, state);
    assert.equal(sessionState(conv({ status: "idle", pr: behind })), "open", state);
    assert.equal(sessionState(conv({ status: "closed", pr: behind })), "done", state);
    assert.equal(sessionState(conv({ status: "idle", note: RESTART_NOTE, pr: behind })), "stopped", state);
    // It changed nothing: the ask is back at once.
    assert.equal(sessionState(conv({ status: "idle", pr: { state, behind: false } })), "asks", state);
  }
  // A state that is not your turn is never an ask, whatever the branch holds.
  for (const state of ["pr_open", "in_review", "merge_asked", "merge_waiting", "changes_requested", "merged", "closed"]) {
    assert.equal(prAsks(conv({ status: "idle", pr: { state } })), false, state);
    assert.equal(prAsks(conv({ status: "idle", pr: { state, behind: true } })), false, state);
  }
  assert.equal(prAsks(conv({ status: "idle" })), false);
});

test("a sub-session at work on the branch holds the ask back; a sub-session never carries its parent's", () => {
  const pr = { state: "needs_owner" };
  const parent = conv({ id: "p", status: "idle", pr });
  // The hub gives a sub-session its parent's pull request: they share the branch.
  const sub = (over = {}) => conv({ id: "k", parent: "p", pr, ...over });
  assert.equal(subSession(sub()), true);
  assert.equal(subSession(parent), false);
  assert.equal(subSession(conv({ id: "x", parent: "x" })), false, "a row that names itself is no sub-session");
  const working = sub({ status: "running" });
  const finished = sub({ id: "k2", status: "closed" });
  const quiet = sub({ id: "k3", status: "idle" });
  assert.equal(prAsks(parent, [working, finished]), false);
  assert.equal(sessionState(parent, [working, finished]), "working");
  assert.equal(carriesOn(parent, [working, finished]), true);
  assert.deepEqual(carried(parent, [working, finished, quiet]).subs.map((k) => k.id), ["k"]);
  assert.equal(prAsks(parent, [finished, quiet]), true, "nobody at it: your turn again");
  assert.equal(sessionState(parent, [finished, quiet]), "asks");
  assert.equal(carriesOn(parent, [finished, quiet]), false);
  // The pull request is the parent's to answer for: a sub-session reads by its own turn.
  for (const k of [working, finished, quiet]) assert.equal(prAsks(k), false, k.id);
  assert.equal(sessionState(working), "working");
  assert.equal(sessionState(finished), "done");
  assert.equal(sessionState(quiet), "open");
  // A finished sub-session of a session whose pull request waits on you read
  // "didn't finish (waits for your answer)" on its parent's page.
  assert.deepEqual(unfinished([working, finished, quiet]).map((k) => k.id), ["k"]);
  // A command the agent left running does not move the branch: the ask stands over it.
  const left = conv({ status: "idle", pr, live: { status: "idle", background: [command()] } });
  assert.equal(prAsks(left), true);
  assert.equal(carriesOn(left), false);
});

test("what waits on you comes before what still runs, and archived is put away", () => {
  const bg = [command()];
  assert.equal(sessionState(conv({ status: "waiting", live: { status: "waiting", background: bg } })), "asks");
  assert.equal(sessionState(conv({ status: "idle", pr: { state: "needs_owner" }, live: { status: "idle", background: bg } })), "asks");
  assert.equal(sessionState(conv({ status: "idle", note: RESTART_NOTE, live: { status: "idle", background: bg } })), "stopped");
  assert.equal(sessionState(conv({ status: "archived", live: { status: "archived", background: bg } })), "done");
  assert.deepEqual(carried(conv({ status: "archived", live: { status: "archived", background: bg } })), { commands: [], subs: [] });
  // While its own turn runs the session is working anyway; the commands are still its to list.
  const running = conv({ status: "running", live: { status: "running", background: bg } });
  assert.equal(carriesOn(running), false);
  assert.equal(carried(running).commands.length, 1);
});

test("a sub-session at work keeps its parent working; one that waits on you does not", () => {
  const parent = conv({ status: "idle", live: { status: "idle", background: [] } });
  const at = conv({ id: "a", status: "running" });
  const left = conv({ id: "b", status: "idle", live: { status: "idle", background: [command()] } });
  const asks = conv({ id: "c", status: "waiting" });
  const quiet = conv({ id: "d", status: "idle" });
  const done = conv({ id: "e", status: "closed" });
  assert.equal(sessionState(parent, [at]), "working");
  assert.equal(sessionState(parent, [left]), "working");
  assert.equal(sessionState(parent, [asks, quiet, done]), "open");
  assert.equal(sessionState(conv({ status: "closed" }), [at]), "working");
  assert.deepEqual(carried(parent, [at, left, asks, quiet, done]).subs.map((k) => k.id), ["a", "b"]);
  // Without its sub-sessions at hand a caller gets the session's own state.
  assert.equal(sessionState(parent), "open");
});

test("a finished session's banner counts turns, not commands left running", () => {
  const left = conv({ id: "b", status: "idle", live: { status: "idle", background: [command()] } });
  assert.deepEqual(unfinished([left]), []);
  assert.deepEqual(unfinished([conv({ id: "c", status: "running", live: { status: "running", background: [command()] } })]).map((k) => k.id), ["c"]);
});

test("the words count what runs", () => {
  const one = { commands: [command()], subs: [] };
  const two = { commands: [command(), command({ id: "bg-2" })], subs: [] };
  const sub = { commands: [], subs: [{}] };
  const both = { commands: [command(), command({ id: "bg-2" })], subs: [{}] };
  assert.equal(carriedWord(one), "1 command running");
  assert.equal(carriedWord(two), "2 commands running");
  assert.equal(carriedWord(sub), "1 sub-session working");
  assert.equal(carriedWord({ commands: [], subs: [{}, {}] }), "2 sub-sessions working");
  assert.equal(carriedWord(both), "2 commands, 1 sub-session");
  assert.equal(carriedWord({ commands: [], subs: [] }), "");
  assert.equal(carriedHeading(two, true), "2 commands still running");
  assert.equal(carriedHeading(two, false), "2 commands running");
  assert.equal(carriedHeading(sub, true), "1 sub-session still working");
  assert.equal(carriedHeading(both, true), "2 commands and 1 sub-session still at work");
  assert.equal(carriedHeading(both, false), "2 commands and 1 sub-session at work");
  assert.equal(carriedHeading({ commands: [], subs: [] }, true), "");
  assert.equal(carriedLine(one), "The turn is over; this carries on.");
  assert.equal(carriedLine(both), "The turn is over; these carry on.");
});

test("a command is named by the agent's sentence, and says what becomes of it", () => {
  assert.equal(commandName(command()), "Start the dev server");
  assert.equal(commandName(command({ title: "  " })), "npm run dev");
  // A Work session read in everyday words shows no command line.
  assert.equal(commandName(command(), true), "Start the dev server");
  assert.equal(commandName(command({ title: "" }), true), PLAIN_COMMAND);
  assert.equal(commandHint(command({ kept: true })), KEPT_HINT);
  assert.equal(commandHint(command()), HELD_HINT);
});

test("the mock's session with commands left running reads as working in the list", () => {
  const list = JSON.parse(readFileSync(new URL("../../../mock/api/chat.json", import.meta.url), "utf8"));
  const row = list.conversations.find((c) => c.id === "chat-20261018T100200-b9c0de");
  assert.ok(row, "the fixture session is listed");
  assert.equal(row.status, "idle");
  assert.equal(sessionState(row), "working");
  assert.equal(carriedWord(carried(row)), "2 commands running");
  // With its sub-session, still at work, the word counts both.
  const subs = list.conversations.filter((c) => c.parent === row.id);
  assert.deepEqual(subs.map((k) => k.status), ["running"]);
  assert.equal(carriedWord(carried(row, subs)), "2 commands, 1 sub-session");
  assert.deepEqual(backgroundOf(row.live).map((p) => [p.id, p.kept]), [["bg-1", false], ["bg-2", true]]);
  const page = JSON.parse(readFileSync(new URL("../../../mock/api/chat/chat-20261018T100200-b9c0de.json", import.meta.url), "utf8"));
  assert.deepEqual(page.live.background, row.live.background);
  assert.deepEqual(page.children.map((k) => k.id), subs.map((k) => k.id));
});

test("the shared terminal has its own icon and folds with the tool calls around it", () => {
  assert.equal(toolIcon("terminal"), "SquareTerminal");
  const call = (kind) => ({ step: { kind, duration_ms: 0 }, result: null });
  assert.equal(isToolCall(call("terminal")), true);
});

test("the shared browser has the globe and folds with the tool calls around it", () => {
  assert.equal(toolIcon("browser"), "Globe");
  const call = (kind, ms = 0) => ({ step: { kind, duration_ms: ms }, result: null });
  assert.equal(isToolCall(call("browser")), true);
  const g = groupToolCalls([call("browser", 900), call("browser", 300), call("command", 100)]);
  assert.deepEqual(g.map((x) => (x.kind === "many" ? [x.items.length, x.ms] : 1)), [[3, 1300]]);
});
