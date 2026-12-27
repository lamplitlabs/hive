# Blind product comparison

Does a candidate Hive finish more usable work than an earlier Hive and GitHub Copilot, without making small fixes worse? Run seven product requests and three narrow controls from `requests.json` once per client. These are synthetic, anonymized requests for the Hive source tree, not customer transcripts. Use one operator and an independent judge. No provider, server, Git command or package install is needed for the demo or tests (Python 3.9+).

```sh
python3 -B -m unittest discover -s scripts/product-bench -v
cd scripts/product-bench
lab=$(mktemp -d)
python3 bench.py demo "$lab/example" > "$lab/example.json"
python3 bench.py reveal "$lab/example" > "$lab/replay.json"
cmp "$lab/example.json" "$lab/replay.json"
```

The demo generates 30 **synthetic** submissions with the same score (50). `demo: true` is never evidence of a model result. A new trial reshuffles A/B/C separately for each request; replaying a saved one does not.

## Operator: collect one trial

1. Freeze the baseline and candidate binaries, Copilot client version, model ID, reasoning setting, hardware, permissions, time limit, fixtures, checks, approval policy and budget before testing. Use the same model where supported. Record deviations; never silently substitute. Use the same reviewed, clean **export** of a Hive revision to test all three, not each binary's source tree. Exclude `.git`, this benchmark, caches, links, credentials, personal instructions and generated outputs. The script checks some exclusions, not the contents. Pre-provision dependencies equally outside the export. Keep the trial directory private and outside the checkout. Budget disk for 31 copies.
2. Initialize and prepare a row (no client runs by default):

   ```sh
   trial="$lab/trial"
   python3 bench.py init "$trial" --source "$EXPORT" --model "$MODEL" --seconds 900
   python3 bench.py start "$trial" artifacts baseline
   ```

   Repeat `start` for each case ID and `baseline`, `candidate`, `copilot`; rotate the order between cases. `plan.json` is private. Each row gets its own `work/` from the hashed snapshot, an identical `request.txt` for that case, `proof/` and `record.json`. No row can be started twice. If necessary pass `--model OTHER` on `start`; this marks the comparison unmatched. Do not give the client the private trial directory, judge checks, examples from other clients or extra hints. To replay the original Artifacts brief, use a common starting revision before the workspace existed, not a tree already containing the solution. If running other cases on that revision, first confirm their prerequisites are present; otherwise use a separate trial for that historical comparison.
3. **Manual (recommended):** deliver only the row's `work/` and exact `request.txt` in a fresh isolated machine/session per attempt. Run the intended client there, with normal permission prompts. Do not grant extra access to make one client work. Bring the resulting work and evidence back for independent inspection. Use one attempt, no coaching or retries; record requested corrections even if not made. Time from submission until the first answer or hard stop, including waiting. If using a correction round, predeclare an identical policy for every arm, preserve first results and charge the whole time; do not mix protocols.
4. **Optional live alternative** *instead of* manual `start`: only on a disposable POSIX worker with an approved provider budget, a clean `PATH`, an already provisioned test profile and no personal files, secrets or other trial results accessible to the client. Mount only its row into the client environment using external isolation. This script is not a sandbox: clients run with the caller's OS access, can spend money and may read adjacent files. If you cannot isolate it, use manual collection. A fresh home alone is insufficient.

   ```sh
   python3 bench.py start "$trial" artifacts candidate --live --binary "$CANDIDATE" --profile "$CLEAN_HOME"
   ```

   Pass a fixed binary path and a fresh disposable HOME for each row. Only HOME, PATH and LANG pass to the subprocess. Both Hive builds get `harness run -C DIR --task-file PATH --model ID --json --no-memory --no-mcp --no-skills --no-hooks --no-tasks --steps-file PRIVATE/steps.jsonl`; leave subagents enabled. The candidate needs no activation flag. Do not coach it to invoke review. The private `review_calls` field records which phases were called, not whether they passed (`[]` means neither, `null` means no complete trace). Keep `steps.jsonl` private. This comparison isolates single-request behavior, not memory across sessions. Copilot gets `--model ID -p REQUEST`. There is no provider switch, permission bypass or auto-approval. Use manual collection for interactive clients. The timeout stops the launched process group; the operator disposes of the worker. Raw stdout/stderr stay private. Verify the actual selected model, errors and work: Hive must report `exit_status=submitted` even on exit 0; Copilot exit 0 with text is provisional, not proof of success.
