// Pure helpers of "Add a project" -> "Start a new one": a project made from
// nothing (`hive new`). The folder's name, the place it lands in, the
// repository's name, the one sentence that says why the form cannot be sent
// yet, the list of what Hive sets up, what is posted, and the words after.
// No React, no "@/" imports, so new-project-state.test.mjs drives it under
// node --test.

import type { NewProjectInput, NewProjectOptions, NewProjectResult } from "../../lib/api";

export const NAME_MAX = 120;
export const ABOUT_MAX = 4000;
export const FOLDER_MAX = 40;

// What the owner has typed. `github` is their wish (on until they switch it
// off); it only counts when this machine can reach GitHub, see githubOn.
// `repo` is null while the repository's name follows the project's name, and
// the owner's own words once they edit it.
export interface NewProjectForm {
  name: string;
  where: string;
  about: string;
  github: boolean;
  repo: string | null;
}

export const emptyNewProject = (where = ""): NewProjectForm => ({ name: "", where, about: "", github: true, repo: null });

// The form as the dialog keeps it: `where` is null while the place is the
// one the hub offers, and the owner's own words once they type or browse.
export interface NewProjectDraft extends Omit<NewProjectForm, "where"> {
  where: string | null;
}

export const emptyDraft = (): NewProjectDraft => ({ name: "", where: null, about: "", github: true, repo: null });

export function formOf(draft: NewProjectDraft, options?: NewProjectOptions | null): NewProjectForm {
  return { ...draft, where: draft.where ?? options?.where ?? "" };
}

// The folder Hive names after the project, as the hub does it: A-Z in lower
// case, every run of anything outside a-z and 0-9 becomes one "-", none at
// either end, 40 characters at most. "" when the name leaves nothing ("食谱").
// Only A-Z is lowered, as the hub does: toLowerCase() would turn "İ" into an
// "i" the hub never sees, and the repository offered would not be the folder.
export function folderName(name: string): string {
  return name
    .replace(/[A-Z]/g, (c) => c.toLowerCase())
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-+|-+$/g, "")
    .slice(0, FOLDER_MAX)
    .replace(/-+$/, "");
}

// "~" and "~/src" as the full path, once the hub has said where home is.
export function expandHome(where: string, home = ""): string {
  const w = where.trim();
  if (!home) return w;
  if (w === "~") return home;
  if (w.startsWith("~/")) return home.replace(/\/+$/, "") + w.slice(1);
  return w;
}

const pathLooksAbsolute = (p: string) => p.startsWith("/") || p.startsWith("~");

// The folder Hive makes: the place plus the folder's name. "" until both
// are known.
export function targetPath(where: string, name: string, home = ""): string {
  const folder = folderName(name);
  const place = expandHome(where, home);
  if (!folder || !place) return "";
  const base = place.replace(/\/+$/, "");
  return base + "/" + folder;
}

// The repository the form offers: the signed-in account and the folder.
export function defaultRepo(login: string, name: string): string {
  const folder = folderName(name);
  return login && folder ? login + "/" + folder : "";
}

// The repository as it stands in the form: the owner's words once edited,
// the offered one until then.
export function repoOf(form: NewProjectForm, options?: NewProjectOptions | null): string {
  return form.repo !== null ? form.repo.trim() : defaultRepo(options?.github.login ?? "", form.name);
}

// Whether a repository is made: the owner's wish, on a machine that can.
export function githubOn(form: NewProjectForm, options?: NewProjectOptions | null): boolean {
  return form.github && options?.github.available === true;
}

// Why a repository's name cannot be used, "" when it can. OWNER/NAME: the
// owner takes letters, digits and "-", the name also "." and "_".
export function repoProblem(repo: string): string {
  const r = repo.trim();
  if (!r) return "Name the repository as OWNER/NAME.";
  const parts = r.split("/");
  if (parts.length !== 2 || !parts[0] || !parts[1]) return "Write the repository as OWNER/NAME, like owner/recipe-box.";
  if (!/^[A-Za-z0-9-]+$/.test(parts[0])) return "The owner before the / takes letters, digits and - only.";
  if (!/^[A-Za-z0-9._-]+$/.test(parts[1])) return "The name after the / takes letters, digits, ., _ and - only.";
  if (/^[-.]/.test(parts[0])) return "The owner before the / starts with a letter or a digit.";
  if (/^[-.]/.test(parts[1])) return "The name after the / starts with a letter, a digit or _.";
  if (parts[1].length > 100) return "The name after the / takes 100 characters at most.";
  return "";
}

