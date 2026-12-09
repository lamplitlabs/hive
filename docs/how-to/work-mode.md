# Do desk work on your files (Work mode)

Hand an agent a spreadsheet, a document or a folder of files, see what it
changed, and put a file back when you do not like the result.

The console has two modes. **Code** is Hive as the other guides describe
it: agents build and fix your software projects, on branches, and the work
arrives as pull requests. **Work** is for everything else you do at a
desk: total a spreadsheet, summarise a report, rename a folder of scans.
A Work session has no project, no branch and no pull request. The agent
works on the files themselves, in a folder you pick, and Hive keeps a copy
of that folder as it was so a file can be put back.

**Before you start**

- Hive is installed and the console opens ([Install Hive](install.md)).
- A model provider is connected
  ([Set up your first project](first-project.md), step 1). You do not need
  a project for Work.
- For the tools in step 2: `uvx`, a small program that comes with
  [uv](https://docs.astral.sh/uv/getting-started/installation/).

## 1. Switch to Work

At the top of the sidebar, under the machine's name, press **Work** (on a
phone: **More**, then **Work**). The sidebar shrinks to Work's three
pages: **Sessions**, **Files** and **Tools**. **Settings** stays where it
was. Your choice is kept in this browser, so the console opens in Work
next time; **Code** brings everything back. The search box (⌘K) has
**Switch to Work** and **Switch to Code** too.

![The console in Work: the Code and Work switch at the top of the sidebar, Work's three pages under it, and the box that starts a session with its folder, its tools and four starters](images/console-work-sessions.webp)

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
session's folder. The box at the top filters by file, folder or session. Files the agent left outside the folder for you to look at, such as
a preview or its notes, are listed under **Left for you to look at**.

![The Files page: seven files from two sessions, grouped by session with each session's folder and state, a Put back button on the changed and removed files, and a line that says whether Hive kept the originals](images/console-work-files.webp)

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
