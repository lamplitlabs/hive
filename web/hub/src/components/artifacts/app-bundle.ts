import { defaultTreeAdapter as tree, parse, serialize, type DefaultTreeAdapterTypes as Html } from "parse5";
import { parse as parseCss } from "postcss";
import valueParser from "postcss-value-parser";

// Allow for base64 expansion of a 100 MB archive. Charge references *before*
// inserting them: a thumbnail repeated many times can dwarf the original ZIP.
const MAX_BYTES = 150_000_000;
const encoder = new TextEncoder();
function bytes(text: string) {
  return /[^\x00-\x7f]/.test(text) ? encoder.encode(text).length : text.length;
}

function resolve(ref: string, from: string) {
  const path = ref.trim().split(/[?#]/, 1)[0];
  // Vite emits /assets/... URLs. One leading slash means the app root,
  // never the hub origin. Empty segments also reject network-path URLs (//).
  const parts = path.startsWith("/") ? [] : from.split("/").slice(0, -1);
  const error = () => new Error(`Use a relative path inside the app for “${ref.slice(0, 160)}” in ${from}.`);
  for (const segment of path.replace(/^\//, "").split("/")) {
    let name;
    try { name = decodeURIComponent(segment); } catch { throw error(); }
    if (!name || /[/:\\%?#\p{Cc}]/u.test(name)) throw error();
    if (name === "..") {
      if (!parts.pop()) throw error();
    } else if (name !== ".") parts.push(name);
  }
  return parts.join("/");
}

function svgDataUrl(svg: string) {
  const data = encoder.encode(svg);
  let url = "data:image/svg+xml;base64,";
  // Keep spreads below browser argument limits and base64 padding at the end.
  const chunk = 3 * 8192;
  for (let i = 0; i < data.length; i += chunk) {
    url += btoa(String.fromCharCode(...data.subarray(i, i + chunk)));
  }
  return url;
}

// This is a linker, not a sanitizer. The result belongs only in the existing
// opaque-origin, CSP-restricted preview/export. parse5 never loads resources.
export function bundleApp(html: string, files: Record<string, string> = {}): string {
  if (!Object.keys(files).length) return html;
  let remaining = MAX_BYTES;
  function charge(size: number) {
    if ((remaining -= size) < 0) throw new Error("The bundled app exceeds 150 MB. Reduce repeated assets.");
  }
  charge(bytes(html));

  const sizes = new Map<string, number>();
  function asset(path: string, from: string) {
    const content = files[path];
    if (!Object.hasOwn(files, path) || typeof content !== "string") {
      throw new Error(`Missing file “${path.slice(0, 160)}” referenced by ${from}.`);
    }
    if (!sizes.has(path)) sizes.set(path, bytes(content));
    charge(sizes.get(path)!);
    return content;
  }

  const images = new Map<string, string>();
  function image(ref: string, from: string) {
    if (/^data:image\//i.test(ref.trimStart()) || ref.startsWith("#")) return ref;
    const path = resolve(ref, from);
    const cached = images.get(path);
    if (cached) {
      charge(cached.length);
      return cached;
    }
    let src = asset(path, from);
    if (/\.svg$/i.test(path) && src.trimStart().startsWith("<")) {
      src = svgDataUrl(src);
      charge(src.length - sizes.get(path)!);
    }
    // Only this restricted alphabet may be substituted into CSS url().
    if (!/^data:image\/[a-z0-9.+-]+;base64,[a-z0-9+/]+={0,2}$/i.test(src)) {
      throw new Error(`Expected an image file at “${path}” in ${from}.`);
    }
    images.set(path, src);
    return src;
  }

  function stylesheet(source: string, from: string) {
    if (!/url\(|@import/i.test(source)) return source;
    const root = parseCss(source, { map: false });
    root.walkAtRules(/^import$/i, () => { throw new Error(`CSS @import in ${from} is not supported. Use a stylesheet link.`); });
    root.walkDecls(decl => {
      if (!/url\(/i.test(decl.value)) return;
      const value = valueParser(decl.value);
      value.walk(node => {
        if (node.type !== "function" || node.value.toLowerCase() !== "url") return;
        const first = node.nodes[0];
        const ref = first?.type === "string" && node.nodes.length === 1 ? first.value : valueParser.stringify(node.nodes);
        const src = image(ref, from);
        if (src !== ref) node.nodes = [{ type: "word", value: src, sourceIndex: node.sourceIndex, sourceEndIndex: node.sourceEndIndex }];
        return false;
      });
      decl.value = value.toString();
    });
    return root.toString();
  }

  const doc = parse(html);
  const deferred: Html.Element[] = [];
  let body: Html.Element | undefined;
  function visit(parent: Html.ParentNode, depth: number, template: boolean) {
    if (depth > 512) throw new Error("The app HTML is nested too deeply.");
    for (const el of parent.childNodes) {
      if (!tree.isElementNode(el)) continue;
      if (el.tagName === "body") body = el;
      const attr = (name: string) => el.attrs.find(a => a.name === name);
      const src = attr("src"), href = attr("href"), style = attr("style");
      if (style) style.value = stylesheet(style.value, "index.html");
      if (attr("srcset")) throw new Error("Use img src instead of srcset for offline images.");
      if (el.tagName === "base" && href) throw new Error("Remove the base URL and use paths relative to index.html.");
      if (el.tagName === "script" && src) {
        const path = resolve(src.value, "index.html");
        if (!/\.m?js$/i.test(path)) throw new Error(`Expected a .js or .mjs script at “${path}”.`);
        // Raw text nodes are not escaped by the HTML serializer.
        const code = asset(path, "index.html").replace(/<\/script/gi, s => "<\\" + s.slice(1));
        el.childNodes = [];
        tree.insertText(el, code);
        el.attrs = el.attrs.filter(a => a.name !== "src");
        // Inline classic scripts ignore defer. Run them in document order once
        // the body exists. Modules already defer; template contents stay inert.
        if (attr("defer") && !template && attr("type")?.value.toLowerCase() !== "module") deferred.push(el);
      } else if (el.tagName === "link" && href) {
        const rel = attr("rel")?.value.toLowerCase().split(/\s+/) ?? [];
        if (rel.includes("stylesheet")) {
          const path = resolve(href.value, "index.html");
          if (!/\.css$/i.test(path)) throw new Error(`Expected a .css stylesheet at “${path}”.`);
          const css = stylesheet(asset(path, "index.html"), path);
          el.nodeName = el.tagName = "style";
          el.attrs = el.attrs.filter(a => a.name !== "href" && a.name !== "rel");
          tree.insertText(el, css.replace(/<\/style/gi, s => "<\\" + s.slice(1)));
        } else if (rel.includes("icon") || rel.includes("apple-touch-icon")) href.value = image(href.value, "index.html");
        else throw new Error(`Unsupported offline link: ${href.value.slice(0, 160)}.`);
      } else if (el.tagName === "style") {
        for (const child of el.childNodes) {
          if (tree.isTextNode(child)) child.value = stylesheet(child.value, "index.html");
        }
      } else if (el.tagName === "img" && src) src.value = image(src.value, "index.html");
      else if (el.tagName === "image" && href) href.value = image(href.value, "index.html");
      else if (src || (el.tagName === "object" && attr("data")) || (el.tagName === "script" && href)) {
        throw new Error(`External resources on <${el.tagName}> are not supported offline.`);
      }
      if ("content" in el) visit(el.content, depth + 1, true);
      else visit(el, depth + 1, template);
    }
  }
  visit(doc, 0, false);
  for (const script of deferred) {
    if (!body) throw new Error("Deferred scripts need an HTML body.");
    tree.detachNode(script);
    tree.appendChild(body, script);
  }
  const result = serialize(doc);
  if (bytes(result) > MAX_BYTES) throw new Error("The bundled app exceeds 150 MB.");
  return result;
}
