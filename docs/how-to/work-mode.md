# Do desk work on your files (Work mode)

Hand an agent a spreadsheet, a document or a folder of files, see what it
changed, and put a file back when you do not like the result.

In **Code**, agents change software on a branch and send you a pull
request. In **Work**, the agent works directly on the files in a folder
you pick. Hive keeps a copy of the folder so you can put a file back.

Starting with an idea instead of a file? Leave the folder blank and ask
for an **artifact**, a file you can open and download from the session.
Try [a treasure hunt for the children or a shift handover for your
team](artifacts.md).

**Before you start**

- Hive is installed and the console opens ([Install Hive](install.md)).
- A model provider is connected
  ([Connect a model provider](first-project.md#2-connect-a-model-provider)).
  You do not need a project for Work.
- For the tools in step 2: `uvx`, a small program that comes with
  [uv](https://docs.astral.sh/uv/getting-started/installation/).

## 1. Switch to Work

At the top of the sidebar, under the machine's name, press **Work** (on a
phone: **More**, then **Work**). The sidebar turns into the one a chat
program has: **New session**, the pages **Files**, **Tools** and
**Memory**, then your **Projects** and every session you started.
**Settings** stays where it was. Your choice is kept in this browser, so
the console opens in Work next time; **Code** brings everything back. The
search box (⌘K) has **Switch to Work** and **Switch to Code** too.

To open in Work on every browser, set **Open the console in** to **Work**
under **Settings**.

![The console in Work: the Code and Work switch at the top of the sidebar, then New session, the pages Files, Tools and Memory, three projects and the sessions under Today and Last 7 days, beside the box that starts a session with its folder, its tools and four starters](images/console-work-sessions.webp)

Nothing in Code changes or stops while you are in Work. The bell still
counts what waits for you there and says so: **See all** takes you back to
Code.

## 2. Add the tools

An agent can read and write plain files by itself. For Excel, Word and
PDF it works better with a tool made for them. Open **Tools** and press
**Add** on each one you want. Hive adds it, starts it and lists what it
offers.

| Tool | What the agent can do with it |
| --- | --- |
| **Excel** | Create workbooks, read and write cells and formulas, format, add charts and pivot tables. Excel itself is not needed. |
| **Read documents (MarkItDown)** | Read PDF, Word, Excel and PowerPoint files as text. It only reads. The first start downloads about 700 MB. |
| **Data files (DuckDB)** | Totals, joins and filters over CSV, Excel and Parquet files, for data too big to read by eye. |

![The Tools page in Work: Excel and Read documents connected, each marked Used in Work, and Data files (DuckDB) offered under More tools for your files with an Add button](images/console-work-tools.webp)

All three run on this computer and need no sign-in. For another tool,
press **Add a tool** and pick **Start blank**; under **Used in** choose
**Work**, or **Both** for a tool your projects' agents should get too.

Or from a terminal:

```bash
hive toolkit add tool excel
hive mcp connect excel
```

```text
MCP-001 excel (work sessions) added
Next: hive mcp connect excel
```

`hive toolkit add tool markitdown` and `hive toolkit add tool duckdb` add
the other two. Any other MCP server becomes a Work tool with
`--mode work`:

```bash
hive mcp add --name my-tool --transport stdio --command uvx \
  --arg my-mcp-server --mode work
```

`hive mcp list` shows `work` in the PROJECT column for such a server, and
`hive mcp update NAME --mode both` gives a tool you already have to Work
sessions as well.

## 3. Start a session

Open **Sessions**. In the box, say what you need the way you would say it
to a colleague, and name the file:

```text
In Q3-sales.xlsx, total the revenue by region and add a chart.
```

Press **Pick a folder** and choose the folder that holds the files, for
example a folder inside Documents, then **Use this folder**. The agent
can read and change every file in that folder, so pick the one this work
needs and not a folder above it. Hive refuses your home folder as a
whole, a project's checkout (that is Code's place), Hive's own folder and
the folders that hold sign-ins and keys.

With no folder picked, the session gets an empty folder of its own. That
suits a request that starts from nothing, such as "write a one-page
summary of this text".

The chip beside the folder names the tools the session will have. Under
**Options** are the model, the reasoning effort, **Approve tools
automatically** and **Lockdown (sandbox)**. Press **Start** (or ⌘↵).

The chips under the box (**Clean up a spreadsheet**, **Total it by
month**, **Summarise a document**, **Search a data file**) put a whole
request in the box for you to edit.

## 4. Follow the work and see what changed

The session opens on its own page. The transcript shows what you and the
agent wrote. When Hive has copied the folder, the first line says so:
"Kept the folder as it is now (38 files, 4.6 MB)". While the agent works,
one line under its words says what it is doing now. When an answer is
done, its steps fold under one line ("6 steps"); open it to read them,
one short line each, such as "Created chart · Q3-sales.xlsx".

Press **Show files** to open the column beside the transcript. At its top
is **Progress**: the agent's plan as a ticked list, when the work has
more than a step or two. Under it is every file the session made, changed
or removed, newest first, each marked **New**, **Changed** or
**Removed**. On each row:

- **Open** opens the file in its own program on the machine Hive runs on.
- **Show in folder** opens its folder with the file selected.
- **Download** saves a copy through the browser.
- **Put back** is in step 5.

![A Work session: the request, the agent's answer and the line that says what it is doing now, and beside them its progress as a ticked list above four files marked New, Changed and Removed, two of them with a Put back button](images/console-work-session.webp)

Write to the agent while it works and your words reach it before its
next step ([Work with an agent in a session](sessions.md), step 4). A
Work session that is asked to change a project's code says that it
belongs in Code and stops.

To see every command and tool call the agent ran, and its terminal, open
the **⋯** menu in the session's header and pick **Show technical
details**. The choice stays in this browser; **Hide technical details**
in the same menu goes back.

## 5. Put a file back

When a session changed or removed a file and you want the old one, press
**Put back** on its row and confirm. The file comes back as it was when
the session started, the row leaves the list, and the transcript notes
"You put Q3-sales.xlsx back as it was before this session."

What can be put back depends on the folder:

- **A folder you picked**: Hive copies it when the session starts. On a
  Mac this copy takes no extra room until a file changes.
- **A very large folder** (more than 2 GB or 20,000 files): Hive keeps a
  list of the files and no copy. The agent is told to keep its own copy
  of each file before it changes one; ask it to put a file back.
- **A folder of the session's own**: it started empty, so there is
  nothing to put back.

A file the session made is yours to keep or delete; **Put back** is
offered only for files that were there before.

## 6. Find the files later

**Files** in the sidebar lists what every Work session made and changed,
session by session, with the same buttons and **Open folder** for each
session's folder. The box at the top filters by file, folder or session.

**Left for you to look at** lists the [artifacts](artifacts.md#find-and-keep-the-file)
from that session, such as a preview or notes. Use **Open in a new tab**
or **Download**. These files sit outside the working folder, so they have
no **Put back** button.

![The Files page: nine files from four sessions, grouped by session with each session's folder and state, a Put back button on the changed and removed files, and a line that says whether Hive kept the originals](images/console-work-files.webp)

## 7. Come back to a session, even months later

A Work session stays open until you finish it: it is in the sidebar under
the day or the month you last used it, and the agent keeps everything that
was said in it. Open one from last spring,
write "now do the same for this year", and it carries on. A session you
left for more than two weeks says so over the box: "You left this 6
months ago. It is still open: write, and the agent carries on with
everything said here."

The sidebar shows the newest sessions first; **Show older** at its foot
loads the ones before them, as far back as you have any.

When you are done with one, open its **⋯** menu and pick **Finish**. What
still runs stops, its automations pause, and the session keeps its place in
the list with a tick. Changed your mind? Write in it and it is open again.

To take a session off the list without losing anything, pick **Archive** in
the same menu. **Archived (N)** at the foot of the list shows what you
put away, and **Bring back** on an archived session returns it to the
list as it was.

## 8. Keep related sessions in a project

Work that comes back, such as a tax return or a quarter's board pack, is
easier in a project. Press **+** beside **Projects** in the sidebar and
give it:

- a **name**, for example `Tax return 2026`;
- optionally **what it is about**, in your own words. Every session of
  the project reads this before your first message;
- optionally a **folder**. New sessions of the project then work there
  without your picking it each time.

Press the project's name to open its page, and start sessions from the
box there.

![The page of the project Tax return 2026: what it is about in the owner's words, a line that says it remembers 4 things, its folder and its 5 sessions, the box that starts a session in it, and the project's sessions from two days ago back to January; the sidebar shows the same five under the project](images/console-work-project.webp)

The sessions of a project share what they know:

- each reads what the project remembers (step 9);
- each is told in a few lines what the project's other sessions did, so
  you do not explain the background again.

A session you already have moves into a project with **Move to project**
in its **⋯** menu, and out again with **No project**. It keeps everything
said in it either way.

**Edit** on the project's page changes its name, its words and its
folder. **Remove the project** keeps its sessions, which go back to the
dated list, and removes what the project remembered. No file in any
folder is touched.

## 9. See what Work remembers

Work builds a memory by itself, slowly. After a reply Hive asks the
session's model one question: did this exchange teach something that will
still matter in months? Most replies teach nothing and nothing is kept.
When one does, such as "sums are in EUR thousands" or "name scans by
date, like 2026-11-03 Bakery.pdf", the session shows a line:

```text
Remembered  Name scans by date, like 2026-11-03 Bakery.pdf.  Kept for every Work session
```

There are two places a line can go:

- **the project's memory**, read by every session of that project;
- **the memory every Work session reads**, for what is true of you and
  how you like your work done, whatever the project.

**Memory** in the sidebar lists both. There you read what is kept,
correct a line, add one yourself and remove what is wrong. To stop Hive
from adding lines by itself, switch **Keep what Work sessions learn** off
under **Settings**; you and a session's agent can still write memories
down.

![The Memory page in Work: Every Work session with 5 memories, the project Board pack Q3 with 3, Tax return 2026 with 4, Flat hunt Berlin with nothing yet, and You with 3; the open list shows five lines such as Name a scanned receipt with its date first, each with its age and buttons to change or forget it](images/console-work-memory.webp)

## Check that it worked

- **Files** shows the file the session made, and **Open** shows the
  result you asked for.
- In a terminal, `hive session list` shows `work` where a project's name
  would stand, and `hive session show ID` prints the session's folder:

  ```text
  work session  folder /Users/you/Documents/Finance
  ```

- `hive mcp show excel` says `used in: work sessions (desk work on your
  files)`.

## When something goes wrong

- **"Your home folder is too much for one session"**, or **"That folder
  is project my-app's code"**: pick a narrower folder with your documents
  in it. For a project's code, switch to **Code**.
- **A tool will not start.** The tools in step 2 are started with `uvx`.
  Install uv, then open the tool's card on **Tools** and press
  **Check now**, or run `hive mcp connect excel` to read the error.
- **"This folder is not there any more."** The folder was moved or
  renamed, or its disk is not connected. Put it back or connect the disk
  and reload; the list returns.
- **Open and Put back answer that they work on the machine that runs
  Hive.** Your files stay on that machine: a console reached through a
  team front lists the names of the changed files and nothing else. Open
  the console on `127.0.0.1` on the machine itself.
- **A total in a new workbook shows empty until you open it.** A formula
  a tool writes has no stored value until a spreadsheet program opens the
  file and works it out. The agent checks its totals by working them out
  itself and tells you what it could not check.
- **The session has no tools.** In **Lockdown** a session gets none of the
  tools you connected and no network; it works with plain files only.
  Switch Lockdown off under **Options** for work that needs Excel or PDF.

## Read more

- [Work with an agent in a session](sessions.md): steering, answering
  questions, sub-sessions and Lockdown, which work the same in Work.
- [Give agents skills and tools](skills-and-tools.md): every way to add
  an MCP server, its key or sign-in, and how to switch one off.
- [The console](../console.md#code-and-work): what each mode shows, page
  by page.
- [Security notes](../security.md#work-sessions): what a Work session can
  reach, and what stays on your machine.
