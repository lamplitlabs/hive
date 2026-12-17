import {
  Uint8ArrayReader, Uint8ArrayWriter, ZipReader, type CreateReadableOptions, type FileEntry,
} from "@zip.js/zip.js/lib/zip-core-native.js";

const MAX_BYTES = 100_000_000;

// zip.js stops output at the declared uncompressed size. Keep compressed input
// chunks small too: the JS inflater can expand a whole chunk before yielding.
class AppReader extends Uint8ArrayReader {
  createReadable(options?: CreateReadableOptions) {
    return super.createReadable({ ...options, chunkSize: 4096 });
  }
}

export async function readAppZip(file: Blob): Promise<Map<string, Uint8Array>> {
  if (file.size > MAX_BYTES) throw new Error("The ZIP must be at most 100 MB.");
  const reader = new ZipReader(new AppReader(new Uint8Array(await file.arrayBuffer())), {
    strictness: "strict", checkCrc32: true, useWebWorkers: false, useCompressionStream: false,
  });
  try {
    const files: FileEntry[] = [];
    const paths = new Set<string>();
    let total = 0, count = 0;
    for await (const entry of reader.getEntriesGenerator()) {
      const path = entry.filename;
      // Strict mode checks relative paths and duplicates; also reject URL
      // delimiters, encoded aliases and names that differ only in case or form.
      const key = path.normalize().toLowerCase().replace(/\/$/, "");
      if (entry.symlink || /[\\:%?#\p{Cc}]/u.test(path) || paths.has(key)) {
        throw new Error("Unsafe or ambiguous filename in the ZIP.");
      }
      paths.add(key);
      if (entry.encrypted) throw new Error("Encrypted ZIP files are not supported.");
      total += entry.uncompressedSize;
      if (total > MAX_BYTES) throw new Error("The uncompressed ZIP must be at most 100 MB.");
      if (entry.directory) continue;
      if (++count > 500) throw new Error("The ZIP can contain at most 500 files.");
      if (/(^|\/)(__MACOSX\/|\.DS_Store$|\._)/.test(path)) continue;
      if (entry.compressionMethod !== 0 && entry.compressionMethod !== 8) {
        throw new Error("Use a ZIP with stored or deflated files.");
      }
      files.push(entry);
    }

    const indexes = files.filter(({ filename }) => /^(?:[^/]+\/)?index\.html$/.test(filename));
    if (indexes.length !== 1) throw new Error("Include one index.html at the ZIP root or inside one folder.");
    const prefix = indexes[0].filename.slice(0, -"index.html".length);
    const result = new Map<string, Uint8Array>();
    for (const entry of files) {
      if (!entry.filename.startsWith(prefix)) throw new Error("Keep all ZIP files inside the folder containing index.html.");
      result.set(entry.filename.slice(prefix.length), await entry.getData(new Uint8ArrayWriter()));
    }
    return result;
  } catch (error) {
    throw new Error(`Could not read ZIP: ${error instanceof Error ? error.message : "Invalid archive"}`);
  } finally {
    await reader.close();
  }
}
