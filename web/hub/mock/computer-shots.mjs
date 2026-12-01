#!/usr/bin/env node
// Draws the two screenshots the mock's computer-use session shows
// (mock/api/chat/chat-20261018T095000-c0de42/artifacts/shot-000N.jpg): a
// made-up browser window on a made-up sign-up page, as an agent's
// screenshot would hold it - the allowed app's window and nothing else of
// the screen. A drawing, not a photo: nothing here comes from a real screen.
//
//   node mock/computer-shots.mjs
//
// The pictures are committed; run this again only to change them. sharp is
// the one Next already installs (scripts/console-pictures.mjs uses it too).
// BUTTON is where the session's waiting approval puts its ring
// (computer.test.mjs checks the fixture's `mark` against it).
import { mkdirSync } from "node:fs";
import { createRequire } from "node:module";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

export const SHOT = { width: 1280, height: 800 };
// The "Create account" button of the drawn page, in the picture's pixels.
export const BUTTON = { x: 480, y: 520, width: 320, height: 44 };
export const SESSION = "chat-20261018T095000-c0de42";

const FONT = "Helvetica, Arial, sans-serif";
const field = (y, label, value) => `
  <text x="480" y="${y - 10}" font-family="${FONT}" font-size="13" fill="#475569">${label}</text>
  <rect x="480" y="${y}" width="320" height="40" rx="8" fill="#ffffff" stroke="${value ? "#0e7490" : "#cbd5e1"}" stroke-width="${value ? 2 : 1}"/>
  ${value ? `<text x="494" y="${y + 26}" font-family="${FONT}" font-size="15" fill="#0f172a">${value}</text>` : ""}`;

function page(filled) {
  const { width: w, height: h } = SHOT;
  return `<svg xmlns="http://www.w3.org/2000/svg" width="${w}" height="${h}" viewBox="0 0 ${w} ${h}">
  <rect width="${w}" height="${h}" fill="#0b0f14"/>
  <rect x="40" y="36" width="1200" height="728" rx="12" fill="#f8fafc"/>
  <path d="M40 48a12 12 0 0 1 12-12h1176a12 12 0 0 1 12 12v40H40z" fill="#e2e8f0"/>
  <circle cx="64" cy="62" r="6" fill="#f87171"/><circle cx="84" cy="62" r="6" fill="#fbbf24"/><circle cx="104" cy="62" r="6" fill="#4ade80"/>
  <rect x="330" y="48" width="620" height="28" rx="8" fill="#ffffff"/>
  <text x="640" y="67" text-anchor="middle" font-family="${FONT}" font-size="13" fill="#334155">localhost:5173/signup</text>
  <rect x="40" y="88" width="1200" height="56" fill="#ffffff"/>
  <rect x="40" y="143" width="1200" height="1" fill="#e2e8f0"/>
  <rect x="72" y="104" width="24" height="24" rx="6" fill="#0e7490"/>
  <text x="106" y="122" font-family="${FONT}" font-size="16" font-weight="700" fill="#0f172a">Demo App</text>
  <text x="1040" y="122" font-family="${FONT}" font-size="14" fill="#475569">Pricing</text>
  <text x="1120" y="122" font-family="${FONT}" font-size="14" fill="#475569">Sign in</text>
  <rect x="440" y="196" width="400" height="430" rx="14" fill="#ffffff" stroke="#e2e8f0"/>
  <text x="480" y="252" font-family="${FONT}" font-size="24" font-weight="700" fill="#0f172a">Create your account</text>
  <text x="480" y="280" font-family="${FONT}" font-size="14" fill="#64748b">Free for teams of up to five.</text>
  ${field(326, "Name", filled ? "Robin Example" : "")}
  ${field(406, "Email", filled ? "robin@example.test" : "")}
  <rect x="${BUTTON.x}" y="${BUTTON.y}" width="${BUTTON.width}" height="${BUTTON.height}" rx="8" fill="#0e7490"/>
  <text x="640" y="548" text-anchor="middle" font-family="${FONT}" font-size="15" font-weight="700" fill="#ffffff">Create account</text>
  <text x="640" y="598" text-anchor="middle" font-family="${FONT}" font-size="13" fill="#64748b">Already have an account? Sign in</text>
</svg>`;
}

async function main() {
  const here = dirname(fileURLToPath(import.meta.url));
  const sharp = createRequire(join(here, "..", "package.json"))("sharp");
  const out = join(here, "api", "chat", SESSION, "artifacts");
  mkdirSync(out, { recursive: true });
  for (const [name, filled] of [
    ["shot-0001.jpg", false],
    ["shot-0002.jpg", true],
  ]) {
    const file = join(out, name);
    const info = await sharp(Buffer.from(page(filled))).jpeg({ quality: 78, mozjpeg: true }).toFile(file);
    console.log(`${name}  ${info.width}x${info.height}  ${info.size} bytes`);
  }
}

if (process.argv[1] === fileURLToPath(import.meta.url)) await main();
