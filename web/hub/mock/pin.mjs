// The fixtures the console's pictures are taken from (scripts/console-pictures.mjs):
// a copy of api/ with five things pinned, so a picture says what the docs say and
// two runs of the script write the same pictures.
//
// 1. The clock. The fixtures were generated at FIXTURE_NOW; the browser and the
//    mock both read that instant, so "10 days ago" stays ten days. Times written
//    after it (the sessions of 2026-10-18, a settings change, a passkey, a goal
//    proposal) are brought back before it, keeping their order within a session.
// 2. The owner: a made-up name and a machine named after it.
// 3. The runner is on: a fresh heartbeat, a loaded service, nothing held.
// 4. A model provider is connected: the sign-in renews after the clock, not before.
// 5. No tool's sign-in has expired: the one that has is there to try, not to show.
//
// A picture of a machine Hive was just installed on (`fresh`) keeps 1, 2 and 5 and
// leaves 3 and 4 as the fixtures have them: no runner yet, no service, and the
// mock's MOCK_FRESH signs the provider out.

export const FIXTURE_NOW = "2026-09-11T09:00:00Z";
export const OWNER = "Alex";
export const HOST = "Alex's Mac";

const ISO = /^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(\.\d+)?Z$/;
// The latest time the late sessions were written at, and how long before the
// clock it lands: the newest session was touched five minutes ago.
const LATE_END = "2026-10-18T10:12:40Z";
const LATE_GAP_MS = 5 * 60_000;
// A time after the clock that is no session's (a setting, a passkey, a proposal) reads as an hour ago.
const STRAY_AGO_MS = 60 * 60_000;
// Keys that name a time to come: they stay after the clock.
const FUTURE_KEY = /expires|renews|next_|due|until|deadline/i;

const at = (ms) => new Date(ms).toISOString().replace(/\.000Z$/, "Z");

/** One time of the fixtures, as the pinned clock should read it. */
export function pinTime(value, key = "", file = "") {
  if (typeof value !== "string" || !ISO.test(value)) return value;
  const t = Date.parse(value);
  const now = Date.parse(FIXTURE_NOW);
  if (t <= now || FUTURE_KEY.test(key)) return value;
  const shifted = t - (Date.parse(LATE_END) + LATE_GAP_MS - now);
  // A session of the late batch keeps its own spacing; anything else after the clock is an hour old.
  if (/^chat(\.json$|\/)/.test(file) && shifted <= now && shifted > now - 7 * 86_400_000) return at(shifted);
  return at(now - STRAY_AGO_MS);
}

function walk(v, file, key = "") {
  if (Array.isArray(v)) return v.map((x) => walk(x, file, key));
  if (v && typeof v === "object") return Object.fromEntries(Object.entries(v).map(([k, x]) => [k, walk(x, file, k)]));
  return pinTime(v, key, file);
}

/**
 * One fixture file, pinned. `file` is its path under api/ with forward slashes;
 * `data` its parsed JSON. Returns the JSON to write in its place. With `fresh`
 * the runner, the service and the provider stay as the fixture has them.
 */
export function pinFixture(file, data, { fresh = false } = {}) {
  let d = walk(data, file);
  if (file === "org.json") d = { ...d, owner_name: OWNER, host: HOST };
  if (file === "settings.json" && Array.isArray(d.settings))
    d = { ...d, settings: d.settings.map((s) => (s.name === "owner.name" ? { ...s, value: OWNER } : s)) };
  if (file === "runner.json" && !fresh) {
    d = {
      ...d,
      // A runner whose loop wrote its heartbeat a minute before the clock.
      daemon: { state: "alive", text: "alive", pid: 4242, at: at(Date.parse(FIXTURE_NOW) - 60_000), interval: 60, loops: 1440, passes: 96 },
      hold: "",
      capacity: "",
    };
  }
  if (file === "service.json" && d.service && !fresh) {
    d = { ...d, service: { ...d.service, installed: true, units: d.service.units.map((u) => ({ ...u, present: true, loaded: true })) }, hub_is_service: true };
  }
  if (file === "harness.json" && d.provider?.login && !fresh) {
    // Connected, and renewing a day after the clock.
    d = { ...d, provider: { ...d.provider, login: { ...d.provider.login, logged_in: true, expires_at: at(Date.parse(FIXTURE_NOW) + 86_400_000), detail: "" } } };
  }
  if (file === "mcp.json" && Array.isArray(d.servers)) d = { ...d, servers: d.servers.filter((s) => s.sign_in?.state !== "expired") };
  if (file === "update.json") d = { ...d, newer: false, latest: d.running, notice: "" };
  return d;
}
