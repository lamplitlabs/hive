import assert from "node:assert/strict";
import { test } from "node:test";
import { sendDrop } from "./agent-drop.ts";

const limits = { count: 12, bytes: 8 * 1024 * 1024 };
const first = new File(["one"], "source.txt");
const second = new File(["two"], "notes.md");

test("each drop sends one update with exactly the names kept by the hub", async () => {
  const messages = [];
  const upload = async ({ name }) => ({ name: `kept-${name}` });
  const send = (names) => messages.push(names);
  await sendDrop([first, second], limits, upload, send);
  await sendDrop([new File(["{}"], "more.json")], limits, upload, send);
  assert.deepEqual(messages, [["kept-source.txt", "kept-notes.md"], ["kept-more.json"]]);
});

test("an invalid file blocks the whole batch before uploading anything", async () => {
  for (const [files, message] of [
    [[], /choose/i],
    [[first, new File([], "empty.txt")], /empty/],
    [[first, { name: "large.txt", size: limits.bytes + 1 }], /8 MB/],
    [Array(13).fill(first), /12 files/],
  ]) {
    await assert.rejects(sendDrop(files, limits, assert.fail, assert.fail), message);
  }
});

test("an interrupted upload or rejected message never triggers a partial update or auto-retry", async () => {
  const upload = async (file) => {
    if (file === second) throw new Error("Upload interrupted");
    return file;
  };
  await assert.rejects(sendDrop([first, second], limits, upload, assert.fail), /interrupted/);
  let attempts = 0;
  await assert.rejects(sendDrop([first], limits, upload, () => {
    attempts++;
    throw new Error("Session archived");
  }), /archived/);
  assert.equal(attempts, 1);
});
