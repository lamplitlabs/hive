// The pinning the console's pictures are taken with (mock/pin.mjs).
import assert from "node:assert/strict";
import { test } from "node:test";
import { FIXTURE_NOW, HOST, OWNER, pinFixture, pinTime } from "./pin.mjs";

const now = Date.parse(FIXTURE_NOW);

test("a time before the clock stays as it is", () => {
  assert.equal(pinTime("2026-09-01T10:00:00Z"), "2026-09-01T10:00:00Z");
  assert.equal(pinTime("not a time"), "not a time");
  assert.equal(pinTime(42), 42);
});

test("a time after the clock is brought back before it, unless it names a time to come", () => {
  const stray = pinTime("2026-11-20T10:00:00Z", "updated_at", "settings.json");
  assert.ok(Date.parse(stray) < now, stray);
  assert.equal(pinTime("2026-11-20T10:00:00Z", "expires_at", "harness.json"), "2026-11-20T10:00:00Z");
});

test("the late sessions keep their order and their spacing", () => {
  const a = Date.parse(pinTime("2026-10-18T09:15:00Z", "updated_at", "chat.json"));
  const b = Date.parse(pinTime("2026-10-18T10:12:40Z", "updated_at", "chat/x.json"));
  assert.ok(a < b && b < now);
  assert.equal(b - a, Date.parse("2026-10-18T10:12:40Z") - Date.parse("2026-10-18T09:15:00Z"));
  assert.equal(now - b, 5 * 60_000);
});

test("the owner, the runner and the provider are pinned", () => {
  assert.deepEqual(pinFixture("org.json", { owner_name: "", host: "x" }), { owner_name: OWNER, host: HOST });
  const runner = pinFixture("runner.json", { daemon: { state: "dead" }, hold: "paused", capacity: "full" });
  assert.equal(runner.daemon.state, "alive");
  assert.equal(runner.hold, "");
  const harness = pinFixture("harness.json", { provider: { login: { logged_in: false, expires_at: null, detail: "expired" } } });
  assert.equal(harness.provider.login.logged_in, true);
  assert.ok(Date.parse(harness.provider.login.expires_at) > now);
  assert.deepEqual(pinFixture("update.json", { running: "1.2.0", latest: "1.3.0", newer: true, notice: "x" }), {
    running: "1.2.0",
    latest: "1.2.0",
    newer: false,
    notice: "",
  });
});

test("a fresh machine keeps the clock and the owner, and its runner, service and provider as they are", () => {
  const fresh = { fresh: true };
  assert.deepEqual(pinFixture("org.json", { owner_name: "", host: "x" }, fresh), { owner_name: OWNER, host: HOST });
  const runner = { daemon: { state: "never started", text: "never started" }, hold: "waits for a login", capacity: "0 slots" };
  assert.deepEqual(pinFixture("runner.json", structuredClone(runner), fresh), runner);
  const service = { service: { installed: false, units: [{ name: "daemon", present: false, loaded: false }] }, hub_is_service: false };
  assert.deepEqual(pinFixture("service.json", structuredClone(service), fresh), service);
  const harness = pinFixture("harness.json", { provider: { login: { logged_in: false, expires_at: null, detail: "expired" } } }, fresh);
  assert.equal(harness.provider.login.logged_in, false);
  // The release notice is no part of a first run either.
  assert.equal(pinFixture("update.json", { running: "1.2.0", latest: "1.3.0", newer: true, notice: "x" }, fresh).newer, false);
});

test("a tool whose sign-in expired is left out of the pictures", () => {
  const servers = [{ name: "github" }, { name: "github-remote", sign_in: { state: "none" } }, { name: "stripe", sign_in: { state: "expired" } }];
  assert.deepEqual(pinFixture("mcp.json", { servers }).servers.map((s) => s.name), ["github", "github-remote"]);
});

test("pinning is the same every time", () => {
  const data = { at: "2026-11-01T00:00:00Z", list: [{ updated_at: "2026-10-18T10:00:00Z" }] };
  assert.deepEqual(pinFixture("chat.json", data), pinFixture("chat.json", structuredClone(data)));
});
