import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { readFile } from "node:fs/promises";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import test from "node:test";

import { accessDecided, answerAccess, keptName, remoteAccess } from "./access.mjs";

// The access card (crates/hive-hub/src/chat.rs, POST chat/<id>/access): a
// session's agent asks for a folder macOS keeps from it, or for 1Password.
// The mock keeps one session waiting on each, so both cards can be looked
// at offline, and answers the route the way the hub does: "open" and a
// "check" that still finds the folder refused leave the card, every other
// answer ends it and stays in the transcript.
const here = dirname(fileURLToPath(import.meta.url));
const FOLDER = "chat-20261018T104500-acce55";
const KEY = "chat-20261018T105000-0b1d55";
const OTHER = "chat-20261018T101000-d4e5f6";

async function withMock(fn, extra = {}) {
  const port = 20000 + Math.floor(Math.random() * 20000);
  const child = spawn(process.execPath, [join(here, "server.mjs")], {
    env: { ...process.env, HIVE_HUB_PORT: String(port), MOCK_DELAY_MS: "0", MOCK_JOIN: "off", MOCK_ACCESS: "", MOCK_COMPUTER: "", MOCK_UPLOAD: "", ...extra },
    stdio: ["ignore", "pipe", "pipe"],
  });
  try {
    await new Promise((ok, no) => {
      const t = setTimeout(() => no(new Error("the mock did not start")), 10000);
      child.stdout.on("data", (b) => {
        if (String(b).includes("mock hub on")) {
          clearTimeout(t);
          ok();
        }
      });
      child.on("exit", (code) => no(new Error("the mock exited " + code)));
    });
    await fn("http://127.0.0.1:" + port + "/api/v1/");
  } finally {
    child.kill();
  }
}
const post = (url, body) => fetch(url, { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify(body) });
const upload = (api, id, name, bytes = "x") => fetch(api + "chat/" + id + "/upload?name=" + encodeURIComponent(name), { method: "POST", body: bytes });
const detail = async (api, id) => (await fetch(api + "chat/" + id)).json();

test("the fixtures hold a folder ask and a 1Password ask, as the contract shapes them", async () => {
  const folder = JSON.parse(await readFile(join(here, "api", "chat", FOLDER + ".json"), "utf8"));
  assert.deepEqual(folder.live.pending, {
    kind: "access",
    id: 2,
    what: "folder",
    path: "~/Downloads",
    label: "Downloads",
    why: "To find the invoice you downloaded this morning, check it and upload it.",
    opens: "folder",
    program: "hive",
  });
  const key = JSON.parse(await readFile(join(here, "api", "chat", KEY + ".json"), "utf8"));
  assert.deepEqual(key.live.pending, {
    kind: "access",
    id: 2,
    what: "1password",
    label: "1Password",
    why: "To sign in to the registry with the token kept in 1Password.",
  });
  // Both are in the list, waiting, with the same card.
  const list = JSON.parse(await readFile(join(here, "api", "chat.json"), "utf8")).conversations;
  for (const d of [folder, key]) {
    const row = list.find((c) => c.id === d.conversation.id);
    assert.ok(row, d.conversation.id + " is listed");
    assert.equal(row.status, "waiting");
    assert.deepEqual(row.live.pending, d.live.pending);
  }
});

