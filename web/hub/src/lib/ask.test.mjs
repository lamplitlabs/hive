import assert from "node:assert/strict";
import { test } from "node:test";
import { ASK_HISTORY_CAP, ASK_SEND_TURNS, ASK_STRIP, ASK_WORK, answerMessage, askAnswers, askCarryWord, askContext, askStorageKey, askWorkLine, askWorkMissing, factsOnlyHint, elapsedWord, historyForRequest, readHistory, splitAskContext, trimHistory, withAskContext, writeHistory } from "./ask.ts";

function memoryStorage(initial = {}) {
  const map = new Map(Object.entries(initial));
  return {
    getItem: (k) => (map.has(k) ? map.get(k) : null),
    setItem: (k, v) => void map.set(k, v),
    removeItem: (k) => void map.delete(k),
    map,
  };
}

const user = (content, at = "2026-10-12T10:00:00Z") => ({ role: "user", content, at });
const answer = { answer: "One job is blocked [job-1].", project: "demo", model: "m", provider: "copilot", facts_only: false, note: "", sources: [{ id: "job-1", source: "job", kind: "task", summary: "Fix it", date: "2026-10-12", project: "demo", thread: "" }], elapsed_ms: 1234, usage: { prompt_tokens: 1, completion_tokens: 1, cost: 0 } };

test("one conversation per project, and one for all projects", () => {
  assert.equal(askStorageKey("demo"), "hive.ask.demo");
  assert.equal(askStorageKey(""), "hive.ask.all");
  assert.equal(askStorageKey("  "), "hive.ask.all");
});

test("history is capped and the model sees only the last turns, words only", () => {
  const many = Array.from({ length: 30 }, (_, i) => user("q" + i));
  const kept = trimHistory(many);
  assert.equal(kept.length, ASK_HISTORY_CAP);
  assert.equal(kept[0].content, "q10");
  const sent = historyForRequest([...many, answerMessage(answer, "2026-10-12T10:01:00Z")]);
  assert.equal(sent.length, ASK_SEND_TURNS);
  assert.deepEqual(sent[sent.length - 1], { role: "assistant", content: "One job is blocked [job-1]." });
  assert.equal("sources" in sent[sent.length - 1], false);
  assert.deepEqual(historyForRequest([user("  "), user("real")]), [{ role: "user", content: "real" }]);
});

test("an answer becomes a message that keeps its sources and note", () => {
  const m = answerMessage({ ...answer, facts_only: true, note: "not signed in", sources: undefined }, "2026-10-12T10:01:00Z");
  assert.equal(m.role, "assistant");
  assert.equal(m.facts_only, true);
  assert.equal(m.note, "not signed in");
  assert.deepEqual(m.sources, []);
  assert.equal(m.elapsed_ms, 1234);
});

test("facts-only hints say why and what to do", () => {
  assert.match(factsOnlyHint("not signed in"), /Sign in on the Runs page/);
  assert.match(factsOnlyHint("the model did not answer within 45 seconds"), /too slow/);
  assert.match(factsOnlyHint("the model provider \"nope\" did not open"), /provider did not open/);
  assert.match(factsOnlyHint("the model returned no words"), /No model answered \(the model returned no words\)/);
  assert.equal(elapsedWord(0), "");
  assert.equal(elapsedWord(640), "640 ms");
  assert.equal(elapsedWord(1234), "1.2 s");
});

test("history survives a round trip through storage and ignores junk", () => {
  const storage = memoryStorage({ "hive.ask.demo": JSON.stringify([user("hi"), { role: "assistant", content: "x", at: "t", sources: [] }, { bogus: true }, "nope"]) });
  const read = readHistory(storage, "demo");
  assert.equal(read.length, 2);
  writeHistory(storage, "demo", [...read, user("more")]);
  assert.equal(readHistory(storage, "demo").length, 3);
  writeHistory(storage, "demo", []);
  assert.equal(storage.map.has("hive.ask.demo"), false, "an empty history removes the key");
  assert.deepEqual(readHistory(memoryStorage({ "hive.ask.all": "{not json" }), ""), []);
  assert.deepEqual(readHistory(null, "demo"), []);
});

// ----- from Ask into work ------------------------------------------------------

const said = [
  user("What is blocked, and on whom?"),
  answerMessage({ ...answer, sources: [{ id: "job-1", source: "job", kind: "", summary: "Sign-up form\n check fails in Safari", date: "2026-10-12", project: "demo", thread: "" }] }, "2026-10-12T10:01:00Z"),
  user("Who can unblock it?"),
  answerMessage({ ...answer, answer: "The owner.", facts_only: true, sources: [] }, "2026-10-12T10:02:00Z"),
];

test("the strip and the form say what rides along, where, and what is missing", () => {
  assert.equal(askAnswers(said), 2);
  assert.equal(askAnswers([user("hi")]), 0);
  assert.equal(askCarryWord(1), "this Ask conversation (1 answer)");
  assert.equal(askCarryWord(2), "this Ask conversation (2 answers)");
  assert.equal(ASK_STRIP, "Take it from here");
  assert.equal(askWorkLine("session", 2), "Starts with this Ask conversation (2 answers). One agent starts on it now, in a session of its own.");
  assert.equal(askWorkLine("task", 1), "Starts with this Ask conversation (1 answer). The project's lead agent plans it into steps and hands them out.");
  assert.equal(askWorkMissing("session", "  ", "demo"), "Say what the agent should do.");
  assert.equal(askWorkMissing("session", "Fix it", ""), "", "a session's agent may pick the project");
  assert.equal(askWorkMissing("task", "", "demo"), "Say what the team should do.");
  assert.match(askWorkMissing("task", "ab", "demo"), /first line names the task/);
  assert.match(askWorkMissing("task", "- a\nand a long second line", "demo", "a"), /first line names the task/, "the name is what counts, not the whole text");
  assert.match(askWorkMissing("task", "Fix it", ""), /^Pick a project/);
  assert.equal(askWorkMissing("task", "Fix it", "demo"), "");
  assert.equal(ASK_WORK.session.go, "Start session");
  assert.equal(ASK_WORK.task.go, "Give task");
});

test("the Ask conversation rides along under the owner's words and folds back out", () => {
  const block = askContext(said, "demo");
  assert.match(block, /^Before starting this, the owner put the questions below to Hive's Ask panel about demo\./);
  assert.match(block, /\*\*Asked:\*\* What is blocked, and on whom\?/);
  assert.match(block, /\*\*Answered:\*\*\n\nOne job is blocked \[job-1\]\.\n\nBased on:\n- job job-1 \(demo\): Sign-up form check fails in Safari/);
  assert.match(block, /\*\*Answered \(matching facts only, no model spoke\):\*\*\n\nThe owner\./);
  assert.ok(block.indexOf("What is blocked") < block.indexOf("Who can unblock"), "oldest first");
  assert.equal(askContext([user("no answer yet")], "demo"), "", "a question alone carries nothing");
  assert.equal(askContext([], "demo"), "");

  const sent = withAskContext("  Unblock the sign-up form check.  ", said, "demo");
  assert.ok(sent.startsWith("Unblock the sign-up form check.\n\n---\n## From Ask\n"), "the owner's words lead, so they name the session");
  assert.equal(withAskContext(" Just do it ", [], "all projects"), "Just do it");

  const back = splitAskContext(sent);
  assert.equal(back.text, "Unblock the sign-up form check.");
  assert.equal(back.ask, block);
  assert.equal(back.answers, 2);
  assert.deepEqual(splitAskContext("A plain message"), { text: "A plain message", ask: "", answers: 0 });
});
