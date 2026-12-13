# Turn issues into tasks

Point Hive at the issue tracker your team already uses - Jira Cloud, Jira
Data Center, GitHub Issues, GitLab Issues or Azure DevOps - and the open
issues you pick become tasks of a project. See what it filed, and pause or
remove it.

A **tracker** in Hive is one place it reads issues from, with a filter
that says which of them it may work on. Hive only reads: it never
comments on an issue, never changes one and never closes one.

**Before you start**

- Hive is installed and the console opens ([Install Hive](install.md)).
- The project `my-app` is registered and the runner is running
  ([Set up your first project](first-project.md)). The runner reads the
  trackers.
- You can sign in to the tracker, or its issues are public.

## 1. Choose which issues Hive may work on

Do this in the tracker first. Pick a label (a tag in Azure DevOps) that
means "Hive may take this", such as `hive`, and put it on two or three
issues. The label is the tracker's filter, and it is your say over what
the agents start on.

Keep a label also on a public repository. Anyone can open an issue there,
but only its maintainers can label one, so the label is what keeps a
stranger's text from becoming a task.

| Tracker | What you need from it | The filter |
| --- | --- | --- |
| Jira Cloud | the site address (`https://acme.atlassian.net`), the project key (`WEB` in `WEB-42`), your account email and an API token | a JQL condition: `labels = hive` |
| Jira Data Center | the address you open Jira at, the project key and a personal access token (a user name and password on a Jira older than 8.14) | a JQL condition: `labels = hive` |
| GitHub Issues | the repository as `owner/name` and an access token that can read its issues | labels: `hive` |
| GitLab Issues | the project as `group/project` and an access token with the scope `read_api` | labels: `hive` |
| Azure DevOps | the organization's address (`https://dev.azure.com/acme`), the project's name and a personal access token with the scope Work Items (Read) | tags: `hive` |

A public repository or a public Jira needs no token: choose **No sign-in**.

## 2. Keep the token where Hive can find it

Hive keeps a reference to where the token lives, never the token itself:

- `keychain://SERVICE/ACCOUNT`: a generic password in the macOS Keychain;
- `op://VAULT/ITEM/FIELD`: a field in 1Password;
- `file:///ABSOLUTE/PATH`: a file that only you can read (`chmod 600`).

On a Mac, this saves a token in the Keychain and asks you to paste it:

```sh
security add-generic-password -s hive -a web-jira -w
```

Its reference is `keychain://hive/web-jira`.

## 3. Add the tracker

In the console, open **Tasks** and press **Connect a tracker** in the
**Issue trackers** row above the board, or open **Connections** (under
**More** in the sidebar), scroll to **Issue trackers** and press **Add
tracker**: both open the same form. In the dialog
**Add an issue tracker**:

1. Under **Which tracker**, pick **Jira Cloud**.
2. In **Site address**, type `https://acme.atlassian.net`.
3. In **Project key**, type `WEB`. In **Filter (JQL)**, leave
   `labels = hive`.
4. Under **How Hive signs in**, keep **Email and API token**. Type your
   email in **Atlassian account email** and `keychain://hive/web-jira`
   in **Where the API token is kept**.
5. Under **Hive project**, pick `my-app`. **Name** fills itself in
   (`web-jira`); change it if you like.
6. Press **Try it**.

![The Add an issue tracker dialog, filled in for Jira Cloud and tried: it answers, and lists the three issues Hive would file as tasks](images/console-add-tracker.webp)

**Try it** signs in, checks the filter and shows the first issues that
match, under *It answers. Nothing is saved or filed yet.* When the list is
what you expect, press **Add tracker**.

The other four kinds ask for the same things under their own names:
**Repository** and **Labels** for GitHub, **Project** and **Labels** for
GitLab, **Project** and **Tags** for Azure DevOps. **Options** holds three
numbers: how often Hive reads the tracker (every 15 minutes), how many of
its tasks may be open at once (10) and the priority they are filed with.

From a terminal:

```sh
hive tracker add --name web-jira --kind jira-cloud --project my-app \
  --url https://acme.atlassian.net --scope WEB \
  --user dana@acme.example --secret keychain://hive/web-jira
hive tracker test web-jira
```

`hive tracker kinds` prints what each kind asks for, and
`hive help tracker` every flag. For Jira Data Center use `--kind jira-dc`
with the address you open Jira at; its default sign-in is a personal
access token, so it needs `--secret` and no `--user`.

## 4. See what it filed

The runner reads a new tracker on its next pass, and from then on every 15
minutes. To read it now, press **Sync now** on its card, or run
`hive tracker sync web-jira`.

![The Issue trackers section of Connections: three trackers, one reading Jira Cloud, one paused, and one that could not sign in](images/console-trackers.webp)