test("an answer fits the card it is for, or is refused", () => {
  const folder = { kind: "access", id: 2, what: "folder", path: "~/Downloads", label: "Downloads" };
  const key = { kind: "access", id: 2, what: "1password", label: "1Password" };
  const status = (pending, body, memo = { opened: false, uploads: [] }) => answerAccess(pending, body, memo).refuse?.status;
  assert.equal(status(folder, { id: 2, decision: "always" }), 400, "not a decision");
  assert.equal(status(folder, { id: 2 }), 400, "a decision is required");
  assert.equal(status(folder, { id: 2, decision: "files", files: "a.pdf" }), 400, "files is a list");
  assert.equal(status(folder, { id: 2, decision: "files", files: [1] }), 400, "of names");
  // The hub's own words, so the card shows the same refusal against either.
  const said = (pending, body) => answerAccess(pending, body, { opened: false, uploads: [] }).refuse;
  assert.deepEqual(said(folder, { id: 2, decision: "allow" }), { status: 400, error: 'Invalid decision: "allow"', why: "a folder card takes files, open, check or deny.", fix: "send one of those." });
  assert.equal(said(key, { id: 2, decision: "open" }).why, "a 1Password card takes allow or deny.");
  assert.equal(said(folder, { id: 3, decision: "deny" }).error, "That card was already answered");
  assert.equal(said(null, { id: 2, decision: "deny" }).error, "No access card waits in this session");
  assert.equal(said(folder, { id: 2, decision: "files", files: ["a.pdf"] }).error, 'Invalid files: no file named "a.pdf" in this session');
  assert.equal(said(folder, { id: 2, decision: "files" }).error, "Invalid files: 0 named");
  // Through the team's address the refusal comes before the body is read.
  assert.equal(status({ ...folder, local_only: true }, { decision: "nonsense" }), 403);
  assert.equal(status(folder, { decision: "deny" }), 400, "the card's id is required");
  assert.equal(status(folder, { id: "two", decision: "deny" }), 400);
  assert.equal(status(null, { id: 2, decision: "deny" }), 409, "nothing waits");
  assert.equal(status({ kind: "approval", id: 2, tool: "bash" }, { id: 2, decision: "deny" }), 409, "another kind of card waits");
  assert.equal(status(folder, { id: 3, decision: "deny" }), 409, "another card waits by now");
  assert.equal(status(folder, { id: 2, decision: "allow" }), 400, "allow is 1Password's");
  for (const decision of ["files", "open", "check"]) assert.equal(status(key, { id: 2, decision }), 400, decision + " is a folder's");
  assert.equal(status(folder, { id: 2, decision: "files" }), 400, "files names what was uploaded");
  assert.equal(status(folder, { id: 2, decision: "files", files: ["a.pdf"] }), 400, "and only that");
  assert.equal(status(folder, { id: 2, decision: "files", files: Array.from({ length: 13 }, (_, i) => "f" + i) }, { uploads: Array.from({ length: 13 }, (_, i) => "f" + i) }), 400, "twelve at most");
  assert.equal(status({ ...folder, local_only: true }, { id: 2, decision: "deny" }), 403, "not through the team's address");

  assert.deepEqual(answerAccess(folder, { id: 2, decision: "files", files: ["a.pdf", "b.pdf"] }, { uploads: ["a.pdf", "b.pdf"] }), {
    answered: { decision: "allow", how: "files", files: 2, reason: "" },
  });
  assert.deepEqual(answerAccess(key, { id: "2", decision: "allow" }, {}), { answered: { decision: "allow", how: "session", reason: "" } });
  assert.deepEqual(answerAccess(key, { id: 2, decision: "deny", reason: " Later. " }, {}), { answered: { decision: "deny", how: "", reason: "Later." } });
  // The owner's whole reason reaches the agent, on one line.
  assert.equal(answerAccess(key, { id: 2, decision: "deny", reason: " that is\nprivate " }, {}).answered.reason, "that is private");
  // A file named twice is handed over once.
  assert.equal(answerAccess(folder, { id: 2, decision: "files", files: ["a.pdf", "a.pdf", "b.txt"] }, { uploads: ["a.pdf", "b.txt"] }).answered.files, 2);

  // "check" finds the folder readable only after "open" was pressed.
  const memo = { opened: false, uploads: [] };
  assert.deepEqual(answerAccess(folder, { id: 2, decision: "check" }, memo), { keep: { granted: false } });
  assert.deepEqual(answerAccess(folder, { id: 2, decision: "open" }, memo), { keep: { opened: true } });
  assert.equal(memo.opened, true);
  assert.deepEqual(answerAccess(folder, { id: 2, decision: "check" }, memo, { blocked: true }), { keep: { granted: false } }, "MOCK_ACCESS=blocked");
  // System Settings did not open: said, and the owner can still flip the switch by hand.
  const byHand = { opened: false, uploads: [] };
  assert.deepEqual(answerAccess(folder, { id: 2, decision: "open" }, byHand, { unopened: true }), { keep: { opened: false } }, "MOCK_ACCESS=unopened");
  assert.equal(answerAccess(folder, { id: 2, decision: "check" }, byHand).also.granted, true);
  assert.deepEqual(answerAccess(folder, { id: 2, decision: "check" }, memo), { answered: { decision: "allow", how: "folder", reason: "" }, also: { granted: true } });

  // The transcript row of the contract: the path or "1Password", and the extra.
  assert.deepEqual(accessDecided(folder, { decision: "allow", how: "files", files: 2, reason: "" }, "T").row, { tool: "access", what: "folder", decision: "allow", how: "files", files: 2, reason: "" });
  assert.equal(accessDecided(folder, { decision: "deny", how: "", reason: "" }, "T").summary, "~/Downloads");
  assert.equal(accessDecided(key, { decision: "allow", how: "session", reason: "" }, "T").summary, "1Password");

  assert.equal(keptName([], "invoice.pdf"), "invoice.pdf");
  assert.equal(keptName(["invoice.pdf"], "invoice.pdf"), "invoice-2.pdf");
  assert.equal(keptName(["notes", "notes-2"], "notes"), "notes-3");
  // Whole, and marked: the hub takes nothing off the card (chat.rs live_json).
  assert.deepEqual(remoteAccess({ ...folder, opens: "folder", why: "w" }), { ...folder, opens: "folder", why: "w", local_only: true });
  const bash = { kind: "approval", id: 1, tool: "bash" };
  assert.equal(remoteAccess(bash), bash);
});

