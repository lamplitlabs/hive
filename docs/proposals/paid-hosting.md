# Proposal: optional paid hosting for shared artifacts

Status: **proposal, nothing built, nothing decided.** Written for TASK-312
(job `job-20261217T075242Z-667a4e`). It asks the owner for decisions; it
changes no code, deploys nothing, opens no account and charges nobody.
Section 9 holds the text of a decision record for the owner to file and
accept or turn down. Until the owner accepts one, ADR-071 stands as
written: Hive is local-first, has no accounts, and no brain is hosted by
anyone for anyone
([ADR-071](../decisions/ADR-071-hive-is-an-open-source-tool.md)).

The artifact workspace this proposal builds on (TASK-311: trackers,
checklists and small self-contained apps that people and agents edit
together in the console) is **in development** on the branch
`hive/chat-chat-20261217T074315-ff4be7` and has not landed. This proposal
names only what that work shows on 17 December 2026: an artifact has an
`id`, a `revision`, a `title`, a `kind` (`tracker`, `checklist` or `app`),
up to 500 items or up to 400,000 bytes of HTML, and a save that names a
stale revision is refused with a conflict. Where that work changes before
it lands, the branch wins and this page is amended.

## 1. What the owner asked for, and what it is not

Two people the owner named:

- **A manager who built a small app** (a page an agent "vibe coded") and
  wants to show it to colleagues by sending a link, without finding a
  host, buying a domain or deploying a site.
- **A team that shares a tracker or a checklist**: a job-search tracker
  an automation fills every day, an onboarding checklist several people
  tick. They want to open and edit it from a phone or another computer,
  also while the machine that runs Hive is asleep.

What hosting is **not**, in any option below:

