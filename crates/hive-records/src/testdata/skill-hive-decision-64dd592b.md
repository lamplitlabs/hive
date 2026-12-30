# Hive Decision

Record why a durable choice was made, not only what was chosen.

## Procedure

1. Confirm the request is Tier 2: money, auth, identity, data, privacy,
   migrations, dependencies, deployment, publication, security posture, or a
   surface no ADR covers. Behavior an Accepted ADR already allows is Tier 1
   (a work unit, not a new ADR); polish and repair is Tier 0 (no artifact).
2. Check the work-in-progress limit: no new Proposed ADR in an area while
   another Proposed ADR in that area is unbuilt (`hive record new adr`
   refuses). Finish, explicitly defer (`hive record status ADR-NNN Deferred`
   with the reason amended into the body), or retire the earlier one first
   (`hive record deliver ADR-NNN retired`).
3. Read existing decisions, architecture, context, memory, and affected
   feature specs: `hive record list adr|architecture|context|memory|feature
   --project <slug>`, then `hive record show ID`.
4. Write the decision question and the pressure that makes it necessary.
5. Compare realistic options, including doing nothing when relevant.
6. Explain meaningful benefits, risks, reversibility, and operational impact.
7. Choose one option and state why it best fits current evidence.
8. Define consequences and follow-up work.
9. Define the inverse edit before changing any record: every amendment is a
   new revision (`hive record revisions ID`), so the inverse is amending the
   previous body back.
10. Create the ADR: `hive record new adr --project <slug> --title '...'
    --areas <area>` copies `TPL-adr` into the new record and sets `Proposed`
    with `delivery: not started`; fill the template's sections with
    `hive record amend ADR-NNN --body-file F` (or pass `--body-file F` at
    creation with the sections already written). Nothing to list anywhere:
    `hive record list adr` is the index.
11. Amend architecture, context, feature, or memory records only when the
    decision changes them (`hive record amend ID --body-file F --note '...'`).
12. Validate record ids and consistency (`hive record show` on every id
    you cite). Roll back only this decision's edits if needed.
13. Wait for explicit human approval before any implementation; approval sets
    `status: Accepted` - the owner's `hive record accept ADR-NNN --words`, or
    Accept with their words in the console's For you inbox (ADR-028). When the
    delivering plan or work unit closes, update the mark: `hive record
    deliver ADR-NNN 'partially delivered'|delivered` (the date is filled in).

Canonical workflow: `WF-decision` (`hive record show WF-decision`).

## Do Not

- Invent facts to make one option look stronger.
- Create an ADR for a trivial implementation detail or for Tier 0 or Tier 1 work.
- Stack a second Proposed ADR in an area whose earlier proposal is unbuilt.
- Delete an older accepted decision; supersede it visibly in the new ADR and
  mark the old one `retired` (`hive record deliver ADR-NNN retired`).
