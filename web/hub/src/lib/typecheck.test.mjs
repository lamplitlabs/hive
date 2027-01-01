import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdirSync, rmSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

const hub = fileURLToPath(new URL("../..", import.meta.url));
const tsc = createRequire(import.meta.url).resolve("typescript/bin/tsc");

// `next dev` leaves generated types in .next/dev that declare names they
// never use. Under noUnusedLocals they failed `next build` in a checkout
// where the console had once run in dev, so Hive could not update itself.
test("the typecheck leaves out what next dev generated", () => {
  const dir = `${hub}.next/dev/types`;
  const name = `stale-${process.pid}.ts`;
  mkdirSync(dir, { recursive: true });
  writeFileSync(`${dir}/${name}`, "type Unused = string;\nexport {};\n");
  try {
    const files = execFileSync(process.execPath, [tsc, "--listFilesOnly"], { cwd: hub, encoding: "utf8" });
    assert.ok(!files.includes(name), `tsc reads .next/dev/types/${name}`);
  } finally {
    rmSync(`${dir}/${name}`);
  }
});
