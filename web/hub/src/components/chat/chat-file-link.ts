import type { ChatArtifact, WorkFiles } from "@/lib/api";

// Link only the files the session already offers in its Files panel. Don't
// guess by basename: a similarly named file could be a different document.
export function chatFileLink(
  url: string,
  id: string,
  artifacts: ChatArtifact[],
  files: WorkFiles | null,
): { artifact: string } | { path: string } | undefined {
  // Decode exactly once, before comparing to the names on disk. Do not let
  // URL normalization silently erase a parent segment or a remote host.
  const match = /^file:\/\/(?:localhost)?(\/[^?#]*)(?:[?#].*)?$/i.exec(url);
  if (!match || /%2f|%5c/i.test(match[1])) return;
  let path: string;
  try {
    path = decodeURIComponent(match[1]);
  } catch {
    return;
  }
  const parts = path.slice(1).split("/");
  if (parts.some((p) => !p || p === "." || p === ".." || /[\\\0]/.test(p))) return;
  const name = parts.at(-1)!;
  if (path.endsWith(`/work/chat/${id}/artifacts/${name}`) && artifacts.some((a) => a.name === name)) {
    return { artifact: name };
  }
  if (!files?.folder || files.missing) return;
  const folder = files.folder.replaceAll("\\", "/").replace(/\/$/, "");
  const prefix = (/^[a-z]:/i.test(folder) ? "/" : "") + folder + "/";
  if (!path.startsWith(prefix)) return;
  const rel = path.slice(prefix.length);
  if (files.changed.some((f) => f.path === rel && f.state !== "removed")) return { path: rel };
}
