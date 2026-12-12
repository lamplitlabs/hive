import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import test from "node:test";

// Here or away in the mock, as the hub answers it (crates/hive-hub read.rs:
// org.owner_presence is the owner.presence setting, read on every answer).
// The sidebar's Here / Away switch writes the setting and reads the org
// answer back; a mock that kept answering the fixture's "away" flipped the
// switch straight back, so the switch could not be tried offline.
const here = dirname(fileURLToPath(import.meta.url));

async function withMock(fn) {
  const port = 20000 + Math.floor(Math.random() * 20000);
  const child = spawn(process.execPath, [join(here, "server.mjs")], {
    env: { ...process.env, HIVE_HUB_PORT: String(port), MOCK_DELAY_MS: "0", MOCK_JOIN: "off" },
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
const get = async (url) => (await fetch(url)).json();
const set = (api, value) =>
  fetch(api + "settings", { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ name: "owner.presence", value }) });

test("the org answer says here or away as the owner.presence setting says now", async () => {
  await withMock(async (api) => {
    const row = async () => (await get(api + "settings")).settings.find((s) => s.name === "owner.presence");
    const seeded = (await row()).value;
    assert.equal((await get(api + "org")).owner_presence, seeded, "the fixtures agree to begin with");
    for (const value of ["present", "away", "present"]) {
      assert.equal((await set(api, value)).status, 200);
      assert.equal((await row()).value, value);
      assert.equal((await get(api + "org")).owner_presence, value, "the switch reads back what it wrote");
    }
    assert.equal((await set(api, "gone")).status, 400, "only present or away");
    assert.equal((await get(api + "org")).owner_presence, "present");
  });
});
