import assert from "node:assert/strict";
import { test } from "node:test";
import {
  appendRecording,
  deleteRecording,
  listRecordings,
  readRecording,
  recordingWav,
} from "./recordings.ts";

test("without IndexedDB, a retry sees every queued chunk in order and owns its bytes", async () => {
  const started = Date.now();
  const bytes = Uint8Array.of(1, 2, 3, 4);
  const first = appendRecording("sample", started, bytes.subarray(0, 2));
  const second = appendRecording("sample", started, bytes.subarray(2));
  bytes.fill(0);
  const retry = await readRecording("sample");
  assert.deepEqual([...retry], [1, 2, 3, 4]);
  assert.deepEqual(await first, { id: "sample", started, samples: 1, persistent: false });
  assert.deepEqual(await second, { id: "sample", started, samples: 2, persistent: false });
  retry.fill(0);
  assert.deepEqual([...(await readRecording("sample"))], [1, 2, 3, 4]);
  const last = appendRecording("sample", started, bytes);
  await deleteRecording("sample");
  await last;
  await deleteRecording("sample");
  assert.deepEqual(await listRecordings(), []);
  assert.equal((await readRecording("sample")).length, 0);
});

test("keep only the five newest starts and remove expired audio as well as its index", async (t) => {
  const day = 86_400_000;
  const now = Date.now();
  const clock = t.mock.method(Date, "now", () => now);
  for (const n of [2, 3, 1, 5, 6, 4]) {
    await appendRecording(`clip-${n}`, now - n, Uint8Array.of(n, 0));
  }
  const ids = async () => (await listRecordings()).map((r) => r.id);
  assert.deepEqual(await ids(), ["clip-1", "clip-2", "clip-3", "clip-4", "clip-5"]);
  assert.equal((await readRecording("clip-6")).length, 0);
  clock.mock.mockImplementation(() => now + day - 2);
  assert.equal((await readRecording("clip-2")).length, 0);
  assert.deepEqual(await ids(), ["clip-1"]);
  clock.mock.mockImplementation(() => now + day);
  assert.deepEqual(await listRecordings(), []);
});

test("WAV wraps just the selected PCM bytes as 16 kHz mono signed 16-bit audio", async () => {
  const pcm = Uint8Array.of(42, 0, 128, 255, 127, 42).subarray(1, 5);
  const wav = recordingWav(pcm);
  assert.equal(wav.type, "audio/wav");
  const file = Buffer.from(await wav.arrayBuffer());
  assert.equal(file.length, 48);
  assert.equal(file.toString("ascii", 0, 4), "RIFF");
  assert.equal(file.readUInt32LE(4), file.length - 8);
  assert.equal(file.toString("ascii", 8, 16), "WAVEfmt ");
  assert.equal(file.readUInt32LE(16), 16);
  assert.equal(file.readUInt16LE(20), 1);
  assert.equal(file.readUInt16LE(22), 1);
  assert.equal(file.readUInt32LE(24), 16000);
  assert.equal(file.readUInt32LE(28), 32000);
  assert.equal(file.readUInt16LE(32), 2);
  assert.equal(file.readUInt16LE(34), 16);
  assert.equal(file.toString("ascii", 36, 40), "data");
  assert.equal(file.readUInt32LE(40), 4);
  assert.equal(file.readInt16LE(44), -32768);
  assert.equal(file.readInt16LE(46), 32767);
});
