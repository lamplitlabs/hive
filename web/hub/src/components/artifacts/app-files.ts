import { BlobWriter, Data64URIReader, TextReader, ZipWriter } from "@zip.js/zip.js/lib/zip-core-native.js";
import type { Draft } from "./types";

const imageTypes = new Map(Object.entries({ png: "png", jpg: "jpeg", jpeg: "jpeg", gif: "gif", svg: "svg+xml", webp: "webp", avif: "avif", ico: "x-icon" }));

// Only an imported image file can supply a preview, never an editor URL.
export function imagePreview(path: string, value: string) {
  const type = imageTypes.get(path.split(".").pop()!.toLowerCase());
  if (!type) return null;
  const prefix = `data:image/${type};base64,`;
  if (!value.startsWith(prefix)) return null;
  const payload = value.slice(prefix.length);
  if (!payload || payload.length % 4 || !/^[A-Za-z0-9+/]+={0,2}$/.test(payload)) return null;
  return prefix + payload;
}

function dataUrl(file: Blob) {
  return new Promise<string>((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => resolve(String(reader.result));
    reader.onerror = () => reject(reader.error);
    reader.readAsDataURL(file);
  });
}

export async function appSources(entries: Map<string, Uint8Array>) {
  const files: Record<string, string> = Object.create(null);
  const decoder = new TextDecoder("utf-8", { fatal: true });
  for (const [path, bytes] of entries) {
    const image = imageTypes.get(path.split(".").pop()!.toLowerCase());
    if (image) files[path] = await dataUrl(new Blob([bytes as Uint8Array<ArrayBuffer>], { type: `image/${image}` }));
    else {
      try {
        files[path] = decoder.decode(bytes);
      } catch {
        throw new Error(`Unsupported binary file: ${path}. Use UTF-8 text or web images.`);
      }
    }
  }
  const html = files["index.html"];
  if (!html?.trim()) throw new Error("Add some HTML to index.html.");
  delete files["index.html"];
  return { html, files };
}

export async function sourceZip({ html, files }: Pick<Draft, "html" | "files">) {
  // Store without recompression: no worker, wasm, or temporary files needed.
  const writer = new ZipWriter(new BlobWriter("application/zip"), { useWebWorkers: false, level: 0 });
  await writer.add("index.html", new TextReader(html));
  for (const [path, value] of Object.entries(files ?? {})) {
    await writer.add(path, value.startsWith("data:image/") ? new Data64URIReader(value) : new TextReader(value));
  }
  return writer.close();
}

export function download(blob: Blob, title: string, extension: string) {
  const a = document.createElement("a");
  a.href = URL.createObjectURL(blob);
  a.download = `${title.replace(/[^\p{L}\p{N} _-]/gu, "").trim() || "Hive app"}.${extension}`;
  a.click();
  setTimeout(() => URL.revokeObjectURL(a.href), 30000);
}
