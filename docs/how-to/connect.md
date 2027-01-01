# Share a folder with other people

Hive Connect gives other people one shared folder: a conversation, files,
tasks and memories. They join in a browser. They never reach your console,
your sessions or your checkouts, and only what you put into the folder is
there to see.

You need a running Hive console. To invite people on other machines you
also need `cloudflared` on your `PATH`, or an HTTPS address of your own.

## 1. Make a folder

Open **Hive Connect**, or press **Share** on a session or a Work project.
On a computer, **Hive Connect** is in the sidebar in Work and in the top
bar in Code; on a phone it is in **More**.

Pick an existing folder, or choose **Home**, a Work project or a Code
project and type a folder name. Choosing a project only labels the folder:
none of the project's files or sessions go into it.

## 2. Let guests connect

On the **People** tab, press **Connect to invite** and pick one:

| Choice | Who can open the links |
|---|---|
| **Connect via Cloudflare** | Anyone you send one to. Cloudflare carries the guest traffic, shared content included. The address changes each time you connect. |
| **Start local preview** | Browsers on this machine only, to try it. |
| **Use your own HTTPS address** | Anyone who can reach your domain. Point your HTTPS proxy at the guest port Hive shows, never at the console. |

Guests are served by a port of their own on `127.0.0.1`. One connection
serves all your folders. It ends when you press **Disconnect everyone** or
when the console stops, so keep Hive running and the machine awake. After
a restart, connect again. The guest port is a new one each time, so point
your proxy at it again. When the address changes, send new invites.

## 3. Invite a person

Type a name, pick a role and press **Create invite link**. Send the link
privately to that one person. It works once and expires in 24 hours. Their
browser then stays signed in for up to 30 days.

| Role | Can |
|---|---|
| Viewer | read the shared messages and download files |
| Collaborator | also post, upload files, ask the agent, and add tasks and memories |
| Manager | also remove files and memories, and manage viewers and collaborators |

**Cancel invite** or **Remove access**, under **People with access**, takes
it back. Copies someone downloaded stay with them.

## 4. Put something in

- **Files** takes files up to 5 MB each, at most 500 files or 100 MB in a
  folder. Changes to the original on your machine do not follow. A guest's
  upload is cut off when nothing arrives for 5 seconds, or when it is slower
  than about 64 KB a second on average.
- **Conversation** sends a message of up to 4,000 characters.
- **Add excerpt**, in the same tab, lets you pick messages from one of the
  project's sessions, edit the text, and share only what you then send.

For tasks, memories and the agent, open the folder's own page: **More**,
**Open folder in new tab**. It is the page your guests see, with more for
you as the owner.

## 5. Decide what the agent may answer

**Ask agent** answers from the folder's messages, tasks and memories. It
does not read the files, has no tools and sees nothing else of yours. It
uses your model provider, so it costs you.

A new folder allows no automatic replies: each question waits for you to
press **Approve** or **Decline**. Under **Agent access** you can allow up
to 100 replies that need no approval.

In a folder of a Code project, **Send to Code** on a task files it on that
project's board, after you have read and edited the text. From there the
project's agents may work on it and spend your budget. Only the owner has
this button.

## Delete a folder

Open the folder in **Hive Connect**, go to **More**, press **Delete**, then
confirm with **Delete folder**. This removes the folder for everyone: its
conversation, files, tasks, memories and members. You cannot undo it.

Only you, the owner, can delete a folder; a manager cannot. Hive never
deletes one by itself. A guest who opens an old link reads "This room link
or sign-in is no longer valid."

Deleting does not reach copies made before: a file someone downloaded stays
with them, and older backups may still hold the whole folder. Hive does not
change those.

## Check that it worked

Open an invite link in a private browser window and press **Join room**.
You see the folder's name, its messages and its files, and nothing of the
console. On the **People** tab the person is no longer **Invite pending**.

## When something goes wrong

| What you see | What to do |
|---|---|
| "Install cloudflared and make it available on PATH to use a quick tunnel." | Install `cloudflared` where the Hive service finds it, or use your own HTTPS address. |
| "This room link or sign-in is no longer valid. Ask for a new invite." | The link was used or is over 24 hours old, the sign-in ran out, or access was removed. Invite the person again. |
| "Hive couldn’t reply. Ask the owner to check the chat provider." | Check your model provider ([troubleshooting](troubleshooting.md)). |
| "Room is full. Start a new room." | The folder's text reached its limit. Make a new folder. |

## Where the folders are kept

Folders, members and files are in `connect.sqlite` in the Hive home
(`~/.hive`). When `backup.to` is set, each backup of the store also copies it,
as `hive-<host>-<stamp>.connect.sqlite.gz`;
[Restore a copy](operations.md#restore-a-copy) says how to put it back. A copy
made by hand with `hive export --db` does not include it.

## Read more

- [Security and privacy](../security.md#the-console): what the console and
  the guest port accept.
- [Do desk work on your files](work-mode.md): sessions on your own folders.
