// The MCP registry as the mock hub answers for it (GET mcp-registry,
// GET mcp-registry?q=, GET mcp-registry/entry?name=), from
// api/mcp-registry.json: about 45 real entries of
// registry.modelcontextprotocol.io in the hub's Entry shape, the maker's
// own server first. The real hub keeps its own copy of the registry on
// this computer (a nightly index, fetched at most once a day from
// github.com) and searches that; this filters the saved entries by the
// typed words so the wizard has believable answers for slack, github,
// stripe, notion, postgres, mongodb and grafana. No I/O here, so
// mcp-registry.test.mjs can drive it.

export const REGISTRY_MIN = 2;
export const REGISTRY_CAP = 20;
// How long the mock takes over the first search of a computer that has no
// copy yet (MOCK_REGISTRY_COPY=none): the download, once.
export const REGISTRY_DOWNLOAD_MS = 1500;

// Where one word matches: 2 = the server's own name or its title, 1 = the
// publisher's part of the name, 0 = nowhere. "io.github." is the registry's
// prefix for a GitHub account and is no match for "github" by itself.
export function registryScore(entry, needle) {
  const [space = "", server = ""] = String(entry.name).toLowerCase().split("/");
  if (server.includes(needle) || String(entry.title).toLowerCase().includes(needle)) return 2;
  return space.replace(/^io\.github\./, "").includes(needle) ? 1 : 0;
}

// Several words: every word must match; the weakest match is the entry's.
export function registryMatch(entry, words) {
  let least = 2;
  for (const word of words) {
    const score = registryScore(entry, word);
    if (!score) return 0;
    least = Math.min(least, score);
  }
  return words.length ? least : 0;
}

// The copy as the hub describes it. `mode` "stale": a newer one could not
// be fetched, the old one is used.
export function registryCopy(fixture, mode = "") {
  const copy = structuredClone(fixture.copy);
  if (mode === "stale") {
    copy.stale = true;
    copy.note = "github.com could not be reached.";
  }
  return copy;
}

const NO_COPY = {
  error: "Hive's copy of the MCP registry could not be downloaded",
  why: "github.com could not be reached: the connection timed out after 10 seconds. There is no earlier copy on this computer.",
  fix: "Try again in a moment, or start blank and fill the tool in by hand.",
};

// GET mcp-registry (no q) -> { status, body }: what the hub knows of its
// copy without asking anyone. `mode` is the lookup's state: "off" (the
// owner set mcp.registry to off), "down" (no copy here and none can be
// downloaded), "stale", else on. `have`: a copy is on this computer.
export function registryStatus(fixture, mode = "", have = true) {
  return { status: 200, body: { off: mode === "off", registry: fixture.registry, copy: have && mode !== "down" ? registryCopy(fixture, mode) : null } };
}

// GET mcp-registry?q=WORDS -> { status, body }: the matches in the copy.
export function registrySearch(fixture, q, mode = "") {
  const query = String(q ?? "")
    .trim()
    .replace(/\s+/g, " ");
  if (query.length < REGISTRY_MIN)
    return { status: 400, body: { error: "Search words too short", why: "q has " + query.length + " characters", fix: "Type " + REGISTRY_MIN + " characters or more." } };
  if (mode === "off") return { status: 200, body: { query, registry: fixture.registry, off: true, copy: null, results: [], more: false } };
  if (mode === "down") return { status: 502, body: { ...NO_COPY } };
  const needle = query.toLowerCase();
  const words = needle.split(" ");
  const hits = fixture.entries
    .map((entry, at) => ({ entry, at, score: registryMatch(entry, words) }))
    .filter((x) => x.score > 0)
    .sort((a, b) => b.score - a.score || a.at - b.at)
    .map((x) => x.entry);
  return {
    status: 200,
    body: { query, registry: fixture.registry, off: false, copy: registryCopy(fixture, mode), results: hits.slice(0, REGISTRY_CAP), more: hits.length > REGISTRY_CAP || (fixture.more ?? []).includes(needle) },
  };
}

// GET mcp-registry/entry?name=NAME -> { status, body }: the entry again
// (from the copy), and what the server itself said about signing in. Only
// a web address whose entry names no way to sign in is asked; the answers
// of those that were are saved in `picked`, as the hub gave them (the
// entry with its sign-in settled, and the probe). Any other entry is
// answered as it is listed, not asked.
export function registryEntry(fixture, name, mode = "") {
  const found = fixture.entries.find((e) => e.name === name);
  if (mode === "off")
    return { status: 400, body: { error: "The registry lookup is off", why: "mcp.registry is off", fix: "hive settings set mcp.registry on, or start blank." } };
  if (mode === "down") return { status: 502, body: { ...NO_COPY } };
  if (!found)
    return { status: 404, body: { error: "No registry entry " + String(name ?? ""), why: "Hive's copy of " + new URL(fixture.registry).host + " lists no server under that name.", fix: "Search again and pick one of the results." } };
  const picked = (fixture.picked ?? {})[name];
  return { status: 200, body: structuredClone(picked ?? { entry: found, probe: "" }) };
}