- not the owner's console: the hub stays on `127.0.0.1`
  ([console.md](../console.md#reaching-the-console-from-anywhere));
- not a relay into the hub: nothing from the internet reaches the hub;
- not sessions, job reports, the board, records, memory, code, logs,
  settings or secrets: only an artifact the owner published, one at a time;
- not a hosted brain: no agent, no harness, no store, no model runs there;
- not required: Hive does everything it does today without it.

```text
 the owner's machine                      a share service
┌──────────────────────────┐            ┌──────────────────────────┐
│ hub on 127.0.0.1         │            │ published copies only    │
│ sessions, jobs, reports, │  publish   │ ┌──────────────────────┐ │
│ board, secrets, code     │ ─────────→ │ │ tracker, checklist,  │ │
│ ┌──────────────────────┐ │            │ │ app, its members     │ │
│ │ artifact, local copy │ │  pull      │ └──────────────────────┘ │
│ └──────────────────────┘ │ ←───────── │ invitees edit here       │
└──────────────────────────┘            └──────────────────────────┘
   only the hub opens a connection; the service never calls the hub
```

## 2. How it sits beside ADR-071 and the remote front

ADR-071 withdrew three things ADR-070 had planned: the hosted front (the
web login and relay run by the owner), hosted brains for teams, and sign-in
on the site. It kept the brain's side of a front for someone who runs one
themselves: `hub.allow_remote`, `hive hub --front-port`, passkey-signed
writes and the `members` table
([security.md](../security.md#a-relay-in-front-of-the-console-huballow_remote)).

This proposal differs from what ADR-071 withdrew, and it still needs the
owner's decision, because rule 2 of ADR-071 says Hive has no accounts and
no sign-in of its own, and a share service has both.

| | Remote front (kept, not shipped) | Share service (proposed) |
|---|---|---|
| What crosses | every console page, reads unsigned | one published artifact |
| Direction | the internet relays into the hub | the hub pushes and pulls |
| Who signs in | members with a passkey the brain knows | invitees of one artifact |
| What a breach exposes | everything the console shows | the published copies |
| Runs where | a front the owner runs | the owner's own server, or a paid service |
| Needed for Hive to work | no | no |

The remote front is the wrong tool for these two people. Through a front a
colleague reaches the whole console, reads carry no signature, and the
front can read "everything the console can show" (security.md). A manager
who wants to show one page must not open the board, the reports and the
sessions to do it. So the share service never uses the relay port, never
receives `hub.allow_remote` and never holds a member's passkey for the
hub. A team that wants both runs both, and they stay separate.

The reconciliation the draft ADR proposes (section 9):

1. The share service is **open source in the same repository** (MIT), so
   anyone can run it on their own server, as `deploy/` lets anyone run a
   brain today. The tool stays complete without it.
2. A **paid, operated instance** is an optional convenience for people
   who do not want to run a server. It holds artifacts, never a brain.
3. Accounts exist **on the share service only**. The hub has no account
   and signs in to nothing new; it holds one publishing key per service,
   like the provider logins it already holds.

## 3. The journey

The same steps for both people. "Offline" means the owner's machine is off,
asleep or without a network; invitees still have theirs.

| Step | Who | What happens | With the owner's machine offline |
|---|---|---|---|
| 0. Connect | owner | Settings → Sharing: pick a service (an address of your own, or the paid one), sign in once in the browser; the hub stores a publishing key with mode 0600 beside the provider logins. Owner-only setting, like `hub.allow_remote`. | Not possible; it is done on the machine. |
| 1. Publish | owner | **Share…** on an artifact opens a preview of exactly what leaves: title, items or HTML, size, the secret scan's verdict, the service and its region. **Publish** sends that one copy. Nothing is published by an agent, by an automation, or by default. | Not possible. Already published copies stay up. |
| 2. Invite | owner | Add people by email as **viewer** or **editor**, or make a view-only link that expires (7 days by default). The service mails the invite; an invitee signs in with a passkey or an email code. | The owner invites from the service's own web page (signed in as the owner of the space). The hub learns of the change at its next pull. |
| 3. View | invitee | The tracker or checklist opens as a page; an app opens in a sandbox on a separate content domain (section 5). | Works: the copy is on the service. |
| 4. Edit | editor | An edit names the revision it started from. A stale save is refused with "Changed by someone else - reload", as the console does today. | Works: the service holds the shared copy. |
| 5. Agents keep it current | automation | An automation that updates a tracker writes the local copy; when the owner ticked **Agents may update the shared copy** for this artifact, the hub sends the change with the revision it last pulled. | Changes wait in the hub's outbox and go out when the machine is back. The conflict rule in section 6 decides; nothing is lost silently. |
| 6. Revoke | owner | Remove a person, end a link, or **Stop sharing** (unpublish: every link answers 410 and every invitee loses access at once). The local copy stays. | Works from the service's web page. The hub shows "unpublished on the service" at its next pull. |
| 7. Export | owner or editor | **Export** downloads the artifact as one self-contained HTML file plus its JSON, with no network request in either. The local console exports the same way. | Works from the service. |
| 8. Delete | owner | **Delete from the service** removes the copy, its members, links and history; backups age it out within the retention window (section 7). Deleting the local artifact while it is published first asks whether to delete the shared copy too. | Works from the service's web page. The local copy is the owner's and is not touched. |
| 9. Leave the service | owner | **Disconnect** unpublishes everything (asking first), deletes the publishing key and, on the paid service, cancels the plan at the end of the period. Export everything first is offered. | Cancel and delete work on the service's web page alone. |

Two rules hold in every row:

- **The owner never needs the machine to take something back.** Revoke,
  unpublish, export and delete all work on the service with the owner's
  machine off. That is why the owner has an account on the service and
  not only a key in the hub.
- **The machine never needs the service to keep working.** If the service
  is down, gone or unpaid, the console, its artifacts and every automation
  carry on locally; the next push waits or is dropped with one plain note.

## 4. The boundary

The diagram below is Mermaid, which GitHub draws; the site and the console
show it as code ([development.md](../development.md#diagrams-in-the-docs)).
The text diagram in section 1 shows the same split at a glance.

```mermaid
flowchart LR
  subgraph Device["Owner's machine (never on the public web)"]
    Hub["Hub on 127.0.0.1"]
    Private["Sessions, job reports, board, records, code"]
    Secrets["Secrets: provider logins, hive secret vault, git tokens"]
    Local["Artifact (local copy, revision N)"]
    Scan["Publish gate: preview, secret scan, owner confirms"]
    Outbox["Outbox of pending pushes"]
    Hub --- Private
    Hub --- Secrets
    Hub --> Local
    Local --> Scan --> Outbox
  end

  subgraph Service["Share service (self-hosted or paid)"]
    API["API origin: accounts, invites, revisions"]
    subgraph TenantA["Space A (tenant)"]
      CopyA["Published copies, revision history"]
      MembersA["Members and roles"]
    end
    subgraph TenantB["Space B (tenant)"]
      CopyB["Published copies"]
    end
    Content["Content origin per artifact: sandboxed HTML, CSP connect-src none, no cookies"]
    Backups["Encrypted backups, 30-day window"]
    Billing["Billing state: trial, active, past_due, read-only, cancelled, deleted"]
    API --> TenantA
    API --> TenantB
    CopyA -.->|"served only through"| Content
    TenantA --> Backups
    TenantB --> Backups
    Billing -->|"gates writes, never reads of export"| API
  end

  Pay["Payment provider (card data never touches the service)"]
  People["Invitees' browsers"]

  Outbox -->|"push: one artifact, base revision, publishing key"| API
  API -->|"pull: newer revisions, revokes (hub asks; service never calls)"| Hub
  People -->|"passkey or email code"| API
  People --> Content
  Pay -->|"signed webhooks"| Billing
  Secrets -.-x|"never leaves"| API
  Private -.-x|"never leaves"| API
```

What each line of the boundary means:

- **Tenant isolation.** A **space** is the tenant: one owner, its
  artifacts, its members. Every row and every stored object carries the
  space id; every query of the API takes the space from the signed-in
  session, never from the request body; object keys are prefixed with the
  space id. Tests in phase 1 prove that a member of space A gets 404 for
  every route of space B, with ids guessed or copied.
- **Untrusted HTML.** An app is HTML an agent wrote, so it is treated as
  hostile. It is served only from a separate registrable domain (for
  example `<artifact>.usercontent.<service domain>`), never from the API's
  origin, so it can read no session cookie and call no API as the viewer.
  The page around it loads it in an `<iframe sandbox="allow-scripts">`
  without `allow-same-origin`, with a Content-Security-Policy of
  `default-src 'none'; script-src 'unsafe-inline'; style-src
  'unsafe-inline'; img-src data:; connect-src 'none'; form-action 'none'`.
  The app therefore cannot send what a viewer types anywhere. Opening an
  app to the network is a later, separate decision (D7 in section 8).
  Trackers and checklists are data, rendered by the service's own page,
  with links kept to `http`/`https` as the local store already does.
- **Secrets.** The hub runs a scan before every push: the values of `hive
  secret`, provider logins, git tokens and well-known key shapes
  (`ghp_`, `sk-`, `AKIA`, private key blocks). A match refuses the push and
  names the item, never the value. The service holds no secret of the
  owner's: the publishing key is scoped to one space and can only write
  artifacts, and it can be revoked from the service's page.
- **Update conflicts.** Section 6.
- **Backups.** Section 7.
- **Billing lifecycle.** Section 7. Billing state can stop writes; it never
  stops an owner from exporting or deleting.

## 5. Two people's artifacts, two kinds of risk

- A **tracker or checklist** holds what people typed: job titles, links,
  notes. The risk is a leak of personal data (a job search names employers
  and dates). Mitigation: invite-only by default, view links expire, the
  preview names every field that leaves.
- An **app** holds code. The risk is that it attacks its viewers (phishing,
  data theft, crypto mining, a redirect). Mitigation: the content domain,
  the sandbox and the CSP above; a size cap (400,000 bytes as locally);
  no file uploads, no server code, no custom domains in the first phases;
  a report-abuse link on every public page and a takedown procedure
  (D9 in section 8).

## 6. Update conflicts

The local workspace already refuses a save that names a stale revision.
The shared copy keeps that rule and adds an owner of the truth:

- **While an artifact is published, the service's copy is the shared
  truth.** Every save, from an invitee or from the hub, names its base
  revision; the service accepts it when the base is the latest and answers
  409 with the latest otherwise.
- **The hub pulls before it pushes.** It asks the service for revisions
  newer than the one it last saw (outbound, every few minutes while the
  console is open, and before every push), applies them to the local copy,
  then sends its own change.
- **A tracker or checklist merges item by item.** Two people who change
  different items both win; the same item changed on both sides keeps the
  later save and records the other as a revision, shown as "2 changes
  replaced - see history". An app is one blob: the later save is refused
  and the person is asked to reload.
- **An agent never overwrites a person.** An automation whose push gets a
  409 pulls, applies its change to the newest copy once, and on a second
  409 stops and leaves one note on its run. It does not retry in a loop.
- **Offline is an outbox, not a fork.** Pushes made while the machine or
  the service is unreachable wait in order; each still names its base
  revision, so the rules above apply when they go out.

## 7. Backups, retention and the billing lifecycle

**Backups.** The service backs up its database and objects daily,
encrypted, kept 30 days, in the same region as the data. A restore drill
runs before phase 2 opens and every quarter after. The local copy in the
owner's store is the owner's own backup and is covered by `backup.to` as
today ([security.md](../security.md#backups)).

**Deletion.** Deleting an artifact or a space removes it at once from the
live service and from backups when they age out (at most 30 days). The
privacy page says so in those words.

**Billing lifecycle** (paid instance only; a self-hosted one has none):

| State | Reads | Writes and invites | Export and delete | Entered when |
|---|---|---|---|---|
| free | yes, within the free limits | yes | yes | sign-up |
| active | yes | yes | yes | first payment |
| past_due | yes | yes, with a banner | yes | a payment failed; the payment provider retries |
| read-only | yes | no | yes | 14 days past due |
| cancelled | owner only | no | yes | owner cancels, or 30 days read-only |
| deleted | no | no | no | 30 days after cancelled |

The service mails the owner at each change, and the hub shows the state on
Settings → Sharing at its next pull. Nobody's data is deleted without two
emails and 30 days. Card data stays with the payment provider; the service
stores a customer id and the state.

## 8. Decisions for the owner

Each has a recommendation; none is taken by this proposal.

| # | Decision | Options | Recommended |
|---|---|---|---|
| D1 | Amend ADR-071 to allow a share service with its own accounts | (a) yes, open source and self-hostable, paid instance optional; (b) self-hosted only, no paid instance; (c) no, export files only | (a), in phases, with (c) first |
| D2 | Who operates the paid instance | Lamplit Labs; a partner; nobody | decide after phase 1 shows real use |
| D3 | Hosting option | A, B or C of section 10 | B for the paid instance, A for self-hosters |
| D4 | Pricing | (a) free tier + one paid plan per space; (b) per seat; (c) one-time export only, no subscription | (a): free 3 artifacts, view links, 1 editor; paid about €5 a month or €48 a year per space with 10 editors |
| D5 | Accounts | (a) passkey or email code on the service; (b) a hosted identity provider (Clerk); (c) GitHub sign-in | (a), as it adds no third party; (b) if phase 2 needs social sign-in |
| D6 | Data residency | (a) EU only; (b) US only; (c) the owner of a space picks | (a) EU only at first |
| D7 | Apps on the network | (a) never; (b) per artifact, allow-listed hosts, owner-approved | (a) until abuse handling exists |
| D8 | Permissions | viewer, editor, owner; view links on or off; link expiry default | as in section 3; links off by default for trackers |
| D9 | Support and abuse | email with a stated response time; report-abuse link; takedown within 24 h | best-effort email, 2 working days, takedown within 24 h |
| D10 | Operations | uptime target, on-call, status page, cost cap | no uptime promise in beta, a monthly budget cap with alerts, a status page |
| D11 | Legal | privacy policy, terms, data processing agreement, imprint, VAT | a merchant of record (handles EU VAT) or Stripe with Stripe Tax; lawyer review before phase 3 |

## 9. Draft decision record

The text below is for the owner to file with
`hive record new adr --body-file F` and accept or turn down. It takes the
next free number when filed. It is a draft and binds nothing.

> ---
> title: Published artifacts may live on a share service with its own accounts - open source and self-hostable, a paid instance optional, the hub never reachable from it
> status: Proposed
> areas: [hub, security, release, docs]
> amends: [ADR-071 rule 2 (no accounts), as far as a share service goes]
> ---
>
> ## At a glance
>
> - **Asked:** may an artifact the owner publishes live on a share
>   service that has its own sign-in, which anyone can run and which
>   Lamplit Labs may offer for a fee?
> - **Today:** artifacts stay on the machine; sharing them means the
>   remote front (the whole console) or sending a file.
> - **Instead:** one artifact at a time is pushed to a service of the
>   owner's choosing; invitees view and edit it there; the hub pulls their
>   changes. Nothing else leaves the machine.
> - **The owner will notice:** a **Share…** button and Settings → Sharing;
>   nothing changes for anyone who never connects a service.
> - **Cost and risk:** an operated service costs money and time every
>   month; untrusted HTML on a public domain invites abuse.
> - **Undo:** Disconnect unpublishes everything; the service code can be
>   removed with no effect on the rest of Hive.
>
> ```text
>  before                          after
> ┌───────────────────────┐       ┌───────────────────────┐
> │ hub on 127.0.0.1      │       │ hub on 127.0.0.1      │
> │ artifacts local only  │       │ artifacts local       │
> └───────────────────────┘       └───────────┬───────────┘
>                                             │ owner publishes
>                                             ↓ one artifact
>                                 ┌───────────────────────┐
>                                 │ share service:        │
>                                 │ copies and members    │
>                                 └───────────────────────┘
> ```
>
> ## Context
>
> The artifact workspace (TASK-311) lets people and agents keep trackers,
> checklists and small apps in the console. Its owner wants two people
> served beyond the machine: a manager showing an app without deploying a
> site, and a team sharing a tracker. ADR-071 says Hive has no accounts
> and hosts no brain. The remote front shows the whole console and is not
> fit for showing one page.
>
> ## Options Considered
>
> 1. **Export only.** A self-contained file the person hosts anywhere.
>    No accounts, no service. Does not serve a team that edits together.
> 2. **Remote front.** Already possible; exposes the whole console.
> 3. **Share service, self-hostable, paid instance optional.** Serves
>    both people; adds accounts and an operated service.
>
> ## Decision
>
> Option 3, built after option 1 and in the phases of
> `docs/proposals/paid-hosting.md`, under these rules:
>
> 1. The share service holds only artifacts the owner published, one at a
>    time, after a preview and a secret scan. Sessions, job reports, the
>    board, records, code, logs, settings and secrets never leave.
> 2. The hub opens every connection; the service never reaches the hub.
>    The relay port, `hub.allow_remote` and member passkeys are not used.
> 3. Accounts exist on the service only. The hub holds one revocable
>    publishing key per service, set by the owner (an owner-only setting).
> 4. Revoke, unpublish, export and delete work on the service with the
>    owner's machine off.
> 5. Apps are served from a separate content domain in a sandbox with no
>    network access.
> 6. The service is MIT-licensed in this repository and runs on a server
>    of one's own. A paid instance is optional and is never required by
>    any part of Hive.
> 7. No data leaves a device and no billing starts before the approval
>    gates of the proposal are passed, each by the owner.
>
> ## Consequences
>
> - Positive: the two people are served without opening the console; a
>   self-hoster pays nothing; the tool stays complete without the service.
> - Negative: an operated instance makes its operator responsible for
>   other people's data, abuse, uptime, support, tax and backups; the
>   service is a new codebase to secure.
>
> ## Delivery
>
> Not started. Phases 0 to 4 of the proposal.

## 10. Hosting options and their costs

Assumptions for every option, so they can be compared: **100 spaces**,
each with 20 artifacts of at most 400 KB (about **1 GB** stored in all,
with history 2 GB); **1 million requests a month** in all (10,000 per
space); 50 KB average response, so about **50 GB out a month**; one small
always-on API process; one region in the EU. Prices are list prices in US
dollars as published by each provider in December 2026, before tax, and
must be read again at gate G2: they are assumptions, not quotes.

### Option A: a server of the owner's own (self-hosted, no paid service)

The share service as one binary beside `deploy/`, with SQLite and files on
disk, behind a reverse proxy with TLS, on any small virtual server.

- **Cost:** a small virtual server with 2 GB RAM and 20 TB of traffic is
  about $5-10 a month at the usual hosts; a domain about $15 a year; TLS
  free (Let's Encrypt). About **$6-11 a month**, flat, for this scale.
- **Limits:** one machine; its disk is the backup unless copied out;
  the operator patches it.
- **Fits:** every self-hoster, and the owner's own team in phase 1.

### Option B: Cloudflare Workers, D1 and R2 (paid instance)

API in a Worker, metadata in D1 (SQLite), copies in R2, apps on a separate
content domain served by a second Worker.

- **Cost:** Workers Paid $5 a month includes 10 million requests (we
  assume 1 million) and D1's first 5 GB of storage; R2 stores the first
  10 GB free and charges no egress, then $0.015 per GB-month. About
  **$5-6 a month** at this scale; at 100 times the scale (100 million
  requests, 200 GB) about $40-60 a month.
- **Limits:** a Worker's CPU time per request is capped; D1 databases are
  per-database size-limited, so a database per region or per many spaces;
  EU residency needs R2's EU jurisdiction and D1's location hint, to be
  confirmed at G2.
- **Fits:** a paid instance with low fixed cost and spiky traffic.

### Option C: Azure Container Apps, Blob Storage and PostgreSQL (paid instance)

API as a container in Container Apps (consumption plan), copies in Blob
Storage, metadata in Azure Database for PostgreSQL flexible server, in
West Europe or Germany West Central.

- **Cost:** Container Apps gives each subscription 180,000 vCPU-seconds,
  360,000 GiB-seconds and 2 million requests free a month (Microsoft
  Learn, "Billing in Azure Container Apps"). One replica of 0.25 vCPU and
  0.5 GiB always on uses about 657,000 vCPU-seconds and 1.3 million
  GiB-seconds a month: after the grant about $11 and $3 at $0.000024 per
  vCPU-second and $0.000003 per GiB-second. PostgreSQL's smallest
  burstable server is about $13-16 a month with storage; Blob Storage for
  2 GB is cents; outbound traffic past the first 100 GB is about $0.087 a
  GB; logs at about $2.30 a GB ingested need a cap. About **$30-40 a
  month** at this scale; about $80-150 at 100 times.
- **Limits:** a fixed floor even with no users; more parts to run.
- **Fits:** an operator who already runs Azure (the amistio projects do)
  and wants managed PostgreSQL backups with point-in-time restore.

### Costs beside hosting, for any paid instance

- **Payments:** card fees per charge (Stripe's list price for standard EEA
  cards is about 1.5% + €0.25) plus Stripe Billing's fee on recurring
  volume (about 0.7%); a €5 monthly charge loses about €0.36, so an
  annual price is offered (D4). A merchant of record charges more (about
  5% + €0.50) and takes VAT filing off the operator.
- **Email:** invites and billing mails, about $0-20 a month at this scale.
- **Sign-in:** none with passkeys and email codes of our own; a hosted
  identity provider has a free tier at this scale and a monthly fee past it.
- **People:** support, abuse and on-call are the real cost; D9 and D10.

| | A: own server | B: Cloudflare | C: Azure |
|---|---|---|---|
| Fixed monthly at 100 spaces | $6-11 | $5-6 | $30-40 |
| At 100x | a bigger server, $40+ | $40-60 | $80-150 |
| EU residency | where the server is | to confirm (R2 jurisdiction, D1 hint) | yes, by region |
| Backups | the operator's job | R2 versioning, D1 time travel | managed, point-in-time |
| Operator effort | highest | lowest | middle |

## 11. Phases and acceptance checks

Each phase is a task of its own, built and landed like any other work;
none starts before the gate above it is passed.

**Phase 0 - export, nothing leaves the device.** After TASK-311 lands:
**Export** on an artifact writes one HTML file with the data inline and
its JSON; a **Share preview** shows what a publish would send and runs the
secret scan, sending nothing.

- An exported tracker, checklist and app each open from `file://` in a
  headless browser with zero network requests (Playwright's request log).
- The secret scan refuses an artifact holding a `hive secret` value, a
  `ghp_` token and a private key block, and names the item, not the value
  (unit tests in the store crate).
- No new outbound connection: a test fails if the hub opens a socket
  during export or preview.

**Phase 1 - the share service, self-hosted, no billing (gate G0, G1).**
A `hive-share` crate and binary; Settings → Sharing; publish, invite,
edit, revoke, export, delete and disconnect, against a local instance.

- Every row of section 3 is an end-to-end test against a share service on
  loopback, including the offline column with the hub stopped.
- Tenant isolation: a member of space A gets 404 for every route of
  space B (a test enumerates the router).
- An app's page cannot reach the API or any host: a browser test from
  inside the sandbox tries `fetch`, a form post and `top.location` and all
  fail; the content domain sets no cookie.
- The hub never listens for the service: no new listener (test on the
  hub's sockets), and `hub.allow_remote` stays empty.
- Conflicts: two editors on one item, an agent against a person, and an
  offline outbox, each with the outcome section 6 states.
- An agent's write of `share.endpoint` or the publishing key is ignored,
  as for `hub.allow_remote` (the owner-only rule of security.md).
- `scripts/check-hand-deps.sh` still passes: the hand links nothing of it.

**Phase 2 - a paid instance in beta, free, by invitation (gate G2).**
Deployed on the chosen option for a handful of named people.

- A restore from backup into an empty environment matches the live data.
- A delete is gone from the live service at once and from backups within
  30 days (checked on a test space).
- A penetration test of the service and its content domain, with its
  findings fixed or accepted by the owner.
- Monthly cost stays under the cap set at G2, with an alert at 80%.

**Phase 3 - billing (gate G3).** Prices, the free tier and the lifecycle
of section 7, in the payment provider's test mode first.

- Each state of section 7 is reached in test mode with test clocks, and
  its reads, writes, export and delete behave as the table says.
- A failed card never blocks export or delete.
- Webhooks are verified by signature; a replayed one changes nothing.

**Phase 4 - general availability (gate G4).** Status page, support
address, abuse procedure, published terms and privacy policy.

## 12. Approval gates

No step passes a gate on an agent's word. Each is the owner's, in the
console, with the evidence named.

| Gate | Before | The owner approves | Evidence shown |
|---|---|---|---|
| G0 | any code of phase 1 | the draft ADR of section 9, and D1, D3, D5, D6 | this proposal; phase 0 landed |
| G1 | **the first byte of an artifact leaves a device** | per service: the endpoint (owner-only setting); per artifact: **Publish** in the preview; per automation: **Agents may update the shared copy** | the preview, the secret scan, the region |
| G2 | anyone but the owner's own team uses an operated instance | hosting option, region, budget cap, backup drill result, pentest result, privacy policy, terms, DPA, imprint, support and abuse procedure (D2, D7-D11) | cost estimate re-read at current prices; drill and pentest reports |
| G3 | **billing starts** (any live-mode price, subscription or charge) | prices and tax approach (D4, D11), payment provider account in live mode, refund policy | test-mode runs of every lifecycle state |
| G4 | general availability | uptime and support promises (D10) | phase 2 and 3 checks green for a month |

A hard stop for every agent: no agent creates an account, a payment
product, a price, a subscription, a domain, a cloud resource or a deploy
for this work, in test mode or live, without the gate above it passed and
the owner's approval naming that step.

## 13. What this proposal did not settle

- How a published app gets data of its own (a form, a counter) without
  network access: a later decision after D7.
- Custom domains for a space.
- Whether job reports (`report.html`) may ever be published. This
  proposal says no: they hold session detail and pictures of the console
  ([reports.md](../reports.md#hives-report-for-every-job-and-session)).
- Sharing between two Hive installs without a service in between.
