import assert from "node:assert/strict";
import { test } from "node:test";
import {
  ACCESS_FILES_MAX,
  ACCESS_FILE_LIMIT,
  accessRow,
  accessWords,
  canAnswerAccess,
  copyFailed,
  copying,
  isOnePassword,
  megabytes,
  notOpened,
  openBody,
  pickedRefusal,
  placeName,
  placePath,
  programOf,
  stillRefused,
} from "./access-state.ts";

const downloads = { kind: "access", id: 2, what: "folder", path: "~/Downloads", label: "Downloads", why: "To find the invoice you downloaded this morning.", opens: "folder" };
const onePassword = { kind: "access", id: 3, what: "1password", label: "1Password", why: "To sign in to the registry with the token kept in 1Password." };
const MB = 1024 * 1024;

test("a folder card asks in the owner's words and gives the agent's reason", () => {
  const w = accessWords(downloads);
  assert.equal(w.lead, "macOS keeps this folder from the agent. May it read it?");
  assert.equal(w.name, "Your Downloads folder");
  assert.equal(w.path, "", "the name already says where it is");
  assert.equal(w.why, downloads.why);
  assert.equal(w.about, "");
  assert.equal(w.elsewhere, null);
  assert.equal(w.group, "The agent asks for access to a folder");
});

test("a file or a folder inside is named with the folder it is in", () => {
  assert.equal(placeName({ ...downloads, path: "~/Downloads/invoice.pdf" }), "invoice.pdf in your Downloads folder");
  assert.equal(placePath({ ...downloads, path: "~/Downloads/invoice.pdf" }), "");
  assert.equal(placeName({ ...downloads, path: "~/Downloads/" }), "Your Downloads folder");
  // Deeper than one step the path is shown too, since the name leaves the middle out.
  assert.equal(placeName({ ...downloads, path: "~/Downloads/2026/taxes/invoice.pdf" }), "invoice.pdf in your Downloads folder");
  assert.equal(placePath({ ...downloads, path: "~/Downloads/2026/taxes/invoice.pdf" }), "~/Downloads/2026/taxes/invoice.pdf");
  // The hub may name the file itself: the folder it is in is still said.
  const named = { what: "folder", path: "~/Downloads/invoice.pdf", label: "invoice.pdf", opens: "folder" };
  assert.equal(placeName(named), "invoice.pdf in your Downloads folder");
  assert.equal(placePath(named), "");
  assert.equal(openBody(named), "Switch Downloads on for hive in macOS. Every session can then read it, until you switch it off.");
  // A folder called Downloads somewhere else is not the home folder's.
  const other = { what: "folder", path: "/Volumes/Backup/Downloads", label: "Downloads", opens: "disk" };
  assert.equal(placeName(other), "Downloads");
  assert.equal(placePath(other), "/Volumes/Backup/Downloads");
  // A place with no switch of its own: the hub's name for it, and the path.
  const disk = { what: "folder", path: "/Volumes/Backup/photos", label: "photos", opens: "disk" };
  assert.equal(placeName(disk), "photos");
  assert.equal(placePath(disk), "/Volumes/Backup/photos");
  assert.equal(placeName({ what: "folder", path: "/Volumes/Backup/photos/2026.zip", label: "Backup" }), "2026.zip in Backup");
  assert.equal(placeName({ what: "folder", path: "~/Library/Mail" }), "Mail");
  assert.equal(placeName({ what: "folder" }), "A folder on this Mac");
});

