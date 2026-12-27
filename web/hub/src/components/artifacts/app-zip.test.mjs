import assert from "node:assert/strict";
import { test } from "node:test";
import { TextReader, Uint8ArrayWriter, ZipWriter } from "@zip.js/zip.js/lib/zip-core-native.js";
import { readAppZip } from "./app-zip.ts";

async function zip(entries) {
  const writer = new ZipWriter(new Uint8ArrayWriter(), {
    useWebWorkers: false, useCompressionStream: false, dataDescriptor: false,
  });
  for (const [name, text, options] of entries) await writer.add(name, text ? new TextReader(text) : undefined, options);
  return new Blob([await writer.close()]);
}

test("stored and deflated files keep their bytes and relative paths", async () => {
  for (const prefix of ["", "My App/"]) {
    const files = await readAppZip(await zip([
      ["__MACOSX/._index.html"], [".DS_Store"], [`${prefix}._icon.png`],
      [`${prefix}index.html`, "Hello!", { level: 0 }], [`${prefix}assets/`, "", { directory: true }],
      [`${prefix}assets/style.css`, "/* 🌳 */".repeat(500)],
    ]));
    assert.deepEqual([...files.keys()], ["index.html", "assets/style.css"]);
    assert.equal(new TextDecoder().decode(files.get("index.html")), "Hello!");
    assert.equal(new TextDecoder().decode(files.get("assets/style.css")), "/* 🌳 */".repeat(500));
  }
});

test("requires a single app at the root or in one wrapper", async () => {
  for (const names of [["nested/app/index.html"], ["index.html", "a/index.html"], ["a/index.html", "b.js"]]) {
    await assert.rejects(readAppZip(await zip(names.map(name => [name]))), /index.html/);
  }
});

test("rejects ambiguous paths, traversal, symlinks and encrypted files", async () => {
  for (const name of ["INDEX.html", "../asset", "/asset", "a//b", "a\\b", "a%2fb", "a#b"]) {
    await assert.rejects(readAppZip(await zip([["index.html"], [name]])), /unsafe|ambiguous/i);
  }
  await assert.rejects(readAppZip(await zip([["index.html", "link", { unixMode: 0o120777 }]])), /unsafe/i);
  await assert.rejects(readAppZip(await zip([["index.html", "a", { password: "test" }]])), /encrypted/i);
});

test("caps archive bytes, total expanded bytes and file count", async () => {
  const block = new Blob([new Uint8Array(1_000_000)]);
  await assert.rejects(readAppZip(new Blob([...Array(100).fill(block), "!"])), /100 MB/);
  const entries = [["index.html", "x".repeat(1_000_001)], ["extra", "!"]];
  assert.equal((await readAppZip(await zip(entries))).get("index.html").length, 1_000_001);
  // Advertise exactly 100 MB for the first file. The second puts the archive over the limit.
  const bytes = Buffer.from(await (await zip(entries)).arrayBuffer());
  bytes.writeUInt32LE(100_000_000, 22);
  bytes.writeUInt32LE(100_000_000, bytes.indexOf("PK\x01\x02") + 24);
  await assert.rejects(readAppZip(new Blob([bytes])), /uncompressed.*100 MB/);
  const many = Array.from({ length: 500 }, (_, i) => [`${i}.js`]);
  await assert.rejects(readAppZip(await zip([["index.html"], ...many])), /500 files/);
});

test("rejects malformed archives, failed CRCs and understated file sizes", async () => {
  await assert.rejects(readAppZip(new Blob(["not a zip"])), /ZIP/);
  const stored = await zip([["index.html", "original", { level: 0 }]]);
  const bytes = Buffer.from(await stored.arrayBuffer());
  bytes[bytes.indexOf("original")] ^= 1;
  await assert.rejects(readAppZip(new Blob([bytes])), /CRC|signature/i);
  const deflated = await zip([["index.html", "x".repeat(1_000_001)]]);
  const altered = Buffer.from(await deflated.arrayBuffer());
  // Both the local header and the central directory claim a tiny file.
  altered.writeUInt32LE(8, 22);
  altered.writeUInt32LE(8, altered.indexOf("PK\x01\x02") + 24);
  await assert.rejects(readAppZip(new Blob([altered])), /size/i);
});
