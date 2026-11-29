---
name: tonari-review
description: Independently review Tonari PRs and existing shell subsystems for observable bugs, avoidable work and scaling regressions. Use before merging a PR, after critical changes and before closing a subsystem audit.
---

# Reviewing Tonari

Delegate PR review to a fresh, read-only OpenAI `review-agent`. Resolve specialist texts with the pinned [source catalog](references/sources.md). Use the upstream defect and location criteria for introduced findings.

- **First pass.** Review the entire diff from the PR's merge base to its head and trace the affected callers. Record the exact reviewed head SHA and the witnesses for each finding.
- **Subsequent passes.** Give the reviewer `git diff <last-reviewed-head> <current-head>`, its affected callers and the previous findings' reproduction cases. Re-run those cases on the current head. If shared code or a specification assumption changed, follow its consumers as far as the changed behavior reaches, including unchanged callers. Record the newly reviewed head for the next pass.
- **Final validation.** Run the established compatibility tests and native performance checks on the final candidate. Incremental review changes the reading scope only.

When the current review range contains material changes to parsing, expansion, processes, file descriptors, signals, editing, history or completion, and at the close of **any subsystem audit**, also review the related existing code. Determine scope from affected behavior and callers, including unchanged fast and fallback paths. Start a new context with no inherited conversation. Supply the source, supported spec and priorities. Keep prior findings, PR narrative, benchmark case names, before/after diffs, implementation conclusions and audit logs with the coordinator. For a blind historical trial export the old source and build inputs to a directory without Git metadata, fixes, regression fixtures or reports. Give the reviewer a matching executable and a versioned reference Bash. Do not let the diff reviewer stand in for this pass.

## Instructions for the independent source reviewer

1. Read the source first. Trace a public shell operation across its callers to storage, output or OS work. At a handoff between readers, evaluators, callbacks or owners of shared state, use the applicable probes in [Testing across shell boundaries](references/boundaries.md). Record hypotheses **with the coordinator before** opening existing benchmarks, reading prior findings or measuring. For each, name the function, growing input, work per iteration, expected symptom, and a second input that distinguishes competing explanations. Include an ordinary state/behavior hypothesis and a simplification where relevant. Read specialist guidance as needed.
2. Design the witness before choosing an existing harness. Vary input size at N, 2N and 4N and vary repetitions separately. For repeated-work candidates, include an ordinary configuration with distinct inputs and the same request twice in one shell. Count work within a call and across calls separately. Give this control a disposition even if a more unusual input produces a larger delay. Count visits, copies, allocations, sorts, parses or system calls from the code or instrumentation. Time ratios alone cannot establish complexity. Start with these independent axes for the affected operation.

   | Operation | Inputs to distinguish |
   | --- | --- |
   | `case` | Branch count, first/last/no match, literal and dynamic patterns |
   | `[[ ]]` | Length, literal/glob/regex, mismatch only at the end |
   | Expansion | Input and output length, match count, ASCII, Japanese and emoji |
   | History, completion, glob | Population, skew, first call, repeated call and first call after mutation |
   | Spawn, pipeline, redirection | Small/large transfers, parent setup, child launch, I/O wait and early reader exit |

3. Exercise the real entry point. Check argv boundaries, status, stderr and the relevant observable state after completion or failure (parent variables, cwd, FDs, files, terminal). Contrast fast/fallback, repeat use, interruption or partial failure where applicable. Give an input that would fail under the alternative interpretation. Treat Bash and POSIX shell-writing recipes as stimulus only. Decide behavior from the supported GNU Bash source and executable, the applicable POSIX provision and Tonari's documented contract. Describe observable intentional differences such as UTF-8, OS or Bash version. Apply the repository's shared-Bash-bug rule.
4. Follow ownership and state lifetime. Look for an entire operation, duplicate rule, conversion, copy or invalidation that can be eliminated. Justify a refactor by the simpler code, inconsistency removed or measured savings. For performance use `rust-performance` for attribution and `rust-hot-path` for changing the proven cost. For structure use Apollo's ownership and error-handling chapters. Choose the platform profiler using the [source catalog](references/sources.md).
5. Return the site, trigger, minimal input, expected and observed result and causal chain for each supported finding. Include falsified hypotheses separately and list any unmeasured dimension. Do not edit the implementation. The coordinator can now disclose other evidence, verify unexpected findings independently, and resolve or correct them.

## Closing the review

Reuse `tests/shell.py`, `tests/review_*.py` through their actual runner, `tools/ci/{shell-scaling,yash-posix,oils-cases}.py`, and the relevant existing `tools/bench_*.py` as applicable. For UI measure key-to-visible response via PTY. Compare native release before/after/Bash interleaved on the same machine, filesystem, environment and input. Collect both running-shell throughput and user wait where startup masks short operations. Prioritize typing stalls, history/completion, startup, large pathname expansion, spawn/pipes/redirection, variables/functions/substitution, then whole scripts. Use the timing target and short/OS-bound exceptions in AGENTS.md. Primary targets are macOS arm64 and Linux x86-64. Rosetta supplies functional evidence only.

After the reviewer submits independent findings, the coordinator reconciles external reports against the reviewed revision. Group reports by the rule they exercise, keep their IDs, and split claims with different witnesses or outcomes. Record the revision, distinguishing observation and disposition (fixed, already fixed, intentional, refuted or still open). For recurrence, replay the earlier witness and a sibling route that reaches the same owner by another entry. Check the state on return and on its next use. A larger limit or a guard on one entry warrants a partial disposition while the underlying work or state loss still reproduces elsewhere. The [evaluation record](../../../docs/review-evaluation.md) links earlier dispositions and is for the coordinator after discovery.

Record the reviewed revision, routes, hypotheses, witnesses, successful and rejected changes, timing spread and outstanding limits in existing audit/benchmark records or PR evidence. Recheck the affected routes after fixes. Close when actionable supported defects have dispositions and fixes are verified. Compare the previous and revised skills only in an evaluation of the skill's own detection ability. In that evaluation the coordinator seals the answer key before dispatch, scores location/trigger/input/cause against it, verifies extra findings, and records hits, misses, false positives, elapsed time and available usage. When repeating that evaluation after a protocol change, use a fresh undisclosed holdout.