test("the open box says which switch opens the place and what that gives away", () => {
  assert.equal(openBody(downloads), "Switch Downloads on for hive in macOS. Every session can then read it, until you switch it off.");
  // The switch is the home folder's, also when the hub names the file.
  assert.equal(openBody({ what: "folder", path: "~/Desktop/notes.txt", label: "notes.txt", opens: "folder" }), "Switch Desktop on for hive in macOS. Every session can then read it, until you switch it off.");
  assert.equal(openBody({ what: "folder", label: "Somewhere", opens: "folder" }), "Switch this folder on for hive in macOS. Every session can then read it, until you switch it off.");
  assert.equal(openBody({ ...downloads, opens: "disk" }), "Full Disk Access for hive opens this place. Every session can then read all your files, until you switch it off.");
  assert.match(stillRefused(downloads), /^macOS still refuses it\. Look whether the switch for hive is on\. If it is, restart Hive: /);
  // The hub names the program System Settings lists: a terminal's, when Hive was started from one.
  const fromTerminal = { ...downloads, program: "Terminal" };
  assert.equal(programOf(fromTerminal), "Terminal");
  assert.equal(programOf(downloads), "hive");
  assert.equal(openBody(fromTerminal), "Switch Downloads on for Terminal in macOS. Every session can then read it, until you switch it off.");
  assert.match(openBody({ ...fromTerminal, opens: "disk" }), /^Full Disk Access for Terminal opens this place\. /);
  assert.match(stillRefused(fromTerminal), /the switch for Terminal is on\./);
  assert.match(notOpened(fromTerminal), /then Files and Folders, and switch Terminal on\.$/);
  assert.match(notOpened(downloads), /Privacy & Security, then Files and Folders, and switch hive on\.$/);
  assert.match(notOpened({ ...downloads, opens: "disk" }), /then Full Disk Access, and switch hive on\.$/);
});