test("files handed over answer the card and stay in the transcript", async () => {
  await withMock(async (api) => {
    const before = await detail(api, FOLDER);
    assert.equal(before.live.pending.kind, "access");
    const card = before.live.pending.id;
    assert.equal((await post(api + "chat/chat-nope/access", { id: card, decision: "deny" })).status, 404);
    assert.equal((await post(api + "chat/" + OTHER + "/access", { id: 3, decision: "deny" })).status, 409, "a question waits there, not an access card");
    assert.equal((await post(api + "chat/" + FOLDER + "/access", { id: card + 1, decision: "deny" })).status, 409);
    assert.equal((await post(api + "chat/" + FOLDER + "/access", { id: card, decision: "allow" })).status, 400);
    assert.equal((await post(api + "chat/" + FOLDER + "/access", { id: card, decision: "files", files: ["invoice.pdf"] })).status, 400, "not uploaded yet");

    assert.equal((await upload(api, FOLDER, "invoice.pdf", "")).status, 413, "an empty file is refused");
    assert.equal((await upload(api, "chat-nope", "invoice.pdf")).status, 404);
    const first = await upload(api, FOLDER, "invoice.pdf", "%PDF-1.7");
    assert.equal(first.status, 201);
    assert.deepEqual((await first.json()).attachment.name, "invoice.pdf");
    const second = await (await upload(api, FOLDER, "invoice.pdf", "%PDF-1.7 again")).json();
    assert.equal(second.attachment.name, "invoice-2.pdf", "a taken name is numbered");
    assert.equal(second.attachment.size, 14);

    const r = await post(api + "chat/" + FOLDER + "/access", { id: card, decision: "files", files: ["invoice.pdf", "invoice-2.pdf"] });
    assert.equal(r.status, 200);
    const said = await r.json();
    assert.equal(said.conversation.status, "idle");
    assert.equal(said.conversation.live.pending, null, "the card is gone");
    assert.equal("granted" in said || "opened" in said, false);

    const after = await detail(api, FOLDER);
    assert.equal(after.live.pending, null);
    const row = after.messages.at(-1);
    assert.deepEqual([row.role, row.content, row.extra], ["approval", "~/Downloads", { tool: "access", what: "folder", decision: "allow", how: "files", files: 2, reason: "" }]);
    assert.equal((await post(api + "chat/" + FOLDER + "/access", { id: card, decision: "deny" })).status, 409, "nothing waits any more");
  });
});

