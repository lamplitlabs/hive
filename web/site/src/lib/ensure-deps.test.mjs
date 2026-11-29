// `npm test` and `npm run check` install the site's locked packages first
// when the tree has none or an install older than its lockfile, and leave a
// current install alone (scripts/ensure-deps.mjs), so a fresh clone or a job
// clone runs the site's tests instead of failing on a missing package.
import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";

const { installReason } = await import("../../scripts/ensure-deps.mjs");

function tree(t) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "site-deps-"));
  t.after(() => fs.rmSync(dir, { recursive: true, force: true }));
  return dir;
}

function stamp(file, seconds) {
  fs.mkdirSync(path.dirname(file), { recursive: true });
  fs.writeFileSync(file, "{}");
  fs.utimesSync(file, seconds, seconds);
}

test("a tree with a lockfile and no node_modules is installed", (t) => {
  const dir = tree(t);
  stamp(path.join(dir, "package-lock.json"), 1000);
  assert.equal(installReason(dir), "node_modules is missing");
});

test("an install older than the lockfile is installed again", (t) => {
  const dir = tree(t);
  stamp(path.join(dir, "node_modules", ".package-lock.json"), 1000);
  stamp(path.join(dir, "package-lock.json"), 2000);
  assert.equal(installReason(dir), "node_modules is older than package-lock.json");
});

test("an install as new as the lockfile is left alone", (t) => {
  const dir = tree(t);
  stamp(path.join(dir, "package-lock.json"), 1000);
  stamp(path.join(dir, "node_modules", ".package-lock.json"), 2000);
  assert.equal(installReason(dir), "");
});

test("a tree without a lockfile installs nothing", (t) => {
  assert.equal(installReason(tree(t)), "");
});

test("the site's own scripts run the install before its tests and its check", () => {
  const site = path.resolve(import.meta.dirname, "../..");
  const pkg = JSON.parse(fs.readFileSync(path.join(site, "package.json"), "utf8"));
  assert.equal(pkg.scripts.pretest, "node scripts/ensure-deps.mjs");
  assert.equal(pkg.scripts.precheck, "node scripts/ensure-deps.mjs");
});
