import assert from "node:assert/strict";
import { test } from "node:test";
import { SPLIT_CARRY_CHARS, carried, carriedChars, carriedCount, carryLines, messagesWord, splitAbout, splitBlock, splitFromOf, splitFromWords, splitInput, splitProjectGone, splitToOf } from "./split.ts";

const row = (n, role, content = "", extra = {}) => ({ n, role, content, extra });

test("a split carries what was said, not the hub's notes", () => {
  assert.equal(carried(row(1, "user", "Add a toggle")), true);
  assert.equal(carried(row(2, "assistant", "Done.")), true);
  assert.equal(carried(row(3, "question", "Which colour?")), true);
  assert.equal(carried(row(4, "answer", "Blue")), true);
  assert.equal(carried(row(5, "note", "Session ended")), false);
  assert.equal(carried(row(6, "approval", "ran a command")), false);
  assert.equal(carried(row(7, "assistant", "  ")), false, "an empty reply is no line");
  assert.equal(carried(row(8, "user", "")), false);
  assert.equal(carried(row(9, "user", "", { attachments: [{ name: "a.png" }] })), true, "a file alone is a line");
  assert.equal(carried(row(10, "user", "", { images: [{ name: "b.png" }] })), true);
});

test("the count is the whole transcript, or the rows up to one", () => {
  const rows = [row(1, "user", "a"), row(2, "note", "x"), row(3, "assistant", "b"), row(4, "user", "c"), row(5, "assistant", "d")];
  assert.equal(carriedCount(rows), 4);
  assert.equal(carriedCount(rows, 0), 4);
  assert.equal(carriedCount(rows, 3), 2);
  assert.equal(carriedCount(rows, 99), 4);
  assert.equal(carriedCount([]), 0);
  assert.equal(carriedChars(rows), 4, "the notes are not counted");
  assert.equal(carriedChars(rows, 3), 2);
});

test("a conversation longer than the agent reads at once is said to be", () => {
  const long = [row(1, "user", "x".repeat(SPLIT_CARRY_CHARS)), row(2, "assistant", "y")];
  assert.ok(carriedChars(long) > SPLIT_CARRY_CHARS);
  assert.match(carryLines(2, false, "", true).detail, /It is long, so the agent reads the newest part and looks up the rest when it needs it\. The files it changed stay/);
  assert.doesNotMatch(carryLines(2, false).detail, /It is long/);
});

test("a split waits for a model provider, and says where to connect one", () => {
  assert.equal(splitBlock(undefined), "", "still loading never blocks");
  assert.equal(splitBlock(null), "");
  assert.equal(splitBlock({ label: "GitHub Copilot", loggedIn: true, expired: false }), "");
  assert.equal(splitBlock({ label: "GitHub Copilot", loggedIn: true, expired: true }), "GitHub Copilot sign-in expired. Sign in again on the Sessions page, then split.");
  assert.match(splitBlock({ label: "GitHub Copilot", loggedIn: false, expired: false }), /^Connect a model provider on the Sessions page first/);
});

test("the panel says what rides along and what stays", () => {
  assert.equal(messagesWord(1), "1 message");
  assert.equal(messagesWord(4), "4 messages");
  const code = carryLines(4, false);
  assert.equal(code.title, "This whole conversation");
  assert.equal(code.detail, "4 messages: what you asked and what the agent answered. The files it changed stay with this session.");
  assert.match(carryLines(1, true, "Invoices").detail, /^1 message: .* It works in the same folder, Invoices\.$/);
  assert.match(carryLines(2, true).detail, /It gets a folder of its own; the files made here stay with this session\.$/);
  const none = carryLines(0, false);
  assert.equal(none.title, "Nothing yet");
  assert.match(none.detail, /starts with your message alone/);
  assert.match(splitAbout(false), /on a branch of its own/);
  assert.doesNotMatch(splitAbout(true), /branch/, "a Work session has no branch");
});

test("the write names the source, and a project only when one was picked", () => {
  assert.deepEqual(splitInput("chat-1", "  Try a segmented control.  "), { text: "Try a segmented control.", split_from: "chat-1" });
  assert.deepEqual(splitInput("chat-1", "Go", " demo-app "), { text: "Go", split_from: "chat-1", project: "demo-app" });
  assert.equal("parent" in splitInput("chat-1", "Go"), false, "a split is never a sub-session");
});

test("a session whose project is gone asks for another one before it splits", () => {
  assert.equal(splitProjectGone("demo-app", ["demo-app", "demo-lib"]), "");
  assert.equal(splitProjectGone("old-app", ["demo-app"]), "old-app is no longer an active project. Pick another one for the new session.");
  assert.equal(splitProjectGone("old-app", null), "", "still loading never blocks");
  assert.equal(splitProjectGone("old-app", undefined), "");
  assert.equal(splitProjectGone("", ["demo-app"]), "", "a session in no project has none to lose");
});

test("the new session's opening line says how much it carries, and when that was more than the agent read", () => {
  const from = (messages, long = false) => ({ id: "chat-1", title: "Dark mode", messages, long });
  assert.equal(splitFromWords(from(4)), ". It starts with that conversation (4 messages).");
  assert.equal(splitFromWords(from(1)), ". It starts with that conversation (1 message).");
  assert.equal(splitFromWords(from(0)), ". Nothing had been said there yet.");
  assert.equal(splitFromWords(from(900, true)), ". It starts with that conversation (900 messages; it is long, so the agent read the newest part and looks up the rest when it needs it).");
});

test("the two notes of a split are read from their extras", () => {
  assert.deepEqual(splitFromOf({ split_from: "chat-1", title: "Dark mode", upto: 9, messages: 4 }), { id: "chat-1", title: "Dark mode", messages: 4, long: false });
  assert.deepEqual(splitFromOf({ split_from: "chat-1", title: "Dark mode", upto: 9, messages: 900, long: true }), { id: "chat-1", title: "Dark mode", messages: 900, long: true });
  assert.deepEqual(splitFromOf({ split_from: "chat-1" }), { id: "chat-1", title: "", messages: 0, long: false });
  assert.equal(splitFromOf({ child: "chat-2" }), null);
  assert.equal(splitFromOf(null), null);
  assert.deepEqual(splitToOf({ split: "chat-2", title: "Segmented control" }), { id: "chat-2", title: "Segmented control" });
  assert.equal(splitToOf({ split_from: "chat-1" }), null, "the new session's note is not the source's");
  assert.equal(splitToOf(undefined), null);
});
