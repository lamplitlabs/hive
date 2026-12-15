// A project started from nothing (`hive new`, POST /api/v1/new-project): the
// mock's half of what the hub does. Pure: the server hands in its fake disk
// and its projects and applies what comes back, so new-project.test.mjs can
// read the rules without a server.

// The folder Hive names after the project, as the hub does it: A-Z in lower
// case, every run of anything outside a-z and 0-9 becomes one "-", none at
// either end, 40 characters at most.
export function folderName(name) {
  return String(name ?? "")
    .replace(/[A-Z]/g, (c) => c.toLowerCase())
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-+|-+$/g, "")
    .slice(0, 40)
    .replace(/-+$/, "");
}

// MOCK_GH says what `gh` is like on the fake machine: unset, it is signed in
// as `owner`; `off`, it is not installed; `signed-out`, nobody is signed in;
// `push-fails`, the repository is made and the first push is refused, so the
// answer carries a note and the dialog stays open on what is left.
export function githubOf(mode = "") {
  if (mode === "off") return { available: false, login: "", why: "gh, GitHub's command line, is not installed on this machine." };
  if (mode === "signed-out") return { available: false, login: "", why: "gh is not signed in to GitHub. Run gh auth login in a terminal." };
  return { available: true, login: "owner", why: "" };
}

// GET /api/v1/new-project: where the form starts and whether GitHub is there.
export function newProjectOptions(home, mode = "") {
  return { where: home + "/src", home, github: githubOf(mode) };
}

// Both routes answer on the machine that runs Hive only: they name a folder
// on its disk and act as its GitHub login.
export const NEW_PROJECT_REMOTE = [
  403,
  "A project is started on the machine that runs Hive",
  "The request makes a folder on that machine's disk and did not come from a console on it.",
  "Open the console on 127.0.0.1 on that machine, or run hive new there.",
];

const REPO = /^[A-Za-z0-9][A-Za-z0-9-]*\/[A-Za-z0-9_][A-Za-z0-9._-]{0,99}$/;
const within = (path, root) => path === root || path.startsWith(root.replace(/\/+$/, "") + "/");
const expand = (raw, home) => {
  let p = String(raw ?? "").trim();
  if (p === "~" || p.startsWith("~/")) p = home + p.slice(1);
  return p.replace(/\/+$/, "") || (p ? "/" : "");
};

// What the request asks for once it is read, or the refusal as the
// [status, error, why, fix] the server's fail() takes. `disk` is the fake
// machine: { home, tree (path -> child names), checkouts (a Set of paths) };
// `projects` are the registered rows.
export function readNewProject(body, disk, projects, mode = "") {
  const name = typeof body?.name === "string" ? body.name.trim() : "";
  if (!name) return { refusal: [400, "The project needs a name", "name is empty.", "Give the project a name and send it again."] };
  if (name.length > 120) return { refusal: [400, "The name is too long", "A project's name takes 120 characters at most.", "Shorten the name."] };
  const folder = folderName(name);
  if (!folder)
    return { refusal: [400, "The name gives no folder name", "Hive names the folder after the project, from its letters and digits (a-z, 0-9), and " + name + " has none.", "Use at least one letter or digit (a-z, 0-9) in the name."] };
  const raw = typeof body.where === "string" ? body.where.trim() : "";
  if (!raw.startsWith("/") && !raw.startsWith("~")) return { refusal: [400, "Not a full path: " + (raw || "(empty)"), "The place the project lives in must be a full path.", "Start the path with / or ~."] };
  const where = expand(raw, disk.home);
  const parent = where === "/" ? "" : where.slice(0, where.lastIndexOf("/")) || "/";
  const onDisk = disk.tree[where] !== undefined || (disk.tree[parent] !== undefined && disk.tree[parent].includes(where.slice(where.lastIndexOf("/") + 1)));
  if (!onDisk) return { refusal: [400, "No folder " + where, "Hive makes the project's folder inside a folder that is there already.", "Pick a folder that exists, or make it first: mkdir -p " + where] };
  const owner = projects.find((p) => p.path && within(where, p.path));
  if (owner)
    return {
      refusal: [400, where === owner.path ? where + " is the project " + owner.slug : where + " is inside the project " + owner.slug, "A new project gets a repository of its own, and one repository cannot sit inside another.", "Pick a folder outside every project."],
    };
  const checkout = [...disk.checkouts].find((c) => within(where, c));
  if (checkout)
    return { refusal: [400, where === checkout ? where + " is a git checkout" : where + " is inside the git checkout " + checkout, "A new project gets a repository of its own, and one repository cannot sit inside another.", "Pick a folder that is not inside a repository."] };
  const target = where === "/" ? "/" + folder : where + "/" + folder;
  if ((disk.tree[where] ?? []).includes(folder) || disk.tree[target] !== undefined)
    return { refusal: [400, "The folder " + target + " is there already", "Hive starts a new project in a folder it makes, and never writes into one that exists.", "Pick another name or another place. To use that folder as it is, add it with A folder I have."] };
  const about = typeof body.about === "string" ? body.about.trim() : "";
  if (about.length > 4000) return { refusal: [400, "The description is too long", "It takes 4000 characters at most.", "Shorten the description."] };
  const github = body.github === true;
  const repoGiven = typeof body.repo === "string" ? body.repo.trim() : "";
  if (repoGiven && !github) return { refusal: [400, "A repository is named but GitHub is off", "repo is only read together with github: true.", "Send github: true, or leave repo out."] };
  const gh = githubOf(mode);
  if (github && !gh.available) return { refusal: [400, "GitHub is not available on this machine", gh.why, "Set gh up, or create the project without a GitHub repository."] };
  const repo = github ? repoGiven || gh.login + "/" + folder : "";
  if (github && !REPO.test(repo)) return { refusal: [400, "Not a repository name: " + repo, "A repository is OWNER/NAME: the owner takes letters, digits and -, the name also . and _.", "Write it like " + gh.login + "/" + folder + "."] };
  return { name, folder, where, target, about, github, repo };
}

// The first task's title, as the hub words it.
export const firstTaskTitle = (name) => "Build the first version of " + name;

// The GitHub part of the answer, and the notes about what did not go
// through ([] when everything did).
export function githubResult(repo, target, mode = "") {
  if (!repo) return { github: null, notes: [] };
  const pushed = mode !== "push-fails";
  return {
    github: { repo, url: "https://github.com/" + repo, pushed },
    // The hub's own sentence for a push that failed (hive-runner new_project.rs).
    notes: pushed
      ? []
      : ["The repository " + repo + " was made, but the first commit was not pushed: the push failed: remote: Permission to " + repo + ".git denied to owner. Until it is there, no pull request can open. Push it yourself: git -C " + target + " push -u origin main"],
  };
}
