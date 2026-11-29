#!/usr/bin/env node
// Installs the site's locked packages before `npm test` and `npm run check`
// (the pretest and precheck scripts) when this tree has none, or has an older
// install than its lockfile: a fresh clone, a job clone whose setup installed
// web/hub alone, or a checkout after a landing that bumped a dependency.
// Without it six of the ten test files fail on a missing package
// (unified, hast-util-to-string, github-slugger ...) and say nothing about the
// site. The rule is crates/hive-hub/build.rs's for the console: `npm ci`
// when node_modules/.package-lock.json is missing or predates
// package-lock.json, otherwise nothing. It installs exactly the lockfile, never
// a new version, and prefers npm's cache to the network.
//
//   node scripts/ensure-deps.mjs            install when needed
//   node scripts/ensure-deps.mjs --dry-run  say whether it would, install nothing
//
// HIVE_SITE_SKIP_INSTALL=1 skips it (a tree whose packages are put in place
// some other way). Exit 0 when the packages are there, npm's own code when
// `npm ci` failed.
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const site = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");

/** Why the site's packages must be installed, or "" when they are current. */
export function installReason(dir) {
  const mtime = (p) => {
    try {
      return fs.statSync(p).mtimeMs;
    } catch {
      return null;
    }
  };
  const lock = mtime(path.join(dir, "package-lock.json"));
  const installed = mtime(path.join(dir, "node_modules", ".package-lock.json"));
  if (lock === null) return "";
  if (installed === null) return "node_modules is missing";
  if (installed < lock) return "node_modules is older than package-lock.json";
  return "";
}

const main = process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url);
if (main) {
  const why = process.env.HIVE_SITE_SKIP_INSTALL === "1" ? "" : installReason(site);
  if (process.argv.includes("--dry-run")) {
    console.log(why ? `would run npm ci: ${why}` : "packages are current");
    process.exit(0);
  }
  if (why) {
    console.error(`ensure-deps: ${why}; running npm ci in ${site}`);
    // npm sets npm_execpath to its own CLI when it runs this script, so the
    // same npm installs; run by hand, the npm on PATH does.
    const cli = process.env.npm_execpath;
    const [cmd, args] = cli
      ? [process.execPath, [cli]]
      : [process.platform === "win32" ? "npm.cmd" : "npm", []];
    const r = spawnSync(cmd, [...args, "ci", "--no-audit", "--no-fund", "--prefer-offline"], {
      cwd: site,
      stdio: ["ignore", "inherit", "inherit"],
      env: { ...process.env, NEXT_TELEMETRY_DISABLED: "1" },
      shell: process.platform === "win32" && !cli,
    });
    if (r.error) {
      console.error(`ensure-deps: could not run npm: ${r.error.message}`);
      process.exit(1);
    }
    process.exit(r.status ?? 1);
  }
}