export type NewProjectField = "name" | "where" | "about" | "repo";

// What still keeps the form from being sent: the field it is about, the one
// sentence that says so, and whether the field is only empty still (a quiet
// hint) or holds something that cannot be used (an error).
export interface NewProjectIssue {
  field: NewProjectField;
  words: string;
  missing: boolean;
}

// null when the form can go.
export function formIssue(form: NewProjectForm, options?: NewProjectOptions | null): NewProjectIssue | null {
  const name = form.name.trim();
  if (!name) return { field: "name", words: "Give the project a name.", missing: true };
  if (name.length > NAME_MAX) return { field: "name", words: "Keep the name to " + NAME_MAX + " characters.", missing: false };
  if (!folderName(name)) return { field: "name", words: "Use at least one letter or digit (a-z, 0-9) in the name: Hive names the folder after it.", missing: false };
  const where = form.where.trim();
  if (!where) return { field: "where", words: "Say where the project lives.", missing: true };
  if (!pathLooksAbsolute(where)) return { field: "where", words: "Start the path with / or ~.", missing: false };
  if (form.about.trim().length > ABOUT_MAX) return { field: "about", words: "Keep the description to " + ABOUT_MAX + " characters.", missing: false };
  if (githubOn(form, options)) {
    const repo = repoOf(form, options);
    const words = repoProblem(repo);
    if (words) return { field: "repo", words, missing: !repo };
  }
  return null;
}

// The one sentence beside the button, "" when the form can be sent.
export function formProblem(form: NewProjectForm, options?: NewProjectOptions | null): string {
  return formIssue(form, options)?.words ?? "";
}

// "What Hive sets up", in the order it happens; it follows the form.
export function setupSteps(form: NewProjectForm, options?: NewProjectOptions | null): string[] {
  const steps = ["The folder, with git started and a first commit (a README and a .gitignore)."];
  if (githubOn(form, options)) steps.push("The private GitHub repository, with that commit pushed.");
  // The first task's jobs may choose the stack and add the first dependencies
  // (the owner's decision), so the list says so before the button is pressed.
  steps.push(form.about.trim() ? "The project in Hive, with its goal and a first task from your words. That task may choose the stack and add the first dependencies." : "The project in Hive. Give it a task when you are ready.");
  return steps;
}

// What is posted to /api/v1/new-project. The place goes as a full path;
// `about` only when there is one, `repo` only with `github` on.
export function payloadOf(form: NewProjectForm, options?: NewProjectOptions | null): NewProjectInput {
  const input: NewProjectInput = { name: form.name.trim(), where: expandHome(form.where, options?.home ?? "").replace(/(.)\/+$/, "$1") };
  const about = form.about.trim();
  if (about) input.about = about;
  if (githubOn(form, options)) {
    input.github = true;
    input.repo = repoOf(form, options);
  } else {
    input.github = false;
  }
  return input;
}

// The toast after everything went through. A project started from nothing
// gets no setup job (`job` is null): its first task carries the setup.
export function doneWords(result: NewProjectResult): string {
  const made = "Created " + result.project.slug + ".";
  return result.task ? made + " Its lead agent starts on " + result.task.id + "." : made;
}

// The heading when a step did not go through: the project is there, and
// the notes below say what is left.
export function leftWords(result: NewProjectResult): string {
  const n = result.notes?.length ?? 0;
  return result.project.slug + " is ready. " + n + (n === 1 ? " thing" : " things") + " left for you.";
}

// What is there after a run that left something for the owner, in the order
// Hive made it.
export function madeLines(result: NewProjectResult): string[] {
  const lines = ["The folder " + result.folder + ", with git started and a first commit."];
  if (result.github) lines.push("The private repository " + result.github.repo + " on GitHub" + (result.github.pushed ? ", with that commit pushed." : ". The first commit is not pushed yet."));
  const task = result.task ? "a first task (" + result.task.id + ")" : "";
  const extras = [result.goal ? "its goal" : "", task].filter(Boolean);
  lines.push("The project in Hive" + (extras.length ? ", with " + extras.join(" and ") + "." : "."));
  return lines;
}