test("open keeps the card, and check answers it once the folder can be read", async () => {
  await withMock(async (api) => {
    const card = (await detail(api, FOLDER)).live.pending.id;
    const early = await (await post(api + "chat/" + FOLDER + "/access", { id: card, decision: "check" })).json();
    assert.equal(early.granted, false, "nothing was switched on yet");
    assert.equal(early.conversation.live.pending.id, card, "the card stays");

    const opened = await (await post(api + "chat/" + FOLDER + "/access", { id: card, decision: "open" })).json();
    assert.equal(opened.opened, true);
    assert.equal(opened.conversation.status, "waiting");
    assert.equal(opened.conversation.live.pending.id, card, "the card stays");

    const checked = await (await post(api + "chat/" + FOLDER + "/access", { id: card, decision: "check" })).json();
    assert.equal(checked.granted, true);
    assert.equal(checked.conversation.live.pending, null, "the card is answered");
    const row = (await detail(api, FOLDER)).messages.at(-1);
    assert.deepEqual([row.role, row.content, row.extra], ["approval", "~/Downloads", { tool: "access", what: "folder", decision: "allow", how: "folder", reason: "" }]);
  });
});

test("MOCK_ACCESS=blocked: macOS still refuses the folder, and the card stays", async () => {
  await withMock(
    async (api) => {
      const card = (await detail(api, FOLDER)).live.pending.id;
      assert.equal((await (await post(api + "chat/" + FOLDER + "/access", { id: card, decision: "open" })).json()).opened, true);
      for (let i = 0; i < 2; i++) {
        const checked = await (await post(api + "chat/" + FOLDER + "/access", { id: card, decision: "check" })).json();
        assert.equal(checked.granted, false);
        assert.equal(checked.conversation.live.pending.id, card);
      }
      assert.equal((await detail(api, FOLDER)).live.pending.id, card);
    },
    { MOCK_ACCESS: "blocked" },
  );
});

test("1Password is allowed for the session, and a no keeps its reason", async () => {
  await withMock(async (api) => {
    const card = (await detail(api, KEY)).live.pending.id;
    for (const decision of ["files", "open", "check"])
      assert.equal((await post(api + "chat/" + KEY + "/access", { id: card, decision })).status, 400, decision);
    const said = await (await post(api + "chat/" + KEY + "/access", { id: card, decision: "allow" })).json();
    assert.equal(said.conversation.live.pending, null);
    const row = (await detail(api, KEY)).messages.at(-1);
    assert.deepEqual([row.role, row.content, row.extra], ["approval", "1Password", { tool: "access", what: "1password", decision: "allow", how: "session", reason: "" }]);

    const folder = (await detail(api, FOLDER)).live.pending.id;
    const no = await post(api + "chat/" + FOLDER + "/access", { id: folder, decision: "deny", reason: "It is on the Desktop." });
    assert.equal(no.status, 200);
    const denied = (await detail(api, FOLDER)).messages.at(-1);
    assert.deepEqual([denied.role, denied.content, denied.extra], ["approval", "~/Downloads", { tool: "access", what: "folder", decision: "deny", how: "", reason: "It is on the Desktop." }]);
  });
});

test("through the team's address the card is whole, marked, and takes no answer", async () => {
  await withMock(
    async (api) => {
      const far = (await detail(api, FOLDER)).live.pending;
      assert.deepEqual(far, {
        kind: "access",
        id: 2,
        what: "folder",
        path: "~/Downloads",
        label: "Downloads",
        why: "To find the invoice you downloaded this morning, check it and upload it.",
        opens: "folder",
        program: "hive",
        local_only: true,
      });
      assert.equal((await post(api + "chat/" + FOLDER + "/access", { id: far.id, decision: "deny" })).status, 403);
      assert.equal((await detail(api, FOLDER)).live.pending.id, far.id, "the card still waits");
    },
    { MOCK_COMPUTER: "remote" },
  );
});