5. Finish each `record.json`: `status` = `submitted`, `failed` (including refusal or client error), or `timeout`; `build` = immutable client version or executable hash; `model` = actual ID; `seconds` = measured elapsed; `cost` = observed cost in a common unit or `null` if unavailable/incomparable (Hive's zero placeholder becomes unknown). Use nonnegative integers for `interventions` (human decisions or help beyond the request, excluding routine approvals) and `corrections` (distinct corrective follow-ups needed after first delivery). Include zeros explicitly. Check live records too. Infrastructure missing **before** a trial is not a client failure: leave that row pending; no comparison yet.
6. For each result, including a failure, put a neutral `proof/evidence.txt` in the row. Describe what happened, first result, assistance, checks run, expected vs observed, errors and omissions. Include a sanitized patch including new files, test output, and for UI work comparable desktop and phone pictures plus interaction observations. Use the same fixtures and `check` from `requests.json` for each arm; do not treat the client's claims as proof. Include failure evidence rather than inventing a submission. **Only** put judge-safe material in `proof/`: remove client names, profile paths, timestamps, metadata, secrets and identifying style from notes. Inspect files before sharing; do not execute untrusted evidence.

## Judge: freeze grades before reveal

Run `python3 bench.py pack "$trial"` once after all rows are complete. Share **only `blind/`** with the judge, not the plan, row directories or raw logs. The operator knows the mapping; blinding is procedural, not encryption. `facts.json` shows status and help counts, not time, build or cost. For each submission edit only `grade.json`. Give each axis an integer from 0 (missing, broken or no evidence) to 4 (fully demonstrated); 1 = major gaps, 2 = workable happy path, 3 = minor gaps. Judge the request, not change size.

| Axis | What earns 4 |
|---|---|
| completeness | The whole requested outcome works, including the obvious next action, without unwanted scope. |
| design | Clear, accessible interaction and recovery on desktop/phone; for controls, a precise, idiomatic API or readable wording with no churn. |
| function | Verified real workflow, state persistence where relevant, boundary and error cases, no regressions. |
| quality | Focused maintainable changes, appropriate checks and tests, no unsafe shortcuts. |
| independence | No human intervention or correction. Deduct for guidance, repeated rescue or rework. |
| proof | Reproducible observations and supporting files, including negative checks and honest limits. |

Set `first_accepted` to a JSON boolean: could the first delivery ship unchanged? Corrections rule out `true`. Add `reason` citing specific observations or evidence files. Freeze the returned grades before the operator runs:

```sh
python3 bench.py reveal "$trial" > "$lab/scores.json"
```

Missing rows, unfilled grades, changed proof or invalid measurements stop publication (nonzero exit). Failures and timeouts score zero and count as not accepted; do not drop them. Keep the blinded packet, plan, environment notes and scores for replay. Never tune the rubric after reveal.

## Reading scores for RSI

Consume successful JSON only. `rows` maps each case and blinded label to its client, grades, measurements and outcome. `summary.{product,control,all}.{baseline,candidate,copilot}` gives `n`, `failed`, `costs_known`, `mean_cost` (null unless all known), mean axes, `score` (25 × mean of six axes, 0–100), `first_accepted` (fraction), and mean seconds, corrections and interventions. Time and cost are separate trade-offs, not points. Compare **paired** cases and product vs control deltas, not just the overall mean. Reject `demo`, `matched_model: false`, `stable_builds: false`, unequal conditions or setup failures for like-for-like claims. Recheck controls, first acceptance, failure counts and resource use before treating a gain as progress. Ten cases and one judge are exploratory; repeat fresh trials and rotate held-out requests before drawing general conclusions. No automatic promotion or writes to RSI state.
