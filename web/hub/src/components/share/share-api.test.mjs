import assert from "node:assert/strict";
import { test } from "node:test";
import { connect, destination } from "./share-api.ts";

const code = { name: "Library", source: "WP-1", mode: "code" };
const work = { name: "Finances", source: "WP-1", mode: "work" };
const list = { rooms: [], projects: [code, work], origin: "" };

test("the same identifier in Work and Code never selects the other folder", () => {
  const one = { ...work, id: "budget" };
  const two = { ...code, id: "releases" };
  assert.equal(destination({ ...list, rooms: [one, two] }, code), two);
  assert.equal(destination({ ...list, rooms: [two, one] }, work), one);
  assert.equal(destination({ ...list, rooms: [one] }, code), code);
});

test("multiple matches, no current project or an unknown project need an explicit selection", () => {
  const rooms = [{ ...work, id: "old" }, { ...work, id: "new" }];
  assert.equal(destination({ ...list, rooms }, work), undefined);
  assert.equal(destination(list), undefined);
  assert.equal(destination(list, { mode: "work", source: "" }), undefined);
  assert.equal(destination(list, { mode: "code", source: "missing" }), undefined);
});

test("a new folder uses only project metadata, never a session id or private text", () => {
  const choice = destination(list, { ...code, sessionId: "private", message: "draft" });
  assert.deepEqual(choice, code);
});

test("the owner API uses only the supplied fields, no cookies or guest credentials", async t => {
  const request = { op: "invite", name: "Morgan", room: "chat", role: "viewer" };
  const mock = t.mock.method(globalThis, "fetch", async () => Response.json({ ok: true }));
  assert.deepEqual(await connect(request), { ok: true });
  const [path, options] = mock.mock.calls[0].arguments;
  assert.equal(path, "/connect/api");
  assert.equal(options.method, "POST");
  assert.equal(options.credentials, "omit");
  assert.equal(options.redirect, "error");
  assert.deepEqual(JSON.parse(options.body), request);
  assert.deepEqual(options.headers, { "Content-Type": "application/json", "X-Hive-Connect": "1" });
});

test("connection errors remain actionable and never look like an empty folder", async t => {
  const mock = t.mock.method(globalThis, "fetch", async () => new Response("", { status: 403 }));
  await assert.rejects(connect({ op: "list" }), /owner’s machine/);
  mock.mock.mockImplementation(async () => Response.json({ error: "Choose a different name." }, { status: 400 }));
  await assert.rejects(connect({ op: "invite" }), /different name/);
  mock.mock.mockImplementation(async () => { throw new Error("offline"); });
  await assert.rejects(connect({ op: "list" }), /running and try again/);
});