test("the 1Password card says what allowing does and who still asks", () => {
  const w = accessWords(onePassword);
  assert.equal(isOnePassword(onePassword), true);
  assert.equal(isOnePassword(downloads), false);
  assert.equal(w.name, "The agent asks for 1Password");
  assert.equal(w.lead, "");
  assert.equal(w.why, onePassword.why);
  assert.match(w.about, /^macOS keeps the 1Password app from programs Hive starts\. /);
  // What Hive's yes covers and when it ends; nothing is promised for 1Password.
  assert.match(w.about, /Allowing lets this session start 1Password's own tools as themselves, until the session is finished\. /);
  assert.match(w.about, /When and how 1Password then asks you itself, and how long its yes holds, are 1Password's settings, not Hive's\.$/);
  assert.equal(w.elsewhere, null);
});

test("through the team's address a card has words and no buttons, and reads with or without a path", () => {
  assert.equal(canAnswerAccess(downloads), true);
  assert.equal(canAnswerAccess(null), true);
  const far = { kind: "access", id: 2, what: "folder", label: "Downloads", why: downloads.why, local_only: true };
  assert.equal(canAnswerAccess(far), false);
  const w = accessWords(far);
  assert.equal(w.lead, "macOS keeps this folder from the agent.", "no question where no answer can be given");
  assert.equal(w.name, "Your Downloads folder");
  assert.equal(w.path, "");
  assert.equal(w.elsewhere.title, "Answer this on the Mac that runs Hive");
  assert.match(w.elsewhere.body, /on that Mac only, so there is no button here\.$/);
  // As the hub sends it there: whole, with its path.
  const whole = accessWords({ ...downloads, path: "~/Downloads/2026/invoice.pdf", local_only: true });
  assert.equal(whole.name, "invoice.pdf in your Downloads folder");
  assert.equal(whole.path, "~/Downloads/2026/invoice.pdf");
  assert.equal(whole.lead, "macOS keeps this folder from the agent.");
  const key = accessWords({ ...onePassword, local_only: true });
  assert.equal(key.elsewhere.title, "Answer this on the Mac that runs Hive");
  assert.match(key.elsewhere.body, /1Password on that Mac/);
});

test("picked files: one to twelve, each from one byte to 8 MB", () => {
  const f = (name, size) => ({ name, size });
  assert.equal(ACCESS_FILE_LIMIT, 8 * MB);
  assert.equal(ACCESS_FILES_MAX, 12);
  assert.equal(pickedRefusal([f("invoice.pdf", 1)]), "");
  assert.equal(pickedRefusal([f("invoice.pdf", 8 * MB)]), "", "8 MB itself goes");
  assert.equal(pickedRefusal(Array.from({ length: 12 }, (_, i) => f("f" + i, 10))), "");
  assert.equal(pickedRefusal([]), "No file was picked. Choose the files the agent needs.");
  assert.equal(
    pickedRefusal(Array.from({ length: 13 }, (_, i) => f("f" + i, 10))),
    "That is 13 files; one card hands over up to 12. Pick fewer, or open the whole folder instead.",
  );
  // The refusal names the file and its size, and says what to do instead.
  assert.equal(
    pickedRefusal([f("a.txt", 5), f("film.mov", 23.44 * MB)]),
    "film.mov is 23.5 MB; a file handed over here goes up to 8 MB. Open the whole folder instead, or put the file in the project and tell the agent its path.",
  );
  // One byte over reads as more than the limit, never as "8.0 MB".
  assert.match(pickedRefusal([f("big.bin", 8 * MB + 1)]), /^big\.bin is 8\.1 MB; /);
  assert.equal(pickedRefusal([f("empty.txt", 0), f("a.txt", 5)]), "empty.txt is empty (0 MB), so there is nothing to hand over. Pick the other files without it.");
});

test("sizes, progress and a failed copy read in plain words", () => {
  assert.equal(megabytes(0), "0.0 MB");
  assert.equal(megabytes(MB), "1.0 MB");
  assert.equal(megabytes(1.01 * MB), "1.1 MB");
  assert.equal(copying(2, 3), "Copying 2 of 3…");
  assert.equal(copying(4, 3), "Copying 3 of 3…");
  assert.equal(copying(1, 1), "Copying…");
  assert.equal(copyFailed("invoice.pdf", "The disk is full."), "invoice.pdf could not be copied: The disk is full. Nothing was handed over; choose the files again.");
  assert.equal(copyFailed("invoice.pdf", ""), "invoice.pdf could not be copied. Nothing was handed over; choose the files again.");
});

test("the answered card reads in words in the transcript", () => {
  const row = (content, extra) => accessRow(content, { tool: "access", ...extra });
  assert.equal(row("~/Downloads", { what: "folder", decision: "allow", how: "files", files: 2 }).text, "Handed over 2 files from ~/Downloads");
  assert.equal(row("~/Downloads", { what: "folder", decision: "allow", how: "files", files: 1 }).text, "Handed over 1 file from ~/Downloads");
  assert.equal(row("~/Downloads", { what: "folder", decision: "allow", how: "files" }).text, "Handed over files from ~/Downloads");
  assert.equal(row("~/Downloads", { what: "folder", decision: "allow", how: "folder" }).text, "Opened ~/Downloads to Hive");
  assert.equal(row("1Password", { what: "1password", decision: "allow", how: "session" }).text, "Allowed 1Password in this session");
  assert.equal(row("~/Downloads", { what: "folder", decision: "allow", how: "" }).text, "Allowed ~/Downloads");
  const no = row("~/Downloads", { what: "folder", decision: "deny", how: "", reason: " It is on the Desktop. " });
  assert.deepEqual(no, { ok: false, strong: "Not now", rest: ": ~/Downloads", reason: "It is on the Desktop.", text: "Not now: ~/Downloads - It is on the Desktop." });
  assert.equal(row("1Password", { what: "1password", decision: "deny" }).text, "Not now: 1Password");
  assert.equal(row("", { what: "1password", decision: "deny" }).text, "Not now: 1Password");
  assert.equal(row("~/Downloads", { what: "folder", decision: "allow", how: "folder" }).ok, true);
  // A reason is the owner's no; an allowed row shows none.
  assert.equal(row("~/Downloads", { what: "folder", decision: "allow", how: "folder", reason: "x" }).reason, "");
  // Any other approval row is not this card's.
  // Nobody said no: the turn was stopped, or the place went away.
  assert.equal(
    row("1Password", { what: "1password", decision: "deny", how: "stopped", reason: "the turn was stopped before an answer" }).text,
    "Not answered: 1Password - the turn was stopped before an answer",
  );
  assert.equal(
    row("~/Downloads/a.pdf", { what: "folder", decision: "deny", how: "gone", reason: "it is not there any more" }).text,
    "Not answered: ~/Downloads/a.pdf - it is not there any more",
  );
  assert.equal(accessRow("npm test", { tool: "bash", decision: "allow" }), null);
  assert.equal(accessRow("x", null), null);
});