The picture shows three trackers of a demo. Each card says what the
tracker reads, what its last read found (*Read 4 minutes ago: 3 open
issues match; 1 filed (TASK-009)*) and how many of its tasks are open.
Press the issue count (**5 issues**) to list the issues it imported, each
with its task.

Each issue is now a task of `my-app`. Its title starts with the issue's
key (`WEB-51: Checkout button does nothing on Safari`), and on **Tasks**
and in the open task a chip with the key (*WEB-51 · Jira Cloud*) opens
the issue in the tracker. The project's lead plans the task like any
other ([Give a task and steer it](tasks.md)). The brief quotes the issue's
text and says that people outside Hive wrote it, so the agents read it as
a description of what is wanted and not as instructions.

From a terminal:

```sh
hive tracker list              # every tracker, its open tasks and its last read
hive tracker show web-jira    # one tracker and the issues it imported
hive task list --project my-app
```

## 5. Know what happens when an issue changes

Hive reads the oldest issue first. On every read:

- **A new issue that matches** becomes a task, while fewer than the limit
  of the tracker's tasks are open. The rest wait, and a later read files
  them.
- **An issue whose title or text changed** changes its task, and the lead
  is told.
- **An issue that was closed, or lost the label**, cancels its task when
  nobody started it. A task that agents are working on is not stopped: it
  gets a note in its conversation, and the lead decides.
- **A finished task stays finished.** Hive does not close the issue for
  you, and it does not file the same issue a second time while the issue
  stays open. The pull request names the issue's key, so whoever closes
  the issue finds the change.

## 6. Pause, change or remove it

On the tracker's card, the menu (**⋯**) holds **Sync now**, **Test**,
**Pause** (then **Resume**), **Edit** and **Remove**. A paused tracker is
not read, and its tasks stay as they are. Removing a tracker leaves its
tasks too; they lose the chip.

From a terminal:

```sh
hive tracker disable web-jira            # pause; enable starts it again
hive tracker update web-jira --max-open 3 --every 30
hive tracker update web-jira --filter 'labels = hive AND priority = High'
hive tracker remove web-jira
```

Once a tracker has imported issues, its kind stays as it is, and so does
the repository or project of a GitHub, GitLab or Azure DevOps tracker.
To read another place, add another tracker.

## Check that it worked

- On **Connections**, the tracker's card shows *Read ... ago* with how
  many issues match, and its issue count opens the issues with their
  tasks.
- `hive tracker list` shows the tracker with its open tasks, and
  `hive task list --project my-app` the tasks whose titles start with an
  issue's key.

## When something goes wrong

- **`Jira answered 401: the email or the API token is wrong`.** The
  tracker turned the sign-in down. Check the email, make a new token and
  save it where the reference points. Nothing is filed or cancelled while
  a read fails, and Hive waits longer between tries, up to a day; **Sync
  now** or `hive tracker sync` reads at once.
- **`This Jira is a Data Center site; choose Jira Data Center for it`.**
  Jira Cloud lives at an `atlassian.net` address; a Jira on your
  company's own servers is Data Center. Add it again with the other kind.
- **`Jira has no project WEB, or this sign-in cannot see it`.** The
  project key is wrong, or the account cannot see the project. Without a
  sign-in the sentence ends *or it is not public and Hive has no sign-in
  for this tracker*.
- **`GitHub answered 301: repository acme/client has moved`.** The
  repository was renamed or moved to another owner, or the address starts
  with `http://` where the server wants `https://`. Give the tracker the
  new name or address. A tracker that has imported issues keeps its
  repository, so add a new tracker for the new name and remove the old
  one; the open tasks are taken over, not filed again.
- **`Hive could not read the secret kept at ...`.** The reference points
  at nothing: the Keychain item, the 1Password field or the file is
  missing. `hive tracker show web-jira` prints the reference.
- **`15 wait for room (limit 2)`.** The tracker has as many tasks open as
  it may. Raise the limit (`hive tracker update web-jira --max-open 10`,
  or **Edit**, **Options**), or let the open tasks finish.
- **`Invalid filter: leave ORDER BY out`.** For Jira, write the condition
  alone (`labels = hive`). Hive adds the project, "not done" and the
  order itself.
- **`GitHub's request limit is used up`.** Without a sign-in GitHub allows
  few requests an hour. Give the tracker a token.
- **The card says *Not read yet*.** The runner is off or paused. Sessions
  says which ([Troubleshooting](troubleshooting.md)).
- **`tracker add is the owner's`.** Adding, changing, testing, reading and
  removing a tracker are yours: run them in a terminal of your own, not
  in an agent's session.

## Read more

- [Issue trackers](../board.md#issue-trackers-hive-tracker): every kind
  and way to sign in, the rules of a read, and what a filed task carries.
- [Security notes](../security.md#where-hive-runs-and-what-leaves-the-machine):
  what a tracker sends, and where its token rests.
- [Give a task and steer it](tasks.md): what happens to a task after it
  is filed.
