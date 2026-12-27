import assert from "node:assert/strict";
import { test } from "node:test";
import { Dictation } from "./dictation.ts";
import { SpokenRange } from "./voice.ts";

const audio = (n, value) => new Uint8Array(n).fill(value);

test("a slow request coalesces the backlog; Stop flushes all remaining samples once", async () => {
  const calls = [], partial = [];
  let release;
  const take = new Dictation(300, "test", async (bytes, part) => {
    calls.push([bytes.length, bytes[0], part.offset, part.final]);
    if (!part.final) await new Promise((ok) => { release = ok; });
    return { text: part.final ? "one two" : "one" };
  }, (text) => partial.push(text));
  take.append(audio(24000, 1));
  take.append(audio(32000, 2));
  take.append(audio(16, 3));
  const final = take.finish(new AbortController().signal);
  assert.equal(calls.length, 1);
  release();
  assert.deepEqual(await final, { text: "one two" });
  assert.deepEqual(partial, ["one"]);
  assert.deepEqual(calls, [[24000, 1, 0, 0], [32016, 2, 12000, 1]]);
});

test("live results precede Stop, and an empty final body flushes buffered words", async () => {
  const calls = [], partial = [];
  const take = new Dictation(300, "test", async (pcm, part) => {
    calls.push([pcm.length, part.offset, part.final]);
    return { text: "hello" };
  }, (text) => partial.push(text));
  take.append(audio(32000, 1));
  await new Promise(setImmediate);
  assert.deepEqual(partial, ["hello"]);
  await take.finish(new AbortController().signal);
  assert.deepEqual(calls, [[32000, 0, 0], [0, 16000, 1]]);
});

test("a dropped stream retries the full take, bounded at the sample limit", async () => {
  const take = new Dictation(1, "test", async (bytes, part) => {
    if (part) throw new Error("expired");
    assert.equal(bytes.length, 32000);
    assert.equal(bytes[0], 1);
    assert.equal(bytes.at(-1), 2);
    return { text: "restored" };
  }, assert.fail);
  take.append(audio(24000, 1));
  assert.equal(take.append(audio(10000, 2)).length, 8000);
  assert.equal(take.full, true);
  assert.equal((await take.finish(new AbortController().signal)).text, "restored");
});

test("a cancelled stream never restarts as a batch request", async () => {
  const control = new AbortController();
  let calls = 0;
  const take = new Dictation(1, "test", async () => { calls++; throw Error(); }, assert.fail);
  take.append(audio(24000, 1));
  control.abort();
  await assert.rejects(take.finish(control.signal), { name: "AbortError" });
  assert.equal(calls, 1);
});

test("replace only the selection, track edits before and inside it, and do not repeat a retry", () => {
  let text = "Say OLD now";
  const range = new SpokenRange(text, 4, 7);
  text = range.update(text, "he").text;
  assert.equal(text, "Say he now");
  text = range.update("Please " + text, "hello there").text;
  assert.equal(text, "Please Say hello there now");
  text = range.update(text.replace("hello", "hi"), "hello there friend").text;
  assert.equal(text, "Please Say hi there friend now");
  assert.equal(range.update(text, "hello there friend"), undefined);
  assert.equal(range.update(text, "a different retry"), null);
});
